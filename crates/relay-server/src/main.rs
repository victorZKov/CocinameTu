#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

use std::env;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use recetario_relay_server::{
    build_relay_router, BlindStorage, FilesystemBlindStorage, InMemoryBlindStorage, IpRateLimiter,
    LocalEstimatorPrintProvider, QrSyncHub, RelayAppState, S3R2BlindStorage,
    MAX_ENCRYPTED_BLOB_BYTES,
};
use recetario_sync_backup::S3CompatibleConfig;

#[tokio::main]
async fn main() -> ExitCode {
    let bind_addr: SocketAddr = env::var("RELAY_BIND_ADDR")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| SocketAddr::from(([127, 0, 0, 1], 8787)));

    let storage: Arc<dyn BlindStorage> =
        if let (Ok(endpoint_url), Ok(bucket), Ok(access_key_id), Ok(secret_access_key)) = (
            env::var("RELAY_S3_ENDPOINT"),
            env::var("RELAY_S3_BUCKET"),
            env::var("RELAY_S3_ACCESS_KEY_ID"),
            env::var("RELAY_S3_SECRET_ACCESS_KEY"),
        ) {
            let region = env::var("RELAY_S3_REGION").unwrap_or_else(|_| "auto".to_string());
            match S3R2BlindStorage::new(S3CompatibleConfig {
                endpoint_url,
                region,
                bucket,
                access_key_id,
                secret_access_key,
            }) {
                Ok(s3) => Arc::new(s3),
                Err(err) => {
                    eprintln!("Error inicializando backend S3/R2: {err}");
                    return ExitCode::from(1);
                }
            }
        } else if let Ok(data_dir) = env::var("RELAY_DATA_DIR") {
            match FilesystemBlindStorage::new(PathBuf::from(data_dir)) {
                Ok(fs_store) => Arc::new(fs_store),
                Err(err) => {
                    eprintln!("Error inicializando backend en disco: {err}");
                    return ExitCode::from(1);
                }
            }
        } else {
            Arc::new(InMemoryBlindStorage::new())
        };

    let static_dir = env::var("RELAY_STATIC_DIR").ok().map(PathBuf::from);

    let state = RelayAppState {
        storage,
        print_provider: Arc::new(LocalEstimatorPrintProvider),
        rate_limiter: Arc::new(IpRateLimiter::new(120, Duration::from_secs(60))),
        max_blob_bytes: MAX_ENCRYPTED_BLOB_BYTES,
        qr_hub: Arc::new(QrSyncHub::default()),
        static_dir,
    };

    let app = build_relay_router(state);
    let listener = match tokio::net::TcpListener::bind(bind_addr).await {
        Ok(l) => l,
        Err(err) => {
            eprintln!("Error abriendo puerto {bind_addr}: {err}");
            return ExitCode::from(1);
        }
    };

    println!("Relay ciego PQC escuchando en http://{bind_addr}");
    if let Err(err) = axum::serve(listener, app).await {
        eprintln!("Error en servidor Axum: {err}");
        return ExitCode::from(1);
    }

    ExitCode::SUCCESS
}
