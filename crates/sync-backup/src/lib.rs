#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

pub mod remote;

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use recetario_crypto::{
    blake3_256, compress_zstd, decompress_zstd_bounded, decrypt_backup_with_passphrase,
    encrypt_backup_with_passphrase, Argon2BackupParams, CryptoError,
};
use recetario_db::{Database, DbError};
use recetario_domain::new_uuid_v7;
use serde::{Deserialize, Serialize};
use tar::{Archive, Builder, Header};
use thiserror::Error;

pub use remote::{hex_lower, sha256_hex, WebDavBackupClient, WebDavConfig};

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

    #[error("la copia de seguridad ({actual} bytes sin comprimir) supera el límite máximo soportado ({max} bytes)")]
    SnapshotTooLarge { actual: usize, max: usize },
}

/// Modo de protección criptográfica local de un snapshot `.tar.zst`.
#[derive(Debug, Clone)]
pub enum BackupProtection {
    /// `.tar.zst` sin cifrar (ej. para inspección local rápida).
    PlainTarZst,
    /// `.tar.zst` cifrado con `Argon2id` + `XChaCha20-Poly1305` (256 bits).
    EncryptedPassphrase {
        passphrase: String,
        params: Argon2BackupParams,
    },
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

/// Genera en memoria un snapshot consistente `.tar.zst` (opcionalmente cifrado con `Argon2id` + `XChaCha20-Poly1305`)
/// conteniendo `manifest.json`, una copia limpia de `Database` (`VACUUM INTO`) y los blobs deduplicados de `media_dir`.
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

pub(crate) fn create_snapshot_bytes_with_limit(
    db: &Database,
    media_dir: Option<&Path>,
    protection: &BackupProtection,
    max_uncompressed_bytes: usize,
) -> Result<(Vec<u8>, SnapshotManifest), BackupError> {
    let temp_sql_path =
        std::env::temp_dir().join(format!("cocinametu_snap_{}.sqlite", new_uuid_v7()));
    let escaped_path = temp_sql_path.to_string_lossy().replace('\'', "''");
    let vacuum_res = db
        .connection()
        .execute_batch(&format!("VACUUM INTO '{escaped_path}';"));

    if let Err(err) = vacuum_res {
        let _ = fs::remove_file(&temp_sql_path);
        return Err(BackupError::Db(DbError::from(err)));
    }

    let sqlite_bytes = match fs::read(&temp_sql_path) {
        Ok(b) => {
            let _ = fs::remove_file(&temp_sql_path);
            b
        }
        Err(e) => {
            let _ = fs::remove_file(&temp_sql_path);
            return Err(BackupError::Io(e));
        }
    };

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

/// Restaura de forma atómica y verificada un snapshot `.tar.zst` (plano o cifrado con `Argon2id`)
/// comprobando todos los hashes `BLAKE3` y `SHA-256` en un directorio de *staging* antes de mover los archivos finales.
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
    let is_encrypted = raw_archive_bytes.get(..8) == Some(ENCRYPTED_BACKUP_PREFIX.as_slice());
    let tar_zst_bytes = if is_encrypted {
        let pwd = passphrase.ok_or(BackupError::PassphraseRequired)?;
        decrypt_backup_with_passphrase(raw_archive_bytes, pwd)?
    } else {
        raw_archive_bytes.to_vec()
    };

    let tar_bytes = decompress_zstd_bounded(&tar_zst_bytes, max_uncompressed_bytes)?;

    let mut archive = Archive::new(Cursor::new(tar_bytes));
    let mut manifest_opt: Option<SnapshotManifest> = None;
    let mut sqlite_opt: Option<Vec<u8>> = None;
    let mut blobs: BTreeMap<String, Vec<u8>> = BTreeMap::new();

    for entry_res in archive.entries()? {
        let mut entry = entry_res?;
        let rel_path_str = {
            let p = entry.path()?;
            validate_safe_relative_path(&p)?
        };
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf)?;

        if rel_path_str == "manifest.json" {
            manifest_opt = Some(serde_json::from_slice(&buf)?);
        } else if rel_path_str == "recetario.sqlite" {
            sqlite_opt = Some(buf);
        } else if let Some(blob_hash) = rel_path_str.strip_prefix("media/blobs/") {
            blobs.insert(blob_hash.to_string(), buf);
        }
    }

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

    // 3. Escribir primero en staging y validar que SQLite abre y lee correctamente antes de reemplazar destino
    let dest_db = target_db_path.as_ref();
    if let Some(parent) = dest_db.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let staged_db = dest_db.with_extension(format!("staging.{}", new_uuid_v7()));
    {
        let mut f = File::create(&staged_db)?;
        f.write_all(&sqlite_bytes)?;
        f.sync_all()?;
    }

    // Comprobar apertura limpia de la base restaurada
    let check_res = (|| -> Result<(), BackupError> {
        let check_db = Database::open(&staged_db)?;
        let _ = check_db.list_active_recipes()?;
        // Limpiar archivos WAL/SHM temporales del staging antes del rename atómico
        let _ = check_db
            .connection()
            .execute_batch("PRAGMA journal_mode = DELETE;");
        Ok(())
    })();
    if let Err(err) = check_res {
        let _ = fs::remove_file(&staged_db);
        return Err(err);
    }

    let dest_media = target_media_dir.as_ref();
    fs::create_dir_all(dest_media)?;
    for mf in &manifest.media_files {
        if let Some(blob_data) = blobs.get(&mf.blob_blake3) {
            let final_media_path = dest_media.join(&mf.rel_path);
            if let Some(parent) = final_media_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let tmp_media = final_media_path.with_extension(format!("tmp.{}", new_uuid_v7()));
            {
                let mut f = File::create(&tmp_media)?;
                f.write_all(blob_data)?;
                f.sync_all()?;
            }
            fs::rename(&tmp_media, &final_media_path)?;
        }
    }

    fs::rename(&staged_db, dest_db)?;

    Ok(RestoreReport {
        restored_media_files: manifest.media_files.len(),
        manifest,
        restored_db_path: dest_db.to_path_buf(),
        was_encrypted: is_encrypted,
    })
}

/// Restaura atómicamente un snapshot leyendo desde un archivo en disco.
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
}
