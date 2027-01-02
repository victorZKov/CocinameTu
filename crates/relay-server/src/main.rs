#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

use std::env;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use recetario_relay_server::{
    build_relay_router, serve_relay, spawn_periodic_purge, spawn_periodic_sync_purge,
    validate_static_dir, BlindStorage, FilesystemBlindStorage, HostedCheckoutPrintProvider,
    HstsPolicy, InMemoryBlindStorage, IpRateLimiter, LocalEstimatorPrintProvider, MailboxRetention,
    PrintProvider, PrintProviderError, QrSyncHub, RelayAppState, ServerLimits, SpaceLimits,
    SyncLimits, DEFAULT_BODY_IDLE_TIMEOUT, DEFAULT_CONCURRENT_PRINT_UPLOADS,
    DEFAULT_HEADER_READ_TIMEOUT, DEFAULT_MAX_CONNECTIONS, DEFAULT_MAX_MAILBOXES,
    DEFAULT_PRINT_FILE_MAX_BYTES, DEFAULT_PRINT_UPLOAD_TIMEOUT, DEFAULT_QR_SESSION_TTL_SECONDS,
    DEFAULT_REQUEST_TIMEOUT, DEFAULT_SPACES_PER_IP_PER_DAY, DEFAULT_SYNC_MAX_TOTAL_BYTES,
    DEFAULT_UPLOADS_PER_MINUTE, MAX_ENCRYPTED_BLOB_BYTES, MAX_SHARE_TTL_SECONDS, PURGE_INTERVAL,
    SPACE_CREATION_WINDOW, SYNC_PURGE_INTERVAL,
};

const DEFAULT_MAX_STORAGE_GB: f64 = 20.0;
const DEFAULT_SHARE_TTL_DAYS: u32 = 90;
const DEFAULT_PUBLIC_BASE_URL: &str = "https://cocinametu.es";
const DEFAULT_SHUTDOWN_TIMEOUT_SECS: u64 = 20;
const BYTES_PER_GIB: f64 = 1_073_741_824.0;
const BYTES_PER_MIB: usize = 1024 * 1024;
/// Tope de `RELAY_TRUSTED_PROXY_HOPS`: una cadena más larga indica un error de configuración.
const MAX_TRUSTED_PROXY_HOPS: usize = 8;

/// Configuración del relay leída de variables de entorno.
struct RelayConfig {
    bind_addr: SocketAddr,
    data_dir: Option<PathBuf>,
    static_dir: Option<PathBuf>,
    max_storage_bytes: u64,
    share_ttl_seconds: i64,
    max_mailboxes: u64,
    space_limits: SpaceLimits,
    spaces_per_ip_per_day: u32,
    print_file_max_bytes: usize,
    print_checkout_base_url: Option<String>,
    print_checkout_merchant_id: Option<String>,
    public_base_url: String,
    shutdown_timeout: Duration,
    trusted_proxy_hops: usize,
    sync_max_total_bytes: usize,
    hsts_policy: HstsPolicy,
    server_limits: ServerLimits,
    body_idle_timeout: Duration,
    request_timeout: Duration,
}

fn non_empty_env(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Lee una variable de entorno opcional y la convierte; un valor presente pero ilegible es un error de
/// configuración, no un motivo para usar el valor por defecto en silencio.
fn parse_env<T: FromStr>(name: &str) -> Result<Option<T>, String> {
    match non_empty_env(name) {
        None => Ok(None),
        Some(raw) => raw
            .parse::<T>()
            .map(Some)
            .map_err(|_| format!("valor no válido en {name}: '{raw}'")),
    }
}

/// Lee una variable de entorno de sí o no. Sin valor es `false`; admite `1`/`true` y `0`/`false`.
fn parse_bool_env(name: &str) -> Result<bool, String> {
    match non_empty_env(name) {
        None => Ok(false),
        Some(raw) => parse_bool_value(&raw)
            .ok_or_else(|| format!("valor no válido en {name}: '{raw}' (use 1, true, 0 o false)")),
    }
}

fn parse_bool_value(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" => Some(true),
        "0" | "false" => Some(false),
        _ => None,
    }
}

/// Lee una duración en segundos. Sin valor vale `default`; `0` es un error, porque un plazo de
/// cero cortaría todas las peticiones.
fn parse_seconds_env(name: &str, default: Duration) -> Result<Duration, String> {
    match parse_env::<u64>(name)? {
        None => Ok(default),
        Some(0) => Err(format!("{name} debe ser mayor que 0")),
        Some(secs) => Ok(Duration::from_secs(secs)),
    }
}

/// Lee un tope entero. Sin valor vale `default`; `0` y lo que pase de `max` son un error.
fn parse_limit_env(name: &str, default: u64, max: u64) -> Result<u64, String> {
    match parse_env::<u64>(name)? {
        None => Ok(default),
        Some(value) if (1..=max).contains(&value) => Ok(value),
        Some(_) if max == u64::MAX => Err(format!("{name} debe ser mayor que 0")),
        Some(value) => Err(format!(
            "{name} debe estar entre 1 y {max} (recibido {value})"
        )),
    }
}

/// Topes de los buzones compartidos. Los de miembros y apuntes no pueden pasar de los del formato.
fn load_space_limits() -> Result<SpaceLimits, String> {
    let default = SpaceLimits::default();
    let max_members = u64::try_from(default.max_members).unwrap_or(u64::MAX);
    let max_members = parse_limit_env("RELAY_SPACE_MAX_MEMBERS", max_members, max_members)?;
    let max_total_bytes = match parse_env::<f64>("RELAY_SPACES_MAX_STORAGE_GB")? {
        None => default.max_total_bytes,
        Some(gb) if gb.is_finite() && gb > 0.0 => (gb * BYTES_PER_GIB) as u64,
        Some(gb) => {
            return Err(format!(
                "RELAY_SPACES_MAX_STORAGE_GB debe ser un número positivo (recibido {gb})"
            ));
        }
    };
    Ok(SpaceLimits {
        max_spaces: parse_limit_env("RELAY_MAX_SPACES", default.max_spaces, u64::MAX)?,
        max_members: usize::try_from(max_members).unwrap_or(default.max_members),
        max_recipes: parse_limit_env("RELAY_SPACE_MAX_RECIPES", default.max_recipes, u64::MAX)?,
        max_space_bytes: match parse_env::<u64>("RELAY_SPACE_MAX_MB")? {
            None => default.max_space_bytes,
            Some(0) => return Err("RELAY_SPACE_MAX_MB debe ser mayor que 0".to_string()),
            Some(megabytes) => megabytes.saturating_mul(1024 * 1024),
        },
        max_requests: parse_limit_env("RELAY_SPACE_MAX_REQUESTS", default.max_requests, u64::MAX)?,
        max_events: parse_limit_env(
            "RELAY_SPACE_MAX_EVENTS",
            default.max_events,
            default.max_events,
        )?,
        max_total_bytes,
    })
}

fn load_config() -> Result<RelayConfig, String> {
    let bind_addr = parse_env::<SocketAddr>("RELAY_BIND_ADDR")?
        .unwrap_or_else(|| SocketAddr::from(([127, 0, 0, 1], 8787)));

    // `DATA_DIR` es el nombre que usa `SHARING_SPEC.md`; `RELAY_DATA_DIR` es el de fases anteriores.
    let data_dir = non_empty_env("RELAY_DATA_DIR")
        .or_else(|| non_empty_env("DATA_DIR"))
        .map(PathBuf::from);

    let max_storage_gb = parse_env::<f64>("MAX_STORAGE_GB")?.unwrap_or(DEFAULT_MAX_STORAGE_GB);
    if !max_storage_gb.is_finite() || max_storage_gb <= 0.0 {
        return Err(format!(
            "MAX_STORAGE_GB debe ser un número positivo (recibido {max_storage_gb})"
        ));
    }
    let max_storage_bytes = (max_storage_gb * BYTES_PER_GIB) as u64;

    let share_ttl_days = parse_env::<u32>("SHARE_TTL_DAYS")?.unwrap_or(DEFAULT_SHARE_TTL_DAYS);
    let share_ttl_seconds = i64::from(share_ttl_days) * 86_400;
    if share_ttl_days == 0 || share_ttl_seconds > MAX_SHARE_TTL_SECONDS {
        return Err(format!(
            "SHARE_TTL_DAYS debe estar entre 1 y {} días (recibido {share_ttl_days})",
            MAX_SHARE_TTL_SECONDS / 86_400
        ));
    }

    let max_mailboxes = match parse_env::<u64>("RELAY_MAX_MAILBOXES")? {
        None => DEFAULT_MAX_MAILBOXES,
        Some(0) => return Err("RELAY_MAX_MAILBOXES debe ser mayor que 0".to_string()),
        Some(count) => count,
    };

    let spaces_per_ip_per_day = match parse_env::<u32>("RELAY_SPACES_PER_IP_PER_DAY")? {
        None => DEFAULT_SPACES_PER_IP_PER_DAY,
        Some(0) => return Err("RELAY_SPACES_PER_IP_PER_DAY debe ser mayor que 0".to_string()),
        Some(count) => count,
    };

    let print_file_max_bytes = match parse_env::<usize>("PRINT_MAX_PDF_MB")? {
        None => DEFAULT_PRINT_FILE_MAX_BYTES,
        Some(0) => return Err("PRINT_MAX_PDF_MB debe ser mayor que 0".to_string()),
        Some(megabytes) => megabytes.saturating_mul(BYTES_PER_MIB),
    };

    let shutdown_timeout_secs = match parse_env::<u64>("RELAY_SHUTDOWN_TIMEOUT_SECS")? {
        None => DEFAULT_SHUTDOWN_TIMEOUT_SECS,
        Some(0) => return Err("RELAY_SHUTDOWN_TIMEOUT_SECS debe ser mayor que 0".to_string()),
        Some(secs) => secs,
    };

    let static_dir = non_empty_env("RELAY_STATIC_DIR").map(PathBuf::from);
    if let Some(ref dir) = static_dir {
        validate_static_dir(dir)?;
    }

    let trusted_proxy_hops = parse_env::<usize>("RELAY_TRUSTED_PROXY_HOPS")?.unwrap_or(0);
    if trusted_proxy_hops > MAX_TRUSTED_PROXY_HOPS {
        return Err(format!(
            "RELAY_TRUSTED_PROXY_HOPS debe estar entre 0 y {MAX_TRUSTED_PROXY_HOPS} (recibido {trusted_proxy_hops})"
        ));
    }

    let sync_max_total_bytes = match parse_env::<usize>("RELAY_SYNC_MAX_MEMORY_MB")? {
        None => DEFAULT_SYNC_MAX_TOTAL_BYTES,
        Some(0) => return Err("RELAY_SYNC_MAX_MEMORY_MB debe ser mayor que 0".to_string()),
        Some(megabytes) => megabytes.saturating_mul(BYTES_PER_MIB),
    };

    let hsts_policy = HstsPolicy::new(
        parse_bool_env("RELAY_HSTS_INCLUDE_SUBDOMAINS")?,
        parse_bool_env("RELAY_HSTS_PRELOAD")?,
    )
    .map_err(|err| err.to_string())?;

    let server_limits = ServerLimits {
        header_read_timeout: parse_seconds_env(
            "RELAY_HEADER_READ_TIMEOUT_SECS",
            DEFAULT_HEADER_READ_TIMEOUT,
        )?,
        max_connections: match parse_env::<usize>("RELAY_MAX_CONNECTIONS")? {
            None => DEFAULT_MAX_CONNECTIONS,
            Some(0) => return Err("RELAY_MAX_CONNECTIONS debe ser mayor que 0".to_string()),
            Some(connections) => connections,
        },
    };
    let body_idle_timeout =
        parse_seconds_env("RELAY_BODY_IDLE_TIMEOUT_SECS", DEFAULT_BODY_IDLE_TIMEOUT)?;
    let request_timeout = parse_seconds_env("RELAY_REQUEST_TIMEOUT_SECS", DEFAULT_REQUEST_TIMEOUT)?;

    Ok(RelayConfig {
        bind_addr,
        data_dir,
        static_dir,
        max_storage_bytes,
        share_ttl_seconds,
        max_mailboxes,
        space_limits: load_space_limits()?,
        spaces_per_ip_per_day,
        print_file_max_bytes,
        print_checkout_base_url: non_empty_env("PRINT_CHECKOUT_BASE_URL"),
        print_checkout_merchant_id: non_empty_env("PRINT_CHECKOUT_MERCHANT_ID"),
        public_base_url: non_empty_env("RELAY_PUBLIC_BASE_URL")
            .unwrap_or_else(|| DEFAULT_PUBLIC_BASE_URL.to_string()),
        shutdown_timeout: Duration::from_secs(shutdown_timeout_secs),
        trusted_proxy_hops,
        sync_max_total_bytes,
        hsts_policy,
        server_limits,
        body_idle_timeout,
        request_timeout,
    })
}

/// Espera `SIGINT` (Ctrl+C) o `SIGTERM` (en Unix) y devuelve el nombre de la señal recibida.
async fn shutdown_signal() -> &'static str {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            eprintln!("No se pudo escuchar SIGINT: {err}");
            std::future::pending::<()>().await;
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sigterm) => {
                sigterm.recv().await;
            }
            Err(err) => {
                eprintln!("No se pudo instalar el manejador SIGTERM: {err}");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => "SIGINT",
        () = terminate => "SIGTERM",
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let config = match load_config() {
        Ok(config) => config,
        Err(err) => {
            eprintln!("Configuración del relay no válida: {err}");
            return ExitCode::from(1);
        }
    };

    // Un buzón vacío caduca tras el mismo tiempo sin actividad que dura un enlace.
    let mailbox_retention = MailboxRetention {
        max_mailboxes: config.max_mailboxes,
        inactivity_seconds: config.share_ttl_seconds,
    };

    let storage: Arc<dyn BlindStorage> = match config.data_dir {
        Some(ref data_dir) => {
            match FilesystemBlindStorage::with_max_total_bytes(data_dir, config.max_storage_bytes) {
                Ok(fs_store) => {
                    println!(
                        "Almacén en disco local: {} (cuota {} bytes)",
                        data_dir.display(),
                        config.max_storage_bytes
                    );
                    Arc::new(
                        fs_store
                            .with_mailbox_retention(mailbox_retention)
                            .with_space_limits(config.space_limits),
                    )
                }
                Err(err) => {
                    eprintln!(
                        "Error inicializando el almacén en disco {}: {err}",
                        data_dir.display()
                    );
                    return ExitCode::from(1);
                }
            }
        }
        None => {
            println!(
                "Sin RELAY_DATA_DIR/DATA_DIR: almacén en memoria (los datos se pierden al reiniciar)"
            );
            Arc::new(
                InMemoryBlindStorage::new()
                    .with_mailbox_retention(mailbox_retention)
                    .with_space_limits(config.space_limits),
            )
        }
    };

    let print_provider: Arc<dyn PrintProvider> = match config.print_checkout_base_url {
        Some(ref checkout_base_url) => {
            match HostedCheckoutPrintProvider::new(checkout_base_url, &config.public_base_url) {
                Ok(provider) => {
                    println!("Imprenta: checkout alojado en {checkout_base_url}");
                    Arc::new(provider.with_merchant_id(config.print_checkout_merchant_id.clone()))
                }
                Err(err) => {
                    // Se muestra solo el detalle: el texto de `Display` habla de las medidas del libro
                    // y aquí el fallo está en una URL de configuración.
                    let detail = match err {
                        PrintProviderError::InvalidSpec(msg)
                        | PrintProviderError::Upstream(msg)
                        | PrintProviderError::Unavailable(msg) => msg,
                    };
                    eprintln!("Configuración de imprenta no válida: {detail}");
                    return ExitCode::from(1);
                }
            }
        }
        None => {
            println!(
                "Imprenta: sin PRINT_CHECKOUT_BASE_URL; se calculan presupuestos, pero \
                 POST /v1/print/checkout responde 503 y no se aceptan PDF"
            );
            Arc::new(LocalEstimatorPrintProvider)
        }
    };

    if let Some(ref static_dir) = config.static_dir {
        println!("Web estática: {}", static_dir.display());
    }

    // Purga de caducados: una pasada al arrancar y después cada 6 horas.
    let purge_task = spawn_periodic_purge(Arc::clone(&storage), PURGE_INTERVAL);

    // Los canales de sincronización viven en memoria: tienen su propio presupuesto y su propia purga.
    let qr_hub = Arc::new(QrSyncHub::with_limits(
        Duration::from_secs(DEFAULT_QR_SESSION_TTL_SECONDS),
        SyncLimits {
            max_total_bytes: config.sync_max_total_bytes,
            ..SyncLimits::default()
        },
    ));
    let sync_purge_task = spawn_periodic_sync_purge(Arc::clone(&qr_hub), SYNC_PURGE_INTERVAL);

    let state = RelayAppState {
        storage,
        print_provider,
        rate_limiter: Arc::new(IpRateLimiter::new(120, Duration::from_secs(60))),
        max_blob_bytes: MAX_ENCRYPTED_BLOB_BYTES,
        qr_hub: Arc::clone(&qr_hub),
        static_dir: config.static_dir,
        share_ttl_seconds: config.share_ttl_seconds,
        upload_rate_limiter: Arc::new(IpRateLimiter::new(
            DEFAULT_UPLOADS_PER_MINUTE,
            Duration::from_secs(60),
        )),
        space_creation_limiter: Arc::new(IpRateLimiter::new(
            config.spaces_per_ip_per_day,
            SPACE_CREATION_WINDOW,
        )),
        print_file_max_bytes: config.print_file_max_bytes,
        trusted_proxy_hops: config.trusted_proxy_hops,
        print_upload_slots: Arc::new(tokio::sync::Semaphore::new(
            DEFAULT_CONCURRENT_PRINT_UPLOADS,
        )),
        print_upload_timeout: DEFAULT_PRINT_UPLOAD_TIMEOUT,
        hsts_policy: config.hsts_policy,
        body_idle_timeout: config.body_idle_timeout,
        request_timeout: config.request_timeout,
    };

    let app = build_relay_router(state);
    let listener = match tokio::net::TcpListener::bind(config.bind_addr).await {
        Ok(l) => l,
        Err(err) => {
            eprintln!("Error abriendo puerto {}: {err}", config.bind_addr);
            return ExitCode::from(1);
        }
    };
    let bound_addr = listener.local_addr().unwrap_or(config.bind_addr);

    println!(
        "Relay ciego PQC escuchando en http://{} (caducidad de enlaces: {} días)",
        bound_addr,
        config.share_ttl_seconds / 86_400
    );
    println!(
        "Buzones: máximo {} registrados; un buzón sin sobres se borra tras {} días sin actividad",
        config.max_mailboxes,
        config.share_ttl_seconds / 86_400
    );
    println!(
        "Buzones compartidos: máximo {} abiertos y {} bytes entre todos; cada IP puede crear {} al día",
        config.space_limits.max_spaces,
        config.space_limits.max_total_bytes,
        config.spaces_per_ip_per_day
    );
    if config.trusted_proxy_hops == 0 {
        println!(
            "Límites de tasa por dirección del socket (RELAY_TRUSTED_PROXY_HOPS=0): X-Forwarded-For se ignora"
        );
    } else {
        println!(
            "Límites de tasa por X-Forwarded-For: se confía en {} proxy(s) inverso(s) delante del servidor",
            config.trusted_proxy_hops
        );
    }

    println!(
        "Strict-Transport-Security: {}",
        config
            .hsts_policy
            .header_value()
            .to_str()
            .unwrap_or_default()
    );

    println!(
        "Plazos: cabeceras {} s, cuerpo sin datos {} s, petición {} s; hasta {} conexiones a la vez",
        config.server_limits.header_read_timeout.as_secs(),
        config.body_idle_timeout.as_secs(),
        config.request_timeout.as_secs(),
        config.server_limits.max_connections
    );

    // `serve_relay` da a los manejadores la dirección del socket (`ConnectInfo`), que es la base
    // de los límites de tasa, y aplica el plazo de cabeceras y el tope de conexiones.
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let mut serve_fut = std::pin::pin!(serve_relay(
        listener,
        app,
        config.server_limits,
        async move {
            let _ = shutdown_rx.await;
        }
    ));

    let exit_code = tokio::select! {
        res = &mut serve_fut => {
            match res {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    eprintln!("Error en servidor Axum: {err}");
                    ExitCode::from(1)
                }
            }
        }
        sig = shutdown_signal() => {
            println!(
                "Señal {sig} recibida; iniciando cierre ordenado del servidor (drenaje máx. {}s)",
                config.shutdown_timeout.as_secs()
            );
            let _ = shutdown_tx.send(());
            match tokio::time::timeout(config.shutdown_timeout, serve_fut).await {
                Ok(Ok(())) => {
                    println!("Cierre ordenado del servidor completado.");
                    ExitCode::SUCCESS
                }
                Ok(Err(err)) => {
                    eprintln!("Error en servidor Axum durante el cierre: {err}");
                    ExitCode::from(1)
                }
                Err(_) => {
                    println!(
                        "Plazo de drenaje agotado ({}s); cerrando conexiones restantes.",
                        config.shutdown_timeout.as_secs()
                    );
                    ExitCode::SUCCESS
                }
            }
        }
    };

    purge_task.abort();
    sync_purge_task.abort();
    exit_code
}

#[cfg(test)]
mod tests {
    use super::parse_bool_value;

    #[test]
    fn boolean_settings_accept_only_explicit_values() {
        for raw in ["1", "true", "TRUE", " true "] {
            assert_eq!(parse_bool_value(raw), Some(true), "{raw}");
        }
        for raw in ["0", "false", "False"] {
            assert_eq!(parse_bool_value(raw), Some(false), "{raw}");
        }
        for raw in ["yes", "on", "2", "preload"] {
            assert_eq!(parse_bool_value(raw), None, "{raw}");
        }
    }
}
