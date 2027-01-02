use std::collections::{HashMap, HashSet, VecDeque};
use std::convert::Infallible;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use futures_util::stream;
use recetario_crypto::{
    decode_base64url, encode_base64url, generate_typed_code_session_id, is_typed_code_session_id,
    verify_revoke_secret, verify_sync_channel_token, verify_typed_code_approval_token,
    BLAKE3_HASH_BYTES, XCHACHA20_NONCE_BYTES, XWING_CIPHERTEXT_BYTES, XWING_PUBLIC_KEY_BYTES,
};
use recetario_domain::new_uuid_v7;
pub use recetario_domain::relay_protocol::{
    ApproveQrSessionRequest, ApproveQrSessionResponse, ApproveTypedCodeSessionRequest,
    ChannelRevokedBody, CreateQrSessionRequest, CreateQrSessionResponse,
    CreateTypedCodeSessionRequest, CreateTypedCodeSessionResponse, ListSyncDeltasResponse,
    PostSyncDeltaResponse, QrPairedNotification, RegisterApprovalTokenRequest,
    RevokeSyncChannelResponse, SyncDeltaWire, SyncFetchQuery, SYNC_TOKEN_HEADER,
};
use tokio::sync::watch;

use crate::{
    current_unix_seconds, generate_opaque_id, is_safe_identifier, json_error, rate_limit_key,
    ClientIp, RelayAppState,
};

/// TTL estricto por defecto para sesiones QR efímeras en memoria (`120` segundos, `SPEC.md` §10).
pub const DEFAULT_QR_SESSION_TTL_SECONDS: u64 = 120;
/// Plazo de una sesión con código escrito (10 minutos): teclear 16 caracteres lleva tiempo.
pub const DEFAULT_TYPED_CODE_TTL: Duration = Duration::from_secs(600);
/// Sesiones con código escrito abiertas a la vez. Hay 1.048.576 identificadores de 4 caracteres: con
/// este tope siempre queda libre más del 99 %.
pub const DEFAULT_TYPED_CODE_MAX_SESSIONS: usize = 10_000;
/// Sesiones con código escrito abiertas a la vez desde una misma dirección.
pub const DEFAULT_TYPED_CODE_MAX_SESSIONS_PER_CLIENT: usize = 20;
/// Intentos de encontrar un identificador corto libre antes de responder con un error.
const TYPED_CODE_ID_ATTEMPTS: usize = 16;
/// Memoria que pueden ocupar los blobs cifrados de todos los canales de sincronización (256 MiB).
pub const DEFAULT_SYNC_MAX_TOTAL_BYTES: usize = 256 * 1024 * 1024;
/// Bytes de blobs cifrados que conserva un canal (16 MiB).
pub const DEFAULT_SYNC_MAX_CHANNEL_BYTES: usize = 16 * 1024 * 1024;
/// Canales de sincronización registrados a la vez.
pub const DEFAULT_SYNC_MAX_CHANNELS: usize = 10_000;
/// Un canal sin lecturas ni escrituras durante 30 días se elimina.
pub const DEFAULT_SYNC_CHANNEL_IDLE_TTL: Duration = Duration::from_secs(30 * 86_400);
/// Un canal revocado responde `410` durante 24 horas y después se elimina.
pub const DEFAULT_SYNC_REVOKED_CHANNEL_TTL: Duration = Duration::from_secs(86_400);
/// Intervalo de la purga periódica de canales de sincronización caducados.
pub const SYNC_PURGE_INTERVAL: Duration = Duration::from_secs(3600);
/// Bloques cifrados que conserva un canal, además del tope en bytes.
const SYNC_MAX_DELTAS_PER_CHANNEL: usize = 64;

/// Límites de memoria y de vida de los canales de sincronización, que solo existen en memoria.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncLimits {
    /// Bytes de blobs cifrados que pueden sumar todos los canales. Lo que no cabe se rechaza con `507`.
    pub max_total_bytes: usize,
    /// Bytes de blobs cifrados que conserva un canal; al superarlos se descartan los más antiguos.
    pub max_channel_bytes: usize,
    /// Número máximo de canales registrados a la vez.
    pub max_channels: usize,
    /// Un canal sin lecturas ni escrituras durante este tiempo se elimina.
    pub idle_ttl: Duration,
    /// Tiempo que un canal revocado sigue respondiendo `410` antes de eliminarse.
    pub revoked_ttl: Duration,
}

impl Default for SyncLimits {
    fn default() -> Self {
        Self {
            max_total_bytes: DEFAULT_SYNC_MAX_TOTAL_BYTES,
            max_channel_bytes: DEFAULT_SYNC_MAX_CHANNEL_BYTES,
            max_channels: DEFAULT_SYNC_MAX_CHANNELS,
            idle_ttl: DEFAULT_SYNC_CHANNEL_IDLE_TTL,
            revoked_ttl: DEFAULT_SYNC_REVOKED_CHANNEL_TTL,
        }
    }
}

/// Plazo y topes de las sesiones con código escrito.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypedCodeLimits {
    pub ttl: Duration,
    /// Sesiones abiertas a la vez entre todos los clientes.
    pub max_sessions: usize,
    /// Sesiones abiertas a la vez por dirección: una sola no puede agotar `max_sessions`.
    pub max_sessions_per_client: usize,
}

impl Default for TypedCodeLimits {
    fn default() -> Self {
        Self {
            ttl: DEFAULT_TYPED_CODE_TTL,
            max_sessions: DEFAULT_TYPED_CODE_MAX_SESSIONS,
            max_sessions_per_client: DEFAULT_TYPED_CODE_MAX_SESSIONS_PER_CLIENT,
        }
    }
}

/// Motivo por el que el almacén de canales rechaza una operación.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SyncStoreError {
    #[error("canal de sincronización no registrado")]
    ChannelNotFound,
    #[error("canal de sincronización revocado")]
    ChannelRevoked,
    #[error("el blob supera los bytes que conserva un canal")]
    BlobTooLargeForChannel,
    #[error("presupuesto de memoria de sincronización agotado")]
    StorageFull,
    #[error("número máximo de canales de sincronización alcanzado")]
    ChannelLimitReached,
    #[error("ya existe un canal de sincronización con ese identificador")]
    ChannelAlreadyExists,
    #[error("secreto de revocación inválido")]
    InvalidRevokeSecret,
    #[error("token de canal inválido")]
    InvalidSyncToken,
    #[error("almacén de canales bloqueado por un fallo anterior")]
    Poisoned,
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
    /// Presente en las sesiones con código escrito.
    typed_code: Option<TypedCodeEntry>,
}

/// Datos propios de una sesión con código escrito. El identificador corto se puede adivinar
/// probando, así que no basta para esperar la aprobación (eso exige el identificador largo) ni para
/// aprobar (eso exige el token).
struct TypedCodeEntry {
    code_id: String,
    /// Dirección que abrió la sesión, agrupada como en el limitador de peticiones.
    client: IpAddr,
    /// `base64url(BLAKE3(token de aprobación))`; `None` hasta que lo registra el navegador.
    approval_token_hash_b64: Option<String>,
}

#[derive(Debug, Clone)]
struct StoredSyncDelta {
    seq: u64,
    opaque_blob: Bytes,
    created_at_unix: i64,
}

struct SyncChannelEntry {
    revoke_token_hash_b64: String,
    /// `base64url(BLAKE3(token de canal))`. Leer o escribir en el canal exige presentar el token.
    sync_token_hash_b64: String,
    /// Instante de la revocación; `None` mientras el canal está activo.
    revoked_at: Option<Instant>,
    /// Secreto con el que el móvil revocó el canal. Se devuelve en las respuestas `410` para que
    /// el navegador compruebe la revocación; `None` mientras el canal está activo.
    revoke_secret_b64: Option<String>,
    next_seq: u64,
    deltas: VecDeque<StoredSyncDelta>,
    /// Suma de los bytes de `deltas`.
    stored_bytes: usize,
    /// Última lectura o escritura; decide la caducidad por inactividad.
    last_activity: Instant,
}

/// Canales de sincronización y la suma de los bytes que guardan. Todas las operaciones mantienen
/// `total_bytes` igual a la suma de `stored_bytes` de los canales.
#[derive(Default)]
struct SyncChannelStore {
    channels: HashMap<String, SyncChannelEntry>,
    total_bytes: usize,
}

impl SyncChannelStore {
    /// Elimina los canales inactivos y los revocados cuyo plazo ha vencido. Devuelve cuántos.
    fn purge(&mut self, limits: &SyncLimits, now: Instant) -> usize {
        let before = self.channels.len();
        let mut freed = 0_usize;
        self.channels.retain(|_, ch| {
            let expired = match ch.revoked_at {
                Some(at) => now.saturating_duration_since(at) >= limits.revoked_ttl,
                None => now.saturating_duration_since(ch.last_activity) >= limits.idle_ttl,
            };
            if expired {
                freed = freed.saturating_add(ch.stored_bytes);
            }
            !expired
        });
        self.total_bytes = self.total_bytes.saturating_sub(freed);
        before.saturating_sub(self.channels.len())
    }

    /// Registra un canal nuevo con su snapshot inicial opcional. Un identificador que ya existe,
    /// esté el canal activo o revocado, se rechaza sin modificar la entrada: así nadie puede
    /// sustituir el hash de revocación, vaciar la cola ni reactivar un canal revocado.
    fn register(
        &mut self,
        limits: &SyncLimits,
        channel_id: String,
        revoke_token_hash_b64: String,
        sync_token_hash_b64: String,
        initial_blob: Option<Bytes>,
        now: Instant,
    ) -> Result<Option<u64>, SyncStoreError> {
        let incoming = initial_blob.as_ref().map_or(0, Bytes::len);
        if incoming > limits.max_channel_bytes {
            return Err(SyncStoreError::BlobTooLargeForChannel);
        }
        if self.channels.contains_key(&channel_id) {
            return Err(SyncStoreError::ChannelAlreadyExists);
        }
        if self.channels.len() >= limits.max_channels {
            self.purge(limits, now);
        }
        if self.channels.len() >= limits.max_channels {
            return Err(SyncStoreError::ChannelLimitReached);
        }
        let total_after = self.total_bytes.saturating_add(incoming);
        if total_after > limits.max_total_bytes {
            return Err(SyncStoreError::StorageFull);
        }

        let mut deltas = VecDeque::new();
        let mut next_seq = 1_u64;
        let mut initial_seq = None;
        if let Some(blob) = initial_blob {
            deltas.push_back(StoredSyncDelta {
                seq: 1,
                opaque_blob: blob,
                created_at_unix: current_unix_seconds(),
            });
            next_seq = 2;
            initial_seq = Some(1);
        }
        self.channels.insert(
            channel_id,
            SyncChannelEntry {
                revoke_token_hash_b64,
                sync_token_hash_b64,
                revoked_at: None,
                revoke_secret_b64: None,
                next_seq,
                deltas,
                stored_bytes: incoming,
                last_activity: now,
            },
        );
        self.total_bytes = total_after;
        Ok(initial_seq)
    }

    /// Añade un blob a un canal si `token_b64` es el token del canal. Antes descarta los bloques
    /// más antiguos del propio canal que hagan falta para respetar sus topes; si aun así no cabe
    /// en el presupuesto global, no cambia nada.
    fn push(
        &mut self,
        limits: &SyncLimits,
        channel_id: &str,
        token_b64: &str,
        blob: Bytes,
        now: Instant,
    ) -> Result<u64, SyncStoreError> {
        let ch = self
            .channels
            .get_mut(channel_id)
            .ok_or(SyncStoreError::ChannelNotFound)?;
        if !verify_sync_channel_token(token_b64, &ch.sync_token_hash_b64) {
            return Err(SyncStoreError::InvalidSyncToken);
        }
        if ch.revoked_at.is_some() {
            return Err(SyncStoreError::ChannelRevoked);
        }
        let incoming = blob.len();
        if incoming > limits.max_channel_bytes {
            return Err(SyncStoreError::BlobTooLargeForChannel);
        }

        let mut evict = 0_usize;
        let mut freed = 0_usize;
        for delta in &ch.deltas {
            let remaining = ch.deltas.len().saturating_sub(evict);
            let bytes_after = ch
                .stored_bytes
                .saturating_sub(freed)
                .saturating_add(incoming);
            if remaining < SYNC_MAX_DELTAS_PER_CHANNEL && bytes_after <= limits.max_channel_bytes {
                break;
            }
            freed = freed.saturating_add(delta.opaque_blob.len());
            evict = evict.saturating_add(1);
        }
        let total_after = self
            .total_bytes
            .saturating_sub(freed)
            .saturating_add(incoming);
        if total_after > limits.max_total_bytes {
            return Err(SyncStoreError::StorageFull);
        }

        ch.deltas.drain(..evict);
        let seq = ch.next_seq;
        ch.next_seq = ch.next_seq.saturating_add(1);
        ch.deltas.push_back(StoredSyncDelta {
            seq,
            opaque_blob: blob,
            created_at_unix: current_unix_seconds(),
        });
        ch.stored_bytes = ch
            .stored_bytes
            .saturating_sub(freed)
            .saturating_add(incoming);
        ch.last_activity = now;
        self.total_bytes = total_after;
        Ok(seq)
    }

    /// Devuelve el último número de secuencia y los bloques posteriores a `after_seq`, si
    /// `token_b64` es el token del canal. Una lectura sin el token no cuenta como actividad.
    fn fetch(
        &mut self,
        channel_id: &str,
        token_b64: &str,
        after_seq: u64,
        now: Instant,
    ) -> Result<(u64, Vec<StoredSyncDelta>), SyncStoreError> {
        let ch = self
            .channels
            .get_mut(channel_id)
            .ok_or(SyncStoreError::ChannelNotFound)?;
        if !verify_sync_channel_token(token_b64, &ch.sync_token_hash_b64) {
            return Err(SyncStoreError::InvalidSyncToken);
        }
        if ch.revoked_at.is_some() {
            return Err(SyncStoreError::ChannelRevoked);
        }
        ch.last_activity = now;
        let pending = ch
            .deltas
            .iter()
            .filter(|delta| delta.seq > after_seq)
            .cloned()
            .collect();
        Ok((ch.next_seq.saturating_sub(1), pending))
    }

    /// Marca el canal como revocado si el secreto coincide y libera sus bloques.
    fn revoke(
        &mut self,
        channel_id: &str,
        secret_b64: &str,
        now: Instant,
    ) -> Result<(), SyncStoreError> {
        let ch = self
            .channels
            .get_mut(channel_id)
            .ok_or(SyncStoreError::ChannelNotFound)?;
        if !verify_revoke_secret(secret_b64, &ch.revoke_token_hash_b64) {
            return Err(SyncStoreError::InvalidRevokeSecret);
        }
        if ch.revoked_at.is_none() {
            ch.revoked_at = Some(now);
        }
        ch.revoke_secret_b64 = Some(secret_b64.to_string());
        ch.deltas.clear();
        self.total_bytes = self.total_bytes.saturating_sub(ch.stored_bytes);
        ch.stored_bytes = 0;
        Ok(())
    }
}

/// Coordinador en memoria de sesiones QR efímeras (`TTL = 120s`) y canales de sincronización diferencial opacos.
pub struct QrSyncHub {
    qr_ttl: Duration,
    typed_code_limits: TypedCodeLimits,
    sync_limits: SyncLimits,
    sessions: Mutex<HashMap<String, EphemeralQrEntry>>,
    channels: Mutex<SyncChannelStore>,
}

impl Default for QrSyncHub {
    fn default() -> Self {
        Self::new(Duration::from_secs(DEFAULT_QR_SESSION_TTL_SECONDS))
    }
}

impl QrSyncHub {
    pub fn new(qr_ttl: Duration) -> Self {
        Self::with_limits(qr_ttl, SyncLimits::default())
    }

    /// Coordinador con límites propios para los canales de sincronización.
    pub fn with_limits(qr_ttl: Duration, sync_limits: SyncLimits) -> Self {
        Self {
            qr_ttl,
            typed_code_limits: TypedCodeLimits::default(),
            sync_limits,
            sessions: Mutex::new(HashMap::new()),
            channels: Mutex::new(SyncChannelStore::default()),
        }
    }

    /// Cambia el plazo y los topes de las sesiones con código escrito.
    #[must_use]
    pub const fn with_typed_code_limits(mut self, limits: TypedCodeLimits) -> Self {
        self.typed_code_limits = limits;
        self
    }

    pub const fn ttl_seconds(&self) -> u64 {
        self.qr_ttl.as_secs()
    }

    pub const fn sync_limits(&self) -> SyncLimits {
        self.sync_limits
    }

    /// Bytes de blobs cifrados que guardan ahora todos los canales.
    pub fn stored_sync_bytes(&self) -> usize {
        self.channels.lock().map_or(0, |store| store.total_bytes)
    }

    /// Canales registrados ahora, incluidos los revocados que aún no se han eliminado.
    pub fn sync_channel_count(&self) -> usize {
        self.channels.lock().map_or(0, |store| store.channels.len())
    }

    /// Elimina los canales inactivos y los revocados cuyo plazo ha vencido en el instante `now`.
    /// Devuelve cuántos se han eliminado.
    pub fn purge_sync_channels(&self, now: Instant) -> usize {
        self.channels
            .lock()
            .map_or(0, |mut store| store.purge(&self.sync_limits, now))
    }

    fn register_channel(
        &self,
        channel_id: String,
        revoke_token_hash_b64: String,
        sync_token_hash_b64: String,
        initial_blob: Option<Bytes>,
        now: Instant,
    ) -> Result<Option<u64>, SyncStoreError> {
        self.channels
            .lock()
            .map_err(|_| SyncStoreError::Poisoned)?
            .register(
                &self.sync_limits,
                channel_id,
                revoke_token_hash_b64,
                sync_token_hash_b64,
                initial_blob,
                now,
            )
    }

    fn push_delta(
        &self,
        channel_id: &str,
        token_b64: &str,
        blob: Bytes,
        now: Instant,
    ) -> Result<u64, SyncStoreError> {
        self.channels
            .lock()
            .map_err(|_| SyncStoreError::Poisoned)?
            .push(&self.sync_limits, channel_id, token_b64, blob, now)
    }

    fn fetch_deltas(
        &self,
        channel_id: &str,
        token_b64: &str,
        after_seq: u64,
        now: Instant,
    ) -> Result<(u64, Vec<StoredSyncDelta>), SyncStoreError> {
        self.channels
            .lock()
            .map_err(|_| SyncStoreError::Poisoned)?
            .fetch(channel_id, token_b64, after_seq, now)
    }

    /// Secreto de revocación de un canal revocado, si `token_b64` es el token del canal.
    fn revocation_proof(&self, channel_id: &str, token_b64: &str) -> Option<String> {
        let store = self.channels.lock().ok()?;
        let ch = store.channels.get(channel_id)?;
        if !verify_sync_channel_token(token_b64, &ch.sync_token_hash_b64) {
            return None;
        }
        ch.revoke_secret_b64.clone()
    }

    fn revoke_channel(
        &self,
        channel_id: &str,
        secret_b64: &str,
        now: Instant,
    ) -> Result<(), SyncStoreError> {
        self.channels
            .lock()
            .map_err(|_| SyncStoreError::Poisoned)?
            .revoke(channel_id, secret_b64, now)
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

/// Traduce un error del almacén de canales a respuesta HTTP.
fn sync_store_error_response(err: SyncStoreError) -> Response {
    match err {
        SyncStoreError::ChannelNotFound => json_error(
            StatusCode::NOT_FOUND,
            "channel_not_found",
            "canal de sincronización no registrado",
        ),
        SyncStoreError::ChannelRevoked => json_error(
            StatusCode::GONE,
            "channel_revoked",
            "este navegador fue desvinculado desde la app móvil",
        ),
        SyncStoreError::BlobTooLargeForChannel => json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "delta_too_large",
            "el blob cifrado supera el tamaño que conserva un canal de sincronización",
        ),
        SyncStoreError::StorageFull => json_error(
            StatusCode::INSUFFICIENT_STORAGE,
            "sync_storage_full",
            "el servidor no tiene memoria libre para más datos de sincronización; inténtalo más tarde",
        ),
        SyncStoreError::ChannelAlreadyExists => json_error(
            StatusCode::CONFLICT,
            "channel_already_exists",
            "ya existe un canal de sincronización con ese identificador",
        ),
        SyncStoreError::ChannelLimitReached => json_error(
            StatusCode::INSUFFICIENT_STORAGE,
            "sync_channel_limit_reached",
            "el servidor ha alcanzado el número máximo de navegadores vinculados; inténtalo más tarde",
        ),
        SyncStoreError::InvalidRevokeSecret => json_error(
            StatusCode::FORBIDDEN,
            "invalid_revoke_secret",
            "secreto de revocación inválido",
        ),
        SyncStoreError::InvalidSyncToken => json_error(
            StatusCode::FORBIDDEN,
            "invalid_sync_token",
            "el token de canal no corresponde a este canal",
        ),
        SyncStoreError::Poisoned => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "lock_error",
            "error interno",
        ),
    }
}

/// Respuesta `410` de un canal revocado a quien ha presentado su token. Incluye el secreto con el
/// que el móvil lo revocó, para que el navegador compruebe que la revocación es del móvil antes
/// de borrar sus datos.
fn channel_revoked_response(revoke_secret_b64: Option<String>) -> Response {
    (
        StatusCode::GONE,
        Json(ChannelRevokedBody {
            error: "channel_revoked".to_string(),
            detail: "este navegador fue desvinculado desde la app móvil".to_string(),
            revoke_secret_b64,
        }),
    )
        .into_response()
}

/// Token de canal de la cabecera `X-Sync-Token`, sin espacios alrededor. `None` si falta o está vacía.
fn sync_token_from_headers(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(SYNC_TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn missing_sync_token_response() -> Response {
    json_error(
        StatusCode::FORBIDDEN,
        "missing_sync_token",
        "falta la cabecera X-Sync-Token",
    )
}

/// Decodifica la clave pública del navegador y comprueba su tamaño.
fn decode_xwing_pubkey(pubkey_b64: &str) -> Result<Vec<u8>, Box<Response>> {
    let Ok(pubkey) = decode_base64url(pubkey_b64) else {
        return Err(Box::new(json_error(
            StatusCode::BAD_REQUEST,
            "invalid_base64url",
            "xwing_pubkey_b64 inválido",
        )));
    };
    if pubkey.len() != XWING_PUBLIC_KEY_BYTES {
        return Err(Box::new(json_error(
            StatusCode::BAD_REQUEST,
            "invalid_xwing_pubkey_size",
            format!(
                "pk_web debe medir {XWING_PUBLIC_KEY_BYTES} bytes (recibidos {})",
                pubkey.len()
            ),
        )));
    }
    Ok(pubkey)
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

    let pubkey = match decode_xwing_pubkey(&req.xwing_pubkey_b64) {
        Ok(pubkey) => pubkey,
        Err(response) => return *response,
    };

    let Ok(mut guard) = state.qr_hub.sessions.lock() else {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "lock_error",
            "error interno en almacén QR",
        );
    };
    QrSyncHub::purge_expired(&mut guard);

    // Un identificador en uso no se vuelve a registrar: sustituir la sesión cambiaría la clave
    // pública que descarga el móvil y dejaría sin aviso al navegador que espera en `/stream`.
    if guard.contains_key(&session_id) {
        return json_error(
            StatusCode::CONFLICT,
            "qr_session_already_exists",
            "ya hay una sesión QR activa con ese identificador",
        );
    }

    let (tx, _rx) = watch::channel(QrSessionLifecycle::Pending);
    let expires_at = Instant::now() + state.qr_hub.qr_ttl;
    guard.insert(
        session_id.clone(),
        EphemeralQrEntry {
            xwing_pubkey: Some(pubkey),
            expires_at,
            tx,
            typed_code: None,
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

    let Some(entry) = guard.get(&session_id).filter(|e| e.typed_code.is_none()) else {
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

/// Aprobación del móvil con los campos ya comprobados.
struct ValidApproval {
    channel_id: String,
    revoke_token_hash_b64: String,
    sync_token_hash_b64: String,
    sealed_handshake_b64: String,
    initial_blob: Option<Bytes>,
}

/// Comprueba el formato y los tamaños de una aprobación. No consulta ninguna sesión.
fn validate_approval(
    req: ApproveQrSessionRequest,
    max_blob_bytes: usize,
) -> Result<ValidApproval, Box<Response>> {
    let reject = |error: &str, detail: &str| {
        Err(Box::new(json_error(StatusCode::BAD_REQUEST, error, detail)))
    };
    if !is_safe_identifier(&req.channel_id) {
        return reject("invalid_identifier", "session_id o channel_id inválido");
    }

    let Ok(revoke_hash_raw) = decode_base64url(&req.revoke_token_hash_b64) else {
        return reject("invalid_revoke_hash", "revoke_token_hash_b64 inválido");
    };
    if revoke_hash_raw.len() != BLAKE3_HASH_BYTES {
        return reject(
            "invalid_revoke_hash_size",
            "revoke_token_hash debe medir 32 bytes",
        );
    }

    let Ok(sync_token_hash_raw) = decode_base64url(&req.sync_token_hash_b64) else {
        return reject("invalid_sync_token_hash", "sync_token_hash_b64 inválido");
    };
    if sync_token_hash_raw.len() != BLAKE3_HASH_BYTES {
        return reject(
            "invalid_sync_token_hash_size",
            "sync_token_hash debe medir 32 bytes",
        );
    }

    let Ok(handshake_bytes) = decode_base64url(&req.sealed_handshake_b64) else {
        return reject("invalid_handshake_b64", "sealed_handshake_b64 inválido");
    };
    if handshake_bytes.len() < XWING_CIPHERTEXT_BYTES + XCHACHA20_NONCE_BYTES + 16 {
        return reject(
            "handshake_too_small",
            "el sobre X-Wing del handshake es demasiado corto",
        );
    }

    let mut initial_blob = None;
    if let Some(ref blob_b64) = req.initial_sync_blob_b64 {
        let Ok(raw_blob) = decode_base64url(blob_b64) else {
            return reject("invalid_sync_blob_b64", "initial_sync_blob_b64 inválido");
        };
        if raw_blob.len() < XCHACHA20_NONCE_BYTES + 16 || raw_blob.len() > max_blob_bytes {
            return reject(
                "invalid_sync_blob_size",
                "tamaño de snapshot cifrado fuera de límites",
            );
        }
        initial_blob = Some(Bytes::from(raw_blob));
    }

    Ok(ValidApproval {
        channel_id: req.channel_id,
        revoke_token_hash_b64: req.revoke_token_hash_b64,
        sync_token_hash_b64: req.sync_token_hash_b64,
        sealed_handshake_b64: req.sealed_handshake_b64,
        initial_blob,
    })
}

/// Registra el canal, avisa al navegador que espera en `/stream` y gasta la sesión.
///
/// Se llama con el cerrojo de sesiones tomado (orden fijo: sesiones y después canales) y solo con
/// una sesión pendiente. Una aprobación para una sesión que no existe, ha caducado o ya está
/// aprobada no deja ningún canal creado.
fn accept_approval(
    hub: &QrSyncHub,
    session_id: &str,
    entry: &mut EphemeralQrEntry,
    approval: ValidApproval,
) -> Result<Option<u64>, SyncStoreError> {
    let initial_seq = hub.register_channel(
        approval.channel_id.clone(),
        approval.revoke_token_hash_b64,
        approval.sync_token_hash_b64,
        approval.initial_blob,
        Instant::now(),
    )?;
    entry.xwing_pubkey = None;
    // `send` descarta el aviso si en ese momento no hay nadie escuchando: un navegador que está
    // volviendo a conectar se quedaría esperando hasta que la sesión caducara.
    entry
        .tx
        .send_replace(QrSessionLifecycle::Paired(QrPairedNotification {
            session_id: session_id.to_string(),
            channel_id: approval.channel_id,
            sealed_handshake_b64: approval.sealed_handshake_b64,
        }));
    Ok(initial_seq)
}

/// `POST /v1/qr/session/{id}/approve` — Recibe del móvil el sobre `X-Wing` firmado y el snapshot inicial opaco.
pub async fn handle_approve_qr_session(
    State(state): State<RelayAppState>,
    AxumPath(session_id): AxumPath<String>,
    Json(req): Json<ApproveQrSessionRequest>,
) -> Response {
    if !is_safe_identifier(&session_id) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_identifier",
            "session_id o channel_id inválido",
        );
    }
    let approval = match validate_approval(req, state.max_blob_bytes) {
        Ok(approval) => approval,
        Err(response) => return *response,
    };
    let channel_id = approval.channel_id.clone();

    let initial_seq = {
        let Ok(mut s_guard) = state.qr_hub.sessions.lock() else {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "lock_error",
                "error interno",
            );
        };
        QrSyncHub::purge_expired(&mut s_guard);
        let Some(entry) = s_guard
            .get_mut(&session_id)
            .filter(|e| e.typed_code.is_none())
        else {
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
        match accept_approval(&state.qr_hub, &session_id, entry, approval) {
            Ok(seq) => seq,
            Err(err) => return sync_store_error_response(err),
        }
    };

    (
        StatusCode::OK,
        Json(ApproveQrSessionResponse {
            session_id,
            channel_id,
            initial_seq,
        }),
    )
        .into_response()
}

fn typed_code_not_found_response() -> Response {
    json_error(
        StatusCode::NOT_FOUND,
        "typed_code_not_found_or_expired",
        "no hay ninguna sesión con ese código o ha caducado",
    )
}

/// `POST /v1/qr/code` — Abre una sesión para conectar con un código escrito. Devuelve el
/// identificador largo, que solo conoce el navegador, y el corto, que es el principio del código.
pub async fn handle_create_typed_code_session(
    State(state): State<RelayAppState>,
    Extension(client_ip): Extension<ClientIp>,
    Json(req): Json<CreateTypedCodeSessionRequest>,
) -> Response {
    let internal_error = || {
        json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            "error interno",
        )
    };
    let pubkey = match decode_xwing_pubkey(&req.xwing_pubkey_b64) {
        Ok(pubkey) => pubkey,
        Err(response) => return *response,
    };
    let Ok(session_id) = generate_opaque_id() else {
        return internal_error();
    };
    let limits = state.qr_hub.typed_code_limits;
    let client = rate_limit_key(client_ip.0);

    let Ok(mut guard) = state.qr_hub.sessions.lock() else {
        return internal_error();
    };
    QrSyncHub::purge_expired(&mut guard);

    let mut ids_in_use = HashSet::new();
    let mut from_this_client = 0_usize;
    for code in guard.values().filter_map(|e| e.typed_code.as_ref()) {
        ids_in_use.insert(code.code_id.as_str());
        if code.client == client {
            from_this_client += 1;
        }
    }
    if from_this_client >= limits.max_sessions_per_client {
        return json_error(
            StatusCode::TOO_MANY_REQUESTS,
            "typed_code_client_limit_reached",
            "demasiados códigos pedidos desde esta dirección IP; reintenta en unos minutos",
        );
    }
    if ids_in_use.len() >= limits.max_sessions {
        return json_error(
            StatusCode::INSUFFICIENT_STORAGE,
            "typed_code_limit_reached",
            "el servidor no puede dar más códigos ahora; reintenta en unos minutos",
        );
    }
    let free_id = (0..TYPED_CODE_ID_ATTEMPTS)
        .filter_map(|_| generate_typed_code_session_id().ok())
        .find(|id| !ids_in_use.contains(id.as_str()));
    let Some(code_id) = free_id else {
        return internal_error();
    };

    let (tx, _rx) = watch::channel(QrSessionLifecycle::Pending);
    guard.insert(
        session_id.clone(),
        EphemeralQrEntry {
            xwing_pubkey: Some(pubkey),
            expires_at: Instant::now() + limits.ttl,
            tx,
            typed_code: Some(TypedCodeEntry {
                code_id: code_id.clone(),
                client,
                approval_token_hash_b64: None,
            }),
        },
    );

    (
        StatusCode::CREATED,
        Json(CreateTypedCodeSessionResponse {
            session_id,
            code_id,
            ttl_seconds: limits.ttl.as_secs(),
        }),
    )
        .into_response()
}

/// `PUT /v1/qr/session/{session_id}/approval-token` — El navegador registra el hash del token que
/// tendrá que presentar quien apruebe. Solo se admite una vez, y hasta entonces el código no vale.
pub async fn handle_register_approval_token(
    State(state): State<RelayAppState>,
    AxumPath(session_id): AxumPath<String>,
    Json(req): Json<RegisterApprovalTokenRequest>,
) -> Response {
    if !decode_base64url(&req.approval_token_hash_b64)
        .is_ok_and(|raw| raw.len() == BLAKE3_HASH_BYTES)
    {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_approval_token_hash",
            "approval_token_hash_b64 debe ser el base64url de 32 bytes",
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
    let Some(code) = guard
        .get_mut(&session_id)
        .and_then(|e| e.typed_code.as_mut())
    else {
        return typed_code_not_found_response();
    };
    if code.approval_token_hash_b64.is_some() {
        return json_error(
            StatusCode::CONFLICT,
            "approval_token_already_registered",
            "esta sesión ya tiene registrado su token de aprobación",
        );
    }
    code.approval_token_hash_b64 = Some(req.approval_token_hash_b64);
    StatusCode::NO_CONTENT.into_response()
}

/// `GET /v1/qr/code/{code_id}/pubkey` — Entrega la clave pública del navegador al móvil en el que se
/// ha escrito el código.
pub async fn handle_get_typed_code_pubkey(
    State(state): State<RelayAppState>,
    AxumPath(code_id): AxumPath<String>,
) -> Response {
    let Ok(mut guard) = state.qr_hub.sessions.lock() else {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "lock_error",
            "error interno",
        );
    };
    QrSyncHub::purge_expired(&mut guard);
    let Some((_, entry, _)) = find_typed_code(&mut guard, &code_id) else {
        return typed_code_not_found_response();
    };
    let Some(ref pk) = entry.xwing_pubkey else {
        return json_error(
            StatusCode::GONE,
            "typed_code_already_used",
            "este código ya se ha usado",
        );
    };
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/octet-stream")],
        pk.clone(),
    )
        .into_response()
}

/// Sesión lista para aprobar con ese identificador corto: `(identificador largo, sesión, hash del
/// token de aprobación)`. Una sesión sin el hash registrado cuenta como inexistente.
fn find_typed_code<'a>(
    sessions: &'a mut HashMap<String, EphemeralQrEntry>,
    code_id: &str,
) -> Option<(String, &'a mut EphemeralQrEntry, String)> {
    if !is_typed_code_session_id(code_id) {
        return None;
    }
    sessions.iter_mut().find_map(|(session_id, entry)| {
        let code = entry.typed_code.as_ref()?;
        if code.code_id != code_id {
            return None;
        }
        let token_hash = code.approval_token_hash_b64.clone()?;
        Some((session_id.clone(), entry, token_hash))
    })
}

/// `POST /v1/qr/code/{code_id}/approve` — Aprobación de un código escrito.
///
/// Exige el token derivado del código completo. Sin él responde `403` y no cambia nada: quien
/// prueba identificadores cortos no puede gastar la sesión de otra persona, y quien se equivoca al
/// teclear puede corregir el código.
pub async fn handle_approve_typed_code_session(
    State(state): State<RelayAppState>,
    AxumPath(code_id): AxumPath<String>,
    Json(req): Json<ApproveTypedCodeSessionRequest>,
) -> Response {
    let approval = match validate_approval(req.approval, state.max_blob_bytes) {
        Ok(approval) => approval,
        Err(response) => return *response,
    };
    let channel_id = approval.channel_id.clone();

    let initial_seq = {
        let Ok(mut guard) = state.qr_hub.sessions.lock() else {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "lock_error",
                "error interno",
            );
        };
        QrSyncHub::purge_expired(&mut guard);
        let Some((session_id, entry, token_hash)) = find_typed_code(&mut guard, &code_id) else {
            return typed_code_not_found_response();
        };
        if !verify_typed_code_approval_token(&req.approval_token_b64, &token_hash) {
            return json_error(
                StatusCode::FORBIDDEN,
                "invalid_approval_token",
                "el código no corresponde a esta sesión",
            );
        }
        if entry.xwing_pubkey.is_none() {
            return json_error(
                StatusCode::CONFLICT,
                "typed_code_already_used",
                "este código ya se ha usado",
            );
        }
        match accept_approval(&state.qr_hub, &session_id, entry, approval) {
            Ok(seq) => seq,
            Err(err) => return sync_store_error_response(err),
        }
    };

    // El identificador largo no se devuelve: solo lo conoce el navegador.
    (
        StatusCode::OK,
        Json(ApproveQrSessionResponse {
            session_id: code_id,
            channel_id,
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
/// Exige el token del canal en `X-Sync-Token`; sin él o con otro valor responde `403`.
pub async fn handle_post_sync_delta(
    State(state): State<RelayAppState>,
    AxumPath(channel_id): AxumPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !is_safe_identifier(&channel_id) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_channel_id",
            "channel_id inválido",
        );
    }
    let Some(token_b64) = sync_token_from_headers(&headers) else {
        return missing_sync_token_response();
    };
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

    let size_bytes = body.len();
    let seq = match state
        .qr_hub
        .push_delta(&channel_id, token_b64, body, Instant::now())
    {
        Ok(seq) => seq,
        Err(SyncStoreError::ChannelRevoked) => {
            return channel_revoked_response(state.qr_hub.revocation_proof(&channel_id, token_b64))
        }
        Err(err) => return sync_store_error_response(err),
    };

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
/// Exige el token del canal en `X-Sync-Token`; sin él o con otro valor responde `403`.
pub async fn handle_get_sync_deltas(
    State(state): State<RelayAppState>,
    AxumPath(channel_id): AxumPath<String>,
    Query(query): Query<SyncFetchQuery>,
    headers: HeaderMap,
) -> Response {
    if !is_safe_identifier(&channel_id) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_channel_id",
            "channel_id inválido",
        );
    }
    let Some(token_b64) = sync_token_from_headers(&headers) else {
        return missing_sync_token_response();
    };
    let after = query.after_seq.unwrap_or(0);

    // Los bloques se copian por referencia dentro del cerrojo y se codifican fuera de él.
    let (latest_seq, pending) =
        match state
            .qr_hub
            .fetch_deltas(&channel_id, token_b64, after, Instant::now())
        {
            Ok(found) => found,
            Err(SyncStoreError::ChannelRevoked) => {
                return channel_revoked_response(
                    state.qr_hub.revocation_proof(&channel_id, token_b64),
                )
            }
            Err(err) => return sync_store_error_response(err),
        };
    let deltas = pending
        .iter()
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

    if let Err(err) = state
        .qr_hub
        .revoke_channel(&channel_id, secret_b64, Instant::now())
    {
        return sync_store_error_response(err);
    }

    (
        StatusCode::OK,
        Json(RevokeSyncChannelResponse {
            channel_id,
            revoked: true,
        }),
    )
        .into_response()
}
