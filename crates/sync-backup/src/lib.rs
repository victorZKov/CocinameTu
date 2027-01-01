#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

pub mod remote;

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use recetario_crypto::{
    blake3_256, compress_zstd, decompress_zstd_bounded, decrypt_backup_with_passphrase,
    encrypt_backup_with_passphrase, Argon2BackupParams, CryptoError,
};
use recetario_db::{Database, DbError};
use recetario_domain::new_uuid_v7;
use rusqlite::{backup::Backup, Connection, ErrorCode, OpenFlags};
use serde::{Deserialize, Serialize};
use tar::{Archive, Builder, Header};
use thiserror::Error;
use zeroize::Zeroizing;

pub use remote::{hex_lower, sha256_hex, WebDavBackupClient, WebDavConfig, WebDavLimits};

/// Límite máximo de extracción de un archivo `.tar.zst` completo (512 MiB).
pub const MAX_BACKUP_ARCHIVE_UNCOMPRESSED_BYTES: usize = 512 * 1024 * 1024;
const TAR_BLOCK_SIZE: usize = 512;
const TAR_EOF_BLOCKS_BYTES: usize = 2 * TAR_BLOCK_SIZE;
const SNAPSHOT_FORMAT_VERSION: u8 = 1;
const ENCRYPTED_BACKUP_PREFIX: &[u8; 8] = b"CMTBAK01";

/// Errores tipados del subsistema de snapshots `.tar.zst`, deduplicación y sincronización remota.
#[derive(Debug, Error)]
pub enum BackupError {
    #[error("error de E/S en sistema de archivos: {0}")]
    Io(#[from] std::io::Error),

    #[error("error de base de datos SQLite: {0}")]
    Db(#[from] DbError),

    #[error("error criptográfico o de compresión: {0}")]
    Crypto(#[from] CryptoError),

    #[error("error de formato JSON en manifiesto del snapshot: {0}")]
    ManifestJson(#[from] serde_json::Error),

    #[error("el snapshot requiere contraseña para descifrarse")]
    PassphraseRequired,

    #[error("la copia no está cifrada y se ha indicado una contraseña; no se restaura")]
    UnencryptedArchiveWithPassphrase,

    #[error("manifiesto ausente o inválido en el archivo .tar.zst: {0}")]
    InvalidArchive(String),

    #[error("ruta insegura detectada dentro del tar (intento de path traversal): '{0}'")]
    UnsafeArchivePath(String),

    #[error("fallo de integridad de hash en '{entry}': esperado {expected}, calculado {actual}")]
    HashMismatch {
        entry: String,
        expected: String,
        actual: String,
    },

    #[error("error de red en conector remoto WebDAV: {0}")]
    RemoteTransport(String),

    #[error("respuesta HTTP inesperada ({status}) en {detail}")]
    RemoteHttpStatus { status: u16, detail: String },

    #[error("dirección o nombre de archivo WebDAV no admitido: {0}")]
    InvalidRemoteTarget(String),

    #[error("el servidor WebDAV no respondió dentro del tiempo máximo")]
    RemoteTimeout,

    #[error("la descarga del servidor WebDAV supera el límite de {max} bytes")]
    RemoteResponseTooLarge { max: usize },

    #[error("la copia de seguridad ({actual} bytes sin comprimir) supera el límite máximo soportado ({max} bytes)")]
    SnapshotTooLarge { actual: usize, max: usize },

    #[error("la base de datos de destino está en uso o tiene archivos WAL/SHM activos ({0}); ciérrala antes de restaurar por ruta o usa la restauración sobre conexión viva")]
    DestinationInUse(String),
}

/// Modo de protección criptográfica local de un snapshot `.tar.zst`.
///
/// `Debug` está implementado a mano para no imprimir la contraseña.
#[derive(Clone)]
pub enum BackupProtection {
    /// `.tar.zst` sin cifrar (ej. para inspección local rápida).
    PlainTarZst,
    /// `.tar.zst` cifrado con `Argon2id` + `XChaCha20-Poly1305` (256 bits).
    EncryptedPassphrase {
        /// Contraseña de la copia. Se borra de la memoria al destruirse.
        passphrase: Zeroizing<String>,
        params: Argon2BackupParams,
    },
}

impl std::fmt::Debug for BackupProtection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PlainTarZst => f.write_str("PlainTarZst"),
            Self::EncryptedPassphrase { params, .. } => f
                .debug_struct("EncryptedPassphrase")
                .field("passphrase", &"<oculto>")
                .field("params", params)
                .finish(),
        }
    }
}

/// Entrada individual de archivo multimedia deduplicado dentro del manifiesto del backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestMediaFile {
    pub rel_path: String,
    pub blob_blake3: String,
    pub sha256_hash: String,
    pub size_bytes: u64,
}

/// Manifiesto de integridad incluido en la raíz del `.tar.zst`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotManifest {
    pub format_version: u8,
    pub created_at_unix: i64,
    pub sqlite_blake3: String,
    pub sqlite_size_bytes: u64,
    pub active_recipes_count: usize,
    pub unique_media_blobs: usize,
    pub media_files: Vec<ManifestMediaFile>,
}

/// Informe devuelto tras restaurar atómicamente un snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreReport {
    pub manifest: SnapshotManifest,
    pub restored_db_path: PathBuf,
    pub restored_media_files: usize,
    pub was_encrypted: bool,
}

/// Nombre del directorio de archivos intermedios que se crea junto a la base de datos.
pub const SCRATCH_DIR_NAME: &str = ".cocinametu-tmp";

/// Prefijos de los archivos SQLite sin cifrar que las versiones anteriores dejaban en el directorio
/// temporal del sistema.
const LEGACY_TEMP_FILE_PREFIXES: [&str; 3] = [
    "cocinametu_snap_",
    "cocinametu_export_db_",
    "cocinametu_live_staging_",
];

/// Prefijo del directorio propio que se crea en el temporal del sistema cuando la base no tiene archivo.
const PRIVATE_TEMP_DIR_PREFIX: &str = "cocinametu-tmp-";

/// Archivo intermedio con datos sin cifrar (una copia de la base SQLite).
///
/// Se crea vacío, con permisos `0600` en Unix, dentro de un directorio con permisos `0700`, y se borra
/// al destruirse junto con los archivos auxiliares que SQLite haya creado a su lado. No se crea
/// directamente en el directorio temporal del sistema, que en Linux comparten todos los usuarios.
pub struct ScratchFile {
    path: PathBuf,
    /// Directorio creado solo para este archivo; se borra con él.
    owned_dir: Option<PathBuf>,
}

impl ScratchFile {
    /// Crea el archivo dentro de `dir`. Si `dir` no existe se crea; sus permisos quedan en `0700`.
    pub fn create_in(dir: &Path, prefix: &str) -> Result<Self, BackupError> {
        ensure_private_dir(dir)?;
        let path = dir.join(format!("{prefix}_{}.sqlite", new_uuid_v7()));
        create_private_empty_file(&path)?;
        Ok(Self {
            path,
            owned_dir: None,
        })
    }

    /// Crea el archivo en `<carpeta de la base>/.cocinametu-tmp`. Si la base está en memoria, o esa
    /// carpeta no admite escritura, usa un directorio propio con permisos `0700` dentro del temporal
    /// del sistema, que se borra con el archivo.
    pub fn for_database(db: &Database, prefix: &str) -> Result<Self, BackupError> {
        if let Some(dir) = scratch_dir_for_database(db) {
            if let Ok(file) = Self::create_in(&dir, prefix) {
                return Ok(file);
            }
        }
        let dir = std::env::temp_dir().join(format!("{PRIVATE_TEMP_DIR_PREFIX}{}", new_uuid_v7()));
        create_new_private_dir(&dir)?;
        match Self::create_in(&dir, prefix) {
            Ok(mut file) => {
                file.owned_dir = Some(dir);
                Ok(file)
            }
            Err(err) => {
                let _ = fs::remove_dir(&dir);
                Err(err)
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Directorio que contiene el archivo.
    pub fn dir(&self) -> &Path {
        self.path.parent().unwrap_or_else(|| Path::new("."))
    }
}

impl Drop for ScratchFile {
    fn drop(&mut self) {
        remove_sqlite_with_sidecars(&self.path);
        if let Some(dir) = &self.owned_dir {
            let _ = fs::remove_dir(dir);
        }
    }
}

/// `<carpeta de la base>/.cocinametu-tmp`, o `None` si la base no tiene archivo.
fn scratch_dir_for_database(db: &Database) -> Option<PathBuf> {
    let db_path = db.connection().path().filter(|p| !p.is_empty())?;
    scratch_dir_for_database_path(Path::new(db_path))
}

fn scratch_dir_for_database_path(db_path: &Path) -> Option<PathBuf> {
    let parent = db_path.parent()?;
    if parent.as_os_str().is_empty() {
        Some(PathBuf::from(SCRATCH_DIR_NAME))
    } else {
        Some(parent.join(SCRATCH_DIR_NAME))
    }
}

/// Crea `dir` si no existe y deja sus permisos en `0700` (solo Unix).
fn ensure_private_dir(dir: &Path) -> Result<(), BackupError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        if !dir.is_dir() {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
        }
        // Un directorio que ya existía puede tener permisos más abiertos.
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir)?;
    }
    Ok(())
}

/// Crea `dir` con permisos `0700`. Falla si ya existe: así no se reutiliza uno preparado por otro usuario.
fn create_new_private_dir(dir: &Path) -> Result<(), BackupError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(dir)?;
    }
    #[cfg(not(unix))]
    {
        fs::create_dir(dir)?;
    }
    Ok(())
}

/// Crea un archivo vacío con permisos `0600` (solo Unix). Falla si ya existe.
fn create_private_empty_file(path: &Path) -> Result<(), BackupError> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?;
    Ok(())
}

/// Borra los archivos intermedios que una ejecución anterior dejó sin borrar (cierre forzado, fallo,
/// apagado) y que llevan al menos `min_age` sin modificarse. Devuelve cuántas entradas ha borrado.
///
/// Revisa `<carpeta de la base>/.cocinametu-tmp` (si se indica `db_path`) y, en el directorio temporal
/// del sistema, los archivos que creaban las versiones anteriores y los directorios propios de
/// [`ScratchFile::for_database`]. `min_age` evita borrar el archivo de una exportación en curso.
pub fn remove_stale_scratch_files(db_path: Option<&Path>, min_age: Duration) -> usize {
    let mut removed = 0_usize;
    if let Some(dir) = db_path.and_then(scratch_dir_for_database_path) {
        removed += remove_stale_entries(&dir, min_age, |_| true);
    }
    removed += remove_stale_entries(&std::env::temp_dir(), min_age, is_scratch_entry_in_temp_dir);
    removed
}

/// Indica si un nombre del directorio temporal del sistema es un archivo intermedio de esta app.
fn is_scratch_entry_in_temp_dir(name: &str) -> bool {
    name.starts_with(PRIVATE_TEMP_DIR_PREFIX)
        || LEGACY_TEMP_FILE_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

fn remove_stale_entries(dir: &Path, min_age: Duration, matches: impl Fn(&str) -> bool) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let now = std::time::SystemTime::now();
    let mut removed = 0_usize;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !matches(name) {
            continue;
        }
        // `symlink_metadata`: un enlace se borra como enlace, sin seguirlo.
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let old_enough = meta
            .modified()
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age >= min_age);
        if !old_enough {
            continue;
        }
        let result = if meta.is_dir() {
            fs::remove_dir_all(entry.path())
        } else {
            fs::remove_file(entry.path())
        };
        if result.is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Genera en memoria un snapshot consistente `.tar.zst` (opcionalmente cifrado con `Argon2id` + `XChaCha20-Poly1305`)
/// conteniendo `manifest.json`, una copia limpia de `Database` (`VACUUM INTO`) y los blobs deduplicados de `media_dir`.
///
/// La copia intermedia de la base, sin cifrar, se escribe con [`ScratchFile::for_database`] y se borra
/// antes de volver, también si la creación falla.
pub fn create_snapshot_bytes(
    db: &Database,
    media_dir: Option<&Path>,
    protection: &BackupProtection,
) -> Result<(Vec<u8>, SnapshotManifest), BackupError> {
    create_snapshot_bytes_with_limit(
        db,
        media_dir,
        protection,
        MAX_BACKUP_ARCHIVE_UNCOMPRESSED_BYTES,
    )
}

/// Igual que [`create_snapshot_bytes`], con el directorio de la copia intermedia como parámetro.
/// `scratch_dir` se crea si no existe y sus permisos quedan en `0700`.
pub fn create_snapshot_bytes_in(
    db: &Database,
    media_dir: Option<&Path>,
    protection: &BackupProtection,
    scratch_dir: &Path,
) -> Result<(Vec<u8>, SnapshotManifest), BackupError> {
    create_snapshot_bytes_from_scratch(
        db,
        media_dir,
        protection,
        MAX_BACKUP_ARCHIVE_UNCOMPRESSED_BYTES,
        ScratchFile::create_in(scratch_dir, "snap")?,
    )
}

pub(crate) fn create_snapshot_bytes_with_limit(
    db: &Database,
    media_dir: Option<&Path>,
    protection: &BackupProtection,
    max_uncompressed_bytes: usize,
) -> Result<(Vec<u8>, SnapshotManifest), BackupError> {
    create_snapshot_bytes_from_scratch(
        db,
        media_dir,
        protection,
        max_uncompressed_bytes,
        ScratchFile::for_database(db, "snap")?,
    )
}

fn create_snapshot_bytes_from_scratch(
    db: &Database,
    media_dir: Option<&Path>,
    protection: &BackupProtection,
    max_uncompressed_bytes: usize,
    scratch: ScratchFile,
) -> Result<(Vec<u8>, SnapshotManifest), BackupError> {
    // `VACUUM INTO` admite como destino un archivo vacío: conserva los permisos con los que se creó.
    let escaped_path = scratch.path().to_string_lossy().replace('\'', "''");
    db.connection()
        .execute_batch(&format!("VACUUM INTO '{escaped_path}';"))
        .map_err(|err| BackupError::Db(DbError::from(err)))?;
    let sqlite_bytes = fs::read(scratch.path())?;
    // La copia sin cifrar ya está en memoria: el archivo se borra aquí y no al final de la función.
    drop(scratch);

    let sqlite_blake3 = hex_lower(&blake3_256(&sqlite_bytes));
    let active_recipes_count = db.list_active_recipes()?.len();

    // Escanear y deduplicar carpeta media/ por hash BLAKE3 (calculando también SHA-256 compatible con recipe_media)
    let mut unique_blobs: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut media_files: Vec<ManifestMediaFile> = Vec::new();

    if let Some(m_dir) = media_dir {
        if m_dir.exists() {
            collect_media_files_recursive(m_dir, m_dir, &mut unique_blobs, &mut media_files)?;
        }
    }
    media_files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

    let manifest = SnapshotManifest {
        format_version: SNAPSHOT_FORMAT_VERSION,
        created_at_unix: current_unix_ts(),
        sqlite_blake3,
        sqlite_size_bytes: u64::try_from(sqlite_bytes.len()).unwrap_or(0),
        active_recipes_count,
        unique_media_blobs: unique_blobs.len(),
        media_files,
    };

    let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;

    // Calcular el tamaño exacto del archivo tar sin comprimir antes de construirlo
    let mut estimated_tar_bytes = TAR_EOF_BLOCKS_BYTES
        .saturating_add(tar_entry_padded_bytes(
            "manifest.json".len(),
            manifest_bytes.len(),
        ))
        .saturating_add(tar_entry_padded_bytes(
            "recetario.sqlite".len(),
            sqlite_bytes.len(),
        ));
    for (blob_hash, blob_bytes) in &unique_blobs {
        let tar_path_len = "media/blobs/".len().saturating_add(blob_hash.len());
        estimated_tar_bytes = estimated_tar_bytes
            .saturating_add(tar_entry_padded_bytes(tar_path_len, blob_bytes.len()));
    }

    if estimated_tar_bytes > max_uncompressed_bytes {
        return Err(BackupError::SnapshotTooLarge {
            actual: estimated_tar_bytes,
            max: max_uncompressed_bytes,
        });
    }

    // Construir archivo TAR determinista en memoria
    let mut tar_buffer = Vec::with_capacity(estimated_tar_bytes);
    {
        let mut tar_builder = Builder::new(&mut tar_buffer);
        append_tar_entry(&mut tar_builder, "manifest.json", &manifest_bytes)?;
        append_tar_entry(&mut tar_builder, "recetario.sqlite", &sqlite_bytes)?;
        for (blob_hash, blob_bytes) in &unique_blobs {
            let tar_path = format!("media/blobs/{blob_hash}");
            append_tar_entry(&mut tar_builder, &tar_path, blob_bytes)?;
        }
        tar_builder.finish()?;
    }

    if tar_buffer.len() > max_uncompressed_bytes {
        return Err(BackupError::SnapshotTooLarge {
            actual: tar_buffer.len(),
            max: max_uncompressed_bytes,
        });
    }

    let compressed_tar_zst = compress_zstd(&tar_buffer)?;

    let final_bytes = match protection {
        BackupProtection::PlainTarZst => compressed_tar_zst,
        BackupProtection::EncryptedPassphrase { passphrase, params } => {
            encrypt_backup_with_passphrase(&compressed_tar_zst, passphrase, *params)?
        }
    };

    Ok((final_bytes, manifest))
}

fn tar_entry_padded_bytes(path_len: usize, data_len: usize) -> usize {
    let long_name_overhead = if path_len > 100 {
        TAR_BLOCK_SIZE
            .saturating_add((path_len.saturating_add(1)).div_ceil(TAR_BLOCK_SIZE) * TAR_BLOCK_SIZE)
    } else {
        0
    };
    long_name_overhead
        .saturating_add(TAR_BLOCK_SIZE)
        .saturating_add(data_len.div_ceil(TAR_BLOCK_SIZE) * TAR_BLOCK_SIZE)
}

/// Exporta atómicamente un snapshot `.tar.zst` (o `.tar.zst.enc`) a disco usando archivo temporal + `fs::rename`
/// (compatible con carpetas sincronizadas de iCloud Drive y Google Drive).
pub fn export_snapshot_atomic(
    db: &Database,
    media_dir: Option<&Path>,
    output_path: impl AsRef<Path>,
    protection: &BackupProtection,
) -> Result<SnapshotManifest, BackupError> {
    let dest = output_path.as_ref();
    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let (bytes, manifest) = create_snapshot_bytes(db, media_dir, protection)?;
    let tmp_path = dest.with_extension(format!("tmp.{}", new_uuid_v7()));
    {
        let mut file = File::create(&tmp_path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    fs::rename(&tmp_path, dest)?;
    Ok(manifest)
}

struct VerifiedSnapshotPayload {
    manifest: SnapshotManifest,
    sqlite_bytes: Vec<u8>,
    blobs: BTreeMap<String, Vec<u8>>,
    is_encrypted: bool,
}

/// Archivos auxiliares de SQLite que una copia no necesita. Si el tar los trae, se saltan.
const IGNORED_SQLITE_SIDECAR_ENTRIES: [&str; 3] = [
    "recetario.sqlite-wal",
    "recetario.sqlite-journal",
    "recetario.sqlite-shm",
];

/// Entradas de un snapshot leídas del tar, todavía sin verificar contra el manifiesto.
struct SnapshotEntries {
    manifest: Option<SnapshotManifest>,
    sqlite: Option<Vec<u8>>,
    blobs: BTreeMap<String, Vec<u8>>,
}

/// Lee las entradas del tar de un snapshot.
///
/// - Solo admite archivos regulares. Cualquier otro tipo de entrada se rechaza: enlaces,
///   directorios y, en particular, las entradas dispersas de GNU, que ocupan unos bytes en el
///   archivo y al leerlas devuelven su tamaño declarado relleno de ceros.
/// - Solo lee el contenido de `manifest.json`, `recetario.sqlite` y `media/blobs/<hash>`. Los
///   archivos auxiliares de SQLite (`recetario.sqlite-wal`, `-journal` y `-shm`) se saltan sin
///   leerlos. Cualquier otra ruta se rechaza.
/// - Entre todas las entradas leídas no puede haber más de `max_total_bytes`.
fn read_snapshot_entries(
    tar_bytes: Vec<u8>,
    max_total_bytes: usize,
) -> Result<SnapshotEntries, BackupError> {
    let mut archive = Archive::new(Cursor::new(tar_bytes));
    let mut entries = SnapshotEntries {
        manifest: None,
        sqlite: None,
        blobs: BTreeMap::new(),
    };
    let mut remaining_bytes = max_total_bytes;

    for entry_res in archive.entries()? {
        let mut entry = entry_res?;
        let rel_path_str = {
            let p = entry.path()?;
            validate_safe_relative_path(&p)?
        };
        let entry_type = entry.header().entry_type();
        if !entry_type.is_file() {
            return Err(BackupError::InvalidArchive(format!(
                "la entrada '{rel_path_str}' es de un tipo no admitido ({entry_type:?}); solo se admiten archivos regulares"
            )));
        }

        let is_manifest = rel_path_str == "manifest.json";
        let is_sqlite = rel_path_str == "recetario.sqlite";
        let blob_hash = rel_path_str.strip_prefix("media/blobs/");
        if !is_manifest && !is_sqlite && blob_hash.is_none() {
            if IGNORED_SQLITE_SIDECAR_ENTRIES.contains(&rel_path_str.as_str()) {
                // La restauración no usa estos archivos: no se leen ni se escriben.
                continue;
            }
            return Err(BackupError::InvalidArchive(format!(
                "la entrada '{rel_path_str}' no pertenece a una copia de seguridad"
            )));
        }

        let allowed = u64::try_from(remaining_bytes).unwrap_or(u64::MAX);
        let mut buf = Vec::new();
        entry
            .by_ref()
            .take(allowed.saturating_add(1))
            .read_to_end(&mut buf)?;
        if buf.len() > remaining_bytes {
            return Err(BackupError::SnapshotTooLarge {
                actual: max_total_bytes
                    .saturating_sub(remaining_bytes)
                    .saturating_add(buf.len()),
                max: max_total_bytes,
            });
        }
        remaining_bytes -= buf.len();

        if is_manifest {
            entries.manifest = Some(serde_json::from_slice(&buf)?);
        } else if is_sqlite {
            entries.sqlite = Some(buf);
        } else if let Some(hash) = blob_hash {
            entries.blobs.insert(hash.to_string(), buf);
        }
    }

    Ok(entries)
}

fn parse_and_verify_snapshot(
    raw_archive_bytes: &[u8],
    passphrase: Option<&str>,
    max_uncompressed_bytes: usize,
) -> Result<VerifiedSnapshotPayload, BackupError> {
    let is_encrypted = raw_archive_bytes.get(..8) == Some(ENCRYPTED_BACKUP_PREFIX.as_slice());
    let tar_zst_bytes = if is_encrypted {
        let pwd = passphrase.ok_or(BackupError::PassphraseRequired)?;
        decrypt_backup_with_passphrase(raw_archive_bytes, pwd)?
    } else {
        // Quien indica una contraseña espera que solo alguien que la conoce haya podido crear
        // la copia. Una copia sin cifrar no cumple eso: cualquiera que pueda escribir donde se
        // guarda la copia puede haberla puesto ahí.
        if passphrase.is_some() {
            return Err(BackupError::UnencryptedArchiveWithPassphrase);
        }
        raw_archive_bytes.to_vec()
    };

    let tar_bytes = decompress_zstd_bounded(&tar_zst_bytes, max_uncompressed_bytes)?;

    let SnapshotEntries {
        manifest: manifest_opt,
        sqlite: sqlite_opt,
        blobs,
    } = read_snapshot_entries(tar_bytes, max_uncompressed_bytes)?;

    let manifest = manifest_opt
        .ok_or_else(|| BackupError::InvalidArchive("falta manifest.json".to_string()))?;
    if manifest.format_version != SNAPSHOT_FORMAT_VERSION {
        return Err(BackupError::InvalidArchive(format!(
            "versión de snapshot no soportada: {}",
            manifest.format_version
        )));
    }
    let sqlite_bytes = sqlite_opt
        .ok_or_else(|| BackupError::InvalidArchive("falta recetario.sqlite".to_string()))?;

    // 1. Verificar integridad BLAKE3 de SQLite
    let actual_sql_hash = hex_lower(&blake3_256(&sqlite_bytes));
    if actual_sql_hash != manifest.sqlite_blake3 {
        return Err(BackupError::HashMismatch {
            entry: "recetario.sqlite".to_string(),
            expected: manifest.sqlite_blake3,
            actual: actual_sql_hash,
        });
    }

    // 2. Verificar integridad BLAKE3 y SHA-256 de todos los blobs multimedia referenciados
    let mut verified_blobs = HashSet::new();
    for mf in &manifest.media_files {
        let _ = validate_safe_relative_path(Path::new(&mf.rel_path))?;
        let Some(blob_data) = blobs.get(&mf.blob_blake3) else {
            return Err(BackupError::InvalidArchive(format!(
                "falta blob deduplicado '{}' para '{}'",
                mf.blob_blake3, mf.rel_path
            )));
        };
        if !verified_blobs.contains(&mf.blob_blake3) {
            let calc_b3 = hex_lower(&blake3_256(blob_data));
            if calc_b3 != mf.blob_blake3 {
                return Err(BackupError::HashMismatch {
                    entry: mf.rel_path.clone(),
                    expected: mf.blob_blake3.clone(),
                    actual: calc_b3,
                });
            }
            verified_blobs.insert(mf.blob_blake3.clone());
        }
        let calc_sha256 = sha256_hex(blob_data);
        if calc_sha256 != mf.sha256_hash {
            return Err(BackupError::HashMismatch {
                entry: mf.rel_path.clone(),
                expected: mf.sha256_hash.clone(),
                actual: calc_sha256,
            });
        }
    }

    Ok(VerifiedSnapshotPayload {
        manifest,
        sqlite_bytes,
        blobs,
        is_encrypted,
    })
}

fn sqlite_sidecar_path(db_path: &Path, suffix: &str) -> PathBuf {
    let mut os = OsString::from(db_path.as_os_str());
    os.push(suffix);
    PathBuf::from(os)
}

fn remove_sqlite_with_sidecars(db_path: &Path) {
    let _ = fs::remove_file(db_path);
    let _ = fs::remove_file(sqlite_sidecar_path(db_path, "-wal"));
    let _ = fs::remove_file(sqlite_sidecar_path(db_path, "-shm"));
    let _ = fs::remove_file(sqlite_sidecar_path(db_path, "-journal"));
}

fn remove_sqlite_sidecars_only(db_path: &Path) {
    let _ = fs::remove_file(sqlite_sidecar_path(db_path, "-wal"));
    let _ = fs::remove_file(sqlite_sidecar_path(db_path, "-shm"));
    let _ = fs::remove_file(sqlite_sidecar_path(db_path, "-journal"));
}

fn copy_sqlite_with_sidecars(src_db: &Path, dst_db: &Path) -> Result<(), BackupError> {
    fs::copy(src_db, dst_db)?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let src_sidecar = sqlite_sidecar_path(src_db, suffix);
        if src_sidecar.is_file() {
            let dst_sidecar = sqlite_sidecar_path(dst_db, suffix);
            fs::copy(src_sidecar, dst_sidecar)?;
        }
    }
    Ok(())
}

fn restore_sqlite_with_sidecars(backup_db: &Path, dest_db: &Path) {
    remove_sqlite_sidecars_only(dest_db);
    if backup_db.exists() {
        let _ = fs::rename(backup_db, dest_db);
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        let src_sidecar = sqlite_sidecar_path(backup_db, suffix);
        if src_sidecar.exists() {
            let dst_sidecar = sqlite_sidecar_path(dest_db, suffix);
            let _ = fs::rename(src_sidecar, dst_sidecar);
        }
    }
}

fn ensure_destination_not_in_use(dest_db: &Path) -> Result<(), BackupError> {
    if dest_db.is_file() {
        let conn_res = Connection::open_with_flags(
            dest_db,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        );
        match conn_res {
            Ok(conn) => {
                let _ = conn.busy_timeout(Duration::ZERO);
                if let Err(err) = conn.execute_batch("BEGIN EXCLUSIVE; ROLLBACK;") {
                    if is_sqlite_busy_or_locked(&err) {
                        return Err(BackupError::DestinationInUse(format!(
                            "otra conexión mantiene bloqueada '{}'",
                            dest_db.display()
                        )));
                    }
                }
            }
            Err(err) if is_sqlite_busy_or_locked(&err) => {
                return Err(BackupError::DestinationInUse(format!(
                    "otra conexión mantiene bloqueada '{}'",
                    dest_db.display()
                )));
            }
            Err(_) => {
                // Si el archivo no es una base SQLite válida (p. ej. está corrupto), permitimos
                // sobrescribirlo al restaurar la copia verificada.
            }
        }
    }

    Ok(())
}

fn is_sqlite_busy_or_locked(err: &rusqlite::Error) -> bool {
    matches!(
        err,
        rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked,
                ..
            },
            _
        )
    )
}

fn stage_and_verify_sqlite(sqlite_bytes: &[u8], staged_db: &Path) -> Result<(), BackupError> {
    {
        let mut f = File::create(staged_db)?;
        f.write_all(sqlite_bytes)?;
        f.sync_all()?;
    }

    let check_res = (|| -> Result<(), BackupError> {
        let check_db = Database::open(staged_db)?;
        let _ = check_db.list_active_recipes()?;
        // Limpiar archivos WAL/SHM temporales del staging antes del rename atómico o copia
        let _ = check_db
            .connection()
            .execute_batch("PRAGMA journal_mode = DELETE;");
        Ok(())
    })();
    if let Err(err) = check_res {
        remove_sqlite_with_sidecars(staged_db);
        return Err(err);
    }
    Ok(())
}

fn append_sibling_suffix(path: &Path, suffix: &str) -> Result<PathBuf, BackupError> {
    let trimmed = path.components().collect::<PathBuf>();
    let parent = trimmed.parent().unwrap_or_else(|| Path::new(""));
    let name = trimmed.file_name().ok_or_else(|| {
        BackupError::InvalidArchive(format!("ruta de destino inválida: '{}'", path.display()))
    })?;
    let mut out_name = OsString::from(name);
    out_name.push(suffix);
    Ok(parent.join(out_name))
}

struct RestoreStagingGuard {
    staged_db: PathBuf,
    backup_db: PathBuf,
    staged_media_dir: PathBuf,
    backup_media_dir: PathBuf,
    dest_db: PathBuf,
    dest_media: PathBuf,
    had_prior_db: bool,
    db_swapped: bool,
    committed: bool,
}

impl RestoreStagingGuard {
    fn commit(mut self) {
        self.committed = true;
        remove_sqlite_with_sidecars(&self.backup_db);
        if self.backup_media_dir.exists() {
            let _ = fs::remove_dir_all(&self.backup_media_dir);
        }
    }
}

impl Drop for RestoreStagingGuard {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        if self.backup_media_dir.exists() {
            if self.dest_media.exists() {
                let _ = fs::remove_dir_all(&self.dest_media);
            }
            let _ = fs::rename(&self.backup_media_dir, &self.dest_media);
        }
        if self.db_swapped {
            if self.had_prior_db && self.backup_db.exists() {
                restore_sqlite_with_sidecars(&self.backup_db, &self.dest_db);
            } else if !self.had_prior_db {
                remove_sqlite_with_sidecars(&self.dest_db);
            }
        }
        remove_sqlite_with_sidecars(&self.staged_db);
        remove_sqlite_with_sidecars(&self.backup_db);
        if self.staged_media_dir.exists() {
            let _ = fs::remove_dir_all(&self.staged_media_dir);
        }
        if self.backup_media_dir.exists() {
            let _ = fs::remove_dir_all(&self.backup_media_dir);
        }
    }
}

fn stage_media_files_to_dir(
    manifest: &SnapshotManifest,
    blobs: &BTreeMap<String, Vec<u8>>,
    staged_media_dir: &Path,
) -> Result<(), BackupError> {
    fs::create_dir_all(staged_media_dir)?;
    for mf in &manifest.media_files {
        if let Some(blob_data) = blobs.get(&mf.blob_blake3) {
            let staged_file = staged_media_dir.join(&mf.rel_path);
            if let Some(parent) = staged_file.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut f = File::create(&staged_file)?;
            f.write_all(blob_data)?;
            f.sync_all()?;
        }
    }
    Ok(())
}

/// Restaura de forma verificada y reversible un snapshot `.tar.zst` (plano o cifrado con `Argon2id`)
/// sobre una ruta de base de datos **cerrada**.
///
/// Garantías de atomicidad y limpieza:
/// - Todo el contenido (base SQLite verificada y archivos multimedia) se escribe primero en rutas
///   provisionales hermanas del destino (`<destino>.staging.<uuid>`), sin tocar `target_db_path` ni
///   `target_media_dir` mientras pueda fallar la validación o la escritura.
/// - El reemplazo se ejecuta en dos pasos seguidos y reversibles: primero renombra la base provisional
///   sobre `target_db_path` (guardando respaldo temporal de la anterior) y después sustituye
///   `target_media_dir` desde su directorio provisional; si el segundo paso falla, restaura la base
///   anterior antes de devolver error.
/// - Un guardián `Drop` elimina siempre los archivos provisionales (`staging`, `-wal`, `-shm` y
///   respaldos temporales) tanto en caso de éxito como de error.
///
/// Precondiciones exigidas al destino (`target_db_path`):
/// - No deben existir archivos auxiliares activos `<destino>-wal` ni `<destino>-shm`.
/// - Si el archivo de destino ya existe, debe poder adquirirse un bloqueo exclusivo de SQLite sobre él
///   (ninguna otra conexión puede tenerlo abierto o bloqueado).
///
/// Si alguna precondición no se cumple, devuelve `BackupError::DestinationInUse` sin modificar ni la
/// base ni los archivos multimedia de destino. Para restaurar con la base abierta en modo WAL, usa
/// [`restore_snapshot_bytes_into_database`].
///
/// `passphrase`: con `Some`, la copia tiene que estar cifrada; una copia sin cifrar se rechaza con
/// `BackupError::UnencryptedArchiveWithPassphrase` antes de descomprimir nada. Con `None`, una copia
/// cifrada se rechaza con `BackupError::PassphraseRequired`.
pub fn restore_snapshot_bytes_atomic(
    raw_archive_bytes: &[u8],
    target_db_path: impl AsRef<Path>,
    target_media_dir: impl AsRef<Path>,
    passphrase: Option<&str>,
) -> Result<RestoreReport, BackupError> {
    restore_snapshot_bytes_atomic_with_limit(
        raw_archive_bytes,
        target_db_path,
        target_media_dir,
        passphrase,
        MAX_BACKUP_ARCHIVE_UNCOMPRESSED_BYTES,
    )
}

pub(crate) fn restore_snapshot_bytes_atomic_with_limit(
    raw_archive_bytes: &[u8],
    target_db_path: impl AsRef<Path>,
    target_media_dir: impl AsRef<Path>,
    passphrase: Option<&str>,
    max_uncompressed_bytes: usize,
) -> Result<RestoreReport, BackupError> {
    restore_snapshot_bytes_atomic_inner(
        raw_archive_bytes,
        target_db_path.as_ref(),
        target_media_dir.as_ref(),
        passphrase,
        max_uncompressed_bytes,
        || Ok(()),
    )
}

fn restore_snapshot_bytes_atomic_inner(
    raw_archive_bytes: &[u8],
    dest_db: &Path,
    dest_media: &Path,
    passphrase: Option<&str>,
    max_uncompressed_bytes: usize,
    before_media_swap: impl FnOnce() -> Result<(), BackupError>,
) -> Result<RestoreReport, BackupError> {
    let payload = parse_and_verify_snapshot(raw_archive_bytes, passphrase, max_uncompressed_bytes)?;

    ensure_destination_not_in_use(dest_db)?;

    if let Some(parent) = dest_db.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    if let Some(parent) = dest_media.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let uuid = new_uuid_v7();
    let staged_db = append_sibling_suffix(dest_db, &format!(".staging.{uuid}"))?;
    let backup_db = append_sibling_suffix(dest_db, &format!(".backup.{uuid}"))?;
    let staged_media_dir = append_sibling_suffix(dest_media, &format!(".staging.{uuid}"))?;
    let backup_media_dir = append_sibling_suffix(dest_media, &format!(".backup.{uuid}"))?;

    let mut guard = RestoreStagingGuard {
        staged_db: staged_db.clone(),
        backup_db: backup_db.clone(),
        staged_media_dir: staged_media_dir.clone(),
        backup_media_dir: backup_media_dir.clone(),
        dest_db: dest_db.to_path_buf(),
        dest_media: dest_media.to_path_buf(),
        had_prior_db: false,
        db_swapped: false,
        committed: false,
    };

    stage_and_verify_sqlite(&payload.sqlite_bytes, &staged_db)?;
    stage_media_files_to_dir(&payload.manifest, &payload.blobs, &staged_media_dir)?;

    ensure_destination_not_in_use(dest_db)?;

    if dest_db.is_file() {
        copy_sqlite_with_sidecars(dest_db, &backup_db)?;
        guard.had_prior_db = true;
    }

    // Descartar archivos -wal / -shm / -journal antiguos antes de sustituir la base de datos
    // para que SQLite nunca aplique páginas de un WAL previo sobre la copia restaurada.
    remove_sqlite_sidecars_only(dest_db);

    // Paso 1: sustituir la base de datos de destino por la base validada en staging
    fs::rename(&staged_db, dest_db)?;
    guard.db_swapped = true;

    // Paso 2: sustituir los archivos multimedia desde el directorio provisional hermano
    before_media_swap()?;
    if dest_media.exists() {
        fs::rename(dest_media, &backup_media_dir)?;
    }
    fs::rename(&staged_media_dir, dest_media)?;

    guard.commit();

    Ok(RestoreReport {
        restored_media_files: payload.manifest.media_files.len(),
        manifest: payload.manifest,
        restored_db_path: dest_db.to_path_buf(),
        was_encrypted: payload.is_encrypted,
    })
}

/// Restaura un snapshot `.tar.zst` directamente sobre una instancia viva de [`Database`] usando la API
/// de copia en línea de SQLite (`rusqlite::backup::Backup`), segura con conexiones abiertas y en modo WAL.
///
/// `passphrase`: con `Some`, la copia tiene que estar cifrada; una copia sin cifrar se rechaza con
/// `BackupError::UnencryptedArchiveWithPassphrase` antes de descomprimir nada. Con `None`, una copia
/// cifrada se rechaza con `BackupError::PassphraseRequired`.
pub fn restore_snapshot_bytes_into_database(
    raw_archive_bytes: &[u8],
    target_db: &mut Database,
    target_media_dir: impl AsRef<Path>,
    passphrase: Option<&str>,
) -> Result<RestoreReport, BackupError> {
    let payload = parse_and_verify_snapshot(
        raw_archive_bytes,
        passphrase,
        MAX_BACKUP_ARCHIVE_UNCOMPRESSED_BYTES,
    )?;

    let dest_media = target_media_dir.as_ref();
    if let Some(parent) = dest_media.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let uuid = new_uuid_v7();
    // Copia sin cifrar de la base restaurada: en un directorio privado junto a la base de destino,
    // no en el temporal del sistema. Se declara antes que `guard` para destruirse después.
    let staged_scratch = ScratchFile::for_database(target_db, "live_staging")?;
    let staged_db = staged_scratch.path().to_path_buf();
    let staged_media_dir = append_sibling_suffix(dest_media, &format!(".staging.{uuid}"))?;
    let backup_media_dir = append_sibling_suffix(dest_media, &format!(".backup.{uuid}"))?;

    let guard = RestoreStagingGuard {
        staged_db: staged_db.clone(),
        backup_db: PathBuf::new(),
        staged_media_dir: staged_media_dir.clone(),
        backup_media_dir: backup_media_dir.clone(),
        dest_db: PathBuf::new(),
        dest_media: dest_media.to_path_buf(),
        had_prior_db: false,
        db_swapped: false,
        committed: false,
    };

    stage_and_verify_sqlite(&payload.sqlite_bytes, &staged_db)?;
    stage_media_files_to_dir(&payload.manifest, &payload.blobs, &staged_media_dir)?;

    {
        let src_db = Database::open_readonly(&staged_db)?;
        {
            let backup = Backup::new(src_db.connection(), target_db.connection_mut())
                .map_err(DbError::from)?;
            backup
                .run_to_completion(100, Duration::from_millis(5), None)
                .map_err(DbError::from)?;
        }
        let _ = target_db
            .connection()
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }
    remove_sqlite_with_sidecars(&staged_db);

    if dest_media.exists() {
        fs::rename(dest_media, &backup_media_dir)?;
    }
    fs::rename(&staged_media_dir, dest_media)?;

    guard.commit();

    let restored_db_path = target_db
        .connection()
        .path()
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_default();

    Ok(RestoreReport {
        restored_media_files: payload.manifest.media_files.len(),
        manifest: payload.manifest,
        restored_db_path,
        was_encrypted: payload.is_encrypted,
    })
}

/// Restaura atómicamente un snapshot leyendo desde un archivo en disco. `passphrase` se trata igual
/// que en [`restore_snapshot_bytes_atomic`].
pub fn restore_snapshot_file_atomic(
    archive_path: impl AsRef<Path>,
    target_db_path: impl AsRef<Path>,
    target_media_dir: impl AsRef<Path>,
    passphrase: Option<&str>,
) -> Result<RestoreReport, BackupError> {
    let raw = fs::read(archive_path)?;
    restore_snapshot_bytes_atomic(&raw, target_db_path, target_media_dir, passphrase)
}

fn collect_media_files_recursive(
    root: &Path,
    current: &Path,
    unique_blobs: &mut BTreeMap<String, Vec<u8>>,
    manifest_entries: &mut Vec<ManifestMediaFile>,
) -> Result<(), BackupError> {
    for entry_res in fs::read_dir(current)? {
        let entry = entry_res?;
        let path = entry.path();
        let meta = entry.metadata()?;
        if meta.is_dir() {
            collect_media_files_recursive(root, &path, unique_blobs, manifest_entries)?;
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|_| BackupError::UnsafeArchivePath(path.display().to_string()))?;
            let rel_slash = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let data = fs::read(&path)?;
            let b3 = hex_lower(&blake3_256(&data));
            let s256 = sha256_hex(&data);
            let size_bytes = u64::try_from(data.len()).unwrap_or(0);

            unique_blobs.entry(b3.clone()).or_insert(data);
            manifest_entries.push(ManifestMediaFile {
                rel_path: rel_slash,
                blob_blake3: b3,
                sha256_hash: s256,
                size_bytes,
            });
        }
    }
    Ok(())
}

fn append_tar_entry(
    builder: &mut Builder<&mut Vec<u8>>,
    rel_path: &str,
    data: &[u8],
) -> Result<(), BackupError> {
    let mut header = Header::new_gnu();
    header.set_size(u64::try_from(data.len()).unwrap_or(0));
    header.set_mode(0o644);
    header.set_mtime(0); // reproducible
    header.set_cksum();
    builder.append_data(&mut header, rel_path, Cursor::new(data))?;
    Ok(())
}

fn validate_safe_relative_path(path: &Path) -> Result<String, BackupError> {
    let mut parts = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Normal(seg) => {
                parts.push(seg.to_string_lossy().into_owned());
            }
            _ => {
                return Err(BackupError::UnsafeArchivePath(path.display().to_string()));
            }
        }
    }
    if parts.is_empty() {
        return Err(BackupError::UnsafeArchivePath(String::new()));
    }
    Ok(parts.join("/"))
}

/// Exporta de forma atómica (`temp file` + `rename`) un paquete `.cocina` en el disco local.
pub fn export_cocina_file_atomic(
    bundle: &recetario_domain::ShareBundleV1,
    dest_path: &Path,
    passphrase: Option<&str>,
    argon2_params: Argon2BackupParams,
) -> Result<usize, BackupError> {
    let bytes = recetario_crypto::export_cocina_bundle(bundle, passphrase, argon2_params)?;
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_path = dest_path.with_extension(format!("cocina.tmp.{}", new_uuid_v7()));
    {
        let mut f = File::create(&tmp_path)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp_path, dest_path)?;
    Ok(bytes.len())
}

/// Lee e importa un archivo `.cocina` desde el disco local.
pub fn import_cocina_file(
    src_path: &Path,
    passphrase: Option<&str>,
) -> Result<recetario_domain::ShareBundleV1, BackupError> {
    let bytes = fs::read(src_path)?;
    Ok(recetario_crypto::import_cocina_bundle(&bytes, passphrase)?)
}

fn current_unix_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(0))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use recetario_domain::{
        Difficulty, DishCategory, FlavorProfile, IngredientItem, RecipeDocV1, ScalingMode,
        ShareBundleV1, SharedRecipeEntry, StepItem,
    };

    fn recipe(title: &str) -> RecipeDocV1 {
        RecipeDocV1 {
            schema_version: 1,
            id: new_uuid_v7(),
            title: title.to_string(),
            author_note: Some("Remover sin parar".to_string()),
            servings_base: 4,
            prep_minutes: 10,
            cook_minutes: 25,
            difficulty: Difficulty::Easy,
            category: DishCategory::Main,
            flavors: FlavorProfile {
                sweet: 0,
                salty: 3,
                sour: 0,
                bitter: 0,
                umami: 2,
                spicy: 0,
            },
            ingredients: vec![IngredientItem {
                id: new_uuid_v7(),
                display_text: "300 g de arroz".to_string(),
                canonical_food_id: Some("arroz".to_string()),
                quantity_value: Some(300.0),
                quantity_unit: Some("g".to_string()),
                normalized_grams: Some(300.0),
                scaling_mode: ScalingMode::Linear,
                optional: false,
            }],
            steps: vec![StepItem {
                step_number: 1,
                instruction: "Cocer el arroz 18 minutos.".to_string(),
                timer_seconds: Some(1_080),
                temperature_celsius: None,
            }],
        }
    }

    #[test]
    fn cocina_file_is_written_atomically_and_reads_back_with_and_without_passphrase() {
        let dir = std::env::temp_dir().join(format!("cocinametu-sync-{}", new_uuid_v7()));
        let bundle = ShareBundleV1::pack(
            Some("Arroces de casa".to_string()),
            Some("Mamá".to_string()),
            ["Arroz al horno", "Arroz con leche", "Arroz a banda"]
                .into_iter()
                .map(|title| SharedRecipeEntry {
                    doc: recipe(title),
                    cover_webp: None,
                })
                .collect(),
            1_800_000_000,
        );

        // La carpeta de destino se crea si no existe y no queda ningún archivo temporal.
        let plain_path = dir.join("nivel").join("arroces.cocina");
        let written = export_cocina_file_atomic(
            &bundle,
            &plain_path,
            None,
            Argon2BackupParams::interactive_fast(),
        )
        .expect("exportar");
        assert_eq!(
            fs::metadata(&plain_path).expect("archivo").len(),
            written as u64
        );
        let names: Vec<String> = fs::read_dir(dir.join("nivel"))
            .expect("listar")
            .map(|entry| {
                entry
                    .expect("entrada")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, ["arroces.cocina"]);
        assert_eq!(
            import_cocina_file(&plain_path, None).expect("importar"),
            bundle
        );

        // Sobrescribir un archivo existente lo sustituye entero.
        let single = ShareBundleV1::single(recipe("Arroz negro"), None, None, 1_800_000_100);
        export_cocina_file_atomic(
            &single,
            &plain_path,
            None,
            Argon2BackupParams::interactive_fast(),
        )
        .expect("sobrescribir");
        assert_eq!(
            import_cocina_file(&plain_path, None).expect("importar"),
            single
        );

        let protected_path = dir.join("arroces-protegido.cocina");
        export_cocina_file_atomic(
            &bundle,
            &protected_path,
            Some("azafrán"),
            Argon2BackupParams::interactive_fast(),
        )
        .expect("exportar con contraseña");
        assert_eq!(
            import_cocina_file(&protected_path, Some("azafrán")).expect("importar"),
            bundle
        );
        assert!(import_cocina_file(&protected_path, None).is_err());
        assert!(import_cocina_file(&protected_path, Some("pimentón")).is_err());
        assert!(import_cocina_file(&dir.join("no-existe.cocina"), None).is_err());

        fs::remove_dir_all(&dir).expect("limpiar");
    }

    #[test]
    fn restore_rejects_snapshot_with_newer_schema() {
        let dir = std::env::temp_dir().join(format!("cry24-restore-{}", new_uuid_v7()));
        fs::create_dir_all(&dir).expect("create dir");
        let src_db_path = dir.join("src.sqlite");
        let snapshot_bytes = {
            let db = Database::open(&src_db_path).expect("open src db");
            db.connection()
                .execute_batch(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (99, 0);",
                )
                .expect("bump schema version");
            let (bytes, _) =
                create_snapshot_bytes(&db, None, &BackupProtection::PlainTarZst).expect("snapshot");
            bytes
        };

        // 1. Si no existe destino, devuelve error y no crea la base de destino.
        let missing_dest_db = dir.join("dest_missing").join("recetario.sqlite");
        let missing_dest_media = dir.join("dest_missing").join("media");
        let err = restore_snapshot_bytes_atomic(
            &snapshot_bytes,
            &missing_dest_db,
            &missing_dest_media,
            None,
        )
        .expect_err("must reject newer schema snapshot");
        assert!(matches!(
            err,
            BackupError::Db(DbError::SchemaTooNew { found: 99, .. })
        ));
        assert!(!missing_dest_db.exists());

        // 2. Si existe destino con datos, devuelve error y deja la base intacta.
        let existing_dest_db = dir.join("dest_existing").join("recetario.sqlite");
        let existing_dest_media = dir.join("dest_existing").join("media");
        fs::create_dir_all(existing_dest_db.parent().expect("parent")).expect("mkdir");
        {
            let mut db = Database::open(&existing_dest_db).expect("open dest");
            db.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(
                "Receta intacta",
            )))
            .expect("save existing recipe");
        }
        let original_bytes = fs::read(&existing_dest_db).expect("read original dest");
        let err2 = restore_snapshot_bytes_atomic(
            &snapshot_bytes,
            &existing_dest_db,
            &existing_dest_media,
            None,
        )
        .expect_err("must reject newer schema snapshot over existing db");
        assert!(matches!(
            err2,
            BackupError::Db(DbError::SchemaTooNew { found: 99, .. })
        ));
        assert_eq!(
            fs::read(&existing_dest_db).expect("read after"),
            original_bytes
        );
        let db_after = Database::open(&existing_dest_db).expect("reopen dest");
        let recipes_after = db_after.list_active_recipes().expect("list");
        assert_eq!(recipes_after.len(), 1);
        assert_eq!(recipes_after[0].doc.title, "Receta intacta");

        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn create_snapshot_rejects_content_over_limit() {
        let dir = std::env::temp_dir().join(format!("cry14-over-{}", new_uuid_v7()));
        let media_dir = dir.join("media");
        fs::create_dir_all(&media_dir).expect("create media dir");
        fs::write(media_dir.join("foto.webp"), vec![0xAB_u8; 64 * 1024]).expect("write media");

        let mut db = Database::open_in_memory().expect("open db");
        db.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(
            "Arroz caldoso",
        )))
        .expect("save recipe");

        let limit = 32 * 1024;
        let err = create_snapshot_bytes_with_limit(
            &db,
            Some(&media_dir),
            &BackupProtection::PlainTarZst,
            limit,
        )
        .expect_err("must reject snapshot exceeding limit");

        assert!(
            matches!(
                err,
                BackupError::SnapshotTooLarge { actual, max } if max == limit && actual > limit
            ),
            "unexpected error: {err:?}"
        );

        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn every_created_snapshot_restores() {
        let dir = std::env::temp_dir().join(format!("cry14-ok-{}", new_uuid_v7()));
        let media_dir = dir.join("media");
        fs::create_dir_all(&media_dir).expect("create media dir");
        let photo_bytes = vec![0x42_u8; 16 * 1024];
        fs::write(media_dir.join("portada.webp"), &photo_bytes).expect("write media");

        let mut db = Database::open_in_memory().expect("open db");
        db.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(
            "Paella valenciana",
        )))
        .expect("save recipe");

        // Medir el tamaño exacto del tar sin comprimir y comprobar que el límite justo permite crear y restaurar,
        // mientras que `exact_tar_len - 1` falla al crear.
        let (baseline_bytes, _) = create_snapshot_bytes_with_limit(
            &db,
            Some(&media_dir),
            &BackupProtection::PlainTarZst,
            MAX_BACKUP_ARCHIVE_UNCOMPRESSED_BYTES,
        )
        .expect("baseline snapshot");
        let exact_tar_len =
            decompress_zstd_bounded(&baseline_bytes, MAX_BACKUP_ARCHIVE_UNCOMPRESSED_BYTES)
                .expect("decompress baseline")
                .len();

        let err = create_snapshot_bytes_with_limit(
            &db,
            Some(&media_dir),
            &BackupProtection::PlainTarZst,
            exact_tar_len - 1,
        )
        .expect_err("exact_tar_len - 1 must reject");
        assert!(matches!(
            err,
            BackupError::SnapshotTooLarge { actual, max }
                if actual == exact_tar_len && max == exact_tar_len - 1
        ));

        let (snapshot_bytes, manifest) = create_snapshot_bytes_with_limit(
            &db,
            Some(&media_dir),
            &BackupProtection::PlainTarZst,
            exact_tar_len,
        )
        .expect("snapshot just within limit must succeed");
        assert_eq!(manifest.active_recipes_count, 1);

        let dest_db = dir.join("restored").join("recetario.sqlite");
        let dest_media = dir.join("restored").join("media");
        let report = restore_snapshot_bytes_atomic_with_limit(
            &snapshot_bytes,
            &dest_db,
            &dest_media,
            None,
            exact_tar_len,
        )
        .expect("restore with same limit must succeed");
        assert_eq!(report.restored_media_files, 1);
        assert_eq!(
            fs::read(dest_media.join("portada.webp")).expect("read restored media"),
            photo_bytes
        );

        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn restore_over_open_wal_database_applies_backup_or_fails() {
        let mut src = Database::open_in_memory().expect("open src");
        src.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(
            "Del backup",
        )))
        .expect("save backup recipe");
        let (snap, _) =
            create_snapshot_bytes(&src, None, &BackupProtection::PlainTarZst).expect("snapshot");

        let dir = std::env::temp_dir().join(format!("cry04-wal-{}", new_uuid_v7()));
        fs::create_dir_all(&dir).expect("mkdir");
        let live_path = dir.join("recetario.sqlite");
        let mut live = Database::open(&live_path).expect("open live");
        for i in 0..30 {
            live.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(&format!(
                "Local {i}"
            ))))
            .expect("save local recipe");
        }

        // Mientras la conexión WAL está abierta, restore_snapshot_bytes_atomic debe fallar sin tocar los datos.
        let res = restore_snapshot_bytes_atomic(&snap, &live_path, dir.join("media"), None);
        match res {
            Ok(_) => {
                let db2 = Database::open(&live_path).expect("open db2");
                let titles: Vec<String> = db2
                    .list_active_recipes()
                    .expect("list")
                    .into_iter()
                    .map(|r| r.doc.title)
                    .collect();
                assert_eq!(titles, ["Del backup"]);
            }
            Err(err) => {
                assert!(matches!(err, BackupError::DestinationInUse(_)), "{err:?}");
                let db2 = Database::open(&live_path).expect("open db2");
                assert_eq!(
                    db2.list_active_recipes().expect("list").len(),
                    30,
                    "el destino debe conservar sus 30 recetas"
                );
                drop(db2);
                drop(live);
                let db3 = Database::open(&live_path).expect("open db3");
                assert_eq!(
                    db3.list_active_recipes().expect("list").len(),
                    30,
                    "tras cerrar la conexión antigua debe conservar sus 30 recetas"
                );
            }
        }

        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn restore_into_closed_destination_still_works() {
        let mut src = Database::open_in_memory().expect("open src");
        src.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(
            "Del backup",
        )))
        .expect("save backup recipe");
        let (snap, _) =
            create_snapshot_bytes(&src, None, &BackupProtection::PlainTarZst).expect("snapshot");

        let dir = std::env::temp_dir().join(format!("cry04-closed-{}", new_uuid_v7()));
        fs::create_dir_all(&dir).expect("mkdir");
        let dest_path = dir.join("recetario.sqlite");
        {
            let mut old_db = Database::open(&dest_path).expect("open old");
            for i in 0..5 {
                old_db
                    .save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(&format!(
                        "Vieja {i}"
                    ))))
                    .expect("save old");
            }
        }
        assert!(!sqlite_sidecar_path(&dest_path, "-wal").exists());
        assert!(!sqlite_sidecar_path(&dest_path, "-shm").exists());

        let report = restore_snapshot_bytes_atomic(&snap, &dest_path, dir.join("media"), None)
            .expect("restore into closed destination");
        assert_eq!(report.manifest.active_recipes_count, 1);

        let reopened = Database::open(&dest_path).expect("reopen");
        let titles: Vec<String> = reopened
            .list_active_recipes()
            .expect("list")
            .into_iter()
            .map(|r| r.doc.title)
            .collect();
        assert_eq!(titles, ["Del backup"]);

        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn restore_with_live_connection_replaces_content() {
        let dir = std::env::temp_dir().join(format!("cry04-live-{}", new_uuid_v7()));
        let src_media = dir.join("src_media");
        fs::create_dir_all(&src_media).expect("mkdir src_media");
        fs::write(src_media.join("cover.webp"), b"WEBP-BACKUP").expect("write media");

        let mut src = Database::open_in_memory().expect("open src");
        src.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(
            "Del backup en vivo",
        )))
        .expect("save backup recipe");
        let (snap, _) =
            create_snapshot_bytes(&src, Some(&src_media), &BackupProtection::PlainTarZst)
                .expect("snapshot");

        let live_path = dir.join("recetario.sqlite");
        let dest_media = dir.join("media");
        let mut live = Database::open(&live_path).expect("open live");
        for i in 0..30 {
            live.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(&format!(
                "Local {i}"
            ))))
            .expect("save local");
        }

        let report = restore_snapshot_bytes_into_database(&snap, &mut live, &dest_media, None)
            .expect("live restore");
        assert_eq!(report.manifest.active_recipes_count, 1);
        assert_eq!(report.restored_media_files, 1);
        assert_eq!(
            fs::canonicalize(&report.restored_db_path).expect("canonical restored path"),
            fs::canonicalize(&live_path).expect("canonical live path")
        );
        assert_eq!(
            fs::read(dest_media.join("cover.webp")).expect("read media"),
            b"WEBP-BACKUP"
        );

        let live_titles: Vec<String> = live
            .list_active_recipes()
            .expect("list live")
            .into_iter()
            .map(|r| r.doc.title)
            .collect();
        assert_eq!(live_titles, ["Del backup en vivo"]);

        // Una segunda conexión abierta mientras la viva sigue abierta también ve los datos restaurados.
        let second = Database::open(&live_path).expect("open second");
        let second_titles: Vec<String> = second
            .list_active_recipes()
            .expect("list second")
            .into_iter()
            .map(|r| r.doc.title)
            .collect();
        assert_eq!(second_titles, ["Del backup en vivo"]);
        drop(second);
        drop(live);

        // Y tras cerrar la conexión viva, los datos restaurados permanecen.
        let reopened = Database::open(&live_path).expect("reopen");
        let reopened_titles: Vec<String> = reopened
            .list_active_recipes()
            .expect("list reopened")
            .into_iter()
            .map(|r| r.doc.title)
            .collect();
        assert_eq!(reopened_titles, ["Del backup en vivo"]);

        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn failed_restore_leaves_destination_untouched() {
        let dir = std::env::temp_dir().join(format!("cry23-untouched-{}", new_uuid_v7()));
        let src_media = dir.join("src_media");
        fs::create_dir_all(&src_media).expect("mkdir src_media");
        fs::write(src_media.join("cover.webp"), b"NUEVA").expect("write new media");

        let mut src = Database::open_in_memory().expect("open src");
        src.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(
            "Del backup",
        )))
        .expect("save backup");
        let (snap, _) =
            create_snapshot_bytes(&src, Some(&src_media), &BackupProtection::PlainTarZst)
                .expect("snapshot");

        // Caso 1: fallo al renombrar la base (la ruta de destino es un directorio no vacío)
        let dest = dir.join("dest1");
        let dest_media = dest.join("media");
        fs::create_dir_all(&dest_media).expect("mkdir dest_media");
        fs::write(dest_media.join("cover.webp"), b"ANTIGUA").expect("write old media");
        let dest_db = dest.join("recetario.sqlite");
        fs::create_dir_all(&dest_db).expect("mkdir dest_db");
        fs::write(dest_db.join("ocupado"), b"x").expect("write marker");

        assert!(
            restore_snapshot_bytes_atomic(&snap, &dest_db, &dest_media, None).is_err(),
            "la restauración debe fallar si dest_db es un directorio no vacío"
        );
        assert_eq!(
            fs::read(dest_media.join("cover.webp")).expect("read media"),
            b"ANTIGUA"
        );

        // Caso 2: fallo en el segundo paso (tras sustituir la base) revierte la base anterior y deja media intacta
        let dest2 = dir.join("dest2");
        let dest2_media = dest2.join("media");
        fs::create_dir_all(&dest2_media).expect("mkdir dest2_media");
        fs::write(dest2_media.join("cover.webp"), b"ANTIGUA").expect("write old media 2");
        let dest2_db = dest2.join("recetario.sqlite");
        {
            let mut db = Database::open(&dest2_db).expect("open dest2_db");
            db.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(
                "Receta original",
            )))
            .expect("save original");
        }

        let err = restore_snapshot_bytes_atomic_inner(
            &snap,
            &dest2_db,
            &dest2_media,
            None,
            MAX_BACKUP_ARCHIVE_UNCOMPRESSED_BYTES,
            || {
                Err(BackupError::Io(std::io::Error::other(
                    "fallo simulado al sustituir media",
                )))
            },
        )
        .expect_err("must fail on step 2");
        assert!(matches!(err, BackupError::Io(_)));
        assert_eq!(
            fs::read(dest2_media.join("cover.webp")).expect("read media 2"),
            b"ANTIGUA"
        );
        let db2 = Database::open(&dest2_db).expect("reopen dest2_db");
        let titles: Vec<String> = db2
            .list_active_recipes()
            .expect("list")
            .into_iter()
            .map(|r| r.doc.title)
            .collect();
        assert_eq!(titles, ["Receta original"]);

        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn failed_restore_removes_staging_files() {
        let dir = std::env::temp_dir().join(format!("cry23-clean-{}", new_uuid_v7()));
        let src_media = dir.join("src_media");
        fs::create_dir_all(&src_media).expect("mkdir src_media");
        fs::write(src_media.join("cover.webp"), b"NUEVA").expect("write new media");

        let mut src = Database::open_in_memory().expect("open src");
        src.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(
            "Del backup",
        )))
        .expect("save backup");
        let (snap, _) =
            create_snapshot_bytes(&src, Some(&src_media), &BackupProtection::PlainTarZst)
                .expect("snapshot");

        let dest = dir.join("dest");
        let dest_media = dest.join("media");
        fs::create_dir_all(&dest_media).expect("mkdir dest_media");
        fs::write(dest_media.join("cover.webp"), b"ANTIGUA").expect("write old media");
        let dest_db = dest.join("recetario.sqlite");
        fs::create_dir_all(&dest_db).expect("mkdir dest_db");
        fs::write(dest_db.join("ocupado"), b"x").expect("write marker");

        assert!(restore_snapshot_bytes_atomic(&snap, &dest_db, &dest_media, None).is_err());

        let leftovers: Vec<String> = fs::read_dir(&dest)
            .expect("read_dir")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains("staging") || name.contains("backup"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "no deben quedar archivos ni directorios provisionales: {leftovers:?}"
        );

        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn successful_restore_replaces_media_and_database() {
        let dir = std::env::temp_dir().join(format!("cry23-ok-{}", new_uuid_v7()));
        let src_media = dir.join("src_media");
        fs::create_dir_all(&src_media).expect("mkdir src_media");
        fs::write(src_media.join("cover.webp"), b"NUEVA").expect("write new media");

        let mut src = Database::open_in_memory().expect("open src");
        src.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(
            "Receta restaurada",
        )))
        .expect("save backup");
        let (snap, _) =
            create_snapshot_bytes(&src, Some(&src_media), &BackupProtection::PlainTarZst)
                .expect("snapshot");

        let dest = dir.join("dest");
        let dest_media = dest.join("media");
        fs::create_dir_all(&dest_media).expect("mkdir dest_media");
        fs::write(dest_media.join("cover.webp"), b"ANTIGUA").expect("write old media");
        fs::write(dest_media.join("obsoleta.webp"), b"SOBRA").expect("write obsolete media");
        let dest_db = dest.join("recetario.sqlite");
        {
            let mut old_db = Database::open(&dest_db).expect("open old_db");
            old_db
                .save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(
                    "Receta vieja",
                )))
                .expect("save old");
        }

        let report =
            restore_snapshot_bytes_atomic(&snap, &dest_db, &dest_media, None).expect("restore ok");
        assert_eq!(report.restored_media_files, 1);
        assert_eq!(
            fs::read(dest_media.join("cover.webp")).expect("read new media"),
            b"NUEVA"
        );
        assert!(!dest_media.join("obsoleta.webp").exists());

        let db = Database::open(&dest_db).expect("open restored db");
        let titles: Vec<String> = db
            .list_active_recipes()
            .expect("list")
            .into_iter()
            .map(|r| r.doc.title)
            .collect();
        assert_eq!(titles, ["Receta restaurada"]);

        let leftovers: Vec<String> = fs::read_dir(&dest)
            .expect("read_dir")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains("staging") || name.contains("backup"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "no deben quedar archivos provisionales tras restauración exitosa: {leftovers:?}"
        );

        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn restore_ignores_wal_and_journal_entries_in_archive() {
        let dir = std::env::temp_dir().join(format!("srv17-wal-{}", new_uuid_v7()));
        fs::create_dir_all(&dir).expect("mkdir dir");

        let mut src = Database::open_in_memory().expect("open src");
        src.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(
            "Guiso sin WAL externo",
        )))
        .expect("save backup");
        let (snap, _) =
            create_snapshot_bytes(&src, None, &BackupProtection::PlainTarZst).expect("snapshot");

        // Descomprimir el snapshot válido e inyectar entradas maliciosas `-wal`, `-shm` y `-journal`
        // (p. ej. un WAL con tamaño de página discordante como en RUSTSEC-2026-0459).
        let orig_tar =
            decompress_zstd_bounded(&snap, MAX_BACKUP_ARCHIVE_UNCOMPRESSED_BYTES).expect("unzstd");
        let mut orig_archive = Archive::new(Cursor::new(orig_tar));
        let mut tampered_tar = Vec::new();
        {
            let mut builder = Builder::new(&mut tampered_tar);
            for entry_res in orig_archive.entries().expect("entries") {
                let mut entry = entry_res.expect("entry");
                let path = entry.path().expect("path").into_owned();
                let mut data = Vec::new();
                entry.read_to_end(&mut data).expect("read entry");
                append_tar_entry(&mut builder, &path.to_string_lossy(), &data)
                    .expect("copy tar entry");
            }
            append_tar_entry(
                &mut builder,
                "recetario.sqlite-wal",
                b"MALFORMED_WAL_MISMATCHED_PAGE_SIZE_PAYLOAD",
            )
            .expect("append wal");
            append_tar_entry(
                &mut builder,
                "recetario.sqlite-journal",
                b"MALFORMED_ROLLBACK_JOURNAL_PAYLOAD",
            )
            .expect("append journal");
            append_tar_entry(&mut builder, "recetario.sqlite-shm", b"MALFORMED_SHM")
                .expect("append shm");
            builder.finish().expect("finish tar");
        }
        let tampered_snap = compress_zstd(&tampered_tar).expect("recompress zstd");

        let dest = dir.join("dest");
        let dest_media = dest.join("media");
        let dest_db = dest.join("recetario.sqlite");

        restore_snapshot_bytes_atomic(&tampered_snap, &dest_db, &dest_media, None)
            .expect("restore ignores sidecar sqlite files");

        assert!(dest_db.exists(), "recetario.sqlite debe restaurarse");
        assert!(
            !dest.join("recetario.sqlite-wal").exists(),
            "recetario.sqlite-wal nunca debe escribirse en disco"
        );
        assert!(
            !dest.join("recetario.sqlite-journal").exists(),
            "recetario.sqlite-journal nunca debe escribirse en disco"
        );
        assert!(
            !dest.join("recetario.sqlite-shm").exists(),
            "recetario.sqlite-shm nunca debe escribirse en disco"
        );

        let restored_db = Database::open(&dest_db).expect("open restored db");
        let titles: Vec<String> = restored_db
            .list_active_recipes()
            .expect("list")
            .into_iter()
            .map(|r| r.doc.title)
            .collect();
        assert_eq!(titles, ["Guiso sin WAL externo"]);

        fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// Tar con una única entrada GNU dispersa: 0 bytes almacenados, `real_size` bytes al leerla.
    fn gnu_sparse_tar(real_size: u64) -> Vec<u8> {
        let mut h = [0u8; 512];
        let name = b"media/blobs/x";
        h[..name.len()].copy_from_slice(name);
        h[100..108].copy_from_slice(b"0000644\0"); // modo
        h[108..116].copy_from_slice(b"0000000\0"); // uid
        h[116..124].copy_from_slice(b"0000000\0"); // gid
        h[124..136].copy_from_slice(b"00000000000\0"); // tamaño almacenado = 0
        h[136..148].copy_from_slice(b"00000000000\0"); // mtime
        h[148..156].copy_from_slice(b"        "); // suma de control provisional
        h[156] = b'S'; // tipo GNU sparse
        h[257..265].copy_from_slice(b"ustar  \0"); // marca GNU
        h[386..398].copy_from_slice(format!("{real_size:011o}\0").as_bytes()); // sparse[0].offset
        h[398..410].copy_from_slice(b"00000000000\0"); // sparse[0].numbytes = 0
        h[483..495].copy_from_slice(format!("{real_size:011o}\0").as_bytes()); // realsize
        let sum: u32 = h.iter().map(|b| u32::from(*b)).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        let mut out = h.to_vec();
        out.extend_from_slice(&[0u8; 1024]); // fin de archivo tar
        out
    }

    /// Tar de un snapshot válido con una receta, sin comprimir.
    fn valid_snapshot_tar(title: &str) -> Vec<u8> {
        let mut src = Database::open_in_memory().expect("open src");
        src.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(title)))
            .expect("save recipe");
        let (snap, _) =
            create_snapshot_bytes(&src, None, &BackupProtection::PlainTarZst).expect("snapshot");
        decompress_zstd_bounded(&snap, MAX_BACKUP_ARCHIVE_UNCOMPRESSED_BYTES).expect("unzstd")
    }

    /// Copia las entradas de `tar_bytes` a un tar nuevo y deja que `extra` añada más al final.
    fn tar_with_extra_entries(
        tar_bytes: &[u8],
        extra: impl FnOnce(&mut Builder<&mut Vec<u8>>),
    ) -> Vec<u8> {
        let mut archive = Archive::new(Cursor::new(tar_bytes));
        let mut out = Vec::new();
        {
            let mut builder = Builder::new(&mut out);
            for entry_res in archive.entries().expect("entries") {
                let mut entry = entry_res.expect("entry");
                let path = entry.path().expect("path").into_owned();
                let mut data = Vec::new();
                entry.read_to_end(&mut data).expect("read entry");
                append_tar_entry(&mut builder, &path.to_string_lossy(), &data)
                    .expect("copy tar entry");
            }
            extra(&mut builder);
            builder.finish().expect("finish tar");
        }
        out
    }

    fn restore_tar_into_temp_dir(label: &str, tar_bytes: &[u8]) -> Result<(), BackupError> {
        let dir = std::env::temp_dir().join(format!("cry10-{label}-{}", new_uuid_v7()));
        fs::create_dir_all(&dir).expect("mkdir dir");
        let snap = compress_zstd(tar_bytes).expect("zstd");
        let res = restore_snapshot_bytes_atomic(
            &snap,
            dir.join("recetario.sqlite"),
            dir.join("media"),
            None,
        )
        .map(|_| ());
        fs::remove_dir_all(&dir).expect("cleanup");
        res
    }

    fn dir_entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("read dir")
            .flatten()
            .filter_map(|e| e.file_name().to_str().map(str::to_string))
            .collect();
        names.sort();
        names
    }

    /// Archivos del temporal del sistema con los prefijos que usaban las versiones anteriores.
    fn legacy_temp_entries() -> HashSet<String> {
        fs::read_dir(std::env::temp_dir())
            .map(|entries| {
                entries
                    .flatten()
                    .filter_map(|e| e.file_name().to_str().map(str::to_string))
                    .filter(|name| {
                        LEGACY_TEMP_FILE_PREFIXES
                            .iter()
                            .any(|prefix| name.starts_with(prefix))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn file_database_with_recipe(dir: &Path, title: &str) -> Database {
        fs::create_dir_all(dir).expect("mkdir");
        let mut db = Database::open(dir.join("recetario.sqlite")).expect("open db");
        db.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(title)))
            .expect("save recipe");
        db
    }

    #[test]
    fn snapshot_does_not_write_to_system_temp_dir() {
        let dir = std::env::temp_dir().join(format!("cry13-snap-{}", new_uuid_v7()));
        let db = file_database_with_recipe(&dir, "Fabada");
        let legacy_before = legacy_temp_entries();

        // Con directorio propio: se crea, el archivo intermedio vive dentro y no queda nada al volver.
        let scratch = dir.join("intermedios");
        assert!(!scratch.exists());
        let probe = ScratchFile::create_in(&scratch, "snap").expect("scratch file");
        assert!(probe.path().starts_with(&scratch));
        assert!(probe.path().is_file());
        assert_eq!(probe.dir(), scratch.as_path());
        drop(probe);
        assert!(dir_entries(&scratch).is_empty());

        let (snap, manifest) =
            create_snapshot_bytes_in(&db, None, &BackupProtection::PlainTarZst, &scratch)
                .expect("snapshot");
        assert!(!snap.is_empty());
        assert_eq!(manifest.active_recipes_count, 1);
        assert!(dir_entries(&scratch).is_empty());

        // Sin directorio explícito: junto a la base de datos.
        create_snapshot_bytes(&db, None, &BackupProtection::PlainTarZst).expect("snapshot");
        let default_scratch = dir.join(SCRATCH_DIR_NAME);
        assert!(default_scratch.is_dir());
        assert!(dir_entries(&default_scratch).is_empty());

        // Ningún archivo nuevo con los nombres antiguos en el temporal del sistema.
        let new_legacy: Vec<String> = legacy_temp_entries()
            .difference(&legacy_before)
            .cloned()
            .collect();
        assert!(new_legacy.is_empty(), "{new_legacy:?}");

        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn snapshot_scratch_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| fs::metadata(p).expect("metadata").permissions().mode() & 0o777;

        let dir = std::env::temp_dir().join(format!("cry13-private-{}", new_uuid_v7()));
        // Un directorio que ya existía con permisos abiertos queda en 0700.
        let scratch = dir.join("intermedios");
        fs::create_dir_all(&scratch).expect("mkdir");
        fs::set_permissions(&scratch, fs::Permissions::from_mode(0o755)).expect("chmod");

        let file = ScratchFile::create_in(&scratch, "snap").expect("scratch file");
        assert_eq!(mode(&scratch), 0o700);
        assert_eq!(mode(file.path()), 0o600);

        // `VACUUM INTO` escribe en ese archivo y no cambia sus permisos.
        let mut db = Database::open_in_memory().expect("open db");
        db.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe("Pisto")))
            .expect("save recipe");
        let escaped = file.path().to_string_lossy().replace('\'', "''");
        db.connection()
            .execute_batch(&format!("VACUUM INTO '{escaped}';"))
            .expect("vacuum into");
        assert!(fs::metadata(file.path()).expect("metadata").len() > 0);
        assert_eq!(mode(file.path()), 0o600);
        let path = file.path().to_path_buf();
        drop(file);
        assert!(!path.exists());

        // Base en memoria: directorio propio 0700 dentro del temporal, que se borra con el archivo.
        let file = ScratchFile::for_database(&db, "snap").expect("scratch file");
        let own_dir = file.dir().to_path_buf();
        assert!(own_dir.starts_with(std::env::temp_dir()));
        assert_ne!(own_dir, std::env::temp_dir());
        assert_eq!(mode(&own_dir), 0o700);
        assert_eq!(mode(file.path()), 0o600);
        drop(file);
        assert!(!own_dir.exists());

        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn snapshot_scratch_file_is_removed_on_error() {
        let dir = std::env::temp_dir().join(format!("cry13-error-{}", new_uuid_v7()));
        let db = file_database_with_recipe(&dir, "Migas");
        let scratch = dir.join("intermedios");

        // Fallo después de `VACUUM INTO`: el límite de tamaño se comprueba con la base ya copiada.
        let err = create_snapshot_bytes_from_scratch(
            &db,
            None,
            &BackupProtection::PlainTarZst,
            1024,
            ScratchFile::create_in(&scratch, "snap").expect("scratch file"),
        )
        .expect_err("a 1 KiB limit must reject the snapshot");
        assert!(
            matches!(err, BackupError::SnapshotTooLarge { .. }),
            "unexpected error: {err:?}"
        );
        assert!(dir_entries(&scratch).is_empty());

        // Fallo en el propio `VACUUM INTO`: el destino ya tiene contenido.
        let occupied = ScratchFile::create_in(&scratch, "snap").expect("scratch file");
        fs::write(occupied.path(), b"contenido previo").expect("write");
        let err = create_snapshot_bytes_from_scratch(
            &db,
            None,
            &BackupProtection::PlainTarZst,
            MAX_BACKUP_ARCHIVE_UNCOMPRESSED_BYTES,
            occupied,
        )
        .expect_err("VACUUM INTO must refuse a non-empty target");
        assert!(
            matches!(err, BackupError::Db(_)),
            "unexpected error: {err:?}"
        );
        assert!(dir_entries(&scratch).is_empty());

        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn restore_into_database_stages_next_to_the_database() {
        let dir = std::env::temp_dir().join(format!("cry13-live-{}", new_uuid_v7()));
        let mut src = Database::open_in_memory().expect("open src");
        src.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(
            "Receta restaurada",
        )))
        .expect("save recipe");
        let (snap, _) =
            create_snapshot_bytes(&src, None, &BackupProtection::PlainTarZst).expect("snapshot");

        let live_dir = dir.join("live");
        let mut live_db = file_database_with_recipe(&live_dir, "Receta anterior");
        let legacy_before = legacy_temp_entries();

        restore_snapshot_bytes_into_database(&snap, &mut live_db, live_dir.join("media"), None)
            .expect("restore into live db");

        let titles: Vec<String> = live_db
            .list_active_recipes()
            .expect("list")
            .into_iter()
            .map(|r| r.doc.title)
            .collect();
        assert_eq!(titles, ["Receta restaurada"]);
        let scratch = live_dir.join(SCRATCH_DIR_NAME);
        assert!(
            scratch.is_dir(),
            "the staging copy goes next to the database"
        );
        assert!(dir_entries(&scratch).is_empty());
        let new_legacy: Vec<String> = legacy_temp_entries()
            .difference(&legacy_before)
            .cloned()
            .collect();
        assert!(new_legacy.is_empty(), "{new_legacy:?}");

        drop(live_db);
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn stale_scratch_files_are_removed() {
        let dir = std::env::temp_dir().join(format!("cry13-stale-{}", new_uuid_v7()));
        let db_path = dir.join("recetario.sqlite");
        let scratch = dir.join(SCRATCH_DIR_NAME);
        fs::create_dir_all(&scratch).expect("mkdir");
        fs::write(scratch.join("snap_resto.sqlite"), b"copia sin cifrar").expect("write");
        fs::write(scratch.join("snap_resto.sqlite-wal"), b"wal").expect("write");
        assert_eq!(
            scratch_dir_for_database_path(&db_path).as_deref(),
            Some(scratch.as_path())
        );

        // Recién creados y con una hora de margen: no se tocan.
        assert_eq!(
            remove_stale_entries(&scratch, Duration::from_secs(3600), |_| true),
            0
        );
        assert_eq!(dir_entries(&scratch).len(), 2);

        // Sin margen: se borran.
        assert_eq!(remove_stale_entries(&scratch, Duration::ZERO, |_| true), 2);
        assert!(dir_entries(&scratch).is_empty());

        // En el temporal del sistema solo se reconocen los nombres de esta app.
        let fake_temp = dir.join("temporal");
        fs::create_dir_all(fake_temp.join("cocinametu-tmp-0191")).expect("mkdir");
        fs::write(
            fake_temp.join("cocinametu-tmp-0191").join("snap_x.sqlite"),
            b"x",
        )
        .expect("write");
        for name in [
            "cocinametu_snap_0191.sqlite",
            "cocinametu_export_db_0191.sqlite",
            "cocinametu_live_staging_0191.sqlite",
            "otra-aplicacion.sqlite",
        ] {
            fs::write(fake_temp.join(name), b"x").expect("write");
        }
        assert_eq!(
            remove_stale_entries(&fake_temp, Duration::ZERO, is_scratch_entry_in_temp_dir),
            4
        );
        assert_eq!(dir_entries(&fake_temp), ["otra-aplicacion.sqlite"]);

        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn backup_protection_debug_hides_passphrase() {
        let protection = BackupProtection::EncryptedPassphrase {
            passphrase: "clave-que-no-debe-imprimirse".to_string().into(),
            params: Argon2BackupParams::default(),
        };
        let shown = format!("{protection:?}");
        assert!(
            !shown.contains("clave-que-no-debe-imprimirse"),
            "Debug must not print the passphrase: {shown}"
        );
        assert!(shown.contains("<oculto>"));
        assert!(shown.contains("65536"), "params are still shown: {shown}");
        assert_eq!(
            format!("{:?}", BackupProtection::PlainTarZst),
            "PlainTarZst"
        );

        // El tipo del campo es `Zeroizing<String>`: esta asignación no compila con otro tipo.
        if let BackupProtection::EncryptedPassphrase { passphrase, .. } = &protection {
            let typed: &Zeroizing<String> = passphrase;
            assert_eq!(typed.as_str(), "clave-que-no-debe-imprimirse");
        }
    }

    #[test]
    fn webdav_config_debug_hides_password() {
        let config = WebDavConfig {
            base_url: "https://nas.example/dav".to_string(),
            username: "familia".to_string(),
            password: "clave-del-nas-que-no-debe-imprimirse".to_string().into(),
        };
        let shown = format!("{config:?}");
        assert!(
            !shown.contains("clave-del-nas-que-no-debe-imprimirse"),
            "Debug must not print the password: {shown}"
        );
        assert!(shown.contains("<oculto>"));
        assert!(shown.contains("familia"));

        let typed: &Zeroizing<String> = &config.password;
        assert_eq!(typed.as_str(), "clave-del-nas-que-no-debe-imprimirse");
    }

    #[test]
    fn restore_rejects_gnu_sparse_entry() {
        // 1536 bytes de tar que declaran una entrada de 520 MiB rellena de ceros.
        let tar_bytes = gnu_sparse_tar(520 * 1024 * 1024);
        assert_eq!(tar_bytes.len(), 1536);

        let started = std::time::Instant::now();
        let err = restore_tar_into_temp_dir("sparse", &tar_bytes)
            .expect_err("a sparse entry must be rejected");
        let elapsed = started.elapsed();

        match err {
            BackupError::InvalidArchive(msg) => assert!(
                msg.contains("tipo no admitido") && msg.contains("GNUSparse"),
                "the error must name the rejected entry type: {msg}"
            ),
            other => panic!("unexpected error: {other:?}"),
        }
        assert!(
            elapsed < std::time::Duration::from_secs(1),
            "the entry must be rejected without reading it; took {elapsed:?}"
        );
    }

    #[test]
    fn restore_rejects_unexpected_entry_type() {
        let base = valid_snapshot_tar("Potaje de vigilia");
        restore_tar_into_temp_dir("tipo-base", &base).expect("the unmodified tar restores");

        let with_symlink = tar_with_extra_entries(&base, |builder| {
            let mut header = Header::new_gnu();
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            header.set_mode(0o644);
            header.set_mtime(0);
            builder
                .append_link(&mut header, "media/blobs/enlace", "/etc/passwd")
                .expect("append symlink");
        });
        let with_directory = tar_with_extra_entries(&base, |builder| {
            let mut header = Header::new_gnu();
            header.set_entry_type(tar::EntryType::Directory);
            header.set_size(0);
            header.set_mode(0o755);
            header.set_mtime(0);
            header.set_cksum();
            builder
                .append_data(&mut header, "media/blobs/carpeta", std::io::empty())
                .expect("append directory");
        });

        for (label, tar_bytes, type_name) in [
            ("enlace", with_symlink, "Symlink"),
            ("carpeta", with_directory, "Directory"),
        ] {
            let err = restore_tar_into_temp_dir(label, &tar_bytes)
                .expect_err("a non-regular entry must be rejected");
            match err {
                BackupError::InvalidArchive(msg) => assert!(
                    msg.contains("tipo no admitido") && msg.contains(type_name),
                    "{label}: the error must name the rejected entry type: {msg}"
                ),
                other => panic!("{label}: unexpected error: {other:?}"),
            }
        }
    }

    #[test]
    fn restore_rejects_entry_with_unexpected_path() {
        let base = valid_snapshot_tar("Cocido montañés");
        let with_unknown = tar_with_extra_entries(&base, |builder| {
            append_tar_entry(builder, "notas.txt", b"contenido ajeno a la copia")
                .expect("append unknown entry");
        });

        let err = restore_tar_into_temp_dir("ruta", &with_unknown)
            .expect_err("an entry outside the backup layout must be rejected");
        match err {
            BackupError::InvalidArchive(msg) => assert!(
                msg.contains("notas.txt"),
                "the error must name the rejected path: {msg}"
            ),
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[test]
    fn restore_rejects_entries_exceeding_total_limit() {
        let tar_bytes = valid_snapshot_tar("Marmitako");
        let mut content_len = 0_usize;
        let mut archive = Archive::new(Cursor::new(tar_bytes.as_slice()));
        for entry_res in archive.entries().expect("entries") {
            let mut entry = entry_res.expect("entry");
            let mut data = Vec::new();
            entry.read_to_end(&mut data).expect("read entry");
            content_len += data.len();
        }
        assert!(content_len > 0);

        let entries = read_snapshot_entries(tar_bytes.clone(), content_len)
            .expect("entries that add up to the limit are accepted");
        assert!(entries.manifest.is_some());
        assert!(entries.sqlite.is_some());

        let err = match read_snapshot_entries(tar_bytes, content_len - 1) {
            Ok(_) => panic!("entries that add up to more than the limit must be rejected"),
            Err(err) => err,
        };
        assert!(
            matches!(
                err,
                BackupError::SnapshotTooLarge { actual, max }
                    if actual == content_len && max == content_len - 1
            ),
            "unexpected error: {err:?}"
        );
    }

    #[test]
    fn restore_over_wal_database_discards_stale_wal() {
        let dir = std::env::temp_dir().join(format!("rust26-stale-wal-{}", new_uuid_v7()));
        fs::create_dir_all(&dir).expect("mkdir dir");

        let mut src = Database::open_in_memory().expect("open src");
        src.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(
            "Receta del backup",
        )))
        .expect("save backup recipe");
        let (snap, _) =
            create_snapshot_bytes(&src, None, &BackupProtection::PlainTarZst).expect("snapshot");

        // Parte 1: base cerrada con -wal y -shm obsoletos en disco (cambios sin consolidar).
        let dest_db = dir.join("recetario.sqlite");
        let dest_media = dir.join("media");
        let (stale_main, stale_wal, stale_shm) = {
            let mut db = Database::open(&dest_db).expect("open wal db");
            db.connection()
                .execute_batch("PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;")
                .expect("disable autocheckpoint");
            for i in 0..5 {
                db.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(&format!(
                    "Cambio WAL sin consolidar {i}"
                ))))
                .expect("save uncommitted wal recipe");
            }
            let wal_path = sqlite_sidecar_path(&dest_db, "-wal");
            let shm_path = sqlite_sidecar_path(&dest_db, "-shm");
            let main_bytes = fs::read(&dest_db).expect("read main db");
            let wal_bytes = fs::read(&wal_path).expect("read wal");
            assert!(
                !wal_bytes.is_empty(),
                "el archivo -wal debe contener páginas sin consolidar"
            );
            let shm_bytes = fs::read(&shm_path).unwrap_or_default();
            (main_bytes, wal_bytes, shm_bytes)
        };
        // Reponer los bytes previos al checkpoint para simular un -wal/-shm huérfano en disco.
        fs::write(&dest_db, stale_main).expect("write stale main");
        fs::write(sqlite_sidecar_path(&dest_db, "-wal"), stale_wal).expect("write stale wal");
        if !stale_shm.is_empty() {
            fs::write(sqlite_sidecar_path(&dest_db, "-shm"), stale_shm).expect("write stale shm");
        }

        restore_snapshot_bytes_atomic(&snap, &dest_db, &dest_media, None)
            .expect("restore over stale wal");

        assert!(!sqlite_sidecar_path(&dest_db, "-wal").exists());
        assert!(!sqlite_sidecar_path(&dest_db, "-shm").exists());
        let reopened = Database::open(&dest_db).expect("open restored db");
        let titles: Vec<String> = reopened
            .list_active_recipes()
            .expect("list restored")
            .into_iter()
            .map(|r| r.doc.title)
            .collect();
        assert_eq!(titles, ["Receta del backup"]);
        drop(reopened);

        // Parte 2: base abierta en modo WAL con cambios sin consolidar restaurada en vivo.
        let live_db_path = dir.join("live_wal.sqlite");
        let live_media = dir.join("live_media");
        let mut live_db = Database::open(&live_db_path).expect("open live wal");
        live_db
            .connection()
            .execute_batch("PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;")
            .expect("disable autocheckpoint on live");
        for i in 0..5 {
            live_db
                .save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(&format!(
                    "Vivo sin consolidar {i}"
                ))))
                .expect("save live wal recipe");
        }
        restore_snapshot_bytes_into_database(&snap, &mut live_db, &live_media, None)
            .expect("restore into live wal db");
        let live_titles: Vec<String> = live_db
            .list_active_recipes()
            .expect("list live")
            .into_iter()
            .map(|r| r.doc.title)
            .collect();
        assert_eq!(live_titles, ["Receta del backup"]);

        fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// Una copia sin cifrar y otra cifrada con `passphrase` de la misma base de una receta.
    fn plain_and_encrypted_snapshots(title: &str, passphrase: &str) -> (Vec<u8>, Vec<u8>) {
        let mut db = Database::open_in_memory().expect("abrir base");
        db.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(title)))
            .expect("guardar receta");
        let (plain, _) =
            create_snapshot_bytes(&db, None, &BackupProtection::PlainTarZst).expect("copia");
        let (encrypted, _) = create_snapshot_bytes(
            &db,
            None,
            &BackupProtection::EncryptedPassphrase {
                passphrase: passphrase.to_string().into(),
                params: Argon2BackupParams::interactive_fast(),
            },
        )
        .expect("copia cifrada");
        (plain, encrypted)
    }

    #[test]
    fn restore_rejects_plain_archive_when_passphrase_given() {
        let dir = std::env::temp_dir().join(format!("cry09-plain-pass-{}", new_uuid_v7()));
        fs::create_dir_all(&dir).expect("crear directorio");
        // Un tercero deja una copia sin cifrar en el lugar de la copia cifrada de la familia.
        let (substituted, _) = plain_and_encrypted_snapshots("Receta sustituida", "otra-clave");
        let dest_db = dir.join("db.sqlite");
        let dest_media = dir.join("media");

        let err = restore_snapshot_bytes_atomic(
            &substituted,
            &dest_db,
            &dest_media,
            Some("contraseña-de-la-familia"),
        )
        .expect_err("una copia sin cifrar no se restaura si se indica contraseña");
        assert!(
            matches!(err, BackupError::UnencryptedArchiveWithPassphrase),
            "{err:?}"
        );
        assert!(!dest_db.exists());
        assert!(!dest_media.exists());

        // La restauración desde archivo y la restauración sobre una base abierta hacen lo mismo.
        let archive_path = dir.join("copia.tar.zst");
        fs::write(&archive_path, &substituted).expect("escribir copia");
        let err = restore_snapshot_file_atomic(
            &archive_path,
            &dest_db,
            &dest_media,
            Some("contraseña-de-la-familia"),
        )
        .expect_err("tampoco desde archivo");
        assert!(matches!(err, BackupError::UnencryptedArchiveWithPassphrase));
        assert!(!dest_db.exists());

        let mut live = Database::open_in_memory().expect("base abierta");
        live.save_recipe(&recetario_db::SaveRecipeInput::from_doc(recipe(
            "Receta de la familia",
        )))
        .expect("guardar receta");
        let err = restore_snapshot_bytes_into_database(
            &substituted,
            &mut live,
            dir.join("media-viva"),
            Some("contraseña-de-la-familia"),
        )
        .expect_err("tampoco sobre una base abierta");
        assert!(matches!(err, BackupError::UnencryptedArchiveWithPassphrase));
        let kept = live.list_active_recipes().expect("listar");
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].doc.title, "Receta de la familia");

        fs::remove_dir_all(&dir).expect("limpiar");
    }

    #[test]
    fn restore_accepts_plain_archive_without_passphrase() {
        let dir = std::env::temp_dir().join(format!("cry09-plain-{}", new_uuid_v7()));
        fs::create_dir_all(&dir).expect("crear directorio");
        let (plain, _) = plain_and_encrypted_snapshots("Arroz al horno", "sin-uso");
        let dest_db = dir.join("db.sqlite");

        let report = restore_snapshot_bytes_atomic(&plain, &dest_db, dir.join("media"), None)
            .expect("una copia sin cifrar se restaura sin contraseña");
        assert!(!report.was_encrypted);
        let restored = Database::open(&dest_db).expect("abrir restaurada");
        let recipes = restored.list_active_recipes().expect("listar");
        assert_eq!(recipes.len(), 1);
        assert_eq!(recipes[0].doc.title, "Arroz al horno");

        drop(restored);
        fs::remove_dir_all(&dir).expect("limpiar");
    }

    #[test]
    fn restore_accepts_encrypted_archive_with_passphrase() {
        let dir = std::env::temp_dir().join(format!("cry09-enc-{}", new_uuid_v7()));
        fs::create_dir_all(&dir).expect("crear directorio");
        let (_, encrypted) = plain_and_encrypted_snapshots("Caldo de Navidad", "clave-abuela");
        let dest_db = dir.join("db.sqlite");
        let dest_media = dir.join("media");

        let err = restore_snapshot_bytes_atomic(&encrypted, &dest_db, &dest_media, None)
            .expect_err("una copia cifrada necesita contraseña");
        assert!(matches!(err, BackupError::PassphraseRequired), "{err:?}");
        let err =
            restore_snapshot_bytes_atomic(&encrypted, &dest_db, &dest_media, Some("otra-clave"))
                .expect_err("con otra contraseña no se abre");
        assert!(
            matches!(
                err,
                BackupError::Crypto(CryptoError::AeadAuthenticationFailed)
            ),
            "{err:?}"
        );
        assert!(!dest_db.exists());

        let report =
            restore_snapshot_bytes_atomic(&encrypted, &dest_db, &dest_media, Some("clave-abuela"))
                .expect("con su contraseña se restaura");
        assert!(report.was_encrypted);
        let restored = Database::open(&dest_db).expect("abrir restaurada");
        let recipes = restored.list_active_recipes().expect("listar");
        assert_eq!(recipes.len(), 1);
        assert_eq!(recipes[0].doc.title, "Caldo de Navidad");

        drop(restored);
        fs::remove_dir_all(&dir).expect("limpiar");
    }
}
