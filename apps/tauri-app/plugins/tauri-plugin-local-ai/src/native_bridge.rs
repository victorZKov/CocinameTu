use recetario_domain::{
    new_uuid_v7, Difficulty, DishCategory, FlavorProfile, IngredientItem, LocalAiCapability,
    LocalAiError, RecipeDocV1, ScalingMode, StepItem, RECIPE_SCHEMA_VERSION_V1,
};
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeCapabilityResponse {
    pub available: bool,
    pub reason: Option<String>,
}

/// Ingrediente devuelto por los puentes móviles sin requerir `id` generado por el modelo.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct NativeStructuredIngredient {
    pub display_text: String,
    #[serde(default)]
    pub canonical_food_id: Option<String>,
    #[serde(default)]
    pub quantity_value: Option<f64>,
    #[serde(default)]
    pub quantity_unit: Option<String>,
    #[serde(default)]
    pub normalized_grams: Option<f64>,
    #[serde(default)]
    pub scaling_mode: ScalingMode,
    #[serde(default)]
    pub optional: bool,
}

/// Paso devuelto por los puentes móviles antes de validar la receta en dominio.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct NativeStructuredStep {
    pub step_number: u16,
    pub instruction: String,
    #[serde(default)]
    pub timer_seconds: Option<u32>,
    #[serde(default)]
    pub temperature_celsius: Option<u16>,
}

/// Salida estructurada del modelo nativo sin `id` ni `schema_version`, validada en Rust.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct NativeStructuredRecipe {
    pub title: String,
    #[serde(default)]
    pub author_note: Option<String>,
    pub servings_base: u8,
    #[serde(default)]
    pub prep_minutes: u16,
    #[serde(default)]
    pub cook_minutes: u16,
    #[serde(default)]
    pub difficulty: Difficulty,
    #[serde(default)]
    pub category: DishCategory,
    #[serde(default)]
    pub flavors: FlavorProfile,
    pub ingredients: Vec<NativeStructuredIngredient>,
    pub steps: Vec<NativeStructuredStep>,
}

impl NativeStructuredRecipe {
    /// Construye un `RecipeDocV1` con `id` y `schema_version` asignados en Rust y valida invariantes.
    pub fn into_recipe_doc(self) -> Result<RecipeDocV1, LocalAiError> {
        let doc = RecipeDocV1 {
            schema_version: RECIPE_SCHEMA_VERSION_V1,
            id: new_uuid_v7(),
            title: self.title,
            author_note: self.author_note,
            servings_base: self.servings_base,
            prep_minutes: self.prep_minutes,
            cook_minutes: self.cook_minutes,
            difficulty: self.difficulty,
            category: self.category,
            flavors: self.flavors,
            ingredients: self
                .ingredients
                .into_iter()
                .map(|ing| IngredientItem {
                    id: new_uuid_v7(),
                    display_text: ing.display_text,
                    canonical_food_id: ing.canonical_food_id,
                    quantity_value: ing.quantity_value,
                    quantity_unit: ing.quantity_unit,
                    normalized_grams: ing.normalized_grams,
                    scaling_mode: ing.scaling_mode,
                    optional: ing.optional,
                })
                .collect(),
            steps: self
                .steps
                .into_iter()
                .map(|step| StepItem {
                    step_number: step.step_number,
                    instruction: step.instruction,
                    timer_seconds: step.timer_seconds,
                    temperature_celsius: step.temperature_celsius,
                })
                .collect(),
        };
        doc.validate()
            .map_err(|e| LocalAiError::SchemaValidationFailed(e.to_string()))?;
        Ok(doc)
    }
}

/// Convierte la respuesta nativa de `capability` en `LocalAiCapability`.
#[must_use]
pub fn map_native_capability(
    resp: NativeCapabilityResponse,
    platform_capability: LocalAiCapability,
) -> LocalAiCapability {
    if resp.available {
        return platform_capability;
    }

    let reason = match resp.reason.as_deref() {
        Some("not_implemented") => {
            "not_implemented: puente Android Gemini Nano pendiente de integración".to_string()
        }
        Some(other) if !other.trim().is_empty() => other.to_string(),
        _ => "modelo local del sistema no disponible".to_string(),
    };
    LocalAiCapability::Unavailable(reason)
}

#[must_use]
pub fn map_mobile_error_string(raw: &str) -> LocalAiError {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("battery_quota_exceeded") {
        LocalAiError::BatteryQuotaExceeded
    } else if lower.contains("context_window_exceeded") {
        LocalAiError::ContextWindowExceeded
    } else if lower.contains("not_supported") {
        LocalAiError::NotSupported
    } else if lower.contains("schema_validation_failed") {
        LocalAiError::SchemaValidationFailed(raw.to_string())
    } else if lower.contains("quota") || lower.contains("battery") || lower.contains("thermal") {
        LocalAiError::BatteryQuotaExceeded
    } else if lower.contains("context") || lower.contains("token") {
        LocalAiError::ContextWindowExceeded
    } else if lower.contains("unavailable") {
        LocalAiError::NotSupported
    } else {
        LocalAiError::SchemaValidationFailed(raw.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn not_implemented_capability_maps_to_unavailable() {
        let json = r#"{"available":false,"reason":"not_implemented"}"#;
        let parsed: NativeCapabilityResponse =
            serde_json::from_str(json).expect("valid native capability json");
        let mapped = map_native_capability(parsed, LocalAiCapability::AndroidGeminiNano);
        assert!(!mapped.is_available());
        assert!(matches!(
            mapped,
            LocalAiCapability::Unavailable(ref reason) if reason.contains("not_implemented")
        ));
    }

    #[test]
    fn available_capability_maps_to_platform_kind() {
        let parsed = NativeCapabilityResponse {
            available: true,
            reason: None,
        };
        assert_eq!(
            map_native_capability(parsed, LocalAiCapability::AndroidGeminiNano),
            LocalAiCapability::AndroidGeminiNano
        );
    }

    #[test]
    fn missing_reason_uses_default_unavailable_message() {
        let parsed = NativeCapabilityResponse {
            available: false,
            reason: None,
        };
        assert_eq!(
            map_native_capability(parsed, LocalAiCapability::AppleFoundationModels),
            LocalAiCapability::Unavailable("modelo local del sistema no disponible".to_string())
        );
    }

    #[test]
    fn native_structured_recipe_maps_to_recipe_doc() {
        let native_json = r#"{
            "title": "Crema de calabaza casera",
            "author_note": "Receta de otoño",
            "servings_base": 4,
            "prep_minutes": 10,
            "cook_minutes": 25,
            "difficulty": "easy",
            "category": "soup",
            "flavors": {
                "sweet": 2,
                "salty": 2,
                "sour": 0,
                "bitter": 0,
                "umami": 2,
                "spicy": 0
            },
            "ingredients": [
                {
                    "display_text": "600 g de calabaza",
                    "quantity_value": 600.0,
                    "quantity_unit": "g",
                    "scaling_mode": "linear",
                    "optional": false
                },
                {
                    "display_text": "1 pizca de nuez moscada",
                    "quantity_value": 1.0,
                    "quantity_unit": "pizca",
                    "scaling_mode": "sublinear_spice",
                    "optional": true
                }
            ],
            "steps": [
                {
                    "step_number": 1,
                    "instruction": "Cocer la calabaza 25 minutos y triturar.",
                    "timer_seconds": 1500,
                    "temperature_celsius": null
                }
            ]
        }"#;

        let native: NativeStructuredRecipe =
            serde_json::from_str(native_json).expect("valid native structured recipe");
        let doc = native
            .into_recipe_doc()
            .expect("native recipe converts into valid RecipeDocV1");

        assert_eq!(doc.schema_version, RECIPE_SCHEMA_VERSION_V1);
        assert!(!doc.id.is_empty());
        assert_eq!(doc.ingredients.len(), 2);
        assert!(!doc.ingredients[0].id.is_empty());
        assert_ne!(doc.ingredients[0].id, doc.ingredients[1].id);
        assert_eq!(doc.validate(), Ok(()));
    }

    #[test]
    fn fixed_swift_error_codes_map_without_localized_text() {
        assert_eq!(
            map_mobile_error_string("context_window_exceeded"),
            LocalAiError::ContextWindowExceeded
        );
        assert_eq!(
            map_mobile_error_string("battery_quota_exceeded"),
            LocalAiError::BatteryQuotaExceeded
        );
        assert_eq!(
            map_mobile_error_string("not_supported"),
            LocalAiError::NotSupported
        );
        assert_eq!(
            map_mobile_error_string("schema_validation_failed"),
            LocalAiError::SchemaValidationFailed("schema_validation_failed".to_string())
        );
        // Incluso con texto traducido adjunto, los códigos fijos dominan sin depender del idioma
        assert_eq!(
            map_mobile_error_string("schema_validation_failed: ventana o contexto en español"),
            LocalAiError::SchemaValidationFailed(
                "schema_validation_failed: ventana o contexto en español".to_string()
            )
        );
    }
}
