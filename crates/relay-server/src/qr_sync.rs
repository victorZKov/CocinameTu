use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::stream;
use recetario_crypto::{
    decode_base64url, encode_base64url, verify_revoke_secret, BLAKE3_HASH_BYTES,
    XCHACHA20_NONCE_BYTES, XWING_CIPHERTEXT_BYTES, XWING_PUBLIC_KEY_BYTES,
};
use recetario_domain::new_uuid_v7;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::{current_unix_seconds, is_safe_identifier, json_error, RelayAppState};

/// TTL estricto por defecto para sesiones QR efímeras en memoria (`120` segundos, `SPEC.md` §10).
pub const DEFAULT_QR_SESSION_TTL_SECONDS: u64 = 120;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QrPairedNotification {
    pub session_id: String,
    pub channel_id: String,
    pub sealed_handshake_b64: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum QrSessionLifecycle {
    Pending,
    Paired(QrPairedNotification),
}

struct EphemeralQrEntry {
    xwing_pubkey: Option<Vec<u8>>,
    expires_at: Instant,
    tx: watch::Sender<QrSessionLifecycle>,
}

#[derive(Debug, Clone)]
struct StoredSyncDelta {
    seq: u64,
    opaque_blob: Vec<u8>,
    created_at_unix: i64,
}

struct SyncChannelEntry {
    revoke_token_hash_b64: String,
    revoked: bool,
    next_seq: u64,
    deltas: Vec<StoredSyncDelta>,
}

/// Coordinador en memoria de sesiones QR efímeras (`TTL = 120s`) y canales de sincronización diferencial opacos.
pub struct QrSyncHub {
    qr_ttl: Duration,
    sessions: Mutex<HashMap<String, EphemeralQrEntry>>,
    channels: Mutex<HashMap<String, SyncChannelEntry>>,
}

impl Default for QrSyncHub {
    fn default() -> Self {
        Self::new(Duration::from_secs(DEFAULT_QR_SESSION_TTL_SECONDS))
    }
}

impl QrSyncHub {
    pub fn new(qr_ttl: Duration) -> Self {
        Self {
            qr_ttl,
            sessions: Mutex::new(HashMap::new()),
            channels: Mutex::new(HashMap::new()),
        }
    }

    pub const fn ttl_seconds(&self) -> u64 {
        self.qr_ttl.as_secs()
    }

    fn purge_expired(map: &mut HashMap<String, EphemeralQrEntry>) {
        let now = Instant::now();
        map.retain(|_, v| v.expires_at > now);
    }

    /// Método auxiliar exclusivo de tests para simular un servidor malicioso que sustituye `pk_web` (ataque MITM).
    pub fn force_replace_qr_pubkey_for_test(
        &self,
        session_id: &str,
        tampered_pubkey: Vec<u8>,
    ) -> Result<(), String> {
        let mut guard = self
            .sessions
            .lock()
            .map_err(|_| "lock poisoned".to_string())?;
        let entry = guard
            .get_mut(session_id)
            .ok_or_else(|| format!("sesión QR no encontrada: {session_id}"))?;
        entry.xwing_pubkey = Some(tampered_pubkey);
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CreateQrSessionRequest {
    pub session_id: Option<String>,
    pub xwing_pubkey_b64: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CreateQrSessionResponse {
    pub session_id: String,
    pub ttl_seconds: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ApproveQrSessionRequest {
    pub channel_id: String,
    pub revoke_token_hash_b64: String,
    pub sealed_handshake_b64: String,
    pub initial_sync_blob_b64: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ApproveQrSessionResponse {
    pub session_id: String,
    pub channel_id: String,
    pub initial_seq: Option<u64>,
}

#[derive(Debug, Deserialize, Default)]
pub struct SyncFetchQuery {
    pub after_seq: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SyncDeltaWire {
    pub seq: u64,
    pub blob_b64: String,
    pub created_at_unix: i64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ListSyncDeltasResponse {
    pub channel_id: String,
    pub latest_seq: u64,
    pub deltas: Vec<SyncDeltaWire>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PostSyncDeltaResponse {
    pub channel_id: String,
    pub seq: u64,
    pub size_bytes: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct RevokeSyncChannelResponse {
    pub channel_id: String,
    pub revoked: bool,
}

/// `POST /v1/qr/session` — Registra `pk_web` (`1.216` B) en memoria con `TTL` estricto de 120s.
pub async fn handle_create_qr_session(
    State(state): State<RelayAppState>,
    Json(req): Json<CreateQrSessionRequest>,
) -> Response {
    let session_id = match req.session_id {
        Some(ref s) if !s.trim().is_empty() => {
            if !is_safe_identifier(s) {
                return json_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_session_id",
                    "session_id inválido",
                );
            }
            s.clone()
        }
        _ => new_uuid_v7(),
    };

    let Ok(pubkey) = decode_base64url(&req.xwing_pubkey_b64) else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_base64url",
            "xwing_pubkey_b64 inválido",
        );
    };
    if pubkey.len() != XWING_PUBLIC_KEY_BYTES {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_xwing_pubkey_size",
            format!(
                "pk_web debe medir {XWING_PUBLIC_KEY_BYTES} bytes (recibidos {})",
                pubkey.len()
            ),
        );
    }

    let Ok(mut guard) = state.qr_hub.sessions.lock() else {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "lock_error",
            "error interno en almacén QR",
        );
    };
    QrSyncHub::purge_expired(&mut guard);

    let (tx, _rx) = watch::channel(QrSessionLifecycle::Pending);
    let expires_at = Instant::now() + state.qr_hub.qr_ttl;
    guard.insert(
        session_id.clone(),
        EphemeralQrEntry {
            xwing_pubkey: Some(pubkey),
            expires_at,
            tx,
        },
    );

    (
        StatusCode::CREATED,
        Json(CreateQrSessionResponse {
            session_id,
            ttl_seconds: state.qr_hub.ttl_seconds(),
        }),
    )
        .into_response()
}

/// `GET /v1/qr/session/{id}/pubkey` — Entrega los `1.216` bytes de `pk_web` al móvil que escaneó el QR.
pub async fn handle_get_qr_session_pubkey(
    State(state): State<RelayAppState>,
    AxumPath(session_id): AxumPath<String>,
) -> Response {
    if !is_safe_identifier(&session_id) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_session_id",
            "session_id inválido",
        );
    }
    let Ok(mut guard) = state.qr_hub.sessions.lock() else {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "lock_error",
            "error interno",
        );
    };
    QrSyncHub::purge_expired(&mut guard);

    let Some(entry) = guard.get(&session_id) else {
        return json_error(
            StatusCode::NOT_FOUND,
            "qr_session_not_found_or_expired",
            "sesión QR no encontrada o expirada (TTL 120s)",
        );
    };
    let Some(ref pk) = entry.xwing_pubkey else {
        return json_error(
            StatusCode::GONE,
            "qr_session_already_paired",
            "esta sesión QR ya fue consumida",
        );
    };

    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/octet-stream")],
        pk.clone(),
    )
        .into_response()
}

/// `POST /v1/qr/session/{id}/approve` — Recibe del móvil el sobre `X-Wing` firmado y el snapshot inicial opaco.
pub async fn handle_approve_qr_session(
    State(state): State<RelayAppState>,
    AxumPath(session_id): AxumPath<String>,
    Json(req): Json<ApproveQrSessionRequest>,
) -> Response {
    if !is_safe_identifier(&session_id) || !is_safe_identifier(&req.channel_id) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_identifier",
            "session_id o channel_id inválido",
        );
    }

    let Ok(revoke_hash_raw) = decode_base64url(&req.revoke_token_hash_b64) else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_revoke_hash",
            "revoke_token_hash_b64 inválido",
        );
    };
    if revoke_hash_raw.len() != BLAKE3_HASH_BYTES {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_revoke_hash_size",
            "revoke_token_hash debe medir 32 bytes",
        );
    }

    let Ok(handshake_bytes) = decode_base64url(&req.sealed_handshake_b64) else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_handshake_b64",
            "sealed_handshake_b64 inválido",
        );
    };
    if handshake_bytes.len() < XWING_CIPHERTEXT_BYTES + XCHACHA20_NONCE_BYTES + 16 {
        return json_error(
            StatusCode::BAD_REQUEST,
            "handshake_too_small",
            "el sobre X-Wing del handshake es demasiado corto",
        );
    }

    let mut initial_blob_opt: Option<Vec<u8>> = None;
    if let Some(ref blob_b64) = req.initial_sync_blob_b64 {
        let Ok(raw_blob) = decode_base64url(blob_b64) else {
            return json_error(
                StatusCode::BAD_REQUEST,
                "invalid_sync_blob_b64",
                "initial_sync_blob_b64 inválido",
            );
        };
        if raw_blob.len() < XCHACHA20_NONCE_BYTES + 16 || raw_blob.len() > state.max_blob_bytes {
            return json_error(
                StatusCode::BAD_REQUEST,
                "invalid_sync_blob_size",
                "tamaño de snapshot cifrado fuera de límites",
            );
        }
        initial_blob_opt = Some(raw_blob);
    }

    // 1. Registrar canal de sincronización y snapshot inicial opaco
    let initial_seq = {
        let Ok(mut ch_guard) = state.qr_hub.channels.lock() else {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "lock_error",
                "error interno",
            );
        };
        let mut deltas = Vec::new();
        let mut next_seq = 1_u64;
        let mut out_seq = None;
        if let Some(blob) = initial_blob_opt {
            deltas.push(StoredSyncDelta {
                seq: 1,
                opaque_blob: blob,
                created_at_unix: current_unix_seconds(),
            });
            next_seq = 2;
            out_seq = Some(1);
        }
        ch_guard.insert(
            req.channel_id.clone(),
            SyncChannelEntry {
                revoke_token_hash_b64: req.revoke_token_hash_b64,
                revoked: false,
                next_seq,
                deltas,
            },
        );
        out_seq
    };

    // 2. Notificar en tiempo real al navegador suscrito en /stream y limpiar pk_web de un solo uso
    {
        let Ok(mut s_guard) = state.qr_hub.sessions.lock() else {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "lock_error",
                "error interno",
            );
        };
        QrSyncHub::purge_expired(&mut s_guard);
        let Some(entry) = s_guard.get_mut(&session_id) else {
            return json_error(
                StatusCode::NOT_FOUND,
                "qr_session_not_found_or_expired",
                "sesión QR no encontrada o expirada",
            );
        };
        if entry.xwing_pubkey.is_none() {
            return json_error(
                StatusCode::CONFLICT,
                "qr_session_already_paired",
                "sesión QR ya aprobada previamente",
            );
        }
        entry.xwing_pubkey = None;
        let _ = entry
            .tx
            .send(QrSessionLifecycle::Paired(QrPairedNotification {
                session_id: session_id.clone(),
                channel_id: req.channel_id.clone(),
                sealed_handshake_b64: req.sealed_handshake_b64,
            }));
    }

    (
        StatusCode::OK,
        Json(ApproveQrSessionResponse {
            session_id,
            channel_id: req.channel_id,
            initial_seq,
        }),
    )
        .into_response()
}

/// `GET /v1/qr/session/{id}/stream` — Stream SSE (`text/event-stream`) de baja latencia para el navegador.
pub async fn handle_qr_session_stream(
    State(state): State<RelayAppState>,
    AxumPath(session_id): AxumPath<String>,
) -> Response {
    if !is_safe_identifier(&session_id) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_session_id",
            "session_id inválido",
        );
    }

    let (rx, expires_at) = {
        let Ok(mut guard) = state.qr_hub.sessions.lock() else {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "lock_error",
                "error interno",
            );
        };
        QrSyncHub::purge_expired(&mut guard);
        let Some(entry) = guard.get(&session_id) else {
            return json_error(
                StatusCode::NOT_FOUND,
                "qr_session_not_found_or_expired",
                "sesión QR no encontrada o expirada",
            );
        };
        (entry.tx.subscribe(), entry.expires_at)
    };

    struct StreamState {
        rx: watch::Receiver<QrSessionLifecycle>,
        expires_at: Instant,
        emitted_initial_pending: bool,
        finished: bool,
        session_id: String,
    }

    let init = StreamState {
        rx,
        expires_at,
        emitted_initial_pending: false,
        finished: false,
        session_id,
    };

    let event_stream = stream::unfold(init, |mut st| async move {
        if st.finished {
            return None;
        }

        let current = st.rx.borrow().clone();
        if let QrSessionLifecycle::Paired(notif) = current {
            st.finished = true;
            let payload = serde_json::to_string(&notif).unwrap_or_default();
            return Some((
                Ok::<Event, Infallible>(Event::default().event("paired").data(payload)),
                st,
            ));
        }

        if !st.emitted_initial_pending {
            st.emitted_initial_pending = true;
            let payload = format!(
                "{{\"session_id\":\"{}\",\"status\":\"pending\"}}",
                st.session_id
            );
            return Some((
                Ok::<Event, Infallible>(Event::default().event("pending").data(payload)),
                st,
            ));
        }

        let now = Instant::now();
        if now >= st.expires_at {
            st.finished = true;
            return Some((
                Ok::<Event, Infallible>(
                    Event::default()
                        .event("expired")
                        .data("{\"status\":\"expired\"}"),
                ),
                st,
            ));
        }

        let remaining = st.expires_at.saturating_duration_since(now);
        match tokio::time::timeout(remaining, st.rx.changed()).await {
            Ok(Ok(())) => {
                let next = st.rx.borrow().clone();
                if let QrSessionLifecycle::Paired(notif) = next {
                    st.finished = true;
                    let payload = serde_json::to_string(&notif).unwrap_or_default();
                    return Some((
                        Ok::<Event, Infallible>(Event::default().event("paired").data(payload)),
                        st,
                    ));
                }
                None
            }
            _ => {
                st.finished = true;
                Some((
                    Ok::<Event, Infallible>(
                        Event::default()
                            .event("expired")
                            .data("{\"status\":\"expired\"}"),
                    ),
                    st,
                ))
            }
        }
    });

    Sse::new(event_stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response()
}

/// `POST /v1/sync/{channel_id}` — Almacena un delta diferencial cifrado opaco (`XChaCha20-Poly1305`).
pub async fn handle_post_sync_delta(
    State(state): State<RelayAppState>,
    AxumPath(channel_id): AxumPath<String>,
    body: Bytes,
) -> Response {
    if !is_safe_identifier(&channel_id) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_channel_id",
            "channel_id inválido",
        );
    }
    if body.len() < XCHACHA20_NONCE_BYTES + 16 {
        return json_error(
            StatusCode::BAD_REQUEST,
            "delta_too_small",
            "el delta cifrado es inferior al mínimo XChaCha20-Poly1305",
        );
    }
    if body.len() > state.max_blob_bytes {
        return json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "delta_too_large",
            "el delta supera el límite de 5 MiB",
        );
    }

    let Ok(mut guard) = state.qr_hub.channels.lock() else {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "lock_error",
            "error interno",
        );
    };
    let Some(ch) = guard.get_mut(&channel_id) else {
        return json_error(
            StatusCode::NOT_FOUND,
            "channel_not_found",
            "canal de sincronización no registrado",
        );
    };
    if ch.revoked {
        return json_error(
            StatusCode::GONE,
            "channel_revoked",
            "este navegador fue desvinculado desde la app móvil",
        );
    }

    let seq = ch.next_seq;
    ch.next_seq = ch.next_seq.saturating_add(1);
    let size_bytes = body.len();
    ch.deltas.push(StoredSyncDelta {
        seq,
        opaque_blob: body.to_vec(),
        created_at_unix: current_unix_seconds(),
    });
    // Mantener cola acotada en memoria (últimos 64 deltas efímeros)
    if ch.deltas.len() > 64 {
        let excess = ch.deltas.len() - 64;
        ch.deltas.drain(0..excess);
    }

    (
        StatusCode::CREATED,
        Json(PostSyncDeltaResponse {
            channel_id,
            seq,
            size_bytes,
        }),
    )
        .into_response()
}

/// `GET /v1/sync/{channel_id}?after_seq=N` — Descarga los deltas cifrados opacos pendientes.
pub async fn handle_get_sync_deltas(
    State(state): State<RelayAppState>,
    AxumPath(channel_id): AxumPath<String>,
    Query(query): Query<SyncFetchQuery>,
) -> Response {
    if !is_safe_identifier(&channel_id) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_channel_id",
            "channel_id inválido",
        );
    }
    let after = query.after_seq.unwrap_or(0);

    let Ok(guard) = state.qr_hub.channels.lock() else {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "lock_error",
            "error interno",
        );
    };
    let Some(ch) = guard.get(&channel_id) else {
        return json_error(
            StatusCode::NOT_FOUND,
            "channel_not_found",
            "canal de sincronización no encontrado",
        );
    };
    if ch.revoked {
        return json_error(
            StatusCode::GONE,
            "channel_revoked",
            "este navegador fue desvinculado desde la app móvil",
        );
    }

    let latest_seq = ch.next_seq.saturating_sub(1);
    let deltas = ch
        .deltas
        .iter()
        .filter(|d| d.seq > after)
        .map(|d| SyncDeltaWire {
            seq: d.seq,
            blob_b64: encode_base64url(&d.opaque_blob),
            created_at_unix: d.created_at_unix,
        })
        .collect();

    (
        StatusCode::OK,
        Json(ListSyncDeltasResponse {
            channel_id,
            latest_seq,
            deltas,
        }),
    )
        .into_response()
}

/// `DELETE /v1/sync/{channel_id}` — Revoca inmediatamente un navegador vinculado verificando `X-Revoke-Secret`.
pub async fn handle_revoke_sync_channel(
    State(state): State<RelayAppState>,
    AxumPath(channel_id): AxumPath<String>,
    headers: HeaderMap,
) -> Response {
    if !is_safe_identifier(&channel_id) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_channel_id",
            "channel_id inválido",
        );
    }

    let Some(secret_b64) = headers
        .get("x-revoke-secret")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return json_error(
            StatusCode::FORBIDDEN,
            "missing_revoke_secret",
            "falta la cabecera X-Revoke-Secret",
        );
    };

    let Ok(mut guard) = state.qr_hub.channels.lock() else {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "lock_error",
            "error interno",
        );
    };
    let Some(ch) = guard.get_mut(&channel_id) else {
        return json_error(
            StatusCode::NOT_FOUND,
            "channel_not_found",
            "canal no encontrado",
        );
    };

    if !verify_revoke_secret(secret_b64, &ch.revoke_token_hash_b64) {
        return json_error(
            StatusCode::FORBIDDEN,
            "invalid_revoke_secret",
            "secreto de revocación inválido",
        );
    }

    ch.revoked = true;
    ch.deltas.clear();

    (
        StatusCode::OK,
        Json(RevokeSyncChannelResponse {
            channel_id,
            revoked: true,
        }),
    )
        .into_response()
}
