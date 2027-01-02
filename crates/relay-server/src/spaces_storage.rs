//! Almacén de los buzones compartidos (`BUZONES_SPEC.md` §5).
//!
//! El almacén en disco y el de memoria comparten esta implementación: los datos van en una base
//! SQLite (`DATA_DIR/spaces.sqlite`, o una base en memoria) y el contenido cifrado de las recetas en
//! ficheros `DATA_DIR/spaces/ab/<aleatorio>.bin`. Cada versión de una receta usa un fichero nuevo: se
//! escribe antes de confirmar la transacción y el anterior se borra después, así que un corte solo
//! puede dejar ficheros sin fila, que borra la purga.
//!
//! Los permisos los decide [`SpaceState`]. Las columnas de `space_members` son una copia de ese
//! estado para identificar a quien llama sin leerlo entero.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use recetario_crypto::space_wire::{
    JoinStatus, PendingJoinRequest, SpaceChangesResponse, SpaceRecipeChange,
};
use recetario_crypto::spaces::{
    SignedSpaceEvent, SignedSpaceRecipe, SpaceAction, SpaceError, SpaceState, SPACE_MAX_EVENTS,
    SPACE_MAX_MEMBERS,
};
use recetario_crypto::{decode_base64url, XCHACHA20_NONCE_BYTES};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use thiserror::Error;

use crate::storage::{
    count_u64, generate_opaque_id, is_temp_file_name, len_u64, remove_file_if_exists,
    secret_matches, sweep_stale_temp_files, to_i64, to_u64, try_remove_stale_orphan, write_atomic,
    PurgeReport, SecretHash, StorageError,
};

/// Buzones compartidos abiertos que admite el servidor a la vez.
pub const DEFAULT_MAX_SPACES: u64 = 10_000;
/// Recetas sin retirar que admite un buzón.
pub const DEFAULT_SPACE_MAX_RECIPES: u64 = 500;
/// Bytes que puede ocupar un buzón: contenidos, cabeceras y apuntes (500 MiB).
pub const DEFAULT_SPACE_MAX_BYTES: u64 = 500 * 1024 * 1024;
/// Peticiones de entrada sin contestar que admite un buzón.
pub const DEFAULT_SPACE_MAX_REQUESTS: u64 = 20;
/// Apuntes a partir de los que un buzón solo admite bajas, claves nuevas y el cierre. Los que
/// quedan hasta [`SPACE_MAX_EVENTS`] evitan que un buzón lleno no se pueda cerrar.
pub const DEFAULT_SPACE_MAX_EVENTS: u64 = SPACE_MAX_EVENTS - 100;
/// Bytes de disco para todos los buzones compartidos (10 GiB).
pub const DEFAULT_SPACES_MAX_TOTAL_BYTES: u64 = 10 * 1024 * 1024 * 1024;
/// Bytes que puede ocupar el registro de un buzón (64 MiB).
pub const SPACE_MAX_EVENT_LOG_BYTES: u64 = 64 * 1024 * 1024;
/// Días que se guardan una petición de entrada, su rechazo y los datos de un buzón cerrado.
pub const SPACE_RETENTION_SECONDS: i64 = 30 * 86_400;
/// Elementos por página de `changes` si no se indica `limit`.
pub const DEFAULT_SPACE_PAGE_SIZE: usize = 100;
pub const MAX_SPACE_PAGE_SIZE: usize = 200;
/// Bytes a partir de los que se corta una página de `changes`, aunque quepan más elementos.
pub const MAX_SPACE_PAGE_BYTES: usize = 4 * 1024 * 1024;

const AEAD_TAG_BYTES: usize = 16;

/// Comprueba si caben los bytes indicados en la cuota total del servidor.
pub type RoomCheck<'a> = &'a dyn Fn(u64) -> Result<(), StorageError>;

/// Topes de los buzones compartidos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpaceLimits {
    pub max_spaces: u64,
    pub max_members: usize,
    pub max_recipes: u64,
    pub max_space_bytes: u64,
    pub max_requests: u64,
    pub max_events: u64,
    pub max_total_bytes: u64,
}

impl Default for SpaceLimits {
    fn default() -> Self {
        Self {
            max_spaces: DEFAULT_MAX_SPACES,
            max_members: SPACE_MAX_MEMBERS,
            max_recipes: DEFAULT_SPACE_MAX_RECIPES,
            max_space_bytes: DEFAULT_SPACE_MAX_BYTES,
            max_requests: DEFAULT_SPACE_MAX_REQUESTS,
            max_events: DEFAULT_SPACE_MAX_EVENTS,
            max_total_bytes: DEFAULT_SPACES_MAX_TOTAL_BYTES,
        }
    }
}

#[derive(Debug, Error)]
pub enum SpaceStoreError {
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// El buzón no existe, quien llama no es miembro o su token no coincide.
    #[error("no tienes acceso a este buzón")]
    AccessDenied,
    #[error("ya no estás en este buzón")]
    NotActive,
    #[error("no tienes permiso para este cambio")]
    NotAllowed,
    #[error("la firma no es de quien hace la petición")]
    SignerMismatch,
    #[error("el buzón está cerrado")]
    Closed,
    #[error("el buzón ha cambiado; hay que pedir los cambios y repetir la operación")]
    Conflict,
    #[error("la receta está cifrada con una clave anterior; hay que pedir los cambios y cifrarla de nuevo")]
    EpochOutdated,
    #[error("antes de salir hay que nombrar a otra persona encargada")]
    LastAdmin,
    #[error("la receta se ha quitado del buzón y su identificador no se puede volver a usar")]
    RecipeRetired,
    #[error("ya existe un buzón con ese identificador")]
    AlreadyExists,
    #[error("apunte no válido: {0}")]
    InvalidEvent(String),
    #[error("receta no válida: {0}")]
    InvalidRecipe(String),
    #[error("el enlace de invitación no es válido o se ha anulado")]
    InviteNotFound,
    #[error("no hay ninguna petición de entrada con esos datos")]
    RequestNotFound,
    #[error("ese identificador ya se ha usado para entrar en el buzón")]
    RequestConflict,
    #[error("la petición de entrada no se ha aceptado")]
    RequestRejected,
    #[error("esa versión de la receta no está disponible")]
    BlobNotFound,
    #[error("el servidor ya tiene el máximo de {0} buzones")]
    SpaceLimit(u64),
    #[error("el buzón ya tiene el máximo de {0} miembros")]
    MembersFull(usize),
    #[error("el buzón ya tiene el máximo de {0} recetas")]
    RecipesFull(u64),
    #[error("el buzón ha llegado a su máximo de {0} bytes")]
    SpaceFull(u64),
    #[error("el buzón ya tiene el máximo de {0} peticiones sin contestar")]
    RequestsFull(u64),
    #[error("el registro del buzón está lleno; solo admite bajas y el cierre")]
    EventsFull,
    #[error("el servidor no tiene más sitio para buzones")]
    StorageFull,
}

impl From<rusqlite::Error> for SpaceStoreError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Storage(err.into())
    }
}

/// Lo que presenta un miembro en cada petición.
#[derive(Debug, Clone)]
pub struct MemberCredentials {
    pub member_id: String,
    pub token: Vec<u8>,
}

/// Cursores y tamaño de página de `changes`.
#[derive(Debug, Clone, Copy)]
pub struct ChangesPage {
    pub events_after: u64,
    pub recipes_after: u64,
    pub limit: usize,
}

const SPACES_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS spaces (
    space_id          TEXT PRIMARY KEY,
    state             TEXT NOT NULL,
    created_at        INTEGER NOT NULL,
    closed_at         INTEGER,
    last_change       INTEGER NOT NULL DEFAULT 0,
    invite_token_hash BLOB,
    invite_info       TEXT,
    state_bytes       INTEGER NOT NULL,
    event_bytes       INTEGER NOT NULL,
    recipe_bytes      INTEGER NOT NULL DEFAULT 0,
    request_bytes     INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS space_events (
    space_id TEXT NOT NULL,
    seq      INTEGER NOT NULL,
    event    TEXT NOT NULL,
    PRIMARY KEY (space_id, seq)
);

CREATE TABLE IF NOT EXISTS space_members (
    space_id   TEXT NOT NULL,
    member_id  TEXT NOT NULL,
    token_hash BLOB NOT NULL,
    admin      INTEGER NOT NULL,
    left_seq   INTEGER,
    PRIMARY KEY (space_id, member_id)
);

CREATE TABLE IF NOT EXISTS space_recipes (
    space_id     TEXT NOT NULL,
    recipe_id    TEXT NOT NULL,
    change       INTEGER NOT NULL,
    version      INTEGER NOT NULL,
    recipe       TEXT NOT NULL,
    retired      INTEGER NOT NULL,
    blob_id      TEXT,
    size_bytes   INTEGER NOT NULL,
    PRIMARY KEY (space_id, recipe_id)
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_space_recipes_change ON space_recipes (space_id, change);
CREATE INDEX IF NOT EXISTS idx_space_recipes_blob ON space_recipes (blob_id);

CREATE TABLE IF NOT EXISTS space_requests (
    space_id   TEXT NOT NULL,
    member_id  TEXT NOT NULL,
    token_hash BLOB NOT NULL,
    sealed     TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    rejected   INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    PRIMARY KEY (space_id, member_id)
);
CREATE INDEX IF NOT EXISTS idx_space_requests_expires_at ON space_requests (expires_at);
";

enum BlobStore {
    Memory(Mutex<HashMap<String, Vec<u8>>>),
    Disk(PathBuf),
}

impl BlobStore {
    fn disk_path(root: &Path, blob_id: &str) -> PathBuf {
        let shard = blob_id.get(..2).unwrap_or(blob_id);
        root.join(shard).join(format!("{blob_id}.bin"))
    }

    fn put(&self, blob_id: &str, blob: &[u8]) -> Result<(), StorageError> {
        match self {
            Self::Memory(blobs) => {
                blobs
                    .lock()
                    .map_err(|e| StorageError::Lock(e.to_string()))?
                    .insert(blob_id.to_string(), blob.to_vec());
                Ok(())
            }
            Self::Disk(root) => write_atomic(&Self::disk_path(root, blob_id), blob),
        }
    }

    fn get(&self, blob_id: &str) -> Result<Option<Vec<u8>>, StorageError> {
        match self {
            Self::Memory(blobs) => Ok(blobs
                .lock()
                .map_err(|e| StorageError::Lock(e.to_string()))?
                .get(blob_id)
                .cloned()),
            Self::Disk(root) => match fs::read(Self::disk_path(root, blob_id)) {
                Ok(blob) => Ok(Some(blob)),
                Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(err) => Err(err.into()),
            },
        }
    }

    /// Borra contenidos que ya no tienen fila. Si un fichero no se puede borrar, lo hace la purga.
    fn remove(&self, blob_ids: &[String]) {
        match self {
            Self::Memory(blobs) => {
                if let Ok(mut blobs) = blobs.lock() {
                    for blob_id in blob_ids {
                        blobs.remove(blob_id);
                    }
                }
            }
            Self::Disk(root) => {
                for blob_id in blob_ids {
                    if let Err(err) = remove_file_if_exists(&Self::disk_path(root, blob_id)) {
                        eprintln!("No se pudo borrar un contenido de buzón: {err}");
                    }
                }
            }
        }
    }
}

/// Lo que se sabe de quien llama una vez comprobado su token.
struct Caller {
    admin: bool,
    /// Último apunte que puede leer, si ya no está en el buzón.
    left_seq: Option<i64>,
    closed: bool,
}

impl Caller {
    fn active(self) -> Result<Self, SpaceStoreError> {
        if self.left_seq.is_some() {
            return Err(SpaceStoreError::NotActive);
        }
        if self.closed {
            return Err(SpaceStoreError::Closed);
        }
        Ok(self)
    }

    fn active_admin(self) -> Result<Self, SpaceStoreError> {
        let caller = self.active()?;
        if caller.admin {
            Ok(caller)
        } else {
            Err(SpaceStoreError::NotAllowed)
        }
    }
}

pub struct SpaceStorage {
    /// `None` hasta el primer uso de la base en memoria.
    conn: Mutex<Option<Connection>>,
    blobs: BlobStore,
    limits: SpaceLimits,
    /// Bytes ocupados tras la última escritura. La cuota total del servidor los lee sin esperar a
    /// la base de los buzones.
    used_bytes: AtomicU64,
}

fn open_index(path: Option<&Path>) -> Result<Connection, StorageError> {
    let conn = match path {
        Some(path) => Connection::open(path)?,
        None => Connection::open_in_memory()?,
    };
    conn.busy_timeout(Duration::from_secs(5))?;
    // `FULL`: perder el último apunte en un corte de corriente dejaría a los móviles por delante
    // del servidor, y el registro ya no se podría continuar.
    conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL;")?;
    conn.execute_batch(SPACES_SCHEMA_SQL)?;
    Ok(conn)
}

fn total_bytes(conn: &Connection) -> Result<u64, rusqlite::Error> {
    conn.query_row(
        "SELECT COALESCE(SUM(state_bytes + event_bytes + recipe_bytes + request_bytes), 0)
         FROM spaces",
        [],
        |row| row.get(0),
    )
    .map(to_u64)
}

fn hash_from_row(raw: &[u8]) -> Result<SecretHash, StorageError> {
    SecretHash::try_from(raw)
        .map_err(|_| StorageError::Corrupt("huella de token de un buzón".to_string()))
}

fn hash_from_b64(value: &str) -> Option<SecretHash> {
    SecretHash::try_from(decode_base64url(value).ok()?.as_slice()).ok()
}

fn to_json<T: serde::Serialize>(value: &T) -> Result<String, StorageError> {
    serde_json::to_string(value).map_err(|err| StorageError::Corrupt(err.to_string()))
}

fn from_json<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, StorageError> {
    serde_json::from_str(text).map_err(|err| StorageError::Corrupt(err.to_string()))
}

fn authenticate(
    conn: &Connection,
    space_id: &str,
    who: &MemberCredentials,
) -> Result<Caller, SpaceStoreError> {
    let found = conn
        .query_row(
            "SELECT m.token_hash, m.admin, m.left_seq, s.closed_at IS NOT NULL
             FROM space_members AS m JOIN spaces AS s ON s.space_id = m.space_id
             WHERE m.space_id = ?1 AND m.member_id = ?2",
            params![space_id, who.member_id],
            |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    Caller {
                        admin: row.get(1)?,
                        left_seq: row.get(2)?,
                        closed: row.get(3)?,
                    },
                ))
            },
        )
        .optional()?;
    match found {
        Some((hash, caller)) if secret_matches(&who.token, &hash_from_row(&hash)?) => Ok(caller),
        _ => Err(SpaceStoreError::AccessDenied),
    }
}

/// Devuelve el `InviteInfo` cifrado si `token` es el del enlace vigente de un buzón abierto.
fn check_invite(
    conn: &Connection,
    space_id: &str,
    token: &[u8],
) -> Result<String, SpaceStoreError> {
    let found: Option<(Vec<u8>, String)> = conn
        .query_row(
            "SELECT invite_token_hash, invite_info FROM spaces
             WHERE space_id = ?1 AND closed_at IS NULL AND invite_token_hash IS NOT NULL",
            [space_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    match found {
        Some((hash, info)) if secret_matches(token, &hash_from_row(&hash)?) => Ok(info),
        _ => Err(SpaceStoreError::InviteNotFound),
    }
}

fn refresh_request_bytes(conn: &Connection, space_id: &str) -> Result<(), rusqlite::Error> {
    conn.execute(
        "UPDATE spaces SET request_bytes = (
             SELECT COALESCE(SUM(size_bytes), 0) FROM space_requests WHERE space_id = ?1
         ) WHERE space_id = ?1",
        [space_id],
    )
    .map(|_| ())
}

/// Copia a `space_members` lo que el estado dice de `member_id`.
fn sync_member(conn: &Connection, state: &SpaceState, member_id: &str) -> Result<(), StorageError> {
    let Some(member) = state.members.get(member_id) else {
        return Err(StorageError::Corrupt("miembro sin ficha".to_string()));
    };
    let hash = hash_from_b64(&member.card.keys.access_token_hash_b64)
        .ok_or_else(|| StorageError::Corrupt("huella de token de un miembro".to_string()))?;
    let left_seq = (!member.active).then(|| to_i64(state.seq));
    conn.execute(
        "INSERT INTO space_members (space_id, member_id, token_hash, admin, left_seq)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (space_id, member_id) DO UPDATE SET admin = ?4, left_seq = ?5",
        params![
            state.space_id,
            member_id,
            hash.as_slice(),
            member.admin,
            left_seq
        ],
    )?;
    Ok(())
}

fn event_error(err: SpaceError) -> SpaceStoreError {
    match err {
        // El número es el siguiente, pero el formato no admite más apuntes.
        SpaceError::OutOfOrder { expected, actual } if expected == actual => {
            SpaceStoreError::EventsFull
        }
        SpaceError::OutOfOrder { .. } | SpaceError::BrokenChain => SpaceStoreError::Conflict,
        SpaceError::NotAllowed => SpaceStoreError::NotAllowed,
        SpaceError::Closed => SpaceStoreError::Closed,
        SpaceError::LastAdmin => SpaceStoreError::LastAdmin,
        SpaceError::Full { max } => SpaceStoreError::MembersFull(max),
        other => SpaceStoreError::InvalidEvent(other.to_string()),
    }
}

fn recipe_error(err: SpaceError) -> SpaceStoreError {
    match err {
        SpaceError::OutOfOrder { .. } => SpaceStoreError::Conflict,
        SpaceError::NotAllowed => SpaceStoreError::NotAllowed,
        other => SpaceStoreError::InvalidRecipe(other.to_string()),
    }
}

/// Lee filas hasta `limit` elementos o [`MAX_SPACE_PAGE_BYTES`]. Devuelve también si quedan más.
fn read_page<T>(
    rows: impl Iterator<Item = Result<(usize, T), StorageError>>,
    limit: usize,
    used: &mut usize,
) -> Result<(Vec<T>, bool), StorageError> {
    let mut items = Vec::new();
    for row in rows {
        let (bytes, item) = row?;
        // Un elemento entra siempre en una página vacía: si no, el cursor no avanzaría.
        if items.len() >= limit || (*used > 0 && used.saturating_add(bytes) > MAX_SPACE_PAGE_BYTES)
        {
            return Ok((items, true));
        }
        *used = used.saturating_add(bytes);
        items.push(item);
    }
    Ok((items, false))
}

impl SpaceStorage {
    fn new(conn: Option<Connection>, blobs: BlobStore, used_bytes: u64) -> Self {
        Self {
            conn: Mutex::new(conn),
            blobs,
            limits: SpaceLimits::default(),
            used_bytes: AtomicU64::new(used_bytes),
        }
    }

    pub(crate) fn in_memory() -> Self {
        Self::new(None, BlobStore::Memory(Mutex::default()), 0)
    }

    pub(crate) fn on_disk(data_dir: &Path) -> Result<Self, StorageError> {
        let blobs_dir = data_dir.join("spaces");
        fs::create_dir_all(&blobs_dir)?;
        let conn = open_index(Some(&data_dir.join("spaces.sqlite")))?;
        let used_bytes = total_bytes(&conn)?;
        Ok(Self::new(
            Some(conn),
            BlobStore::Disk(blobs_dir),
            used_bytes,
        ))
    }

    pub(crate) fn set_limits(&mut self, limits: SpaceLimits) {
        self.limits = limits;
    }

    pub fn limits(&self) -> SpaceLimits {
        self.limits
    }

    /// Bytes ocupados por los buzones compartidos.
    pub fn used_bytes(&self) -> u64 {
        self.used_bytes.load(Ordering::Acquire)
    }

    fn with_conn<T, E: From<StorageError>>(
        &self,
        operation: impl FnOnce(&mut Connection) -> Result<T, E>,
    ) -> Result<T, E> {
        let mut guard = self
            .conn
            .lock()
            .map_err(|e| StorageError::Lock(e.to_string()))?;
        let slot = &mut *guard;
        let conn = match slot {
            Some(conn) => conn,
            None => slot.insert(open_index(None)?),
        };
        operation(conn)
    }

    /// Ejecuta `operation` en una transacción y actualiza el total de bytes ocupados.
    fn write<T, E: From<StorageError>>(
        &self,
        operation: impl FnOnce(&Transaction<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        self.with_conn(|conn| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(StorageError::from)?;
            let value = operation(&tx)?;
            let used = total_bytes(&tx).map_err(StorageError::from)?;
            tx.commit().map_err(StorageError::from)?;
            self.used_bytes.store(used, Ordering::Release);
            Ok(value)
        })
    }

    fn check_room(
        &self,
        conn: &Connection,
        incoming: u64,
        room: RoomCheck<'_>,
    ) -> Result<(), SpaceStoreError> {
        if total_bytes(conn)?.saturating_add(incoming) > self.limits.max_total_bytes {
            return Err(SpaceStoreError::StorageFull);
        }
        room(incoming).map_err(SpaceStoreError::from)
    }

    // -----------------------------------------------------------------------
    // Registro
    // -----------------------------------------------------------------------

    /// Crea un buzón a partir de su primer apunte. Repetirlo con el mismo apunte no cambia nada.
    pub fn found(
        &self,
        genesis: &SignedSpaceEvent,
        now_unix: i64,
        room: RoomCheck<'_>,
    ) -> Result<u64, SpaceStoreError> {
        let state = SpaceState::from_genesis(genesis)
            .map_err(|err| SpaceStoreError::InvalidEvent(err.to_string()))?;
        let event_json = to_json(genesis)?;
        let state_json = to_json(&state)?;
        let (event_bytes, state_bytes) = (
            len_u64(event_json.as_bytes()),
            len_u64(state_json.as_bytes()),
        );
        self.write(|tx| {
            let existing: Option<String> = tx
                .query_row(
                    "SELECT event FROM space_events WHERE space_id = ?1 AND seq = 1",
                    [&state.space_id],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(existing) = existing {
                let existing: SignedSpaceEvent = from_json(&existing)?;
                return if existing.body == genesis.body {
                    Ok(state.seq)
                } else {
                    Err(SpaceStoreError::AlreadyExists)
                };
            }
            let open: i64 = tx.query_row(
                "SELECT COUNT(*) FROM spaces WHERE closed_at IS NULL",
                [],
                |row| row.get(0),
            )?;
            if to_u64(open) >= self.limits.max_spaces {
                return Err(SpaceStoreError::SpaceLimit(self.limits.max_spaces));
            }
            self.check_room(tx, event_bytes.saturating_add(state_bytes), room)?;
            tx.execute(
                "INSERT INTO spaces (space_id, state, created_at, state_bytes, event_bytes)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    state.space_id,
                    state_json,
                    now_unix,
                    to_i64(state_bytes),
                    to_i64(event_bytes)
                ],
            )?;
            tx.execute(
                "INSERT INTO space_events (space_id, seq, event) VALUES (?1, 1, ?2)",
                params![state.space_id, event_json],
            )?;
            sync_member(tx, &state, &state.founder_id)?;
            Ok(state.seq)
        })
    }

    /// Añade un apunte firmado por quien llama.
    pub fn append_event(
        &self,
        space_id: &str,
        who: &MemberCredentials,
        event: &SignedSpaceEvent,
        now_unix: i64,
        room: RoomCheck<'_>,
    ) -> Result<u64, SpaceStoreError> {
        let event_json = to_json(event)?;
        let event_bytes = len_u64(event_json.as_bytes());
        let (seq, old_blobs) = self.write(|tx| {
            authenticate(tx, space_id, who)?.active()?;
            let body = event
                .parse_body()
                .map_err(|err| SpaceStoreError::InvalidEvent(err.to_string()))?;
            if body.signer != who.member_id {
                return Err(SpaceStoreError::SignerMismatch);
            }
            if body.space_id != space_id || matches!(body.action, SpaceAction::Found { .. }) {
                return Err(SpaceStoreError::InvalidEvent(
                    "el apunte no corresponde a este buzón".to_string(),
                ));
            }

            let (state_json, log_bytes, recipe_bytes): (String, i64, i64) = tx.query_row(
                "SELECT state, event_bytes, recipe_bytes FROM spaces WHERE space_id = ?1",
                [space_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            let mut state: SpaceState = from_json(&state_json)?;
            state.apply(event).map_err(event_error)?;

            let new_state_json = to_json(&state)?;
            let (old_state_bytes, state_bytes) = (
                len_u64(state_json.as_bytes()),
                len_u64(new_state_json.as_bytes()),
            );
            let log_bytes = to_u64(log_bytes).saturating_add(event_bytes);
            self.check_event_limits(&body.action, &state, log_bytes, to_u64(recipe_bytes))?;
            // Salir y cerrar se admiten siempre: liberan sitio y cada miembro lo hace una vez.
            if !matches!(body.action, SpaceAction::Leave {} | SpaceAction::Close {}) {
                let growth = state_bytes.saturating_sub(old_state_bytes);
                self.check_room(tx, event_bytes.saturating_add(growth), room)?;
            }

            tx.execute(
                "INSERT INTO space_events (space_id, seq, event) VALUES (?1, ?2, ?3)",
                params![space_id, to_i64(state.seq), event_json],
            )?;
            tx.execute(
                "UPDATE spaces SET state = ?2, state_bytes = ?3, event_bytes = ?4
                 WHERE space_id = ?1",
                params![
                    space_id,
                    new_state_json,
                    to_i64(state_bytes),
                    to_i64(log_bytes)
                ],
            )?;
            match &body.action {
                SpaceAction::SetInvite { invite } => {
                    let hash = hash_from_b64(&invite.token_hash_b64).ok_or_else(|| {
                        SpaceStoreError::InvalidEvent("huella de la invitación".to_string())
                    })?;
                    tx.execute(
                        "UPDATE spaces SET invite_token_hash = ?2, invite_info = ?3
                         WHERE space_id = ?1",
                        params![space_id, hash.as_slice(), invite.info_b64],
                    )?;
                    tx.execute(
                        "DELETE FROM space_requests WHERE space_id = ?1 AND rejected = 0",
                        [space_id],
                    )?;
                    refresh_request_bytes(tx, space_id)?;
                }
                SpaceAction::Admit { member, .. } => {
                    let member_id = member
                        .keys
                        .member_id()
                        .map_err(|err| SpaceStoreError::InvalidEvent(err.to_string()))?;
                    sync_member(tx, &state, &member_id)?;
                    tx.execute(
                        "DELETE FROM space_requests WHERE space_id = ?1 AND member_id = ?2",
                        params![space_id, member_id],
                    )?;
                    refresh_request_bytes(tx, space_id)?;
                }
                SpaceAction::SetAdmin { member_id, .. } | SpaceAction::Remove { member_id, .. } => {
                    sync_member(tx, &state, member_id)?;
                }
                SpaceAction::Leave {} => sync_member(tx, &state, &body.signer)?,
                SpaceAction::Found { .. }
                | SpaceAction::Rename { .. }
                | SpaceAction::Rekey { .. }
                | SpaceAction::Close {} => {}
            }
            let old_blobs = if state.closed {
                close_space(tx, space_id, now_unix)?
            } else {
                Vec::new()
            };
            Ok::<_, SpaceStoreError>((state.seq, old_blobs))
        })?;
        self.blobs.remove(&old_blobs);
        Ok(seq)
    }

    fn check_event_limits(
        &self,
        action: &SpaceAction,
        state: &SpaceState,
        log_bytes: u64,
        recipe_bytes: u64,
    ) -> Result<(), SpaceStoreError> {
        let leaves = matches!(action, SpaceAction::Leave {} | SpaceAction::Close {});
        if !leaves && log_bytes > SPACE_MAX_EVENT_LOG_BYTES {
            return Err(SpaceStoreError::EventsFull);
        }
        // Un buzón lleno tiene que poder sacar a alguien y cambiar la clave.
        if leaves
            || matches!(
                action,
                SpaceAction::Remove { .. } | SpaceAction::Rekey { .. }
            )
        {
            return Ok(());
        }
        if state.seq > self.limits.max_events {
            return Err(SpaceStoreError::EventsFull);
        }
        if matches!(action, SpaceAction::Admit { .. })
            && state.active_count() > self.limits.max_members
        {
            return Err(SpaceStoreError::MembersFull(self.limits.max_members));
        }
        if log_bytes.saturating_add(recipe_bytes) > self.limits.max_space_bytes {
            return Err(SpaceStoreError::SpaceFull(self.limits.max_space_bytes));
        }
        Ok(())
    }

    /// Apuntes y recetas que han cambiado desde los cursores.
    ///
    /// Las recetas se entregan cuando la página llega al último apunte: así quien las recibe ya
    /// conoce a todos los miembros que las han firmado.
    pub fn changes(
        &self,
        space_id: &str,
        who: &MemberCredentials,
        page: ChangesPage,
        now_unix: i64,
    ) -> Result<SpaceChangesResponse, SpaceStoreError> {
        let limit = page.limit.clamp(1, MAX_SPACE_PAGE_SIZE);
        let fetch = to_i64(count_u64(limit)).saturating_add(1);
        self.with_conn(|conn| {
            let caller = authenticate(conn, space_id, who)?;
            let mut used = 0;
            let (events, more_events) = {
                let mut stmt = conn.prepare(
                    "SELECT event FROM space_events
                     WHERE space_id = ?1 AND seq > ?2 AND seq <= ?3 ORDER BY seq LIMIT ?4",
                )?;
                let rows = stmt.query_map(
                    params![
                        space_id,
                        to_i64(page.events_after),
                        caller.left_seq.unwrap_or(i64::MAX),
                        fetch
                    ],
                    |row| row.get::<_, String>(0),
                )?;
                let rows = rows.map(|row| {
                    let json = row?;
                    Ok((json.len(), from_json::<SignedSpaceEvent>(&json)?))
                });
                read_page(rows, limit, &mut used)?
            };
            let member = caller.left_seq.is_none() && !caller.closed;
            if more_events || !member {
                return Ok(SpaceChangesResponse {
                    events,
                    recipes: Vec::new(),
                    more: more_events,
                    pending_requests: pending_requests(conn, space_id, &caller, now_unix)?,
                });
            }

            let mut stmt = conn.prepare(
                "SELECT change, recipe, size_bytes FROM space_recipes
                 WHERE space_id = ?1 AND change > ?2 ORDER BY change LIMIT ?3",
            )?;
            let rows = stmt.query_map(
                params![space_id, to_i64(page.recipes_after), fetch],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                },
            )?;
            let rows = rows.map(|row| {
                let (change, json, size_bytes) = row?;
                Ok((
                    json.len(),
                    SpaceRecipeChange {
                        change: to_u64(change),
                        recipe: from_json::<SignedSpaceRecipe>(&json)?,
                        size_bytes: to_u64(size_bytes),
                    },
                ))
            });
            let (recipes, more) = read_page(rows, limit, &mut used)?;
            Ok(SpaceChangesResponse {
                events,
                recipes,
                more,
                pending_requests: pending_requests(conn, space_id, &caller, now_unix)?,
            })
        })
    }

    // -----------------------------------------------------------------------
    // Recetas
    // -----------------------------------------------------------------------

    /// Guarda una versión de una receta o su retirada. Devuelve el número del cambio.
    pub fn put_recipe(
        &self,
        space_id: &str,
        who: &MemberCredentials,
        recipe_id: &str,
        recipe: &SignedSpaceRecipe,
        blob: &[u8],
        room: RoomCheck<'_>,
    ) -> Result<u64, SpaceStoreError> {
        let recipe_json = to_json(recipe)?;
        let mut new_blob = None;
        let saved = self.write(|tx| {
            self.put_recipe_in(
                tx,
                space_id,
                who,
                recipe_id,
                (recipe, &recipe_json),
                blob,
                &mut new_blob,
                room,
            )
        });
        match saved {
            Ok((change, old_blob)) => {
                self.blobs.remove(old_blob.as_slice());
                Ok(change)
            }
            Err(err) => {
                self.blobs.remove(new_blob.as_slice());
                Err(err)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn put_recipe_in(
        &self,
        tx: &Transaction<'_>,
        space_id: &str,
        who: &MemberCredentials,
        recipe_id: &str,
        (recipe, recipe_json): (&SignedSpaceRecipe, &str),
        blob: &[u8],
        new_blob: &mut Option<String>,
        room: RoomCheck<'_>,
    ) -> Result<(u64, Option<String>), SpaceStoreError> {
        authenticate(tx, space_id, who)?.active()?;
        let header = recipe
            .parse_header()
            .map_err(|err| SpaceStoreError::InvalidRecipe(err.to_string()))?;
        if header.signer != who.member_id {
            return Err(SpaceStoreError::SignerMismatch);
        }
        if header.space_id != space_id || header.recipe_id != recipe_id {
            return Err(SpaceStoreError::InvalidRecipe(
                "la cabecera no corresponde a esta receta".to_string(),
            ));
        }

        let previous: Option<(String, i64, Option<String>)> = tx
            .query_row(
                "SELECT recipe, size_bytes, blob_id FROM space_recipes
                 WHERE space_id = ?1 AND recipe_id = ?2",
                params![space_id, recipe_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let previous_header = previous
            .as_ref()
            .map(|(json, ..)| {
                from_json::<SignedSpaceRecipe>(json)?
                    .parse_header()
                    .map_err(|err| StorageError::Corrupt(err.to_string()))
            })
            .transpose()?;
        if previous_header
            .as_ref()
            .is_some_and(|header| header.deleted)
        {
            return Err(SpaceStoreError::RecipeRetired);
        }
        let expected = previous_header
            .as_ref()
            .map_or(Some(1), |header| header.version.checked_add(1));
        if expected != Some(header.version) {
            return Err(SpaceStoreError::Conflict);
        }

        let (state_json, log_bytes, recipe_bytes, last_change): (String, i64, i64, i64) = tx
            .query_row(
                "SELECT state, event_bytes, recipe_bytes, last_change FROM spaces
                 WHERE space_id = ?1",
                [space_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )?;
        let state: SpaceState = from_json(&state_json)?;
        if !header.deleted && header.epoch != state.epoch {
            return Err(SpaceStoreError::EpochOutdated);
        }
        state
            .verify_recipe(recipe, previous_header.as_ref())
            .map_err(recipe_error)?;
        // `verify_recipe` admite también a quien fue persona encargada y ya no lo es.
        if header.signer != header.author && !state.is_admin(&header.signer) {
            return Err(SpaceStoreError::NotAllowed);
        }

        if header.deleted {
            if previous.is_none() || !blob.is_empty() || !header.blob_hash_b64.is_empty() {
                return Err(SpaceStoreError::InvalidRecipe(
                    "una retirada no lleva contenido y necesita una versión anterior".to_string(),
                ));
            }
        } else {
            if blob.len() < XCHACHA20_NONCE_BYTES + AEAD_TAG_BYTES {
                return Err(SpaceStoreError::InvalidRecipe(
                    "el contenido está incompleto".to_string(),
                ));
            }
            header
                .check_blob(blob)
                .map_err(|err| SpaceStoreError::InvalidRecipe(err.to_string()))?;
        }

        let (old_bytes, old_blob) = match previous {
            Some((json, size, blob_id)) => (
                len_u64(json.as_bytes()).saturating_add(to_u64(size)),
                blob_id,
            ),
            None => (0, None),
        };
        let blob_bytes = len_u64(blob);
        let new_bytes = len_u64(recipe_json.as_bytes()).saturating_add(blob_bytes);
        let recipe_bytes = to_u64(recipe_bytes)
            .saturating_sub(old_bytes)
            .saturating_add(new_bytes);
        if !header.deleted {
            if previous_header.is_none() {
                let recipes: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM space_recipes WHERE space_id = ?1 AND retired = 0",
                    [space_id],
                    |row| row.get(0),
                )?;
                if to_u64(recipes) >= self.limits.max_recipes {
                    return Err(SpaceStoreError::RecipesFull(self.limits.max_recipes));
                }
            }
            if to_u64(log_bytes).saturating_add(recipe_bytes) > self.limits.max_space_bytes {
                return Err(SpaceStoreError::SpaceFull(self.limits.max_space_bytes));
            }
            self.check_room(tx, new_bytes.saturating_sub(old_bytes), room)?;
            let blob_id = generate_opaque_id()?;
            self.blobs.put(&blob_id, blob)?;
            *new_blob = Some(blob_id);
        }

        let change = last_change.saturating_add(1);
        tx.execute(
            "INSERT OR REPLACE INTO space_recipes
                 (space_id, recipe_id, change, version, recipe, retired, blob_id, size_bytes)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                space_id,
                recipe_id,
                change,
                to_i64(header.version),
                recipe_json,
                header.deleted,
                new_blob.as_deref(),
                to_i64(blob_bytes)
            ],
        )?;
        tx.execute(
            "UPDATE spaces SET last_change = ?2, recipe_bytes = ?3 WHERE space_id = ?1",
            params![space_id, change, to_i64(recipe_bytes)],
        )?;
        Ok((to_u64(change), old_blob))
    }

    /// Contenido cifrado de una receta. Con `version`, solo si es la vigente.
    pub fn recipe_blob(
        &self,
        space_id: &str,
        who: &MemberCredentials,
        recipe_id: &str,
        version: Option<u64>,
    ) -> Result<Vec<u8>, SpaceStoreError> {
        // El fichero se lee sin retener la base. Si entretanto llega otra versión, ya no existe.
        let blob_id = self.with_conn(|conn| {
            authenticate(conn, space_id, who)?.active()?;
            conn.query_row(
                "SELECT blob_id FROM space_recipes
                 WHERE space_id = ?1 AND recipe_id = ?2 AND blob_id IS NOT NULL
                   AND (?3 IS NULL OR version = ?3)",
                params![space_id, recipe_id, version.map(to_i64)],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .ok_or(SpaceStoreError::BlobNotFound)
        })?;
        self.blobs
            .get(&blob_id)?
            .ok_or(SpaceStoreError::BlobNotFound)
    }

    // -----------------------------------------------------------------------
    // Invitación y peticiones de entrada
    // -----------------------------------------------------------------------

    pub fn invite_info(&self, space_id: &str, token: &[u8]) -> Result<String, SpaceStoreError> {
        self.with_conn(|conn| check_invite(conn, space_id, token))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn put_request(
        &self,
        space_id: &str,
        invite_token: &[u8],
        member_id: &str,
        token_hash: SecretHash,
        sealed_b64: &str,
        now_unix: i64,
        room: RoomCheck<'_>,
    ) -> Result<(), SpaceStoreError> {
        self.write(|tx| {
            check_invite(tx, space_id, invite_token)?;
            let is_member: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM space_members WHERE space_id = ?1 AND member_id = ?2)",
                params![space_id, member_id],
                |row| row.get(0),
            )?;
            if is_member {
                return Err(SpaceStoreError::RequestConflict);
            }
            if let Some((hash, rejected)) = live_request(tx, space_id, member_id, now_unix)? {
                if blake3::Hash::from_bytes(hash) != blake3::Hash::from_bytes(token_hash) {
                    return Err(SpaceStoreError::RequestConflict);
                }
                if rejected {
                    return Err(SpaceStoreError::RequestRejected);
                }
            }
            let others: i64 = tx.query_row(
                "SELECT COUNT(*) FROM space_requests
                 WHERE space_id = ?1 AND member_id <> ?2 AND rejected = 0 AND expires_at > ?3",
                params![space_id, member_id, now_unix],
                |row| row.get(0),
            )?;
            if to_u64(others) >= self.limits.max_requests {
                return Err(SpaceStoreError::RequestsFull(self.limits.max_requests));
            }
            let size_bytes = len_u64(sealed_b64.as_bytes());
            self.check_room(tx, size_bytes, room)?;
            tx.execute(
                "INSERT OR REPLACE INTO space_requests
                     (space_id, member_id, token_hash, sealed, size_bytes, created_at, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    space_id,
                    member_id,
                    token_hash.as_slice(),
                    sealed_b64,
                    to_i64(size_bytes),
                    now_unix,
                    now_unix.saturating_add(SPACE_RETENTION_SECONDS)
                ],
            )?;
            refresh_request_bytes(tx, space_id)?;
            Ok(())
        })
    }

    pub fn request_status(
        &self,
        space_id: &str,
        who: &MemberCredentials,
        now_unix: i64,
    ) -> Result<JoinStatus, SpaceStoreError> {
        self.with_conn(|conn| {
            match authenticate(conn, space_id, who) {
                Ok(_) => return Ok(JoinStatus::Admitted),
                Err(SpaceStoreError::AccessDenied) => {}
                Err(err) => return Err(err),
            }
            match live_request(conn, space_id, &who.member_id, now_unix)? {
                Some((hash, rejected)) if secret_matches(&who.token, &hash) => Ok(if rejected {
                    JoinStatus::Rejected
                } else {
                    JoinStatus::Waiting
                }),
                _ => Err(SpaceStoreError::RequestNotFound),
            }
        })
    }

    pub fn list_requests(
        &self,
        space_id: &str,
        who: &MemberCredentials,
        now_unix: i64,
    ) -> Result<Vec<PendingJoinRequest>, SpaceStoreError> {
        self.with_conn(|conn| {
            authenticate(conn, space_id, who)?.active_admin()?;
            let mut stmt = conn.prepare(
                "SELECT member_id, sealed, created_at FROM space_requests
                 WHERE space_id = ?1 AND rejected = 0 AND expires_at > ?2
                 ORDER BY created_at, member_id",
            )?;
            let rows = stmt.query_map(params![space_id, now_unix], |row| {
                Ok(PendingJoinRequest {
                    member_id: row.get(0)?,
                    sealed_b64: row.get(1)?,
                    created_at_unix: row.get(2)?,
                })
            })?;
            rows.collect::<Result<_, _>>()
                .map_err(SpaceStoreError::from)
        })
    }

    /// Una persona encargada no acepta la petición de `member_id`.
    pub fn reject_request(
        &self,
        space_id: &str,
        who: &MemberCredentials,
        member_id: &str,
        now_unix: i64,
    ) -> Result<(), SpaceStoreError> {
        self.write(|tx| {
            authenticate(tx, space_id, who)?.active_admin()?;
            match live_request(tx, space_id, member_id, now_unix)? {
                None => return Err(SpaceStoreError::RequestNotFound),
                Some((_, true)) => return Ok(()),
                Some((_, false)) => {}
            }
            tx.execute(
                "UPDATE space_requests SET rejected = 1, sealed = '', size_bytes = 0, expires_at = ?3
                 WHERE space_id = ?1 AND member_id = ?2",
                params![
                    space_id,
                    member_id,
                    now_unix.saturating_add(SPACE_RETENTION_SECONDS)
                ],
            )?;
            refresh_request_bytes(tx, space_id)?;
            Ok(())
        })
    }

    /// Quien pidió entrar retira su petición.
    pub fn withdraw_request(
        &self,
        space_id: &str,
        who: &MemberCredentials,
        now_unix: i64,
    ) -> Result<(), SpaceStoreError> {
        self.write(|tx| {
            match live_request(tx, space_id, &who.member_id, now_unix)? {
                Some((hash, _)) if secret_matches(&who.token, &hash) => {}
                _ => return Err(SpaceStoreError::RequestNotFound),
            }
            tx.execute(
                "DELETE FROM space_requests WHERE space_id = ?1 AND member_id = ?2",
                params![space_id, who.member_id],
            )?;
            refresh_request_bytes(tx, space_id)?;
            Ok(())
        })
    }

    // -----------------------------------------------------------------------
    // Limpieza
    // -----------------------------------------------------------------------

    /// Borra las peticiones caducadas, los buzones cerrados hace más de 30 días y los ficheros sin
    /// fila que dejó una escritura interrumpida.
    pub(crate) fn purge(
        &self,
        now_unix: i64,
        report: &mut PurgeReport,
    ) -> Result<(), StorageError> {
        let before = self.used_bytes();
        let (spaces, requests) = self.write(|tx| {
            let requests = tx.execute(
                "DELETE FROM space_requests WHERE expires_at <= ?1",
                [now_unix],
            )?;
            if requests > 0 {
                tx.execute(
                    "UPDATE spaces SET request_bytes = (
                         SELECT COALESCE(SUM(r.size_bytes), 0) FROM space_requests AS r
                         WHERE r.space_id = spaces.space_id
                     ) WHERE request_bytes > 0",
                    [],
                )?;
            }
            let cutoff = now_unix.saturating_sub(SPACE_RETENTION_SECONDS);
            for table in [
                "space_events",
                "space_members",
                "space_recipes",
                "space_requests",
            ] {
                tx.execute(
                    &format!(
                        "DELETE FROM {table} WHERE space_id IN
                             (SELECT space_id FROM spaces WHERE closed_at <= ?1)"
                    ),
                    [cutoff],
                )?;
            }
            let spaces = tx.execute("DELETE FROM spaces WHERE closed_at <= ?1", [cutoff])?;
            Ok::<_, StorageError>((count_u64(spaces), count_u64(requests)))
        })?;
        report.spaces_removed += spaces;
        report.space_requests_removed += requests;
        report.bytes_freed += before.saturating_sub(self.used_bytes());
        self.remove_orphan_blobs(now_unix, report)
    }

    fn remove_orphan_blobs(
        &self,
        now_unix: i64,
        report: &mut PurgeReport,
    ) -> Result<(), StorageError> {
        let BlobStore::Disk(root) = &self.blobs else {
            return Ok(());
        };
        sweep_stale_temp_files(root, 1, now_unix, &mut report.stale_temp_files_removed);
        let Ok(shards) = fs::read_dir(root) else {
            return Ok(());
        };
        self.with_conn(|conn| {
            let mut stmt =
                conn.prepare("SELECT EXISTS (SELECT 1 FROM space_recipes WHERE blob_id = ?1)")?;
            for shard in shards.flatten() {
                let Ok(files) = fs::read_dir(shard.path()) else {
                    continue;
                };
                for file in files.flatten() {
                    let name = file.file_name();
                    let name = name.to_string_lossy();
                    if is_temp_file_name(&name) {
                        continue;
                    }
                    let Some(blob_id) = name.strip_suffix(".bin") else {
                        continue;
                    };
                    if !stmt.query_row([blob_id], |row| row.get::<_, bool>(0))? {
                        try_remove_stale_orphan(&file.path(), now_unix, report);
                    }
                }
            }
            Ok(())
        })
    }
}

/// Huella del token y si está rechazada, de una petición que no ha caducado.
fn live_request(
    conn: &Connection,
    space_id: &str,
    member_id: &str,
    now_unix: i64,
) -> Result<Option<(SecretHash, bool)>, SpaceStoreError> {
    let found: Option<(Vec<u8>, bool)> = conn
        .query_row(
            "SELECT token_hash, rejected FROM space_requests
             WHERE space_id = ?1 AND member_id = ?2 AND expires_at > ?3",
            params![space_id, member_id, now_unix],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    found
        .map(|(hash, rejected)| Ok((hash_from_row(&hash)?, rejected)))
        .transpose()
}

fn pending_requests(
    conn: &Connection,
    space_id: &str,
    caller: &Caller,
    now_unix: i64,
) -> Result<u64, SpaceStoreError> {
    if !caller.admin || caller.left_seq.is_some() || caller.closed {
        return Ok(0);
    }
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM space_requests
         WHERE space_id = ?1 AND rejected = 0 AND expires_at > ?2",
        params![space_id, now_unix],
        |row| row.get(0),
    )?;
    Ok(to_u64(count))
}

/// Marca el buzón como cerrado y devuelve los contenidos que hay que borrar tras confirmar.
fn close_space(
    conn: &Connection,
    space_id: &str,
    now_unix: i64,
) -> Result<Vec<String>, SpaceStoreError> {
    let blobs: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT blob_id FROM space_recipes WHERE space_id = ?1 AND blob_id IS NOT NULL",
        )?;
        let rows = stmt.query_map([space_id], |row| row.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    conn.execute("DELETE FROM space_recipes WHERE space_id = ?1", [space_id])?;
    conn.execute("DELETE FROM space_requests WHERE space_id = ?1", [space_id])?;
    conn.execute(
        "UPDATE spaces SET closed_at = ?2, invite_token_hash = NULL, invite_info = NULL,
             recipe_bytes = 0, request_bytes = 0
         WHERE space_id = ?1",
        params![space_id, now_unix],
    )?;
    Ok(blobs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(sizes: &[usize], limit: usize, mut used: usize) -> (Vec<usize>, bool) {
        let rows = sizes.iter().map(|size| Ok((*size, *size)));
        read_page(rows, limit, &mut used).expect("página")
    }

    #[test]
    fn pages_stop_at_the_byte_limit_but_always_advance() {
        let half = MAX_SPACE_PAGE_BYTES / 2;
        assert_eq!(page(&[1, 2, 3], 3, 0), (vec![1, 2, 3], false));
        assert_eq!(page(&[1, 2, 3], 2, 0), (vec![1, 2], true));
        assert_eq!(page(&[half, half, 1], 9, 0), (vec![half, half], true));
        let huge = MAX_SPACE_PAGE_BYTES + 1;
        assert_eq!(page(&[huge, 1], 9, 0), (vec![huge], true));
        // Si los apuntes ya llenan la página, las recetas quedan para la siguiente.
        assert_eq!(page(&[1], 9, MAX_SPACE_PAGE_BYTES), (vec![], true));
    }
}
