//! Servidor HTTP del relay: bucle de aceptación con plazo para recibir las cabeceras, tope de
//! conexiones simultáneas y cierre ordenado; y las dos capas del router que limitan cuánto puede
//! tardar el cuerpo de una petición y la petición entera.
//!
//! `axum::serve` no configura ningún plazo: una conexión que envía media petición y se queda
//! parada permanece abierta sin límite. Aquí cada conexión se sirve con `hyper` directamente.

use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, Bytes, HttpBody};
use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use axum::Router;
use http_body::{Frame, SizeHint};
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::server::graceful::GracefulShutdown;
use hyper_util::service::TowerToHyperService;
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tower::Service;

use crate::{json_error, RelayAppState};

/// Plazo por defecto para recibir las cabeceras completas de una petición.
pub const DEFAULT_HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);
/// Tiempo máximo por defecto sin recibir datos del cuerpo de una petición.
pub const DEFAULT_BODY_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Duración máxima por defecto de una petición, hasta que el servidor empieza a responder.
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
/// Conexiones simultáneas que el servidor atiende por defecto.
pub const DEFAULT_MAX_CONNECTIONS: usize = 1024;
/// Espera antes de volver a aceptar conexiones tras un error del sistema (por ejemplo, sin
/// descriptores de fichero libres).
const ACCEPT_ERROR_BACKOFF: Duration = Duration::from_secs(1);

/// Límites que se aplican a cada conexión, antes de que la petición llegue al router.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerLimits {
    /// Plazo para recibir las cabeceras completas de una petición. Cuenta también el tiempo que
    /// una conexión pasa abierta sin enviar nada.
    pub header_read_timeout: Duration,
    /// Conexiones que se atienden a la vez. Las que llegan con el tope alcanzado esperan en la
    /// cola del sistema operativo hasta que se cierra otra.
    pub max_connections: usize,
}

impl Default for ServerLimits {
    fn default() -> Self {
        Self {
            header_read_timeout: DEFAULT_HEADER_READ_TIMEOUT,
            max_connections: DEFAULT_MAX_CONNECTIONS,
        }
    }
}

/// Sirve `app` en `listener` hasta que termina `shutdown`. Después deja de aceptar conexiones y
/// espera a que terminen las peticiones en curso; quien llama decide cuánto esperar.
///
/// Cada conexión habla HTTP/1.1 y recibe su dirección de origen como `ConnectInfo<SocketAddr>`.
pub async fn serve_relay(
    listener: TcpListener,
    app: Router,
    limits: ServerLimits,
    shutdown: impl Future<Output = ()>,
) -> io::Result<()> {
    let mut make_service = app.into_make_service_with_connect_info::<SocketAddr>();
    let mut http = hyper::server::conn::http1::Builder::new();
    http.timer(TokioTimer::new())
        .header_read_timeout(limits.header_read_timeout);
    let graceful = GracefulShutdown::new();
    let connection_slots = Arc::new(Semaphore::new(limits.max_connections.max(1)));
    let mut shutdown = std::pin::pin!(shutdown);

    loop {
        // El hueco se reserva antes de aceptar: con el tope alcanzado no se acepta ninguna
        // conexión más y el servidor no gasta memoria ni descriptores en ellas.
        let slot = tokio::select! {
            slot = Arc::clone(&connection_slots).acquire_owned() => match slot {
                Ok(slot) => slot,
                Err(_) => break,
            },
            () = &mut shutdown => break,
        };
        let (stream, remote_addr) = tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                Err(err) => {
                    if !is_connection_error(&err) {
                        eprintln!("Error aceptando una conexión: {err}");
                        tokio::time::sleep(ACCEPT_ERROR_BACKOFF).await;
                    }
                    continue;
                }
            },
            () = &mut shutdown => break,
        };

        let tower_service = match make_service.call(remote_addr).await {
            Ok(service) => service,
            Err(never) => match never {},
        };
        let connection = http.serve_connection(
            TokioIo::new(stream),
            TowerToHyperService::new(tower_service),
        );
        let connection = graceful.watch(connection);
        tokio::spawn(async move {
            // Un error aquí es del cliente (corta la conexión, agota el plazo de cabeceras o
            // envía una petición ilegible): no se registra, para que no pueda llenar el log.
            let _ = connection.await;
            drop(slot);
        });
    }

    drop(listener);
    graceful.shutdown().await;
    Ok(())
}

/// Errores de `accept` que afectan solo a la conexión que llegaba, no al servidor.
fn is_connection_error(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
    )
}

/// Cuerpo de petición que falla si pasa `idle` sin que llegue ningún dato mientras alguien lo
/// está leyendo. El tiempo que el manejador tarda en pedir el siguiente trozo no cuenta.
struct IdleTimeoutBody {
    inner: Body,
    idle: Duration,
    /// Temporizador de la espera en curso. `None` mientras nadie espera datos.
    waiting: Option<Pin<Box<tokio::time::Sleep>>>,
    stalled: Arc<AtomicBool>,
}

/// El cliente dejó de enviar el cuerpo de la petición.
#[derive(Debug, thiserror::Error)]
#[error("el cliente dejó de enviar el cuerpo de la petición")]
struct BodyStalled;

impl HttpBody for IdleTimeoutBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let this = self.get_mut();
        match Pin::new(&mut this.inner).poll_frame(cx) {
            Poll::Ready(frame) => {
                this.waiting = None;
                Poll::Ready(frame)
            }
            Poll::Pending => {
                let idle = this.idle;
                let waiting = this
                    .waiting
                    .get_or_insert_with(|| Box::pin(tokio::time::sleep(idle)));
                match waiting.as_mut().poll(cx) {
                    Poll::Ready(()) => {
                        this.waiting = None;
                        this.stalled.store(true, Ordering::Relaxed);
                        Poll::Ready(Some(Err(axum::Error::new(BodyStalled))))
                    }
                    Poll::Pending => Poll::Pending,
                }
            }
        }
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

/// Respuesta `408` que además cierra la conexión: el cuerpo de la petición quedó a medias y la
/// conexión no se puede reutilizar.
fn request_timeout_response(code: &str, detail: &str) -> Response {
    let mut response = json_error(StatusCode::REQUEST_TIMEOUT, code, detail);
    response
        .headers_mut()
        .insert(header::CONNECTION, HeaderValue::from_static("close"));
    response
}

/// Corta la lectura del cuerpo si el cliente pasa `body_idle_timeout` sin enviar datos, y
/// responde `408 request_body_timeout` en lugar del error que devuelva el manejador.
pub(crate) async fn body_idle_timeout_middleware(
    State(state): State<RelayAppState>,
    request: Request,
    next: Next,
) -> Response {
    let stalled = Arc::new(AtomicBool::new(false));
    let (parts, body) = request.into_parts();
    let body = Body::new(IdleTimeoutBody {
        inner: body,
        idle: state.body_idle_timeout,
        waiting: None,
        stalled: Arc::clone(&stalled),
    });
    let response = next.run(Request::from_parts(parts, body)).await;
    if stalled.load(Ordering::Relaxed) {
        return request_timeout_response(
            "request_body_timeout",
            "el cuerpo de la petición dejó de llegar",
        );
    }
    response
}

/// `true` si la petición tiene un plazo propio y queda fuera del plazo general: la subida de un
/// PDF de imprenta, que puede tardar minutos y ya está limitada por `print_upload_timeout`.
fn has_own_deadline(method: &Method, path: &str) -> bool {
    method == Method::PUT && path.starts_with("/v1/print/files/")
}

/// Responde `408 request_timeout` si el manejador no ha empezado a responder en
/// `request_timeout`. El plazo no corta una respuesta ya iniciada, como el flujo de eventos de
/// una sesión QR, que termina con la caducidad de la sesión.
pub(crate) async fn request_timeout_middleware(
    State(state): State<RelayAppState>,
    request: Request,
    next: Next,
) -> Response {
    if has_own_deadline(request.method(), request.uri().path()) {
        return next.run(request).await;
    }
    match tokio::time::timeout(state.request_timeout, next.run(request)).await {
        Ok(response) => response,
        Err(_) => request_timeout_response(
            "request_timeout",
            "la petición ha tardado más de lo que el servidor admite",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_print_uploads_are_exempt_from_the_request_deadline() {
        assert!(has_own_deadline(
            &Method::PUT,
            "/v1/print/files/0123456789abcdef/interior.pdf"
        ));
        assert!(!has_own_deadline(
            &Method::GET,
            "/v1/print/files/0123456789abcdef/interior.pdf"
        ));
        assert!(!has_own_deadline(&Method::POST, "/v1/share"));
        assert!(!has_own_deadline(&Method::PUT, "/v1/share"));
    }

    #[test]
    fn default_limits_match_the_documented_values() {
        let limits = ServerLimits::default();
        assert_eq!(limits.header_read_timeout, Duration::from_secs(10));
        assert_eq!(limits.max_connections, 1024);
        assert_eq!(DEFAULT_BODY_IDLE_TIMEOUT, Duration::from_secs(30));
        assert_eq!(DEFAULT_REQUEST_TIMEOUT, Duration::from_secs(120));
    }
}
