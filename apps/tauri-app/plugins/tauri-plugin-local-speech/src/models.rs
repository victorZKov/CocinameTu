use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Evento con el texto completo del segmento que todavía se está diciendo.
pub const EVENT_PARTIAL: &str = "local-speech://partial";
/// Evento con un segmento de texto que ya no va a cambiar.
pub const EVENT_FINAL_SEGMENT: &str = "local-speech://final-segment";
/// Evento con el nivel de sonido del micrófono, entre 0 y 1.
pub const EVENT_LEVEL: &str = "local-speech://level";
/// Evento con un fallo del dictado y un mensaje para mostrar al usuario.
pub const EVENT_ERROR: &str = "local-speech://error";
/// Evento con el cambio de estado de la sesión de dictado.
pub const EVENT_STATE: &str = "local-speech://state";

/// Si el dispositivo puede transcribir voz sin enviar el audio fuera.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeechAvailability {
    /// Se puede dictar ya.
    Available,
    /// El motor existe, pero el sistema tiene que descargar antes el modelo del idioma.
    ModelDownloadRequired,
    /// Falta pedir el permiso de micrófono o el de reconocimiento de voz. `start` lo pide.
    PermissionRequired,
    /// El usuario denegó un permiso. Solo se puede cambiar en los ajustes del sistema.
    PermissionDenied,
    /// El dispositivo no tiene un motor de transcripción local para ese idioma.
    Unsupported,
}

/// Motor de transcripción que usa el dispositivo. Todos trabajan sin enviar el audio a servidores.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeechEngineKind {
    /// iOS 26 o posterior: `SpeechAnalyzer` con `SpeechTranscriber` o `DictationTranscriber`.
    IosSpeechAnalyzer,
    /// iOS anterior a 26: `SFSpeechRecognizer` con `requiresOnDeviceRecognition = true`.
    IosSfOnDevice,
    /// Android 12 o posterior: ML Kit GenAI Speech Recognition.
    AndroidMlkitGenai,
    /// Android 12 o posterior: `SpeechRecognizer.createOnDeviceSpeechRecognizer`.
    AndroidOnDeviceRecognizer,
    /// Motor simulado de escritorio, para tests y para probar la interfaz sin micrófono.
    Simulated,
}

/// Estado del dictado local para un idioma.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechStatus {
    pub availability: SpeechAvailability,
    /// Idioma que usará el motor, como etiqueta BCP 47 (`es-ES`).
    pub locale: String,
    /// Motor elegido. `None` cuando no hay ninguno.
    pub engine: Option<SpeechEngineKind>,
    /// `true` cuando el motor elegido transcribe en el dispositivo.
    pub on_device: bool,
}

impl SpeechStatus {
    /// Estado de un dispositivo sin motor de transcripción local.
    pub fn unsupported(locale: impl Into<String>) -> Self {
        Self {
            availability: SpeechAvailability::Unsupported,
            locale: locale.into(),
            engine: None,
            on_device: false,
        }
    }
}

/// Petición para empezar a dictar o para reanudar una sesión en pausa.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechStartRequest {
    /// Idioma del dictado, como etiqueta BCP 47 (`es-ES`).
    pub locale: String,
    /// Identificador que elige la interfaz. Todos los eventos de la sesión lo llevan.
    pub session_id: String,
}

/// Código de un fallo del dictado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeechErrorCode {
    PermissionDenied,
    /// Solo en iOS: el micrófono está permitido y el reconocimiento de voz no.
    SpeechPermissionDenied,
    ModelMissing,
    Unsupported,
    Interrupted,
    EngineFailure,
}

impl SpeechErrorCode {
    /// Frase única que la interfaz muestra tal cual a una persona mayor, sin términos técnicos.
    pub const fn user_message(self) -> &'static str {
        match self {
            Self::PermissionDenied => {
                "Para dictar tienes que dar permiso al micrófono en los ajustes del teléfono."
            }
            Self::SpeechPermissionDenied => {
                "Para dictar tienes que dar permiso a «Reconocimiento de voz» en los ajustes del teléfono, dentro de CocinameTu."
            }
            Self::ModelMissing => {
                "Antes de dictar hay que descargar el idioma, y para eso hace falta internet solo esta vez."
            }
            Self::Unsupported => {
                "Este teléfono no puede pasar la voz a texto sin internet, así que puedes escribir la receta o hacerle una foto."
            }
            Self::Interrupted => {
                "El dictado se ha parado por una llamada o un aviso; lo que has dicho está guardado y puedes pulsar Seguir hablando para continuar."
            }
            Self::EngineFailure => {
                "No he podido escucharte; pulsa el botón del micrófono para intentarlo otra vez."
            }
        }
    }
}

/// Estado de una sesión de dictado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeechSessionState {
    /// El micrófono está abierto y el motor transcribe.
    Listening,
    /// El micrófono está cerrado. `start` con el mismo `session_id` reanuda.
    Paused,
    /// La sesión ha terminado.
    Stopped,
}

/// Por qué se ha pausado la sesión, cuando la interfaz tiene que explicarlo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeechPauseReason {
    /// Nadie ha hablado durante [`crate::SILENCE_PAUSE_MS`].
    Silence,
}

/// Carga del evento `local-speech://partial`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechPartialPayload {
    pub session_id: String,
    /// Texto completo del segmento que se está diciendo. Sustituye al parcial anterior.
    pub text: String,
}

/// Carga del evento `local-speech://final-segment`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeechFinalSegmentPayload {
    pub session_id: String,
    pub text: String,
    /// Confianza del motor entre 0 y 1. `None` cuando el motor no la da.
    pub confidence: Option<f32>,
}

/// Carga del evento `local-speech://level`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeechLevelPayload {
    pub session_id: String,
    /// Nivel de sonido entre 0 y 1.
    pub level: f32,
}

/// Carga del evento `local-speech://error`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechErrorPayload {
    pub session_id: String,
    pub code: SpeechErrorCode,
    /// Frase en español para mostrar al usuario.
    pub message: String,
}

/// Carga del evento `local-speech://state`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechStatePayload {
    pub session_id: String,
    pub state: SpeechSessionState,
    /// Solo va en la pausa por silencio: las interrupciones ya envían su propio aviso.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<SpeechPauseReason>,
}

/// Evento que el plugin emite a la webview.
#[derive(Debug, Clone, PartialEq)]
pub enum SpeechEvent {
    Partial(SpeechPartialPayload),
    FinalSegment(SpeechFinalSegmentPayload),
    Level(SpeechLevelPayload),
    Error(SpeechErrorPayload),
    State(SpeechStatePayload),
}

impl SpeechEvent {
    pub fn partial(session_id: impl Into<String>, text: impl Into<String>) -> Self {
        Self::Partial(SpeechPartialPayload {
            session_id: session_id.into(),
            text: text.into(),
        })
    }

    pub fn final_segment(
        session_id: impl Into<String>,
        text: impl Into<String>,
        confidence: Option<f32>,
    ) -> Self {
        Self::FinalSegment(SpeechFinalSegmentPayload {
            session_id: session_id.into(),
            text: text.into(),
            confidence,
        })
    }

    pub fn level(session_id: impl Into<String>, level: f32) -> Self {
        Self::Level(SpeechLevelPayload {
            session_id: session_id.into(),
            level,
        })
    }

    /// Evento de fallo con la frase para el usuario que corresponde al código.
    pub fn error(session_id: impl Into<String>, code: SpeechErrorCode) -> Self {
        Self::Error(SpeechErrorPayload {
            session_id: session_id.into(),
            code,
            message: code.user_message().to_string(),
        })
    }

    pub fn state(session_id: impl Into<String>, state: SpeechSessionState) -> Self {
        Self::State(SpeechStatePayload {
            session_id: session_id.into(),
            state,
            reason: None,
        })
    }

    pub fn paused_by_silence(session_id: impl Into<String>) -> Self {
        Self::State(SpeechStatePayload {
            session_id: session_id.into(),
            state: SpeechSessionState::Paused,
            reason: Some(SpeechPauseReason::Silence),
        })
    }

    /// Nombre del evento de Tauri con el que se emite.
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Partial(_) => EVENT_PARTIAL,
            Self::FinalSegment(_) => EVENT_FINAL_SEGMENT,
            Self::Level(_) => EVENT_LEVEL,
            Self::Error(_) => EVENT_ERROR,
            Self::State(_) => EVENT_STATE,
        }
    }

    /// Sesión de dictado a la que pertenece el evento.
    pub fn session_id(&self) -> &str {
        match self {
            Self::Partial(payload) => &payload.session_id,
            Self::FinalSegment(payload) => &payload.session_id,
            Self::Level(payload) => &payload.session_id,
            Self::Error(payload) => &payload.session_id,
            Self::State(payload) => &payload.session_id,
        }
    }
}

/// Errores tipados y serializables del plugin `tauri-plugin-local-speech`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum LocalSpeechError {
    #[error("este dispositivo no tiene transcripción de voz local para el idioma pedido")]
    Unsupported,

    #[error("permiso de micrófono denegado")]
    PermissionDenied,

    #[error("permiso de reconocimiento de voz denegado")]
    SpeechPermissionDenied,

    #[error("falta descargar el modelo de idioma para transcribir en el dispositivo")]
    ModelMissing,

    #[error("el identificador de sesión de dictado está vacío")]
    InvalidSessionId,

    #[error("fallo del motor de transcripción: {0}")]
    EngineFailure(String),

    #[error("error del puente móvil nativo de voz: {0}")]
    MobileBridge(String),

    #[error("bloqueo interno de estado en el motor de voz: {0}")]
    InternalState(String),
}

impl LocalSpeechError {
    /// Código con el que este error se comunica en el evento `local-speech://error`.
    pub const fn event_code(&self) -> SpeechErrorCode {
        match self {
            Self::Unsupported => SpeechErrorCode::Unsupported,
            Self::PermissionDenied => SpeechErrorCode::PermissionDenied,
            Self::SpeechPermissionDenied => SpeechErrorCode::SpeechPermissionDenied,
            Self::ModelMissing => SpeechErrorCode::ModelMissing,
            Self::InvalidSessionId
            | Self::EngineFailure(_)
            | Self::MobileBridge(_)
            | Self::InternalState(_) => SpeechErrorCode::EngineFailure,
        }
    }
}
