#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

pub mod native_bridge;
pub mod orchestrator;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop;
#[cfg(any(target_os = "android", target_os = "ios"))]
mod mobile;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use desktop::{
    DesktopUnavailableAssistant, LocalAi, SimulatedAiMode, SimulatedAvailableConfig,
    SimulatedOnDeviceAssistant,
};
#[cfg(any(target_os = "android", target_os = "ios"))]
pub use mobile::{LocalAi, MobileNativeAssistant};
pub use native_bridge::{
    map_mobile_error_string, map_native_capability, NativeCapabilityResponse,
    NativeStructuredIngredient, NativeStructuredRecipe, NativeStructuredStep,
};
pub use orchestrator::{
    LocalAiOrchestrator, OrchestratedBookOutlineResult, OrchestratedRecipeResult,
    OrchestratedTipsResult, OrchestratorError,
};
pub use recetario_domain::{
    BookChapterPlan, BookOutline, LocalAiCapability, LocalAiError, OnDeviceAssistant,
    MAX_BOOK_OUTLINE_CATALOG_LINES, MAX_LOCAL_AI_OCR_CHARS,
};

use tauri::plugin::{Builder, TauriPlugin};
use tauri::{Manager, Runtime};

/// Extensión sobre `AppHandle` / `Window` para acceder al asistente local desde Rust.
pub trait LocalAiExt<R: Runtime> {
    fn local_ai(&self) -> &LocalAi<R>;
}

impl<R: Runtime, T: Manager<R>> LocalAiExt<R> for T {
    fn local_ai(&self) -> &LocalAi<R> {
        self.state::<LocalAi<R>>().inner()
    }
}

/// Inicializa el plugin `tauri-plugin-local-ai`.
#[must_use]
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("local-ai")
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
