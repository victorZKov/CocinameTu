use serde::Deserialize;
use tauri::plugin::{PluginApi, PluginHandle};
use tauri::{AppHandle, Runtime};

use crate::models::{
    LocalOcrError, OcrBackendKind, OcrImageRequest, OcrRecognitionResponse, OcrRecognizedBlock,
    OcrStatus,
};

#[cfg(target_os = "android")]
const PLUGIN_IDENTIFIER: &str = "app.cocinametu.localocr";

#[cfg(target_os = "ios")]
tauri::ios_plugin_binding!(init_plugin_local_ocr);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NativeBlocksPayload {
    blocks: Vec<OcrRecognizedBlock>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NativeStatusPayload {
    available: bool,
}

pub struct LocalOcr<R: Runtime>(PluginHandle<R>);

pub fn init<R: Runtime, C: serde::de::DeserializeOwned>(
    _app: &AppHandle<R>,
    api: PluginApi<R, C>,
) -> Result<LocalOcr<R>, Box<dyn std::error::Error>> {
    #[cfg(target_os = "android")]
    let handle = api.register_android_plugin(PLUGIN_IDENTIFIER, "LocalOcrPlugin")?;
    #[cfg(target_os = "ios")]
    let handle = api.register_ios_plugin(init_plugin_local_ocr)?;
    Ok(LocalOcr(handle))
}

impl<R: Runtime> LocalOcr<R> {
    pub fn status(&self) -> Result<OcrStatus, LocalOcrError> {
        let native: NativeStatusPayload = self
            .0
            .run_mobile_plugin("status", ())
            .map_err(|e| LocalOcrError::MobileBridge(e.to_string()))?;

        #[cfg(target_os = "ios")]
        let backend = OcrBackendKind::AppleVisionKit;
        #[cfg(target_os = "android")]
        let backend = OcrBackendKind::AndroidMlKitTextV2;

        Ok(OcrStatus {
            backend,
            available: native.available,
            supports_spatial_boxes: true,
        })
    }

    pub fn recognize(
        &self,
        request: &OcrImageRequest,
    ) -> Result<OcrRecognitionResponse, LocalOcrError> {
        if request.image_base64.is_none() && request.image_path.is_none() {
            return Err(LocalOcrError::MissingImageInput);
        }

        let payload: NativeBlocksPayload = self
            .0
            .run_mobile_plugin("recognizeText", request)
            .map_err(|e| LocalOcrError::MobileBridge(e.to_string()))?;

        #[cfg(target_os = "ios")]
        let backend = OcrBackendKind::AppleVisionKit;
        #[cfg(target_os = "android")]
        let backend = OcrBackendKind::AndroidMlKitTextV2;

        Ok(OcrRecognitionResponse::from_blocks(payload.blocks, backend))
    }
}
