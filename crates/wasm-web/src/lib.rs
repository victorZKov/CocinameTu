#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

use recetario_crypto::{
    open_recipe_bundle, verify_and_seal_for_mailbox, CryptoError, HybridSignature,
    HybridVerifyingKey,
};
use recetario_domain::{DomainError, RecipeDocV1};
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

// ============================================================================
// NÚCLEO PURO (EJECUTABLE TANTO EN WASM32 COMO EN TESTS NATIVOS E2E)
// ============================================================================

/// Descifra en cliente un blob opaco descargado de `GET /v1/share/{id}` usando el `#fragment` (`#key`)
/// y devuelve el `SharedRecipeBundle` serializado en JSON tras validar el esquema `RecipeDocV1`.
pub fn open_shared_recipe_core(
    opaque_blob: &[u8],
    fragment_key_b64: &str,
) -> Result<String, WasmWebError> {
    let bundle = open_recipe_bundle(opaque_blob, fragment_key_b64)?;
    Ok(serde_json::to_string(&bundle)?)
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

// ============================================================================
// BINDINGS WASM-BINDGEN PARA EJECUCIÓN 100 % LOCAL EN EL NAVEGADOR (PWA)
// ============================================================================

#[wasm_bindgen]
pub fn wasm_open_shared_recipe(
    opaque_blob: &[u8],
    fragment_key_b64: &str,
) -> Result<String, JsValue> {
    open_shared_recipe_core(opaque_blob, fragment_key_b64).map_err(|e| to_js_error(&e))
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
