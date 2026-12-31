use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

use crate::BackupError;

type HmacSha256 = Hmac<Sha256>;

/// Configuración de conexión a un servidor WebDAV propio (Nextcloud, OwnCloud, Synology NAS).
#[derive(Debug, Clone)]
pub struct WebDavConfig {
    pub base_url: String,
    pub username: String,
    pub password: String,
}

/// Cliente asíncrono WebDAV sobre `reqwest` + `rustls` (0 dependencias OpenSSL).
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

    /// Sube un snapshot `.tar.zst` (o `.tar.zst.enc`) al servidor WebDAV mediante `PUT`.
    pub async fn upload_backup(
        &self,
        remote_filename: &str,
        payload: Vec<u8>,
    ) -> Result<(), BackupError> {
        let url = self.object_url(remote_filename);
        let resp = self
            .http
            .put(&url)
            .basic_auth(&self.config.username, Some(&self.config.password))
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

    /// Descarga un snapshot desde el servidor WebDAV mediante `GET`.
    pub async fn download_backup(&self, remote_filename: &str) -> Result<Vec<u8>, BackupError> {
        let url = self.object_url(remote_filename);
        let resp = self
            .http
            .get(&url)
            .basic_auth(&self.config.username, Some(&self.config.password))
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

/// Configuración de un bucket S3 compatible del usuario (Cloudflare R2, MinIO, Backblaze B2, Garage, AWS S3).
#[derive(Debug, Clone)]
pub struct S3CompatibleConfig {
    /// Endpoint raíz, ej. `"https://<account>.r2.cloudflarestorage.com"` o `"http://127.0.0.1:9000"`.
    pub endpoint_url: String,
    pub region: String,
    pub bucket: String,
    pub access_key_id: String,
    pub secret_access_key: String,
}

/// Cliente S3 ligero en Rust puro con firma AWS Signature Version 4 (`AWS4-HMAC-SHA256`).
pub struct S3CompatibleBackupClient {
    config: S3CompatibleConfig,
    http: reqwest::Client,
}

impl S3CompatibleBackupClient {
    pub fn new(config: S3CompatibleConfig) -> Result<Self, BackupError> {
        let http = reqwest::Client::builder()
            .build()
            .map_err(|e| BackupError::RemoteTransport(e.to_string()))?;
        Ok(Self { config, http })
    }

    /// Sube un objeto firmando la petición `PUT` con `AWS4-HMAC-SHA256` (`amz_date` en formato `YYYYMMDDTHHMMSSZ`).
    pub async fn put_object(
        &self,
        object_key: &str,
        payload: Vec<u8>,
        amz_date_utc: &str,
    ) -> Result<(), BackupError> {
        let (url, host, canonical_uri) = self.resolve_path_style(object_key)?;
        let payload_sha256 = sha256_hex(&payload);
        let auth_header = sign_aws_sigv4(
            "PUT",
            &canonical_uri,
            &host,
            &payload_sha256,
            amz_date_utc,
            &self.config,
        )?;

        let resp = self
            .http
            .put(&url)
            .header("Host", host)
            .header("x-amz-content-sha256", payload_sha256)
            .header("x-amz-date", amz_date_utc)
            .header("Authorization", auth_header)
            .body(payload)
            .send()
            .await
            .map_err(|e| BackupError::RemoteTransport(e.to_string()))?;

        if !resp.status().is_success() {
            return Err(BackupError::RemoteHttpStatus {
                status: resp.status().as_u16(),
                detail: format!("S3 PUT {url}"),
            });
        }
        Ok(())
    }

    /// Descarga un objeto firmando la petición `GET` con `AWS4-HMAC-SHA256`.
    pub async fn get_object(
        &self,
        object_key: &str,
        amz_date_utc: &str,
    ) -> Result<Vec<u8>, BackupError> {
        let (url, host, canonical_uri) = self.resolve_path_style(object_key)?;
        let empty_sha256 = sha256_hex(&[]);
        let auth_header = sign_aws_sigv4(
            "GET",
            &canonical_uri,
            &host,
            &empty_sha256,
            amz_date_utc,
            &self.config,
        )?;

        let resp = self
            .http
            .get(&url)
            .header("Host", host)
            .header("x-amz-content-sha256", empty_sha256)
            .header("x-amz-date", amz_date_utc)
            .header("Authorization", auth_header)
            .send()
            .await
            .map_err(|e| BackupError::RemoteTransport(e.to_string()))?;

        if !resp.status().is_success() {
            return Err(BackupError::RemoteHttpStatus {
                status: resp.status().as_u16(),
                detail: format!("S3 GET {url}"),
            });
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| BackupError::RemoteTransport(e.to_string()))?;
        Ok(bytes.to_vec())
    }

    fn resolve_path_style(
        &self,
        object_key: &str,
    ) -> Result<(String, String, String), BackupError> {
        let endpoint = self.config.endpoint_url.trim_end_matches('/');
        let parsed = reqwest::Url::parse(endpoint)
            .map_err(|e| BackupError::RemoteTransport(format!("URL S3 inválida: {e}")))?;
        let host_str = parsed
            .host_str()
            .ok_or_else(|| BackupError::RemoteTransport("endpoint S3 sin host".to_string()))?;
        let host = match parsed.port() {
            Some(p) => format!("{host_str}:{p}"),
            None => host_str.to_string(),
        };
        let clean_key = object_key.trim_start_matches('/');
        let canonical_uri = format!("/{}/{clean_key}", self.config.bucket);
        let full_url = format!("{endpoint}{canonical_uri}");
        Ok((full_url, host, canonical_uri))
    }
}

/// Calcula cabecera `Authorization: AWS4-HMAC-SHA256 ...` determinista y verificable en tests.
pub fn sign_aws_sigv4(
    method: &str,
    canonical_uri: &str,
    host: &str,
    payload_sha256: &str,
    amz_date: &str,
    cfg: &S3CompatibleConfig,
) -> Result<String, BackupError> {
    let date_stamp = amz_date.get(..8).ok_or_else(|| {
        BackupError::RemoteTransport("amz_date debe ser YYYYMMDDTHHMMSSZ".to_string())
    })?;

    let canonical_headers =
        format!("host:{host}\nx-amz-content-sha256:{payload_sha256}\nx-amz-date:{amz_date}\n");
    let signed_headers = "host;x-amz-content-sha256;x-amz-date";
    let canonical_request = format!(
        "{method}\n{canonical_uri}\n\n{canonical_headers}\n{signed_headers}\n{payload_sha256}"
    );

    let credential_scope = format!("{date_stamp}/{}/s3/aws4_request", cfg.region);
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );

    let k_secret = format!("AWS4{}", cfg.secret_access_key);
    let k_date = hmac_sha256(k_secret.as_bytes(), date_stamp.as_bytes())?;
    let k_region = hmac_sha256(&k_date, cfg.region.as_bytes())?;
    let k_service = hmac_sha256(&k_region, b"s3")?;
    let k_signing = hmac_sha256(&k_service, b"aws4_request")?;
    let signature = hex_lower(&hmac_sha256(&k_signing, string_to_sign.as_bytes())?);

    Ok(format!(
        "AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
        cfg.access_key_id
    ))
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Result<[u8; 32], BackupError> {
    let mut mac =
        HmacSha256::new_from_slice(key).map_err(|e| BackupError::RemoteTransport(e.to_string()))?;
    mac.update(data);
    let bytes = mac.finalize().into_bytes();
    let mut out = [0_u8; 32];
    out.copy_from_slice(&bytes);
    Ok(out)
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
