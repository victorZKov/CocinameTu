#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

pub mod local_ai;

use std::fmt;
use std::str::FromStr;

pub use local_ai::{
    BookChapterPlan, BookOutline, LocalAiCapability, LocalAiError, OnDeviceAssistant,
    MAX_BOOK_OUTLINE_CATALOG_LINES, MAX_LOCAL_AI_OCR_CHARS,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

pub const RECIPE_SCHEMA_VERSION_V1: u8 = 1;
pub const MAX_SERVINGS: u8 = 100;
pub const MAX_FLAVOR_SCORE: u8 = 5;
pub const MAX_TEMPERATURE_CELSIUS: u16 = 500;

/// Errores tipados y serializables del dominio (aptos para frontera Tauri / Wasm).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum DomainError {
    #[error("versión de esquema no soportada: {0} (se esperaba 1)")]
    UnsupportedSchemaVersion(u8),

    #[error("el identificador de la receta no puede estar vacío")]
    EmptyRecipeId,

    #[error("el título de la receta no puede estar vacío ni superar 300 caracteres")]
    InvalidTitle,

    #[error("las raciones deben estar entre 1 y 100 (recibido: {0})")]
    InvalidServings(u8),

    #[error("la puntuación de sabor '{dimension}' ({score}) supera el máximo permitido (5)")]
    FlavorScoreOutOfRange { dimension: String, score: u8 },

    #[error("la receta debe contener al menos un ingrediente")]
    EmptyIngredients,

    #[error("el ingrediente en posición {index} es inválido: {reason}")]
    InvalidIngredient { index: usize, reason: String },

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
}

impl SourceType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OcrPhoto => "ocr_photo",
            Self::Url => "url",
            Self::Manual => "manual",
            Self::Shared => "shared",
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
            Some(
                "Cantidad de baño de fritura mantenida fija: ajusta únicamente si cambias el diámetro del recipiente."
                    .to_string(),
            )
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
    pub notices: Vec<String>,
}

impl RecipeDocV1 {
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
        self.flavors.validate()?;

        if self.ingredients.is_empty() {
            return Err(DomainError::EmptyIngredients);
        }
        for (idx, ingredient) in self.ingredients.iter().enumerate() {
            ingredient.validate(idx)?;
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
            updated.quantity_value = ing.quantity_value.map(|q| round_culinary(q * factor));
            updated.normalized_grams = ing.normalized_grams.map(|g| round_culinary(g * factor));

            scaled_ingredients.push(ScaledIngredient {
                item: updated,
                applied_factor: factor,
                culinary_notice: notice,
            });
        }

        Ok(ScaledRecipe {
            base_servings: self.servings_base,
            target_servings,
            ingredients: scaled_ingredients,
            notices,
        })
    }

    /// Genera un slug URL-safe determinista a partir del título.
    pub fn slug(&self) -> String {
        slugify(&self.title)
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

/// Elimina tildes/diacríticos comunes del español y lenguas europeas manteniendo la base ASCII.
pub fn strip_diacritics(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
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
        assert_eq!(scaled.notices.len(), 1);
    }
}
