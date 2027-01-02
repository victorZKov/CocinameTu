#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

//! Dictado de recetas por voz con transcripción solo en el dispositivo (SPEC.md §6.6).
//!
//! El audio no se guarda en disco ni sale del dispositivo: el plugin solo emite texto.

pub mod models;

#[cfg(any(target_os = "android", target_os = "ios", test))]
mod bridge;
mod commands;
mod runtime;
mod session;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop;
#[cfg(any(target_os = "android", target_os = "ios"))]
mod mobile;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod simulated;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use desktop::{LocalSpeech, SIMULATED_SPEECH_ENV};
#[cfg(any(target_os = "android", target_os = "ios"))]
pub use mobile::LocalSpeech;
pub use models::{
    LocalSpeechError, SpeechAvailability, SpeechEngineKind, SpeechErrorCode, SpeechErrorPayload,
    SpeechEvent, SpeechFinalSegmentPayload, SpeechLevelPayload, SpeechPartialPayload,
    SpeechPauseReason, SpeechSessionState, SpeechStartRequest, SpeechStatePayload, SpeechStatus,
    EVENT_ERROR, EVENT_FINAL_SEGMENT, EVENT_LEVEL, EVENT_PARTIAL, EVENT_STATE,
};
pub use session::{LEVEL_MIN_INTERVAL_MS, SILENCE_PAUSE_MS};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use simulated::{
    demo_scripts, SimulatedPermission, SimulatedScenario, SimulatedSpeechEngine, SimulatedStep,
};

use tauri::plugin::{Builder, TauriPlugin};
use tauri::{Manager, Runtime};

/// Extensión sobre `AppHandle` / `Window` para usar el dictado local desde Rust.
pub trait LocalSpeechExt<R: Runtime> {
    fn local_speech(&self) -> &LocalSpeech<R>;
}

impl<R: Runtime, T: Manager<R>> LocalSpeechExt<R> for T {
    fn local_speech(&self) -> &LocalSpeech<R> {
        self.state::<LocalSpeech<R>>().inner()
    }
}

/// Inicializa el plugin `tauri-plugin-local-speech`.
#[must_use]
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("local-speech")
        .invoke_handler(tauri::generate_handler![
            commands::status,
            commands::prepare_model,
            commands::start,
            commands::stop,
            commands::cancel,
        ])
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
