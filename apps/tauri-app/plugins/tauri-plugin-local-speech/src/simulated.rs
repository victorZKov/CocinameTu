//! Motor de transcripción simulado para escritorio: sigue un guion en vez de escuchar un micrófono.
//!
//! Sirve para los tests del contrato (`SimulatedSpeechEngine`, con reloj manual) y para probar la
//! interfaz en un ordenador (`COCINAMETU_SIMULATED_SPEECH=1`, con esperas reales).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::models::{
    LocalSpeechError, SpeechAvailability, SpeechEngineKind, SpeechErrorCode, SpeechEvent,
    SpeechStartRequest, SpeechStatus,
};
use crate::runtime::{SignalSender, WorkerMessage};
use crate::session::{Clock, EngineSignal, FinalText, RecognitionDriver, SessionController};

/// Paso del reloj manual: el silencio se comprueba cada 100 ms simulados.
const VIRTUAL_TICK_MS: u64 = 100;

/// Cada cuánto comprueba el reproductor en tiempo real si la captura sigue abierta.
const REALTIME_POLL: Duration = Duration::from_millis(20);

/// Un paso del guion del motor simulado.
#[derive(Debug, Clone, PartialEq)]
pub enum SimulatedStep {
    /// Pasa el tiempo sin que el motor entregue nada.
    Wait { ms: u64 },
    /// Nivel de sonido del micrófono entre 0 y 1.
    Level { level: f32 },
    /// Texto provisional del segmento en curso.
    Partial { text: String },
    /// Texto definitivo de un segmento.
    Final {
        text: String,
        confidence: Option<f32>,
    },
    /// El sistema cierra la sesión de reconocimiento por silencio o por duración máxima.
    EndRecognitionRun,
    /// Entra una llamada u otra aplicación se queda con el audio.
    Interruption,
    /// El motor falla y no puede seguir.
    EngineFailure,
}

impl SimulatedStep {
    pub fn wait(ms: u64) -> Self {
        Self::Wait { ms }
    }

    pub fn level(level: f32) -> Self {
        Self::Level { level }
    }

    pub fn partial(text: impl Into<String>) -> Self {
        Self::Partial { text: text.into() }
    }

    pub fn final_text(text: impl Into<String>, confidence: Option<f32>) -> Self {
        Self::Final {
            text: text.into(),
            confidence,
        }
    }

    /// Señal que el motor enviaría por este paso. `Wait` no envía ninguna.
    fn into_signal(self) -> Option<EngineSignal> {
        match self {
            Self::Wait { .. } => None,
            Self::Level { level } => Some(EngineSignal::Level { level }),
            Self::Partial { text } => Some(EngineSignal::Partial { text }),
            Self::Final { text, confidence } => Some(EngineSignal::Final { text, confidence }),
            Self::EndRecognitionRun => Some(EngineSignal::RunEnded),
            Self::Interruption => Some(EngineSignal::Interrupted),
            Self::EngineFailure => Some(EngineSignal::Failure {
                code: SpeechErrorCode::EngineFailure,
            }),
        }
    }
}

/// Permiso de micrófono y de reconocimiento de voz en el dispositivo simulado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimulatedPermission {
    Granted,
    /// El sistema todavía no ha preguntado. `grant_when_asked` es lo que responderá el usuario.
    NotAsked {
        grant_when_asked: bool,
    },
    Denied,
}

/// Situación de partida del dispositivo simulado y guion de lo que oirá el motor.
#[derive(Debug, Clone, PartialEq)]
pub struct SimulatedScenario {
    /// `false`: el dispositivo no tiene transcripción local.
    pub supported: bool,
    /// `false`: falta descargar el modelo de idioma.
    pub model_installed: bool,
    pub permission: SimulatedPermission,
    /// Motor que declara el dispositivo simulado.
    pub engine: SpeechEngineKind,
    /// Guion que el motor sigue mientras el micrófono está abierto. Continúa tras una pausa.
    pub steps: Vec<SimulatedStep>,
    /// Texto que el motor entrega al cerrar con `stop`, en lugar del último provisional.
    pub final_on_stop: Option<String>,
    /// `true`: cada `start` carga uno de los tres guiones de demostración, por turnos.
    pub demo_scripts: bool,
}

impl SimulatedScenario {
    /// Dispositivo con dictado disponible: modelo instalado y permisos concedidos.
    pub fn available() -> Self {
        Self {
            supported: true,
            model_installed: true,
            permission: SimulatedPermission::Granted,
            engine: SpeechEngineKind::Simulated,
            steps: Vec::new(),
            final_on_stop: None,
            demo_scripts: false,
        }
    }

    /// Dispositivo sin transcripción local.
    pub fn unsupported() -> Self {
        Self {
            supported: false,
            ..Self::available()
        }
    }

    /// Dispositivo al que le falta descargar el modelo de idioma.
    pub fn without_model() -> Self {
        Self {
            model_installed: false,
            ..Self::available()
        }
    }

    /// Dispositivo en el que el usuario ya denegó el permiso.
    pub fn permission_denied() -> Self {
        Self {
            permission: SimulatedPermission::Denied,
            ..Self::available()
        }
    }

    /// Dispositivo en el que el sistema todavía no ha pedido el permiso.
    pub fn permission_not_asked(grant_when_asked: bool) -> Self {
        Self {
            permission: SimulatedPermission::NotAsked { grant_when_asked },
            ..Self::available()
        }
    }

    /// Dispositivo disponible que responde a cada `start` con un guion de demostración.
    pub fn demo() -> Self {
        Self {
            demo_scripts: true,
            ..Self::available()
        }
    }

    pub fn with_steps(mut self, steps: impl IntoIterator<Item = SimulatedStep>) -> Self {
        self.steps = steps.into_iter().collect();
        self
    }

    pub fn with_engine(mut self, engine: SpeechEngineKind) -> Self {
        self.engine = engine;
        self
    }

    pub fn with_final_on_stop(mut self, text: impl Into<String>) -> Self {
        self.final_on_stop = Some(text.into());
        self
    }
}

/// Los tres guiones de demostración, en el orden en que se reproducen: nombre del plato,
/// ingredientes con raciones y pasos. Imitan un dictado real: sin puntuación, con una muletilla y
/// con una rectificación.
pub fn demo_scripts() -> [Vec<SimulatedStep>; 3] {
    let dish_name = spoken_segment("tortilla de patatas de la abuela", 0.93);

    let mut ingredients = spoken_segment(
        "para cuatro personas lleva un kilo de patatas una cebolla grande",
        0.9,
    );
    ingredients.extend(spoken_segment(
        "eh cinco huevos no seis huevos un vaso de aceite de oliva y una pizca de sal",
        0.86,
    ));

    let mut steps = spoken_segment(
        "primero pelamos las patatas y las cortamos en rodajas finas",
        0.91,
    );
    steps.extend(spoken_segment(
        "luego las freímos con la cebolla a fuego lento unos veinte minutos",
        0.88,
    ));
    // El sistema corta aquí la sesión de reconocimiento. El plugin encadena otra sin perder texto.
    steps.push(SimulatedStep::wait(900));
    steps.push(SimulatedStep::EndRecognitionRun);
    steps.extend(spoken_segment(
        "después batimos los huevos lo mezclamos todo y ya por último cuajamos la tortilla tres minutos por cada lado",
        0.87,
    ));

    [dish_name, ingredients, steps]
}

/// Pasos de una frase dicha a ritmo normal: niveles de sonido cada 100 ms, un texto provisional
/// cada dos palabras y el texto definitivo al terminar.
fn spoken_segment(text: &str, confidence: f32) -> Vec<SimulatedStep> {
    const LEVELS: [f32; 6] = [0.38, 0.64, 0.47, 0.72, 0.41, 0.58];

    let words: Vec<&str> = text.split_whitespace().collect();
    let mut steps = Vec::new();
    let mut level_index = 0;
    let mut spoken = String::new();

    for pair in words.chunks(2) {
        for _ in 0..3 {
            steps.push(SimulatedStep::level(LEVELS[level_index % LEVELS.len()]));
            steps.push(SimulatedStep::wait(100));
            level_index += 1;
        }
        for word in pair {
            if !spoken.is_empty() {
                spoken.push(' ');
            }
            spoken.push_str(word);
        }
        steps.push(SimulatedStep::partial(spoken.clone()));
    }

    steps.push(SimulatedStep::wait(250));
    steps.push(SimulatedStep::final_text(text, Some(confidence)));
    steps.push(SimulatedStep::level(0.04));
    steps.push(SimulatedStep::wait(700));
    steps
}

#[derive(Debug)]
struct SimulatedState {
    supported: bool,
    model_installed: bool,
    permission: SimulatedPermission,
    engine: SpeechEngineKind,
    steps: VecDeque<SimulatedStep>,
    final_on_stop: Option<String>,
    /// `Some(n)` en modo demostración: `n` guiones reproducidos hasta ahora.
    demo_scripts_played: Option<usize>,
    /// Captura con el micrófono abierto.
    open_capture: Option<u64>,
    /// `false` desde que el sistema cierra la sesión de reconocimiento hasta que se encadena otra.
    recognizing: bool,
    recognition_runs: u32,
    permission_prompts: u32,
}

/// Qué puede hacer el reproductor del guion a continuación.
enum NextStep {
    Step(SimulatedStep),
    /// La sesión de reconocimiento está cerrada y nadie ha encadenado otra todavía.
    NotRecognizing,
    /// El guion ha terminado o el micrófono ya no pertenece a esa captura.
    Done,
}

impl SimulatedState {
    fn supports(&self, locale: &str) -> bool {
        self.supported && is_spanish(locale)
    }

    fn status(&self, locale: &str) -> SpeechStatus {
        let locale = normalize_locale(locale);
        if !self.supports(&locale) {
            return SpeechStatus::unsupported(locale);
        }
        let availability = match self.permission {
            SimulatedPermission::Denied => SpeechAvailability::PermissionDenied,
            _ if !self.model_installed => SpeechAvailability::ModelDownloadRequired,
            SimulatedPermission::NotAsked { .. } => SpeechAvailability::PermissionRequired,
            SimulatedPermission::Granted => SpeechAvailability::Available,
        };
        SpeechStatus {
            availability,
            locale,
            engine: Some(self.engine),
            on_device: true,
        }
    }

    fn next_step(&mut self, capture_id: u64) -> NextStep {
        if self.open_capture != Some(capture_id) {
            return NextStep::Done;
        }
        if !self.recognizing {
            return NextStep::NotRecognizing;
        }
        match self.steps.pop_front() {
            Some(step) => {
                if step == SimulatedStep::EndRecognitionRun {
                    self.recognizing = false;
                }
                NextStep::Step(step)
            }
            None => NextStep::Done,
        }
    }
}

/// Motor simulado visto desde el controlador de sesión.
pub(crate) struct SimulatedDriver {
    state: Arc<Mutex<SimulatedState>>,
    /// Con canal, cada captura reproduce el guion en un hilo con esperas reales.
    realtime: Option<SignalSender>,
}

impl SimulatedDriver {
    /// Motor para tests: el guion lo reproduce `SimulatedSpeechEngine` con su reloj manual.
    fn scripted(scenario: SimulatedScenario) -> Self {
        Self::new(scenario, None)
    }

    /// Motor para probar la interfaz: reproduce el guion con esperas reales.
    pub(crate) fn realtime(scenario: SimulatedScenario, signals: SignalSender) -> Self {
        Self::new(scenario, Some(signals))
    }

    fn new(scenario: SimulatedScenario, realtime: Option<SignalSender>) -> Self {
        Self {
            state: Arc::new(Mutex::new(SimulatedState {
                supported: scenario.supported,
                model_installed: scenario.model_installed,
                permission: scenario.permission,
                engine: scenario.engine,
                steps: scenario.steps.into(),
                final_on_stop: scenario.final_on_stop,
                demo_scripts_played: scenario.demo_scripts.then_some(0),
                open_capture: None,
                recognizing: false,
                recognition_runs: 0,
                permission_prompts: 0,
            })),
            realtime,
        }
    }

    fn lock(&self) -> Result<MutexGuard<'_, SimulatedState>, LocalSpeechError> {
        lock_state(&self.state)
    }
}

fn lock_state(
    state: &Mutex<SimulatedState>,
) -> Result<MutexGuard<'_, SimulatedState>, LocalSpeechError> {
    state
        .lock()
        .map_err(|error| LocalSpeechError::InternalState(error.to_string()))
}

impl RecognitionDriver for SimulatedDriver {
    fn status(&self, locale: &str) -> Result<SpeechStatus, LocalSpeechError> {
        Ok(self.lock()?.status(locale))
    }

    fn prepare_model(&self, locale: &str) -> Result<SpeechStatus, LocalSpeechError> {
        let mut state = self.lock()?;
        if state.supports(&normalize_locale(locale)) {
            state.model_installed = true;
        }
        Ok(state.status(locale))
    }

    fn open(&self, locale: &str, capture_id: u64) -> Result<SpeechEngineKind, LocalSpeechError> {
        let mut state = self.lock()?;
        if !state.supports(&normalize_locale(locale)) {
            return Err(LocalSpeechError::Unsupported);
        }
        if state.permission == SimulatedPermission::Denied {
            return Err(LocalSpeechError::PermissionDenied);
        }
        if !state.model_installed {
            return Err(LocalSpeechError::ModelMissing);
        }
        if let SimulatedPermission::NotAsked { grant_when_asked } = state.permission {
            state.permission_prompts += 1;
            if grant_when_asked {
                state.permission = SimulatedPermission::Granted;
            } else {
                state.permission = SimulatedPermission::Denied;
                return Err(LocalSpeechError::PermissionDenied);
            }
        }

        if let Some(played) = state.demo_scripts_played {
            let scripts = demo_scripts();
            state.steps = scripts[played % scripts.len()].clone().into();
            state.demo_scripts_played = Some(played + 1);
        }
        state.open_capture = Some(capture_id);
        state.recognizing = true;
        state.recognition_runs += 1;
        let engine = state.engine;
        drop(state);

        if let Some(signals) = &self.realtime {
            let state = Arc::clone(&self.state);
            let signals = signals.clone();
            std::thread::Builder::new()
                .name("local-speech-simulated".to_string())
                .spawn(move || play_in_real_time(&state, capture_id, &signals))
                .map_err(|error| LocalSpeechError::EngineFailure(error.to_string()))?;
        }
        Ok(engine)
    }

    fn continue_recognition(&self, capture_id: u64) -> Result<(), LocalSpeechError> {
        let mut state = self.lock()?;
        if state.open_capture != Some(capture_id) {
            return Err(LocalSpeechError::EngineFailure(
                "el micrófono simulado no está abierto para esa captura".to_string(),
            ));
        }
        state.recognizing = true;
        state.recognition_runs += 1;
        Ok(())
    }

    fn close(&self, finalize: bool) -> Option<FinalText> {
        let mut state = self.lock().ok()?;
        state.open_capture = None;
        state.recognizing = false;
        if !finalize {
            return None;
        }
        state.final_on_stop.take().map(|text| FinalText {
            text,
            confidence: None,
        })
    }
}

/// Reproduce el guion de una captura con esperas reales y envía cada señal al hilo del plugin.
/// Termina cuando se acaba el guion o cuando la captura se cierra.
fn play_in_real_time(state: &Mutex<SimulatedState>, capture_id: u64, signals: &SignalSender) {
    loop {
        let next = match state.lock() {
            Ok(mut state) => state.next_step(capture_id),
            Err(_) => return,
        };
        match next {
            NextStep::Done => return,
            NextStep::NotRecognizing => std::thread::sleep(REALTIME_POLL),
            NextStep::Step(SimulatedStep::Wait { ms }) => {
                let mut remaining = Duration::from_millis(ms);
                while !remaining.is_zero() {
                    let slice = remaining.min(REALTIME_POLL);
                    std::thread::sleep(slice);
                    remaining -= slice;
                    let still_open = state
                        .lock()
                        .map(|state| state.open_capture == Some(capture_id))
                        .unwrap_or(false);
                    if !still_open {
                        return;
                    }
                }
            }
            NextStep::Step(step) => {
                if let Some(signal) = step.into_signal() {
                    if signals
                        .send(WorkerMessage::Signal { capture_id, signal })
                        .is_err()
                    {
                        return;
                    }
                }
            }
        }
    }
}

/// Reloj que solo avanza cuando el test lo pide.
#[derive(Debug, Default)]
struct ManualClock {
    now_ms: AtomicU64,
}

impl ManualClock {
    fn advance(&self, ms: u64) {
        self.now_ms.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> u64 {
        self.now_ms.load(Ordering::SeqCst)
    }
}

/// Dictado completo sobre el motor simulado, con reloj manual y sin hilos.
///
/// Aplica las mismas reglas de sesión que los motores de iOS y Android y guarda, en orden, los
/// eventos que recibiría la webview.
pub struct SimulatedSpeechEngine {
    driver: Arc<SimulatedDriver>,
    clock: Arc<ManualClock>,
    controller: Mutex<SessionController<SimulatedDriver>>,
    events: Mutex<Vec<SpeechEvent>>,
}

impl SimulatedSpeechEngine {
    pub fn new(scenario: SimulatedScenario) -> Self {
        let driver = Arc::new(SimulatedDriver::scripted(scenario));
        let clock = Arc::new(ManualClock::default());
        let controller_clock: Arc<dyn Clock> = clock.clone();
        let controller = Mutex::new(SessionController::new(
            Arc::clone(&driver),
            controller_clock,
        ));
        Self {
            driver,
            clock,
            controller,
            events: Mutex::new(Vec::new()),
        }
    }

    pub fn status(&self, locale: &str) -> Result<SpeechStatus, LocalSpeechError> {
        self.driver.status(locale)
    }

    pub fn prepare_model(&self, locale: &str) -> Result<SpeechStatus, LocalSpeechError> {
        self.driver.prepare_model(locale)
    }

    pub fn start(&self, request: &SpeechStartRequest) -> Result<(), LocalSpeechError> {
        self.with_controller(|controller, emit| controller.start(request, emit))?
    }

    pub fn stop(&self, session_id: &str) -> Result<(), LocalSpeechError> {
        self.with_controller(|controller, emit| controller.stop(session_id, emit))?
    }

    pub fn cancel(&self, session_id: &str) -> Result<(), LocalSpeechError> {
        self.with_controller(|controller, emit| controller.cancel(session_id, emit))?
    }

    /// Reproduce el guion pendiente mientras el micrófono siga abierto. Se detiene cuando el guion
    /// se acaba o cuando la sesión queda en pausa o termina; lo que falte se reproduce al reanudar.
    pub fn run_script(&self) -> Result<(), LocalSpeechError> {
        loop {
            let (capture_id, next) = {
                let mut state = self.driver.lock()?;
                let Some(capture_id) = state.open_capture else {
                    return Ok(());
                };
                (capture_id, state.next_step(capture_id))
            };
            match next {
                NextStep::Done | NextStep::NotRecognizing => return Ok(()),
                NextStep::Step(SimulatedStep::Wait { ms }) => self.advance(ms)?,
                NextStep::Step(step) => {
                    if let Some(signal) = step.into_signal() {
                        self.with_controller(|controller, emit| {
                            controller.handle_signal(capture_id, signal, emit);
                            controller.tick(emit);
                        })?;
                    }
                }
            }
        }
    }

    /// Deja pasar tiempo sin que el motor entregue nada.
    pub fn advance(&self, ms: u64) -> Result<(), LocalSpeechError> {
        let mut remaining = ms;
        while remaining > 0 {
            let slice = remaining.min(VIRTUAL_TICK_MS);
            self.clock.advance(slice);
            remaining -= slice;
            self.with_controller(|controller, emit| controller.tick(emit))?;
        }
        Ok(())
    }

    /// Añade pasos al final del guion.
    pub fn push_steps(
        &self,
        steps: impl IntoIterator<Item = SimulatedStep>,
    ) -> Result<(), LocalSpeechError> {
        self.driver.lock()?.steps.extend(steps);
        Ok(())
    }

    /// Eventos emitidos hasta ahora, en orden.
    pub fn events(&self) -> Result<Vec<SpeechEvent>, LocalSpeechError> {
        Ok(self.lock_events()?.clone())
    }

    /// Devuelve los eventos emitidos hasta ahora y vacía el registro.
    pub fn take_events(&self) -> Result<Vec<SpeechEvent>, LocalSpeechError> {
        Ok(std::mem::take(&mut *self.lock_events()?))
    }

    /// `true` mientras el motor simulado tiene el micrófono abierto.
    pub fn microphone_open(&self) -> Result<bool, LocalSpeechError> {
        Ok(self.driver.lock()?.open_capture.is_some())
    }

    /// Sesiones de reconocimiento que el motor ha arrancado, contando las encadenadas.
    pub fn recognition_runs(&self) -> Result<u32, LocalSpeechError> {
        Ok(self.driver.lock()?.recognition_runs)
    }

    /// Veces que el sistema simulado ha mostrado el diálogo de permisos.
    pub fn permission_prompts(&self) -> Result<u32, LocalSpeechError> {
        Ok(self.driver.lock()?.permission_prompts)
    }

    /// Pasos del guion que todavía no se han reproducido.
    pub fn pending_steps(&self) -> Result<usize, LocalSpeechError> {
        Ok(self.driver.lock()?.steps.len())
    }

    fn with_controller<T>(
        &self,
        action: impl FnOnce(&mut SessionController<SimulatedDriver>, &mut dyn FnMut(SpeechEvent)) -> T,
    ) -> Result<T, LocalSpeechError> {
        let mut emitted = Vec::new();
        let outcome = {
            let mut controller = self
                .controller
                .lock()
                .map_err(|error| LocalSpeechError::InternalState(error.to_string()))?;
            action(&mut controller, &mut |event| emitted.push(event))
        };
        self.lock_events()?.extend(emitted);
        Ok(outcome)
    }

    fn lock_events(&self) -> Result<MutexGuard<'_, Vec<SpeechEvent>>, LocalSpeechError> {
        self.events
            .lock()
            .map_err(|error| LocalSpeechError::InternalState(error.to_string()))
    }
}

/// `es_ES` y `es-es` pasan a `es-ES`.
fn normalize_locale(locale: &str) -> String {
    let mut parts = locale.trim().split(['-', '_']);
    let language = parts.next().unwrap_or_default().to_ascii_lowercase();
    match parts.next() {
        Some(region) if !region.is_empty() => format!("{language}-{}", region.to_ascii_uppercase()),
        _ => language,
    }
}

/// El motor simulado solo transcribe español.
fn is_spanish(locale: &str) -> bool {
    normalize_locale(locale).split('-').next() == Some("es")
}
