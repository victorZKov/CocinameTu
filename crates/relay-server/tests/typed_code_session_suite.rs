//! Sesiones para conectar con un código escrito (`/v1/qr/code`): plazo, un solo uso, topes y qué
//! puede hacer quien solo conoce el identificador corto, que se puede adivinar probando.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::Router;
use recetario_crypto::{
    approve_qr_session_from_mobile, encode_base64url, CryptoError, HybridSigningKeypair,
    TypedCodeWebSession, TypedCodeWebSetup, TypedPairingCode, XWING_PUBLIC_KEY_BYTES,
};
use recetario_relay_server::{
    build_relay_router, ApiErrorBody, ApproveQrSessionRequest, ApproveQrSessionResponse,
    ApproveTypedCodeSessionRequest, CreateQrSessionRequest, CreateTypedCodeSessionRequest,
    CreateTypedCodeSessionResponse, IpRateLimiter, QrPairedNotification, QrSyncHub,
    RegisterApprovalTokenRequest, RelayAppState, SyncLimits, TypedCodeLimits,
};
use tower::ServiceExt;

fn relay(limits: TypedCodeLimits) -> (Router, Arc<QrSyncHub>) {
    let hub = Arc::new(
        QrSyncHub::with_limits(Duration::from_secs(120), SyncLimits::default())
            .with_typed_code_limits(limits),
    );
    let mut state = RelayAppState::new_in_memory();
    state.qr_hub = Arc::clone(&hub);
    state.rate_limiter = Arc::new(IpRateLimiter::new(100_000, Duration::from_secs(60)));
    state.upload_rate_limiter = Arc::new(IpRateLimiter::new(100_000, Duration::from_secs(60)));
    (build_relay_router(state), hub)
}

async fn call(
    app: &Router,
    method: &str,
    uri: &str,
    json: Option<Vec<u8>>,
) -> (StatusCode, Vec<u8>) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(json.map_or_else(Body::empty, Body::from))
        .expect("petición");
    let response = app.clone().oneshot(request).await.expect("respuesta");
    let status = response.status();
    let body = to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("cuerpo");
    (status, body.to_vec())
}

fn error_code(body: &[u8]) -> String {
    serde_json::from_slice::<ApiErrorBody>(body)
        .expect("cuerpo de error")
        .error
}

async fn create_raw(app: &Router) -> (StatusCode, Vec<u8>) {
    let body = serde_json::to_vec(&CreateTypedCodeSessionRequest {
        xwing_pubkey_b64: encode_base64url(&[1_u8; XWING_PUBLIC_KEY_BYTES]),
    })
    .expect("json");
    call(app, "POST", "/v1/qr/code", Some(body)).await
}

/// Navegador con el código ya en pantalla.
struct Browser {
    created: CreateTypedCodeSessionResponse,
    session: TypedCodeWebSession,
}

impl Browser {
    async fn start(app: &Router) -> Self {
        let setup = TypedCodeWebSetup::generate().expect("preparación");
        let body = serde_json::to_vec(&CreateTypedCodeSessionRequest {
            xwing_pubkey_b64: setup.public_key_b64(),
        })
        .expect("json");
        let (status, body) = call(app, "POST", "/v1/qr/code", Some(body)).await;
        assert_eq!(status, StatusCode::CREATED);
        let created: CreateTypedCodeSessionResponse =
            serde_json::from_slice(&body).expect("sesión");
        let session = setup.into_session(&created.code_id).expect("código");
        Self { created, session }
    }

    async fn register_token(&self, app: &Router, id: &str) -> (StatusCode, Vec<u8>) {
        let body = serde_json::to_vec(&RegisterApprovalTokenRequest {
            approval_token_hash_b64: self.session.approval_token_hash_b64(),
        })
        .expect("json");
        call(
            app,
            "PUT",
            &format!("/v1/qr/session/{id}/approval-token"),
            Some(body),
        )
        .await
    }

    async fn ready(app: &Router) -> Self {
        let browser = Self::start(app).await;
        let (status, _) = browser
            .register_token(app, &browser.created.session_id)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        browser
    }

    fn shown_code(&self) -> String {
        self.session.code().groups().join("-")
    }

    fn pubkey_uri(&self) -> String {
        format!("/v1/qr/code/{}/pubkey", self.created.code_id)
    }

    fn approve_uri(&self) -> String {
        format!("/v1/qr/code/{}/approve", self.created.code_id)
    }
}

/// Aprobación que crea un móvil en el que se ha escrito `code`, con la clave que entrega el relay.
fn approval(code: &str, public_key: &[u8], channel_id: &str) -> ApproveTypedCodeSessionRequest {
    let parsed = TypedPairingCode::parse(code)
        .expect("código")
        .bind_to_public_key(public_key)
        .expect("unir a la clave");
    let mobile = HybridSigningKeypair::generate().expect("identidad del móvil");
    let bundle =
        approve_qr_session_from_mobile(&parsed, public_key, &mobile, channel_id, "Móvil de Ana")
            .expect("aprobación");
    ApproveTypedCodeSessionRequest {
        approval_token_b64: bundle
            .relay_approval_token_b64
            .as_ref()
            .expect("token")
            .to_string(),
        approval: ApproveQrSessionRequest {
            channel_id: bundle.channel_id,
            revoke_token_hash_b64: bundle.revoke_token_hash_b64,
            sync_token_hash_b64: bundle.sync_token_hash_b64,
            sealed_handshake_b64: encode_base64url(&bundle.sealed_handshake),
            initial_sync_blob_b64: None,
        },
    }
}

fn json(request: &ApproveTypedCodeSessionRequest) -> Option<Vec<u8>> {
    Some(serde_json::to_vec(request).expect("json"))
}

#[tokio::test]
async fn right_code_pairs_once_and_the_browser_gets_the_approval() {
    let (app, hub) = relay(TypedCodeLimits::default());
    let browser = Browser::start(&app).await;
    assert_ne!(browser.created.session_id, browser.created.code_id);

    // Antes de registrar el token, el código no vale.
    let (status, body) = call(&app, "GET", &browser.pubkey_uri(), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error_code(&body), "typed_code_not_found_or_expired");

    let long_id = browser.created.session_id.clone();
    let (status, _) = browser.register_token(&app, &long_id).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = browser.register_token(&app, &long_id).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error_code(&body), "approval_token_already_registered");

    let (status, public_key) = call(&app, "GET", &browser.pubkey_uri(), None).await;
    assert_eq!(status, StatusCode::OK);

    let waiting = {
        let app = app.clone();
        let uri = format!("/v1/qr/session/{long_id}/stream");
        tokio::spawn(async move { call(&app, "GET", &uri, None).await })
    };
    tokio::task::yield_now().await;

    let request = approval(&browser.shown_code(), &public_key, "ch-codigo-01");
    let (status, body) = call(&app, "POST", &browser.approve_uri(), json(&request)).await;
    assert_eq!(status, StatusCode::OK);
    let accepted: ApproveQrSessionResponse = serde_json::from_slice(&body).expect("respuesta");
    assert_eq!(
        accepted.session_id, browser.created.code_id,
        "el móvil no recibe el identificador largo"
    );
    assert_eq!(hub.sync_channel_count(), 1);

    let (status, events) = waiting.await.expect("flujo");
    assert_eq!(status, StatusCode::OK);
    let events = String::from_utf8(events).expect("texto");
    let data = events
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("data: "))
        .expect("aviso");
    let notification: QrPairedNotification = serde_json::from_str(data).expect("aviso");
    let sealed =
        recetario_crypto::decode_base64url(&notification.sealed_handshake_b64).expect("sobre");
    let verified = browser
        .session
        .complete_handshake(&sealed)
        .expect("el navegador acepta la aprobación");
    assert_eq!(verified.channel_id, "ch-codigo-01");

    // Un solo uso.
    let again = approval(&browser.shown_code(), &public_key, "ch-codigo-02");
    let (status, body) = call(&app, "POST", &browser.approve_uri(), json(&again)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error_code(&body), "typed_code_already_used");
    let (status, _) = call(&app, "GET", &browser.pubkey_uri(), None).await;
    assert_eq!(status, StatusCode::GONE);
    assert_eq!(hub.sync_channel_count(), 1);
}

/// Quien encuentra un identificador corto probando no puede gastar la sesión ni esperar su
/// aprobación, y quien se equivoca al teclear puede corregirlo.
#[tokio::test]
async fn knowing_only_the_short_id_neither_spends_nor_reads_the_session() {
    let (app, hub) = relay(TypedCodeLimits::default());
    let browser = Browser::ready(&app).await;
    let other = Browser::ready(&app).await;
    let short = &browser.created.code_id;
    let long = &browser.created.session_id;
    let (_, public_key) = call(&app, "GET", &browser.pubkey_uri(), None).await;

    // Aprobación bien formada de quien conoce el identificador y la clave pública, no el secreto.
    let guess = approval(
        &format!("{short}-0000-0000-0000"),
        &public_key,
        "ch-ajeno-01",
    );
    let (status, body) = call(&app, "POST", &browser.approve_uri(), json(&guess)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(error_code(&body), "invalid_approval_token");

    // El secreto de otra sesión tampoco sirve.
    let other_secret = other.session.code().groups()[1..].concat();
    let crossed = approval(
        &format!("{short}{other_secret}"),
        &public_key,
        "ch-ajeno-02",
    );
    let (status, _) = call(&app, "POST", &browser.approve_uri(), json(&crossed)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    for (method, uri) in [
        ("GET", format!("/v1/qr/session/{short}/stream")),
        ("GET", format!("/v1/qr/session/{short}/pubkey")),
        ("GET", format!("/v1/qr/session/{long}/pubkey")),
        ("GET", format!("/v1/qr/code/{long}/pubkey")),
        (
            "GET",
            format!("/v1/qr/code/{}/pubkey", short.to_lowercase() + "x"),
        ),
    ] {
        let (status, _) = call(&app, method, &uri, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    let (status, _) = browser.register_token(&app, short).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // La ruta del QR no exige token: no puede servir para aprobar una sesión de código.
    let without_token = serde_json::to_vec(&guess.approval).expect("json");
    for id in [short, long] {
        let uri = format!("/v1/qr/session/{id}/approve");
        let (status, _) = call(&app, "POST", &uri, Some(without_token.clone())).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    assert_eq!(hub.sync_channel_count(), 0);

    // Después de todo lo anterior, el código correcto sigue valiendo.
    let right = approval(&browser.shown_code(), &public_key, "ch-codigo-03");
    let (status, _) = call(&app, "POST", &browser.approve_uri(), json(&right)).await;
    assert_eq!(status, StatusCode::OK);
}

/// Un relay que sustituye la clave pública no consigue que el navegador acepte la aprobación.
#[tokio::test]
async fn approval_is_useless_when_the_relay_swaps_the_public_key() {
    let (app, hub) = relay(TypedCodeLimits::default());
    let browser = Browser::ready(&app).await;
    let swapped = TypedCodeWebSetup::generate().expect("clave del relay");
    let swapped_key =
        recetario_crypto::decode_base64url(&swapped.public_key_b64()).expect("clave pública");
    hub.force_replace_qr_pubkey_for_test(&browser.created.session_id, swapped_key)
        .expect("sustituir");

    let (_, received_key) = call(&app, "GET", &browser.pubkey_uri(), None).await;
    let request = approval(&browser.shown_code(), &received_key, "ch-mitm-01");
    let (status, _) = call(&app, "POST", &browser.approve_uri(), json(&request)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Aunque el relay reenvíe el sobre, el navegador no lo abre.
    let sealed =
        recetario_crypto::decode_base64url(&request.approval.sealed_handshake_b64).expect("sobre");
    assert!(matches!(
        browser.session.complete_handshake(&sealed),
        Err(CryptoError::AeadAuthenticationFailed | CryptoError::QrPairingSecretMismatch)
    ));
}

#[tokio::test]
async fn lifetime_is_ten_minutes_whatever_the_client_asks() {
    let (app, _) = relay(TypedCodeLimits::default());
    let body = serde_json::json!({
        "xwing_pubkey_b64": encode_base64url(&[1_u8; XWING_PUBLIC_KEY_BYTES]),
        "ttl_seconds": 86_400,
        "session_id": "elegido-por-el-cliente",
        "code_id": "AAAA",
    });
    let (status, body) = call(&app, "POST", "/v1/qr/code", Some(body.to_string().into())).await;
    assert_eq!(status, StatusCode::CREATED);
    let created: CreateTypedCodeSessionResponse = serde_json::from_slice(&body).expect("sesión");
    assert_eq!(created.ttl_seconds, 600);
    assert_ne!(created.session_id, "elegido-por-el-cliente");
    assert_eq!(created.session_id.len(), 32, "128 bits en hexadecimal");
}

#[tokio::test]
async fn expired_code_is_rejected() {
    let (app, hub) = relay(TypedCodeLimits {
        // Con menos margen, en un equipo cargado el código caducaba antes de la primera consulta.
        ttl: Duration::from_secs(6),
        ..TypedCodeLimits::default()
    });
    let browser = Browser::ready(&app).await;
    let (status, public_key) = call(&app, "GET", &browser.pubkey_uri(), None).await;
    assert_eq!(status, StatusCode::OK);
    let request = approval(&browser.shown_code(), &public_key, "ch-tarde-01");

    // El flujo termina con el aviso de caducidad cuando vence el plazo.
    let uri = format!("/v1/qr/session/{}/stream", browser.created.session_id);
    let (_, events) = call(&app, "GET", &uri, None).await;
    assert!(String::from_utf8_lossy(&events).contains("event: expired"));

    let (status, body) = call(&app, "POST", &browser.approve_uri(), json(&request)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error_code(&body), "typed_code_not_found_or_expired");
    let (status, _) = call(&app, "GET", &browser.pubkey_uri(), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(hub.sync_channel_count(), 0);
}

/// Un corte de red cierra la espera del navegador, que vuelve a conectar por su cuenta. Si la
/// aprobación llega en ese rato, no se puede perder.
#[tokio::test]
async fn approval_reaches_a_browser_that_connects_again_later() {
    let (app, _) = relay(TypedCodeLimits {
        ttl: Duration::from_secs(20),
        ..TypedCodeLimits::default()
    });
    let browser = Browser::ready(&app).await;
    let (_, public_key) = call(&app, "GET", &browser.pubkey_uri(), None).await;
    let request = approval(&browser.shown_code(), &public_key, "ch-codigo-04");
    let (status, _) = call(&app, "POST", &browser.approve_uri(), json(&request)).await;
    assert_eq!(status, StatusCode::OK);

    let uri = format!("/v1/qr/session/{}/stream", browser.created.session_id);
    let events = tokio::time::timeout(Duration::from_secs(5), call(&app, "GET", &uri, None))
        .await
        .expect("el aviso llega en cuanto el navegador vuelve a conectar")
        .1;
    assert!(String::from_utf8_lossy(&events).contains("event: paired"));
}

#[tokio::test]
async fn live_sessions_are_capped_per_client_and_in_total() {
    let (app, _) = relay(TypedCodeLimits {
        ttl: Duration::from_millis(300),
        max_sessions: 100,
        max_sessions_per_client: 2,
    });
    for _ in 0..2 {
        assert_eq!(create_raw(&app).await.0, StatusCode::CREATED);
    }
    let (status, body) = create_raw(&app).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(error_code(&body), "typed_code_client_limit_reached");

    // El QR no comparte ese tope.
    let qr = serde_json::to_vec(&CreateQrSessionRequest {
        session_id: None,
        xwing_pubkey_b64: encode_base64url(&[1_u8; XWING_PUBLIC_KEY_BYTES]),
    })
    .expect("json");
    let (status, _) = call(&app, "POST", "/v1/qr/session", Some(qr)).await;
    assert_eq!(status, StatusCode::CREATED);

    // Las sesiones caducadas dejan sitio.
    tokio::time::sleep(Duration::from_millis(350)).await;
    assert_eq!(create_raw(&app).await.0, StatusCode::CREATED);

    let (app, _) = relay(TypedCodeLimits {
        max_sessions: 3,
        ..TypedCodeLimits::default()
    });
    for _ in 0..3 {
        assert_eq!(create_raw(&app).await.0, StatusCode::CREATED);
    }
    let (status, body) = create_raw(&app).await;
    assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(error_code(&body), "typed_code_limit_reached");
}

#[tokio::test]
async fn short_ids_are_unique_among_live_sessions() {
    let (app, _) = relay(TypedCodeLimits {
        max_sessions_per_client: 2_000,
        ..TypedCodeLimits::default()
    });
    let mut seen = HashSet::new();
    for _ in 0..2_000 {
        let (status, body) = create_raw(&app).await;
        assert_eq!(status, StatusCode::CREATED);
        let created: CreateTypedCodeSessionResponse =
            serde_json::from_slice(&body).expect("sesión");
        assert!(seen.insert(created.code_id));
    }
}

#[tokio::test]
async fn write_routes_count_for_the_upload_limit() {
    let mut state = RelayAppState::new_in_memory();
    state.upload_rate_limiter = Arc::new(IpRateLimiter::new(1, Duration::from_secs(60)));
    let app = build_relay_router(state);
    assert_eq!(create_raw(&app).await.0, StatusCode::CREATED);

    let (status, body) = create_raw(&app).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(error_code(&body), "upload_rate_limit_exceeded");
    let (status, _) = call(
        &app,
        "POST",
        "/v1/qr/code/7K3M/approve",
        Some(b"{}".to_vec()),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
}
