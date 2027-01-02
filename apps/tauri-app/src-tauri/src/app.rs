//! Arranque de la aplicación gráfica, común a escritorio, iOS y Android.

use std::path::{Path, PathBuf};

use base64::Engine as _;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_local_ai::{LocalAiExt, OnDeviceAssistant};
use tauri_plugin_local_ocr::LocalOcrExt;
use tauri_plugin_mobile_security::MobileSecurityExt;

use crate::setup::{self, SetupStore};
use crate::{
    commands, dictation, BackupStatusDto, LinkedBrowserDto, TauriBoundaryError, TauriCoreState,
};

/// Fallo con una frase que la interfaz muestra tal cual.
pub(crate) fn message_error(code: &str, message: &str) -> TauriBoundaryError {
    TauriBoundaryError::Sharing {
        code: code.to_string(),
        message: message.to_string(),
    }
}

/// Lee el texto de una foto con el OCR nativo del dispositivo. No guarda nada: el usuario lo revisa antes.
#[tauri::command(async)]
fn cmd_recognize_photo(app: AppHandle, image_base64: String) -> Result<String, TauriBoundaryError> {
    crate::recognize_photo_with_engine(app.local_ocr(), image_base64)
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

/// Añade al estado lo que los plugins dicen de este dispositivo.
fn with_device_status(app: &AppHandle, status: BackupStatusDto) -> BackupStatusDto {
    status.with_device(
        app.mobile_security().status().ok().as_ref(),
        &app.local_ai().assistant().capability(),
    )
}

// `async`: preguntar al plugin desde el hilo principal bloquearía la aplicación en iOS.
#[tauri::command(async)]
fn cmd_get_backup_status(
    app: AppHandle,
    state: State<'_, TauriCoreState>,
) -> Result<BackupStatusDto, TauriBoundaryError> {
    Ok(with_device_status(
        &app,
        commands::cmd_get_backup_status(state)?,
    ))
}

#[tauri::command]
async fn cmd_restore_backup(
    app: AppHandle,
    state: State<'_, TauriCoreState>,
    bytes_b64: String,
    passphrase: Option<String>,
) -> Result<BackupStatusDto, TauriBoundaryError> {
    let status = commands::cmd_restore_backup(state, bytes_b64, passphrase).await?;
    tauri::async_runtime::spawn_blocking(move || with_device_status(&app, status))
        .await
        .map_err(|_| TauriBoundaryError::StatePoisoned)
}

/// Abre el menú del móvil para enviar un texto (WhatsApp, correo, mensaje…).
#[tauri::command(async)]
fn cmd_share_text(app: AppHandle, text: String) -> Result<(), TauriBoundaryError> {
    app.mobile_security().share_text(&text).map_err(|e| {
        eprintln!("menú de enviar: {e}");
        message_error("share_menu", "No se ha podido abrir el menú para enviar.")
    })
}

/// Valida que el nombre de archivo exportado sea un nombre simple sin rutas ni traversal (`..`, `/`, `\`).
pub fn validate_export_file_name(file_name: &str) -> Result<String, TauriBoundaryError> {
    let trimmed = file_name.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.starts_with('.')
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.contains("..")
    {
        return Err(message_error(
            "invalid_export_filename",
            "El nombre del archivo no es válido.",
        ));
    }
    let mut components = Path::new(trimmed).components();
    match (components.next(), components.next()) {
        (Some(std::path::Component::Normal(_)), None) => Ok(trimmed.to_string()),
        _ => Err(message_error(
            "invalid_export_filename",
            "El nombre del archivo no es válido.",
        )),
    }
}

/// Escribe de forma atómica `bytes` en `target_dir/<file_name>` evitando escritura parcial o traversal.
pub fn save_exported_file_to_dir(
    target_dir: &Path,
    file_name: &str,
    bytes: &[u8],
) -> Result<PathBuf, TauriBoundaryError> {
    let valid_name = validate_export_file_name(file_name)?;
    std::fs::create_dir_all(target_dir).map_err(|e| {
        eprintln!("crear carpeta de exportación: {e}");
        message_error(
            "save_exported_file",
            "No se ha podido crear la carpeta de descargas para guardar el archivo.",
        )
    })?;
    let dest = target_dir.join(&valid_name);
    let tmp = target_dir.join(format!(
        ".{valid_name}.{}.tmp",
        recetario_domain::new_uuid_v7()
    ));
    if let Err(err) = std::fs::write(&tmp, bytes) {
        let _ = std::fs::remove_file(&tmp);
        eprintln!("escribir archivo exportado: {err}");
        return Err(message_error(
            "save_exported_file",
            "No se ha podido escribir el archivo en esa carpeta.",
        ));
    }
    if let Err(err) = std::fs::rename(&tmp, &dest) {
        let _ = std::fs::remove_file(&tmp);
        eprintln!("renombrar archivo exportado: {err}");
        return Err(message_error(
            "save_exported_file",
            "No se ha podido guardar el archivo en esa carpeta.",
        ));
    }
    Ok(dest)
}

/// Guarda de forma atómica un archivo exportado (PDF del libro, `.cocina` o copia) en Descargas/Documentos.
#[tauri::command(async)]
fn cmd_save_exported_file(
    app: AppHandle,
    file_name: String,
    bytes_b64: String,
) -> Result<String, TauriBoundaryError> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(bytes_b64.trim())
        .map_err(|_| {
            message_error(
                "invalid_export_payload",
                "El contenido del archivo exportado no es válido.",
            )
        })?;
    let target_dir = app
        .path()
        .download_dir()
        .ok()
        .or_else(|| app.path().document_dir().ok())
        .or_else(|| app.path().app_data_dir().ok())
        .ok_or_else(|| {
            message_error(
                "save_exported_file",
                "No se ha encontrado una carpeta de descargas disponible.",
            )
        })?;
    let saved = save_exported_file_to_dir(&target_dir, &file_name, &bytes)?;
    Ok(saved.to_string_lossy().into_owned())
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

/// Comprueba el código que la persona ha escrito. Devuelve la referencia que después se entrega como
/// `qr_uri` a `cmd_request_web_pairing` y `cmd_pair_web_qr`.
#[tauri::command]
async fn cmd_resolve_pairing_code(
    state: State<'_, TauriCoreState>,
    relay_base_url: String,
    code: String,
) -> Result<String, TauriBoundaryError> {
    let code = zeroize::Zeroizing::new(code);
    state
        .resolve_typed_pairing_code(&relay_base_url, &code)
        .await
}

/// Se llama antes de vincular. En el ordenador devuelve el ticket del aviso de pantalla; en el móvil
/// no devuelve nada, porque la confirmación la pide el sistema dentro de `cmd_pair_web_qr`.
#[tauri::command(async)]
fn cmd_request_web_pairing(
    state: State<'_, TauriCoreState>,
    qr_uri: String,
) -> Result<Option<String>, TauriBoundaryError> {
    if cfg!(mobile) {
        return Ok(None);
    }
    state
        .request_web_pairing_screen_confirmation(&qr_uri)
        .map(Some)
}

/// Vincula un navegador. En móvil pide la cara, la huella o el código; en el ordenador exige el
/// ticket del aviso que la persona ha aceptado.
#[tauri::command]
async fn cmd_pair_web_qr(
    app: AppHandle,
    state: State<'_, TauriCoreState>,
    relay_base_url: String,
    qr_uri: String,
    device_label: String,
    screen_ticket: Option<String>,
) -> Result<LinkedBrowserDto, TauriBoundaryError> {
    if cfg!(mobile) {
        return state
            .pair_web_qr_with_device_confirmation(
                &relay_base_url,
                &qr_uri,
                &device_label,
                move |prompt| app.mobile_security().confirm_biometric(prompt),
            )
            .await;
    }
    state.confirm_web_pairing_on_screen(&qr_uri, screen_ticket.as_deref().unwrap_or_default())?;
    state
        .pair_web_qr_via_relay(&relay_base_url, &qr_uri, &device_label)
        .await
}

const DB_FILENAME: &str = "recetario.sqlite";
const LEGACY_DIR_NAME: &str = ".cocinametu";

fn ensure_private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn copy_file_atomic(src: &Path, dst: &Path) -> std::io::Result<()> {
    let name = dst
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let tmp = dst.with_file_name(format!(".{name}.migrating"));
    std::fs::copy(src, &tmp)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, dst)?;
    Ok(())
}

fn copy_dir_recursive_non_destructive(src_dir: &Path, dst_dir: &Path) -> std::io::Result<()> {
    ensure_private_dir(dst_dir)?;
    for entry in std::fs::read_dir(src_dir)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let src_path = entry.path();
        let dst_path = dst_dir.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursive_non_destructive(&src_path, &dst_path)?;
        } else if file_type.is_file() && !dst_path.exists() {
            copy_file_atomic(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

/// Resuelve la carpeta de datos estándar de la plataforma (`app_data_dir`) con permisos privados
/// (`0o700` en Unix). Si `app_data_dir/recetario.sqlite` aún no existe pero sí existe
/// `legacy_home_dir/.cocinametu/recetario.sqlite`, migra los archivos de datos sin borrar los
/// originales.
pub fn resolve_and_migrate_data_root(
    app_data_dir: PathBuf,
    legacy_home_dir: Option<PathBuf>,
) -> std::io::Result<PathBuf> {
    ensure_private_dir(&app_data_dir)?;
    let target_db = app_data_dir.join(DB_FILENAME);
    if target_db.exists() {
        return Ok(app_data_dir);
    }

    let Some(legacy_dir) = legacy_home_dir.map(|home| home.join(LEGACY_DIR_NAME)) else {
        return Ok(app_data_dir);
    };
    let legacy_db = legacy_dir.join(DB_FILENAME);
    if !legacy_db.is_file() {
        return Ok(app_data_dir);
    }

    // Copiamos primero los archivos auxiliares (`-wal`, `-shm`, `inicio.json`, `media/`, …) y
    // dejamos `recetario.sqlite` como último paso atómico: si se interrumpe a medias, el próximo
    // arranque volverá a detectar ausente `app_data_dir/recetario.sqlite` y completará la copia.
    for entry in std::fs::read_dir(&legacy_dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == DB_FILENAME {
            continue;
        }
        let file_type = entry.file_type()?;
        let src_path = entry.path();
        let dst_path = app_data_dir.join(&name);
        if file_type.is_dir() {
            copy_dir_recursive_non_destructive(&src_path, &dst_path)?;
        } else if file_type.is_file() {
            copy_file_atomic(&src_path, &dst_path)?;
        }
    }
    copy_file_atomic(&legacy_db, &target_db)?;
    Ok(app_data_dir)
}

/// Carpeta de datos estándar de la plataforma (`app_data_dir`), migrando desde `.cocinametu` si procede.
fn data_root(app: &tauri::App) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let app_data_dir = app.path().app_data_dir()?;
    let legacy_home_dir = if cfg!(mobile) {
        None
    } else {
        app.path().home_dir().ok()
    };
    Ok(resolve_and_migrate_data_root(
        app_data_dir,
        legacy_home_dir,
    )?)
}

/// Construye y ejecuta la aplicación. Devuelve el error de arranque en vez de ocultarlo.
pub fn try_run() -> tauri::Result<()> {
    tauri::Builder::default()
        .plugin(tauri_plugin_local_ocr::init())
        .plugin(tauri_plugin_local_ai::init())
        .plugin(tauri_plugin_local_speech::init())
        .plugin(tauri_plugin_mobile_security::init())
        .plugin(tauri_plugin_deep_link::init())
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
            let lock = choices.is_locked_at_start();
            state.set_locked(lock);
            app.manage(choices);
            app.manage(state);
            if lock {
                // Fuera del hilo principal: preguntar al plugin desde él bloquea la aplicación en iOS.
                let handle = app.handle().clone();
                tauri::async_runtime::spawn_blocking(move || {
                    setup::apply_privacy_screen(&handle, true);
                });
            }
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
            cmd_save_exported_file,
            cmd_read_qr_photo,
            commands::cmd_written_fields,
            commands::cmd_save_written_recipe,
            commands::cmd_review_recipe,
            commands::cmd_apply_suggestions,
            commands::cmd_draft_fields,
            commands::cmd_rebuild_draft,
            commands::cmd_update_recipe,
            dictation::cmd_tidy_dictation,
            dictation::cmd_arrange_dictation,
            dictation::cmd_dictation_marks,
            dictation::cmd_dictation_draft,
            dictation::cmd_keep_dictation,
            dictation::cmd_clear_dictation,
            dictation::cmd_save_dictated_recipe,
            commands::cmd_delete_recipe,
            commands::cmd_set_family_rating,
            commands::cmd_mark_cooked,
            commands::cmd_list_recipes,
            commands::cmd_search_hybrid,
            commands::cmd_parse_capture,
            commands::cmd_parse_html,
            commands::cmd_save_recipe,
            commands::cmd_scale_recipe,
            commands::cmd_analyze_nutrition,
            commands::cmd_suggest_variants,
            commands::cmd_save_variant_recipe,
            commands::cmd_attach_photo,
            cmd_set_cooking_wake_lock,
            commands::cmd_preview_book_studio,
            commands::cmd_compile_book_pdfs,
            commands::cmd_quote_print_order,
            cmd_get_backup_status,
            commands::cmd_export_encrypted_backup,
            cmd_restore_backup,
            commands::cmd_create_share_link,
            commands::cmd_list_share_links,
            commands::cmd_revoke_share_link,
            commands::cmd_export_cocina_file,
            commands::cmd_encode_offline_qr,
            commands::cmd_preview_import,
            commands::cmd_apply_import,
            commands::cmd_create_mailbox,
            commands::cmd_list_mailboxes,
            commands::cmd_pickup_mailbox,
            commands::cmd_discard_mailbox_items,
            commands::cmd_submit_to_mailbox,
            commands::cmd_list_spaces,
            commands::cmd_sync_spaces,
            commands::cmd_create_space,
            commands::cmd_rename_space,
            commands::cmd_close_space,
            commands::cmd_leave_space,
            commands::cmd_forget_space,
            commands::cmd_mute_space,
            commands::cmd_preview_space_invite,
            commands::cmd_request_join_space,
            commands::cmd_cancel_join_space,
            commands::cmd_space_invite_link,
            commands::cmd_renew_space_invite,
            commands::cmd_admit_to_space,
            commands::cmd_reject_from_space,
            commands::cmd_set_space_admin,
            commands::cmd_remove_from_space,
            commands::cmd_put_recipe_in_space,
            commands::cmd_retire_recipe_from_space,
            commands::cmd_save_space_recipe_copy,
            commands::cmd_list_notices,
            commands::cmd_mark_notices_seen,
            cmd_resolve_pairing_code,
            cmd_request_web_pairing,
            cmd_pair_web_qr,
            commands::cmd_list_linked_browsers,
            commands::cmd_revoke_linked_browser,
            commands::cmd_pull_linked_browsers_sync,
            commands::cmd_pending_sync_conflicts,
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

#[cfg(test)]
mod tests {
    use super::*;
    use recetario_domain::new_uuid_v7;

    fn temp_dir(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!("cocinametu-app-test-{label}-{}", new_uuid_v7()))
    }

    #[test]
    fn resolve_and_migrate_data_root_handles_all_four_cases_and_sets_private_permissions() {
        // 1. "ninguno": ni el nuevo ni el legado existen -> crea app_data_dir con 0o700.
        let base_none = temp_dir("none");
        let app_none = base_none.join("app_data");
        let resolved =
            resolve_and_migrate_data_root(app_none.clone(), Some(base_none.join("home")))
                .expect("resolve none");
        assert_eq!(resolved, app_none);
        assert!(app_none.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&app_none)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o700);
        }
        let _ = std::fs::remove_dir_all(&base_none);

        // 2. "solo nuevo": app_data_dir/recetario.sqlite ya existe y no hay legado.
        let base_new = temp_dir("new-only");
        let app_new = base_new.join("app_data");
        std::fs::create_dir_all(&app_new).expect("create app_new");
        std::fs::write(app_new.join(DB_FILENAME), b"new-sqlite").expect("write new");
        let resolved =
            resolve_and_migrate_data_root(app_new.clone(), None).expect("resolve new only");
        assert_eq!(resolved, app_new);
        assert_eq!(
            std::fs::read(app_new.join(DB_FILENAME)).expect("read new"),
            b"new-sqlite"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&app_new)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o700);
        }
        let _ = std::fs::remove_dir_all(&base_new);

        // 3. "ambos": app_data_dir/recetario.sqlite prevalece y no se sobrescribe con legado.
        let base_both = temp_dir("both");
        let app_both = base_both.join("app_data");
        let home_both = base_both.join("home");
        let legacy_both = home_both.join(LEGACY_DIR_NAME);
        std::fs::create_dir_all(&app_both).expect("create app_both");
        std::fs::create_dir_all(&legacy_both).expect("create legacy_both");
        std::fs::write(app_both.join(DB_FILENAME), b"current-new-db").expect("write current");
        std::fs::write(legacy_both.join(DB_FILENAME), b"stale-legacy-db").expect("write legacy");
        let resolved =
            resolve_and_migrate_data_root(app_both.clone(), Some(home_both)).expect("resolve both");
        assert_eq!(resolved, app_both);
        assert_eq!(
            std::fs::read(app_both.join(DB_FILENAME)).expect("read new"),
            b"current-new-db"
        );
        assert_eq!(
            std::fs::read(legacy_both.join(DB_FILENAME)).expect("legacy untouched"),
            b"stale-legacy-db"
        );
        let _ = std::fs::remove_dir_all(&base_both);

        // 4. "solo antiguo": migra recetario.sqlite, -wal, -shm, inicio.json y media/ sin borrar origen.
        let base_legacy = temp_dir("legacy-only");
        let app_legacy = base_legacy.join("app_data");
        let home_legacy = base_legacy.join("home");
        let legacy_dir = home_legacy.join(LEGACY_DIR_NAME);
        let legacy_media = legacy_dir.join("media");
        std::fs::create_dir_all(&legacy_media).expect("create legacy media");
        std::fs::write(legacy_dir.join(DB_FILENAME), b"legacy-db").expect("write db");
        std::fs::write(legacy_dir.join("recetario.sqlite-wal"), b"legacy-wal").expect("write wal");
        std::fs::write(legacy_dir.join("recetario.sqlite-shm"), b"legacy-shm").expect("write shm");
        std::fs::write(legacy_dir.join("inicio.json"), br#"{"done":true}"#).expect("write setup");
        std::fs::write(legacy_media.join("portada.webp"), b"RIFFWEBP").expect("write media");

        let resolved = resolve_and_migrate_data_root(app_legacy.clone(), Some(home_legacy))
            .expect("resolve legacy only");
        assert_eq!(resolved, app_legacy);
        assert_eq!(
            std::fs::read(app_legacy.join(DB_FILENAME)).expect("migrated db"),
            b"legacy-db"
        );
        assert_eq!(
            std::fs::read(app_legacy.join("recetario.sqlite-wal")).expect("migrated wal"),
            b"legacy-wal"
        );
        assert_eq!(
            std::fs::read(app_legacy.join("recetario.sqlite-shm")).expect("migrated shm"),
            b"legacy-shm"
        );
        assert_eq!(
            std::fs::read(app_legacy.join("inicio.json")).expect("migrated setup"),
            br#"{"done":true}"#
        );
        assert_eq!(
            std::fs::read(app_legacy.join("media").join("portada.webp")).expect("migrated media"),
            b"RIFFWEBP"
        );
        // Migración no destructiva: el directorio legado conserva sus datos intactos.
        assert!(legacy_dir.join(DB_FILENAME).is_file());
        assert!(legacy_media.join("portada.webp").is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let root_mode = std::fs::metadata(&app_legacy)
                .expect("metadata root")
                .permissions()
                .mode()
                & 0o777;
            let media_mode = std::fs::metadata(app_legacy.join("media"))
                .expect("metadata media")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(root_mode, 0o700);
            assert_eq!(media_mode, 0o700);
        }
        let _ = std::fs::remove_dir_all(&base_legacy);
    }

    #[test]
    fn resolve_and_migrate_data_root_preserves_real_sqlite_recipes_across_migration() {
        let base = temp_dir("real-sqlite");
        let home = base.join("home");
        let legacy_dir = home.join(LEGACY_DIR_NAME);
        let app_data = base.join("app_data");
        std::fs::create_dir_all(&legacy_dir).expect("create legacy");

        let legacy_state = TauriCoreState::open_at_path(
            legacy_dir.join(DB_FILENAME),
            Some(legacy_dir.join("media")),
        )
        .expect("open legacy state");
        let saved = legacy_state
            .capture_from_ocr_text(
                "Sopa de ajo (2 personas)\nIngredientes:\n- 4 dientes de ajo\n- 100 g de pan\nPreparación:\n1. Dorar el ajo y cocer 15 minutos.",
            )
            .expect("save recipe in legacy");
        drop(legacy_state);

        let migrated_root =
            resolve_and_migrate_data_root(app_data.clone(), Some(home)).expect("migrate real db");
        assert_eq!(migrated_root, app_data);

        let new_state = TauriCoreState::open_at_path(
            migrated_root.join(DB_FILENAME),
            Some(migrated_root.join("media")),
        )
        .expect("open migrated state");
        let recipes = new_state.list_recipes().expect("list migrated recipes");
        assert!(
            recipes
                .iter()
                .any(|r| r.doc.id == saved.doc.id && r.doc.title == "Sopa de ajo"),
            "migrated db must keep existing recipe"
        );
        assert!(legacy_dir.join(DB_FILENAME).is_file());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn data_dir_does_not_depend_on_home_env() {
        struct HomeGuard(Option<std::ffi::OsString>);
        impl Drop for HomeGuard {
            fn drop(&mut self) {
                match self.0.take() {
                    Some(prev) => std::env::set_var("HOME", prev),
                    None => std::env::remove_var("HOME"),
                }
            }
        }

        let _guard = HomeGuard(std::env::var_os("HOME"));
        let base = temp_dir("no-home-env");
        let app_data = base.join("platform_app_data");
        let env_home = base.join("env_home");
        let env_legacy = env_home.join(LEGACY_DIR_NAME);
        std::fs::create_dir_all(&env_legacy).expect("create env legacy");
        std::fs::write(env_legacy.join(DB_FILENAME), b"from-env-home").expect("write env db");

        // Con HOME apuntando a otra ruta o ausente, siempre devuelve `app_data` sin leer `HOME`.
        std::env::set_var("HOME", &env_home);
        let resolved_with_home =
            resolve_and_migrate_data_root(app_data.clone(), None).expect("resolve with HOME set");
        assert_eq!(resolved_with_home, app_data);
        assert!(!app_data.join(DB_FILENAME).exists());

        std::env::remove_var("HOME");
        let resolved_without_home =
            resolve_and_migrate_data_root(app_data.clone(), None).expect("resolve without HOME");
        assert_eq!(resolved_without_home, app_data);
        assert!(app_data.is_dir());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn save_exported_file_writes_pdf_and_cocina_atomically() {
        let base = temp_dir("export-ok");
        let downloads = base.join("Downloads");

        let pdf_path = save_exported_file_to_dir(&downloads, "libro-paginas.pdf", b"%PDF-1.7\n")
            .expect("pdf export");
        assert_eq!(pdf_path, downloads.join("libro-paginas.pdf"));
        assert_eq!(std::fs::read(&pdf_path).expect("read pdf"), b"%PDF-1.7\n");

        let cocina_path =
            save_exported_file_to_dir(&downloads, "copia-familiar.cocina", b"COCINA1\x01\x02")
                .expect("cocina export");
        assert_eq!(cocina_path, downloads.join("copia-familiar.cocina"));
        assert_eq!(
            std::fs::read(&cocina_path).expect("read cocina"),
            b"COCINA1\x01\x02"
        );

        // Ningún archivo temporal .tmp debe quedar en la carpeta tras el rename atómico.
        let leftover_tmp = std::fs::read_dir(&downloads)
            .expect("read dir")
            .filter_map(Result::ok)
            .any(|e| e.file_name().to_string_lossy().ends_with(".tmp"));
        assert!(!leftover_tmp);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn save_exported_file_rejects_path_traversal_and_invalid_names() {
        let base = temp_dir("export-traversal");
        for bad_name in [
            "",
            "   ",
            ".",
            "..",
            ".hidden.cocina",
            "../secreto.pdf",
            "sub/archivo.pdf",
            "sub\\archivo.pdf",
            "/etc/passwd",
            "a..b.pdf",
            "nombre\0malo.pdf",
        ] {
            let err = save_exported_file_to_dir(&base, bad_name, b"data")
                .expect_err(&format!("debe rechazar nombre inseguro: {bad_name:?}"));
            assert!(
                matches!(err, TauriBoundaryError::Sharing { .. }),
                "error inesperado para {bad_name:?}: {err:?}"
            );
        }
        assert!(!base.exists());
    }

    #[test]
    fn save_exported_file_fails_when_destination_is_not_writable_dir() {
        let base = temp_dir("export-unwritable");
        std::fs::create_dir_all(&base).expect("create base");
        let file_as_dir = base.join("not-a-directory");
        std::fs::write(&file_as_dir, b"blocking-file").expect("write blocking file");

        let err = save_exported_file_to_dir(&file_as_dir, "interior.pdf", b"%PDF")
            .expect_err("debe fallar cuando target_dir es un archivo");
        assert!(matches!(err, TauriBoundaryError::Sharing { .. }));

        let _ = std::fs::remove_dir_all(&base);
    }
}
