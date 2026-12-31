use std::collections::HashMap;
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use recetario_crypto::encode_base64url;
use recetario_sync_backup::{S3CompatibleBackupClient, S3CompatibleConfig};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Errores del almacenamiento ciego de blobs opacos (Memoria / Disco / S3-R2).
#[derive(Debug, Error)]
pub enum StorageError {
    #[error("error de E/S en almacén local: {0}")]
    Io(#[from] std::io::Error),

    #[error("error de serialización de metadatos opacos: {0}")]
    Json(#[from] serde_json::Error),

    #[error("el buzón '{0}' ya está registrado con una clave pública X-Wing distinta")]
    MailboxAlreadyExists(String),

    #[error("el buzón '{0}' no existe")]
    MailboxNotFound(String),

    #[error("error de almacenamiento remoto S3/R2: {0}")]
    Remote(String),

    #[error("error de bloqueo interno: {0}")]
    Lock(String),
}

/// Blob opaco de compartición `#key` con TTL de expiración.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredShareBlob {
    pub ciphertext: Vec<u8>,
    pub expires_at_unix: i64,
}

/// Sobre opaco depositado en un buzón colaborativo post-cuántico `X-Wing`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredMailboxItem {
    pub item_id: String,
    pub sealed_envelope: Vec<u8>,
    pub created_at_unix: i64,
}

/// Respuesta pública serializable para cada ítem opaco de un buzón.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailboxItemWire {
    pub item_id: String,
    pub envelope_b64: String,
    pub created_at_unix: i64,
}

impl From<&StoredMailboxItem> for MailboxItemWire {
    fn from(item: &StoredMailboxItem) -> Self {
        Self {
            item_id: item.item_id.clone(),
            envelope_b64: encode_base64url(&item.sealed_envelope),
            created_at_unix: item.created_at_unix,
        }
    }
}

/// Abstracción de almacenamiento ciego (el servidor jamás conoce claves de descifrado ni texto plano).
pub trait BlindStorage: Send + Sync {
    fn put_share<'a>(
        &'a self,
        share_id: &'a str,
        blob: StoredShareBlob,
    ) -> BoxFuture<'a, Result<(), StorageError>>;

    fn get_share<'a>(
        &'a self,
        share_id: &'a str,
        now_unix: i64,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, StorageError>>;

    fn register_mailbox<'a>(
        &'a self,
        box_id: &'a str,
        xwing_pubkey: Vec<u8>,
    ) -> BoxFuture<'a, Result<(), StorageError>>;

    fn get_mailbox_pubkey<'a>(
        &'a self,
        box_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, StorageError>>;

    fn append_mailbox_item<'a>(
        &'a self,
        box_id: &'a str,
        item: StoredMailboxItem,
    ) -> BoxFuture<'a, Result<(), StorageError>>;

    fn list_mailbox_items<'a>(
        &'a self,
        box_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<StoredMailboxItem>, StorageError>>;
}

// ============================================================================
// 1. BACKEND EN MEMORIA (DESARROLLO RÁPIDO Y TESTS E2E)
// ============================================================================

#[derive(Default)]
struct MemoryInner {
    shares: HashMap<String, StoredShareBlob>,
    mailbox_pubkeys: HashMap<String, Vec<u8>>,
    mailbox_items: HashMap<String, Vec<StoredMailboxItem>>,
}

#[derive(Default)]
pub struct InMemoryBlindStorage {
    inner: Mutex<MemoryInner>,
}

impl InMemoryBlindStorage {
    pub fn new() -> Self {
        Self::default()
    }

    /// Permite a un test negativo simular un servidor comprometido que sustituye la clave pública `X-Wing`
    /// para comprobar que el cliente aborta al verificar `#blake3_256(pubkey)`.
    pub fn force_replace_mailbox_pubkey_for_test(
        &self,
        box_id: &str,
        forged_pubkey: Vec<u8>,
    ) -> Result<(), StorageError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|e| StorageError::Lock(e.to_string()))?;
        guard
            .mailbox_pubkeys
            .insert(box_id.to_string(), forged_pubkey);
        Ok(())
    }
}

impl BlindStorage for InMemoryBlindStorage {
    fn put_share<'a>(
        &'a self,
        share_id: &'a str,
        blob: StoredShareBlob,
    ) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async move {
            let mut guard = self
                .inner
                .lock()
                .map_err(|e| StorageError::Lock(e.to_string()))?;
            guard.shares.insert(share_id.to_string(), blob);
            Ok(())
        })
    }

    fn get_share<'a>(
        &'a self,
        share_id: &'a str,
        now_unix: i64,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, StorageError>> {
        Box::pin(async move {
            let mut guard = self
                .inner
                .lock()
                .map_err(|e| StorageError::Lock(e.to_string()))?;
            if let Some(entry) = guard.shares.get(share_id) {
                if entry.expires_at_unix > now_unix {
                    return Ok(Some(entry.ciphertext.clone()));
                }
                guard.shares.remove(share_id);
            }
            Ok(None)
        })
    }

    fn register_mailbox<'a>(
        &'a self,
        box_id: &'a str,
        xwing_pubkey: Vec<u8>,
    ) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async move {
            let mut guard = self
                .inner
                .lock()
                .map_err(|e| StorageError::Lock(e.to_string()))?;
            if let Some(existing) = guard.mailbox_pubkeys.get(box_id) {
                if existing != &xwing_pubkey {
                    return Err(StorageError::MailboxAlreadyExists(box_id.to_string()));
                }
                return Ok(());
            }
            guard
                .mailbox_pubkeys
                .insert(box_id.to_string(), xwing_pubkey);
            guard.mailbox_items.entry(box_id.to_string()).or_default();
            Ok(())
        })
    }

    fn get_mailbox_pubkey<'a>(
        &'a self,
        box_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, StorageError>> {
        Box::pin(async move {
            let guard = self
                .inner
                .lock()
                .map_err(|e| StorageError::Lock(e.to_string()))?;
            Ok(guard.mailbox_pubkeys.get(box_id).cloned())
        })
    }

    fn append_mailbox_item<'a>(
        &'a self,
        box_id: &'a str,
        item: StoredMailboxItem,
    ) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async move {
            let mut guard = self
                .inner
                .lock()
                .map_err(|e| StorageError::Lock(e.to_string()))?;
            if !guard.mailbox_pubkeys.contains_key(box_id) {
                return Err(StorageError::MailboxNotFound(box_id.to_string()));
            }
            guard
                .mailbox_items
                .entry(box_id.to_string())
                .or_default()
                .push(item);
            Ok(())
        })
    }

    fn list_mailbox_items<'a>(
        &'a self,
        box_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<StoredMailboxItem>, StorageError>> {
        Box::pin(async move {
            let guard = self
                .inner
                .lock()
                .map_err(|e| StorageError::Lock(e.to_string()))?;
            if !guard.mailbox_pubkeys.contains_key(box_id) {
                return Err(StorageError::MailboxNotFound(box_id.to_string()));
            }
            Ok(guard.mailbox_items.get(box_id).cloned().unwrap_or_default())
        })
    }
}

// ============================================================================
// 2. BACKEND EN SISTEMA DE ARCHIVOS LOCAL (SELF-HOSTED / DOCKER)
// ============================================================================

pub struct FilesystemBlindStorage {
    root: PathBuf,
}

impl FilesystemBlindStorage {
    pub fn new(root: impl AsRef<Path>) -> Result<Self, StorageError> {
        let base = root.as_ref().to_path_buf();
        fs::create_dir_all(base.join("shares"))?;
        fs::create_dir_all(base.join("mailboxes"))?;
        Ok(Self { root: base })
    }
}

impl BlindStorage for FilesystemBlindStorage {
    fn put_share<'a>(
        &'a self,
        share_id: &'a str,
        blob: StoredShareBlob,
    ) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async move {
            let path = self.root.join("shares").join(format!("{share_id}.json"));
            let data = serde_json::to_vec(&blob)?;
            tokio::fs::write(path, data).await?;
            Ok(())
        })
    }

    fn get_share<'a>(
        &'a self,
        share_id: &'a str,
        now_unix: i64,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, StorageError>> {
        Box::pin(async move {
            let path = self.root.join("shares").join(format!("{share_id}.json"));
            if !path.exists() {
                return Ok(None);
            }
            let raw = tokio::fs::read(&path).await?;
            let blob: StoredShareBlob = serde_json::from_slice(&raw)?;
            if blob.expires_at_unix <= now_unix {
                let _ = tokio::fs::remove_file(&path).await;
                return Ok(None);
            }
            Ok(Some(blob.ciphertext))
        })
    }

    fn register_mailbox<'a>(
        &'a self,
        box_id: &'a str,
        xwing_pubkey: Vec<u8>,
    ) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async move {
            let box_dir = self.root.join("mailboxes").join(box_id);
            let pk_path = box_dir.join("pubkey.xwing");
            if pk_path.exists() {
                let existing = tokio::fs::read(&pk_path).await?;
                if existing != xwing_pubkey {
                    return Err(StorageError::MailboxAlreadyExists(box_id.to_string()));
                }
                return Ok(());
            }
            tokio::fs::create_dir_all(box_dir.join("items")).await?;
            tokio::fs::write(pk_path, xwing_pubkey).await?;
            Ok(())
        })
    }

    fn get_mailbox_pubkey<'a>(
        &'a self,
        box_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, StorageError>> {
        Box::pin(async move {
            let pk_path = self
                .root
                .join("mailboxes")
                .join(box_id)
                .join("pubkey.xwing");
            if !pk_path.exists() {
                return Ok(None);
            }
            Ok(Some(tokio::fs::read(pk_path).await?))
        })
    }

    fn append_mailbox_item<'a>(
        &'a self,
        box_id: &'a str,
        item: StoredMailboxItem,
    ) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async move {
            let box_dir = self.root.join("mailboxes").join(box_id);
            if !box_dir.join("pubkey.xwing").exists() {
                return Err(StorageError::MailboxNotFound(box_id.to_string()));
            }
            let item_path = box_dir.join("items").join(format!("{}.json", item.item_id));
            let bytes = serde_json::to_vec(&item)?;
            tokio::fs::write(item_path, bytes).await?;
            Ok(())
        })
    }

    fn list_mailbox_items<'a>(
        &'a self,
        box_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<StoredMailboxItem>, StorageError>> {
        Box::pin(async move {
            let box_dir = self.root.join("mailboxes").join(box_id);
            if !box_dir.join("pubkey.xwing").exists() {
                return Err(StorageError::MailboxNotFound(box_id.to_string()));
            }
            let items_dir = box_dir.join("items");
            let mut entries = tokio::fs::read_dir(items_dir).await?;
            let mut out: Vec<StoredMailboxItem> = Vec::new();
            while let Some(entry) = entries.next_entry().await? {
                if entry.path().extension().and_then(|s| s.to_str()) == Some("json") {
                    let raw = tokio::fs::read(entry.path()).await?;
                    out.push(serde_json::from_slice(&raw)?);
                }
            }
            out.sort_by(|a, b| a.created_at_unix.cmp(&b.created_at_unix));
            Ok(out)
        })
    }
}

// ============================================================================
// 3. BACKEND S3 / CLOUDFLARE R2 COMPATIBLE (SIGV4 EN RUST PURO)
// ============================================================================

pub struct S3R2BlindStorage {
    client: S3CompatibleBackupClient,
}

impl S3R2BlindStorage {
    pub fn new(config: S3CompatibleConfig) -> Result<Self, StorageError> {
        let client = S3CompatibleBackupClient::new(config)
            .map_err(|e| StorageError::Remote(e.to_string()))?;
        Ok(Self { client })
    }
}

impl BlindStorage for S3R2BlindStorage {
    fn put_share<'a>(
        &'a self,
        share_id: &'a str,
        blob: StoredShareBlob,
    ) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async move {
            let payload = serde_json::to_vec(&blob)?;
            let amz_date = format_amz_timestamp(current_unix_seconds());
            self.client
                .put_object(&format!("shares/{share_id}.json"), payload, &amz_date)
                .await
                .map_err(|e| StorageError::Remote(e.to_string()))
        })
    }

    fn get_share<'a>(
        &'a self,
        share_id: &'a str,
        now_unix: i64,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, StorageError>> {
        Box::pin(async move {
            let amz_date = format_amz_timestamp(now_unix);
            match self
                .client
                .get_object(&format!("shares/{share_id}.json"), &amz_date)
                .await
            {
                Ok(raw) => {
                    let blob: StoredShareBlob = serde_json::from_slice(&raw)?;
                    if blob.expires_at_unix <= now_unix {
                        return Ok(None);
                    }
                    Ok(Some(blob.ciphertext))
                }
                Err(_) => Ok(None),
            }
        })
    }

    fn register_mailbox<'a>(
        &'a self,
        box_id: &'a str,
        xwing_pubkey: Vec<u8>,
    ) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async move {
            let amz_date = format_amz_timestamp(current_unix_seconds());
            let key = format!("mailboxes/{box_id}/pubkey.xwing");
            if let Ok(existing) = self.client.get_object(&key, &amz_date).await {
                if existing != xwing_pubkey {
                    return Err(StorageError::MailboxAlreadyExists(box_id.to_string()));
                }
                return Ok(());
            }
            self.client
                .put_object(&key, xwing_pubkey, &amz_date)
                .await
                .map_err(|e| StorageError::Remote(e.to_string()))
        })
    }

    fn get_mailbox_pubkey<'a>(
        &'a self,
        box_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, StorageError>> {
        Box::pin(async move {
            let amz_date = format_amz_timestamp(current_unix_seconds());
            match self
                .client
                .get_object(&format!("mailboxes/{box_id}/pubkey.xwing"), &amz_date)
                .await
            {
                Ok(pk) => Ok(Some(pk)),
                Err(_) => Ok(None),
            }
        })
    }

    fn append_mailbox_item<'a>(
        &'a self,
        box_id: &'a str,
        item: StoredMailboxItem,
    ) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async move {
            if self.get_mailbox_pubkey(box_id).await?.is_none() {
                return Err(StorageError::MailboxNotFound(box_id.to_string()));
            }
            let amz_date = format_amz_timestamp(current_unix_seconds());
            let index_key = format!("mailboxes/{box_id}/items.json");
            let mut list: Vec<StoredMailboxItem> =
                match self.client.get_object(&index_key, &amz_date).await {
                    Ok(raw) => serde_json::from_slice(&raw).unwrap_or_default(),
                    Err(_) => Vec::new(),
                };
            list.push(item);
            let encoded = serde_json::to_vec(&list)?;
            self.client
                .put_object(&index_key, encoded, &amz_date)
                .await
                .map_err(|e| StorageError::Remote(e.to_string()))
        })
    }

    fn list_mailbox_items<'a>(
        &'a self,
        box_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<StoredMailboxItem>, StorageError>> {
        Box::pin(async move {
            if self.get_mailbox_pubkey(box_id).await?.is_none() {
                return Err(StorageError::MailboxNotFound(box_id.to_string()));
            }
            let amz_date = format_amz_timestamp(current_unix_seconds());
            let index_key = format!("mailboxes/{box_id}/items.json");
            match self.client.get_object(&index_key, &amz_date).await {
                Ok(raw) => Ok(serde_json::from_slice(&raw)?),
                Err(_) => Ok(Vec::new()),
            }
        })
    }
}

pub fn current_unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(0))
        .unwrap_or(0)
}

/// Convierte segundos Unix UTC a `YYYYMMDDTHHMMSSZ` en aritmética entera (sin dependencia extra).
fn format_amz_timestamp(unix_secs: i64) -> String {
    let secs = unix_secs.max(0);
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
    let sec = rem % 60;

    // Algoritmo civil_from_days de Howard Hinnant
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    if m <= 2 {
        y += 1;
    }

    format!("{y:04}{m:02}{d:02}T{hour:02}{min:02}{sec:02}Z")
}
