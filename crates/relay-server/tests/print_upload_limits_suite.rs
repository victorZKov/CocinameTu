//! Subida de PDF de imprenta (`PUT /v1/print/files/{order_id}/{interior|cover}.pdf`): el servidor
//! comprueba el límite de subidas, el tamaño declarado y el pedido antes de leer el cuerpo, y
//! limita las subidas simultáneas y su duración.
//!
//! Las pruebas con servidor real envían solo las cabeceras (con un `Content-Length` grande) y
//! esperan la respuesta: si el servidor necesitara el cuerpo para responder, no llegaría.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::Router;
use recetario_relay_server::{
    build_relay_router, ApiErrorBody, HostedCheckoutPrintProvider, IpRateLimiter,
    PrintCheckoutRequest, PrintCheckoutResponse, PrintQuoteRequest, PrintQuoteResponse,
    RelayAppState,
};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tower::ServiceExt;

const RESPONSE_DEADLINE: Duration = Duration::from_secs(5);
const BIG_DECLARED_LENGTH: usize = 50 * 1024 * 1024;

fn relay(configure: impl FnOnce(&mut RelayAppState)) -> Router {
    let mut state = RelayAppState::new_in_memory();
    // Sin imprenta configurada el relay no crea pedidos y no habría a qué subir los PDF.
    state.print_provider = Arc::new(
        HostedCheckoutPrintProvider::new(
            "https://print.example.test/checkout",
            "https://relay.example.test/",
        )
        .expect("proveedor de checkout alojado"),
    );
    state.rate_limiter = Arc::new(IpRateLimiter::new(10_000, Duration::from_secs(60)));
    state.upload_rate_limiter = Arc::new(IpRateLimiter::new(10_000, Duration::from_secs(60)));
    configure(&mut state);
    build_relay_router(state)
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn pdf(len: usize, fill: u8) -> Vec<u8> {
    let mut bytes = b"%PDF-1.7\n".to_vec();
    bytes.resize(len, fill);
    bytes
}

async fn oneshot_json<T: serde::de::DeserializeOwned>(
    app: &Router,
    uri: &str,
    body: &impl serde::Serialize,
) -> T {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(body).expect("json")))
                .expect("petición"),
        )
        .await
        .expect("respuesta");
    assert!(
        response.status().is_success(),
        "{uri} -> {}",
        response.status()
    );
    let bytes = to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("cuerpo");
    serde_json::from_slice(&bytes).expect("json de respuesta")
}

/// Crea un pedido de imprenta que espera los dos PDF indicados. Devuelve su `order_id`.
async fn create_order(app: &Router, interior: &[u8], cover: &[u8]) -> String {
    let quote: PrintQuoteResponse = oneshot_json(
        app,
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
    )
    .await;
    let checkout: PrintCheckoutResponse = oneshot_json(
        app,
        "/v1/print/checkout",
        &PrintCheckoutRequest {
            quote_id: quote.quote_id,
            page_count: 120,
            trim_size: "170x240mm".to_string(),
            binding_type: "hardcover".to_string(),
            copies: 2,
            country_code: "ES".to_string(),
            postal_code: "28001".to_string(),
            interior_pdf_sha256: sha256_hex(interior),
            cover_pdf_sha256: sha256_hex(cover),
        },
    )
    .await;
    checkout.order_id
}

async fn serve(app: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("puerto libre");
    let addr = listener.local_addr().expect("dirección local");
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });
    addr
}

/// Abre una conexión y envía las cabeceras de un `PUT` y la parte del cuerpo indicada.
async fn start_put(
    addr: SocketAddr,
    path: &str,
    length_header: &str,
    body_part: &[u8],
) -> TcpStream {
    let mut stream = TcpStream::connect(addr).await.expect("conexión");
    let head = format!(
        "PUT {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/pdf\r\n{length_header}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(head.as_bytes()).await.expect("cabeceras");
    stream.write_all(body_part).await.expect("cuerpo parcial");
    stream.flush().await.expect("envío");
    stream
}

/// Lee la respuesta completa. Devuelve el código de estado y el texto recibido.
async fn read_response(stream: &mut TcpStream) -> (u16, String) {
    let mut raw = Vec::new();
    tokio::time::timeout(RESPONSE_DEADLINE, stream.read_to_end(&mut raw))
        .await
        .expect("el servidor no respondió sin el cuerpo completo")
        .expect("lectura de la respuesta");
    let text = String::from_utf8_lossy(&raw).to_string();
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or_default();
    (status, text)
}

#[tokio::test]
async fn print_upload_to_unknown_order_is_rejected_without_reading_body() {
    let addr = serve(relay(|_| {})).await;

    // Solo llegan las cabeceras: los 50 MiB declarados no se envían nunca.
    let mut stream = start_put(
        addr,
        "/v1/print/files/pedido-que-no-existe/interior.pdf",
        &format!("Content-Length: {BIG_DECLARED_LENGTH}"),
        b"",
    )
    .await;
    let (status, text) = read_response(&mut stream).await;
    assert_eq!(status, 404, "{text}");
    assert!(text.contains("print_order_not_found"), "{text}");
}

#[tokio::test]
async fn print_upload_over_rate_limit_is_rejected_without_reading_body() {
    let addr = serve(relay(|state| {
        state.upload_rate_limiter = Arc::new(IpRateLimiter::new(1, Duration::from_secs(60)));
    }))
    .await;
    let path = "/v1/print/files/pedido-x/interior.pdf";
    let length = format!("Content-Length: {BIG_DECLARED_LENGTH}");

    let mut first = start_put(addr, path, &length, b"").await;
    assert_eq!(read_response(&mut first).await.0, 404);

    let mut second = start_put(addr, path, &length, b"").await;
    let (status, text) = read_response(&mut second).await;
    assert_eq!(status, 429, "{text}");
    assert!(text.contains("upload_rate_limit_exceeded"), "{text}");
}

#[tokio::test]
async fn print_upload_without_content_length_or_over_limit_is_rejected() {
    let interior = pdf(4096, 1);
    let cover = pdf(4096, 2);
    let app = relay(|state| state.print_file_max_bytes = 64 * 1024);
    let order_id = create_order(&app, &interior, &cover).await;
    let path = format!("/v1/print/files/{order_id}/interior.pdf");
    let addr = serve(app).await;

    // Cuerpo sin longitud declarada.
    let mut chunked = start_put(addr, &path, "Transfer-Encoding: chunked", b"").await;
    let (status, text) = read_response(&mut chunked).await;
    assert_eq!(status, 411, "{text}");
    assert!(text.contains("content_length_required"), "{text}");

    // Longitud declarada por encima del máximo: se rechaza sin esperar el cuerpo.
    let mut oversized = start_put(addr, &path, "Content-Length: 65537", b"").await;
    let (status, text) = read_response(&mut oversized).await;
    assert_eq!(status, 413, "{text}");
    assert!(text.contains("pdf_too_large"), "{text}");

    // Un cuerpo que no es un PDF se rechaza al recibir sus primeros bytes, sin esperar el resto.
    let mut not_pdf = start_put(addr, &path, "Content-Length: 4096", b"GIF89a-no-es-pdf").await;
    let (status, text) = read_response(&mut not_pdf).await;
    assert_eq!(status, 400, "{text}");
    assert!(text.contains("invalid_pdf"), "{text}");

    // La subida correcta sigue funcionando.
    let mut valid = start_put(addr, &path, "Content-Length: 4096", &interior).await;
    let (status, text) = read_response(&mut valid).await;
    assert_eq!(status, 201, "{text}");
}

#[tokio::test]
async fn concurrent_print_uploads_beyond_limit_get_503() {
    let interior = pdf(8192, 1);
    let cover = pdf(8192, 2);
    let app = relay(|state| {
        state.print_upload_slots = Arc::new(tokio::sync::Semaphore::new(1));
    });
    let order_id = create_order(&app, &interior, &cover).await;
    let interior_path = format!("/v1/print/files/{order_id}/interior.pdf");
    let cover_path = format!("/v1/print/files/{order_id}/cover.pdf");
    let addr = serve(app).await;

    // La primera subida envía la mitad del PDF y se queda abierta: ocupa el único hueco.
    let mut slow = start_put(
        addr,
        &interior_path,
        "Content-Length: 8192",
        &interior[..4096],
    )
    .await;
    tokio::time::sleep(Duration::from_millis(150)).await;

    let mut busy = start_put(addr, &cover_path, "Content-Length: 8192", b"").await;
    let (status, text) = read_response(&mut busy).await;
    assert_eq!(status, 503, "{text}");
    assert!(text.contains("print_upload_busy"), "{text}");
    assert!(
        text.to_ascii_lowercase().contains("retry-after: 30"),
        "{text}"
    );

    // Al terminar la primera, se guarda y el hueco queda libre para la segunda.
    slow.write_all(&interior[4096..]).await.expect("resto");
    assert_eq!(read_response(&mut slow).await.0, 201);

    let mut retry = start_put(addr, &cover_path, "Content-Length: 8192", &cover).await;
    assert_eq!(read_response(&mut retry).await.0, 201);
}

#[tokio::test]
async fn a_stalled_print_upload_times_out_and_frees_its_slot() {
    let interior = pdf(8192, 1);
    let cover = pdf(8192, 2);
    let app = relay(|state| {
        state.print_upload_slots = Arc::new(tokio::sync::Semaphore::new(1));
        state.print_upload_timeout = Duration::from_millis(300);
    });
    let order_id = create_order(&app, &interior, &cover).await;
    let interior_path = format!("/v1/print/files/{order_id}/interior.pdf");
    let addr = serve(app).await;

    let mut stalled = start_put(
        addr,
        &interior_path,
        "Content-Length: 8192",
        &interior[..100],
    )
    .await;
    let (status, text) = read_response(&mut stalled).await;
    assert_eq!(status, 408, "{text}");
    assert!(text.contains("upload_timeout"), "{text}");

    let mut retry = start_put(addr, &interior_path, "Content-Length: 8192", &interior).await;
    assert_eq!(read_response(&mut retry).await.0, 201);
}

#[tokio::test]
async fn share_upload_over_rate_limit_is_rejected_without_reading_body() {
    let addr = serve(relay(|state| {
        state.upload_rate_limiter = Arc::new(IpRateLimiter::new(1, Duration::from_secs(60)));
    }))
    .await;

    let mut stream = TcpStream::connect(addr).await.expect("conexión");
    let first = format!(
        "POST /v1/share HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 8\r\nConnection: close\r\n\r\n12345678"
    );
    stream.write_all(first.as_bytes()).await.expect("envío");
    assert_eq!(read_response(&mut stream).await.0, 400);

    // Segunda subida: cabeceras con 4 MiB declarados y ningún byte de cuerpo.
    let mut stream = TcpStream::connect(addr).await.expect("conexión");
    let second = format!(
        "POST /v1/share HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 4194304\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(second.as_bytes()).await.expect("envío");
    let (status, text) = read_response(&mut stream).await;
    assert_eq!(status, 429, "{text}");
}

#[tokio::test]
async fn error_bodies_keep_their_json_shape() {
    let app = relay(|_| {});
    let response = app
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/v1/print/files/pedido-que-no-existe/interior.pdf")
                .body(Body::from(pdf(64, 1)))
                .expect("petición"),
        )
        .await
        .expect("respuesta");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let bytes = to_bytes(response.into_body(), 4096).await.expect("cuerpo");
    let error: ApiErrorBody = serde_json::from_slice(&bytes).expect("json de error");
    assert_eq!(error.error, "print_order_not_found");
}
