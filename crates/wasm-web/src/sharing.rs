//! Compartir e importar recetas desde el navegador (Fase 7, `SHARING_SPEC.md`).
//!
//! Sigue el patrón del resto del crate: funciones `*_core` que reciben y devuelven JSON, ejecutables en
//! tests nativos, y envoltorios `#[wasm_bindgen]` al final del archivo. TypeScript guarda estado y hace
//! las llamadas HTTP; el cifrado, la compresión, la lectura del texto pegado y la comparación con el
//! recetario local se hacen aquí.

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use recetario_crypto::{
    decode_offline_recipe_qr, encode_base64url, encode_offline_recipe_qr, export_cocina_bundle,
    import_cocina_bundle, is_cocina_bundle_encrypted, open_share_bundle_v1, parse_share_link,
    seal_share_bundle_v1, Argon2BackupParams, CryptoError, SharedPackView, MAX_OFFLINE_QR_BYTES,
    OFFLINE_QR_PREFIX,
};
use recetario_domain::{
    detect_import_conflict, plan_import, sanitize_public_hint_title, slugify, ExistingRecipeRef,
    FoodCatalogEntry, ImportConflict, ImportPlan, ImportResolution, RecipeDocV1, ShareBundleV1,
};
use recetario_nutrition::{analyze_recipe_nutrition, FoodCatalogIndex};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

use crate::{to_js_error, WasmWebError};

/// Longitud máxima del nombre de archivo `.cocina` sin la extensión.
const MAX_COCINA_FILENAME_CHARS: usize = 60;

// ============================================================================
// TIPOS DE LA FRONTERA (1:1 CON `apps/ui-shared/src/types.ts`)
// ============================================================================

/// Petición para crear un enlace: el envío y si el servidor puede ver un título para la vista previa.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WasmShareLinkRequest {
    pub pack: SharedPackView,
    #[serde(default)]
    pub public_preview: bool,
}

/// Envío cifrado listo para subirse con `POST /v1/share`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WasmSealedShareLink {
    /// Contenido cifrado en `base64url`; el servidor no puede leerlo.
    pub opaque_blob_b64: String,
    /// Clave que va detrás de `#` en el enlace y nunca se envía al servidor.
    pub fragment_key_b64: String,
    /// Secreto para anular el enlace (`X-Delete-Secret`); se queda en el dispositivo.
    pub delete_secret_b64: String,
    /// Huella del secreto que se envía al servidor al subir el envío (`delete_hash`).
    pub delete_hash_b64: String,
    pub byte_length: usize,
    /// Título que el servidor verá en claro; solo existe si se pidió vista previa.
    pub public_hint_title: Option<String>,
    /// Texto para identificar el enlace en la lista de enlaces activos.
    pub label: String,
    pub recipe_ids: Vec<String>,
    pub recipe_count: usize,
}

/// Tarjeta de receta con la forma de `RecipeCardItem`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WasmRecipeCard {
    pub doc: RecipeDocV1,
    pub slug: String,
    pub total_minutes: u16,
    pub dietary_flags: Vec<String>,
    pub times_cooked: u32,
    pub family_rating: Option<u8>,
    pub cover_data_url: Option<String>,
    pub shared_by: Option<String>,
    pub variant_of_recipe_id: Option<String>,
}

/// Envío abierto, con una tarjeta por receta, para el visor público.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WasmSharedPackCards {
    pub bundle_title: Option<String>,
    pub shared_by: Option<String>,
    pub recipes: Vec<WasmRecipeCard>,
}

/// Archivo `.cocina` generado, con la forma de `CocinaFileExport`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WasmCocinaFileExport {
    pub filename: String,
    /// Siempre `None` en el navegador: el archivo se descarga, no se escribe en una ruta.
    pub saved_path: Option<String>,
    /// Contenido en base64 estándar para la descarga.
    pub bytes_b64: Option<String>,
    pub byte_length: usize,
    pub recipe_count: usize,
    pub password_protected: bool,
}

/// Resultado de abrir un archivo `.cocina`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum WasmCocinaImportOutcome {
    Ready { pack: SharedPackView },
    PassphraseRequired,
    WrongPassphrase,
}

/// Código QR con la receta completa, con la forma de `OfflineQrView`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WasmOfflineQrView {
    pub fits: bool,
    pub view_box_size: i32,
    pub path_d: String,
    pub byte_length: usize,
    pub max_bytes: usize,
}

/// Qué es el texto que el usuario ha pegado para importar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WasmImportText {
    /// Contenido de un QR `COCINA1:`: la receta ya está decodificada.
    OfflineQr { pack: SharedPackView },
    /// Enlace `…/s/{id}#{clave}`: falta descargar el envío de `origin`.
    ShareLink {
        origin: String,
        share_id: String,
        fragment_key: String,
    },
}

/// Receta del recetario local contra la que se compara una receta entrante.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WasmLocalRecipe {
    pub doc: RecipeDocV1,
    #[serde(default)]
    pub variant_of_recipe_id: Option<String>,
}

/// Receta de un envío comparada con el recetario local.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WasmImportPreviewRecipe {
    pub index: usize,
    pub card: WasmRecipeCard,
    pub conflict: ImportConflict,
}

/// Vista previa de una importación; TypeScript le añade el `import_token`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WasmImportPreview {
    pub bundle_title: Option<String>,
    pub shared_by: Option<String>,
    pub recipes: Vec<WasmImportPreviewRecipe>,
}

/// Opción elegida para una receta (`ImportChoice` en TypeScript).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WasmImportChoice {
    Save,
    SaveAsFamilyVariant,
    UpdateExisting,
    Skip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WasmImportDecision {
    pub index: usize,
    pub choice: WasmImportChoice,
}

/// Escritura que TypeScript aplica sobre su lista de recetas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WasmImportWriteAction {
    /// Añadir `card` como receta nueva.
    Add,
    /// Sustituir la receta `replaces_recipe_id` por `card`, conservando valoración, veces cocinada
    /// y, si `card` no trae foto, la foto local.
    Replace,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WasmImportWrite {
    pub action: WasmImportWriteAction,
    pub replaces_recipe_id: Option<String>,
    pub card: WasmRecipeCard,
}

/// Resultado de aplicar las decisiones: escrituras en orden y recuentos de `ImportResult`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WasmImportApplied {
    pub writes: Vec<WasmImportWrite>,
    pub saved_new: u32,
    pub saved_as_variant: u32,
    pub updated: u32,
    pub already_present: u32,
    pub skipped: u32,
}

// ============================================================================
// AYUDAS INTERNAS
// ============================================================================

pub(crate) fn catalog_index(catalog_json: &str) -> Result<FoodCatalogIndex, WasmWebError> {
    let entries: Vec<FoodCatalogEntry> = serde_json::from_str(catalog_json)?;
    Ok(FoodCatalogIndex::new(entries))
}

pub(crate) fn build_card(
    doc: &RecipeDocV1,
    cover_data_url: Option<String>,
    shared_by: Option<String>,
    variant_of_recipe_id: Option<String>,
    catalog: &FoodCatalogIndex,
) -> Result<WasmRecipeCard, WasmWebError> {
    let report = analyze_recipe_nutrition(doc, catalog)?;
    Ok(WasmRecipeCard {
        doc: doc.clone(),
        slug: doc.slug(),
        total_minutes: doc.prep_minutes.saturating_add(doc.cook_minutes),
        dietary_flags: report.dietary_flags,
        times_cooked: 0,
        family_rating: None,
        cover_data_url,
        shared_by,
        variant_of_recipe_id,
    })
}

/// Texto para identificar un envío: su nombre, el título de su única receta o el recuento.
fn pack_label(bundle: &ShareBundleV1) -> String {
    match (&bundle.bundle_title, bundle.recipes.as_slice()) {
        (Some(title), _) => title.clone(),
        (None, [only]) => only.doc.title.trim().to_string(),
        (None, many) => format!("{} recetas", many.len()),
    }
}

/// Nombre de archivo `.cocina`: solo letras ASCII, cifras y guiones.
fn cocina_filename(bundle: &ShareBundleV1) -> String {
    let base = match (&bundle.bundle_title, bundle.recipes.as_slice()) {
        (Some(title), _) => slugify(title),
        (None, [only]) => only.doc.slug(),
        (None, _) => "recetas-familiares".to_string(),
    };
    let short: String = base.chars().take(MAX_COCINA_FILENAME_CHARS).collect();
    format!("{}.cocina", short.trim_end_matches('-'))
}

fn local_refs(local: &[WasmLocalRecipe]) -> Vec<ExistingRecipeRef<'_>> {
    local
        .iter()
        .map(|recipe| ExistingRecipeRef {
            doc: &recipe.doc,
            variant_of_recipe_id: recipe.variant_of_recipe_id.as_deref(),
        })
        .collect()
}

// ============================================================================
// NÚCLEO PURO (EJECUTABLE TANTO EN WASM32 COMO EN TESTS NATIVOS)
// ============================================================================

/// Cifra un envío de `1..N` recetas para subirlo como enlace.
///
/// El título para la vista previa del chat solo se calcula si `public_preview` es `true`; en caso
/// contrario el servidor no recibe ningún dato legible.
pub fn seal_share_link_core(request_json: &str) -> Result<String, WasmWebError> {
    let request: WasmShareLinkRequest = serde_json::from_str(request_json)?;
    let bundle = request.pack.into_bundle()?;

    let public_hint_title = if request.public_preview {
        let suggested: String = bundle
            .suggested_public_hint_title()
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        sanitize_public_hint_title(Some(&suggested))?
    } else {
        None
    };

    let sealed = seal_share_bundle_v1(&bundle)?;
    let out = WasmSealedShareLink {
        byte_length: sealed.opaque_blob.len(),
        opaque_blob_b64: encode_base64url(&sealed.opaque_blob),
        fragment_key_b64: sealed.fragment_key_b64.clone(),
        delete_secret_b64: sealed.delete_secret_b64.to_string(),
        delete_hash_b64: sealed.delete_token_hash_b64.clone(),
        public_hint_title,
        label: pack_label(&bundle),
        recipe_ids: bundle.recipes.iter().map(|r| r.doc.id.clone()).collect(),
        recipe_count: bundle.recipes.len(),
    };
    Ok(serde_json::to_string(&out)?)
}

/// Descifra un envío descargado de `GET /v1/share/{id}` con la clave del enlace.
pub fn open_share_link_core(
    opaque_blob: &[u8],
    fragment_key_b64: &str,
) -> Result<String, WasmWebError> {
    let bundle = open_share_bundle_v1(opaque_blob, fragment_key_b64)?;
    let pack = SharedPackView::from_bundle(&bundle);
    Ok(serde_json::to_string(&pack)?)
}

/// Convierte un envío abierto en tarjetas de receta para mostrarlo.
pub fn share_pack_cards_core(pack_json: &str, catalog_json: &str) -> Result<String, WasmWebError> {
    let pack: SharedPackView = serde_json::from_str(pack_json)?;
    let catalog = catalog_index(catalog_json)?;
    let mut recipes = Vec::with_capacity(pack.recipes.len());
    for recipe in &pack.recipes {
        recipes.push(build_card(
            &recipe.doc,
            recipe.cover_data_url.clone(),
            pack.shared_by.clone(),
            None,
            &catalog,
        )?);
    }
    let out = WasmSharedPackCards {
        bundle_title: pack.bundle_title,
        shared_by: pack.shared_by,
        recipes,
    };
    Ok(serde_json::to_string(&out)?)
}

/// Genera un archivo `.cocina` con los parámetros de derivación de clave indicados.
pub fn export_cocina_file_with_params_core(
    pack_json: &str,
    passphrase: Option<&str>,
    argon2_params: Argon2BackupParams,
) -> Result<String, WasmWebError> {
    let pack: SharedPackView = serde_json::from_str(pack_json)?;
    let bundle = pack.into_bundle()?;
    let bytes = export_cocina_bundle(&bundle, passphrase, argon2_params)?;
    let out = WasmCocinaFileExport {
        filename: cocina_filename(&bundle),
        saved_path: None,
        bytes_b64: Some(BASE64_STANDARD.encode(&bytes)),
        byte_length: bytes.len(),
        recipe_count: bundle.recipes.len(),
        password_protected: is_cocina_bundle_encrypted(&bytes),
    };
    Ok(serde_json::to_string(&out)?)
}

/// Genera un archivo `.cocina`; con contraseña, el archivo solo se abre con ella.
pub fn export_cocina_file_core(
    pack_json: &str,
    passphrase: Option<&str>,
) -> Result<String, WasmWebError> {
    export_cocina_file_with_params_core(pack_json, passphrase, Argon2BackupParams::default())
}

/// Abre un archivo `.cocina` recibido en base64 estándar.
///
/// Que falte la contraseña o que sea incorrecta no es un error: se devuelve como resultado para que
/// la interfaz la pida.
pub fn import_cocina_file_core(
    bytes_b64: &str,
    passphrase: Option<&str>,
) -> Result<String, WasmWebError> {
    let bytes = BASE64_STANDARD
        .decode(bytes_b64.trim())
        .map_err(|e| WasmWebError::InvalidImportRequest(e.to_string()))?;
    let outcome = match import_cocina_bundle(&bytes, passphrase) {
        Ok(bundle) => WasmCocinaImportOutcome::Ready {
            pack: SharedPackView::from_bundle(&bundle),
        },
        Err(CryptoError::CocinaPassphraseRequired) => WasmCocinaImportOutcome::PassphraseRequired,
        Err(CryptoError::AeadAuthenticationFailed) if is_cocina_bundle_encrypted(&bytes) => {
            WasmCocinaImportOutcome::WrongPassphrase
        }
        Err(other) => return Err(other.into()),
    };
    Ok(serde_json::to_string(&outcome)?)
}

/// Indica si un archivo `.cocina` está protegido con contraseña.
pub fn is_cocina_encrypted_core(bytes: &[u8]) -> bool {
    is_cocina_bundle_encrypted(bytes)
}

/// Genera el QR que contiene una receta completa. Si no cabe, devuelve `fits: false` en vez de fallar.
pub fn encode_offline_qr_core(
    recipe_json: &str,
    shared_by: Option<&str>,
) -> Result<String, WasmWebError> {
    let doc: RecipeDocV1 = serde_json::from_str(recipe_json)?;
    let view = match encode_offline_recipe_qr(&doc, shared_by) {
        Ok(encoded) => WasmOfflineQrView {
            fits: true,
            view_box_size: encoded.view_box_size,
            path_d: encoded.path_d,
            byte_length: encoded.byte_length,
            max_bytes: MAX_OFFLINE_QR_BYTES,
        },
        Err(CryptoError::OfflineQrTooLarge { actual, max_bytes }) => WasmOfflineQrView {
            fits: false,
            view_box_size: 0,
            path_d: String::new(),
            byte_length: actual,
            max_bytes,
        },
        Err(other) => return Err(other.into()),
    };
    Ok(serde_json::to_string(&view)?)
}

/// Decodifica el contenido de un QR `COCINA1:` hacia un envío de una receta.
pub fn decode_offline_qr_core(qr_text: &str) -> Result<String, WasmWebError> {
    let bundle = decode_offline_recipe_qr(qr_text)?;
    let pack = SharedPackView::from_bundle(&bundle);
    Ok(serde_json::to_string(&pack)?)
}

/// Decide qué es el texto pegado: el contenido de un QR o un enlace de receta.
///
/// Los enlaces se leen con `recetario_crypto::parse_share_link`, la misma función que usa la app
/// nativa, para que las dos acepten exactamente los mismos enlaces.
pub fn classify_import_text_core(text: &str) -> Result<String, WasmWebError> {
    let trimmed = text.trim();
    let classified = if trimmed.starts_with(OFFLINE_QR_PREFIX) {
        let bundle = decode_offline_recipe_qr(trimmed)?;
        WasmImportText::OfflineQr {
            pack: SharedPackView::from_bundle(&bundle),
        }
    } else if let Some(link) = parse_share_link(trimmed) {
        WasmImportText::ShareLink {
            origin: link.origin,
            share_id: link.share_id,
            fragment_key: link.fragment_key_b64,
        }
    } else {
        return Err(WasmWebError::UnrecognizedImportText);
    };
    Ok(serde_json::to_string(&classified)?)
}

/// Compara cada receta de un envío con el recetario local (`[{doc, variant_of_recipe_id}]`).
pub fn preview_import_core(
    pack_json: &str,
    existing_json: &str,
    catalog_json: &str,
) -> Result<String, WasmWebError> {
    let pack: SharedPackView = serde_json::from_str(pack_json)?;
    let local: Vec<WasmLocalRecipe> = serde_json::from_str(existing_json)?;
    let catalog = catalog_index(catalog_json)?;
    let refs = local_refs(&local);

    let mut recipes = Vec::with_capacity(pack.recipes.len());
    for (index, recipe) in pack.recipes.iter().enumerate() {
        recipe.doc.validate()?;
        recipes.push(WasmImportPreviewRecipe {
            index,
            conflict: detect_import_conflict(&recipe.doc, &refs),
            card: build_card(
                &recipe.doc,
                recipe.cover_data_url.clone(),
                pack.shared_by.clone(),
                None,
                &catalog,
            )?,
        });
    }

    let out = WasmImportPreview {
        bundle_title: pack.bundle_title,
        shared_by: pack.shared_by,
        recipes,
    };
    Ok(serde_json::to_string(&out)?)
}

/// Aplica las decisiones del usuario a un envío y devuelve las escrituras que hay que hacer.
///
/// Las recetas sin decisión no se importan. El conflicto se vuelve a calcular aquí, teniendo en cuenta
/// las recetas del mismo envío ya aceptadas, para que dos recetas iguales no se dupliquen. No se escribe
/// nada si alguna receta con cambios llega con la opción `save`: falta elegir cómo resolverla.
pub fn apply_import_core(
    pack_json: &str,
    decisions_json: &str,
    existing_json: &str,
    catalog_json: &str,
) -> Result<String, WasmWebError> {
    let pack: SharedPackView = serde_json::from_str(pack_json)?;
    let decisions: Vec<WasmImportDecision> = serde_json::from_str(decisions_json)?;
    let mut local: Vec<WasmLocalRecipe> = serde_json::from_str(existing_json)?;
    let catalog = catalog_index(catalog_json)?;

    let mut choices: Vec<Option<WasmImportChoice>> = vec![None; pack.recipes.len()];
    for decision in &decisions {
        let slot = choices.get_mut(decision.index).ok_or_else(|| {
            WasmWebError::InvalidImportRequest(format!(
                "el envío no tiene ninguna receta en la posición {}",
                decision.index
            ))
        })?;
        if slot.is_some() {
            return Err(WasmWebError::InvalidImportRequest(format!(
                "hay dos decisiones para la receta en la posición {}",
                decision.index
            )));
        }
        *slot = Some(decision.choice);
    }

    let mut applied = WasmImportApplied {
        writes: Vec::new(),
        saved_new: 0,
        saved_as_variant: 0,
        updated: 0,
        already_present: 0,
        skipped: 0,
    };

    for (recipe, choice) in pack.recipes.iter().zip(choices) {
        let resolution = match choice {
            None | Some(WasmImportChoice::Skip) => {
                applied.skipped += 1;
                continue;
            }
            Some(WasmImportChoice::Save) => None,
            Some(WasmImportChoice::SaveAsFamilyVariant) => {
                Some(ImportResolution::SaveAsFamilyVariant)
            }
            Some(WasmImportChoice::UpdateExisting) => Some(ImportResolution::UpdateExisting),
        };

        recipe.doc.validate()?;
        let conflict = detect_import_conflict(&recipe.doc, &local_refs(&local));

        match plan_import(&recipe.doc, &conflict, resolution) {
            ImportPlan::SaveNew { doc } => {
                let card = build_card(
                    &doc,
                    recipe.cover_data_url.clone(),
                    pack.shared_by.clone(),
                    None,
                    &catalog,
                )?;
                local.push(WasmLocalRecipe {
                    doc,
                    variant_of_recipe_id: None,
                });
                applied.writes.push(WasmImportWrite {
                    action: WasmImportWriteAction::Add,
                    replaces_recipe_id: None,
                    card,
                });
                applied.saved_new += 1;
            }
            ImportPlan::SaveAsVariant {
                doc,
                variant_of_recipe_id,
            } => {
                let card = build_card(
                    &doc,
                    recipe.cover_data_url.clone(),
                    pack.shared_by.clone(),
                    Some(variant_of_recipe_id.clone()),
                    &catalog,
                )?;
                local.push(WasmLocalRecipe {
                    doc,
                    variant_of_recipe_id: Some(variant_of_recipe_id),
                });
                applied.writes.push(WasmImportWrite {
                    action: WasmImportWriteAction::Add,
                    replaces_recipe_id: None,
                    card,
                });
                applied.saved_as_variant += 1;
            }
            ImportPlan::UpdateExisting {
                doc,
                existing_recipe_id,
            } => {
                let kept_variant_of = local
                    .iter()
                    .find(|r| r.doc.id == existing_recipe_id)
                    .and_then(|r| r.variant_of_recipe_id.clone());
                let card = build_card(
                    &doc,
                    recipe.cover_data_url.clone(),
                    pack.shared_by.clone(),
                    kept_variant_of,
                    &catalog,
                )?;
                if let Some(existing) = local.iter_mut().find(|r| r.doc.id == existing_recipe_id) {
                    existing.doc = doc;
                }
                applied.writes.push(WasmImportWrite {
                    action: WasmImportWriteAction::Replace,
                    replaces_recipe_id: Some(existing_recipe_id),
                    card,
                });
                applied.updated += 1;
            }
            ImportPlan::SkipIdentical { .. } => applied.already_present += 1,
            ImportPlan::Cancel => applied.skipped += 1,
            ImportPlan::NeedsResolution { existing_title, .. } => {
                return Err(WasmWebError::ImportConflictUnresolved { existing_title });
            }
        }
    }

    Ok(serde_json::to_string(&applied)?)
}

// ============================================================================
// BINDINGS WASM-BINDGEN
// ============================================================================

#[wasm_bindgen]
pub fn wasm_seal_share_link(request_json: &str) -> Result<String, JsValue> {
    seal_share_link_core(request_json).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_open_share_link(opaque_blob: &[u8], fragment_key_b64: &str) -> Result<String, JsValue> {
    open_share_link_core(opaque_blob, fragment_key_b64).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_share_pack_cards(pack_json: &str, catalog_json: &str) -> Result<String, JsValue> {
    share_pack_cards_core(pack_json, catalog_json).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_export_cocina_file(
    pack_json: &str,
    passphrase: Option<String>,
) -> Result<String, JsValue> {
    export_cocina_file_core(pack_json, passphrase.as_deref()).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_import_cocina_file(
    bytes_b64: &str,
    passphrase: Option<String>,
) -> Result<String, JsValue> {
    import_cocina_file_core(bytes_b64, passphrase.as_deref()).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_is_cocina_encrypted(bytes: &[u8]) -> bool {
    is_cocina_encrypted_core(bytes)
}

#[wasm_bindgen]
pub fn wasm_encode_offline_qr(
    recipe_json: &str,
    shared_by: Option<String>,
) -> Result<String, JsValue> {
    encode_offline_qr_core(recipe_json, shared_by.as_deref()).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_decode_offline_qr(qr_text: &str) -> Result<String, JsValue> {
    decode_offline_qr_core(qr_text).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_classify_import_text(text: &str) -> Result<String, JsValue> {
    classify_import_text_core(text).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_preview_import(
    pack_json: &str,
    existing_json: &str,
    catalog_json: &str,
) -> Result<String, JsValue> {
    preview_import_core(pack_json, existing_json, catalog_json).map_err(|e| to_js_error(&e))
}

#[wasm_bindgen]
pub fn wasm_apply_import(
    pack_json: &str,
    decisions_json: &str,
    existing_json: &str,
    catalog_json: &str,
) -> Result<String, JsValue> {
    apply_import_core(pack_json, decisions_json, existing_json, catalog_json)
        .map_err(|e| to_js_error(&e))
}

#[cfg(test)]
mod tests {
    use recetario_crypto::{blake3_256, cover_data_url_from_bytes, decode_base64url};
    use recetario_crypto::{SharedRecipeView, COCINA_ENCRYPTED_MAGIC, COCINA_PLAIN_MAGIC};
    use recetario_domain::{
        new_uuid_v7, ConflictMatch, Difficulty, DishCategory, FlavorProfile, IngredientItem,
        ScalingMode, StepItem,
    };

    use super::*;

    const EMPTY_CATALOG: &str = "[]";

    fn recipe(title: &str, grams: f64) -> RecipeDocV1 {
        RecipeDocV1 {
            schema_version: 1,
            id: new_uuid_v7(),
            title: title.to_string(),
            author_note: Some("Receta de casa".to_string()),
            servings_base: 4,
            prep_minutes: 15,
            cook_minutes: 30,
            difficulty: Difficulty::Easy,
            category: DishCategory::Main,
            flavors: FlavorProfile {
                sweet: 1,
                salty: 3,
                sour: 0,
                bitter: 0,
                umami: 3,
                spicy: 1,
            },
            ingredients: vec![IngredientItem {
                id: new_uuid_v7(),
                display_text: format!("{grams} g de patatas"),
                canonical_food_id: Some("patata".to_string()),
                quantity_value: Some(grams),
                quantity_unit: Some("g".to_string()),
                normalized_grams: Some(grams),
                scaling_mode: ScalingMode::Linear,
                optional: false,
            }],
            steps: vec![StepItem {
                step_number: 1,
                instruction: "Cocer a fuego medio hasta que estén tiernas.".to_string(),
                timer_seconds: Some(1_200),
                temperature_celsius: None,
            }],
        }
    }

    fn long_recipe() -> RecipeDocV1 {
        let mut doc = recipe("Cocido completo de tres vuelcos", 500.0);
        doc.ingredients = (0..40_u32)
            .map(|i| IngredientItem {
                id: new_uuid_v7(),
                // Texto que no se comprime, para superar con seguridad el límite del QR.
                display_text: format!(
                    "{} g de {}",
                    37 + i * 13,
                    encode_base64url(&blake3_256(format!("ingrediente-{i}").as_bytes()))
                ),
                canonical_food_id: Some(format!("alimento_{i}")),
                quantity_value: Some(f64::from(37 + i * 13)),
                quantity_unit: Some("g".to_string()),
                normalized_grams: Some(f64::from(37 + i * 13)),
                scaling_mode: ScalingMode::Linear,
                optional: false,
            })
            .collect();
        doc.steps = (1..=30_u8)
            .map(|n| StepItem {
                step_number: u16::from(n),
                instruction: format!(
                    "Paso {n}: añadir el ingrediente número {n}, remover {} veces y esperar {} minutos.",
                    u32::from(n) * 7,
                    u32::from(n) * 3
                ),
                timer_seconds: Some(u32::from(n) * 61),
                temperature_celsius: Some(90 + u16::from(n)),
            })
            .collect();
        doc
    }

    fn fake_webp_data_url() -> String {
        let mut bytes = b"RIFF\0\0\0\0WEBPVP8 ".to_vec();
        bytes.resize(600, 0x5A);
        cover_data_url_from_bytes(&bytes).expect("webp data url")
    }

    fn pack_of_three() -> SharedPackView {
        SharedPackView {
            bundle_title: Some("Navidad en casa".to_string()),
            shared_by: Some("Abuela Carmen".to_string()),
            exported_at: 1_800_000_000,
            recipes: vec![
                SharedRecipeView {
                    doc: recipe("Sopa de galets", 300.0),
                    cover_data_url: Some(fake_webp_data_url()),
                },
                SharedRecipeView {
                    doc: recipe("Cordero al horno", 900.0),
                    cover_data_url: None,
                },
                SharedRecipeView {
                    doc: recipe("Turrón de yema", 250.0),
                    cover_data_url: None,
                },
            ],
        }
    }

    fn single_pack(doc: RecipeDocV1) -> SharedPackView {
        SharedPackView {
            bundle_title: None,
            shared_by: Some("Tía Pili".to_string()),
            exported_at: 1_800_000_000,
            recipes: vec![SharedRecipeView {
                doc,
                cover_data_url: None,
            }],
        }
    }

    fn seal(pack: &SharedPackView, public_preview: bool) -> WasmSealedShareLink {
        let request = WasmShareLinkRequest {
            pack: pack.clone(),
            public_preview,
        };
        let json =
            seal_share_link_core(&serde_json::to_string(&request).expect("json")).expect("seal");
        serde_json::from_str(&json).expect("sealed json")
    }

    fn local_json(local: &[WasmLocalRecipe]) -> String {
        serde_json::to_string(local).expect("local json")
    }

    fn apply(
        pack: &SharedPackView,
        decisions: &[(usize, WasmImportChoice)],
        local: &[WasmLocalRecipe],
    ) -> Result<WasmImportApplied, WasmWebError> {
        let decisions: Vec<WasmImportDecision> = decisions
            .iter()
            .map(|(index, choice)| WasmImportDecision {
                index: *index,
                choice: *choice,
            })
            .collect();
        let json = apply_import_core(
            &serde_json::to_string(pack).expect("pack json"),
            &serde_json::to_string(&decisions).expect("decisions json"),
            &local_json(local),
            EMPTY_CATALOG,
        )?;
        Ok(serde_json::from_str(&json).expect("applied json"))
    }

    #[test]
    fn share_link_round_trips_three_recipes_and_reveals_a_title_only_when_asked() {
        let pack = pack_of_three();

        let private = seal(&pack, false);
        assert_eq!(private.public_hint_title, None);
        assert_eq!(private.label, "Navidad en casa");
        assert_eq!(private.recipe_count, 3);
        assert_eq!(
            private.recipe_ids,
            pack.recipes
                .iter()
                .map(|r| r.doc.id.clone())
                .collect::<Vec<_>>()
        );

        let blob = decode_base64url(&private.opaque_blob_b64).expect("blob");
        assert_eq!(blob.len(), private.byte_length);
        assert!(!blob.windows(6).any(|w| w == b"galets"));
        let delete_secret = decode_base64url(&private.delete_secret_b64).expect("secret");
        assert_eq!(
            private.delete_hash_b64,
            encode_base64url(&blake3_256(&delete_secret))
        );

        let opened: SharedPackView = serde_json::from_str(
            &open_share_link_core(&blob, &private.fragment_key_b64).expect("open"),
        )
        .expect("pack json");
        assert_eq!(opened, pack);
        assert!(open_share_link_core(&blob, &seal(&pack, false).fragment_key_b64).is_err());

        let public = seal(&pack, true);
        assert_eq!(public.public_hint_title.as_deref(), Some("Navidad en casa"));

        let single = single_pack(recipe("Lentejas de la abuela", 320.0));
        let sealed_single = seal(&single, true);
        assert_eq!(sealed_single.label, "Lentejas de la abuela");
        assert_eq!(
            sealed_single.public_hint_title.as_deref(),
            Some("Lentejas de la abuela — 4 raciones")
        );

        let cards: WasmSharedPackCards = serde_json::from_str(
            &share_pack_cards_core(
                &serde_json::to_string(&opened).expect("json"),
                EMPTY_CATALOG,
            )
            .expect("cards"),
        )
        .expect("cards json");
        assert_eq!(cards.bundle_title.as_deref(), Some("Navidad en casa"));
        assert_eq!(cards.recipes.len(), 3);
        assert_eq!(cards.recipes[0].total_minutes, 45);
        assert_eq!(cards.recipes[0].slug, "sopa-de-galets");
        assert_eq!(cards.recipes[0].shared_by.as_deref(), Some("Abuela Carmen"));
        assert!(cards.recipes[0]
            .cover_data_url
            .as_deref()
            .is_some_and(|url| url.starts_with("data:image/webp;base64,")));
        assert_eq!(cards.recipes[1].cover_data_url, None);
    }

    #[test]
    fn share_link_rejects_empty_packs_and_covers_that_are_not_photos() {
        let mut empty = pack_of_three();
        empty.recipes.clear();
        let request = WasmShareLinkRequest {
            pack: empty,
            public_preview: false,
        };
        assert!(seal_share_link_core(&serde_json::to_string(&request).expect("json")).is_err());

        let mut bad_cover = pack_of_three();
        bad_cover.recipes[1].cover_data_url = Some("data:text/html;base64,PGI+".to_string());
        let request = WasmShareLinkRequest {
            pack: bad_cover,
            public_preview: false,
        };
        assert!(matches!(
            seal_share_link_core(&serde_json::to_string(&request).expect("json")),
            Err(WasmWebError::Crypto(CryptoError::InvalidCoverImage(_)))
        ));
    }

    #[test]
    fn cocina_file_round_trips_with_and_without_passphrase() {
        let pack = pack_of_three();
        let pack_json = serde_json::to_string(&pack).expect("json");
        let fast = Argon2BackupParams::interactive_fast();

        let plain: WasmCocinaFileExport = serde_json::from_str(
            &export_cocina_file_with_params_core(&pack_json, None, fast).expect("export"),
        )
        .expect("export json");
        assert_eq!(plain.filename, "navidad-en-casa.cocina");
        assert_eq!(plain.saved_path, None);
        assert_eq!(plain.recipe_count, 3);
        assert!(!plain.password_protected);
        let plain_b64 = plain.bytes_b64.expect("bytes");
        let plain_bytes = BASE64_STANDARD.decode(&plain_b64).expect("standard base64");
        assert_eq!(plain_bytes.len(), plain.byte_length);
        assert_eq!(&plain_bytes[..8], COCINA_PLAIN_MAGIC);
        assert!(!is_cocina_encrypted_core(&plain_bytes));

        let reopened: WasmCocinaImportOutcome =
            serde_json::from_str(&import_cocina_file_core(&plain_b64, None).expect("import"))
                .expect("outcome json");
        assert_eq!(
            reopened,
            WasmCocinaImportOutcome::Ready { pack: pack.clone() }
        );

        let sealed: WasmCocinaFileExport = serde_json::from_str(
            &export_cocina_file_with_params_core(&pack_json, Some("cuchara-de-palo"), fast)
                .expect("export enc"),
        )
        .expect("export json");
        assert!(sealed.password_protected);
        let sealed_b64 = sealed.bytes_b64.expect("bytes");
        let sealed_bytes = BASE64_STANDARD
            .decode(&sealed_b64)
            .expect("standard base64");
        assert_eq!(&sealed_bytes[..8], COCINA_ENCRYPTED_MAGIC);
        assert!(is_cocina_encrypted_core(&sealed_bytes));

        let outcome = |passphrase: Option<&str>| -> WasmCocinaImportOutcome {
            serde_json::from_str(&import_cocina_file_core(&sealed_b64, passphrase).expect("import"))
                .expect("outcome json")
        };
        assert_eq!(outcome(None), WasmCocinaImportOutcome::PassphraseRequired);
        assert_eq!(
            outcome(Some("otra-clave")),
            WasmCocinaImportOutcome::WrongPassphrase
        );
        assert_eq!(
            outcome(Some("cuchara-de-palo")),
            WasmCocinaImportOutcome::Ready { pack }
        );

        // El resultado se serializa con el campo `status` que espera `ImportPreviewOutcome`.
        assert_eq!(
            import_cocina_file_core(&sealed_b64, None).expect("import"),
            r#"{"status":"passphrase_required"}"#
        );

        let not_cocina = BASE64_STANDARD.encode(b"esto no es un archivo de recetas");
        assert!(matches!(
            import_cocina_file_core(&not_cocina, None),
            Err(WasmWebError::Crypto(CryptoError::InvalidCocinaHeader))
        ));
        assert!(matches!(
            import_cocina_file_core("%%% no es base64 %%%", None),
            Err(WasmWebError::InvalidImportRequest(_))
        ));

        let single = single_pack(recipe("Arroz al horno", 400.0));
        let single_export: WasmCocinaFileExport = serde_json::from_str(
            &export_cocina_file_with_params_core(
                &serde_json::to_string(&single).expect("json"),
                Some("   "),
                fast,
            )
            .expect("export"),
        )
        .expect("export json");
        assert_eq!(single_export.filename, "arroz-al-horno.cocina");
        assert!(!single_export.password_protected);
    }

    #[test]
    fn offline_qr_fits_a_short_recipe_and_reports_when_a_recipe_is_too_long() {
        let doc = recipe("Flan de huevo", 120.0);
        let view: WasmOfflineQrView = serde_json::from_str(
            &encode_offline_qr_core(&serde_json::to_string(&doc).expect("json"), Some("Mamá"))
                .expect("encode"),
        )
        .expect("qr json");
        assert!(view.fits);
        assert!(view.view_box_size > 0);
        assert!(view.path_d.starts_with('M'));
        assert!(view.byte_length <= view.max_bytes);
        assert_eq!(view.max_bytes, MAX_OFFLINE_QR_BYTES);

        let too_long: WasmOfflineQrView = serde_json::from_str(
            &encode_offline_qr_core(&serde_json::to_string(&long_recipe()).expect("json"), None)
                .expect("encode long"),
        )
        .expect("qr json");
        assert!(!too_long.fits);
        assert!(too_long.path_d.is_empty());
        assert!(too_long.byte_length > too_long.max_bytes);

        let payload = encode_offline_recipe_qr(&doc, Some("Mamá"))
            .expect("payload")
            .payload;
        let decoded: SharedPackView =
            serde_json::from_str(&decode_offline_qr_core(&payload).expect("decode"))
                .expect("pack json");
        assert_eq!(decoded.shared_by.as_deref(), Some("Mamá"));
        assert_eq!(decoded.recipes.len(), 1);
        assert!(decoded.recipes[0].doc.has_same_content_ignoring_ids(&doc));
        assert_ne!(decoded.recipes[0].doc.id, doc.id);
    }

    #[test]
    fn pasted_text_is_classified_as_qr_content_or_as_a_share_link() {
        let key = seal(&single_pack(recipe("Gazpacho", 800.0)), false).fragment_key_b64;
        let classify = |text: &str| -> Result<WasmImportText, WasmWebError> {
            classify_import_text_core(text)
                .map(|json| serde_json::from_str(&json).expect("classified json"))
        };
        let link = |origin: &str, id: &str| WasmImportText::ShareLink {
            origin: origin.to_string(),
            share_id: id.to_string(),
            fragment_key: key.clone(),
        };

        let id = "0123456789abcdef0123456789abcdef";
        assert_eq!(
            classify(&format!("https://cocinametu.es/s/{id}#{key}")).expect("link"),
            link("https://cocinametu.es", id)
        );
        assert_eq!(
            classify(&format!(
                "\n  https://cocinametu.es/s/{id}/?utm=chat#{key}  \n"
            ))
            .expect("link with query and spaces around"),
            link("https://cocinametu.es", id)
        );
        assert_eq!(
            classify(&format!("http://127.0.0.1:8787/s/018f-legacy_id#{key}")).expect("local"),
            link("http://127.0.0.1:8787", "018f-legacy_id")
        );

        for rejected in [
            format!("https://cocinametu.es/s/{id}"),
            format!("https://cocinametu.es@otro-sitio.example/s/{id}#{key}"),
            format!("https://cocinametu.es/otra/s/{id}#{key}"),
            format!("https://cocinametu.es/s/{id}/extra#{key}"),
            format!("https://cocinametu.es/s/#{key}"),
            format!("ftp://cocinametu.es/s/{id}#{key}"),
            format!("cocinametu.es/s/{id}#{key}"),
            "una frase cualquiera sin enlace".to_string(),
            String::new(),
        ] {
            assert_eq!(
                classify(&rejected),
                Err(WasmWebError::UnrecognizedImportText),
                "debería rechazarse: {rejected}"
            );
        }

        let doc = recipe("Natillas", 500.0);
        let payload = encode_offline_recipe_qr(&doc, None)
            .expect("payload")
            .payload;
        match classify(&format!("  {payload}\n")).expect("qr") {
            WasmImportText::OfflineQr { pack } => {
                assert_eq!(pack.recipes.len(), 1);
                assert_eq!(pack.recipes[0].doc.title, "Natillas");
            }
            other => panic!("se esperaba un QR, llegó {other:?}"),
        }
        assert!(matches!(
            classify("COCINA1:esto-no-es-una-receta"),
            Err(WasmWebError::Crypto(_))
        ));

        // El resultado se serializa con el campo `kind` que lee TypeScript.
        let json = classify_import_text_core(&format!("https://cocinametu.es/s/{id}#{key}"))
            .expect("json");
        assert!(json.starts_with(r#"{"kind":"share_link","origin":"https://cocinametu.es""#));
    }

    #[test]
    fn import_preview_reports_new_identical_and_changed_recipes() {
        let lentejas = recipe("Lentejas de la abuela", 320.0);
        let tortilla = recipe("Tortilla de patatas", 600.0);
        let local = vec![
            WasmLocalRecipe {
                doc: lentejas.clone(),
                variant_of_recipe_id: None,
            },
            WasmLocalRecipe {
                doc: tortilla.clone(),
                variant_of_recipe_id: None,
            },
        ];

        let mut tortilla_changed = tortilla.clone();
        tortilla_changed.cook_minutes = 45;
        // Misma receta que llega con otros identificadores: se reconoce por título.
        let lentejas_other_ids = lentejas.rekeyed_copy();
        let pack = SharedPackView {
            bundle_title: Some("De casa de la tía".to_string()),
            shared_by: Some("Tía Pili".to_string()),
            exported_at: 0,
            recipes: vec![
                SharedRecipeView {
                    doc: lentejas_other_ids,
                    cover_data_url: None,
                },
                SharedRecipeView {
                    doc: recipe("Crema de calabaza", 700.0),
                    cover_data_url: Some(fake_webp_data_url()),
                },
                SharedRecipeView {
                    doc: tortilla_changed,
                    cover_data_url: None,
                },
            ],
        };

        let raw = preview_import_core(
            &serde_json::to_string(&pack).expect("json"),
            &local_json(&local),
            EMPTY_CATALOG,
        )
        .expect("preview");
        let preview: WasmImportPreview = serde_json::from_str(&raw).expect("preview json");

        assert_eq!(preview.bundle_title.as_deref(), Some("De casa de la tía"));
        assert_eq!(preview.shared_by.as_deref(), Some("Tía Pili"));
        assert_eq!(
            preview.recipes.iter().map(|r| r.index).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert_eq!(
            preview.recipes[0].conflict,
            ImportConflict::Identical {
                existing_recipe_id: lentejas.id.clone()
            }
        );
        assert_eq!(preview.recipes[1].conflict, ImportConflict::New);
        assert_eq!(
            preview.recipes[2].conflict,
            ImportConflict::Changed {
                existing_recipe_id: tortilla.id.clone(),
                existing_title: "Tortilla de patatas".to_string(),
                matched_by: ConflictMatch::RecipeId,
            }
        );
        assert_eq!(
            preview.recipes[1].card.shared_by.as_deref(),
            Some("Tía Pili")
        );
        assert_eq!(preview.recipes[1].card.total_minutes, 45);
        assert!(preview.recipes[1].card.cover_data_url.is_some());

        // La forma JSON del conflicto es la de `ImportConflictView`.
        assert!(raw.contains(r#""conflict":{"kind":"new"}"#));
        assert!(raw.contains(r#""matched_by":"recipe_id""#));
    }

    #[test]
    fn import_apply_follows_each_choice_and_never_duplicates() {
        let tortilla = recipe("Tortilla de patatas", 600.0);
        let variant_parent = recipe("Tortilla original", 500.0);
        let local = vec![WasmLocalRecipe {
            doc: tortilla.clone(),
            variant_of_recipe_id: Some(variant_parent.id.clone()),
        }];

        let mut tortilla_changed = tortilla.clone();
        tortilla_changed.cook_minutes = 45;
        let crema = recipe("Crema de calabaza", 700.0);
        let pack = SharedPackView {
            bundle_title: None,
            shared_by: Some("Tía Pili".to_string()),
            exported_at: 0,
            recipes: vec![
                SharedRecipeView {
                    doc: tortilla.clone(),
                    cover_data_url: None,
                },
                SharedRecipeView {
                    doc: crema.clone(),
                    cover_data_url: Some(fake_webp_data_url()),
                },
                SharedRecipeView {
                    doc: tortilla_changed.clone(),
                    cover_data_url: None,
                },
                // La misma receta nueva repetida dentro del envío, con otros identificadores.
                SharedRecipeView {
                    doc: crema.rekeyed_copy(),
                    cover_data_url: None,
                },
            ],
        };

        // Sin decisiones no se importa nada.
        let nothing = apply(&pack, &[], &local).expect("apply nothing");
        assert!(nothing.writes.is_empty());
        assert_eq!(nothing.skipped, 4);

        // Una receta con cambios y la opción `save` deja la importación sin hacer.
        assert_eq!(
            apply(&pack, &[(2, WasmImportChoice::Save)], &local),
            Err(WasmWebError::ImportConflictUnresolved {
                existing_title: "Tortilla de patatas".to_string()
            })
        );

        // Guardar como variante familiar: receta nueva vinculada a la local.
        let as_variant = apply(
            &pack,
            &[
                (0, WasmImportChoice::Save),
                (1, WasmImportChoice::Save),
                (2, WasmImportChoice::SaveAsFamilyVariant),
                (3, WasmImportChoice::Save),
            ],
            &local,
        )
        .expect("apply variant");
        assert_eq!(
            (
                as_variant.saved_new,
                as_variant.saved_as_variant,
                as_variant.updated,
                as_variant.already_present,
                as_variant.skipped
            ),
            (1, 1, 0, 2, 0)
        );
        assert_eq!(as_variant.writes.len(), 2);
        let added = &as_variant.writes[0];
        assert_eq!(added.action, WasmImportWriteAction::Add);
        assert_eq!(added.card.doc, crema);
        assert_eq!(added.card.shared_by.as_deref(), Some("Tía Pili"));
        assert!(added.card.cover_data_url.is_some());
        assert_eq!(added.card.variant_of_recipe_id, None);
        let variant = &as_variant.writes[1];
        assert_eq!(variant.action, WasmImportWriteAction::Add);
        assert_eq!(variant.replaces_recipe_id, None);
        assert_ne!(variant.card.doc.id, tortilla.id);
        assert!(variant
            .card
            .doc
            .has_same_content_ignoring_ids(&tortilla_changed));
        assert_eq!(
            variant.card.variant_of_recipe_id.as_deref(),
            Some(tortilla.id.as_str())
        );

        // Actualizar la existente: se sustituye bajo el mismo `id` y conserva de quién es variante.
        let updated =
            apply(&pack, &[(2, WasmImportChoice::UpdateExisting)], &local).expect("apply update");
        assert_eq!((updated.updated, updated.skipped), (1, 3));
        let replace = &updated.writes[0];
        assert_eq!(replace.action, WasmImportWriteAction::Replace);
        assert_eq!(
            replace.replaces_recipe_id.as_deref(),
            Some(tortilla.id.as_str())
        );
        assert_eq!(replace.card.doc, tortilla_changed);
        assert_eq!(
            replace.card.variant_of_recipe_id.as_deref(),
            Some(variant_parent.id.as_str())
        );
        assert_eq!(replace.card.cover_data_url, None);

        // Omitir una receta con cambios no escribe nada.
        let skipped = apply(&pack, &[(2, WasmImportChoice::Skip)], &local).expect("apply skip");
        assert!(skipped.writes.is_empty());
        assert_eq!(skipped.skipped, 4);

        // Tras actualizar, la versión nueva ya no vuelve a detectarse como cambio.
        let mut after_update = local.clone();
        after_update[0].doc = tortilla_changed;
        let again = apply(&pack, &[(2, WasmImportChoice::Save)], &after_update).expect("again");
        assert_eq!(again.already_present, 1);
        assert!(again.writes.is_empty());

        assert!(matches!(
            apply(&pack, &[(9, WasmImportChoice::Save)], &local),
            Err(WasmWebError::InvalidImportRequest(_))
        ));
        assert!(matches!(
            apply(
                &pack,
                &[(1, WasmImportChoice::Save), (1, WasmImportChoice::Skip)],
                &local
            ),
            Err(WasmWebError::InvalidImportRequest(_))
        ));

        // Las decisiones llegan de TypeScript con estos nombres.
        let decisions: Vec<WasmImportDecision> = serde_json::from_str(
            r#"[{"index":0,"choice":"save"},{"index":1,"choice":"save_as_family_variant"},
                {"index":2,"choice":"update_existing"},{"index":3,"choice":"skip"}]"#,
        )
        .expect("decisions");
        assert_eq!(decisions[1].choice, WasmImportChoice::SaveAsFamilyVariant);
    }
}
