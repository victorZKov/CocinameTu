//! Registro de sesiones QR (`POST /v1/qr/session`): un identificador en uso no se sustituye.

use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::Router;
use recetario_crypto::{encode_base64url, XWING_PUBLIC_KEY_BYTES};
use recetario_relay_server::{
    build_relay_router, ApiErrorBody, CreateQrSessionRequest, CreateQrSessionResponse, QrSyncHub,
    RelayAppState, SyncLimits,
};
use tower::ServiceExt;

fn relay_with_qr_ttl(qr_ttl: Duration) -> Router {
    let mut state = RelayAppState::new_in_memory();
    state.qr_hub = Arc::new(QrSyncHub::with_limits(qr_ttl, SyncLimits::default()));
    build_relay_router(state)
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Vec<u8>) {
    let response = app.clone().oneshot(request).await.expect("respuesta");
    let status = response.status();
    let body = to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("cuerpo");
    (status, body.to_vec())
}

async fn register(app: &Router, session_id: Option<&str>, key_byte: u8) -> (StatusCode, Vec<u8>) {
    send(
        app,
        Request::builder()
            .method("POST")
            .uri("/v1/qr/session")
            .header("content-type", "application/json")
            .body(Body::from(
                serde_json::to_vec(&CreateQrSessionRequest {
                    session_id: session_id.map(str::to_string),
                    xwing_pubkey_b64: encode_base64url(&vec![key_byte; XWING_PUBLIC_KEY_BYTES]),
                })
                .expect("json"),
            ))
            .expect("petición"),
    )
    .await
}

async fn pubkey(app: &Router, session_id: &str) -> (StatusCode, Vec<u8>) {
    send(
        app,
        Request::builder()
            .method("GET")
            .uri(format!("/v1/qr/session/{session_id}/pubkey"))
            .body(Body::empty())
            .expect("petición"),
    )
    .await
}

#[tokio::test]
async fn second_registration_of_same_session_id_is_rejected_and_keeps_first_key() {
    let app = relay_with_qr_ttl(Duration::from_secs(120));

    let (status, _) = register(&app, Some("qrs-navegador-real-0001"), 1).await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, body) = register(&app, Some("qrs-navegador-real-0001"), 2).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let error: ApiErrorBody = serde_json::from_slice(&body).expect("cuerpo de error");
    assert_eq!(error.error, "qr_session_already_exists");

    let (status, key) = pubkey(&app, "qrs-navegador-real-0001").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(key, vec![1_u8; XWING_PUBLIC_KEY_BYTES]);
}

#[tokio::test]
async fn expired_session_id_can_be_registered_again() {
    let app = relay_with_qr_ttl(Duration::from_millis(40));

    let (status, _) = register(&app, Some("qrs-caduca-pronto-0001"), 1).await;
    assert_eq!(status, StatusCode::CREATED);
    tokio::time::sleep(Duration::from_millis(80)).await;

    let (status, _) = register(&app, Some("qrs-caduca-pronto-0001"), 2).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, key) = pubkey(&app, "qrs-caduca-pronto-0001").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(key, vec![2_u8; XWING_PUBLIC_KEY_BYTES]);
}

#[tokio::test]
async fn server_generates_a_distinct_id_when_the_client_sends_none() {
    let app = relay_with_qr_ttl(Duration::from_secs(120));

    let mut ids = Vec::new();
    for key_byte in [1_u8, 2] {
        let (status, body) = register(&app, None, key_byte).await;
        assert_eq!(status, StatusCode::CREATED);
        let created: CreateQrSessionResponse = serde_json::from_slice(&body).expect("sesión");
        ids.push(created.session_id);
    }
    assert_ne!(ids[0], ids[1]);
}
