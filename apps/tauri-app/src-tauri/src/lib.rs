#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

pub mod dictation;
pub mod sharing;
pub mod spaces;
mod typed_code;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use base64::engine::general_purpose::STANDARD as BASE64_STD;
use base64::Engine as _;
use recetario_book_engine::print_provider::{
    LocalEstimatorPrintProvider, PrintProvider, PrintQuoteRequest,
};
use recetario_book_engine::{
    compile_book_pdfs, inspect_image_dimensions, BindingType, BookPhotoAsset, BookProjectSpec,
    BookTemplateStyle, CuratableRecipe, TrimSize,
};
use recetario_crypto::{
    approve_qr_session_from_mobile, blake3_256, decode_base64url, encode_base64url,
    fill_random_bytes, parse_qr_pairing_uri, seal_sync_delta, verify_and_seal_for_mailbox,
    Argon2BackupParams, CryptoError, HybridSigningKeypair, MailboxKeypair, ParsedQrPairingUri,
    SharedRecipeBundle, SyncChannelKey, SyncDeltaPayloadV1, SyncSender, XWING_SECRET_SEED_BYTES,
};
use recetario_db::{
    CollaborativeMailboxRow, Database, DbError, LinkedBrowserRow, PendingSyncOp, RecipeSpaceMark,
    SaveRecipeInput, SpaceNotice, StoredRecipe,
};
use recetario_domain::relay_protocol::{
    current_unix_seconds, ApproveQrSessionRequest, ApproveQrSessionResponse,
};
use recetario_domain::{
    new_uuid_v7, BookChapterPlan, BookOutline, Difficulty, DishCategory, ExtractionEngine,
    FlavorProfile, IngredientItem, RecipeDocV1, ScaledRecipe, ScalingMode, SharedRecipeEntry,
    SourceType, StepItem, SubstitutionGoal,
};
use recetario_heuristic_nlp::{
    apply_suggestions, build_written_recipe, review_recipe, RecipeReview, Suggestion, WrittenRecipe,
};
use recetario_importer::import_recipe_from_html;
use recetario_local_embed::{format_recipe_for_embedding, DeterministicEmbedder, TextEmbedder};
use recetario_nutrition::{
    analyze_recipe_nutrition, apply_substitutions, suggest_substitutions, AppliedSubstitution,
    FoodCatalogIndex,
};
use recetario_sync_backup::{
    create_snapshot_bytes_in, remove_stale_scratch_files, restore_snapshot_bytes_atomic,
    restore_snapshot_bytes_into_database, BackupError, BackupProtection, ScratchFile,
};
use seed_builder::{default_culinary_substitutions, default_food_catalog};
use serde::{Deserialize, Serialize};
use tauri_plugin_local_ai::{
    LocalAiCapability, LocalAiError, LocalAiOrchestrator, OnDeviceAssistant,
};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri_plugin_local_ocr::DesktopOcrEngine;
use tauri_plugin_local_ocr::{LocalOcr, LocalOcrError, OcrImageRequest, OcrRecognitionResponse};
use tauri_plugin_mobile_security::{
    BiometricKind, BiometricPromptRequest, MobileSecurityError, SecurityStatus,
};
use thiserror::Error;

pub use sharing::{
    CocinaFileExportDto, CollaborativeMailboxDto, ImportChoiceDto, ImportDecisionDto,
    ImportPreviewDto, ImportPreviewOutcomeDto, ImportPreviewRecipeDto, ImportResultDto,
    ImportSourceDto, MailboxPickupPreviewDto, MailboxUnreadableItemDto, OfflineQrDto, ShareLinkDto,
    ShareRequestDto, SyncPullResultDto, SyncPushResultDto, DEFAULT_RELAY_BASE_URL,
    MAX_MAILBOX_ITEM_BYTES, MAX_MAILBOX_LIST_BYTES, MAX_SHARE_BLOB_BYTES, MAX_SYNC_PULL_BYTES,
};

use spaces::{card_with_spaces, db_failure, mark_card};
pub use spaces::{
    SpaceDto, SpaceInvitePreviewDto, SpaceMemberDto, SpaceRequestDto, SpaceSyncDto, Spaces,
};

const APP_SETTING_LAST_BACKUP_ISO: &str = "last_backup_iso";
/// Estado del asistente cuando no hay ningún modelo del sistema disponible.
const NO_MODEL_AI_STATUS: &str = "Motor determinista (sin modelo)";

/// Día (`AAAA-MM-DD`) que marca el reloj del dispositivo, adelantado `utc_offset_minutes` respecto
/// de UTC. El desfase lo da la interfaz porque Rust no conoce la zona horaria del teléfono.
fn local_day(unix_seconds: i64, utc_offset_minutes: i32) -> String {
    let local = unix_seconds.saturating_add(i64::from(utc_offset_minutes) * 60);
    let mut iso = format_unix_to_iso8601_utc(local);
    iso.truncate(iso.find('T').unwrap_or(iso.len()));
    iso
}

fn format_unix_to_iso8601_utc(unix_seconds: i64) -> String {
    let days = unix_seconds.div_euclid(86_400);
    let rem = unix_seconds.rem_euclid(86_400);
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;

    // Algoritmo civil_from_days (Howard Hinnant) sobre días desde 1970-01-01.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };

    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Error tipado y serializable en la frontera IPC de Tauri (`AGENTS.md` Guardarraíl #2).
#[derive(Debug, Clone, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum TauriBoundaryError {
    #[error("error de dominio: {0}")]
    Domain(String),
    #[error("error de base de datos SQLite local: {0}")]
    Db(String),
    #[error("error nutricional: {0}")]
    Nutrition(String),
    #[error("error de captura o importación: {0}")]
    Capture(String),
    #[error("la lectura de fotos con cámara solo está disponible en iPhone y Android")]
    NativeImageOcrUnavailableOnDesktop,
    #[error("error del motor editorial Typst: {0}")]
    BookEngine(String),
    #[error("error criptográfico o de backup: {0}")]
    CryptoOrBackup(String),
    #[error("la copia de seguridad necesita una contraseña para abrirse")]
    BackupPassphraseRequired,
    #[error("la contraseña de la copia de seguridad no es correcta")]
    BackupWrongPassphrase,
    #[error("la copia de seguridad no está cifrada y se ha indicado una contraseña")]
    BackupNotEncrypted,
    #[error("el archivo de copia de seguridad está dañado o no es válido: {0}")]
    BackupCorrupted(String),
    #[error("bloqueo interno de estado concurrente")]
    StatePoisoned,
    /// Fallo al compartir o importar. `message` es una frase en castellano pensada para mostrarla tal
    /// cual al usuario; `code` identifica el caso para pruebas y registros.
    #[error("{message}")]
    Sharing { code: String, message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecipeCardDto {
    pub doc: RecipeDocV1,
    pub slug: String,
    pub total_minutes: u16,
    pub dietary_flags: Vec<String>,
    pub times_cooked: u32,
    pub family_rating: Option<u8>,
    pub cover_data_url: Option<String>,
    /// Nombre de quien compartió la receta, si llegó de otra persona.
    #[serde(default)]
    pub shared_by: Option<String>,
    /// `id` de la receta de la que esta es variante familiar, si lo es.
    #[serde(default)]
    pub variant_of_recipe_id: Option<String>,
    /// Buzones en los que está la receta.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spaces: Vec<RecipeSpaceMark>,
    /// Es de un buzón y no se puede cambiar ni borrar.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
}

/// Borrador interpretado sin guardar en SQLite, para revisión del usuario antes de persistir.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedRecipeDraftDto {
    pub doc: RecipeDocV1,
    pub source_type: SourceType,
    pub extraction_engine: ExtractionEngine,
    pub nutrition: NutritionPerServingDto,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchDetectedFiltersDto {
    pub max_minutes: Option<u16>,
    pub category: Option<DishCategory>,
    pub min_spicy: Option<u8>,
    pub dietary_flags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HybridSearchResponseDto {
    pub items: Vec<RecipeCardDto>,
    pub detected_filters: SearchDetectedFiltersDto,
    pub elapsed_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NutritionPerServingDto {
    pub kcal: f64,
    pub protein_g: f64,
    pub carbs_g: f64,
    pub sugars_g: f64,
    pub fat_g: f64,
    pub saturated_fat_g: f64,
    pub fiber_g: f64,
    pub sodium_mg: f64,
    pub protein_ring_fraction: f64,
    pub carbs_ring_fraction: f64,
    pub fat_ring_fraction: f64,
    pub protein_ring_ref_g: f64,
    pub carbs_ring_ref_g: f64,
    pub fat_ring_ref_g: f64,
    pub allergens: Vec<String>,
    pub dietary_badges: Vec<String>,
    pub confidence_coverage: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VariantSuggestionDto {
    pub rule_id: String,
    pub goal: SubstitutionGoal,
    pub ingredient_id: String,
    pub ingredient_text: String,
    pub matched_food_id: String,
    pub replacement_food_id: Option<String>,
    pub replacement_name_es: Option<String>,
    pub suggested_grams: Option<f64>,
    pub replacement_text_es: String,
    pub technique_note_es: Option<String>,
    pub attribution_note_es: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookSpecInputDto {
    pub title: String,
    pub subtitle: String,
    pub dedication: String,
    pub binding_type: BindingType,
    pub trim_size: TrimSize,
    pub paper_ppi: u16,
    pub template_style: BookTemplateStyle,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookChapterDto {
    pub title: String,
    pub subtitle: Option<String>,
    pub recipe_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DpiWarningDto {
    pub recipe_id: String,
    pub recipe_title: String,
    pub effective_dpi: f64,
    pub minimum_required_dpi: f64,
    pub message_es: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookPreviewDto {
    pub title: String,
    pub subtitle: String,
    pub dedication: String,
    pub binding_type: BindingType,
    pub trim_size: TrimSize,
    pub paper_ppi: u16,
    pub template_style: BookTemplateStyle,
    pub estimated_pages: u32,
    pub spine_width_mm: f64,
    pub gutter_mm: f64,
    pub chapters: Vec<BookChapterDto>,
    pub audited_photos: usize,
    pub minimum_observed_dpi: Option<f64>,
    pub all_photos_pass_dpi: bool,
    pub dpi_warnings: Vec<DpiWarningDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompiledBookDownloadDto {
    pub interior_pdf_b64: String,
    pub cover_pdf_b64: String,
    pub interior_page_count: u32,
    pub spine_width_mm: f64,
    pub spread_width_mm: f64,
    pub spread_height_mm: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrintQuoteDto {
    pub quote_id: String,
    pub currency: String,
    pub printing_cents: u64,
    pub shipping_cents: u64,
    pub total_cents: u64,
    pub estimated_delivery_days: u8,
    #[serde(default)]
    pub trim_size: String,
    #[serde(default)]
    pub paper_ppi: u16,
    #[serde(default)]
    pub shipping_included: bool,
    #[serde(default)]
    pub shipping_note: Option<String>,
}

fn pairing_not_confirmed(qr_uri: &str) -> TauriBoundaryError {
    sharing::sharing_error(
        "pairing_not_confirmed",
        if typed_code::is_reference(qr_uri) {
            "No se ha conectado el ordenador porque falta tu confirmación. Escribe el código otra vez."
        } else {
            "No se ha conectado el ordenador porque falta tu confirmación. Vuelve a hacer la foto."
        },
    )
}

/// Ordenador que se va a vincular: el del QR fotografiado o el del código escrito.
enum PairingTarget {
    Qr(ParsedQrPairingUri),
    TypedCode(typed_code::ResolvedTypedCode),
}

impl PairingTarget {
    fn pairing(&self) -> &ParsedQrPairingUri {
        match self {
            Self::Qr(parsed) => parsed,
            Self::TypedCode(resolved) => &resolved.pairing,
        }
    }
}

async fn fetch_qr_public_key(
    client: &reqwest::Client,
    base: &str,
    parsed: &ParsedQrPairingUri,
) -> Result<Vec<u8>, TauriBoundaryError> {
    let response = client
        .get(format!("{base}/v1/qr/session/{}/pubkey", parsed.session_id))
        .send()
        .await
        .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
    if !response.status().is_success() {
        return Err(TauriBoundaryError::CryptoOrBackup(format!(
            "sesión QR expirada o inexistente en relay ({})",
            response.status()
        )));
    }
    sharing::read_body_bounded(response, recetario_crypto::XWING_PUBLIC_KEY_BYTES).await
}

/// Devuelve la respuesta solo si el servidor ha aceptado la aprobación.
async fn send_qr_approval(
    client: &reqwest::Client,
    base: &str,
    parsed: &ParsedQrPairingUri,
    req: &ApproveQrSessionRequest,
) -> Result<reqwest::Response, TauriBoundaryError> {
    let response = client
        .post(format!(
            "{base}/v1/qr/session/{}/approve",
            parsed.session_id
        ))
        .json(req)
        .send()
        .await
        .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
    if !response.status().is_success() {
        let status = response.status();
        return Err(TauriBoundaryError::CryptoOrBackup(format!(
            "el relay rechazó la aprobación QR ({status})"
        )));
    }
    Ok(response)
}

/// Aprobación lista para enviar y el navegador que se apuntará si el servidor la acepta.
struct PreparedWebApproval {
    req: ApproveQrSessionRequest,
    record: LinkedBrowserRecord,
    /// Solo con un código escrito.
    relay_approval_token_b64: Option<zeroize::Zeroizing<String>>,
}

/// Borra la confirmación de vinculación y el código escrito al salir del intento.
struct SpendPairingConfirmation<'a>(&'a TauriCoreState);

impl Drop for SpendPairingConfirmation<'_> {
    fn drop(&mut self) {
        // Si el estado está envenenado no se puede vincular nada de todos modos.
        let _ = self.0.forget_web_pairing_confirmation();
        let _ = self.0.set_resolved_typed_code(None);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupStatusDto {
    pub runtime_label: String,
    pub local_ai_status: String,
    pub biometric_available: bool,
    pub wake_lock_active: bool,
    pub last_backup_iso: Option<String>,
    pub active_recipes_count: usize,
    pub mailbox_invite_url: Option<String>,
}

impl BackupStatusDto {
    /// Completa el estado con lo que los plugins dicen de este dispositivo. El núcleo no lo sabe y
    /// por sí solo responde que no hay biometría ni modelo.
    #[must_use]
    pub fn with_device(
        mut self,
        security: Option<&SecurityStatus>,
        ai: &LocalAiCapability,
    ) -> Self {
        self.biometric_available = security.is_some_and(|status| {
            status.biometrics_available
                && matches!(
                    status.biometric_kind,
                    BiometricKind::FaceId
                        | BiometricKind::TouchId
                        | BiometricKind::AndroidBiometric
                )
        });
        self.local_ai_status = match ai {
            LocalAiCapability::AppleFoundationModels => "Modelo de Apple en el dispositivo",
            LocalAiCapability::AndroidGeminiNano => "Modelo Gemini Nano en el dispositivo",
            LocalAiCapability::Unavailable(_) => NO_MODEL_AI_STATUS,
        }
        .to_string();
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportedBackupDto {
    pub filename: String,
    pub bytes_b64: String,
    pub unique_blobs: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedBrowserDto {
    pub channel_id: String,
    pub device_label: String,
    pub relay_base_url: String,
    pub paired_at_unix: i64,
    pub last_synced_seq: u64,
    pub revoked: bool,
    /// Se ha pedido anular y el servidor todavía no lo ha confirmado: el navegador conserva el
    /// acceso al canal, pero la app ya no le publica ni descarga nada.
    #[serde(default)]
    pub revocation_pending: bool,
}

pub(crate) struct LinkedBrowserRecord {
    pub(crate) info: LinkedBrowserDto,
    pub(crate) sync_key: SyncChannelKey,
    pub(crate) revoke_secret_b64: zeroize::Zeroizing<String>,
    pub(crate) last_pulled_seq: u64,
}

impl LinkedBrowserRecord {
    /// Solo se intercambian recetas con un navegador sin anulación, ni hecha ni pendiente.
    pub(crate) fn accepts_sync(&self) -> bool {
        !self.info.revoked && !self.info.revocation_pending
    }
}

pub(crate) fn linked_browser_row_from_record(rec: &LinkedBrowserRecord) -> LinkedBrowserRow {
    LinkedBrowserRow {
        channel_id: rec.info.channel_id.clone(),
        device_label: rec.info.device_label.clone(),
        relay_base_url: rec.info.relay_base_url.clone(),
        sync_key_b64: rec.sync_key.to_base64url(),
        revoke_secret_b64: rec.revoke_secret_b64.to_string(),
        paired_at_unix: rec.info.paired_at_unix,
        last_synced_seq: rec.info.last_synced_seq,
        last_pulled_seq: rec.last_pulled_seq,
        revoked: rec.info.revoked,
        revocation_pending: rec.info.revocation_pending,
    }
}

pub(crate) fn enqueue_sync_for_active_browsers(
    db: &mut Database,
    linked_browsers: &[LinkedBrowserRecord],
    recipe_id: &str,
    op: PendingSyncOp,
    exclude_channel_id: Option<&str>,
) -> Result<(), TauriBoundaryError> {
    let channel_ids: Vec<String> = linked_browsers
        .iter()
        .filter(|b| b.accepts_sync() && exclude_channel_id != Some(b.info.channel_id.as_str()))
        .map(|b| b.info.channel_id.clone())
        .collect();
    db.enqueue_sync_change_for_channels(&channel_ids, recipe_id, op)
        .map_err(|e| TauriBoundaryError::Db(e.to_string()))
}

fn linked_browsers_from_db(db: &Database) -> Result<Vec<LinkedBrowserRecord>, TauriBoundaryError> {
    let rows = db
        .list_linked_browsers()
        .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
    let mut records = Vec::with_capacity(rows.len());
    for row in rows {
        let sync_key = SyncChannelKey::from_base64url(&row.sync_key_b64)
            .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
        records.push(LinkedBrowserRecord {
            info: LinkedBrowserDto {
                channel_id: row.channel_id,
                device_label: row.device_label,
                relay_base_url: row.relay_base_url,
                paired_at_unix: row.paired_at_unix,
                last_synced_seq: row.last_synced_seq,
                revoked: row.revoked,
                revocation_pending: row.revocation_pending,
            },
            sync_key,
            revoke_secret_b64: zeroize::Zeroizing::new(row.revoke_secret_b64),
            last_pulled_seq: row.last_pulled_seq,
        });
    }
    Ok(records)
}

/// Estado centralizado en Rust del contenedor Tauri v2.
#[derive(Clone)]
pub struct TauriCoreState {
    inner: Arc<CoreCell>,
}

/// Datos de la aplicación. Mientras está cerrada con huella, cara o código, nadie puede leerlos.
struct CoreCell {
    data: Mutex<CoreInner>,
    locked: AtomicBool,
    /// Lo retiene la operación que esté cambiando o sincronizando un buzón. Dura lo que sus peticiones
    /// de red, durante las que `data` queda libre.
    space_gate: tauri::async_runtime::Mutex<()>,
}

/// La aplicación está cerrada o un fallo anterior dejó los datos inutilizables.
#[derive(Debug)]
struct CoreUnavailable;

impl CoreCell {
    fn new(data: CoreInner) -> Self {
        Self {
            data: Mutex::new(data),
            locked: AtomicBool::new(false),
            space_gate: tauri::async_runtime::Mutex::new(()),
        }
    }

    fn lock(&self) -> Result<MutexGuard<'_, CoreInner>, CoreUnavailable> {
        if self.locked.load(Ordering::Acquire) {
            return Err(CoreUnavailable);
        }
        self.data.lock().map_err(|_| CoreUnavailable)
    }
}

pub(crate) struct CollaborativeMailboxRecord {
    pub(crate) box_id: String,
    pub(crate) relay_base_url: String,
    pub(crate) keypair: MailboxKeypair,
    pub(crate) owner_token_b64: zeroize::Zeroizing<String>,
    pub(crate) invite_url: String,
    pub(crate) created_at: i64,
}

pub(crate) fn collaborative_mailbox_row_from_record(
    rec: &CollaborativeMailboxRecord,
) -> CollaborativeMailboxRow {
    let seed = rec.keypair.export_secret_seed();
    CollaborativeMailboxRow {
        box_id: rec.box_id.clone(),
        relay_base_url: rec.relay_base_url.clone(),
        secret_seed_b64: encode_base64url(seed.as_ref()),
        owner_token_b64: rec.owner_token_b64.to_string(),
        invite_url: rec.invite_url.clone(),
        created_at: rec.created_at,
    }
}

pub(crate) fn generate_owner_token_b64() -> Result<zeroize::Zeroizing<String>, TauriBoundaryError> {
    use zeroize::Zeroize;
    let mut raw = [0_u8; 32];
    fill_random_bytes(&mut raw).map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
    let encoded = zeroize::Zeroizing::new(encode_base64url(&raw));
    raw.zeroize();
    Ok(encoded)
}

pub(crate) fn owner_token_hash_from_b64(token_b64: &str) -> Result<String, TauriBoundaryError> {
    use zeroize::Zeroize;
    let mut raw = decode_base64url(token_b64)
        .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
    let hash = encode_base64url(&blake3_256(&raw));
    raw.zeroize();
    Ok(hash)
}

fn mailboxes_from_db(
    db: &Database,
) -> Result<(HashMap<String, CollaborativeMailboxRecord>, Option<String>), TauriBoundaryError> {
    use zeroize::Zeroize;
    let rows = db
        .list_collaborative_mailboxes()
        .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
    let last_invite = rows.first().map(|r| r.invite_url.clone());
    let mut map = HashMap::with_capacity(rows.len());
    for row in rows {
        let mut raw_seed = decode_base64url(&row.secret_seed_b64)
            .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
        if raw_seed.len() != XWING_SECRET_SEED_BYTES {
            let actual = raw_seed.len();
            raw_seed.zeroize();
            return Err(TauriBoundaryError::CryptoOrBackup(format!(
                "semilla de buzón inválida: esperados {XWING_SECRET_SEED_BYTES} bytes, recibidos {actual}"
            )));
        }
        let mut seed_arr = [0_u8; XWING_SECRET_SEED_BYTES];
        seed_arr.copy_from_slice(&raw_seed);
        raw_seed.zeroize();
        let keypair = MailboxKeypair::from_secret_seed(seed_arr);
        seed_arr.zeroize();
        let key = row.box_id.to_ascii_lowercase();
        map.insert(
            key,
            CollaborativeMailboxRecord {
                box_id: row.box_id,
                relay_base_url: row.relay_base_url,
                keypair,
                owner_token_b64: zeroize::Zeroizing::new(row.owner_token_b64),
                invite_url: row.invite_url,
                created_at: row.created_at,
            },
        );
    }
    Ok((map, last_invite))
}

pub(crate) struct CoreInner {
    pub(crate) db: Database,
    db_path: Option<PathBuf>,
    pub(crate) catalog_index: Arc<FoodCatalogIndex>,
    substitutions: Arc<Vec<recetario_domain::CulinarySubstitution>>,
    pub(crate) embedder: DeterministicEmbedder,
    pub(crate) cover_images: HashMap<String, String>,
    pub(crate) media_dir: Option<PathBuf>,
    wake_lock_active: bool,
    /// Aviso de pantalla pendiente de respuesta: `(ticket, qr_uri)`.
    pending_screen_pairing: Option<(String, String)>,
    /// Código QR, o referencia del código escrito, cuya vinculación se acaba de confirmar. Sirve
    /// para una sola vinculación.
    confirmed_pairing: Option<String>,
    resolved_typed_code: Option<typed_code::ResolvedTypedCode>,
    device_signing_kp: HybridSigningKeypair,
    pub(crate) linked_browsers: Vec<LinkedBrowserRecord>,
    last_backup_iso: Option<String>,
    pub(crate) mailboxes: HashMap<String, CollaborativeMailboxRecord>,
    pub(crate) last_mailbox_invite: Option<String>,
    /// Servidor al que se suben los enlaces compartidos y en el que se crean los buzones.
    pub(crate) relay_base_url: String,
    /// Paquetes abiertos en la vista previa de importación, a la espera de la decisión del usuario.
    pending_imports: Vec<sharing::PendingImport>,
    /// Cambios de ordenadores enseñados y sin decidir, por `sync_id`.
    sync_offers: HashMap<String, SharedRecipeEntry>,
    /// Mapea `import_token` -> `(box_key, item_ids)` para confirmar `DELETE .../items/{item_id}` tras guardar/descartar.
    pub(crate) pending_mailbox_pickups: HashMap<String, (String, Vec<String>)>,
}

impl TauriCoreState {
    /// Inicializa una instancia en memoria precargada con el catálogo semilla y recetas familiares iniciales.
    pub fn new_in_memory_seeded() -> Result<Self, TauriBoundaryError> {
        let db = Database::open_in_memory().map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        Self::bootstrap_db(db, None, None, true)
    }

    /// Inicializa o abre un archivo SQLite local en disco y asegura la semilla nutricional.
    pub fn open_at_path(
        sqlite_path: PathBuf,
        media_dir: Option<PathBuf>,
    ) -> Result<Self, TauriBoundaryError> {
        if let Some(parent) = sqlite_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Some(ref mdir) = media_dir {
            let _ = fs::create_dir_all(mdir);
        }
        let db = Database::open(&sqlite_path).map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        // Copias intermedias sin cifrar que una ejecución anterior no llegó a borrar (cierre forzado
        // durante una exportación o una restauración). Una hora de margen deja intactas las de otra
        // instancia de la app que esté exportando ahora.
        let _ = remove_stale_scratch_files(
            Some(&sqlite_path),
            std::time::Duration::from_secs(STALE_SCRATCH_FILE_AGE_SECS),
        );
        Self::bootstrap_db(db, Some(sqlite_path), media_dir, false)
    }

    pub fn is_locked(&self) -> bool {
        self.inner.locked.load(Ordering::Acquire)
    }

    pub fn set_locked(&self, locked: bool) {
        self.inner.locked.store(locked, Ordering::Release);
    }

    /// Quita las recetas de ejemplo que ponían las versiones anteriores, si siguen sin tocar.
    pub fn remove_untouched_examples(&self) -> Result<(), TauriBoundaryError> {
        let examples = starter_family_recipes();
        let untouched: Vec<String> = self
            .list_recipes()?
            .into_iter()
            .filter(|card| {
                !card.read_only
                    && card.cover_data_url.is_none()
                    && examples
                        .iter()
                        .any(|example| example.has_same_content_ignoring_ids(&card.doc))
            })
            .map(|card| card.doc.id)
            .collect();
        untouched.iter().try_for_each(|id| self.delete_recipe(id))
    }

    fn bootstrap_db(
        mut db: Database,
        db_path: Option<PathBuf>,
        media_dir: Option<PathBuf>,
        with_examples: bool,
    ) -> Result<Self, TauriBoundaryError> {
        let foods = default_food_catalog();
        let substitutions = default_culinary_substitutions();
        if db
            .list_food_catalog()
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?
            .is_empty()
        {
            db.upsert_food_catalog(&foods)
                .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
            db.upsert_culinary_substitutions(&substitutions)
                .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        }

        let catalog_index = Arc::new(FoodCatalogIndex::new(foods));
        let substitutions = Arc::new(substitutions);
        let embedder =
            DeterministicEmbedder::new().map_err(|e| TauriBoundaryError::Capture(e.to_string()))?;

        let existing = db
            .list_active_recipes()
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        let cover_images = load_covers(
            media_dir.as_deref(),
            existing.iter().map(|stored| stored.doc.id.as_str()),
        );
        // Solo para las pruebas: la aplicación empieza vacía y la llena quien la usa.
        if with_examples && existing.is_empty() {
            for doc in starter_family_recipes() {
                save_and_index_recipe(
                    &mut db,
                    &catalog_index,
                    &embedder,
                    doc,
                    SourceType::Manual,
                    ExtractionEngine::RustHeuristic,
                )?;
            }
        }

        let device_signing_kp = HybridSigningKeypair::generate()
            .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
        let last_backup_iso = db
            .get_app_setting(APP_SETTING_LAST_BACKUP_ISO)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        let linked_browsers = linked_browsers_from_db(&db)?;
        let (mailboxes, last_mailbox_invite) = mailboxes_from_db(&db)?;

        Ok(Self {
            inner: Arc::new(CoreCell::new(CoreInner {
                db,
                db_path,
                catalog_index,
                substitutions,
                embedder,
                cover_images,
                media_dir,
                wake_lock_active: false,
                pending_screen_pairing: None,
                confirmed_pairing: None,
                resolved_typed_code: None,
                device_signing_kp,
                linked_browsers,
                last_backup_iso,
                mailboxes,
                last_mailbox_invite,
                relay_base_url: DEFAULT_RELAY_BASE_URL.to_string(),
                pending_imports: Vec::new(),
                sync_offers: HashMap::new(),
                pending_mailbox_pickups: HashMap::new(),
            })),
        })
    }

    pub fn list_recipes(&self) -> Result<Vec<RecipeCardDto>, TauriBoundaryError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let stored = guard
            .db
            .list_active_recipes()
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        let mut spaces = guard.db.recipe_spaces(None).map_err(db_failure)?;
        Ok(stored
            .into_iter()
            .map(|r| {
                let marks = spaces.remove(&r.doc.id).unwrap_or_default();
                let mut card = map_stored_to_card(r, &guard.cover_images);
                mark_card(&mut card, marks);
                card
            })
            .collect())
    }

    pub fn search_hybrid(
        &self,
        query: &str,
    ) -> Result<HybridSearchResponseDto, TauriBoundaryError> {
        let t0 = Instant::now();
        let guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let q_vec = guard
            .embedder
            .embed_query(query)
            .map_err(|e| TauriBoundaryError::Capture(e.to_string()))?;
        let (extracted, hits) = guard
            .db
            .search_recipes_hybrid_rrf(query, Some(&q_vec), 30)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;

        let mut items = Vec::with_capacity(hits.len());
        for hit in hits {
            if let Some(st) = guard
                .db
                .get_recipe(&hit.recipe_id)
                .map_err(|e| TauriBoundaryError::Db(e.to_string()))?
            {
                items.push(card_with_spaces(&guard.db, st, &guard.cover_images)?);
            }
        }

        Ok(HybridSearchResponseDto {
            items,
            detected_filters: SearchDetectedFiltersDto {
                max_minutes: extracted.filters.max_total_minutes,
                category: extracted.filters.category,
                min_spicy: extracted.filters.min_spicy,
                dietary_flags: extracted.filters.required_dietary_flags,
            },
            elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
        })
    }

    /// Interpreta texto OCR o pegado devolviendo el borrador y su análisis nutricional sin escribir en SQLite.
    pub fn parse_capture(
        &self,
        raw_text: &str,
    ) -> Result<ParsedRecipeDraftDto, TauriBoundaryError> {
        self.parse_capture_with_assistant(raw_text, None)
    }

    pub fn parse_capture_with_assistant(
        &self,
        raw_text: &str,
        assistant: Option<&dyn OnDeviceAssistant>,
    ) -> Result<ParsedRecipeDraftDto, TauriBoundaryError> {
        let (catalog_index, substitutions) = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| TauriBoundaryError::StatePoisoned)?;
            (
                Arc::clone(&guard.catalog_index),
                Arc::clone(&guard.substitutions),
            )
        };

        let orchestrated = match assistant {
            Some(ai) => LocalAiOrchestrator::new(
                BorrowedOnDeviceAssistant(ai),
                Arc::clone(&catalog_index),
                substitutions,
            )
            .structure_ocr_with_fallback(raw_text),
            None => LocalAiOrchestrator::new(
                UnavailableOnDeviceAssistant,
                Arc::clone(&catalog_index),
                substitutions,
            )
            .structure_ocr_with_fallback(raw_text),
        }
        .map_err(|e| TauriBoundaryError::Capture(e.to_string()))?;

        let nutrition = compute_nutrition_dto(&orchestrated.doc, &catalog_index)?;
        Ok(ParsedRecipeDraftDto {
            doc: orchestrated.doc,
            source_type: SourceType::OcrPhoto,
            extraction_engine: orchestrated.engine_used,
            nutrition,
        })
    }

    /// Valida, guarda e indexa un documento recibido del frontend tras la revisión del usuario.
    pub fn save_recipe(
        &self,
        doc: RecipeDocV1,
        source_type: SourceType,
    ) -> Result<RecipeCardDto, TauriBoundaryError> {
        let default_engine = match source_type {
            SourceType::Url => ExtractionEngine::SchemaOrg,
            _ => ExtractionEngine::RustHeuristic,
        };
        self.save_recipe_with_engine(doc, source_type, default_engine)
    }

    pub fn save_recipe_with_engine(
        &self,
        doc: RecipeDocV1,
        source_type: SourceType,
        extraction_engine: ExtractionEngine,
    ) -> Result<RecipeCardDto, TauriBoundaryError> {
        doc.validate()
            .map_err(|e| TauriBoundaryError::Domain(e.to_string()))?;

        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let CoreInner {
            ref mut db,
            ref catalog_index,
            ref embedder,
            ref cover_images,
            ref linked_browsers,
            ..
        } = *guard;
        let stored = save_and_index_recipe(
            db,
            catalog_index,
            embedder,
            doc,
            source_type,
            extraction_engine,
        )?;
        enqueue_sync_for_active_browsers(
            db,
            linked_browsers,
            &stored.doc.id,
            PendingSyncOp::Upsert,
            None,
        )?;
        card_with_spaces(db, stored, cover_images)
    }

    pub fn capture_from_ocr_text(
        &self,
        raw_text: &str,
    ) -> Result<RecipeCardDto, TauriBoundaryError> {
        self.capture_from_ocr_text_with_assistant(raw_text, None)
    }

    pub fn capture_from_ocr_text_with_assistant(
        &self,
        raw_text: &str,
        assistant: Option<&dyn OnDeviceAssistant>,
    ) -> Result<RecipeCardDto, TauriBoundaryError> {
        let draft = self.parse_capture_with_assistant(raw_text, assistant)?;
        self.save_recipe_with_engine(draft.doc, draft.source_type, draft.extraction_engine)
    }

    /// Campos de una receta guardada, para corregirla.
    pub fn written_fields(&self, recipe_id: &str) -> Result<WrittenRecipe, TauriBoundaryError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        guard
            .db
            .get_recipe(recipe_id)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?
            .map(|stored| WrittenRecipe::from_doc(&stored.doc))
            .ok_or_else(|| TauriBoundaryError::Db(format!("receta no encontrada: {recipe_id}")))
    }

    /// Guarda una receta escrita a mano; con `recipe_id`, corrige la que ya existe.
    /// Repasa una receta sin guardarla: texto ordenado, sugerencias y avisos.
    pub fn review_recipe(
        &self,
        fields: &WrittenRecipe,
    ) -> Result<RecipeReview, TauriBoundaryError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        Ok(review_recipe(fields, &guard.catalog_index))
    }

    /// Convierte en receta los campos corregidos de un borrador, sin guardarla. Conserva del borrador su
    /// identidad, su tipo de plato y, si los pasos no cambian, sus tiempos.
    pub fn rebuild_draft(
        &self,
        fields: &WrittenRecipe,
        draft: &RecipeDocV1,
    ) -> Result<RecipeDocV1, TauriBoundaryError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        build_written_recipe(fields, Some(draft), &guard.catalog_index)
            .map_err(|e| TauriBoundaryError::Capture(e.to_string()))
    }

    pub fn save_written_recipe(
        &self,
        fields: &WrittenRecipe,
        recipe_id: Option<&str>,
    ) -> Result<RecipeCardDto, TauriBoundaryError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let CoreInner {
            ref mut db,
            ref catalog_index,
            ref embedder,
            ref cover_images,
            ref linked_browsers,
            ..
        } = *guard;
        let previous = match recipe_id {
            Some(id) => Some(
                db.get_recipe(id)
                    .map_err(|e| TauriBoundaryError::Db(e.to_string()))?
                    .ok_or_else(|| TauriBoundaryError::Db(format!("receta no encontrada: {id}")))?,
            ),
            None => None,
        };
        let doc = build_written_recipe(fields, previous.as_ref().map(|p| &p.doc), catalog_index)
            .map_err(|e| TauriBoundaryError::Capture(e.to_string()))?;
        let mut input = prepare_save_input(
            catalog_index,
            doc,
            SourceType::Manual,
            ExtractionEngine::RustHeuristic,
        )?;
        let is_update = previous.is_some();
        if let Some(old) = previous {
            input.source_type = old.source_type;
            input.source_url = old.source_url;
            input.extraction_engine = old.extraction_engine;
            input.family_rating = old.family_rating;
            input.shared_by = old.shared_by;
            input.variant_of_recipe_id = old.variant_of_recipe_id;
        }
        let stored = if is_update {
            db.update_recipe(&input)
        } else {
            db.save_recipe(&input)
        }
        .map_err(db_failure)?;
        index_recipe_embedding(db, embedder, &stored)?;
        enqueue_sync_for_active_browsers(
            db,
            linked_browsers,
            &stored.doc.id,
            PendingSyncOp::Upsert,
            None,
        )?;
        card_with_spaces(db, stored, cover_images)
    }

    pub fn update_recipe(&self, doc: RecipeDocV1) -> Result<RecipeCardDto, TauriBoundaryError> {
        doc.validate()
            .map_err(|e| TauriBoundaryError::Domain(e.to_string()))?;

        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let CoreInner {
            ref mut db,
            ref catalog_index,
            ref embedder,
            ref cover_images,
            ref linked_browsers,
            ..
        } = *guard;
        let previous = db
            .get_recipe(&doc.id)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?
            .ok_or_else(|| TauriBoundaryError::Db(format!("receta no encontrada: {}", doc.id)))?;

        let mut input = prepare_save_input(
            catalog_index,
            doc,
            previous.source_type,
            previous.extraction_engine,
        )?;
        input.source_url = previous.source_url;
        input.family_rating = previous.family_rating;
        input.shared_by = previous.shared_by;
        input.variant_of_recipe_id = previous.variant_of_recipe_id;

        let stored = db.update_recipe(&input).map_err(db_failure)?;
        index_recipe_embedding(db, embedder, &stored)?;
        enqueue_sync_for_active_browsers(
            db,
            linked_browsers,
            &stored.doc.id,
            PendingSyncOp::Upsert,
            None,
        )?;
        card_with_spaces(db, stored, cover_images)
    }

    pub fn set_family_rating(
        &self,
        recipe_id: &str,
        rating: Option<u8>,
    ) -> Result<RecipeCardDto, TauriBoundaryError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let stored = guard
            .db
            .set_family_rating(recipe_id, rating)
            .map_err(|e| match e {
                DbError::InvalidRating(_) => TauriBoundaryError::Domain(e.to_string()),
                other => TauriBoundaryError::Db(other.to_string()),
            })?;
        card_with_spaces(&guard.db, stored, &guard.cover_images)
    }

    pub fn mark_cooked(&self, recipe_id: &str) -> Result<RecipeCardDto, TauriBoundaryError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let stored = guard
            .db
            .increment_times_cooked(recipe_id)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        card_with_spaces(&guard.db, stored, &guard.cover_images)
    }

    pub fn delete_recipe(&self, recipe_id: &str) -> Result<(), TauriBoundaryError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let CoreInner {
            ref mut db,
            ref mut cover_images,
            ref media_dir,
            ref linked_browsers,
            ..
        } = *guard;
        // Una receta propia que está en un buzón sigue en él, y en el móvil, como las de los demás.
        if db.detach_recipe_from_mine(recipe_id).map_err(db_failure)? {
            return enqueue_sync_for_active_browsers(
                db,
                linked_browsers,
                recipe_id,
                PendingSyncOp::Delete,
                None,
            );
        }
        let deleted = db.soft_delete_recipe(recipe_id, None).map_err(db_failure)?;
        if deleted {
            enqueue_sync_for_active_browsers(
                db,
                linked_browsers,
                recipe_id,
                PendingSyncOp::Delete,
                None,
            )?;
        }
        cover_images.remove(recipe_id);
        if let Some(path) = cover_path(media_dir.as_deref(), recipe_id) {
            let _ = fs::remove_file(path);
        }
        Ok(())
    }

    /// Interpreta HTML `schema.org/Recipe` devolviendo el borrador y su análisis nutricional sin persistir.
    pub fn parse_html(&self, raw_html: &str) -> Result<ParsedRecipeDraftDto, TauriBoundaryError> {
        let catalog_index = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| TauriBoundaryError::StatePoisoned)?;
            Arc::clone(&guard.catalog_index)
        };
        let doc = import_recipe_from_html(raw_html, &catalog_index)
            .map_err(|e| TauriBoundaryError::Capture(e.to_string()))?;
        let nutrition = compute_nutrition_dto(&doc, &catalog_index)?;
        Ok(ParsedRecipeDraftDto {
            doc,
            source_type: SourceType::Url,
            extraction_engine: ExtractionEngine::SchemaOrg,
            nutrition,
        })
    }

    pub fn import_from_html(&self, raw_html: &str) -> Result<RecipeCardDto, TauriBoundaryError> {
        let draft = self.parse_html(raw_html)?;
        self.save_recipe_with_engine(draft.doc, draft.source_type, draft.extraction_engine)
    }

    pub fn scale_recipe(
        &self,
        recipe: &RecipeDocV1,
        target_servings: u8,
    ) -> Result<ScaledRecipe, TauriBoundaryError> {
        recipe
            .scale(target_servings)
            .map_err(|e| TauriBoundaryError::Domain(e.to_string()))
    }

    pub fn analyze_nutrition(
        &self,
        recipe: &RecipeDocV1,
    ) -> Result<NutritionPerServingDto, TauriBoundaryError> {
        let catalog_index = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| TauriBoundaryError::StatePoisoned)?;
            Arc::clone(&guard.catalog_index)
        };
        compute_nutrition_dto(recipe, &catalog_index)
    }

    pub fn suggest_variants(
        &self,
        recipe: &RecipeDocV1,
        goal_str: &str,
    ) -> Result<Vec<VariantSuggestionDto>, TauriBoundaryError> {
        let goal = SubstitutionGoal::from_str(goal_str)
            .map_err(|e| TauriBoundaryError::Domain(e.to_string()))?;
        let guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let report = analyze_recipe_nutrition(recipe, &guard.catalog_index)
            .map_err(|e| TauriBoundaryError::Nutrition(e.to_string()))?;
        let suggestions = suggest_substitutions(
            recipe,
            &report,
            &guard.catalog_index,
            &guard.substitutions,
            Some(goal),
        );
        Ok(suggestions
            .into_iter()
            .map(|s| VariantSuggestionDto {
                rule_id: s.rule_id,
                goal: s.target_goal,
                ingredient_id: s.ingredient_id,
                ingredient_text: s.ingredient_display_text,
                matched_food_id: s.matched_food_id,
                replacement_food_id: s.replacement_food_id,
                replacement_name_es: s.replacement_name_es,
                suggested_grams: s.suggested_grams,
                replacement_text_es: s.replacement_text_es,
                technique_note_es: s.technique_note_es,
                attribution_note_es: s.fact_summary_es,
            })
            .collect())
    }

    pub fn save_variant_recipe(
        &self,
        base_recipe: RecipeDocV1,
        goal_str: &str,
        suggestions: &[VariantSuggestionDto],
    ) -> Result<RecipeCardDto, TauriBoundaryError> {
        let goal = SubstitutionGoal::from_str(goal_str)
            .map_err(|e| TauriBoundaryError::Domain(e.to_string()))?;
        let base_id = base_recipe.id.clone();
        let applied: Vec<AppliedSubstitution> = suggestions
            .iter()
            .map(|s| AppliedSubstitution {
                rule_id: s.rule_id.clone(),
                ingredient_id: (!s.ingredient_id.is_empty()).then(|| s.ingredient_id.clone()),
                ingredient_text: s.ingredient_text.clone(),
                matched_food_id: (!s.matched_food_id.is_empty()).then(|| s.matched_food_id.clone()),
                replacement_food_id: s.replacement_food_id.clone(),
                replacement_name_es: s.replacement_name_es.clone(),
                suggested_grams: s.suggested_grams,
                replacement_text_es: s.replacement_text_es.clone(),
            })
            .collect();

        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let CoreInner {
            ref mut db,
            ref catalog_index,
            ref embedder,
            ref cover_images,
            ref linked_browsers,
            ..
        } = *guard;
        let variant_doc = apply_substitutions(&base_recipe, goal, &applied, catalog_index)
            .map_err(|e| TauriBoundaryError::Nutrition(e.to_string()))?;
        let mut input = prepare_save_input(
            catalog_index,
            variant_doc,
            SourceType::Manual,
            ExtractionEngine::RustHeuristic,
        )?;
        input.variant_of_recipe_id = Some(base_id);
        let stored = db
            .save_recipe(&input)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        index_recipe_embedding(db, embedder, &stored)?;
        enqueue_sync_for_active_browsers(
            db,
            linked_browsers,
            &stored.doc.id,
            PendingSyncOp::Upsert,
            None,
        )?;
        card_with_spaces(db, stored, cover_images)
    }

    pub fn attach_photo_data_url(
        &self,
        recipe_id: &str,
        data_url: String,
    ) -> Result<RecipeCardDto, TauriBoundaryError> {
        if !is_photo_data_url(&data_url) {
            return Err(TauriBoundaryError::Capture(
                "la foto no es una imagen admitida o es demasiado grande".to_string(),
            ));
        }
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let found = guard
            .db
            .list_active_recipes()
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?
            .into_iter()
            .find(|r| r.doc.id == recipe_id)
            .ok_or_else(|| TauriBoundaryError::Db(format!("receta no encontrada: {recipe_id}")))?;
        guard
            .db
            .mark_space_recipe_changed(recipe_id)
            .map_err(db_failure)?;
        store_cover(guard.media_dir.as_deref(), recipe_id, &data_url);
        guard.cover_images.insert(recipe_id.to_string(), data_url);
        card_with_spaces(&guard.db, found, &guard.cover_images)
    }

    pub fn set_cooking_wake_lock(&self, enabled: bool) -> Result<bool, TauriBoundaryError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        guard.wake_lock_active = enabled;
        Ok(guard.wake_lock_active)
    }

    fn snapshot_curatable_recipes(&self) -> Result<Vec<CuratableRecipe>, TauriBoundaryError> {
        let (stored, cover_images, media_dir) = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| TauriBoundaryError::StatePoisoned)?;
            let stored = guard
                .db
                .list_active_recipes()
                .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
            (stored, guard.cover_images.clone(), guard.media_dir.clone())
        };
        Ok(build_curatable_recipes(
            stored,
            &cover_images,
            media_dir.as_deref(),
        ))
    }

    pub fn preview_book_studio(
        &self,
        spec: &BookSpecInputDto,
        chapters_override: Option<Vec<BookChapterDto>>,
    ) -> Result<BookPreviewDto, TauriBoundaryError> {
        self.preview_book_studio_with_assistant(spec, chapters_override, None)
    }

    pub fn preview_book_studio_with_assistant(
        &self,
        spec: &BookSpecInputDto,
        chapters_override: Option<Vec<BookChapterDto>>,
        assistant: Option<&dyn OnDeviceAssistant>,
    ) -> Result<BookPreviewDto, TauriBoundaryError> {
        let curatables = self.snapshot_curatable_recipes()?;
        let project = build_book_project_spec(spec, chapters_override);
        let bundle = compile_book_pdfs(&project, &curatables, assistant)
            .map_err(|e| TauriBoundaryError::BookEngine(e.to_string()))?;

        Ok(BookPreviewDto {
            title: spec.title.clone(),
            subtitle: spec.subtitle.clone(),
            dedication: spec.dedication.clone(),
            binding_type: spec.binding_type,
            trim_size: spec.trim_size,
            paper_ppi: spec.paper_ppi,
            template_style: spec.template_style,
            estimated_pages: bundle.interior_page_count,
            spine_width_mm: bundle.cover_dimensions.spine_width_mm,
            gutter_mm: bundle.interior_dimensions.gutter_mm,
            chapters: bundle
                .outline
                .chapters
                .into_iter()
                .map(|c| BookChapterDto {
                    title: c.title,
                    subtitle: c.subtitle,
                    recipe_ids: c.recipe_ids,
                })
                .collect(),
            audited_photos: bundle.dpi_report.audited_photos,
            minimum_observed_dpi: bundle.dpi_report.minimum_observed_dpi,
            all_photos_pass_dpi: bundle.dpi_report.all_pass_threshold,
            dpi_warnings: bundle
                .dpi_report
                .warnings
                .into_iter()
                .map(|w| DpiWarningDto {
                    recipe_id: w.recipe_id,
                    recipe_title: w.recipe_title,
                    effective_dpi: w.effective_dpi,
                    minimum_required_dpi: w.minimum_required_dpi,
                    message_es: w.message_es,
                })
                .collect(),
        })
    }

    pub fn compile_book_pdfs_cmd(
        &self,
        spec: &BookSpecInputDto,
        chapters_override: Option<Vec<BookChapterDto>>,
    ) -> Result<CompiledBookDownloadDto, TauriBoundaryError> {
        self.compile_book_pdfs_cmd_with_assistant(spec, chapters_override, None)
    }

    pub fn compile_book_pdfs_cmd_with_assistant(
        &self,
        spec: &BookSpecInputDto,
        chapters_override: Option<Vec<BookChapterDto>>,
        assistant: Option<&dyn OnDeviceAssistant>,
    ) -> Result<CompiledBookDownloadDto, TauriBoundaryError> {
        let curatables = self.snapshot_curatable_recipes()?;
        let project = build_book_project_spec(spec, chapters_override);
        let bundle = compile_book_pdfs(&project, &curatables, assistant)
            .map_err(|e| TauriBoundaryError::BookEngine(e.to_string()))?;

        Ok(CompiledBookDownloadDto {
            interior_pdf_b64: BASE64_STD.encode(&bundle.interior_pdf),
            cover_pdf_b64: BASE64_STD.encode(&bundle.cover_pdf),
            interior_page_count: bundle.interior_page_count,
            spine_width_mm: bundle.cover_dimensions.spine_width_mm,
            spread_width_mm: bundle.cover_dimensions.spread_width_mm,
            spread_height_mm: bundle.cover_dimensions.spread_height_mm,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn quote_print_order(
        &self,
        page_count: u32,
        binding_type: BindingType,
        trim_size: TrimSize,
        paper_ppi: u16,
        copies: u16,
        country_code: Option<&str>,
        postal_code: Option<&str>,
    ) -> Result<PrintQuoteDto, TauriBoundaryError> {
        let pages = u16::try_from(page_count).map_err(|_| {
            TauriBoundaryError::BookEngine(format!(
                "page_count fuera del rango admitido (16..=800): {page_count}"
            ))
        })?;
        if !(16..=800).contains(&pages) {
            return Err(TauriBoundaryError::BookEngine(format!(
                "page_count debe estar entre 16 y 800 páginas (recibido: {pages})"
            )));
        }
        if !(100..=1_200).contains(&paper_ppi) {
            return Err(TauriBoundaryError::BookEngine(format!(
                "paper_ppi fuera de rango (100..=1200): {paper_ppi}"
            )));
        }

        let clean_country = country_code
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(str::to_ascii_uppercase);
        let clean_postal = postal_code
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_string);
        let has_delivery_address = clean_country.is_some() && clean_postal.is_some();

        let trim_label = trim_size.label().to_string();
        let req = PrintQuoteRequest {
            page_count: pages,
            trim_size: trim_label.clone(),
            binding_type: binding_type.as_str().to_string(),
            paper_ppi,
            copies,
            country_code: clean_country.unwrap_or_else(|| "XX".to_string()),
            postal_code: clean_postal.unwrap_or_default(),
        };
        let provider = LocalEstimatorPrintProvider;
        let q = provider
            .quote(&req)
            .map_err(|e| TauriBoundaryError::BookEngine(e.to_string()))?;

        let (shipping_cents, total_cents, shipping_note) = if has_delivery_address {
            (u64::from(q.shipping_cents), u64::from(q.total_cents), None)
        } else {
            (
                0,
                u64::from(q.printing_cents),
                Some("Sin dirección de entrega: presupuesto solo de impresión".to_string()),
            )
        };

        Ok(PrintQuoteDto {
            quote_id: q.quote_id,
            currency: q.currency,
            printing_cents: u64::from(q.printing_cents),
            shipping_cents,
            total_cents,
            estimated_delivery_days: q.estimated_delivery_days,
            trim_size: trim_label,
            paper_ppi,
            shipping_included: has_delivery_address,
            shipping_note,
        })
    }

    pub fn get_backup_status(&self) -> Result<BackupStatusDto, TauriBoundaryError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let count = guard
            .db
            .list_active_recipes()
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?
            .len();
        Ok(BackupStatusDto {
            runtime_label: "Tauri v2 · SQLite Local Nativo".to_string(),
            local_ai_status: NO_MODEL_AI_STATUS.to_string(),
            biometric_available: false,
            wake_lock_active: guard.wake_lock_active,
            last_backup_iso: guard.last_backup_iso.clone(),
            active_recipes_count: count,
            mailbox_invite_url: guard.last_mailbox_invite.clone(),
        })
    }

    pub fn export_encrypted_backup(
        &self,
        passphrase: Option<String>,
        utc_offset_minutes: i32,
    ) -> Result<ExportedBackupDto, TauriBoundaryError> {
        let protection = match passphrase.filter(|p| !p.trim().is_empty()) {
            Some(pw) => BackupProtection::EncryptedPassphrase {
                passphrase: zeroize::Zeroizing::new(pw),
                params: Argon2BackupParams::default(),
            },
            None => BackupProtection::PlainTarZst,
        };
        let extension = match protection {
            BackupProtection::EncryptedPassphrase { .. } => "tar.zst.enc",
            BackupProtection::PlainTarZst => "tar.zst",
        };

        // La copia intermedia de la base va sin cifrar: se escribe en un directorio privado junto a la
        // base de datos, no en el temporal del sistema, y se borra al salir de esta función.
        let (temp_snap, media_dir) = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| TauriBoundaryError::StatePoisoned)?;
            let temp_snap = ScratchFile::for_database(&guard.db, "export_db")
                .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
            let escaped_path = temp_snap.path().to_string_lossy().replace('\'', "''");
            guard
                .db
                .connection()
                .execute_batch(&format!("VACUUM INTO '{escaped_path}';"))
                .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
            (temp_snap, guard.media_dir.clone())
        };

        let snap_db = Database::open_readonly(temp_snap.path())
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        let (raw_bytes, manifest) =
            create_snapshot_bytes_in(&snap_db, media_dir.as_deref(), &protection, temp_snap.dir())
                .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
        drop(snap_db);
        drop(temp_snap);
        let bytes_b64 = BASE64_STD.encode(&raw_bytes);

        let backup_iso = format_unix_to_iso8601_utc(manifest.created_at_unix);
        // El nombre lleva la fecha para que la persona reconozca después cuál es cada copia.
        let day = local_day(manifest.created_at_unix, utc_offset_minutes);
        let filename = format!("copia-completa-cocinametu-{day}.{extension}");
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        guard
            .db
            .set_app_setting(APP_SETTING_LAST_BACKUP_ISO, &backup_iso)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        guard.last_backup_iso = Some(backup_iso);
        Ok(ExportedBackupDto {
            filename,
            bytes_b64,
            unique_blobs: manifest.unique_media_blobs,
        })
    }

    /// Restaura de forma atómica una copia de seguridad `.tar.zst` (plana o cifrada con `Argon2id`).
    ///
    /// Descifra y verifica la integridad del paquete en un directorio temporal ANTES de cerrar o
    /// modificar la base de datos activa. Si la contraseña o la integridad fallan, no cambia nada.
    pub fn restore_backup(
        &self,
        backup_bytes: &[u8],
        passphrase: &str,
    ) -> Result<BackupStatusDto, TauriBoundaryError> {
        let (db_path, media_dir) = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| TauriBoundaryError::StatePoisoned)?;
            (guard.db_path.clone(), guard.media_dir.clone())
        };

        let staging_parent = db_path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_else(std::env::temp_dir);
        let stage_root = staging_parent.join(format!(".cocinametu_restore_{}", new_uuid_v7()));
        fs::create_dir_all(&stage_root)
            .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
        let _stage_guard = TempDirGuard(stage_root.clone());

        let staged_db = stage_root.join("recetario.sqlite");
        let staged_media = stage_root.join("media");
        let pass_opt = (!passphrase.trim().is_empty()).then_some(passphrase);

        // Fase 1: descifrar, descomprimir y verificar hashes/SQLite fuera de la base activa.
        restore_snapshot_bytes_atomic(backup_bytes, &staged_db, &staged_media, pass_opt)
            .map_err(map_backup_error)?;

        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;

        if let Some(target_db_path) = db_path {
            let backup_dir = stage_root.join("prev");
            fs::create_dir_all(&backup_dir)
                .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
            let prev_db = backup_dir.join("recetario.sqlite");
            let prev_media = backup_dir.join("media");

            // Cerrar la conexión SQLite activa antes de reemplazar el archivo en disco.
            let placeholder =
                Database::open_in_memory().map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
            let old_db = std::mem::replace(&mut guard.db, placeholder);
            drop(old_db);

            if target_db_path.is_file() {
                copy_sqlite_and_sidecars(&target_db_path, &prev_db)
                    .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
            }

            let swap_res: Result<Database, TauriBoundaryError> = (|| {
                remove_sqlite_sidecars(&target_db_path);
                fs::rename(&staged_db, &target_db_path)
                    .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;

                if let Some(ref target_media) = media_dir {
                    if target_media.exists() {
                        fs::rename(target_media, &prev_media)
                            .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
                    }
                    fs::rename(&staged_media, target_media)
                        .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
                }

                Database::open(&target_db_path).map_err(|e| TauriBoundaryError::Db(e.to_string()))
            })();

            match swap_res {
                Ok(reopened) => {
                    guard.db = reopened;
                }
                Err(err) => {
                    // Revertir al estado previo si falló el reemplazo o la reapertura.
                    if let Some(ref target_media) = media_dir {
                        if prev_media.exists() {
                            if target_media.exists() {
                                let _ = fs::remove_dir_all(target_media);
                            }
                            let _ = fs::rename(&prev_media, target_media);
                        }
                    }
                    remove_sqlite_sidecars(&target_db_path);
                    if prev_db.exists() {
                        let _ = fs::rename(&prev_db, &target_db_path);
                        for suffix in ["-wal", "-shm", "-journal"] {
                            let src = sidecar_path(&prev_db, suffix);
                            if src.exists() {
                                let _ = fs::rename(src, sidecar_path(&target_db_path, suffix));
                            }
                        }
                        if let Ok(restored_old) = Database::open(&target_db_path) {
                            guard.db = restored_old;
                        }
                    }
                    return Err(err);
                }
            }
        } else {
            let live_media = stage_root.join("in_mem_media");
            restore_snapshot_bytes_into_database(
                backup_bytes,
                &mut guard.db,
                &live_media,
                pass_opt,
            )
            .map_err(map_backup_error)?;
        }

        // Reindexar vectores semánticos para todas las recetas restauradas.
        let active = guard
            .db
            .list_active_recipes()
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        let CoreInner {
            ref mut db,
            ref embedder,
            ref mut cover_images,
            ref media_dir,
            ref mut last_backup_iso,
            ref mut pending_imports,
            ref mut sync_offers,
            ref mut linked_browsers,
            ref mut mailboxes,
            ref mut last_mailbox_invite,
            ref mut pending_mailbox_pickups,
            wake_lock_active,
            ..
        } = *guard;

        for stored in &active {
            index_recipe_embedding(db, embedder, stored)?;
        }
        *cover_images = load_covers(
            media_dir.as_deref(),
            active.iter().map(|stored| stored.doc.id.as_str()),
        );
        *last_backup_iso = db
            .get_app_setting(APP_SETTING_LAST_BACKUP_ISO)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        *linked_browsers = linked_browsers_from_db(db)?;
        let (restored_mailboxes, restored_invite) = mailboxes_from_db(db)?;
        *mailboxes = restored_mailboxes;
        *last_mailbox_invite = restored_invite;
        pending_imports.clear();
        sync_offers.clear();
        pending_mailbox_pickups.clear();

        Ok(BackupStatusDto {
            runtime_label: "Tauri v2 · SQLite Local Nativo".to_string(),
            local_ai_status: NO_MODEL_AI_STATUS.to_string(),
            biometric_available: false,
            wake_lock_active,
            last_backup_iso: last_backup_iso.clone(),
            active_recipes_count: active.len(),
            mailbox_invite_url: last_mailbox_invite.clone(),
        })
    }

    pub fn create_collaborative_mailbox(&self, box_id: &str) -> Result<String, TauriBoundaryError> {
        let clean_box = box_id.trim();
        let box_key = clean_box.to_ascii_lowercase();
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        if let Some(existing) = guard.mailboxes.get(&box_key) {
            return Ok(existing.invite_url.clone());
        }
        let kp = MailboxKeypair::generate()
            .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
        let owner_token_b64 = generate_owner_token_b64()?;
        let invite = kp.build_invite_link(&guard.relay_base_url, clean_box);
        let rec = CollaborativeMailboxRecord {
            box_id: clean_box.to_string(),
            relay_base_url: guard.relay_base_url.clone(),
            keypair: kp,
            owner_token_b64,
            invite_url: invite.clone(),
            created_at: current_unix_seconds(),
        };
        let row = collaborative_mailbox_row_from_record(&rec);
        guard
            .db
            .upsert_collaborative_mailbox(&row)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        guard.mailboxes.insert(box_key, rec);
        guard.last_mailbox_invite = Some(invite.clone());
        Ok(invite)
    }

    pub fn submit_to_collaborative_mailbox(
        &self,
        invite_url: &str,
        recipe: &RecipeDocV1,
    ) -> Result<(String, usize), TauriBoundaryError> {
        let (before_hash, frag_hash) = invite_url.split_once('#').ok_or_else(|| {
            TauriBoundaryError::CryptoOrBackup(
                "el enlace de buzón debe incluir #blake3_256(pubkey)".to_string(),
            )
        })?;
        let box_id = before_hash
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                TauriBoundaryError::CryptoOrBackup("box_id inválido en enlace".to_string())
            })?;

        let guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let rec = guard
            .mailboxes
            .get(&box_id.to_ascii_lowercase())
            .ok_or_else(|| {
                TauriBoundaryError::CryptoOrBackup(format!("buzón local no registrado: {box_id}"))
            })?;
        let recipe_bytes = serde_json::to_vec(recipe)
            .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
        let envelope = verify_and_seal_for_mailbox(
            rec.keypair.public_key_bytes(),
            frag_hash,
            box_id,
            &recipe_bytes,
        )
        .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
        Ok((box_id.to_string(), envelope.len()))
    }

    /// `qr_uri` es la URI del QR o la referencia que devuelve [`Self::resolve_typed_pairing_code`].
    fn pairing_target(&self, qr_uri: &str) -> Result<PairingTarget, TauriBoundaryError> {
        let resolved = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?
            .resolved_typed_code
            .clone();
        if let Some(resolved) = resolved.filter(|resolved| resolved.reference == qr_uri) {
            return Ok(PairingTarget::TypedCode(resolved));
        }
        // Una referencia ya gastada o sustituida por otro código.
        if typed_code::is_reference(qr_uri) {
            return Err(pairing_not_confirmed(qr_uri));
        }
        parse_qr_pairing_uri(qr_uri)
            .map(PairingTarget::Qr)
            .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))
    }

    /// Pide al móvil la cara, la huella o el código antes de vincular el navegador de `qr_uri`.
    /// `confirm` es `confirm_biometric` del plugin; bloquea hasta que la persona responde.
    pub fn confirm_web_pairing_with_device(
        &self,
        qr_uri: &str,
        confirm: impl FnOnce(&BiometricPromptRequest) -> Result<(), MobileSecurityError>,
    ) -> Result<(), TauriBoundaryError> {
        self.forget_web_pairing_confirmation()?;
        self.pairing_target(qr_uri)?;
        // El candado del estado no se retiene mientras la persona responde.
        confirm(&BiometricPromptRequest::new(
            "Conectar un ordenador",
            "Vas a conectar un ordenador. Podrá ver y cambiar tus recetas.",
        ))
        .map_err(|_| {
            sharing::sharing_error(
                "pairing_not_confirmed",
                "No se ha conectado el ordenador porque no te hemos reconocido. Tu móvil necesita tener huella, cara o código.",
            )
        })?;
        self.inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?
            .confirmed_pairing = Some(qr_uri.to_string());
        Ok(())
    }

    /// Prepara el aviso de pantalla del ordenador, donde no hay biometría. Devuelve el ticket que
    /// hay que entregar a [`Self::confirm_web_pairing_on_screen`] cuando la persona pulse «Sí».
    pub fn request_web_pairing_screen_confirmation(
        &self,
        qr_uri: &str,
    ) -> Result<String, TauriBoundaryError> {
        self.pairing_target(qr_uri)?;
        let ticket = new_uuid_v7();
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        guard.confirmed_pairing = None;
        guard.pending_screen_pairing = Some((ticket.clone(), qr_uri.to_string()));
        Ok(ticket)
    }

    /// Anota el «Sí» del aviso de pantalla. El ticket sirve una vez y solo para su código QR.
    pub fn confirm_web_pairing_on_screen(
        &self,
        qr_uri: &str,
        ticket: &str,
    ) -> Result<(), TauriBoundaryError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        guard.confirmed_pairing = None;
        match guard.pending_screen_pairing.take() {
            Some((expected, uri)) if expected == ticket && uri == qr_uri => {
                guard.confirmed_pairing = Some(uri);
                Ok(())
            }
            _ => Err(pairing_not_confirmed(qr_uri)),
        }
    }

    fn forget_web_pairing_confirmation(&self) -> Result<(), TauriBoundaryError> {
        self.inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?
            .confirmed_pairing = None;
        Ok(())
    }

    /// Orden de vinculación del móvil: primero la confirmación del sistema y después el relay.
    pub async fn pair_web_qr_with_device_confirmation<F>(
        &self,
        relay_base_url: &str,
        qr_uri: &str,
        device_label: &str,
        confirm: F,
    ) -> Result<LinkedBrowserDto, TauriBoundaryError>
    where
        F: FnOnce(&BiometricPromptRequest) -> Result<(), MobileSecurityError> + Send + 'static,
    {
        // También si la persona no confirma: el código escrito no se queda guardado.
        let _spend = SpendPairingConfirmation(self);
        let core = self.clone();
        let uri = qr_uri.to_string();
        tauri::async_runtime::spawn_blocking(move || {
            core.confirm_web_pairing_with_device(&uri, confirm)
        })
        .await
        .map_err(|_| TauriBoundaryError::StatePoisoned)??;
        self.pair_web_qr_via_relay(relay_base_url, qr_uri, device_label)
            .await
    }

    /// Construye la aprobación criptográfica móvil para "Vincular Web (`cocinametu.es`)":
    /// 1. Exige la confirmación dada para este mismo `qr_uri`, y la gasta.
    /// 2. Verifica en tiempo constante `BLAKE3(pk_web) == h` (protección anti-MITM).
    /// 3. Encapsula `K_sync` (256 bits) con `X-Wing`, firma con `Ed25519 + ML-DSA-65` y cifra el snapshot inicial con `XChaCha20-Poly1305`.
    ///
    /// Añade el navegador a la lista en memoria sin esperar al servidor. El emparejamiento real
    /// ([`Self::pair_web_qr_via_relay`]) no la usa: añade el navegador cuando el servidor acepta.
    pub fn prepare_web_qr_approval(
        &self,
        qr_uri: &str,
        fetched_pk_web: &[u8],
        relay_base_url: &str,
        device_label: &str,
    ) -> Result<(String, ApproveQrSessionRequest, LinkedBrowserDto), TauriBoundaryError> {
        let parsed = parse_qr_pairing_uri(qr_uri)
            .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
        let PreparedWebApproval { req, record, .. } = self.build_web_approval(
            qr_uri,
            &parsed,
            fetched_pk_web,
            relay_base_url,
            device_label,
        )?;
        let dto = record.info.clone();
        self.inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?
            .linked_browsers
            .push(record);
        Ok((parsed.session_id, req, dto))
    }

    /// Primer paso del emparejamiento: construye la aprobación y el registro del navegador, sin
    /// añadirlo todavía a la lista.
    fn build_web_approval(
        &self,
        qr_uri: &str,
        parsed: &ParsedQrPairingUri,
        fetched_pk_web: &[u8],
        relay_base_url: &str,
        device_label: &str,
    ) -> Result<PreparedWebApproval, TauriBoundaryError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        if guard.confirmed_pairing.take().as_deref() != Some(qr_uri) {
            return Err(pairing_not_confirmed(qr_uri));
        }

        let channel_id = format!("ch-{}", new_uuid_v7());
        let label = if device_label.trim().is_empty() {
            "Navegador Web cocinametu.es"
        } else {
            device_label.trim()
        };

        let approval = approve_qr_session_from_mobile(
            parsed,
            fetched_pk_web,
            &guard.device_signing_kp,
            &channel_id,
            label,
        )
        .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;

        let stored_recipes = guard
            .db
            .list_active_recipes()
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        // Las recetas ajenas de los buzones no se envían: el ordenador las trataría como propias.
        let read_only = guard.db.read_only_recipe_ids().map_err(db_failure)?;
        let now = current_unix_seconds();
        let initial_delta = SyncDeltaPayloadV1 {
            sender: SyncSender::Mobile,
            sequence: 1,
            exported_at_unix: now,
            upserted_recipes: stored_recipes
                .into_iter()
                .filter(|r| !read_only.contains(&r.doc.id))
                .map(|r| SharedRecipeBundle {
                    recipe: r.doc,
                    cover_webp: None,
                })
                .collect(),
            deleted_recipe_ids: Vec::new(),
        };

        let encrypted_snapshot = seal_sync_delta(&channel_id, &approval.sync_key, &initial_delta)
            .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;

        let dto = LinkedBrowserDto {
            channel_id: channel_id.clone(),
            device_label: label.to_string(),
            relay_base_url: relay_base_url.trim_end_matches('/').to_string(),
            paired_at_unix: now,
            last_synced_seq: 1,
            revoked: false,
            revocation_pending: false,
        };

        let req = ApproveQrSessionRequest {
            channel_id,
            revoke_token_hash_b64: approval.revoke_token_hash_b64,
            sync_token_hash_b64: approval.sync_token_hash_b64,
            sealed_handshake_b64: encode_base64url(&approval.sealed_handshake),
            initial_sync_blob_b64: Some(encode_base64url(&encrypted_snapshot)),
        };

        let record = LinkedBrowserRecord {
            info: dto,
            sync_key: approval.sync_key,
            revoke_secret_b64: approval.revoke_secret_b64,
            last_pulled_seq: 0,
        };

        Ok(PreparedWebApproval {
            req,
            record,
            relay_approval_token_b64: approval.relay_approval_token_b64,
        })
    }

    /// Segundo paso del emparejamiento, cuando el servidor ha aceptado la aprobación: añade el
    /// navegador a la lista y lo guarda.
    fn confirm_linked_browser(
        &self,
        record: LinkedBrowserRecord,
    ) -> Result<(), TauriBoundaryError> {
        // No se usa `lock()`: si la app se ha cerrado con huella mientras respondía el servidor, hay
        // que guardar igualmente el secreto, porque sin él no se puede anular el canal ya creado.
        let mut guard = self
            .inner
            .data
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let row = linked_browser_row_from_record(&record);
        guard.linked_browsers.push(record);
        guard
            .db
            .upsert_linked_browser(&row)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))
    }

    /// Genera un nuevo delta diferencial cifrado con `K_sync` para un navegador vinculado activo,
    /// incluyendo únicamente las recetas modificadas/creadas y los borrados pendientes desde el
    /// último push.
    pub fn build_encrypted_delta_for_channel(
        &self,
        channel_id: &str,
    ) -> Result<Vec<u8>, TauriBoundaryError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let CoreInner {
            ref mut db,
            ref mut linked_browsers,
            ..
        } = *guard;

        let rec = linked_browsers
            .iter_mut()
            .find(|b| b.info.channel_id == channel_id && b.accepts_sync())
            .ok_or_else(|| {
                TauriBoundaryError::CryptoOrBackup(format!(
                    "canal no encontrado o revocado: {channel_id}"
                ))
            })?;

        let pending = db
            .list_pending_sync_outbox(channel_id)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        let mut upserted_recipes = Vec::new();
        let mut deleted_recipe_ids = Vec::new();
        let mut ack_items = Vec::with_capacity(pending.len());
        let read_only = db.read_only_recipe_ids().map_err(db_failure)?;
        for row in pending {
            ack_items.push((row.recipe_id.clone(), row.revision));
            match row.op {
                PendingSyncOp::Upsert if read_only.contains(&row.recipe_id) => {}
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

        rec.info.last_synced_seq = rec.info.last_synced_seq.saturating_add(1);
        let delta = SyncDeltaPayloadV1 {
            sender: SyncSender::Mobile,
            sequence: db
                .reserve_sync_send_counter(channel_id)
                .map_err(|e| TauriBoundaryError::Db(e.to_string()))?,
            exported_at_unix: current_unix_seconds(),
            upserted_recipes,
            deleted_recipe_ids,
        };

        let sealed = seal_sync_delta(channel_id, &rec.sync_key, &delta)
            .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
        db.update_linked_browser_synced_seq(channel_id, rec.info.last_synced_seq)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        db.ack_pending_sync_outbox(channel_id, &ack_items)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        Ok(sealed)
    }

    /// Lista los navegadores web vinculados desde este móvil.
    pub fn list_linked_browsers(&self) -> Result<Vec<LinkedBrowserDto>, TauriBoundaryError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        Ok(guard
            .linked_browsers
            .iter()
            .map(|b| b.info.clone())
            .collect())
    }

    /// Marca como revocado un navegador vinculado. Solo se llama cuando el servidor ya no tiene su
    /// canal o cuando su dirección no es un origen al que se pueda enviar el secreto.
    fn mark_linked_browser_revoked(
        &self,
        channel_id: &str,
    ) -> Result<LinkedBrowserDto, TauriBoundaryError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        guard
            .db
            .mark_linked_browser_revoked(channel_id)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        let rec = guard
            .linked_browsers
            .iter_mut()
            .find(|b| b.info.channel_id == channel_id)
            .ok_or_else(|| linked_browser_not_found(channel_id))?;
        rec.info.revoked = true;
        rec.info.revocation_pending = false;
        Ok(rec.info.clone())
    }

    /// Guarda que hay que anular el navegador, antes de pedírselo al servidor: si la app se cierra
    /// durante la petición, se reintenta al volver a abrirla. Devuelve el secreto de revocación.
    fn start_linked_browser_revocation(
        &self,
        channel_id: &str,
    ) -> Result<(zeroize::Zeroizing<String>, LinkedBrowserDto), TauriBoundaryError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        guard
            .db
            .mark_linked_browser_revocation_pending(channel_id)
            .map_err(|e| TauriBoundaryError::Db(e.to_string()))?;
        let rec = guard
            .linked_browsers
            .iter_mut()
            .find(|b| b.info.channel_id == channel_id)
            .ok_or_else(|| linked_browser_not_found(channel_id))?;
        if !rec.info.revoked {
            rec.info.revocation_pending = true;
        }
        Ok((rec.revoke_secret_b64.clone(), rec.info.clone()))
    }

    /// Vuelve a pedir al servidor las anulaciones pendientes. Las que fallen siguen pendientes.
    pub async fn retry_pending_revocations(&self) -> Result<(), TauriBoundaryError> {
        self.retry_pending_revocations_with_timeout(sharing::HTTP_TIMEOUT)
            .await
    }

    pub(crate) async fn retry_pending_revocations_with_timeout(
        &self,
        timeout: std::time::Duration,
    ) -> Result<(), TauriBoundaryError> {
        let pending: Vec<String> = self
            .list_linked_browsers()?
            .into_iter()
            .filter(|b| b.revocation_pending)
            .map(|b| b.channel_id)
            .collect();
        for channel_id in pending {
            // El error ya queda reflejado en el estado «pendiente de anular» del navegador.
            let _ = self.revoke_linked_browser(&channel_id, timeout).await;
        }
        Ok(())
    }

    /// Ejecuta el flujo completo HTTP contra el relay ciego (`GET /pubkey` -> verificación `BLAKE3` -> `POST /approve`).
    pub async fn pair_web_qr_via_relay(
        &self,
        relay_base_url: &str,
        qr_uri: &str,
        device_label: &str,
    ) -> Result<LinkedBrowserDto, TauriBoundaryError> {
        self.pair_web_qr_via_relay_with_timeout(
            relay_base_url,
            qr_uri,
            device_label,
            sharing::HTTP_TIMEOUT,
        )
        .await
    }

    /// Igual que [`Self::pair_web_qr_via_relay`], con el tiempo máximo de cada petición como parámetro.
    ///
    /// El relay tiene que ser un origen admitido (`https://`, o `http://` en esta misma máquina), las
    /// peticiones no siguen redirecciones y la clave pública de la sesión se lee con el tamaño exacto
    /// de una clave `X-Wing` como tope.
    pub async fn pair_web_qr_via_relay_with_timeout(
        &self,
        relay_base_url: &str,
        qr_uri: &str,
        device_label: &str,
        timeout: std::time::Duration,
    ) -> Result<LinkedBrowserDto, TauriBoundaryError> {
        // La confirmación no sobrevive a este intento, termine como termine.
        let _spend = SpendPairingConfirmation(self);
        let target = self.pairing_target(qr_uri)?;
        let base = relay_base_url.trim_end_matches('/');
        if !sharing::is_allowed_server_origin(base) {
            return Err(sharing::invalid_server_error());
        }
        if let PairingTarget::TypedCode(resolved) = &target {
            resolved.check_server(base)?;
        }
        // Sin confirmación para este código no se hace ninguna petición.
        if self
            .inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?
            .confirmed_pairing
            .as_deref()
            != Some(qr_uri)
        {
            return Err(pairing_not_confirmed(qr_uri));
        }
        // Ya que se va a hablar con el servidor, se reintentan las anulaciones pendientes.
        self.retry_pending_revocations_with_timeout(timeout).await?;
        let client = sharing::http_client_with_timeout(timeout)?;

        let fetched_pk = match &target {
            PairingTarget::Qr(parsed) => fetch_qr_public_key(&client, base, parsed).await?,
            // Se pidió al comprobar el código, y el secreto derivado depende de ella.
            PairingTarget::TypedCode(resolved) => resolved.public_key.clone(),
        };

        let PreparedWebApproval {
            req,
            mut record,
            relay_approval_token_b64,
        } = self.build_web_approval(qr_uri, target.pairing(), &fetched_pk, base, device_label)?;

        let app_resp = match &target {
            PairingTarget::Qr(parsed) => send_qr_approval(&client, base, parsed, &req).await?,
            PairingTarget::TypedCode(resolved) => {
                resolved
                    .send_approval(&client, relay_approval_token_b64, req)
                    .await?
            }
        };

        record.last_pulled_seq = app_resp
            .json::<ApproveQrSessionResponse>()
            .await
            .ok()
            .and_then(|resp| resp.initial_seq)
            .unwrap_or(0);

        let dto = record.info.clone();
        self.confirm_linked_browser(record)?;

        Ok(dto)
    }

    /// Pide al servidor que borre el canal (`DELETE /v1/sync/{channel_id}`) y solo entonces marca el
    /// navegador como revocado. Si no hay red o el servidor no lo confirma, devuelve un error y el
    /// navegador queda pendiente de anular.
    pub async fn revoke_linked_browser_via_relay(
        &self,
        channel_id: &str,
    ) -> Result<LinkedBrowserDto, TauriBoundaryError> {
        // Antes, las anulaciones que quedaron pendientes. La de este canal va aparte, para devolver
        // su resultado.
        let others: Vec<String> = self
            .list_linked_browsers()?
            .into_iter()
            .filter(|b| b.revocation_pending && b.channel_id != channel_id)
            .map(|b| b.channel_id)
            .collect();
        let result = self
            .revoke_linked_browser(channel_id, sharing::HTTP_TIMEOUT)
            .await;
        for other in others {
            let _ = self
                .revoke_linked_browser(&other, sharing::HTTP_TIMEOUT)
                .await;
        }
        result
    }

    async fn revoke_linked_browser(
        &self,
        channel_id: &str,
        timeout: std::time::Duration,
    ) -> Result<LinkedBrowserDto, TauriBoundaryError> {
        let (secret, dto) = self.start_linked_browser_revocation(channel_id)?;
        if dto.revoked {
            return Ok(dto);
        }
        // El secreto de revocación solo se envía a un origen admitido. Con cualquier otra dirección
        // no hay petición posible y el navegador se anula solo en este dispositivo.
        let base_url = dto.relay_base_url.trim_end_matches('/');
        if !sharing::is_allowed_server_origin(base_url) {
            return self.mark_linked_browser_revoked(channel_id);
        }

        let response = sharing::http_client_with_timeout(timeout)?
            .delete(format!("{base_url}/v1/sync/{channel_id}"))
            .header("x-revoke-secret", secret.as_str())
            .send()
            .await
            .map_err(|_| {
                sharing::sharing_error(
                    "revoke_unreachable",
                    "No se ha podido conectar con el servidor. El ordenador queda pendiente de anular y se volverá a intentar.",
                )
            })?;
        let status = response.status();
        // 404: el servidor no tiene el canal, así que no queda acceso que anular.
        if status.is_success() || status == reqwest::StatusCode::NOT_FOUND {
            self.mark_linked_browser_revoked(channel_id)
        } else {
            Err(sharing::sharing_error(
                "revoke_rejected",
                "El servidor no ha confirmado la anulación. El ordenador queda pendiente de anular y se volverá a intentar.",
            ))
        }
    }
}

fn linked_browser_not_found(channel_id: &str) -> TauriBoundaryError {
    TauriBoundaryError::CryptoOrBackup(format!("navegador vinculado no encontrado: {channel_id}"))
}

/// Antigüedad mínima de un archivo intermedio para borrarlo al abrir la app.
const STALE_SCRATCH_FILE_AGE_SECS: u64 = 3600;

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sidecar_path(base: &Path, suffix: &str) -> PathBuf {
    let mut os = std::ffi::OsString::from(base.as_os_str());
    os.push(suffix);
    PathBuf::from(os)
}

fn remove_sqlite_sidecars(db_path: &Path) {
    for suffix in ["-wal", "-shm", "-journal"] {
        let _ = fs::remove_file(sidecar_path(db_path, suffix));
    }
}

fn copy_sqlite_and_sidecars(src_db: &Path, dst_db: &Path) -> std::io::Result<()> {
    fs::copy(src_db, dst_db)?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let src = sidecar_path(src_db, suffix);
        if src.is_file() {
            fs::copy(src, sidecar_path(dst_db, suffix))?;
        }
    }
    Ok(())
}

/// Contrato de motor OCR local (nativo VisionKit/ML Kit en móvil o simulado en escritorio/tests).
pub trait LocalOcrEngine {
    fn recognize_image(
        &self,
        request: &OcrImageRequest,
    ) -> Result<OcrRecognitionResponse, LocalOcrError>;
}

impl<R: tauri::Runtime> LocalOcrEngine for LocalOcr<R> {
    fn recognize_image(
        &self,
        request: &OcrImageRequest,
    ) -> Result<OcrRecognitionResponse, LocalOcrError> {
        self.recognize(request)
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl LocalOcrEngine for DesktopOcrEngine {
    fn recognize_image(
        &self,
        request: &OcrImageRequest,
    ) -> Result<OcrRecognitionResponse, LocalOcrError> {
        self.recognize(request)
    }
}

/// Reconoce el texto de una foto mediante un motor [`LocalOcrEngine`], devolviendo un error
/// específico cuando el OCR nativo de imagen no está disponible en escritorio.
pub fn recognize_photo_with_engine<E: LocalOcrEngine>(
    engine: &E,
    image_base64: String,
) -> Result<String, TauriBoundaryError> {
    let response = engine
        .recognize_image(&OcrImageRequest {
            image_base64: Some(image_base64),
            language_hints: vec!["es-ES".to_string(), "en-US".to_string()],
            ..OcrImageRequest::default()
        })
        .map_err(|err| match err {
            LocalOcrError::NativeImageOcrUnavailableOnDesktop => {
                TauriBoundaryError::NativeImageOcrUnavailableOnDesktop
            }
            other => {
                eprintln!("lectura de la foto: {other}");
                TauriBoundaryError::Sharing {
                    code: "photo_unreadable".to_string(),
                    message: "No se ha podido leer la foto. Prueba otra vez.".to_string(),
                }
            }
        })?;
    if response.reassembled_text.trim().is_empty() {
        return Err(TauriBoundaryError::Sharing {
            code: "photo_unreadable".to_string(),
            message: "No vemos letras en la foto. Prueba con más luz y más cerca.".to_string(),
        });
    }
    Ok(response.reassembled_text)
}

fn map_backup_error(err: BackupError) -> TauriBoundaryError {
    match err {
        BackupError::PassphraseRequired => TauriBoundaryError::BackupPassphraseRequired,
        BackupError::UnencryptedArchiveWithPassphrase => TauriBoundaryError::BackupNotEncrypted,
        BackupError::Crypto(CryptoError::AeadAuthenticationFailed) => {
            TauriBoundaryError::BackupWrongPassphrase
        }
        BackupError::InvalidArchive(detail) | BackupError::UnsafeArchivePath(detail) => {
            TauriBoundaryError::BackupCorrupted(detail)
        }
        BackupError::ManifestJson(e) => TauriBoundaryError::BackupCorrupted(e.to_string()),
        BackupError::HashMismatch { entry, .. } => {
            TauriBoundaryError::BackupCorrupted(format!("fallo de integridad en {entry}"))
        }
        BackupError::SnapshotTooLarge { .. } => {
            TauriBoundaryError::BackupCorrupted("la copia supera el límite permitido".to_string())
        }
        BackupError::Crypto(e) => TauriBoundaryError::BackupCorrupted(e.to_string()),
        BackupError::Db(e) => TauriBoundaryError::BackupCorrupted(e.to_string()),
        other => TauriBoundaryError::CryptoOrBackup(other.to_string()),
    }
}

/// Puente ligero para pasar `&dyn OnDeviceAssistant` a `LocalAiOrchestrator<A>`.
struct BorrowedOnDeviceAssistant<'a>(&'a dyn OnDeviceAssistant);

impl OnDeviceAssistant for BorrowedOnDeviceAssistant<'_> {
    fn capability(&self) -> LocalAiCapability {
        self.0.capability()
    }

    fn structure_ocr_recipe(&self, clean_ocr_text: &str) -> Result<RecipeDocV1, LocalAiError> {
        self.0.structure_ocr_recipe(clean_ocr_text)
    }

    fn polish_improvement_tips(
        &self,
        recipe: &RecipeDocV1,
        rule_hints: &[String],
    ) -> Result<Vec<String>, LocalAiError> {
        self.0.polish_improvement_tips(recipe, rule_hints)
    }

    fn organize_book_chapters(
        &self,
        compact_catalog: &str,
        user_theme: &str,
    ) -> Result<BookOutline, LocalAiError> {
        self.0.organize_book_chapters(compact_catalog, user_theme)
    }
}

/// Asistente nulo cuando no se inyecta asistente nativo (fuerza la vía determinista en `LocalAiOrchestrator`).
struct UnavailableOnDeviceAssistant;

impl OnDeviceAssistant for UnavailableOnDeviceAssistant {
    fn capability(&self) -> LocalAiCapability {
        LocalAiCapability::Unavailable("sin asistente local configurado".to_string())
    }

    fn structure_ocr_recipe(&self, _clean_ocr_text: &str) -> Result<RecipeDocV1, LocalAiError> {
        Err(LocalAiError::NotSupported)
    }

    fn polish_improvement_tips(
        &self,
        _recipe: &RecipeDocV1,
        _rule_hints: &[String],
    ) -> Result<Vec<String>, LocalAiError> {
        Err(LocalAiError::NotSupported)
    }

    fn organize_book_chapters(
        &self,
        _compact_catalog: &str,
        _user_theme: &str,
    ) -> Result<BookOutline, LocalAiError> {
        Err(LocalAiError::NotSupported)
    }
}

fn photo_asset_from_data_url(recipe_id: &str, data_url: &str) -> Option<BookPhotoAsset> {
    let (ext, b64_body) = [
        ("jpeg", "jpg"),
        ("jpg", "jpg"),
        ("png", "png"),
        ("webp", "webp"),
        ("gif", "gif"),
    ]
    .iter()
    .find_map(|(mime_sub, ext)| {
        let rest = data_url
            .strip_prefix("data:image/")?
            .strip_prefix(mime_sub)?;
        let body = rest.strip_prefix(";base64,")?;
        Some((*ext, body))
    })?;
    let bytes = BASE64_STD.decode(b64_body).ok()?;
    let (width_px, height_px) = inspect_image_dimensions(&bytes).unwrap_or((0, 0));
    Some(BookPhotoAsset {
        media_id: format!("cover-{recipe_id}"),
        recipe_id: recipe_id.to_string(),
        width_px,
        height_px,
        image_bytes: Some(bytes),
        format_ext: ext.to_string(),
    })
}

fn build_curatable_recipes(
    stored: Vec<StoredRecipe>,
    cover_images: &HashMap<String, String>,
    media_dir: Option<&Path>,
) -> Vec<CuratableRecipe> {
    stored
        .into_iter()
        .map(|s| {
            let data_url = cover_images.get(&s.doc.id).cloned().or_else(|| {
                cover_path(media_dir, &s.doc.id).and_then(|path| fs::read_to_string(path).ok())
            });
            let cover_photo = data_url
                .as_deref()
                .and_then(|url| photo_asset_from_data_url(&s.doc.id, url));
            CuratableRecipe {
                doc: s.doc,
                family_rating: s.family_rating,
                times_cooked: s.times_cooked,
                family_author: None,
                cover_photo,
            }
        })
        .collect()
}

fn build_book_project_spec(
    spec: &BookSpecInputDto,
    chapters_override: Option<Vec<BookChapterDto>>,
) -> BookProjectSpec {
    let custom_outline = chapters_override
        .filter(|c| !c.is_empty())
        .map(|chs| BookOutline {
            book_title_suggestion: Some(spec.title.clone()),
            chapters: chs
                .into_iter()
                .map(|c| BookChapterPlan {
                    title: c.title,
                    subtitle: c.subtitle,
                    recipe_ids: c.recipe_ids,
                })
                .collect(),
        });

    BookProjectSpec {
        title: spec.title.clone(),
        subtitle: if spec.subtitle.trim().is_empty() {
            None
        } else {
            Some(spec.subtitle.clone())
        },
        dedication: if spec.dedication.trim().is_empty() {
            None
        } else {
            Some(spec.dedication.clone())
        },
        trim_size: spec.trim_size,
        binding_type: spec.binding_type,
        paper_ppi: spec.paper_ppi,
        template_style: spec.template_style,
        custom_outline,
    }
}

/// Archivo donde se guarda la foto de una receta. `None` si no hay carpeta o el `id` no sirve de nombre.
pub(crate) fn cover_path(media_dir: Option<&Path>, recipe_id: &str) -> Option<PathBuf> {
    let safe = !recipe_id.is_empty()
        && recipe_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    media_dir
        .filter(|_| safe)
        .map(|dir| dir.join(format!("{recipe_id}.portada")))
}

/// La interfaz envía la foto ya reducida (lado mayor de 1600 px): 8 MiB sobran.
const MAX_PHOTO_DATA_URL_BYTES: usize = 8 * 1024 * 1024;

fn is_photo_data_url(data_url: &str) -> bool {
    let body = ["jpeg", "png", "webp"].iter().find_map(|kind| {
        data_url
            .strip_prefix("data:image/")?
            .strip_prefix(kind)?
            .strip_prefix(";base64,")
    });
    data_url.len() <= MAX_PHOTO_DATA_URL_BYTES
        && body.is_some_and(|body| {
            !body.is_empty()
                && body
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        })
}

/// Guarda la foto (data URL) en disco. Si falla, la foto sigue visible hasta cerrar la app.
pub(crate) fn store_cover(media_dir: Option<&Path>, recipe_id: &str, data_url: &str) {
    if let Some(path) = cover_path(media_dir, recipe_id) {
        if let Err(err) = fs::write(&path, data_url) {
            eprintln!("no se pudo guardar la foto en {}: {err}", path.display());
        }
    }
}

fn load_covers<'a>(
    media_dir: Option<&Path>,
    recipe_ids: impl Iterator<Item = &'a str>,
) -> HashMap<String, String> {
    recipe_ids
        .filter_map(|id| {
            let data_url = fs::read_to_string(cover_path(media_dir, id)?).ok()?;
            Some((id.to_string(), data_url))
        })
        .collect()
}

fn save_and_index_recipe(
    db: &mut Database,
    catalog_index: &FoodCatalogIndex,
    embedder: &DeterministicEmbedder,
    doc: RecipeDocV1,
    source_type: SourceType,
    extraction_engine: ExtractionEngine,
) -> Result<StoredRecipe, TauriBoundaryError> {
    let input = prepare_save_input(catalog_index, doc, source_type, extraction_engine)?;
    let stored = db.save_recipe(&input).map_err(db_failure)?;
    index_recipe_embedding(db, embedder, &stored)?;
    Ok(stored)
}

/// Calcula la nutrición y las etiquetas dietéticas de una receta y prepara su escritura en SQLite.
fn compute_nutrition_dto(
    recipe: &RecipeDocV1,
    catalog_index: &FoodCatalogIndex,
) -> Result<NutritionPerServingDto, TauriBoundaryError> {
    let report = analyze_recipe_nutrition(recipe, catalog_index)
        .map_err(|e| TauriBoundaryError::Nutrition(e.to_string()))?;
    let dietary_badges = report
        .dietary_flags
        .iter()
        .map(|f| match f.as_str() {
            "gluten_free" => "100 % Sin gluten".to_string(),
            "lactose_free" => "100 % Sin lactosa".to_string(),
            "egg_free" => "Sin huevo".to_string(),
            other => other.to_string(),
        })
        .collect();
    Ok(NutritionPerServingDto {
        kcal: report.per_serving.kcal,
        protein_g: report.per_serving.protein_g,
        carbs_g: report.per_serving.carbs_g,
        sugars_g: report.per_serving.sugars_g,
        fat_g: report.per_serving.fat_g,
        saturated_fat_g: report.per_serving.saturated_fat_g,
        fiber_g: report.per_serving.fiber_g,
        sodium_mg: report.per_serving.sodium_mg,
        protein_ring_fraction: report.protein_ring_fraction,
        carbs_ring_fraction: report.carbs_ring_fraction,
        fat_ring_fraction: report.fat_ring_fraction,
        protein_ring_ref_g: report.protein_ring_ref_g,
        carbs_ring_ref_g: report.carbs_ring_ref_g,
        fat_ring_ref_g: report.fat_ring_ref_g,
        allergens: report.allergens,
        dietary_badges,
        confidence_coverage: report.confidence_coverage,
    })
}

pub(crate) fn prepare_save_input(
    catalog_index: &FoodCatalogIndex,
    doc: RecipeDocV1,
    source_type: SourceType,
    extraction_engine: ExtractionEngine,
) -> Result<SaveRecipeInput, TauriBoundaryError> {
    let report = analyze_recipe_nutrition(&doc, catalog_index)
        .map_err(|e| TauriBoundaryError::Nutrition(e.to_string()))?;
    let nutrition_json = serde_json::to_string(&report.per_serving)
        .map_err(|e| TauriBoundaryError::Nutrition(e.to_string()))?;

    let mut input = SaveRecipeInput::from_doc(doc);
    input.source_type = source_type;
    input.extraction_engine = extraction_engine;
    input.dietary_flags = report.dietary_flags;
    input.nutrition_per_serving_json = Some(nutrition_json);
    Ok(input)
}

/// Calcula y guarda el vector de búsqueda semántica de una receta ya almacenada.
pub(crate) fn index_recipe_embedding(
    db: &mut Database,
    embedder: &DeterministicEmbedder,
    stored: &StoredRecipe,
) -> Result<(), TauriBoundaryError> {
    let passage = format_recipe_for_embedding(&stored.doc);
    let vec256 = embedder
        .embed_passage(&passage)
        .map_err(|e| TauriBoundaryError::Capture(e.to_string()))?;
    db.upsert_recipe_embedding(&stored.doc.id, &vec256)
        .map_err(|e| TauriBoundaryError::Db(e.to_string()))
}

pub(crate) fn map_stored_to_card(
    stored: StoredRecipe,
    cover_images: &HashMap<String, String>,
) -> RecipeCardDto {
    let cover_data_url = cover_images.get(&stored.doc.id).cloned();
    RecipeCardDto {
        doc: stored.doc,
        slug: stored.slug,
        total_minutes: stored.total_minutes,
        dietary_flags: stored.dietary_flags,
        times_cooked: stored.times_cooked,
        family_rating: stored.family_rating,
        cover_data_url,
        shared_by: stored.shared_by,
        variant_of_recipe_id: stored.variant_of_recipe_id,
        spaces: Vec::new(),
        read_only: false,
    }
}

fn starter_family_recipes() -> Vec<RecipeDocV1> {
    vec![
        RecipeDocV1 {
            schema_version: 1,
            id: new_uuid_v7(),
            title: "Lentejas Estofadas de la Abuela con Verduras".to_string(),
            author_note: Some(
                "Añadir el pimentón dulce fuera del fuego para que jamás amargue y terminar con unas gotas de vinagre."
                    .to_string(),
            ),
            servings_base: 4,
            prep_minutes: 15,
            cook_minutes: 40,
            difficulty: Difficulty::Easy,
            category: DishCategory::Soup,
            flavors: FlavorProfile {
                sweet: 1,
                salty: 3,
                sour: 1,
                bitter: 0,
                umami: 4,
                spicy: 0,
            },
            ingredients: vec![
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "320 g de lentejas".to_string(),
                    canonical_food_id: Some("lentejas".to_string()),
                    quantity_value: Some(320.0),
                    quantity_unit: Some("g".to_string()),
                    normalized_grams: Some(320.0),
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                },
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "2 zanahorias".to_string(),
                    canonical_food_id: Some("zanahoria".to_string()),
                    quantity_value: Some(2.0),
                    quantity_unit: Some("unidad".to_string()),
                    normalized_grams: Some(160.0),
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                },
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "2 cucharadas de aceite de oliva virgen extra".to_string(),
                    canonical_food_id: Some("aceite_oliva_virgen_extra".to_string()),
                    quantity_value: Some(2.0),
                    quantity_unit: Some("cucharada".to_string()),
                    normalized_grams: Some(27.3),
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                },
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "1 cucharadita de pimentón dulce".to_string(),
                    canonical_food_id: Some("pimenton_dulce".to_string()),
                    quantity_value: Some(1.0),
                    quantity_unit: Some("cucharadita".to_string()),
                    normalized_grams: Some(3.0),
                    scaling_mode: ScalingMode::SublinearSpice,
                    optional: false,
                },
            ],
            steps: vec![
                StepItem {
                    step_number: 1,
                    instruction: "Picar las zanahorias en rodajas finas y rehogar en la cazuela con el aceite de oliva."
                        .to_string(),
                    timer_seconds: Some(300),
                    temperature_celsius: None,
                },
                StepItem {
                    step_number: 2,
                    instruction: "Retirar del fuego, incorporar el pimentón dulce, cubrir con agua fría y las lentejas y cocer suavemente 40 minutos."
                        .to_string(),
                    timer_seconds: Some(2400),
                    temperature_celsius: None,
                },
            ],
        },
        RecipeDocV1 {
            schema_version: 1,
            id: new_uuid_v7(),
            title: "Tortilla de Patatas Jugosa en 18 Minutos".to_string(),
            author_note: Some(
                "Dejar que la patata caliente repose 5 minutos dentro del huevo batido antes de cuajar."
                    .to_string(),
            ),
            servings_base: 4,
            prep_minutes: 8,
            cook_minutes: 10,
            difficulty: Difficulty::Easy,
            category: DishCategory::Main,
            flavors: FlavorProfile {
                sweet: 1,
                salty: 3,
                sour: 0,
                bitter: 0,
                umami: 3,
                spicy: 0,
            },
            ingredients: vec![
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "600 g de patatas".to_string(),
                    canonical_food_id: Some("patata".to_string()),
                    quantity_value: Some(600.0),
                    quantity_unit: Some("g".to_string()),
                    normalized_grams: Some(600.0),
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                },
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "5 huevos M".to_string(),
                    canonical_food_id: Some("huevo".to_string()),
                    quantity_value: Some(5.0),
                    quantity_unit: Some("unidad".to_string()),
                    normalized_grams: Some(275.0),
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                },
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "200 ml de aceite de oliva virgen extra para freír".to_string(),
                    canonical_food_id: Some("aceite_oliva_virgen_extra".to_string()),
                    quantity_value: Some(200.0),
                    quantity_unit: Some("ml".to_string()),
                    normalized_grams: Some(182.0),
                    scaling_mode: ScalingMode::FixedFrying,
                    optional: false,
                },
            ],
            steps: vec![
                StepItem {
                    step_number: 1,
                    instruction: "Confitar la patata cortada fina en el aceite caliente durante 8 minutos."
                        .to_string(),
                    timer_seconds: Some(480),
                    temperature_celsius: Some(150),
                },
                StepItem {
                    step_number: 2,
                    instruction: "Escurrir, mezclar con los huevos batidos y cuajar 2 minutos por cada lado a fuego medio."
                        .to_string(),
                    timer_seconds: Some(120),
                    temperature_celsius: None,
                },
            ],
        },
        RecipeDocV1 {
            schema_version: 1,
            id: new_uuid_v7(),
            title: "Tarta de Santiago Casera Sin Harina".to_string(),
            author_note: Some(
                "Rallar limón ecológico al momento para perfumar la almendra sin esencia artificial."
                    .to_string(),
            ),
            servings_base: 8,
            prep_minutes: 10,
            cook_minutes: 30,
            difficulty: Difficulty::Easy,
            category: DishCategory::Dessert,
            flavors: FlavorProfile {
                sweet: 4,
                salty: 0,
                sour: 1,
                bitter: 0,
                umami: 0,
                spicy: 0,
            },
            ingredients: vec![
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "250 g de almendra molida".to_string(),
                    canonical_food_id: Some("almendra".to_string()),
                    quantity_value: Some(250.0),
                    quantity_unit: Some("g".to_string()),
                    normalized_grams: Some(250.0),
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                },
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "200 g de azúcar".to_string(),
                    canonical_food_id: Some("azucar_blanco".to_string()),
                    quantity_value: Some(200.0),
                    quantity_unit: Some("g".to_string()),
                    normalized_grams: Some(200.0),
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                },
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "4 huevos".to_string(),
                    canonical_food_id: Some("huevo".to_string()),
                    quantity_value: Some(4.0),
                    quantity_unit: Some("unidad".to_string()),
                    normalized_grams: Some(220.0),
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                },
            ],
            steps: vec![
                StepItem {
                    step_number: 1,
                    instruction: "Mezclar el azúcar con los huevos sin espumar en exceso e integrar la almendra molida."
                        .to_string(),
                    timer_seconds: Some(180),
                    temperature_celsius: None,
                },
                StepItem {
                    step_number: 2,
                    instruction: "Hornear durante 30 minutos a 180 ºC hasta que la superficie quede dorada."
                        .to_string(),
                    timer_seconds: Some(1800),
                    temperature_celsius: Some(180),
                },
            ],
        },
    ]
}

// ============================================================================
// COMANDOS IPC TAURI V2 (#[tauri::command] EN SUBMÓDULO PARA EVITAR COLISIÓN EN RAÍZ)
// ============================================================================

#[cfg(feature = "desktop-wry")]
pub mod app;
#[cfg(feature = "desktop-wry")]
pub mod setup;

pub mod commands {
    use base64::Engine as _;
    use tauri::{Manager, Runtime, State};
    use tauri_plugin_local_ai::LocalAiExt;

    use super::{
        apply_suggestions, BackupStatusDto, BindingType, BookChapterDto, BookPreviewDto,
        BookSpecInputDto, CocinaFileExportDto, CollaborativeMailboxDto, CompiledBookDownloadDto,
        ExportedBackupDto, ExtractionEngine, HybridSearchResponseDto, ImportDecisionDto,
        ImportPreviewDto, ImportPreviewOutcomeDto, ImportResultDto, ImportSourceDto,
        LinkedBrowserDto, MailboxPickupPreviewDto, NutritionPerServingDto, OfflineQrDto,
        ParsedRecipeDraftDto, PrintQuoteDto, RecipeCardDto, RecipeDocV1, RecipeReview,
        ScaledRecipe, ShareLinkDto, ShareRequestDto, SourceType, SpaceDto, SpaceInvitePreviewDto,
        SpaceNotice, SpaceSyncDto, Suggestion, SyncPullResultDto, TauriBoundaryError,
        TauriCoreState, TrimSize, VariantSuggestionDto, WrittenRecipe, BASE64_STD,
    };

    async fn run_blocking<F, T>(f: F) -> Result<T, TauriBoundaryError>
    where
        F: FnOnce() -> Result<T, TauriBoundaryError> + Send + 'static,
        T: Send + 'static,
    {
        tauri::async_runtime::spawn_blocking(f)
            .await
            .map_err(|_| TauriBoundaryError::StatePoisoned)?
    }

    /// Envía sin esperar las recetas de los buzones que acaban de cambiar. Lo que no se pueda enviar
    /// queda pendiente para la próxima sincronización.
    fn send_space_changes(state: &TauriCoreState) {
        if !state.has_unsent_space_changes() {
            return;
        }
        let core = state.clone();
        tauri::async_runtime::spawn(async move {
            if let Ok(spaces) = core.spaces() {
                let _ = spaces.push_all().await;
            }
        });
    }

    #[tauri::command]
    pub fn cmd_list_recipes(
        state: State<'_, TauriCoreState>,
    ) -> Result<Vec<RecipeCardDto>, TauriBoundaryError> {
        state.list_recipes()
    }

    #[tauri::command]
    pub async fn cmd_search_hybrid(
        state: State<'_, TauriCoreState>,
        query: String,
    ) -> Result<HybridSearchResponseDto, TauriBoundaryError> {
        let core = TauriCoreState::clone(&state);
        run_blocking(move || core.search_hybrid(&query)).await
    }

    #[tauri::command]
    pub async fn cmd_parse_capture<R: Runtime>(
        app: tauri::AppHandle<R>,
        state: State<'_, TauriCoreState>,
        raw_ocr_text: String,
    ) -> Result<ParsedRecipeDraftDto, TauriBoundaryError> {
        let core = TauriCoreState::clone(&state);
        run_blocking(move || {
            core.parse_capture_with_assistant(&raw_ocr_text, Some(app.local_ai().assistant()))
        })
        .await
    }

    #[tauri::command]
    pub async fn cmd_save_recipe(
        state: State<'_, TauriCoreState>,
        doc: RecipeDocV1,
        source_type: SourceType,
        extraction_engine: Option<ExtractionEngine>,
    ) -> Result<RecipeCardDto, TauriBoundaryError> {
        let card = match extraction_engine {
            Some(engine) => state.save_recipe_with_engine(doc, source_type, engine)?,
            None => state.save_recipe(doc, source_type)?,
        };
        let _ = state
            .push_pending_sync_deltas_with_timeout(std::time::Duration::from_secs(4))
            .await;
        Ok(card)
    }

    #[tauri::command]
    pub fn cmd_written_fields(
        state: State<'_, TauriCoreState>,
        recipe_id: String,
    ) -> Result<WrittenRecipe, TauriBoundaryError> {
        state.written_fields(&recipe_id)
    }

    #[tauri::command]
    pub fn cmd_review_recipe(
        state: State<'_, TauriCoreState>,
        fields: WrittenRecipe,
    ) -> Result<RecipeReview, TauriBoundaryError> {
        state.review_recipe(&fields)
    }

    #[tauri::command]
    pub fn cmd_apply_suggestions(
        fields: WrittenRecipe,
        accepted: Vec<Suggestion>,
    ) -> WrittenRecipe {
        apply_suggestions(&fields, &accepted)
    }

    #[tauri::command]
    pub fn cmd_draft_fields(doc: RecipeDocV1) -> WrittenRecipe {
        WrittenRecipe::from_doc(&doc)
    }

    #[tauri::command]
    pub fn cmd_rebuild_draft(
        state: State<'_, TauriCoreState>,
        fields: WrittenRecipe,
        doc: RecipeDocV1,
    ) -> Result<RecipeDocV1, TauriBoundaryError> {
        state.rebuild_draft(&fields, &doc)
    }

    #[tauri::command]
    pub async fn cmd_save_written_recipe(
        state: State<'_, TauriCoreState>,
        fields: WrittenRecipe,
        recipe_id: Option<String>,
    ) -> Result<RecipeCardDto, TauriBoundaryError> {
        let card = state.save_written_recipe(&fields, recipe_id.as_deref())?;
        send_space_changes(&state);
        let _ = state
            .push_pending_sync_deltas_with_timeout(std::time::Duration::from_secs(4))
            .await;
        Ok(card)
    }

    #[tauri::command]
    pub async fn cmd_update_recipe(
        state: State<'_, TauriCoreState>,
        doc: RecipeDocV1,
    ) -> Result<RecipeCardDto, TauriBoundaryError> {
        let card = state.update_recipe(doc)?;
        send_space_changes(&state);
        let _ = state
            .push_pending_sync_deltas_with_timeout(std::time::Duration::from_secs(4))
            .await;
        Ok(card)
    }

    #[tauri::command]
    pub fn cmd_set_family_rating(
        state: State<'_, TauriCoreState>,
        recipe_id: String,
        rating: Option<u8>,
    ) -> Result<RecipeCardDto, TauriBoundaryError> {
        state.set_family_rating(&recipe_id, rating)
    }

    #[tauri::command]
    pub fn cmd_mark_cooked(
        state: State<'_, TauriCoreState>,
        recipe_id: String,
    ) -> Result<RecipeCardDto, TauriBoundaryError> {
        state.mark_cooked(&recipe_id)
    }

    #[tauri::command]
    pub async fn cmd_delete_recipe(
        state: State<'_, TauriCoreState>,
        recipe_id: String,
    ) -> Result<(), TauriBoundaryError> {
        state.delete_recipe(&recipe_id)?;
        send_space_changes(&state);
        let _ = state
            .push_pending_sync_deltas_with_timeout(std::time::Duration::from_secs(4))
            .await;
        Ok(())
    }

    #[tauri::command]
    pub async fn cmd_parse_html(
        state: State<'_, TauriCoreState>,
        raw_html: String,
    ) -> Result<ParsedRecipeDraftDto, TauriBoundaryError> {
        let html = match super::sharing::web_page_url(&raw_html) {
            Some(url) => super::sharing::download_web_page(&url).await?,
            None => raw_html,
        };
        let core = TauriCoreState::clone(&state);
        run_blocking(move || core.parse_html(&html)).await
    }

    #[tauri::command]
    pub fn cmd_scale_recipe(
        state: State<'_, TauriCoreState>,
        recipe: RecipeDocV1,
        target_servings: u8,
    ) -> Result<ScaledRecipe, TauriBoundaryError> {
        state.scale_recipe(&recipe, target_servings)
    }

    #[tauri::command]
    pub fn cmd_analyze_nutrition(
        state: State<'_, TauriCoreState>,
        recipe: RecipeDocV1,
    ) -> Result<NutritionPerServingDto, TauriBoundaryError> {
        state.analyze_nutrition(&recipe)
    }

    #[tauri::command]
    pub fn cmd_suggest_variants(
        state: State<'_, TauriCoreState>,
        recipe: RecipeDocV1,
        goal: String,
    ) -> Result<Vec<VariantSuggestionDto>, TauriBoundaryError> {
        state.suggest_variants(&recipe, &goal)
    }

    #[tauri::command]
    pub async fn cmd_save_variant_recipe(
        state: State<'_, TauriCoreState>,
        base_recipe: RecipeDocV1,
        goal: String,
        suggestions: Vec<VariantSuggestionDto>,
    ) -> Result<RecipeCardDto, TauriBoundaryError> {
        let card = state.save_variant_recipe(base_recipe, &goal, &suggestions)?;
        let _ = state
            .push_pending_sync_deltas_with_timeout(std::time::Duration::from_secs(4))
            .await;
        Ok(card)
    }

    #[tauri::command]
    pub fn cmd_attach_photo(
        state: State<'_, TauriCoreState>,
        recipe_id: String,
        data_url: String,
    ) -> Result<RecipeCardDto, TauriBoundaryError> {
        let card = state.attach_photo_data_url(&recipe_id, data_url)?;
        send_space_changes(&state);
        Ok(card)
    }

    #[tauri::command]
    pub fn cmd_set_cooking_wake_lock(
        state: State<'_, TauriCoreState>,
        enabled: bool,
    ) -> Result<bool, TauriBoundaryError> {
        state.set_cooking_wake_lock(enabled)
    }

    #[tauri::command]
    pub async fn cmd_preview_book_studio<R: Runtime>(
        app: tauri::AppHandle<R>,
        state: State<'_, TauriCoreState>,
        spec: BookSpecInputDto,
        chapters_override: Option<Vec<BookChapterDto>>,
    ) -> Result<BookPreviewDto, TauriBoundaryError> {
        let core = TauriCoreState::clone(&state);
        run_blocking(move || {
            core.preview_book_studio_with_assistant(
                &spec,
                chapters_override,
                Some(app.local_ai().assistant()),
            )
        })
        .await
    }

    #[tauri::command]
    pub async fn cmd_compile_book_pdfs<R: Runtime>(
        app: tauri::AppHandle<R>,
        state: State<'_, TauriCoreState>,
        spec: BookSpecInputDto,
        chapters_override: Option<Vec<BookChapterDto>>,
    ) -> Result<CompiledBookDownloadDto, TauriBoundaryError> {
        let core = TauriCoreState::clone(&state);
        run_blocking(move || {
            core.compile_book_pdfs_cmd_with_assistant(
                &spec,
                chapters_override,
                Some(app.local_ai().assistant()),
            )
        })
        .await
    }

    #[tauri::command]
    #[allow(clippy::too_many_arguments)]
    pub fn cmd_quote_print_order(
        state: State<'_, TauriCoreState>,
        page_count: u32,
        binding_type: BindingType,
        copies: u16,
        trim_size: TrimSize,
        paper_ppi: u16,
        country_code: Option<String>,
        postal_code: Option<String>,
    ) -> Result<PrintQuoteDto, TauriBoundaryError> {
        state.quote_print_order(
            page_count,
            binding_type,
            trim_size,
            paper_ppi,
            copies,
            country_code.as_deref(),
            postal_code.as_deref(),
        )
    }

    #[tauri::command]
    pub fn cmd_get_backup_status(
        state: State<'_, TauriCoreState>,
    ) -> Result<BackupStatusDto, TauriBoundaryError> {
        state.get_backup_status()
    }

    #[tauri::command]
    pub async fn cmd_export_encrypted_backup(
        state: State<'_, TauriCoreState>,
        passphrase: Option<String>,
        utc_offset_minutes: i32,
    ) -> Result<ExportedBackupDto, TauriBoundaryError> {
        let core = TauriCoreState::clone(&state);
        run_blocking(move || core.export_encrypted_backup(passphrase, utc_offset_minutes)).await
    }

    #[tauri::command]
    pub async fn cmd_restore_backup(
        state: State<'_, TauriCoreState>,
        bytes_b64: String,
        passphrase: Option<String>,
    ) -> Result<BackupStatusDto, TauriBoundaryError> {
        let raw_bytes = BASE64_STD.decode(bytes_b64.trim()).map_err(|e| {
            TauriBoundaryError::BackupCorrupted(format!("archivo en base64 inválido: {e}"))
        })?;
        let core = TauriCoreState::clone(&state);
        run_blocking(move || core.restore_backup(&raw_bytes, passphrase.as_deref().unwrap_or("")))
            .await
    }

    #[tauri::command]
    pub async fn cmd_create_share_link(
        state: State<'_, TauriCoreState>,
        request: ShareRequestDto,
    ) -> Result<ShareLinkDto, TauriBoundaryError> {
        state.create_share_link(request).await
    }

    #[tauri::command]
    pub fn cmd_list_share_links(
        state: State<'_, TauriCoreState>,
        recipe_id: Option<String>,
    ) -> Result<Vec<ShareLinkDto>, TauriBoundaryError> {
        state.list_share_links(recipe_id.as_deref())
    }

    #[tauri::command]
    pub async fn cmd_revoke_share_link(
        state: State<'_, TauriCoreState>,
        share_id: String,
    ) -> Result<(), TauriBoundaryError> {
        state.revoke_share_link(&share_id).await
    }

    /// Guarda el archivo en la carpeta de descargas del sistema. Es `async` para que la derivación de
    /// la clave de la contraseña no bloquee la interfaz.
    #[tauri::command]
    pub async fn cmd_export_cocina_file<R: Runtime>(
        app: tauri::AppHandle<R>,
        state: State<'_, TauriCoreState>,
        request: ShareRequestDto,
        passphrase: Option<String>,
    ) -> Result<CocinaFileExportDto, TauriBoundaryError> {
        // En el móvil esa carpeta no la ve nadie: se devuelven los datos y se abre el menú de enviar.
        let download_dir = if cfg!(mobile) {
            None
        } else {
            app.path().download_dir().ok()
        };
        let core = TauriCoreState::clone(&state);
        run_blocking(move || {
            core.export_cocina_file(&request, passphrase.as_deref(), download_dir.as_deref())
        })
        .await
    }

    #[tauri::command]
    pub fn cmd_encode_offline_qr(
        state: State<'_, TauriCoreState>,
        recipe_id: String,
        shared_by: Option<String>,
    ) -> Result<OfflineQrDto, TauriBoundaryError> {
        state.encode_offline_qr(&recipe_id, shared_by.as_deref())
    }

    #[tauri::command]
    pub async fn cmd_preview_import(
        state: State<'_, TauriCoreState>,
        source: ImportSourceDto,
    ) -> Result<ImportPreviewOutcomeDto, TauriBoundaryError> {
        state.preview_import(source).await
    }

    #[tauri::command]
    pub async fn cmd_apply_import(
        state: State<'_, TauriCoreState>,
        import_token: String,
        decisions: Vec<ImportDecisionDto>,
    ) -> Result<ImportResultDto, TauriBoundaryError> {
        let result = state.apply_import(&import_token, &decisions)?;
        send_space_changes(&state);
        let _ = state
            .push_pending_sync_deltas_with_timeout(std::time::Duration::from_secs(4))
            .await;
        let _ = state
            .confirm_pending_mailbox_pickup_items(&import_token)
            .await;
        Ok(result)
    }

    #[tauri::command]
    pub async fn cmd_create_mailbox(
        state: State<'_, TauriCoreState>,
        box_id: String,
    ) -> Result<String, TauriBoundaryError> {
        state.create_collaborative_mailbox_via_relay(&box_id).await
    }

    #[tauri::command]
    pub async fn cmd_list_mailboxes(
        state: State<'_, TauriCoreState>,
        check_pending: bool,
    ) -> Result<Vec<CollaborativeMailboxDto>, TauriBoundaryError> {
        state.list_collaborative_mailboxes(check_pending).await
    }

    #[tauri::command]
    pub async fn cmd_pickup_mailbox(
        state: State<'_, TauriCoreState>,
        box_id: String,
    ) -> Result<MailboxPickupPreviewDto, TauriBoundaryError> {
        state.pickup_collaborative_mailbox(&box_id).await
    }

    #[tauri::command]
    pub async fn cmd_discard_mailbox_items(
        state: State<'_, TauriCoreState>,
        box_id: String,
        item_ids: Vec<String>,
    ) -> Result<usize, TauriBoundaryError> {
        state.delete_mailbox_items(&box_id, &item_ids).await
    }

    #[tauri::command]
    pub async fn cmd_submit_to_mailbox(
        state: State<'_, TauriCoreState>,
        invite_url: String,
        recipe: RecipeDocV1,
    ) -> Result<(String, usize), TauriBoundaryError> {
        state
            .submit_to_mailbox_via_relay(&invite_url, &recipe)
            .await
    }

    #[tauri::command]
    pub fn cmd_list_spaces(
        state: State<'_, TauriCoreState>,
    ) -> Result<Vec<SpaceDto>, TauriBoundaryError> {
        state.list_spaces()
    }

    #[tauri::command]
    pub async fn cmd_sync_spaces(
        state: State<'_, TauriCoreState>,
    ) -> Result<SpaceSyncDto, TauriBoundaryError> {
        state.spaces()?.sync().await
    }

    #[tauri::command]
    pub async fn cmd_create_space(
        state: State<'_, TauriCoreState>,
        name: String,
        my_name: String,
    ) -> Result<SpaceDto, TauriBoundaryError> {
        state.spaces()?.create(&name, &my_name).await
    }

    #[tauri::command]
    pub async fn cmd_rename_space(
        state: State<'_, TauriCoreState>,
        space_id: String,
        name: String,
    ) -> Result<(), TauriBoundaryError> {
        state.spaces()?.rename(&space_id, &name).await
    }

    #[tauri::command]
    pub async fn cmd_close_space(
        state: State<'_, TauriCoreState>,
        space_id: String,
    ) -> Result<(), TauriBoundaryError> {
        state.spaces()?.close(&space_id).await
    }

    #[tauri::command]
    pub async fn cmd_leave_space(
        state: State<'_, TauriCoreState>,
        space_id: String,
    ) -> Result<(), TauriBoundaryError> {
        state.spaces()?.leave(&space_id).await
    }

    #[tauri::command]
    pub fn cmd_forget_space(
        state: State<'_, TauriCoreState>,
        space_id: String,
    ) -> Result<(), TauriBoundaryError> {
        state.forget_space(&space_id)
    }

    #[tauri::command]
    pub fn cmd_mute_space(
        state: State<'_, TauriCoreState>,
        space_id: String,
        muted: bool,
    ) -> Result<(), TauriBoundaryError> {
        state.mute_space(&space_id, muted)
    }

    #[tauri::command]
    pub async fn cmd_preview_space_invite(
        state: State<'_, TauriCoreState>,
        text: String,
    ) -> Result<SpaceInvitePreviewDto, TauriBoundaryError> {
        state.spaces()?.preview_invite(&text).await
    }

    #[tauri::command]
    pub async fn cmd_request_join_space(
        state: State<'_, TauriCoreState>,
        text: String,
        my_name: String,
    ) -> Result<SpaceDto, TauriBoundaryError> {
        state.spaces()?.request_join(&text, &my_name).await
    }

    #[tauri::command]
    pub async fn cmd_cancel_join_space(
        state: State<'_, TauriCoreState>,
        space_id: String,
    ) -> Result<(), TauriBoundaryError> {
        state.spaces()?.cancel_join(&space_id).await
    }

    #[tauri::command]
    pub async fn cmd_space_invite_link(
        state: State<'_, TauriCoreState>,
        space_id: String,
    ) -> Result<String, TauriBoundaryError> {
        state.spaces()?.invite_link(&space_id).await
    }

    #[tauri::command]
    pub async fn cmd_renew_space_invite(
        state: State<'_, TauriCoreState>,
        space_id: String,
    ) -> Result<String, TauriBoundaryError> {
        state.spaces()?.renew_invite(&space_id).await
    }

    #[tauri::command]
    pub async fn cmd_admit_to_space(
        state: State<'_, TauriCoreState>,
        space_id: String,
        member_id: String,
    ) -> Result<(), TauriBoundaryError> {
        state.spaces()?.admit(&space_id, &member_id).await
    }

    #[tauri::command]
    pub async fn cmd_reject_from_space(
        state: State<'_, TauriCoreState>,
        space_id: String,
        member_id: String,
    ) -> Result<(), TauriBoundaryError> {
        state.spaces()?.reject(&space_id, &member_id).await
    }

    #[tauri::command]
    pub async fn cmd_set_space_admin(
        state: State<'_, TauriCoreState>,
        space_id: String,
        member_id: String,
        admin: bool,
    ) -> Result<(), TauriBoundaryError> {
        state
            .spaces()?
            .set_admin(&space_id, &member_id, admin)
            .await
    }

    #[tauri::command]
    pub async fn cmd_remove_from_space(
        state: State<'_, TauriCoreState>,
        space_id: String,
        member_id: String,
    ) -> Result<(), TauriBoundaryError> {
        state.spaces()?.remove(&space_id, &member_id).await
    }

    #[tauri::command]
    pub async fn cmd_put_recipe_in_space(
        state: State<'_, TauriCoreState>,
        recipe_id: String,
        space_id: String,
    ) -> Result<(), TauriBoundaryError> {
        state.spaces()?.put_recipe(&recipe_id, &space_id).await
    }

    #[tauri::command]
    pub async fn cmd_retire_recipe_from_space(
        state: State<'_, TauriCoreState>,
        recipe_id: String,
        space_id: String,
    ) -> Result<(), TauriBoundaryError> {
        state.spaces()?.retire_recipe(&recipe_id, &space_id).await
    }

    #[tauri::command]
    pub async fn cmd_save_space_recipe_copy(
        state: State<'_, TauriCoreState>,
        recipe_id: String,
    ) -> Result<String, TauriBoundaryError> {
        let copy_id = state.save_space_recipe_copy(&recipe_id)?;
        let _ = state
            .push_pending_sync_deltas_with_timeout(std::time::Duration::from_secs(4))
            .await;
        Ok(copy_id)
    }

    #[tauri::command]
    pub fn cmd_list_notices(
        state: State<'_, TauriCoreState>,
    ) -> Result<Vec<SpaceNotice>, TauriBoundaryError> {
        state.list_space_notices()
    }

    #[tauri::command]
    pub fn cmd_mark_notices_seen(
        state: State<'_, TauriCoreState>,
    ) -> Result<(), TauriBoundaryError> {
        state.mark_space_notices_seen()
    }

    #[tauri::command]
    pub fn cmd_list_linked_browsers(
        state: State<'_, TauriCoreState>,
    ) -> Result<Vec<LinkedBrowserDto>, TauriBoundaryError> {
        state.list_linked_browsers()
    }

    #[tauri::command]
    pub async fn cmd_revoke_linked_browser(
        state: State<'_, TauriCoreState>,
        channel_id: String,
    ) -> Result<LinkedBrowserDto, TauriBoundaryError> {
        state.revoke_linked_browser_via_relay(&channel_id).await
    }

    #[tauri::command]
    pub async fn cmd_pull_linked_browsers_sync(
        state: State<'_, TauriCoreState>,
    ) -> Result<SyncPullResultDto, TauriBoundaryError> {
        state.pull_linked_browsers_sync().await
    }

    #[tauri::command]
    pub fn cmd_pending_sync_conflicts(
        state: State<'_, TauriCoreState>,
    ) -> Result<Vec<ImportPreviewDto>, TauriBoundaryError> {
        state.pending_sync_conflicts()
    }
}

#[cfg(test)]
mod device_status_tests {
    use super::*;
    use tauri_plugin_mobile_security::DesktopSecurityEngine;

    #[test]
    fn backup_status_reports_real_biometric_capability() {
        let state = TauriCoreState::new_in_memory_seeded().expect("estado");
        let core = state.get_backup_status().expect("status");
        assert!(!core.biometric_available);
        assert_eq!(core.local_ai_status, NO_MODEL_AI_STATUS);

        let no_model = LocalAiCapability::Unavailable("sin NPU".to_string());
        let desktop = DesktopSecurityEngine::new().status().expect("simulador");
        let on_desktop = core.clone().with_device(Some(&desktop), &no_model);
        assert!(!on_desktop.biometric_available);

        let phone = SecurityStatus {
            biometric_kind: BiometricKind::FaceId,
            ..desktop
        };
        let on_phone = core.with_device(Some(&phone), &LocalAiCapability::AppleFoundationModels);
        assert!(on_phone.biometric_available);
        assert_eq!(
            on_phone.local_ai_status,
            "Modelo de Apple en el dispositivo"
        );
    }
}

#[cfg(test)]
mod photo_tests {
    use super::*;

    #[test]
    fn only_reasonable_images_are_accepted_as_recipe_photo() {
        assert!(is_photo_data_url("data:image/jpeg;base64,/9j/4AAQ=="));
        assert!(!is_photo_data_url("javascript:alert(1)"));
        assert!(!is_photo_data_url("data:text/html;base64,PGI+"));
        assert!(!is_photo_data_url("data:image/svg+xml;base64,PHN2Zz4="));
        assert!(!is_photo_data_url("data:image/jpeg;base64,\"><script>"));
        assert!(!is_photo_data_url("data:image/jpeg;base64,"));
        let huge = format!(
            "data:image/jpeg;base64,{}",
            "A".repeat(MAX_PHOTO_DATA_URL_BYTES)
        );
        assert!(!is_photo_data_url(&huge));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_app_gives_no_recipes_until_it_is_opened() {
        let state = TauriCoreState::new_in_memory_seeded().expect("state");
        state.set_locked(true);
        assert!(state.list_recipes().is_err());
        state.set_locked(false);
        assert_eq!(state.list_recipes().expect("list").len(), 3);
    }

    #[test]
    fn untouched_examples_are_removed_and_corrected_ones_stay() {
        let state = TauriCoreState::new_in_memory_seeded().expect("state");
        let first = state.list_recipes().expect("list").remove(0);
        let mut fields = state.written_fields(&first.doc.id).expect("fields");
        fields.title = "Las lentejas de casa".to_string();
        state
            .save_written_recipe(&fields, Some(&first.doc.id))
            .expect("save");
        state.remove_untouched_examples().expect("remove");
        let left = state.list_recipes().expect("list");
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].doc.title, "Las lentejas de casa");
    }

    #[test]
    fn full_tauri_core_commands_pipeline_runs_end_to_end_offline() {
        let state = TauriCoreState::new_in_memory_seeded().expect("seeded tauri core");
        let initial = state.list_recipes().expect("list");
        assert_eq!(initial.len(), 3);

        // 1. Búsqueda híbrida RRF (< 20 min)
        let search = state
            .search_hybrid("plato rapido en menos de 20 minutos")
            .expect("hybrid search");
        assert_eq!(search.detected_filters.max_minutes, Some(20));
        assert!(!search.items.is_empty());

        // 2. Captura OCR local + escalado no lineal + nutrición + variante no destructiva
        let captured = state
            .capture_from_ocr_text(
                "Natillas caseras (4 personas)\nIngredientes:\n- 500 ml de leche entera\n- 3 huevos\n- 80 g de azúcar\nPreparación:\n1. Calentar y remover 12 minutos a fuego suave.",
            )
            .expect("ocr capture");
        let scaled = state.scale_recipe(&captured.doc, 8).expect("scale");
        assert_eq!(scaled.target_servings, 8);

        let nutri = state.analyze_nutrition(&captured.doc).expect("nutrition");
        assert!(nutri.kcal > 80.0);

        let suggestions = state
            .suggest_variants(&captured.doc, "reduce_sugar")
            .expect("variants");
        let variant = state
            .save_variant_recipe(captured.doc.clone(), "reduce_sugar", &suggestions)
            .expect("save variant");
        assert_ne!(variant.doc.id, captured.doc.id);
        assert_eq!(
            variant.variant_of_recipe_id.as_deref(),
            Some(captured.doc.id.as_str())
        );
        let sugar_ing = variant
            .doc
            .ingredients
            .iter()
            .find(|i| i.canonical_food_id.as_deref() == Some("azucar"))
            .expect("sugar ingredient");
        assert_eq!(sugar_ing.normalized_grams, Some(52.0));
        assert_eq!(state.list_recipes().expect("list after").len(), 5);

        // Variante sin gluten: sustituye el ingrediente y elimina el alérgeno gluten
        let pasta = state
            .capture_from_ocr_text(
                "Macarrones con tomate (4 personas)\nIngredientes:\n- 300 g de macarrones\n- 400 g de tomate triturado\nPreparación:\n1. Cocer la pasta 10 minutos.",
            )
            .expect("pasta capture");
        let gf_suggestions = state
            .suggest_variants(&pasta.doc, "gluten_free")
            .expect("gf suggestions");
        let gf_variant = state
            .save_variant_recipe(pasta.doc.clone(), "gluten_free", &gf_suggestions)
            .expect("gf variant");
        assert_eq!(
            gf_variant.variant_of_recipe_id.as_deref(),
            Some(pasta.doc.id.as_str())
        );
        let gf_nutri = state.analyze_nutrition(&gf_variant.doc).expect("gf nutri");
        assert!(!gf_nutri.allergens.iter().any(|a| a == "gluten"));

        // Variante vegana incompatible sin sustitución (salmón) debe fallar sin guardar nada
        let count_before_fail = state.list_recipes().expect("count before fail").len();
        let salmon = state
            .capture_from_ocr_text(
                "Salmón al horno (2 personas)\nIngredientes:\n- 300 g de salmón\nPreparación:\n1. Hornear 15 minutos a 180 °C.",
            )
            .expect("salmon capture");
        let count_with_salmon = state.list_recipes().expect("count with salmon").len();
        assert_eq!(count_with_salmon, count_before_fail + 1);
        let vegan_err = state.save_variant_recipe(salmon.doc.clone(), "vegan", &[]);
        assert!(vegan_err.is_err(), "vegan salmon must fail");
        assert_eq!(
            state.list_recipes().expect("count after fail").len(),
            count_with_salmon
        );

        // 3. WakeLock Modo Cocina + Estudio del Libro Typst + Backup .tar.zst.enc + E2EE #key y Buzón X-Wing
        assert!(state.set_cooking_wake_lock(true).expect("wl on"));
        let book_spec = BookSpecInputDto {
            title: "Libro Familiar Tauri".to_string(),
            subtitle: "Edición de prueba".to_string(),
            dedication: "Con cariño".to_string(),
            binding_type: BindingType::Hardcover,
            trim_size: TrimSize::Editorial170x240,
            paper_ppi: 400,
            template_style: BookTemplateStyle::ClassicFamily,
        };
        let preview = state
            .preview_book_studio(&book_spec, None)
            .expect("preview");
        assert!(!preview.chapters.is_empty());

        let pdfs = state.compile_book_pdfs_cmd(&book_spec, None).expect("pdfs");
        assert!(pdfs.interior_page_count >= 4);

        let quote = state
            .quote_print_order(
                pdfs.interior_page_count.max(16),
                book_spec.binding_type,
                book_spec.trim_size,
                book_spec.paper_ppi,
                1,
                Some("ES"),
                Some("46001"),
            )
            .expect("quote");
        assert!(quote.total_cents > 0);

        let snap = state
            .export_encrypted_backup(Some("clave-tauri-familiar".to_string()), 0)
            .expect("backup");
        assert!(snap.filename.starts_with("copia-completa-cocinametu-20"));
        assert!(snap.filename.ends_with(".tar.zst.enc"));

        let invite = state
            .create_collaborative_mailbox("libro-tauri")
            .expect("mailbox");
        let (box_id, env_len) = state
            .submit_to_collaborative_mailbox(&invite, &captured.doc)
            .expect("submit xwing");
        assert_eq!(box_id, "libro-tauri");
        assert!(env_len > 1100);
    }

    struct MockLocalAssistant {
        capability: LocalAiCapability,
        ocr_result: Result<RecipeDocV1, LocalAiError>,
        outline_result: Result<BookOutline, LocalAiError>,
    }

    impl OnDeviceAssistant for MockLocalAssistant {
        fn capability(&self) -> LocalAiCapability {
            self.capability.clone()
        }

        fn structure_ocr_recipe(&self, _clean_ocr_text: &str) -> Result<RecipeDocV1, LocalAiError> {
            self.ocr_result.clone()
        }

        fn polish_improvement_tips(
            &self,
            _recipe: &RecipeDocV1,
            _rule_hints: &[String],
        ) -> Result<Vec<String>, LocalAiError> {
            Err(LocalAiError::NotSupported)
        }

        fn organize_book_chapters(
            &self,
            _compact_catalog: &str,
            _user_theme: &str,
        ) -> Result<BookOutline, LocalAiError> {
            self.outline_result.clone()
        }
    }

    fn sample_ai_structured_recipe(title: &str) -> RecipeDocV1 {
        RecipeDocV1 {
            schema_version: 1,
            id: new_uuid_v7(),
            title: title.to_string(),
            author_note: Some("Receta estructurada por NPU local".to_string()),
            servings_base: 4,
            prep_minutes: 10,
            cook_minutes: 20,
            difficulty: Difficulty::Easy,
            category: DishCategory::Main,
            flavors: FlavorProfile::default(),
            ingredients: vec![IngredientItem {
                id: new_uuid_v7(),
                display_text: "200 g de arroz".to_string(),
                canonical_food_id: Some("arroz".to_string()),
                quantity_value: Some(200.0),
                quantity_unit: Some("g".to_string()),
                normalized_grams: None,
                scaling_mode: ScalingMode::Linear,
                optional: false,
            }],
            steps: vec![StepItem {
                step_number: 1,
                instruction: "Cocer el arroz 18 minutos.".to_string(),
                timer_seconds: Some(1080),
                temperature_celsius: None,
            }],
        }
    }

    #[test]
    fn ocr_capture_and_book_curation_wire_local_ai_orchestrator_with_fallback() {
        let state = TauriCoreState::new_in_memory_seeded().expect("state");
        let ocr_text = "Arroz blanco (4 personas)\nIngredientes:\n- 200 g de arroz\nPreparación:\n1. Cocer 18 minutos.";

        // 1a. Available con AppleFoundationModels -> guarda ExtractionEngine::AppleFm
        let apple_ai = MockLocalAssistant {
            capability: LocalAiCapability::AppleFoundationModels,
            ocr_result: Ok(sample_ai_structured_recipe("Arroz al estilo Apple FM")),
            outline_result: Err(LocalAiError::NotSupported),
        };
        let apple_card = state
            .capture_from_ocr_text_with_assistant(ocr_text, Some(&apple_ai))
            .expect("apple capture");
        assert_eq!(apple_card.doc.title, "Arroz al estilo Apple FM");
        {
            let guard = state.inner.lock().expect("lock");
            let stored = guard
                .db
                .get_recipe(&apple_card.doc.id)
                .expect("db")
                .expect("stored");
            assert_eq!(stored.extraction_engine, ExtractionEngine::AppleFm);
        }

        // 1b. Available con AndroidGeminiNano -> guarda ExtractionEngine::GeminiNano
        let gemini_ai = MockLocalAssistant {
            capability: LocalAiCapability::AndroidGeminiNano,
            ocr_result: Ok(sample_ai_structured_recipe("Arroz al estilo Gemini Nano")),
            outline_result: Err(LocalAiError::NotSupported),
        };
        let gemini_card = state
            .capture_from_ocr_text_with_assistant(ocr_text, Some(&gemini_ai))
            .expect("gemini capture");
        assert_eq!(gemini_card.doc.title, "Arroz al estilo Gemini Nano");
        {
            let guard = state.inner.lock().expect("lock");
            let stored = guard
                .db
                .get_recipe(&gemini_card.doc.id)
                .expect("db")
                .expect("stored");
            assert_eq!(stored.extraction_engine, ExtractionEngine::GeminiNano);
        }

        // 2. Unavailable -> cae a RustHeuristic sin perder datos
        let unavailable_ai = MockLocalAssistant {
            capability: LocalAiCapability::Unavailable("sin NPU".to_string()),
            ocr_result: Ok(sample_ai_structured_recipe("No debe usarse")),
            outline_result: Err(LocalAiError::NotSupported),
        };
        let unavail_card = state
            .capture_from_ocr_text_with_assistant(ocr_text, Some(&unavailable_ai))
            .expect("unavailable fallback");
        assert_ne!(unavail_card.doc.title, "No debe usarse");
        assert!(!unavail_card.doc.ingredients.is_empty());
        {
            let guard = state.inner.lock().expect("lock");
            let stored = guard
                .db
                .get_recipe(&unavail_card.doc.id)
                .expect("db")
                .expect("stored");
            assert_eq!(stored.extraction_engine, ExtractionEngine::RustHeuristic);
        }

        // 3. BatteryQuotaExceeded -> cae a RustHeuristic sin perder datos
        let battery_ai = MockLocalAssistant {
            capability: LocalAiCapability::AndroidGeminiNano,
            ocr_result: Err(LocalAiError::BatteryQuotaExceeded),
            outline_result: Err(LocalAiError::BatteryQuotaExceeded),
        };
        let battery_card = state
            .capture_from_ocr_text_with_assistant(ocr_text, Some(&battery_ai))
            .expect("battery fallback");
        assert!(!battery_card.doc.ingredients.is_empty());
        assert!(!battery_card.doc.steps.is_empty());
        {
            let guard = state.inner.lock().expect("lock");
            let stored = guard
                .db
                .get_recipe(&battery_card.doc.id)
                .expect("db")
                .expect("stored");
            assert_eq!(stored.extraction_engine, ExtractionEngine::RustHeuristic);
        }

        // 4. SchemaValidationFailed -> cae a RustHeuristic sin perder datos
        let bad_schema_ai = MockLocalAssistant {
            capability: LocalAiCapability::AppleFoundationModels,
            ocr_result: Err(LocalAiError::SchemaValidationFailed(
                "campo faltante".to_string(),
            )),
            outline_result: Err(LocalAiError::SchemaValidationFailed(
                "capítulo vacío".to_string(),
            )),
        };
        let schema_card = state
            .capture_from_ocr_text_with_assistant(ocr_text, Some(&bad_schema_ai))
            .expect("schema fallback");
        assert!(!schema_card.doc.ingredients.is_empty());
        assert!(!schema_card.doc.steps.is_empty());
        {
            let guard = state.inner.lock().expect("lock");
            let stored = guard
                .db
                .get_recipe(&schema_card.doc.id)
                .expect("db")
                .expect("stored");
            assert_eq!(stored.extraction_engine, ExtractionEngine::RustHeuristic);
        }

        // 5. Curación del libro usa el asistente si está disponible y cae al orden determinista si falla
        let all_ids: Vec<String> = state
            .list_recipes()
            .expect("list")
            .into_iter()
            .map(|r| r.doc.id)
            .collect();
        let book_ai = MockLocalAssistant {
            capability: LocalAiCapability::AppleFoundationModels,
            ocr_result: Err(LocalAiError::NotSupported),
            outline_result: Ok(BookOutline {
                book_title_suggestion: Some("Recetario Organizado por NPU".to_string()),
                chapters: vec![BookChapterPlan {
                    title: "Capítulo Único IA Local".to_string(),
                    subtitle: Some("Ordenado en el dispositivo".to_string()),
                    recipe_ids: all_ids,
                }],
            }),
        };
        let spec = BookSpecInputDto {
            title: "Mi Libro".to_string(),
            subtitle: String::new(),
            dedication: String::new(),
            binding_type: BindingType::Hardcover,
            trim_size: TrimSize::Editorial170x240,
            paper_ppi: 400,
            template_style: BookTemplateStyle::ClassicFamily,
        };
        let preview_ai = state
            .preview_book_studio_with_assistant(&spec, None, Some(&book_ai))
            .expect("preview ai");
        assert_eq!(preview_ai.chapters.len(), 1);
        assert_eq!(preview_ai.chapters[0].title, "Capítulo Único IA Local");

        let preview_fallback = state
            .preview_book_studio_with_assistant(&spec, None, Some(&battery_ai))
            .expect("preview fallback");
        assert!(preview_fallback
            .chapters
            .iter()
            .all(|c| c.title != "Capítulo Único IA Local"));

        let compiled_ai = state
            .compile_book_pdfs_cmd_with_assistant(&spec, None, Some(&book_ai))
            .expect("compile ai");
        assert!(compiled_ai.interior_page_count >= 1);
    }

    fn png_crc32(chunk_type: &[u8; 4], data: &[u8]) -> u32 {
        let mut crc: u32 = 0xFFFF_FFFF;
        for &b in chunk_type.iter().chain(data.iter()) {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn push_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
        let len = u32::try_from(data.len()).expect("chunk len");
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(chunk_type);
        out.extend_from_slice(data);
        out.extend_from_slice(&png_crc32(chunk_type, data).to_be_bytes());
    }

    fn make_solid_png_data_url(width: u32, height: u32) -> String {
        let mut raw_scanlines = Vec::with_capacity((width as usize + 1) * height as usize);
        for _ in 0..height {
            raw_scanlines.push(0); // filter: None
            raw_scanlines.resize(raw_scanlines.len() + width as usize, 180);
        }

        let mut s1: u32 = 1;
        let mut s2: u32 = 0;
        for &b in &raw_scanlines {
            s1 = (s1 + u32::from(b)) % 65_521;
            s2 = (s2 + s1) % 65_521;
        }
        let adler32 = (s2 << 16) | s1;

        let mut zlib = Vec::with_capacity(raw_scanlines.len() + 64);
        zlib.extend_from_slice(&[0x78, 0x01]); // zlib header (no compression)
        let mut offset = 0usize;
        while offset < raw_scanlines.len() {
            let end = (offset + 65_535).min(raw_scanlines.len());
            let is_last = u8::from(end == raw_scanlines.len());
            let block_len = u16::try_from(end - offset).expect("block len");
            zlib.push(is_last);
            zlib.extend_from_slice(&block_len.to_le_bytes());
            zlib.extend_from_slice(&(!block_len).to_le_bytes());
            zlib.extend_from_slice(&raw_scanlines[offset..end]);
            offset = end;
        }
        zlib.extend_from_slice(&adler32.to_be_bytes());

        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 0, 0, 0, 0]); // 8-bit grayscale
        push_png_chunk(&mut png, b"IHDR", &ihdr);
        push_png_chunk(&mut png, b"IDAT", &zlib);
        push_png_chunk(&mut png, b"IEND", &[]);

        format!("data:image/png;base64,{}", BASE64_STD.encode(&png))
    }

    #[test]
    fn book_preview_reports_real_dpi_audit() {
        let state = TauriCoreState::new_in_memory_seeded().expect("state");
        let spec = BookSpecInputDto {
            title: "Libro con Auditoría Real".to_string(),
            subtitle: "Prueba de fotos".to_string(),
            dedication: String::new(),
            binding_type: BindingType::Hardcover,
            trim_size: TrimSize::Editorial170x240,
            paper_ppi: 400,
            template_style: BookTemplateStyle::ClassicFamily,
        };

        // 1. Sin fotos: audited_photos == 0, minimum_observed_dpi == None, estimated_pages == interior_page_count
        let preview_no_photos = state
            .preview_book_studio(&spec, None)
            .expect("preview without photos");
        let compiled_no_photos = state
            .compile_book_pdfs_cmd(&spec, None)
            .expect("compile without photos");
        assert_eq!(preview_no_photos.audited_photos, 0);
        assert_eq!(preview_no_photos.minimum_observed_dpi, None);
        assert!(preview_no_photos.all_photos_pass_dpi);
        assert!(preview_no_photos.dpi_warnings.is_empty());
        assert_eq!(
            preview_no_photos.estimated_pages,
            compiled_no_photos.interior_page_count
        );

        // 2. Foto 200x200 px: all_photos_pass_dpi == false, audited_photos == 1, aviso con el título
        let target_recipe = state.list_recipes().expect("list").remove(0);
        let low_res_url = make_solid_png_data_url(200, 200);
        state
            .attach_photo_data_url(&target_recipe.doc.id, low_res_url)
            .expect("attach 200x200");

        let preview_low_res = state
            .preview_book_studio(&spec, None)
            .expect("preview low res");
        let compiled_low_res = state
            .compile_book_pdfs_cmd(&spec, None)
            .expect("compile low res");
        assert_eq!(preview_low_res.audited_photos, 1);
        assert!(!preview_low_res.all_photos_pass_dpi);
        assert!(preview_low_res
            .minimum_observed_dpi
            .is_some_and(|dpi| dpi < 220.0));
        assert_eq!(preview_low_res.dpi_warnings.len(), 1);
        assert_eq!(
            preview_low_res.dpi_warnings[0].recipe_title,
            target_recipe.doc.title
        );
        assert!(preview_low_res.dpi_warnings[0]
            .message_es
            .contains(&target_recipe.doc.title));
        assert_eq!(
            preview_low_res.estimated_pages,
            compiled_low_res.interior_page_count
        );

        // 3. Foto válida (1200x600 px >= 220 DPI): pasa auditoría y el PDF interior classic_family contiene imagen
        let high_res_url = make_solid_png_data_url(1200, 600);
        state
            .attach_photo_data_url(&target_recipe.doc.id, high_res_url)
            .expect("attach 1200x600");

        let preview_high_res = state
            .preview_book_studio(&spec, None)
            .expect("preview high res");
        let compiled_high_res = state
            .compile_book_pdfs_cmd(&spec, None)
            .expect("compile high res");
        assert_eq!(preview_high_res.audited_photos, 1);
        assert!(preview_high_res.all_photos_pass_dpi);
        assert!(preview_high_res.dpi_warnings.is_empty());
        assert!(preview_high_res
            .minimum_observed_dpi
            .is_some_and(|dpi| dpi >= 220.0));
        assert_eq!(
            preview_high_res.estimated_pages,
            compiled_high_res.interior_page_count
        );

        let interior_pdf = BASE64_STD
            .decode(&compiled_high_res.interior_pdf_b64)
            .expect("decode pdf");
        assert!(interior_pdf.starts_with(b"%PDF-1."));
        assert!(
            interior_pdf
                .windows(b"/Subtype/Image".len())
                .any(|w| w == b"/Subtype/Image"),
            "el PDF interior de classic_family debe incluir el objeto de imagen"
        );
    }

    #[test]
    fn export_leaves_no_plaintext_copy_of_the_database() {
        let dir = std::env::temp_dir().join(format!("cry13-export-{}", new_uuid_v7()));
        let state =
            TauriCoreState::open_at_path(dir.join("recetario.sqlite"), None).expect("open state");
        state
            .capture_from_ocr_text(
                "Sopa de ajo (2 personas)\nIngredientes:\n- 4 dientes de ajo\n- 100 g de pan\nPasos:\n1. Dorar el ajo y añadir el pan.",
            )
            .expect("capture recipe");

        let exported = state
            .export_encrypted_backup(Some("clave-de-la-copia".to_string()), 0)
            .expect("export");
        assert!(exported
            .filename
            .starts_with("copia-completa-cocinametu-20"));
        assert!(exported.filename.ends_with(".tar.zst.enc"));

        // Las copias intermedias se escriben en `.cocinametu-tmp`, junto a la base, y se borran.
        let scratch = dir.join(recetario_sync_backup::SCRATCH_DIR_NAME);
        assert!(
            scratch.is_dir(),
            "the scratch directory is next to the database"
        );
        let leftovers: Vec<_> = fs::read_dir(&scratch)
            .expect("read scratch dir")
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");

        drop(state);
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn exported_backup_uses_default_argon2_profile() {
        let state = TauriCoreState::new_in_memory_seeded().expect("state");
        let exported = state
            .export_encrypted_backup(Some("clave-de-la-copia".to_string()), 0)
            .expect("export");
        let bytes = BASE64_STD
            .decode(exported.bytes_b64.as_bytes())
            .expect("base64");

        // Cabecera: 8 bytes de marca y tres enteros de 32 bits en little-endian
        // (memoria en KiB, iteraciones, hilos).
        let field = |start: usize| {
            let mut raw = [0_u8; 4];
            raw.copy_from_slice(&bytes[start..start + 4]);
            u32::from_le_bytes(raw)
        };
        assert_eq!(&bytes[..8], b"CMTBAK01");
        assert_eq!(
            (field(8), field(12), field(16)),
            (65_536, 3, 1),
            "la copia con contraseña debe usar 64 MiB, 3 iteraciones y 1 hilo"
        );
        let default = Argon2BackupParams::default();
        assert_eq!(
            (field(8), field(12), field(16)),
            (
                default.m_cost_kib,
                default.t_cost_iterations,
                default.p_cost_lanes
            )
        );
    }

    #[test]
    fn print_quote_uses_book_configuration() {
        let state = TauriCoreState::new_in_memory_seeded().expect("state");

        // 1. Pasa trim_size y paper_ppi reales del libro
        let quote_editorial = state
            .quote_print_order(
                64,
                BindingType::Hardcover,
                TrimSize::Editorial170x240,
                400,
                2,
                Some("ES"),
                Some("46001"),
            )
            .expect("editorial quote");
        assert_eq!(
            quote_editorial.trim_size,
            TrimSize::Editorial170x240.label()
        );
        assert_eq!(quote_editorial.paper_ppi, 400);
        assert!(quote_editorial.shipping_included);
        assert_eq!(quote_editorial.shipping_note, None);
        assert_eq!(
            quote_editorial.total_cents,
            quote_editorial.printing_cents + quote_editorial.shipping_cents
        );

        let quote_a5_fr = state
            .quote_print_order(
                64,
                BindingType::Hardcover,
                TrimSize::CompactA5,
                600,
                2,
                Some("FR"),
                Some("75001"),
            )
            .expect("a5 fr quote");
        assert_eq!(quote_a5_fr.trim_size, TrimSize::CompactA5.label());
        assert_eq!(quote_a5_fr.paper_ppi, 600);
        assert!(quote_a5_fr.shipping_included);
        assert_ne!(quote_a5_fr.shipping_cents, quote_editorial.shipping_cents);

        // 2. Sin dirección/CP: presupuesto solo de impresión, sin inventar código postal
        let quote_no_addr = state
            .quote_print_order(
                64,
                BindingType::Paperback,
                TrimSize::Square210x210,
                500,
                1,
                None,
                None,
            )
            .expect("printing only quote");
        assert_eq!(quote_no_addr.trim_size, TrimSize::Square210x210.label());
        assert_eq!(quote_no_addr.paper_ppi, 500);
        assert!(!quote_no_addr.shipping_included);
        assert_eq!(quote_no_addr.shipping_cents, 0);
        assert_eq!(quote_no_addr.total_cents, quote_no_addr.printing_cents);
        assert!(quote_no_addr.shipping_note.is_some());

        // 3. page_count fuera de rango o desbordado de u16 devuelve BookEngine error
        for invalid_pages in [0, 15, 801, u32::MAX] {
            let err = state
                .quote_print_order(
                    invalid_pages,
                    BindingType::Hardcover,
                    TrimSize::Editorial170x240,
                    400,
                    1,
                    Some("ES"),
                    Some("46001"),
                )
                .expect_err("out of range pages must fail");
            assert!(
                matches!(err, TauriBoundaryError::BookEngine(_)),
                "esperado BookEngine error para {invalid_pages}, recibido {err:?}"
            );
        }
    }

    struct BlockingBookAssistant {
        started_tx: Mutex<Option<std::sync::mpsc::Sender<()>>>,
        proceed_rx: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
    }

    impl OnDeviceAssistant for BlockingBookAssistant {
        fn capability(&self) -> LocalAiCapability {
            LocalAiCapability::AppleFoundationModels
        }

        fn structure_ocr_recipe(&self, _clean_ocr_text: &str) -> Result<RecipeDocV1, LocalAiError> {
            Err(LocalAiError::NotSupported)
        }

        fn polish_improvement_tips(
            &self,
            _recipe: &RecipeDocV1,
            _rule_hints: &[String],
        ) -> Result<Vec<String>, LocalAiError> {
            Err(LocalAiError::NotSupported)
        }

        fn organize_book_chapters(
            &self,
            _compact_catalog: &str,
            _user_theme: &str,
        ) -> Result<BookOutline, LocalAiError> {
            if let Some(tx) = self.started_tx.lock().expect("tx lock").take() {
                let _ = tx.send(());
            }
            if let Some(rx) = self.proceed_rx.lock().expect("rx lock").take() {
                let _ = rx.recv_timeout(std::time::Duration::from_secs(5));
            }
            Err(LocalAiError::BatteryQuotaExceeded)
        }
    }

    #[test]
    fn book_compilation_does_not_block_other_commands() {
        let state = Arc::new(TauriCoreState::new_in_memory_seeded().expect("state"));
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (proceed_tx, proceed_rx) = std::sync::mpsc::channel();

        let assistant = BlockingBookAssistant {
            started_tx: Mutex::new(Some(started_tx)),
            proceed_rx: Mutex::new(Some(proceed_rx)),
        };
        let spec = BookSpecInputDto {
            title: "Libro Concurrente".to_string(),
            subtitle: String::new(),
            dedication: String::new(),
            binding_type: BindingType::Hardcover,
            trim_size: TrimSize::Editorial170x240,
            paper_ppi: 400,
            template_style: BookTemplateStyle::ClassicFamily,
        };

        let compile_state = Arc::clone(&state);
        let handle = std::thread::spawn(move || {
            compile_state.compile_book_pdfs_cmd_with_assistant(&spec, None, Some(&assistant))
        });

        // Esperar a que la compilación haya pasado la lectura de estado y esté dentro del motor editorial
        started_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("compilation must reach book engine");

        // Mientras la compilación sigue pausada en curso, `list_recipes` debe responder sin bloquearse
        assert!(
            !handle.is_finished(),
            "la compilación no debe haber terminado todavía"
        );
        let recipes = state
            .list_recipes()
            .expect("list_recipes must not block during book compilation");
        assert_eq!(recipes.len(), 3);
        assert!(
            !handle.is_finished(),
            "list_recipes respondió antes de terminar la compilación"
        );

        proceed_tx.send(()).expect("release compilation");
        let compiled = handle
            .join()
            .expect("thread join")
            .expect("compile succeeds");
        assert!(compiled.interior_page_count >= 1);
    }

    fn parse_iso8601_utc_to_unix(iso: &str) -> i64 {
        let bytes = iso.as_bytes();
        assert_eq!(bytes.len(), 20, "ISO-8601 UTC length must be 20: {iso}");
        assert_eq!(bytes[4], b'-');
        assert_eq!(bytes[7], b'-');
        assert_eq!(bytes[10], b'T');
        assert_eq!(bytes[13], b':');
        assert_eq!(bytes[16], b':');
        assert_eq!(bytes[19], b'Z');

        let year: i64 = iso[0..4].parse().expect("year");
        let month: i64 = iso[5..7].parse().expect("month");
        let day: i64 = iso[8..10].parse().expect("day");
        let hour: i64 = iso[11..13].parse().expect("hour");
        let minute: i64 = iso[14..16].parse().expect("minute");
        let second: i64 = iso[17..19].parse().expect("second");

        // days_from_civil (Howard Hinnant)
        let y = year - if month <= 2 { 1 } else { 0 };
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        let days = era * 146_097 + doe - 719_468;

        days * 86_400 + hour * 3_600 + minute * 60 + second
    }

    #[test]
    fn backup_file_name_uses_the_device_day() {
        // 2026-12-31T23:30:00Z: en España ya es 1 de enero.
        let created = 1_798_759_800;
        assert_eq!(local_day(created, 0), "2026-12-31");
        assert_eq!(local_day(created, 60), "2027-01-01");
        assert_eq!(local_day(created, -300), "2026-12-31");
    }

    #[test]
    fn last_backup_date_is_real_and_persisted() {
        assert_eq!(format_unix_to_iso8601_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(
            format_unix_to_iso8601_utc(1_735_689_600),
            "2025-01-01T00:00:00Z"
        );

        let dir = std::env::temp_dir().join(format!("rust28-backup-iso-{}", new_uuid_v7()));
        let db_path = dir.join("recetario.sqlite");
        let media_dir = dir.join("media");

        let exported_iso = {
            let state = TauriCoreState::open_at_path(db_path.clone(), Some(media_dir.clone()))
                .expect("open state");
            assert_eq!(
                state
                    .get_backup_status()
                    .expect("initial status")
                    .last_backup_iso,
                None
            );

            let before_unix = current_unix_seconds();
            let _exported = state
                .export_encrypted_backup(Some("clave-segura".to_string()), 0)
                .expect("export backup");
            let after_unix = current_unix_seconds();

            let status = state.get_backup_status().expect("status after export");
            let iso = status
                .last_backup_iso
                .expect("last_backup_iso should be populated");
            let parsed_unix = parse_iso8601_utc_to_unix(&iso);
            assert!(
                (parsed_unix - before_unix).abs() < 60 && (after_unix - parsed_unix).abs() < 60,
                "la fecha exportada {iso} ({parsed_unix}) debe estar a menos de 60s de [{before_unix}, {after_unix}]"
            );
            iso
        };

        let reopened =
            TauriCoreState::open_at_path(db_path, Some(media_dir)).expect("reopen state");
        let reopened_status = reopened.get_backup_status().expect("reopened status");
        assert_eq!(reopened_status.last_backup_iso, Some(exported_iso));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_backup_returns_library_to_exported_state() {
        let dir = std::env::temp_dir().join(format!("rust26-restore-ok-{}", new_uuid_v7()));
        let db_path = dir.join("recetario.sqlite");
        let media_dir = dir.join("media");

        let state = TauriCoreState::open_at_path(db_path.clone(), Some(media_dir.clone()))
            .expect("open state");

        let original = state
            .capture_from_ocr_text(
                "Arroz caldoso (4 personas)\nIngredientes:\n- 300 g de arroz\n- 1 l de caldo\nPreparación:\n1. Cocer 18 minutos.",
            )
            .expect("capture original");
        let photo_url = make_solid_png_data_url(300, 300);
        state
            .attach_photo_data_url(&original.doc.id, photo_url.clone())
            .expect("attach photo");

        let exported = state
            .export_encrypted_backup(Some("clave-abuela".to_string()), 0)
            .expect("export");
        let backup_bytes = BASE64_STD
            .decode(&exported.bytes_b64)
            .expect("decode backup");

        let extra = state
            .capture_from_ocr_text(
                "Sopa extra (2 personas)\nIngredientes:\n- 500 ml de caldo\nPreparación:\n1. Hervir 5 minutos.",
            )
            .expect("capture extra");
        assert_eq!(state.list_recipes().expect("list after extra").len(), 2);

        let restored_status = state
            .restore_backup(&backup_bytes, "clave-abuela")
            .expect("restore backup");
        assert_eq!(restored_status.active_recipes_count, 1);

        let list = state.list_recipes().expect("list after restore");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].doc.id, original.doc.id);
        assert_eq!(list[0].doc.title, original.doc.title);
        assert_eq!(list[0].cover_data_url, Some(photo_url));
        assert!(list.iter().all(|r| r.doc.id != extra.doc.id));

        // Búsqueda híbrida debe seguir funcionando con los vectores reindexados.
        let search = state.search_hybrid("arroz").expect("search after restore");
        assert!(search.items.iter().any(|r| r.doc.id == original.doc.id));

        drop(state);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_with_wrong_passphrase_changes_nothing() {
        let dir = std::env::temp_dir().join(format!("rust26-wrong-pw-{}", new_uuid_v7()));
        let db_path = dir.join("recetario.sqlite");
        let media_dir = dir.join("media");

        let state = TauriCoreState::open_at_path(db_path, Some(media_dir)).expect("open state");
        let original = state
            .capture_from_ocr_text(
                "Tortilla de patatas (4 personas)\nIngredientes:\n- 5 huevos\n- 500 g de patatas\nPreparación:\n1. Cuajar 5 minutos.",
            )
            .expect("capture original");

        let exported = state
            .export_encrypted_backup(Some("clave-correcta".to_string()), 0)
            .expect("export");
        let backup_bytes = BASE64_STD
            .decode(&exported.bytes_b64)
            .expect("decode backup");

        let newer = state
            .capture_from_ocr_text(
                "Gazpacho andaluz (4 personas)\nIngredientes:\n- 1 kg de tomate\nPreparación:\n1. Triturar 2 minutos.",
            )
            .expect("capture newer");

        // Sin contraseña
        let missing_err = state
            .restore_backup(&backup_bytes, "")
            .expect_err("empty passphrase must fail");
        assert!(
            matches!(missing_err, TauriBoundaryError::BackupPassphraseRequired),
            "esperado BackupPassphraseRequired, recibido {missing_err:?}"
        );

        // Contraseña incorrecta
        let wrong_err = state
            .restore_backup(&backup_bytes, "clave-incorrecta")
            .expect_err("wrong passphrase must fail");
        assert!(
            matches!(wrong_err, TauriBoundaryError::BackupWrongPassphrase),
            "esperado BackupWrongPassphrase, recibido {wrong_err:?}"
        );

        // Copia sin cifrar con contraseña: quien escribe su contraseña espera su copia cifrada.
        let plain_export = state
            .export_encrypted_backup(None, 0)
            .expect("export plain");
        let plain_bytes = BASE64_STD
            .decode(&plain_export.bytes_b64)
            .expect("decode plain backup");
        let not_encrypted_err = state
            .restore_backup(&plain_bytes, "clave-correcta")
            .expect_err("plain archive with a passphrase must fail");
        assert!(
            matches!(not_encrypted_err, TauriBoundaryError::BackupNotEncrypted),
            "esperado BackupNotEncrypted, recibido {not_encrypted_err:?}"
        );
        assert_eq!(
            serde_json::to_value(&not_encrypted_err).expect("json"),
            serde_json::json!({ "kind": "backup_not_encrypted" })
        );

        // Archivo dañado
        let corrupt_err = state
            .restore_backup(b"archivo-corrupto-no-es-tar-zst", "")
            .expect_err("corrupted archive must fail");
        assert!(
            matches!(corrupt_err, TauriBoundaryError::BackupCorrupted(_)),
            "esperado BackupCorrupted, recibido {corrupt_err:?}"
        );

        // El recetario conserva exactamente las dos recetas previas.
        let ids: Vec<String> = state
            .list_recipes()
            .expect("list")
            .into_iter()
            .map(|r| r.doc.id)
            .collect();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&original.doc.id));
        assert!(ids.contains(&newer.doc.id));

        drop(state);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_recipe_archives_previous_version() {
        let state = TauriCoreState::new_in_memory_seeded().expect("state");
        let original = state.list_recipes().expect("list").remove(0);

        let mut invalid = original.doc.clone();
        invalid.title.clear();
        assert!(matches!(
            state.update_recipe(invalid),
            Err(TauriBoundaryError::Domain(_))
        ));

        let mut edited = original.doc.clone();
        edited.title = "Lentejas corregidas con chorizo".to_string();
        edited.ingredients[0].display_text = "350 g de lentejas pardinas".to_string();
        let updated = state.update_recipe(edited).expect("update");
        assert_eq!(updated.doc.title, "Lentejas corregidas con chorizo");
        assert_eq!(
            updated.doc.ingredients[0].display_text,
            "350 g de lentejas pardinas"
        );

        let search = state
            .search_hybrid("pardinas")
            .expect("search updated ingredient");
        assert!(search.items.iter().any(|r| r.doc.id == original.doc.id));

        let guard = state.inner.lock().expect("lock");
        let history = guard
            .db
            .list_recipe_history(&original.doc.id)
            .expect("history");
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].doc.title, original.doc.title);
    }

    #[test]
    fn delete_recipe_removes_it_from_list_and_search() {
        let state = TauriCoreState::new_in_memory_seeded().expect("state");
        let target = state
            .capture_from_ocr_text(
                "Crema de calabacín única (4 personas)\nIngredientes:\n- 500 g de calabacín\nPreparación:\n1. Cocer y triturar 15 minutos.",
            )
            .expect("capture");
        let photo = make_solid_png_data_url(120, 120);
        state
            .attach_photo_data_url(&target.doc.id, photo)
            .expect("attach photo");

        assert!(state
            .search_hybrid("calabacin")
            .expect("search before delete")
            .items
            .iter()
            .any(|r| r.doc.id == target.doc.id));

        state.delete_recipe(&target.doc.id).expect("delete");
        assert!(state
            .list_recipes()
            .expect("list after delete")
            .iter()
            .all(|r| r.doc.id != target.doc.id));
        assert!(state
            .search_hybrid("calabacin")
            .expect("search after delete")
            .items
            .iter()
            .all(|r| r.doc.id != target.doc.id));
    }

    #[test]
    fn rating_and_cooked_counter_are_persisted() {
        let state = TauriCoreState::new_in_memory_seeded().expect("state");
        let target = state.list_recipes().expect("list").remove(0);

        assert!(matches!(
            state.set_family_rating(&target.doc.id, Some(6)),
            Err(TauriBoundaryError::Domain(_))
        ));

        let rated = state
            .set_family_rating(&target.doc.id, Some(5))
            .expect("rate 5");
        assert_eq!(rated.family_rating, Some(5));

        state.mark_cooked(&target.doc.id).expect("cook 1");
        let cooked = state.mark_cooked(&target.doc.id).expect("cook 2");
        assert_eq!(cooked.times_cooked, 2);
        assert_eq!(cooked.family_rating, Some(5));

        let reloaded = state
            .list_recipes()
            .expect("list")
            .into_iter()
            .find(|r| r.doc.id == target.doc.id)
            .expect("found");
        assert_eq!(reloaded.family_rating, Some(5));
        assert_eq!(reloaded.times_cooked, 2);
    }

    #[test]
    fn mock_ocr_engine_recognizes_blocks_and_saves_valid_recipe_in_sqlite() {
        use tauri_plugin_local_ocr::OcrRecognizedBlock;

        let dir = std::env::temp_dir().join(format!("app11-mock-ocr-{}", new_uuid_v7()));
        let db_path = dir.join("recetario.sqlite");
        let state = TauriCoreState::open_at_path(db_path.clone(), None).expect("open state");

        let engine = DesktopOcrEngine::new();
        engine
            .set_mock_blocks(Some(vec![
                OcrRecognizedBlock {
                    text: "Crema de puerros de la abuela (4 personas)".to_string(),
                    x: 10.0,
                    y: 10.0,
                    width: 500.0,
                    height: 26.0,
                    confidence: 0.97,
                },
                OcrRecognizedBlock {
                    text: "Preparación:\n1. Rehogar 8 minutos.\n2. Cocer 20 minutos y triturar."
                        .to_string(),
                    x: 320.0,
                    y: 60.0,
                    width: 220.0,
                    height: 60.0,
                    confidence: 0.93,
                },
                OcrRecognizedBlock {
                    text: "Ingredientes:\n- 4 puerros\n- 300 g de patatas\n- 500 ml de caldo"
                        .to_string(),
                    x: 10.0,
                    y: 60.0,
                    width: 220.0,
                    height: 80.0,
                    confidence: 0.96,
                },
            ]))
            .expect("set mock blocks");

        let recognized_text =
            recognize_photo_with_engine(&engine, "ZmFrZV9qcGVnX2J5dGVz".to_string())
                .expect("mock OCR recognition");
        assert!(recognized_text.contains("Crema de puerros de la abuela"));
        let ing_idx = recognized_text.find("Ingredientes:").expect("ing");
        let prep_idx = recognized_text.find("Preparación:").expect("prep");
        assert!(ing_idx < prep_idx);

        let saved = state
            .capture_from_ocr_text(&recognized_text)
            .expect("save recognized recipe");
        assert_eq!(saved.doc.title, "Crema de puerros de la abuela");
        assert!(!saved.doc.ingredients.is_empty());
        assert!(!saved.doc.steps.is_empty());
        drop(state);

        let reopened = TauriCoreState::open_at_path(db_path, None).expect("reopen sqlite");
        let stored = reopened
            .list_recipes()
            .expect("list")
            .into_iter()
            .find(|r| r.doc.id == saved.doc.id)
            .expect("persisted in sqlite");
        assert_eq!(stored.doc.title, "Crema de puerros de la abuela");
        assert_eq!(stored.doc.ingredients.len(), saved.doc.ingredients.len());

        drop(reopened);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn desktop_ocr_engine_without_mock_returns_unavailable_error() {
        let engine = DesktopOcrEngine::new();
        let err = recognize_photo_with_engine(&engine, "ZmFrZV9qcGVnX2J5dGVz".to_string())
            .expect_err("desktop without mock blocks must report unavailable");
        assert!(
            matches!(err, TauriBoundaryError::NativeImageOcrUnavailableOnDesktop),
            "esperado NativeImageOcrUnavailableOnDesktop, recibido {err:?}"
        );
    }

    #[test]
    fn parse_capture_does_not_persist_until_saved() {
        let state = TauriCoreState::new_in_memory_seeded().expect("state");
        let count_before = state.list_recipes().expect("list before").len();

        let mut draft = state
            .parse_capture(
                "Sopa castellana rápida (4 personas)\nIngredientes:\n- 4 dientes de ajo\n- 100 g de pan\nPreparación:\n1. Sofreír el ajo y cocer 15 minutos.",
            )
            .expect("parse_capture");
        assert_eq!(draft.source_type, SourceType::OcrPhoto);
        assert_eq!(
            state.list_recipes().expect("list after parse").len(),
            count_before,
            "parse_capture no debe escribir en SQLite"
        );

        let mut invalid = draft.doc.clone();
        invalid.title.clear();
        assert!(matches!(
            state.save_recipe(invalid, draft.source_type),
            Err(TauriBoundaryError::Domain(_))
        ));
        assert_eq!(
            state.list_recipes().expect("list after invalid").len(),
            count_before
        );

        draft.doc.title = "Sopa castellana revisada".to_string();
        let saved = state
            .save_recipe(draft.doc, draft.source_type)
            .expect("save_recipe");
        assert_eq!(saved.doc.title, "Sopa castellana revisada");
        assert_eq!(
            state.list_recipes().expect("list after save").len(),
            count_before + 1
        );
        let search = state
            .search_hybrid("castellana")
            .expect("search after save");
        assert!(search.items.iter().any(|r| r.doc.id == saved.doc.id));
    }

    #[test]
    fn parse_html_does_not_persist_until_saved() {
        let state = TauriCoreState::new_in_memory_seeded().expect("state");
        let count_before = state.list_recipes().expect("list before").len();
        let html = r#"<!doctype html><html><head><script type="application/ld+json">
        {"@context":"https://schema.org","@type":"Recipe","name":"Pisto manchego web",
         "recipeYield":"4","prepTime":"PT10M","cookTime":"PT25M",
         "recipeIngredient":["2 calabacines","400 g de tomate triturado"],
         "recipeInstructions":[{"@type":"HowToStep","text":"Pochar las verduras 25 minutos."}]}
        </script></head><body></body></html>"#;

        let mut draft = state.parse_html(html).expect("parse_html");
        assert_eq!(draft.source_type, SourceType::Url);
        assert_eq!(draft.extraction_engine, ExtractionEngine::SchemaOrg);
        assert_eq!(
            state.list_recipes().expect("list after parse_html").len(),
            count_before,
            "parse_html no debe escribir en SQLite"
        );

        draft.doc.title = "Pisto manchego revisado".to_string();
        let saved = state
            .save_recipe_with_engine(draft.doc, draft.source_type, draft.extraction_engine)
            .expect("save_recipe");
        assert_eq!(saved.doc.title, "Pisto manchego revisado");
        assert_eq!(
            state.list_recipes().expect("list after save").len(),
            count_before + 1
        );
        let search = state.search_hybrid("pisto").expect("search after save");
        assert!(search.items.iter().any(|r| r.doc.id == saved.doc.id));
    }
}
