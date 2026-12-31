use recetario_crypto::decode_base64url;
use recetario_relay_server::{
    build_relay_router, CreateQrSessionRequest, ListSyncDeltasResponse, QrPairedNotification,
    RelayAppState,
};
use recetario_tauri_app_lib::TauriCoreState;
use tokio::net::TcpListener;
use wasm_web::{
    begin_qr_web_session_core, complete_qr_web_session_core, destroy_web_session_core,
    open_active_sync_delta_core, WasmQrSessionStarted,
};

#[tokio::test]
async fn phase6_live_http_mobile_biometric_qr_pairing_and_revocation() {
    destroy_web_session_core();

    // Levantar relay ciego en puerto efímero real
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("abrir socket local");
    let addr = listener.local_addr().expect("dirección local");
    let base_url = format!("http://{addr}");

    let relay_state = RelayAppState::new_in_memory();
    let app = build_relay_router(relay_state);
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let http = reqwest::Client::new();

    // 1. Navegador registra sesión QR X-Wing en el relay
    let started: WasmQrSessionStarted = serde_json::from_str(
        &begin_qr_web_session_core("qrs-live-mobile-01").expect("sesión QR Wasm"),
    )
    .expect("parsear WasmQrSessionStarted");

    let reg_resp = http
        .post(format!("{base_url}/v1/qr/session"))
        .json(&CreateQrSessionRequest {
            session_id: Some(started.session_id.clone()),
            xwing_pubkey_b64: started.xwing_pubkey_b64.clone(),
        })
        .send()
        .await
        .expect("POST /v1/qr/session");
    assert!(reg_resp.status().is_success());

    // Suscribirse al SSE antes de escanear con el móvil
    let sse_url = format!("{base_url}/v1/qr/session/{}/stream", started.session_id);
    let sse_client = http.clone();
    let sse_task = tokio::spawn(async move {
        sse_client
            .get(sse_url)
            .send()
            .await
            .expect("abrir SSE")
            .text()
            .await
            .expect("leer cuerpo SSE")
    });
    tokio::task::yield_now().await;

    // 2. Móvil Tauri verifica que sin confirmación biométrica se rechaza el emparejamiento
    let mobile = TauriCoreState::new_in_memory_seeded().expect("inicializar estado móvil Tauri");
    mobile
        .set_biometric_approval(false)
        .expect("desactivar biometría");
    let denied = mobile
        .pair_web_qr_via_relay(&base_url, &started.qr_uri, "Firefox Sobremesa")
        .await;
    assert!(
        denied.is_err(),
        "sin FaceID/BiometricPrompt aprobado debe bloquearse antes de consumir la sesión"
    );

    // 3. Móvil aprueba biometría y completa `pair_web_qr_via_relay`
    mobile
        .set_biometric_approval(true)
        .expect("aprobar biometría");
    let linked = mobile
        .pair_web_qr_via_relay(&base_url, &started.qr_uri, "Firefox Sobremesa")
        .await
        .expect("emparejar navegador QR vía relay");
    assert!(!linked.revoked);
    assert_eq!(linked.last_synced_seq, 1);
    assert_eq!(mobile.list_linked_browsers().expect("listar").len(), 1);

    // 4. Navegador recibe notificación SSE, completa handshake X-Wing + ML-DSA-65 y descifra el recetario móvil
    let sse_text = sse_task.await.expect("SSE recibido");
    let data_line = sse_text
        .lines()
        .rev()
        .find_map(|l| l.strip_prefix("data: "))
        .expect("data SSE");
    let notif: QrPairedNotification = serde_json::from_str(data_line).expect("JSON SSE");

    let handshake = decode_base64url(&notif.sealed_handshake_b64).expect("handshake b64");
    complete_qr_web_session_core(&handshake).expect("handshake Wasm completado");

    let deltas: ListSyncDeltasResponse = http
        .get(format!(
            "{base_url}/v1/sync/{}?after_seq=0",
            linked.channel_id
        ))
        .send()
        .await
        .expect("GET sync")
        .json()
        .await
        .expect("JSON deltas");
    assert_eq!(deltas.deltas.len(), 1);

    let raw_delta = decode_base64url(&deltas.deltas[0].blob_b64).expect("blob delta");
    let decrypted_json = open_active_sync_delta_core(&raw_delta).expect("descifrar recetario");
    assert!(decrypted_json.contains("Lentejas Estofadas"));

    // 5. Móvil revoca el navegador vinculado desde Ajustes -> canal responde 410 Gone
    let revoked_dto = mobile
        .revoke_linked_browser_via_relay(&linked.channel_id)
        .await
        .expect("revocar navegador");
    assert!(revoked_dto.revoked);

    let gone_resp = http
        .get(format!("{base_url}/v1/sync/{}", linked.channel_id))
        .send()
        .await
        .expect("GET tras revocar");
    assert_eq!(gone_resp.status(), reqwest::StatusCode::GONE);

    destroy_web_session_core();
    server_handle.abort();
}
