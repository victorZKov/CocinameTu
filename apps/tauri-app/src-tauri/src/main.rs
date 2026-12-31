#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(feature = "desktop-wry")]
fn main() {
    use std::path::PathBuf;

    let data_root = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".cocinametu");
    let db_path = data_root.join("recetario.sqlite");
    let media_dir = data_root.join("media");

    let Ok(core_state) =
        recetario_tauri_app_lib::TauriCoreState::open_at_path(db_path, Some(media_dir))
    else {
        return;
    };

    let _ = tauri::Builder::default()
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
            recetario_tauri_app_lib::commands::cmd_create_direct_share,
            recetario_tauri_app_lib::commands::cmd_import_direct_share,
            recetario_tauri_app_lib::commands::cmd_create_mailbox,
            recetario_tauri_app_lib::commands::cmd_submit_to_mailbox,
            recetario_tauri_app_lib::commands::cmd_pair_web_qr,
            recetario_tauri_app_lib::commands::cmd_list_linked_browsers,
            recetario_tauri_app_lib::commands::cmd_revoke_linked_browser,
        ])
        .run(tauri::generate_context!());
}

#[cfg(not(feature = "desktop-wry"))]
fn main() {
    // Modo headless / verificación de estado sin runtime gráfico Wry (para compilación limpia en runners CI Linux sin webkit2gtk).
    let _ = recetario_tauri_app_lib::TauriCoreState::new_in_memory_seeded();
}
