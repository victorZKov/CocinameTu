//! Escritorio con `COCINAMETU_SIMULATED_SPEECH=1`: el plugin simula un motor disponible y cada
//! `start` reproduce el guion de demostración que toca, con esperas reales.
//!
//! Este archivo tiene un solo test porque la variable de entorno es de todo el proceso.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::test::{mock_builder, mock_context, noop_assets};
use tauri::Listener;
use tauri_plugin_local_speech::{
    LocalSpeechExt, SpeechAvailability, SpeechEngineKind, SpeechStartRequest, SpeechStatus,
    EVENT_ERROR, EVENT_FINAL_SEGMENT, EVENT_LEVEL, EVENT_PARTIAL, EVENT_STATE,
    SIMULATED_SPEECH_ENV,
};

type Received = Arc<Mutex<Vec<(String, Value)>>>;

fn snapshot(received: &Received) -> Vec<(String, Value)> {
    received.lock().expect("registro de eventos").clone()
}

/// Espera a que llegue un evento con ese nombre y esa carga.
fn wait_for(received: &Received, name: &str, payload: &Value) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let arrived = snapshot(received)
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
            snapshot(received)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn request(session_id: &str) -> SpeechStartRequest {
    SpeechStartRequest {
        locale: "es-ES".to_string(),
        session_id: session_id.to_string(),
    }
}

fn event(name: &str, payload: Value) -> (String, Value) {
    (name.to_string(), payload)
}

#[test]
fn desktop_plays_the_demo_scripts_in_order_when_the_simulated_engine_is_requested() {
    std::env::set_var(SIMULATED_SPEECH_ENV, "1");

    let app = mock_builder()
        .plugin(tauri_plugin_local_speech::init())
        .build(mock_context(noop_assets()))
        .expect("la aplicación simulada se construye");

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

    let speech = app.local_speech();
    assert_eq!(
        speech.status("es-ES").expect("estado"),
        SpeechStatus {
            availability: SpeechAvailability::Available,
            locale: "es-ES".to_string(),
            engine: Some(SpeechEngineKind::Simulated),
            on_device: true,
        }
    );

    // Primer `start`: el nombre del plato.
    speech.start(&request("s1")).expect("empieza a dictar");
    wait_for(
        &received,
        EVENT_FINAL_SEGMENT,
        &json!({
            "session_id": "s1",
            "text": "tortilla de patatas de la abuela",
            "confidence": 0.93,
        }),
    );
    speech.stop("s1").expect("termina de dictar");

    let first: Vec<(String, Value)> = std::mem::take(&mut *received.lock().expect("registro"));
    let levels: Vec<f64> = first
        .iter()
        .filter(|(name, _)| name == EVENT_LEVEL)
        .map(|(_, payload)| {
            assert_eq!(payload["session_id"], json!("s1"));
            payload["level"].as_f64().expect("el nivel es un número")
        })
        .collect();
    assert!(!levels.is_empty(), "el guion emite niveles de sonido");
    assert!(levels.iter().all(|level| (0.0..=1.0).contains(level)));

    let without_levels: Vec<(String, Value)> = first
        .into_iter()
        .filter(|(name, _)| name != EVENT_LEVEL)
        .collect();
    assert_eq!(
        without_levels,
        vec![
            event(
                EVENT_STATE,
                json!({ "session_id": "s1", "state": "listening" })
            ),
            event(
                EVENT_PARTIAL,
                json!({ "session_id": "s1", "text": "tortilla de" })
            ),
            event(
                EVENT_PARTIAL,
                json!({ "session_id": "s1", "text": "tortilla de patatas de" })
            ),
            event(
                EVENT_PARTIAL,
                json!({ "session_id": "s1", "text": "tortilla de patatas de la abuela" })
            ),
            event(
                EVENT_FINAL_SEGMENT,
                json!({
                    "session_id": "s1",
                    "text": "tortilla de patatas de la abuela",
                    "confidence": 0.93,
                })
            ),
            event(
                EVENT_STATE,
                json!({ "session_id": "s1", "state": "stopped" })
            ),
        ]
    );

    // Segundo `start`: los ingredientes. `cancel` descarta el texto provisional.
    speech.start(&request("s2")).expect("empieza a dictar");
    wait_for(
        &received,
        EVENT_PARTIAL,
        &json!({ "session_id": "s2", "text": "para cuatro" }),
    );
    speech.cancel("s2").expect("cancela el dictado");

    let second: Vec<(String, Value)> = snapshot(&received)
        .into_iter()
        .filter(|(name, _)| name != EVENT_LEVEL)
        .collect();
    assert_eq!(
        second,
        vec![
            event(
                EVENT_STATE,
                json!({ "session_id": "s2", "state": "listening" })
            ),
            event(
                EVENT_PARTIAL,
                json!({ "session_id": "s2", "text": "para cuatro" })
            ),
            event(
                EVENT_STATE,
                json!({ "session_id": "s2", "state": "stopped" })
            ),
        ]
    );
}
