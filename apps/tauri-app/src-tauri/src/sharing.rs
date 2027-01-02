//! Compartir e importar recetas (Fase 7, `SHARING_SPEC.md`): enlaces en el servidor propio, archivos
//! `.cocina`, QR directo sin servidor e importación con resolución de conflictos.
//!
//! Las funciones que hablan con el servidor siguen el mismo orden: preparar los datos con el estado
//! bloqueado, soltar el bloqueo, hacer la petición HTTP y volver a bloquear para guardar el resultado.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use recetario_crypto::{
    accept_sync_delta, cover_data_url_from_bytes, decode_base64url, decode_offline_recipe_qr,
    encode_base64url, encode_offline_recipe_qr, export_cocina_bundle, import_cocina_bundle,
    open_share_bundle_v1, parse_share_link, seal_share_bundle_v1, seal_sync_delta,
    verify_and_seal_for_mailbox, Argon2BackupParams, CryptoError, MailboxKeypair, ParsedShareLink,
    SharedPackView, SharedRecipeBundle, SharedRecipeView, SyncDeltaPayloadV1, SyncSender,
    MAX_OFFLINE_QR_BYTES, OFFLINE_QR_PREFIX,
};
use recetario_db::{
    Database, DbError, ImportConflict, ImportOutcome, ImportResolution, PendingSyncOp,
    ShareLinkRecord, StoredRecipe, SyncConflictChange,
};
use recetario_domain::relay_protocol::{
    current_unix_seconds, ListMailboxItemsResponse, ListSyncDeltasResponse, MailboxItemMeta,
    PostSyncDeltaResponse, RegisterMailboxRequest, ShareUploadResponse, DELETE_SECRET_HEADER,
    SYNC_TOKEN_HEADER,
};
use recetario_domain::{
    new_uuid_v7, sanitize_public_hint_title, slugify, ExtractionEngine, RecipeDocV1, ShareBundleV1,
    SharedRecipeEntry, SourceType,
};
use recetario_nutrition::analyze_recipe_nutrition;
use recetario_sync_backup::export_cocina_file_atomic;
use serde::{Deserialize, Serialize};

use super::{
    collaborative_mailbox_row_from_record, cover_path, enqueue_sync_for_active_browsers,
    generate_owner_token_b64, index_recipe_embedding, map_stored_to_card,
    owner_token_hash_from_b64, prepare_save_input, store_cover, CollaborativeMailboxRecord,
    CoreInner, RecipeCardDto, TauriBoundaryError, TauriCoreState, BASE64_STD,
};

/// Servidor que se usa si no se configura otro (`COCINAMETU_RELAY_URL`).
pub const DEFAULT_RELAY_BASE_URL: &str = "https://cocinametu.es";
/// Tamaño máximo de una página web al copiar una receta de internet.
const MAX_WEB_PAGE_BYTES: usize = 8 * 1024 * 1024;
/// Tamaño máximo de un envío, igual al límite de subida del servidor (`SHARING_SPEC.md` §4).
pub const MAX_SHARE_BLOB_BYTES: usize = 5 * 1024 * 1024;
/// Límite máximo de respuesta JSON al descargar deltas pendientes de un canal `/v1/sync/{channel_id}`.
pub const MAX_SYNC_PULL_BYTES: usize = 24 * 1024 * 1024;
/// Importaciones abiertas a la vez pendientes de confirmar; al superarlo se descarta la más antigua.
const MAX_PENDING_IMPORTS: usize = 4;
pub(crate) const HTTP_TIMEOUT: Duration = Duration::from_secs(25);
/// Tamaño máximo aceptado para la clave pública de un buzón descargada del servidor.
const MAX_MAILBOX_PUBKEY_BYTES: usize = 4 * 1024;
/// Tamaño máximo de la respuesta paginada de metadatos `GET /v1/mailbox/{box_id}/items`.
pub const MAX_MAILBOX_LIST_BYTES: usize = 2 * 1024 * 1024;
/// Tamaño máximo de un sobre cifrado individual descargado desde `GET /v1/mailbox/{box_id}/items/{item_id}`.
pub const MAX_MAILBOX_ITEM_BYTES: usize = MAX_SHARE_BLOB_BYTES + 64 * 1024;

const MSG_OFFLINE: &str =
    "No se pudo conectar con el servidor de CocinameTu. Comprueba tu conexión a internet e inténtalo de nuevo.";
const MSG_TOO_LARGE: &str =
    "El envío es demasiado grande. Quita alguna receta o alguna foto e inténtalo de nuevo.";
const MSG_NOT_A_COCINA_FILE: &str = "Este archivo no es un archivo de recetas de CocinameTu.";

/// Recetas a compartir, con nombre de envío y remitente opcionales.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShareRequestDto {
    pub recipe_ids: Vec<String>,
    #[serde(default)]
    pub bundle_title: Option<String>,
    #[serde(default)]
    pub shared_by: Option<String>,
    /// Fotos ya reducidas por la interfaz (data URL), por `id` de receta.
    #[serde(default)]
    pub covers: HashMap<String, String>,
    /// Solo para enlaces: enviar al servidor un título en claro para la vista previa del chat.
    #[serde(default)]
    pub public_preview: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareLinkDto {
    pub share_id: String,
    pub share_url: String,
    pub label: String,
    pub recipe_ids: Vec<String>,
    pub recipe_count: usize,
    pub public_hint_title: Option<String>,
    pub created_at_unix: i64,
    pub expires_at_unix: i64,
    pub can_revoke: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CocinaFileExportDto {
    pub filename: String,
    pub saved_path: Option<String>,
    pub bytes_b64: Option<String>,
    pub byte_length: usize,
    pub recipe_count: usize,
    pub password_protected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfflineQrDto {
    pub fits: bool,
    pub view_box_size: i32,
    pub path_d: String,
    pub byte_length: usize,
    pub max_bytes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ImportSourceDto {
    /// Texto pegado o leído de un QR: un enlace `…/s/{id}#{clave}` o un contenido `COCINA1:`.
    Text { text: String },
    CocinaFile {
        bytes_b64: String,
        #[serde(default)]
        passphrase: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportPreviewRecipeDto {
    pub index: usize,
    /// Solo en los cambios de un ordenador: identifica el conflicto guardado que se enseña.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_id: Option<String>,
    pub card: RecipeCardDto,
    pub conflict: ImportConflict,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportPreviewDto {
    pub import_token: String,
    pub bundle_title: Option<String>,
    pub shared_by: Option<String>,
    pub recipes: Vec<ImportPreviewRecipeDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ImportPreviewOutcomeDto {
    Ready { preview: ImportPreviewDto },
    PassphraseRequired,
    WrongPassphrase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportChoiceDto {
    Save,
    SaveAsFamilyVariant,
    UpdateExisting,
    Skip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportDecisionDto {
    pub index: usize,
    pub choice: ImportChoiceDto,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ImportResultDto {
    pub saved: Vec<RecipeCardDto>,
    pub saved_new: u32,
    pub saved_as_variant: u32,
    pub updated: u32,
    pub already_present: u32,
    pub skipped: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncPullResultDto {
    pub saved_new: u32,
    pub already_present: u32,
    pub deleted: u32,
    pub conflicts_count: u32,
    pub import_previews: Vec<ImportPreviewDto>,
    pub revoked_channels: Vec<String>,
    pub updated_recipes: Vec<RecipeCardDto>,
    /// Deltas del navegador que faltan en la secuencia recibida: puede haberse omitido un cambio.
    pub skipped_deltas: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncPushResultDto {
    pub channels_pushed: u32,
    pub upserted_recipes: u32,
    pub deleted_recipes: u32,
    pub revoked_channels: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollaborativeMailboxDto {
    pub box_id: String,
    pub invite_url: String,
    pub relay_base_url: String,
    pub created_at_unix: i64,
    pub pending_count: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailboxUnreadableItemDto {
    pub item_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MailboxPickupPreviewDto {
    pub box_id: String,
    pub preview: Option<ImportPreviewDto>,
    pub unreadable_items: Vec<MailboxUnreadableItemDto>,
    pub total_fetched: usize,
}

/// Prefijo del `import_token` de los cambios de un ordenador; le siguen los `sync_id` en orden.
const SYNC_TOKEN_PREFIX: &str = "sync:";

/// Paquete abierto y pendiente de que el usuario decida qué guardar.
pub(crate) struct PendingImport {
    token: String,
    bundle: ShareBundleV1,
}

fn invalid_decision() -> TauriBoundaryError {
    sharing_error(
        "invalid_decision",
        "Alguna elección no corresponde con ninguna de las recetas recibidas.",
    )
}

fn sync_bundle(bundle_title: Option<String>, recipes: Vec<SharedRecipeEntry>) -> ShareBundleV1 {
    ShareBundleV1 {
        bundle_version: 1,
        bundle_title,
        shared_by: None,
        exported_at: current_unix_seconds(),
        recipes,
    }
}

/// Cada receta del paquete comparada con el recetario local.
fn preview_recipes(
    inner: &CoreInner,
    bundle: &ShareBundleV1,
) -> Result<Vec<ImportPreviewRecipeDto>, TauriBoundaryError> {
    let mut recipes = Vec::with_capacity(bundle.recipes.len());
    for (index, entry) in bundle.recipes.iter().enumerate() {
        let conflict = inner
            .db
            .detect_import_conflict(&entry.doc)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        let cover = entry
            .cover_webp
            .as_deref()
            .and_then(cover_data_url_from_bytes);
        recipes.push(ImportPreviewRecipeDto {
            index,
            sync_id: None,
            card: preview_card(inner, &entry.doc, cover, bundle.shared_by.as_deref())?,
            conflict,
        });
    }
    Ok(recipes)
}

/// Canal, nombre del ordenador y sus conflictos por `sync_id`.
type ChannelConflicts = (String, String, Vec<(String, SharedRecipeEntry)>);

/// Envío cifrado listo para subir, con lo necesario para registrar el enlace después.
struct PreparedShareUpload {
    relay_base_url: String,
    bundle_title: Option<String>,
    shared_by: Option<String>,
    recipe_ids: Vec<String>,
    public_hint_title: Option<String>,
    opaque_blob: Vec<u8>,
    fragment_key_b64: String,
    delete_secret_b64: zeroize::Zeroizing<String>,
    delete_hash_b64: String,
}

pub(crate) fn sharing_error(code: &str, message: &str) -> TauriBoundaryError {
    TauriBoundaryError::Sharing {
        code: code.to_string(),
        message: message.to_string(),
    }
}

pub(crate) fn offline_error() -> TauriBoundaryError {
    sharing_error("offline", MSG_OFFLINE)
}

pub(crate) fn invalid_server_error() -> TauriBoundaryError {
    sharing_error(
        "invalid_server",
        "La dirección del servidor debe empezar por https:// (o http:// si es esta misma máquina).",
    )
}

pub(crate) fn http_client() -> Result<reqwest::Client, TauriBoundaryError> {
    http_client_with_timeout(HTTP_TIMEOUT)
}

pub(crate) fn http_client_with_timeout(
    timeout: Duration,
) -> Result<reqwest::Client, TauriBoundaryError> {
    reqwest::Client::builder()
        .timeout(timeout)
        // El origen se comprueba antes de cada petición. Seguir una redirección enviaría la
        // petición, con sus cabeceras, a un origen que nadie ha comprobado: una respuesta 3xx se
        // trata como un fallo del servidor.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))
}

/// Solo se piden datos a servidores `https://`, o `http://` en la propia máquina (pruebas locales).
pub(crate) fn is_allowed_server_origin(origin: &str) -> bool {
    let (host, loopback_only) = if let Some(host) = origin.strip_prefix("https://") {
        (host, false)
    } else if let Some(host) = origin.strip_prefix("http://") {
        (host, true)
    } else {
        return false;
    };
    // Sin ruta, sin usuario (`usuario@host`) y sin espacios: solo `host` o `host:puerto`.
    if host.is_empty() || host.contains(['/', '@', ' ']) {
        return false;
    }
    if !loopback_only {
        return true;
    }
    let name = match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => name,
        Some(_) => return false,
        None => host,
    };
    matches!(name, "127.0.0.1" | "localhost" | "[::1]")
}

/// Lee el cuerpo de una respuesta sin aceptar más de `max_bytes`.
pub(crate) async fn read_body_bounded(
    mut response: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, TauriBoundaryError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| offline_error())? {
        if body.len().saturating_add(chunk.len()) > max_bytes {
            return Err(sharing_error("too_large", MSG_TOO_LARGE));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Dirección de página si el texto pegado es solo eso; `None` si es el HTML de una página.
pub(crate) fn web_page_url(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.contains(char::is_whitespace) || text.contains('<') {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        Some(text.to_string())
    } else if text.contains('.') {
        Some(format!("https://{text}"))
    } else {
        None
    }
}

/// Máximo de redirecciones al descargar una página web de receta.
const MAX_WEB_REDIRECTS: usize = 5;

fn is_disallowed_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    let is_cgnat = octets[0] == 100 && (octets[1] & 0b1100_0000) == 0b0100_0000;
    let is_benchmark = octets[0] == 198 && (octets[1] & 0b1111_1110) == 18;
    let is_this_network = octets[0] == 0;
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || is_cgnat
        || is_benchmark
        || is_this_network
}

fn is_disallowed_ipv6(ip: Ipv6Addr) -> bool {
    let seg0 = ip.segments()[0];
    let is_unique_local = (seg0 & 0xfe00) == 0xfc00; // fc00::/7
    let is_link_local = (seg0 & 0xffc0) == 0xfe80; // fe80::/10
    if ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || is_unique_local
        || is_link_local
    {
        return true;
    }
    if let Some(v4) = ip.to_ipv4_mapped().or_else(|| ip.to_ipv4()) {
        return is_disallowed_ipv4(v4);
    }
    false
}

fn is_disallowed_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_disallowed_ipv4(v4),
        IpAddr::V6(v6) => is_disallowed_ipv6(v6),
    }
}

fn parse_host_ip(host: &str) -> Option<IpAddr> {
    if let Ok(v4) = host.parse::<Ipv4Addr>() {
        return Some(IpAddr::V4(v4));
    }
    let inner = host.strip_prefix('[')?.strip_suffix(']')?;
    let without_zone = inner.split('%').next().unwrap_or(inner);
    without_zone.parse::<Ipv6Addr>().ok().map(IpAddr::V6)
}

fn is_test_loopback_http(url: &reqwest::Url) -> bool {
    url.scheme() == "http"
        && matches!(
            url.host_str().and_then(parse_host_ip),
            Some(IpAddr::V4(v4)) if v4 == Ipv4Addr::LOCALHOST
        )
}

fn validate_web_page_url(
    url: &reqwest::Url,
    allow_local_http_for_tests: bool,
) -> Result<(), TauriBoundaryError> {
    if !url.username().is_empty() || url.password().is_some() {
        return Err(sharing_error(
            "unsafe_url",
            "Esa dirección web no es válida. Copia la dirección completa e inténtalo de nuevo.",
        ));
    }

    if allow_local_http_for_tests && is_test_loopback_http(url) {
        return Ok(());
    }

    if url.scheme() != "https" {
        return Err(sharing_error(
            "unsafe_url",
            "Solo se pueden descargar recetas desde direcciones seguras (https://).",
        ));
    }

    let Some(host) = url.host_str() else {
        return Err(sharing_error(
            "unsafe_url",
            "Esa dirección web no es válida. Copia la dirección completa e inténtalo de nuevo.",
        ));
    };

    if let Some(ip) = parse_host_ip(host) {
        if is_disallowed_ip(ip) {
            return Err(sharing_error(
                "private_url",
                "Por seguridad no se pueden abrir direcciones privadas o de tu propia red local.",
            ));
        }
        return Ok(());
    }

    let normalized = host.trim_end_matches('.').to_ascii_lowercase();
    if normalized.is_empty()
        || normalized == "localhost"
        || normalized.ends_with(".localhost")
        || normalized == "local"
        || normalized.ends_with(".local")
        || normalized.ends_with(".internal")
    {
        return Err(sharing_error(
            "private_url",
            "Por seguridad no se pueden abrir direcciones privadas o de tu propia red local.",
        ));
    }

    Ok(())
}

fn check_remote_addr_allowed(
    remote: Option<SocketAddr>,
    allow_local_http_for_tests: bool,
) -> Result<(), TauriBoundaryError> {
    if allow_local_http_for_tests {
        return Ok(());
    }
    if let Some(addr) = remote {
        if is_disallowed_ip(addr.ip()) {
            return Err(sharing_error(
                "private_url",
                "Por seguridad no se ha podido abrir esa página porque apunta a una dirección privada o local.",
            ));
        }
    }
    Ok(())
}

/// Descarga la página de una receta. La petición sale del propio dispositivo, sin intermediarios.
pub(crate) async fn download_web_page(url: &str) -> Result<String, TauriBoundaryError> {
    download_web_page_with_options(url, false).await
}

pub(crate) async fn download_web_page_with_options(
    url: &str,
    allow_local_http_for_tests: bool,
) -> Result<String, TauriBoundaryError> {
    let parsed = reqwest::Url::parse(url).map_err(|_| {
        sharing_error(
            "invalid_url",
            "Esa dirección web no es válida. Copia la dirección completa e inténtalo de nuevo.",
        )
    })?;
    validate_web_page_url(&parsed, allow_local_http_for_tests)?;

    let redirect_rejection: Arc<Mutex<Option<TauriBoundaryError>>> = Arc::new(Mutex::new(None));
    let redirect_slot = Arc::clone(&redirect_rejection);
    let redirect_policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() > MAX_WEB_REDIRECTS {
            let err = sharing_error(
                "too_many_redirects",
                "Esa página hace demasiadas redirecciones y no se ha podido abrir.",
            );
            if let Ok(mut guard) = redirect_slot.lock() {
                *guard = Some(err.clone());
            }
            return attempt.error(err);
        }
        if let Err(err) = validate_web_page_url(attempt.url(), allow_local_http_for_tests) {
            let blocked = match err {
                TauriBoundaryError::Sharing { code, .. } if code == "private_url" => sharing_error(
                    "private_url",
                    "La página intentó redirigir a una dirección privada o local y se ha bloqueado por seguridad.",
                ),
                _ => sharing_error(
                    "unsafe_url",
                    "La página intentó redirigir a una dirección no segura (sin https://) y se ha bloqueado.",
                ),
            };
            if let Ok(mut guard) = redirect_slot.lock() {
                *guard = Some(blocked.clone());
            }
            return attempt.error(blocked);
        }
        attempt.follow()
    });

    // Sin `cookies` en Cargo.toml y con redirecciones validadas salto a salto.
    let client = reqwest::Client::builder()
        .timeout(HTTP_TIMEOUT)
        .redirect(redirect_policy)
        .build()
        .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;

    let response = match client
        .get(parsed)
        .header("user-agent", "Mozilla/5.0 (compatible; CocinameTu)")
        .header("accept", "text/html")
        .send()
        .await
    {
        Ok(resp) => resp,
        Err(_) => {
            if let Ok(mut guard) = redirect_rejection.lock() {
                if let Some(err) = guard.take() {
                    return Err(err);
                }
            }
            return Err(sharing_error(
                "page_unreachable",
                "No se ha podido abrir esa página. Comprueba la dirección y la conexión a internet.",
            ));
        }
    };

    check_remote_addr_allowed(response.remote_addr(), allow_local_http_for_tests)?;

    if !response.status().is_success() {
        return Err(sharing_error(
            "page_rejected",
            "Esa página no nos deja leer la receta. Puedes hacerle una foto o escribirla.",
        ));
    }

    if response
        .content_length()
        .is_some_and(|len| len > MAX_WEB_PAGE_BYTES as u64)
    {
        return Err(sharing_error(
            "too_large",
            "Esa página es demasiado grande para poder leer la receta.",
        ));
    }

    let body = read_body_bounded(response, MAX_WEB_PAGE_BYTES)
        .await
        .map_err(|err| match err {
            TauriBoundaryError::Sharing { code, .. } if code == "too_large" => sharing_error(
                "too_large",
                "Esa página es demasiado grande para poder leer la receta.",
            ),
            other => other,
        })?;
    Ok(String::from_utf8_lossy(&body).into_owned())
}

async fn download_share_blob(link: &ParsedShareLink) -> Result<Vec<u8>, TauriBoundaryError> {
    if !is_allowed_server_origin(&link.origin) {
        return Err(sharing_error(
            "unsafe_link",
            "Este enlace no usa una conexión segura (https) y no se puede abrir.",
        ));
    }
    let response = http_client()?
        .get(format!("{}/v1/share/{}", link.origin, link.share_id))
        .send()
        .await
        .map_err(|_| offline_error())?;
    match response.status().as_u16() {
        200 => read_body_bounded(response, MAX_SHARE_BLOB_BYTES + 64 * 1024).await,
        400 | 404 | 410 => Err(sharing_error(
            "link_not_found",
            "Este enlace ya no funciona: ha caducado o lo han anulado.",
        )),
        _ => Err(offline_error()),
    }
}

fn share_link_label(db: &Database, record: &ShareLinkRecord) -> String {
    if let Some(title) = record
        .bundle_title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        return title.to_string();
    }
    match record.recipe_ids.as_slice() {
        [only] => db
            .get_recipe(only)
            .ok()
            .flatten()
            .map_or_else(|| "Receta".to_string(), |stored| stored.doc.title),
        many => format!("{} recetas", many.len()),
    }
}

fn share_link_dto(db: &Database, record: &ShareLinkRecord) -> ShareLinkDto {
    ShareLinkDto {
        share_id: record.share_id.clone(),
        share_url: record.share_url.clone(),
        label: share_link_label(db, record),
        recipe_ids: record.recipe_ids.clone(),
        recipe_count: record.recipe_ids.len(),
        public_hint_title: record.public_hint_title.clone(),
        created_at_unix: record.created_at,
        expires_at_unix: record.expires_at,
        can_revoke: !record.delete_secret_b64.is_empty(),
    }
}

/// Nombre de archivo sin extensión: el nombre del envío o el título de la primera receta.
fn cocina_file_stem(bundle: &ShareBundleV1) -> String {
    let base = bundle
        .bundle_title
        .clone()
        .or_else(|| bundle.recipes.first().map(|entry| entry.doc.title.clone()))
        .unwrap_or_default();
    // `slugify` devuelve solo ASCII, así que cortar por bytes no parte ningún carácter.
    let mut stem = slugify(&base);
    stem.truncate(60);
    let stem = stem.trim_end_matches('-').to_string();
    let extra = bundle.recipes.len().saturating_sub(1);
    if bundle.bundle_title.is_none() && extra > 0 {
        format!("{stem}-y-{extra}-mas")
    } else {
        stem
    }
}

/// Primera ruta libre `stem.cocina`, `stem-2.cocina`, … dentro de `dir`.
fn free_cocina_path(dir: &Path, stem: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.cocina"));
    if !first.exists() {
        return first;
    }
    (2..100)
        .map(|n| dir.join(format!("{stem}-{n}.cocina")))
        .find(|candidate| !candidate.exists())
        .unwrap_or_else(|| dir.join(format!("{stem}-{}.cocina", new_uuid_v7())))
}

fn preview_card(
    inner: &CoreInner,
    doc: &RecipeDocV1,
    cover_data_url: Option<String>,
    shared_by: Option<&str>,
) -> Result<RecipeCardDto, TauriBoundaryError> {
    let report = analyze_recipe_nutrition(doc, &inner.catalog_index)
        .map_err(|e| TauriBoundaryError::Nutrition(e.to_string()))?;
    Ok(RecipeCardDto {
        doc: doc.clone(),
        slug: doc.slug(),
        total_minutes: doc.total_minutes(),
        dietary_flags: report.dietary_flags,
        times_cooked: 0,
        family_rating: None,
        cover_data_url,
        shared_by: shared_by.map(str::to_string),
        variant_of_recipe_id: None,
    })
}

/// Separa un enlace de invitación `{origen}/m/{box_id}#{huella}` en sus tres partes.
fn parse_mailbox_invite(invite_url: &str) -> Option<(String, String, String)> {
    let (before_fragment, fragment) = invite_url.trim().split_once('#')?;
    let (origin, box_id) = before_fragment.trim_end_matches('/').rsplit_once("/m/")?;
    if box_id.is_empty() || box_id.contains('/') || fragment.is_empty() {
        return None;
    }
    Some((origin.to_string(), box_id.to_string(), fragment.to_string()))
}

impl TauriCoreState {
    /// Cambia el servidor al que se suben los enlaces y en el que se crean los buzones.
    pub fn set_relay_base_url(&self, base_url: &str) -> Result<(), TauriBoundaryError> {
        let clean = base_url.trim().trim_end_matches('/');
        if !is_allowed_server_origin(clean) {
            return Err(sharing_error(
                "invalid_server",
                "La dirección del servidor debe empezar por https:// (o http:// si es esta misma máquina).",
            ));
        }
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        guard.relay_base_url = clean.to_string();
        Ok(())
    }

    pub fn relay_base_url(&self) -> Result<String, TauriBoundaryError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        Ok(guard.relay_base_url.clone())
    }

    /// Construye el paquete a enviar con las recetas pedidas tal como están guardadas ahora.
    pub fn build_share_bundle(
        &self,
        request: &ShareRequestDto,
    ) -> Result<ShareBundleV1, TauriBoundaryError> {
        if request.recipe_ids.is_empty() {
            return Err(sharing_error(
                "no_recipes",
                "Elige al menos una receta para compartir.",
            ));
        }
        let guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;

        let mut recipes = Vec::with_capacity(request.recipe_ids.len());
        for recipe_id in &request.recipe_ids {
            let stored = guard
                .db
                .get_recipe(recipe_id)
                .map_err(|e| TauriBoundaryError::Db(e.to_string()))?
                .ok_or_else(|| {
                    sharing_error(
                        "recipe_not_found",
                        "Una de las recetas elegidas ya no existe. Cierra esta ventana y vuelve a intentarlo.",
                    )
                })?;
            recipes.push(SharedRecipeView {
                doc: stored.doc,
                cover_data_url: request.covers.get(recipe_id).cloned(),
            });
        }

        SharedPackView {
            bundle_title: request.bundle_title.clone(),
            shared_by: request.shared_by.clone(),
            exported_at: current_unix_seconds(),
            recipes,
        }
        .into_bundle()
        .map_err(|err| match err {
            CryptoError::InvalidCoverImage(_) => sharing_error(
                "invalid_photo",
                "Una de las fotos no se pudo preparar para el envío. Inténtalo de nuevo.",
            ),
            other => TauriBoundaryError::CryptoOrBackup(other.to_string()),
        })
    }

    fn prepare_share_upload(
        &self,
        request: &ShareRequestDto,
    ) -> Result<PreparedShareUpload, TauriBoundaryError> {
        let bundle = self.build_share_bundle(request)?;
        let public_hint_title = if request.public_preview {
            sanitize_public_hint_title(Some(&bundle.suggested_public_hint_title()))
                .map_err(|e| TauriBoundaryError::Domain(e.to_string()))?
        } else {
            None
        };
        let sealed = seal_share_bundle_v1(&bundle)
            .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
        if sealed.opaque_blob.len() > MAX_SHARE_BLOB_BYTES {
            return Err(sharing_error("too_large", MSG_TOO_LARGE));
        }
        Ok(PreparedShareUpload {
            relay_base_url: self.relay_base_url()?,
            bundle_title: bundle.bundle_title,
            shared_by: bundle.shared_by,
            recipe_ids: request.recipe_ids.clone(),
            public_hint_title,
            opaque_blob: sealed.opaque_blob,
            fragment_key_b64: sealed.fragment_key_b64,
            delete_secret_b64: sealed.delete_secret_b64,
            delete_hash_b64: sealed.delete_token_hash_b64,
        })
    }

    /// Cifra las recetas, sube el paquete al servidor y guarda el enlace para poder anularlo después.
    ///
    /// El servidor recibe el paquete cifrado, la huella del secreto de borrado y, solo si
    /// `public_preview` está activo, un título en claro. La clave va en el fragmento `#` del enlace y
    /// no sale de este dispositivo.
    pub async fn create_share_link(
        &self,
        request: ShareRequestDto,
    ) -> Result<ShareLinkDto, TauriBoundaryError> {
        let upload = self.prepare_share_upload(&request)?;
        let byte_length = upload.opaque_blob.len();

        let query: [(&str, &str); 1] = [("delete_hash", upload.delete_hash_b64.as_str())];
        let boundary = format!("----cocinametu-{}", new_uuid_v7());
        let multipart_body = build_share_multipart_body(
            &boundary,
            &upload.opaque_blob,
            upload.public_hint_title.as_deref(),
        );
        let response = http_client()?
            .post(format!("{}/v1/share", upload.relay_base_url))
            .query(&query)
            .header(
                "content-type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(multipart_body)
            .send()
            .await
            .map_err(|_| offline_error())?;

        let created: ShareUploadResponse = match response.status().as_u16() {
            200 | 201 => response.json().await.map_err(|_| offline_error())?,
            413 => return Err(sharing_error("too_large", MSG_TOO_LARGE)),
            429 => {
                return Err(sharing_error(
                    "too_many_uploads",
                    "Has creado muchos enlaces seguidos. Espera un minuto e inténtalo de nuevo.",
                ))
            }
            507 => {
                return Err(sharing_error(
                    "server_full",
                    "El servidor no admite más envíos ahora mismo. Inténtalo más tarde o envía la receta como archivo.",
                ))
            }
            _ => return Err(offline_error()),
        };

        let record = ShareLinkRecord {
            share_url: format!(
                "{}/s/{}#{}",
                upload.relay_base_url, created.id, upload.fragment_key_b64
            ),
            share_id: created.id,
            relay_base_url: upload.relay_base_url,
            recipe_ids: upload.recipe_ids,
            bundle_title: upload.bundle_title,
            shared_by: upload.shared_by,
            public_hint_title: created.public_hint_title,
            delete_secret_b64: if created.revocable {
                upload.delete_secret_b64.to_string()
            } else {
                String::new()
            },
            byte_length: u64::try_from(byte_length).unwrap_or(u64::MAX),
            created_at: current_unix_seconds(),
            expires_at: created.expires_at_unix,
        };

        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        guard
            .db
            .insert_share_link(&record)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        Ok(share_link_dto(&guard.db, &record))
    }

    /// Enlaces creados desde este dispositivo que aún no han caducado.
    pub fn list_share_links(
        &self,
        recipe_id: Option<&str>,
    ) -> Result<Vec<ShareLinkDto>, TauriBoundaryError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let now = current_unix_seconds();
        guard
            .db
            .purge_expired_share_links(now)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        let records = guard
            .db
            .list_active_share_links(now, recipe_id)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        Ok(records
            .iter()
            .map(|record| share_link_dto(&guard.db, record))
            .collect())
    }

    /// Pide al servidor que borre el paquete y, si lo borra o ya no existía, olvida el enlace.
    pub async fn revoke_share_link(&self, share_id: &str) -> Result<(), TauriBoundaryError> {
        let record = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| TauriBoundaryError::StatePoisoned)?;
            guard
                .db
                .get_share_link(share_id)
                .map_err(|e| TauriBoundaryError::Db(e.to_string()))?
        }
        .ok_or_else(|| sharing_error("link_unknown", "Este enlace ya estaba anulado."))?;

        if record.delete_secret_b64.is_empty() {
            return Err(sharing_error(
                "not_revocable",
                "Este enlace no se puede anular. Dejará de funcionar solo cuando caduque.",
            ));
        }

        let response = http_client()?
            .delete(format!(
                "{}/v1/share/{}",
                record.relay_base_url, record.share_id
            ))
            .header(DELETE_SECRET_HEADER, record.delete_secret_b64.as_str())
            .send()
            .await
            .map_err(|_| offline_error())?;

        match response.status().as_u16() {
            // 404: el servidor ya no lo tiene (caducó o se borró antes); el resultado es el mismo.
            200 | 204 | 404 => {}
            403 => {
                return Err(sharing_error(
                    "revoke_rejected",
                    "El servidor no ha aceptado anular este enlace desde este dispositivo.",
                ))
            }
            _ => return Err(offline_error()),
        }

        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        guard
            .db
            .delete_share_link(share_id)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        Ok(())
    }

    /// Genera un archivo `.cocina`. Con `dest_dir` lo escribe ahí; si no hay carpeta o no se puede
    /// escribir, devuelve el contenido para que la interfaz lo ofrezca como descarga.
    pub fn export_cocina_file(
        &self,
        request: &ShareRequestDto,
        passphrase: Option<&str>,
        dest_dir: Option<&Path>,
    ) -> Result<CocinaFileExportDto, TauriBoundaryError> {
        self.export_cocina_file_with_params(
            request,
            passphrase,
            dest_dir,
            Argon2BackupParams::default(),
        )
    }

    pub fn export_cocina_file_with_params(
        &self,
        request: &ShareRequestDto,
        passphrase: Option<&str>,
        dest_dir: Option<&Path>,
        argon2_params: Argon2BackupParams,
    ) -> Result<CocinaFileExportDto, TauriBoundaryError> {
        let bundle = self.build_share_bundle(request)?;
        let passphrase = passphrase.map(str::trim).filter(|p| !p.is_empty());
        let stem = cocina_file_stem(&bundle);
        let recipe_count = bundle.recipes.len();

        if let Some(dir) = dest_dir {
            let path = free_cocina_path(dir, &stem);
            if let Ok(byte_length) =
                export_cocina_file_atomic(&bundle, &path, passphrase, argon2_params)
            {
                return Ok(CocinaFileExportDto {
                    filename: path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| format!("{stem}.cocina")),
                    saved_path: Some(path.to_string_lossy().into_owned()),
                    bytes_b64: None,
                    byte_length,
                    recipe_count,
                    password_protected: passphrase.is_some(),
                });
            }
        }

        let bytes = export_cocina_bundle(&bundle, passphrase, argon2_params)
            .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
        Ok(CocinaFileExportDto {
            filename: format!("{stem}.cocina"),
            saved_path: None,
            byte_length: bytes.len(),
            bytes_b64: Some(BASE64_STD.encode(&bytes)),
            recipe_count,
            password_protected: passphrase.is_some(),
        })
    }

    /// Genera el QR que contiene la receta completa. Si no cabe, devuelve `fits: false`.
    pub fn encode_offline_qr(
        &self,
        recipe_id: &str,
        shared_by: Option<&str>,
    ) -> Result<OfflineQrDto, TauriBoundaryError> {
        let stored = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| TauriBoundaryError::StatePoisoned)?;
            guard
                .db
                .get_recipe(recipe_id)
                .map_err(|e| TauriBoundaryError::Db(e.to_string()))?
        }
        .ok_or_else(|| sharing_error("recipe_not_found", "Esta receta ya no existe."))?;

        match encode_offline_recipe_qr(&stored.doc, shared_by) {
            Ok(encoded) => Ok(OfflineQrDto {
                fits: true,
                view_box_size: encoded.view_box_size,
                path_d: encoded.path_d,
                byte_length: encoded.byte_length,
                max_bytes: MAX_OFFLINE_QR_BYTES,
            }),
            Err(CryptoError::OfflineQrTooLarge { actual, max_bytes }) => Ok(OfflineQrDto {
                fits: false,
                view_box_size: 0,
                path_d: String::new(),
                byte_length: actual,
                max_bytes,
            }),
            Err(other) => Err(TauriBoundaryError::CryptoOrBackup(other.to_string())),
        }
    }

    /// Abre un enlace, el contenido de un QR o un archivo `.cocina` y prepara la vista previa.
    pub async fn preview_import(
        &self,
        source: ImportSourceDto,
    ) -> Result<ImportPreviewOutcomeDto, TauriBoundaryError> {
        let bundle = match source {
            ImportSourceDto::Text { text } => {
                let trimmed = text.trim();
                if trimmed.starts_with(OFFLINE_QR_PREFIX) {
                    decode_offline_recipe_qr(trimmed).map_err(|_| {
                        sharing_error(
                            "invalid_qr",
                            "No se pudo leer el código. Pide que te lo enseñen de nuevo.",
                        )
                    })?
                } else {
                    let link = parse_share_link(trimmed).ok_or_else(|| {
                        sharing_error(
                            "invalid_link",
                            "Esto no parece un enlace de CocinameTu. Copia el enlace completo, hasta el final.",
                        )
                    })?;
                    let blob = download_share_blob(&link).await?;
                    open_share_bundle_v1(&blob, &link.fragment_key_b64).map_err(|_| {
                        sharing_error(
                            "invalid_link_key",
                            "El enlace está incompleto o dañado. Pide que te lo envíen de nuevo.",
                        )
                    })?
                }
            }
            ImportSourceDto::CocinaFile {
                bytes_b64,
                passphrase,
            } => {
                let bytes = BASE64_STD
                    .decode(bytes_b64.trim())
                    .map_err(|_| sharing_error("not_a_cocina_file", MSG_NOT_A_COCINA_FILE))?;
                match import_cocina_bundle(&bytes, passphrase.as_deref()) {
                    Ok(bundle) => bundle,
                    Err(CryptoError::CocinaPassphraseRequired) => {
                        return Ok(ImportPreviewOutcomeDto::PassphraseRequired)
                    }
                    Err(CryptoError::AeadAuthenticationFailed) => {
                        return Ok(ImportPreviewOutcomeDto::WrongPassphrase)
                    }
                    Err(CryptoError::InvalidCocinaHeader) => {
                        return Err(sharing_error("not_a_cocina_file", MSG_NOT_A_COCINA_FILE))
                    }
                    Err(_) => {
                        return Err(sharing_error(
                            "damaged_file",
                            "El archivo está dañado y no se puede abrir. Pide que te lo envíen de nuevo.",
                        ))
                    }
                }
            }
        };

        self.register_import_preview(bundle)
            .map(|preview| ImportPreviewOutcomeDto::Ready { preview })
    }

    /// Compara cada receta del paquete con el recetario local y deja el paquete pendiente de confirmar.
    pub fn register_import_preview(
        &self,
        bundle: ShareBundleV1,
    ) -> Result<ImportPreviewDto, TauriBoundaryError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;

        let recipes = preview_recipes(&guard, &bundle)?;

        let preview = ImportPreviewDto {
            import_token: new_uuid_v7(),
            bundle_title: bundle.bundle_title.clone(),
            shared_by: bundle.shared_by.clone(),
            recipes,
        };
        if guard.pending_imports.len() >= MAX_PENDING_IMPORTS {
            guard.pending_imports.remove(0);
        }
        guard.pending_imports.push(PendingImport {
            token: preview.import_token.clone(),
            bundle,
        });
        Ok(preview)
    }

    /// Cambios de ordenadores que siguen sin decidir, un aviso por ordenador. No usa la red.
    ///
    /// Se borran los que ya coinciden con la receta del móvil. Una receta que se ha borrado en el
    /// móvil se enseña como nueva.
    pub fn pending_sync_conflicts(&self) -> Result<Vec<ImportPreviewDto>, TauriBoundaryError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let rows = guard
            .db
            .list_sync_conflicts()
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;

        let mut identical = Vec::new();
        let mut channels: Vec<ChannelConflicts> = Vec::new();
        for row in rows {
            let conflict = guard
                .db
                .detect_import_conflict(&row.recipe)
                .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
            if matches!(conflict, ImportConflict::Identical { .. }) {
                identical.push(row.id);
                continue;
            }
            let entry = SharedRecipeEntry {
                doc: row.recipe,
                cover_webp: row.cover_webp,
            };
            match channels.last_mut() {
                Some((channel_id, _, entries)) if *channel_id == row.channel_id => {
                    entries.push((row.id, entry));
                }
                _ => channels.push((row.channel_id, row.device_label, vec![(row.id, entry)])),
            }
        }
        guard
            .db
            .delete_sync_conflicts(&identical)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;

        let mut previews = Vec::with_capacity(channels.len());
        for (_, device_label, entries) in channels {
            let (ids, entries): (Vec<String>, Vec<SharedRecipeEntry>) = entries.into_iter().unzip();
            let bundle = sync_bundle(Some(format!("Cambios desde {device_label}")), entries);
            let mut recipes = preview_recipes(&guard, &bundle)?;
            for (recipe, id) in recipes.iter_mut().zip(&ids) {
                recipe.sync_id = Some(id.clone());
            }
            previews.push(ImportPreviewDto {
                import_token: format!("{SYNC_TOKEN_PREFIX}{}", ids.join(",")),
                bundle_title: bundle.bundle_title,
                shared_by: None,
                recipes,
            });
            // Se guarda lo que se enseña: si llega otra versión antes de decidir, se aplica la vista.
            guard
                .sync_offers
                .extend(ids.into_iter().zip(bundle.recipes));
        }
        Ok(previews)
    }

    /// Guarda las recetas del paquete pendiente según la decisión tomada para cada una.
    ///
    /// Una receta sin decisión no se importa. El conflicto se vuelve a calcular al guardar, de modo que
    /// si el recetario cambió desde la vista previa no se sobrescribe nada sin una decisión explícita.
    pub fn apply_import(
        &self,
        import_token: &str,
        decisions: &[ImportDecisionDto],
    ) -> Result<ImportResultDto, TauriBoundaryError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let CoreInner {
            ref mut db,
            ref catalog_index,
            ref embedder,
            ref mut cover_images,
            ref media_dir,
            ref mut pending_imports,
            ref mut sync_offers,
            ref linked_browsers,
            ..
        } = *guard;

        let expired = || {
            sharing_error(
                "import_expired",
                "Estas recetas ya no están disponibles. Vuelve a abrir el enlace o el archivo.",
            )
        };
        // De un cambio de un ordenador solo se toman las recetas con decisión explícita: las demás
        // siguen pendientes.
        let mut decided_ids = Vec::new();
        let mut position = None;
        let sync_decisions: Vec<ImportDecisionDto>;
        let (bundle, decisions) = match import_token.strip_prefix(SYNC_TOKEN_PREFIX) {
            Some(list) => {
                let ids: Vec<&str> = list.split(',').collect();
                if decisions.iter().any(|decision| decision.index >= ids.len()) {
                    return Err(invalid_decision());
                }
                let mut entries = Vec::new();
                let mut remapped = Vec::new();
                for (index, id) in ids.into_iter().enumerate() {
                    let Some(decision) = decisions.iter().find(|decision| decision.index == index)
                    else {
                        continue;
                    };
                    remapped.push(ImportDecisionDto {
                        index: entries.len(),
                        choice: decision.choice,
                    });
                    entries.push(sync_offers.get(id).cloned().ok_or_else(expired)?);
                    decided_ids.push(id.to_string());
                }
                sync_decisions = remapped;
                (sync_bundle(None, entries), sync_decisions.as_slice())
            }
            None => {
                let found = pending_imports
                    .iter()
                    .enumerate()
                    .find(|(_, pending)| pending.token == import_token)
                    .ok_or_else(expired)?;
                position = Some(found.0);
                (found.1.bundle.clone(), decisions)
            }
        };

        if decisions
            .iter()
            .any(|decision| decision.index >= bundle.recipes.len())
        {
            return Err(invalid_decision());
        }

        let mut result = ImportResultDto::default();
        let mut selected_indices = Vec::with_capacity(bundle.recipes.len());
        let mut batch_items = Vec::with_capacity(bundle.recipes.len());

        for (index, entry) in bundle.recipes.iter().enumerate() {
            let choice = decisions
                .iter()
                .find(|decision| decision.index == index)
                .map_or(ImportChoiceDto::Skip, |decision| decision.choice);
            let resolution = match choice {
                ImportChoiceDto::Skip => {
                    result.skipped += 1;
                    continue;
                }
                ImportChoiceDto::Save => None,
                ImportChoiceDto::SaveAsFamilyVariant => Some(ImportResolution::SaveAsFamilyVariant),
                ImportChoiceDto::UpdateExisting => Some(ImportResolution::UpdateExisting),
            };

            let mut input = prepare_save_input(
                catalog_index,
                entry.doc.clone(),
                SourceType::Shared,
                ExtractionEngine::RustHeuristic,
            )
            .map_err(|err| {
                eprintln!("importar receta compartida: {err}");
                sharing_error(
                    "import_recipe_invalid",
                    &format!(
                        "No se ha guardado ninguna receta porque «{}» no se puede leer bien. Pide que te la envíen de nuevo.",
                        entry.doc.title
                    ),
                )
            })?;
            input.shared_by = bundle.shared_by.clone();
            selected_indices.push(index);
            batch_items.push((input, resolution));
        }

        let outcomes = db
            .import_shared_recipes_batch(&batch_items)
            .map_err(|err| match err {
                DbError::ImportConflictUnresolved { existing_title, .. } => {
                    let message = if batch_items.len() > 1 {
                        format!("Elige qué hacer con «{existing_title}» antes de guardar. No se ha guardado ningún cambio del paquete.")
                    } else {
                        format!("Elige qué hacer con «{existing_title}» antes de guardar. No se ha guardado ningún cambio.")
                    };
                    sharing_error("conflict_unresolved", &message)
                }
                other => TauriBoundaryError::Db(other.to_string()),
            })?;

        // Justo después de guardar: la decisión ya está tomada aunque falle algo de lo que sigue.
        db.delete_sync_conflicts(&decided_ids)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        for id in &decided_ids {
            sync_offers.remove(id);
        }

        for (entry_index, outcome) in selected_indices.into_iter().zip(outcomes) {
            let stored: StoredRecipe = match outcome {
                ImportOutcome::SavedNew(stored) => {
                    result.saved_new += 1;
                    stored
                }
                ImportOutcome::SavedAsVariant(stored) => {
                    result.saved_as_variant += 1;
                    stored
                }
                ImportOutcome::UpdatedExisting(stored) => {
                    result.updated += 1;
                    stored
                }
                ImportOutcome::SkippedIdentical { .. } => {
                    result.already_present += 1;
                    continue;
                }
                ImportOutcome::Cancelled => {
                    result.skipped += 1;
                    continue;
                }
            };

            index_recipe_embedding(db, embedder, &stored)?;
            enqueue_sync_for_active_browsers(
                db,
                linked_browsers,
                &stored.doc.id,
                PendingSyncOp::Upsert,
                None,
            )?;
            if let Some(cover) = bundle
                .recipes
                .get(entry_index)
                .and_then(|entry| entry.cover_webp.as_deref())
                .and_then(cover_data_url_from_bytes)
            {
                super::store_cover(media_dir.as_deref(), &stored.doc.id, &cover);
                cover_images.insert(stored.doc.id.clone(), cover);
            }
            result.saved.push(map_stored_to_card(stored, cover_images));
        }

        if let Some(position) = position {
            pending_imports.remove(position);
        }
        Ok(result)
    }

    /// Crea un buzón de libro familiar y lo registra en el servidor para que la invitación funcione.
    ///
    /// Si el identificador ya existe en local, reutiliza su par de claves sin sobrescribirlo ni
    /// destruirlo nunca. Un buzón nuevo se guarda en memoria y en SQLite únicamente tras recibir 2xx
    /// del servidor, distinguiendo `409 Conflict` (`mailbox_id_taken`) de fallos de red.
    pub async fn create_collaborative_mailbox_via_relay(
        &self,
        box_id: &str,
    ) -> Result<String, TauriBoundaryError> {
        let clean_box = box_id.trim();
        let valid_box_id = (3..=64).contains(&clean_box.len())
            && clean_box
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !valid_box_id {
            return Err(sharing_error(
                "invalid_box_id",
                "El nombre del buzón debe tener entre 3 y 64 caracteres (solo letras, números, guiones o guiones bajos).",
            ));
        }
        let box_key = clean_box.to_ascii_lowercase();

        enum MailboxDraft {
            Existing {
                base_url: String,
                request: RegisterMailboxRequest,
                invite_url: String,
            },
            New {
                base_url: String,
                request: RegisterMailboxRequest,
                record: Box<CollaborativeMailboxRecord>,
            },
        }

        let draft = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| TauriBoundaryError::StatePoisoned)?;
            if let Some(existing) = guard.mailboxes.get(&box_key) {
                let owner_hash = owner_token_hash_from_b64(&existing.owner_token_b64)?;
                MailboxDraft::Existing {
                    base_url: existing.relay_base_url.clone(),
                    request: RegisterMailboxRequest {
                        box_id: existing.box_id.clone(),
                        xwing_pubkey_b64: encode_base64url(existing.keypair.public_key_bytes()),
                        owner_token_hash_b64: Some(owner_hash),
                    },
                    invite_url: existing.invite_url.clone(),
                }
            } else {
                let base_url = guard.relay_base_url.trim_end_matches('/').to_string();
                let keypair = MailboxKeypair::generate()
                    .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
                let owner_token_b64 = generate_owner_token_b64()?;
                let owner_hash = owner_token_hash_from_b64(&owner_token_b64)?;
                let invite_url = keypair.build_invite_link(&base_url, clean_box);
                let request = RegisterMailboxRequest {
                    box_id: clean_box.to_string(),
                    xwing_pubkey_b64: encode_base64url(keypair.public_key_bytes()),
                    owner_token_hash_b64: Some(owner_hash),
                };
                let record = CollaborativeMailboxRecord {
                    box_id: clean_box.to_string(),
                    relay_base_url: base_url.clone(),
                    keypair,
                    owner_token_b64,
                    invite_url,
                    created_at: current_unix_seconds(),
                };
                MailboxDraft::New {
                    base_url,
                    request,
                    record: Box::new(record),
                }
            }
        };

        let (base_url, request) = match &draft {
            MailboxDraft::Existing {
                base_url, request, ..
            }
            | MailboxDraft::New {
                base_url, request, ..
            } => (base_url.as_str(), request),
        };

        if !is_allowed_server_origin(base_url) {
            return Err(sharing_error(
                "invalid_server",
                "La dirección del servidor debe empezar por https:// (o http:// si es esta misma máquina).",
            ));
        }

        let response = http_client()?
            .post(format!("{base_url}/v1/mailbox"))
            .json(request)
            .send()
            .await
            .map_err(|_| {
                sharing_error(
                    "mailbox_not_registered",
                    "No se pudo crear el buzón en el servidor. Comprueba tu conexión a internet e inténtalo de nuevo.",
                )
            })?;

        match response.status().as_u16() {
            200..=299 => {}
            409 => {
                return Err(sharing_error(
                    "mailbox_id_taken",
                    "Ese nombre de buzón ya está en uso. Elige otro.",
                ));
            }
            _ => {
                return Err(sharing_error(
                    "mailbox_not_registered",
                    "No se pudo crear el buzón en el servidor. Comprueba tu conexión a internet e inténtalo de nuevo.",
                ));
            }
        }

        match draft {
            MailboxDraft::Existing { invite_url, .. } => Ok(invite_url),
            MailboxDraft::New { record, .. } => {
                let record = *record;
                let invite_url = record.invite_url.clone();
                let row = collaborative_mailbox_row_from_record(&record);
                let mut guard = self
                    .inner
                    .lock()
                    .map_err(|_| TauriBoundaryError::StatePoisoned)?;
                guard
                    .db
                    .upsert_collaborative_mailbox(&row)
                    .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
                guard.mailboxes.insert(box_key, record);
                guard.last_mailbox_invite = Some(invite_url.clone());
                Ok(invite_url)
            }
        }
    }

    /// Lista los buzones propios persistidos junto con el número de envíos pendientes en el servidor.
    pub async fn list_collaborative_mailboxes(
        &self,
    ) -> Result<Vec<CollaborativeMailboxDto>, TauriBoundaryError> {
        let mut snapshots: Vec<(String, String, String, i64, zeroize::Zeroizing<String>)> = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| TauriBoundaryError::StatePoisoned)?;
            guard
                .mailboxes
                .values()
                .map(|m| {
                    (
                        m.box_id.clone(),
                        m.invite_url.clone(),
                        m.relay_base_url.clone(),
                        m.created_at,
                        m.owner_token_b64.clone(),
                    )
                })
                .collect()
        };
        snapshots.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| a.0.cmp(&b.0)));

        let client = http_client()?;
        let mut out = Vec::with_capacity(snapshots.len());
        for (box_id, invite_url, relay_base_url, created_at_unix, owner_token_b64) in snapshots {
            let pending_count = fetch_mailbox_items_meta(
                &client,
                &relay_base_url,
                &box_id,
                &owner_token_b64,
                MAX_MAILBOX_LIST_BYTES,
            )
            .await
            .ok()
            .map(|items| items.len());
            out.push(CollaborativeMailboxDto {
                box_id,
                invite_url,
                relay_base_url,
                created_at_unix,
                pending_count,
            });
        }
        Ok(out)
    }

    /// Descarga los sobres del buzón familiar, los descifra con la clave privada local y prepara la
    /// vista previa de importación sin guardar ni borrar nada hasta que el organizador confirme.
    pub async fn pickup_collaborative_mailbox(
        &self,
        box_id: &str,
    ) -> Result<MailboxPickupPreviewDto, TauriBoundaryError> {
        self.pickup_collaborative_mailbox_with_limits(
            box_id,
            MAX_MAILBOX_LIST_BYTES,
            MAX_MAILBOX_ITEM_BYTES,
        )
        .await
    }

    pub async fn pickup_collaborative_mailbox_with_limits(
        &self,
        box_id: &str,
        max_list_bytes: usize,
        max_item_bytes: usize,
    ) -> Result<MailboxPickupPreviewDto, TauriBoundaryError> {
        let box_key = box_id.trim().to_ascii_lowercase();
        let (canonical_box_id, base_url, keypair, owner_token_b64) = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| TauriBoundaryError::StatePoisoned)?;
            let rec = guard.mailboxes.get(&box_key).ok_or_else(|| {
                sharing_error(
                    "mailbox_not_found",
                    "No tienes ningún buzón con ese nombre en este dispositivo.",
                )
            })?;
            let seed = rec.keypair.export_secret_seed();
            (
                rec.box_id.clone(),
                rec.relay_base_url.trim_end_matches('/').to_string(),
                MailboxKeypair::from_secret_seed(*seed),
                rec.owner_token_b64.clone(),
            )
        };

        let client = http_client()?;
        let metas = fetch_mailbox_items_meta(
            &client,
            &base_url,
            &canonical_box_id,
            &owner_token_b64,
            max_list_bytes,
        )
        .await?;

        let mut valid_entries: Vec<SharedRecipeEntry> = Vec::new();
        let mut valid_item_ids: Vec<String> = Vec::new();
        let mut unreadable_items: Vec<MailboxUnreadableItemDto> = Vec::new();
        let total_fetched = metas.len();

        for meta in metas {
            let item_url = format!(
                "{base_url}/v1/mailbox/{canonical_box_id}/items/{}",
                meta.item_id
            );
            let item_resp = client
                .get(&item_url)
                .header(DELETE_SECRET_HEADER, owner_token_b64.as_str())
                .send()
                .await
                .map_err(|_| offline_error())?;
            if item_resp.status().as_u16() == 404 {
                continue;
            }
            if item_resp.status().as_u16() == 403 {
                return Err(mailbox_forbidden_error());
            }
            if !item_resp.status().is_success() {
                return Err(offline_error());
            }
            if item_resp
                .content_length()
                .is_some_and(|len| len > max_item_bytes as u64)
            {
                unreadable_items.push(MailboxUnreadableItemDto {
                    item_id: meta.item_id,
                    reason: "No se pudo leer este envío porque supera el tamaño permitido."
                        .to_string(),
                });
                continue;
            }

            let envelope = match read_body_bounded(item_resp, max_item_bytes).await {
                Ok(bytes) => bytes,
                Err(_) => {
                    unreadable_items.push(MailboxUnreadableItemDto {
                        item_id: meta.item_id,
                        reason: "No se pudo leer este envío porque supera el tamaño permitido."
                            .to_string(),
                    });
                    continue;
                }
            };

            let Ok(plaintext) = keypair.open_item(&canonical_box_id, &envelope) else {
                unreadable_items.push(MailboxUnreadableItemDto {
                    item_id: meta.item_id,
                    reason: "No se pudo leer este envío.".to_string(),
                });
                continue;
            };
            let Ok(doc) = serde_json::from_slice::<RecipeDocV1>(&plaintext) else {
                unreadable_items.push(MailboxUnreadableItemDto {
                    item_id: meta.item_id,
                    reason: "No se pudo leer este envío.".to_string(),
                });
                continue;
            };
            if doc.validate().is_err() {
                unreadable_items.push(MailboxUnreadableItemDto {
                    item_id: meta.item_id,
                    reason: "No se pudo leer este envío.".to_string(),
                });
                continue;
            }

            valid_item_ids.push(meta.item_id);
            valid_entries.push(SharedRecipeEntry {
                doc,
                cover_webp: None,
            });
        }

        let preview = if valid_entries.is_empty() {
            None
        } else {
            let bundle = ShareBundleV1 {
                bundle_version: 1,
                bundle_title: Some(format!("Buzón «{canonical_box_id}»")),
                shared_by: None,
                exported_at: current_unix_seconds(),
                recipes: valid_entries,
            };
            let registered = self.register_import_preview(bundle)?;
            let mut guard = self
                .inner
                .lock()
                .map_err(|_| TauriBoundaryError::StatePoisoned)?;
            guard
                .pending_mailbox_pickups
                .insert(registered.import_token.clone(), (box_key, valid_item_ids));
            Some(registered)
        };

        Ok(MailboxPickupPreviewDto {
            box_id: canonical_box_id,
            preview,
            unreadable_items,
            total_fetched,
        })
    }

    /// Aplica las decisiones del organizador sobre los envíos recogidos de un buzón y confirma
    /// en el servidor el borrado de los sobres procesados mediante `DELETE .../items/{item_id}`.
    pub async fn confirm_mailbox_pickup(
        &self,
        import_token: &str,
        decisions: &[ImportDecisionDto],
    ) -> Result<ImportResultDto, TauriBoundaryError> {
        let result = self.apply_import(import_token, decisions)?;
        self.confirm_pending_mailbox_pickup_items(import_token)
            .await?;
        Ok(result)
    }

    pub async fn confirm_pending_mailbox_pickup_items(
        &self,
        import_token: &str,
    ) -> Result<usize, TauriBoundaryError> {
        let pending = {
            let mut guard = self
                .inner
                .lock()
                .map_err(|_| TauriBoundaryError::StatePoisoned)?;
            guard.pending_mailbox_pickups.remove(import_token)
        };
        let Some((box_key, item_ids)) = pending else {
            return Ok(0);
        };
        self.delete_mailbox_items(&box_key, &item_ids).await
    }

    /// Confirma en el servidor el borrado de los sobres `item_ids` usando el `owner_token` guardado.
    pub async fn delete_mailbox_items(
        &self,
        box_id: &str,
        item_ids: &[String],
    ) -> Result<usize, TauriBoundaryError> {
        if item_ids.is_empty() {
            return Ok(0);
        }
        let box_key = box_id.trim().to_ascii_lowercase();
        let (canonical_box_id, base_url, owner_token_b64) = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| TauriBoundaryError::StatePoisoned)?;
            let rec = guard.mailboxes.get(&box_key).ok_or_else(|| {
                sharing_error(
                    "mailbox_not_found",
                    "No tienes ningún buzón con ese nombre en este dispositivo.",
                )
            })?;
            (
                rec.box_id.clone(),
                rec.relay_base_url.trim_end_matches('/').to_string(),
                rec.owner_token_b64.clone(),
            )
        };

        if !is_allowed_server_origin(&base_url) {
            return Err(sharing_error(
                "invalid_server",
                "La dirección del servidor del buzón no es segura.",
            ));
        }

        let client = http_client()?;
        let mut deleted = 0usize;
        for item_id in item_ids {
            let resp = client
                .delete(format!(
                    "{base_url}/v1/mailbox/{canonical_box_id}/items/{item_id}"
                ))
                .header(DELETE_SECRET_HEADER, owner_token_b64.as_str())
                .send()
                .await
                .map_err(|_| offline_error())?;

            match resp.status().as_u16() {
                200 | 204 | 404 => deleted = deleted.saturating_add(1),
                403 => {
                    return Err(sharing_error(
                        "mailbox_delete_forbidden",
                        "El servidor rechazó confirmar la recepción de este buzón.",
                    ));
                }
                _ => return Err(offline_error()),
            }
        }
        Ok(deleted)
    }

    /// Envía una receta al buzón de un libro familiar a partir de su enlace de invitación.
    ///
    /// Descarga la clave pública del buzón, comprueba que coincide con la huella del enlace y sube la
    /// receta cifrada. Devuelve el identificador del buzón y el tamaño del sobre.
    pub async fn submit_to_mailbox_via_relay(
        &self,
        invite_url: &str,
        recipe: &RecipeDocV1,
    ) -> Result<(String, usize), TauriBoundaryError> {
        let invalid_invite = || {
            sharing_error(
                "invalid_invite",
                "Esto no parece un enlace de invitación a un libro familiar. Copia el enlace completo, hasta el final.",
            )
        };
        let (origin, box_id, pk_hash) =
            parse_mailbox_invite(invite_url).ok_or_else(invalid_invite)?;
        if !is_allowed_server_origin(&origin) {
            return Err(invalid_invite());
        }
        recipe
            .validate()
            .map_err(|e| TauriBoundaryError::Domain(e.to_string()))?;
        let recipe_bytes = serde_json::to_vec(recipe)
            .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;

        let client = http_client()?;
        let pubkey_response = client
            .get(format!("{origin}/v1/mailbox/{box_id}/pubkey"))
            .send()
            .await
            .map_err(|_| offline_error())?;
        if !pubkey_response.status().is_success() {
            return Err(sharing_error(
                "mailbox_not_found",
                "Este libro familiar ya no admite recetas: la invitación no existe o se ha cerrado.",
            ));
        }
        let pubkey = read_body_bounded(pubkey_response, MAX_MAILBOX_PUBKEY_BYTES).await?;

        let envelope = verify_and_seal_for_mailbox(&pubkey, &pk_hash, &box_id, &recipe_bytes)
            .map_err(|err| match err {
                CryptoError::MailboxPublicKeyMitmDetected => sharing_error(
                    "mailbox_key_mismatch",
                    "La invitación no coincide con el buzón del servidor. No se ha enviado nada: pide una invitación nueva.",
                ),
                other => TauriBoundaryError::CryptoOrBackup(other.to_string()),
            })?;
        let envelope_len = envelope.len();

        let submit_response = client
            .post(format!("{origin}/v1/mailbox/{box_id}/items"))
            .header("content-type", "application/octet-stream")
            .body(envelope)
            .send()
            .await
            .map_err(|_| offline_error())?;
        if !submit_response.status().is_success() {
            return Err(offline_error());
        }
        Ok((box_id, envelope_len))
    }

    /// Publica en `POST /v1/sync/{channel_id}` todos los cambios pendientes de la cola local para
    /// cada navegador vinculado activo. Si el servidor falla o no hay red, mantiene la cola pendiente
    /// en SQLite para reintentarla después.
    pub async fn push_pending_sync_deltas(&self) -> Result<SyncPushResultDto, TauriBoundaryError> {
        self.push_pending_sync_deltas_with_timeout(HTTP_TIMEOUT)
            .await
    }

    pub async fn push_pending_sync_deltas_with_timeout(
        &self,
        timeout: Duration,
    ) -> Result<SyncPushResultDto, TauriBoundaryError> {
        struct PendingPushJob {
            channel_id: String,
            base_url: String,
            next_seq: u64,
            sync_token: zeroize::Zeroizing<String>,
            counter: u64,
            sealed_blob: Vec<u8>,
            ack_items: Vec<(String, i64)>,
            upserted_count: u32,
            deleted_count: u32,
        }

        // También cubre la apertura de la app, que descarga los cambios y por eso pasa por aquí.
        self.retry_pending_revocations_with_timeout(timeout).await?;

        let jobs: Vec<PendingPushJob> = {
            let mut guard = self
                .inner
                .lock()
                .map_err(|_| TauriBoundaryError::StatePoisoned)?;
            let CoreInner {
                ref mut db,
                ref linked_browsers,
                ..
            } = *guard;

            let mut prepared = Vec::new();
            for rec in linked_browsers
                .iter()
                .filter(|b| b.accepts_sync() && !b.info.relay_base_url.trim().is_empty())
            {
                let channel_id = &rec.info.channel_id;
                let pending = db
                    .list_pending_sync_outbox(channel_id)
                    .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
                if pending.is_empty() {
                    continue;
                }

                let mut upserted_recipes = Vec::new();
                let mut deleted_recipe_ids = Vec::new();
                let mut ack_items = Vec::with_capacity(pending.len());
                for row in pending {
                    ack_items.push((row.recipe_id.clone(), row.revision));
                    match row.op {
                        PendingSyncOp::Upsert => {
                            if let Some(stored) = db
                                .get_recipe(&row.recipe_id)
                                .map_err(|e| TauriBoundaryError::Db(e.to_string()))?
                            {
                                upserted_recipes.push(SharedRecipeBundle {
                                    recipe: stored.doc,
                                    cover_webp: None,
                                });
                            }
                        }
                        PendingSyncOp::Delete => {
                            deleted_recipe_ids.push(row.recipe_id);
                        }
                    }
                }

                if upserted_recipes.is_empty() && deleted_recipe_ids.is_empty() {
                    db.ack_pending_sync_outbox(channel_id, &ack_items)
                        .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
                    continue;
                }

                let upserted_count = u32::try_from(upserted_recipes.len()).unwrap_or(u32::MAX);
                let deleted_count = u32::try_from(deleted_recipe_ids.len()).unwrap_or(u32::MAX);
                let next_seq = rec.info.last_synced_seq.saturating_add(1);
                let counter = db
                    .reserve_sync_send_counter(channel_id)
                    .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
                let delta = SyncDeltaPayloadV1 {
                    sender: SyncSender::Mobile,
                    sequence: counter,
                    exported_at_unix: current_unix_seconds(),
                    upserted_recipes,
                    deleted_recipe_ids,
                };
                let sealed_blob = seal_sync_delta(channel_id, &rec.sync_key, &delta)
                    .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;

                prepared.push(PendingPushJob {
                    channel_id: channel_id.clone(),
                    base_url: rec.info.relay_base_url.trim_end_matches('/').to_string(),
                    next_seq,
                    sync_token: rec.sync_key.channel_token_b64(channel_id),
                    counter,
                    sealed_blob,
                    ack_items,
                    upserted_count,
                    deleted_count,
                });
            }
            prepared
        };

        if jobs.is_empty() {
            return Ok(SyncPushResultDto::default());
        }

        // Si la función termina antes de enviar algún delta, su contador se devuelve para que el
        // navegador no vea un salto por un envío que no ha existido.
        let mut unsent = UnsentCounters {
            core: self,
            reserved: jobs
                .iter()
                .map(|job| (job.channel_id.clone(), job.counter))
                .collect(),
        };

        let client = http_client_with_timeout(timeout)?;
        let mut result = SyncPushResultDto::default();

        for job in jobs {
            // La anulación se puede haber pedido mientras se enviaban los trabajos anteriores.
            let revocation_requested = self
                .list_linked_browsers()?
                .iter()
                .any(|b| b.channel_id == job.channel_id && b.revocation_pending);
            if revocation_requested {
                continue;
            }
            if !is_allowed_server_origin(&job.base_url) {
                return Err(sharing_error(
                    "invalid_server",
                    "La dirección del servidor no es segura.",
                ));
            }
            let url = format!("{}/v1/sync/{}", job.base_url, job.channel_id);
            unsent
                .reserved
                .retain(|(channel_id, _)| channel_id != &job.channel_id);
            let response = client
                .post(&url)
                .header("content-type", "application/octet-stream")
                .header(SYNC_TOKEN_HEADER, job.sync_token.as_str())
                .body(job.sealed_blob)
                .send()
                .await
                .map_err(|err| {
                    // Sin conexión la petición no ha salido. En cualquier otro fallo el servidor
                    // puede haberla recibido y el contador no se reutiliza.
                    if err.is_connect() {
                        unsent
                            .reserved
                            .push((job.channel_id.clone(), job.counter));
                    }
                    sharing_error(
                        "sync_unreachable",
                        "No se pudieron enviar los cambios al ordenador. Quedan pendientes para el próximo intento.",
                    )
                })?;

            match response.status().as_u16() {
                200 | 201 => {
                    let confirmed_seq = response
                        .json::<PostSyncDeltaResponse>()
                        .await
                        .ok()
                        .map_or(job.next_seq, |created| created.seq.max(job.next_seq));

                    let mut guard = self
                        .inner
                        .lock()
                        .map_err(|_| TauriBoundaryError::StatePoisoned)?;
                    if let Some(rec) = guard
                        .linked_browsers
                        .iter_mut()
                        .find(|b| b.info.channel_id == job.channel_id)
                    {
                        rec.info.last_synced_seq = confirmed_seq;
                    }
                    guard
                        .db
                        .update_linked_browser_synced_seq(&job.channel_id, confirmed_seq)
                        .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
                    guard
                        .db
                        .ack_pending_sync_outbox(&job.channel_id, &job.ack_items)
                        .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;

                    result.channels_pushed = result.channels_pushed.saturating_add(1);
                    result.upserted_recipes =
                        result.upserted_recipes.saturating_add(job.upserted_count);
                    result.deleted_recipes =
                        result.deleted_recipes.saturating_add(job.deleted_count);
                }
                410 => {
                    let mut guard = self
                        .inner
                        .lock()
                        .map_err(|_| TauriBoundaryError::StatePoisoned)?;
                    if let Some(rec) = guard
                        .linked_browsers
                        .iter_mut()
                        .find(|b| b.info.channel_id == job.channel_id)
                    {
                        rec.info.revoked = true;
                        rec.info.revocation_pending = false;
                    }
                    guard
                        .db
                        .mark_linked_browser_revoked(&job.channel_id)
                        .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
                    result.revoked_channels.push(job.channel_id);
                }
                _ => {
                    return Err(sharing_error(
                        "sync_server_error",
                        "El servidor no pudo recibir los cambios. Quedan pendientes para el próximo intento.",
                    ));
                }
            }
        }

        Ok(result)
    }

    /// Descarga y aplica los deltas cifrados enviados desde los navegadores web vinculados.
    ///
    /// Antes de descargar, reintenta publicar cualquier cambio local pendiente en la cola.
    /// Las recetas nuevas se guardan, las idénticas se omiten sin duplicar y las que entran en
    /// conflicto con una receta local se guardan en SQLite y se ofrecen en `import_previews` hasta que
    /// se decida (`pending_sync_conflicts`), sin sobrescribir nunca en silencio.
    pub async fn pull_linked_browsers_sync(&self) -> Result<SyncPullResultDto, TauriBoundaryError> {
        self.pull_linked_browsers_sync_with_limits(HTTP_TIMEOUT, MAX_SYNC_PULL_BYTES)
            .await
    }

    pub async fn pull_linked_browsers_sync_with_limits(
        &self,
        timeout: Duration,
        max_response_bytes: usize,
    ) -> Result<SyncPullResultDto, TauriBoundaryError> {
        let _ = self.push_pending_sync_deltas_with_timeout(timeout).await;

        let targets: Vec<_> = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| TauriBoundaryError::StatePoisoned)?;
            guard
                .linked_browsers
                .iter()
                .filter(|b| b.accepts_sync() && !b.info.relay_base_url.trim().is_empty())
                .map(|b| {
                    (
                        b.info.channel_id.clone(),
                        b.info.device_label.clone(),
                        b.info.relay_base_url.trim_end_matches('/').to_string(),
                        b.sync_key.clone(),
                        b.last_pulled_seq,
                    )
                })
                .collect()
        };

        let client = http_client_with_timeout(timeout)?;
        let mut result = SyncPullResultDto::default();

        for (channel_id, device_label, base_url, sync_key, after_seq) in targets {
            if !is_allowed_server_origin(&base_url) {
                return Err(sharing_error(
                    "invalid_server",
                    "La dirección del servidor no es segura.",
                ));
            }
            let url = format!("{base_url}/v1/sync/{channel_id}?after_seq={after_seq}");
            let sync_token = sync_key.channel_token_b64(&channel_id);
            let response = client
                .get(&url)
                .header(SYNC_TOKEN_HEADER, sync_token.as_str())
                .send()
                .await
                .map_err(|err| {
                if err.is_timeout() {
                    sharing_error(
                        "sync_timeout",
                        "El servidor tardó demasiado en responder al comprobar los cambios del ordenador.",
                    )
                } else {
                    sharing_error(
                        "sync_unreachable",
                        "No se pudieron comprobar los cambios del ordenador. Comprueba tu conexión a internet.",
                    )
                }
            })?;

            match response.status().as_u16() {
                200 => {}
                410 => {
                    let mut guard = self
                        .inner
                        .lock()
                        .map_err(|_| TauriBoundaryError::StatePoisoned)?;
                    if let Some(rec) = guard
                        .linked_browsers
                        .iter_mut()
                        .find(|b| b.info.channel_id == channel_id)
                    {
                        rec.info.revoked = true;
                        rec.info.revocation_pending = false;
                    }
                    guard
                        .db
                        .mark_linked_browser_revoked(&channel_id)
                        .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
                    result.revoked_channels.push(channel_id);
                    continue;
                }
                404 => continue,
                _ => {
                    return Err(sharing_error(
                        "sync_server_error",
                        "El servidor no pudo entregar los cambios del ordenador. Inténtalo de nuevo más tarde.",
                    ));
                }
            }

            if response
                .content_length()
                .is_some_and(|len| len > max_response_bytes as u64)
            {
                return Err(sharing_error(
                    "too_large",
                    "Los cambios del ordenador superan el tamaño máximo permitido.",
                ));
            }

            let body = read_body_bounded(response, max_response_bytes)
                .await
                .map_err(|err| match err {
                    TauriBoundaryError::Sharing { code, .. } if code == "too_large" => {
                        sharing_error(
                            "too_large",
                            "Los cambios del ordenador superan el tamaño máximo permitido.",
                        )
                    }
                    other => other,
                })?;

            let mut listed: ListSyncDeltasResponse =
                serde_json::from_slice(&body).map_err(|_| {
                    sharing_error(
                        "sync_invalid_response",
                        "La respuesta del servidor no es válida.",
                    )
                })?;
            listed.deltas.sort_by_key(|d| d.seq);

            let mut blobs = Vec::new();
            let mut max_seq = after_seq;
            for wire in listed.deltas {
                if wire.seq <= after_seq {
                    continue;
                }
                let raw_blob = decode_base64url(&wire.blob_b64).map_err(|_| {
                    sharing_error(
                        "sync_invalid_blob",
                        "Han llegado datos dañados desde el servidor.",
                    )
                })?;
                max_seq = max_seq.max(wire.seq);
                blobs.push((wire.seq, raw_blob));
            }

            if blobs.is_empty() {
                continue;
            }

            {
                let mut guard = self
                    .inner
                    .lock()
                    .map_err(|_| TauriBoundaryError::StatePoisoned)?;
                let still_active = guard
                    .linked_browsers
                    .iter()
                    .any(|b| b.info.channel_id == channel_id && b.accepts_sync());
                if !still_active {
                    continue;
                }

                // El contador se lee y se guarda con el estado bloqueado, para que dos descargas
                // simultáneas no apliquen el mismo delta.
                let mut accepted_counter = guard
                    .db
                    .sync_accepted_counter(&channel_id)
                    .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
                let mut decrypted = Vec::new();
                for (seq, raw_blob) in blobs {
                    match accept_sync_delta(
                        &channel_id,
                        &sync_key,
                        SyncSender::Mobile,
                        &mut accepted_counter,
                        &raw_blob,
                    ) {
                        Ok(accepted) => {
                            result.skipped_deltas =
                                result.skipped_deltas.saturating_add(accepted.skipped);
                            decrypted.push(accepted.payload);
                        }
                        // El canal devuelve también los deltas del propio móvil; esos y los
                        // repetidos se descartan y el cursor avanza.
                        Err(
                            CryptoError::SyncDeltaOwnSender | CryptoError::SyncDeltaReplayed { .. },
                        ) => {}
                        Err(e) => {
                            return Err(TauriBoundaryError::CryptoOrBackup(format!(
                                "no se pudo descifrar el delta {seq} del canal {channel_id}: {e}"
                            )));
                        }
                    }
                }

                let CoreInner {
                    ref mut db,
                    ref catalog_index,
                    ref embedder,
                    ref mut cover_images,
                    ref media_dir,
                    ref mut linked_browsers,
                    ..
                } = *guard;

                let mut conflicts = Vec::new();
                for delta in decrypted {
                    for del_id in delta.deleted_recipe_ids {
                        conflicts.push(SyncConflictChange::Drop {
                            recipe_id: del_id.clone(),
                        });
                        let removed = db
                            .soft_delete_recipe(&del_id, None)
                            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
                        if removed {
                            cover_images.remove(&del_id);
                            if let Some(path) = cover_path(media_dir.as_deref(), &del_id) {
                                let _ = fs::remove_file(path);
                            }
                            enqueue_sync_for_active_browsers(
                                db,
                                linked_browsers,
                                &del_id,
                                PendingSyncOp::Delete,
                                Some(&channel_id),
                            )?;
                            result.deleted = result.deleted.saturating_add(1);
                        }
                    }

                    for SharedRecipeBundle { recipe, cover_webp } in delta.upserted_recipes {
                        recipe
                            .validate()
                            .map_err(|e| TauriBoundaryError::Domain(e.to_string()))?;
                        match db
                            .detect_import_conflict(&recipe)
                            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?
                        {
                            ImportConflict::New => {
                                conflicts.push(SyncConflictChange::Drop {
                                    recipe_id: recipe.id.clone(),
                                });
                                let input = prepare_save_input(
                                    catalog_index,
                                    recipe,
                                    SourceType::Shared,
                                    ExtractionEngine::RustHeuristic,
                                )?;
                                let outcome = db
                                    .import_shared_recipe(&input, None)
                                    .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
                                match outcome {
                                    ImportOutcome::SavedNew(stored) => {
                                        index_recipe_embedding(db, embedder, &stored)?;
                                        enqueue_sync_for_active_browsers(
                                            db,
                                            linked_browsers,
                                            &stored.doc.id,
                                            PendingSyncOp::Upsert,
                                            Some(&channel_id),
                                        )?;
                                        if let Some(cover) = cover_webp
                                            .as_deref()
                                            .and_then(cover_data_url_from_bytes)
                                        {
                                            store_cover(
                                                media_dir.as_deref(),
                                                &stored.doc.id,
                                                &cover,
                                            );
                                            cover_images.insert(stored.doc.id.clone(), cover);
                                        }
                                        result.saved_new = result.saved_new.saturating_add(1);
                                        result
                                            .updated_recipes
                                            .push(map_stored_to_card(stored, cover_images));
                                    }
                                    ImportOutcome::SkippedIdentical { .. } => {
                                        result.already_present =
                                            result.already_present.saturating_add(1);
                                    }
                                    _ => {}
                                }
                            }
                            ImportConflict::Identical { .. } => {
                                conflicts.push(SyncConflictChange::Drop {
                                    recipe_id: recipe.id,
                                });
                                result.already_present = result.already_present.saturating_add(1);
                            }
                            ImportConflict::Changed { .. } => {
                                conflicts.push(SyncConflictChange::Keep {
                                    device_label: device_label.clone(),
                                    // Solo se guarda una foto que se pueda llegar a usar.
                                    cover_webp: cover_webp
                                        .filter(|bytes| cover_data_url_from_bytes(bytes).is_some()),
                                    recipe: Box::new(recipe),
                                });
                            }
                        }
                    }
                }

                if let Some(rec) = linked_browsers
                    .iter_mut()
                    .find(|b| b.info.channel_id == channel_id)
                {
                    rec.last_pulled_seq = max_seq;
                }
                db.record_pulled_sync(&channel_id, accepted_counter, max_seq, &conflicts)
                    .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
            }
        }

        result.import_previews = self.pending_sync_conflicts()?;
        let pending: usize = result.import_previews.iter().map(|p| p.recipes.len()).sum();
        result.conflicts_count = u32::try_from(pending).unwrap_or(u32::MAX);
        Ok(result)
    }
}

/// Contadores reservados para deltas que todavía no se han enviado.
struct UnsentCounters<'a> {
    core: &'a TauriCoreState,
    reserved: Vec<(String, u64)>,
}

impl Drop for UnsentCounters<'_> {
    fn drop(&mut self) {
        if self.reserved.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.core.inner.lock() {
            for (channel_id, counter) in &self.reserved {
                // Si no se puede devolver, el navegador verá un salto en el contador.
                let _ = guard.db.release_sync_send_counter(channel_id, *counter);
            }
        }
    }
}

fn build_share_multipart_body(
    boundary: &str,
    opaque_blob: &[u8],
    public_hint_title: Option<&str>,
) -> Vec<u8> {
    let mut body = Vec::with_capacity(
        opaque_blob.len() + public_hint_title.map_or(0, str::len) + boundary.len() * 3 + 160,
    );
    if let Some(hint) = public_hint_title {
        body.extend_from_slice(b"--");
        body.extend_from_slice(boundary.as_bytes());
        body.extend_from_slice(
            b"\r\nContent-Disposition: form-data; name=\"public_hint_title\"\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n",
        );
        body.extend_from_slice(hint.as_bytes());
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(b"--");
    body.extend_from_slice(boundary.as_bytes());
    body.extend_from_slice(
        b"\r\nContent-Disposition: form-data; name=\"blob\"; filename=\"share.bin\"\r\nContent-Type: application/octet-stream\r\n\r\n",
    );
    body.extend_from_slice(opaque_blob);
    body.extend_from_slice(b"\r\n--");
    body.extend_from_slice(boundary.as_bytes());
    body.extend_from_slice(b"--\r\n");
    body
}

/// El servidor no acepta el `owner_token` guardado: el buzón se registró sin él o con otro.
fn mailbox_forbidden_error() -> TauriBoundaryError {
    sharing_error(
        "mailbox_forbidden",
        "El servidor no permite recoger los envíos de este buzón. Crea un buzón nuevo y comparte su invitación.",
    )
}

async fn fetch_mailbox_items_meta(
    client: &reqwest::Client,
    base_url: &str,
    box_id: &str,
    owner_token_b64: &str,
    max_list_bytes: usize,
) -> Result<Vec<MailboxItemMeta>, TauriBoundaryError> {
    let base = base_url.trim_end_matches('/');
    if !is_allowed_server_origin(base) {
        return Err(sharing_error(
            "invalid_server",
            "La dirección del servidor del buzón no es segura.",
        ));
    }

    let mut all_items = Vec::new();
    let mut after: Option<String> = None;
    let mut seen_cursors: HashSet<String> = HashSet::new();

    for _page in 0..100 {
        let url = match after.as_deref() {
            Some(cursor) => format!("{base}/v1/mailbox/{box_id}/items?limit=100&after={cursor}"),
            None => format!("{base}/v1/mailbox/{box_id}/items?limit=100"),
        };
        let resp = client
            .get(&url)
            .header(DELETE_SECRET_HEADER, owner_token_b64)
            .send()
            .await
            .map_err(|_| offline_error())?;
        match resp.status().as_u16() {
            200 => {}
            403 => return Err(mailbox_forbidden_error()),
            404 => {
                return Err(sharing_error(
                    "mailbox_not_found",
                    "Este buzón ya no existe en el servidor.",
                ));
            }
            _ => return Err(offline_error()),
        }

        if resp
            .content_length()
            .is_some_and(|len| len > max_list_bytes as u64)
        {
            return Err(sharing_error(
                "too_large",
                "La lista de envíos del buzón supera el tamaño máximo permitido.",
            ));
        }

        let body = read_body_bounded(resp, max_list_bytes)
            .await
            .map_err(|err| match err {
                TauriBoundaryError::Sharing { code, .. } if code == "too_large" => sharing_error(
                    "too_large",
                    "La lista de envíos del buzón supera el tamaño máximo permitido.",
                ),
                other => other,
            })?;

        let page: ListMailboxItemsResponse = serde_json::from_slice(&body).map_err(|_| {
            sharing_error(
                "mailbox_invalid_response",
                "La respuesta del servidor para este buzón no es válida.",
            )
        })?;
        all_items.extend(page.items);

        match page.next_after {
            Some(next) if seen_cursors.insert(next.clone()) => after = Some(next),
            _ => break,
        }
    }

    Ok(all_items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_page_addresses_from_pasted_html() {
        assert_eq!(
            web_page_url(" https://ejemplo.es/lentejas \n").as_deref(),
            Some("https://ejemplo.es/lentejas")
        );
        assert_eq!(
            web_page_url("www.ejemplo.es/lentejas").as_deref(),
            Some("https://www.ejemplo.es/lentejas")
        );
        assert_eq!(web_page_url("<html><body></body></html>"), None);
        assert_eq!(web_page_url("lentejas con chorizo"), None);
        assert_eq!(web_page_url(""), None);
    }

    #[test]
    fn only_https_or_loopback_http_servers_are_contacted() {
        for allowed in [
            "https://cocinametu.es",
            "https://recetas.example.org:8443",
            "http://127.0.0.1:8787",
            "http://localhost:8787",
            "http://localhost",
            "http://[::1]:8787",
        ] {
            assert!(is_allowed_server_origin(allowed), "{allowed}");
        }
        for rejected in [
            "",
            "cocinametu.es",
            "http://cocinametu.es",
            "http://192.168.1.21:8787",
            "http://127.0.0.1.evil.example",
            "http://localhost:80@evil.example",
            "http://localhost:8787/ruta",
            "http://localhost:",
            "https://",
            "https://user@cocinametu.es",
            "https://cocinametu.es/ruta",
            "ftp://127.0.0.1",
            "file:///etc/passwd",
        ] {
            assert!(!is_allowed_server_origin(rejected), "{rejected}");
        }
    }

    #[test]
    fn mailbox_invites_are_split_and_malformed_ones_rejected() {
        assert_eq!(
            parse_mailbox_invite(" https://cocinametu.es/m/libro-abuela#huella_1-2 "),
            Some((
                "https://cocinametu.es".to_string(),
                "libro-abuela".to_string(),
                "huella_1-2".to_string()
            ))
        );
        for rejected in [
            "https://cocinametu.es/m/libro-abuela",
            "https://cocinametu.es/m/#huella",
            "https://cocinametu.es/s/abc#clave",
            "libro-abuela#huella",
        ] {
            assert_eq!(parse_mailbox_invite(rejected), None, "{rejected}");
        }
    }

    #[test]
    fn web_page_url_validation_allows_public_https_and_blocks_unsafe_or_private_targets() {
        for allowed in [
            "https://recetas.example.org/lentejas",
            "https://1.1.1.1/receta",
            "https://[2606:4700:4700::1111]/receta",
        ] {
            let parsed = reqwest::Url::parse(allowed).expect("valid url");
            assert!(
                validate_web_page_url(&parsed, false).is_ok(),
                "should allow {allowed}"
            );
        }

        for rejected in [
            "http://recetas.example.org/lentejas",
            "http://127.0.0.1:8080/lentejas",
            "ftp://recetas.example.org/lentejas",
            "https://user:pass@recetas.example.org/lentejas",
            "https://localhost/lentejas",
            "https://sub.localhost./lentejas",
            "https://127.0.0.1/lentejas",
            "https://127.10.0.1/lentejas",
            "https://10.0.0.1/lentejas",
            "https://172.16.0.1/lentejas",
            "https://192.168.1.10/lentejas",
            "https://169.254.169.254/latest/meta-data",
            "https://0.0.0.0/lentejas",
            "https://100.64.0.1/lentejas",
            "https://[::1]/lentejas",
            "https://[::]/lentejas",
            "https://[fe80::1]/lentejas",
            "https://[fc00::1]/lentejas",
            "https://[fd12:3456:789a::1]/lentejas",
            "https://[::ffff:127.0.0.1]/lentejas",
            "https://[::ffff:10.0.0.1]/lentejas",
            "https://[::ffff:169.254.169.254]/lentejas",
            "https://2130706433/lentejas",
            "https://metadata.google.internal/computeMetadata/v1/",
        ] {
            let parsed = reqwest::Url::parse(rejected).expect("parseable url");
            assert!(
                validate_web_page_url(&parsed, false).is_err(),
                "should reject {rejected}"
            );
        }

        // En producción también se rechaza si la IP conectada tras resolver DNS es privada o loopback.
        let loopback_addr: SocketAddr = "127.0.0.1:443".parse().expect("socket addr");
        let private_addr: SocketAddr = "10.0.0.1:443".parse().expect("socket addr");
        let metadata_addr: SocketAddr = "169.254.169.254:443".parse().expect("socket addr");
        let public_addr: SocketAddr = "93.184.216.34:443".parse().expect("socket addr");
        assert!(check_remote_addr_allowed(Some(loopback_addr), false).is_err());
        assert!(check_remote_addr_allowed(Some(private_addr), false).is_err());
        assert!(check_remote_addr_allowed(Some(metadata_addr), false).is_err());
        assert!(check_remote_addr_allowed(Some(public_addr), false).is_ok());
    }

    #[tokio::test]
    async fn web_page_download_imports_recipe_and_blocks_unsafe_redirects_and_oversized_bodies() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        use axum::extract::Path as AxumPath;
        use axum::http::header::LOCATION;
        use axum::http::StatusCode;
        use axum::response::IntoResponse;
        use axum::routing::get;
        use axum::Router;

        let recipe_html = r#"<!doctype html><html><head><script type="application/ld+json">{
            "@context": "https://schema.org",
            "@type": "Recipe",
            "name": "Garbanzos con espinacas",
            "recipeYield": "4",
            "prepTime": "PT15M",
            "cookTime": "PT25M",
            "recipeIngredient": ["400 g de garbanzos cocidos", "200 g de espinacas frescas"],
            "recipeInstructions": ["Sofreír las espinacas y mezclar con los garbanzos 10 minutos."]
        }</script></head><body></body></html>"#;

        let prod_hits = Arc::new(AtomicUsize::new(0));
        let prod_hits_handler = Arc::clone(&prod_hits);
        let recipe_html_ok = recipe_html.to_string();
        let recipe_html_hop = recipe_html.to_string();

        let app = Router::new()
            .route(
                "/recipe",
                get(move || {
                    prod_hits_handler.fetch_add(1, Ordering::SeqCst);
                    let body = recipe_html_ok.clone();
                    async move { (StatusCode::OK, body) }
                }),
            )
            .route(
                "/hop-ok/{n}",
                get(|AxumPath(n): AxumPath<usize>| async move {
                    let next = if n <= 1 {
                        "/recipe".to_string()
                    } else {
                        format!("/hop-ok/{}", n - 1)
                    };
                    (StatusCode::FOUND, [(LOCATION, next)], "").into_response()
                }),
            )
            .route(
                "/redir-http",
                get(|| async {
                    (
                        StatusCode::FOUND,
                        [(LOCATION, "http://recetas.example.org/lentejas")],
                        "",
                    )
                        .into_response()
                }),
            )
            .route(
                "/redir-loopback-https",
                get(|| async {
                    (
                        StatusCode::FOUND,
                        [(LOCATION, "https://127.0.0.1/secreto")],
                        "",
                    )
                        .into_response()
                }),
            )
            .route(
                "/redir-private",
                get(|| async {
                    (
                        StatusCode::FOUND,
                        [(LOCATION, "https://10.0.0.1/interno")],
                        "",
                    )
                        .into_response()
                }),
            )
            .route(
                "/redir-metadata",
                get(|| async {
                    (
                        StatusCode::FOUND,
                        [(LOCATION, "https://169.254.169.254/latest/meta-data")],
                        "",
                    )
                        .into_response()
                }),
            )
            .route(
                "/too-big",
                get(|| async {
                    let big = "a".repeat(MAX_WEB_PAGE_BYTES + 1024);
                    (StatusCode::OK, big)
                }),
            )
            .route(
                "/ok-direct",
                get(move || {
                    let body = recipe_html_hop.clone();
                    async move { (StatusCode::OK, body) }
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind local test server");
        let addr = listener.local_addr().expect("local addr");
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let state = TauriCoreState::new_in_memory_seeded().expect("state");

        // 1. URL válida en el servidor de pruebas devuelve la receta importada.
        let downloaded = download_web_page_with_options(&format!("http://{addr}/recipe"), true)
            .await
            .expect("download valid recipe page");
        let card = state.import_from_html(&downloaded).expect("import html");
        assert_eq!(card.doc.title, "Garbanzos con espinacas");

        // Hasta 5 redirecciones válidas se siguen sin problema; 6 redirecciones se rechazan.
        let via_redirects =
            download_web_page_with_options(&format!("http://{addr}/hop-ok/5"), true)
                .await
                .expect("5 hops allowed");
        assert!(via_redirects.contains("Garbanzos con espinacas"));
        let too_many_hops =
            download_web_page_with_options(&format!("http://{addr}/hop-ok/6"), true)
                .await
                .expect_err("6 hops must fail");
        assert!(matches!(
            too_many_hops,
            TauriBoundaryError::Sharing { ref code, ref message }
                if code == "too_many_redirects" && !message.is_empty()
        ));

        // 2. En modo producción (allow_local_http_for_tests = false), http:// se rechaza sin contactar.
        let hits_before_prod = prod_hits.load(Ordering::SeqCst);
        let prod_http_err = download_web_page(&format!("http://{addr}/recipe"))
            .await
            .expect_err("http:// rejected in production");
        assert_eq!(prod_hits.load(Ordering::SeqCst), hits_before_prod);
        assert!(matches!(
            prod_http_err,
            TauriBoundaryError::Sharing { ref code, ref message }
                if code == "unsafe_url" && message.contains("https://")
        ));

        // Redirecciones a http:// externo, 127.0.0.1 (https), 10.0.0.1 y 169.254.169.254 se rechazan.
        for (path, expected_code) in [
            ("/redir-http", "unsafe_url"),
            ("/redir-loopback-https", "private_url"),
            ("/redir-private", "private_url"),
            ("/redir-metadata", "private_url"),
        ] {
            let err = download_web_page_with_options(&format!("http://{addr}{path}"), true)
                .await
                .expect_err(&format!("{path} must be rejected"));
            assert!(
                matches!(
                    err,
                    TauriBoundaryError::Sharing { ref code, ref message }
                        if code == expected_code && !message.is_empty()
                ),
                "unexpected error for {path}: {err:?}"
            );
        }

        // 3. Cuerpo mayor que MAX_WEB_PAGE_BYTES se rechaza con error claro para el usuario.
        let too_big_err = download_web_page_with_options(&format!("http://{addr}/too-big"), true)
            .await
            .expect_err("oversized body must be rejected");
        assert!(matches!(
            too_big_err,
            TauriBoundaryError::Sharing { ref code, ref message }
                if code == "too_large" && !message.is_empty()
        ));

        // 4. Pegar HTML directo sigue funcionando sin red.
        assert_eq!(web_page_url(recipe_html), None);
        let pasted = state
            .import_from_html(recipe_html)
            .expect("pasted raw HTML still imports");
        assert_eq!(pasted.doc.title, "Garbanzos con espinacas");

        server.abort();
    }

    #[test]
    fn apply_import_rolls_back_all_recipes_and_keeps_pending_import_on_second_recipe_failure() {
        let state = TauriCoreState::new_in_memory_seeded().expect("state");

        let existing = state
            .capture_from_ocr_text(
                "Croquetas de jamón (4 personas)\nIngredientes:\n- 100 g de jamón serrano\n- 500 ml de leche entera\nPreparación:\n1. Cocer la bechamel 15 minutos.",
            )
            .expect("capture existing");
        let count_before = state.list_recipes().expect("list").len();
        assert_eq!(count_before, 4);

        let sender = TauriCoreState::new_in_memory_seeded().expect("sender");
        let r1 = sender
            .capture_from_ocr_text(
                "Gazpacho andaluz (4 personas)\nIngredientes:\n- 500 g de tomate\n- 30 ml de aceite de oliva\nPreparación:\n1. Triturar todo 3 minutos.",
            )
            .expect("capture r1");
        let r2_conflict = sender
            .capture_from_ocr_text(
                "Croquetas de jamón (4 personas)\nIngredientes:\n- 200 g de jamón serrano\n- 600 ml de leche entera\nPreparación:\n1. Cocer la bechamel 20 minutos.",
            )
            .expect("capture r2");
        let r3 = sender
            .capture_from_ocr_text(
                "Arroz con leche (4 personas)\nIngredientes:\n- 200 g de arroz\n- 1000 ml de leche entera\nPreparación:\n1. Cocer a fuego suave 40 minutos.",
            )
            .expect("capture r3");

        let bundle = SharedPackView {
            bundle_title: Some("Paquete de prueba".to_string()),
            shared_by: Some("Tía Pili".to_string()),
            exported_at: 1_700_000_000,
            recipes: vec![
                SharedRecipeView {
                    doc: r1.doc.clone(),
                    cover_data_url: None,
                },
                SharedRecipeView {
                    doc: r2_conflict.doc.clone(),
                    cover_data_url: None,
                },
                SharedRecipeView {
                    doc: r3.doc.clone(),
                    cover_data_url: None,
                },
            ],
        }
        .into_bundle()
        .expect("bundle");

        let preview = state.register_import_preview(bundle).expect("preview");
        let decisions_unresolved = vec![
            ImportDecisionDto {
                index: 0,
                choice: ImportChoiceDto::Save,
            },
            ImportDecisionDto {
                index: 1,
                choice: ImportChoiceDto::Save,
            },
            ImportDecisionDto {
                index: 2,
                choice: ImportChoiceDto::Save,
            },
        ];

        // 1. Conflicto en la 2ª receta: no guarda la 1ª y mantiene la importación pendiente.
        let err = state
            .apply_import(&preview.import_token, &decisions_unresolved)
            .expect_err("unresolved second recipe must abort batch");
        assert!(matches!(
            err,
            TauriBoundaryError::Sharing { ref code, .. } if code == "conflict_unresolved"
        ));
        assert_eq!(state.list_recipes().expect("list").len(), count_before);

        // Reintento con la resolución completa: importa todo una sola vez y consume el token.
        let decisions_resolved = vec![
            ImportDecisionDto {
                index: 0,
                choice: ImportChoiceDto::Save,
            },
            ImportDecisionDto {
                index: 1,
                choice: ImportChoiceDto::SaveAsFamilyVariant,
            },
            ImportDecisionDto {
                index: 2,
                choice: ImportChoiceDto::Save,
            },
        ];
        let ok = state
            .apply_import(&preview.import_token, &decisions_resolved)
            .expect("retry succeeds");
        assert_eq!((ok.saved_new, ok.saved_as_variant), (2, 1));
        assert_eq!(state.list_recipes().expect("list").len(), count_before + 3);
        assert!(state
            .apply_import(&preview.import_token, &decisions_resolved)
            .is_err());

        // 2. Fallo de escritura SQLite en mitad de lote (2ª receta de un paquete de 3 nuevas):
        // hace rollback completo de la 1ª y conserva `pending_imports` para poder reintentar.
        let b1 = sender
            .capture_from_ocr_text(
                "Lentejas estofadas (4 personas)\nIngredientes:\n- 300 g de lentejas\n- 100 g de zanahoria\nPreparación:\n1. Cocer 35 minutos.",
            )
            .expect("b1");
        let b2 = sender
            .capture_from_ocr_text(
                "Fallo segunda receta (2 personas)\nIngredientes:\n- 2 huevos\nPreparación:\n1. Batir 2 minutos.",
            )
            .expect("b2");
        let b3 = sender
            .capture_from_ocr_text(
                "Flan casero (4 personas)\nIngredientes:\n- 4 huevos\n- 500 ml de leche entera\nPreparación:\n1. Hornear al baño María 45 minutos.",
            )
            .expect("b3");
        let bundle2 = SharedPackView {
            bundle_title: Some("Segundo paquete".to_string()),
            shared_by: Some("Abuelo".to_string()),
            exported_at: 1_700_000_100,
            recipes: vec![
                SharedRecipeView {
                    doc: b1.doc.clone(),
                    cover_data_url: None,
                },
                SharedRecipeView {
                    doc: b2.doc.clone(),
                    cover_data_url: None,
                },
                SharedRecipeView {
                    doc: b3.doc.clone(),
                    cover_data_url: None,
                },
            ],
        }
        .into_bundle()
        .expect("bundle2");
        let preview2 = state.register_import_preview(bundle2).expect("preview2");

        {
            let guard = state.inner.lock().expect("lock");
            guard
                .db
                .connection()
                .execute_batch(
                    "CREATE TEMP TRIGGER fail_second_tauri_import
                     BEFORE INSERT ON recipes
                     WHEN NEW.title = 'Fallo segunda receta'
                     BEGIN
                         SELECT RAISE(ABORT, 'simulated sqlite write failure');
                     END;",
                )
                .expect("trigger");
        }

        let all_save = vec![
            ImportDecisionDto {
                index: 0,
                choice: ImportChoiceDto::Save,
            },
            ImportDecisionDto {
                index: 1,
                choice: ImportChoiceDto::Save,
            },
            ImportDecisionDto {
                index: 2,
                choice: ImportChoiceDto::Save,
            },
        ];
        let write_err = state
            .apply_import(&preview2.import_token, &all_save)
            .expect_err("mid-batch sqlite failure must roll back");
        assert!(matches!(write_err, TauriBoundaryError::Db(_)));
        assert_eq!(state.list_recipes().expect("list").len(), count_before + 3);
        {
            let guard = state.inner.lock().expect("lock");
            assert!(
                guard
                    .pending_imports
                    .iter()
                    .any(|p| p.token == preview2.import_token),
                "pending_imports must retain token after failed import"
            );
            guard
                .db
                .connection()
                .execute_batch("DROP TRIGGER temp.fail_second_tauri_import;")
                .expect("drop trigger");
        }

        // Reintento tras desaparecer el fallo transitorio: el token sigue vivo e importa las 3.
        let recovered = state
            .apply_import(&preview2.import_token, &all_save)
            .expect("retry after rollback succeeds");
        assert_eq!(recovered.saved_new, 3);
        assert_eq!(state.list_recipes().expect("list").len(), count_before + 6);
        let _ = existing;
    }

    #[test]
    fn failed_import_saves_nothing() {
        let state = TauriCoreState::new_in_memory_seeded().expect("state");
        let _local_tortilla = state
            .capture_from_ocr_text(
                "Tortilla de patatas (4 personas)\nIngredientes:\n- 500 g de patata\n- 4 huevos\nPreparación:\n1. Freír las patatas y cuajar 10 minutos.",
            )
            .expect("local tortilla");
        let initial_count = state.list_recipes().expect("initial list").len();

        let sender = TauriCoreState::new_in_memory_seeded().expect("sender");
        let r1 = sender
            .capture_from_ocr_text(
                "Pisto manchego (4 personas)\nIngredientes:\n- 300 g de calabacín\n- 300 g de tomate\nPreparación:\n1. Pochar las verduras 25 minutos.",
            )
            .expect("r1");
        let r2 = sender
            .capture_from_ocr_text(
                "Ensaladilla rusa (4 personas)\nIngredientes:\n- 400 g de patata\n- 150 g de zanahoria\nPreparación:\n1. Cocer y mezclar 20 minutos.",
            )
            .expect("r2");
        let r3_conflict = sender
            .capture_from_ocr_text(
                "Tortilla de patatas (4 personas)\nIngredientes:\n- 600 g de patata\n- 5 huevos\n- 1 cebolla\nPreparación:\n1. Freír con cebolla y cuajar 12 minutos.",
            )
            .expect("r3");

        let bundle = SharedPackView {
            bundle_title: Some("Comida de domingo".to_string()),
            shared_by: Some("Tío Pedro".to_string()),
            exported_at: 1_700_000_200,
            recipes: vec![
                SharedRecipeView {
                    doc: r1.doc.clone(),
                    cover_data_url: None,
                },
                SharedRecipeView {
                    doc: r2.doc.clone(),
                    cover_data_url: None,
                },
                SharedRecipeView {
                    doc: r3_conflict.doc.clone(),
                    cover_data_url: None,
                },
            ],
        }
        .into_bundle()
        .expect("bundle");

        let preview = state.register_import_preview(bundle).expect("preview");
        let unresolved_decisions = vec![
            ImportDecisionDto {
                index: 0,
                choice: ImportChoiceDto::Save,
            },
            ImportDecisionDto {
                index: 1,
                choice: ImportChoiceDto::Save,
            },
            ImportDecisionDto {
                index: 2,
                choice: ImportChoiceDto::Save,
            },
        ];

        // 1. La 3ª receta tiene conflicto sin resolver: no se guarda ninguna de las 3 y el error
        //    identifica claramente la receta problemática y que no se guardó ningún cambio.
        let err = state
            .apply_import(&preview.import_token, &unresolved_decisions)
            .expect_err("third recipe conflict must fail whole bundle");
        match &err {
            TauriBoundaryError::Sharing { code, message } => {
                assert_eq!(code, "conflict_unresolved");
                assert!(
                    message.contains("Tortilla de patatas"),
                    "error message must name problematic recipe: {message}"
                );
                assert!(
                    message.contains("No se ha guardado ningún cambio"),
                    "error message must state nothing was saved: {message}"
                );
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
        assert_eq!(
            state.list_recipes().expect("list after err").len(),
            initial_count
        );

        // 2. Al resolver el conflicto de la 3ª, el reintento importa las 3 sin duplicados.
        let resolved_decisions = vec![
            ImportDecisionDto {
                index: 0,
                choice: ImportChoiceDto::Save,
            },
            ImportDecisionDto {
                index: 1,
                choice: ImportChoiceDto::Save,
            },
            ImportDecisionDto {
                index: 2,
                choice: ImportChoiceDto::SaveAsFamilyVariant,
            },
        ];
        let result = state
            .apply_import(&preview.import_token, &resolved_decisions)
            .expect("resolved retry succeeds");
        assert_eq!((result.saved_new, result.saved_as_variant), (2, 1));
        assert_eq!(
            state.list_recipes().expect("list after retry").len(),
            initial_count + 3
        );

        // 3. Error de escritura en la 3ª receta de otro paquete: tampoco guarda nada y el error
        //    nombra la receta problemática e indica que no se guardó ningún cambio del paquete.
        let s1 = sender
            .capture_from_ocr_text(
                "Crema de calabaza (4 personas)\nIngredientes:\n- 600 g de calabaza\nPreparación:\n1. Cocer y triturar 25 minutos.",
            )
            .expect("s1");
        let s2 = sender
            .capture_from_ocr_text(
                "Berenjenas rellenas (4 personas)\nIngredientes:\n- 2 berenjenas\nPreparación:\n1. Hornear 30 minutos.",
            )
            .expect("s2");
        let s3 = sender
            .capture_from_ocr_text(
                "Tarta de manzana fallida (6 personas)\nIngredientes:\n- 4 manzanas\nPreparación:\n1. Hornear 40 minutos.",
            )
            .expect("s3");
        let bundle_db_fail = SharedPackView {
            bundle_title: Some("Postres y cremas".to_string()),
            shared_by: Some("Prima Marta".to_string()),
            exported_at: 1_700_000_300,
            recipes: vec![
                SharedRecipeView {
                    doc: s1.doc.clone(),
                    cover_data_url: None,
                },
                SharedRecipeView {
                    doc: s2.doc.clone(),
                    cover_data_url: None,
                },
                SharedRecipeView {
                    doc: s3.doc.clone(),
                    cover_data_url: None,
                },
            ],
        }
        .into_bundle()
        .expect("bundle_db_fail");
        let preview_fail = state
            .register_import_preview(bundle_db_fail)
            .expect("preview_fail");

        {
            let guard = state.inner.lock().expect("lock");
            guard
                .db
                .connection()
                .execute_batch(
                    "CREATE TEMP TRIGGER fail_third_recipe
                     BEFORE INSERT ON recipes
                     WHEN NEW.title = 'Tarta de manzana fallida'
                     BEGIN
                         SELECT RAISE(ABORT, 'disk full');
                     END;",
                )
                .expect("trigger");
        }
        let db_err = state
            .apply_import(&preview_fail.import_token, &unresolved_decisions)
            .expect_err("third recipe write failure must abort batch");
        match db_err {
            TauriBoundaryError::Db(msg) => {
                assert!(
                    msg.contains("Tarta de manzana fallida"),
                    "db error must name failing recipe: {msg}"
                );
                assert!(
                    msg.contains("No se ha guardado ningún cambio del paquete"),
                    "db error must state nothing was saved: {msg}"
                );
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
        assert_eq!(
            state.list_recipes().expect("list unchanged").len(),
            initial_count + 3
        );
    }

    #[tokio::test]
    async fn create_share_link_sends_public_hint_title_in_body_not_url_query() {
        use std::sync::{Arc, Mutex};
        use tokio::net::TcpListener;

        let captured_uris: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let captured_clone = Arc::clone(&captured_uris);
        let spy_app = recetario_relay_server::build_relay_router(
            recetario_relay_server::RelayAppState::new_in_memory(),
        )
        .layer(axum::middleware::from_fn(
            move |req: axum::extract::Request, next: axum::middleware::Next| {
                let captured = Arc::clone(&captured_clone);
                async move {
                    if let Ok(mut guard) = captured.lock() {
                        guard.push(req.uri().to_string());
                    }
                    next.run(req).await
                }
            },
        ));

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind spy server");
        let base_url = format!("http://{}", listener.local_addr().expect("local addr"));
        let server_handle = tokio::spawn(async move {
            let _ = axum::serve(listener, spy_app).await;
        });

        let state = TauriCoreState::new_in_memory_seeded().expect("seeded");
        state.set_relay_base_url(&base_url).expect("relay url");
        let recipes = state.list_recipes().expect("recipes");
        let first = &recipes[0];

        let link = state
            .create_share_link(ShareRequestDto {
                recipe_ids: vec![first.doc.id.clone()],
                bundle_title: None,
                shared_by: Some("Abuela Carmen".to_string()),
                covers: HashMap::new(),
                public_preview: true,
            })
            .await
            .expect("create_share_link");

        assert!(
            link.public_hint_title.is_some(),
            "la respuesta debe conservar public_hint_title"
        );
        let uris = captured_uris.lock().expect("lock").clone();
        assert_eq!(uris.len(), 1);
        assert!(
            !uris[0].contains("public_hint_title"),
            "la URL de POST /v1/share no debe incluir public_hint_title: {}",
            uris[0]
        );
        assert!(
            uris[0].starts_with("/v1/share?delete_hash="),
            "URL inesperada: {}",
            uris[0]
        );

        server_handle.abort();
    }
}
