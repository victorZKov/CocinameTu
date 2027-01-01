use serde::de::DeserializeOwned;
use serde::Serialize;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::plugin::mobile::PluginInvokeError;
use tauri::plugin::{PluginApi, PluginHandle};
use tauri::{AppHandle, Runtime};

use crate::bridge::{
    map_native_rejection, parse_native_signal, ContinueRecognitionArgs, LocaleArgs,
    NativeCaptureStarted, NativeCaptureStopped, NativeStatus, StartCaptureArgs, StopCaptureArgs,
};
use crate::models::{LocalSpeechError, SpeechEngineKind, SpeechStartRequest, SpeechStatus};
use crate::runtime::{tauri_event_sink, SignalSender, SpeechRuntime, WorkerMessage};
use crate::session::{FinalText, RecognitionDriver};

#[cfg(target_os = "android")]
const PLUGIN_IDENTIFIER: &str = "app.cocinametu.localspeech";

#[cfg(target_os = "ios")]
tauri::ios_plugin_binding!(init_plugin_local_speech);

/// Dictado en iOS y Android sobre el motor de transcripción local del sistema.
pub struct LocalSpeech<R: Runtime> {
    runtime: SpeechRuntime<NativeDriver<R>>,
}

pub fn init<R: Runtime, C: DeserializeOwned>(
    app: &AppHandle<R>,
    api: PluginApi<R, C>,
) -> Result<LocalSpeech<R>, Box<dyn std::error::Error>> {
    #[cfg(target_os = "android")]
    let handle = api.register_android_plugin(PLUGIN_IDENTIFIER, "LocalSpeechPlugin")?;
    #[cfg(target_os = "ios")]
    let handle = api.register_ios_plugin(init_plugin_local_speech)?;

    let runtime = SpeechRuntime::spawn(
        |signals| NativeDriver::new(handle, signals),
        tauri_event_sink(app.clone()),
    )?;
    Ok(LocalSpeech { runtime })
}

impl<R: Runtime> LocalSpeech<R> {
    /// Estado del dictado para un idioma. No pide permisos.
    pub fn status(&self, locale: &str) -> Result<SpeechStatus, LocalSpeechError> {
        self.runtime.status(locale)
    }

    /// Pide al sistema que descargue el modelo del idioma y devuelve el estado posterior.
    pub fn prepare_model(&self, locale: &str) -> Result<SpeechStatus, LocalSpeechError> {
        self.runtime.prepare_model(locale)
    }

    /// Empieza a dictar o reanuda la sesión en pausa con el mismo `session_id`. Pide los permisos
    /// de micrófono y de reconocimiento de voz si el usuario aún no ha decidido.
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

/// Motor nativo visto desde el controlador de sesión. Cada llamada espera la respuesta del código
/// Swift o Kotlin, así que no se debe hacer desde el hilo principal.
struct NativeDriver<R: Runtime> {
    handle: PluginHandle<R>,
    /// Canal por el que el código nativo envía las señales de todas las capturas. Se crea una sola
    /// vez porque Tauri conserva cada canal registrado mientras dura el proceso.
    channel: Channel,
}

impl<R: Runtime> NativeDriver<R> {
    fn new(handle: PluginHandle<R>, signals: SignalSender) -> Self {
        let channel: Channel = Channel::new(move |body| {
            if let InvokeResponseBody::Json(json) = body {
                if let Some(native) = parse_native_signal(&json) {
                    // Solo se encola: este cierre puede ejecutarse en el hilo principal del
                    // sistema, que no debe esperar al controlador de sesión.
                    let _ignored = signals.send(WorkerMessage::Signal {
                        capture_id: native.capture_id,
                        signal: native.signal,
                    });
                }
            }
            Ok(())
        });
        Self { handle, channel }
    }

    fn call<T: DeserializeOwned>(
        &self,
        command: &str,
        payload: impl Serialize,
    ) -> Result<T, LocalSpeechError> {
        self.handle
            .run_mobile_plugin(command, payload)
            .map_err(map_invoke_error)
    }
}

impl<R: Runtime> RecognitionDriver for NativeDriver<R> {
    fn status(&self, locale: &str) -> Result<SpeechStatus, LocalSpeechError> {
        let native: NativeStatus = self.call("status", LocaleArgs { locale })?;
        Ok(native.into())
    }

    fn prepare_model(&self, locale: &str) -> Result<SpeechStatus, LocalSpeechError> {
        let native: NativeStatus = self.call("prepareModel", LocaleArgs { locale })?;
        Ok(native.into())
    }

    fn open(&self, locale: &str, capture_id: u64) -> Result<SpeechEngineKind, LocalSpeechError> {
        let started: NativeCaptureStarted = self.call(
            "startCapture",
            StartCaptureArgs {
                locale,
                capture_id,
                channel: self.channel.clone(),
            },
        )?;
        Ok(started.engine)
    }

    fn continue_recognition(&self, capture_id: u64) -> Result<(), LocalSpeechError> {
        self.call(
            "continueRecognition",
            ContinueRecognitionArgs { capture_id },
        )
    }

    fn close(&self, finalize: bool) -> Option<FinalText> {
        let stopped: NativeCaptureStopped = self
            .call("stopCapture", StopCaptureArgs { finalize })
            .unwrap_or_default();
        stopped.into_final_text()
    }
}

fn map_invoke_error(error: PluginInvokeError) -> LocalSpeechError {
    match error {
        PluginInvokeError::InvokeRejected(response) => {
            map_native_rejection(response.code.as_deref(), response.message.as_deref())
        }
        other => LocalSpeechError::MobileBridge(other.to_string()),
    }
}
