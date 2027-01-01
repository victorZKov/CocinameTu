//! Comandos que la webview invoca como `plugin:local-speech|<comando>`.
//!
//! Los argumentos se escriben en `snake_case`, igual que los campos de los modelos. Cada comando
//! se ejecuta en un hilo para operaciones bloqueantes: en el móvil espera la respuesta del código
//! nativo, que puede tardar lo que dure un diálogo de permisos o la descarga de un modelo.

use tauri::{AppHandle, Runtime};

use crate::models::{LocalSpeechError, SpeechStartRequest, SpeechStatus};
use crate::LocalSpeechExt;

async fn run_blocking<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, LocalSpeechError> + Send + 'static,
) -> Result<T, LocalSpeechError> {
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|error| LocalSpeechError::InternalState(error.to_string()))?
}

#[tauri::command(rename_all = "snake_case")]
pub(crate) async fn status<R: Runtime>(
    app: AppHandle<R>,
    locale: String,
) -> Result<SpeechStatus, LocalSpeechError> {
    run_blocking(move || app.local_speech().status(&locale)).await
}

#[tauri::command(rename_all = "snake_case")]
pub(crate) async fn prepare_model<R: Runtime>(
    app: AppHandle<R>,
    locale: String,
) -> Result<SpeechStatus, LocalSpeechError> {
    run_blocking(move || app.local_speech().prepare_model(&locale)).await
}

#[tauri::command(rename_all = "snake_case")]
pub(crate) async fn start<R: Runtime>(
    app: AppHandle<R>,
    request: SpeechStartRequest,
) -> Result<(), LocalSpeechError> {
    run_blocking(move || app.local_speech().start(&request)).await
}

#[tauri::command(rename_all = "snake_case")]
pub(crate) async fn stop<R: Runtime>(
    app: AppHandle<R>,
    session_id: String,
) -> Result<(), LocalSpeechError> {
    run_blocking(move || app.local_speech().stop(&session_id)).await
}

#[tauri::command(rename_all = "snake_case")]
pub(crate) async fn cancel<R: Runtime>(
    app: AppHandle<R>,
    session_id: String,
) -> Result<(), LocalSpeechError> {
    run_blocking(move || app.local_speech().cancel(&session_id)).await
}

/// La webview invoca los comandos con una aplicación de Tauri simulada. Los comandos se registran
/// aquí como comandos de la aplicación porque `tauri::test` no carga los permisos de los plugins;
/// las funciones, los nombres de los argumentos y los eventos son los mismos.
#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use serde_json::{json, Value};
    use tauri::ipc::{CallbackFn, InvokeBody};
    use tauri::test::{
        get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY,
    };
    use tauri::webview::InvokeRequest;
    use tauri::{App, Listener, Manager, WebviewWindow, WebviewWindowBuilder};

    use crate::models::{
        SpeechErrorCode, EVENT_ERROR, EVENT_FINAL_SEGMENT, EVENT_LEVEL, EVENT_PARTIAL, EVENT_STATE,
    };
    use crate::simulated::{SimulatedScenario, SimulatedStep};
    use crate::LocalSpeech;

    /// Eventos de Tauri recibidos, en orden: nombre y carga JSON.
    type Received = Arc<Mutex<Vec<(String, Value)>>>;

    struct TestApp {
        _app: App<MockRuntime>,
        webview: WebviewWindow<MockRuntime>,
        received: Received,
    }

    impl TestApp {
        fn new(scenario: SimulatedScenario) -> Self {
            let app = mock_builder()
                .invoke_handler(tauri::generate_handler![
                    super::status,
                    super::prepare_model,
                    super::start,
                    super::stop,
                    super::cancel,
                ])
                .build(mock_context(noop_assets()))
                .expect("la aplicación simulada se construye");
            let speech = LocalSpeech::with_scenario(app.handle(), scenario)
                .expect("el dictado simulado arranca");
            app.manage(speech);

            let received: Received = Arc::new(Mutex::new(Vec::new()));
            for name in [
                EVENT_PARTIAL,
                EVENT_FINAL_SEGMENT,
                EVENT_LEVEL,
                EVENT_ERROR,
                EVENT_STATE,
            ] {
                let received = Arc::clone(&received);
                app.listen_any(name, move |event| {
                    let payload = serde_json::from_str(event.payload()).expect("la carga es JSON");
                    received
                        .lock()
                        .expect("registro de eventos")
                        .push((name.to_string(), payload));
                });
            }

            let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
                .build()
                .expect("la ventana simulada se crea");
            Self {
                _app: app,
                webview,
                received,
            }
        }

        fn invoke(&self, command: &str, arguments: Value) -> Result<Value, Value> {
            let url = if cfg!(windows) {
                "http://tauri.localhost"
            } else {
                "tauri://localhost"
            };
            get_ipc_response(
                &self.webview,
                InvokeRequest {
                    cmd: command.to_string(),
                    callback: CallbackFn(0),
                    error: CallbackFn(1),
                    url: url.parse().expect("dirección de la webview"),
                    body: InvokeBody::Json(arguments),
                    headers: Default::default(),
                    invoke_key: INVOKE_KEY.to_string(),
                },
            )
            .map(|body| {
                body.deserialize::<Value>()
                    .expect("la respuesta del comando es JSON")
            })
        }

        fn received(&self) -> Vec<(String, Value)> {
            self.received.lock().expect("registro de eventos").clone()
        }

        /// Espera a que llegue un evento con ese nombre y esa carga. El motor simulado reproduce
        /// el guion con esperas reales, así que el evento tarda unas décimas de segundo.
        fn wait_for(&self, name: &str, payload: &Value) {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let arrived = self
                    .received()
                    .iter()
                    .any(|(received_name, received_payload)| {
                        received_name == name && received_payload == payload
                    });
                if arrived {
                    return;
                }
                assert!(
                    Instant::now() < deadline,
                    "no ha llegado el evento {name} con {payload}; recibidos: {:?}",
                    self.received()
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    fn event(name: &str, payload: Value) -> (String, Value) {
        (name.to_string(), payload)
    }

    #[test]
    fn webview_dictates_with_snake_case_arguments_and_receives_the_events() {
        let app = TestApp::new(SimulatedScenario::without_model().with_steps([
            SimulatedStep::level(0.5),
            SimulatedStep::partial("arroz con"),
            SimulatedStep::wait(40),
            SimulatedStep::final_text("arroz con leche", Some(0.75)),
            SimulatedStep::wait(40),
            SimulatedStep::partial("para seis"),
        ]));

        assert_eq!(
            app.invoke("status", json!({ "locale": "es-ES" })),
            Ok(json!({
                "availability": "model_download_required",
                "locale": "es-ES",
                "engine": "simulated",
                "on_device": true,
            }))
        );
        assert_eq!(
            app.invoke("prepare_model", json!({ "locale": "es-ES" })),
            Ok(json!({
                "availability": "available",
                "locale": "es-ES",
                "engine": "simulated",
                "on_device": true,
            }))
        );
        assert_eq!(app.received(), Vec::new());

        assert_eq!(
            app.invoke(
                "start",
                json!({ "request": { "locale": "es-ES", "session_id": "s1" } })
            ),
            Ok(Value::Null)
        );
        app.wait_for(
            EVENT_PARTIAL,
            &json!({ "session_id": "s1", "text": "para seis" }),
        );
        assert_eq!(
            app.invoke("stop", json!({ "session_id": "s1" })),
            Ok(Value::Null)
        );

        assert_eq!(
            app.received(),
            vec![
                event(
                    "local-speech://state",
                    json!({ "session_id": "s1", "state": "listening" })
                ),
                event(
                    "local-speech://level",
                    json!({ "session_id": "s1", "level": 0.5 })
                ),
                event(
                    "local-speech://partial",
                    json!({ "session_id": "s1", "text": "arroz con" })
                ),
                event(
                    "local-speech://final-segment",
                    json!({ "session_id": "s1", "text": "arroz con leche", "confidence": 0.75 })
                ),
                event(
                    "local-speech://partial",
                    json!({ "session_id": "s1", "text": "para seis" })
                ),
                event(
                    "local-speech://final-segment",
                    json!({ "session_id": "s1", "text": "para seis", "confidence": null })
                ),
                event(
                    "local-speech://state",
                    json!({ "session_id": "s1", "state": "stopped" })
                ),
            ]
        );
    }

    #[test]
    fn cancel_from_the_webview_discards_the_pending_text() {
        let app = TestApp::new(
            SimulatedScenario::available().with_steps([SimulatedStep::partial("una pizca de")]),
        );

        assert_eq!(
            app.invoke(
                "start",
                json!({ "request": { "locale": "es-ES", "session_id": "s1" } })
            ),
            Ok(Value::Null)
        );
        app.wait_for(
            EVENT_PARTIAL,
            &json!({ "session_id": "s1", "text": "una pizca de" }),
        );
        assert_eq!(
            app.invoke("cancel", json!({ "session_id": "s1" })),
            Ok(Value::Null)
        );

        assert_eq!(
            app.received(),
            vec![
                event(
                    EVENT_STATE,
                    json!({ "session_id": "s1", "state": "listening" })
                ),
                event(
                    EVENT_PARTIAL,
                    json!({ "session_id": "s1", "text": "una pizca de" })
                ),
                event(
                    EVENT_STATE,
                    json!({ "session_id": "s1", "state": "stopped" })
                ),
            ]
        );
    }

    #[test]
    fn start_failure_reaches_the_webview_as_typed_error_and_as_events() {
        let app = TestApp::new(SimulatedScenario::unsupported());

        assert_eq!(
            app.invoke("status", json!({ "locale": "es-ES" })),
            Ok(json!({
                "availability": "unsupported",
                "locale": "es-ES",
                "engine": null,
                "on_device": false,
            }))
        );
        assert_eq!(
            app.invoke(
                "start",
                json!({ "request": { "locale": "es-ES", "session_id": "s1" } })
            ),
            Err(json!({ "kind": "unsupported" }))
        );
        assert_eq!(
            app.received(),
            vec![
                event(
                    EVENT_ERROR,
                    json!({
                        "session_id": "s1",
                        "code": "unsupported",
                        "message": SpeechErrorCode::Unsupported.user_message(),
                    })
                ),
                event(
                    EVENT_STATE,
                    json!({ "session_id": "s1", "state": "stopped" })
                ),
            ]
        );

        assert_eq!(
            app.invoke(
                "start",
                json!({ "request": { "locale": "es-ES", "session_id": " " } })
            ),
            Err(json!({ "kind": "invalid_session_id" }))
        );
    }

    #[test]
    fn camel_case_and_flattened_arguments_are_rejected() {
        let app = TestApp::new(SimulatedScenario::available());

        let camel_case = app
            .invoke("stop", json!({ "sessionId": "s1" }))
            .expect_err("`sessionId` no es el nombre del argumento");
        assert!(
            camel_case.to_string().contains("session_id"),
            "respuesta: {camel_case}"
        );

        let flattened = app
            .invoke("start", json!({ "locale": "es-ES", "session_id": "s1" }))
            .expect_err("`start` recibe los datos dentro de `request`");
        assert!(
            flattened.to_string().contains("request"),
            "respuesta: {flattened}"
        );

        let camel_case_request = app
            .invoke(
                "start",
                json!({ "request": { "locale": "es-ES", "sessionId": "s1" } }),
            )
            .expect_err("los campos de `request` se escriben en snake_case");
        assert!(
            camel_case_request.to_string().contains("session_id"),
            "respuesta: {camel_case_request}"
        );

        assert_eq!(app.received(), Vec::new());
    }
}
