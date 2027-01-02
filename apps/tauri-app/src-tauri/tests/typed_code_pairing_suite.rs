//! Conexión de un ordenador con el código escrito: la app contra un relay real y la sesión del
//! navegador en `wasm-web`.

use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::routing::{get, post};
use axum::Router;
use recetario_crypto::{decode_base64url, TypedCodeWebSetup};
use recetario_domain::relay_protocol::{
    ApproveTypedCodeSessionRequest, CreateTypedCodeSessionRequest, CreateTypedCodeSessionResponse,
    RegisterApprovalTokenRequest,
};
use recetario_relay_server::{build_relay_router, QrPairedNotification, RelayAppState};
use recetario_tauri_app_lib::{TauriBoundaryError, TauriCoreState};
use tauri_plugin_mobile_security::MobileSecurityError;
use tokio::net::TcpListener;
use tokio::sync::Mutex as AsyncMutex;
use tokio::task::JoinHandle;
use wasm_web::{
    begin_typed_code_session_core, complete_qr_web_session_core, destroy_web_session_core,
    show_typed_code_core, WasmTypedCodeReady, WasmTypedCodeStarted,
};

/// La sesión de `wasm-web` es estado global del proceso.
static WASM_SESSION_GUARD: AsyncMutex<()> = AsyncMutex::const_new(());

async fn serve(router: Router) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (base_url, server)
}

async fn real_relay() -> (String, JoinHandle<()>) {
    serve(build_relay_router(RelayAppState::new_in_memory())).await
}

/// Lo que hace el navegador al pulsar «No puedo hacer la foto». Devuelve el código de la pantalla y
/// el identificador con el que espera la aprobación.
async fn show_code_in_browser(base_url: &str) -> (String, String) {
    destroy_web_session_core();
    let started: WasmTypedCodeStarted =
        serde_json::from_str(&begin_typed_code_session_core().expect("preparar")).expect("JSON");
    let http = reqwest::Client::new();
    let session: CreateTypedCodeSessionResponse = http
        .post(format!("{base_url}/v1/qr/code"))
        .json(&CreateTypedCodeSessionRequest {
            xwing_pubkey_b64: started.xwing_pubkey_b64,
        })
        .send()
        .await
        .expect("POST /v1/qr/code")
        .json()
        .await
        .expect("JSON");
    let ready: WasmTypedCodeReady = serde_json::from_str(
        &show_typed_code_core(&started.pk_hash_b64, &session.code_id).expect("código"),
    )
    .expect("JSON");
    let registered = http
        .put(format!(
            "{base_url}/v1/qr/session/{}/approval-token",
            session.session_id
        ))
        .json(&RegisterApprovalTokenRequest {
            approval_token_hash_b64: ready.approval_token_hash_b64,
        })
        .send()
        .await
        .expect("PUT approval-token");
    assert!(registered.status().is_success());
    (ready.groups.join(" "), session.session_id)
}

/// Espera la aprobación y termina la conexión en el navegador.
async fn finish_in_browser(base_url: &str, session_id: &str) -> String {
    let events = reqwest::get(format!("{base_url}/v1/qr/session/{session_id}/stream"))
        .await
        .expect("abrir SSE")
        .text()
        .await
        .expect("leer SSE");
    let data = events
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("data: "))
        .expect("data SSE");
    let paired: QrPairedNotification = serde_json::from_str(data).expect("JSON SSE");
    let handshake = decode_base64url(&paired.sealed_handshake_b64).expect("sobre");
    complete_qr_web_session_core(&handshake).expect("el navegador acepta la aprobación");
    paired.channel_id
}

/// Cambia el último carácter: el identificador de la sesión sigue siendo el bueno.
fn with_wrong_secret(code: &str) -> String {
    let (rest, last) = code.split_at(code.len() - 1);
    format!("{rest}{}", if last == "7" { "8" } else { "7" })
}

fn mobile() -> TauriCoreState {
    TauriCoreState::new_in_memory_seeded().expect("estado del móvil")
}

fn sharing_code(error: TauriBoundaryError) -> String {
    match error {
        TauriBoundaryError::Sharing { code, .. } => code,
        other => panic!("se esperaba un error con código, no {other:?}"),
    }
}

#[tokio::test]
async fn typed_code_connects_the_computer_once_and_only_after_the_confirmation() {
    let _guard = WASM_SESSION_GUARD.lock().await;
    let (base_url, server) = real_relay().await;
    let (code, session_id) = show_code_in_browser(&base_url).await;
    let mobile = mobile();

    // Como lo escribiría una persona: minúsculas, guiones y un espacio de más.
    let typed = format!(" {} ", code.to_lowercase().replace(' ', "-"));
    let rejected = mobile
        .resolve_typed_pairing_code(&base_url, &typed)
        .await
        .expect("código correcto");
    assert!(!rejected.contains(&code.replace(' ', "")[4..]));

    let error = mobile
        .pair_web_qr_via_relay(&base_url, &rejected, "Ordenador")
        .await
        .expect_err("sin confirmación no se vincula");
    assert_eq!(sharing_code(error), "pairing_not_confirmed");

    let rejected = mobile
        .resolve_typed_pairing_code(&base_url, &typed)
        .await
        .expect("la sesión no se ha gastado");
    let error = mobile
        .pair_web_qr_with_device_confirmation(&base_url, &rejected, "Ordenador", |_| {
            Err(MobileSecurityError::BiometricRejected)
        })
        .await
        .expect_err("biometría rechazada");
    assert_eq!(sharing_code(error), "pairing_not_confirmed");
    let error = mobile
        .confirm_web_pairing_with_device(&rejected, |_| Ok(()))
        .expect_err("la referencia se gasta con el intento");
    assert_eq!(sharing_code(error), "pairing_not_confirmed");
    assert!(mobile.list_linked_browsers().expect("lista").is_empty());

    let reference = mobile
        .resolve_typed_pairing_code(&base_url, &typed)
        .await
        .expect("la sesión sigue sin gastarse");
    let linked = mobile
        .pair_web_qr_with_device_confirmation(&base_url, &reference, "Ordenador", |_| Ok(()))
        .await
        .expect("vincular");
    assert_eq!(
        finish_in_browser(&base_url, &session_id).await,
        linked.channel_id
    );
    assert_eq!(mobile.list_linked_browsers().expect("lista").len(), 1);

    let error = mobile
        .resolve_typed_pairing_code(&base_url, &typed)
        .await
        .expect_err("un código sirve una vez");
    assert_eq!(sharing_code(error), "pairing_code_used");
    destroy_web_session_core();
    server.abort();
}

#[tokio::test]
async fn wrong_code_is_rejected_without_spending_the_session() {
    let _guard = WASM_SESSION_GUARD.lock().await;
    let (base_url, server) = real_relay().await;
    let (code, session_id) = show_code_in_browser(&base_url).await;
    let mobile = mobile();

    let reference = mobile
        .resolve_typed_pairing_code(&base_url, &with_wrong_secret(&code))
        .await
        .expect("la sesión existe");
    let error = mobile
        .pair_web_qr_with_device_confirmation(&base_url, &reference, "Ordenador", |_| Ok(()))
        .await
        .expect_err("secreto equivocado");
    assert_eq!(sharing_code(error), "pairing_code_mismatch");
    assert!(mobile.list_linked_browsers().expect("lista").is_empty());

    let reference = mobile
        .resolve_typed_pairing_code(&base_url, &code)
        .await
        .expect("código correcto");
    mobile
        .pair_web_qr_with_device_confirmation(&base_url, &reference, "Ordenador", |_| Ok(()))
        .await
        .expect("vincular");
    finish_in_browser(&base_url, &session_id).await;
    destroy_web_session_core();
    server.abort();
}

#[tokio::test]
async fn screen_confirmation_is_bound_to_one_typed_code() {
    let _guard = WASM_SESSION_GUARD.lock().await;
    let (base_url, server) = real_relay().await;
    let (code, _) = show_code_in_browser(&base_url).await;
    let desktop = mobile();

    let first = desktop
        .resolve_typed_pairing_code(&base_url, &code)
        .await
        .expect("primer código");
    let ticket = desktop
        .request_web_pairing_screen_confirmation(&first)
        .expect("ticket");
    let second = desktop
        .resolve_typed_pairing_code(&base_url, &code)
        .await
        .expect("segundo intento");
    let error = desktop
        .confirm_web_pairing_on_screen(&second, &ticket)
        .expect_err("el «Sí» era para otro código");
    assert_eq!(sharing_code(error), "pairing_not_confirmed");

    let ticket = desktop
        .request_web_pairing_screen_confirmation(&second)
        .expect("ticket");
    desktop
        .confirm_web_pairing_on_screen(&second, &ticket)
        .expect("confirmar");
    let error = desktop
        .pair_web_qr_via_relay("http://127.0.0.1:1", &second, "Ordenador")
        .await
        .expect_err("la aprobación solo va al servidor que dio la clave");
    assert_eq!(sharing_code(error), "invalid_server");
    destroy_web_session_core();
    server.abort();
}

#[tokio::test]
async fn key_swapped_by_the_relay_gives_an_approval_the_browser_rejects() {
    let _guard = WASM_SESSION_GUARD.lock().await;
    let (relay_url, relay) = real_relay().await;
    let (code, _) = show_code_in_browser(&relay_url).await;

    // Un relay que entrega su propia clave y acepta cualquier aprobación.
    let attacker = TypedCodeWebSetup::generate().expect("clave del relay");
    let attacker_key = decode_base64url(&attacker.public_key_b64()).expect("clave del relay");
    let attacker = attacker.into_session(&code[..4]).expect("sesión del relay");
    let captured: Arc<Mutex<Option<ApproveTypedCodeSessionRequest>>> = Arc::default();
    let sink = Arc::clone(&captured);
    let router = Router::new()
        .route(
            "/v1/qr/code/{code_id}/pubkey",
            get(move || {
                let key = attacker_key.clone();
                async move { key }
            }),
        )
        .route(
            "/v1/qr/code/{code_id}/approve",
            post(move |body: Bytes| {
                *sink.lock().expect("captura") = serde_json::from_slice(&body).ok();
                async { "{}" }
            }),
        );
    let (hostile_url, hostile) = serve(router).await;

    let mobile = mobile();
    let reference = mobile
        .resolve_typed_pairing_code(&hostile_url, &code)
        .await
        .expect("el móvil no puede saber que la clave es otra");
    let _ = mobile
        .pair_web_qr_with_device_confirmation(&hostile_url, &reference, "Ordenador", |_| Ok(()))
        .await;

    let request = captured
        .lock()
        .expect("captura")
        .take()
        .expect("aprobación capturada");
    let sealed = decode_base64url(&request.approval.sealed_handshake_b64).expect("sobre");
    assert!(
        attacker.complete_handshake(&sealed).is_err(),
        "el relay tiene la clave X-Wing, pero no el secreto del código"
    );
    assert!(
        complete_qr_web_session_core(&sealed).is_err(),
        "el navegador no acepta una aprobación hecha para otra clave"
    );
    destroy_web_session_core();
    relay.abort();
    hostile.abort();
}

#[tokio::test]
async fn invalid_codes_explain_what_to_do_and_send_nothing() {
    // Nadie escucha en esta dirección: si se enviara algo, el error sería `offline`.
    let nowhere = "http://127.0.0.1:1";
    let mobile = mobile();
    for (typed, expected) in [
        ("  ", "Escribe el código que sale en el ordenador."),
        (
            "7K3M 9QWE RT5",
            "El código tiene 16 letras y números y has escrito 11. Compruébalo en el ordenador.",
        ),
        (
            "7K3M 9QWE RT5U YPAS",
            "El código no lleva «U». Compruébalo en el ordenador.",
        ),
    ] {
        match mobile.resolve_typed_pairing_code(nowhere, typed).await {
            Err(TauriBoundaryError::Sharing { code, message }) => {
                assert_eq!(code, "invalid_pairing_code");
                assert_eq!(message, expected);
            }
            other => panic!("se esperaba un aviso para «{typed}», no {other:?}"),
        }
    }

    let valid = "7K3M 9QWE RT5A YPAS";
    let error = mobile
        .resolve_typed_pairing_code("http://ejemplo.invalid", valid)
        .await
        .expect_err("origen no admitido");
    assert_eq!(sharing_code(error), "invalid_server");
    let error = mobile
        .resolve_typed_pairing_code(nowhere, valid)
        .await
        .expect_err("sin conexión");
    assert_eq!(sharing_code(error), "offline");

    let (base_url, server) = real_relay().await;
    let error = mobile
        .resolve_typed_pairing_code(&base_url, valid)
        .await
        .expect_err("ninguna sesión con ese identificador");
    assert_eq!(sharing_code(error), "pairing_code_not_found");
    server.abort();
}
