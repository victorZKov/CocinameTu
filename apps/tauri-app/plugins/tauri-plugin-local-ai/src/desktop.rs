use std::marker::PhantomData;
use std::sync::{Arc, Mutex};

use recetario_domain::{
    BookOutline, LocalAiCapability, LocalAiError, OnDeviceAssistant, RecipeDocV1,
};
use tauri::plugin::PluginApi;
use tauri::{AppHandle, Runtime};

/// Asistente por defecto en escritorio (Linux/macOS) cuando no hay NPU móvil del SO:
/// declara `LocalAiCapability::Unavailable` para activar de inmediato el motor determinista en Rust.
#[derive(Debug, Clone)]
pub struct DesktopUnavailableAssistant {
    reason: String,
}

impl Default for DesktopUnavailableAssistant {
    fn default() -> Self {
        Self {
            reason: "Entorno de escritorio sin NPU móvil; activo fallback determinista en Rust"
                .to_string(),
        }
    }
}

impl DesktopUnavailableAssistant {
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

impl OnDeviceAssistant for DesktopUnavailableAssistant {
    fn capability(&self) -> LocalAiCapability {
        LocalAiCapability::Unavailable(self.reason.clone())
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

/// Respuestas configuradas cuando `SimulatedAiMode` simula un LLM local activo.
#[derive(Debug, Clone)]
pub struct SimulatedAvailableConfig {
    pub capability: LocalAiCapability,
    pub recipe_response: Result<RecipeDocV1, LocalAiError>,
    pub tips_response: Result<Vec<String>, LocalAiError>,
    pub outline_response: Result<BookOutline, LocalAiError>,
}

/// Comportamiento configurable para pruebas de contrato de `OnDeviceAssistant` en CI (Ubuntu/macOS)
/// simulando `AppleFoundationModels`, `AndroidGeminiNano`, `BatteryQuotaExceeded`, `ContextWindowExceeded`,
/// `SchemaValidationFailed` y `Unavailable`.
#[derive(Debug, Clone)]
pub enum SimulatedAiMode {
    Unavailable(String),
    Available(Box<SimulatedAvailableConfig>),
}

impl SimulatedAiMode {
    pub fn available(
        capability: LocalAiCapability,
        recipe_response: Result<RecipeDocV1, LocalAiError>,
        tips_response: Result<Vec<String>, LocalAiError>,
        outline_response: Result<BookOutline, LocalAiError>,
    ) -> Self {
        Self::Available(Box::new(SimulatedAvailableConfig {
            capability,
            recipe_response,
            tips_response,
            outline_response,
        }))
    }
}

#[derive(Debug, Clone)]
pub struct SimulatedOnDeviceAssistant {
    mode: Arc<Mutex<SimulatedAiMode>>,
}

impl Default for SimulatedOnDeviceAssistant {
    fn default() -> Self {
        Self::unavailable("Simulador en estado Unavailable por defecto")
    }
}

impl SimulatedOnDeviceAssistant {
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            mode: Arc::new(Mutex::new(SimulatedAiMode::Unavailable(reason.into()))),
        }
    }

    pub fn with_mode(mode: SimulatedAiMode) -> Self {
        Self {
            mode: Arc::new(Mutex::new(mode)),
        }
    }

    pub fn set_mode(&self, new_mode: SimulatedAiMode) -> Result<(), String> {
        let mut guard = self.mode.lock().map_err(|e| e.to_string())?;
        *guard = new_mode;
        Ok(())
    }
}

impl OnDeviceAssistant for SimulatedOnDeviceAssistant {
    fn capability(&self) -> LocalAiCapability {
        let Ok(guard) = self.mode.lock() else {
            return LocalAiCapability::Unavailable("mutex poisoned".to_string());
        };
        match &*guard {
            SimulatedAiMode::Unavailable(reason) => LocalAiCapability::Unavailable(reason.clone()),
            SimulatedAiMode::Available(cfg) => cfg.capability.clone(),
        }
    }

    fn structure_ocr_recipe(&self, _clean_ocr_text: &str) -> Result<RecipeDocV1, LocalAiError> {
        let guard = self.mode.lock().map_err(|_| LocalAiError::NotSupported)?;
        match &*guard {
            SimulatedAiMode::Unavailable(_) => Err(LocalAiError::NotSupported),
            SimulatedAiMode::Available(cfg) => cfg.recipe_response.clone(),
        }
    }

    fn polish_improvement_tips(
        &self,
        _recipe: &RecipeDocV1,
        _rule_hints: &[String],
    ) -> Result<Vec<String>, LocalAiError> {
        let guard = self.mode.lock().map_err(|_| LocalAiError::NotSupported)?;
        match &*guard {
            SimulatedAiMode::Unavailable(_) => Err(LocalAiError::NotSupported),
            SimulatedAiMode::Available(cfg) => cfg.tips_response.clone(),
        }
    }

    fn organize_book_chapters(
        &self,
        _compact_catalog: &str,
        _user_theme: &str,
    ) -> Result<BookOutline, LocalAiError> {
        let guard = self.mode.lock().map_err(|_| LocalAiError::NotSupported)?;
        match &*guard {
            SimulatedAiMode::Unavailable(_) => Err(LocalAiError::NotSupported),
            SimulatedAiMode::Available(cfg) => cfg.outline_response.clone(),
        }
    }
}

pub struct LocalAi<R: Runtime> {
    assistant: DesktopUnavailableAssistant,
    _marker: PhantomData<fn() -> R>,
}

pub fn init<R: Runtime, C: serde::de::DeserializeOwned>(
    _app: &AppHandle<R>,
    _api: PluginApi<R, C>,
) -> Result<LocalAi<R>, Box<dyn std::error::Error>> {
    Ok(LocalAi {
        assistant: DesktopUnavailableAssistant::default(),
        _marker: PhantomData,
    })
}

impl<R: Runtime> LocalAi<R> {
    pub const fn assistant(&self) -> &DesktopUnavailableAssistant {
        &self.assistant
    }
}
