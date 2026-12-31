use recetario_domain::{
    BookOutline, LocalAiCapability, LocalAiError, OnDeviceAssistant, RecipeDocV1,
    MAX_BOOK_OUTLINE_CATALOG_LINES, MAX_LOCAL_AI_OCR_CHARS,
};
use serde::{Deserialize, Serialize};
use tauri::plugin::{PluginApi, PluginHandle};
use tauri::{AppHandle, Runtime};

#[cfg(target_os = "android")]
const PLUGIN_IDENTIFIER: &str = "app.cocinametu.localai";

#[cfg(target_os = "ios")]
tauri::ios_plugin_binding!(init_plugin_local_ai);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NativeCapabilityResponse {
    available: bool,
    reason: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct StructureOcrArgs<'a> {
    clean_ocr_text: &'a str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PolishTipsArgs<'a> {
    recipe_title: &'a str,
    rule_hints: &'a [String],
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PolishTipsResponse {
    tips: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OrganizeBookArgs<'a> {
    compact_catalog: &'a str,
    user_theme: &'a str,
}

pub struct MobileNativeAssistant<R: Runtime>(PluginHandle<R>);

impl<R: Runtime> MobileNativeAssistant<R> {
    pub const fn new(handle: PluginHandle<R>) -> Self {
        Self(handle)
    }
}

impl<R: Runtime> OnDeviceAssistant for MobileNativeAssistant<R> {
    fn capability(&self) -> LocalAiCapability {
        match self
            .0
            .run_mobile_plugin::<NativeCapabilityResponse>("capability", ())
        {
            Ok(resp) if resp.available => {
                #[cfg(target_os = "ios")]
                return LocalAiCapability::AppleFoundationModels;
                #[cfg(target_os = "android")]
                return LocalAiCapability::AndroidGeminiNano;
            }
            Ok(resp) => LocalAiCapability::Unavailable(
                resp.reason
                    .unwrap_or_else(|| "modelo local del sistema no disponible".to_string()),
            ),
            Err(err) => LocalAiCapability::Unavailable(err.to_string()),
        }
    }

    fn structure_ocr_recipe(&self, clean_ocr_text: &str) -> Result<RecipeDocV1, LocalAiError> {
        if clean_ocr_text.chars().count() > MAX_LOCAL_AI_OCR_CHARS {
            return Err(LocalAiError::ContextWindowExceeded);
        }
        self.0
            .run_mobile_plugin("structureOcrRecipe", StructureOcrArgs { clean_ocr_text })
            .map_err(|e| map_mobile_error_string(&e.to_string()))
    }

    fn polish_improvement_tips(
        &self,
        recipe: &RecipeDocV1,
        rule_hints: &[String],
    ) -> Result<Vec<String>, LocalAiError> {
        let resp: PolishTipsResponse = self
            .0
            .run_mobile_plugin(
                "polishImprovementTips",
                PolishTipsArgs {
                    recipe_title: &recipe.title,
                    rule_hints,
                },
            )
            .map_err(|e| map_mobile_error_string(&e.to_string()))?;
        Ok(resp.tips)
    }

    fn organize_book_chapters(
        &self,
        compact_catalog: &str,
        user_theme: &str,
    ) -> Result<BookOutline, LocalAiError> {
        if compact_catalog.lines().count() > MAX_BOOK_OUTLINE_CATALOG_LINES {
            return Err(LocalAiError::ContextWindowExceeded);
        }
        self.0
            .run_mobile_plugin(
                "organizeBookChapters",
                OrganizeBookArgs {
                    compact_catalog,
                    user_theme,
                },
            )
            .map_err(|e| map_mobile_error_string(&e.to_string()))
    }
}

pub fn map_mobile_error_string(raw: &str) -> LocalAiError {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("battery_quota_exceeded")
        || lower.contains("quota")
        || lower.contains("battery")
        || lower.contains("thermal")
    {
        LocalAiError::BatteryQuotaExceeded
    } else if lower.contains("context_window_exceeded")
        || lower.contains("context")
        || lower.contains("token")
    {
        LocalAiError::ContextWindowExceeded
    } else if lower.contains("not_supported") || lower.contains("unavailable") {
        LocalAiError::NotSupported
    } else {
        LocalAiError::SchemaValidationFailed(raw.to_string())
    }
}

pub struct LocalAi<R: Runtime> {
    assistant: MobileNativeAssistant<R>,
}

pub fn init<R: Runtime, C: serde::de::DeserializeOwned>(
    _app: &AppHandle<R>,
    api: PluginApi<R, C>,
) -> Result<LocalAi<R>, Box<dyn std::error::Error>> {
    #[cfg(target_os = "android")]
    let handle = api.register_android_plugin(PLUGIN_IDENTIFIER, "LocalAiPlugin")?;
    #[cfg(target_os = "ios")]
    let handle = api.register_ios_plugin(init_plugin_local_ai)?;
    Ok(LocalAi {
        assistant: MobileNativeAssistant::new(handle),
    })
}

impl<R: Runtime> LocalAi<R> {
    pub const fn assistant(&self) -> &MobileNativeAssistant<R> {
        &self.assistant
    }
}
