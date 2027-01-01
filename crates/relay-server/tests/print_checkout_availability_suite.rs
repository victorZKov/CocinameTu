//! Pedidos de imprenta (`POST /v1/print/checkout`) y descarga de sus PDF
//! (`GET /v1/print/files/{order_id}/{interior|cover}.pdf`).
//!
//! Los PDF de imprenta son lo único que el servidor guarda sin cifrar. Solo se aceptan cuando hay
//! una imprenta configurada, cada pedido cuenta en el límite de subidas y los PDF se descargan
//! como adjunto.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body, Bytes};
use axum::http::{HeaderMap, Request, StatusCode};
use axum::Router;
use recetario_domain::new_uuid_v7;
use recetario_relay_server::{
    build_relay_router, ApiErrorBody, FilesystemBlindStorage, HostedCheckoutPrintProvider,
    IpRateLimiter, PrintCheckoutRequest, PrintCheckoutResponse, PrintQuoteRequest,
    PrintQuoteResponse, RelayAppState,
};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

const GIB: u64 = 1024 * 1024 * 1024;

struct DiskRelay {
    app: Router,
    data_dir: PathBuf,
}

impl Drop for DiskRelay {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.data_dir);
    }
}

/// Relay completo sobre un almacén en disco temporal. Sin `configure`, no tiene imprenta configurada.
fn disk_relay(label: &str, configure: impl FnOnce(&mut RelayAppState)) -> DiskRelay {
    let data_dir = std::env::temp_dir().join(format!(
        "cocinametu_print_checkout_{label}_{}",
        new_uuid_v7()
    ));
    let storage = Arc::new(
        FilesystemBlindStorage::with_max_total_bytes(&data_dir, GIB)
            .expect("abrir almacén en disco"),
    );
    let mut state = RelayAppState::with_storage(storage);
    configure(&mut state);
    DiskRelay {
        app: build_relay_router(state),
        data_dir,
    }
}

fn with_hosted_checkout(state: &mut RelayAppState) {
    state.print_provider = Arc::new(
        HostedCheckoutPrintProvider::new(
            "https://print.example.test/checkout",
            "https://relay.example.test/",
        )
        .expect("proveedor de checkout alojado"),
    );
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, HeaderMap, Bytes) {
    let response = app.clone().oneshot(request).await.expect("respuesta HTTP");
    let status = response.status();
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("cuerpo de la respuesta");
    (status, headers, body)
}

fn json_post(uri: &str, payload: &impl serde::Serialize) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(payload).expect("json")))
        .expect("petición JSON")
}

fn put_pdf(uri: &str, pdf: &[u8]) -> Request<Body> {
    Request::builder()
        .method("PUT")
        .uri(uri)
        .header("content-type", "application/pdf")
        .header("content-length", pdf.len())
        .body(Body::from(pdf.to_vec()))
        .expect("petición PUT")
}

fn get(uri: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(uri)
        .body(Body::empty())
        .expect("petición GET")
}

fn error_code(body: &Bytes) -> String {
    serde_json::from_slice::<ApiErrorBody>(body)
        .expect("cuerpo de error JSON")
        .error
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn pdf(marker: &str) -> Vec<u8> {
    format!("%PDF-1.7\n{marker}\n").into_bytes()
}

fn quote_request() -> PrintQuoteRequest {
    PrintQuoteRequest {
        page_count: 120,
        trim_size: "170x240mm".to_string(),
        binding_type: "hardcover".to_string(),
        paper_ppi: 400,
        copies: 1,
        country_code: "ES".to_string(),
        postal_code: "28001".to_string(),
    }
}

fn checkout_request(interior: &[u8], cover: &[u8]) -> PrintCheckoutRequest {
    PrintCheckoutRequest {
        quote_id: "quote-1".to_string(),
        page_count: 120,
        trim_size: "170x240mm".to_string(),
        binding_type: "hardcover".to_string(),
        copies: 1,
        country_code: "ES".to_string(),
        postal_code: "28001".to_string(),
        interior_pdf_sha256: sha256_hex(interior),
        cover_pdf_sha256: sha256_hex(cover),
    }
}

fn print_order_count(data_dir: &Path) -> i64 {
    rusqlite::Connection::open(data_dir.join("index.sqlite"))
        .expect("abrir index.sqlite")
        .query_row("SELECT COUNT(*) FROM print_orders", [], |row| row.get(0))
        .expect("contar pedidos")
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
}

#[tokio::test]
async fn checkout_without_configured_provider_is_rejected_and_registers_no_order() {
    let relay = disk_relay("no-provider", |_| {});
    let interior = pdf("interior");
    let cover = pdf("cover");

    // El presupuesto sigue disponible: lo calcula el estimador local.
    let (status, _, body) = send(&relay.app, json_post("/v1/print/quote", &quote_request())).await;
    assert_eq!(status, StatusCode::OK);
    let quote: PrintQuoteResponse = serde_json::from_slice(&body).expect("presupuesto");
    assert_eq!(quote.provider_name, "local_pod_estimator");

    // El pedido se rechaza y la respuesta no lleva ninguna URL de pago.
    let (status, _, body) = send(
        &relay.app,
        json_post("/v1/print/checkout", &checkout_request(&interior, &cover)),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(error_code(&body), "print_checkout_unavailable");
    let text = String::from_utf8_lossy(&body);
    assert!(!text.contains("checkout_url"), "{text}");
    assert!(!text.contains("order_id"), "{text}");

    // No queda ningún pedido registrado ni carpeta de PDF.
    assert_eq!(print_order_count(&relay.data_dir), 0);
    let stored_orders = fs::read_dir(relay.data_dir.join("print"))
        .map(|entries| entries.count())
        .unwrap_or(0);
    assert_eq!(stored_orders, 0);

    // Sin pedido, ninguna subida de PDF se acepta, tampoco con un identificador bien formado.
    for order_id in ["0123456789abcdef0123456789abcdef", &new_uuid_v7()] {
        let (status, _, body) = send(
            &relay.app,
            put_pdf(
                &format!("/v1/print/files/{order_id}/interior.pdf"),
                &interior,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(error_code(&body), "print_order_not_found");
    }
    assert_eq!(print_order_count(&relay.data_dir), 0);
}

#[tokio::test]
async fn print_file_download_is_served_as_attachment() {
    let relay = disk_relay("attachment", with_hosted_checkout);
    let interior = pdf("interior");
    let cover = pdf("cover");

    let (status, _, body) = send(
        &relay.app,
        json_post("/v1/print/checkout", &checkout_request(&interior, &cover)),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let checkout: PrintCheckoutResponse = serde_json::from_slice(&body).expect("pedido");

    for (file_name, bytes) in [("interior.pdf", &interior), ("cover.pdf", &cover)] {
        let uri = format!("/v1/print/files/{}/{file_name}", checkout.order_id);
        let (status, _, body) = send(&relay.app, put_pdf(&uri, bytes)).await;
        assert_eq!(
            status,
            StatusCode::CREATED,
            "{}",
            String::from_utf8_lossy(&body)
        );

        let (status, headers, body) = send(&relay.app, get(&uri)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body.as_ref(), bytes.as_slice());
        assert_eq!(header(&headers, "content-type"), "application/pdf");
        assert_eq!(
            header(&headers, "content-disposition"),
            format!("attachment; filename=\"{file_name}\"")
        );
        assert_eq!(header(&headers, "x-content-type-options"), "nosniff");
        assert_eq!(header(&headers, "cache-control"), "private, no-store");
    }
}

#[tokio::test]
async fn print_checkout_counts_against_upload_rate_limit() {
    let relay = disk_relay("rate-limit", |state| {
        with_hosted_checkout(state);
        state.upload_rate_limiter = Arc::new(IpRateLimiter::new(2, Duration::from_secs(60)));
    });
    let interior = pdf("interior");
    let cover = pdf("cover");
    let checkout = checkout_request(&interior, &cover);

    for _ in 0..2 {
        let (status, _, _) = send(&relay.app, json_post("/v1/print/checkout", &checkout)).await;
        assert_eq!(status, StatusCode::CREATED);
    }
    assert_eq!(print_order_count(&relay.data_dir), 2);

    // El tercer pedido desde la misma dirección supera el límite y no se registra.
    let (status, _, body) = send(&relay.app, json_post("/v1/print/checkout", &checkout)).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(error_code(&body), "upload_rate_limit_exceeded");
    assert_eq!(print_order_count(&relay.data_dir), 2);

    // El presupuesto no crea nada en el servidor: no cuenta en el límite de subidas.
    let (status, _, _) = send(&relay.app, json_post("/v1/print/quote", &quote_request())).await;
    assert_eq!(status, StatusCode::OK);
}
