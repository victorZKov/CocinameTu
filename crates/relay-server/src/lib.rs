#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

pub mod print;
pub mod qr_sync;
pub mod server;
pub mod spaces;
pub mod spaces_storage;
pub mod storage;
pub mod web_static;

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::{Bytes, HttpBody};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use futures_util::StreamExt;
use recetario_crypto::{
    decode_base64url, BLAKE3_HASH_BYTES, XCHACHA20_NONCE_BYTES, XWING_CIPHERTEXT_BYTES,
    XWING_PUBLIC_KEY_BYTES,
};
use recetario_domain::{new_uuid_v7, MAX_PUBLIC_HINT_TITLE_CHARS};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use print::is_sha256_hex;
pub use print::{
    print_file_public_path, HostedCheckoutPrintProvider, LocalEstimatorPrintProvider,
    PrintCheckoutRequest, PrintCheckoutResponse, PrintProvider, PrintProviderError,
    PrintQuoteRequest, PrintQuoteResponse, PRINT_FILE_TTL_SECONDS,
};
pub use qr_sync::{
    ApproveQrSessionRequest, ApproveQrSessionResponse, ApproveTypedCodeSessionRequest,
    ChannelRevokedBody, CreateQrSessionRequest, CreateQrSessionResponse,
    CreateTypedCodeSessionRequest, CreateTypedCodeSessionResponse, ListSyncDeltasResponse,
    PostSyncDeltaResponse, QrPairedNotification, QrSyncHub, RegisterApprovalTokenRequest,
    RevokeSyncChannelResponse, SyncDeltaWire, SyncLimits, SyncStoreError, TypedCodeLimits,
    DEFAULT_QR_SESSION_TTL_SECONDS, DEFAULT_SYNC_CHANNEL_IDLE_TTL, DEFAULT_SYNC_MAX_CHANNELS,
    DEFAULT_SYNC_MAX_CHANNEL_BYTES, DEFAULT_SYNC_MAX_TOTAL_BYTES, DEFAULT_SYNC_REVOKED_CHANNEL_TTL,
    DEFAULT_TYPED_CODE_MAX_SESSIONS, DEFAULT_TYPED_CODE_MAX_SESSIONS_PER_CLIENT,
    DEFAULT_TYPED_CODE_TTL, SYNC_PURGE_INTERVAL,
};
pub use recetario_domain::relay_protocol::{
    ApiErrorBody, ListMailboxItemsResponse, PostMailboxItemResponse, PrintFileUploadResponse,
    RegisterMailboxRequest, RegisterMailboxResponse, ShareUploadQuery, ShareUploadResponse,
    DELETE_SECRET_BYTES, DELETE_SECRET_HEADER,
};
pub use server::{
    serve_relay, ServerLimits, DEFAULT_BODY_IDLE_TIMEOUT, DEFAULT_HEADER_READ_TIMEOUT,
    DEFAULT_MAX_CONNECTIONS, DEFAULT_REQUEST_TIMEOUT,
};
pub use spaces_storage::{
    SpaceLimits, SpaceStorage, DEFAULT_MAX_SPACES, DEFAULT_SPACES_MAX_TOTAL_BYTES,
    DEFAULT_SPACE_MAX_BYTES, DEFAULT_SPACE_MAX_EVENTS, DEFAULT_SPACE_MAX_RECIPES,
    DEFAULT_SPACE_MAX_REQUESTS,
};
pub use storage::{
    current_unix_seconds, generate_opaque_id, BlindStorage, DeleteOutcome, FilesystemBlindStorage,
    InMemoryBlindStorage, LegacyFilesReport, MailboxAccess, MailboxItemMeta, MailboxItemPage,
    MailboxLimits, MailboxRetention, PrintFileKind, PrintOrderRecord, PurgeReport, SecretHash,
    ShareMeta, StorageError, StoredMailboxItem, StoredShareBlob,
    DEFAULT_IN_MEMORY_MAX_STORAGE_BYTES, DEFAULT_MAILBOX_INACTIVITY_SECONDS,
    DEFAULT_MAILBOX_MAX_BYTES, DEFAULT_MAILBOX_MAX_ITEMS, DEFAULT_MAILBOX_PAGE_SIZE,
    DEFAULT_MAX_MAILBOXES, DEFAULT_MAX_STORAGE_BYTES, MAX_MAILBOX_PAGE_SIZE,
};
pub use web_static::{
    validate_static_dir, HstsPolicy, HstsPolicyError, GENERIC_SHARE_OG_DESCRIPTION,
    GENERIC_SHARE_OG_TITLE, SHARE_OG_SITE_NAME,
};

/// Límite máximo por blob cifrado según `SPEC.md` §7 y `SHARING_SPEC.md` §3 (5 MiB).
pub const MAX_ENCRYPTED_BLOB_BYTES: usize = 5 * 1024 * 1024;
/// Caducidad por defecto de enlaces y sobres de buzón: 90 días (`SHARING_SPEC.md` §3 Canal A).
pub const DEFAULT_SHARE_TTL_SECONDS: i64 = 90 * 86_400;
/// Caducidad mínima que puede pedir un cliente con `ttl_seconds`.
pub const MIN_SHARE_TTL_SECONDS: i64 = 60;
/// Tope al configurar la caducidad del servidor (`SHARE_TTL_DAYS`): 365 días.
pub const MAX_SHARE_TTL_SECONDS: i64 = 365 * 86_400;
/// Tamaño máximo por defecto de cada PDF de imprenta temporal (64 MiB).
pub const DEFAULT_PRINT_FILE_MAX_BYTES: usize = 64 * 1024 * 1024;
/// Intervalo de la purga periódica de recursos caducados (6 horas, `SHARING_SPEC.md` §4).
pub const PURGE_INTERVAL: Duration = Duration::from_secs(6 * 3600);
/// Subidas (enlaces, buzones, sobres y PDF) permitidas por IP y minuto con la configuración por defecto.
pub const DEFAULT_UPLOADS_PER_MINUTE: u32 = 30;
/// Buzones compartidos que puede crear una IP cada [`SPACE_CREATION_WINDOW`]. Un buzón no caduca, así
/// que el límite de subidas por minuto no basta para que una sola IP no agote los del servidor.
pub const DEFAULT_SPACES_PER_IP_PER_DAY: u32 = 20;
pub const SPACE_CREATION_WINDOW: Duration = Duration::from_secs(86_400);
/// PDF de imprenta que el servidor recibe a la vez. Cada uno ocupa en memoria hasta
/// `print_file_max_bytes` mientras se comprueba su SHA-256.
pub const DEFAULT_CONCURRENT_PRINT_UPLOADS: usize = 2;
/// Tiempo máximo para recibir el cuerpo completo de un PDF de imprenta.
pub const DEFAULT_PRINT_UPLOAD_TIMEOUT: Duration = Duration::from_secs(600);
/// Segundos que se indican en `Retry-After` cuando no hay hueco para otra subida de PDF.
const PRINT_UPLOAD_RETRY_AFTER_SECONDS: &str = "30";

const PDF_MAGIC: &[u8] = b"%PDF-";
/// Cabecera en la que cada proxy inverso añade la dirección desde la que recibió la petición.
const FORWARDED_FOR_HEADER: &str = "x-forwarded-for";
/// A partir de este número de direcciones, el limitador descarta las ventanas ya vencidas.
const RATE_LIMITER_SWEEP_THRESHOLD: usize = 10_000;
/// Número máximo de direcciones que un limitador recuerda a la vez. Con el mapa lleno, una
/// dirección nueva se rechaza hasta que venzan ventanas: la memoria del limitador no crece más.
const RATE_LIMITER_MAX_TRACKED_CLIENTS: usize = 100_000;
/// Tiempo mínimo entre dos barridos de ventanas vencidas. El barrido recorre el mapa entero con
/// el cerrojo tomado, así que no se repite en cada petición.
const RATE_LIMITER_SWEEP_INTERVAL: Duration = Duration::from_secs(1);
/// Bits de una dirección IPv6 que identifican a un cliente: un abonado recibe normalmente un
/// prefijo /64 entero y puede usar cualquiera de sus direcciones.
const RATE_LIMITER_IPV6_PREFIX_BITS: u32 = 64;

/// Clave con la que el limitador cuenta a un cliente: su dirección IPv4, o el prefijo /64 de su
/// dirección IPv6. Una IPv4 escrita como IPv6 (`::ffff:a.b.c.d`) cuenta como esa IPv4.
fn rate_limit_key(client_ip: IpAddr) -> IpAddr {
    match client_ip.to_canonical() {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => {
            let prefix_mask = u128::MAX << (128 - RATE_LIMITER_IPV6_PREFIX_BITS);
            IpAddr::V6(Ipv6Addr::from(u128::from(v6) & prefix_mask))
        }
    }
}

struct RateLimiterBuckets {
    /// Inicio de la ventana en curso y peticiones contadas en ella, por cliente.
    windows: HashMap<IpAddr, (Instant, u32)>,
    last_sweep: Instant,
    #[cfg(test)]
    sweep_count: u64,
}

/// Limitador de tasa en memoria por dirección IP (ventana fija ligera sin dependencias externas).
pub struct IpRateLimiter {
    max_requests: u32,
    window: Duration,
    buckets: Mutex<RateLimiterBuckets>,
}

impl IpRateLimiter {
    pub fn new(max_requests: u32, window: Duration) -> Self {
        Self {
            max_requests,
            window,
            buckets: Mutex::new(RateLimiterBuckets {
                windows: HashMap::new(),
                last_sweep: Instant::now(),
                #[cfg(test)]
                sweep_count: 0,
            }),
        }
    }

    /// Cuenta una petición de `client_ip` y dice si cabe en su ventana.
    pub fn check_allowed(&self, client_ip: IpAddr) -> bool {
        self.check_allowed_at(client_ip, Instant::now())
    }

    fn check_allowed_at(&self, client_ip: IpAddr, now: Instant) -> bool {
        let Ok(mut guard) = self.buckets.lock() else {
            return false;
        };
        let key = rate_limit_key(client_ip);
        let window = self.window;

        // Solo una dirección nueva hace crecer el mapa: el barrido y el tope se comprueban
        // entonces, no en las peticiones de direcciones que ya tienen ventana.
        if !guard.windows.contains_key(&key) && guard.windows.len() >= RATE_LIMITER_SWEEP_THRESHOLD
        {
            if now.saturating_duration_since(guard.last_sweep) >= RATE_LIMITER_SWEEP_INTERVAL {
                guard
                    .windows
                    .retain(|_, (started, _)| now.saturating_duration_since(*started) < window);
                guard.last_sweep = now;
                #[cfg(test)]
                {
                    guard.sweep_count += 1;
                }
            }
            if guard.windows.len() >= RATE_LIMITER_MAX_TRACKED_CLIENTS {
                return false;
            }
        }

        let entry = guard.windows.entry(key).or_insert((now, 0));
        if now.saturating_duration_since(entry.0) >= window {
            *entry = (now, 1);
            true
        } else if entry.1 < self.max_requests {
            entry.1 += 1;
            true
        } else {
            false
        }
    }

    #[cfg(test)]
    fn tracked_clients(&self) -> usize {
        self.buckets
            .lock()
            .map(|guard| guard.windows.len())
            .unwrap_or_default()
    }

    #[cfg(test)]
    fn sweep_count(&self) -> u64 {
        self.buckets
            .lock()
            .map(|guard| guard.sweep_count)
            .unwrap_or_default()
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
    /// Caducidad de enlaces y sobres de buzón. Es el valor por defecto y también el máximo que puede
    /// pedir un cliente con `ttl_seconds` (`SHARE_TTL_DAYS` en el servidor).
    pub share_ttl_seconds: i64,
    /// Límite más estricto que `rate_limiter`, aplicado solo a las peticiones que escriben en el almacén.
    pub upload_rate_limiter: Arc<IpRateLimiter>,
    /// Límite de `POST /v1/spaces`, además del de subidas. Cuenta también los intentos fallidos.
    pub space_creation_limiter: Arc<IpRateLimiter>,
    /// Tamaño máximo de cada PDF de imprenta temporal.
    pub print_file_max_bytes: usize,
    /// Número de proxies inversos de confianza que hay delante del servidor
    /// (`RELAY_TRUSTED_PROXY_HOPS`). Con `0`, los límites de tasa usan la dirección del socket y la
    /// cabecera `X-Forwarded-For` se ignora. Ver [`resolve_client_ip`].
    pub trusted_proxy_hops: usize,
    /// Huecos para subidas simultáneas de PDF de imprenta ([`DEFAULT_CONCURRENT_PRINT_UPLOADS`]).
    pub print_upload_slots: Arc<tokio::sync::Semaphore>,
    /// Tiempo máximo para recibir el cuerpo de un PDF de imprenta.
    pub print_upload_timeout: Duration,
    /// Directivas de `Strict-Transport-Security`. Por defecto solo `max-age`.
    pub hsts_policy: HstsPolicy,
    /// Tiempo máximo sin recibir datos del cuerpo de una petición (`408 request_body_timeout`).
    pub body_idle_timeout: Duration,
    /// Tiempo máximo hasta que el servidor empieza a responder (`408 request_timeout`). No se
    /// aplica a la subida de PDF de imprenta, que tiene `print_upload_timeout`.
    pub request_timeout: Duration,
}

impl RelayAppState {
    pub fn new_in_memory() -> Self {
        Self::with_storage(Arc::new(InMemoryBlindStorage::new()))
    }

    /// Estado con la configuración por defecto sobre el almacén indicado (memoria o disco).
    pub fn with_storage(storage: Arc<dyn BlindStorage>) -> Self {
        Self {
            storage,
            print_provider: Arc::new(LocalEstimatorPrintProvider),
            rate_limiter: Arc::new(IpRateLimiter::new(120, Duration::from_secs(60))),
            max_blob_bytes: MAX_ENCRYPTED_BLOB_BYTES,
            qr_hub: Arc::new(QrSyncHub::default()),
            static_dir: None,
            share_ttl_seconds: DEFAULT_SHARE_TTL_SECONDS,
            upload_rate_limiter: Arc::new(IpRateLimiter::new(
                DEFAULT_UPLOADS_PER_MINUTE,
                Duration::from_secs(60),
            )),
            space_creation_limiter: Arc::new(IpRateLimiter::new(
                DEFAULT_SPACES_PER_IP_PER_DAY,
                SPACE_CREATION_WINDOW,
            )),
            print_file_max_bytes: DEFAULT_PRINT_FILE_MAX_BYTES,
            trusted_proxy_hops: 0,
            print_upload_slots: Arc::new(tokio::sync::Semaphore::new(
                DEFAULT_CONCURRENT_PRINT_UPLOADS,
            )),
            print_upload_timeout: DEFAULT_PRINT_UPLOAD_TIMEOUT,
            hsts_policy: HstsPolicy::default(),
            body_idle_timeout: DEFAULT_BODY_IDLE_TIMEOUT,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
        }
    }

    pub fn with_static_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.static_dir = dir;
        self
    }
}

pub(crate) fn json_error(status: StatusCode, error: &str, detail: impl Into<String>) -> Response {
    let body = ApiErrorBody {
        error: error.to_string(),
        detail: detail.into(),
    };
    (status, Json(body)).into_response()
}

/// Parámetros de `GET /v1/mailbox/{box_id}/items`.
#[derive(Debug, Deserialize)]
struct ListMailboxItemsQuery {
    /// Sobres por página: [`DEFAULT_MAILBOX_PAGE_SIZE`] si falta, como mucho [`MAX_MAILBOX_PAGE_SIZE`].
    limit: Option<usize>,
    /// `item_id` del último sobre de la página anterior.
    after: Option<String>,
}

/// Construye el `Router` completo del relay ciego en Axum (`SPEC.md` §7, `SHARING_SPEC.md` §3-§4).
pub fn build_relay_router(state: RelayAppState) -> Router {
    let body_limit = state.max_blob_bytes.saturating_add(65_536);
    let print_body_limit = state.print_file_max_bytes.saturating_add(65_536);
    // El límite de subidas se comprueba en una capa propia de cada ruta de escritura, antes de
    // que el manejador lea el cuerpo: una dirección que lo ha agotado recibe `429` sin que el
    // servidor reserve memoria para lo que envía.
    let upload_limit = middleware::from_fn_with_state(state.clone(), upload_rate_limit_middleware);

    Router::new()
        .route("/healthz", get(handle_healthz))
        .route("/s/{id}", get(web_static::handle_share_landing))
        .route("/b/{id}", get(web_static::handle_space_landing))
        .merge(spaces::routes(&state, upload_limit.clone()))
        .route("/v1/web/logout", post(web_static::handle_web_logout))
        .route(
            "/v1/share",
            post(handle_post_share).layer(upload_limit.clone()),
        )
        .route(
            "/v1/share/{id}",
            get(handle_get_share).delete(handle_delete_share),
        )
        .route(
            "/v1/mailbox",
            post(handle_register_mailbox).layer(upload_limit.clone()),
        )
        .route(
            "/v1/mailbox/{box_id}/pubkey",
            get(handle_get_mailbox_pubkey),
        )
        .route(
            "/v1/mailbox/{box_id}/items",
            post(handle_post_mailbox_item)
                .layer(upload_limit.clone())
                .get(handle_list_mailbox_items),
        )
        .route(
            "/v1/mailbox/{box_id}/items/{item_id}",
            get(handle_get_mailbox_item).delete(handle_delete_mailbox_item),
        )
        .route("/v1/qr/session", post(qr_sync::handle_create_qr_session))
        .route(
            "/v1/qr/session/{id}/pubkey",
            get(qr_sync::handle_get_qr_session_pubkey),
        )
        .route(
            "/v1/qr/session/{id}/approve",
            post(qr_sync::handle_approve_qr_session).layer(upload_limit.clone()),
        )
        .route(
            "/v1/qr/session/{id}/stream",
            get(qr_sync::handle_qr_session_stream),
        )
        .route(
            "/v1/qr/session/{id}/approval-token",
            put(qr_sync::handle_register_approval_token),
        )
        .route(
            "/v1/qr/code",
            post(qr_sync::handle_create_typed_code_session).layer(upload_limit.clone()),
        )
        .route(
            "/v1/qr/code/{code_id}/pubkey",
            get(qr_sync::handle_get_typed_code_pubkey),
        )
        .route(
            "/v1/qr/code/{code_id}/approve",
            post(qr_sync::handle_approve_typed_code_session).layer(upload_limit.clone()),
        )
        .route(
            "/v1/sync/{channel_id}",
            post(qr_sync::handle_post_sync_delta)
                .layer(upload_limit.clone())
                .get(qr_sync::handle_get_sync_deltas)
                .delete(qr_sync::handle_revoke_sync_channel),
        )
        .route("/v1/print/quote", post(handle_print_quote))
        .route(
            "/v1/print/checkout",
            // Cada pedido reserva sitio para dos PDF: cuenta en el límite de subidas.
            post(handle_print_checkout).layer(upload_limit.clone()),
        )
        .route(
            "/v1/print/files/{order_id}/{file_name}",
            // Los PDF de imprenta pesan más que un blob de receta: esta ruta tiene su propio límite de cuerpo.
            put(handle_put_print_file)
                .layer(DefaultBodyLimit::max(print_body_limit))
                .layer(upload_limit)
                .get(handle_get_print_file),
        )
        .fallback(web_static::handle_static_or_spa_fallback)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            rate_limit_middleware,
        ))
        .layer(DefaultBodyLimit::max(body_limit))
        // Los dos plazos van por dentro de las capas de cabeceras: sus respuestas `408` salen
        // con las mismas cabeceras de seguridad y de caché que el resto.
        .layer(middleware::from_fn_with_state(
            state.clone(),
            server::body_idle_timeout_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            server::request_timeout_middleware,
        ))
        .layer(middleware::from_fn(api_no_store_middleware))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            web_static::security_headers_middleware,
        ))
        .with_state(state)
}

/// Prefijo de las rutas de la API. Sus respuestas dependen de un estado que cambia (caducidad,
/// revocación, deltas nuevos), así que ninguna caché debe conservarlas.
const API_PATH_PREFIX: &str = "/v1/";

/// Añade `Cache-Control: no-store` a toda respuesta de la API que no fije su propia cabecera,
/// incluidos los errores y los `429` del limitador. Sin ella, el navegador o un proxy intermedio
/// pueden seguir entregando un enlace anulado o una lista de deltas antigua.
async fn api_no_store_middleware(request: axum::extract::Request, next: Next) -> Response {
    let is_api = request.uri().path().starts_with(API_PATH_PREFIX);
    let mut response = next.run(request).await;
    if is_api && !response.headers().contains_key(header::CACHE_CONTROL) {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("no-store"),
        );
    }
    response
}

/// Lanza la tarea que purga lo caducado cada `every` (en producción, [`PURGE_INTERVAL`]).
/// La primera pasada se ejecuta nada más arrancar.
pub fn spawn_periodic_purge(
    storage: Arc<dyn BlindStorage>,
    every: Duration,
) -> tokio::task::JoinHandle<()> {
    // `tokio::time::interval` no admite un periodo de cero.
    let period = if every.is_zero() {
        Duration::from_secs(1)
    } else {
        every
    };
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(period);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            let storage = Arc::clone(&storage);
            let now_unix = current_unix_seconds();
            match tokio::task::spawn_blocking(move || storage.purge_expired(now_unix)).await {
                Ok(Ok(report)) => {
                    if report.removed_anything() || report.failed_removals > 0 {
                        println!(
                            "Purga de caducados: {} enlaces, {} sobres de buzón, {} buzones sin actividad, {} pedidos de imprenta, {} buzones compartidos cerrados, {} peticiones de entrada, {} temporales, {} huérfanos ({} bytes huérfanos), {} bytes liberados, {} borrados fallidos",
                            report.shares_removed,
                            report.mailbox_items_removed,
                            report.mailboxes_removed,
                            report.print_orders_removed,
                            report.spaces_removed,
                            report.space_requests_removed,
                            report.stale_temp_files_removed,
                            report.orphan_files_removed,
                            report.orphan_bytes_freed,
                            report.bytes_freed,
                            report.failed_removals
                        );
                    }
                }
                Ok(Err(err)) => eprintln!("Error en la purga de caducados: {err}"),
                Err(err) => eprintln!("La tarea de purga terminó de forma anómala: {err}"),
            }
        }
    })
}

/// Lanza la tarea que elimina cada `every` los canales de sincronización inactivos o revocados
/// cuyo plazo ha vencido (en producción, [`SYNC_PURGE_INTERVAL`]).
pub fn spawn_periodic_sync_purge(
    hub: Arc<QrSyncHub>,
    every: Duration,
) -> tokio::task::JoinHandle<()> {
    // `tokio::time::interval` no admite un periodo de cero.
    let period = if every.is_zero() {
        Duration::from_secs(1)
    } else {
        every
    };
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(period);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            let removed = hub.purge_sync_channels(Instant::now());
            if removed > 0 {
                println!("Purga de canales de sincronización: {removed} eliminados");
            }
        }
    })
}

/// Ejecuta una operación síncrona del almacén fuera del runtime asíncrono.
pub(crate) async fn run_storage<T, F>(
    state: &RelayAppState,
    operation: F,
) -> Result<T, StorageError>
where
    T: Send + 'static,
    F: FnOnce(&dyn BlindStorage) -> Result<T, StorageError> + Send + 'static,
{
    let storage = Arc::clone(&state.storage);
    match tokio::task::spawn_blocking(move || operation(storage.as_ref())).await {
        Ok(result) => result,
        Err(join_err) => Err(StorageError::Task(join_err.to_string())),
    }
}

/// Traduce un error del almacén a respuesta HTTP. Los errores internos se registran en stderr y se
/// devuelven con un detalle genérico para no exponer rutas del servidor.
pub(crate) fn storage_error_response(err: &StorageError) -> Response {
    match err {
        StorageError::QuotaExceeded { .. } => json_error(
            StatusCode::INSUFFICIENT_STORAGE,
            "storage_quota_exceeded",
            "el servidor ha alcanzado su cuota de almacenamiento; inténtalo más tarde o comparte con un archivo .cocina",
        ),
        StorageError::MailboxAlreadyExists(id) => json_error(
            StatusCode::CONFLICT,
            "mailbox_already_exists",
            format!("el buzón '{id}' ya existe con otra clave pública"),
        ),
        StorageError::MailboxNotFound(_) => json_error(
            StatusCode::NOT_FOUND,
            "mailbox_not_found",
            "buzón no encontrado",
        ),
        StorageError::MailboxFull { .. } => json_error(
            StatusCode::INSUFFICIENT_STORAGE,
            "mailbox_full",
            "este buzón ya tiene el máximo de recetas pendientes de recoger; el organizador debe recogerlas antes de que lleguen más",
        ),
        StorageError::MailboxLimitReached { .. } => json_error(
            StatusCode::INSUFFICIENT_STORAGE,
            "mailbox_limit_reached",
            "el servidor ya tiene el máximo de buzones registrados; inténtalo más tarde",
        ),
        other => {
            eprintln!("Error del almacén del relay: {other}");
            json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "storage_error",
                "error interno del almacén del servidor",
            )
        }
    }
}

/// Dirección IP del cliente de una petición. La calcula [`rate_limit_middleware`] una vez y la deja
/// en las extensiones de la petición para los manejadores que aplican un límite propio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClientIp(pub IpAddr);

/// Resuelve la dirección IP a la que se aplican los límites de tasa.
///
/// Con `trusted_proxy_hops == 0` vale la dirección del socket y `X-Forwarded-For` se ignora: sin un
/// proxy de confianza delante, esa cabecera la escribe quien hace la petición.
///
/// Con `trusted_proxy_hops == n` (n ≥ 1) vale el n-ésimo valor de `X-Forwarded-For` contando desde
/// la derecha. Cada proxy añade al final la dirección desde la que recibió la petición, así que los
/// `n` últimos valores los han escrito los proxies de confianza y los anteriores los pudo enviar el
/// cliente. Si la cabecera tiene menos de `n` valores, o ese valor no es una dirección IP, vale la
/// dirección del socket (la del proxy): una cabecera manipulada no da al cliente una clave propia.
///
/// `peer` es `None` cuando el servidor se monta sin `ConnectInfo` (pruebas con `oneshot`); en ese
/// caso todas las peticiones cuentan como `127.0.0.1`.
pub fn resolve_client_ip(
    peer: Option<IpAddr>,
    headers: &HeaderMap,
    trusted_proxy_hops: usize,
) -> IpAddr {
    let socket_ip = peer
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
        .to_canonical();
    if trusted_proxy_hops == 0 {
        return socket_ip;
    }
    // Una línea de cabecera ilegible cuenta como un valor que no es una IP, para no desplazar
    // la posición de los valores que sí escribieron los proxies.
    let forwarded: Vec<&str> = headers
        .get_all(FORWARDED_FOR_HEADER)
        .iter()
        .map(|value| value.to_str().unwrap_or(""))
        .flat_map(|line| line.split(','))
        .map(str::trim)
        .collect();
    forwarded
        .len()
        .checked_sub(trusted_proxy_hops)
        .and_then(|index| forwarded.get(index))
        .and_then(|value| value.parse::<IpAddr>().ok())
        .map(|ip| ip.to_canonical())
        .unwrap_or(socket_ip)
}

/// Devuelve `429` si esta IP ha superado el límite de subidas por minuto.
fn upload_rate_limited(state: &RelayAppState, client_ip: ClientIp) -> Option<Response> {
    if state.upload_rate_limiter.check_allowed(client_ip.0) {
        None
    } else {
        Some(json_error(
            StatusCode::TOO_MANY_REQUESTS,
            "upload_rate_limit_exceeded",
            "demasiadas subidas desde esta dirección IP; reintenta en un minuto",
        ))
    }
}

/// Decodifica `base64url(BLAKE3(secreto))` y comprueba que mide 32 bytes.
pub(crate) fn parse_secret_hash(raw_b64: &str) -> Option<SecretHash> {
    let raw = decode_base64url(raw_b64).ok()?;
    if raw.len() != BLAKE3_HASH_BYTES {
        return None;
    }
    SecretHash::try_from(raw.as_slice()).ok()
}

/// Lee la cabecera `X-Delete-Secret`. Devuelve `(código, detalle)` de error para un `400` si falta o no es
/// el base64url de 32 bytes.
fn parse_delete_secret_header(
    headers: &HeaderMap,
) -> Result<Vec<u8>, (&'static str, &'static str)> {
    let Some(secret_b64) = headers
        .get(DELETE_SECRET_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Err(("missing_delete_secret", "falta la cabecera X-Delete-Secret"));
    };
    match decode_base64url(secret_b64) {
        Ok(raw) if raw.len() == DELETE_SECRET_BYTES => Ok(raw),
        _ => Err((
            "invalid_delete_secret_format",
            "X-Delete-Secret debe ser el base64url de un secreto de 32 bytes",
        )),
    }
}

/// Normaliza el título opcional de la vista previa: recorta espacios, trata el vacío como ausente y
/// rechaza caracteres de control o más de `MAX_PUBLIC_HINT_TITLE_CHARS` caracteres.
pub fn normalize_public_hint_title(raw: Option<&str>) -> Result<Option<String>, String> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if trimmed.chars().any(char::is_control) {
        return Err("public_hint_title no puede contener caracteres de control".to_string());
    }
    let char_count = trimmed.chars().count();
    if char_count > MAX_PUBLIC_HINT_TITLE_CHARS {
        return Err(format!(
            "public_hint_title admite como máximo {MAX_PUBLIC_HINT_TITLE_CHARS} caracteres (recibidos {char_count})"
        ));
    }
    Ok(Some(trimmed.to_string()))
}

/// Clave canónica de un buzón en el almacén. Los `box_id` no distinguen mayúsculas: así dos buzones no
/// pueden compartir directorio en sistemas de ficheros que no las distinguen (macOS, Windows).
fn mailbox_storage_key(box_id: &str) -> String {
    box_id.to_ascii_lowercase()
}

async fn rate_limit_middleware(
    State(state): State<RelayAppState>,
    mut request: axum::extract::Request,
    next: Next,
) -> Response {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|connect_info| connect_info.0.ip());
    let client_ip = ClientIp(resolve_client_ip(
        peer,
        request.headers(),
        state.trusted_proxy_hops,
    ));
    if !state.rate_limiter.check_allowed(client_ip.0) {
        return json_error(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limit_exceeded",
            "demasiadas peticiones desde esta dirección IP; reintenta en unos segundos",
        );
    }

    request.extensions_mut().insert(client_ip);
    next.run(request).await
}

/// Dirección del cliente que dejó [`rate_limit_middleware`]. Se recalcula solo si el router se montara
/// sin esa capa.
pub(crate) fn request_client_ip(
    state: &RelayAppState,
    request: &axum::extract::Request,
) -> ClientIp {
    request
        .extensions()
        .get::<ClientIp>()
        .copied()
        .unwrap_or_else(|| {
            let peer = request
                .extensions()
                .get::<ConnectInfo<SocketAddr>>()
                .map(|connect_info| connect_info.0.ip());
            ClientIp(resolve_client_ip(
                peer,
                request.headers(),
                state.trusted_proxy_hops,
            ))
        })
}

/// Capa de las rutas de escritura: devuelve `429` antes de leer el cuerpo si la dirección ha
/// agotado sus subidas del minuto.
async fn upload_rate_limit_middleware(
    State(state): State<RelayAppState>,
    request: axum::extract::Request,
    next: Next,
) -> Response {
    let client_ip = request_client_ip(&state, &request);
    if let Some(limited) = upload_rate_limited(&state, client_ip) {
        return limited;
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

struct MultipartShareFields<'a> {
    blob: &'a [u8],
    public_hint_title: Option<String>,
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn extract_multipart_boundary(content_type: &str) -> Option<String> {
    let mut parts = content_type.split(';');
    let media_type = parts.next()?.trim();
    if !media_type.eq_ignore_ascii_case("multipart/form-data") {
        return None;
    }
    for param in parts {
        let Some((key, raw_val)) = param.split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("boundary") {
            continue;
        }
        let trimmed = raw_val.trim();
        let unquoted = trimmed
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(trimmed);
        if unquoted.is_empty() || unquoted.len() > 200 || !unquoted.is_ascii() {
            return None;
        }
        return Some(unquoted.to_string());
    }
    None
}

fn parse_content_disposition_name(
    headers_bytes: &[u8],
) -> Result<Option<String>, (&'static str, &'static str)> {
    let headers_str = std::str::from_utf8(headers_bytes).map_err(|_| {
        (
            "invalid_multipart",
            "las cabeceras multipart deben ser UTF-8 válido",
        )
    })?;
    for line in headers_str.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if !name.trim().eq_ignore_ascii_case("content-disposition") {
            continue;
        }
        for param in value.split(';') {
            let Some((k, v)) = param.split_once('=') else {
                continue;
            };
            if !k.trim().eq_ignore_ascii_case("name") {
                continue;
            }
            let trimmed = v.trim();
            let unquoted = trimmed
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(trimmed);
            return Ok(Some(unquoted.to_string()));
        }
    }
    Ok(None)
}

fn find_next_multipart_boundary(slice: &[u8], delimiter: &[u8]) -> Option<(usize, usize)> {
    let mut offset = 0usize;
    while let Some(rel) = find_subslice(&slice[offset..], delimiter) {
        let delim_pos = offset + rel;
        let after = &slice[delim_pos + delimiter.len()..];
        let valid_suffix =
            after.starts_with(b"\r\n") || after.starts_with(b"\n") || after.starts_with(b"--");
        if valid_suffix {
            if delim_pos >= 2 && &slice[delim_pos - 2..delim_pos] == b"\r\n" {
                return Some((delim_pos - 2, delim_pos));
            }
            if delim_pos >= 1 && slice[delim_pos - 1] == b'\n' {
                return Some((delim_pos - 1, delim_pos));
            }
        }
        offset = delim_pos + 1;
    }
    None
}

fn parse_multipart_share<'a>(
    body: &'a [u8],
    boundary: &str,
) -> Result<MultipartShareFields<'a>, (&'static str, &'static str)> {
    let delimiter = format!("--{boundary}").into_bytes();
    let Some(first_pos) = find_subslice(body, &delimiter) else {
        return Err((
            "invalid_multipart",
            "cuerpo multipart sin delimitador inicial",
        ));
    };
    let after_first = &body[first_pos + delimiter.len()..];
    let mut cursor = if after_first.starts_with(b"\r\n") {
        first_pos + delimiter.len() + 2
    } else if after_first.starts_with(b"\n") {
        first_pos + delimiter.len() + 1
    } else if after_first.starts_with(b"--") {
        return Err((
            "missing_blob",
            "falta la parte 'blob' en el envío multipart",
        ));
    } else {
        return Err((
            "invalid_multipart",
            "delimitador inicial multipart mal formado",
        ));
    };

    let mut blob: Option<&'a [u8]> = None;
    let mut public_hint_title: Option<String> = None;

    loop {
        let Some((part_end, delim_pos_rel)) =
            find_next_multipart_boundary(&body[cursor..], &delimiter)
        else {
            return Err((
                "invalid_multipart",
                "falta el delimitador de cierre multipart",
            ));
        };
        let part = &body[cursor..cursor + part_end];
        let (sep_idx, sep_len) = match (
            find_subslice(part, b"\r\n\r\n"),
            find_subslice(part, b"\n\n"),
        ) {
            (Some(a), Some(b)) => {
                if a <= b {
                    (a, 4)
                } else {
                    (b, 2)
                }
            }
            (Some(a), None) => (a, 4),
            (None, Some(b)) => (b, 2),
            (None, None) => {
                return Err((
                    "invalid_multipart",
                    "parte multipart sin separador de cabeceras",
                ));
            }
        };

        let field_name = parse_content_disposition_name(&part[..sep_idx])?;
        let part_body = &part[sep_idx + sep_len..];
        match field_name.as_deref() {
            Some("blob") => {
                if blob.is_some() {
                    return Err(("invalid_multipart", "parte 'blob' duplicada en el envío"));
                }
                blob = Some(part_body);
            }
            Some("public_hint_title") => {
                let text = std::str::from_utf8(part_body).map_err(|_| {
                    (
                        "invalid_public_hint_title",
                        "public_hint_title debe ser UTF-8 válido",
                    )
                })?;
                public_hint_title = Some(text.to_string());
            }
            _ => {}
        }

        let after_delim = cursor + delim_pos_rel + delimiter.len();
        let rest = &body[after_delim..];
        if rest.starts_with(b"--") {
            break;
        } else if rest.starts_with(b"\r\n") {
            cursor = after_delim + 2;
        } else if rest.starts_with(b"\n") {
            cursor = after_delim + 1;
        } else {
            return Err(("invalid_multipart", "delimitador multipart mal formado"));
        }
    }

    let Some(blob) = blob else {
        return Err((
            "missing_blob",
            "falta la parte 'blob' en el envío multipart",
        ));
    };
    Ok(MultipartShareFields {
        blob,
        public_hint_title,
    })
}

async fn handle_post_share(
    State(state): State<RelayAppState>,
    Query(query): Query<ShareUploadQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::trim);

    let (blob_bytes, body_hint): (&[u8], Option<String>) = match content_type {
        Some(ct) if ct.to_ascii_lowercase().starts_with("multipart/form-data") => {
            let Some(boundary) = extract_multipart_boundary(ct) else {
                return json_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_multipart",
                    "cabecera Content-Type multipart/form-data sin boundary válido",
                );
            };
            match parse_multipart_share(&body, &boundary) {
                Ok(parsed) => (parsed.blob, parsed.public_hint_title),
                Err((code, detail)) => return json_error(StatusCode::BAD_REQUEST, code, detail),
            }
        }
        _ => (body.as_ref(), None),
    };

    // Un blob válido XChaCha20-Poly1305 contiene como mínimo nonce (24B) + tag (16B) + payload
    if blob_bytes.len() < XCHACHA20_NONCE_BYTES + 16 + 16 {
        return json_error(
            StatusCode::BAD_REQUEST,
            "blob_too_small",
            "el blob cifrado es inferior al tamaño mínimo de un sobre XChaCha20-Poly1305",
        );
    }
    if blob_bytes.len() > state.max_blob_bytes {
        return json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "blob_too_large",
            format!(
                "el blob supera el límite máximo de {} bytes",
                state.max_blob_bytes
            ),
        );
    }

    let delete_hash = match query
        .delete_hash
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        None => None,
        Some(raw) => match parse_secret_hash(raw) {
            Some(hash) => Some(hash),
            None => {
                return json_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_delete_hash",
                    "delete_hash debe ser el base64url de BLAKE3(delete_secret) (32 bytes)",
                );
            }
        },
    };
    let raw_hint = body_hint.as_deref().or(query.public_hint_title.as_deref());
    let public_hint_title = match normalize_public_hint_title(raw_hint) {
        Ok(title) => title,
        Err(detail) => {
            return json_error(StatusCode::BAD_REQUEST, "invalid_public_hint_title", detail);
        }
    };

    let max_ttl = state.share_ttl_seconds.max(MIN_SHARE_TTL_SECONDS);
    let ttl = query
        .ttl_seconds
        .unwrap_or(max_ttl)
        .clamp(MIN_SHARE_TTL_SECONDS, max_ttl);
    let now_unix = current_unix_seconds();
    let expires_at_unix = now_unix.saturating_add(ttl);
    let share_id = match generate_opaque_id() {
        Ok(id) => id,
        Err(err) => return storage_error_response(&err),
    };
    let size_bytes = blob_bytes.len();
    let revocable = delete_hash.is_some();

    let stored = StoredShareBlob {
        ciphertext: blob_bytes.to_vec(),
        expires_at_unix,
        delete_hash,
        public_hint_title: public_hint_title.clone(),
    };
    let id_for_storage = share_id.clone();
    let saved = run_storage(&state, move |storage| {
        storage.put_share(&id_for_storage, stored, now_unix)
    })
    .await;

    match saved {
        Ok(()) => (
            StatusCode::CREATED,
            Json(ShareUploadResponse {
                id: share_id,
                size_bytes,
                expires_at_unix,
                revocable,
                public_hint_title,
            }),
        )
            .into_response(),
        Err(err) => storage_error_response(&err),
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

    let now_unix = current_unix_seconds();
    match run_storage(&state, move |storage| storage.get_share(&id, now_unix)).await {
        Ok(Some(bytes)) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/octet-stream"),
                // El enlace puede anularse o caducar en cualquier momento: la descarga no se
                // guarda en ninguna caché, para que la anulación tenga efecto inmediato.
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response(),
        Ok(None) => json_error(
            StatusCode::NOT_FOUND,
            "not_found",
            "recurso no encontrado o expirado",
        ),
        Err(err) => storage_error_response(&err),
    }
}

/// `DELETE /v1/share/{id}` — "Anular enlace": borra el blob al instante si `X-Delete-Secret` es correcto.
async fn handle_delete_share(
    State(state): State<RelayAppState>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
) -> Response {
    if !is_safe_identifier(&id) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_id",
            "identificador inválido",
        );
    }
    let secret = match parse_delete_secret_header(&headers) {
        Ok(secret) => secret,
        Err((code, detail)) => return json_error(StatusCode::BAD_REQUEST, code, detail),
    };

    match run_storage(&state, move |storage| storage.delete_share(&id, &secret)).await {
        Ok(DeleteOutcome::Deleted) => StatusCode::NO_CONTENT.into_response(),
        Ok(DeleteOutcome::NotFound) => json_error(
            StatusCode::NOT_FOUND,
            "not_found",
            "recurso no encontrado o expirado",
        ),
        Ok(DeleteOutcome::Forbidden) => json_error(
            StatusCode::FORBIDDEN,
            "invalid_delete_secret",
            "el secreto de borrado no coincide o el enlace se creó sin delete_hash",
        ),
        Err(err) => storage_error_response(&err),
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

    let Some(owner_token_hash_b64) = req
        .owner_token_hash_b64
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "missing_owner_token_hash",
            "falta owner_token_hash_b64: el base64url de BLAKE3(owner_token)",
        );
    };
    let Some(owner_token_hash) = parse_secret_hash(owner_token_hash_b64) else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_owner_token_hash",
            "owner_token_hash_b64 debe ser el base64url de BLAKE3(owner_token) (32 bytes)",
        );
    };

    let box_key = mailbox_storage_key(&req.box_id);
    let now_unix = current_unix_seconds();
    let registered = run_storage(&state, move |storage| {
        storage.register_mailbox(&box_key, pubkey, Some(owner_token_hash), now_unix)
    })
    .await;

    match registered {
        Ok(()) => (
            StatusCode::CREATED,
            Json(RegisterMailboxResponse {
                box_id: req.box_id,
                pubkey_bytes: XWING_PUBLIC_KEY_BYTES,
            }),
        )
            .into_response(),
        Err(err) => storage_error_response(&err),
    }
}

async fn handle_get_mailbox_pubkey(
    State(state): State<RelayAppState>,
    AxumPath(box_id): AxumPath<String>,
) -> Response {
    if !is_safe_identifier(&box_id) {
        return json_error(StatusCode::BAD_REQUEST, "invalid_box_id", "box_id inválido");
    }

    let box_key = mailbox_storage_key(&box_id);
    match run_storage(&state, move |storage| storage.get_mailbox_pubkey(&box_key)).await {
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
        Err(err) => storage_error_response(&err),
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
    let now_unix = current_unix_seconds();
    let item = StoredMailboxItem {
        item_id: item_id.clone(),
        sealed_envelope: body.to_vec(),
        created_at_unix: now_unix,
        expires_at_unix: now_unix
            .saturating_add(state.share_ttl_seconds.max(MIN_SHARE_TTL_SECONDS)),
    };

    let box_key = mailbox_storage_key(&box_id);
    let appended = run_storage(&state, move |storage| {
        storage.append_mailbox_item(&box_key, item, now_unix)
    })
    .await;

    match appended {
        Ok(()) => (
            StatusCode::CREATED,
            Json(PostMailboxItemResponse {
                item_id,
                box_id,
                size_bytes,
            }),
        )
            .into_response(),
        Err(err) => storage_error_response(&err),
    }
}

/// `GET /v1/mailbox/{box_id}/items?limit=&after=` — Página de metadatos de los sobres del buzón.
/// No devuelve el contenido de los sobres: la respuesta ocupa unos cientos de bytes por sobre.
/// Exige el secreto del organizador en `X-Delete-Secret`.
async fn handle_list_mailbox_items(
    State(state): State<RelayAppState>,
    AxumPath(box_id): AxumPath<String>,
    Query(query): Query<ListMailboxItemsQuery>,
    headers: HeaderMap,
) -> Response {
    if !is_safe_identifier(&box_id) {
        return json_error(StatusCode::BAD_REQUEST, "invalid_box_id", "box_id inválido");
    }
    if query
        .after
        .as_deref()
        .is_some_and(|after| !is_safe_identifier(after))
    {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_cursor",
            "after debe ser el item_id del último sobre de la página anterior",
        );
    }
    let limit = query
        .limit
        .unwrap_or(DEFAULT_MAILBOX_PAGE_SIZE)
        .clamp(1, MAX_MAILBOX_PAGE_SIZE);

    let box_key = mailbox_storage_key(&box_id);
    let now_unix = current_unix_seconds();
    let after = query.after;
    let secret = parse_delete_secret_header(&headers).ok();
    let listed = run_storage(&state, move |storage| {
        match storage.check_mailbox_owner(&box_key, secret.as_deref())? {
            MailboxAccess::Granted => storage
                .list_mailbox_items(&box_key, now_unix, after.as_deref(), limit)
                .map(Some),
            MailboxAccess::Forbidden => Ok(None),
            MailboxAccess::NotFound => Err(StorageError::MailboxNotFound(box_key)),
        }
    })
    .await;

    match listed {
        Ok(None) => mailbox_forbidden(),
        Ok(Some(page)) => (
            StatusCode::OK,
            Json(ListMailboxItemsResponse {
                box_id,
                items: page.items,
                next_after: page.next_after,
            }),
        )
            .into_response(),
        Err(err) => storage_error_response(&err),
    }
}

/// Respuesta de listado y descarga cuando el secreto del organizador falta o no coincide.
fn mailbox_forbidden() -> Response {
    json_error(
        StatusCode::FORBIDDEN,
        "invalid_delete_secret",
        "falta el secreto del organizador, no coincide o el buzón se registró sin owner_token_hash_b64",
    )
}

/// `GET /v1/mailbox/{box_id}/items/{item_id}` — Descarga un sobre cifrado del buzón. Exige el
/// secreto del organizador en `X-Delete-Secret`.
async fn handle_get_mailbox_item(
    State(state): State<RelayAppState>,
    AxumPath((box_id, item_id)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if !is_safe_identifier(&box_id) || !is_safe_identifier(&item_id) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_id",
            "box_id o item_id inválido",
        );
    }

    let box_key = mailbox_storage_key(&box_id);
    let now_unix = current_unix_seconds();
    let secret = parse_delete_secret_header(&headers).ok();
    let fetched = run_storage(&state, move |storage| {
        match storage.check_mailbox_owner(&box_key, secret.as_deref())? {
            MailboxAccess::Granted => storage
                .get_mailbox_item(&box_key, &item_id, now_unix)
                .map(Ok),
            MailboxAccess::Forbidden => Ok(Err(())),
            MailboxAccess::NotFound => Ok(Ok(None)),
        }
    })
    .await;

    let fetched = match fetched {
        Ok(Ok(item)) => Ok(item),
        Ok(Err(())) => return mailbox_forbidden(),
        Err(err) => Err(err),
    };

    match fetched {
        Ok(Some(sealed_envelope)) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/octet-stream")],
            sealed_envelope,
        )
            .into_response(),
        Ok(None) => json_error(
            StatusCode::NOT_FOUND,
            "mailbox_item_not_found",
            "buzón o sobre no encontrado",
        ),
        Err(err) => storage_error_response(&err),
    }
}

/// `DELETE /v1/mailbox/{box_id}/items/{item_id}` — Confirmación de recepción del organizador: el sobre ya
/// está descargado y descifrado en su móvil, así que el servidor lo borra.
async fn handle_delete_mailbox_item(
    State(state): State<RelayAppState>,
    AxumPath((box_id, item_id)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if !is_safe_identifier(&box_id) || !is_safe_identifier(&item_id) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_id",
            "box_id o item_id inválido",
        );
    }
    let secret = match parse_delete_secret_header(&headers) {
        Ok(secret) => secret,
        Err((code, detail)) => return json_error(StatusCode::BAD_REQUEST, code, detail),
    };

    let box_key = mailbox_storage_key(&box_id);
    let deleted = run_storage(&state, move |storage| {
        storage.delete_mailbox_item(&box_key, &item_id, &secret)
    })
    .await;

    match deleted {
        Ok(DeleteOutcome::Deleted) => StatusCode::NO_CONTENT.into_response(),
        Ok(DeleteOutcome::NotFound) => json_error(
            StatusCode::NOT_FOUND,
            "not_found",
            "buzón o sobre no encontrado",
        ),
        Ok(DeleteOutcome::Forbidden) => json_error(
            StatusCode::FORBIDDEN,
            "invalid_delete_secret",
            "el secreto del organizador no coincide o el buzón se registró sin owner_token_hash_b64",
        ),
        Err(err) => storage_error_response(&err),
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
        Err(PrintProviderError::Unavailable(msg)) => json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "print_quote_unavailable",
            msg,
        ),
    }
}

/// `POST /v1/print/checkout` — Crea el pedido temporal y devuelve la URL de checkout del proveedor.
/// El servidor solo guarda los hashes SHA-256 declarados de los dos PDF y la caducidad del pedido.
///
/// Sin imprenta configurada responde `503 print_checkout_unavailable` y no registra el pedido, de
/// modo que `PUT /v1/print/files/...` no acepta ningún PDF.
async fn handle_print_checkout(
    State(state): State<RelayAppState>,
    Json(req): Json<PrintCheckoutRequest>,
) -> Response {
    if !is_sha256_hex(&req.interior_pdf_sha256) || !is_sha256_hex(&req.cover_pdf_sha256) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_checkout_spec",
            "los hashes SHA-256 de interior.pdf y cover.pdf deben ser 64 caracteres hexadecimales",
        );
    }

    let checkout = match state.print_provider.create_checkout(&req) {
        Ok(checkout) => checkout,
        Err(PrintProviderError::InvalidSpec(msg)) => {
            return json_error(StatusCode::BAD_REQUEST, "invalid_checkout_spec", msg);
        }
        Err(PrintProviderError::Upstream(msg)) => {
            return json_error(StatusCode::BAD_GATEWAY, "print_provider_error", msg);
        }
        Err(PrintProviderError::Unavailable(msg)) => {
            return json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "print_checkout_unavailable",
                msg,
            );
        }
    };

    if !is_safe_identifier(&checkout.order_id) {
        return json_error(
            StatusCode::BAD_GATEWAY,
            "print_provider_error",
            "el proveedor de impresión devolvió un identificador de pedido no válido",
        );
    }

    let record = PrintOrderRecord {
        order_id: checkout.order_id.clone(),
        interior_sha256_hex: req.interior_pdf_sha256.to_ascii_lowercase(),
        cover_sha256_hex: req.cover_pdf_sha256.to_ascii_lowercase(),
        expires_at_unix: current_unix_seconds()
            .saturating_add(i64::from(checkout.pdf_upload_ttl_seconds)),
    };
    match run_storage(&state, move |storage| storage.register_print_order(record)).await {
        Ok(()) => (StatusCode::CREATED, Json(checkout)).into_response(),
        Err(err) => storage_error_response(&err),
    }
}

enum PrintUploadOutcome {
    Stored { expires_at_unix: i64 },
    OrderNotFound,
}

/// Motivo por el que se abandona la lectura del cuerpo de un PDF de imprenta.
enum PrintBodyError {
    NotPdf,
    LengthMismatch,
    Transport,
}

/// Lee el cuerpo de un PDF de imprenta, que debe medir exactamente `declared_len` bytes, y
/// devuelve su contenido y su SHA-256. Deja de leer en cuanto ve que no empieza por `%PDF-` o
/// que llegan más bytes de los declarados.
async fn read_print_pdf_body(
    body: axum::body::Body,
    declared_len: usize,
) -> Result<(Vec<u8>, String), PrintBodyError> {
    let mut stream = body.into_data_stream();
    let mut pdf = Vec::with_capacity(declared_len);
    let mut hasher = Sha256::new();
    let mut magic_checked = false;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| PrintBodyError::Transport)?;
        if pdf.len().saturating_add(chunk.len()) > declared_len {
            return Err(PrintBodyError::LengthMismatch);
        }
        hasher.update(&chunk);
        pdf.extend_from_slice(&chunk);
        if !magic_checked && pdf.len() >= PDF_MAGIC.len() {
            if !pdf.starts_with(PDF_MAGIC) {
                return Err(PrintBodyError::NotPdf);
            }
            magic_checked = true;
        }
    }
    if pdf.len() != declared_len {
        return Err(PrintBodyError::LengthMismatch);
    }
    if !magic_checked {
        return Err(PrintBodyError::NotPdf);
    }
    Ok((pdf, storage::hex_lower(&hasher.finalize())))
}

/// `PUT /v1/print/files/{order_id}/{interior|cover}.pdf` — Sube un PDF temporal de un pedido ya creado.
/// Solo se acepta si su SHA-256 coincide con el declarado en `POST /v1/print/checkout`.
///
/// El cuerpo puede medir decenas de MiB, así que no se lee hasta haber comprobado todo lo que se
/// puede comprobar sin él: el límite de subidas (capa de la ruta), los identificadores, el tamaño
/// declarado, que el pedido existe y que hay hueco para otra subida simultánea.
async fn handle_put_print_file(
    State(state): State<RelayAppState>,
    AxumPath((order_id, file_name)): AxumPath<(String, String)>,
    request: axum::extract::Request,
) -> Response {
    if !is_safe_identifier(&order_id) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_order_id",
            "order_id inválido",
        );
    }
    let Some(kind) = PrintFileKind::from_file_name(&file_name) else {
        return json_error(
            StatusCode::NOT_FOUND,
            "print_file_not_found",
            "solo existen interior.pdf y cover.pdf",
        );
    };
    // Con `Content-Length` el tamaño es exacto; un cuerpo sin longitud declarada (por ejemplo,
    // `Transfer-Encoding: chunked`) se rechaza porque obligaría a leer sin saber cuánto llega.
    let Some(declared_len) = request
        .body()
        .size_hint()
        .exact()
        .and_then(|len| usize::try_from(len).ok())
    else {
        return json_error(
            StatusCode::LENGTH_REQUIRED,
            "content_length_required",
            "la subida de un PDF necesita la cabecera Content-Length",
        );
    };
    if declared_len > state.print_file_max_bytes {
        return json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "pdf_too_large",
            format!(
                "el PDF supera el límite máximo de {} bytes",
                state.print_file_max_bytes
            ),
        );
    }

    let now_unix = current_unix_seconds();
    let order_id_for_lookup = order_id.clone();
    let order = match run_storage(&state, move |storage| {
        storage.get_print_order(&order_id_for_lookup, now_unix)
    })
    .await
    {
        Ok(Some(order)) => order,
        Ok(None) => {
            return json_error(
                StatusCode::NOT_FOUND,
                "print_order_not_found",
                "pedido de imprenta no encontrado o caducado",
            );
        }
        Err(err) => return storage_error_response(&err),
    };

    // El hueco se conserva hasta que el PDF queda guardado o se rechaza.
    let Ok(_upload_slot) = Arc::clone(&state.print_upload_slots).try_acquire_owned() else {
        let mut response = json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "print_upload_busy",
            "el servidor está recibiendo otros PDF de imprenta; reintenta en unos segundos",
        );
        response.headers_mut().insert(
            header::RETRY_AFTER,
            header::HeaderValue::from_static(PRINT_UPLOAD_RETRY_AFTER_SECONDS),
        );
        return response;
    };

    let (pdf, actual_sha256) = match tokio::time::timeout(
        state.print_upload_timeout,
        read_print_pdf_body(request.into_body(), declared_len),
    )
    .await
    {
        Ok(Ok(read)) => read,
        Ok(Err(PrintBodyError::NotPdf)) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                "invalid_pdf",
                "el cuerpo no empieza por la cabecera %PDF-",
            );
        }
        Ok(Err(PrintBodyError::LengthMismatch)) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                "body_length_mismatch",
                "el cuerpo no mide lo que declara Content-Length",
            );
        }
        Ok(Err(PrintBodyError::Transport)) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                "upload_interrupted",
                "la subida se interrumpió antes de recibir el PDF completo",
            );
        }
        Err(_) => {
            return json_error(
                StatusCode::REQUEST_TIMEOUT,
                "upload_timeout",
                "la subida del PDF ha tardado demasiado",
            );
        }
    };

    let expected_sha256 = match kind {
        PrintFileKind::Interior => &order.interior_sha256_hex,
        PrintFileKind::Cover => &order.cover_sha256_hex,
    };
    if &actual_sha256 != expected_sha256 {
        return json_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "pdf_hash_mismatch",
            "el SHA-256 del PDF no coincide con el declarado al crear el pedido",
        );
    }

    let size_bytes = pdf.len();
    let expires_at_unix = order.expires_at_unix;
    let order_id_for_storage = order_id.clone();
    let outcome = run_storage(&state, move |storage| {
        // El pedido pudo caducar mientras llegaba el cuerpo: `put_print_file` lo vuelve a comprobar.
        let now_unix = current_unix_seconds();
        if storage.put_print_file(&order_id_for_storage, kind, pdf, now_unix)? {
            Ok(PrintUploadOutcome::Stored { expires_at_unix })
        } else {
            Ok(PrintUploadOutcome::OrderNotFound)
        }
    })
    .await;

    match outcome {
        Ok(PrintUploadOutcome::Stored { expires_at_unix }) => (
            StatusCode::CREATED,
            Json(PrintFileUploadResponse {
                order_id,
                file_name: kind.file_name().to_string(),
                size_bytes,
                expires_at_unix,
            }),
        )
            .into_response(),
        Ok(PrintUploadOutcome::OrderNotFound) => json_error(
            StatusCode::NOT_FOUND,
            "print_order_not_found",
            "pedido de imprenta no encontrado o caducado",
        ),
        Err(err) => storage_error_response(&err),
    }
}

/// `GET /v1/print/files/{order_id}/{interior|cover}.pdf` — URL temporal que descarga el proveedor de impresión.
///
/// Se sirve con `Content-Disposition: attachment`: el PDF no va cifrado y lo ha subido un cliente
/// anónimo, así que el navegador lo guarda en disco en lugar de mostrarlo dentro del sitio.
async fn handle_get_print_file(
    State(state): State<RelayAppState>,
    AxumPath((order_id, file_name)): AxumPath<(String, String)>,
) -> Response {
    let kind = PrintFileKind::from_file_name(&file_name);
    let (true, Some(kind)) = (is_safe_identifier(&order_id), kind) else {
        return json_error(
            StatusCode::NOT_FOUND,
            "print_file_not_found",
            "PDF de imprenta no encontrado o caducado",
        );
    };

    let now_unix = current_unix_seconds();
    let fetched = run_storage(&state, move |storage| {
        storage.get_print_file(&order_id, kind, now_unix)
    })
    .await;

    match fetched {
        Ok(Some(bytes)) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/pdf"),
                (header::CONTENT_DISPOSITION, kind.attachment_disposition()),
                (header::CACHE_CONTROL, "private, no-store"),
            ],
            bytes,
        )
            .into_response(),
        Ok(None) => json_error(
            StatusCode::NOT_FOUND,
            "print_file_not_found",
            "PDF de imprenta no encontrado o caducado",
        ),
        Err(err) => storage_error_response(&err),
    }
}

pub(crate) fn is_safe_identifier(s: &str) -> bool {
    let len = s.len();
    (3..=64).contains(&len)
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La página de privacidad dice cuántos días se guarda una receta enviada: debe ser el plazo real.
    #[test]
    fn privacy_page_states_the_real_share_retention() {
        let days = DEFAULT_SHARE_TTL_SECONDS / 86_400;
        let page = include_str!("../../../apps/ui-shared/src/legal.ts");
        let compose = include_str!("../../../docker-compose.yml");
        assert!(page.contains(&format!("SHARE_DAYS = {days};")));
        assert!(compose.contains(&format!("SHARE_TTL_DAYS: \"{days}\"")));
    }

    #[test]
    fn public_hint_title_is_trimmed_and_bounded_to_70_chars() {
        assert_eq!(normalize_public_hint_title(None), Ok(None));
        assert_eq!(normalize_public_hint_title(Some("   ")), Ok(None));
        assert_eq!(
            normalize_public_hint_title(Some("  Croquetas de la Abuela — 4 raciones  ")),
            Ok(Some("Croquetas de la Abuela — 4 raciones".to_string()))
        );
        // El límite se mide en caracteres, no en bytes.
        assert!(normalize_public_hint_title(Some(&"ñ".repeat(70))).is_ok());
        assert!(normalize_public_hint_title(Some(&"ñ".repeat(71))).is_err());
        assert!(normalize_public_hint_title(Some("dos\nlíneas")).is_err());
        assert!(normalize_public_hint_title(Some("tab\tulado")).is_err());
    }

    #[test]
    fn delete_secret_header_must_be_base64url_of_32_bytes() {
        let mut headers = HeaderMap::new();
        assert_eq!(
            parse_delete_secret_header(&headers).map_err(|(code, _)| code),
            Err("missing_delete_secret")
        );

        let valid = recetario_crypto::encode_base64url(&[5_u8; DELETE_SECRET_BYTES]);
        headers.insert(
            DELETE_SECRET_HEADER,
            valid.parse().expect("valor de cabecera"),
        );
        assert_eq!(
            parse_delete_secret_header(&headers).map_err(|(code, _)| code),
            Ok(vec![5_u8; DELETE_SECRET_BYTES])
        );

        let short = recetario_crypto::encode_base64url(&[5_u8; 31]);
        headers.insert(
            DELETE_SECRET_HEADER,
            short.parse().expect("valor de cabecera"),
        );
        assert_eq!(
            parse_delete_secret_header(&headers).map_err(|(code, _)| code),
            Err("invalid_delete_secret_format")
        );
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().expect("dirección IP")
    }

    /// Dirección IPv4 distinta para cada `n`.
    fn numbered_ipv4(n: u32) -> IpAddr {
        IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + n))
    }

    #[test]
    fn rate_limiter_blocks_after_limit_and_forgets_stale_clients() {
        let limiter = IpRateLimiter::new(2, Duration::from_millis(20));
        assert!(limiter.check_allowed(ip("203.0.113.1")));
        assert!(limiter.check_allowed(ip("203.0.113.1")));
        assert!(!limiter.check_allowed(ip("203.0.113.1")));
        assert!(limiter.check_allowed(ip("203.0.113.2")));

        std::thread::sleep(Duration::from_millis(30));
        assert!(limiter.check_allowed(ip("203.0.113.1")));
    }

    #[test]
    fn rate_limiter_sweeps_at_most_once_per_interval() {
        let limiter = IpRateLimiter::new(5, Duration::from_secs(60));
        let start = Instant::now();
        for n in 0..20_000 {
            assert!(limiter.check_allowed_at(numbered_ipv4(n), start));
        }
        // Creado hace menos de un intervalo: todavía no ha barrido.
        assert_eq!(limiter.sweep_count(), 0);

        // Pasado el intervalo, 1.000 direcciones nuevas provocan un solo barrido.
        let later = start + RATE_LIMITER_SWEEP_INTERVAL * 2;
        for n in 20_000..21_000 {
            assert!(limiter.check_allowed_at(numbered_ipv4(n), later));
        }
        assert_eq!(limiter.sweep_count(), 1);

        // Las peticiones de direcciones ya conocidas no barren nunca.
        let much_later = later + RATE_LIMITER_SWEEP_INTERVAL * 2;
        for n in 0..1_000 {
            assert!(limiter.check_allowed_at(numbered_ipv4(n), much_later));
        }
        assert_eq!(limiter.sweep_count(), 1);

        // Otra dirección nueva, pasado otro intervalo, barre por segunda vez. Ninguna ventana
        // había vencido, así que no se ha olvidado a nadie.
        assert!(limiter.check_allowed_at(numbered_ipv4(21_000), much_later));
        assert_eq!(limiter.sweep_count(), 2);
        assert_eq!(limiter.tracked_clients(), 21_001);
    }

    #[test]
    fn rate_limiter_never_tracks_more_than_cap() {
        let window = Duration::from_secs(60);
        let limiter = IpRateLimiter::new(5, window);
        let start = Instant::now();
        let cap = u32::try_from(RATE_LIMITER_MAX_TRACKED_CLIENTS).expect("tope");
        for n in 0..cap {
            assert!(limiter.check_allowed_at(numbered_ipv4(n), start));
        }
        assert_eq!(limiter.tracked_clients(), RATE_LIMITER_MAX_TRACKED_CLIENTS);

        // Con el mapa lleno, una dirección nueva se rechaza y no se guarda, también después de
        // un barrido que no encuentra ventanas vencidas.
        assert!(!limiter.check_allowed_at(numbered_ipv4(cap), start));
        let after_sweep_interval = start + RATE_LIMITER_SWEEP_INTERVAL * 2;
        assert!(!limiter.check_allowed_at(numbered_ipv4(cap + 1), after_sweep_interval));
        assert_eq!(limiter.tracked_clients(), RATE_LIMITER_MAX_TRACKED_CLIENTS);

        // Las direcciones que ya tenían ventana siguen atendidas.
        assert!(limiter.check_allowed_at(numbered_ipv4(0), after_sweep_interval));

        // Vencidas las ventanas, el barrido libera el mapa y la dirección nueva entra.
        let next_window = start + window + RATE_LIMITER_SWEEP_INTERVAL * 2;
        assert!(limiter.check_allowed_at(numbered_ipv4(cap), next_window));
        assert_eq!(limiter.tracked_clients(), 1);
    }

    #[test]
    fn rate_limiter_groups_ipv6_by_prefix() {
        let limiter = IpRateLimiter::new(2, Duration::from_secs(60));
        // Tres direcciones del mismo /64 comparten contador.
        assert!(limiter.check_allowed(ip("2001:db8:1:2::1")));
        assert!(limiter.check_allowed(ip("2001:db8:1:2:ffff:ffff:ffff:ffff")));
        assert!(!limiter.check_allowed(ip("2001:db8:1:2:abcd::9")));
        // Otro /64 tiene el suyo.
        assert!(limiter.check_allowed(ip("2001:db8:1:3::1")));
        assert_eq!(limiter.tracked_clients(), 2);

        // Una IPv4 y la misma escrita como IPv6 son el mismo cliente.
        assert!(limiter.check_allowed(ip("203.0.113.9")));
        assert!(limiter.check_allowed(ip("::ffff:203.0.113.9")));
        assert!(!limiter.check_allowed(ip("203.0.113.9")));
        // Dos IPv4 vecinas no se agrupan.
        assert!(limiter.check_allowed(ip("203.0.113.10")));
    }

    #[test]
    fn client_ip_comes_from_the_socket_unless_proxies_are_trusted() {
        let peer: IpAddr = "198.51.100.7".parse().expect("ip");
        let mut headers = HeaderMap::new();
        headers.insert(
            FORWARDED_FOR_HEADER,
            "203.0.113.1, 203.0.113.9, 10.0.0.9"
                .parse()
                .expect("valor de cabecera"),
        );

        // Sin proxy de confianza la cabecera no cuenta.
        assert_eq!(resolve_client_ip(Some(peer), &headers, 0), peer);
        assert_eq!(
            resolve_client_ip(None, &headers, 0),
            IpAddr::V4(Ipv4Addr::LOCALHOST)
        );

        // Con n proxies de confianza vale el n-ésimo valor desde la derecha.
        let expect = |hops: usize, ip: &str| {
            assert_eq!(
                resolve_client_ip(Some(peer), &headers, hops),
                ip.parse::<IpAddr>().expect("ip")
            );
        };
        expect(1, "10.0.0.9");
        expect(2, "203.0.113.9");
        expect(3, "203.0.113.1");
        // La cabecera tiene menos valores que proxies declarados: vale el socket.
        expect(4, "198.51.100.7");

        // Varias líneas de cabecera se leen como una sola lista, en orden.
        let mut split = HeaderMap::new();
        split.append(
            FORWARDED_FOR_HEADER,
            "203.0.113.1".parse().expect("valor de cabecera"),
        );
        split.append(
            FORWARDED_FOR_HEADER,
            "203.0.113.9".parse().expect("valor de cabecera"),
        );
        assert_eq!(
            resolve_client_ip(Some(peer), &split, 1),
            "203.0.113.9".parse::<IpAddr>().expect("ip")
        );

        // Un valor que no es una dirección IP no se usa como clave.
        let mut garbage = HeaderMap::new();
        garbage.insert(
            FORWARDED_FOR_HEADER,
            "203.0.113.1, no-es-una-ip"
                .parse()
                .expect("valor de cabecera"),
        );
        assert_eq!(resolve_client_ip(Some(peer), &garbage, 1), peer);

        // Una IPv4 recibida por un socket IPv6 de doble pila se normaliza a IPv4.
        let mapped: IpAddr = "::ffff:198.51.100.7".parse().expect("ip");
        assert_eq!(resolve_client_ip(Some(mapped), &HeaderMap::new(), 0), peer);
    }

    #[test]
    fn mailbox_ids_are_case_insensitive_and_sha256_hex_is_validated() {
        assert_eq!(
            mailbox_storage_key("Libro-Navidad_2026"),
            "libro-navidad_2026"
        );
        assert!(is_sha256_hex(&"a1".repeat(32)));
        assert!(!is_sha256_hex(&"g1".repeat(32)));
        assert!(!is_sha256_hex(&"a1".repeat(31)));
    }
}
