//! Límites de los canales de sincronización, que el servidor guarda solo en memoria: presupuesto
//! global de bytes, tope de bytes y de bloques por canal, tope de canales, caducidad de canales
//! inactivos y revocados, y límite de subidas por IP en las rutas que escriben en ellos.
//! También comprueba que una aprobación QR solo crea un canal cuando su sesión es válida y que
//! nunca sustituye un canal que ya existe.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::Router;
use recetario_crypto::{
    blake3_256, encode_base64url, XCHACHA20_NONCE_BYTES, XWING_CIPHERTEXT_BYTES,
    XWING_PUBLIC_KEY_BYTES,
};
use recetario_relay_server::{
    build_relay_router, ApiErrorBody, ApproveQrSessionRequest, ChannelRevokedBody,
    CreateQrSessionRequest, CreateQrSessionResponse, IpRateLimiter, ListSyncDeltasResponse,
    QrSyncHub, RelayAppState, SyncLimits,
};
use tower::ServiceExt;

const KIB: usize = 1024;
const REVOKE_SECRET: [u8; 32] = [9_u8; 32];
/// Token de canal que usan estas pruebas; el servidor solo recibe su hash al aprobar.
const SYNC_TOKEN: [u8; 32] = [0x33_u8; 32];

struct Relay {
    app: Router,
    hub: Arc<QrSyncHub>,
}

fn relay_with(limits: SyncLimits, uploads_per_minute: u32) -> Relay {
    let hub = Arc::new(QrSyncHub::with_limits(Duration::from_secs(120), limits));
    let mut state = RelayAppState::new_in_memory();
    state.qr_hub = Arc::clone(&hub);
    state.rate_limiter = Arc::new(IpRateLimiter::new(10_000, Duration::from_secs(60)));
    state.upload_rate_limiter = Arc::new(IpRateLimiter::new(
        uploads_per_minute,
        Duration::from_secs(60),
    ));
    Relay {
        app: build_relay_router(state),
        hub,
    }
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Vec<u8>) {
    let response = app.clone().oneshot(request).await.expect("respuesta");
    let status = response.status();
    let body = to_bytes(response.into_body(), 64 * 1024 * 1024)
        .await
        .expect("cuerpo");
    (status, body.to_vec())
}

fn error_code(body: &[u8]) -> String {
    serde_json::from_slice::<ApiErrorBody>(body)
        .expect("cuerpo de error")
        .error
}

fn json_post(uri: &str, body: &impl serde::Serialize) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(body).expect("json")))
        .expect("petición")
}

fn approve_request(channel_id: &str, initial_blob: Option<&[u8]>) -> ApproveQrSessionRequest {
    ApproveQrSessionRequest {
        channel_id: channel_id.to_string(),
        revoke_token_hash_b64: encode_base64url(&blake3_256(&REVOKE_SECRET)),
        sync_token_hash_b64: encode_base64url(&blake3_256(&SYNC_TOKEN)),
        sealed_handshake_b64: encode_base64url(&vec![
            7_u8;
            XWING_CIPHERTEXT_BYTES
                + XCHACHA20_NONCE_BYTES
                + 16
        ]),
        initial_sync_blob_b64: initial_blob.map(encode_base64url),
    }
}

/// Crea una sesión QR y la aprueba registrando `channel_id`. Devuelve el estado de la aprobación.
async fn pair(
    app: &Router,
    channel_id: &str,
    initial_blob: Option<&[u8]>,
) -> (StatusCode, Vec<u8>) {
    let (status, body) = send(
        app,
        json_post(
            "/v1/qr/session",
            &CreateQrSessionRequest {
                session_id: None,
                xwing_pubkey_b64: encode_base64url(&vec![3_u8; XWING_PUBLIC_KEY_BYTES]),
            },
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let session: CreateQrSessionResponse = serde_json::from_slice(&body).expect("sesión");
    send(
        app,
        json_post(
            &format!("/v1/qr/session/{}/approve", session.session_id),
            &approve_request(channel_id, initial_blob),
        ),
    )
    .await
}

/// Envía un bloque con el token del canal, como haría uno de sus dos extremos.
async fn post_delta(app: &Router, channel_id: &str, size: usize) -> (StatusCode, Vec<u8>) {
    post_delta_with_token(app, channel_id, size, Some(&encode_base64url(&SYNC_TOKEN))).await
}

/// Envía un bloque con la cabecera `X-Sync-Token` indicada, o sin ella si es `None`.
async fn post_delta_with_token(
    app: &Router,
    channel_id: &str,
    size: usize,
    token: Option<&str>,
) -> (StatusCode, Vec<u8>) {
    let mut builder = Request::builder()
        .method("POST")
        .uri(format!("/v1/sync/{channel_id}"))
        .header("content-type", "application/octet-stream");
    if let Some(token) = token {
        builder = builder.header("x-sync-token", token);
    }
    send(
        app,
        builder
            .body(Body::from(vec![0x5a_u8; size]))
            .expect("petición"),
    )
    .await
}

/// Lista los bloques con el token del canal, como haría uno de sus dos extremos.
async fn list_deltas(app: &Router, channel_id: &str) -> (StatusCode, Vec<u8>) {
    list_deltas_with_token(app, channel_id, Some(&encode_base64url(&SYNC_TOKEN))).await
}

/// Lista los bloques con la cabecera `X-Sync-Token` indicada, o sin ella si es `None`.
async fn list_deltas_with_token(
    app: &Router,
    channel_id: &str,
    token: Option<&str>,
) -> (StatusCode, Vec<u8>) {
    let mut builder = Request::builder()
        .method("GET")
        .uri(format!("/v1/sync/{channel_id}?after_seq=0"));
    if let Some(token) = token {
        builder = builder.header("x-sync-token", token);
    }
    send(app, builder.body(Body::empty()).expect("petición")).await
}

#[tokio::test]
async fn sync_hub_rejects_blobs_beyond_global_memory_budget() {
    let relay = relay_with(
        SyncLimits {
            max_total_bytes: 1024 * KIB,
            max_channel_bytes: 1024 * KIB,
            ..SyncLimits::default()
        },
        1_000,
    );
    assert_eq!(pair(&relay.app, "canal-a", None).await.0, StatusCode::OK);
    assert_eq!(pair(&relay.app, "canal-b", None).await.0, StatusCode::OK);

    assert_eq!(
        post_delta(&relay.app, "canal-a", 600 * KIB).await.0,
        StatusCode::CREATED
    );
    assert_eq!(relay.hub.stored_sync_bytes(), 600 * KIB);

    // El segundo canal no puede descartar bloques de otro: el blob no cabe y no se guarda.
    let (status, body) = post_delta(&relay.app, "canal-b", 600 * KIB).await;
    assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(error_code(&body), "sync_storage_full");
    assert_eq!(relay.hub.stored_sync_bytes(), 600 * KIB);

    // Un snapshot inicial que no cabe tampoco se guarda y el canal no se registra.
    let (status, body) = pair(&relay.app, "canal-c", Some(&vec![1_u8; 600 * KIB])).await;
    assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(error_code(&body), "sync_storage_full");
    assert_eq!(relay.hub.stored_sync_bytes(), 600 * KIB);
    assert_eq!(relay.hub.sync_channel_count(), 2);

    // Lo que sí cabe se sigue aceptando.
    assert_eq!(
        post_delta(&relay.app, "canal-b", 400 * KIB).await.0,
        StatusCode::CREATED
    );
    assert_eq!(relay.hub.stored_sync_bytes(), 1000 * KIB);
}

#[tokio::test]
async fn sync_channel_evicts_oldest_deltas_beyond_per_channel_bytes() {
    let relay = relay_with(
        SyncLimits {
            max_channel_bytes: 1_000,
            ..SyncLimits::default()
        },
        1_000,
    );
    assert_eq!(pair(&relay.app, "canal-a", None).await.0, StatusCode::OK);

    for _ in 0..3 {
        assert_eq!(
            post_delta(&relay.app, "canal-a", 400).await.0,
            StatusCode::CREATED
        );
    }
    // 3 × 400 bytes superan los 1.000 del canal: el primer bloque se ha descartado.
    let (status, body) = list_deltas(&relay.app, "canal-a").await;
    assert_eq!(status, StatusCode::OK);
    let listed: ListSyncDeltasResponse = serde_json::from_slice(&body).expect("lista");
    assert_eq!(listed.latest_seq, 3);
    assert_eq!(
        listed.deltas.iter().map(|d| d.seq).collect::<Vec<_>>(),
        [2, 3]
    );
    assert_eq!(relay.hub.stored_sync_bytes(), 800);

    // Un blob mayor que el tope del canal no se puede guardar ni descartando todo lo anterior.
    let (status, body) = post_delta(&relay.app, "canal-a", 1_001).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(error_code(&body), "delta_too_large");
    assert_eq!(relay.hub.stored_sync_bytes(), 800);
}

#[tokio::test]
async fn sync_channel_keeps_at_most_64_deltas() {
    let relay = relay_with(SyncLimits::default(), 1_000);
    assert_eq!(pair(&relay.app, "canal-a", None).await.0, StatusCode::OK);

    for _ in 0..70 {
        assert_eq!(
            post_delta(&relay.app, "canal-a", 64).await.0,
            StatusCode::CREATED
        );
    }
    let (_, body) = list_deltas(&relay.app, "canal-a").await;
    let listed: ListSyncDeltasResponse = serde_json::from_slice(&body).expect("lista");
    assert_eq!(listed.deltas.len(), 64);
    assert_eq!(listed.deltas.first().map(|d| d.seq), Some(7));
    assert_eq!(listed.latest_seq, 70);
    assert_eq!(relay.hub.stored_sync_bytes(), 64 * 64);
}

#[tokio::test]
async fn sync_channel_limit_is_enforced() {
    let relay = relay_with(
        SyncLimits {
            max_channels: 2,
            idle_ttl: Duration::from_secs(60),
            ..SyncLimits::default()
        },
        1_000,
    );
    assert_eq!(pair(&relay.app, "canal-a", None).await.0, StatusCode::OK);
    assert_eq!(pair(&relay.app, "canal-b", None).await.0, StatusCode::OK);

    let (status, body) = pair(&relay.app, "canal-c", None).await;
    assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(error_code(&body), "sync_channel_limit_reached");
    assert_eq!(relay.hub.sync_channel_count(), 2);
}

#[tokio::test]
async fn idle_and_revoked_sync_channels_are_purged() {
    let relay = relay_with(
        SyncLimits {
            idle_ttl: Duration::from_secs(60),
            revoked_ttl: Duration::from_secs(10),
            ..SyncLimits::default()
        },
        1_000,
    );
    assert_eq!(
        pair(&relay.app, "canal-activo", Some(&[4_u8; 100])).await.0,
        StatusCode::OK
    );
    assert_eq!(
        pair(&relay.app, "canal-revocado", Some(&[4_u8; 200]))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(relay.hub.stored_sync_bytes(), 300);

    // La revocación libera los bloques en el momento y el canal responde 410 hasta que se purga.
    let (status, _) = send(
        &relay.app,
        Request::builder()
            .method("DELETE")
            .uri("/v1/sync/canal-revocado")
            .header("x-revoke-secret", encode_base64url(&REVOKE_SECRET))
            .body(Body::empty())
            .expect("petición"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(relay.hub.stored_sync_bytes(), 100);
    assert_eq!(
        list_deltas(&relay.app, "canal-revocado").await.0,
        StatusCode::GONE
    );

    let now = Instant::now();
    assert_eq!(relay.hub.purge_sync_channels(now), 0);
    assert_eq!(relay.hub.sync_channel_count(), 2);

    // Pasado el plazo de los revocados, ese canal deja de existir.
    assert_eq!(
        relay.hub.purge_sync_channels(now + Duration::from_secs(11)),
        1
    );
    assert_eq!(
        list_deltas(&relay.app, "canal-revocado").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(relay.hub.stored_sync_bytes(), 100);

    // Pasado el plazo de inactividad, el canal activo se elimina y sus bytes se descuentan.
    assert_eq!(
        relay.hub.purge_sync_channels(now + Duration::from_secs(61)),
        1
    );
    assert_eq!(relay.hub.sync_channel_count(), 0);
    assert_eq!(relay.hub.stored_sync_bytes(), 0);
    assert_eq!(
        list_deltas(&relay.app, "canal-activo").await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn sync_and_approve_posts_count_against_upload_rate_limit() {
    let relay = relay_with(SyncLimits::default(), 3);

    // Dos aprobaciones y un delta consumen las tres subidas del minuto, sea cual sea su resultado.
    for session in ["no-existe-1", "no-existe-2"] {
        let (status, _) = send(
            &relay.app,
            json_post(
                &format!("/v1/qr/session/{session}/approve"),
                &approve_request("canal-x", None),
            ),
        )
        .await;
        assert_ne!(status, StatusCode::TOO_MANY_REQUESTS);
    }
    assert_ne!(
        post_delta(&relay.app, "canal-x", 64).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );

    let (status, body) = post_delta(&relay.app, "canal-x", 64).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(error_code(&body), "upload_rate_limit_exceeded");
    let (status, body) = send(
        &relay.app,
        json_post(
            "/v1/qr/session/no-existe-3/approve",
            &approve_request("canal-y", None),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(error_code(&body), "upload_rate_limit_exceeded");
}

/// Aprueba una sesión QR que no existe. Devuelve el estado y el código de error.
async fn approve_unknown_session(
    app: &Router,
    channel_id: &str,
    initial_blob: Option<&[u8]>,
) -> (StatusCode, String) {
    let (status, body) = send(
        app,
        json_post(
            "/v1/qr/session/sesion-que-no-existe/approve",
            &approve_request(channel_id, initial_blob),
        ),
    )
    .await;
    (status, error_code(&body))
}

async fn channel_state(app: &Router, channel_id: &str) -> (u64, usize) {
    let (status, body) = list_deltas(app, channel_id).await;
    assert_eq!(status, StatusCode::OK);
    let listed: ListSyncDeltasResponse = serde_json::from_slice(&body).expect("lista de deltas");
    (listed.latest_seq, listed.deltas.len())
}

#[tokio::test]
async fn approve_on_unknown_session_does_not_create_channel() {
    let relay = relay_with(SyncLimits::default(), 1_000);

    let (status, code) =
        approve_unknown_session(&relay.app, "canal-sin-sesion", Some(&[4_u8; 4096])).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(code, "qr_session_not_found_or_expired");

    assert_eq!(
        list_deltas(&relay.app, "canal-sin-sesion").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(relay.hub.sync_channel_count(), 0);
    assert_eq!(relay.hub.stored_sync_bytes(), 0);
}

#[tokio::test]
async fn approve_never_replaces_existing_channel() {
    let relay = relay_with(SyncLimits::default(), 1_000);
    assert_eq!(
        pair(&relay.app, "canal-familia", Some(&[4_u8; 100]))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        post_delta(&relay.app, "canal-familia", 200).await.0,
        StatusCode::CREATED
    );
    assert_eq!(channel_state(&relay.app, "canal-familia").await, (2, 2));
    assert_eq!(relay.hub.stored_sync_bytes(), 300);

    // Una aprobación con el mismo `channel_id` para una sesión que no existe no toca el canal.
    let (status, _) = approve_unknown_session(&relay.app, "canal-familia", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(channel_state(&relay.app, "canal-familia").await, (2, 2));

    // Con una sesión válida recibe `409` y el canal conserva la cola, la secuencia y el hash de
    // revocación.
    let (status, body) = pair(&relay.app, "canal-familia", Some(&[9_u8; 50])).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error_code(&body), "channel_already_exists");
    assert_eq!(channel_state(&relay.app, "canal-familia").await, (2, 2));
    assert_eq!(relay.hub.stored_sync_bytes(), 300);
    assert_eq!(relay.hub.sync_channel_count(), 1);

    let (status, _) = send(
        &relay.app,
        Request::builder()
            .method("DELETE")
            .uri("/v1/sync/canal-familia")
            .header("x-revoke-secret", encode_base64url(&REVOKE_SECRET))
            .body(Body::empty())
            .expect("petición"),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "el secreto original sigue revocando"
    );
}

#[tokio::test]
async fn rejected_approve_leaves_the_qr_session_usable() {
    let relay = relay_with(SyncLimits::default(), 1_000);
    assert_eq!(
        pair(&relay.app, "canal-ocupado", None).await.0,
        StatusCode::OK
    );

    let (status, body) = send(
        &relay.app,
        json_post(
            "/v1/qr/session",
            &CreateQrSessionRequest {
                session_id: None,
                xwing_pubkey_b64: encode_base64url(&vec![3_u8; XWING_PUBLIC_KEY_BYTES]),
            },
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let session: CreateQrSessionResponse = serde_json::from_slice(&body).expect("sesión");
    let approve_uri = format!("/v1/qr/session/{}/approve", session.session_id);

    // El `409` por canal repetido no consume la sesión: el móvil puede aprobar con otro canal.
    let (status, _) = send(
        &relay.app,
        json_post(&approve_uri, &approve_request("canal-ocupado", None)),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = send(
        &relay.app,
        json_post(&approve_uri, &approve_request("canal-libre", None)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Una sesión ya aprobada no registra más canales.
    let (status, body) = send(
        &relay.app,
        json_post(&approve_uri, &approve_request("canal-extra", None)),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error_code(&body), "qr_session_already_paired");
    assert_eq!(
        list_deltas(&relay.app, "canal-extra").await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn revoked_channel_stays_revoked_after_second_approve() {
    let relay = relay_with(SyncLimits::default(), 1_000);
    assert_eq!(
        pair(&relay.app, "canal-revocado", Some(&[4_u8; 100]))
            .await
            .0,
        StatusCode::OK
    );
    let (status, _) = send(
        &relay.app,
        Request::builder()
            .method("DELETE")
            .uri("/v1/sync/canal-revocado")
            .header("x-revoke-secret", encode_base64url(&REVOKE_SECRET))
            .body(Body::empty())
            .expect("petición"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        post_delta(&relay.app, "canal-revocado", 100).await.0,
        StatusCode::GONE
    );

    let (status, _) = approve_unknown_session(&relay.app, "canal-revocado", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body) = pair(&relay.app, "canal-revocado", Some(&[9_u8; 50])).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error_code(&body), "channel_already_exists");

    assert_eq!(
        post_delta(&relay.app, "canal-revocado", 100).await.0,
        StatusCode::GONE
    );
    assert_eq!(
        list_deltas(&relay.app, "canal-revocado").await.0,
        StatusCode::GONE
    );
}

// ---------------------------------------------------------------------------
// Token de canal (`X-Sync-Token`)
// ---------------------------------------------------------------------------

/// Sin el token del canal, o con otro valor, `POST /v1/sync/{channel_id}` responde 403 y la cola
/// no cambia: quien solo conoce el identificador no puede expulsar los bloques legítimos.
#[tokio::test]
async fn sync_post_without_channel_token_is_rejected() {
    let relay = relay_with(SyncLimits::default(), 10_000);
    let (status, _) = pair(&relay.app, "canal-token", Some(&[b'L'; 64])).await;
    assert_eq!(status, StatusCode::OK);
    let bytes_before = relay.hub.stored_sync_bytes();

    // 64 envíos sin cabecera: los que bastaban para vaciar la cola cuando no se pedía el token.
    for _ in 0..64 {
        let (status, body) = post_delta_with_token(&relay.app, "canal-token", 64, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(error_code(&body), "missing_sync_token");
    }

    // Otro token, un valor que no es base64url y el propio hash que guarda el servidor.
    let other_token = encode_base64url(&[0x44_u8; 32]);
    let stored_hash = encode_base64url(&blake3_256(&SYNC_TOKEN));
    for token in [
        other_token.as_str(),
        "no-es-base64url!",
        stored_hash.as_str(),
    ] {
        let (status, body) =
            post_delta_with_token(&relay.app, "canal-token", 64, Some(token)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{token}");
        assert_eq!(error_code(&body), "invalid_sync_token", "{token}");
    }
    assert_eq!(relay.hub.stored_sync_bytes(), bytes_before);

    let (status, body) = list_deltas(&relay.app, "canal-token").await;
    assert_eq!(status, StatusCode::OK);
    let listed: ListSyncDeltasResponse = serde_json::from_slice(&body).expect("lista");
    assert_eq!(listed.latest_seq, 1);
    assert_eq!(
        listed.deltas.iter().map(|d| d.seq).collect::<Vec<_>>(),
        vec![1],
        "el bloque legítimo sigue en la cola"
    );

    // Con el token del canal el envío se acepta.
    let (status, _) = post_delta(&relay.app, "canal-token", 64).await;
    assert_eq!(status, StatusCode::CREATED);
}

/// `GET /v1/sync/{channel_id}` no entrega bloques, ni su número ni sus fechas, sin el token.
#[tokio::test]
async fn sync_get_without_channel_token_is_rejected() {
    let relay = relay_with(SyncLimits::default(), 10_000);
    let (status, _) = pair(&relay.app, "canal-token", Some(&[b'L'; 64])).await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = list_deltas_with_token(&relay.app, "canal-token", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(error_code(&body), "missing_sync_token");
    assert!(!String::from_utf8_lossy(&body).contains("blob_b64"));

    let other_token = encode_base64url(&[0x44_u8; 32]);
    let (status, body) =
        list_deltas_with_token(&relay.app, "canal-token", Some(&other_token)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(error_code(&body), "invalid_sync_token");
    assert!(!String::from_utf8_lossy(&body).contains("blob_b64"));

    // Un canal revocado tampoco dice que lo está a quien no presenta el token.
    assert_eq!(
        pair(&relay.app, "canal-anulado", None).await.0,
        StatusCode::OK
    );
    let (status, _) = send(
        &relay.app,
        Request::builder()
            .method("DELETE")
            .uri("/v1/sync/canal-anulado")
            .header("x-revoke-secret", encode_base64url(&REVOKE_SECRET))
            .body(Body::empty())
            .expect("petición"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = list_deltas_with_token(&relay.app, "canal-anulado", Some(&other_token)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        list_deltas(&relay.app, "canal-anulado").await.0,
        StatusCode::GONE
    );

    let (status, body) = list_deltas(&relay.app, "canal-token").await;
    assert_eq!(status, StatusCode::OK);
    let listed: ListSyncDeltasResponse = serde_json::from_slice(&body).expect("lista");
    assert_eq!(listed.deltas.len(), 1);
}

/// La aprobación tiene que traer el hash del token de canal con su tamaño; si no, no crea el canal.
#[tokio::test]
async fn approval_requires_a_valid_sync_token_hash() {
    let relay = relay_with(SyncLimits::default(), 10_000);
    for (hash, expected_code) in [
        ("no es base64url!".to_string(), "invalid_sync_token_hash"),
        (
            encode_base64url(&[1_u8; 16]),
            "invalid_sync_token_hash_size",
        ),
    ] {
        let (status, body) = send(
            &relay.app,
            json_post(
                "/v1/qr/session",
                &CreateQrSessionRequest {
                    session_id: None,
                    xwing_pubkey_b64: encode_base64url(&vec![3_u8; XWING_PUBLIC_KEY_BYTES]),
                },
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let session: CreateQrSessionResponse = serde_json::from_slice(&body).expect("sesión");

        let mut request = approve_request("canal-sin-hash", None);
        request.sync_token_hash_b64 = hash;
        let (status, body) = send(
            &relay.app,
            json_post(
                &format!("/v1/qr/session/{}/approve", session.session_id),
                &request,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(error_code(&body), expected_code);
    }
    assert_eq!(relay.hub.sync_channel_count(), 0);
}

// ---------------------------------------------------------------------------
// Prueba de la revocación para el navegador
// ---------------------------------------------------------------------------

/// Tras una revocación con el secreto correcto, `GET` y `POST` al canal responden 410 con ese
/// secreto en el cuerpo. Antes de la revocación ninguna respuesta lo contiene.
#[tokio::test]
async fn revoked_channel_returns_revoke_secret_in_410_body() {
    let relay = relay_with(SyncLimits::default(), 10_000);
    let secret_b64 = encode_base64url(&REVOKE_SECRET);
    let (status, body) = pair(&relay.app, "canal-prueba", Some(&[b'L'; 64])).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!String::from_utf8_lossy(&body).contains(&secret_b64));

    // Antes de revocar: lecturas, escrituras y una revocación fallida no devuelven el secreto.
    let (status, body) = list_deltas(&relay.app, "canal-prueba").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!String::from_utf8_lossy(&body).contains(&secret_b64));
    let (status, body) = post_delta(&relay.app, "canal-prueba", 64).await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(!String::from_utf8_lossy(&body).contains(&secret_b64));
    let (status, body) = send(
        &relay.app,
        Request::builder()
            .method("DELETE")
            .uri("/v1/sync/canal-prueba")
            .header("x-revoke-secret", encode_base64url(&[1_u8; 32]))
            .body(Body::empty())
            .expect("petición"),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(!String::from_utf8_lossy(&body).contains(&secret_b64));
    assert_eq!(
        list_deltas(&relay.app, "canal-prueba").await.0,
        StatusCode::OK,
        "una revocación con otro secreto no revoca el canal"
    );

    let (status, body) = send(
        &relay.app,
        Request::builder()
            .method("DELETE")
            .uri("/v1/sync/canal-prueba")
            .header("x-revoke-secret", &secret_b64)
            .body(Body::empty())
            .expect("petición"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!String::from_utf8_lossy(&body).contains(&secret_b64));

    for (status, body) in [
        list_deltas(&relay.app, "canal-prueba").await,
        post_delta(&relay.app, "canal-prueba", 64).await,
    ] {
        assert_eq!(status, StatusCode::GONE);
        let gone: ChannelRevokedBody = serde_json::from_slice(&body).expect("cuerpo 410");
        assert_eq!(gone.error, "channel_revoked");
        assert_eq!(gone.revoke_secret_b64.as_deref(), Some(secret_b64.as_str()));
    }

    // Sin el token del canal no hay 410 ni secreto.
    let other_token = encode_base64url(&[0x44_u8; 32]);
    for (status, body) in [
        list_deltas_with_token(&relay.app, "canal-prueba", Some(&other_token)).await,
        list_deltas_with_token(&relay.app, "canal-prueba", None).await,
        post_delta_with_token(&relay.app, "canal-prueba", 64, Some(&other_token)).await,
    ] {
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(!String::from_utf8_lossy(&body).contains(&secret_b64));
    }
}
