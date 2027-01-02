//! Fase 7 — Almacén autoalojado en disco (`SHARING_SPEC.md` §3 Canal A y §4): escritura atómica con
//! sharding e `index.sqlite`, vista previa OpenGraph opcional, revocación con `X-Delete-Secret`, purga por
//! TTL, cuota de disco, confirmación de recepción de buzón y PDF temporales del checkout de imprenta alojado.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body, Bytes};
use axum::http::{HeaderMap, Request, StatusCode};
use axum::Router;
use recetario_crypto::{
    blake3_256, encode_base64url, XCHACHA20_NONCE_BYTES, XWING_CIPHERTEXT_BYTES,
    XWING_PUBLIC_KEY_BYTES,
};
use recetario_domain::new_uuid_v7;
use recetario_relay_server::{
    build_relay_router, current_unix_seconds, spawn_periodic_purge, ApiErrorBody, BlindStorage,
    FilesystemBlindStorage, HostedCheckoutPrintProvider, InMemoryBlindStorage, IpRateLimiter,
    ListMailboxItemsResponse, PostMailboxItemResponse, PrintCheckoutRequest, PrintCheckoutResponse,
    PrintFileUploadResponse, PrintQuoteRequest, PrintQuoteResponse, RegisterMailboxRequest,
    RelayAppState, ShareUploadResponse, StoredShareBlob, DEFAULT_SHARE_TTL_SECONDS,
    GENERIC_SHARE_OG_TITLE, PRINT_FILE_TTL_SECONDS,
};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

const GIB: u64 = 1024 * 1024 * 1024;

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

fn temp_dir(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!("cocinametu_phase7_{label}_{}", new_uuid_v7()))
}

/// Relay real (router completo) sobre el almacén en disco en un directorio temporal.
fn disk_relay(label: &str, max_total_bytes: u64) -> DiskRelay {
    disk_relay_with(label, max_total_bytes, |state| state)
}

fn disk_relay_with(
    label: &str,
    max_total_bytes: u64,
    customize: impl FnOnce(RelayAppState) -> RelayAppState,
) -> DiskRelay {
    let data_dir = temp_dir(label);
    let storage = Arc::new(
        FilesystemBlindStorage::with_max_total_bytes(&data_dir, max_total_bytes)
            .expect("abrir almacén en disco"),
    );
    let state = customize(RelayAppState::with_storage(storage.clone()));
    DiskRelay {
        app: build_relay_router(state),
        storage,
        data_dir,
    }
}

/// Bytes pseudoaleatorios deterministas que hacen de blob cifrado opaco.
fn opaque_blob(len: usize, seed: u32) -> Vec<u8> {
    let mut state = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
    (0..len)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        })
        .collect()
}

/// Codifica un valor para la query string (todo lo que no sea alfanumérico va como `%XX`).
fn pct(raw: &str) -> String {
    raw.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, HeaderMap, Bytes) {
    let response = app.clone().oneshot(request).await.expect("respuesta HTTP");
    let status = response.status();
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .expect("cuerpo de la respuesta");
    (status, headers, body)
}

fn request(method: &str, uri: &str, body: Body) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .body(body)
        .expect("construir petición")
}

fn request_with_secret(method: &str, uri: &str, secret_b64: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("x-delete-secret", secret_b64)
        .body(Body::empty())
        .expect("construir petición con secreto")
}

fn json_request(method: &str, uri: &str, payload: &impl serde::Serialize) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(payload).expect("json")))
        .expect("construir petición JSON")
}

fn error_code(body: &Bytes) -> String {
    serde_json::from_slice::<ApiErrorBody>(body)
        .expect("cuerpo de error JSON")
        .error
}

async fn upload_share(app: &Router, query: &str, blob: &[u8]) -> ShareUploadResponse {
    let (status, _, body) = send(
        app,
        request(
            "POST",
            &format!("/v1/share{query}"),
            Body::from(blob.to_vec()),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "subida rechazada: {}",
        String::from_utf8_lossy(&body)
    );
    serde_json::from_slice(&body).expect("ShareUploadResponse")
}

fn share_path(data_dir: &Path, id: &str) -> PathBuf {
    data_dir
        .join("shares")
        .join(&id[..2])
        .join(format!("{id}.bin"))
}

/// Lista recursivamente los ficheros temporales (`*.tmp`) que haya bajo `dir`.
fn find_temp_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(find_temp_files(&path));
        } else if path.extension().and_then(|e| e.to_str()) == Some("tmp") {
            found.push(path);
        }
    }
    found
}

fn open_index(data_dir: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open(data_dir.join("index.sqlite")).expect("abrir index.sqlite")
}

fn share_row_count(data_dir: &Path, id: &str) -> i64 {
    open_index(data_dir)
        .query_row("SELECT COUNT(*) FROM shares WHERE id = ?1", [id], |row| {
            row.get(0)
        })
        .expect("contar filas de shares")
}

fn delete_secret(seed: u8) -> (String, String) {
    let secret = [seed; 32];
    (
        encode_base64url(&secret),
        encode_base64url(&blake3_256(&secret)),
    )
}

#[tokio::test]
async fn phase7_disk_upload_is_atomic_sharded_and_indexed() {
    let relay = disk_relay("upload", GIB);
    let blob = opaque_blob(4096, 1);

    let before = current_unix_seconds();
    let uploaded = upload_share(&relay.app, "?ttl_seconds=3600", &blob).await;

    // El id son 128 bits aleatorios en hex minúscula, no un UUIDv7.
    assert_eq!(uploaded.id.len(), 32);
    assert!(uploaded
        .id
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
    assert_eq!(uploaded.size_bytes, blob.len());
    assert!(!uploaded.revocable);
    assert_eq!(uploaded.public_hint_title, None);
    assert!((before + 3600..=before + 3605).contains(&uploaded.expires_at_unix));

    // Fichero en crudo en `shares/<2 primeros>/<id>.bin`, sin temporales a medias.
    let blob_path = share_path(&relay.data_dir, &uploaded.id);
    assert_eq!(blob_path, relay.storage.share_blob_path(&uploaded.id));
    assert_eq!(fs::read(&blob_path).expect("leer blob en disco"), blob);
    assert!(
        find_temp_files(&relay.data_dir).is_empty(),
        "no debe quedar ningún fichero temporal tras la escritura atómica"
    );

    // Fila de metadatos opacos en `index.sqlite`.
    let (size_bytes, expires_at, has_delete_hash, og_title): (i64, i64, bool, Option<String>) =
        open_index(&relay.data_dir)
            .query_row(
                "SELECT size_bytes, expires_at, delete_hash IS NOT NULL, og_title
                 FROM shares WHERE id = ?1",
                [&uploaded.id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .expect("fila del enlace en index.sqlite");
    assert_eq!(size_bytes, 4096);
    assert_eq!(expires_at, uploaded.expires_at_unix);
    assert!(!has_delete_hash);
    assert_eq!(og_title, None);
    assert_eq!(relay.storage.used_bytes().expect("bytes usados"), 4096);

    // Descarga: mismos bytes, y ninguna caché debe conservarla.
    let (status, headers, body) = send(
        &relay.app,
        request("GET", &format!("/v1/share/{}", uploaded.id), Body::empty()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.as_ref(), blob.as_slice());
    assert_eq!(
        headers.get("cache-control").and_then(|v| v.to_str().ok()),
        Some("no-store")
    );

    // TTL por defecto de 90 días, y un TTL pedido mayor se recorta al del servidor.
    let default_ttl = upload_share(&relay.app, "", &opaque_blob(128, 2)).await;
    let now = current_unix_seconds();
    assert!(
        (now + DEFAULT_SHARE_TTL_SECONDS - 5..=now + DEFAULT_SHARE_TTL_SECONDS)
            .contains(&default_ttl.expires_at_unix)
    );
    let too_long = upload_share(&relay.app, "?ttl_seconds=999999999", &opaque_blob(128, 3)).await;
    assert!(too_long.expires_at_unix <= current_unix_seconds() + DEFAULT_SHARE_TTL_SECONDS);

    // Un id inexistente o con forma inválida no devuelve nada.
    let (status, _, _) = send(
        &relay.app,
        request(
            "GET",
            "/v1/share/00000000000000000000000000000000",
            Body::empty(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn phase7_upload_limits_blob_size_and_per_ip_upload_rate() {
    let relay = disk_relay_with("limits", GIB, |mut state| {
        state.max_blob_bytes = 1024;
        state.upload_rate_limiter = Arc::new(IpRateLimiter::new(3, Duration::from_secs(60)));
        state
    });

    // Subida 1: demasiado grande -> 413 y nada en disco.
    let (status, _, body) = send(
        &relay.app,
        request("POST", "/v1/share", Body::from(opaque_blob(2000, 1))),
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(error_code(&body), "blob_too_large");
    assert_eq!(relay.storage.used_bytes().expect("bytes usados"), 0);

    // Subidas 2 y 3 válidas; la 4.ª desde la misma IP supera el límite de subidas.
    upload_share(&relay.app, "", &opaque_blob(512, 2)).await;
    let kept = upload_share(&relay.app, "", &opaque_blob(512, 3)).await;
    let (status, _, body) = send(
        &relay.app,
        request("POST", "/v1/share", Body::from(opaque_blob(512, 4))),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(error_code(&body), "upload_rate_limit_exceeded");

    // El límite de subidas no afecta a las descargas.
    let (status, _, _) = send(
        &relay.app,
        request("GET", &format!("/v1/share/{}", kept.id), Body::empty()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn phase7_opengraph_preview_is_generic_unless_sender_opted_in() {
    let static_dir = temp_dir("static");
    fs::create_dir_all(&static_dir).expect("crear dist temporal");
    fs::write(
        static_dir.join("index.html"),
        "<!doctype html>\n<html lang=\"es\">\n  <head>\n    <meta charset=\"UTF-8\" />\n    <title>CocinameTu Web</title>\n  </head>\n  <body><div id=\"app\"></div></body>\n</html>\n",
    )
    .expect("escribir index.html");

    let static_dir_for_state = static_dir.clone();
    let relay = disk_relay_with("opengraph", GIB, move |state| {
        state.with_static_dir(Some(static_dir_for_state))
    });

    async fn landing(app: &Router, id: &str) -> (HeaderMap, String) {
        let (status, headers, body) =
            send(app, request("GET", &format!("/s/{id}"), Body::empty())).await;
        assert_eq!(status, StatusCode::OK);
        (
            headers,
            String::from_utf8(body.to_vec()).expect("HTML UTF-8"),
        )
    }
    let generic_tag = format!("<meta property=\"og:title\" content=\"{GENERIC_SHARE_OG_TITLE}\">");

    // 1. Sin `public_hint_title`: privacidad total, título genérico exacto.
    let private = upload_share(&relay.app, "", &opaque_blob(256, 1)).await;
    let (headers, html) = landing(&relay.app, &private.id).await;
    assert!(
        html.contains(&generic_tag),
        "falta el título genérico: {html}"
    );
    assert_eq!(GENERIC_SHARE_OG_TITLE, "Te han enviado una receta");
    assert!(html.contains("<meta property=\"og:type\" content=\"website\">"));
    assert!(html.contains("<meta property=\"og:site_name\" content=\"CocinameTu\">"));
    assert!(html.contains("<meta property=\"og:description\""));
    // Sigue siendo el `index.html` de la SPA, con las etiquetas dentro de `<head>`.
    assert!(html.contains("<div id=\"app\"></div>"));
    let head_open = html.find("<head>").expect("<head>");
    let head_close = html.find("</head>").expect("</head>");
    let og_at = html.find("og:title").expect("og:title");
    assert!(head_open < og_at && og_at < head_close);
    assert!(headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.starts_with("text/html")));
    assert!(headers
        .get("content-security-policy")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|csp| csp.contains("default-src 'self'")));
    assert_eq!(
        headers.get("x-frame-options").and_then(|v| v.to_str().ok()),
        Some("DENY")
    );

    // 2. Con `public_hint_title`: solo ese título pasa a `og:title`.
    let hint = "Croquetas de la Abuela — 4 raciones";
    let hinted = upload_share(
        &relay.app,
        &format!("?public_hint_title={}", pct(hint)),
        &opaque_blob(256, 2),
    )
    .await;
    assert_eq!(hinted.public_hint_title.as_deref(), Some(hint));
    let (_, html) = landing(&relay.app, &hinted.id).await;
    assert!(html.contains(&format!("<meta property=\"og:title\" content=\"{hint}\">")));
    assert!(!html.contains(GENERIC_SHARE_OG_TITLE));
    let og_title: Option<String> = open_index(&relay.data_dir)
        .query_row(
            "SELECT og_title FROM shares WHERE id = ?1",
            [&hinted.id],
            |row| row.get(0),
        )
        .expect("og_title en index.sqlite");
    assert_eq!(og_title.as_deref(), Some(hint));

    // 3. El título se escapa para HTML: no puede inyectar marcado en la página.
    let hostile = "Tarta \"especial\" <script>alert(1)</script> & 'co'";
    let escaped = upload_share(
        &relay.app,
        &format!("?public_hint_title={}", pct(hostile)),
        &opaque_blob(256, 3),
    )
    .await;
    let (_, html) = landing(&relay.app, &escaped.id).await;
    assert!(html.contains(
        "content=\"Tarta &quot;especial&quot; &lt;script&gt;alert(1)&lt;/script&gt; &amp; &#39;co&#39;\""
    ));
    assert!(!html.contains("<script>alert(1)</script>"));

    // 4. Id inexistente o enlace caducado: mismo título genérico, sin revelar nada.
    let (_, html) = landing(&relay.app, "0123456789abcdef0123456789abcdef").await;
    assert!(html.contains(&generic_tag));
    let now = current_unix_seconds();
    relay
        .storage
        .put_share(
            "caducado0000000000000000000000ab",
            StoredShareBlob {
                ciphertext: opaque_blob(128, 4),
                expires_at_unix: now - 10,
                delete_hash: None,
                public_hint_title: Some("Título de un enlace caducado".to_string()),
            },
            now,
        )
        .expect("guardar enlace caducado");
    let (_, html) = landing(&relay.app, "caducado0000000000000000000000ab").await;
    assert!(html.contains(&generic_tag));
    assert!(!html.contains("Título de un enlace caducado"));

    // 5. Validación del título: máximo 70 caracteres, sin caracteres de control, vacío = ausente.
    let exactly_70 = "ñ".repeat(70);
    let ok_70 = upload_share(
        &relay.app,
        &format!("?public_hint_title={}", pct(&exactly_70)),
        &opaque_blob(256, 5),
    )
    .await;
    assert_eq!(
        ok_70.public_hint_title.as_deref(),
        Some(exactly_70.as_str())
    );

    for invalid in ["x".repeat(71), "Línea 1\nLínea 2".to_string()] {
        let (status, _, body) = send(
            &relay.app,
            request(
                "POST",
                &format!("/v1/share?public_hint_title={}", pct(&invalid)),
                Body::from(opaque_blob(256, 6)),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(error_code(&body), "invalid_public_hint_title");
    }
    let blank = upload_share(
        &relay.app,
        &format!("?public_hint_title={}", pct("   ")),
        &opaque_blob(256, 7),
    )
    .await;
    assert_eq!(blank.public_hint_title, None);

    let _ = fs::remove_dir_all(&static_dir);
}

#[tokio::test]
async fn phase7_share_landing_without_static_dir_serves_minimal_html() {
    let relay = disk_relay("minimal_html", GIB);
    let hinted = upload_share(
        &relay.app,
        &format!("?public_hint_title={}", pct("Paella de domingo")),
        &opaque_blob(256, 1),
    )
    .await;

    let (status, headers, body) = send(
        &relay.app,
        request("GET", &format!("/s/{}", hinted.id), Body::empty()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.starts_with("text/html")));
    let html = String::from_utf8(body.to_vec()).expect("HTML UTF-8");
    assert!(html.starts_with("<!doctype html>"));
    assert!(html.contains("<meta property=\"og:title\" content=\"Paella de domingo\">"));
}

#[tokio::test]
async fn badly_encoded_link_paths_serve_the_web_page() {
    let static_dir = temp_dir("bad_path");
    fs::create_dir_all(&static_dir).expect("crear dist temporal");
    fs::write(
        static_dir.join("index.html"),
        "<!doctype html><html lang=\"es\"><head><title>CocinameTu Web</title></head></html>",
    )
    .expect("escribir index.html");
    let static_dir_for_state = static_dir.clone();
    let relay = disk_relay_with("bad_path_data", GIB, move |state| {
        state.with_static_dir(Some(static_dir_for_state))
    });

    for (path, expected) in [
        ("/s/%E0%A4%A", StatusCode::BAD_REQUEST),
        ("/m/%E0%A4%A", StatusCode::OK),
    ] {
        let (status, headers, body) = send(&relay.app, request("GET", path, Body::empty())).await;
        assert_eq!(status, expected, "{path}");
        assert!(headers.contains_key("content-security-policy"), "{path}");
        assert!(headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.starts_with("text/html")));
        let html = String::from_utf8(body.to_vec()).expect("HTML UTF-8");
        assert!(html.contains("<html lang=\"es\">"), "{path}");
    }

    let _ = fs::remove_dir_all(&static_dir);
}

fn cache_control(headers: &HeaderMap) -> Option<&str> {
    headers.get("cache-control").and_then(|v| v.to_str().ok())
}

/// La descarga de un enlace no autoriza a ninguna caché a conservarla: el enlace puede anularse
/// o caducar en cualquier momento.
#[tokio::test]
async fn share_download_is_not_publicly_cacheable() {
    let relay = disk_relay("share-no-store", GIB);
    let (secret_b64, hash_b64) = delete_secret(3);
    let uploaded = upload_share(
        &relay.app,
        &format!("?ttl_seconds=60&delete_hash={hash_b64}"),
        &opaque_blob(512, 9),
    )
    .await;
    let share_uri = format!("/v1/share/{}", uploaded.id);

    let (status, headers, _) = send(&relay.app, request("GET", &share_uri, Body::empty())).await;
    assert_eq!(status, StatusCode::OK);
    let value = cache_control(&headers).expect("cabecera Cache-Control");
    assert_eq!(value, "no-store");
    assert!(!value.contains("public"));
    assert!(!value.contains("immutable"));
    assert!(!value.contains("max-age"));

    // Tras anularlo, el `404` tampoco se puede guardar.
    let (status, _, _) = send(
        &relay.app,
        request_with_secret("DELETE", &share_uri, &secret_b64),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, headers, _) = send(&relay.app, request("GET", &share_uri, Body::empty())).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(cache_control(&headers), Some("no-store"));
}

/// Ninguna respuesta de la API se guarda en caché, tampoco los errores; las páginas y los
/// archivos estáticos conservan su propia política.
#[tokio::test]
async fn api_responses_are_not_stored_by_caches() {
    let relay = disk_relay("api-no-store", GIB);
    for uri in [
        "/v1/share/no-existe",
        "/v1/sync/canal-que-no-existe?after_seq=0",
        "/v1/qr/session/sesion-que-no-existe/pubkey",
        "/v1/mailbox/buzon-que-no-existe/items",
        "/v1/ruta-que-no-existe",
    ] {
        let (_, headers, _) = send(&relay.app, request("GET", uri, Body::empty())).await;
        assert_eq!(cache_control(&headers), Some("no-store"), "{uri}");
    }

    let (status, headers, _) = send(&relay.app, request("GET", "/healthz", Body::empty())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cache_control(&headers), None);
}

#[tokio::test]
async fn phase7_revocation_requires_matching_delete_secret() {
    let relay = disk_relay("revoke", GIB);
    let blob = opaque_blob(2048, 1);
    let (secret_b64, hash_b64) = delete_secret(7);
    let (wrong_secret_b64, _) = delete_secret(8);

    let revocable = upload_share(&relay.app, &format!("?delete_hash={hash_b64}"), &blob).await;
    assert!(revocable.revocable);
    let share_uri = format!("/v1/share/{}", revocable.id);
    let blob_path = share_path(&relay.data_dir, &revocable.id);

    // El servidor guarda el hash BLAKE3, nunca el secreto.
    let stored_hash: Vec<u8> = open_index(&relay.data_dir)
        .query_row(
            "SELECT delete_hash FROM shares WHERE id = ?1",
            [&revocable.id],
            |row| row.get(0),
        )
        .expect("delete_hash en index.sqlite");
    assert_eq!(stored_hash, blake3_256(&[7_u8; 32]).to_vec());

    // Sin cabecera o con cabecera mal formada -> 400.
    let (status, _, body) = send(&relay.app, request("DELETE", &share_uri, Body::empty())).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error_code(&body), "missing_delete_secret");
    for malformed in ["no es base64url!!", &encode_base64url(&[1_u8; 16])] {
        let (status, _, body) = send(
            &relay.app,
            request_with_secret("DELETE", &share_uri, malformed),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(error_code(&body), "invalid_delete_secret_format");
    }

    // Secreto inválido -> 403 y el blob sigue en disco y descargable.
    let (status, _, body) = send(
        &relay.app,
        request_with_secret("DELETE", &share_uri, &wrong_secret_b64),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(error_code(&body), "invalid_delete_secret");
    assert_eq!(fs::read(&blob_path).expect("blob intacto"), blob);
    let (status, _, body) = send(&relay.app, request("GET", &share_uri, Body::empty())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.as_ref(), blob.as_slice());

    // Un enlace subido sin `delete_hash` no se puede anular con ningún secreto.
    let not_revocable = upload_share(&relay.app, "", &opaque_blob(128, 2)).await;
    let (status, _, body) = send(
        &relay.app,
        request_with_secret(
            "DELETE",
            &format!("/v1/share/{}", not_revocable.id),
            &secret_b64,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(error_code(&body), "invalid_delete_secret");
    assert!(share_path(&relay.data_dir, &not_revocable.id).exists());

    // Secreto correcto -> 204; fichero y fila desaparecen al instante y la descarga da 404.
    let (status, _, _) = send(
        &relay.app,
        request_with_secret("DELETE", &share_uri, &secret_b64),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!blob_path.exists());
    assert_eq!(share_row_count(&relay.data_dir, &revocable.id), 0);
    let (status, _, _) = send(&relay.app, request("GET", &share_uri, Body::empty())).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = send(
        &relay.app,
        request_with_secret("DELETE", &share_uri, &secret_b64),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // `delete_hash` con forma inválida al subir -> 400.
    let (status, _, body) = send(
        &relay.app,
        request(
            "POST",
            &format!("/v1/share?delete_hash={}", encode_base64url(&[9_u8; 31])),
            Body::from(opaque_blob(128, 3)),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error_code(&body), "invalid_delete_hash");
}

#[tokio::test]
async fn phase7_ttl_purge_removes_expired_files_and_rows() {
    let relay = disk_relay("purge", GIB);

    let short_blob = opaque_blob(1500, 1);
    let short_lived = upload_share(&relay.app, "?ttl_seconds=60", &short_blob).await;
    let long_lived = upload_share(&relay.app, "?ttl_seconds=3600", &opaque_blob(700, 2)).await;
    let now = current_unix_seconds();

    // Temporal huérfano de una escritura interrumpida.
    let orphan_tmp = relay
        .data_dir
        .join("shares")
        .join("zz")
        .join(".zz00.bin.interrumpido.tmp");
    fs::create_dir_all(orphan_tmp.parent().expect("dir")).expect("crear shard");
    fs::write(&orphan_tmp, b"a medias").expect("escribir temporal");

    // Antes de que caduque nada, la purga no toca nada (ni el temporal reciente).
    let report = relay.storage.purge_expired(now + 30).expect("purga");
    assert!(!report.removed_anything());
    assert!(orphan_tmp.exists());

    // Pasado el TTL del primero: se borran su fichero y su fila; el segundo sigue.
    let report = relay.storage.purge_expired(now + 120).expect("purga");
    assert_eq!(report.shares_removed, 1);
    assert_eq!(report.bytes_freed, 1500);
    assert_eq!(report.failed_removals, 0);
    assert!(!share_path(&relay.data_dir, &short_lived.id).exists());
    assert_eq!(share_row_count(&relay.data_dir, &short_lived.id), 0);
    assert!(share_path(&relay.data_dir, &long_lived.id).exists());
    assert_eq!(share_row_count(&relay.data_dir, &long_lived.id), 1);
    assert_eq!(relay.storage.used_bytes().expect("bytes usados"), 700);

    let (status, _, _) = send(
        &relay.app,
        request(
            "GET",
            &format!("/v1/share/{}", short_lived.id),
            Body::empty(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = send(
        &relay.app,
        request(
            "GET",
            &format!("/v1/share/{}", long_lived.id),
            Body::empty(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Una hora y media después: cae el segundo enlace y el temporal huérfano de más de una hora.
    let report = relay.storage.purge_expired(now + 5400).expect("purga");
    assert_eq!(report.shares_removed, 1);
    assert_eq!(report.stale_temp_files_removed, 1);
    assert!(!orphan_tmp.exists());
    assert!(!share_path(&relay.data_dir, &long_lived.id).exists());
    assert_eq!(relay.storage.used_bytes().expect("bytes usados"), 0);

    // Una lectura de un enlace caducado todavía sin purgar tampoco lo devuelve, y lo retira.
    let lazy = upload_share(&relay.app, "?ttl_seconds=60", &opaque_blob(64, 3)).await;
    let later = current_unix_seconds() + 61;
    assert_eq!(
        relay
            .storage
            .get_share(&lazy.id, later)
            .expect("leer enlace"),
        None
    );
    assert!(!share_path(&relay.data_dir, &lazy.id).exists());
    assert_eq!(share_row_count(&relay.data_dir, &lazy.id), 0);
}

#[tokio::test]
async fn phase7_periodic_purge_task_deletes_expired_shares() {
    let relay = disk_relay("periodic", GIB);
    let now = current_unix_seconds();
    let expired_id = "ab00000000000000000000000000cafe";
    relay
        .storage
        .put_share(
            expired_id,
            StoredShareBlob {
                ciphertext: opaque_blob(256, 1),
                expires_at_unix: now - 1,
                delete_hash: None,
                public_hint_title: None,
            },
            now,
        )
        .expect("guardar enlace ya caducado");
    let blob_path = share_path(&relay.data_dir, expired_id);
    assert!(blob_path.exists());

    let storage: Arc<dyn BlindStorage> = relay.storage.clone();
    let task = spawn_periodic_purge(storage, Duration::from_millis(25));
    let mut purged = false;
    for _ in 0..200 {
        if !blob_path.exists() && share_row_count(&relay.data_dir, expired_id) == 0 {
            purged = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    task.abort();
    assert!(
        purged,
        "la tarea periódica debe borrar el enlace caducado del disco y del índice"
    );
}

#[tokio::test]
async fn phase7_storage_quota_purges_expired_then_rejects_with_507() {
    // Cuota de 3.000 bytes: caben exactamente tres blobs de 1.000 bytes.
    let relay = disk_relay("quota", 3000);
    let now = current_unix_seconds();

    // Un blob ya caducado ocupa 1.000 bytes de la cuota hasta que alguien lo purgue.
    let expired_id = "cd00000000000000000000000000beef";
    relay
        .storage
        .put_share(
            expired_id,
            StoredShareBlob {
                ciphertext: opaque_blob(1000, 1),
                expires_at_unix: now - 1,
                delete_hash: None,
                public_hint_title: None,
            },
            now,
        )
        .expect("guardar enlace ya caducado");

    upload_share(&relay.app, "", &opaque_blob(1000, 2)).await;
    upload_share(&relay.app, "", &opaque_blob(1000, 3)).await;
    assert_eq!(relay.storage.used_bytes().expect("bytes usados"), 3000);

    // La cuota está llena, pero purgar el caducado deja sitio: la subida se acepta.
    let fitted = upload_share(&relay.app, "", &opaque_blob(1000, 4)).await;
    assert!(share_path(&relay.data_dir, &fitted.id).exists());
    assert!(!share_path(&relay.data_dir, expired_id).exists());
    assert_eq!(share_row_count(&relay.data_dir, expired_id), 0);
    assert_eq!(relay.storage.used_bytes().expect("bytes usados"), 3000);

    // Ya no queda nada caducado que purgar: 507 y ni un byte nuevo en disco.
    let (status, _, body) = send(
        &relay.app,
        request("POST", "/v1/share", Body::from(opaque_blob(1000, 5))),
    )
    .await;
    assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(error_code(&body), "storage_quota_exceeded");
    assert_eq!(relay.storage.used_bytes().expect("bytes usados"), 3000);
    assert!(find_temp_files(&relay.data_dir).is_empty());
    let total_rows: i64 = open_index(&relay.data_dir)
        .query_row("SELECT COUNT(*) FROM shares", [], |row| row.get(0))
        .expect("contar enlaces");
    assert_eq!(total_rows, 3);

    // Los sobres de buzón también cuentan para la cuota.
    let (status, _, body) = send(
        &relay.app,
        json_request(
            "POST",
            "/v1/mailbox",
            &RegisterMailboxRequest {
                box_id: "libro-sin-sitio".to_string(),
                xwing_pubkey_b64: encode_base64url(&opaque_blob(XWING_PUBLIC_KEY_BYTES, 6)),
                owner_token_hash_b64: Some(delete_secret(6).1),
            },
        ),
    )
    .await;
    assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(error_code(&body), "storage_quota_exceeded");
}

#[tokio::test]
async fn phase7_mailbox_items_on_disk_and_receipt_confirmation() {
    let relay = disk_relay("mailbox", GIB);
    let box_id = "libro-navidad-2026";
    let pubkey = opaque_blob(XWING_PUBLIC_KEY_BYTES, 1);
    let (owner_secret_b64, owner_hash_b64) = delete_secret(21);
    let (other_secret_b64, other_hash_b64) = delete_secret(22);

    let register = |pubkey: &[u8], owner_hash: Option<&str>, target: &str| {
        json_request(
            "POST",
            "/v1/mailbox",
            &RegisterMailboxRequest {
                box_id: target.to_string(),
                xwing_pubkey_b64: encode_base64url(pubkey),
                owner_token_hash_b64: owner_hash.map(str::to_string),
            },
        )
    };

    let (status, _, _) = send(&relay.app, register(&pubkey, Some(&owner_hash_b64), box_id)).await;
    assert_eq!(status, StatusCode::CREATED);

    // Clave pública en `mailboxes/{box_id}/pubkey.bin`.
    let box_dir = relay.data_dir.join("mailboxes").join(box_id);
    assert_eq!(
        fs::read(box_dir.join("pubkey.bin")).expect("pubkey.bin"),
        pubkey
    );
    let (status, _, body) = send(
        &relay.app,
        request(
            "GET",
            &format!("/v1/mailbox/{box_id}/pubkey"),
            Body::empty(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.as_ref(), pubkey.as_slice());

    // Dos familiares depositan sus sobres: un fichero `.bin` en crudo por sobre.
    let envelope_len = XWING_CIPHERTEXT_BYTES + XCHACHA20_NONCE_BYTES + 16 + 300;
    let mut item_ids = Vec::new();
    for seed in [31_u32, 32] {
        let envelope = opaque_blob(envelope_len, seed);
        let (status, _, body) = send(
            &relay.app,
            request(
                "POST",
                &format!("/v1/mailbox/{box_id}/items"),
                Body::from(envelope.clone()),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let posted: PostMailboxItemResponse = serde_json::from_slice(&body).expect("json");
        assert_eq!(
            fs::read(
                box_dir
                    .join("items")
                    .join(format!("{}.bin", posted.item_id))
            )
            .expect("sobre en disco"),
            envelope
        );
        item_ids.push(posted.item_id);
    }
    assert!(find_temp_files(&relay.data_dir).is_empty());

    let list_items = || async {
        let (status, _, body) = send(
            &relay.app,
            request_with_secret(
                "GET",
                &format!("/v1/mailbox/{box_id}/items"),
                &owner_secret_b64,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        serde_json::from_slice::<ListMailboxItemsResponse>(&body)
            .expect("json")
            .items
    };
    let listed = list_items().await;
    assert_eq!(
        listed.iter().map(|i| i.item_id.clone()).collect::<Vec<_>>(),
        item_ids
    );
    assert_eq!(listed[0].size_bytes, envelope_len as u64);
    // El listado trae solo metadatos; el sobre se descarga por su identificador.
    let (status, _, body) = send(
        &relay.app,
        request_with_secret(
            "GET",
            &format!("/v1/mailbox/{box_id}/items/{}", item_ids[0]),
            &owner_secret_b64,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.as_ref(), opaque_blob(envelope_len, 31).as_slice());

    let first_item_uri = format!("/v1/mailbox/{box_id}/items/{}", item_ids[0]);
    let first_item_path = box_dir.join("items").join(format!("{}.bin", item_ids[0]));

    // Confirmación sin secreto -> 400; con secreto ajeno -> 403 y el sobre sigue.
    let (status, _, body) = send(
        &relay.app,
        request("DELETE", &first_item_uri, Body::empty()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error_code(&body), "missing_delete_secret");
    let (status, _, body) = send(
        &relay.app,
        request_with_secret("DELETE", &first_item_uri, &other_secret_b64),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(error_code(&body), "invalid_delete_secret");
    assert!(first_item_path.exists());

    // Volver a registrar el buzón con la misma clave es idempotente y no cambia el hash del organizador.
    let (status, _, _) = send(&relay.app, register(&pubkey, Some(&other_hash_b64), box_id)).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _, _) = send(
        &relay.app,
        request_with_secret("DELETE", &first_item_uri, &other_secret_b64),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Con otra clave pública, conflicto.
    let (status, _, body) = send(
        &relay.app,
        register(
            &opaque_blob(XWING_PUBLIC_KEY_BYTES, 99),
            Some(&other_hash_b64),
            box_id,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error_code(&body), "mailbox_already_exists");

    // El organizador confirma la recepción -> 204 y el servidor borra fichero y fila.
    let (status, _, _) = send(
        &relay.app,
        request_with_secret("DELETE", &first_item_uri, &owner_secret_b64),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!first_item_path.exists());
    let remaining = list_items().await;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].item_id, item_ids[1]);
    let (status, _, _) = send(
        &relay.app,
        request_with_secret("DELETE", &first_item_uri, &owner_secret_b64),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Un registro sin `owner_token_hash_b64` se rechaza.
    let (status, _, body) = send(
        &relay.app,
        register(&pubkey, None, "libro-sin-confirmacion"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error_code(&body), "missing_owner_token_hash");

    // Los sobres caducan con el mismo TTL que los enlaces y los alcanza la purga.
    let now = current_unix_seconds();
    let report = relay
        .storage
        .purge_expired(now + DEFAULT_SHARE_TTL_SECONDS + 60)
        .expect("purga");
    assert_eq!(report.mailbox_items_removed, 1);
    assert!(!box_dir
        .join("items")
        .join(format!("{}.bin", item_ids[1]))
        .exists());
    // El buzón queda sin sobres y lleva ese mismo tiempo sin registros ni envíos, así que la
    // misma pasada lo borra: fila, clave pública y directorio.
    assert_eq!(report.mailboxes_removed, 1);
    assert!(!box_dir.exists());
    let (status, _, body) = send(
        &relay.app,
        request("GET", &format!("/v1/mailbox/{box_id}/items"), Body::empty()),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error_code(&body), "mailbox_not_found");
}

#[tokio::test]
async fn phase7_hosted_checkout_and_temporary_print_pdfs() {
    let relay = disk_relay_with("print", GIB, |mut state| {
        state.print_provider = Arc::new(
            HostedCheckoutPrintProvider::new(
                "https://print.example.test/checkout",
                "https://cocinametu.es/",
            )
            .expect("proveedor de checkout alojado")
            .with_merchant_id(Some("familia-123".to_string())),
        );
        // Límite general de 1 KiB para blobs y de 512 KiB para los PDF de imprenta: el PDF de 200 KiB de
        // abajo solo cabe porque su ruta tiene un límite de cuerpo propio.
        state.max_blob_bytes = 1024;
        state.print_file_max_bytes = 512 * 1024;
        state
    });

    let mut interior_pdf = b"%PDF-1.7\n".to_vec();
    interior_pdf.extend(opaque_blob(200 * 1024, 1));
    let mut cover_pdf = b"%PDF-1.7\n".to_vec();
    cover_pdf.extend(opaque_blob(4096, 2));
    let sha256_hex = |bytes: &[u8]| -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };

    // Presupuesto: mismo cálculo que el estimador local, con el nombre del adaptador alojado.
    let (status, _, body) = send(
        &relay.app,
        json_request(
            "POST",
            "/v1/print/quote",
            &PrintQuoteRequest {
                page_count: 120,
                trim_size: "170x240mm".to_string(),
                binding_type: "hardcover".to_string(),
                paper_ppi: 400,
                copies: 2,
                country_code: "ES".to_string(),
                postal_code: "28001".to_string(),
            },
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let quote: PrintQuoteResponse = serde_json::from_slice(&body).expect("quote json");
    assert_eq!(quote.provider_name, "hosted_checkout");
    assert_eq!(quote.printing_cents, (1_150 + 120 * 6) * 2);
    assert_eq!(quote.total_cents, quote.printing_cents + 495 + 120);

    // Checkout: URL del proveedor alojado con las URL temporales de los dos PDF.
    let (status, _, body) = send(
        &relay.app,
        json_request(
            "POST",
            "/v1/print/checkout",
            &PrintCheckoutRequest {
                quote_id: quote.quote_id,
                page_count: 120,
                trim_size: "170x240mm".to_string(),
                binding_type: "hardcover".to_string(),
                copies: 2,
                country_code: "es".to_string(),
                postal_code: "28001".to_string(),
                interior_pdf_sha256: sha256_hex(&interior_pdf).to_ascii_uppercase(),
                cover_pdf_sha256: sha256_hex(&cover_pdf),
            },
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let checkout: PrintCheckoutResponse = serde_json::from_slice(&body).expect("checkout json");
    let order_id = checkout.order_id.clone();
    assert_eq!(
        order_id.len(),
        32,
        "el order_id son 128 bits aleatorios en hex"
    );
    assert_eq!(checkout.pdf_upload_ttl_seconds, PRINT_FILE_TTL_SECONDS);
    assert_eq!(checkout.pdf_upload_ttl_seconds, 72 * 3600);
    assert!(checkout
        .checkout_url
        .starts_with("https://print.example.test/checkout?"));
    for expected in [
        format!(
            "interior_url=https%3A%2F%2Fcocinametu.es%2Fv1%2Fprint%2Ffiles%2F{order_id}%2Finterior.pdf"
        ),
        format!(
            "cover_url=https%3A%2F%2Fcocinametu.es%2Fv1%2Fprint%2Ffiles%2F{order_id}%2Fcover.pdf"
        ),
        format!("reference={order_id}"),
        "pages=120".to_string(),
        "binding=hardcover".to_string(),
        "copies=2".to_string(),
        "country=ES".to_string(),
        "merchant_id=familia-123".to_string(),
    ] {
        assert!(
            checkout.checkout_url.contains(&expected),
            "falta `{expected}` en {}",
            checkout.checkout_url
        );
    }
    // Ni el código postal ni ningún dato personal viajan al proveedor ni se guardan.
    assert!(!checkout.checkout_url.contains("28001"));
    let index_dump: Vec<String> = {
        let conn = open_index(&relay.data_dir);
        let mut stmt = conn
            .prepare("SELECT order_id || interior_sha256 || cover_sha256 FROM print_orders")
            .expect("prepare");
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .expect("query");
        rows.map(|r| r.expect("fila")).collect()
    };
    assert_eq!(index_dump.len(), 1);
    assert!(!index_dump[0].contains("28001"));

    let interior_uri = format!("/v1/print/files/{order_id}/interior.pdf");
    let cover_uri = format!("/v1/print/files/{order_id}/cover.pdf");

    // Todavía no se ha subido nada.
    let (status, _, _) = send(&relay.app, request("GET", &interior_uri, Body::empty())).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Rechazos: no es un PDF, hash distinto del declarado, pedido inexistente, nombre de fichero desconocido.
    let (status, _, body) = send(
        &relay.app,
        request("PUT", &interior_uri, Body::from(opaque_blob(2048, 3))),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error_code(&body), "invalid_pdf");

    let (status, _, body) = send(
        &relay.app,
        request("PUT", &interior_uri, Body::from(cover_pdf.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error_code(&body), "pdf_hash_mismatch");

    let (status, _, body) = send(
        &relay.app,
        request(
            "PUT",
            "/v1/print/files/00000000000000000000000000000000/interior.pdf",
            Body::from(interior_pdf.clone()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error_code(&body), "print_order_not_found");

    let (status, _, body) = send(
        &relay.app,
        request(
            "PUT",
            &format!("/v1/print/files/{order_id}/extra.pdf"),
            Body::from(interior_pdf.clone()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error_code(&body), "print_file_not_found");

    let mut oversized_pdf = b"%PDF-1.7\n".to_vec();
    oversized_pdf.extend(opaque_blob(512 * 1024, 4));
    let (status, _, body) = send(
        &relay.app,
        request("PUT", &interior_uri, Body::from(oversized_pdf)),
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(error_code(&body), "pdf_too_large");
    assert!(!relay.data_dir.join("print").join(&order_id).exists());

    // Subida correcta de los dos PDF: en disco bajo `print/{order_id}/` y descargables por su URL temporal.
    let (status, _, body) = send(
        &relay.app,
        request("PUT", &interior_uri, Body::from(interior_pdf.clone())),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "{}",
        String::from_utf8_lossy(&body)
    );
    let stored: PrintFileUploadResponse = serde_json::from_slice(&body).expect("json");
    assert_eq!(stored.order_id, order_id);
    assert_eq!(stored.file_name, "interior.pdf");
    assert_eq!(stored.size_bytes, interior_pdf.len());
    let (status, _, _) = send(
        &relay.app,
        request("PUT", &cover_uri, Body::from(cover_pdf.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let order_dir = relay.data_dir.join("print").join(&order_id);
    assert_eq!(
        fs::read(order_dir.join("interior.pdf")).expect("interior en disco"),
        interior_pdf
    );
    assert_eq!(
        fs::read(order_dir.join("cover.pdf")).expect("cover en disco"),
        cover_pdf
    );
    assert!(find_temp_files(&relay.data_dir).is_empty());

    let (status, headers, body) =
        send(&relay.app, request("GET", &interior_uri, Body::empty())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers.get("content-type").and_then(|v| v.to_str().ok()),
        Some("application/pdf")
    );
    assert_eq!(body.as_ref(), interior_pdf.as_slice());
    let (status, _, body) = send(&relay.app, request("GET", &cover_uri, Body::empty())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.as_ref(), cover_pdf.as_slice());

    // A las 72 h la purga borra el pedido y sus PDF.
    let now = current_unix_seconds();
    let report = relay
        .storage
        .purge_expired(now + 71 * 3600)
        .expect("purga antes de caducar");
    assert_eq!(report.print_orders_removed, 0);
    let report = relay
        .storage
        .purge_expired(now + 72 * 3600 + 60)
        .expect("purga tras caducar");
    assert_eq!(report.print_orders_removed, 1);
    assert_eq!(
        report.bytes_freed,
        (interior_pdf.len() + cover_pdf.len()) as u64
    );
    assert!(!order_dir.exists());
    assert_eq!(relay.storage.used_bytes().expect("bytes usados"), 0);
    let (status, _, _) = send(&relay.app, request("GET", &interior_uri, Body::empty())).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn phase7_in_memory_backend_keeps_same_revocation_hint_and_purge_semantics() {
    let storage = Arc::new(InMemoryBlindStorage::with_max_total_bytes(2500));
    let app = build_relay_router(RelayAppState::with_storage(storage.clone()));
    let (secret_b64, hash_b64) = delete_secret(40);
    let (wrong_secret_b64, _) = delete_secret(41);

    let uploaded = upload_share(
        &app,
        &format!(
            "?delete_hash={hash_b64}&public_hint_title={}",
            pct("Gazpacho de la tía Carmen")
        ),
        &opaque_blob(1000, 1),
    )
    .await;
    assert!(uploaded.revocable);
    let share_uri = format!("/v1/share/{}", uploaded.id);

    let (status, _, body) = send(
        &app,
        request("GET", &format!("/s/{}", uploaded.id), Body::empty()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body)
        .contains("<meta property=\"og:title\" content=\"Gazpacho de la tía Carmen\">"));

    let (status, _, _) = send(
        &app,
        request_with_secret("DELETE", &share_uri, &wrong_secret_b64),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = send(&app, request("GET", &share_uri, Body::empty())).await;
    assert_eq!(status, StatusCode::OK);

    let (status, _, _) = send(&app, request_with_secret("DELETE", &share_uri, &secret_b64)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = send(&app, request("GET", &share_uri, Body::empty())).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(storage.used_bytes().expect("bytes usados"), 0);

    // Cuota y purga con `now` inyectado, igual que en disco.
    let short = upload_share(&app, "?ttl_seconds=60", &opaque_blob(1000, 2)).await;
    upload_share(&app, "?ttl_seconds=3600", &opaque_blob(1000, 3)).await;
    let (status, _, body) = send(
        &app,
        request("POST", "/v1/share", Body::from(opaque_blob(1000, 4))),
    )
    .await;
    assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(error_code(&body), "storage_quota_exceeded");

    let now = current_unix_seconds();
    let report = storage.purge_expired(now + 120).expect("purga en memoria");
    assert_eq!(report.shares_removed, 1);
    assert_eq!(report.bytes_freed, 1000);
    assert_eq!(storage.used_bytes().expect("bytes usados"), 1000);
    assert_eq!(
        storage
            .get_share_meta(&short.id, now)
            .expect("metadatos en memoria"),
        None
    );
    upload_share(&app, "", &opaque_blob(1000, 5)).await;
}

#[tokio::test]
async fn phase7_orphan_blob_without_index_row_is_removed_by_purge() {
    let relay = disk_relay("orphan-cleanup", GIB);
    let live_share = upload_share(&relay.app, "?ttl_seconds=86400", &opaque_blob(300, 1)).await;

    // 1. Blob de enlace huérfano (sin fila en index.sqlite)
    let orphan_share = relay
        .data_dir
        .join("shares")
        .join("ab")
        .join("ab000000000000000000000000000001.bin");
    fs::create_dir_all(orphan_share.parent().expect("dir")).expect("crear shard");
    fs::write(&orphan_share, vec![0x11_u8; 512]).expect("escribir blob huérfano");

    // 2. Sobre de buzón huérfano + pubkey.bin legítima que NO debe borrarse
    let box_dir = relay.data_dir.join("mailboxes").join("box-orphan-test");
    let orphan_item = box_dir.join("items").join("item-orphan-01.bin");
    fs::create_dir_all(orphan_item.parent().expect("dir")).expect("crear items");
    fs::write(box_dir.join("pubkey.bin"), [0x22_u8; 1216]).expect("escribir pubkey");
    fs::write(&orphan_item, [0x33_u8; 256]).expect("escribir sobre huérfano");

    // 3. PDF de imprenta huérfano
    let orphan_pdf = relay
        .data_dir
        .join("print")
        .join("order-orphan-01")
        .join("interior.pdf");
    fs::create_dir_all(orphan_pdf.parent().expect("dir")).expect("crear pedido");
    fs::write(&orphan_pdf, b"%PDF-1.4\nhuerfano").expect("escribir pdf huérfano");
    let pdf_len = fs::metadata(&orphan_pdf).expect("meta pdf").len();

    let now = current_unix_seconds();
    let report = relay
        .storage
        .purge_expired(now + 4_000)
        .expect("purga con conciliación");
    assert!(report.removed_anything());
    assert_eq!(report.orphan_files_removed, 3);
    assert_eq!(report.orphan_bytes_freed, 512 + 256 + pdf_len);
    assert_eq!(report.failed_removals, 0);

    assert!(!orphan_share.exists());
    assert!(!orphan_item.exists());
    assert!(!orphan_pdf.exists());
    assert!(share_path(&relay.data_dir, &live_share.id).exists());
    assert!(box_dir.join("pubkey.bin").exists());
}

#[tokio::test]
async fn phase7_recent_file_without_row_is_kept() {
    let relay = disk_relay("orphan-recent", GIB);

    let recent_share = relay
        .data_dir
        .join("shares")
        .join("cd")
        .join("cd000000000000000000000000000002.bin");
    fs::create_dir_all(recent_share.parent().expect("dir")).expect("crear shard");
    fs::write(&recent_share, [0x44_u8; 400]).expect("escribir blob reciente");

    let recent_item = relay
        .data_dir
        .join("mailboxes")
        .join("box-recent")
        .join("items")
        .join("item-recent.bin");
    fs::create_dir_all(recent_item.parent().expect("dir")).expect("crear items");
    fs::write(&recent_item, [0x55_u8; 200]).expect("escribir sobre reciente");

    let recent_pdf = relay
        .data_dir
        .join("print")
        .join("order-recent")
        .join("cover.pdf");
    fs::create_dir_all(recent_pdf.parent().expect("dir")).expect("crear pedido");
    fs::write(&recent_pdf, b"%PDF-1.4\nreciente").expect("escribir pdf reciente");

    let now = current_unix_seconds();
    let report = relay
        .storage
        .purge_expired(now + 120)
        .expect("purga reciente");
    assert_eq!(report.orphan_files_removed, 0);
    assert_eq!(report.orphan_bytes_freed, 0);
    assert!(recent_share.exists());
    assert!(recent_item.exists());
    assert!(recent_pdf.exists());
}

#[test]
fn phase7_legacy_json_files_are_reported_not_deleted() {
    let data_dir = temp_dir("legacy-json");
    let legacy_path = data_dir.join("shares").join("0123abcd.json");
    fs::create_dir_all(legacy_path.parent().expect("dir")).expect("crear shares");
    let legacy_payload = br#"{"ciphertext":"legacy-pre-phase7"}"#;
    fs::write(&legacy_path, legacy_payload).expect("escribir json heredado");

    let storage = FilesystemBlindStorage::with_max_total_bytes(&data_dir, GIB)
        .expect("abrir almacén con fichero heredado");
    let legacy_report = storage.scan_legacy_files();
    assert_eq!(legacy_report.file_count, 1);
    assert_eq!(legacy_report.total_bytes, legacy_payload.len() as u64);

    let purge_report = storage
        .purge_expired(current_unix_seconds() + 10_000)
        .expect("purgar almacén con legado");
    assert_eq!(purge_report.orphan_files_removed, 0);
    assert!(legacy_path.exists());

    #[cfg(unix)]
    {
        use std::net::{TcpListener, TcpStream};
        use std::process::{Command, Stdio};

        let listener = TcpListener::bind("127.0.0.1:0").expect("puerto libre");
        let addr = listener.local_addr().expect("addr");
        drop(listener);

        let child = Command::new(env!("CARGO_BIN_EXE_recetario-relay-server"))
            .env("RELAY_BIND_ADDR", addr.to_string())
            .env("RELAY_DATA_DIR", &data_dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("arrancar relay con fichero heredado");

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }

        let _ = Command::new("kill")
            .args(["-TERM", &child.id().to_string()])
            .status();
        let output = child.wait_with_output().expect("esperar salida del relay");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("1 ficheros")
                && stderr.contains(&format!("{} bytes", legacy_payload.len())),
            "el arranque no mencionó el fichero heredado en stderr:\n{stderr}"
        );
        assert!(legacy_path.exists(), "el fichero heredado no debe borrarse");
    }

    let _ = fs::remove_dir_all(&data_dir);
}

#[tokio::test]
async fn phase7_print_checkout_rejects_invalid_specs_and_non_hex_hashes() {
    let relay = disk_relay("checkout-validation", GIB);

    let (status, _, body) = send(
        &relay.app,
        json_request(
            "POST",
            "/v1/print/checkout",
            &PrintCheckoutRequest {
                quote_id: "q-1".to_string(),
                page_count: 1,
                trim_size: "170x240mm".to_string(),
                binding_type: "hardcover".to_string(),
                copies: 1,
                country_code: "ES".to_string(),
                postal_code: "28001".to_string(),
                interior_pdf_sha256: "a".repeat(64),
                cover_pdf_sha256: "b".repeat(64),
            },
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error_code(&body), "invalid_checkout_spec");

    let (status, _, body) = send(
        &relay.app,
        json_request(
            "POST",
            "/v1/print/checkout",
            &PrintCheckoutRequest {
                quote_id: "q-1".to_string(),
                page_count: 40,
                trim_size: "170x240mm".to_string(),
                binding_type: "hardcover".to_string(),
                copies: 1,
                country_code: "ES".to_string(),
                postal_code: "28001".to_string(),
                interior_pdf_sha256: "z".repeat(64),
                cover_pdf_sha256: "b".repeat(64),
            },
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error_code(&body), "invalid_checkout_spec");

    let conn = open_index(&relay.data_dir);
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM print_orders", [], |r| r.get(0))
        .expect("count");
    assert_eq!(count, 0);
}

fn build_multipart_share_payload(
    boundary: &str,
    blob: &[u8],
    public_hint_title: Option<&str>,
) -> Vec<u8> {
    let mut body = Vec::new();
    if let Some(hint) = public_hint_title {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"public_hint_title\"\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n",
        );
        body.extend_from_slice(hint.as_bytes());
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        b"Content-Disposition: form-data; name=\"blob\"; filename=\"share.bin\"\r\nContent-Type: application/octet-stream\r\n\r\n",
    );
    body.extend_from_slice(blob);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

#[tokio::test]
async fn phase7_share_accepts_multipart_hint_title_without_query_and_validates() {
    let relay = disk_relay_with("multipart-hint", GIB, |mut state| {
        state.max_blob_bytes = 2048;
        state
    });
    let boundary = "----cocinametu-test-boundary-01";
    let blob = opaque_blob(256, 77);

    // 1. Multipart con `public_hint_title` en el cuerpo y sin parámetros en la URL -> 201 y og:title.
    let body_hint = "Croquetas de la abuela Carmen";
    let req_body = build_multipart_share_payload(boundary, &blob, Some(body_hint));
    let req = Request::builder()
        .method("POST")
        .uri("/v1/share")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(req_body))
        .expect("request");
    let (status, _, resp_bytes) = send(&relay.app, req).await;
    assert_eq!(status, StatusCode::CREATED);
    let created: ShareUploadResponse = serde_json::from_slice(&resp_bytes).expect("json");
    assert_eq!(created.public_hint_title.as_deref(), Some(body_hint));
    assert_eq!(created.size_bytes, blob.len());

    let (_, _, downloaded_blob) = send(
        &relay.app,
        Request::builder()
            .method("GET")
            .uri(format!("/v1/share/{}", created.id))
            .body(Body::empty())
            .expect("get blob"),
    )
    .await;
    assert_eq!(downloaded_blob.as_ref(), blob.as_slice());

    let (_, _, landing_bytes) = send(
        &relay.app,
        Request::builder()
            .method("GET")
            .uri(format!("/s/{}", created.id))
            .body(Body::empty())
            .expect("get /s/{id}"),
    )
    .await;
    let landing_html = String::from_utf8(landing_bytes.to_vec()).expect("html utf8");
    assert!(landing_html.contains(&format!(
        "<meta property=\"og:title\" content=\"{body_hint}\">"
    )));

    // 2. Compatibilidad hacia atrás: application/octet-stream con query param sigue devolviendo 201.
    let legacy = upload_share(
        &relay.app,
        &format!("?public_hint_title={}", pct(body_hint)),
        &blob,
    )
    .await;
    assert_eq!(legacy.public_hint_title.as_deref(), Some(body_hint));

    // 3. Si llegan ambos títulos (cuerpo y consulta), prevalece el del cuerpo.
    let both_req = Request::builder()
        .method("POST")
        .uri("/v1/share?public_hint_title=TituloDeConsulta")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(build_multipart_share_payload(
            boundary,
            &blob,
            Some("TituloDelCuerpo"),
        )))
        .expect("both request");
    let (status, _, both_bytes) = send(&relay.app, both_req).await;
    assert_eq!(status, StatusCode::CREATED);
    let both_created: ShareUploadResponse = serde_json::from_slice(&both_bytes).expect("json");
    assert_eq!(
        both_created.public_hint_title.as_deref(),
        Some("TituloDelCuerpo")
    );

    // 4. Título de 71 caracteres o con caracteres de control en el cuerpo -> 400 invalid_public_hint_title.
    let too_long = "ñ".repeat(71);
    for invalid in [too_long.as_str(), "Linea\nProhibida"] {
        let bad_req = Request::builder()
            .method("POST")
            .uri("/v1/share")
            .header(
                "content-type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(Body::from(build_multipart_share_payload(
                boundary,
                &blob,
                Some(invalid),
            )))
            .expect("bad hint req");
        let (status, _, err_bytes) = send(&relay.app, bad_req).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(error_code(&err_bytes), "invalid_public_hint_title");
    }

    // 5. Paquete mayor que el límite en multipart -> 413.
    let oversized_blob = opaque_blob(2049, 99);
    let oversized_req = Request::builder()
        .method("POST")
        .uri("/v1/share")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(build_multipart_share_payload(
            boundary,
            &oversized_blob,
            Some("Paquete gigante"),
        )))
        .expect("oversized req");
    let (status, _, err_bytes) = send(&relay.app, oversized_req).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(error_code(&err_bytes), "blob_too_large");
}
