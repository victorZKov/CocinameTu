#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

pub mod sharing;

use std::str::FromStr;
use std::sync::Mutex;

use recetario_crypto::{
    accept_sync_delta, blake3_256, decode_base64url, encode_base64url, encode_qr_svg_geometry,
    open_direct_share, open_recipe_bundle, render_qr_code_svg, seal_direct_share_with_key,
    seal_recipe_bundle, seal_sync_delta, verify_and_seal_for_mailbox, CryptoError, HybridSignature,
    HybridVerifyingKey, MailboxKeypair, QrWebEphemeralSession, ShareSymmetricKey,
    SharedRecipeBundle, SyncChannelKey, SyncDeltaPayloadV1, SyncSender, TypedCodeWebSession,
    TypedCodeWebSetup, VerifiedWebSyncChannel,
};
use recetario_domain::{
    extract_explicit_filters, normalize_search_text, recipe_matches_filters, CulinarySubstitution,
    DishCategory, DomainError, ExtractionEngine, FoodCatalogEntry, RecipeDocV1, SourceType,
    SubstitutionGoal,
};
use recetario_heuristic_nlp::{
    apply_suggestions, build_written_recipe, parse_ocr_recipe, review_recipe, HeuristicNlpError,
    Suggestion, WrittenRecipe,
};
use recetario_importer::{import_recipe_from_html, ImporterError};
use recetario_nutrition::{
    analyze_recipe_nutrition, apply_substitutions, suggest_substitutions, AppliedSubstitution,
    FoodCatalogIndex, NutritionError,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use wasm_bindgen::prelude::*;

/// Errores tipados y serializables expuestos en la frontera WebAssembly / PWA.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum WasmWebError {
    #[error("error criptográfico E2EE / PQC: {0}")]
    Crypto(#[from] CryptoError),

    #[error("error de dominio en receta: {0}")]
    Domain(#[from] DomainError),

    #[error("error de cálculo nutricional determinista: {0}")]
    Nutrition(#[from] NutritionError),

    #[error("error del parser heurístico OCR: {0}")]
    Heuristic(#[from] HeuristicNlpError),

    #[error("error importando receta desde HTML: {0}")]
    Importer(#[from] ImporterError),

    #[error(
        "en la versión web no se pueden descargar enlaces http/https; pega el código HTML de la receta o usa la app instalada"
    )]
    WebUrlImportUnsupported,

    #[error("JSON inválido en frontera Wasm: {0}")]
    Json(String),

    #[error("el texto no es un enlace de receta ni el contenido de un código QR de receta")]
    UnrecognizedImportText,

    #[error("petición de importación no válida: {0}")]
    InvalidImportRequest(String),

    #[error(
        "la receta «{existing_title}» ya existe con cambios y falta elegir qué hacer con ella"
    )]
    ImportConflictUnresolved { existing_title: String },

    #[error("valor inválido para family_rating ({0}): debe estar entre 1 y 5")]
    InvalidRating(u8),
}

impl From<serde_json::Error> for WasmWebError {
    fn from(err: serde_json::Error) -> Self {
        Self::Json(err.to_string())
    }
}

fn to_js_error(err: &WasmWebError) -> JsValue {
    let serialized = serde_json::to_string(err).unwrap_or_else(|_| err.to_string());
    JsValue::from_str(&serialized)
}

/// Respuesta de validación estricta devuelta al navegador.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidatedRecipeSummary {
    pub id: String,
    pub slug: String,
    pub title: String,
    pub servings_base: u8,
    pub ingredient_count: usize,
    pub step_count: usize,
}

/// Paquete cifrado `#key` generado en cliente WebAssembly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WasmSealedShare {
    pub opaque_blob_b64: String,
    pub fragment_key_b64: String,
    pub byte_length: usize,
}

/// Buzón colaborativo post-cuántico `X-Wing` generado en cliente WebAssembly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WasmGeneratedMailbox {
    pub box_id: String,
    pub invite_url: String,
    pub xwing_pubkey_b64: String,
    pub pk_hash_b64: String,
}

// ============================================================================
// NÚCLEO PURO (EJECUTABLE TANTO EN WASM32 COMO EN TESTS NATIVOS E2E)
// ============================================================================

/// Comprime (`zstd`) y cifra (`XChaCha20-Poly1305` + `BLAKE3`) un `SharedRecipeBundle` en Rust/Wasm.
pub fn seal_shared_recipe_core(bundle_json: &str) -> Result<String, WasmWebError> {
    let bundle: SharedRecipeBundle = serde_json::from_str(bundle_json)?;
    let (blob, key_b64) = seal_recipe_bundle(&bundle)?;
    let out = WasmSealedShare {
        byte_length: blob.len(),
        opaque_blob_b64: encode_base64url(&blob),
        fragment_key_b64: key_b64,
    };
    Ok(serde_json::to_string(&out)?)
}

/// Descifra en cliente un blob opaco descargado de `GET /v1/share/{id}` usando el `#fragment` (`#key`)
/// y devuelve el `SharedRecipeBundle` serializado en JSON tras validar el esquema `RecipeDocV1`.
pub fn open_shared_recipe_core(
    opaque_blob: &[u8],
    fragment_key_b64: &str,
) -> Result<String, WasmWebError> {
    let bundle = open_recipe_bundle(opaque_blob, fragment_key_b64)?;
    Ok(serde_json::to_string(&bundle)?)
}

/// Genera un buzón colaborativo híbrido post-cuántico `X-Wing` (`1.216` B pubkey) y su enlace `#pk_hash`.
pub fn generate_mailbox_invite_core(base_url: &str, box_id: &str) -> Result<String, WasmWebError> {
    let kp = MailboxKeypair::generate()?;
    let invite_url = kp.build_invite_link(base_url, box_id);
    let pk_hash_b64 = invite_url
        .split_once('#')
        .map(|(_, frag)| frag.to_string())
        .unwrap_or_default();
    let out = WasmGeneratedMailbox {
        box_id: box_id.to_string(),
        invite_url,
        xwing_pubkey_b64: encode_base64url(kp.public_key_bytes()),
        pk_hash_b64,
    };
    Ok(serde_json::to_string(&out)?)
}

/// Valida un `RecipeDocV1` en JSON, comprueba en tiempo constante que la clave pública `X-Wing` (`1.216` B)
/// descargada del relay coincida con el `#pk_hash` (`BLAKE3`) del enlace de invitación, y sella la receta
/// con encapsulación post-cuántica `X-Wing` + `XChaCha20-Poly1305` lista para `POST /v1/mailbox/{box_id}/items`.
pub fn seal_recipe_for_mailbox_core(
    fetched_pubkey_bytes: &[u8],
    fragment_pk_hash_b64: &str,
    box_id: &str,
    recipe_json: &str,
) -> Result<Vec<u8>, WasmWebError> {
    let doc: RecipeDocV1 = serde_json::from_str(recipe_json)?;
    doc.validate()?;
    let canonical_bytes = serde_json::to_vec(&doc)?;
    let sealed = verify_and_seal_for_mailbox(
        fetched_pubkey_bytes,
        fragment_pk_hash_b64,
        box_id,
        &canonical_bytes,
    )?;
    Ok(sealed)
}

/// Verifica en el navegador una firma digital híbrida PQ/T (`Ed25519` + `ML-DSA-65` FIPS 204).
pub fn verify_hybrid_signature_core(
    verifying_key_json: &str,
    message: &[u8],
    signature_json: &str,
) -> Result<bool, WasmWebError> {
    let vk: HybridVerifyingKey = serde_json::from_str(verifying_key_json)?;
    let sig: HybridSignature = serde_json::from_str(signature_json)?;
    match vk.verify(message, &sig) {
        Ok(()) => Ok(true),
        Err(CryptoError::InvalidHybridSignature) => Ok(false),
        Err(other) => Err(WasmWebError::Crypto(other)),
    }
}

/// Valida estrictamente un JSON `RecipeDocV1` en Rust (sin lógica duplicada en TypeScript).
pub fn validate_recipe_json_core(recipe_json: &str) -> Result<String, WasmWebError> {
    let doc: RecipeDocV1 = serde_json::from_str(recipe_json)?;
    doc.validate()?;
    let summary = ValidatedRecipeSummary {
        id: doc.id.clone(),
        slug: doc.slug(),
        title: doc.title.clone(),
        servings_base: doc.servings_base,
        ingredient_count: doc.ingredients.len(),
        step_count: doc.steps.len(),
    };
    Ok(serde_json::to_string(&summary)?)
}

/// Construye la tarjeta completa `RecipeCardItem` en Rust/Wasm validando el documento y reutilizando
/// `sharing::build_card` (tiempos saturados, etiquetas dietéticas reales y `family_rating: None`).
pub fn build_recipe_card_json_core(
    doc_json: &str,
    catalog_json: &str,
) -> Result<String, WasmWebError> {
    let doc: RecipeDocV1 = serde_json::from_str(doc_json)?;
    doc.validate()?;
    let catalog = sharing::catalog_index(catalog_json)?;
    let card = sharing::build_card(&doc, None, None, None, &catalog)?;
    Ok(serde_json::to_string(&card)?)
}

/// Fija o limpia la valoración familiar (`1..=5`) sobre una tarjeta `RecipeCardItem` en JSON.
pub fn set_family_rating_core(card_json: &str, rating: Option<u8>) -> Result<String, WasmWebError> {
    if let Some(value) = rating {
        if !(1..=5).contains(&value) {
            return Err(WasmWebError::InvalidRating(value));
        }
    }
    let mut card: sharing::WasmRecipeCard = serde_json::from_str(card_json)?;
    card.family_rating = rating;
    Ok(serde_json::to_string(&card)?)
}

/// Incrementa el contador `times_cooked` de una tarjeta `RecipeCardItem` en JSON.
pub fn increment_times_cooked_core(card_json: &str) -> Result<String, WasmWebError> {
    let mut card: sharing::WasmRecipeCard = serde_json::from_str(card_json)?;
    card.times_cooked = card.times_cooked.saturating_add(1);
    Ok(serde_json::to_string(&card)?)
}

/// Ejecuta el escalado no lineal (`Linear`, `SublinearSpice`, `Leavening`, `FixedFrying`) en Rust/Wasm.
pub fn scale_recipe_json_core(
    recipe_json: &str,
    target_servings: u8,
) -> Result<String, WasmWebError> {
    let doc: RecipeDocV1 = serde_json::from_str(recipe_json)?;
    let scaled = doc.scale(target_servings)?;
    Ok(serde_json::to_string(&scaled)?)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WasmNutritionPerServing {
    pub kcal: f64,
    pub protein_g: f64,
    pub carbs_g: f64,
    pub sugars_g: f64,
    pub fat_g: f64,
    pub saturated_fat_g: f64,
    pub fiber_g: f64,
    pub sodium_mg: f64,
    pub allergens: Vec<String>,
    pub dietary_badges: Vec<String>,
    pub confidence_coverage: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WasmParsedRecipeDraft {
    pub doc: RecipeDocV1,
    pub source_type: SourceType,
    pub extraction_engine: ExtractionEngine,
    pub nutrition: WasmNutritionPerServing,
}

fn build_draft_for_doc(
    doc: RecipeDocV1,
    source_type: SourceType,
    extraction_engine: ExtractionEngine,
    catalog: &FoodCatalogIndex,
) -> Result<WasmParsedRecipeDraft, WasmWebError> {
    let report = analyze_recipe_nutrition(&doc, catalog)?;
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
    Ok(WasmParsedRecipeDraft {
        doc,
        source_type,
        extraction_engine,
        nutrition: WasmNutritionPerServing {
            kcal: report.per_serving.kcal,
            protein_g: report.per_serving.protein_g,
            carbs_g: report.per_serving.carbs_g,
            sugars_g: report.per_serving.sugars_g,
            fat_g: report.per_serving.fat_g,
            saturated_fat_g: report.per_serving.saturated_fat_g,
            fiber_g: report.per_serving.fiber_g,
            sodium_mg: report.per_serving.sodium_mg,
            allergens: report.allergens,
            dietary_badges,
            confidence_coverage: report.confidence_coverage,
        },
    })
}

/// Analiza texto OCR o pegado devolviendo un borrador `WasmParsedRecipeDraft` sin persistir nada.
pub fn parse_capture_draft_core(
    raw_ocr_text: &str,
    catalog_json: &str,
) -> Result<String, WasmWebError> {
    let catalog = sharing::catalog_index(catalog_json)?;
    let doc = parse_ocr_recipe(raw_ocr_text, &catalog)?;
    let draft = build_draft_for_doc(
        doc,
        SourceType::OcrPhoto,
        ExtractionEngine::RustHeuristic,
        &catalog,
    )?;
    Ok(serde_json::to_string(&draft)?)
}

/// Analiza HTML crudo con `schema.org/Recipe` devolviendo `WasmParsedRecipeDraft` sin persistir nada.
pub fn parse_html_draft_core(raw_html: &str, catalog_json: &str) -> Result<String, WasmWebError> {
    let lower = raw_html.trim().to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Err(WasmWebError::WebUrlImportUnsupported);
    }
    let catalog = sharing::catalog_index(catalog_json)?;
    let doc = import_recipe_from_html(raw_html, &catalog)?;
    let draft = build_draft_for_doc(doc, SourceType::Url, ExtractionEngine::SchemaOrg, &catalog)?;
    Ok(serde_json::to_string(&draft)?)
}

/// Estructura texto OCR o manuscrito en español desde WebAssembly usando `recetario-heuristic-nlp`.
pub fn parse_ocr_recipe_json_core(
    raw_ocr_text: &str,
    catalog_json: &str,
) -> Result<String, WasmWebError> {
    let entries: Vec<FoodCatalogEntry> = serde_json::from_str(catalog_json)?;
    let index = FoodCatalogIndex::new(entries);
    let doc = parse_ocr_recipe(raw_ocr_text, &index)?;
    Ok(serde_json::to_string(&doc)?)
}

/// Importa una receta estructurada `RecipeDocV1` desde HTML crudo con `schema.org/Recipe` (JSON-LD).
/// Rechaza URLs `http://` o `https://` porque el navegador no puede descargar páginas de otros
/// orígenes; en la versión web hay que pegar el código HTML o usar la app instalada.
pub fn import_recipe_from_html_core(
    raw_html: &str,
    catalog_json: &str,
) -> Result<String, WasmWebError> {
    let lower = raw_html.trim().to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Err(WasmWebError::WebUrlImportUnsupported);
    }
    let catalog = sharing::catalog_index(catalog_json)?;
    let doc = import_recipe_from_html(raw_html, &catalog)?;
    Ok(serde_json::to_string(&doc)?)
}

/// Crea una receta a partir de los campos escritos a mano o corrige `previous_json` si no está vacío.
pub fn build_written_recipe_json_core(
    fields_json: &str,
    previous_json: &str,
    catalog_json: &str,
) -> Result<String, WasmWebError> {
    let fields: WrittenRecipe = serde_json::from_str(fields_json)?;
    let previous: Option<RecipeDocV1> = if previous_json.is_empty() {
        None
    } else {
        Some(serde_json::from_str(previous_json)?)
    };
    let entries: Vec<FoodCatalogEntry> = serde_json::from_str(catalog_json)?;
    let index = FoodCatalogIndex::new(entries);
    let doc = build_written_recipe(&fields, previous.as_ref(), &index)?;
    Ok(serde_json::to_string(&doc)?)
}

/// Repasa una receta escrita: texto ordenado, sugerencias y avisos.
pub fn review_recipe_json_core(
    fields_json: &str,
    catalog_json: &str,
) -> Result<String, WasmWebError> {
    let fields: WrittenRecipe = serde_json::from_str(fields_json)?;
    let entries: Vec<FoodCatalogEntry> = serde_json::from_str(catalog_json)?;
    let review = review_recipe(&fields, &FoodCatalogIndex::new(entries));
    Ok(serde_json::to_string(&review)?)
}

/// Aplica las sugerencias aceptadas por la persona.
pub fn apply_suggestions_json_core(
    fields_json: &str,
    accepted_json: &str,
) -> Result<String, WasmWebError> {
    let fields: WrittenRecipe = serde_json::from_str(fields_json)?;
    let accepted: Vec<Suggestion> = serde_json::from_str(accepted_json)?;
    Ok(serde_json::to_string(&apply_suggestions(
        &fields, &accepted,
    ))?)
}

/// Campos con los que se abre una receta guardada para corregirla.
pub fn written_recipe_fields_json_core(recipe_json: &str) -> Result<String, WasmWebError> {
    let doc: RecipeDocV1 = serde_json::from_str(recipe_json)?;
    Ok(serde_json::to_string(&WrittenRecipe::from_doc(&doc))?)
}

/// Ejecuta el cálculo nutricional determinista y de alérgenos en Rust/Wasm.
pub fn analyze_nutrition_json_core(
    recipe_json: &str,
    catalog_json: &str,
) -> Result<String, WasmWebError> {
    let doc: RecipeDocV1 = serde_json::from_str(recipe_json)?;
    let entries: Vec<FoodCatalogEntry> = serde_json::from_str(catalog_json)?;
    let index = FoodCatalogIndex::new(entries);
    let report = analyze_recipe_nutrition(&doc, &index)?;
    Ok(serde_json::to_string(&report)?)
}

/// Calcula sugerencias de sustitución culinaria verificada en Rust/Wasm.
pub fn suggest_variants_json_core(
    recipe_json: &str,
    goal_str: &str,
    catalog_json: &str,
    substitutions_json: &str,
) -> Result<String, WasmWebError> {
    let doc: RecipeDocV1 = serde_json::from_str(recipe_json)?;
    let goal = SubstitutionGoal::from_str(goal_str)?;
    let entries: Vec<FoodCatalogEntry> = serde_json::from_str(catalog_json)?;
    let rules: Vec<CulinarySubstitution> = serde_json::from_str(substitutions_json)?;
    let index = FoodCatalogIndex::new(entries);
    let report = analyze_recipe_nutrition(&doc, &index)?;
    let suggestions = suggest_substitutions(&doc, &report, &index, &rules, Some(goal));
    Ok(serde_json::to_string(&suggestions)?)
}

/// Crea una nueva receta variante no destructiva con UUIDv7 nuevo aplicando sustituciones en Rust/Wasm.
pub fn build_variant_recipe_json_core(
    base_recipe_json: &str,
    goal_str: &str,
    suggestions_json: &str,
    catalog_json: &str,
) -> Result<String, WasmWebError> {
    let doc: RecipeDocV1 = serde_json::from_str(base_recipe_json)?;
    let goal = SubstitutionGoal::from_str(goal_str)?;
    let suggestions: Vec<AppliedSubstitution> = serde_json::from_str(suggestions_json)?;
    let entries: Vec<FoodCatalogEntry> = serde_json::from_str(catalog_json)?;
    let catalog = FoodCatalogIndex::new(entries);
    let variant = apply_substitutions(&doc, goal, &suggestions, &catalog)?;
    Ok(serde_json::to_string(&variant)?)
}

/// Decodifica `base64url` en Rust/Wasm sin lógica criptográfica en TypeScript.
pub fn decode_base64url_core(encoded: &str) -> Result<Vec<u8>, WasmWebError> {
    Ok(decode_base64url(encoded)?)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WasmSearchOutput {
    pub matched_ids: Vec<String>,
    pub max_minutes: Option<u16>,
    pub category: Option<DishCategory>,
    pub min_spicy: Option<u8>,
    pub dietary_flags: Vec<String>,
}

fn compute_doc_dietary_flags(
    doc: &RecipeDocV1,
    catalog: &FoodCatalogIndex,
) -> Result<Vec<String>, WasmWebError> {
    let report = analyze_recipe_nutrition(doc, catalog)?;
    if !report.dietary_flags.is_empty() {
        return Ok(report.dietary_flags);
    }
    let all_foods_known = !doc.ingredients.is_empty()
        && report
            .breakdown
            .iter()
            .zip(&doc.ingredients)
            .all(|(contrib, ing)| ing.optional || contrib.canonical_food_id.is_some());
    if !all_foods_known {
        return Ok(Vec::new());
    }
    let mut flags = Vec::new();
    if !report.allergens.iter().any(|a| a == "gluten") {
        flags.push("gluten_free".to_string());
    }
    if !report.allergens.iter().any(|a| a == "milk") {
        flags.push("lactose_free".to_string());
    }
    if !report.allergens.iter().any(|a| a == "egg") {
        flags.push("egg_free".to_string());
    }
    Ok(flags)
}

/// Filtra y puntúa recetas en lenguaje natural español dentro de Rust/Wasm (cero parsing en TypeScript).
pub fn search_recipes_json_core(
    recipes_json: &str,
    raw_query: &str,
    catalog_json: &str,
) -> Result<String, WasmWebError> {
    let docs: Vec<RecipeDocV1> = serde_json::from_str(recipes_json)?;
    let entries: Vec<FoodCatalogEntry> = serde_json::from_str(catalog_json)?;
    let catalog = FoodCatalogIndex::new(entries);
    let extracted = extract_explicit_filters(raw_query);

    let tokens: Vec<&str> = extracted
        .lexical_query
        .split_whitespace()
        .filter(|w| {
            w.len() >= 3
                && !matches!(
                    *w,
                    "con"
                        | "del"
                        | "las"
                        | "los"
                        | "para"
                        | "por"
                        | "sin"
                        | "una"
                        | "unos"
                        | "unas"
                )
        })
        .collect();

    let mut matched_ids = Vec::new();
    for doc in &docs {
        let total = doc.total_minutes();
        let ing_joined = doc
            .ingredients
            .iter()
            .map(|i| i.display_text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let ing_norm = normalize_search_text(&ing_joined);
        let doc_dietary_flags = if extracted.filters.required_dietary_flags.is_empty() {
            Vec::new()
        } else {
            compute_doc_dietary_flags(doc, &catalog)?
        };

        if !recipe_matches_filters(
            doc.category,
            total,
            &doc.flavors,
            &doc_dietary_flags,
            &ing_norm,
            &extracted.filters,
        ) {
            continue;
        }

        if !tokens.is_empty() {
            let haystack = normalize_search_text(&format!(
                "{} {} {}",
                doc.title,
                doc.author_note.as_deref().unwrap_or(""),
                ing_joined
            ));
            if !tokens.iter().any(|t| haystack.contains(t)) {
                continue;
            }
        }
        matched_ids.push(doc.id.clone());
    }

    let out = WasmSearchOutput {
        matched_ids,
        max_minutes: extracted.filters.max_total_minutes,
        category: extracted.filters.category,
        min_spicy: extracted.filters.min_spicy,
        dietary_flags: extracted.filters.required_dietary_flags,
    };
    Ok(serde_json::to_string(&out)?)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WasmBookMetricsOutput {
    pub estimated_pages: u32,
    pub spine_width_mm: f64,
    pub gutter_mm: f64,
}

/// Calcula métricas físicas editoriales (páginas estimadas, lomo en mm y gutter) en Rust/Wasm.
pub fn compute_book_metrics_core(
    recipe_count: u32,
    paper_ppi: u16,
    binding_type: &str,
) -> Result<String, WasmWebError> {
    let estimated_pages = (recipe_count.saturating_mul(2).saturating_add(4)).max(8);
    let ppi = f64::from(paper_ppi.clamp(100, 1200));
    let board = if binding_type == "hardcover" {
        2.4
    } else {
        0.0
    };
    let spine = (((f64::from(estimated_pages) / ppi) * 25.4 + board) * 100.0).round() / 100.0;
    let gutter = match binding_type {
        "coil" => 28.0,
        "hardcover" => 22.0,
        _ => 18.0,
    };
    Ok(serde_json::to_string(&WasmBookMetricsOutput {
        estimated_pages,
        spine_width_mm: spine,
        gutter_mm: gutter,
    })?)
}

// ============================================================================
// FASE 6: SESIÓN QR POST-CUÁNTICA EN RAM + GUARDADO LOCAL EN OPFS/INDEXEDDB
// ============================================================================

struct ActiveWasmSyncState {
    channel_id: String,
    sync_key: SyncChannelKey,
    /// Hash del secreto de revocación recibido en la aprobación.
    revoke_token_hash_b64: String,
    /// Contador del último delta creado por este navegador.
    sent_counter: u64,
    /// Contador del último delta del móvil aceptado.
    accepted_counter: u64,
}

/// Sesión que espera la aprobación del móvil. Solo hay una: abrir otra, de cualquiera de las dos
/// vías, destruye la anterior.
enum PendingWebSession {
    Qr(Box<QrWebEphemeralSession>),
    TypedCode(Box<TypedCodeWebSession>),
}

impl PendingWebSession {
    fn complete_handshake(&self, sealed: &[u8]) -> Result<VerifiedWebSyncChannel, CryptoError> {
        match self {
            Self::Qr(session) => session.complete_handshake(sealed),
            Self::TypedCode(session) => session.complete_handshake(sealed),
        }
    }
}

static PENDING_QR_SESSION: Mutex<Option<PendingWebSession>> = Mutex::new(None);
/// Código escrito a medio preparar: falta el identificador que asigna el servidor.
static STARTING_TYPED_CODE: Mutex<Option<TypedCodeWebSetup>> = Mutex::new(None);
static ACTIVE_SYNC_SESSION: Mutex<Option<ActiveWasmSyncState>> = Mutex::new(None);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WasmQrSessionStarted {
    pub session_id: String,
    pub qr_uri: String,
    pub qr_svg: String,
    pub qr_view_box_size: i32,
    pub qr_path_d: String,
    pub xwing_pubkey_b64: String,
    pub pk_hash_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WasmTypedCodeStarted {
    pub xwing_pubkey_b64: String,
    /// Identifica esta preparación al llamar a [`show_typed_code_core`].
    pub pk_hash_b64: String,
}

/// Código para mostrar en pantalla. `groups` y `spoken` contienen el secreto: no se envían ni se
/// registran.
#[derive(Clone, Serialize, Deserialize)]
pub struct WasmTypedCodeReady {
    pub groups: Vec<String>,
    /// El código separado carácter a carácter, para el lector de pantalla.
    pub spoken: String,
    /// Lo único de esta respuesta que se envía al servidor.
    pub approval_token_hash_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WasmQrSessionPaired {
    pub channel_id: String,
    pub device_label: String,
}

/// Lo que se guarda en el navegador. No está protegido frente a quien pueda leer el perfil del
/// navegador (la clave se guarda a su lado), así que no incluye nada de la vinculación con el móvil.
#[derive(Serialize, Deserialize)]
struct PersistedDeviceVault {
    recipes_json: String,
    /// Solo para leer bóvedas anteriores, que guardaban la clave del canal. No se vuelve a escribir
    /// ni se usa para restaurar la vinculación.
    #[serde(default, skip_serializing)]
    sync_key_b64: Option<String>,
    /// Enlaces enviados al servidor, para poder anularlos después de recargar la web.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    share_links: Vec<PersistedShareLink>,
}

#[derive(Serialize, Deserialize)]
struct PersistedShareLink {
    view: PersistedShareLinkView,
    delete_secret: String,
}

/// Los mismos campos que `ShareLinkView` de la interfaz.
#[derive(Serialize, Deserialize)]
struct PersistedShareLinkView {
    share_id: String,
    share_url: String,
    label: String,
    recipe_ids: Vec<String>,
    recipe_count: u32,
    public_hint_title: Option<String>,
    created_at_unix: u64,
    expires_at_unix: u64,
    can_revoke: bool,
}

/// Contenido de un delta que entrega la interfaz. El emisor y el contador los asigna este crate.
#[derive(Deserialize)]
struct SyncDeltaContent {
    exported_at_unix: i64,
    upserted_recipes: Vec<SharedRecipeBundle>,
    deleted_recipe_ids: Vec<String>,
}

/// Delta aceptado que se devuelve a la interfaz.
#[derive(Serialize)]
struct OpenedSyncDelta {
    #[serde(flatten)]
    delta: SyncDeltaPayloadV1,
    /// Deltas del móvil que faltan antes de este: puede haberse omitido un cambio.
    skipped: u64,
}

/// Inicia en RAM del navegador una sesión QR efímera `X-Wing` (`1.216` B) y genera el SVG del QR compacto.
pub fn begin_qr_web_session_core(session_id: &str) -> Result<String, WasmWebError> {
    let eph = QrWebEphemeralSession::generate(session_id.to_string())?;
    let qr_uri = eph.qr_uri();
    let geom = encode_qr_svg_geometry(&qr_uri, 2)?;
    let qr_svg = render_qr_code_svg(&qr_uri, 2)?;
    let out = WasmQrSessionStarted {
        session_id: eph.session_id().to_string(),
        qr_uri,
        qr_svg,
        qr_view_box_size: geom.view_box_size,
        qr_path_d: geom.path_d,
        xwing_pubkey_b64: eph.public_key_b64(),
        pk_hash_b64: eph.public_key_hash_b64().to_string(),
    };
    if let Ok(mut slot) = PENDING_QR_SESSION.lock() {
        *slot = Some(PendingWebSession::Qr(Box::new(eph)));
    }
    // Un código escrito a medio preparar sustituiría a esta sesión al terminar.
    if let Ok(mut starting) = STARTING_TYPED_CODE.lock() {
        *starting = None;
    }
    Ok(serde_json::to_string(&out)?)
}

/// Conexión con código escrito, primer paso: genera las claves. El código no existe todavía, porque
/// empieza por el identificador que asigna el servidor.
pub fn begin_typed_code_session_core() -> Result<String, WasmWebError> {
    let setup = TypedCodeWebSetup::generate()?;
    let out = WasmTypedCodeStarted {
        xwing_pubkey_b64: setup.public_key_b64(),
        pk_hash_b64: setup.public_key_hash_b64(),
    };
    if let Ok(mut slot) = STARTING_TYPED_CODE.lock() {
        *slot = Some(setup);
    }
    Ok(serde_json::to_string(&out)?)
}

/// Segundo paso: forma el código con el identificador del servidor y deriva el secreto con
/// `Argon2id`. `pk_hash_b64` es el del primer paso: si entretanto se ha empezado otra preparación,
/// devuelve un error y no toca la nueva.
pub fn show_typed_code_core(pk_hash_b64: &str, code_id: &str) -> Result<String, WasmWebError> {
    let setup = STARTING_TYPED_CODE
        .lock()
        .ok()
        .and_then(|mut slot| slot.take_if(|setup| setup.public_key_hash_b64() == pk_hash_b64))
        .ok_or_else(|| {
            WasmWebError::Crypto(CryptoError::InvalidQrPairingUri(
                "no hay ningún código en preparación con esa clave".to_string(),
            ))
        })?;
    let session = setup.into_session(code_id)?;
    let out = WasmTypedCodeReady {
        groups: session.code().groups().to_vec(),
        spoken: session.code().spoken().to_string(),
        approval_token_hash_b64: session.approval_token_hash_b64(),
    };
    if let Ok(mut slot) = PENDING_QR_SESSION.lock() {
        *slot = Some(PendingWebSession::TypedCode(Box::new(session)));
    }
    Ok(serde_json::to_string(&out)?)
}

/// Completa el emparejamiento, sea por QR o con código escrito: decapsula `X-Wing`, descifra la
/// aprobación con la clave derivada del secreto (una aprobación creada sin haber leído el QR o el
/// código se rechaza) y verifica la firma híbrida `Ed25519 + ML-DSA-65`.
pub fn complete_qr_web_session_core(sealed_handshake: &[u8]) -> Result<String, WasmWebError> {
    let pending = PENDING_QR_SESSION
        .lock()
        .ok()
        .and_then(|mut s| s.take())
        .ok_or_else(|| {
            WasmWebError::Crypto(CryptoError::InvalidQrPairingUri(
                "no hay sesión QR efímera activa en RAM".to_string(),
            ))
        })?;

    let verified = pending.complete_handshake(sealed_handshake)?;
    let summary = WasmQrSessionPaired {
        channel_id: verified.channel_id.clone(),
        device_label: verified.device_label.clone(),
    };
    if let Ok(mut active) = ACTIVE_SYNC_SESSION.lock() {
        *active = Some(ActiveWasmSyncState {
            channel_id: verified.channel_id,
            sync_key: verified.sync_key,
            revoke_token_hash_b64: verified.revoke_token_hash_b64,
            sent_counter: 0,
            accepted_counter: 0,
        });
    }
    Ok(serde_json::to_string(&summary)?)
}

/// Cifra un delta diferencial con la clave `K_sync` activa en RAM de Wasm, como emisor `web` y con
/// el siguiente contador del canal.
pub fn seal_active_sync_delta_core(delta_json: &str) -> Result<Vec<u8>, WasmWebError> {
    let content: SyncDeltaContent = serde_json::from_str(delta_json)?;
    let mut guard = ACTIVE_SYNC_SESSION
        .lock()
        .map_err(|_| WasmWebError::Json("mutex de sesión bloqueado".to_string()))?;
    let active = guard
        .as_mut()
        .ok_or(WasmWebError::Crypto(CryptoError::AeadAuthenticationFailed))?;
    let delta = SyncDeltaPayloadV1 {
        sender: SyncSender::Web,
        sequence: active.sent_counter.saturating_add(1),
        exported_at_unix: content.exported_at_unix,
        upserted_recipes: content.upserted_recipes,
        deleted_recipe_ids: content.deleted_recipe_ids,
    };
    let sealed = seal_sync_delta(&active.channel_id, &active.sync_key, &delta)?;
    active.sent_counter = delta.sequence;
    Ok(sealed)
}

/// Descifra un delta del móvil recibido desde `/v1/sync/{channel_id}` usando `K_sync` en RAM de Wasm.
///
/// Devuelve error si el delta es del propio navegador o si su contador no es mayor que el último
/// aceptado. El campo `skipped` del resultado indica cuántos deltas faltan antes de este.
pub fn open_active_sync_delta_core(opaque_blob: &[u8]) -> Result<String, WasmWebError> {
    let mut guard = ACTIVE_SYNC_SESSION
        .lock()
        .map_err(|_| WasmWebError::Json("mutex de sesión bloqueado".to_string()))?;
    let active = guard
        .as_mut()
        .ok_or(WasmWebError::Crypto(CryptoError::AeadAuthenticationFailed))?;
    let accepted = accept_sync_delta(
        &active.channel_id,
        &active.sync_key,
        SyncSender::Web,
        &mut active.accepted_counter,
        opaque_blob,
    )?;
    Ok(serde_json::to_string(&OpenedSyncDelta {
        delta: accepted.payload,
        skipped: accepted.skipped,
    })?)
}

/// Token de canal de la vinculación activa, para la cabecera `X-Sync-Token` de las peticiones a
/// `/v1/sync/{channel_id}`. Se deriva aquí de `K_sync`; la clave no sale de Wasm.
pub fn active_sync_channel_token_core() -> Result<String, WasmWebError> {
    let guard = ACTIVE_SYNC_SESSION
        .lock()
        .map_err(|_| WasmWebError::Json("mutex de sesión bloqueado".to_string()))?;
    let active = guard
        .as_ref()
        .ok_or(WasmWebError::Crypto(CryptoError::AeadAuthenticationFailed))?;
    Ok(active
        .sync_key
        .channel_token_b64(&active.channel_id)
        .to_string())
}

/// Comprueba que `revoke_secret_b64`, recibido en una respuesta `410` del servidor, es el secreto
/// con el que el móvil revoca esta vinculación: su `BLAKE3` tiene que coincidir con el hash que
/// llegó cifrado en la aprobación. El servidor no conoce ese secreto hasta que el móvil revoca,
/// así que no puede fabricar la prueba.
///
/// Devuelve `false` si no hay vinculación activa.
pub fn verify_channel_revocation_core(revoke_secret_b64: &str) -> bool {
    let Ok(guard) = ACTIVE_SYNC_SESSION.lock() else {
        return false;
    };
    guard.as_ref().is_some_and(|active| {
        recetario_crypto::verify_revoke_secret(
            revoke_secret_b64.trim(),
            &active.revoke_token_hash_b64,
        )
    })
}

/// Prepara lo que el modo «Guardar mis recetas aquí» escribe en OPFS / IndexedDB.
///
/// El resultado va envuelto con una clave derivada de `device_token`, que el navegador guarda junto
/// a la bóveda: sirve para detectar un archivo dañado, no para impedir que otra persona lo lea.
pub fn seal_device_vault_core(
    device_token: &str,
    recipes_json: &str,
    share_links_json: &str,
) -> Result<Vec<u8>, WasmWebError> {
    let vault = PersistedDeviceVault {
        recipes_json: recipes_json.to_string(),
        sync_key_b64: None,
        share_links: serde_json::from_str(share_links_json)?,
    };
    let plain = serde_json::to_vec(&vault)?;
    Ok(seal_direct_share_with_key(
        &plain,
        &device_vault_key(device_token),
    )?)
}

/// Abre lo guardado al volver a la web. No restaura la vinculación con el móvil.
///
/// `needs_rewrite` es `true` si la bóveda es anterior y todavía contiene la clave del canal: hay
/// que volver a guardarla para borrar la clave del navegador.
pub fn open_device_vault_core(
    device_token: &str,
    encrypted_vault: &[u8],
) -> Result<String, WasmWebError> {
    let plain = open_direct_share(encrypted_vault, &device_vault_key(device_token))?;
    let vault: PersistedDeviceVault = serde_json::from_slice(&plain)?;
    Ok(serde_json::to_string(&serde_json::json!({
        "recipes_json": vault.recipes_json,
        "share_links": vault.share_links,
        "needs_rewrite": vault.sync_key_b64.is_some()
    }))?)
}

fn device_vault_key(device_token: &str) -> ShareSymmetricKey {
    ShareSymmetricKey::from_bytes(blake3_256(
        format!("cocinametu-opfs-vault-v1:{device_token}").as_bytes(),
    ))
}

/// Destruye explícitamente cualquier clave efímera `X-Wing` y `K_sync` en RAM (`zeroize` inmediato).
pub fn destroy_web_session_core() {
    if let Ok(mut pending) = PENDING_QR_SESSION.lock() {
        *pending = None;
    }
    if let Ok(mut starting) = STARTING_TYPED_CODE.lock() {
        *starting = None;
    }
    if let Ok(mut active) = ACTIVE_SYNC_SESSION.lock() {
        *active = None;
    }
}

// ============================================================================
// BINDINGS WASM-BINDGEN PARA EJECUCIÓN 100 % LOCAL EN EL NAVEGADOR (PWA)
// ============================================================================

#[wasm_bindgen]
pub fn wasm_seal_shared_recipe(bundle_json: &str) -> Result<String, JsValue> {
    seal_shared_recipe_core(bundle_json).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_open_shared_recipe(
    opaque_blob: &[u8],
    fragment_key_b64: &str,
) -> Result<String, JsValue> {
    open_shared_recipe_core(opaque_blob, fragment_key_b64).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_generate_mailbox_invite(base_url: &str, box_id: &str) -> Result<String, JsValue> {
    generate_mailbox_invite_core(base_url, box_id).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_seal_recipe_for_mailbox(
    fetched_pubkey_bytes: &[u8],
    fragment_pk_hash_b64: &str,
    box_id: &str,
    recipe_json: &str,
) -> Result<Vec<u8>, JsValue> {
    seal_recipe_for_mailbox_core(
        fetched_pubkey_bytes,
        fragment_pk_hash_b64,
        box_id,
        recipe_json,
    )
    .map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_verify_hybrid_signature(
    verifying_key_json: &str,
    message: &[u8],
    signature_json: &str,
) -> Result<bool, JsValue> {
    verify_hybrid_signature_core(verifying_key_json, message, signature_json)
        .map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_validate_recipe_json(recipe_json: &str) -> Result<String, JsValue> {
    validate_recipe_json_core(recipe_json).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_build_recipe_card_json(doc_json: &str, catalog_json: &str) -> Result<String, JsValue> {
    build_recipe_card_json_core(doc_json, catalog_json).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_set_family_rating(card_json: &str, rating: Option<u8>) -> Result<String, JsValue> {
    set_family_rating_core(card_json, rating).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_increment_times_cooked(card_json: &str) -> Result<String, JsValue> {
    increment_times_cooked_core(card_json).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_scale_recipe_json(recipe_json: &str, target_servings: u8) -> Result<String, JsValue> {
    scale_recipe_json_core(recipe_json, target_servings).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_parse_ocr_recipe(raw_ocr_text: &str, catalog_json: &str) -> Result<String, JsValue> {
    parse_ocr_recipe_json_core(raw_ocr_text, catalog_json).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_parse_capture_draft(raw_ocr_text: &str, catalog_json: &str) -> Result<String, JsValue> {
    parse_capture_draft_core(raw_ocr_text, catalog_json).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_parse_html_draft(raw_html: &str, catalog_json: &str) -> Result<String, JsValue> {
    parse_html_draft_core(raw_html, catalog_json).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_import_recipe_from_html(raw_html: &str, catalog_json: &str) -> Result<String, JsValue> {
    import_recipe_from_html_core(raw_html, catalog_json).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_build_written_recipe(
    fields_json: &str,
    previous_json: &str,
    catalog_json: &str,
) -> Result<String, JsValue> {
    build_written_recipe_json_core(fields_json, previous_json, catalog_json)
        .map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_review_recipe(fields_json: &str, catalog_json: &str) -> Result<String, JsValue> {
    review_recipe_json_core(fields_json, catalog_json).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_apply_suggestions(fields_json: &str, accepted_json: &str) -> Result<String, JsValue> {
    apply_suggestions_json_core(fields_json, accepted_json).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_written_recipe_fields(recipe_json: &str) -> Result<String, JsValue> {
    written_recipe_fields_json_core(recipe_json).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_analyze_nutrition(recipe_json: &str, catalog_json: &str) -> Result<String, JsValue> {
    analyze_nutrition_json_core(recipe_json, catalog_json).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_suggest_variants(
    recipe_json: &str,
    goal_str: &str,
    catalog_json: &str,
    substitutions_json: &str,
) -> Result<String, JsValue> {
    suggest_variants_json_core(recipe_json, goal_str, catalog_json, substitutions_json)
        .map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_build_variant_recipe(
    base_recipe_json: &str,
    goal_str: &str,
    suggestions_json: &str,
    catalog_json: &str,
) -> Result<String, JsValue> {
    build_variant_recipe_json_core(base_recipe_json, goal_str, suggestions_json, catalog_json)
        .map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_decode_base64url(encoded: &str) -> Result<Vec<u8>, JsValue> {
    decode_base64url_core(encoded).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_search_recipes_json(
    recipes_json: &str,
    raw_query: &str,
    catalog_json: &str,
) -> Result<String, JsValue> {
    search_recipes_json_core(recipes_json, raw_query, catalog_json).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_compute_book_metrics(
    recipe_count: u32,
    paper_ppi: u16,
    binding_type: &str,
) -> Result<String, JsValue> {
    compute_book_metrics_core(recipe_count, paper_ppi, binding_type).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_render_qr_svg(payload: &str) -> Result<String, JsValue> {
    render_qr_code_svg(payload, 2)
        .map_err(WasmWebError::Crypto)
        .map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_begin_qr_web_session(session_id: &str) -> Result<String, JsValue> {
    begin_qr_web_session_core(session_id).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_begin_typed_code_session() -> Result<String, JsValue> {
    begin_typed_code_session_core().map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_show_typed_code(pk_hash_b64: &str, code_id: &str) -> Result<String, JsValue> {
    show_typed_code_core(pk_hash_b64, code_id).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_complete_qr_web_session(sealed_handshake: &[u8]) -> Result<String, JsValue> {
    complete_qr_web_session_core(sealed_handshake).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_seal_active_sync_delta(delta_json: &str) -> Result<Vec<u8>, JsValue> {
    seal_active_sync_delta_core(delta_json).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_active_sync_channel_token() -> Result<String, JsValue> {
    active_sync_channel_token_core().map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_verify_channel_revocation(revoke_secret_b64: &str) -> bool {
    verify_channel_revocation_core(revoke_secret_b64)
}

#[wasm_bindgen]
pub fn wasm_open_active_sync_delta(opaque_blob: &[u8]) -> Result<String, JsValue> {
    match open_active_sync_delta_core(opaque_blob) {
        // Un delta propio o repetido no es un fallo de la sincronización: se devuelve sin cambios
        // para que la interfaz avance el cursor y siga con el resto.
        Err(WasmWebError::Crypto(
            CryptoError::SyncDeltaOwnSender | CryptoError::SyncDeltaReplayed { .. },
        )) => Ok(r#"{"rejected":true,"upserted_recipes":[],"deleted_recipe_ids":[]}"#.to_string()),
        other => other.map_err(|e| to_js_error(&e)),
    }
}

#[wasm_bindgen]
pub fn wasm_seal_device_vault(
    device_token: &str,
    recipes_json: &str,
    share_links_json: &str,
) -> Result<Vec<u8>, JsValue> {
    seal_device_vault_core(device_token, recipes_json, share_links_json)
        .map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_open_device_vault(
    device_token: &str,
    encrypted_vault: &[u8],
) -> Result<String, JsValue> {
    open_device_vault_core(device_token, encrypted_vault).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_destroy_web_session() {
    destroy_web_session_core();
}

#[cfg(test)]
mod tests {
    use super::*;
    use recetario_domain::{
        new_uuid_v7, Difficulty, DishCategory, FlavorProfile, IngredientItem, RecipeDocV1,
        ScalingMode, StepItem,
    };
    use seed_builder::default_food_catalog;

    fn receta(titulo: &str, ingredientes: &[&str]) -> RecipeDocV1 {
        RecipeDocV1 {
            schema_version: 1,
            id: new_uuid_v7(),
            title: titulo.to_string(),
            author_note: None,
            servings_base: 4,
            prep_minutes: 10,
            cook_minutes: 20,
            difficulty: Difficulty::Easy,
            category: DishCategory::Main,
            flavors: FlavorProfile::default(),
            ingredients: ingredientes
                .iter()
                .map(|texto| IngredientItem {
                    id: new_uuid_v7(),
                    display_text: (*texto).to_string(),
                    canonical_food_id: None,
                    quantity_value: None,
                    quantity_unit: None,
                    normalized_grams: None,
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                })
                .collect(),
            steps: vec![StepItem {
                step_number: 1,
                instruction: "Mezclar todo.".to_string(),
                timer_seconds: None,
                temperature_celsius: None,
            }],
        }
    }

    fn buscar_web(docs: &[RecipeDocV1], consulta: &str) -> Vec<String> {
        let catalog_json = serde_json::to_string(&default_food_catalog()).expect("catalog json");
        let salida: serde_json::Value = serde_json::from_str(
            &search_recipes_json_core(
                &serde_json::to_string(docs).expect("json"),
                consulta,
                &catalog_json,
            )
            .expect("búsqueda"),
        )
        .expect("salida");
        let ids: Vec<&str> = salida["matched_ids"]
            .as_array()
            .expect("ids")
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        docs.iter()
            .filter(|d| ids.contains(&d.id.as_str()))
            .map(|d| d.title.clone())
            .collect()
    }

    #[test]
    fn web_search_gluten_free_filter_uses_allergens() {
        let docs = vec![
            receta(
                "Tortilla española",
                &["4 huevos", "500 g de patatas", "1 cebolla"],
            ),
            receta(
                "Macarrones con tomate",
                &["300 g de macarrones", "400 g de tomate triturado"],
            ),
            receta(
                "Bizcocho de yogur",
                &["200 g de harina", "3 huevos", "1 yogur"],
            ),
        ];
        assert_eq!(
            buscar_web(&docs, "sin gluten"),
            vec!["Tortilla española".to_string()]
        );
    }

    #[test]
    fn web_search_sweet_paprika_is_not_a_dessert_filter() {
        let docs = vec![receta(
            "Pollo al pimentón dulce",
            &["1 pollo", "1 cucharadita de pimentón dulce"],
        )];
        assert_eq!(
            buscar_web(&docs, "pimenton dulce"),
            vec!["Pollo al pimentón dulce".to_string()]
        );
    }

    #[test]
    fn web_search_shares_sin_word_boundary_and_category_filters() {
        let mut flan = receta(
            "Flan casero",
            &["500 ml de leche", "4 huevos", "100 g de azúcar"],
        );
        flan.category = DishCategory::Dessert;
        let docs = vec![
            flan,
            receta("Ensalada de tomate", &["2 tomates", "1 cebolla"]),
            receta(
                "Lentejas estofadas",
                &["300 g de lentejas", "1 pizca de sal"],
            ),
        ];
        assert_eq!(
            buscar_web(&docs, "postre sin gluten"),
            vec!["Flan casero".to_string()]
        );
        assert_eq!(
            buscar_web(&docs, "ensalada sin sal"),
            vec!["Ensalada de tomate".to_string()]
        );
    }

    #[test]
    fn written_recipe_preserves_titles_and_servings_verbatim() {
        let catalog_json = serde_json::to_string(&default_food_catalog()).expect("catalog json");
        let cases = [
            ("Lentejas estofadas de mamá", 4_u8),
            ("Bizcocho de yogur", 6),
            ("Pollo al ajillo", 4),
            ("Tarta 3 chocolates", 8),
            ("Cocido", 4),
            ("Sopa de ajo", 2),
            ("La receta secreta", 4),
            ("Lentejas (receta de mi madre)", 5),
            ("Arroz para 2 (versión rápida)", 2),
            ("Flan", 3),
            ("Pan 5 minutos", 1),
            ("Tortilla (sin cebolla)", 6),
        ];

        for (title, servings) in cases {
            let fields = WrittenRecipe {
                title: title.to_string(),
                servings,
                ingredients: "300 g de lentejas\n2 zanahorias".to_string(),
                steps: "Cocer 40 minutos a fuego suave.".to_string(),
                note: "Nota familiar".to_string(),
            };
            let fields_json = serde_json::to_string(&fields).expect("fields json");
            let doc_json =
                build_written_recipe_json_core(&fields_json, "", &catalog_json).expect("build");
            let doc: RecipeDocV1 = serde_json::from_str(&doc_json).expect("doc json");
            assert_eq!(doc.title, title, "título truncado o reinterpretado");
            assert_eq!(doc.servings_base, servings);
            assert_eq!(doc.author_note.as_deref(), Some("Nota familiar"));
            assert_eq!(doc.ingredients.len(), 2);
            assert_eq!(doc.steps.len(), 1);
        }
    }

    #[test]
    fn build_recipe_card_uses_saturating_minutes_real_dietary_flags_and_no_rating() {
        let catalog_json = serde_json::to_string(&default_food_catalog()).expect("catalog json");

        let mut doc = RecipeDocV1 {
            schema_version: 1,
            id: new_uuid_v7(),
            title: "Patatas con aceite".to_string(),
            author_note: None,
            servings_base: 4,
            prep_minutes: 65_000,
            cook_minutes: 535,
            difficulty: Difficulty::Easy,
            category: DishCategory::Main,
            flavors: FlavorProfile::default(),
            ingredients: vec![
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "400 g de patata".to_string(),
                    canonical_food_id: Some("patata".to_string()),
                    quantity_value: Some(400.0),
                    quantity_unit: Some("g".to_string()),
                    normalized_grams: Some(400.0),
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                },
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "30 ml de aceite de oliva".to_string(),
                    canonical_food_id: Some("aceite_oliva".to_string()),
                    quantity_value: Some(30.0),
                    quantity_unit: Some("ml".to_string()),
                    normalized_grams: Some(27.0),
                    scaling_mode: ScalingMode::Linear,
                    optional: false,
                },
            ],
            steps: vec![StepItem {
                step_number: 1,
                instruction: "Cocer y aliñar.".to_string(),
                timer_seconds: None,
                temperature_celsius: None,
            }],
        };

        let doc_json = serde_json::to_string(&doc).expect("doc json");
        let card: sharing::WasmRecipeCard = serde_json::from_str(
            &build_recipe_card_json_core(&doc_json, &catalog_json).expect("card"),
        )
        .expect("card json");

        assert_eq!(card.slug, "patatas-con-aceite");
        assert_eq!(card.total_minutes, u16::MAX);
        assert_eq!(card.times_cooked, 0);
        assert_eq!(card.family_rating, None);
        assert_eq!(card.cover_data_url, None);
        assert!(card.dietary_flags.contains(&"gluten_free".to_string()));
        assert!(card.dietary_flags.contains(&"lactose_free".to_string()));
        assert!(card.dietary_flags.contains(&"egg_free".to_string()));

        // Si la suma supera `u16::MAX`, la validación en Rust lo rechaza sin desbordamiento.
        let mut overflow_doc = doc.clone();
        overflow_doc.cook_minutes = 600;
        let overflow_json = serde_json::to_string(&overflow_doc).expect("overflow json");
        assert!(matches!(
            build_recipe_card_json_core(&overflow_json, &catalog_json),
            Err(WasmWebError::Domain(
                recetario_domain::DomainError::TotalMinutesOutOfRange { .. }
            ))
        ));

        // Debe coincidir exactamente con las tarjetas que construye `sharing::share_pack_cards_core`.
        let pack = recetario_crypto::SharedPackView {
            bundle_title: None,
            shared_by: None,
            exported_at: 0,
            recipes: vec![recetario_crypto::SharedRecipeView {
                doc: doc.clone(),
                cover_data_url: None,
            }],
        };
        let shared_cards: sharing::WasmSharedPackCards = serde_json::from_str(
            &sharing::share_pack_cards_core(
                &serde_json::to_string(&pack).expect("pack json"),
                &catalog_json,
            )
            .expect("shared cards"),
        )
        .expect("shared cards json");
        assert_eq!(card.total_minutes, shared_cards.recipes[0].total_minutes);
        assert_eq!(card.dietary_flags, shared_cards.recipes[0].dietary_flags);
        assert_eq!(card.times_cooked, shared_cards.recipes[0].times_cooked);
        assert_eq!(card.family_rating, shared_cards.recipes[0].family_rating);

        // Si falta el título o la receta es inválida, se rechaza en Rust.
        doc.title.clear();
        let invalid_json = serde_json::to_string(&doc).expect("invalid json");
        assert!(build_recipe_card_json_core(&invalid_json, &catalog_json).is_err());
    }

    #[test]
    fn import_recipe_from_html_parses_json_ld_and_rejects_empty_html_and_urls() {
        let catalog_json = serde_json::to_string(&default_food_catalog()).expect("catalog json");
        let valid_html = r#"<!doctype html>
<html>
<head>
  <script type="application/ld+json">
    {
      "@context": "https://schema.org",
      "@type": "Recipe",
      "name": "Tortilla de patatas casera",
      "recipeYield": "4 raciones",
      "prepTime": "PT15M",
      "cookTime": "PT20M",
      "recipeIngredient": ["500 g de patata", "4 huevos", "1 cebolla"],
      "recipeInstructions": [
        {"@type": "HowToStep", "text": "Pochar las patatas con la cebolla 15 minutos."},
        {"@type": "HowToStep", "text": "Mezclar con los huevos batidos y cuajar 5 minutos."}
      ]
    }
  </script>
</head>
<body><h1>Tortilla</h1></body>
</html>"#;

        let doc_json =
            import_recipe_from_html_core(valid_html, &catalog_json).expect("valid json-ld");
        let doc: RecipeDocV1 = serde_json::from_str(&doc_json).expect("doc json");
        assert_eq!(doc.title, "Tortilla de patatas casera");
        assert_eq!(doc.servings_base, 4);
        assert_eq!(doc.ingredients.len(), 3);
        assert_eq!(doc.steps.len(), 2);

        let no_recipe_html = "<html><body><h1>Tortilla</h1><p>Sin receta JSON-LD</p></body></html>";
        assert!(matches!(
            import_recipe_from_html_core(no_recipe_html, &catalog_json),
            Err(WasmWebError::Importer(ImporterError::RecipeSchemaNotFound))
        ));

        for url in [
            "https://www.example.org/recetas/tortilla-de-patatas",
            "http://example.org/receta",
            "  HTTPS://example.com/paella  ",
        ] {
            let err = import_recipe_from_html_core(url, &catalog_json)
                .expect_err("la URL debe rechazarse con mensaje claro en web");
            assert_eq!(err, WasmWebError::WebUrlImportUnsupported);
            assert!(err.to_string().contains("HTML"));
            assert!(err.to_string().contains("app instalada"));
        }
    }

    #[test]
    fn gluten_free_variant_has_no_gluten() {
        use seed_builder::default_culinary_substitutions;

        let catalog_entries = default_food_catalog();
        let catalog_json = serde_json::to_string(&catalog_entries).expect("catalog json");
        let subs_json =
            serde_json::to_string(&default_culinary_substitutions()).expect("subs json");
        let catalog = FoodCatalogIndex::new(catalog_entries);

        let base = parse_ocr_recipe(
            "Macarrones con tomate\nIngredientes:\n- 300 g de macarrones\n- 400 g de tomate triturado\nPreparación:\n1. Cocer la pasta 10 minutos.",
            &catalog,
        )
        .expect("receta");
        let base_json = serde_json::to_string(&base).expect("base json");
        let suggestions_json =
            suggest_variants_json_core(&base_json, "gluten_free", &catalog_json, &subs_json)
                .expect("sugerencias");
        let json = build_variant_recipe_json_core(
            &base_json,
            "gluten_free",
            &suggestions_json,
            &catalog_json,
        )
        .expect("variante");
        let variante: RecipeDocV1 = serde_json::from_str(&json).expect("doc");
        assert_ne!(variante.id, base.id);
        let report = analyze_recipe_nutrition(&variante, &catalog).expect("análisis");
        assert!(
            !report.allergens.iter().any(|a| a == "gluten"),
            "título {:?}, alérgenos {:?}",
            variante.title,
            report.allergens
        );
    }

    #[test]
    fn vegan_lower_fat_boost_umami_and_reduce_sugar_variants_apply_substitutions() {
        use seed_builder::default_culinary_substitutions;

        let catalog_entries = default_food_catalog();
        let catalog_json = serde_json::to_string(&catalog_entries).expect("catalog json");
        let subs_json =
            serde_json::to_string(&default_culinary_substitutions()).expect("subs json");
        let catalog = FoodCatalogIndex::new(catalog_entries);

        // 1. Vegana válida (leche + huevos -> bebida vegetal + mezcla de harina de garbanzo)
        let natillas = parse_ocr_recipe(
            "Natillas caseras\nIngredientes:\n- 500 ml de leche entera\n- 3 huevos\n- 80 g de azúcar\nPreparación:\n1. Cocer 10 minutos.",
            &catalog,
        )
        .expect("natillas");
        let natillas_json = serde_json::to_string(&natillas).expect("json");
        let vegan_sugs =
            suggest_variants_json_core(&natillas_json, "vegan", &catalog_json, &subs_json)
                .expect("vegan sugs");
        let vegan_json =
            build_variant_recipe_json_core(&natillas_json, "vegan", &vegan_sugs, &catalog_json)
                .expect("vegan variant");
        let vegan_doc: RecipeDocV1 = serde_json::from_str(&vegan_json).expect("vegan doc");
        let vegan_report = analyze_recipe_nutrition(&vegan_doc, &catalog).expect("vegan report");
        assert!(!vegan_report
            .allergens
            .iter()
            .any(|a| a == "milk" || a == "egg"));

        // 2. Vegana incompatible (salmón sin sustitución) devuelve error
        let salmon = parse_ocr_recipe(
            "Salmón al horno\nIngredientes:\n- 300 g de salmón\nPreparación:\n1. Hornear 15 minutos.",
            &catalog,
        )
        .expect("salmon");
        let salmon_json = serde_json::to_string(&salmon).expect("json");
        assert!(
            build_variant_recipe_json_core(&salmon_json, "vegan", "[]", &catalog_json).is_err()
        );

        // 3. LowerFat reduce gramos de panceta al sustituir por jamón serrano (0.65)
        let pasta_panceta = parse_ocr_recipe(
            "Guiso con panceta\nIngredientes:\n- 100 g de panceta\n- 200 g de patata\nPreparación:\n1. Cocer 20 minutos.",
            &catalog,
        )
        .expect("panceta");
        let panceta_json = serde_json::to_string(&pasta_panceta).expect("json");
        let lf_sugs =
            suggest_variants_json_core(&panceta_json, "lower_fat", &catalog_json, &subs_json)
                .expect("lf sugs");
        let lf_json =
            build_variant_recipe_json_core(&panceta_json, "lower_fat", &lf_sugs, &catalog_json)
                .expect("lf variant");
        let lf_doc: RecipeDocV1 = serde_json::from_str(&lf_json).expect("lf doc");
        assert_eq!(
            lf_doc.ingredients[0].canonical_food_id.as_deref(),
            Some("jamon_serrano")
        );
        assert_eq!(lf_doc.ingredients[0].normalized_grams, Some(65.0));

        // 4. BoostUmami sustituye agua por caldo de verduras
        let sopa = parse_ocr_recipe(
            "Sopa sencilla\nIngredientes:\n- 500 ml de agua\n- 100 g de cebolla\nPreparación:\n1. Hervir 15 minutos.",
            &catalog,
        )
        .expect("sopa");
        let sopa_json = serde_json::to_string(&sopa).expect("json");
        let um_sugs =
            suggest_variants_json_core(&sopa_json, "boost_umami", &catalog_json, &subs_json)
                .expect("um sugs");
        let um_json =
            build_variant_recipe_json_core(&sopa_json, "boost_umami", &um_sugs, &catalog_json)
                .expect("um variant");
        let um_doc: RecipeDocV1 = serde_json::from_str(&um_json).expect("um doc");
        assert!(um_doc
            .ingredients
            .iter()
            .any(|i| i.canonical_food_id.as_deref() == Some("caldo_verduras")));

        // 5. ReduceSugar aplica ratio 0.65 al azúcar
        let rs_sugs =
            suggest_variants_json_core(&natillas_json, "reduce_sugar", &catalog_json, &subs_json)
                .expect("rs sugs");
        let rs_json =
            build_variant_recipe_json_core(&natillas_json, "reduce_sugar", &rs_sugs, &catalog_json)
                .expect("rs variant");
        let rs_doc: RecipeDocV1 = serde_json::from_str(&rs_json).expect("rs doc");
        let sugar = rs_doc
            .ingredients
            .iter()
            .find(|i| i.canonical_food_id.as_deref() == Some("azucar"))
            .expect("sugar");
        assert_eq!(sugar.normalized_grams, Some(52.0));
    }

    #[test]
    fn family_rating_and_times_cooked_update_card_and_validate_range() {
        let catalog_json = serde_json::to_string(&default_food_catalog()).expect("catalog json");
        let doc = receta("Lentejas", &["300 g de lentejas"]);
        let card_json =
            build_recipe_card_json_core(&serde_json::to_string(&doc).expect("doc"), &catalog_json)
                .expect("card");

        assert!(matches!(
            set_family_rating_core(&card_json, Some(0)),
            Err(WasmWebError::InvalidRating(0))
        ));
        assert!(matches!(
            set_family_rating_core(&card_json, Some(6)),
            Err(WasmWebError::InvalidRating(6))
        ));

        let rated_json = set_family_rating_core(&card_json, Some(5)).expect("rate 5");
        let cooked_json = increment_times_cooked_core(&rated_json).expect("cook 1");
        let cooked_twice_json = increment_times_cooked_core(&cooked_json).expect("cook 2");
        let final_card: sharing::WasmRecipeCard =
            serde_json::from_str(&cooked_twice_json).expect("card");
        assert_eq!(final_card.family_rating, Some(5));
        assert_eq!(final_card.times_cooked, 2);

        let cleared_json = set_family_rating_core(&cooked_twice_json, None).expect("clear rating");
        let cleared_card: sharing::WasmRecipeCard =
            serde_json::from_str(&cleared_json).expect("card");
        assert_eq!(cleared_card.family_rating, None);
        assert_eq!(cleared_card.times_cooked, 2);
    }

    #[test]
    fn parse_capture_and_html_drafts_return_nutrition_without_mutating_state() {
        let catalog_json = serde_json::to_string(&default_food_catalog()).expect("catalog json");
        let ocr_draft_json = parse_capture_draft_core(
            "Tortilla rápida (4 personas)\nIngredientes:\n- 4 huevos\n- 400 g de patatas\nPreparación:\n1. Cuajar 5 minutos.",
            &catalog_json,
        )
        .expect("parse capture draft");
        let ocr_draft: WasmParsedRecipeDraft =
            serde_json::from_str(&ocr_draft_json).expect("ocr draft");
        assert_eq!(ocr_draft.source_type, SourceType::OcrPhoto);
        assert_eq!(ocr_draft.extraction_engine, ExtractionEngine::RustHeuristic);
        assert!(ocr_draft.nutrition.kcal > 0.0);

        let html = r#"<html><head><script type="application/ld+json">
        {"@context":"https://schema.org","@type":"Recipe","name":"Ensalada verde",
         "recipeYield":"2","recipeIngredient":["200 g de tomate","30 ml de aceite de oliva"],
         "recipeInstructions":[{"@type":"HowToStep","text":"Aliñar."}]}
        </script></head><body></body></html>"#;
        let html_draft_json = parse_html_draft_core(html, &catalog_json).expect("parse html draft");
        let html_draft: WasmParsedRecipeDraft =
            serde_json::from_str(&html_draft_json).expect("html draft");
        assert_eq!(html_draft.source_type, SourceType::Url);
        assert_eq!(html_draft.extraction_engine, ExtractionEngine::SchemaOrg);
        assert_eq!(html_draft.doc.title, "Ensalada verde");
    }
}

#[cfg(test)]
mod sync_counter_tests {
    use super::*;

    const CHANNEL: &str = "ch-test";
    static SESSION_GUARD: Mutex<()> = Mutex::new(());

    fn start_session() -> (std::sync::MutexGuard<'static, ()>, SyncChannelKey) {
        let guard = SESSION_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        destroy_web_session_core();
        let key = SyncChannelKey::generate().expect("clave");
        *ACTIVE_SYNC_SESSION.lock().expect("sesión") = Some(ActiveWasmSyncState {
            channel_id: CHANNEL.to_string(),
            sync_key: key.clone(),
            revoke_token_hash_b64: String::new(),
            sent_counter: 0,
            accepted_counter: 0,
        });
        (guard, key)
    }

    fn blob(key: &SyncChannelKey, channel: &str, sender: SyncSender, sequence: u64) -> Vec<u8> {
        let delta = SyncDeltaPayloadV1 {
            sender,
            sequence,
            exported_at_unix: 1,
            upserted_recipes: Vec::new(),
            deleted_recipe_ids: vec!["r-1".to_string()],
        };
        seal_sync_delta(channel, key, &delta).expect("sellar")
    }

    fn skipped(json: &str) -> u64 {
        serde_json::from_str::<serde_json::Value>(json).expect("json")["skipped"]
            .as_u64()
            .expect("skipped")
    }

    fn is_replay(result: Result<String, WasmWebError>) -> bool {
        matches!(
            result,
            Err(WasmWebError::Crypto(CryptoError::SyncDeltaReplayed { .. }))
        )
    }

    #[test]
    fn open_active_sync_delta_rejects_replayed_delta() {
        let (_guard, key) = start_session();
        let first = blob(&key, CHANNEL, SyncSender::Mobile, 1);
        assert!(open_active_sync_delta_core(&first).is_ok());
        assert!(is_replay(open_active_sync_delta_core(&first)));
        destroy_web_session_core();
    }

    #[test]
    fn open_active_sync_delta_rejects_out_of_order_delta_and_reports_the_gap() {
        let (_guard, key) = start_session();
        let first = blob(&key, CHANNEL, SyncSender::Mobile, 1);
        let second = blob(&key, CHANNEL, SyncSender::Mobile, 2);
        let opened = open_active_sync_delta_core(&second).expect("segundo");
        assert_eq!(skipped(&opened), 1);
        assert!(is_replay(open_active_sync_delta_core(&first)));
        let third = blob(&key, CHANNEL, SyncSender::Mobile, 3);
        assert_eq!(
            skipped(&open_active_sync_delta_core(&third).expect("tercero")),
            0
        );
        destroy_web_session_core();
    }

    #[test]
    fn open_active_sync_delta_rejects_own_sender_and_other_channel() {
        let (_guard, key) = start_session();
        let own = seal_active_sync_delta_core(
            r#"{"exported_at_unix":1,"upserted_recipes":[],"deleted_recipe_ids":["r-1"]}"#,
        )
        .expect("sellar delta propio");
        assert!(matches!(
            open_active_sync_delta_core(&own),
            Err(WasmWebError::Crypto(CryptoError::SyncDeltaOwnSender))
        ));
        let other = blob(&key, "ch-otro", SyncSender::Mobile, 1);
        assert!(matches!(
            open_active_sync_delta_core(&other),
            Err(WasmWebError::Crypto(CryptoError::AeadAuthenticationFailed))
        ));
        destroy_web_session_core();
    }

    #[test]
    fn sequence_state_is_not_saved_in_vault() {
        let (_guard, key) = start_session();
        open_active_sync_delta_core(&blob(&key, CHANNEL, SyncSender::Mobile, 1))
            .expect("delta del móvil");
        let vault = seal_device_vault_core("tok", "[]", "[]").expect("sellar bóveda");
        let plain = open_direct_share(&vault, &device_vault_key("tok")).expect("leer bóveda");
        let stored: serde_json::Value = serde_json::from_slice(&plain).expect("JSON");
        assert_eq!(stored, serde_json::json!({ "recipes_json": "[]" }));

        destroy_web_session_core();
        open_device_vault_core("tok", &vault).expect("abrir bóveda");
        assert!(ACTIVE_SYNC_SESSION.lock().expect("sesión").is_none());
    }
}
