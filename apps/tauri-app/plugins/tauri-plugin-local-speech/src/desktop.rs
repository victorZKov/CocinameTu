use std::marker::PhantomData;

use tauri::plugin::PluginApi;
use tauri::{AppHandle, Runtime};

use crate::models::{LocalSpeechError, SpeechStartRequest, SpeechStatus};
use crate::runtime::{tauri_event_sink, SpeechRuntime};
use crate::simulated::{SimulatedDriver, SimulatedScenario};

/// Con esta variable de entorno a `1`, el escritorio simula un motor de dictado disponible.
pub const SIMULATED_SPEECH_ENV: &str = "COCINAMETU_SIMULATED_SPEECH";

/// Dictado en escritorio (macOS, Windows, Linux). No hay motor de transcripción local, así que el
/// estado es `unsupported`, salvo que se pida el motor simulado para probar la interfaz.
pub struct LocalSpeech<R: Runtime> {
    runtime: SpeechRuntime<SimulatedDriver>,
    _marker: PhantomData<fn() -> R>,
}

pub fn init<R: Runtime, C: serde::de::DeserializeOwned>(
    app: &AppHandle<R>,
    _api: PluginApi<R, C>,
) -> Result<LocalSpeech<R>, Box<dyn std::error::Error>> {
    let scenario = if simulated_speech_requested() {
        SimulatedScenario::demo()
    } else {
        SimulatedScenario::unsupported()
    };
    Ok(LocalSpeech::with_scenario(app, scenario)?)
}

fn simulated_speech_requested() -> bool {
    std::env::var(SIMULATED_SPEECH_ENV).is_ok_and(|value| value.trim() == "1")
}

impl<R: Runtime> LocalSpeech<R> {
    /// Dictado simulado que reproduce el guion del escenario con esperas reales y emite los
    /// eventos a la webview de `app`.
    pub(crate) fn with_scenario(
        app: &AppHandle<R>,
        scenario: SimulatedScenario,
    ) -> Result<Self, LocalSpeechError> {
        let runtime = SpeechRuntime::spawn(
            |signals| SimulatedDriver::realtime(scenario, signals),
            tauri_event_sink(app.clone()),
        )?;
        Ok(Self {
            runtime,
            _marker: PhantomData,
        })
    }

    /// Estado del dictado para un idioma. No pide permisos.
    pub fn status(&self, locale: &str) -> Result<SpeechStatus, LocalSpeechError> {
        self.runtime.status(locale)
    }

    /// Pide al sistema que descargue el modelo del idioma y devuelve el estado posterior.
    pub fn prepare_model(&self, locale: &str) -> Result<SpeechStatus, LocalSpeechError> {
        self.runtime.prepare_model(locale)
    }

    /// Empieza a dictar o reanuda la sesión en pausa con el mismo `session_id`.
    pub fn start(&self, request: &SpeechStartRequest) -> Result<(), LocalSpeechError> {
        self.runtime.start(request)
    }

    /// Termina la sesión y emite como segmento final el texto provisional que quedara.
    pub fn stop(&self, session_id: &str) -> Result<(), LocalSpeechError> {
        self.runtime.stop(session_id)
    }

    /// Termina la sesión y descarta el texto provisional que quedara.
    pub fn cancel(&self, session_id: &str) -> Result<(), LocalSpeechError> {
        self.runtime.cancel(session_id)
    }
}
