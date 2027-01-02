use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::RecipeDocV1;

/// Límite estricto de caracteres de entrada OCR limpia hacia LLMs móviles (`SPEC.md` §5.2).
pub const MAX_LOCAL_AI_OCR_CHARS: usize = 2_500;

/// Límite máximo de líneas `"id|título|categoría"` por lote para organizar capítulos (`SPEC.md` §5.2).
pub const MAX_BOOK_OUTLINE_CATALOG_LINES: usize = 60;

/// Capacidad de IA generativa local del sistema operativo (`SPEC.md` §5.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "provider", content = "reason", rename_all = "snake_case")]
pub enum LocalAiCapability {
    /// iOS 26+ con Apple Intelligence (`FoundationModels`) disponible y activo.
    AppleFoundationModels,
    /// Android con AICore / ML Kit GenAI (`Gemini Nano`) descargado en el dispositivo.
    AndroidGeminiNano,
    /// Hardware antiguo, desactivado por el usuario, escritorio sin NPU o Web.
    Unavailable(String),
}

impl LocalAiCapability {
    pub const fn is_available(&self) -> bool {
        matches!(self, Self::AppleFoundationModels | Self::AndroidGeminiNano)
    }
}

/// Errores tipados del contrato de asistente en el dispositivo (`SPEC.md` §5.2).
/// Cualquiera de estos errores dispara degradación inmediata y transparente hacia Rust determinista.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum LocalAiError {
    #[error("el dispositivo o sistema operativo no soporta LLM local")]
    NotSupported,

    #[error("cuota de batería o temperatura excedida en el motor móvil (AICore): activando fallback en Rust")]
    BatteryQuotaExceeded,

    #[error("ventana de contexto móvil superada (> ~3.500 tokens o entrada > límite seguro)")]
    ContextWindowExceeded,

    #[error("la salida estructurada del modelo local no superó la validación de esquema: {0}")]
    SchemaValidationFailed(String),
}

/// Capítulo propuesto para un proyecto editorial de libro de recetas (`SPEC.md` §5.2 y §6.5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookChapterPlan {
    pub title: String,
    pub subtitle: Option<String>,
    pub recipe_ids: Vec<String>,
}

/// Esquema completo de capítulos ordenados para confección del libro familiar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookOutline {
    pub book_title_suggestion: Option<String>,
    pub chapters: Vec<BookChapterPlan>,
}

impl BookOutline {
    /// Verifica que el esquema no esté vacío, que cada capítulo tenga título y que no se haya perdido
    /// ni inventado ningún identificador de receta respecto al catálogo de entrada.
    pub fn validate_against_ids(&self, expected_ids: &[String]) -> Result<(), LocalAiError> {
        let covered = self.validate_selection(expected_ids)?;
        if covered != expected_ids.len() {
            return Err(LocalAiError::SchemaValidationFailed(format!(
                "cobertura incompleta de recetas en BookOutline: {covered} de {}",
                expected_ids.len()
            )));
        }

        Ok(())
    }

    /// Como `validate_against_ids`, pero admite que falten recetas: la persona elige cuáles pone en
    /// el libro. Devuelve cuántas ha puesto.
    pub fn validate_selection(&self, known_ids: &[String]) -> Result<usize, LocalAiError> {
        if self.chapters.is_empty() {
            return Err(LocalAiError::SchemaValidationFailed(
                "BookOutline sin capítulos".to_string(),
            ));
        }

        let mut seen = Vec::with_capacity(known_ids.len());
        for ch in &self.chapters {
            if ch.title.trim().is_empty() {
                return Err(LocalAiError::SchemaValidationFailed(
                    "capítulo con título vacío".to_string(),
                ));
            }
            if ch.recipe_ids.is_empty() {
                return Err(LocalAiError::SchemaValidationFailed(format!(
                    "el capítulo '{}' no contiene recetas",
                    ch.title
                )));
            }
            for id in &ch.recipe_ids {
                if !known_ids.contains(id) {
                    return Err(LocalAiError::SchemaValidationFailed(format!(
                        "id de receta desconocido en capítulo: '{id}'"
                    )));
                }
                if seen.contains(id) {
                    return Err(LocalAiError::SchemaValidationFailed(format!(
                        "id de receta duplicado en esquema: '{id}'"
                    )));
                }
                seen.push(id.clone());
            }
        }

        Ok(seen.len())
    }
}

/// Contrato universal de IA generativa 100 % local en el dispositivo (`SPEC.md` §5.2).
pub trait OnDeviceAssistant: Send + Sync {
    /// Informa de la capacidad local actual del dispositivo sin realizar llamadas de red.
    fn capability(&self) -> LocalAiCapability;

    /// Convierte texto OCR limpio (máx. `2.500` caracteres) en un borrador `RecipeDocV1`.
    fn structure_ocr_recipe(&self, clean_ocr_text: &str) -> Result<RecipeDocV1, LocalAiError>;

    /// Redacta consejos naturales a partir de hechos y sustituciones deterministas ya verificadas.
    fn polish_improvement_tips(
        &self,
        recipe: &RecipeDocV1,
        rule_hints: &[String],
    ) -> Result<Vec<String>, LocalAiError>;

    /// Ordena un lote compacto (máx. `60` líneas `"id|título|categoría"`) en capítulos coherentes.
    fn organize_book_chapters(
        &self,
        compact_catalog: &str,
        user_theme: &str,
    ) -> Result<BookOutline, LocalAiError>;
}
