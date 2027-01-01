//! Buzones registrados (`POST /v1/mailbox`): un buzón sin sobres pendientes se borra cuando
//! lleva demasiado tiempo sin actividad, el servidor admite un número limitado de buzones y un
//! índice creado antes de existir `mailboxes.last_activity_at` se migra al abrirlo.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body, Bytes};
use axum::http::{Request, StatusCode};
use axum::Router;
use recetario_crypto::{encode_base64url, XWING_PUBLIC_KEY_BYTES};
use recetario_domain::new_uuid_v7;
use recetario_relay_server::{
    build_relay_router, current_unix_seconds, ApiErrorBody, BlindStorage, FilesystemBlindStorage,
    InMemoryBlindStorage, IpRateLimiter, MailboxRetention, RegisterMailboxRequest, RelayAppState,
    StorageError, StoredMailboxItem, DEFAULT_MAX_MAILBOXES,
};
use tower::ServiceExt;

/// Tiempo sin actividad de los tests. No coincide con el valor por defecto, así que un test que
/// pasa demuestra que el almacén usa el valor configurado.
const INACTIVITY_SECONDS: i64 = 30 * 86_400;
/// Instante de partida de los tests que llaman al almacén con un reloj explícito.
const T0: i64 = 1_800_000_000;

/// Borra el directorio temporal del almacén en disco al terminar el test.
struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn temp_data_dir(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "cocinametu_mailbox_retention_{label}_{}",
        new_uuid_v7()
    ))
}

fn retention(max_mailboxes: u64) -> MailboxRetention {
    MailboxRetention {
        max_mailboxes,
        inactivity_seconds: INACTIVITY_SECONDS,
    }
}

/// Un almacén con el nombre que lo identifica en los mensajes de los tests.
type NamedStore = (&'static str, Arc<dyn BlindStorage>);

/// El almacén en memoria y el almacén en disco, con la misma configuración de buzones.
fn stores(label: &str, retention: MailboxRetention) -> (Vec<NamedStore>, TempDir) {
    let data_dir = temp_data_dir(label);
    let disk = FilesystemBlindStorage::new(&data_dir)
        .expect("abrir almacén en disco")
        .with_mailbox_retention(retention);
    let memory = InMemoryBlindStorage::new().with_mailbox_retention(retention);
    (
        vec![("memoria", Arc::new(memory)), ("disco", Arc::new(disk))],
        TempDir(data_dir),
    )
}

fn relay_with(storage: Arc<dyn BlindStorage>) -> Router {
    let mut state = RelayAppState::with_storage(storage);
    state.rate_limiter = Arc::new(IpRateLimiter::new(100_000, Duration::from_secs(60)));
    state.upload_rate_limiter = Arc::new(IpRateLimiter::new(100_000, Duration::from_secs(60)));
    build_relay_router(state)
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Bytes) {
    let response = app.clone().oneshot(request).await.expect("respuesta HTTP");
    let status = response.status();
    let body = to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("cuerpo de la respuesta");
    (status, body)
}

fn error_code(body: &Bytes) -> String {
    serde_json::from_slice::<ApiErrorBody>(body)
        .expect("cuerpo de error JSON")
        .error
}

/// Clave pública de prueba: el tamaño correcto y un contenido que depende de `seed`.
fn pubkey(seed: u8) -> Vec<u8> {
    (0..XWING_PUBLIC_KEY_BYTES)
        .map(|i| seed.wrapping_add((i % 251) as u8))
        .collect()
}

async fn http_register(app: &Router, box_id: &str, key: &[u8]) -> (StatusCode, Bytes) {
    let payload = RegisterMailboxRequest {
        box_id: box_id.to_string(),
        xwing_pubkey_b64: encode_base64url(key),
        owner_token_hash_b64: Some(encode_base64url(&[3_u8; 32])),
    };
    send(
        app,
        Request::builder()
            .method("POST")
            .uri("/v1/mailbox")
            .header("content-type", "application/json")
            .body(Body::from(serde_json::to_vec(&payload).expect("json")))
            .expect("petición"),
    )
    .await
}

async fn http_get_pubkey(app: &Router, box_id: &str) -> (StatusCode, Bytes) {
    send(
        app,
        Request::builder()
            .method("GET")
            .uri(format!("/v1/mailbox/{box_id}/pubkey"))
            .body(Body::empty())
            .expect("petición"),
    )
    .await
}

fn item(item_id: &str, created_at_unix: i64, expires_at_unix: i64) -> StoredMailboxItem {
    StoredMailboxItem {
        item_id: item_id.to_string(),
        sealed_envelope: vec![9_u8; 2_000],
        created_at_unix,
        expires_at_unix,
    }
}

#[tokio::test]
async fn mailbox_without_items_is_purged_after_inactivity() {
    let (stores, _guard) = stores("inactivo", retention(DEFAULT_MAX_MAILBOXES));
    for (name, storage) in stores {
        let app = relay_with(Arc::clone(&storage));

        let before = current_unix_seconds();
        let (status, _) = http_register(&app, "familia-domingo", &pubkey(1)).await;
        assert_eq!(status, StatusCode::CREATED, "{name}");
        let after = current_unix_seconds();

        // Todavía dentro del plazo: el buzón sigue registrado.
        let report = storage
            .purge_expired(before + INACTIVITY_SECONDS - 1)
            .expect("purga");
        assert_eq!(report.mailboxes_removed, 0, "{name}");
        let (status, body) = http_get_pubkey(&app, "familia-domingo").await;
        assert_eq!(status, StatusCode::OK, "{name}");
        assert_eq!(body.as_ref(), pubkey(1).as_slice(), "{name}");

        // Pasado el plazo sin registros ni sobres: el buzón se borra y libera su cuota.
        let used_before = storage.used_bytes().expect("bytes ocupados");
        let report = storage
            .purge_expired(after + INACTIVITY_SECONDS + 1)
            .expect("purga");
        assert_eq!(report.mailboxes_removed, 1, "{name}");
        assert_eq!(report.bytes_freed, XWING_PUBLIC_KEY_BYTES as u64, "{name}");
        assert!(report.removed_anything(), "{name}");
        assert_eq!(
            storage.used_bytes().expect("bytes ocupados"),
            used_before - XWING_PUBLIC_KEY_BYTES as u64,
            "{name}"
        );
        let (status, body) = http_get_pubkey(&app, "familia-domingo").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{name}");
        assert_eq!(error_code(&body), "mailbox_not_found", "{name}");

        // El nombre queda libre: otra familia lo registra con su propia clave.
        let (status, _) = http_register(&app, "familia-domingo", &pubkey(2)).await;
        assert_eq!(status, StatusCode::CREATED, "{name}");
        let (status, body) = http_get_pubkey(&app, "familia-domingo").await;
        assert_eq!(status, StatusCode::OK, "{name}");
        assert_eq!(body.as_ref(), pubkey(2).as_slice(), "{name}");
    }
}

#[test]
fn mailbox_with_pending_items_is_not_purged() {
    let (stores, guard) = stores("con_sobres", retention(DEFAULT_MAX_MAILBOXES));
    for (name, storage) in stores {
        storage
            .register_mailbox("buzon-con-sobre", pubkey(1), None, T0)
            .expect("registrar");
        let item_expiry = T0 + 10 * INACTIVITY_SECONDS;
        storage
            .append_mailbox_item("buzon-con-sobre", item("sobre-1", T0, item_expiry), T0)
            .expect("depositar");

        // Ha pasado el plazo de inactividad, pero queda un sobre por recoger.
        let report = storage
            .purge_expired(T0 + INACTIVITY_SECONDS + 100)
            .expect("purga");
        assert_eq!(report.mailboxes_removed, 0, "{name}");
        assert_eq!(report.mailbox_items_removed, 0, "{name}");
        assert_eq!(
            storage
                .get_mailbox_pubkey("buzon-con-sobre")
                .expect("clave pública"),
            Some(pubkey(1)),
            "{name}"
        );
        assert_eq!(
            storage
                .get_mailbox_item("buzon-con-sobre", "sobre-1", T0 + INACTIVITY_SECONDS + 100)
                .expect("sobre")
                .map(|bytes| bytes.len()),
            Some(2_000),
            "{name}"
        );

        // Cuando el sobre caduca, la misma pasada borra el sobre y después el buzón vacío.
        let report = storage.purge_expired(item_expiry + 1).expect("purga");
        assert_eq!(report.mailbox_items_removed, 1, "{name}");
        assert_eq!(report.mailboxes_removed, 1, "{name}");
        assert_eq!(
            storage
                .get_mailbox_pubkey("buzon-con-sobre")
                .expect("clave pública"),
            None,
            "{name}"
        );
    }
    // En disco no queda el directorio del buzón.
    assert!(!guard.0.join("mailboxes").join("buzon-con-sobre").exists());
}

#[test]
fn deposit_and_repeated_registration_renew_mailbox_activity() {
    let (stores, guard) = stores("renovar", retention(DEFAULT_MAX_MAILBOXES));
    let almost_expired = T0 + INACTIVITY_SECONDS - 10;
    let purge_at = T0 + INACTIVITY_SECONDS + 100;
    for (name, storage) in stores {
        for box_id in ["con-deposito", "con-registro-repetido", "sin-uso"] {
            storage
                .register_mailbox(box_id, pubkey(1), None, T0)
                .expect("registrar");
        }
        // Un sobre que caduca antes de la purga: no queda nada pendiente en el buzón.
        storage
            .append_mailbox_item(
                "con-deposito",
                item("sobre-1", almost_expired, almost_expired + 5),
                almost_expired,
            )
            .expect("depositar");
        // El organizador repite el registro con la misma clave.
        storage
            .register_mailbox("con-registro-repetido", pubkey(1), None, almost_expired)
            .expect("registro repetido");

        let report = storage.purge_expired(purge_at).expect("purga");
        assert_eq!(report.mailbox_items_removed, 1, "{name}");
        assert_eq!(report.mailboxes_removed, 1, "{name}");
        for (box_id, expected) in [
            ("con-deposito", true),
            ("con-registro-repetido", true),
            ("sin-uso", false),
        ] {
            let registered = storage
                .get_mailbox_pubkey(box_id)
                .expect("clave pública")
                .is_some();
            assert_eq!(registered, expected, "{name}: {box_id}");
        }
    }
    let mailboxes_dir = guard.0.join("mailboxes");
    assert!(mailboxes_dir
        .join("con-deposito")
        .join("pubkey.bin")
        .exists());
    assert!(!mailboxes_dir.join("sin-uso").exists());
}

#[tokio::test]
async fn mailbox_registration_is_rejected_beyond_cap() {
    let (stores, _guard) = stores("tope", retention(3));
    for (name, storage) in stores {
        let app = relay_with(Arc::clone(&storage));
        for (index, box_id) in ["familia-a", "familia-b", "familia-c"].iter().enumerate() {
            let (status, _) = http_register(&app, box_id, &pubkey(index as u8)).await;
            assert_eq!(status, StatusCode::CREATED, "{name}: {box_id}");
        }

        let used_before = storage.used_bytes().expect("bytes ocupados");
        let (status, body) = http_register(&app, "familia-d", &pubkey(9)).await;
        assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE, "{name}");
        assert_eq!(error_code(&body), "mailbox_limit_reached", "{name}");
        // El registro rechazado no guarda nada.
        assert_eq!(
            storage.used_bytes().expect("bytes ocupados"),
            used_before,
            "{name}"
        );
        let (status, _) = http_get_pubkey(&app, "familia-d").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{name}");

        // Repetir el registro de un buzón que ya existe no cuenta como buzón nuevo.
        let (status, _) = http_register(&app, "familia-b", &pubkey(1)).await;
        assert_eq!(status, StatusCode::CREATED, "{name}");
        // Y con otra clave sigue respondiendo que el nombre está ocupado, no que no hay sitio.
        let (status, body) = http_register(&app, "familia-b", &pubkey(7)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{name}");
        assert_eq!(error_code(&body), "mailbox_already_exists", "{name}");

        // Cuando la purga retira los buzones sin actividad vuelve a haber sitio.
        let report = storage
            .purge_expired(current_unix_seconds() + INACTIVITY_SECONDS + 1)
            .expect("purga");
        assert_eq!(report.mailboxes_removed, 3, "{name}");
        let (status, _) = http_register(&app, "familia-d", &pubkey(9)).await;
        assert_eq!(status, StatusCode::CREATED, "{name}");
    }
}

#[test]
fn registration_at_cap_reclaims_inactive_mailboxes() {
    let (stores, _guard) = stores("tope_recupera", retention(2));
    for (name, storage) in stores {
        storage
            .register_mailbox("viejo-1", pubkey(1), None, T0)
            .expect("registrar");
        storage
            .register_mailbox("viejo-2", pubkey(2), None, T0)
            .expect("registrar");

        // Con el tope alcanzado y los buzones todavía recientes, no hay sitio.
        let rejected = storage.register_mailbox("nuevo", pubkey(3), None, T0 + 60);
        assert!(
            matches!(
                rejected,
                Err(StorageError::MailboxLimitReached { max_mailboxes: 2 })
            ),
            "{name}: {rejected:?}"
        );

        // Pasado el plazo, el propio registro retira los buzones sin actividad sin esperar a la
        // purga periódica.
        storage
            .register_mailbox("nuevo", pubkey(3), None, T0 + INACTIVITY_SECONDS + 60)
            .expect("registrar con el tope alcanzado y buzones sin actividad");
        assert_eq!(
            storage
                .get_mailbox_pubkey("viejo-1")
                .expect("clave pública"),
            None,
            "{name}"
        );
        assert_eq!(
            storage.get_mailbox_pubkey("nuevo").expect("clave pública"),
            Some(pubkey(3)),
            "{name}"
        );
    }
}

/// Esquema de `index.sqlite` anterior a `mailboxes.last_activity_at`.
const LEGACY_INDEX_SCHEMA_SQL: &str = "
CREATE TABLE shares (
    id          TEXT PRIMARY KEY,
    size_bytes  INTEGER NOT NULL,
    created_at  INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL,
    delete_hash BLOB,
    og_title    TEXT
);
CREATE INDEX idx_shares_expires_at ON shares (expires_at);
CREATE TABLE mailboxes (
    box_id           TEXT PRIMARY KEY,
    pubkey_bytes     INTEGER NOT NULL,
    created_at       INTEGER NOT NULL,
    owner_token_hash BLOB
);
CREATE TABLE mailbox_items (
    box_id      TEXT NOT NULL,
    item_id     TEXT NOT NULL,
    size_bytes  INTEGER NOT NULL,
    created_at  INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL,
    PRIMARY KEY (box_id, item_id)
);
CREATE INDEX idx_mailbox_items_expires_at ON mailbox_items (expires_at);
CREATE TABLE print_orders (
    order_id        TEXT PRIMARY KEY,
    interior_sha256 TEXT NOT NULL,
    cover_sha256    TEXT NOT NULL,
    created_at      INTEGER NOT NULL,
    expires_at      INTEGER NOT NULL
);
CREATE INDEX idx_print_orders_expires_at ON print_orders (expires_at);
CREATE TABLE print_files (
    order_id    TEXT NOT NULL,
    kind        TEXT NOT NULL,
    size_bytes  INTEGER NOT NULL,
    PRIMARY KEY (order_id, kind)
);
";

fn mailbox_columns(index_path: &Path) -> Vec<String> {
    let conn = rusqlite::Connection::open(index_path).expect("abrir índice");
    let mut stmt = conn
        .prepare("SELECT name FROM pragma_table_info('mailboxes')")
        .expect("consulta");
    let names = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .expect("columnas")
        .collect::<Result<Vec<_>, _>>()
        .expect("nombres de columna");
    names
}

fn last_activity(index_path: &Path, box_id: &str) -> i64 {
    let conn = rusqlite::Connection::open(index_path).expect("abrir índice");
    conn.query_row(
        "SELECT last_activity_at FROM mailboxes WHERE box_id = ?1",
        [box_id],
        |row| row.get(0),
    )
    .expect("última actividad")
}

#[test]
fn index_without_last_activity_column_is_migrated() {
    let guard = TempDir(temp_data_dir("migracion"));
    let data_dir = guard.0.clone();
    let index_path = data_dir.join("index.sqlite");
    // Registrado hace años según `created_at`.
    let old_created_at = 1_500_000_000_i64;

    // Un almacén como lo dejaba la versión anterior: un buzón vacío registrado hace años.
    fs::create_dir_all(data_dir.join("mailboxes/buzon-antiguo/items")).expect("directorios");
    fs::write(
        data_dir.join("mailboxes/buzon-antiguo/pubkey.bin"),
        pubkey(4),
    )
    .expect("clave");
    {
        let conn = rusqlite::Connection::open(&index_path).expect("crear índice");
        conn.execute_batch(LEGACY_INDEX_SCHEMA_SQL)
            .expect("esquema anterior");
        conn.execute(
            "INSERT INTO mailboxes (box_id, pubkey_bytes, created_at, owner_token_hash)
             VALUES ('buzon-antiguo', ?1, ?2, NULL)",
            rusqlite::params![XWING_PUBLIC_KEY_BYTES as i64, old_created_at],
        )
        .expect("fila del buzón");
    }
    assert!(!mailbox_columns(&index_path).contains(&"last_activity_at".to_string()));

    let before = current_unix_seconds();
    let storage = FilesystemBlindStorage::new(&data_dir)
        .expect("abrir un índice con el esquema anterior")
        .with_mailbox_retention(retention(DEFAULT_MAX_MAILBOXES));
    let after = current_unix_seconds();

    assert!(mailbox_columns(&index_path).contains(&"last_activity_at".to_string()));
    // El buzón que ya existía cuenta como activo desde el momento de la migración, no desde
    // su fecha de creación.
    let migrated_activity = last_activity(&index_path, "buzon-antiguo");
    assert!(
        (before..=after).contains(&migrated_activity),
        "última actividad {migrated_activity} fuera de {before}..={after}"
    );
    assert_eq!(
        storage
            .get_mailbox_pubkey("buzon-antiguo")
            .expect("clave pública"),
        Some(pubkey(4))
    );
    let report = storage
        .purge_expired(before + INACTIVITY_SECONDS - 1)
        .expect("purga");
    assert_eq!(report.mailboxes_removed, 0);

    // El almacén migrado admite registros y depósitos, y los anota como actividad.
    let later = after + 3_600;
    storage
        .register_mailbox("buzon-nuevo", pubkey(5), None, later)
        .expect("registrar en el índice migrado");
    storage
        .append_mailbox_item("buzon-antiguo", item("sobre-1", later, later + 60), later)
        .expect("depositar en el índice migrado");
    assert_eq!(last_activity(&index_path, "buzon-nuevo"), later);
    assert_eq!(last_activity(&index_path, "buzon-antiguo"), later);

    // Abrir de nuevo un índice ya migrado no cambia nada.
    drop(storage);
    let storage = FilesystemBlindStorage::new(&data_dir)
        .expect("abrir un índice ya migrado")
        .with_mailbox_retention(retention(DEFAULT_MAX_MAILBOXES));
    assert_eq!(last_activity(&index_path, "buzon-antiguo"), later);
    assert_eq!(
        storage
            .get_mailbox_pubkey("buzon-antiguo")
            .expect("clave pública"),
        Some(pubkey(4))
    );

    // Pasado el plazo desde la última actividad, los dos buzones se borran.
    let report = storage
        .purge_expired(later + INACTIVITY_SECONDS + 1)
        .expect("purga");
    assert_eq!(report.mailbox_items_removed, 1);
    assert_eq!(report.mailboxes_removed, 2);
    assert!(!data_dir.join("mailboxes/buzon-antiguo").exists());
}

#[test]
fn mailbox_registered_by_older_server_on_migrated_index_keeps_its_registration_date() {
    let guard = TempDir(temp_data_dir("version_anterior"));
    let data_dir = guard.0.clone();
    let index_path = data_dir.join("index.sqlite");

    // El servidor actual crea el índice, con la columna `last_activity_at`.
    drop(FilesystemBlindStorage::new(&data_dir).expect("crear almacén"));

    // Un servidor anterior registra un buzón: su `INSERT` no nombra la columna nueva.
    fs::create_dir_all(data_dir.join("mailboxes/buzon-intermedio/items")).expect("directorios");
    fs::write(
        data_dir.join("mailboxes/buzon-intermedio/pubkey.bin"),
        pubkey(6),
    )
    .expect("clave");
    {
        let conn = rusqlite::Connection::open(&index_path).expect("abrir índice");
        conn.execute(
            "INSERT INTO mailboxes (box_id, pubkey_bytes, created_at, owner_token_hash)
             VALUES ('buzon-intermedio', ?1, ?2, NULL)",
            rusqlite::params![XWING_PUBLIC_KEY_BYTES as i64, T0],
        )
        .expect("fila del buzón");
    }
    assert_eq!(last_activity(&index_path, "buzon-intermedio"), 0);

    // Al abrir de nuevo con el servidor actual, el buzón cuenta como activo desde su registro.
    let storage = FilesystemBlindStorage::new(&data_dir)
        .expect("abrir almacén")
        .with_mailbox_retention(retention(DEFAULT_MAX_MAILBOXES));
    assert_eq!(last_activity(&index_path, "buzon-intermedio"), T0);
    let report = storage
        .purge_expired(T0 + INACTIVITY_SECONDS - 1)
        .expect("purga");
    assert_eq!(report.mailboxes_removed, 0);
    assert_eq!(
        storage
            .get_mailbox_pubkey("buzon-intermedio")
            .expect("clave pública"),
        Some(pubkey(6))
    );
    let report = storage
        .purge_expired(T0 + INACTIVITY_SECONDS + 1)
        .expect("purga");
    assert_eq!(report.mailboxes_removed, 1);
}
