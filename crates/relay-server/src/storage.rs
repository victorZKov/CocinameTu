use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, UNIX_EPOCH};

use recetario_crypto::BLAKE3_HASH_BYTES;
pub use recetario_domain::relay_protocol::{current_unix_seconds, MailboxItemMeta};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::is_safe_identifier;
use crate::spaces_storage::{SpaceLimits, SpaceStorage};

/// Cuota total de disco por defecto del almacén autoalojado (`MAX_STORAGE_GB=20`, `SHARING_SPEC.md` §4).
pub const DEFAULT_MAX_STORAGE_BYTES: u64 = 20 * 1024 * 1024 * 1024;
/// Cuota por defecto del almacén en memoria (arranque sin `DATA_DIR` y tests): evita agotar la RAM del host.
pub const DEFAULT_IN_MEMORY_MAX_STORAGE_BYTES: u64 = 256 * 1024 * 1024;
/// Antigüedad a partir de la cual un fichero temporal huérfano (escritura interrumpida) se borra en la purga.
const STALE_TEMP_FILE_SECONDS: i64 = 3_600;
/// Sobres pendientes de recoger que admite un buzón a la vez.
pub const DEFAULT_MAILBOX_MAX_ITEMS: u64 = 200;
/// Bytes de sobres pendientes de recoger que admite un buzón a la vez (100 MiB).
pub const DEFAULT_MAILBOX_MAX_BYTES: u64 = 100 * 1024 * 1024;
/// Sobres por página en el listado de un buzón cuando el cliente no indica `limit`.
pub const DEFAULT_MAILBOX_PAGE_SIZE: usize = 50;
/// Máximo de sobres por página en el listado de un buzón.
pub const MAX_MAILBOX_PAGE_SIZE: usize = 100;
/// Buzones que el servidor admite registrados a la vez.
pub const DEFAULT_MAX_MAILBOXES: u64 = 10_000;
/// Segundos sin actividad tras los que se borra un buzón sin sobres pendientes (90 días, la
/// caducidad por defecto de los enlaces).
pub const DEFAULT_MAILBOX_INACTIVITY_SECONDS: i64 = 90 * 86_400;
/// Bytes aleatorios de un identificador opaco (128 bits -> 32 caracteres hexadecimales).
const OPAQUE_ID_RANDOM_BYTES: usize = 16;

/// Hash `BLAKE3` de 32 bytes de un secreto de borrado (`delete_secret` u `owner_token`).
/// El servidor nunca guarda el secreto, solo este hash.
pub type SecretHash = [u8; BLAKE3_HASH_BYTES];

/// Errores del almacenamiento ciego de blobs opacos (memoria o disco local del servidor).
#[derive(Debug, Error)]
pub enum StorageError {
    #[error("error de E/S en almacén local: {0}")]
    Io(#[from] io::Error),

    #[error("error del índice SQLite de metadatos opacos: {0}")]
    Index(#[from] rusqlite::Error),

    #[error("el buzón '{0}' ya está registrado con una clave pública X-Wing distinta")]
    MailboxAlreadyExists(String),

    #[error("el buzón '{0}' no existe")]
    MailboxNotFound(String),

    #[error(
        "cuota de almacenamiento agotada: se piden {requested_bytes} bytes con {used_bytes} de {max_bytes} bytes ocupados"
    )]
    QuotaExceeded {
        requested_bytes: u64,
        used_bytes: u64,
        max_bytes: u64,
    },

    #[error(
        "el buzón está lleno: admite {max_items} sobres y {max_bytes} bytes pendientes de recoger"
    )]
    MailboxFull { max_items: u64, max_bytes: u64 },

    #[error("el servidor ya tiene el máximo de {max_mailboxes} buzones registrados")]
    MailboxLimitReached { max_mailboxes: u64 },

    #[error("el identificador '{0}' ya existe en el almacén")]
    IdCollision(String),

    #[error("identificador no válido para el almacén: '{0}'")]
    InvalidId(String),

    #[error("no se pudieron obtener bytes aleatorios del sistema: {0}")]
    Entropy(String),

    #[error("dato ilegible en el almacén: {0}")]
    Corrupt(String),

    #[error("error de bloqueo interno: {0}")]
    Lock(String),

    #[error("la tarea de almacenamiento terminó de forma anómala: {0}")]
    Task(String),
}

/// Blob opaco de compartición `#key` con su caducidad y metadatos opcionales elegidos por el emisor.
#[derive(Debug, Clone)]
pub struct StoredShareBlob {
    pub ciphertext: Vec<u8>,
    pub expires_at_unix: i64,
    /// `BLAKE3(delete_secret)`. Sin este hash el enlace no se puede anular antes de caducar.
    pub delete_hash: Option<SecretHash>,
    /// Título en claro que el emisor aceptó mostrar en la vista previa OpenGraph (`public_hint_title`).
    pub public_hint_title: Option<String>,
}

/// Metadatos opacos de un enlace vigente (lo único que el servidor sabe de él).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareMeta {
    pub size_bytes: u64,
    pub expires_at_unix: i64,
    pub revocable: bool,
    pub public_hint_title: Option<String>,
}

/// Resultado de comprobar el secreto del organizador antes de listar o descargar sobres.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailboxAccess {
    Granted,
    /// Falta el secreto, no coincide o el buzón se registró sin su huella.
    Forbidden,
    /// El buzón no existe.
    NotFound,
}

/// Resultado de una petición de borrado autenticada con secreto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteOutcome {
    Deleted,
    NotFound,
    /// El secreto no coincide con el hash guardado, o el recurso se creó sin hash de borrado.
    Forbidden,
}

/// Sobre opaco depositado en un buzón colaborativo post-cuántico `X-Wing`.
#[derive(Debug, Clone)]
pub struct StoredMailboxItem {
    pub item_id: String,
    pub sealed_envelope: Vec<u8>,
    pub created_at_unix: i64,
    pub expires_at_unix: i64,
}

/// Una página del listado de un buzón, ordenada por `item_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailboxItemPage {
    pub items: Vec<MailboxItemMeta>,
    /// `item_id` que hay que pasar como `after` para pedir la página siguiente. `None` si no hay más.
    pub next_after: Option<String>,
}

/// Tope de sobres y de bytes pendientes de recoger en cada buzón.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MailboxLimits {
    pub max_items: u64,
    pub max_bytes: u64,
}

impl Default for MailboxLimits {
    fn default() -> Self {
        Self {
            max_items: DEFAULT_MAILBOX_MAX_ITEMS,
            max_bytes: DEFAULT_MAILBOX_MAX_BYTES,
        }
    }
}

impl MailboxLimits {
    /// `Err(MailboxFull)` si un sobre de `incoming_bytes` no cabe en un buzón que ya tiene
    /// `items` sobres y `bytes` bytes.
    fn check(self, items: u64, bytes: u64, incoming_bytes: u64) -> Result<(), StorageError> {
        if items >= self.max_items || bytes.saturating_add(incoming_bytes) > self.max_bytes {
            return Err(StorageError::MailboxFull {
                max_items: self.max_items,
                max_bytes: self.max_bytes,
            });
        }
        Ok(())
    }
}

/// Cuántos buzones admite el servidor y cuándo borra uno que nadie usa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MailboxRetention {
    /// Máximo de buzones registrados a la vez.
    pub max_mailboxes: u64,
    /// Un buzón sin sobres pendientes se borra cuando lleva estos segundos sin que nadie lo
    /// registre de nuevo ni deposite un sobre en él.
    pub inactivity_seconds: i64,
}

impl Default for MailboxRetention {
    fn default() -> Self {
        Self {
            max_mailboxes: DEFAULT_MAX_MAILBOXES,
            inactivity_seconds: DEFAULT_MAILBOX_INACTIVITY_SECONDS,
        }
    }
}

impl MailboxRetention {
    /// Instante a partir del cual una última actividad cuenta como reciente.
    fn inactivity_cutoff(self, now_unix: i64) -> i64 {
        now_unix.saturating_sub(self.inactivity_seconds)
    }
}

/// Corta `rows` (que trae como mucho `limit + 1` elementos) a una página de `limit`.
fn mailbox_page(mut rows: Vec<MailboxItemMeta>, limit: usize) -> MailboxItemPage {
    let has_more = rows.len() > limit;
    rows.truncate(limit);
    let next_after = if has_more {
        rows.last().map(|item| item.item_id.clone())
    } else {
        None
    };
    MailboxItemPage {
        items: rows,
        next_after,
    }
}

/// Los dos PDF de imprenta que genera Typst para un pedido.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PrintFileKind {
    Interior,
    Cover,
}

impl PrintFileKind {
    /// Nombre del fichero tal como aparece en la URL temporal y en disco.
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Interior => "interior.pdf",
            Self::Cover => "cover.pdf",
        }
    }

    /// Valor de `Content-Disposition` con el que se descarga este PDF.
    pub fn attachment_disposition(self) -> &'static str {
        match self {
            Self::Interior => "attachment; filename=\"interior.pdf\"",
            Self::Cover => "attachment; filename=\"cover.pdf\"",
        }
    }

    pub fn from_file_name(name: &str) -> Option<Self> {
        match name {
            "interior.pdf" => Some(Self::Interior),
            "cover.pdf" => Some(Self::Cover),
            _ => None,
        }
    }

    fn index_key(self) -> &'static str {
        match self {
            Self::Interior => "interior",
            Self::Cover => "cover",
        }
    }
}

/// Pedido de imprenta temporal: solo los hashes SHA-256 declarados de los PDF y su caducidad (72 h).
/// No contiene direcciones ni datos personales.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintOrderRecord {
    pub order_id: String,
    pub interior_sha256_hex: String,
    pub cover_sha256_hex: String,
    pub expires_at_unix: i64,
}

/// Resumen de una pasada de purga de recursos caducados.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurgeReport {
    pub shares_removed: u64,
    pub mailbox_items_removed: u64,
    /// Buzones sin sobres pendientes borrados por llevar demasiado tiempo sin actividad.
    #[serde(default)]
    pub mailboxes_removed: u64,
    pub print_orders_removed: u64,
    /// Buzones compartidos borrados 30 días después de cerrarse.
    #[serde(default)]
    pub spaces_removed: u64,
    /// Peticiones de entrada caducadas o rechazadas hace 30 días.
    #[serde(default)]
    pub space_requests_removed: u64,
    pub stale_temp_files_removed: u64,
    #[serde(default)]
    pub orphan_files_removed: u64,
    pub bytes_freed: u64,
    #[serde(default)]
    pub orphan_bytes_freed: u64,
    /// Recursos caducados cuyo fichero no se pudo borrar; se reintentan en la siguiente pasada.
    pub failed_removals: u64,
}

impl PurgeReport {
    pub fn removed_anything(&self) -> bool {
        self.shares_removed > 0
            || self.mailbox_items_removed > 0
            || self.mailboxes_removed > 0
            || self.print_orders_removed > 0
            || self.spaces_removed > 0
            || self.space_requests_removed > 0
            || self.stale_temp_files_removed > 0
            || self.orphan_files_removed > 0
    }
}

/// Resumen de ficheros heredados o con formato ajeno a la estructura actual (no se borran).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyFilesReport {
    pub file_count: u64,
    pub total_bytes: u64,
}

/// Abstracción de almacenamiento ciego (el servidor jamás conoce claves de descifrado ni texto plano).
///
/// Los métodos son síncronos porque el backend en disco usa `std::fs` y SQLite. Los manejadores HTTP
/// los ejecutan con `tokio::task::spawn_blocking` para no bloquear el runtime.
pub trait BlindStorage: Send + Sync {
    /// Guarda un blob de enlace. Si no cabe en la cuota, purga antes lo caducado; si sigue sin caber,
    /// devuelve [`StorageError::QuotaExceeded`].
    fn put_share(
        &self,
        share_id: &str,
        blob: StoredShareBlob,
        now_unix: i64,
    ) -> Result<(), StorageError>;

    /// Devuelve los bytes opacos si el enlace existe y no ha caducado.
    fn get_share(&self, share_id: &str, now_unix: i64) -> Result<Option<Vec<u8>>, StorageError>;

    /// Devuelve los metadatos opacos si el enlace existe y no ha caducado.
    fn get_share_meta(
        &self,
        share_id: &str,
        now_unix: i64,
    ) -> Result<Option<ShareMeta>, StorageError>;

    /// Borra el enlace si `BLAKE3(delete_secret)` coincide con el hash guardado al crearlo.
    fn delete_share(
        &self,
        share_id: &str,
        delete_secret: &[u8],
    ) -> Result<DeleteOutcome, StorageError>;

    /// Registra un buzón. Repetir el registro con la misma clave pública es idempotente, no cambia
    /// el `owner_token_hash` guardado la primera vez y cuenta como actividad del buzón.
    /// `Err(MailboxLimitReached)` si el servidor ya tiene el máximo de buzones.
    fn register_mailbox(
        &self,
        box_id: &str,
        xwing_pubkey: Vec<u8>,
        owner_token_hash: Option<SecretHash>,
        now_unix: i64,
    ) -> Result<(), StorageError>;

    fn get_mailbox_pubkey(&self, box_id: &str) -> Result<Option<Vec<u8>>, StorageError>;

    /// Comprueba en tiempo constante `owner_secret` contra la huella guardada al registrar el
    /// buzón. Un buzón guardado sin huella responde siempre [`MailboxAccess::Forbidden`].
    fn check_mailbox_owner(
        &self,
        box_id: &str,
        owner_secret: Option<&[u8]>,
    ) -> Result<MailboxAccess, StorageError>;

    fn append_mailbox_item(
        &self,
        box_id: &str,
        item: StoredMailboxItem,
        now_unix: i64,
    ) -> Result<(), StorageError>;

    /// Lista los metadatos de los sobres vigentes del buzón, ordenados por `item_id` (que crece
    /// con la hora de llegada). Devuelve como mucho `limit` sobres posteriores a `after`.
    /// No lee el contenido de ningún sobre.
    fn list_mailbox_items(
        &self,
        box_id: &str,
        now_unix: i64,
        after: Option<&str>,
        limit: usize,
    ) -> Result<MailboxItemPage, StorageError>;

    /// Contenido de un sobre vigente. `None` si el buzón o el sobre no existen o ha caducado.
    fn get_mailbox_item(
        &self,
        box_id: &str,
        item_id: &str,
        now_unix: i64,
    ) -> Result<Option<Vec<u8>>, StorageError>;

    /// Confirmación de recepción: borra un sobre si `BLAKE3(owner_secret)` coincide con el hash del buzón.
    fn delete_mailbox_item(
        &self,
        box_id: &str,
        item_id: &str,
        owner_secret: &[u8],
    ) -> Result<DeleteOutcome, StorageError>;

    fn register_print_order(&self, order: PrintOrderRecord) -> Result<(), StorageError>;

    fn get_print_order(
        &self,
        order_id: &str,
        now_unix: i64,
    ) -> Result<Option<PrintOrderRecord>, StorageError>;

    /// Guarda un PDF temporal del pedido. Devuelve `false` si el pedido no existe o ha caducado.
    fn put_print_file(
        &self,
        order_id: &str,
        kind: PrintFileKind,
        bytes: Vec<u8>,
        now_unix: i64,
    ) -> Result<bool, StorageError>;

    fn get_print_file(
        &self,
        order_id: &str,
        kind: PrintFileKind,
        now_unix: i64,
    ) -> Result<Option<Vec<u8>>, StorageError>;

    /// Borra todo lo caducado (`expires_at <= now_unix`): enlaces, sobres de buzón y pedidos de
    /// imprenta. Después borra los buzones sin sobres pendientes que llevan sin actividad más
    /// tiempo del configurado en [`MailboxRetention`], y lo que toca de los buzones compartidos.
    fn purge_expired(&self, now_unix: i64) -> Result<PurgeReport, StorageError>;

    /// Bytes ocupados que cuentan para la cuota.
    fn used_bytes(&self) -> Result<u64, StorageError>;

    /// Comprueba que caben `incoming_bytes` en la cuota, después de borrar lo caducado si hace falta.
    fn ensure_room(&self, incoming_bytes: u64, now_unix: i64) -> Result<(), StorageError>;

    /// Almacén de los buzones compartidos. Lo que ocupa cuenta para la cuota.
    fn spaces(&self) -> &SpaceStorage;
}

/// Genera un identificador opaco de 128 bits aleatorios en hexadecimal minúscula (32 caracteres).
/// Se usa para los enlaces en lugar de UUIDv7: los primeros caracteres de un UUIDv7 son la marca de
/// tiempo, así que todos los ficheros recientes caerían en el mismo subdirectorio `shares/ab/`.
pub fn generate_opaque_id() -> Result<String, StorageError> {
    let mut raw = [0_u8; OPAQUE_ID_RANDOM_BYTES];
    getrandom::fill(&mut raw).map_err(|e| StorageError::Entropy(e.to_string()))?;
    Ok(hex_lower(&raw))
}

pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(char::from(HEX[usize::from(b >> 4)]));
        out.push(char::from(HEX[usize::from(b & 0x0f)]));
    }
    out
}

fn mailbox_access(owner_secret: Option<&[u8]>, expected: Option<&SecretHash>) -> MailboxAccess {
    match (owner_secret, expected) {
        (Some(secret), Some(expected)) if secret_matches(secret, expected) => {
            MailboxAccess::Granted
        }
        _ => MailboxAccess::Forbidden,
    }
}

/// Compara en tiempo constante `BLAKE3(secret)` con el hash guardado.
pub(crate) fn secret_matches(secret: &[u8], expected: &SecretHash) -> bool {
    blake3::hash(secret) == blake3::Hash::from_bytes(*expected)
}

fn ensure_safe_id(id: &str) -> Result<(), StorageError> {
    if is_safe_identifier(id) {
        Ok(())
    } else {
        Err(StorageError::InvalidId(id.to_string()))
    }
}

pub(crate) fn len_u64(bytes: &[u8]) -> u64 {
    u64::try_from(bytes.len()).unwrap_or(u64::MAX)
}

pub(crate) fn count_u64(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

pub(crate) fn to_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

pub(crate) fn to_u64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

// ============================================================================
// 1. BACKEND EN MEMORIA (TESTS Y ARRANQUE SIN `DATA_DIR`)
// ============================================================================

struct MemoryMailbox {
    pubkey: Vec<u8>,
    owner_token_hash: Option<SecretHash>,
    items: Vec<StoredMailboxItem>,
    /// Último registro o depósito de un sobre.
    last_activity_at: i64,
}

struct MemoryPrintOrder {
    record: PrintOrderRecord,
    files: HashMap<PrintFileKind, Vec<u8>>,
}

#[derive(Default)]
struct MemoryInner {
    shares: HashMap<String, StoredShareBlob>,
    mailboxes: HashMap<String, MemoryMailbox>,
    print_orders: HashMap<String, MemoryPrintOrder>,
}

impl MemoryInner {
    fn used_bytes(&self) -> u64 {
        let shares: u64 = self.shares.values().map(|b| len_u64(&b.ciphertext)).sum();
        let mailboxes: u64 = self
            .mailboxes
            .values()
            .map(|m| {
                len_u64(&m.pubkey)
                    + m.items
                        .iter()
                        .map(|i| len_u64(&i.sealed_envelope))
                        .sum::<u64>()
            })
            .sum();
        let prints: u64 = self
            .print_orders
            .values()
            .map(|o| o.files.values().map(|f| len_u64(f)).sum::<u64>())
            .sum();
        shares + mailboxes + prints
    }

    fn purge_expired(&mut self, now_unix: i64, retention: MailboxRetention) -> PurgeReport {
        let mut report = PurgeReport::default();

        self.shares.retain(|_, blob| {
            if blob.expires_at_unix > now_unix {
                return true;
            }
            report.shares_removed += 1;
            report.bytes_freed += len_u64(&blob.ciphertext);
            false
        });

        for mailbox in self.mailboxes.values_mut() {
            mailbox.items.retain(|item| {
                if item.expires_at_unix > now_unix {
                    return true;
                }
                report.mailbox_items_removed += 1;
                report.bytes_freed += len_u64(&item.sealed_envelope);
                false
            });
        }

        let cutoff = retention.inactivity_cutoff(now_unix);
        self.mailboxes.retain(|_, mailbox| {
            if !mailbox.items.is_empty() || mailbox.last_activity_at > cutoff {
                return true;
            }
            report.mailboxes_removed += 1;
            report.bytes_freed += len_u64(&mailbox.pubkey);
            false
        });

        self.print_orders.retain(|_, order| {
            if order.record.expires_at_unix > now_unix {
                return true;
            }
            report.print_orders_removed += 1;
            report.bytes_freed += order.files.values().map(|f| len_u64(f)).sum::<u64>();
            false
        });

        report
    }

    fn ensure_capacity(
        &mut self,
        incoming_bytes: u64,
        space_bytes: u64,
        max_bytes: u64,
        retention: MailboxRetention,
        now_unix: i64,
    ) -> Result<(), StorageError> {
        let used_bytes = self.used_bytes().saturating_add(space_bytes);
        if used_bytes.saturating_add(incoming_bytes) <= max_bytes {
            return Ok(());
        }
        self.purge_expired(now_unix, retention);
        let used_bytes = self.used_bytes().saturating_add(space_bytes);
        if used_bytes.saturating_add(incoming_bytes) <= max_bytes {
            Ok(())
        } else {
            Err(StorageError::QuotaExceeded {
                requested_bytes: incoming_bytes,
                used_bytes,
                max_bytes,
            })
        }
    }
}

pub struct InMemoryBlindStorage {
    inner: Mutex<MemoryInner>,
    max_total_bytes: u64,
    mailbox_limits: MailboxLimits,
    mailbox_retention: MailboxRetention,
    spaces: SpaceStorage,
}

impl Default for InMemoryBlindStorage {
    fn default() -> Self {
        Self::with_max_total_bytes(DEFAULT_IN_MEMORY_MAX_STORAGE_BYTES)
    }
}

impl InMemoryBlindStorage {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_max_total_bytes(max_total_bytes: u64) -> Self {
        Self {
            inner: Mutex::new(MemoryInner::default()),
            max_total_bytes,
            mailbox_limits: MailboxLimits::default(),
            mailbox_retention: MailboxRetention::default(),
            spaces: SpaceStorage::in_memory(),
        }
    }

    /// Cambia el tope de sobres y de bytes de cada buzón.
    pub fn with_mailbox_limits(mut self, limits: MailboxLimits) -> Self {
        self.mailbox_limits = limits;
        self
    }

    /// Cambia el máximo de buzones y el tiempo sin actividad tras el que se borra un buzón vacío.
    pub fn with_mailbox_retention(mut self, retention: MailboxRetention) -> Self {
        self.mailbox_retention = retention;
        self
    }

    /// Cambia los topes de los buzones compartidos.
    pub fn with_space_limits(mut self, limits: SpaceLimits) -> Self {
        self.spaces.set_limits(limits);
        self
    }

    fn lock(&self) -> Result<MutexGuard<'_, MemoryInner>, StorageError> {
        self.inner
            .lock()
            .map_err(|e| StorageError::Lock(e.to_string()))
    }

    /// Permite a un test negativo simular un servidor comprometido que sustituye la clave pública `X-Wing`
    /// para comprobar que el cliente aborta al verificar `#blake3_256(pubkey)`.
    pub fn force_replace_mailbox_pubkey_for_test(
        &self,
        box_id: &str,
        forged_pubkey: Vec<u8>,
    ) -> Result<(), StorageError> {
        let mut guard = self.lock()?;
        match guard.mailboxes.get_mut(box_id) {
            Some(mailbox) => mailbox.pubkey = forged_pubkey,
            None => {
                guard.mailboxes.insert(
                    box_id.to_string(),
                    MemoryMailbox {
                        pubkey: forged_pubkey,
                        owner_token_hash: None,
                        items: Vec::new(),
                        // Un buzón creado por un test no caduca por inactividad.
                        last_activity_at: i64::MAX,
                    },
                );
            }
        }
        Ok(())
    }
}

impl BlindStorage for InMemoryBlindStorage {
    fn put_share(
        &self,
        share_id: &str,
        blob: StoredShareBlob,
        now_unix: i64,
    ) -> Result<(), StorageError> {
        ensure_safe_id(share_id)?;
        let mut guard = self.lock()?;
        guard.ensure_capacity(
            len_u64(&blob.ciphertext),
            self.spaces.used_bytes(),
            self.max_total_bytes,
            self.mailbox_retention,
            now_unix,
        )?;
        if guard.shares.contains_key(share_id) {
            return Err(StorageError::IdCollision(share_id.to_string()));
        }
        guard.shares.insert(share_id.to_string(), blob);
        Ok(())
    }

    fn get_share(&self, share_id: &str, now_unix: i64) -> Result<Option<Vec<u8>>, StorageError> {
        let mut guard = self.lock()?;
        if let Some(entry) = guard.shares.get(share_id) {
            if entry.expires_at_unix > now_unix {
                return Ok(Some(entry.ciphertext.clone()));
            }
            guard.shares.remove(share_id);
        }
        Ok(None)
    }

    fn get_share_meta(
        &self,
        share_id: &str,
        now_unix: i64,
    ) -> Result<Option<ShareMeta>, StorageError> {
        let guard = self.lock()?;
        Ok(guard
            .shares
            .get(share_id)
            .filter(|blob| blob.expires_at_unix > now_unix)
            .map(|blob| ShareMeta {
                size_bytes: len_u64(&blob.ciphertext),
                expires_at_unix: blob.expires_at_unix,
                revocable: blob.delete_hash.is_some(),
                public_hint_title: blob.public_hint_title.clone(),
            }))
    }

    fn delete_share(
        &self,
        share_id: &str,
        delete_secret: &[u8],
    ) -> Result<DeleteOutcome, StorageError> {
        let mut guard = self.lock()?;
        let Some(blob) = guard.shares.get(share_id) else {
            return Ok(DeleteOutcome::NotFound);
        };
        let authorized = blob
            .delete_hash
            .as_ref()
            .is_some_and(|expected| secret_matches(delete_secret, expected));
        if !authorized {
            return Ok(DeleteOutcome::Forbidden);
        }
        guard.shares.remove(share_id);
        Ok(DeleteOutcome::Deleted)
    }

    fn register_mailbox(
        &self,
        box_id: &str,
        xwing_pubkey: Vec<u8>,
        owner_token_hash: Option<SecretHash>,
        now_unix: i64,
    ) -> Result<(), StorageError> {
        ensure_safe_id(box_id)?;
        let mut guard = self.lock()?;
        if let Some(existing) = guard.mailboxes.get_mut(box_id) {
            if existing.pubkey != xwing_pubkey {
                return Err(StorageError::MailboxAlreadyExists(box_id.to_string()));
            }
            existing.last_activity_at = existing.last_activity_at.max(now_unix);
            return Ok(());
        }
        let max_mailboxes = self.mailbox_retention.max_mailboxes;
        if count_u64(guard.mailboxes.len()) >= max_mailboxes {
            guard.purge_expired(now_unix, self.mailbox_retention);
            if count_u64(guard.mailboxes.len()) >= max_mailboxes {
                return Err(StorageError::MailboxLimitReached { max_mailboxes });
            }
        }
        guard.ensure_capacity(
            len_u64(&xwing_pubkey),
            self.spaces.used_bytes(),
            self.max_total_bytes,
            self.mailbox_retention,
            now_unix,
        )?;
        guard.mailboxes.insert(
            box_id.to_string(),
            MemoryMailbox {
                pubkey: xwing_pubkey,
                owner_token_hash,
                items: Vec::new(),
                last_activity_at: now_unix,
            },
        );
        Ok(())
    }

    fn get_mailbox_pubkey(&self, box_id: &str) -> Result<Option<Vec<u8>>, StorageError> {
        let guard = self.lock()?;
        Ok(guard.mailboxes.get(box_id).map(|m| m.pubkey.clone()))
    }

    fn check_mailbox_owner(
        &self,
        box_id: &str,
        owner_secret: Option<&[u8]>,
    ) -> Result<MailboxAccess, StorageError> {
        let guard = self.lock()?;
        let Some(mailbox) = guard.mailboxes.get(box_id) else {
            return Ok(MailboxAccess::NotFound);
        };
        Ok(mailbox_access(
            owner_secret,
            mailbox.owner_token_hash.as_ref(),
        ))
    }

    fn append_mailbox_item(
        &self,
        box_id: &str,
        item: StoredMailboxItem,
        now_unix: i64,
    ) -> Result<(), StorageError> {
        ensure_safe_id(&item.item_id)?;
        let mut guard = self.lock()?;
        let Some(mailbox) = guard.mailboxes.get(box_id) else {
            return Err(StorageError::MailboxNotFound(box_id.to_string()));
        };
        let live_items = mailbox
            .items
            .iter()
            .filter(|stored| stored.expires_at_unix > now_unix);
        let (items, bytes) = live_items.fold((0_u64, 0_u64), |(items, bytes), stored| {
            (
                items + 1,
                bytes.saturating_add(len_u64(&stored.sealed_envelope)),
            )
        });
        self.mailbox_limits
            .check(items, bytes, len_u64(&item.sealed_envelope))?;
        guard.ensure_capacity(
            len_u64(&item.sealed_envelope),
            self.spaces.used_bytes(),
            self.max_total_bytes,
            self.mailbox_retention,
            now_unix,
        )?;
        match guard.mailboxes.get_mut(box_id) {
            Some(mailbox) => {
                mailbox.items.push(item);
                mailbox.last_activity_at = mailbox.last_activity_at.max(now_unix);
                Ok(())
            }
            None => Err(StorageError::MailboxNotFound(box_id.to_string())),
        }
    }

    fn list_mailbox_items(
        &self,
        box_id: &str,
        now_unix: i64,
        after: Option<&str>,
        limit: usize,
    ) -> Result<MailboxItemPage, StorageError> {
        let guard = self.lock()?;
        let Some(mailbox) = guard.mailboxes.get(box_id) else {
            return Err(StorageError::MailboxNotFound(box_id.to_string()));
        };
        let mut rows: Vec<MailboxItemMeta> = mailbox
            .items
            .iter()
            .filter(|item| item.expires_at_unix > now_unix)
            .filter(|item| after.is_none_or(|after| item.item_id.as_str() > after))
            .map(|item| MailboxItemMeta {
                item_id: item.item_id.clone(),
                size_bytes: len_u64(&item.sealed_envelope),
                created_at_unix: item.created_at_unix,
                expires_at_unix: item.expires_at_unix,
            })
            .collect();
        rows.sort_by(|a, b| a.item_id.cmp(&b.item_id));
        rows.truncate(limit.saturating_add(1));
        Ok(mailbox_page(rows, limit))
    }

    fn get_mailbox_item(
        &self,
        box_id: &str,
        item_id: &str,
        now_unix: i64,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let guard = self.lock()?;
        Ok(guard.mailboxes.get(box_id).and_then(|mailbox| {
            mailbox
                .items
                .iter()
                .find(|item| item.item_id == item_id && item.expires_at_unix > now_unix)
                .map(|item| item.sealed_envelope.clone())
        }))
    }

    fn delete_mailbox_item(
        &self,
        box_id: &str,
        item_id: &str,
        owner_secret: &[u8],
    ) -> Result<DeleteOutcome, StorageError> {
        let mut guard = self.lock()?;
        let Some(mailbox) = guard.mailboxes.get_mut(box_id) else {
            return Ok(DeleteOutcome::NotFound);
        };
        let authorized = mailbox
            .owner_token_hash
            .as_ref()
            .is_some_and(|expected| secret_matches(owner_secret, expected));
        if !authorized {
            return Ok(DeleteOutcome::Forbidden);
        }
        let before = mailbox.items.len();
        mailbox.items.retain(|item| item.item_id != item_id);
        if mailbox.items.len() == before {
            Ok(DeleteOutcome::NotFound)
        } else {
            Ok(DeleteOutcome::Deleted)
        }
    }

    fn register_print_order(&self, order: PrintOrderRecord) -> Result<(), StorageError> {
        ensure_safe_id(&order.order_id)?;
        let mut guard = self.lock()?;
        guard.print_orders.insert(
            order.order_id.clone(),
            MemoryPrintOrder {
                record: order,
                files: HashMap::new(),
            },
        );
        Ok(())
    }

    fn get_print_order(
        &self,
        order_id: &str,
        now_unix: i64,
    ) -> Result<Option<PrintOrderRecord>, StorageError> {
        let guard = self.lock()?;
        Ok(guard
            .print_orders
            .get(order_id)
            .filter(|o| o.record.expires_at_unix > now_unix)
            .map(|o| o.record.clone()))
    }

    fn put_print_file(
        &self,
        order_id: &str,
        kind: PrintFileKind,
        bytes: Vec<u8>,
        now_unix: i64,
    ) -> Result<bool, StorageError> {
        let mut guard = self.lock()?;
        let previous_bytes = match guard.print_orders.get(order_id) {
            Some(order) if order.record.expires_at_unix > now_unix => {
                order.files.get(&kind).map_or(0, |f| len_u64(f))
            }
            _ => return Ok(false),
        };
        guard.ensure_capacity(
            len_u64(&bytes).saturating_sub(previous_bytes),
            self.spaces.used_bytes(),
            self.max_total_bytes,
            self.mailbox_retention,
            now_unix,
        )?;
        match guard.print_orders.get_mut(order_id) {
            Some(order) => {
                order.files.insert(kind, bytes);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    fn get_print_file(
        &self,
        order_id: &str,
        kind: PrintFileKind,
        now_unix: i64,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let guard = self.lock()?;
        Ok(guard
            .print_orders
            .get(order_id)
            .filter(|o| o.record.expires_at_unix > now_unix)
            .and_then(|o| o.files.get(&kind).cloned()))
    }

    fn purge_expired(&self, now_unix: i64) -> Result<PurgeReport, StorageError> {
        let mut report = self.lock()?.purge_expired(now_unix, self.mailbox_retention);
        self.spaces.purge(now_unix, &mut report)?;
        Ok(report)
    }

    fn used_bytes(&self) -> Result<u64, StorageError> {
        Ok(self
            .lock()?
            .used_bytes()
            .saturating_add(self.spaces.used_bytes()))
    }

    fn ensure_room(&self, incoming_bytes: u64, now_unix: i64) -> Result<(), StorageError> {
        self.lock()?.ensure_capacity(
            incoming_bytes,
            self.spaces.used_bytes(),
            self.max_total_bytes,
            self.mailbox_retention,
            now_unix,
        )
    }

    fn spaces(&self) -> &SpaceStorage {
        &self.spaces
    }
}

// ============================================================================
// 2. BACKEND EN DISCO LOCAL DEL SERVIDOR (`DATA_DIR` + `index.sqlite`)
// ============================================================================

const INDEX_SCHEMA_SQL: &str = "
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;

CREATE TABLE IF NOT EXISTS shares (
    id          TEXT PRIMARY KEY,
    size_bytes  INTEGER NOT NULL,
    created_at  INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL,
    delete_hash BLOB,
    og_title    TEXT
);
CREATE INDEX IF NOT EXISTS idx_shares_expires_at ON shares (expires_at);

CREATE TABLE IF NOT EXISTS mailboxes (
    box_id           TEXT PRIMARY KEY,
    pubkey_bytes     INTEGER NOT NULL,
    created_at       INTEGER NOT NULL,
    owner_token_hash BLOB,
    last_activity_at INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS mailbox_items (
    box_id      TEXT NOT NULL,
    item_id     TEXT NOT NULL,
    size_bytes  INTEGER NOT NULL,
    created_at  INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL,
    PRIMARY KEY (box_id, item_id)
);
CREATE INDEX IF NOT EXISTS idx_mailbox_items_expires_at ON mailbox_items (expires_at);

CREATE TABLE IF NOT EXISTS print_orders (
    order_id        TEXT PRIMARY KEY,
    interior_sha256 TEXT NOT NULL,
    cover_sha256    TEXT NOT NULL,
    created_at      INTEGER NOT NULL,
    expires_at      INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_print_orders_expires_at ON print_orders (expires_at);

CREATE TABLE IF NOT EXISTS print_files (
    order_id    TEXT NOT NULL,
    kind        TEXT NOT NULL,
    size_bytes  INTEGER NOT NULL,
    PRIMARY KEY (order_id, kind)
);
";

/// Índice sobre la última actividad de los buzones. Va aparte de [`INDEX_SCHEMA_SQL`] porque en
/// un índice creado antes de existir la columna hay que añadirla primero.
const MAILBOX_ACTIVITY_INDEX_SQL: &str = "
CREATE INDEX IF NOT EXISTS idx_mailboxes_last_activity_at ON mailboxes (last_activity_at);
";

/// Añade `mailboxes.last_activity_at` a un índice creado antes de que existiera la columna.
/// Los buzones que ya había reciben como última actividad el momento de la migración, de modo
/// que ninguno se borra por inactividad justo después de actualizar el servidor.
fn migrate_mailbox_activity_column(conn: &Connection) -> Result<(), StorageError> {
    let has_column: bool = conn.query_row(
        "SELECT EXISTS (
             SELECT 1 FROM pragma_table_info('mailboxes') WHERE name = 'last_activity_at'
         )",
        [],
        |row| row.get(0),
    )?;
    if has_column {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(
        "ALTER TABLE mailboxes ADD COLUMN last_activity_at INTEGER NOT NULL DEFAULT 0;
         UPDATE mailboxes SET last_activity_at = CAST(strftime('%s', 'now') AS INTEGER);",
    )?;
    tx.commit()?;
    Ok(())
}

/// Da una última actividad a los buzones que tienen la columna a 0.
///
/// Ocurre cuando un servidor anterior a `last_activity_at` registra buzones sobre un índice ya
/// migrado (por ejemplo, al volver a la versión anterior y actualizar después): su `INSERT` no
/// nombra la columna y queda el valor por defecto. Sin esta corrección la purga los borraría
/// como si llevaran sin actividad desde 1970. Reciben su fecha de registro.
fn backfill_mailbox_activity(conn: &Connection) -> Result<(), StorageError> {
    conn.execute(
        "UPDATE mailboxes SET last_activity_at = created_at WHERE last_activity_at < created_at",
        [],
    )?;
    Ok(())
}

/// Almacén autoalojado en el disco local del servidor (`SHARING_SPEC.md` §4):
///
/// ```text
/// DATA_DIR/
/// ├── index.sqlite              # solo metadatos opacos: id, tamaño, expires_at, delete_hash, og_title
/// ├── shares/ab/ab83f9….bin     # blobs de enlaces, repartidos por los 2 primeros caracteres del id
/// ├── mailboxes/{box_id}/
/// │   ├── pubkey.bin            # clave pública X-Wing (1.216 bytes)
/// │   └── items/{item_id}.bin   # sobres cifrados pendientes de recoger
/// ├── print/{order_id}/         # interior.pdf y cover.pdf temporales (72 h)
/// ├── spaces.sqlite             # buzones compartidos: apuntes y cabeceras firmados, peticiones
/// └── spaces/ab/ab83f9….bin     # recetas cifradas de los buzones compartidos
/// ```
///
/// Cada fichero se escribe en un temporal del mismo directorio, se sincroniza a disco y se renombra,
/// de modo que un lector nunca ve un fichero a medias. El `Mutex` del índice serializa las escrituras,
/// así que la comprobación de cuota y la inserción no compiten entre sí.
pub struct FilesystemBlindStorage {
    root: PathBuf,
    index: Mutex<Connection>,
    max_total_bytes: u64,
    mailbox_limits: MailboxLimits,
    mailbox_retention: MailboxRetention,
    spaces: SpaceStorage,
}

impl FilesystemBlindStorage {
    /// Abre (o crea) el almacén en `root` con la cuota por defecto de 20 GiB.
    pub fn new(root: impl AsRef<Path>) -> Result<Self, StorageError> {
        Self::with_max_total_bytes(root, DEFAULT_MAX_STORAGE_BYTES)
    }

    /// Abre (o crea) el almacén en `root` con una cuota total explícita en bytes.
    pub fn with_max_total_bytes(
        root: impl AsRef<Path>,
        max_total_bytes: u64,
    ) -> Result<Self, StorageError> {
        let base = root.as_ref().to_path_buf();
        fs::create_dir_all(base.join("shares"))?;
        fs::create_dir_all(base.join("mailboxes"))?;
        fs::create_dir_all(base.join("print"))?;

        let conn = Connection::open(base.join("index.sqlite"))?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute_batch(INDEX_SCHEMA_SQL)?;
        migrate_mailbox_activity_column(&conn)?;
        backfill_mailbox_activity(&conn)?;
        conn.execute_batch(MAILBOX_ACTIVITY_INDEX_SQL)?;

        let spaces = SpaceStorage::on_disk(&base)?;
        let store = Self {
            root: base,
            index: Mutex::new(conn),
            max_total_bytes,
            mailbox_limits: MailboxLimits::default(),
            mailbox_retention: MailboxRetention::default(),
            spaces,
        };
        let legacy = store.scan_legacy_files();
        if legacy.file_count > 0 {
            eprintln!(
                "Aviso: se detectaron {} ficheros con formato anterior o no reconocido en {} ({} bytes); no se borran automáticamente.",
                legacy.file_count,
                store.root.display(),
                legacy.total_bytes
            );
        }
        Ok(store)
    }

    /// Recorre el almacén local y contabiliza los ficheros cuya ruta o extensión no coincide con
    /// el esquema actual (por ejemplo `shares/{id}.json` anterior a la Fase 7). Nunca borra nada.
    pub fn scan_legacy_files(&self) -> LegacyFilesReport {
        let mut report = LegacyFilesReport::default();
        scan_legacy_shares(&self.root.join("shares"), &mut report);
        scan_legacy_mailboxes(&self.root.join("mailboxes"), &mut report);
        scan_legacy_print(&self.root.join("print"), &mut report);
        report
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn max_total_bytes(&self) -> u64 {
        self.max_total_bytes
    }

    pub fn index_path(&self) -> PathBuf {
        self.root.join("index.sqlite")
    }

    /// Ruta en disco del blob de un enlace: `shares/<2 primeros caracteres>/<id>.bin`.
    pub fn share_blob_path(&self, share_id: &str) -> PathBuf {
        let shard = share_id.get(..2).unwrap_or(share_id);
        self.root
            .join("shares")
            .join(shard)
            .join(format!("{share_id}.bin"))
    }

    fn mailbox_dir(&self, box_id: &str) -> PathBuf {
        self.root.join("mailboxes").join(box_id)
    }

    fn mailbox_pubkey_path(&self, box_id: &str) -> PathBuf {
        self.mailbox_dir(box_id).join("pubkey.bin")
    }

    fn mailbox_item_path(&self, box_id: &str, item_id: &str) -> PathBuf {
        self.mailbox_dir(box_id)
            .join("items")
            .join(format!("{item_id}.bin"))
    }

    fn print_order_dir(&self, order_id: &str) -> PathBuf {
        self.root.join("print").join(order_id)
    }

    fn print_file_path(&self, order_id: &str, kind: PrintFileKind) -> PathBuf {
        self.print_order_dir(order_id).join(kind.file_name())
    }

    /// Cambia el tope de sobres y de bytes de cada buzón.
    pub fn with_mailbox_limits(mut self, limits: MailboxLimits) -> Self {
        self.mailbox_limits = limits;
        self
    }

    /// Cambia el máximo de buzones y el tiempo sin actividad tras el que se borra un buzón vacío.
    pub fn with_mailbox_retention(mut self, retention: MailboxRetention) -> Self {
        self.mailbox_retention = retention;
        self
    }

    /// Cambia los topes de los buzones compartidos.
    pub fn with_space_limits(mut self, limits: SpaceLimits) -> Self {
        self.spaces.set_limits(limits);
        self
    }

    fn lock_index(&self) -> Result<MutexGuard<'_, Connection>, StorageError> {
        self.index
            .lock()
            .map_err(|e| StorageError::Lock(e.to_string()))
    }

    fn used_bytes_locked(&self, conn: &Connection) -> Result<u64, StorageError> {
        let total: i64 = conn.query_row(
            "SELECT
                (SELECT COALESCE(SUM(size_bytes), 0) FROM shares)
              + (SELECT COALESCE(SUM(size_bytes), 0) FROM mailbox_items)
              + (SELECT COALESCE(SUM(size_bytes), 0) FROM print_files)
              + (SELECT COALESCE(SUM(pubkey_bytes), 0) FROM mailboxes)",
            [],
            |row| row.get(0),
        )?;
        Ok(to_u64(total).saturating_add(self.spaces.used_bytes()))
    }

    /// `true` si el índice tiene alguna fila caducada o algún buzón vacío sin actividad reciente.
    /// Se resuelve con los índices de `expires_at` y de `last_activity_at`: no recorre
    /// directorios.
    fn has_expired_rows_locked(
        &self,
        conn: &Connection,
        now_unix: i64,
    ) -> Result<bool, StorageError> {
        let found: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM shares WHERE expires_at <= ?1)
                 OR EXISTS (SELECT 1 FROM mailbox_items WHERE expires_at <= ?1)
                 OR EXISTS (SELECT 1 FROM print_orders WHERE expires_at <= ?1)
                 OR EXISTS (
                     SELECT 1 FROM mailboxes AS m
                     WHERE m.last_activity_at <= ?2
                       AND NOT EXISTS (SELECT 1 FROM mailbox_items AS i WHERE i.box_id = m.box_id)
                 )",
            params![now_unix, self.mailbox_retention.inactivity_cutoff(now_unix)],
            |row| row.get(0),
        )?;
        Ok(found)
    }

    fn mailbox_count_locked(conn: &Connection) -> Result<u64, StorageError> {
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM mailboxes", [], |row| row.get(0))?;
        Ok(to_u64(count))
    }

    /// Comprueba que caben `incoming_bytes`. Si no caben y el índice tiene algo caducado, lo
    /// borra y vuelve a comprobar.
    ///
    /// Aquí no se recorren los directorios del almacén (temporales abandonados y ficheros sin
    /// fila): con la cuota llena, cada subida rechazada repetiría ese recorrido con el índice
    /// bloqueado y las descargas esperarían. Ese recorrido lo hace [`BlindStorage::purge_expired`]
    /// al arrancar y en la tarea periódica.
    fn ensure_capacity(
        &self,
        conn: &Connection,
        incoming_bytes: u64,
        now_unix: i64,
    ) -> Result<(), StorageError> {
        let mut used_bytes = self.used_bytes_locked(conn)?;
        if used_bytes.saturating_add(incoming_bytes) <= self.max_total_bytes {
            return Ok(());
        }
        if self.has_expired_rows_locked(conn, now_unix)? {
            self.purge_expired_rows_locked(conn, now_unix)?;
            used_bytes = self.used_bytes_locked(conn)?;
            if used_bytes.saturating_add(incoming_bytes) <= self.max_total_bytes {
                return Ok(());
            }
        }
        Err(StorageError::QuotaExceeded {
            requested_bytes: incoming_bytes,
            used_bytes,
            max_bytes: self.max_total_bytes,
        })
    }

    fn mailbox_exists(conn: &Connection, box_id: &str) -> Result<bool, StorageError> {
        Ok(conn
            .query_row(
                "SELECT 1 FROM mailboxes WHERE box_id = ?1",
                [box_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Borra lo que el índice da por caducado: las filas y sus ficheros. No recorre directorios.
    fn purge_expired_rows_locked(
        &self,
        conn: &Connection,
        now_unix: i64,
    ) -> Result<PurgeReport, StorageError> {
        let mut report = PurgeReport::default();

        let expired_shares: Vec<(String, i64)> = {
            let mut stmt =
                conn.prepare("SELECT id, size_bytes FROM shares WHERE expires_at <= ?1")?;
            let rows = stmt.query_map([now_unix], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        for (share_id, size_bytes) in expired_shares {
            if remove_file_if_exists(&self.share_blob_path(&share_id)).is_ok() {
                conn.execute("DELETE FROM shares WHERE id = ?1", [&share_id])?;
                report.shares_removed += 1;
                report.bytes_freed += to_u64(size_bytes);
            } else {
                report.failed_removals += 1;
            }
        }

        let expired_items: Vec<(String, String, i64)> = {
            let mut stmt = conn.prepare(
                "SELECT box_id, item_id, size_bytes FROM mailbox_items WHERE expires_at <= ?1",
            )?;
            let rows = stmt.query_map([now_unix], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;
            rows.collect::<Result<_, _>>()?
        };
        for (box_id, item_id, size_bytes) in expired_items {
            if remove_file_if_exists(&self.mailbox_item_path(&box_id, &item_id)).is_ok() {
                conn.execute(
                    "DELETE FROM mailbox_items WHERE box_id = ?1 AND item_id = ?2",
                    params![box_id, item_id],
                )?;
                report.mailbox_items_removed += 1;
                report.bytes_freed += to_u64(size_bytes);
            } else {
                report.failed_removals += 1;
            }
        }

        let expired_orders: Vec<String> = {
            let mut stmt =
                conn.prepare("SELECT order_id FROM print_orders WHERE expires_at <= ?1")?;
            let rows = stmt.query_map([now_unix], |row| row.get(0))?;
            rows.collect::<Result<_, _>>()?
        };
        for order_id in expired_orders {
            if remove_dir_if_exists(&self.print_order_dir(&order_id)).is_ok() {
                let freed: i64 = conn.query_row(
                    "SELECT COALESCE(SUM(size_bytes), 0) FROM print_files WHERE order_id = ?1",
                    [&order_id],
                    |row| row.get(0),
                )?;
                conn.execute("DELETE FROM print_files WHERE order_id = ?1", [&order_id])?;
                conn.execute("DELETE FROM print_orders WHERE order_id = ?1", [&order_id])?;
                report.print_orders_removed += 1;
                report.bytes_freed += to_u64(freed);
            } else {
                report.failed_removals += 1;
            }
        }

        // Después de borrar los sobres caducados: un buzón que solo tenía sobres caducados
        // cuenta ya como vacío.
        let inactive_mailboxes: Vec<(String, i64)> = {
            let mut stmt = conn.prepare(
                "SELECT m.box_id, m.pubkey_bytes FROM mailboxes AS m
                 WHERE m.last_activity_at <= ?1
                   AND NOT EXISTS (SELECT 1 FROM mailbox_items AS i WHERE i.box_id = m.box_id)",
            )?;
            let cutoff = self.mailbox_retention.inactivity_cutoff(now_unix);
            let rows = stmt.query_map([cutoff], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        for (box_id, pubkey_bytes) in inactive_mailboxes {
            if remove_dir_if_exists(&self.mailbox_dir(&box_id)).is_ok() {
                conn.execute("DELETE FROM mailboxes WHERE box_id = ?1", [&box_id])?;
                report.mailboxes_removed += 1;
                report.bytes_freed += to_u64(pubkey_bytes);
            } else {
                report.failed_removals += 1;
            }
        }

        Ok(report)
    }

    /// Recorre los directorios del almacén y borra los temporales que dejó una escritura
    /// interrumpida hace más de [`STALE_TEMP_FILE_SECONDS`].
    fn sweep_stale_temp_files_in_tree(&self, now_unix: i64, report: &mut PurgeReport) {
        for top_level in ["shares", "mailboxes", "print"] {
            sweep_stale_temp_files(
                &self.root.join(top_level),
                3,
                now_unix,
                &mut report.stale_temp_files_removed,
            );
        }
    }

    /// Concilia disco e índice borrando `.bin` y `.pdf` huérfanos (sin fila en `index.sqlite`)
    /// cuya antigüedad supere [`STALE_TEMP_FILE_SECONDS`]. Debe llamarse con `conn` bloqueado.
    fn reconcile_orphan_blobs_locked(
        &self,
        conn: &Connection,
        now_unix: i64,
        report: &mut PurgeReport,
    ) -> Result<(), StorageError> {
        self.reconcile_orphan_shares_locked(conn, now_unix, report)?;
        self.reconcile_orphan_mailbox_items_locked(conn, now_unix, report)?;
        self.reconcile_orphan_print_files_locked(conn, now_unix, report)?;
        Ok(())
    }

    fn reconcile_orphan_shares_locked(
        &self,
        conn: &Connection,
        now_unix: i64,
        report: &mut PurgeReport,
    ) -> Result<(), StorageError> {
        let Ok(shards) = fs::read_dir(self.root.join("shares")) else {
            return Ok(());
        };
        for shard_entry in shards.flatten() {
            let Ok(ft) = shard_entry.file_type() else {
                continue;
            };
            if !ft.is_dir() {
                continue;
            }
            let shard_name = shard_entry.file_name();
            let shard_name = shard_name.to_string_lossy();
            let Ok(files) = fs::read_dir(shard_entry.path()) else {
                continue;
            };
            for file_entry in files.flatten() {
                let Ok(file_ft) = file_entry.file_type() else {
                    continue;
                };
                if !file_ft.is_file() {
                    continue;
                }
                let file_name = file_entry.file_name();
                let file_name = file_name.to_string_lossy();
                if is_temp_file_name(&file_name) {
                    continue;
                }
                let Some(share_id) = file_name.strip_suffix(".bin") else {
                    continue;
                };
                let indexed = is_safe_identifier(share_id)
                    && share_id.get(..2) == Some(shard_name.as_ref())
                    && conn
                        .query_row("SELECT 1 FROM shares WHERE id = ?1", [share_id], |_| Ok(()))
                        .optional()?
                        .is_some();
                if !indexed {
                    try_remove_stale_orphan(&file_entry.path(), now_unix, report);
                }
            }
        }
        Ok(())
    }

    fn reconcile_orphan_mailbox_items_locked(
        &self,
        conn: &Connection,
        now_unix: i64,
        report: &mut PurgeReport,
    ) -> Result<(), StorageError> {
        let Ok(mailboxes) = fs::read_dir(self.root.join("mailboxes")) else {
            return Ok(());
        };
        for box_entry in mailboxes.flatten() {
            let Ok(ft) = box_entry.file_type() else {
                continue;
            };
            if !ft.is_dir() {
                continue;
            }
            let box_id = box_entry.file_name();
            let box_id = box_id.to_string_lossy();
            let Ok(items) = fs::read_dir(box_entry.path().join("items")) else {
                continue;
            };
            for item_entry in items.flatten() {
                let Ok(item_ft) = item_entry.file_type() else {
                    continue;
                };
                if !item_ft.is_file() {
                    continue;
                }
                let file_name = item_entry.file_name();
                let file_name = file_name.to_string_lossy();
                if is_temp_file_name(&file_name) {
                    continue;
                }
                let Some(item_id) = file_name.strip_suffix(".bin") else {
                    continue;
                };
                let indexed = is_safe_identifier(&box_id)
                    && is_safe_identifier(item_id)
                    && conn
                        .query_row(
                            "SELECT 1 FROM mailbox_items WHERE box_id = ?1 AND item_id = ?2",
                            params![box_id.as_ref(), item_id],
                            |_| Ok(()),
                        )
                        .optional()?
                        .is_some();
                if !indexed {
                    try_remove_stale_orphan(&item_entry.path(), now_unix, report);
                }
            }
        }
        Ok(())
    }

    fn reconcile_orphan_print_files_locked(
        &self,
        conn: &Connection,
        now_unix: i64,
        report: &mut PurgeReport,
    ) -> Result<(), StorageError> {
        let Ok(orders) = fs::read_dir(self.root.join("print")) else {
            return Ok(());
        };
        for order_entry in orders.flatten() {
            let Ok(ft) = order_entry.file_type() else {
                continue;
            };
            if !ft.is_dir() {
                continue;
            }
            let order_id = order_entry.file_name();
            let order_id = order_id.to_string_lossy();
            let Ok(files) = fs::read_dir(order_entry.path()) else {
                continue;
            };
            for file_entry in files.flatten() {
                let Ok(file_ft) = file_entry.file_type() else {
                    continue;
                };
                if !file_ft.is_file() {
                    continue;
                }
                let file_name = file_entry.file_name();
                let file_name = file_name.to_string_lossy();
                if is_temp_file_name(&file_name) || !file_name.ends_with(".pdf") {
                    continue;
                }
                let indexed = is_safe_identifier(&order_id)
                    && PrintFileKind::from_file_name(&file_name).is_some_and(|kind| {
                        conn.query_row(
                            "SELECT 1 FROM print_files WHERE order_id = ?1 AND kind = ?2",
                            params![order_id.as_ref(), kind.index_key()],
                            |_| Ok(()),
                        )
                        .optional()
                        .ok()
                        .flatten()
                        .is_some()
                    });
                if !indexed {
                    try_remove_stale_orphan(&file_entry.path(), now_unix, report);
                }
            }
        }
        Ok(())
    }
}

impl BlindStorage for FilesystemBlindStorage {
    fn put_share(
        &self,
        share_id: &str,
        blob: StoredShareBlob,
        now_unix: i64,
    ) -> Result<(), StorageError> {
        ensure_safe_id(share_id)?;
        let size_bytes = len_u64(&blob.ciphertext);
        let conn = self.lock_index()?;
        self.ensure_capacity(&conn, size_bytes, now_unix)?;

        let already_exists = conn
            .query_row("SELECT 1 FROM shares WHERE id = ?1", [share_id], |_| Ok(()))
            .optional()?
            .is_some();
        if already_exists {
            return Err(StorageError::IdCollision(share_id.to_string()));
        }

        let path = self.share_blob_path(share_id);
        write_atomic(&path, &blob.ciphertext)?;

        let inserted = conn.execute(
            "INSERT INTO shares (id, size_bytes, created_at, expires_at, delete_hash, og_title)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                share_id,
                to_i64(size_bytes),
                now_unix,
                blob.expires_at_unix,
                blob.delete_hash.as_ref().map(|h| h.as_slice()),
                blob.public_hint_title,
            ],
        );
        if let Err(err) = inserted {
            let _ = fs::remove_file(&path);
            return Err(err.into());
        }
        Ok(())
    }

    fn get_share(&self, share_id: &str, now_unix: i64) -> Result<Option<Vec<u8>>, StorageError> {
        if !is_safe_identifier(share_id) {
            return Ok(None);
        }
        let conn = self.lock_index()?;
        let expires_at: Option<i64> = conn
            .query_row(
                "SELECT expires_at FROM shares WHERE id = ?1",
                [share_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(expires_at) = expires_at else {
            return Ok(None);
        };

        let path = self.share_blob_path(share_id);
        if expires_at <= now_unix {
            if remove_file_if_exists(&path).is_ok() {
                conn.execute("DELETE FROM shares WHERE id = ?1", [share_id])?;
            }
            return Ok(None);
        }

        match fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                // La fila apunta a un fichero que ya no existe: se retira del índice para que la
                // cuota no cuente bytes que no están en disco.
                conn.execute("DELETE FROM shares WHERE id = ?1", [share_id])?;
                Ok(None)
            }
            Err(err) => Err(err.into()),
        }
    }

    fn get_share_meta(
        &self,
        share_id: &str,
        now_unix: i64,
    ) -> Result<Option<ShareMeta>, StorageError> {
        if !is_safe_identifier(share_id) {
            return Ok(None);
        }
        let conn = self.lock_index()?;
        let meta = conn
            .query_row(
                "SELECT size_bytes, expires_at, delete_hash IS NOT NULL, og_title
                 FROM shares WHERE id = ?1 AND expires_at > ?2",
                params![share_id, now_unix],
                |row| {
                    Ok(ShareMeta {
                        size_bytes: to_u64(row.get::<_, i64>(0)?),
                        expires_at_unix: row.get(1)?,
                        revocable: row.get(2)?,
                        public_hint_title: row.get(3)?,
                    })
                },
            )
            .optional()?;
        Ok(meta)
    }

    fn delete_share(
        &self,
        share_id: &str,
        delete_secret: &[u8],
    ) -> Result<DeleteOutcome, StorageError> {
        if !is_safe_identifier(share_id) {
            return Ok(DeleteOutcome::NotFound);
        }
        let conn = self.lock_index()?;
        let stored_hash: Option<Option<Vec<u8>>> = conn
            .query_row(
                "SELECT delete_hash FROM shares WHERE id = ?1",
                [share_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(stored_hash) = stored_hash else {
            return Ok(DeleteOutcome::NotFound);
        };
        let authorized = stored_hash
            .as_deref()
            .and_then(|raw| SecretHash::try_from(raw).ok())
            .is_some_and(|expected| secret_matches(delete_secret, &expected));
        if !authorized {
            return Ok(DeleteOutcome::Forbidden);
        }

        remove_file_if_exists(&self.share_blob_path(share_id))?;
        conn.execute("DELETE FROM shares WHERE id = ?1", [share_id])?;
        Ok(DeleteOutcome::Deleted)
    }

    fn register_mailbox(
        &self,
        box_id: &str,
        xwing_pubkey: Vec<u8>,
        owner_token_hash: Option<SecretHash>,
        now_unix: i64,
    ) -> Result<(), StorageError> {
        ensure_safe_id(box_id)?;
        let conn = self.lock_index()?;
        let pubkey_path = self.mailbox_pubkey_path(box_id);

        if Self::mailbox_exists(&conn, box_id)? {
            let existing = fs::read(&pubkey_path)?;
            if existing != xwing_pubkey {
                return Err(StorageError::MailboxAlreadyExists(box_id.to_string()));
            }
            conn.execute(
                "UPDATE mailboxes SET last_activity_at = MAX(last_activity_at, ?2)
                 WHERE box_id = ?1",
                params![box_id, now_unix],
            )?;
            return Ok(());
        }

        let max_mailboxes = self.mailbox_retention.max_mailboxes;
        if Self::mailbox_count_locked(&conn)? >= max_mailboxes {
            if self.has_expired_rows_locked(&conn, now_unix)? {
                self.purge_expired_rows_locked(&conn, now_unix)?;
            }
            if Self::mailbox_count_locked(&conn)? >= max_mailboxes {
                return Err(StorageError::MailboxLimitReached { max_mailboxes });
            }
        }

        self.ensure_capacity(&conn, len_u64(&xwing_pubkey), now_unix)?;
        fs::create_dir_all(self.mailbox_dir(box_id).join("items"))?;
        write_atomic(&pubkey_path, &xwing_pubkey)?;
        conn.execute(
            "INSERT INTO mailboxes
                 (box_id, pubkey_bytes, created_at, owner_token_hash, last_activity_at)
             VALUES (?1, ?2, ?3, ?4, ?3)",
            params![
                box_id,
                to_i64(len_u64(&xwing_pubkey)),
                now_unix,
                owner_token_hash.as_ref().map(|h| h.as_slice()),
            ],
        )?;
        Ok(())
    }

    fn get_mailbox_pubkey(&self, box_id: &str) -> Result<Option<Vec<u8>>, StorageError> {
        if !is_safe_identifier(box_id) {
            return Ok(None);
        }
        let conn = self.lock_index()?;
        if !Self::mailbox_exists(&conn, box_id)? {
            return Ok(None);
        }
        match fs::read(self.mailbox_pubkey_path(box_id)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    fn check_mailbox_owner(
        &self,
        box_id: &str,
        owner_secret: Option<&[u8]>,
    ) -> Result<MailboxAccess, StorageError> {
        if !is_safe_identifier(box_id) {
            return Ok(MailboxAccess::NotFound);
        }
        let conn = self.lock_index()?;
        let owner_hash: Option<Option<Vec<u8>>> = conn
            .query_row(
                "SELECT owner_token_hash FROM mailboxes WHERE box_id = ?1",
                [box_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(owner_hash) = owner_hash else {
            return Ok(MailboxAccess::NotFound);
        };
        let expected = owner_hash
            .as_deref()
            .and_then(|raw| SecretHash::try_from(raw).ok());
        Ok(mailbox_access(owner_secret, expected.as_ref()))
    }

    fn append_mailbox_item(
        &self,
        box_id: &str,
        item: StoredMailboxItem,
        now_unix: i64,
    ) -> Result<(), StorageError> {
        ensure_safe_id(box_id)?;
        ensure_safe_id(&item.item_id)?;
        let size_bytes = len_u64(&item.sealed_envelope);
        let conn = self.lock_index()?;
        if !Self::mailbox_exists(&conn, box_id)? {
            return Err(StorageError::MailboxNotFound(box_id.to_string()));
        }
        let (items, bytes): (i64, i64) = conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(size_bytes), 0) FROM mailbox_items
             WHERE box_id = ?1 AND expires_at > ?2",
            params![box_id, now_unix],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        self.mailbox_limits
            .check(to_u64(items), to_u64(bytes), size_bytes)?;
        self.ensure_capacity(&conn, size_bytes, now_unix)?;

        let path = self.mailbox_item_path(box_id, &item.item_id);
        write_atomic(&path, &item.sealed_envelope)?;
        let inserted = conn.execute(
            "INSERT INTO mailbox_items (box_id, item_id, size_bytes, created_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                box_id,
                item.item_id,
                to_i64(size_bytes),
                item.created_at_unix,
                item.expires_at_unix,
            ],
        );
        if let Err(err) = inserted {
            let _ = fs::remove_file(&path);
            return Err(err.into());
        }
        conn.execute(
            "UPDATE mailboxes SET last_activity_at = MAX(last_activity_at, ?2) WHERE box_id = ?1",
            params![box_id, now_unix],
        )?;
        Ok(())
    }

    fn list_mailbox_items(
        &self,
        box_id: &str,
        now_unix: i64,
        after: Option<&str>,
        limit: usize,
    ) -> Result<MailboxItemPage, StorageError> {
        if !is_safe_identifier(box_id) {
            return Err(StorageError::MailboxNotFound(box_id.to_string()));
        }
        let conn = self.lock_index()?;
        if !Self::mailbox_exists(&conn, box_id)? {
            return Err(StorageError::MailboxNotFound(box_id.to_string()));
        }

        // Una fila de más indica si queda otra página. El orden por `item_id` usa la clave
        // primaria `(box_id, item_id)` y no depende de que el sobre de `after` siga existiendo.
        let fetch = i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX);
        let mut stmt = conn.prepare(
            "SELECT item_id, size_bytes, created_at, expires_at FROM mailbox_items
             WHERE box_id = ?1 AND expires_at > ?2 AND item_id > ?3
             ORDER BY item_id ASC
             LIMIT ?4",
        )?;
        let mapped = stmt.query_map(
            params![box_id, now_unix, after.unwrap_or(""), fetch],
            |row| {
                Ok(MailboxItemMeta {
                    item_id: row.get(0)?,
                    size_bytes: to_u64(row.get(1)?),
                    created_at_unix: row.get(2)?,
                    expires_at_unix: row.get(3)?,
                })
            },
        )?;
        let rows: Vec<MailboxItemMeta> = mapped.collect::<Result<_, _>>()?;
        Ok(mailbox_page(rows, limit))
    }

    fn get_mailbox_item(
        &self,
        box_id: &str,
        item_id: &str,
        now_unix: i64,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        if !is_safe_identifier(box_id) || !is_safe_identifier(item_id) {
            return Ok(None);
        }
        // El índice se suelta antes de leer el fichero: la lectura de un sobre de hasta 5 MiB
        // no retiene las demás operaciones del almacén.
        let is_live = {
            let conn = self.lock_index()?;
            conn.query_row(
                "SELECT 1 FROM mailbox_items
                 WHERE box_id = ?1 AND item_id = ?2 AND expires_at > ?3",
                params![box_id, item_id, now_unix],
                |_| Ok(()),
            )
            .optional()?
            .is_some()
        };
        if !is_live {
            return Ok(None);
        }
        match fs::read(self.mailbox_item_path(box_id, item_id)) {
            Ok(sealed_envelope) => Ok(Some(sealed_envelope)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    fn delete_mailbox_item(
        &self,
        box_id: &str,
        item_id: &str,
        owner_secret: &[u8],
    ) -> Result<DeleteOutcome, StorageError> {
        if !is_safe_identifier(box_id) || !is_safe_identifier(item_id) {
            return Ok(DeleteOutcome::NotFound);
        }
        let conn = self.lock_index()?;
        let owner_hash: Option<Option<Vec<u8>>> = conn
            .query_row(
                "SELECT owner_token_hash FROM mailboxes WHERE box_id = ?1",
                [box_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(owner_hash) = owner_hash else {
            return Ok(DeleteOutcome::NotFound);
        };
        let authorized = owner_hash
            .as_deref()
            .and_then(|raw| SecretHash::try_from(raw).ok())
            .is_some_and(|expected| secret_matches(owner_secret, &expected));
        if !authorized {
            return Ok(DeleteOutcome::Forbidden);
        }

        let item_exists = conn
            .query_row(
                "SELECT 1 FROM mailbox_items WHERE box_id = ?1 AND item_id = ?2",
                params![box_id, item_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !item_exists {
            return Ok(DeleteOutcome::NotFound);
        }

        remove_file_if_exists(&self.mailbox_item_path(box_id, item_id))?;
        conn.execute(
            "DELETE FROM mailbox_items WHERE box_id = ?1 AND item_id = ?2",
            params![box_id, item_id],
        )?;
        Ok(DeleteOutcome::Deleted)
    }

    fn register_print_order(&self, order: PrintOrderRecord) -> Result<(), StorageError> {
        ensure_safe_id(&order.order_id)?;
        let conn = self.lock_index()?;
        conn.execute(
            "INSERT OR REPLACE INTO print_orders
                 (order_id, interior_sha256, cover_sha256, created_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                order.order_id,
                order.interior_sha256_hex,
                order.cover_sha256_hex,
                current_unix_seconds(),
                order.expires_at_unix,
            ],
        )?;
        Ok(())
    }

    fn get_print_order(
        &self,
        order_id: &str,
        now_unix: i64,
    ) -> Result<Option<PrintOrderRecord>, StorageError> {
        if !is_safe_identifier(order_id) {
            return Ok(None);
        }
        let conn = self.lock_index()?;
        let record = conn
            .query_row(
                "SELECT order_id, interior_sha256, cover_sha256, expires_at
                 FROM print_orders WHERE order_id = ?1 AND expires_at > ?2",
                params![order_id, now_unix],
                |row| {
                    Ok(PrintOrderRecord {
                        order_id: row.get(0)?,
                        interior_sha256_hex: row.get(1)?,
                        cover_sha256_hex: row.get(2)?,
                        expires_at_unix: row.get(3)?,
                    })
                },
            )
            .optional()?;
        Ok(record)
    }

    fn put_print_file(
        &self,
        order_id: &str,
        kind: PrintFileKind,
        bytes: Vec<u8>,
        now_unix: i64,
    ) -> Result<bool, StorageError> {
        if !is_safe_identifier(order_id) {
            return Ok(false);
        }
        let conn = self.lock_index()?;
        let order_is_live = conn
            .query_row(
                "SELECT 1 FROM print_orders WHERE order_id = ?1 AND expires_at > ?2",
                params![order_id, now_unix],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !order_is_live {
            return Ok(false);
        }

        let previous_bytes: i64 = conn
            .query_row(
                "SELECT size_bytes FROM print_files WHERE order_id = ?1 AND kind = ?2",
                params![order_id, kind.index_key()],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(0);
        let size_bytes = len_u64(&bytes);
        self.ensure_capacity(
            &conn,
            size_bytes.saturating_sub(to_u64(previous_bytes)),
            now_unix,
        )?;

        write_atomic(&self.print_file_path(order_id, kind), &bytes)?;
        conn.execute(
            "INSERT OR REPLACE INTO print_files (order_id, kind, size_bytes) VALUES (?1, ?2, ?3)",
            params![order_id, kind.index_key(), to_i64(size_bytes)],
        )?;
        Ok(true)
    }

    fn get_print_file(
        &self,
        order_id: &str,
        kind: PrintFileKind,
        now_unix: i64,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        if !is_safe_identifier(order_id) {
            return Ok(None);
        }
        let conn = self.lock_index()?;
        let is_available = conn
            .query_row(
                "SELECT 1 FROM print_files f
                 JOIN print_orders o ON o.order_id = f.order_id
                 WHERE f.order_id = ?1 AND f.kind = ?2 AND o.expires_at > ?3",
                params![order_id, kind.index_key(), now_unix],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !is_available {
            return Ok(None);
        }
        match fs::read(self.print_file_path(order_id, kind)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    fn purge_expired(&self, now_unix: i64) -> Result<PurgeReport, StorageError> {
        let conn = self.lock_index()?;
        let mut report = self.purge_expired_rows_locked(&conn, now_unix)?;
        self.sweep_stale_temp_files_in_tree(now_unix, &mut report);
        self.reconcile_orphan_blobs_locked(&conn, now_unix, &mut report)?;
        // Una escritura en un buzón compartido consulta la cuota con su base bloqueada: aquí hay que
        // soltar antes el índice.
        drop(conn);
        self.spaces.purge(now_unix, &mut report)?;
        Ok(report)
    }

    fn used_bytes(&self) -> Result<u64, StorageError> {
        let conn = self.lock_index()?;
        self.used_bytes_locked(&conn)
    }

    fn ensure_room(&self, incoming_bytes: u64, now_unix: i64) -> Result<(), StorageError> {
        let conn = self.lock_index()?;
        self.ensure_capacity(&conn, incoming_bytes, now_unix)
    }

    fn spaces(&self) -> &SpaceStorage {
        &self.spaces
    }
}

/// Escribe `bytes` en `dest` de forma atómica: fichero temporal en el mismo directorio, `sync_all` y `rename`.
/// Si algo falla, el temporal se borra y `dest` queda como estaba.
pub(crate) fn write_atomic(dest: &Path, bytes: &[u8]) -> Result<(), StorageError> {
    let (Some(parent), Some(file_name)) = (dest.parent(), dest.file_name()) else {
        return Err(StorageError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "la ruta de destino no tiene directorio padre o nombre de fichero",
        )));
    };
    fs::create_dir_all(parent)?;

    let tmp_path = parent.join(format!(
        ".{}.{}.tmp",
        file_name.to_string_lossy(),
        generate_opaque_id()?
    ));

    let written = (|| -> io::Result<()> {
        let mut tmp_file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        tmp_file.write_all(bytes)?;
        tmp_file.sync_all()?;
        fs::rename(&tmp_path, dest)
    })();
    if let Err(err) = written {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }

    // Sincroniza la entrada de directorio para que el `rename` sobreviva a un corte de corriente.
    // Algunos sistemas de ficheros no permiten sincronizar directorios; en ese caso no es un error.
    if let Ok(dir) = File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}

pub(crate) fn remove_file_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn remove_dir_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

pub(crate) fn is_temp_file_name(name: &str) -> bool {
    name.starts_with('.') && name.ends_with(".tmp")
}

fn file_mtime_and_size(path: &Path) -> Option<(i64, u64)> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mtime = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|elapsed| to_i64(elapsed.as_secs()))?;
    Some((mtime, meta.len()))
}

fn is_older_than_stale_threshold(mtime_unix: i64, now_unix: i64) -> bool {
    mtime_unix.saturating_add(STALE_TEMP_FILE_SECONDS) <= now_unix
}

pub(crate) fn try_remove_stale_orphan(path: &Path, now_unix: i64, report: &mut PurgeReport) {
    let Some((mtime_unix, size_bytes)) = file_mtime_and_size(path) else {
        return;
    };
    if !is_older_than_stale_threshold(mtime_unix, now_unix) {
        return;
    }
    if fs::remove_file(path).is_ok() {
        report.orphan_files_removed += 1;
        report.orphan_bytes_freed += size_bytes;
    } else {
        report.failed_removals += 1;
    }
}

fn record_legacy_file(path: &Path, report: &mut LegacyFilesReport) {
    if let Ok(meta) = fs::metadata(path) {
        if meta.is_file() {
            report.file_count += 1;
            report.total_bytes += meta.len();
        }
    }
}

fn scan_legacy_shares(dir: &Path, report: &mut LegacyFilesReport) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if ft.is_file() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !is_temp_file_name(&name) {
                record_legacy_file(&path, report);
            }
            continue;
        }
        if ft.is_dir() {
            let Ok(sub_entries) = fs::read_dir(&path) else {
                continue;
            };
            for sub in sub_entries.flatten() {
                let Ok(sub_ft) = sub.file_type() else {
                    continue;
                };
                if !sub_ft.is_file() {
                    continue;
                }
                let name = sub.file_name();
                let name = name.to_string_lossy();
                if !is_temp_file_name(&name) && !name.ends_with(".bin") {
                    record_legacy_file(&sub.path(), report);
                }
            }
        }
    }
}

fn scan_legacy_mailboxes(dir: &Path, report: &mut LegacyFilesReport) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if ft.is_file() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !is_temp_file_name(&name) {
                record_legacy_file(&path, report);
            }
            continue;
        }
        if !ft.is_dir() {
            continue;
        }
        let Ok(box_entries) = fs::read_dir(&path) else {
            continue;
        };
        for box_entry in box_entries.flatten() {
            let Ok(box_ft) = box_entry.file_type() else {
                continue;
            };
            let box_path = box_entry.path();
            if box_ft.is_file() {
                let name = box_entry.file_name();
                let name = name.to_string_lossy();
                if !is_temp_file_name(&name) && name != "pubkey.bin" {
                    record_legacy_file(&box_path, report);
                }
            } else if box_ft.is_dir() && box_entry.file_name() == "items" {
                let Ok(items) = fs::read_dir(&box_path) else {
                    continue;
                };
                for item in items.flatten() {
                    let Ok(item_ft) = item.file_type() else {
                        continue;
                    };
                    if !item_ft.is_file() {
                        continue;
                    }
                    let name = item.file_name();
                    let name = name.to_string_lossy();
                    if !is_temp_file_name(&name) && !name.ends_with(".bin") {
                        record_legacy_file(&item.path(), report);
                    }
                }
            }
        }
    }
}

fn scan_legacy_print(dir: &Path, report: &mut LegacyFilesReport) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if ft.is_file() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !is_temp_file_name(&name) {
                record_legacy_file(&path, report);
            }
            continue;
        }
        if ft.is_dir() {
            let Ok(files) = fs::read_dir(&path) else {
                continue;
            };
            for file in files.flatten() {
                let Ok(file_ft) = file.file_type() else {
                    continue;
                };
                if !file_ft.is_file() {
                    continue;
                }
                let name = file.file_name();
                let name = name.to_string_lossy();
                if !is_temp_file_name(&name) && !name.ends_with(".pdf") {
                    record_legacy_file(&file.path(), report);
                }
            }
        }
    }
}

/// Borra los temporales `.nombre.<aleatorio>.tmp` que quedaron de una escritura interrumpida hace más
/// de una hora. Recorre como mucho `max_depth` niveles de subdirectorios.
pub(crate) fn sweep_stale_temp_files(dir: &Path, max_depth: u8, now_unix: i64, removed: &mut u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            if max_depth > 0 {
                sweep_stale_temp_files(&path, max_depth - 1, now_unix, removed);
            }
            continue;
        }

        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !is_temp_file_name(&name) {
            continue;
        }
        let is_stale = file_mtime_and_size(&path)
            .is_some_and(|(mtime, _)| is_older_than_stale_threshold(mtime, now_unix));
        if is_stale && fs::remove_file(&path).is_ok() {
            *removed += 1;
        }
    }
}
