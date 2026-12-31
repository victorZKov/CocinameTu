#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(feature = "desktop-wry")]
fn main() -> std::process::ExitCode {
    use std::path::PathBuf;
    use std::process::ExitCode;

    let data_root = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".cocinametu");
    let db_path = data_root.join("recetario.sqlite");
    let media_dir = data_root.join("media");

    let core_state = match recetario_tauri_app_lib::TauriCoreState::open_at_path(
        db_path.clone(),
        Some(media_dir),
    ) {
        Ok(state) => state,
        Err(err) => {
            eprintln!(
                "CocinameTu: no se pudo abrir la base de datos local {}: {err}",
                db_path.display()
            );
            return ExitCode::FAILURE;
        }
    };

    // Servidor de enlaces y buzones. Por defecto `https://cocinametu.es`; para probar contra un
    // `relay-server` local: `COCINAMETU_RELAY_URL=http://127.0.0.1:8787`.
    if let Some(relay_url) = std::env::var_os("COCINAMETU_RELAY_URL") {
        if let Err(err) = core_state.set_relay_base_url(&relay_url.to_string_lossy()) {
            eprintln!("CocinameTu: COCINAMETU_RELAY_URL no es válida: {err}");
            return ExitCode::FAILURE;
        }
    }

    let run_result = tauri::Builder::default()
        .plugin(tauri_plugin_local_ocr::init())
        .plugin(tauri_plugin_local_ai::init())
        .plugin(tauri_plugin_mobile_security::init())
        .manage(core_state)
        .invoke_handler(tauri::generate_handler![
            recetario_tauri_app_lib::commands::cmd_list_recipes,
            recetario_tauri_app_lib::commands::cmd_search_hybrid,
            recetario_tauri_app_lib::commands::cmd_capture_ocr,
            recetario_tauri_app_lib::commands::cmd_import_html,
            recetario_tauri_app_lib::commands::cmd_scale_recipe,
            recetario_tauri_app_lib::commands::cmd_analyze_nutrition,
            recetario_tauri_app_lib::commands::cmd_suggest_variants,
            recetario_tauri_app_lib::commands::cmd_save_variant_recipe,
            recetario_tauri_app_lib::commands::cmd_attach_photo,
            recetario_tauri_app_lib::commands::cmd_set_cooking_wake_lock,
            recetario_tauri_app_lib::commands::cmd_preview_book_studio,
            recetario_tauri_app_lib::commands::cmd_compile_book_pdfs,
            recetario_tauri_app_lib::commands::cmd_quote_print_order,
            recetario_tauri_app_lib::commands::cmd_get_backup_status,
            recetario_tauri_app_lib::commands::cmd_export_encrypted_backup,
            recetario_tauri_app_lib::commands::cmd_create_share_link,
            recetario_tauri_app_lib::commands::cmd_list_share_links,
            recetario_tauri_app_lib::commands::cmd_revoke_share_link,
            recetario_tauri_app_lib::commands::cmd_export_cocina_file,
            recetario_tauri_app_lib::commands::cmd_encode_offline_qr,
            recetario_tauri_app_lib::commands::cmd_preview_import,
            recetario_tauri_app_lib::commands::cmd_apply_import,
            recetario_tauri_app_lib::commands::cmd_create_mailbox,
            recetario_tauri_app_lib::commands::cmd_submit_to_mailbox,
            recetario_tauri_app_lib::commands::cmd_pair_web_qr,
            recetario_tauri_app_lib::commands::cmd_list_linked_browsers,
            recetario_tauri_app_lib::commands::cmd_revoke_linked_browser,
        ])
        .run(tauri::generate_context!());

    match run_result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("CocinameTu: error al arrancar la aplicación Tauri: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(feature = "desktop-wry"))]
fn main() {
    // Modo headless / verificación de estado sin runtime gráfico Wry (para compilación limpia en runners CI Linux sin webkit2gtk).
    let _ = recetario_tauri_app_lib::TauriCoreState::new_in_memory_seeded();
}
