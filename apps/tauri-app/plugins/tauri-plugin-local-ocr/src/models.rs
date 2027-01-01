use recetario_importer::{reassemble_spatial_ocr_blocks, OcrTextBlock};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Motor subyacente utilizado para extracción espacial de texto OCR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OcrBackendKind {
    AppleVisionKit,
    AndroidMlKitTextV2,
    DesktopFallback,
}

/// Estado del subsistema OCR local del dispositivo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrStatus {
    pub backend: OcrBackendKind,
    pub available: bool,
    pub supports_spatial_boxes: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Respuesta cruda del comando nativo `status` en iOS y Android.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeStatusPayload {
    pub available: bool,
    #[serde(default)]
    pub reason: Option<String>,
}

impl NativeStatusPayload {
    #[must_use]
    pub fn into_ocr_status(self, backend: OcrBackendKind) -> OcrStatus {
        OcrStatus {
            backend,
            available: self.available,
            supports_spatial_boxes: true,
            reason: self.reason,
        }
    }
}

/// Bloque de texto reconocido con coordenadas espaciales (origen arriba-izquierda) y nivel de confianza `[0.0, 1.0]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrRecognizedBlock {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub confidence: f32,
}

impl OcrRecognizedBlock {
    pub fn to_importer_block(&self) -> OcrTextBlock {
        OcrTextBlock {
            text: self.text.clone(),
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
        }
    }
}

/// Petición de reconocimiento OCR local sobre imagen (Base64 o ruta local) o texto de respaldo.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrImageRequest {
    pub image_base64: Option<String>,
    pub image_path: Option<String>,
    #[serde(default = "default_spanish_english_hints")]
    pub language_hints: Vec<String>,
    /// Texto manual o de test usado por el fallback en escritorio sin motor nativo de cámara.
    pub fallback_raw_text: Option<String>,
}

fn default_spanish_english_hints() -> Vec<String> {
    vec!["es-ES".to_string(), "en-US".to_string()]
}

/// Respuesta completa del OCR local con bloques espaciales, texto reordenado por columnas y confianza media.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrRecognitionResponse {
    pub blocks: Vec<OcrRecognizedBlock>,
    pub reassembled_text: String,
    pub average_confidence: f32,
    pub backend: OcrBackendKind,
}

impl OcrRecognitionResponse {
    pub fn from_blocks(blocks: Vec<OcrRecognizedBlock>, backend: OcrBackendKind) -> Self {
        let importer_blocks: Vec<OcrTextBlock> = blocks
            .iter()
            .map(OcrRecognizedBlock::to_importer_block)
            .collect();
        let reassembled_text = reassemble_spatial_ocr_blocks(&importer_blocks);

        let average_confidence = if blocks.is_empty() {
            0.0
        } else {
            let sum: f32 = blocks.iter().map(|b| b.confidence.clamp(0.0, 1.0)).sum();
            ((sum / (blocks.len() as f32)) * 1000.0).round() / 1000.0
        };

        Self {
            blocks,
            reassembled_text,
            average_confidence,
            backend,
        }
    }
}

/// Errores tipados y serializables del plugin `tauri-plugin-local-ocr`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum LocalOcrError {
    #[error("no se proporcionó imagen (base64/ruta) ni texto de respaldo para OCR")]
    MissingImageInput,

    #[error("OCR nativo de imagen no disponible en escritorio sin fixture o texto de respaldo")]
    NativeImageOcrUnavailableOnDesktop,

    #[error("error del puente móvil nativo OCR: {0}")]
    MobileBridge(String),

    #[error("bloqueo interno de estado en motor OCR: {0}")]
    InternalState(String),
}
