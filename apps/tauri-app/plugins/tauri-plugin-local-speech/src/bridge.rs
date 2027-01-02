//! Formato de los mensajes entre Rust y el código nativo (Swift en iOS, Kotlin en Android).
//!
//! El código nativo solo abre el micrófono y entrega lo que reconoce el motor del sistema. Las
//! claves van en `camelCase`; los valores de `availability`, `engine`, `type` y `code` son los
//! mismos textos en `snake_case` que usa el contrato con la webview.

use serde::{Deserialize, Serialize};

use crate::models::{LocalSpeechError, SpeechAvailability, SpeechEngineKind, SpeechStatus};
use crate::session::{EngineSignal, FinalText};

/// Argumentos de los comandos nativos `status` y `prepareModel`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LocaleArgs<'a> {
    pub locale: &'a str,
}

/// Argumentos del comando nativo `startCapture`. `channel` es el canal por el que llegan las señales.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StartCaptureArgs<'a, C: Serialize> {
    pub locale: &'a str,
    pub capture_id: u64,
    pub channel: C,
}

/// Argumentos del comando nativo `continueRecognition`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContinueRecognitionArgs {
    pub capture_id: u64,
}

/// Argumentos del comando nativo `stopCapture`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StopCaptureArgs {
    pub finalize: bool,
}

/// Respuesta de los comandos nativos `status` y `prepareModel`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeStatus {
    pub availability: SpeechAvailability,
    pub locale: String,
    #[serde(default)]
    pub engine: Option<SpeechEngineKind>,
    #[serde(default)]
    pub on_device: bool,
}

impl From<NativeStatus> for SpeechStatus {
    fn from(native: NativeStatus) -> Self {
        // Sin motor no hay nada que transcriba en el dispositivo, diga lo que diga el campo.
        let on_device = native.on_device && native.engine.is_some();
        Self {
            availability: native.availability,
            locale: native.locale,
            engine: native.engine,
            on_device,
        }
    }
}

/// Respuesta del comando nativo `startCapture`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeCaptureStarted {
    pub engine: SpeechEngineKind,
}

/// Respuesta del comando nativo `stopCapture`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeCaptureStopped {
    #[serde(default)]
    pub final_text: Option<String>,
    #[serde(default)]
    pub confidence: Option<f32>,
}

impl NativeCaptureStopped {
    pub(crate) fn into_final_text(self) -> Option<FinalText> {
        let confidence = self.confidence;
        self.final_text
            .filter(|text| !text.trim().is_empty())
            .map(|text| FinalText { text, confidence })
    }
}

/// Mensaje que el código nativo envía por el canal mientras el micrófono está abierto.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeSignal {
    pub capture_id: u64,
    #[serde(flatten)]
    pub signal: EngineSignal,
}

/// Lee un mensaje del canal nativo. Devuelve `None` si no tiene el formato esperado.
pub(crate) fn parse_native_signal(json: &str) -> Option<NativeSignal> {
    serde_json::from_str(json).ok()
}

/// Convierte el rechazo de un comando nativo en un error tipado, según su `code`.
pub(crate) fn map_native_rejection(code: Option<&str>, message: Option<&str>) -> LocalSpeechError {
    let detail = message.unwrap_or_default().to_string();
    match code {
        Some("permission_denied") => LocalSpeechError::PermissionDenied,
        Some("speech_permission_denied") => LocalSpeechError::SpeechPermissionDenied,
        Some("model_missing") => LocalSpeechError::ModelMissing,
        Some("unsupported") => LocalSpeechError::Unsupported,
        Some("engine_failure") => LocalSpeechError::EngineFailure(detail),
        Some(other) => LocalSpeechError::MobileBridge(format!("[{other}] {detail}")),
        None => LocalSpeechError::MobileBridge(detail),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::SpeechErrorCode;
    use serde_json::json;

    #[test]
    fn native_command_arguments_use_camel_case_keys() {
        assert_eq!(
            serde_json::to_value(LocaleArgs { locale: "es-ES" }).expect("locale args"),
            json!({ "locale": "es-ES" })
        );
        assert_eq!(
            serde_json::to_value(StartCaptureArgs {
                locale: "es-ES",
                capture_id: 7,
                channel: "__CHANNEL__:3",
            })
            .expect("start args"),
            json!({ "locale": "es-ES", "captureId": 7, "channel": "__CHANNEL__:3" })
        );
        assert_eq!(
            serde_json::to_value(ContinueRecognitionArgs { capture_id: 7 }).expect("continue args"),
            json!({ "captureId": 7 })
        );
        assert_eq!(
            serde_json::to_value(StopCaptureArgs { finalize: true }).expect("stop args"),
            json!({ "finalize": true })
        );
    }

    #[test]
    fn native_status_maps_to_contract_status() {
        let native: NativeStatus = serde_json::from_value(json!({
            "availability": "model_download_required",
            "locale": "es-ES",
            "engine": "ios_speech_analyzer",
            "onDevice": true
        }))
        .expect("native status");
        assert_eq!(
            SpeechStatus::from(native),
            SpeechStatus {
                availability: SpeechAvailability::ModelDownloadRequired,
                locale: "es-ES".to_string(),
                engine: Some(SpeechEngineKind::IosSpeechAnalyzer),
                on_device: true,
            }
        );

        let unsupported: NativeStatus = serde_json::from_value(json!({
            "availability": "unsupported",
            "locale": "es-ES",
            "engine": null,
            "onDevice": true
        }))
        .expect("unsupported status");
        let status = SpeechStatus::from(unsupported);
        assert_eq!(status.engine, None);
        assert!(!status.on_device, "sin motor no hay transcripción local");
    }

    #[test]
    fn native_capture_responses_are_read() {
        let started: NativeCaptureStarted =
            serde_json::from_value(json!({ "engine": "android_mlkit_genai" })).expect("started");
        assert_eq!(started.engine, SpeechEngineKind::AndroidMlkitGenai);

        let stopped: NativeCaptureStopped =
            serde_json::from_value(json!({ "finalText": "dos huevos", "confidence": 0.8 }))
                .expect("stopped");
        assert_eq!(
            stopped.into_final_text(),
            Some(FinalText {
                text: "dos huevos".to_string(),
                confidence: Some(0.8),
            })
        );

        let nothing: NativeCaptureStopped =
            serde_json::from_value(json!({ "finalText": null })).expect("nothing");
        assert_eq!(nothing.into_final_text(), None);
        let blank: NativeCaptureStopped =
            serde_json::from_value(json!({ "finalText": "  " })).expect("blank");
        assert_eq!(blank.into_final_text(), None);
    }

    #[test]
    fn native_signals_are_parsed_with_their_capture() {
        let partial = parse_native_signal(r#"{"captureId":4,"type":"partial","text":"un kilo"}"#)
            .expect("partial");
        assert_eq!(partial.capture_id, 4);
        assert_eq!(
            partial.signal,
            EngineSignal::Partial {
                text: "un kilo".to_string()
            }
        );

        let final_with_confidence = parse_native_signal(
            r#"{"captureId":4,"type":"final","text":"un kilo de patatas","confidence":0.91}"#,
        )
        .expect("final");
        assert_eq!(
            final_with_confidence.signal,
            EngineSignal::Final {
                text: "un kilo de patatas".to_string(),
                confidence: Some(0.91),
            }
        );

        let final_without_confidence =
            parse_native_signal(r#"{"captureId":4,"type":"final","text":"sal"}"#).expect("final");
        assert_eq!(
            final_without_confidence.signal,
            EngineSignal::Final {
                text: "sal".to_string(),
                confidence: None,
            }
        );

        // Kotlin escribe los niveles enteros sin decimales.
        let level =
            parse_native_signal(r#"{"captureId":4,"type":"level","level":1}"#).expect("level");
        assert_eq!(level.signal, EngineSignal::Level { level: 1.0 });

        assert_eq!(
            parse_native_signal(r#"{"captureId":4,"type":"run_ended"}"#)
                .expect("run ended")
                .signal,
            EngineSignal::RunEnded
        );
        assert_eq!(
            parse_native_signal(r#"{"captureId":4,"type":"interrupted"}"#)
                .expect("interrupted")
                .signal,
            EngineSignal::Interrupted
        );
        assert_eq!(
            parse_native_signal(r#"{"captureId":4,"type":"failure","code":"engine_failure"}"#)
                .expect("failure")
                .signal,
            EngineSignal::Failure {
                code: SpeechErrorCode::EngineFailure
            }
        );
    }

    #[test]
    fn malformed_native_signals_are_ignored() {
        assert!(parse_native_signal("no es json").is_none());
        assert!(parse_native_signal(r#"{"type":"partial","text":"sin captura"}"#).is_none());
        assert!(parse_native_signal(r#"{"captureId":1,"type":"desconocido"}"#).is_none());
    }

    #[test]
    fn native_rejections_map_to_typed_errors() {
        assert_eq!(
            map_native_rejection(Some("permission_denied"), Some("x")),
            LocalSpeechError::PermissionDenied
        );
        assert_eq!(
            map_native_rejection(Some("speech_permission_denied"), None),
            LocalSpeechError::SpeechPermissionDenied
        );
        assert_eq!(
            map_native_rejection(Some("model_missing"), None),
            LocalSpeechError::ModelMissing
        );
        assert_eq!(
            map_native_rejection(Some("unsupported"), None),
            LocalSpeechError::Unsupported
        );
        assert_eq!(
            map_native_rejection(Some("engine_failure"), Some("sin audio")),
            LocalSpeechError::EngineFailure("sin audio".to_string())
        );
        assert_eq!(
            map_native_rejection(Some("otro"), Some("detalle")),
            LocalSpeechError::MobileBridge("[otro] detalle".to_string())
        );
        assert_eq!(
            map_native_rejection(None, Some("Plugin local-speech not initialized")),
            LocalSpeechError::MobileBridge("Plugin local-speech not initialized".to_string())
        );
    }
}
