#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(feature = "desktop-wry")]
fn main() -> std::process::ExitCode {
    match recetario_tauri_app_lib::app::try_run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("CocinameTu: error al arrancar la aplicación: {err}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(feature = "desktop-wry"))]
fn main() {
    // Modo headless / verificación de estado sin runtime gráfico Wry (para compilación limpia en runners CI Linux sin webkit2gtk).
    let _ = recetario_tauri_app_lib::TauriCoreState::new_in_memory_seeded();
}
