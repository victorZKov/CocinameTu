#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

use std::str::FromStr;

use recetario_crypto::{
    decode_base64url, encode_base64url, open_recipe_bundle, seal_recipe_bundle,
    verify_and_seal_for_mailbox, CryptoError, HybridSignature, HybridVerifyingKey, MailboxKeypair,
    SharedRecipeBundle,
};
use recetario_domain::{
    new_uuid_v7, normalize_search_text, CulinarySubstitution, DishCategory, DomainError,
    FoodCatalogEntry, RecipeDocV1, SubstitutionGoal,
};
use recetario_heuristic_nlp::{parse_ocr_recipe, HeuristicNlpError};
use recetario_nutrition::{
    analyze_recipe_nutrition, suggest_substitutions, FoodCatalogIndex, NutritionError,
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

    #[error("JSON inválido en frontera Wasm: {0}")]
    Json(String),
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

/// Ejecuta el escalado no lineal (`Linear`, `SublinearSpice`, `Leavening`, `FixedFrying`) en Rust/Wasm.
pub fn scale_recipe_json_core(
    recipe_json: &str,
    target_servings: u8,
) -> Result<String, WasmWebError> {
    let doc: RecipeDocV1 = serde_json::from_str(recipe_json)?;
    let scaled = doc.scale(target_servings)?;
    Ok(serde_json::to_string(&scaled)?)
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
    replacement_notes_json: &str,
) -> Result<String, WasmWebError> {
    let mut doc: RecipeDocV1 = serde_json::from_str(base_recipe_json)?;
    let goal = SubstitutionGoal::from_str(goal_str)?;
    let notes: Vec<String> = serde_json::from_str(replacement_notes_json)?;
    let suffix = match goal {
        SubstitutionGoal::LowerFat => "Versión Ligera",
        SubstitutionGoal::GlutenFree => "Sin Gluten",
        SubstitutionGoal::Vegan => "Versión Vegana",
        SubstitutionGoal::BoostUmami => "Toque Umami",
        SubstitutionGoal::ReduceSugar => "Bajo en Azúcar",
    };
    doc.id = new_uuid_v7();
    doc.title = format!("{} ({suffix})", doc.title);
    let joined = notes.join(" · ");
    doc.author_note = Some(match doc.author_note.take() {
        Some(prev) if !prev.trim().is_empty() => format!("{prev} | Variante: {joined}"),
        _ => format!("Variante familiar: {joined}"),
    });
    for ing in &mut doc.ingredients {
        ing.id = new_uuid_v7();
    }
    doc.validate()?;
    Ok(serde_json::to_string(&doc)?)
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

/// Filtra y puntúa recetas en lenguaje natural español dentro de Rust/Wasm (cero parsing en TypeScript).
pub fn search_recipes_json_core(
    recipes_json: &str,
    raw_query: &str,
) -> Result<String, WasmWebError> {
    let docs: Vec<RecipeDocV1> = serde_json::from_str(recipes_json)?;
    let norm_q = normalize_search_text(raw_query);

    let mut max_minutes: Option<u16> = None;
    let words: Vec<&str> = norm_q.split_whitespace().collect();
    for (idx, w) in words.iter().enumerate() {
        if (*w == "min" || *w == "minutos") && idx > 0 {
            if let Ok(m) = words[idx - 1].parse::<u16>() {
                if raw_query.contains('<')
                    || norm_q.contains("menos de")
                    || norm_q.contains("rapido")
                {
                    max_minutes = Some(m);
                }
            }
        }
    }

    let category =
        if norm_q.contains("cuchara") || norm_q.contains("sopa") || norm_q.contains("guiso") {
            Some(DishCategory::Soup)
        } else if norm_q.contains("postre") || norm_q.contains("dulce") {
            Some(DishCategory::Dessert)
        } else if norm_q.contains("entrante") || norm_q.contains("tapa") {
            Some(DishCategory::Starter)
        } else {
            None
        };

    let min_spicy = if norm_q.contains("picante") {
        Some(1)
    } else {
        None
    };
    let wants_gf = norm_q.contains("sin gluten");
    let mut dietary_flags = Vec::new();
    if wants_gf {
        dietary_flags.push("gluten_free".to_string());
    }

    let stop = [
        "menos", "minutos", "min", "con", "para", "sin", "gluten", "plato", "cuchara", "sopa",
        "guiso", "postres", "postre", "dulces", "dulce", "caseros", "casero", "toque", "picante",
        "rapido",
    ];
    let tokens: Vec<&str> = words
        .into_iter()
        .filter(|w| w.len() >= 3 && !stop.contains(w))
        .collect();

    let mut matched_ids = Vec::new();
    for doc in &docs {
        let total = doc.prep_minutes.saturating_add(doc.cook_minutes);
        if let Some(max_m) = max_minutes {
            if total > max_m {
                continue;
            }
        }
        if let Some(cat) = category {
            if doc.category != cat {
                continue;
            }
        }
        if let Some(sp) = min_spicy {
            if doc.flavors.spicy < sp {
                continue;
            }
        }
        let ing_joined = doc
            .ingredients
            .iter()
            .map(|i| i.display_text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let haystack = normalize_search_text(&format!(
            "{} {} {}",
            doc.title,
            doc.author_note.as_deref().unwrap_or(""),
            ing_joined
        ));
        if wants_gf && (haystack.contains("harina de trigo") || haystack.contains("pan")) {
            continue;
        }
        if !tokens.is_empty() && !tokens.iter().any(|t| haystack.contains(t)) {
            continue;
        }
        matched_ids.push(doc.id.clone());
    }

    let out = WasmSearchOutput {
        matched_ids,
        max_minutes,
        category,
        min_spicy,
        dietary_flags,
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
pub fn wasm_scale_recipe_json(recipe_json: &str, target_servings: u8) -> Result<String, JsValue> {
    scale_recipe_json_core(recipe_json, target_servings).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_parse_ocr_recipe(raw_ocr_text: &str, catalog_json: &str) -> Result<String, JsValue> {
    parse_ocr_recipe_json_core(raw_ocr_text, catalog_json).map_err(|e| to_js_error(&e))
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
    replacement_notes_json: &str,
) -> Result<String, JsValue> {
    build_variant_recipe_json_core(base_recipe_json, goal_str, replacement_notes_json)
        .map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_decode_base64url(encoded: &str) -> Result<Vec<u8>, JsValue> {
    decode_base64url_core(encoded).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_search_recipes_json(recipes_json: &str, raw_query: &str) -> Result<String, JsValue> {
    search_recipes_json_core(recipes_json, raw_query).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_compute_book_metrics(
    recipe_count: u32,
    paper_ppi: u16,
    binding_type: &str,
) -> Result<String, JsValue> {
    compute_book_metrics_core(recipe_count, paper_ppi, binding_type).map_err(|e| to_js_error(&e))
}
