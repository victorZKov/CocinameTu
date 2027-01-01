//! La app no sigue redirecciones HTTP en las peticiones al servidor de envíos.
//!
//! El servidor A es un `relay-server` real que, cuando se activa, responde a todo con una redirección
//! hacia el servidor B. B cuenta las peticiones que recibe: tiene que quedarse en cero.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU16, AtomicUsize, Ordering};
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::Router;
use recetario_relay_server::{build_relay_router, CreateQrSessionRequest, RelayAppState};
use recetario_tauri_app_lib::{ImportSourceDto, ShareRequestDto, TauriCoreState};
use tokio::net::TcpListener;
use wasm_web::{begin_qr_web_session_core, destroy_web_session_core, WasmQrSessionStarted};

const CROQUETAS: &str = "Croquetas de jamón (6 personas)\nIngredientes:\n- 100 g de jamón serrano\n- 60 g de mantequilla\n- 70 g de harina de trigo\n- 700 ml de leche entera\nPasos:\n1. Derretir la mantequilla y rehogar el jamón 2 minutos.\n2. Añadir la harina, cocinar 3 minutos y verter la leche poco a poco.\n3. Enfriar la masa, formar las croquetas y freír.";

/// Código de estado con el que A redirige. Con 0, A atiende la petición como un servidor normal.
#[derive(Clone)]
struct RedirectSwitch {
    status: Arc<AtomicU16>,
    target: String,
}

async fn redirect_when_enabled(
    State(switch): State<RedirectSwitch>,
    req: Request,
    next: Next,
) -> Response {
    let status = switch.status.load(Ordering::SeqCst);
    if status == 0 {
        return next.run(req).await;
    }
    let path = req
        .uri()
        .path_and_query()
        .map_or("/", |pq| pq.as_str())
        .to_string();
    (
        StatusCode::from_u16(status).expect("código de redirección"),
        [(header::LOCATION, format!("{}{path}", switch.target))],
    )
        .into_response()
}

#[tokio::test]
async fn requests_to_the_server_do_not_follow_redirects() {
    // Servidor B: cuenta todo lo que le llega y responde 200.
    let hits = Arc::new(AtomicUsize::new(0));
    let b_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind B");
    let b_url = format!("http://{}", b_listener.local_addr().expect("addr B"));
    let b_router = Router::new().fallback({
        let hits = Arc::clone(&hits);
        move || {
            let hits = Arc::clone(&hits);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                StatusCode::OK
            }
        }
    });
    let b_server = tokio::spawn(async move {
        let _ = axum::serve(b_listener, b_router).await;
    });

    // Servidor A: relay real con la redirección apagada al principio.
    let switch = RedirectSwitch {
        status: Arc::new(AtomicU16::new(0)),
        target: b_url,
    };
    let a_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind A");
    let a_url = format!("http://{}", a_listener.local_addr().expect("addr A"));
    let a_router = build_relay_router(RelayAppState::new_in_memory()).layer(
        middleware::from_fn_with_state(switch.clone(), redirect_when_enabled),
    );
    let a_server = tokio::spawn(async move {
        let _ = axum::serve(a_listener, a_router).await;
    });

    // Con A funcionando con normalidad: un enlace, un buzón y una sesión QR.
    let sender = TauriCoreState::new_in_memory_seeded().expect("emisor");
    let receiver = TauriCoreState::new_in_memory_seeded().expect("receptor");
    sender.set_relay_base_url(&a_url).expect("servidor local");
    let recipe = sender
        .capture_from_ocr_text(CROQUETAS)
        .expect("capturar receta");
    let link = sender
        .create_share_link(ShareRequestDto {
            recipe_ids: vec![recipe.doc.id.clone()],
            bundle_title: None,
            shared_by: Some("Abuela Carmen".to_string()),
            covers: HashMap::new(),
            public_preview: false,
        })
        .await
        .expect("crear enlace");
    let invite = sender
        .create_collaborative_mailbox_via_relay("libro-sin-redirecciones")
        .await
        .expect("crear buzón");

    destroy_web_session_core();
    let started: WasmQrSessionStarted = serde_json::from_str(
        &begin_qr_web_session_core("qrs-app03-redirect-01").expect("sesión QR"),
    )
    .expect("parsear sesión QR");
    let registered = reqwest::Client::new()
        .post(format!("{a_url}/v1/qr/session"))
        .json(&CreateQrSessionRequest {
            session_id: Some(started.session_id.clone()),
            xwing_pubkey_b64: started.xwing_pubkey_b64.clone(),
        })
        .send()
        .await
        .expect("POST /v1/qr/session");
    assert!(registered.status().is_success());
    for status in [302_u16, 307] {
        switch.status.store(status, Ordering::SeqCst);

        assert!(
            receiver
                .preview_import(ImportSourceDto::Text {
                    text: link.share_url.clone(),
                })
                .await
                .is_err(),
            "{status}: abrir un enlace redirigido debe fallar"
        );
        assert!(
            receiver
                .submit_to_mailbox_via_relay(&invite, &recipe.doc)
                .await
                .is_err(),
            "{status}: enviar a un buzón redirigido debe fallar"
        );
        assert!(
            sender.revoke_share_link(&link.share_id).await.is_err(),
            "{status}: anular un enlace en un servidor que redirige debe fallar"
        );
        sender
            .confirm_web_pairing_with_device(&started.qr_uri, |_| Ok(()))
            .expect("confirmar vinculación");
        assert!(
            sender
                .pair_web_qr_via_relay(&a_url, &started.qr_uri, "Navegador redirigido")
                .await
                .is_err(),
            "{status}: vincular un navegador en un servidor que redirige debe fallar"
        );

        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "{status}: el destino de la redirección no debe recibir ninguna petición"
        );
    }

    // Sin redirección, el enlace sigue ahí y se puede anular: los fallos anteriores no lo borraron.
    switch.status.store(0, Ordering::SeqCst);
    sender
        .revoke_share_link(&link.share_id)
        .await
        .expect("anular el enlace sin redirección");
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    destroy_web_session_core();
    a_server.abort();
    b_server.abort();
}
