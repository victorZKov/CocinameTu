//! Plazos y tope de conexiones del servidor HTTP (`serve_relay`): una conexión que no termina de
//! enviar las cabeceras, o un cuerpo que deja de llegar, no se quedan abiertos sin límite.
//!
//! Las pruebas usan un servidor real en un puerto libre y conexiones TCP en crudo, porque lo que
//! se comprueba ocurre antes de que la petición llegue al router.

use std::net::SocketAddr;
use std::time::Duration;

use recetario_crypto::{encode_base64url, XWING_PUBLIC_KEY_BYTES};
use recetario_relay_server::{build_relay_router, serve_relay, RelayAppState, ServerLimits};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Margen para que el servidor actúe después de vencer un plazo.
const GRACE: Duration = Duration::from_secs(3);

struct TestServer {
    addr: SocketAddr,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

async fn start(limits: ServerLimits, configure: impl FnOnce(&mut RelayAppState)) -> TestServer {
    let mut state = RelayAppState::new_in_memory();
    configure(&mut state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("puerto libre");
    let addr = listener.local_addr().expect("dirección local");
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = serve_relay(listener, build_relay_router(state), limits, async move {
            let _ = stopped.await;
        })
        .await;
    });
    TestServer {
        addr,
        stop: Some(stop),
    }
}

async fn connect(addr: SocketAddr, bytes: &[u8]) -> TcpStream {
    let mut stream = TcpStream::connect(addr).await.expect("conexión");
    stream.write_all(bytes).await.expect("envío");
    stream.flush().await.expect("envío");
    stream
}

/// Lee hasta que el servidor cierra la conexión. `None` si sigue abierta al vencer `within`.
async fn read_until_closed(stream: &mut TcpStream, within: Duration) -> Option<String> {
    let mut raw = Vec::new();
    match tokio::time::timeout(within, stream.read_to_end(&mut raw)).await {
        Ok(_) => Some(String::from_utf8_lossy(&raw).to_string()),
        Err(_) => None,
    }
}

/// Lee lo que llegue durante `window` sin esperar al cierre.
async fn read_for(stream: &mut TcpStream, window: Duration) -> String {
    let mut raw = Vec::new();
    let mut chunk = [0_u8; 4096];
    let deadline = tokio::time::Instant::now() + window;
    while let Ok(Ok(read)) = tokio::time::timeout_at(deadline, stream.read(&mut chunk)).await {
        if read == 0 {
            break;
        }
        raw.extend_from_slice(&chunk[..read]);
    }
    String::from_utf8_lossy(&raw).to_string()
}

fn status_of(response: &str) -> u16 {
    response
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or_default()
}

#[tokio::test]
async fn slow_header_connection_is_closed_after_header_timeout() {
    let limits = ServerLimits {
        header_read_timeout: Duration::from_secs(1),
        ..ServerLimits::default()
    };
    let server = start(limits, |_| {}).await;

    // Cabeceras a medias y conexión que no envía nada: las dos se cierran al vencer el plazo.
    let mut half_headers = connect(server.addr, b"GET /healthz HTTP/1.1\r\nHost: x\r\n").await;
    let mut silent = connect(server.addr, b"").await;
    let started = tokio::time::Instant::now();
    let half = read_until_closed(&mut half_headers, GRACE).await;
    let nothing = read_until_closed(&mut silent, GRACE).await;
    assert!(half.is_some(), "las cabeceras a medias siguen abiertas");
    assert!(nothing.is_some(), "la conexión sin datos sigue abierta");
    assert!(started.elapsed() >= Duration::from_millis(900));
    assert!(!half.unwrap_or_default().contains("200 OK"));

    // Una petición completa se atiende con normalidad.
    let mut complete = connect(
        server.addr,
        b"GET /healthz HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    )
    .await;
    let response = read_until_closed(&mut complete, GRACE)
        .await
        .expect("respuesta");
    assert_eq!(status_of(&response), 200);
}

#[tokio::test]
async fn stalled_body_upload_is_aborted() {
    let server = start(ServerLimits::default(), |state| {
        state.body_idle_timeout = Duration::from_millis(500);
    })
    .await;

    let mut upload = connect(
        server.addr,
        b"POST /v1/share HTTP/1.1\r\nHost: x\r\nContent-Length: 5000\r\n\r\n0123456789",
    )
    .await;
    let response = read_until_closed(&mut upload, GRACE)
        .await
        .expect("el servidor no cortó una subida que dejó de enviar datos");
    assert_eq!(status_of(&response), 408, "{response}");
    assert!(response.contains("request_body_timeout"), "{response}");
    assert!(
        response.to_ascii_lowercase().contains("connection: close"),
        "{response}"
    );
    // La respuesta de error lleva las cabeceras de seguridad y no se guarda en caché.
    assert!(response
        .to_ascii_lowercase()
        .contains("x-content-type-options: nosniff"));
    assert!(response
        .to_ascii_lowercase()
        .contains("cache-control: no-store"));
}

#[tokio::test]
async fn request_that_never_completes_gets_408_after_request_timeout() {
    // Con un plazo de cuerpo largo, lo que corta la petición es el plazo general.
    let server = start(ServerLimits::default(), |state| {
        state.body_idle_timeout = Duration::from_secs(60);
        state.request_timeout = Duration::from_millis(500);
    })
    .await;

    let mut upload = connect(
        server.addr,
        b"POST /v1/share HTTP/1.1\r\nHost: x\r\nContent-Length: 5000\r\n\r\n0123456789",
    )
    .await;
    let response = read_until_closed(&mut upload, GRACE)
        .await
        .expect("el servidor no cortó la petición");
    assert_eq!(status_of(&response), 408, "{response}");
    assert!(response.contains("request_timeout"), "{response}");
}

#[tokio::test]
async fn connections_beyond_limit_wait_instead_of_being_served() {
    let limits = ServerLimits {
        header_read_timeout: Duration::from_secs(30),
        max_connections: 2,
    };
    let server = start(limits, |_| {}).await;

    // Dos conexiones ocupan los dos huecos sin completar su petición.
    let first = connect(server.addr, b"GET /healthz HTTP/1.1\r\n").await;
    let _second = connect(server.addr, b"GET /healthz HTTP/1.1\r\n").await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    // La tercera envía una petición completa, pero no se atiende mientras no haya hueco.
    let mut third = connect(
        server.addr,
        b"GET /healthz HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    )
    .await;
    let early = read_for(&mut third, Duration::from_millis(700)).await;
    assert_eq!(early, "", "la tercera conexión se atendió sin hueco libre");

    // Al cerrarse una de las dos primeras, la tercera recibe su respuesta.
    drop(first);
    let response = read_until_closed(&mut third, GRACE)
        .await
        .expect("la tercera conexión no se atendió al liberarse un hueco");
    assert_eq!(status_of(&response), 200, "{response}");
}

#[tokio::test]
async fn qr_stream_is_not_cut_by_request_timeout() {
    let server = start(ServerLimits::default(), |state| {
        state.request_timeout = Duration::from_millis(300);
        state.body_idle_timeout = Duration::from_millis(300);
    })
    .await;

    // Sesión QR a la que suscribirse.
    let session_id = "sesion-flujo-0001";
    let body = format!(
        r#"{{"session_id":"{session_id}","xwing_pubkey_b64":"{}"}}"#,
        encode_base64url(&vec![7_u8; XWING_PUBLIC_KEY_BYTES])
    );
    let create = format!(
        "POST /v1/qr/session HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut created = connect(server.addr, create.as_bytes()).await;
    let response = read_until_closed(&mut created, GRACE)
        .await
        .expect("respuesta de creación");
    assert_eq!(status_of(&response), 201, "{response}");

    // El flujo de eventos empieza a responder enseguida y sigue abierto mucho después de que
    // hayan vencido los dos plazos.
    let stream_request =
        format!("GET /v1/qr/session/{session_id}/stream HTTP/1.1\r\nHost: x\r\n\r\n");
    let mut stream = connect(server.addr, stream_request.as_bytes()).await;
    let head = read_for(&mut stream, Duration::from_millis(1500)).await;
    assert_eq!(status_of(&head), 200, "{head}");
    assert!(
        head.to_ascii_lowercase().contains("text/event-stream"),
        "{head}"
    );
    assert!(
        read_until_closed(&mut stream, Duration::from_millis(500))
            .await
            .is_none(),
        "el flujo de eventos se cerró al vencer el plazo de petición"
    );
}

#[tokio::test]
async fn idle_keep_alive_connection_is_closed_after_header_timeout() {
    let limits = ServerLimits {
        header_read_timeout: Duration::from_secs(1),
        ..ServerLimits::default()
    };
    let server = start(limits, |_| {}).await;

    // Tras una petición completa, la conexión se puede reutilizar...
    let mut stream = connect(server.addr, b"GET /healthz HTTP/1.1\r\nHost: x\r\n\r\n").await;
    let first = read_for(&mut stream, Duration::from_millis(300)).await;
    assert_eq!(status_of(&first), 200, "{first}");
    stream
        .write_all(b"GET /healthz HTTP/1.1\r\nHost: x\r\n\r\n")
        .await
        .expect("segunda petición");
    let second = read_for(&mut stream, Duration::from_millis(300)).await;
    assert_eq!(status_of(&second), 200, "{second}");

    // ...pero si queda sin uso, se cierra al vencer el plazo de cabeceras.
    assert!(
        read_until_closed(&mut stream, GRACE).await.is_some(),
        "una conexión sin uso siguió abierta"
    );
}
