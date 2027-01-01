use recetario_domain::{LocalAiCapability, LocalAiError};
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeCapabilityResponse {
    pub available: bool,
    pub reason: Option<String>,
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
}
