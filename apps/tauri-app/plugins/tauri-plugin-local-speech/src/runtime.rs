//! Une el controlador de sesión con un motor real: recibe las señales del motor en un hilo propio,
//! vigila el silencio y emite los eventos a la webview.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Runtime};

use crate::models::{LocalSpeechError, SpeechEvent, SpeechStartRequest, SpeechStatus};
use crate::session::{Clock, EngineSignal, RecognitionDriver, SessionController};

/// Cada cuánto se comprueba el silencio mientras el micrófono está abierto.
const TICK_INTERVAL: Duration = Duration::from_millis(200);

/// Mensajes para el hilo que procesa las señales del motor.
pub(crate) enum WorkerMessage {
    Signal {
        capture_id: u64,
        signal: EngineSignal,
    },
    /// Hay una sesión nueva: el hilo tiene que empezar a vigilar el silencio.
    Wake,
    Shutdown,
}

pub(crate) type SignalSender = Sender<WorkerMessage>;

/// Destino de los eventos del dictado.
pub(crate) type EventSink = Arc<dyn Fn(SpeechEvent) + Send + Sync>;

/// Emite cada evento como evento de Tauri para la webview.
pub(crate) fn tauri_event_sink<R: Runtime>(app: AppHandle<R>) -> EventSink {
    Arc::new(move |event: SpeechEvent| {
        let name = event.name();
        // Si la webview ya no existe no hay a quién avisar.
        let _ignored = match &event {
            SpeechEvent::Partial(payload) => app.emit(name, payload),
            SpeechEvent::FinalSegment(payload) => app.emit(name, payload),
            SpeechEvent::Level(payload) => app.emit(name, payload),
            SpeechEvent::Error(payload) => app.emit(name, payload),
            SpeechEvent::State(payload) => app.emit(name, payload),
        };
    })
}

struct MonotonicClock {
    origin: Instant,
}

impl Clock for MonotonicClock {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

/// Dictado en marcha sobre un motor concreto.
pub(crate) struct SpeechRuntime<D: RecognitionDriver + 'static> {
    driver: Arc<D>,
    controller: Arc<Mutex<SessionController<D>>>,
    sink: EventSink,
    worker: SignalSender,
}

impl<D: RecognitionDriver + 'static> SpeechRuntime<D> {
    /// Crea el motor con el canal por el que enviará sus señales y arranca el hilo que las procesa.
    pub(crate) fn spawn(
        build_driver: impl FnOnce(SignalSender) -> D,
        sink: EventSink,
    ) -> Result<Self, LocalSpeechError> {
        let (worker, messages) = mpsc::channel();
        let driver = Arc::new(build_driver(worker.clone()));
        let clock: Arc<dyn Clock> = Arc::new(MonotonicClock {
            origin: Instant::now(),
        });
        let controller = Arc::new(Mutex::new(SessionController::new(
            Arc::clone(&driver),
            clock,
        )));

        let worker_controller = Arc::clone(&controller);
        let worker_sink = Arc::clone(&sink);
        std::thread::Builder::new()
            .name("local-speech".to_string())
            .spawn(move || run_worker(&messages, &worker_controller, &worker_sink))
            .map_err(|error| LocalSpeechError::InternalState(error.to_string()))?;

        Ok(Self {
            driver,
            controller,
            sink,
            worker,
        })
    }

    pub(crate) fn status(&self, locale: &str) -> Result<SpeechStatus, LocalSpeechError> {
        self.driver.status(locale)
    }

    pub(crate) fn prepare_model(&self, locale: &str) -> Result<SpeechStatus, LocalSpeechError> {
        self.driver.prepare_model(locale)
    }

    pub(crate) fn start(&self, request: &SpeechStartRequest) -> Result<(), LocalSpeechError> {
        let result = {
            let mut controller = self.lock_controller()?;
            controller.start(request, &mut |event| (self.sink)(event))
        };
        // Sin hilo no hay señales ni pausa por silencio, pero `start` ya ha hecho su parte.
        let _ignored = self.worker.send(WorkerMessage::Wake);
        result
    }

    pub(crate) fn stop(&self, session_id: &str) -> Result<(), LocalSpeechError> {
        let mut controller = self.lock_controller()?;
        controller.stop(session_id, &mut |event| (self.sink)(event))
    }

    pub(crate) fn cancel(&self, session_id: &str) -> Result<(), LocalSpeechError> {
        let mut controller = self.lock_controller()?;
        controller.cancel(session_id, &mut |event| (self.sink)(event))
    }

    fn lock_controller(&self) -> Result<MutexGuard<'_, SessionController<D>>, LocalSpeechError> {
        self.controller
            .lock()
            .map_err(|error| LocalSpeechError::InternalState(error.to_string()))
    }
}

impl<D: RecognitionDriver + 'static> Drop for SpeechRuntime<D> {
    fn drop(&mut self) {
        let _ignored = self.worker.send(WorkerMessage::Shutdown);
    }
}

/// Procesa las señales del motor en orden y comprueba el silencio. Los eventos se emiten con el
/// controlador bloqueado para que lleguen a la webview en el mismo orden en que se producen.
fn run_worker<D: RecognitionDriver>(
    messages: &Receiver<WorkerMessage>,
    controller: &Mutex<SessionController<D>>,
    sink: &EventSink,
) {
    let mut listening = false;
    loop {
        let message = if listening {
            match messages.recv_timeout(TICK_INTERVAL) {
                Ok(message) => Some(message),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match messages.recv() {
                Ok(message) => Some(message),
                Err(_) => return,
            }
        };

        let Ok(mut controller) = controller.lock() else {
            return;
        };
        let mut emit = |event: SpeechEvent| sink(event);
        match message {
            Some(WorkerMessage::Shutdown) => return,
            Some(WorkerMessage::Signal { capture_id, signal }) => {
                controller.handle_signal(capture_id, signal, &mut emit);
            }
            Some(WorkerMessage::Wake) | None => {}
        }
        controller.tick(&mut emit);
        listening = controller.is_listening();
    }
}
