#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

pub mod models;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop;
#[cfg(any(target_os = "android", target_os = "ios"))]
mod mobile;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use desktop::{DesktopOcrEngine, LocalOcr};
#[cfg(any(target_os = "android", target_os = "ios"))]
pub use mobile::LocalOcr;
pub use models::{
    LocalOcrError, NativeStatusPayload, OcrBackendKind, OcrImageRequest, OcrRecognitionResponse,
    OcrRecognizedBlock, OcrStatus,
};

use tauri::plugin::{Builder, TauriPlugin};
use tauri::{Manager, Runtime};

/// Extensión sobre `AppHandle` / `Window` para invocar el OCR local desde el orquestador en Rust.
pub trait LocalOcrExt<R: Runtime> {
    fn local_ocr(&self) -> &LocalOcr<R>;
}

impl<R: Runtime, T: Manager<R>> LocalOcrExt<R> for T {
    fn local_ocr(&self) -> &LocalOcr<R> {
        self.state::<LocalOcr<R>>().inner()
    }
}

/// Inicializa el plugin `tauri-plugin-local-ocr`.
#[must_use]
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("local-ocr")
        .setup(|app, api| {
            #[cfg(any(target_os = "android", target_os = "ios"))]
            let handle = mobile::init(app, api)?;
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            let handle = desktop::init(app, api)?;
            app.manage(handle);
            Ok(())
        })
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_ocr_engine_reassembles_two_column_blocks_and_computes_confidence() {
        let engine = DesktopOcrEngine::new();
        engine
            .set_mock_blocks(Some(vec![
                OcrRecognizedBlock {
                    text: "Tortilla rápida (2 personas)".to_string(),
                    x: 10.0,
                    y: 10.0,
                    width: 500.0,
                    height: 24.0,
                    confidence: 0.98,
                },
                OcrRecognizedBlock {
                    text: "Preparación:\n1. Batir y cuajar 4 min.".to_string(),
                    x: 320.0,
                    y: 60.0,
                    width: 200.0,
                    height: 40.0,
                    confidence: 0.92,
                },
                OcrRecognizedBlock {
                    text: "Ingredientes:\n- 3 huevos".to_string(),
                    x: 10.0,
                    y: 60.0,
                    width: 200.0,
                    height: 40.0,
                    confidence: 0.95,
                },
                OcrRecognizedBlock {
                    text: "- 1 pizca de sal".to_string(),
                    x: 10.0,
                    y: 110.0,
                    width: 200.0,
                    height: 20.0,
                    confidence: 0.95,
                },
                OcrRecognizedBlock {
                    text: "2. Servir caliente.".to_string(),
                    x: 320.0,
                    y: 110.0,
                    width: 200.0,
                    height: 20.0,
                    confidence: 0.90,
                },
            ]))
            .expect("set mock");

        let req = OcrImageRequest {
            image_base64: Some("ZmFrZV9pbWFnZQ==".to_string()),
            ..OcrImageRequest::default()
        };
        let resp = engine.recognize(&req).expect("recognize");
        assert_eq!(resp.backend, OcrBackendKind::DesktopFallback);
        assert!((resp.average_confidence - 0.94).abs() < 0.01);

        let ing_pos = resp.reassembled_text.find("Ingredientes:").expect("ing");
        let prep_pos = resp.reassembled_text.find("Preparación:").expect("prep");
        assert!(ing_pos < prep_pos);
    }

    #[test]
    fn native_status_payload_deserializes_with_and_without_reason() {
        let unavailable_json =
            r#"{"available":false,"reason":"No se pudo inicializar ML Kit Text Recognition"}"#;
        let unavailable: NativeStatusPayload =
            serde_json::from_str(unavailable_json).expect("deserialize unavailable payload");
        let status = unavailable.into_ocr_status(OcrBackendKind::AndroidMlKitTextV2);
        assert!(!status.available);
        assert_eq!(status.backend, OcrBackendKind::AndroidMlKitTextV2);
        assert_eq!(
            status.reason.as_deref(),
            Some("No se pudo inicializar ML Kit Text Recognition")
        );

        let available_json = r#"{"available":true}"#;
        let available: NativeStatusPayload = serde_json::from_str(available_json)
            .expect("deserialize available payload without reason");
        let ok_status = available.into_ocr_status(OcrBackendKind::AndroidMlKitTextV2);
        assert!(ok_status.available);
        assert_eq!(ok_status.reason, None);
    }
}
