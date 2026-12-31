//! Arranque de la aplicación gráfica, común a escritorio, iOS y Android.

use std::path::PathBuf;

use base64::Engine as _;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_local_ocr::{LocalOcrExt, OcrImageRequest};
use tauri_plugin_mobile_security::{BiometricPromptRequest, MobileSecurityExt};

use crate::setup::{self, SetupStore};
use crate::{commands, LinkedBrowserDto, TauriBoundaryError, TauriCoreState};

/// Fallo con una frase que la interfaz muestra tal cual.
pub(crate) fn message_error(code: &str, message: &str) -> TauriBoundaryError {
    TauriBoundaryError::Sharing {
        code: code.to_string(),
        message: message.to_string(),
    }
}

fn photo_error(message: &str) -> TauriBoundaryError {
    message_error("photo_unreadable", message)
}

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
        .map_err(|e| {
            eprintln!("lectura de la foto: {e}");
            photo_error("No se ha podido leer la foto. Prueba otra vez.")
        })?;
    if response.reassembled_text.trim().is_empty() {
        return Err(photo_error(
            "No vemos letras en la foto. Prueba con más luz y más cerca.",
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

/// Abre el menú del móvil para enviar un texto (WhatsApp, correo, mensaje…).
#[tauri::command(async)]
fn cmd_share_text(app: AppHandle, text: String) -> Result<(), TauriBoundaryError> {
    app.mobile_security().share_text(&text).map_err(|e| {
        eprintln!("menú de enviar: {e}");
        message_error("share_menu", "No se ha podido abrir el menú para enviar.")
    })
}

/// Abre el menú del móvil para guardar o enviar un archivo recién creado.
#[tauri::command(async)]
fn cmd_share_file(
    app: AppHandle,
    filename: String,
    mime_type: String,
    bytes_b64: String,
) -> Result<(), TauriBoundaryError> {
    let failed = || message_error("share_file", "No se ha podido preparar el archivo.");
    let name = std::path::Path::new(&filename)
        .file_name()
        .ok_or_else(failed)?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(bytes_b64)
        .map_err(|_| failed())?;
    let dir = app
        .path()
        .app_cache_dir()
        .map_err(|_| failed())?
        .join("enviar");
    std::fs::create_dir_all(&dir).map_err(|_| failed())?;
    let path = dir.join(name);
    std::fs::write(&path, bytes).map_err(|_| failed())?;
    app.mobile_security()
        .share_file(&path.to_string_lossy(), &mime_type)
        .map_err(|e| {
            eprintln!("menú de enviar archivo: {e}");
            failed()
        })
}

/// Lee un código QR de una foto. `luma_b64` son los píxeles en gris, fila a fila.
#[tauri::command(async)]
fn cmd_read_qr_photo(
    width: usize,
    height: usize,
    luma_b64: String,
) -> Result<String, TauriBoundaryError> {
    let not_found = || {
        message_error(
            "qr_not_found",
            "No vemos el código en la foto. Acércate más y que salga entero.",
        )
    };
    let luma = base64::engine::general_purpose::STANDARD
        .decode(luma_b64)
        .map_err(|_| not_found())?;
    if width == 0 || width.checked_mul(height) != Some(luma.len()) {
        return Err(not_found());
    }
    let mut image = rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| {
        luma.get(y * width + x).copied().unwrap_or(255)
    });
    image
        .detect_grids()
        .iter()
        .find_map(|grid| grid.decode().ok())
        .map(|(_, content)| content)
        .ok_or_else(not_found)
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
                    "Ver tus recetas en el ordenador",
                    "Confirma que eres tú",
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
            let choices = SetupStore::open(root.join("inicio.json"));
            if !choices.is_done() {
                state.remove_untouched_examples()?;
            }
            state.set_locked(choices.is_locked_at_start());
            app.manage(choices);
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            setup::cmd_setup,
            setup::cmd_finish_setup,
            setup::cmd_set_lock,
            setup::cmd_unlock,
            setup::cmd_lock,
            cmd_recognize_photo,
            cmd_share_text,
            cmd_share_file,
            cmd_read_qr_photo,
            commands::cmd_written_fields,
            commands::cmd_save_written_recipe,
            commands::cmd_delete_recipe,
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
