use std::time::Duration;

use reqwest::Url;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::{BackupError, MAX_BACKUP_ARCHIVE_UNCOMPRESSED_BYTES};

/// Configuración de conexión a un servidor WebDAV autoalojado del usuario (Nextcloud, OwnCloud, Synology NAS).
///
/// `Debug` está implementado a mano para no imprimir la contraseña.
#[derive(Clone)]
pub struct WebDavConfig {
    pub base_url: String,
    pub username: String,
    /// Contraseña del servidor WebDAV. Se borra de la memoria al destruirse.
    pub password: Zeroizing<String>,
}

impl std::fmt::Debug for WebDavConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebDavConfig")
            .field("base_url", &self.base_url)
            .field("username", &self.username)
            .field("password", &"<oculto>")
            .finish()
    }
}

/// Límites de red del cliente WebDAV.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WebDavLimits {
    /// Tiempo máximo para establecer la conexión.
    pub connect_timeout: Duration,
    /// Tiempo máximo de una petición completa, incluida la transferencia del cuerpo.
    pub request_timeout: Duration,
    /// Tamaño máximo de una descarga. Al superarlo, la descarga se corta.
    pub max_download_bytes: usize,
}

impl Default for WebDavLimits {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(600),
            max_download_bytes: MAX_BACKUP_ARCHIVE_UNCOMPRESSED_BYTES,
        }
    }
}

/// Cliente asíncrono WebDAV sobre `reqwest` + `rustls` (0 dependencias OpenSSL, 0 AWS S3 / Cloudflare R2).
///
/// - Solo se conecta a `https://`, o a `http://` en esta misma máquina (`127.0.0.1`, `localhost`,
///   `[::1]`): el usuario y la contraseña viajan en cada petición con autenticación básica.
/// - No sigue redirecciones y aplica los tiempos máximos y el tope de descarga de [`WebDavLimits`].
/// - Los errores nombran el esquema, el host y la ruta del servidor, nunca las credenciales.
pub struct WebDavBackupClient {
    config: WebDavConfig,
    base_url: Url,
    limits: WebDavLimits,
    http: reqwest::Client,
}

impl WebDavBackupClient {
    pub fn new(config: WebDavConfig) -> Result<Self, BackupError> {
        Self::new_with_limits(config, WebDavLimits::default())
    }

    /// Igual que [`Self::new`], con los tiempos máximos y el tope de descarga como parámetro.
    pub fn new_with_limits(
        config: WebDavConfig,
        limits: WebDavLimits,
    ) -> Result<Self, BackupError> {
        let base_url = parse_base_url(&config.base_url)?;
        let http = reqwest::Client::builder()
            .connect_timeout(limits.connect_timeout)
            .timeout(limits.request_timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(transport_error)?;
        Ok(Self {
            config,
            base_url,
            limits,
            http,
        })
    }

    /// URL del archivo remoto: la dirección base más `remote_filename` como un único segmento de ruta.
    fn object_url(&self, remote_filename: &str) -> Result<Url, BackupError> {
        let is_single_segment = !remote_filename.is_empty()
            && remote_filename != "."
            && remote_filename != ".."
            && !remote_filename.contains(['/', '\\'])
            && !remote_filename.chars().any(char::is_control);
        if !is_single_segment {
            return Err(BackupError::InvalidRemoteTarget(
                "el nombre del archivo remoto no puede estar vacío ni contener '/', '\\', '..' o caracteres de control"
                    .to_string(),
            ));
        }
        let mut url = self.base_url.clone();
        url.path_segments_mut()
            .map_err(|()| {
                BackupError::InvalidRemoteTarget(
                    "la dirección del servidor no admite rutas".to_string(),
                )
            })?
            .pop_if_empty()
            .push(remote_filename);
        Ok(url)
    }

    /// Sube un snapshot `.tar.zst` o paquete `.cocina` al servidor WebDAV propio mediante `PUT`.
    pub async fn upload_backup(
        &self,
        remote_filename: &str,
        payload: Vec<u8>,
    ) -> Result<(), BackupError> {
        let url = self.object_url(remote_filename)?;
        let shown = display_url(&url);
        let resp = self
            .http
            .put(url)
            .basic_auth(&self.config.username, Some(self.config.password.as_str()))
            .header("Content-Type", "application/octet-stream")
            .body(payload)
            .send()
            .await
            .map_err(transport_error)?;

        if !resp.status().is_success() {
            return Err(BackupError::RemoteHttpStatus {
                status: resp.status().as_u16(),
                detail: format!("WebDAV PUT {shown}"),
            });
        }
        Ok(())
    }

    /// Descarga un snapshot desde el servidor WebDAV propio mediante `GET`.
    ///
    /// Devuelve `BackupError::RemoteResponseTooLarge` si el servidor anuncia o envía más de
    /// `max_download_bytes`; en ese caso deja de leer el cuerpo.
    pub async fn download_backup(&self, remote_filename: &str) -> Result<Vec<u8>, BackupError> {
        let url = self.object_url(remote_filename)?;
        let shown = display_url(&url);
        let mut resp = self
            .http
            .get(url)
            .basic_auth(&self.config.username, Some(self.config.password.as_str()))
            .send()
            .await
            .map_err(transport_error)?;

        if !resp.status().is_success() {
            return Err(BackupError::RemoteHttpStatus {
                status: resp.status().as_u16(),
                detail: format!("WebDAV GET {shown}"),
            });
        }

        let max = self.limits.max_download_bytes;
        let max_u64 = u64::try_from(max).unwrap_or(u64::MAX);
        if resp.content_length().is_some_and(|len| len > max_u64) {
            return Err(BackupError::RemoteResponseTooLarge { max });
        }
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(transport_error)? {
            if body.len().saturating_add(chunk.len()) > max {
                return Err(BackupError::RemoteResponseTooLarge { max });
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }
}

/// Valida la dirección base: `https://`, o `http://` en esta misma máquina, sin credenciales, consulta ni fragmento.
fn parse_base_url(raw: &str) -> Result<Url, BackupError> {
    let invalid = |reason: &str| BackupError::InvalidRemoteTarget(reason.to_string());
    let url = Url::parse(raw.trim()).map_err(|_| invalid("la dirección no es una URL válida"))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid(
            "la dirección no puede llevar usuario ni contraseña; van en campos aparte",
        ));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(invalid(
            "la dirección no puede llevar parámetros ni fragmento",
        ));
    }
    let is_loopback = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    match url.scheme() {
        "https" if url.host_str().is_some() => Ok(url),
        "http" if is_loopback => Ok(url),
        _ => Err(invalid(
            "la dirección debe empezar por https:// (o http:// si el servidor está en esta misma máquina)",
        )),
    }
}

/// Esquema, host, puerto y ruta de una URL, sin credenciales, consulta ni fragmento.
fn display_url(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    match url.port() {
        Some(port) => format!("{}://{host}:{port}{}", url.scheme(), url.path()),
        None => format!("{}://{host}{}", url.scheme(), url.path()),
    }
}

/// Convierte un error de `reqwest` sin incluir la URL de la petición en el texto.
fn transport_error(err: reqwest::Error) -> BackupError {
    if err.is_timeout() {
        BackupError::RemoteTimeout
    } else {
        BackupError::RemoteTransport(err.without_url().to_string())
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    hex_lower(&digest)
}

pub fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(char::from(HEX[usize::from(b >> 4)]));
        out.push(char::from(HEX[usize::from(b & 0x0f)]));
    }
    out
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    use super::*;

    const PASSWORD: &str = "clave-del-nas-que-no-debe-aparecer";

    fn config(base_url: &str) -> WebDavConfig {
        WebDavConfig {
            base_url: base_url.to_string(),
            username: "familia-dav".to_string(),
            password: PASSWORD.to_string().into(),
        }
    }

    fn short_limits() -> WebDavLimits {
        WebDavLimits {
            connect_timeout: Duration::from_secs(2),
            request_timeout: Duration::from_secs(5),
            max_download_bytes: 64 * 1024,
        }
    }

    /// Lee la cabecera de una petición HTTP y el cuerpo que anuncie `Content-Length`.
    async fn read_request(stream: &mut TcpStream) -> String {
        let mut raw = Vec::new();
        let mut buf = [0_u8; 4096];
        let head_end = loop {
            if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
            let n = stream.read(&mut buf).await.expect("read request");
            if n == 0 {
                break raw.len();
            }
            raw.extend_from_slice(&buf[..n]);
        };
        let head = String::from_utf8_lossy(&raw[..head_end]).to_string();
        let content_length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0);
        let mut body_read = raw.len() - head_end;
        while body_read < content_length {
            let n = stream.read(&mut buf).await.expect("read body");
            if n == 0 {
                break;
            }
            body_read += n;
        }
        head
    }

    /// Servidor local que responde a cada petición con `response` y guarda las cabeceras recibidas.
    async fn spawn_fixed_response_server(
        response: &'static str,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let base_url = format!(
            "http://{}/dav/familia",
            listener.local_addr().expect("addr")
        );
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_by_server = Arc::clone(&seen);
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let head = read_request(&mut stream).await;
                seen_by_server.lock().expect("lock").push(head);
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });
        (base_url, seen)
    }

    #[test]
    fn webdav_rejects_plain_http_base_url() {
        for rejected in [
            "http://nas.local/dav",
            "http://192.168.1.50/dav",
            "http://0.0.0.0:8080/dav",
            "ftp://nas.example/dav",
            "nas.example/dav",
            "",
        ] {
            assert!(
                matches!(
                    WebDavBackupClient::new(config(rejected)),
                    Err(BackupError::InvalidRemoteTarget(_))
                ),
                "must reject {rejected:?}"
            );
        }
        for accepted in [
            "http://127.0.0.1:8080/dav",
            "http://localhost:8080/dav",
            "http://[::1]:8080/dav",
            "https://nas.example/dav",
            "https://nas.example:8443/remote.php/dav/files/familia/",
        ] {
            assert!(
                WebDavBackupClient::new(config(accepted)).is_ok(),
                "must accept {accepted:?}"
            );
        }
    }

    #[test]
    fn webdav_rejects_credentials_in_url() {
        for rejected in [
            "https://familia:secreto@nas.example/dav",
            "https://familia@nas.example/dav",
            "http://familia:secreto@127.0.0.1:8080/dav",
            "https://nas.example/dav?token=secreto",
            "https://nas.example/dav#fragmento",
        ] {
            let err = match WebDavBackupClient::new(config(rejected)) {
                Ok(_) => panic!("must reject {rejected:?}"),
                Err(err) => err,
            };
            assert!(matches!(err, BackupError::InvalidRemoteTarget(_)));
            assert!(
                !err.to_string().contains("secreto"),
                "the error must not repeat what the URL carried: {err}"
            );
        }
    }

    #[tokio::test]
    async fn webdav_download_stops_at_size_limit() {
        const TOTAL: usize = 64 * 1024 * 1024;

        // Servidor que envía 64 MiB sin `Content-Length` y cuenta lo que consigue escribir.
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let base_url = format!("http://{}/dav", listener.local_addr().expect("addr"));
        let written = Arc::new(AtomicUsize::new(0));
        let written_by_server = Arc::clone(&written);
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept");
            let _ = read_request(&mut stream).await;
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n")
                .await;
            let chunk = vec![0x5A_u8; 64 * 1024];
            while written_by_server.load(Ordering::SeqCst) < TOTAL {
                if stream.write_all(&chunk).await.is_err() {
                    break;
                }
                written_by_server.fetch_add(chunk.len(), Ordering::SeqCst);
            }
        });

        let client =
            WebDavBackupClient::new_with_limits(config(&base_url), short_limits()).expect("client");
        let err = client
            .download_backup("copia.tar.zst")
            .await
            .expect_err("a download over the limit must fail");
        assert!(
            matches!(err, BackupError::RemoteResponseTooLarge { max } if max == 64 * 1024),
            "unexpected error: {err:?}"
        );

        // El cliente cierra la conexión al superar el tope: el servidor no llega a enviarlo todo.
        server.await.expect("server task");
        assert!(
            written.load(Ordering::SeqCst) < TOTAL,
            "the client must stop reading; server wrote {} bytes",
            written.load(Ordering::SeqCst)
        );

        // Una respuesta que anuncia un tamaño mayor que el tope se rechaza por su `Content-Length`.
        let (declared_url, _) = spawn_fixed_response_server(
            "HTTP/1.1 200 OK\r\nContent-Length: 1048576\r\nConnection: close\r\n\r\n",
        )
        .await;
        let client = WebDavBackupClient::new_with_limits(config(&declared_url), short_limits())
            .expect("client");
        assert!(matches!(
            client.download_backup("copia.tar.zst").await,
            Err(BackupError::RemoteResponseTooLarge { .. })
        ));
    }

    #[tokio::test]
    async fn webdav_request_times_out() {
        // Servidor que acepta la conexión, lee la petición y no responde.
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let base_url = format!("http://{}/dav", listener.local_addr().expect("addr"));
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept");
            let _ = read_request(&mut stream).await;
            tokio::time::sleep(Duration::from_secs(10)).await;
        });

        let limits = WebDavLimits {
            request_timeout: Duration::from_millis(200),
            ..short_limits()
        };
        let client =
            WebDavBackupClient::new_with_limits(config(&base_url), limits).expect("client");
        let started = std::time::Instant::now();
        let err = client
            .download_backup("copia.tar.zst")
            .await
            .expect_err("a silent server must time out");
        assert!(
            matches!(err, BackupError::RemoteTimeout),
            "unexpected error: {err:?}"
        );
        assert!(started.elapsed() < Duration::from_secs(5));
        server.abort();
    }

    #[tokio::test]
    async fn webdav_error_detail_omits_credentials() {
        let (base_url, seen) = spawn_fixed_response_server(
            "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )
        .await;
        let client =
            WebDavBackupClient::new_with_limits(config(&base_url), short_limits()).expect("client");

        let download_err = client
            .download_backup("copia.tar.zst")
            .await
            .expect_err("403 on download");
        let upload_err = client
            .upload_backup("copia.tar.zst", b"contenido".to_vec())
            .await
            .expect_err("403 on upload");
        for err in [&download_err, &upload_err] {
            let shown = format!("{err} | {err:?}");
            assert!(matches!(
                err,
                BackupError::RemoteHttpStatus { status: 403, .. }
            ));
            assert!(shown.contains("/dav/familia/copia.tar.zst"), "{shown}");
            assert!(!shown.contains(PASSWORD), "{shown}");
            assert!(!shown.contains("familia-dav"), "{shown}");
        }

        // Las credenciales sí viajan en la petición, como autenticación básica.
        let heads = seen.lock().expect("lock").clone();
        assert_eq!(heads.len(), 2);
        assert!(heads
            .iter()
            .all(|head| head.to_ascii_lowercase().contains("authorization: basic ")));

        // Un fallo de conexión tampoco nombra las credenciales.
        let closed = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let closed_url = format!("http://{}/dav", closed.local_addr().expect("addr"));
        drop(closed);
        let client = WebDavBackupClient::new_with_limits(config(&closed_url), short_limits())
            .expect("client");
        let err = client
            .download_backup("copia.tar.zst")
            .await
            .expect_err("nothing listens on that port");
        let shown = format!("{err} | {err:?}");
        assert!(!shown.contains(PASSWORD), "{shown}");
        assert!(!shown.contains("familia-dav"), "{shown}");
    }

    #[tokio::test]
    async fn webdav_remote_filename_is_encoded() {
        let (base_url, seen) = spawn_fixed_response_server(
            "HTTP/1.1 201 Created\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )
        .await;
        let client =
            WebDavBackupClient::new_with_limits(config(&base_url), short_limits()).expect("client");

        client
            .upload_backup("copia de abril?#1.tar.zst", b"contenido".to_vec())
            .await
            .expect("upload");
        let heads = seen.lock().expect("lock").clone();
        assert_eq!(heads.len(), 1);
        let request_line = heads[0].lines().next().expect("request line");
        assert_eq!(
            request_line,
            "PUT /dav/familia/copia%20de%20abril%3F%231.tar.zst HTTP/1.1"
        );

        // Un nombre que no es un único segmento de ruta se rechaza sin enviar nada.
        for rejected in [
            "",
            ".",
            "..",
            "../copia.tar.zst",
            "carpeta/copia.tar.zst",
            "/copia.tar.zst",
            "carpeta\\copia.tar.zst",
            "copia\n.tar.zst",
        ] {
            assert!(
                matches!(
                    client.upload_backup(rejected, b"x".to_vec()).await,
                    Err(BackupError::InvalidRemoteTarget(_))
                ),
                "must reject {rejected:?}"
            );
            assert!(
                matches!(
                    client.download_backup(rejected).await,
                    Err(BackupError::InvalidRemoteTarget(_))
                ),
                "must reject {rejected:?}"
            );
        }
        assert_eq!(seen.lock().expect("lock").len(), 1);
    }
}
