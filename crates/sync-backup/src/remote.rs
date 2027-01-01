use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::BackupError;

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

/// Cliente asíncrono WebDAV sobre `reqwest` + `rustls` (0 dependencias OpenSSL, 0 AWS S3 / Cloudflare R2).
pub struct WebDavBackupClient {
    config: WebDavConfig,
    http: reqwest::Client,
}

impl WebDavBackupClient {
    pub fn new(config: WebDavConfig) -> Result<Self, BackupError> {
        let http = reqwest::Client::builder()
            .build()
            .map_err(|e| BackupError::RemoteTransport(e.to_string()))?;
        Ok(Self { config, http })
    }

    fn object_url(&self, remote_filename: &str) -> String {
        let base = self.config.base_url.trim_end_matches('/');
        let name = remote_filename.trim_start_matches('/');
        format!("{base}/{name}")
    }

    /// Sube un snapshot `.tar.zst` o paquete `.cocina` al servidor WebDAV propio mediante `PUT`.
    pub async fn upload_backup(
        &self,
        remote_filename: &str,
        payload: Vec<u8>,
    ) -> Result<(), BackupError> {
        let url = self.object_url(remote_filename);
        let resp = self
            .http
            .put(&url)
            .basic_auth(&self.config.username, Some(self.config.password.as_str()))
            .header("Content-Type", "application/octet-stream")
            .body(payload)
            .send()
            .await
            .map_err(|e| BackupError::RemoteTransport(e.to_string()))?;

        if !resp.status().is_success() {
            return Err(BackupError::RemoteHttpStatus {
                status: resp.status().as_u16(),
                detail: format!("WebDAV PUT {url}"),
            });
        }
        Ok(())
    }

    /// Descarga un snapshot desde el servidor WebDAV propio mediante `GET`.
    pub async fn download_backup(&self, remote_filename: &str) -> Result<Vec<u8>, BackupError> {
        let url = self.object_url(remote_filename);
        let resp = self
            .http
            .get(&url)
            .basic_auth(&self.config.username, Some(self.config.password.as_str()))
            .send()
            .await
            .map_err(|e| BackupError::RemoteTransport(e.to_string()))?;

        if !resp.status().is_success() {
            return Err(BackupError::RemoteHttpStatus {
                status: resp.status().as_u16(),
                detail: format!("WebDAV GET {url}"),
            });
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| BackupError::RemoteTransport(e.to_string()))?;
        Ok(bytes.to_vec())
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
