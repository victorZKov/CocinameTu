#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

pub mod print;
pub mod qr_sync;
pub mod storage;
pub mod web_static;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use recetario_crypto::{
    decode_base64url, XCHACHA20_NONCE_BYTES, XWING_CIPHERTEXT_BYTES, XWING_PUBLIC_KEY_BYTES,
};
use recetario_domain::new_uuid_v7;
use serde::{Deserialize, Serialize};

pub use print::{
    LocalEstimatorPrintProvider, PrintCheckoutRequest, PrintCheckoutResponse, PrintProvider,
    PrintProviderError, PrintQuoteRequest, PrintQuoteResponse,
};
pub use qr_sync::{
    ApproveQrSessionRequest, ApproveQrSessionResponse, CreateQrSessionRequest,
    CreateQrSessionResponse, ListSyncDeltasResponse, PostSyncDeltaResponse, QrPairedNotification,
    QrSyncHub, RevokeSyncChannelResponse, SyncDeltaWire, DEFAULT_QR_SESSION_TTL_SECONDS,
};
pub use storage::{
    current_unix_seconds, BlindStorage, FilesystemBlindStorage, InMemoryBlindStorage,
    MailboxItemWire, S3R2BlindStorage, StorageError, StoredMailboxItem, StoredShareBlob,
};

/// Límite máximo por blob cifrado según `SPEC.md` §7 (5 MiB).
pub const MAX_ENCRYPTED_BLOB_BYTES: usize = 5 * 1024 * 1024;
pub const DEFAULT_SHARE_TTL_SECONDS: i64 = 30 * 86_400;
pub const MAX_SHARE_TTL_SECONDS: i64 = 90 * 86_400;

/// Limitador de tasa en memoria por clave/IP (ventana fija ligera sin dependencias externas).
pub struct IpRateLimiter {
    max_requests: u32,
    window: Duration,
    buckets: Mutex<HashMap<String, (Instant, u32)>>,
}

impl IpRateLimiter {
    pub fn new(max_requests: u32, window: Duration) -> Self {
        Self {
            max_requests,
            window,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    pub fn check_allowed(&self, client_key: &str) -> bool {
        let Ok(mut guard) = self.buckets.lock() else {
            return false;
        };
        let now = Instant::now();
        let entry = guard.entry(client_key.to_string()).or_insert((now, 0));
        if now.duration_since(entry.0) >= self.window {
            *entry = (now, 1);
            true
        } else if entry.1 < self.max_requests {
            entry.1 += 1;
            true
        } else {
            false
        }
    }
}

/// Estado compartido del micro-servidor ciego ("Dumb Relay", 0 IA, 0 lectura de recetas en claro).
#[derive(Clone)]
pub struct RelayAppState {
    pub storage: Arc<dyn BlindStorage>,
    pub print_provider: Arc<dyn PrintProvider>,
    pub rate_limiter: Arc<IpRateLimiter>,
    pub max_blob_bytes: usize,
    pub qr_hub: Arc<QrSyncHub>,
    pub static_dir: Option<PathBuf>,
}

impl RelayAppState {
    pub fn new_in_memory() -> Self {
        Self {
            storage: Arc::new(InMemoryBlindStorage::new()),
            print_provider: Arc::new(LocalEstimatorPrintProvider),
            rate_limiter: Arc::new(IpRateLimiter::new(120, Duration::from_secs(60))),
            max_blob_bytes: MAX_ENCRYPTED_BLOB_BYTES,
            qr_hub: Arc::new(QrSyncHub::default()),
            static_dir: None,
        }
    }

    pub fn with_static_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.static_dir = dir;
        self
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ApiErrorBody {
    pub error: String,
    pub detail: String,
}

pub(crate) fn json_error(status: StatusCode, error: &str, detail: impl Into<String>) -> Response {
    let body = ApiErrorBody {
        error: error.to_string(),
        detail: detail.into(),
    };
    (status, Json(body)).into_response()
}

#[derive(Debug, Deserialize, Default)]
pub struct ShareUploadQuery {
    pub ttl_seconds: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ShareUploadResponse {
    pub id: String,
    pub size_bytes: usize,
    pub expires_at_unix: i64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct RegisterMailboxRequest {
    pub box_id: String,
    pub xwing_pubkey_b64: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct RegisterMailboxResponse {
    pub box_id: String,
    pub pubkey_bytes: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PostMailboxItemResponse {
    pub item_id: String,
    pub box_id: String,
    pub size_bytes: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ListMailboxItemsResponse {
    pub box_id: String,
    pub items: Vec<MailboxItemWire>,
}

/// Construye el `Router` completo del relay ciego en Axum (`SPEC.md` §7).
pub fn build_relay_router(state: RelayAppState) -> Router {
    let body_limit = state.max_blob_bytes.saturating_add(65_536);

    Router::new()
        .route("/healthz", get(handle_healthz))
        .route("/v1/web/logout", post(web_static::handle_web_logout))
        .route("/v1/share", post(handle_post_share))
        .route("/v1/share/{id}", get(handle_get_share))
        .route("/v1/mailbox", post(handle_register_mailbox))
        .route(
            "/v1/mailbox/{box_id}/pubkey",
            get(handle_get_mailbox_pubkey),
        )
        .route(
            "/v1/mailbox/{box_id}/items",
            post(handle_post_mailbox_item).get(handle_list_mailbox_items),
        )
        .route("/v1/qr/session", post(qr_sync::handle_create_qr_session))
        .route(
            "/v1/qr/session/{id}/pubkey",
            get(qr_sync::handle_get_qr_session_pubkey),
        )
        .route(
            "/v1/qr/session/{id}/approve",
            post(qr_sync::handle_approve_qr_session),
        )
        .route(
            "/v1/qr/session/{id}/stream",
            get(qr_sync::handle_qr_session_stream),
        )
        .route(
            "/v1/sync/{channel_id}",
            post(qr_sync::handle_post_sync_delta)
                .get(qr_sync::handle_get_sync_deltas)
                .delete(qr_sync::handle_revoke_sync_channel),
        )
        .route("/v1/print/quote", post(handle_print_quote))
        .route("/v1/print/checkout", post(handle_print_checkout))
        .fallback(web_static::handle_static_or_spa_fallback)
        .layer(middleware::from_fn(web_static::security_headers_middleware))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            rate_limit_middleware,
        ))
        .layer(DefaultBodyLimit::max(body_limit))
        .with_state(state)
}

async fn rate_limit_middleware(
    State(state): State<RelayAppState>,
    headers: HeaderMap,
    request: axum::extract::Request,
    next: Next,
) -> Response {
    let client_ip = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("local");

    if !state.rate_limiter.check_allowed(client_ip) {
        return json_error(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limit_exceeded",
            "demasiadas peticiones desde esta dirección IP; reintenta en unos segundos",
        );
    }

    next.run(request).await
}

async fn handle_healthz() -> impl IntoResponse {
    Json(serde_json::json!({
        "status": "ok",
        "mode": "blind_pqc_relay",
        "cloud_ai": false
    }))
}

async fn handle_post_share(
    State(state): State<RelayAppState>,
    Query(query): Query<ShareUploadQuery>,
    body: Bytes,
) -> Response {
    // Un blob válido XChaCha20-Poly1305 contiene como mínimo nonce (24B) + tag (16B) + payload
    if body.len() < XCHACHA20_NONCE_BYTES + 16 + 16 {
        return json_error(
            StatusCode::BAD_REQUEST,
            "blob_too_small",
            "el blob cifrado es inferior al tamaño mínimo de un sobre XChaCha20-Poly1305",
        );
    }
    if body.len() > state.max_blob_bytes {
        return json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "blob_too_large",
            format!(
                "el blob supera el límite máximo de {} bytes",
                state.max_blob_bytes
            ),
        );
    }

    let ttl = query
        .ttl_seconds
        .unwrap_or(DEFAULT_SHARE_TTL_SECONDS)
        .clamp(60, MAX_SHARE_TTL_SECONDS);
    let expires_at_unix = current_unix_seconds().saturating_add(ttl);
    let share_id = new_uuid_v7();
    let size_bytes = body.len();

    let stored = StoredShareBlob {
        ciphertext: body.to_vec(),
        expires_at_unix,
    };

    match state.storage.put_share(&share_id, stored).await {
        Ok(()) => (
            StatusCode::CREATED,
            Json(ShareUploadResponse {
                id: share_id,
                size_bytes,
                expires_at_unix,
            }),
        )
            .into_response(),
        Err(err) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "storage_error",
            err.to_string(),
        ),
    }
}

async fn handle_get_share(
    State(state): State<RelayAppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if !is_safe_identifier(&id) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_id",
            "identificador inválido",
        );
    }

    match state.storage.get_share(&id, current_unix_seconds()).await {
        Ok(Some(bytes)) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/octet-stream"),
                (header::CACHE_CONTROL, "public, max-age=86400, immutable"),
            ],
            bytes,
        )
            .into_response(),
        Ok(None) => json_error(
            StatusCode::NOT_FOUND,
            "not_found",
            "recurso no encontrado o expirado",
        ),
        Err(err) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "storage_error",
            err.to_string(),
        ),
    }
}

async fn handle_register_mailbox(
    State(state): State<RelayAppState>,
    Json(req): Json<RegisterMailboxRequest>,
) -> Response {
    if !is_safe_identifier(&req.box_id) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_box_id",
            "box_id debe contener solo [a-zA-Z0-9_-] entre 3 y 64 caracteres",
        );
    }

    let Ok(pubkey) = decode_base64url(&req.xwing_pubkey_b64) else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_base64url",
            "xwing_pubkey_b64 no es base64url válido",
        );
    };

    if pubkey.len() != XWING_PUBLIC_KEY_BYTES {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_xwing_pubkey_size",
            format!(
                "la clave pública X-Wing debe medir exactamente {XWING_PUBLIC_KEY_BYTES} bytes (recibidos {})",
                pubkey.len()
            ),
        );
    }

    match state.storage.register_mailbox(&req.box_id, pubkey).await {
        Ok(()) => (
            StatusCode::CREATED,
            Json(RegisterMailboxResponse {
                box_id: req.box_id,
                pubkey_bytes: XWING_PUBLIC_KEY_BYTES,
            }),
        )
            .into_response(),
        Err(StorageError::MailboxAlreadyExists(id)) => json_error(
            StatusCode::CONFLICT,
            "mailbox_already_exists",
            format!("el buzón '{id}' ya existe con otra clave pública"),
        ),
        Err(err) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "storage_error",
            err.to_string(),
        ),
    }
}

async fn handle_get_mailbox_pubkey(
    State(state): State<RelayAppState>,
    AxumPath(box_id): AxumPath<String>,
) -> Response {
    if !is_safe_identifier(&box_id) {
        return json_error(StatusCode::BAD_REQUEST, "invalid_box_id", "box_id inválido");
    }

    match state.storage.get_mailbox_pubkey(&box_id).await {
        Ok(Some(pk_bytes)) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/octet-stream")],
            pk_bytes,
        )
            .into_response(),
        Ok(None) => json_error(
            StatusCode::NOT_FOUND,
            "mailbox_not_found",
            "buzón no encontrado",
        ),
        Err(err) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "storage_error",
            err.to_string(),
        ),
    }
}

async fn handle_post_mailbox_item(
    State(state): State<RelayAppState>,
    AxumPath(box_id): AxumPath<String>,
    body: Bytes,
) -> Response {
    if !is_safe_identifier(&box_id) {
        return json_error(StatusCode::BAD_REQUEST, "invalid_box_id", "box_id inválido");
    }
    let min_envelope = XWING_CIPHERTEXT_BYTES + XCHACHA20_NONCE_BYTES + 16;
    if body.len() < min_envelope {
        return json_error(
            StatusCode::BAD_REQUEST,
            "envelope_too_small",
            format!("el sobre X-Wing debe ocupar al menos {min_envelope} bytes"),
        );
    }
    if body.len() > state.max_blob_bytes {
        return json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "envelope_too_large",
            "el sobre supera el límite de 5 MiB",
        );
    }

    let item_id = new_uuid_v7();
    let size_bytes = body.len();
    let item = StoredMailboxItem {
        item_id: item_id.clone(),
        sealed_envelope: body.to_vec(),
        created_at_unix: current_unix_seconds(),
    };

    match state.storage.append_mailbox_item(&box_id, item).await {
        Ok(()) => (
            StatusCode::CREATED,
            Json(PostMailboxItemResponse {
                item_id,
                box_id,
                size_bytes,
            }),
        )
            .into_response(),
        Err(StorageError::MailboxNotFound(_)) => json_error(
            StatusCode::NOT_FOUND,
            "mailbox_not_found",
            "buzón no encontrado",
        ),
        Err(err) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "storage_error",
            err.to_string(),
        ),
    }
}

async fn handle_list_mailbox_items(
    State(state): State<RelayAppState>,
    AxumPath(box_id): AxumPath<String>,
) -> Response {
    if !is_safe_identifier(&box_id) {
        return json_error(StatusCode::BAD_REQUEST, "invalid_box_id", "box_id inválido");
    }

    match state.storage.list_mailbox_items(&box_id).await {
        Ok(items) => {
            let wire: Vec<MailboxItemWire> = items.iter().map(MailboxItemWire::from).collect();
            (
                StatusCode::OK,
                Json(ListMailboxItemsResponse {
                    box_id,
                    items: wire,
                }),
            )
                .into_response()
        }
        Err(StorageError::MailboxNotFound(_)) => json_error(
            StatusCode::NOT_FOUND,
            "mailbox_not_found",
            "buzón no encontrado",
        ),
        Err(err) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "storage_error",
            err.to_string(),
        ),
    }
}

async fn handle_print_quote(
    State(state): State<RelayAppState>,
    Json(req): Json<PrintQuoteRequest>,
) -> Response {
    match state.print_provider.quote(&req) {
        Ok(quote) => (StatusCode::OK, Json(quote)).into_response(),
        Err(PrintProviderError::InvalidSpec(msg)) => {
            json_error(StatusCode::BAD_REQUEST, "invalid_print_spec", msg)
        }
        Err(PrintProviderError::Upstream(msg)) => {
            json_error(StatusCode::BAD_GATEWAY, "print_provider_error", msg)
        }
    }
}

async fn handle_print_checkout(
    State(state): State<RelayAppState>,
    Json(req): Json<PrintCheckoutRequest>,
) -> Response {
    match state.print_provider.create_checkout(&req) {
        Ok(checkout) => (StatusCode::CREATED, Json(checkout)).into_response(),
        Err(PrintProviderError::InvalidSpec(msg)) => {
            json_error(StatusCode::BAD_REQUEST, "invalid_checkout_spec", msg)
        }
        Err(PrintProviderError::Upstream(msg)) => {
            json_error(StatusCode::BAD_GATEWAY, "print_provider_error", msg)
        }
    }
}

pub(crate) fn is_safe_identifier(s: &str) -> bool {
    let len = s.len();
    (3..=64).contains(&len)
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}
