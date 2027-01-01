#![cfg(unix)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use recetario_crypto::{encode_base64url, XWING_PUBLIC_KEY_BYTES};

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self(Some(child))
    }

    fn pid(&self) -> u32 {
        self.0.as_ref().expect("proceso hijo activo").id()
    }

    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.0.as_mut().expect("proceso hijo activo").try_wait()
    }

    fn wait_with_output(mut self) -> std::io::Result<std::process::Output> {
        self.0
            .take()
            .expect("proceso hijo activo")
            .wait_with_output()
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn free_loopback_addr() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").expect("reservar puerto libre");
    listener.local_addr().expect("leer dirección local")
}

fn wait_until_listening(addr: SocketAddr, child: &mut ChildGuard) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Ok(Some(status)) = child.try_wait() {
            panic!("el servidor salió prematuramente con estado {status}");
        }
        if TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("el servidor no empezó a escuchar en {addr} antes del límite");
}

fn send_sigterm(pid: u32) {
    let status = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .expect("ejecutar kill -TERM");
    assert!(status.success(), "kill -TERM falló: {status}");
}

fn wait_for_exit(mut child: ChildGuard, timeout: Duration) -> (std::process::Output, Duration) {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if child
            .try_wait()
            .expect("comprobar estado del hijo")
            .is_some()
        {
            let elapsed = start.elapsed();
            let output = child.wait_with_output().expect("recoger salida del hijo");
            return (output, elapsed);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("el proceso no terminó en {timeout:?}");
}

#[test]
fn relay_exits_cleanly_on_sigterm() {
    let addr = free_loopback_addr();
    let child = Command::new(env!("CARGO_BIN_EXE_recetario-relay-server"))
        .env("RELAY_BIND_ADDR", addr.to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("arrancar recetario-relay-server");
    let mut child = ChildGuard::new(child);
    wait_until_listening(addr, &mut child);

    // Petición en curso: enviamos cabeceras + primera mitad del cuerpo antes de SIGTERM.
    let body = [0xAB_u8; 64];
    let mut stream = TcpStream::connect(addr).expect("conectar al relay");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("configurar timeout de lectura");
    let headers = format!(
        "POST /v1/share HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream
        .write_all(headers.as_bytes())
        .expect("escribir cabeceras HTTP");
    stream
        .write_all(&body[..24])
        .expect("escribir primera parte del cuerpo");
    stream.flush().expect("vaciar buffer inicial");

    std::thread::sleep(Duration::from_millis(50));
    send_sigterm(child.pid());

    // Mientras la petición sigue abierta, el servidor drena sin cortar ni salir todavía.
    std::thread::sleep(Duration::from_millis(150));
    assert!(
        child
            .try_wait()
            .expect("comprobar estado durante drenaje")
            .is_none(),
        "el servidor no debería salir mientras la petición en curso sigue abierta"
    );

    // Completamos el cuerpo y verificamos la respuesta HTTP completa.
    stream
        .write_all(&body[24..])
        .expect("escribir resto del cuerpo");
    stream.flush().expect("vaciar resto del cuerpo");

    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .expect("leer respuesta HTTP completa");
    drop(stream);

    assert!(
        response.starts_with("HTTP/1.1 201 Created"),
        "se esperaba 201 Created, recibido:\n{response}"
    );
    assert!(
        response.contains("\"size_bytes\":64"),
        "faltan los metadatos completos en la respuesta:\n{response}"
    );

    let (output, elapsed) = wait_for_exit(child, Duration::from_secs(5));
    assert_eq!(
        output.status.code(),
        Some(0),
        "código de salida inesperado; stderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        elapsed < Duration::from_secs(5),
        "tardó demasiado en salir: {elapsed:?}"
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("iniciando cierre ordenado"),
        "stdout no registró el inicio del cierre:\n{stdout}"
    );
    assert!(
        stdout.contains("Cierre ordenado del servidor completado"),
        "stdout no registró la finalización del cierre:\n{stdout}"
    );
}

#[test]
fn relay_shutdown_does_not_wait_forever_for_open_sse() {
    let addr = free_loopback_addr();
    let child = Command::new(env!("CARGO_BIN_EXE_recetario-relay-server"))
        .env("RELAY_BIND_ADDR", addr.to_string())
        .env("RELAY_SHUTDOWN_TIMEOUT_SECS", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("arrancar recetario-relay-server");
    let mut child = ChildGuard::new(child);
    wait_until_listening(addr, &mut child);

    // Crear sesión QR efímera (TTL 120s).
    let pk_b64 = encode_base64url(&[0x42_u8; XWING_PUBLIC_KEY_BYTES]);
    let session_id = "qr-shutdown-test-01";
    let payload = format!("{{\"session_id\":\"{session_id}\",\"xwing_pubkey_b64\":\"{pk_b64}\"}}");
    let mut create_stream = TcpStream::connect(addr).expect("conectar para crear sesión QR");
    create_stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .expect("timeout lectura create");
    let create_req = format!(
        "POST /v1/qr/session HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        payload.len(),
        payload
    );
    create_stream
        .write_all(create_req.as_bytes())
        .expect("enviar POST /v1/qr/session");
    let mut create_resp = String::new();
    create_stream
        .read_to_string(&mut create_resp)
        .expect("leer respuesta POST /v1/qr/session");
    assert!(
        create_resp.starts_with("HTTP/1.1 201 Created"),
        "crear sesión QR falló:\n{create_resp}"
    );

    // Abrir flujo SSE y mantenerlo abierto.
    let mut sse_stream = TcpStream::connect(addr).expect("conectar al stream SSE");
    sse_stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .expect("timeout lectura SSE");
    let sse_req = format!(
        "GET /v1/qr/session/{session_id}/stream HTTP/1.1\r\nHost: {addr}\r\nAccept: text/event-stream\r\n\r\n"
    );
    sse_stream
        .write_all(sse_req.as_bytes())
        .expect("enviar GET SSE");

    let mut sse_buf = [0_u8; 1024];
    let mut collected = String::new();
    let sse_deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < sse_deadline && !collected.contains("event: pending") {
        let n = sse_stream
            .read(&mut sse_buf)
            .expect("leer evento SSE inicial");
        assert!(n > 0, "stream SSE cerrado prematuramente");
        collected.push_str(&String::from_utf8_lossy(&sse_buf[..n]));
    }
    assert!(
        collected.contains("event: pending"),
        "no se recibió el evento inicial SSE:\n{collected}"
    );

    // Enviar SIGTERM con el stream SSE todavía abierto: debe salir tras el plazo de drenaje (1s), no 120s.
    send_sigterm(child.pid());
    let (output, elapsed) = wait_for_exit(child, Duration::from_secs(4));
    drop(sse_stream);

    assert_eq!(
        output.status.code(),
        Some(0),
        "código de salida inesperado; stderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        elapsed >= Duration::from_millis(800) && elapsed < Duration::from_secs(4),
        "se esperaba que agotara el plazo de drenaje (~1s) y saliera; tardó {elapsed:?}"
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("iniciando cierre ordenado"),
        "stdout no registró el inicio del cierre:\n{stdout}"
    );
    assert!(
        stdout.contains("Plazo de drenaje agotado"),
        "stdout no registró el fin por plazo de drenaje:\n{stdout}"
    );
}
