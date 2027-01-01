//! Cuota del almacén en disco (`MAX_STORAGE_GB`): una subida que no cabe libera lo que el índice
//! da por caducado, pero no recorre los directorios del almacén. Ese recorrido (temporales de
//! escrituras interrumpidas y ficheros sin fila) queda para la purga de arranque y la periódica.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::Router;
use recetario_domain::new_uuid_v7;
use recetario_relay_server::{
    build_relay_router, current_unix_seconds, ApiErrorBody, BlindStorage, FilesystemBlindStorage,
    RelayAppState, ShareUploadResponse, StoredShareBlob,
};
use tower::ServiceExt;

struct DiskRelay {
    app: Router,
    storage: Arc<FilesystemBlindStorage>,
    data_dir: PathBuf,
}

impl Drop for DiskRelay {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.data_dir);
    }
}

fn disk_relay(label: &str, max_total_bytes: u64) -> DiskRelay {
    let data_dir = std::env::temp_dir().join(format!("cocinametu_quota_{label}_{}", new_uuid_v7()));
    let storage = Arc::new(
        FilesystemBlindStorage::with_max_total_bytes(&data_dir, max_total_bytes)
            .expect("abrir almacén en disco"),
    );
    DiskRelay {
        app: build_relay_router(RelayAppState::with_storage(storage.clone())),
        storage,
        data_dir,
    }
}

fn blob(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| seed.wrapping_add((i % 251) as u8))
        .collect()
}

/// Sube un blob por `POST /v1/share`. Devuelve el estado y el cuerpo de la respuesta.
async fn post_share(app: &Router, bytes: Vec<u8>) -> (StatusCode, Vec<u8>) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/share")
                .body(Body::from(bytes))
                .expect("petición"),
        )
        .await
        .expect("respuesta");
    let status = response.status();
    let body = to_bytes(response.into_body(), 64 * 1024)
        .await
        .expect("cuerpo");
    (status, body.to_vec())
}

fn share_path(data_dir: &Path, id: &str) -> PathBuf {
    data_dir
        .join("shares")
        .join(&id[..2])
        .join(format!("{id}.bin"))
}

/// Crea un temporal como el que deja una escritura interrumpida, con fecha de hace dos horas:
/// la purga lo considera abandonado a partir de una hora.
fn stale_temp_file(data_dir: &Path) -> PathBuf {
    let path = data_dir
        .join("shares")
        .join("zz")
        .join(".zz00.bin.interrumpido.tmp");
    fs::create_dir_all(path.parent().expect("directorio")).expect("crear directorio");
    fs::write(&path, b"a medias").expect("escribir temporal");
    let two_hours_ago = SystemTime::now() - Duration::from_secs(2 * 3600);
    fs::File::options()
        .write(true)
        .open(&path)
        .expect("abrir temporal")
        .set_modified(two_hours_ago)
        .expect("fechar temporal");
    path
}

#[tokio::test]
async fn quota_rejection_does_not_walk_storage_tree() {
    let relay = disk_relay("no-walk", 1000);

    let (status, _) = post_share(&relay.app, blob(1000, 1)).await;
    assert_eq!(status, StatusCode::CREATED);
    let stale_tmp = stale_temp_file(&relay.data_dir);

    // Cuota llena y nada caducado: la subida se rechaza sin tocar el temporal abandonado.
    for seed in 2..5 {
        let (status, body) = post_share(&relay.app, blob(1000, seed)).await;
        assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE);
        let error: ApiErrorBody = serde_json::from_slice(&body).expect("error JSON");
        assert_eq!(error.error, "storage_quota_exceeded");
    }
    assert!(
        stale_tmp.exists(),
        "la comprobación de cuota no debe recorrer los directorios del almacén"
    );
    assert_eq!(relay.storage.used_bytes().expect("bytes usados"), 1000);

    // La purga periódica sí lo recorre y borra el temporal.
    let report = relay
        .storage
        .purge_expired(current_unix_seconds())
        .expect("purga");
    assert_eq!(report.stale_temp_files_removed, 1);
    assert!(!stale_tmp.exists());
}

#[tokio::test]
async fn quota_rejection_still_frees_expired_rows() {
    let relay = disk_relay("frees-expired", 1000);
    let now = current_unix_seconds();

    // Un enlace ya caducado ocupa toda la cuota hasta que se purgue.
    let expired_id = "cd00000000000000000000000000beef";
    relay
        .storage
        .put_share(
            expired_id,
            StoredShareBlob {
                ciphertext: blob(1000, 1),
                expires_at_unix: now - 1,
                delete_hash: None,
                public_hint_title: None,
            },
            now - 10,
        )
        .expect("guardar enlace ya caducado");
    assert_eq!(relay.storage.used_bytes().expect("bytes usados"), 1000);
    let stale_tmp = stale_temp_file(&relay.data_dir);

    // La subida siguiente se acepta: el enlace caducado se borra del índice y del disco.
    let (status, body) = post_share(&relay.app, blob(1000, 2)).await;
    assert_eq!(status, StatusCode::CREATED);
    let stored: ShareUploadResponse = serde_json::from_slice(&body).expect("respuesta JSON");
    assert!(share_path(&relay.data_dir, &stored.id).exists());
    assert!(!share_path(&relay.data_dir, expired_id).exists());
    assert_eq!(relay.storage.used_bytes().expect("bytes usados"), 1000);

    // Liberar lo caducado tampoco recorre los directorios.
    assert!(stale_tmp.exists());

    // Ya no queda nada caducado: la siguiente no cabe.
    let (status, _) = post_share(&relay.app, blob(1000, 3)).await;
    assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE);
}
