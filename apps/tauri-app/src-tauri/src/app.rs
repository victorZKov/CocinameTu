//! Arranque de la aplicación gráfica, común a escritorio, iOS y Android.

use std::path::PathBuf;

use tauri::{AppHandle, Manager, State};
use tauri_plugin_local_ocr::{LocalOcrExt, OcrImageRequest};
use tauri_plugin_mobile_security::{BiometricPromptRequest, MobileSecurityExt};

use crate::{commands, LinkedBrowserDto, TauriBoundaryError, TauriCoreState};

/// Lee el texto de una foto con el OCR nativo del dispositivo. No guarda nada: el usuario lo revisa antes.
#[tauri::command(async)]
fn cmd_recognize_photo(app: AppHandle, image_base64: String) -> Result<String, TauriBoundaryError> {
    let response = app
        .local_ocr()
        .recognize(&OcrImageRequest {
            image_base64: Some(image_base64),
            language_hints: vec!["es-ES".to_string(), "en-US".to_string()],
            ..OcrImageRequest::default()
        })
        .map_err(|e| TauriBoundaryError::Capture(e.to_string()))?;
    if response.reassembled_text.trim().is_empty() {
        return Err(TauriBoundaryError::Capture(
            "no se ha encontrado texto en la foto; prueba con más luz y más cerca".to_string(),
        ));
    }
    Ok(response.reassembled_text)
}

/// Mantiene la pantalla encendida de verdad mediante el plugin nativo y refleja el estado en el núcleo.
#[tauri::command(async)]
fn cmd_set_cooking_wake_lock(
    app: AppHandle,
    state: State<'_, TauriCoreState>,
    enabled: bool,
) -> Result<bool, TauriBoundaryError> {
    let active = app
        .mobile_security()
        .set_wake_lock(enabled)
        .map_err(|e| TauriBoundaryError::Capture(e.to_string()))?
        .enabled;
    state.set_cooking_wake_lock(active)
}

/// Vincula un navegador. En móvil exige antes la confirmación biométrica del sistema.
#[tauri::command]
async fn cmd_pair_web_qr(
    app: AppHandle,
    state: State<'_, TauriCoreState>,
    relay_base_url: String,
    qr_uri: String,
    device_label: String,
) -> Result<LinkedBrowserDto, TauriBoundaryError> {
    if cfg!(mobile) {
        let handle = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            handle
                .mobile_security()
                .confirm_biometric(&BiometricPromptRequest::new(
                    "Vincular navegador",
                    "Confirma que quieres abrir tu recetario en ese navegador",
                ))
        })
        .await
        .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?
        .map_err(|e| TauriBoundaryError::CryptoOrBackup(e.to_string()))?;
    }
    state
        .pair_web_qr_via_relay(&relay_base_url, &qr_uri, &device_label)
        .await
}

/// Carpeta de datos. En móvil, `HOME` no es fiable: se usa la carpeta privada de la app.
fn data_root(app: &tauri::App) -> Result<PathBuf, Box<dyn std::error::Error>> {
    if cfg!(mobile) {
        return Ok(app.path().app_data_dir()?);
    }
    Ok(app.path().home_dir()?.join(".cocinametu"))
}

/// Construye y ejecuta la aplicación. Devuelve el error de arranque en vez de ocultarlo.
pub fn try_run() -> tauri::Result<()> {
    tauri::Builder::default()
        .plugin(tauri_plugin_local_ocr::init())
        .plugin(tauri_plugin_local_ai::init())
        .plugin(tauri_plugin_mobile_security::init())
        .setup(|app| {
            let root = data_root(app)?;
            let state = TauriCoreState::open_at_path(
                root.join("recetario.sqlite"),
                Some(root.join("media")),
            )?;
            // Para probar contra un `relay-server` local: `COCINAMETU_RELAY_URL=http://127.0.0.1:8787`.
            if let Some(relay_url) = std::env::var_os("COCINAMETU_RELAY_URL") {
                state.set_relay_base_url(&relay_url.to_string_lossy())?;
            }
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            cmd_recognize_photo,
            commands::cmd_list_recipes,
            commands::cmd_search_hybrid,
            commands::cmd_capture_ocr,
            commands::cmd_import_html,
            commands::cmd_scale_recipe,
            commands::cmd_analyze_nutrition,
            commands::cmd_suggest_variants,
            commands::cmd_save_variant_recipe,
            commands::cmd_attach_photo,
            cmd_set_cooking_wake_lock,
            commands::cmd_preview_book_studio,
            commands::cmd_compile_book_pdfs,
            commands::cmd_quote_print_order,
            commands::cmd_get_backup_status,
            commands::cmd_export_encrypted_backup,
            commands::cmd_create_share_link,
            commands::cmd_list_share_links,
            commands::cmd_revoke_share_link,
            commands::cmd_export_cocina_file,
            commands::cmd_encode_offline_qr,
            commands::cmd_preview_import,
            commands::cmd_apply_import,
            commands::cmd_create_mailbox,
            commands::cmd_submit_to_mailbox,
            cmd_pair_web_qr,
            commands::cmd_list_linked_browsers,
            commands::cmd_revoke_linked_browser,
        ])
        .run(tauri::generate_context!())
}

/// Punto de entrada que invocan los proyectos nativos de iOS y Android.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if let Err(err) = try_run() {
        eprintln!("CocinameTu: error al arrancar la aplicación: {err}");
    }
}
