//! Reglas de una sesión de dictado, comunes a todos los motores.
//!
//! El código nativo (Swift, Kotlin) y el motor simulado solo abren el micrófono y entregan lo que el
//! motor reconoce. Este módulo decide qué eventos recibe la interfaz: cuándo un texto pasa a ser
//! definitivo, cuándo se encadena otra sesión de reconocimiento, cuándo se suelta el micrófono por
//! silencio y qué ocurre al detener, cancelar o interrumpir.

use std::sync::Arc;

use serde::Deserialize;

use crate::models::{
    LocalSpeechError, SpeechEngineKind, SpeechErrorCode, SpeechEvent, SpeechSessionState,
    SpeechStartRequest, SpeechStatus,
};

/// Tiempo sin habla tras el cual se suelta el micrófono y la sesión queda en pausa.
pub const SILENCE_PAUSE_MS: u64 = 8_000;

/// Separación mínima entre dos eventos de nivel de sonido: como mucho 10 por segundo.
pub const LEVEL_MIN_INTERVAL_MS: u64 = 100;

/// Una sesión de reconocimiento que termina sin texto antes de este tiempo cuenta como arranque fallido.
const FAILED_RUN_MAX_MS: u64 = 400;

/// Arranques fallidos seguidos que se toleran antes de dar el motor por averiado.
const MAX_FAILED_RUNS: u32 = 4;

/// Reloj monótono en milisegundos. Los tests usan uno manual.
pub trait Clock: Send + Sync {
    fn now_ms(&self) -> u64;
}

/// Texto definitivo que el motor entrega al cerrar la captura.
#[derive(Debug, Clone, PartialEq)]
pub struct FinalText {
    pub text: String,
    pub confidence: Option<f32>,
}

/// Operaciones que el controlador pide al motor de transcripción del dispositivo.
pub trait RecognitionDriver: Send + Sync {
    /// Estado del motor para un idioma. No muestra ningún diálogo de permisos.
    fn status(&self, locale: &str) -> Result<SpeechStatus, LocalSpeechError>;

    /// Pide al sistema que descargue el modelo del idioma y devuelve el estado posterior.
    fn prepare_model(&self, locale: &str) -> Result<SpeechStatus, LocalSpeechError>;

    /// Pide los permisos que falten, abre el micrófono y arranca el reconocimiento.
    /// Las señales de esta captura llegan después con el mismo `capture_id`.
    fn open(&self, locale: &str, capture_id: u64) -> Result<SpeechEngineKind, LocalSpeechError>;

    /// Arranca otra sesión de reconocimiento con el micrófono ya abierto.
    fn continue_recognition(&self, capture_id: u64) -> Result<(), LocalSpeechError>;

    /// Cierra el reconocimiento y suelta el micrófono. Con `finalize`, el motor termina de procesar
    /// el audio que ya tiene y devuelve el texto que aún no había entregado como definitivo.
    fn close(&self, finalize: bool) -> Option<FinalText>;
}

/// Lo que el motor comunica mientras el micrófono está abierto.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EngineSignal {
    /// Texto provisional del segmento en curso. Sustituye al provisional anterior.
    Partial { text: String },
    /// Texto que el motor ya no va a cambiar.
    Final {
        text: String,
        #[serde(default)]
        confidence: Option<f32>,
    },
    /// Nivel de sonido del micrófono entre 0 y 1.
    Level { level: f32 },
    /// El sistema cerró la sesión de reconocimiento por silencio o por duración máxima.
    /// El micrófono sigue reservado hasta `continue_recognition` o `close`.
    RunEnded,
    /// Una llamada u otra aplicación se quedó con el audio.
    Interrupted,
    /// El motor falló y no puede seguir.
    Failure { code: SpeechErrorCode },
}

#[derive(Debug)]
struct Capture {
    id: u64,
    engine: SpeechEngineKind,
    /// Texto provisional que todavía no se ha emitido como segmento final.
    pending_partial: String,
    last_voice_ms: u64,
    last_level_ms: Option<u64>,
    run_started_ms: u64,
    run_had_text: bool,
    failed_runs: u32,
}

impl Capture {
    fn new(id: u64, engine: SpeechEngineKind, now_ms: u64) -> Self {
        Self {
            id,
            engine,
            pending_partial: String::new(),
            last_voice_ms: now_ms,
            last_level_ms: None,
            run_started_ms: now_ms,
            run_had_text: false,
            failed_runs: 0,
        }
    }

    fn heard_text(&mut self, now_ms: u64) {
        self.last_voice_ms = now_ms;
        self.run_had_text = true;
    }
}

#[derive(Debug)]
enum Phase {
    Listening(Capture),
    Paused,
}

#[derive(Debug)]
struct Session {
    id: String,
    phase: Phase,
}

/// Qué hacer cuando el sistema cierra una sesión de reconocimiento.
enum AfterRun {
    Continue,
    Pause,
    Fail,
}

/// Máquina de estados de la sesión de dictado. Solo hay una sesión a la vez, porque solo hay un micrófono.
pub struct SessionController<D: RecognitionDriver> {
    driver: Arc<D>,
    clock: Arc<dyn Clock>,
    session: Option<Session>,
    next_capture_id: u64,
}

impl<D: RecognitionDriver> SessionController<D> {
    pub fn new(driver: Arc<D>, clock: Arc<dyn Clock>) -> Self {
        Self {
            driver,
            clock,
            session: None,
            next_capture_id: 1,
        }
    }

    /// `true` mientras el micrófono está abierto.
    pub fn is_listening(&self) -> bool {
        matches!(
            self.session,
            Some(Session {
                phase: Phase::Listening(_),
                ..
            })
        )
    }

    /// Empieza una sesión o reanuda la que está en pausa con el mismo identificador.
    ///
    /// Si ya hay otra sesión, primero la cierra como haría `stop`. Si no se puede abrir el micrófono,
    /// emite `error` y `stopped` y devuelve el mismo fallo como error.
    pub fn start(
        &mut self,
        request: &SpeechStartRequest,
        emit: &mut dyn FnMut(SpeechEvent),
    ) -> Result<(), LocalSpeechError> {
        let session_id = valid_session_id(&request.session_id)?;

        if let Some(session) = &self.session {
            if session.id == session_id && matches!(session.phase, Phase::Listening(_)) {
                return Ok(());
            }
        }

        if let Some(mut other) = self.session.take_if(|session| session.id != session_id) {
            if let Phase::Listening(capture) = &mut other.phase {
                let final_text = self.driver.close(true);
                flush_pending(&other.id, capture, final_text, emit);
            }
            emit(SpeechEvent::state(&other.id, SpeechSessionState::Stopped));
        }

        let capture_id = self.next_capture_id;
        self.next_capture_id = self.next_capture_id.wrapping_add(1);

        match self.driver.open(&request.locale, capture_id) {
            Ok(engine) => {
                // El reloj del silencio empieza cuando el micrófono ya está abierto, no antes del
                // diálogo de permisos.
                let now_ms = self.clock.now_ms();
                self.session = Some(Session {
                    id: session_id.to_string(),
                    phase: Phase::Listening(Capture::new(capture_id, engine, now_ms)),
                });
                emit(SpeechEvent::state(
                    session_id,
                    SpeechSessionState::Listening,
                ));
                Ok(())
            }
            Err(error) => {
                self.session = None;
                emit(SpeechEvent::error(session_id, error.event_code()));
                emit(SpeechEvent::state(session_id, SpeechSessionState::Stopped));
                Err(error)
            }
        }
    }

    /// Termina la sesión y emite como segmento final el texto provisional que quedara.
    ///
    /// Es idempotente: si la sesión ya no existe, solo emite `stopped`.
    pub fn stop(
        &mut self,
        session_id: &str,
        emit: &mut dyn FnMut(SpeechEvent),
    ) -> Result<(), LocalSpeechError> {
        let session_id = valid_session_id(session_id)?;
        if let Some(mut session) = self.session.take_if(|session| session.id == session_id) {
            if let Phase::Listening(capture) = &mut session.phase {
                let final_text = self.driver.close(true);
                flush_pending(&session.id, capture, final_text, emit);
            }
        }
        emit(SpeechEvent::state(session_id, SpeechSessionState::Stopped));
        Ok(())
    }

    /// Termina la sesión y descarta el texto provisional que quedara.
    ///
    /// Es idempotente: si la sesión ya no existe, solo emite `stopped`.
    pub fn cancel(
        &mut self,
        session_id: &str,
        emit: &mut dyn FnMut(SpeechEvent),
    ) -> Result<(), LocalSpeechError> {
        let session_id = valid_session_id(session_id)?;
        if let Some(session) = self.session.take_if(|session| session.id == session_id) {
            if matches!(session.phase, Phase::Listening(_)) {
                let _discarded = self.driver.close(false);
            }
        }
        emit(SpeechEvent::state(session_id, SpeechSessionState::Stopped));
        Ok(())
    }

    /// Procesa una señal del motor. Ignora las de capturas que ya se cerraron.
    pub fn handle_signal(
        &mut self,
        capture_id: u64,
        signal: EngineSignal,
        emit: &mut dyn FnMut(SpeechEvent),
    ) {
        let now_ms = self.clock.now_ms();
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let Phase::Listening(capture) = &mut session.phase else {
            return;
        };
        if capture.id != capture_id {
            return;
        }

        match signal {
            EngineSignal::Partial { text } => {
                let text = text.trim();
                // Un parcial vacío no borra el texto pendiente: lo sustituirá un parcial con texto,
                // un final, o se emitirá al cerrar la sesión de reconocimiento.
                if text.is_empty() || text == capture.pending_partial {
                    return;
                }
                if restarts_without_final(capture.engine, &capture.pending_partial, text) {
                    let previous = std::mem::take(&mut capture.pending_partial);
                    emit(SpeechEvent::final_segment(&session.id, previous, None));
                }
                capture.heard_text(now_ms);
                capture.pending_partial = text.to_string();
                emit(SpeechEvent::partial(&session.id, text));
            }
            EngineSignal::Final { text, confidence } => {
                let text = text.trim();
                // Un final vacío no aporta texto: el pendiente se conserva.
                if text.is_empty() {
                    return;
                }
                capture.pending_partial.clear();
                capture.heard_text(now_ms);
                emit(SpeechEvent::final_segment(
                    &session.id,
                    text,
                    clean_confidence(confidence),
                ));
            }
            EngineSignal::Level { level } => {
                let due = capture
                    .last_level_ms
                    .is_none_or(|last| now_ms.saturating_sub(last) >= LEVEL_MIN_INTERVAL_MS);
                if due {
                    capture.last_level_ms = Some(now_ms);
                    emit(SpeechEvent::level(&session.id, clean_level(level)));
                }
            }
            EngineSignal::RunEnded => self.recognition_run_ended(now_ms, emit),
            EngineSignal::Interrupted => self.interrupt(emit),
            EngineSignal::Failure { code } => {
                if code == SpeechErrorCode::Interrupted {
                    self.interrupt(emit);
                } else {
                    self.fail(code, emit);
                }
            }
        }
    }

    /// Comprueba el silencio. Hay que llamarlo varias veces por segundo mientras se escucha.
    pub fn tick(&mut self, emit: &mut dyn FnMut(SpeechEvent)) {
        let now_ms = self.clock.now_ms();
        let silent = match &self.session {
            Some(Session {
                phase: Phase::Listening(capture),
                ..
            }) => now_ms.saturating_sub(capture.last_voice_ms) >= SILENCE_PAUSE_MS,
            _ => false,
        };
        if silent {
            self.pause(emit);
        }
    }

    /// El sistema cerró la sesión de reconocimiento: se emite el texto pendiente y, si la persona
    /// sigue hablando, se arranca otra sin soltar el micrófono.
    fn recognition_run_ended(&mut self, now_ms: u64, emit: &mut dyn FnMut(SpeechEvent)) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let Phase::Listening(capture) = &mut session.phase else {
            return;
        };

        flush_pending(&session.id, capture, None, emit);

        let failed_start = !capture.run_had_text
            && now_ms.saturating_sub(capture.run_started_ms) < FAILED_RUN_MAX_MS;
        capture.failed_runs = if failed_start {
            capture.failed_runs + 1
        } else {
            0
        };

        let next = if capture.failed_runs >= MAX_FAILED_RUNS {
            AfterRun::Fail
        } else if now_ms.saturating_sub(capture.last_voice_ms) >= SILENCE_PAUSE_MS {
            AfterRun::Pause
        } else if self.driver.continue_recognition(capture.id).is_ok() {
            capture.run_started_ms = now_ms;
            capture.run_had_text = false;
            AfterRun::Continue
        } else {
            AfterRun::Fail
        };

        match next {
            AfterRun::Continue => {}
            AfterRun::Pause => self.pause(emit),
            AfterRun::Fail => self.fail(SpeechErrorCode::EngineFailure, emit),
        }
    }

    /// Suelta el micrófono por silencio. La sesión queda en pausa y se puede reanudar.
    fn pause(&mut self, emit: &mut dyn FnMut(SpeechEvent)) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let Phase::Listening(capture) = &mut session.phase else {
            return;
        };
        let final_text = self.driver.close(!capture.pending_partial.is_empty());
        flush_pending(&session.id, capture, final_text, emit);
        session.phase = Phase::Paused;
        emit(SpeechEvent::state(&session.id, SpeechSessionState::Paused));
    }

    /// Una llamada u otra aplicación cortó el audio: se conserva lo reconocido y la sesión queda en pausa.
    fn interrupt(&mut self, emit: &mut dyn FnMut(SpeechEvent)) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let Phase::Listening(capture) = &mut session.phase else {
            return;
        };
        flush_pending(&session.id, capture, None, emit);
        let _discarded = self.driver.close(false);
        session.phase = Phase::Paused;
        emit(SpeechEvent::error(
            &session.id,
            SpeechErrorCode::Interrupted,
        ));
        emit(SpeechEvent::state(&session.id, SpeechSessionState::Paused));
    }

    /// El motor no puede seguir: se conserva lo reconocido y la sesión termina.
    fn fail(&mut self, code: SpeechErrorCode, emit: &mut dyn FnMut(SpeechEvent)) {
        let Some(mut session) = self.session.take() else {
            return;
        };
        if let Phase::Listening(capture) = &mut session.phase {
            flush_pending(&session.id, capture, None, emit);
            let _discarded = self.driver.close(false);
        }
        emit(SpeechEvent::error(&session.id, code));
        emit(SpeechEvent::state(&session.id, SpeechSessionState::Stopped));
    }
}

/// Emite como segmento final el texto que el motor devuelve al cerrar o, si no devuelve ninguno,
/// el último texto provisional.
fn flush_pending(
    session_id: &str,
    capture: &mut Capture,
    final_text: Option<FinalText>,
    emit: &mut dyn FnMut(SpeechEvent),
) {
    let pending = std::mem::take(&mut capture.pending_partial);
    if let Some(final_text) = final_text {
        let text = final_text.text.trim();
        if !text.is_empty() {
            emit(SpeechEvent::final_segment(
                session_id,
                text,
                clean_confidence(final_text.confidence),
            ));
            return;
        }
    }
    if !pending.is_empty() {
        emit(SpeechEvent::final_segment(session_id, pending, None));
    }
}

fn valid_session_id(session_id: &str) -> Result<&str, LocalSpeechError> {
    if session_id.trim().is_empty() {
        Err(LocalSpeechError::InvalidSessionId)
    } else {
        Ok(session_id)
    }
}

/// Detecta que el motor ha empezado una frase nueva sin haber dado por final la anterior.
///
/// Solo se aplica a `SFSpeechRecognizer`, que entrega un único texto acumulado por sesión de
/// reconocimiento y en algunas versiones de iOS lo vacía tras una pausa de quien habla. Un parcial
/// con la mitad de palabras o menos que el anterior no es una corrección del mismo texto. Los demás
/// motores avisan con una señal `Final` antes de empezar otra frase.
fn restarts_without_final(engine: SpeechEngineKind, previous: &str, next: &str) -> bool {
    if engine != SpeechEngineKind::IosSfOnDevice {
        return false;
    }
    let previous_words = previous.split_whitespace().count();
    let next_words = next.split_whitespace().count();
    previous_words >= 4 && next_words * 2 <= previous_words
}

fn clean_confidence(confidence: Option<f32>) -> Option<f32> {
    confidence
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map(|value| value.min(1.0))
}

fn clean_level(level: f32) -> f32 {
    if level.is_finite() {
        level.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;

    use super::*;

    const SESSION: &str = "dictado-1";

    /// Motor que acepta todas las peticiones y anota qué capturas abre y cuántas veces cierra.
    #[derive(Default)]
    struct RecordingDriver {
        opened: Mutex<Vec<u64>>,
        closed: AtomicU64,
    }

    impl RecognitionDriver for RecordingDriver {
        fn status(&self, locale: &str) -> Result<SpeechStatus, LocalSpeechError> {
            Ok(SpeechStatus::unsupported(locale))
        }

        fn prepare_model(&self, locale: &str) -> Result<SpeechStatus, LocalSpeechError> {
            self.status(locale)
        }

        fn open(
            &self,
            _locale: &str,
            capture_id: u64,
        ) -> Result<SpeechEngineKind, LocalSpeechError> {
            self.opened
                .lock()
                .map_err(|error| LocalSpeechError::InternalState(error.to_string()))?
                .push(capture_id);
            Ok(SpeechEngineKind::Simulated)
        }

        fn continue_recognition(&self, _capture_id: u64) -> Result<(), LocalSpeechError> {
            Ok(())
        }

        fn close(&self, _finalize: bool) -> Option<FinalText> {
            self.closed.fetch_add(1, Ordering::SeqCst);
            None
        }
    }

    struct StoppedClock;

    impl Clock for StoppedClock {
        fn now_ms(&self) -> u64 {
            0
        }
    }

    fn controller() -> (Arc<RecordingDriver>, SessionController<RecordingDriver>) {
        let driver = Arc::new(RecordingDriver::default());
        let controller = SessionController::new(Arc::clone(&driver), Arc::new(StoppedClock));
        (driver, controller)
    }

    fn request() -> SpeechStartRequest {
        SpeechStartRequest {
            locale: "es-ES".to_string(),
            session_id: SESSION.to_string(),
        }
    }

    fn partial(text: &str) -> EngineSignal {
        EngineSignal::Partial {
            text: text.to_string(),
        }
    }

    fn final_text(text: &str) -> EngineSignal {
        EngineSignal::Final {
            text: text.to_string(),
            confidence: None,
        }
    }

    #[test]
    fn signals_with_another_capture_id_are_ignored() {
        let (_driver, mut controller) = controller();
        let mut events = Vec::new();
        controller
            .start(&request(), &mut |event| events.push(event))
            .expect("la sesión empieza");
        events.clear();

        controller.handle_signal(1, partial("dos huevos"), &mut |event| events.push(event));
        controller.handle_signal(7, partial("texto de otra captura"), &mut |event| {
            events.push(event)
        });
        controller.handle_signal(7, EngineSignal::Interrupted, &mut |event| {
            events.push(event)
        });

        assert_eq!(events, vec![SpeechEvent::partial(SESSION, "dos huevos")]);
        assert!(controller.is_listening());
    }

    #[test]
    fn signals_that_arrive_after_stop_are_ignored() {
        let (driver, mut controller) = controller();
        let mut events = Vec::new();
        controller
            .start(&request(), &mut |event| events.push(event))
            .expect("la sesión empieza");
        controller.handle_signal(1, partial("dos huevos"), &mut |event| events.push(event));
        controller
            .stop(SESSION, &mut |event| events.push(event))
            .expect("la sesión termina");
        events.clear();

        controller.handle_signal(1, partial("texto tardío"), &mut |event| events.push(event));
        controller.handle_signal(1, final_text("texto tardío"), &mut |event| {
            events.push(event)
        });
        controller.handle_signal(1, EngineSignal::RunEnded, &mut |event| events.push(event));
        controller.tick(&mut |event| events.push(event));

        assert_eq!(events, Vec::new());
        assert_eq!(driver.closed.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn signals_from_the_capture_before_a_pause_are_ignored_after_resuming() {
        let (driver, mut controller) = controller();
        let mut events = Vec::new();
        controller
            .start(&request(), &mut |event| events.push(event))
            .expect("la sesión empieza");
        controller.handle_signal(1, EngineSignal::Interrupted, &mut |event| {
            events.push(event)
        });
        assert!(!controller.is_listening());

        // En pausa no hay captura: una señal tardía de la anterior no cambia nada.
        events.clear();
        controller.handle_signal(1, final_text("texto tardío"), &mut |event| {
            events.push(event)
        });
        assert_eq!(events, Vec::new());

        controller
            .start(&request(), &mut |event| events.push(event))
            .expect("la sesión se reanuda");
        events.clear();

        // La captura nueva tiene otro identificador: lo que quede de la anterior se descarta.
        controller.handle_signal(1, final_text("texto tardío"), &mut |event| {
            events.push(event)
        });
        controller.handle_signal(1, EngineSignal::Interrupted, &mut |event| {
            events.push(event)
        });
        assert_eq!(events, Vec::new());
        assert!(controller.is_listening());

        controller.handle_signal(2, final_text("tres huevos"), &mut |event| {
            events.push(event)
        });
        assert_eq!(
            events,
            vec![SpeechEvent::final_segment(SESSION, "tres huevos", None)]
        );
        assert_eq!(
            *driver.opened.lock().expect("registro de capturas"),
            vec![1, 2]
        );
    }
}
