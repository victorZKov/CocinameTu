#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

mod amounts;
pub mod dictation;
pub mod import;
pub mod local_ai;
pub mod relay_protocol;
pub mod search_filters;

use std::collections::HashSet;
use std::fmt;
use std::str::FromStr;

pub use dictation::{
    DictationReviewField, DictationReviewMark, DictationSection, DictationSegment,
    DictationTranscript, DEFAULT_DICTATION_LOCALE, DICTATION_SECTIONED_THRESHOLD_CHARS,
};
pub use import::{
    detect_import_conflict, plan_import, ConflictMatch, ExistingRecipeRef, ImportConflict,
    ImportPlan, ImportResolution,
};
pub use local_ai::{
    BookChapterPlan, BookOutline, LocalAiCapability, LocalAiError, OnDeviceAssistant,
    MAX_BOOK_OUTLINE_CATALOG_LINES, MAX_LOCAL_AI_OCR_CHARS,
};
pub use relay_protocol::{
    current_unix_seconds, ApiErrorBody, ApproveQrSessionRequest, ApproveQrSessionResponse,
    CreateQrSessionRequest, CreateQrSessionResponse, ListMailboxItemsResponse,
    ListSyncDeltasResponse, MailboxItemMeta, PostMailboxItemResponse, PostSyncDeltaResponse,
    PrintFileUploadResponse, QrPairedNotification, RegisterMailboxRequest, RegisterMailboxResponse,
    RevokeSyncChannelResponse, ShareUploadQuery, ShareUploadResponse, SyncDeltaWire,
    SyncFetchQuery, DELETE_SECRET_BYTES, DELETE_SECRET_HEADER,
};
pub use search_filters::{
    extract_explicit_filters, recipe_matches_filters, ExtractedQuery, SearchFilters,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

pub const RECIPE_SCHEMA_VERSION_V1: u8 = 1;
pub const SHARE_BUNDLE_VERSION_V1: u8 = 1;
pub const MAX_SERVINGS: u8 = 100;
/// Máximo que pueden sumar `prep_minutes` y `cook_minutes`: el mayor valor que cabe en el `u16`
/// con el que se lee la columna `total_minutes`.
pub const MAX_TOTAL_MINUTES: u16 = u16::MAX;
pub const MAX_FLAVOR_SCORE: u8 = 5;
pub const MAX_TEMPERATURE_CELSIUS: u16 = 500;
pub const MAX_COVER_WEBP_BYTES: usize = 220 * 1024;
pub const MAX_PUBLIC_HINT_TITLE_CHARS: usize = 70;

/// Errores tipados y serializables del dominio (aptos para frontera Tauri / Wasm).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum DomainError {
    #[error("versión de esquema no soportada: {0} (se esperaba 1)")]
    UnsupportedSchemaVersion(u8),

    #[error("versión de paquete ShareBundle no soportada: {0} (se esperaba 1)")]
    UnsupportedBundleVersion(u8),

    #[error("el paquete de compartición debe incluir al menos una receta")]
    EmptyShareBundle,

    #[error("la portada WebP optimizada ({actual} bytes) supera el límite de {max_bytes} bytes")]
    CoverWebpTooLarge { actual: usize, max_bytes: usize },

    #[error("el título público de vista previa supera {max_chars} caracteres o contiene caracteres de control")]
    InvalidPublicHintTitle { max_chars: usize },

    #[error("el identificador de la receta no puede estar vacío")]
    EmptyRecipeId,

    #[error("el título de la receta no puede estar vacío ni superar 300 caracteres")]
    InvalidTitle,

    #[error("las raciones deben estar entre 1 y 100 (recibido: {0})")]
    InvalidServings(u8),

    #[error("la preparación ({prep_minutes} min) y la cocción ({cook_minutes} min) suman más de {max_total} minutos")]
    TotalMinutesOutOfRange {
        prep_minutes: u16,
        cook_minutes: u16,
        max_total: u16,
    },

    #[error("la puntuación de sabor '{dimension}' ({score}) supera el máximo permitido (5)")]
    FlavorScoreOutOfRange { dimension: String, score: u8 },

    #[error("la receta debe contener al menos un ingrediente")]
    EmptyIngredients,

    #[error("el ingrediente en posición {index} es inválido: {reason}")]
    InvalidIngredient { index: usize, reason: String },

    #[error("identificador de ingrediente repetido '{id}' en posición {index}")]
    DuplicateIngredientId { index: usize, id: String },

    #[error("la receta debe contener al menos un paso de preparación")]
    EmptySteps,

    #[error("el paso {step_number} es inválido: {reason}")]
    InvalidStep { step_number: u16, reason: String },

    #[error("valor de enumeración desconocido para '{field}': '{value}'")]
    UnknownEnumValue { field: String, value: String },
}

/// Nivel de dificultad de una receta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Difficulty {
    #[default]
    Easy,
    Medium,
    Hard,
}

impl Difficulty {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Easy => "easy",
            Self::Medium => "medium",
            Self::Hard => "hard",
        }
    }
}

impl fmt::Display for Difficulty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Difficulty {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "easy" => Ok(Self::Easy),
            "medium" => Ok(Self::Medium),
            "hard" => Ok(Self::Hard),
            other => Err(DomainError::UnknownEnumValue {
                field: "difficulty".to_string(),
                value: other.to_string(),
            }),
        }
    }
}

/// Categoría gastronómica principal del plato.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DishCategory {
    Starter,
    #[default]
    Main,
    Soup,
    Dessert,
    Sauce,
    Drink,
}

impl DishCategory {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Starter => "starter",
            Self::Main => "main",
            Self::Soup => "soup",
            Self::Dessert => "dessert",
            Self::Sauce => "sauce",
            Self::Drink => "drink",
        }
    }
}

impl fmt::Display for DishCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DishCategory {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "starter" => Ok(Self::Starter),
            "main" => Ok(Self::Main),
            "soup" => Ok(Self::Soup),
            "dessert" => Ok(Self::Dessert),
            "sauce" => Ok(Self::Sauce),
            "drink" => Ok(Self::Drink),
            other => Err(DomainError::UnknownEnumValue {
                field: "dish_category".to_string(),
                value: other.to_string(),
            }),
        }
    }
}

/// Origen de captura de la receta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SourceType {
    OcrPhoto,
    Url,
    #[default]
    Manual,
    Shared,
    /// Receta contada en voz alta y transcrita en el dispositivo (`SPEC.md` §6.6).
    VoiceDictation,
}

impl SourceType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OcrPhoto => "ocr_photo",
            Self::Url => "url",
            Self::Manual => "manual",
            Self::Shared => "shared",
            Self::VoiceDictation => "voice_dictation",
        }
    }
}

impl fmt::Display for SourceType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SourceType {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "ocr_photo" => Ok(Self::OcrPhoto),
            "url" => Ok(Self::Url),
            "manual" => Ok(Self::Manual),
            "shared" => Ok(Self::Shared),
            "voice_dictation" => Ok(Self::VoiceDictation),
            other => Err(DomainError::UnknownEnumValue {
                field: "source_type".to_string(),
                value: other.to_string(),
            }),
        }
    }
}

/// Motor local utilizado para estructurar la receta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExtractionEngine {
    AppleFm,
    GeminiNano,
    SchemaOrg,
    #[default]
    RustHeuristic,
}

impl ExtractionEngine {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AppleFm => "apple_fm",
            Self::GeminiNano => "gemini_nano",
            Self::SchemaOrg => "schema_org",
            Self::RustHeuristic => "rust_heuristic",
        }
    }
}

impl fmt::Display for ExtractionEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ExtractionEngine {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "apple_fm" => Ok(Self::AppleFm),
            "gemini_nano" => Ok(Self::GeminiNano),
            "schema_org" => Ok(Self::SchemaOrg),
            "rust_heuristic" => Ok(Self::RustHeuristic),
            other => Err(DomainError::UnknownEnumValue {
                field: "extraction_engine".to_string(),
                value: other.to_string(),
            }),
        }
    }
}

/// Rol culinario del ingrediente en `food_catalog`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CulinaryRole {
    Fat,
    Sweetener,
    Flour,
    Protein,
    Vegetable,
    Spice,
    Dairy,
    Liquid,
}

impl CulinaryRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fat => "fat",
            Self::Sweetener => "sweetener",
            Self::Flour => "flour",
            Self::Protein => "protein",
            Self::Vegetable => "vegetable",
            Self::Spice => "spice",
            Self::Dairy => "dairy",
            Self::Liquid => "liquid",
        }
    }
}

impl fmt::Display for CulinaryRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CulinaryRole {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "fat" => Ok(Self::Fat),
            "sweetener" => Ok(Self::Sweetener),
            "flour" => Ok(Self::Flour),
            "protein" => Ok(Self::Protein),
            "vegetable" => Ok(Self::Vegetable),
            "spice" => Ok(Self::Spice),
            "dairy" => Ok(Self::Dairy),
            "liquid" => Ok(Self::Liquid),
            other => Err(DomainError::UnknownEnumValue {
                field: "culinary_role".to_string(),
                value: other.to_string(),
            }),
        }
    }
}

/// Objetivo culinario o nutricional de una regla en `culinary_substitutions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubstitutionGoal {
    LowerFat,
    GlutenFree,
    Vegan,
    BoostUmami,
    ReduceSugar,
}

impl SubstitutionGoal {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LowerFat => "lower_fat",
            Self::GlutenFree => "gluten_free",
            Self::Vegan => "vegan",
            Self::BoostUmami => "boost_umami",
            Self::ReduceSugar => "reduce_sugar",
        }
    }
}

impl fmt::Display for SubstitutionGoal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SubstitutionGoal {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "lower_fat" => Ok(Self::LowerFat),
            "gluten_free" => Ok(Self::GlutenFree),
            "vegan" => Ok(Self::Vegan),
            "boost_umami" => Ok(Self::BoostUmami),
            "reduce_sugar" => Ok(Self::ReduceSugar),
            other => Err(DomainError::UnknownEnumValue {
                field: "target_goal".to_string(),
                value: other.to_string(),
            }),
        }
    }
}

/// Perfil sensorial en escala discreta `0..=5`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FlavorProfile {
    pub sweet: u8,
    pub salty: u8,
    pub sour: u8,
    pub bitter: u8,
    pub umami: u8,
    pub spicy: u8,
}

impl FlavorProfile {
    pub fn validate(&self) -> Result<(), DomainError> {
        let checks = [
            ("sweet", self.sweet),
            ("salty", self.salty),
            ("sour", self.sour),
            ("bitter", self.bitter),
            ("umami", self.umami),
            ("spicy", self.spicy),
        ];
        for (dimension, score) in checks {
            if score > MAX_FLAVOR_SCORE {
                return Err(DomainError::FlavorScoreOutOfRange {
                    dimension: dimension.to_string(),
                    score,
                });
            }
        }
        Ok(())
    }
}

/// Pesos continuos de aporte sensorial por ingrediente en `food_catalog`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct FlavorWeights {
    #[serde(default)]
    pub sweet: f64,
    #[serde(default)]
    pub salty: f64,
    #[serde(default)]
    pub sour: f64,
    #[serde(default)]
    pub bitter: f64,
    #[serde(default)]
    pub umami: f64,
    #[serde(default)]
    pub spicy: f64,
}

/// Modo de escalado no lineal de un ingrediente según SPEC.md §5.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ScalingMode {
    #[default]
    Linear,
    SublinearSpice,
    Leavening,
    FixedFrying,
}

impl ScalingMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Linear => "linear",
            Self::SublinearSpice => "sublinear_spice",
            Self::Leavening => "leavening",
            Self::FixedFrying => "fixed_frying",
        }
    }

    /// Calcula el factor multiplicativo de escalado desde `base_servings` a `target_servings`.
    ///
    /// - `Linear`: `target / base`
    /// - `SublinearSpice`: `(target / base)^0.70`
    /// - `Leavening`: `(target / base)^0.85`
    /// - `FixedFrying`: `1.0` (mantiene base y muestra aviso culinario)
    pub fn factor(self, base_servings: u8, target_servings: u8) -> Result<f64, DomainError> {
        if base_servings == 0 || base_servings > MAX_SERVINGS {
            return Err(DomainError::InvalidServings(base_servings));
        }
        if target_servings == 0 || target_servings > MAX_SERVINGS {
            return Err(DomainError::InvalidServings(target_servings));
        }
        if base_servings == target_servings {
            return Ok(1.0);
        }

        let ratio = f64::from(target_servings) / f64::from(base_servings);
        let factor = match self {
            Self::Linear => ratio,
            Self::SublinearSpice => ratio.powf(0.70),
            Self::Leavening => ratio.powf(0.85),
            Self::FixedFrying => 1.0,
        };
        Ok(factor)
    }

    /// Devuelve un aviso culinario para la interfaz cuando el modo lo requiere.
    pub fn culinary_notice(self, base_servings: u8, target_servings: u8) -> Option<String> {
        if self == Self::FixedFrying && base_servings != target_servings {
            Some("El aceite de freír no cambia: depende del tamaño de la sartén.".to_string())
        } else {
            None
        }
    }
}

impl fmt::Display for ScalingMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ScalingMode {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "linear" => Ok(Self::Linear),
            "sublinear_spice" => Ok(Self::SublinearSpice),
            "leavening" => Ok(Self::Leavening),
            "fixed_frying" => Ok(Self::FixedFrying),
            other => Err(DomainError::UnknownEnumValue {
                field: "scaling_mode".to_string(),
                value: other.to_string(),
            }),
        }
    }
}

/// Ingrediente estructurado dentro de `RecipeDocV1`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IngredientItem {
    #[serde(default = "new_uuid_v7")]
    pub id: String,
    pub display_text: String,
    pub canonical_food_id: Option<String>,
    pub quantity_value: Option<f64>,
    pub quantity_unit: Option<String>,
    pub normalized_grams: Option<f64>,
    #[serde(default)]
    pub scaling_mode: ScalingMode,
    #[serde(default)]
    pub optional: bool,
}

impl IngredientItem {
    pub fn validate(&self, index: usize) -> Result<(), DomainError> {
        if self.id.trim().is_empty() {
            return Err(DomainError::InvalidIngredient {
                index,
                reason: "id vacío".to_string(),
            });
        }
        if self.display_text.trim().is_empty() {
            return Err(DomainError::InvalidIngredient {
                index,
                reason: "display_text vacío".to_string(),
            });
        }
        if let Some(qty) = self.quantity_value {
            if !qty.is_finite() || qty <= 0.0 {
                return Err(DomainError::InvalidIngredient {
                    index,
                    reason: format!("quantity_value debe ser finito y > 0 (recibido: {qty})"),
                });
            }
        }
        if let Some(grams) = self.normalized_grams {
            if !grams.is_finite() || grams < 0.0 {
                return Err(DomainError::InvalidIngredient {
                    index,
                    reason: format!("normalized_grams debe ser finito y >= 0 (recibido: {grams})"),
                });
            }
        }
        Ok(())
    }
}

/// Paso estructurado dentro de `RecipeDocV1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepItem {
    pub step_number: u16,
    pub instruction: String,
    pub timer_seconds: Option<u32>,
    pub temperature_celsius: Option<u16>,
}

impl StepItem {
    pub fn validate(&self, expected_number: u16) -> Result<(), DomainError> {
        if self.step_number != expected_number {
            return Err(DomainError::InvalidStep {
                step_number: self.step_number,
                reason: format!(
                    "numeración no correlativa (se esperaba el paso {expected_number})"
                ),
            });
        }
        if self.instruction.trim().is_empty() {
            return Err(DomainError::InvalidStep {
                step_number: self.step_number,
                reason: "la instrucción no puede estar vacía".to_string(),
            });
        }
        if let Some(seconds) = self.timer_seconds {
            if seconds == 0 {
                return Err(DomainError::InvalidStep {
                    step_number: self.step_number,
                    reason: "timer_seconds debe ser mayor que 0".to_string(),
                });
            }
        }
        if let Some(temp) = self.temperature_celsius {
            if temp == 0 || temp > MAX_TEMPERATURE_CELSIUS {
                return Err(DomainError::InvalidStep {
                    step_number: self.step_number,
                    reason: format!(
                        "temperature_celsius fuera de rango culinario (1..=500): {temp}"
                    ),
                });
            }
        }
        Ok(())
    }
}

/// Estructura canónica de receta (`SPEC.md` §5.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecipeDocV1 {
    pub schema_version: u8,
    pub id: String,
    pub title: String,
    pub author_note: Option<String>,
    pub servings_base: u8,
    pub prep_minutes: u16,
    pub cook_minutes: u16,
    pub difficulty: Difficulty,
    pub category: DishCategory,
    pub flavors: FlavorProfile,
    pub ingredients: Vec<IngredientItem>,
    pub steps: Vec<StepItem>,
}

/// Resultado de escalar un ingrediente a nuevas raciones.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScaledIngredient {
    pub item: IngredientItem,
    pub applied_factor: f64,
    pub culinary_notice: Option<String>,
}

/// Resultado completo de escalar una receta a un número objetivo de comensales.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScaledRecipe {
    pub base_servings: u8,
    pub target_servings: u8,
    pub ingredients: Vec<ScaledIngredient>,
    /// Pasos con las cantidades ya cambiadas. Los tiempos y las temperaturas son los originales.
    pub steps: Vec<StepItem>,
    pub notices: Vec<String>,
}

/// Devuelve los tiempos de preparación y cocción ajustados para que sumen como mucho
/// [`MAX_TOTAL_MINUTES`]: si la suma lo supera, se reduce el mayor de los dos.
///
/// Lo usa el código que deduce los tiempos de una página web o de un texto, y la lectura de bases
/// guardadas antes de que [`RecipeDocV1::validate`] limitase la suma.
pub fn fit_phase_minutes_to_total(prep_minutes: u16, cook_minutes: u16) -> (u16, u16) {
    if u32::from(prep_minutes) + u32::from(cook_minutes) <= u32::from(MAX_TOTAL_MINUTES) {
        (prep_minutes, cook_minutes)
    } else if prep_minutes >= cook_minutes {
        (MAX_TOTAL_MINUTES.saturating_sub(cook_minutes), cook_minutes)
    } else {
        (prep_minutes, MAX_TOTAL_MINUTES.saturating_sub(prep_minutes))
    }
}

impl RecipeDocV1 {
    /// Minutos que se tarda en total, o 0 si no se saben.
    ///
    /// Antes, una receta sin ningún tiempo en los pasos se guardaba con una preparación calculada
    /// por el número de líneas (unas lentejas salían en 5 minutos). Ese valor se reconoce aquí y
    /// se trata como desconocido.
    #[must_use]
    pub fn total_minutes(&self) -> u16 {
        let lines = self.ingredients.len().saturating_add(self.steps.len());
        if self.cook_minutes == 0 && usize::from(self.prep_minutes) == lines.clamp(5, 35) {
            return 0;
        }
        self.prep_minutes.saturating_add(self.cook_minutes)
    }

    /// Valida estrictamente todos los invariantes del documento `RecipeDocV1`.
    pub fn validate(&self) -> Result<(), DomainError> {
        if self.schema_version != RECIPE_SCHEMA_VERSION_V1 {
            return Err(DomainError::UnsupportedSchemaVersion(self.schema_version));
        }
        if self.id.trim().is_empty() {
            return Err(DomainError::EmptyRecipeId);
        }
        let trimmed_title = self.title.trim();
        if trimmed_title.is_empty() || trimmed_title.chars().count() > 300 {
            return Err(DomainError::InvalidTitle);
        }
        if self.servings_base == 0 || self.servings_base > MAX_SERVINGS {
            return Err(DomainError::InvalidServings(self.servings_base));
        }
        // `total_minutes` se guarda y se lee como `u16`: una suma mayor dejaría la receta guardada
        // pero imposible de listar.
        if u32::from(self.prep_minutes) + u32::from(self.cook_minutes)
            > u32::from(MAX_TOTAL_MINUTES)
        {
            return Err(DomainError::TotalMinutesOutOfRange {
                prep_minutes: self.prep_minutes,
                cook_minutes: self.cook_minutes,
                max_total: MAX_TOTAL_MINUTES,
            });
        }
        self.flavors.validate()?;

        if self.ingredients.is_empty() {
            return Err(DomainError::EmptyIngredients);
        }
        let mut seen_ingredient_ids = HashSet::with_capacity(self.ingredients.len());
        for (idx, ingredient) in self.ingredients.iter().enumerate() {
            ingredient.validate(idx)?;
            if !seen_ingredient_ids.insert(ingredient.id.as_str()) {
                return Err(DomainError::DuplicateIngredientId {
                    index: idx,
                    id: ingredient.id.clone(),
                });
            }
        }

        if self.steps.is_empty() {
            return Err(DomainError::EmptySteps);
        }
        for (idx, step) in self.steps.iter().enumerate() {
            let expected = u16::try_from(idx + 1).map_err(|_| DomainError::InvalidStep {
                step_number: step.step_number,
                reason: "exceso de pasos".to_string(),
            })?;
            step.validate(expected)?;
        }

        Ok(())
    }

    /// Escala todos los ingredientes de la receta usando su `ScalingMode` no lineal.
    pub fn scale(&self, target_servings: u8) -> Result<ScaledRecipe, DomainError> {
        self.validate()?;
        if target_servings == 0 || target_servings > MAX_SERVINGS {
            return Err(DomainError::InvalidServings(target_servings));
        }

        let mut scaled_ingredients = Vec::with_capacity(self.ingredients.len());
        let mut notices = Vec::new();
        let mut changes = Vec::new();

        for ing in &self.ingredients {
            let factor = ing
                .scaling_mode
                .factor(self.servings_base, target_servings)?;
            let notice = ing
                .scaling_mode
                .culinary_notice(self.servings_base, target_servings);
            if let Some(ref msg) = notice {
                if !notices.contains(msg) {
                    notices.push(msg.clone());
                }
            }

            let mut updated = ing.clone();
            let (display_text, change) = amounts::rescale_text(&ing.display_text, factor);
            updated.display_text = display_text;
            changes.extend(change);
            updated.quantity_value = ing.quantity_value.map(|q| round_culinary(q * factor));
            updated.normalized_grams = ing.normalized_grams.map(|g| round_culinary(g * factor));

            scaled_ingredients.push(ScaledIngredient {
                item: updated,
                applied_factor: factor,
                culinary_notice: notice,
            });
        }

        let mut steps = self.steps.clone();
        if !changes.is_empty() {
            for step in &mut steps {
                step.instruction = amounts::rescale_step(&step.instruction, &changes);
            }
        }
        let ratio = f64::from(target_servings) / f64::from(self.servings_base);
        if ratio >= 1.5 {
            notices.push("Al hacer más cantidad puede tardar un poco más.".to_string());
        } else if ratio <= 0.5 {
            notices.push("Al hacer menos cantidad puede tardar un poco menos.".to_string());
        }

        Ok(ScaledRecipe {
            base_servings: self.servings_base,
            target_servings,
            ingredients: scaled_ingredients,
            steps,
            notices,
        })
    }

    /// Genera un slug URL-safe determinista a partir del título.
    pub fn slug(&self) -> String {
        slugify(&self.title)
    }

    /// Compara el contenido de dos recetas ignorando los identificadores de receta e ingredientes.
    /// Sirve para detectar duplicados al importar (`SHARING_SPEC.md` §5) cuando la misma receta llega
    /// con otro `id` (por ejemplo, una variante familiar guardada antes).
    pub fn has_same_content_ignoring_ids(&self, other: &Self) -> bool {
        self.without_ids() == other.without_ids()
    }

    /// Copia de la receta con identificadores nuevos (receta e ingredientes), para guardarla como
    /// variante sin colisionar con la original en las claves primarias de SQLite.
    pub fn rekeyed_copy(&self) -> Self {
        let mut copy = self.clone();
        copy.id = new_uuid_v7();
        for ingredient in &mut copy.ingredients {
            ingredient.id = new_uuid_v7();
        }
        copy
    }

    /// Copia de la receta con el contenido intacto pero bajo otro `id` de receta y con identificadores
    /// de ingrediente nuevos. Se usa al actualizar una receta local con la versión recibida.
    pub fn rekeyed_as(&self, recipe_id: &str) -> Self {
        let mut copy = self.rekeyed_copy();
        copy.id = recipe_id.to_string();
        copy
    }

    fn without_ids(&self) -> Self {
        let mut copy = self.clone();
        copy.id = String::new();
        for ingredient in &mut copy.ingredients {
            ingredient.id = String::new();
        }
        copy
    }
}

/// Entrada del catálogo nutricional `food_catalog` (por 100g de porción comestible).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FoodCatalogEntry {
    pub food_id: String,
    pub name_es: String,
    pub aliases_es: Vec<String>,
    pub density_g_per_ml: f64,
    pub avg_unit_weight_g: Option<f64>,
    pub culinary_role: CulinaryRole,
    pub flavor_contribution: FlavorWeights,
    pub kcal_100g: f64,
    pub protein_g: f64,
    pub carbs_g: f64,
    pub sugars_g: f64,
    pub fat_g: f64,
    pub saturated_fat_g: f64,
    pub fiber_g: f64,
    pub sodium_mg: f64,
    pub allergens: Vec<String>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub source_ref: String,
}

/// Regla verificada de sustitución culinaria (`culinary_substitutions`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CulinarySubstitution {
    pub id: String,
    pub target_goal: SubstitutionGoal,
    pub from_food_id: Option<String>,
    pub from_culinary_role: Option<CulinaryRole>,
    pub replacement_text_es: String,
    pub gram_ratio: f64,
    pub technique_note_es: Option<String>,
}

/// Genera un nuevo identificador UUIDv7 en formato canónico con guiones.
pub fn new_uuid_v7() -> String {
    Uuid::now_v7().to_string()
}

/// Redondea valores escalados a 2 decimales evitando ruido de coma flotante.
pub fn round_culinary(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// Elimina tildes/diacríticos comunes del español y lenguas europeas manteniendo la base ASCII,
/// descartando marcas combinantes del bloque Unicode U+0300..=U+036F para tratar NFD igual que NFC.
pub fn strip_diacritics(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if ('\u{0300}'..='\u{036F}').contains(&ch) {
            continue;
        }
        match ch {
            'á' | 'à' | 'ä' | 'â' | 'ã' => out.push('a'),
            'Á' | 'À' | 'Ä' | 'Â' | 'Ã' => out.push('A'),
            'é' | 'è' | 'ë' | 'ê' => out.push('e'),
            'É' | 'È' | 'Ë' | 'Ê' => out.push('E'),
            'í' | 'ì' | 'ï' | 'î' => out.push('i'),
            'Í' | 'Ì' | 'Ï' | 'Î' => out.push('I'),
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => out.push('o'),
            'Ó' | 'Ò' | 'Ö' | 'Ô' | 'Õ' => out.push('O'),
            'ú' | 'ù' | 'ü' | 'û' => out.push('u'),
            'Ú' | 'Ù' | 'Ü' | 'Û' => out.push('U'),
            'ñ' => out.push('n'),
            'Ñ' => out.push('N'),
            'ç' => out.push('c'),
            'Ç' => out.push('C'),
            other => out.push(other),
        }
    }
    out
}

/// Normaliza texto en español a minúsculas sin tildes y con espacios colapsados.
pub fn normalize_search_text(input: &str) -> String {
    let stripped = strip_diacritics(input).to_lowercase();
    let mut out = String::with_capacity(stripped.len());
    let mut prev_space = true;
    for ch in stripped.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Convierte un título en un slug limpio (`"Albóndigas de la Abuela"` -> `"albondigas-de-la-abuela"`).
pub fn slugify(title: &str) -> String {
    let normalized = normalize_search_text(title);
    if normalized.is_empty() {
        "receta".to_string()
    } else {
        normalized.replace(' ', "-")
    }
}

/// Entrada individual dentro de un paquete `ShareBundleV1` (`SHARING_SPEC.md` §2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SharedRecipeEntry {
    pub doc: RecipeDocV1,
    /// Foto optimizada en cliente (máx. 1000px lado mayor, WebP q=75, `<= 220 KB`).
    pub cover_webp: Option<Vec<u8>>,
}

/// Formato unificado de paquete familiar (`1..N` recetas) para enlaces `/s/{id}#key` y archivos `.cocina`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShareBundleV1 {
    pub bundle_version: u8,
    pub bundle_title: Option<String>,
    pub shared_by: Option<String>,
    pub exported_at: i64,
    pub recipes: Vec<SharedRecipeEntry>,
}

impl ShareBundleV1 {
    /// Construye un paquete con una única receta.
    pub fn single(
        doc: RecipeDocV1,
        cover_webp: Option<Vec<u8>>,
        shared_by: Option<String>,
        exported_at: i64,
    ) -> Self {
        let clean_author = shared_by
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        Self {
            bundle_version: SHARE_BUNDLE_VERSION_V1,
            bundle_title: None,
            shared_by: clean_author,
            exported_at,
            recipes: vec![SharedRecipeEntry { doc, cover_webp }],
        }
    }

    /// Construye un pack de múltiples recetas (`1..N`) con título opcional y atribución familiar.
    pub fn pack(
        bundle_title: Option<String>,
        shared_by: Option<String>,
        recipes: Vec<SharedRecipeEntry>,
        exported_at: i64,
    ) -> Self {
        Self {
            bundle_version: SHARE_BUNDLE_VERSION_V1,
            bundle_title: bundle_title
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            shared_by: shared_by
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            exported_at,
            recipes,
        }
    }

    /// Título sugerido para la vista previa pública opcional de WhatsApp/Telegram (`public_hint_title`):
    /// el título del pack si existe; si es una receta suelta, `"<título> — N raciones"`; si no, el recuento.
    /// Siempre respeta `MAX_PUBLIC_HINT_TITLE_CHARS`.
    pub fn suggested_public_hint_title(&self) -> String {
        let raw = match (&self.bundle_title, self.recipes.as_slice()) {
            (Some(title), _) => title.clone(),
            (None, [only]) => format!(
                "{} — {} raciones",
                only.doc.title.trim(),
                only.doc.servings_base
            ),
            (None, many) => format!("{} recetas familiares", many.len()),
        };
        truncate_chars(raw.trim(), MAX_PUBLIC_HINT_TITLE_CHARS)
    }

    /// Valida el paquete completo y todas sus recetas internas.
    pub fn validate(&self) -> Result<(), DomainError> {
        if self.bundle_version != SHARE_BUNDLE_VERSION_V1 {
            return Err(DomainError::UnsupportedBundleVersion(self.bundle_version));
        }
        if self.recipes.is_empty() {
            return Err(DomainError::EmptyShareBundle);
        }
        for entry in &self.recipes {
            entry.doc.validate()?;
            if let Some(ref webp) = entry.cover_webp {
                if webp.len() > MAX_COVER_WEBP_BYTES {
                    return Err(DomainError::CoverWebpTooLarge {
                        actual: webp.len(),
                        max_bytes: MAX_COVER_WEBP_BYTES,
                    });
                }
            }
        }
        Ok(())
    }
}

/// Normaliza el `public_hint_title` opcional que el emisor decide enviar en claro al servidor:
/// recorta espacios, trata el vacío como ausente y rechaza más de `MAX_PUBLIC_HINT_TITLE_CHARS`
/// caracteres o caracteres de control.
pub fn sanitize_public_hint_title(raw: Option<&str>) -> Result<Option<String>, DomainError> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if trimmed.chars().count() > MAX_PUBLIC_HINT_TITLE_CHARS
        || trimmed.chars().any(char::is_control)
    {
        return Err(DomainError::InvalidPublicHintTitle {
            max_chars: MAX_PUBLIC_HINT_TITLE_CHARS,
        });
    }
    Ok(Some(trimmed.to_string()))
}

/// Recorta una cadena a `max_chars` caracteres Unicode; si recorta, termina en `…`.
fn truncate_chars(input: &str, max_chars: usize) -> String {
    if input.chars().count() <= max_chars {
        return input.to_string();
    }
    let mut out: String = input.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_recipe() -> RecipeDocV1 {
        RecipeDocV1 {
            schema_version: 1,
            id: new_uuid_v7(),
            title: "Tortilla de patatas con pimentón".to_string(),
            author_note: Some("Dejarla jugosa en el centro".to_string()),
            servings_base: 4,
            prep_minutes: 15,
            cook_minutes: 20,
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
                    display_text: "5 g de pimentón dulce".to_string(),
                    canonical_food_id: Some("pimenton_dulce".to_string()),
                    quantity_value: Some(5.0),
                    quantity_unit: Some("g".to_string()),
                    normalized_grams: Some(5.0),
                    scaling_mode: ScalingMode::SublinearSpice,
                    optional: false,
                },
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "8 g de levadura química".to_string(),
                    canonical_food_id: Some("levadura_quimica".to_string()),
                    quantity_value: Some(8.0),
                    quantity_unit: Some("g".to_string()),
                    normalized_grams: Some(8.0),
                    scaling_mode: ScalingMode::Leavening,
                    optional: true,
                },
                IngredientItem {
                    id: new_uuid_v7(),
                    display_text: "250 ml de AOVE para freír".to_string(),
                    canonical_food_id: Some("aove".to_string()),
                    quantity_value: Some(250.0),
                    quantity_unit: Some("ml".to_string()),
                    normalized_grams: Some(227.5),
                    scaling_mode: ScalingMode::FixedFrying,
                    optional: false,
                },
            ],
            steps: vec![
                StepItem {
                    step_number: 1,
                    instruction: "Pelar y cortar las patatas finas.".to_string(),
                    timer_seconds: None,
                    temperature_celsius: None,
                },
                StepItem {
                    step_number: 2,
                    instruction: "Confitar en aceite suave durante 15 minutos.".to_string(),
                    timer_seconds: Some(900),
                    temperature_celsius: Some(140),
                },
            ],
        }
    }

    #[test]
    fn validates_canonical_recipe() {
        let doc = sample_recipe();
        assert_eq!(doc.validate(), Ok(()));
        assert_eq!(doc.slug(), "tortilla-de-patatas-con-pimenton");
    }

    #[test]
    fn validate_rejects_total_minutes_overflow() {
        let mut too_long = sample_recipe();
        too_long.prep_minutes = 40_000;
        too_long.cook_minutes = 40_000;
        assert_eq!(
            too_long.validate(),
            Err(DomainError::TotalMinutesOutOfRange {
                prep_minutes: 40_000,
                cook_minutes: 40_000,
                max_total: MAX_TOTAL_MINUTES,
            })
        );

        // El límite es la suma: 65.535 minutos repartidos de cualquier forma son válidos.
        let mut at_limit = sample_recipe();
        at_limit.prep_minutes = 65_000;
        at_limit.cook_minutes = 535;
        assert_eq!(at_limit.validate(), Ok(()));
        at_limit.cook_minutes = 536;
        assert!(matches!(
            at_limit.validate(),
            Err(DomainError::TotalMinutesOutOfRange { .. })
        ));
    }

    #[test]
    fn fit_phase_minutes_to_total_reduces_the_larger_value() {
        assert_eq!(fit_phase_minutes_to_total(15, 30), (15, 30));
        assert_eq!(fit_phase_minutes_to_total(65_000, 535), (65_000, 535));
        assert_eq!(fit_phase_minutes_to_total(16, 65_520), (16, 65_519));
        assert_eq!(fit_phase_minutes_to_total(65_535, 10), (65_525, 10));
        assert_eq!(fit_phase_minutes_to_total(40_000, 40_000), (25_535, 40_000));
        assert_eq!(fit_phase_minutes_to_total(65_535, 65_535), (0, 65_535));

        for (prep, cook) in [(40_000, 40_000), (65_535, 1), (1, 65_535), (65_535, 65_535)] {
            let (fitted_prep, fitted_cook) = fit_phase_minutes_to_total(prep, cook);
            let mut doc = sample_recipe();
            doc.prep_minutes = fitted_prep;
            doc.cook_minutes = fitted_cook;
            assert_eq!(doc.validate(), Ok(()), "({prep}, {cook})");
        }
    }

    #[test]
    fn rejects_invalid_schema_and_steps() {
        let mut bad_schema = sample_recipe();
        bad_schema.schema_version = 2;
        assert_eq!(
            bad_schema.validate(),
            Err(DomainError::UnsupportedSchemaVersion(2))
        );

        let mut bad_step = sample_recipe();
        bad_step.steps[1].step_number = 3;
        assert!(matches!(
            bad_step.validate(),
            Err(DomainError::InvalidStep { step_number: 3, .. })
        ));

        let mut bad_flavor = sample_recipe();
        bad_flavor.flavors.umami = 6;
        assert_eq!(
            bad_flavor.validate(),
            Err(DomainError::FlavorScoreOutOfRange {
                dimension: "umami".to_string(),
                score: 6
            })
        );
    }

    #[test]
    fn validate_rejects_duplicate_ingredient_ids() {
        let mut doc = sample_recipe();
        let dup_id = doc.ingredients[0].id.clone();
        doc.ingredients[1].id = dup_id.clone();
        assert_eq!(
            doc.validate(),
            Err(DomainError::DuplicateIngredientId {
                index: 1,
                id: dup_id,
            })
        );
    }

    #[test]
    fn scales_nonlinearly_across_all_four_modes() {
        let doc = sample_recipe();
        // Escalar de 4 a 8 comensales (ratio = 2.0)
        let scaled = doc.scale(8).expect("valid scaling");
        assert_eq!(scaled.base_servings, 4);
        assert_eq!(scaled.target_servings, 8);

        // Linear: 600 * 2.0 = 1200.0
        assert_eq!(scaled.ingredients[0].item.quantity_value, Some(1200.0));
        // SublinearSpice: 5.0 * 2^0.70 = 5.0 * 1.62450479 = 8.12
        assert_eq!(scaled.ingredients[1].item.quantity_value, Some(8.12));
        // Leavening: 8.0 * 2^0.85 = 8.0 * 1.8025009 = 14.42
        assert_eq!(scaled.ingredients[2].item.quantity_value, Some(14.42));
        // FixedFrying: 250 * 1.0 = 250.0 + aviso culinario
        assert_eq!(scaled.ingredients[3].item.quantity_value, Some(250.0));
        assert!(scaled.ingredients[3].culinary_notice.is_some());
        assert_eq!(scaled.notices.len(), 2);
        assert_eq!(scaled.ingredients[0].item.display_text, "1,2 kg de patatas");
    }

    #[test]
    fn share_bundle_validates_version_content_and_cover_size() {
        let single =
            ShareBundleV1::single(sample_recipe(), None, Some("  Abuela Lola ".into()), 10);
        assert_eq!(single.shared_by.as_deref(), Some("Abuela Lola"));
        assert!(single.validate().is_ok());

        let empty = ShareBundleV1::pack(Some("Vacío".into()), None, Vec::new(), 10);
        assert_eq!(empty.validate(), Err(DomainError::EmptyShareBundle));

        let mut wrong_version = single.clone();
        wrong_version.bundle_version = 9;
        assert_eq!(
            wrong_version.validate(),
            Err(DomainError::UnsupportedBundleVersion(9))
        );

        let oversized = ShareBundleV1::single(
            sample_recipe(),
            Some(vec![0_u8; MAX_COVER_WEBP_BYTES + 1]),
            None,
            10,
        );
        assert_eq!(
            oversized.validate(),
            Err(DomainError::CoverWebpTooLarge {
                actual: MAX_COVER_WEBP_BYTES + 1,
                max_bytes: MAX_COVER_WEBP_BYTES,
            })
        );

        let blank_names = ShareBundleV1::pack(Some("   ".into()), Some("".into()), Vec::new(), 0);
        assert_eq!(blank_names.bundle_title, None);
        assert_eq!(blank_names.shared_by, None);
    }

    #[test]
    fn public_hint_title_is_trimmed_limited_and_rejects_control_chars() {
        assert_eq!(sanitize_public_hint_title(None), Ok(None));
        assert_eq!(sanitize_public_hint_title(Some("   ")), Ok(None));
        assert_eq!(
            sanitize_public_hint_title(Some("  Croquetas de la Abuela — 4 raciones ")),
            Ok(Some("Croquetas de la Abuela — 4 raciones".to_string()))
        );
        let exactly_max = "ñ".repeat(MAX_PUBLIC_HINT_TITLE_CHARS);
        assert_eq!(
            sanitize_public_hint_title(Some(&exactly_max)),
            Ok(Some(exactly_max.clone()))
        );
        let too_long = "ñ".repeat(MAX_PUBLIC_HINT_TITLE_CHARS + 1);
        assert_eq!(
            sanitize_public_hint_title(Some(&too_long)),
            Err(DomainError::InvalidPublicHintTitle {
                max_chars: MAX_PUBLIC_HINT_TITLE_CHARS
            })
        );
        assert!(sanitize_public_hint_title(Some("Croquetas\nde casa")).is_err());
    }

    #[test]
    fn suggested_public_hint_title_covers_single_pack_and_long_titles() {
        let single = ShareBundleV1::single(sample_recipe(), None, None, 0);
        assert_eq!(
            single.suggested_public_hint_title(),
            "Tortilla de patatas con pimentón — 4 raciones"
        );

        let entries = vec![
            SharedRecipeEntry {
                doc: sample_recipe(),
                cover_webp: None,
            },
            SharedRecipeEntry {
                doc: sample_recipe(),
                cover_webp: None,
            },
        ];
        let untitled_pack = ShareBundleV1::pack(None, None, entries.clone(), 0);
        assert_eq!(
            untitled_pack.suggested_public_hint_title(),
            "2 recetas familiares"
        );

        let long_title = "Tápers ".repeat(30);
        let titled_pack = ShareBundleV1::pack(Some(long_title), None, entries, 0);
        let hint = titled_pack.suggested_public_hint_title();
        assert_eq!(hint.chars().count(), MAX_PUBLIC_HINT_TITLE_CHARS);
        assert!(hint.ends_with('…'));
        assert!(sanitize_public_hint_title(Some(&hint)).is_ok());
    }

    #[test]
    fn import_content_comparison_ignores_ids_but_detects_real_changes() {
        let original = sample_recipe();

        let rekeyed = original.rekeyed_copy();
        assert_ne!(rekeyed.id, original.id);
        assert!(rekeyed
            .ingredients
            .iter()
            .zip(&original.ingredients)
            .all(|(a, b)| a.id != b.id));
        assert_ne!(rekeyed, original);
        assert!(rekeyed.has_same_content_ignoring_ids(&original));
        assert!(rekeyed.validate().is_ok());

        let as_other = original.rekeyed_as("receta-local-1");
        assert_eq!(as_other.id, "receta-local-1");
        assert!(as_other.has_same_content_ignoring_ids(&original));

        let mut adjusted = original.clone();
        adjusted.ingredients[0].quantity_value = Some(650.0);
        assert!(!adjusted.has_same_content_ignoring_ids(&original));

        let mut new_note = original.clone();
        new_note.author_note = Some("Con cebolla, siempre".to_string());
        assert!(!new_note.has_same_content_ignoring_ids(&original));
    }

    #[test]
    fn import_conflict_detection_covers_new_identical_changed_and_variants() {
        let local = sample_recipe();
        let unrelated = {
            let mut other = sample_recipe();
            other.title = "Gazpacho andaluz".to_string();
            other
        };
        let existing = [
            ExistingRecipeRef {
                doc: &unrelated,
                variant_of_recipe_id: None,
            },
            ExistingRecipeRef {
                doc: &local,
                variant_of_recipe_id: None,
            },
        ];

        // Receta que no está en casa.
        let mut brand_new = sample_recipe();
        brand_new.title = "Flan de huevo".to_string();
        assert_eq!(
            detect_import_conflict(&brand_new, &existing),
            ImportConflict::New
        );
        assert_eq!(detect_import_conflict(&local, &[]), ImportConflict::New);

        // Mismo contenido: con el mismo id o con otros identificadores.
        assert_eq!(
            detect_import_conflict(&local, &existing),
            ImportConflict::Identical {
                existing_recipe_id: local.id.clone()
            }
        );
        assert_eq!(
            detect_import_conflict(&local.rekeyed_copy(), &existing),
            ImportConflict::Identical {
                existing_recipe_id: local.id.clone()
            }
        );

        // Mismo id con cambios.
        let mut adjusted = local.clone();
        adjusted.servings_base = 6;
        assert_eq!(
            detect_import_conflict(&adjusted, &existing),
            ImportConflict::Changed {
                existing_recipe_id: local.id.clone(),
                existing_title: local.title.clone(),
                matched_by: ConflictMatch::RecipeId,
            }
        );

        // Otro id, mismo título, con cambios.
        let adjusted_other_id = adjusted.rekeyed_copy();
        assert_eq!(
            detect_import_conflict(&adjusted_other_id, &existing),
            ImportConflict::Changed {
                existing_recipe_id: local.id.clone(),
                existing_title: local.title.clone(),
                matched_by: ConflictMatch::SlugAndTitle,
            }
        );

        // Con la variante ya guardada, la misma versión ajustada es un duplicado de la variante,
        // y una tercera versión se compara contra la receta original, no contra la variante.
        let saved_variant = adjusted.rekeyed_copy();
        let with_variant = [
            ExistingRecipeRef {
                doc: &saved_variant,
                variant_of_recipe_id: Some(local.id.as_str()),
            },
            ExistingRecipeRef {
                doc: &local,
                variant_of_recipe_id: None,
            },
        ];
        assert_eq!(
            detect_import_conflict(&adjusted, &with_variant),
            ImportConflict::Identical {
                existing_recipe_id: saved_variant.id.clone()
            }
        );
        let mut third_version = local.rekeyed_copy();
        third_version.cook_minutes = 35;
        assert_eq!(
            detect_import_conflict(&third_version, &with_variant),
            ImportConflict::Changed {
                existing_recipe_id: local.id.clone(),
                existing_title: local.title.clone(),
                matched_by: ConflictMatch::SlugAndTitle,
            }
        );

        // Una variante renombrada sigue contando como candidata de su receta original.
        let mut renamed_variant = adjusted.rekeyed_copy();
        renamed_variant.title = "Tortilla versión de Mamá".to_string();
        let mut incoming_same_as_renamed = renamed_variant.rekeyed_copy();
        incoming_same_as_renamed.id = local.id.clone();
        let with_renamed = [
            ExistingRecipeRef {
                doc: &local,
                variant_of_recipe_id: None,
            },
            ExistingRecipeRef {
                doc: &renamed_variant,
                variant_of_recipe_id: Some(local.id.as_str()),
            },
        ];
        assert_eq!(
            detect_import_conflict(&incoming_same_as_renamed, &with_renamed),
            ImportConflict::Identical {
                existing_recipe_id: renamed_variant.id.clone()
            }
        );
    }

    #[test]
    fn import_plan_applies_the_three_user_options() {
        let local = sample_recipe();
        let mut incoming = local.clone();
        incoming.servings_base = 8;

        assert_eq!(
            plan_import(&incoming, &ImportConflict::New, None),
            ImportPlan::SaveNew {
                doc: incoming.clone()
            }
        );
        assert_eq!(
            plan_import(
                &incoming,
                &ImportConflict::Identical {
                    existing_recipe_id: "x".to_string()
                },
                Some(ImportResolution::UpdateExisting)
            ),
            ImportPlan::SkipIdentical {
                existing_recipe_id: "x".to_string()
            }
        );

        let changed = ImportConflict::Changed {
            existing_recipe_id: local.id.clone(),
            existing_title: local.title.clone(),
            matched_by: ConflictMatch::RecipeId,
        };
        assert_eq!(
            plan_import(&incoming, &changed, None),
            ImportPlan::NeedsResolution {
                existing_recipe_id: local.id.clone(),
                existing_title: local.title.clone(),
            }
        );
        assert_eq!(
            plan_import(&incoming, &changed, Some(ImportResolution::Cancel)),
            ImportPlan::Cancel
        );

        match plan_import(
            &incoming,
            &changed,
            Some(ImportResolution::SaveAsFamilyVariant),
        ) {
            ImportPlan::SaveAsVariant {
                doc,
                variant_of_recipe_id,
            } => {
                assert_eq!(variant_of_recipe_id, local.id);
                assert_ne!(doc.id, local.id);
                assert!(doc.has_same_content_ignoring_ids(&incoming));
            }
            other => panic!("se esperaba SaveAsVariant, recibido {other:?}"),
        }

        // Mismo id: la receta entrante se guarda sin tocar. Otro id: se guarda bajo el id local.
        assert_eq!(
            plan_import(&incoming, &changed, Some(ImportResolution::UpdateExisting)),
            ImportPlan::UpdateExisting {
                doc: incoming.clone(),
                existing_recipe_id: local.id.clone(),
            }
        );
        let from_other_device = incoming.rekeyed_copy();
        match plan_import(
            &from_other_device,
            &changed,
            Some(ImportResolution::UpdateExisting),
        ) {
            ImportPlan::UpdateExisting {
                doc,
                existing_recipe_id,
            } => {
                assert_eq!(existing_recipe_id, local.id);
                assert_eq!(doc.id, local.id);
                assert!(doc.has_same_content_ignoring_ids(&incoming));
            }
            other => panic!("se esperaba UpdateExisting, recibido {other:?}"),
        }
    }

    #[test]
    fn nfd_text_normalizes_like_nfc() {
        // "albóndigas con pimentón" con las tildes como caracteres combinantes (U+0301).
        assert_eq!(
            normalize_search_text("albo\u{301}ndigas con pimento\u{301}n"),
            "albondigas con pimenton"
        );
        assert_eq!(
            normalize_search_text("albo\u{301}ndigas con pimento\u{301}n"),
            normalize_search_text("albóndigas con pimentón")
        );
        // La eñe descompuesta ("n" + U+0303) y la diéresis ("u" + U+0308) coinciden con NFC.
        assert_eq!(
            normalize_search_text("can\u{303}a y pingu\u{308}ino"),
            normalize_search_text("caña y pingüino")
        );
        assert_eq!(normalize_search_text("N\u{303}OQUIS"), "noquis");
    }

    #[test]
    fn nfd_title_slugifies_like_nfc() {
        assert_eq!(slugify("Pure\u{301} de calabaza"), "pure-de-calabaza");
        assert_eq!(
            slugify("Pure\u{301} de calabaza"),
            slugify("Puré de calabaza")
        );
    }
}
