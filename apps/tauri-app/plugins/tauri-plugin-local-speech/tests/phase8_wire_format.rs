//! Forma exacta del JSON que cruza la frontera con la webview (Fase 8, SPEC.md §6.6): estados,
//! petición de inicio, cargas de los eventos y errores. La interfaz depende de estos nombres.

use serde_json::{json, Value};
use tauri_plugin_local_speech::{
    LocalSpeechError, SpeechAvailability, SpeechEngineKind, SpeechErrorCode, SpeechEvent,
    SpeechSessionState, SpeechStartRequest, SpeechStatus, EVENT_ERROR, EVENT_FINAL_SEGMENT,
    EVENT_LEVEL, EVENT_PARTIAL, EVENT_STATE, LEVEL_MIN_INTERVAL_MS, SILENCE_PAUSE_MS,
};

const ERROR_CODES: [SpeechErrorCode; 6] = [
    SpeechErrorCode::PermissionDenied,
    SpeechErrorCode::SpeechPermissionDenied,
    SpeechErrorCode::ModelMissing,
    SpeechErrorCode::Unsupported,
    SpeechErrorCode::Interrupted,
    SpeechErrorCode::EngineFailure,
];

fn to_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("el valor se serializa")
}

/// Carga JSON de un evento, tal como la recibe la webview.
fn payload_json(event: &SpeechEvent) -> Value {
    match event {
        SpeechEvent::Partial(payload) => to_json(payload),
        SpeechEvent::FinalSegment(payload) => to_json(payload),
        SpeechEvent::Level(payload) => to_json(payload),
        SpeechEvent::Error(payload) => to_json(payload),
        SpeechEvent::State(payload) => to_json(payload),
    }
}

#[test]
fn event_names_are_the_ones_in_the_contract() {
    assert_eq!(EVENT_PARTIAL, "local-speech://partial");
    assert_eq!(EVENT_FINAL_SEGMENT, "local-speech://final-segment");
    assert_eq!(EVENT_LEVEL, "local-speech://level");
    assert_eq!(EVENT_ERROR, "local-speech://error");
    assert_eq!(EVENT_STATE, "local-speech://state");

    assert_eq!(SpeechEvent::partial("s", "t").name(), EVENT_PARTIAL);
    assert_eq!(
        SpeechEvent::final_segment("s", "t", None).name(),
        EVENT_FINAL_SEGMENT
    );
    assert_eq!(SpeechEvent::level("s", 0.5).name(), EVENT_LEVEL);
    assert_eq!(
        SpeechEvent::error("s", SpeechErrorCode::Interrupted).name(),
        EVENT_ERROR
    );
    assert_eq!(
        SpeechEvent::state("s", SpeechSessionState::Paused).name(),
        EVENT_STATE
    );
}

#[test]
fn availability_values_are_snake_case() {
    assert_eq!(to_json(&SpeechAvailability::Available), json!("available"));
    assert_eq!(
        to_json(&SpeechAvailability::ModelDownloadRequired),
        json!("model_download_required")
    );
    assert_eq!(
        to_json(&SpeechAvailability::PermissionRequired),
        json!("permission_required")
    );
    assert_eq!(
        to_json(&SpeechAvailability::PermissionDenied),
        json!("permission_denied")
    );
    assert_eq!(
        to_json(&SpeechAvailability::Unsupported),
        json!("unsupported")
    );
}

#[test]
fn engine_values_are_snake_case() {
    assert_eq!(
        to_json(&SpeechEngineKind::IosSpeechAnalyzer),
        json!("ios_speech_analyzer")
    );
    assert_eq!(
        to_json(&SpeechEngineKind::IosSfOnDevice),
        json!("ios_sf_on_device")
    );
    assert_eq!(
        to_json(&SpeechEngineKind::AndroidMlkitGenai),
        json!("android_mlkit_genai")
    );
    assert_eq!(
        to_json(&SpeechEngineKind::AndroidOnDeviceRecognizer),
        json!("android_on_device_recognizer")
    );
    assert_eq!(to_json(&SpeechEngineKind::Simulated), json!("simulated"));
}

#[test]
fn status_has_the_four_fields_of_the_contract() {
    let available = SpeechStatus {
        availability: SpeechAvailability::Available,
        locale: "es-ES".to_string(),
        engine: Some(SpeechEngineKind::IosSpeechAnalyzer),
        on_device: true,
    };
    assert_eq!(
        to_json(&available),
        json!({
            "availability": "available",
            "locale": "es-ES",
            "engine": "ios_speech_analyzer",
            "on_device": true,
        })
    );

    assert_eq!(
        to_json(&SpeechStatus::unsupported("es-ES")),
        json!({
            "availability": "unsupported",
            "locale": "es-ES",
            "engine": null,
            "on_device": false,
        })
    );

    let parsed: SpeechStatus = serde_json::from_value(to_json(&available)).expect("estado válido");
    assert_eq!(parsed, available);
}

#[test]
fn start_request_uses_snake_case_fields() {
    let request: SpeechStartRequest =
        serde_json::from_value(json!({ "locale": "es-ES", "session_id": "dictado-1" }))
            .expect("petición válida");
    assert_eq!(
        request,
        SpeechStartRequest {
            locale: "es-ES".to_string(),
            session_id: "dictado-1".to_string(),
        }
    );
    assert_eq!(
        to_json(&request),
        json!({ "locale": "es-ES", "session_id": "dictado-1" })
    );

    let camel_case = serde_json::from_value::<SpeechStartRequest>(
        json!({ "locale": "es-ES", "sessionId": "dictado-1" }),
    );
    assert!(camel_case.is_err());
}

#[test]
fn event_payloads_have_the_fields_of_the_contract() {
    assert_eq!(
        payload_json(&SpeechEvent::partial("s1", "dos huevos")),
        json!({ "session_id": "s1", "text": "dos huevos" })
    );
    assert_eq!(
        payload_json(&SpeechEvent::final_segment("s1", "tres huevos", Some(0.5))),
        json!({ "session_id": "s1", "text": "tres huevos", "confidence": 0.5 })
    );
    assert_eq!(
        payload_json(&SpeechEvent::final_segment("s1", "tres huevos", None)),
        json!({ "session_id": "s1", "text": "tres huevos", "confidence": null })
    );
    assert_eq!(
        payload_json(&SpeechEvent::level("s1", 0.25)),
        json!({ "session_id": "s1", "level": 0.25 })
    );
    assert_eq!(
        payload_json(&SpeechEvent::error("s1", SpeechErrorCode::Interrupted)),
        json!({
            "session_id": "s1",
            "code": "interrupted",
            "message": SpeechErrorCode::Interrupted.user_message(),
        })
    );
    assert_eq!(
        payload_json(&SpeechEvent::state("s1", SpeechSessionState::Listening)),
        json!({ "session_id": "s1", "state": "listening" })
    );
    assert_eq!(
        payload_json(&SpeechEvent::state("s1", SpeechSessionState::Paused)),
        json!({ "session_id": "s1", "state": "paused" })
    );
    assert_eq!(
        payload_json(&SpeechEvent::paused_by_silence("s1")),
        json!({ "session_id": "s1", "state": "paused", "reason": "silence" })
    );
    assert_eq!(
        payload_json(&SpeechEvent::state("s1", SpeechSessionState::Stopped)),
        json!({ "session_id": "s1", "state": "stopped" })
    );
}

#[test]
fn error_codes_are_the_six_of_the_contract() {
    let codes: Vec<Value> = ERROR_CODES.iter().map(to_json).collect();
    assert_eq!(
        codes,
        vec![
            json!("permission_denied"),
            json!("speech_permission_denied"),
            json!("model_missing"),
            json!("unsupported"),
            json!("interrupted"),
            json!("engine_failure"),
        ]
    );
}

#[test]
fn each_user_message_is_one_plain_sentence() {
    // Palabras de programador que una persona mayor no tiene por qué entender.
    const TECHNICAL_TERMS: [&str; 9] = [
        "modelo",
        "motor",
        "sesión",
        "servidor",
        "transcrip",
        "reconocimiento",
        "error",
        "sistema",
        "dispositivo",
    ];

    for code in ERROR_CODES {
        let message = code.user_message();
        assert!(message.ends_with('.'), "{code:?}: {message}");
        let body = &message[..message.len() - 1];
        assert!(
            !body.contains(['.', '!', '?', '¡', '¿', '\n']),
            "{code:?} tiene más de una frase: {message}"
        );
        assert!(
            message.chars().next().is_some_and(char::is_uppercase),
            "{code:?}: {message}"
        );
        // «Reconocimiento de voz» es el nombre que tiene ese permiso en los ajustes del iPhone.
        let lowercase = message
            .to_lowercase()
            .replace("«reconocimiento de voz»", "");
        for term in TECHNICAL_TERMS {
            assert!(
                !lowercase.contains(term),
                "{code:?} usa el término técnico «{term}»: {message}"
            );
        }
    }
}

#[test]
fn errors_serialize_with_kind_and_detail() {
    assert_eq!(
        to_json(&LocalSpeechError::Unsupported),
        json!({ "kind": "unsupported" })
    );
    assert_eq!(
        to_json(&LocalSpeechError::PermissionDenied),
        json!({ "kind": "permission_denied" })
    );
    assert_eq!(
        to_json(&LocalSpeechError::ModelMissing),
        json!({ "kind": "model_missing" })
    );
    assert_eq!(
        to_json(&LocalSpeechError::InvalidSessionId),
        json!({ "kind": "invalid_session_id" })
    );
    assert_eq!(
        to_json(&LocalSpeechError::EngineFailure("sin audio".to_string())),
        json!({ "kind": "engine_failure", "detail": "sin audio" })
    );
    assert_eq!(
        to_json(&LocalSpeechError::MobileBridge("sin respuesta".to_string())),
        json!({ "kind": "mobile_bridge", "detail": "sin respuesta" })
    );
    assert_eq!(
        to_json(&LocalSpeechError::InternalState("bloqueo".to_string())),
        json!({ "kind": "internal_state", "detail": "bloqueo" })
    );
}

#[test]
fn every_error_maps_to_an_event_code() {
    assert_eq!(
        LocalSpeechError::Unsupported.event_code(),
        SpeechErrorCode::Unsupported
    );
    assert_eq!(
        LocalSpeechError::PermissionDenied.event_code(),
        SpeechErrorCode::PermissionDenied
    );
    assert_eq!(
        LocalSpeechError::SpeechPermissionDenied.event_code(),
        SpeechErrorCode::SpeechPermissionDenied
    );
    assert_eq!(
        LocalSpeechError::ModelMissing.event_code(),
        SpeechErrorCode::ModelMissing
    );
    for error in [
        LocalSpeechError::InvalidSessionId,
        LocalSpeechError::EngineFailure(String::new()),
        LocalSpeechError::MobileBridge(String::new()),
        LocalSpeechError::InternalState(String::new()),
    ] {
        assert_eq!(error.event_code(), SpeechErrorCode::EngineFailure);
    }
}

#[test]
fn timing_limits_are_the_ones_in_the_contract() {
    // Unos 20 segundos sin habla antes de soltar el micrófono; como mucho 10 niveles por segundo.
    assert_eq!(SILENCE_PAUSE_MS, 20_000);
    assert_eq!(LEVEL_MIN_INTERVAL_MS, 100);
}
