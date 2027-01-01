//! Escritorio sin `COCINAMETU_SIMULATED_SPEECH`: el plugin informa de que no hay dictado local.
//!
//! Este archivo tiene un solo test porque la variable de entorno es de todo el proceso.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tauri::test::{mock_builder, mock_context, noop_assets};
use tauri::Listener;
use tauri_plugin_local_speech::{
    LocalSpeechError, LocalSpeechExt, SpeechErrorCode, SpeechStartRequest, SpeechStatus,
    EVENT_ERROR, EVENT_FINAL_SEGMENT, EVENT_LEVEL, EVENT_PARTIAL, EVENT_STATE,
    SIMULATED_SPEECH_ENV,
};

#[test]
fn desktop_reports_unsupported_when_the_simulated_engine_is_not_requested() {
    std::env::remove_var(SIMULATED_SPEECH_ENV);

    let app = mock_builder()
        .plugin(tauri_plugin_local_speech::init())
        .build(mock_context(noop_assets()))
        .expect("la aplicación simulada se construye");

    let received: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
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

    let speech = app.local_speech();
    assert_eq!(
        speech.status("es-ES").expect("estado"),
        SpeechStatus::unsupported("es-ES")
    );
    assert_eq!(
        speech.prepare_model("es-ES").expect("estado"),
        SpeechStatus::unsupported("es-ES")
    );

    let outcome = speech.start(&SpeechStartRequest {
        locale: "es-ES".to_string(),
        session_id: "s1".to_string(),
    });
    assert_eq!(outcome, Err(LocalSpeechError::Unsupported));

    assert_eq!(
        *received.lock().expect("registro de eventos"),
        vec![
            (
                EVENT_ERROR.to_string(),
                json!({
                    "session_id": "s1",
                    "code": "unsupported",
                    "message": SpeechErrorCode::Unsupported.user_message(),
                })
            ),
            (
                EVENT_STATE.to_string(),
                json!({ "session_id": "s1", "state": "stopped" })
            ),
        ]
    );
}
