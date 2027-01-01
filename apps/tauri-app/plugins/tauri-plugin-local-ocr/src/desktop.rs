use std::marker::PhantomData;
use std::sync::{Arc, Mutex};

use tauri::plugin::PluginApi;
use tauri::{AppHandle, Runtime};

use crate::models::{
    LocalOcrError, OcrBackendKind, OcrImageRequest, OcrRecognitionResponse, OcrRecognizedBlock,
    OcrStatus,
};

/// Motor OCR ligero de respaldo y simulación para Linux/macOS (permite ejecutar `cargo test` en CI Ubuntu
/// sin requerir frameworks nativos de iOS/Android).
#[derive(Debug, Clone, Default)]
pub struct DesktopOcrEngine {
    mock_blocks: Arc<Mutex<Option<Vec<OcrRecognizedBlock>>>>,
}

impl DesktopOcrEngine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inyecta bloques espaciales simulados (ej. páginas a dos columnas) para tests de integración.
    pub fn set_mock_blocks(
        &self,
        blocks: Option<Vec<OcrRecognizedBlock>>,
    ) -> Result<(), LocalOcrError> {
        let mut guard = self
            .mock_blocks
            .lock()
            .map_err(|e| LocalOcrError::InternalState(e.to_string()))?;
        *guard = blocks;
        Ok(())
    }

    pub fn status(&self) -> Result<OcrStatus, LocalOcrError> {
        let guard = self
            .mock_blocks
            .lock()
            .map_err(|e| LocalOcrError::InternalState(e.to_string()))?;
        Ok(OcrStatus {
            backend: OcrBackendKind::DesktopFallback,
            available: guard.is_some(),
            supports_spatial_boxes: true,
            reason: if guard.is_some() {
                None
            } else {
                Some("OCR nativo no disponible en escritorio sin bloques mock".to_string())
            },
        })
    }

    pub fn recognize(
        &self,
        request: &OcrImageRequest,
    ) -> Result<OcrRecognitionResponse, LocalOcrError> {
        let maybe_mock = {
            let guard = self
                .mock_blocks
                .lock()
                .map_err(|e| LocalOcrError::InternalState(e.to_string()))?;
            guard.clone()
        };

        if let Some(blocks) = maybe_mock {
            return Ok(OcrRecognitionResponse::from_blocks(
                blocks,
                OcrBackendKind::DesktopFallback,
            ));
        }

        if let Some(ref raw_text) = request.fallback_raw_text {
            let blocks: Vec<OcrRecognizedBlock> = raw_text
                .lines()
                .enumerate()
                .filter(|(_, line)| !line.trim().is_empty())
                .map(|(idx, line)| OcrRecognizedBlock {
                    text: line.to_string(),
                    x: 16.0,
                    y: (idx as f32) * 24.0,
                    width: 520.0,
                    height: 20.0,
                    confidence: 1.0,
                })
                .collect();

            return Ok(OcrRecognitionResponse::from_blocks(
                blocks,
                OcrBackendKind::DesktopFallback,
            ));
        }

        if request.image_base64.is_none() && request.image_path.is_none() {
            return Err(LocalOcrError::MissingImageInput);
        }

        Err(LocalOcrError::NativeImageOcrUnavailableOnDesktop)
    }
}

pub struct LocalOcr<R: Runtime> {
    engine: DesktopOcrEngine,
    _marker: PhantomData<fn() -> R>,
}

pub fn init<R: Runtime, C: serde::de::DeserializeOwned>(
    _app: &AppHandle<R>,
    _api: PluginApi<R, C>,
) -> Result<LocalOcr<R>, Box<dyn std::error::Error>> {
    Ok(LocalOcr {
        engine: DesktopOcrEngine::new(),
        _marker: PhantomData,
    })
}

impl<R: Runtime> LocalOcr<R> {
    pub fn status(&self) -> Result<OcrStatus, LocalOcrError> {
        self.engine.status()
    }

    pub fn recognize(
        &self,
        request: &OcrImageRequest,
    ) -> Result<OcrRecognitionResponse, LocalOcrError> {
        self.engine.recognize(request)
    }

    pub fn engine(&self) -> &DesktopOcrEngine {
        &self.engine
    }
}
