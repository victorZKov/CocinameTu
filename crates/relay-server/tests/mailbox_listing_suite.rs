//! Buzones (`/v1/mailbox/{box_id}/items`): el listado devuelve una página de metadatos sin el
//! contenido de los sobres, cada sobre se descarga por separado y un buzón admite un número
//! limitado de sobres y de bytes pendientes de recoger.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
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
    build_relay_router, ApiErrorBody, BlindStorage, FilesystemBlindStorage, InMemoryBlindStorage,
    IpRateLimiter, ListMailboxItemsResponse, MailboxLimits, PostMailboxItemResponse,
    RegisterMailboxRequest, RelayAppState, DEFAULT_MAILBOX_MAX_BYTES, DEFAULT_MAILBOX_MAX_ITEMS,
    DEFAULT_MAILBOX_PAGE_SIZE, MAX_MAILBOX_PAGE_SIZE,
};
use tower::ServiceExt;

/// Tamaño mínimo que el servidor acepta para un sobre.
const MIN_ENVELOPE_BYTES: usize = XWING_CIPHERTEXT_BYTES + XCHACHA20_NONCE_BYTES + 16;
/// Sobres del test de paginación. Entre todos ocupan más de 100 KiB, así que un listado de
/// pocos KiB no puede llevar su contenido.
const PAGINATED_ITEMS: usize = 120;
const _: () = assert!(PAGINATED_ITEMS * MIN_ENVELOPE_BYTES > 100 * 1024);

/// Borra el directorio temporal del almacén en disco al terminar el test.
struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn relay_with(storage: Arc<dyn BlindStorage>) -> Router {
    let mut state = RelayAppState::with_storage(storage);
    state.rate_limiter = Arc::new(IpRateLimiter::new(100_000, Duration::from_secs(60)));
    state.upload_rate_limiter = Arc::new(IpRateLimiter::new(100_000, Duration::from_secs(60)));
    build_relay_router(state)
}

/// Un relay sobre el almacén en memoria y otro sobre el almacén en disco, con los mismos topes.
fn relays(label: &str, limits: MailboxLimits) -> (Vec<(&'static str, Router)>, TempDir) {
    let data_dir =
        std::env::temp_dir().join(format!("cocinametu_mailbox_{label}_{}", new_uuid_v7()));
    let disk = FilesystemBlindStorage::new(&data_dir)
        .expect("abrir almacén en disco")
        .with_mailbox_limits(limits);
    let memory = InMemoryBlindStorage::new().with_mailbox_limits(limits);
    (
        vec![
            ("memoria", relay_with(Arc::new(memory))),
            ("disco", relay_with(Arc::new(disk))),
        ],
        TempDir(data_dir),
    )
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
        .expect("petición")
}

fn error_code(body: &Bytes) -> String {
    serde_json::from_slice::<ApiErrorBody>(body)
        .expect("cuerpo de error JSON")
        .error
}

fn envelope(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| seed.wrapping_add((i % 251) as u8))
        .collect()
}

/// Secreto del organizador en base64url y su hash `BLAKE3`, también en base64url.
fn owner_secret() -> (String, String) {
    let secret = [7_u8; 32];
    (
        encode_base64url(&secret),
        encode_base64url(&blake3_256(&secret)),
    )
}

async fn register_mailbox(app: &Router, box_id: &str, owner_hash_b64: Option<&str>) {
    let payload = RegisterMailboxRequest {
        box_id: box_id.to_string(),
        xwing_pubkey_b64: encode_base64url(&envelope(XWING_PUBLIC_KEY_BYTES, 1)),
        owner_token_hash_b64: owner_hash_b64.map(str::to_string),
    };
    let (status, _, _) = send(
        app,
        Request::builder()
            .method("POST")
            .uri("/v1/mailbox")
            .header("content-type", "application/json")
            .body(Body::from(serde_json::to_vec(&payload).expect("json")))
            .expect("petición"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
}

async fn post_item(app: &Router, box_id: &str, bytes: Vec<u8>) -> (StatusCode, Bytes) {
    let (status, _, body) = send(
        app,
        request(
            "POST",
            &format!("/v1/mailbox/{box_id}/items"),
            Body::from(bytes),
        ),
    )
    .await;
    (status, body)
}

async fn post_item_ok(app: &Router, box_id: &str, bytes: Vec<u8>) -> String {
    let (status, body) = post_item(app, box_id, bytes).await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "{}",
        String::from_utf8_lossy(&body)
    );
    serde_json::from_slice::<PostMailboxItemResponse>(&body)
        .expect("respuesta JSON")
        .item_id
}

async fn list_page(app: &Router, box_id: &str, query: &str) -> (ListMailboxItemsResponse, usize) {
    let (status, _, body) = send(
        app,
        request(
            "GET",
            &format!("/v1/mailbox/{box_id}/items{query}"),
            Body::empty(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{query}");
    let text = String::from_utf8_lossy(&body);
    assert!(
        !text.contains("envelope"),
        "el listado no lleva contenido de sobres"
    );
    (
        serde_json::from_slice(&body).expect("listado JSON"),
        body.len(),
    )
}

#[tokio::test]
async fn mailbox_listing_is_paginated_and_carries_no_envelope_bytes() {
    let (relays, _cleanup) = relays("pages", MailboxLimits::default());
    for (store, app) in relays {
        let box_id = "libro-de-la-abuela";
        register_mailbox(&app, box_id, None).await;
        let mut posted = BTreeSet::new();
        for n in 0..PAGINATED_ITEMS {
            let seed = (n % 251) as u8;
            posted.insert(post_item_ok(&app, box_id, envelope(MIN_ENVELOPE_BYTES, seed)).await);
        }
        assert_eq!(posted.len(), PAGINATED_ITEMS, "{store}");

        // Primera página: 50 metadatos y un cursor. La respuesta ocupa pocos KiB aunque el buzón
        // guarde más de 100 KiB de sobres.
        let (first, first_len) = list_page(&app, box_id, "").await;
        assert_eq!(first.items.len(), DEFAULT_MAILBOX_PAGE_SIZE, "{store}");
        assert!(first_len < 16 * 1024, "{store}: {first_len} bytes");
        let cursor = first.next_after.clone().expect("hay más páginas");
        assert_eq!(cursor, first.items[49].item_id, "{store}");
        for item in &first.items {
            assert_eq!(item.size_bytes, MIN_ENVELOPE_BYTES as u64, "{store}");
            assert!(item.expires_at_unix > item.created_at_unix, "{store}");
        }

        // Las páginas siguientes completan todos los sobres sin repetir ninguno.
        let (second, _) = list_page(&app, box_id, &format!("?after={cursor}")).await;
        assert_eq!(second.items.len(), 50, "{store}");
        let cursor = second.next_after.clone().expect("queda la última página");
        let (third, _) = list_page(&app, box_id, &format!("?after={cursor}")).await;
        assert_eq!(third.items.len(), 20, "{store}");
        assert_eq!(third.next_after, None, "{store}");

        let listed: Vec<String> = [&first, &second, &third]
            .iter()
            .flat_map(|page| page.items.iter().map(|item| item.item_id.clone()))
            .collect();
        assert_eq!(listed.len(), PAGINATED_ITEMS, "{store}");
        assert!(
            listed.windows(2).all(|pair| pair[0] < pair[1]),
            "{store}: orden por item_id"
        );
        assert_eq!(
            listed.into_iter().collect::<BTreeSet<_>>(),
            posted,
            "{store}"
        );

        // `limit` admite hasta 100 sobres; un valor mayor se reduce a 100 y 0 cuenta como 1.
        let (page, _) = list_page(&app, box_id, "?limit=7").await;
        assert_eq!(page.items.len(), 7, "{store}");
        let (page, _) = list_page(&app, box_id, "?limit=1000").await;
        assert_eq!(page.items.len(), MAX_MAILBOX_PAGE_SIZE, "{store}");
        let (page, _) = list_page(&app, box_id, "?limit=0").await;
        assert_eq!(page.items.len(), 1, "{store}");

        // El cursor sigue sirviendo aunque el sobre que nombra ya no exista.
        let (page, _) =
            list_page(&app, box_id, "?after=00000000-0000-0000-0000-000000000000").await;
        assert_eq!(page.items.len(), 50, "{store}");

        // Un cursor que no es un identificador se rechaza.
        let (status, _, body) = send(
            &app,
            request(
                "GET",
                &format!("/v1/mailbox/{box_id}/items?after=..%2Fx"),
                Body::empty(),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{store}");
        assert_eq!(error_code(&body), "invalid_cursor", "{store}");
    }
}

#[tokio::test]
async fn mailbox_item_is_downloaded_individually() {
    let (relays, _cleanup) = relays("single", MailboxLimits::default());
    let (owner_secret_b64, owner_hash_b64) = owner_secret();
    for (store, app) in relays {
        let box_id = "libro-navidad";
        register_mailbox(&app, box_id, Some(&owner_hash_b64)).await;
        register_mailbox(&app, "otro-libro", None).await;
        let first = envelope(MIN_ENVELOPE_BYTES + 300, 11);
        let second = envelope(MIN_ENVELOPE_BYTES + 900, 12);
        let first_id = post_item_ok(&app, box_id, first.clone()).await;
        let second_id = post_item_ok(&app, box_id, second.clone()).await;

        for (item_id, expected) in [(&first_id, &first), (&second_id, &second)] {
            let (status, headers, body) = send(
                &app,
                request(
                    "GET",
                    &format!("/v1/mailbox/{box_id}/items/{item_id}"),
                    Body::empty(),
                ),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{store}");
            assert_eq!(body.as_ref(), expected.as_slice(), "{store}");
            assert_eq!(
                headers.get("content-type").and_then(|v| v.to_str().ok()),
                Some("application/octet-stream"),
                "{store}"
            );
            assert_eq!(
                headers.get("cache-control").and_then(|v| v.to_str().ok()),
                Some("no-store"),
                "{store}"
            );
        }

        // Un sobre que no existe, o que está en otro buzón, no se encuentra.
        for uri in [
            format!("/v1/mailbox/{box_id}/items/{}", new_uuid_v7()),
            format!("/v1/mailbox/otro-libro/items/{first_id}"),
            format!("/v1/mailbox/buzon-que-no-existe/items/{first_id}"),
        ] {
            let (status, _, body) = send(&app, request("GET", &uri, Body::empty())).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{store}: {uri}");
            assert_eq!(error_code(&body), "mailbox_item_not_found", "{store}");
        }

        // Cuando el organizador confirma la recepción, el sobre deja de estar disponible.
        let item_uri = format!("/v1/mailbox/{box_id}/items/{first_id}");
        let (status, _, _) = send(
            &app,
            Request::builder()
                .method("DELETE")
                .uri(&item_uri)
                .header("x-delete-secret", &owner_secret_b64)
                .body(Body::empty())
                .expect("petición"),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{store}");
        let (status, _, _) = send(&app, request("GET", &item_uri, Body::empty())).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{store}");
        let (page, _) = list_page(&app, box_id, "").await;
        assert_eq!(
            page.items
                .iter()
                .map(|item| item.item_id.as_str())
                .collect::<Vec<_>>(),
            vec![second_id.as_str()],
            "{store}"
        );
    }
}

#[tokio::test]
async fn mailbox_rejects_items_beyond_per_box_cap() {
    assert_eq!(DEFAULT_MAILBOX_MAX_ITEMS, 200);
    assert_eq!(DEFAULT_MAILBOX_MAX_BYTES, 100 * 1024 * 1024);
    let (owner_secret_b64, owner_hash_b64) = owner_secret();

    // Tope de sobres.
    let (by_count, _cleanup) = relays(
        "cap-items",
        MailboxLimits {
            max_items: 3,
            max_bytes: DEFAULT_MAILBOX_MAX_BYTES,
        },
    );
    for (store, app) in by_count {
        let box_id = "libro-lleno";
        register_mailbox(&app, box_id, Some(&owner_hash_b64)).await;
        register_mailbox(&app, "libro-vacio", None).await;
        let mut ids = Vec::new();
        for n in 0..3 {
            ids.push(post_item_ok(&app, box_id, envelope(MIN_ENVELOPE_BYTES, n)).await);
        }
        let (status, body) = post_item(&app, box_id, envelope(MIN_ENVELOPE_BYTES, 9)).await;
        assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE, "{store}");
        assert_eq!(error_code(&body), "mailbox_full", "{store}");
        let (page, _) = list_page(&app, box_id, "").await;
        assert_eq!(page.items.len(), 3, "{store}");

        // El tope es de cada buzón: otro buzón sigue aceptando sobres.
        post_item_ok(&app, "libro-vacio", envelope(MIN_ENVELOPE_BYTES, 10)).await;

        // Cuando el organizador recoge un sobre, vuelve a haber sitio.
        let (status, _, _) = send(
            &app,
            Request::builder()
                .method("DELETE")
                .uri(format!("/v1/mailbox/{box_id}/items/{}", ids[0]))
                .header("x-delete-secret", &owner_secret_b64)
                .body(Body::empty())
                .expect("petición"),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{store}");
        post_item_ok(&app, box_id, envelope(MIN_ENVELOPE_BYTES, 11)).await;
    }

    // Tope de bytes: caben dos sobres y el tercero no.
    let (by_bytes, _cleanup) = relays(
        "cap-bytes",
        MailboxLimits {
            max_items: DEFAULT_MAILBOX_MAX_ITEMS,
            max_bytes: (2 * MIN_ENVELOPE_BYTES + 10) as u64,
        },
    );
    for (store, app) in by_bytes {
        let box_id = "libro-pesado";
        register_mailbox(&app, box_id, None).await;
        post_item_ok(&app, box_id, envelope(MIN_ENVELOPE_BYTES, 1)).await;
        post_item_ok(&app, box_id, envelope(MIN_ENVELOPE_BYTES, 2)).await;
        let (status, body) = post_item(&app, box_id, envelope(MIN_ENVELOPE_BYTES, 3)).await;
        assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE, "{store}");
        assert_eq!(error_code(&body), "mailbox_full", "{store}");
    }
}
