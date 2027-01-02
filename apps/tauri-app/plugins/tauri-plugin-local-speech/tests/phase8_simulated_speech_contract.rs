//! Contrato del dictado local sobre el motor simulado (Fase 8, SPEC.md §6.6).
//!
//! Cada test comprueba la secuencia exacta de eventos que recibiría la webview. Las reglas que se
//! prueban aquí son las mismas que se aplican a los motores de iOS y Android.

use tauri_plugin_local_speech::{
    demo_scripts, LocalSpeechError, SimulatedPermission, SimulatedScenario, SimulatedSpeechEngine,
    SimulatedStep, SpeechAvailability, SpeechEngineKind, SpeechErrorCode, SpeechEvent,
    SpeechSessionState, SpeechStartRequest, SpeechStatus, SILENCE_PAUSE_MS,
};

const SESSION: &str = "dictado-1";
const LOCALE: &str = "es-ES";

fn request(session_id: &str) -> SpeechStartRequest {
    SpeechStartRequest {
        locale: LOCALE.to_string(),
        session_id: session_id.to_string(),
    }
}

fn listening(session_id: &str) -> SpeechEvent {
    SpeechEvent::state(session_id, SpeechSessionState::Listening)
}

fn paused(session_id: &str) -> SpeechEvent {
    SpeechEvent::state(session_id, SpeechSessionState::Paused)
}

fn paused_by_silence(session_id: &str) -> SpeechEvent {
    SpeechEvent::paused_by_silence(session_id)
}

fn stopped(session_id: &str) -> SpeechEvent {
    SpeechEvent::state(session_id, SpeechSessionState::Stopped)
}

fn partial(text: &str) -> SpeechEvent {
    SpeechEvent::partial(SESSION, text)
}

fn final_segment(text: &str, confidence: Option<f32>) -> SpeechEvent {
    SpeechEvent::final_segment(SESSION, text, confidence)
}

fn error(code: SpeechErrorCode) -> SpeechEvent {
    SpeechEvent::error(SESSION, code)
}

fn status_of(availability: SpeechAvailability) -> SpeechStatus {
    SpeechStatus {
        availability,
        locale: LOCALE.to_string(),
        engine: Some(SpeechEngineKind::Simulated),
        on_device: true,
    }
}

/// Texto de los segmentos finales de una sesión, en orden.
fn final_texts(events: &[SpeechEvent], session_id: &str) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match event {
            SpeechEvent::FinalSegment(payload) if payload.session_id == session_id => {
                Some(payload.text.clone())
            }
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Disponible
// ---------------------------------------------------------------------------------------------

#[test]
fn available_engine_transcribes_and_stop_ends_the_session() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::available().with_steps([
        SimulatedStep::level(0.4),
        SimulatedStep::partial("tortilla"),
        SimulatedStep::wait(100),
        SimulatedStep::level(0.6),
        SimulatedStep::partial("tortilla de patatas"),
        SimulatedStep::wait(200),
        SimulatedStep::final_text("tortilla de patatas", Some(0.93)),
    ]));

    assert_eq!(
        engine.status(LOCALE).expect("status"),
        status_of(SpeechAvailability::Available)
    );
    assert_eq!(engine.events().expect("events"), Vec::new());

    engine.start(&request(SESSION)).expect("start");
    assert!(engine.microphone_open().expect("mic"));
    engine.run_script().expect("script");
    engine.stop(SESSION).expect("stop");

    assert_eq!(
        engine.events().expect("events"),
        vec![
            listening(SESSION),
            SpeechEvent::level(SESSION, 0.4),
            partial("tortilla"),
            SpeechEvent::level(SESSION, 0.6),
            partial("tortilla de patatas"),
            final_segment("tortilla de patatas", Some(0.93)),
            stopped(SESSION),
        ]
    );
    assert!(!engine.microphone_open().expect("mic"));
}

#[test]
fn stop_emits_the_pending_partial_as_final_segment() {
    let engine = SimulatedSpeechEngine::new(
        SimulatedScenario::available().with_steps([SimulatedStep::partial("dos huevos")]),
    );
    engine.start(&request(SESSION)).expect("start");
    engine.run_script().expect("script");
    engine.stop(SESSION).expect("stop");

    assert_eq!(
        engine.events().expect("events"),
        vec![
            listening(SESSION),
            partial("dos huevos"),
            final_segment("dos huevos", None),
            stopped(SESSION),
        ]
    );
}

#[test]
fn stop_prefers_the_text_the_engine_finalizes_on_close() {
    let engine = SimulatedSpeechEngine::new(
        SimulatedScenario::available()
            .with_steps([SimulatedStep::partial("dos huevos")])
            .with_final_on_stop("tres huevos"),
    );
    engine.start(&request(SESSION)).expect("start");
    engine.run_script().expect("script");
    engine.stop(SESSION).expect("stop");

    assert_eq!(
        engine.events().expect("events"),
        vec![
            listening(SESSION),
            partial("dos huevos"),
            final_segment("tres huevos", None),
            stopped(SESSION),
        ]
    );
}

#[test]
fn cancel_discards_the_pending_partial() {
    let engine = SimulatedSpeechEngine::new(
        SimulatedScenario::available()
            .with_steps([
                SimulatedStep::final_text("un kilo de patatas", Some(0.9)),
                SimulatedStep::partial("y dos"),
            ])
            .with_final_on_stop("y dos huevos"),
    );
    engine.start(&request(SESSION)).expect("start");
    engine.run_script().expect("script");
    engine.cancel(SESSION).expect("cancel");

    assert_eq!(
        engine.events().expect("events"),
        vec![
            listening(SESSION),
            final_segment("un kilo de patatas", Some(0.9)),
            partial("y dos"),
            stopped(SESSION),
        ]
    );
    assert!(!engine.microphone_open().expect("mic"));
}

#[test]
fn start_is_idempotent_while_listening() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::available());
    engine.start(&request(SESSION)).expect("start");
    engine.start(&request(SESSION)).expect("second start");

    assert_eq!(engine.events().expect("events"), vec![listening(SESSION)]);
    assert_eq!(engine.recognition_runs().expect("runs"), 1);
}

#[test]
fn starting_another_session_closes_the_previous_one_without_losing_text() {
    let engine = SimulatedSpeechEngine::new(
        SimulatedScenario::available().with_steps([SimulatedStep::partial("arroz con leche")]),
    );
    engine.start(&request(SESSION)).expect("start");
    engine.run_script().expect("script");
    engine.start(&request("dictado-2")).expect("start second");

    assert_eq!(
        engine.events().expect("events"),
        vec![
            listening(SESSION),
            partial("arroz con leche"),
            final_segment("arroz con leche", None),
            stopped(SESSION),
            listening("dictado-2"),
        ]
    );
}

#[test]
fn stop_and_cancel_are_idempotent_and_reject_an_empty_session_id() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::available());
    engine.stop("nunca-empezada").expect("stop");
    engine.cancel("nunca-empezada").expect("cancel");
    assert_eq!(
        engine.events().expect("events"),
        vec![stopped("nunca-empezada"), stopped("nunca-empezada")]
    );

    assert_eq!(engine.stop("  "), Err(LocalSpeechError::InvalidSessionId));
    assert_eq!(engine.cancel(""), Err(LocalSpeechError::InvalidSessionId));
    assert_eq!(
        engine.start(&request("")),
        Err(LocalSpeechError::InvalidSessionId)
    );
}

#[test]
fn repeated_and_empty_partials_are_not_emitted() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::available().with_steps([
        SimulatedStep::partial(""),
        SimulatedStep::partial("media cebolla"),
        SimulatedStep::partial("media cebolla"),
        SimulatedStep::partial("  "),
        SimulatedStep::final_text("", None),
    ]));
    engine.start(&request(SESSION)).expect("start");
    engine.run_script().expect("script");
    engine.stop(SESSION).expect("stop");

    assert_eq!(
        engine.events().expect("events"),
        vec![
            listening(SESSION),
            partial("media cebolla"),
            final_segment("media cebolla", None),
            stopped(SESSION),
        ]
    );
}

#[test]
fn level_events_are_limited_to_ten_per_second_and_kept_between_zero_and_one() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::available().with_steps([
        SimulatedStep::level(0.1), // t = 0 ms
        SimulatedStep::wait(30),
        SimulatedStep::level(0.2), // t = 30 ms: descartado
        SimulatedStep::wait(30),
        SimulatedStep::level(0.3), // t = 60 ms: descartado
        SimulatedStep::wait(40),
        SimulatedStep::level(3.0), // t = 100 ms: se emite, recortado a 1
        SimulatedStep::wait(99),
        SimulatedStep::level(0.5), // t = 199 ms: descartado
        SimulatedStep::wait(1),
        SimulatedStep::level(f32::NAN), // t = 200 ms: se emite como 0
        SimulatedStep::wait(100),
        SimulatedStep::level(-2.0), // t = 300 ms: se emite como 0
    ]));
    engine.start(&request(SESSION)).expect("start");
    engine.run_script().expect("script");

    assert_eq!(
        engine.events().expect("events"),
        vec![
            listening(SESSION),
            SpeechEvent::level(SESSION, 0.1),
            SpeechEvent::level(SESSION, 1.0),
            SpeechEvent::level(SESSION, 0.0),
            SpeechEvent::level(SESSION, 0.0),
        ]
    );
}

#[test]
fn confidence_outside_zero_to_one_is_not_reported() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::available().with_steps([
        SimulatedStep::final_text("una pizca de sal", Some(-1.0)),
        SimulatedStep::final_text("aceite de oliva", Some(1.4)),
        SimulatedStep::final_text("pimienta", Some(f32::NAN)),
    ]));
    engine.start(&request(SESSION)).expect("start");
    engine.run_script().expect("script");

    assert_eq!(
        engine.events().expect("events"),
        vec![
            listening(SESSION),
            final_segment("una pizca de sal", None),
            final_segment("aceite de oliva", Some(1.0)),
            final_segment("pimienta", None),
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// Sin modelo de idioma
// ---------------------------------------------------------------------------------------------

#[test]
fn missing_model_blocks_start_until_prepare_model_downloads_it() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::without_model());

    assert_eq!(
        engine.status(LOCALE).expect("status"),
        status_of(SpeechAvailability::ModelDownloadRequired)
    );
    assert_eq!(
        engine.start(&request(SESSION)),
        Err(LocalSpeechError::ModelMissing)
    );
    assert_eq!(
        engine.take_events().expect("events"),
        vec![error(SpeechErrorCode::ModelMissing), stopped(SESSION)]
    );
    assert!(!engine.microphone_open().expect("mic"));

    assert_eq!(
        engine.prepare_model(LOCALE).expect("prepare"),
        status_of(SpeechAvailability::Available)
    );
    assert_eq!(
        engine.status(LOCALE).expect("status"),
        status_of(SpeechAvailability::Available)
    );

    engine.start(&request(SESSION)).expect("start");
    assert_eq!(engine.events().expect("events"), vec![listening(SESSION)]);
}

#[test]
fn missing_model_is_reported_before_asking_for_permission() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario {
        model_installed: false,
        permission: SimulatedPermission::NotAsked {
            grant_when_asked: true,
        },
        ..SimulatedScenario::available()
    });

    assert_eq!(
        engine.status(LOCALE).expect("status"),
        status_of(SpeechAvailability::ModelDownloadRequired)
    );
    assert_eq!(
        engine.start(&request(SESSION)),
        Err(LocalSpeechError::ModelMissing)
    );
    assert_eq!(engine.permission_prompts().expect("prompts"), 0);

    assert_eq!(
        engine.prepare_model(LOCALE).expect("prepare"),
        status_of(SpeechAvailability::PermissionRequired)
    );
}

// ---------------------------------------------------------------------------------------------
// Permisos
// ---------------------------------------------------------------------------------------------

#[test]
fn status_never_prompts_and_start_asks_for_permission_once() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::permission_not_asked(true));

    assert_eq!(
        engine.status(LOCALE).expect("status"),
        status_of(SpeechAvailability::PermissionRequired)
    );
    assert_eq!(engine.permission_prompts().expect("prompts"), 0);

    engine.start(&request(SESSION)).expect("start");
    assert_eq!(engine.permission_prompts().expect("prompts"), 1);
    assert_eq!(
        engine.status(LOCALE).expect("status"),
        status_of(SpeechAvailability::Available)
    );

    engine.stop(SESSION).expect("stop");
    engine.start(&request(SESSION)).expect("start again");
    assert_eq!(engine.permission_prompts().expect("prompts"), 1);
    assert_eq!(
        engine.events().expect("events"),
        vec![listening(SESSION), stopped(SESSION), listening(SESSION)]
    );
}

#[test]
fn permission_already_denied_fails_start_without_prompting() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::permission_denied());

    assert_eq!(
        engine.status(LOCALE).expect("status"),
        status_of(SpeechAvailability::PermissionDenied)
    );
    assert_eq!(
        engine.start(&request(SESSION)),
        Err(LocalSpeechError::PermissionDenied)
    );
    assert_eq!(
        engine.events().expect("events"),
        vec![error(SpeechErrorCode::PermissionDenied), stopped(SESSION)]
    );
    assert_eq!(engine.permission_prompts().expect("prompts"), 0);
    assert!(!engine.microphone_open().expect("mic"));
}

#[test]
fn permission_denied_in_the_system_dialog_fails_start() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::permission_not_asked(false));

    assert_eq!(
        engine.start(&request(SESSION)),
        Err(LocalSpeechError::PermissionDenied)
    );
    assert_eq!(engine.permission_prompts().expect("prompts"), 1);
    assert_eq!(
        engine.take_events().expect("events"),
        vec![error(SpeechErrorCode::PermissionDenied), stopped(SESSION)]
    );
    assert_eq!(
        engine.status(LOCALE).expect("status"),
        status_of(SpeechAvailability::PermissionDenied)
    );

    // El sistema no vuelve a preguntar.
    assert_eq!(
        engine.start(&request(SESSION)),
        Err(LocalSpeechError::PermissionDenied)
    );
    assert_eq!(engine.permission_prompts().expect("prompts"), 1);
}

#[test]
fn permission_error_carries_a_plain_spanish_sentence() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::permission_denied());
    let _ = engine.start(&request(SESSION));

    let events = engine.events().expect("events");
    let SpeechEvent::Error(payload) = &events[0] else {
        panic!("se esperaba un evento de error, no {:?}", events[0]);
    };
    assert_eq!(payload.code, SpeechErrorCode::PermissionDenied);
    assert_eq!(
        payload.message,
        "Para dictar tienes que dar permiso al micrófono en los ajustes del teléfono."
    );
}

// ---------------------------------------------------------------------------------------------
// Sin motor local
// ---------------------------------------------------------------------------------------------

#[test]
fn unsupported_device_reports_no_engine_and_fails_start() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::unsupported());

    assert_eq!(
        engine.status(LOCALE).expect("status"),
        SpeechStatus {
            availability: SpeechAvailability::Unsupported,
            locale: LOCALE.to_string(),
            engine: None,
            on_device: false,
        }
    );
    assert_eq!(
        engine.prepare_model(LOCALE).expect("prepare").availability,
        SpeechAvailability::Unsupported
    );
    assert_eq!(
        engine.start(&request(SESSION)),
        Err(LocalSpeechError::Unsupported)
    );
    assert_eq!(
        engine.events().expect("events"),
        vec![error(SpeechErrorCode::Unsupported), stopped(SESSION)]
    );
}

#[test]
fn a_language_without_local_model_is_unsupported() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::available());

    assert_eq!(
        engine.status("en-US").expect("status").availability,
        SpeechAvailability::Unsupported
    );
    assert_eq!(
        engine.status("es_ES").expect("status"),
        status_of(SpeechAvailability::Available)
    );
    assert_eq!(
        engine.status("es").expect("status").locale,
        "es".to_string()
    );
}

// ---------------------------------------------------------------------------------------------
// Corte por silencio o por duración máxima
// ---------------------------------------------------------------------------------------------

#[test]
fn system_cut_chains_a_new_recognition_session_without_losing_text() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::available().with_steps([
        SimulatedStep::partial("primero pelamos"),
        SimulatedStep::partial("primero pelamos las patatas"),
        SimulatedStep::wait(3_000),
        // El sistema cierra la sesión de reconocimiento sin haber dado el texto por final.
        SimulatedStep::EndRecognitionRun,
        SimulatedStep::partial("luego las freímos"),
        SimulatedStep::final_text("luego las freímos con la cebolla", Some(0.9)),
    ]));
    engine.start(&request(SESSION)).expect("start");
    engine.run_script().expect("script");

    assert_eq!(
        engine.take_events().expect("events"),
        vec![
            listening(SESSION),
            partial("primero pelamos"),
            partial("primero pelamos las patatas"),
            final_segment("primero pelamos las patatas", None),
            partial("luego las freímos"),
            final_segment("luego las freímos con la cebolla", Some(0.9)),
        ]
    );
    // La interfaz no ve ningún cambio de estado: el micrófono sigue abierto con otra sesión del sistema.
    assert!(engine.microphone_open().expect("mic"));
    assert_eq!(engine.recognition_runs().expect("runs"), 2);
    assert_eq!(engine.pending_steps().expect("pending"), 0);

    engine.stop(SESSION).expect("stop");
    assert_eq!(engine.events().expect("events"), vec![stopped(SESSION)]);
}

#[test]
fn system_cut_after_a_final_result_does_not_repeat_the_text() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::available().with_steps([
        SimulatedStep::partial("sal y pimienta"),
        SimulatedStep::final_text("sal y pimienta", Some(0.8)),
        SimulatedStep::EndRecognitionRun,
        SimulatedStep::wait(2_000),
        SimulatedStep::partial("un diente de ajo"),
        SimulatedStep::final_text("un diente de ajo", Some(0.85)),
        SimulatedStep::EndRecognitionRun,
    ]));
    engine.start(&request(SESSION)).expect("start");
    engine.run_script().expect("script");

    assert_eq!(
        engine.events().expect("events"),
        vec![
            listening(SESSION),
            partial("sal y pimienta"),
            final_segment("sal y pimienta", Some(0.8)),
            partial("un diente de ajo"),
            final_segment("un diente de ajo", Some(0.85)),
        ]
    );
    assert_eq!(engine.recognition_runs().expect("runs"), 3);
    assert!(engine.microphone_open().expect("mic"));
}

#[test]
fn twenty_seconds_without_speech_release_the_microphone_and_pause() {
    let engine = SimulatedSpeechEngine::new(
        SimulatedScenario::available().with_steps([SimulatedStep::final_text("sal", Some(0.7))]),
    );
    engine.start(&request(SESSION)).expect("start");
    engine.run_script().expect("script");
    engine.take_events().expect("events");

    engine.advance(SILENCE_PAUSE_MS - 100).expect("advance");
    assert_eq!(engine.events().expect("events"), Vec::new());
    assert!(engine.microphone_open().expect("mic"));

    engine.advance(100).expect("advance");
    assert_eq!(
        engine.events().expect("events"),
        vec![paused_by_silence(SESSION)]
    );
    assert!(!engine.microphone_open().expect("mic"));
}

#[test]
fn silence_pauses_and_start_with_the_same_session_resumes_without_losing_text() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::available().with_steps([
        SimulatedStep::partial("un kilo de patatas"),
        SimulatedStep::wait(21_000),
        SimulatedStep::partial("y una cebolla"),
        SimulatedStep::final_text("y una cebolla grande", Some(0.8)),
    ]));
    engine.start(&request(SESSION)).expect("start");
    engine.run_script().expect("script");

    // A los 20 segundos sin texto nuevo se suelta el micrófono. El provisional no se pierde.
    assert_eq!(
        engine.take_events().expect("events"),
        vec![
            listening(SESSION),
            partial("un kilo de patatas"),
            final_segment("un kilo de patatas", None),
            paused_by_silence(SESSION),
        ]
    );
    assert!(!engine.microphone_open().expect("mic"));
    assert_eq!(engine.pending_steps().expect("pending"), 2);

    // En pausa el motor no entrega nada, aunque el guion tenga más pasos.
    engine.run_script().expect("script while paused");
    assert_eq!(engine.events().expect("events"), Vec::new());

    engine.start(&request(SESSION)).expect("resume");
    assert!(engine.microphone_open().expect("mic"));
    engine.run_script().expect("script");
    engine.stop(SESSION).expect("stop");

    assert_eq!(
        engine.events().expect("events"),
        vec![
            listening(SESSION),
            partial("y una cebolla"),
            final_segment("y una cebolla grande", Some(0.8)),
            stopped(SESSION),
        ]
    );
}

#[test]
fn system_cut_during_silence_chains_first_and_pauses_at_twenty_seconds() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::available().with_steps([
        SimulatedStep::wait(12_000),
        // El sistema cierra por silencio a los 12 segundos: todavía no toca soltar el micrófono.
        SimulatedStep::EndRecognitionRun,
        SimulatedStep::wait(12_000),
        SimulatedStep::partial("ya estoy"),
    ]));
    engine.start(&request(SESSION)).expect("start");
    engine.run_script().expect("script");

    assert_eq!(
        engine.events().expect("events"),
        vec![listening(SESSION), paused_by_silence(SESSION)]
    );
    assert_eq!(engine.recognition_runs().expect("runs"), 2);
    assert!(!engine.microphone_open().expect("mic"));
    assert_eq!(engine.pending_steps().expect("pending"), 1);
}

#[test]
fn a_paused_session_can_be_stopped_or_cancelled() {
    for cancel in [false, true] {
        let engine = SimulatedSpeechEngine::new(SimulatedScenario::available());
        engine.start(&request(SESSION)).expect("start");
        engine.advance(SILENCE_PAUSE_MS).expect("advance");
        if cancel {
            engine.cancel(SESSION).expect("cancel");
        } else {
            engine.stop(SESSION).expect("stop");
        }
        assert_eq!(
            engine.events().expect("events"),
            vec![
                listening(SESSION),
                paused_by_silence(SESSION),
                stopped(SESSION)
            ]
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Interrupción por una llamada
// ---------------------------------------------------------------------------------------------

#[test]
fn phone_call_keeps_the_text_reports_interrupted_and_resume_works() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::available().with_steps([
        SimulatedStep::final_text("batimos los huevos", Some(0.9)),
        SimulatedStep::partial("y los mezclamos"),
        SimulatedStep::Interruption,
        SimulatedStep::partial("con las patatas"),
        SimulatedStep::final_text("con las patatas", Some(0.85)),
    ]));
    engine.start(&request(SESSION)).expect("start");
    engine.run_script().expect("script");

    assert_eq!(
        engine.take_events().expect("events"),
        vec![
            listening(SESSION),
            final_segment("batimos los huevos", Some(0.9)),
            partial("y los mezclamos"),
            final_segment("y los mezclamos", None),
            error(SpeechErrorCode::Interrupted),
            paused(SESSION),
        ]
    );
    assert!(!engine.microphone_open().expect("mic"));

    engine.start(&request(SESSION)).expect("resume");
    engine.run_script().expect("script");
    engine.stop(SESSION).expect("stop");

    assert_eq!(
        engine.events().expect("events"),
        vec![
            listening(SESSION),
            partial("con las patatas"),
            final_segment("con las patatas", Some(0.85)),
            stopped(SESSION),
        ]
    );
}

#[test]
fn phone_call_with_nothing_pending_emits_only_error_and_pause() {
    let engine = SimulatedSpeechEngine::new(
        SimulatedScenario::available().with_steps([SimulatedStep::Interruption]),
    );
    engine.start(&request(SESSION)).expect("start");
    engine.run_script().expect("script");

    assert_eq!(
        engine.events().expect("events"),
        vec![
            listening(SESSION),
            error(SpeechErrorCode::Interrupted),
            paused(SESSION),
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// Fallos del motor
// ---------------------------------------------------------------------------------------------

#[test]
fn engine_failure_keeps_the_text_and_ends_the_session() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::available().with_steps([
        SimulatedStep::partial("medio vaso de aceite"),
        SimulatedStep::EngineFailure,
        SimulatedStep::final_text("y sal", Some(0.9)),
    ]));
    engine.start(&request(SESSION)).expect("start");
    engine.run_script().expect("script");

    assert_eq!(
        engine.take_events().expect("events"),
        vec![
            listening(SESSION),
            partial("medio vaso de aceite"),
            final_segment("medio vaso de aceite", None),
            error(SpeechErrorCode::EngineFailure),
            stopped(SESSION),
        ]
    );
    assert!(!engine.microphone_open().expect("mic"));

    // Volver a pulsar Dictar con el mismo identificador empieza de nuevo.
    engine.start(&request(SESSION)).expect("retry");
    engine.run_script().expect("script");
    assert_eq!(
        engine.events().expect("events"),
        vec![listening(SESSION), final_segment("y sal", Some(0.9))]
    );
}

#[test]
fn recognition_sessions_that_keep_ending_at_once_are_an_engine_failure() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::available().with_steps([
        SimulatedStep::EndRecognitionRun,
        SimulatedStep::EndRecognitionRun,
        SimulatedStep::EndRecognitionRun,
        SimulatedStep::EndRecognitionRun,
        SimulatedStep::partial("no llega"),
    ]));
    engine.start(&request(SESSION)).expect("start");
    engine.run_script().expect("script");

    assert_eq!(
        engine.events().expect("events"),
        vec![
            listening(SESSION),
            error(SpeechErrorCode::EngineFailure),
            stopped(SESSION),
        ]
    );
    assert!(!engine.microphone_open().expect("mic"));
}

// ---------------------------------------------------------------------------------------------
// SFSpeechRecognizer: texto acumulado que se reinicia sin aviso
// ---------------------------------------------------------------------------------------------

#[test]
fn sf_recognizer_restart_without_final_keeps_the_previous_phrase() {
    let steps = [
        SimulatedStep::partial("primero pelamos las patatas"),
        SimulatedStep::partial("primero pelamos las patatas y las cortamos"),
        // Tras una pausa de quien habla, el motor vacía el texto acumulado y empieza otra frase.
        SimulatedStep::partial("luego"),
        SimulatedStep::partial("luego las freímos"),
    ];

    let sf = SimulatedSpeechEngine::new(
        SimulatedScenario::available()
            .with_engine(SpeechEngineKind::IosSfOnDevice)
            .with_steps(steps.clone()),
    );
    sf.start(&request(SESSION)).expect("start");
    sf.run_script().expect("script");
    sf.stop(SESSION).expect("stop");
    assert_eq!(
        final_texts(&sf.events().expect("events"), SESSION),
        vec![
            "primero pelamos las patatas y las cortamos".to_string(),
            "luego las freímos".to_string(),
        ]
    );

    // Los demás motores avisan con un resultado final, así que un parcial más corto es una corrección.
    let other = SimulatedSpeechEngine::new(SimulatedScenario::available().with_steps(steps));
    other.start(&request(SESSION)).expect("start");
    other.run_script().expect("script");
    other.stop(SESSION).expect("stop");
    assert_eq!(
        final_texts(&other.events().expect("events"), SESSION),
        vec!["luego las freímos".to_string()]
    );
}

// ---------------------------------------------------------------------------------------------
// Guiones de demostración (COCINAMETU_SIMULATED_SPEECH=1)
// ---------------------------------------------------------------------------------------------

#[test]
fn demo_scripts_cycle_through_dish_name_ingredients_and_steps() {
    let engine = SimulatedSpeechEngine::new(SimulatedScenario::demo());
    assert_eq!(
        engine.status(LOCALE).expect("status"),
        status_of(SpeechAvailability::Available)
    );

    let mut finals_by_start = Vec::new();
    for session_id in ["nombre", "ingredientes", "pasos", "otra-vez"] {
        engine.start(&request(session_id)).expect("start");
        engine.run_script().expect("script");
        engine.stop(session_id).expect("stop");
        let events = engine.take_events().expect("events");

        assert_eq!(events.first(), Some(&listening(session_id)));
        assert_eq!(events.last(), Some(&stopped(session_id)));
        assert!(
            events
                .iter()
                .any(|event| matches!(event, SpeechEvent::Partial(_))),
            "cada guion emite textos provisionales"
        );
        finals_by_start.push(final_texts(&events, session_id));
    }

    assert_eq!(
        finals_by_start[0],
        vec!["tortilla de patatas de la abuela".to_string()]
    );
    assert_eq!(
        finals_by_start[1],
        vec![
            "para cuatro personas lleva un kilo de patatas una cebolla grande".to_string(),
            "eh cinco huevos no seis huevos un vaso de aceite de oliva y una pizca de sal"
                .to_string(),
        ]
    );
    assert_eq!(
        finals_by_start[2],
        vec![
            "primero pelamos las patatas y las cortamos en rodajas finas".to_string(),
            "luego las freímos con la cebolla a fuego lento unos veinte minutos".to_string(),
            "después batimos los huevos lo mezclamos todo y ya por último cuajamos la tortilla tres minutos por cada lado"
                .to_string(),
        ]
    );
    assert_eq!(finals_by_start[3], finals_by_start[0]);

    for text in finals_by_start.iter().flatten() {
        assert!(
            !text.contains(['.', ',', ';', ':', '¿', '?', '¡', '!']),
            "el dictado de demostración no lleva puntuación: {text}"
        );
    }
}

#[test]
fn demo_scripts_emit_every_scripted_level_between_zero_and_one() {
    for (index, script) in demo_scripts().into_iter().enumerate() {
        let scripted_levels = script
            .iter()
            .filter(|step| matches!(step, SimulatedStep::Level { .. }))
            .count();
        let total_ms: u64 = script
            .iter()
            .map(|step| match step {
                SimulatedStep::Wait { ms } => *ms,
                _ => 0,
            })
            .sum();

        let engine = SimulatedSpeechEngine::new(SimulatedScenario::available().with_steps(script));
        engine.start(&request(SESSION)).expect("start");
        engine.run_script().expect("script");
        let levels: Vec<f32> = engine
            .events()
            .expect("events")
            .iter()
            .filter_map(|event| match event {
                SpeechEvent::Level(payload) => Some(payload.level),
                _ => None,
            })
            .collect();

        // Ningún nivel se descarta: el guion ya respeta el máximo de 10 por segundo.
        assert_eq!(levels.len(), scripted_levels, "guion {index}");
        assert!(levels.iter().all(|level| (0.0..=1.0).contains(level)));
        assert!(
            levels.len() as u64 <= total_ms / 100 + 1,
            "guion {index}: más de 10 niveles por segundo"
        );
        // Ningún guion tiene una pausa que llegue a soltar el micrófono.
        assert!(engine.microphone_open().expect("mic"), "guion {index}");
    }
}
