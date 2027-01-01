//! Límites de tasa por dirección IP: de dónde sale la dirección del cliente.
//!
//! Sin proxy de confianza (`trusted_proxy_hops == 0`) vale la dirección del socket y la cabecera
//! `X-Forwarded-For` se ignora. Con `n` proxies de confianza vale el n-ésimo valor de la cabecera
//! contando desde la derecha. En ningún caso un valor que escribe el cliente le da una clave nueva.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use axum::Router;
use recetario_relay_server::{build_relay_router, IpRateLimiter, RelayAppState};
use tower::ServiceExt;

fn relay(general_per_minute: u32, uploads_per_minute: u32, trusted_proxy_hops: usize) -> Router {
    let mut state = RelayAppState::new_in_memory();
    state.rate_limiter = Arc::new(IpRateLimiter::new(
        general_per_minute,
        Duration::from_secs(60),
    ));
    state.upload_rate_limiter = Arc::new(IpRateLimiter::new(
        uploads_per_minute,
        Duration::from_secs(60),
    ));
    state.trusted_proxy_hops = trusted_proxy_hops;
    build_relay_router(state)
}

fn healthz(forwarded_for: Option<&str>, peer: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method("GET").uri("/healthz");
    if let Some(value) = forwarded_for {
        builder = builder.header("x-forwarded-for", value);
    }
    let mut request = builder.body(Body::empty()).expect("petición");
    if let Some(peer) = peer {
        let addr: SocketAddr = peer.parse().expect("dirección del socket");
        request.extensions_mut().insert(ConnectInfo(addr));
    }
    request
}

async fn status_of(app: &Router, request: Request<Body>) -> StatusCode {
    app.clone()
        .oneshot(request)
        .await
        .expect("respuesta")
        .status()
}

#[tokio::test]
async fn without_trusted_proxy_a_forged_forwarded_for_does_not_avoid_the_limit() {
    let app = relay(3, 100, 0);
    let peer = Some("198.51.100.7:40000");

    // Cada petición declara una dirección distinta en la cabecera; todas llegan del mismo socket.
    for forged in ["203.0.113.1", "203.0.113.2", "203.0.113.3"] {
        assert_eq!(
            status_of(&app, healthz(Some(forged), peer)).await,
            StatusCode::OK
        );
    }
    assert_eq!(
        status_of(&app, healthz(Some("203.0.113.4"), peer)).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        status_of(&app, healthz(None, peer)).await,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn without_trusted_proxy_each_socket_address_has_its_own_limit() {
    let app = relay(1, 100, 0);

    assert_eq!(
        status_of(&app, healthz(None, Some("198.51.100.7:40000"))).await,
        StatusCode::OK
    );
    // Mismo cliente desde otro puerto: misma dirección IP, mismo límite.
    assert_eq!(
        status_of(&app, healthz(None, Some("198.51.100.7:40001"))).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        status_of(&app, healthz(None, Some("198.51.100.8:40000"))).await,
        StatusCode::OK
    );
    // Una dirección IPv4 que llega por un socket IPv6 de doble pila es la misma dirección.
    assert_eq!(
        status_of(&app, healthz(None, Some("[::ffff:198.51.100.8]:40000"))).await,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn with_one_trusted_proxy_the_last_forwarded_value_is_the_client() {
    let app = relay(2, 100, 1);
    let proxy = Some("10.0.0.2:51000");

    // El proxy añade al final la dirección real; lo que hay a su izquierda lo escribió el cliente.
    assert_eq!(
        status_of(&app, healthz(Some("203.0.113.1, 198.51.100.20"), proxy)).await,
        StatusCode::OK
    );
    assert_eq!(
        status_of(&app, healthz(Some("203.0.113.2, 198.51.100.20"), proxy)).await,
        StatusCode::OK
    );
    assert_eq!(
        status_of(
            &app,
            healthz(Some("203.0.113.3, 203.0.113.4, 198.51.100.20"), proxy)
        )
        .await,
        StatusCode::TOO_MANY_REQUESTS
    );

    // Otro cliente detrás del mismo proxy conserva su propio límite.
    assert_eq!(
        status_of(&app, healthz(Some("198.51.100.21"), proxy)).await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn with_two_trusted_proxies_the_second_value_from_the_right_is_the_client() {
    let app = relay(1, 100, 2);
    let inner_proxy = Some("10.0.0.2:51000");

    assert_eq!(
        status_of(
            &app,
            healthz(Some("203.0.113.1, 198.51.100.20, 10.0.0.9"), inner_proxy)
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(
        status_of(
            &app,
            healthz(Some("203.0.113.2, 198.51.100.20, 10.0.0.9"), inner_proxy)
        )
        .await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        status_of(&app, healthz(Some("198.51.100.21, 10.0.0.9"), inner_proxy)).await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn an_unusable_forwarded_for_falls_back_to_the_socket_address() {
    let app = relay(2, 100, 1);
    let proxy = Some("10.0.0.2:51000");

    // Sin cabecera, con un valor que no es una IP y con la cabecera vacía: las tres peticiones
    // cuentan para la dirección del socket.
    assert_eq!(status_of(&app, healthz(None, proxy)).await, StatusCode::OK);
    assert_eq!(
        status_of(&app, healthz(Some("desconocido"), proxy)).await,
        StatusCode::OK
    );
    assert_eq!(
        status_of(&app, healthz(Some(""), proxy)).await,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn the_upload_limit_uses_the_same_client_address() {
    let app = relay(100, 2, 0);
    let upload = |forged: &'static str| {
        let mut request = Request::builder()
            .method("POST")
            .uri("/v1/share")
            .header("x-forwarded-for", forged)
            .body(Body::from(vec![0_u8; 8]))
            .expect("petición");
        let addr: SocketAddr = "198.51.100.7:40000".parse().expect("dirección del socket");
        request.extensions_mut().insert(ConnectInfo(addr));
        request
    };

    // Las dos primeras pasan el límite de subidas y fallan después por el tamaño del blob.
    assert_eq!(
        status_of(&app, upload("203.0.113.1")).await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        status_of(&app, upload("203.0.113.2")).await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        status_of(&app, upload("203.0.113.3")).await,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn a_live_server_identifies_the_client_by_its_socket_address() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let app = relay(2, 100, 0);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("puerto libre");
    let addr = listener.local_addr().expect("dirección local");
    let server = tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });

    let mut statuses = Vec::new();
    for forged in ["203.0.113.1", "203.0.113.2", "203.0.113.3"] {
        let mut stream = tokio::net::TcpStream::connect(addr)
            .await
            .expect("conexión");
        let request = format!(
            "GET /healthz HTTP/1.1\r\nHost: {addr}\r\nX-Forwarded-For: {forged}\r\nConnection: close\r\n\r\n"
        );
        stream
            .write_all(request.as_bytes())
            .await
            .expect("envío de la petición");
        let mut response = String::new();
        stream
            .read_to_string(&mut response)
            .await
            .expect("lectura de la respuesta");
        statuses.push(
            response
                .split_whitespace()
                .nth(1)
                .unwrap_or_default()
                .to_string(),
        );
    }
    server.abort();

    assert_eq!(statuses, ["200", "200", "429"]);
}
