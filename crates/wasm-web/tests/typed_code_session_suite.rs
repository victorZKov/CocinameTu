//! Conexión con código escrito desde el navegador.
//!
//! Este archivo tiene una sola prueba porque la sesión de `wasm-web` es estado global del proceso.

use recetario_crypto::{
    approve_qr_session_from_mobile, decode_base64url, verify_typed_code_approval_token,
    HybridSigningKeypair, TypedPairingCode,
};
use wasm_web::{
    begin_qr_web_session_core, begin_typed_code_session_core, complete_qr_web_session_core,
    destroy_web_session_core, show_typed_code_core, WasmQrSessionPaired, WasmTypedCodeReady,
    WasmTypedCodeStarted,
};

fn begin() -> WasmTypedCodeStarted {
    serde_json::from_str(&begin_typed_code_session_core().expect("preparar")).expect("JSON")
}

#[test]
fn typed_code_is_shown_once_and_pairs_with_the_right_code() {
    destroy_web_session_core();
    let abandoned = begin();
    begin_qr_web_session_core("qrs-typed-code-wasm").expect("volver a la foto");
    assert!(
        show_typed_code_core(&abandoned.pk_hash_b64, "7K3M").is_err(),
        "volver a la foto descarta el código a medio preparar"
    );

    let stale = begin();
    let current = begin();
    assert!(
        show_typed_code_core(&stale.pk_hash_b64, "7K3M").is_err(),
        "una preparación sustituida no forma ningún código"
    );

    let ready: WasmTypedCodeReady = serde_json::from_str(
        &show_typed_code_core(&current.pk_hash_b64, "7K3M").expect("la actual sigue intacta"),
    )
    .expect("JSON");
    assert_eq!(ready.groups.len(), 4);
    assert_eq!(ready.groups[0], "7K3M");
    assert!(ready.spoken.starts_with("7, K, 3, M. "));
    assert!(show_typed_code_core(&current.pk_hash_b64, "7K3M").is_err());

    let public_key = decode_base64url(&current.xwing_pubkey_b64).expect("clave pública");
    let parsed = TypedPairingCode::parse(&ready.groups.join(" ").to_lowercase())
        .expect("código")
        .bind_to_public_key(&public_key)
        .expect("unir");
    let mobile = HybridSigningKeypair::generate().expect("identidad del móvil");
    let approval =
        approve_qr_session_from_mobile(&parsed, &public_key, &mobile, "ch-familia", "Móvil")
            .expect("aprobación");
    assert!(verify_typed_code_approval_token(
        &approval.relay_approval_token_b64.expect("token"),
        &ready.approval_token_hash_b64
    ));
    let paired: WasmQrSessionPaired = serde_json::from_str(
        &complete_qr_web_session_core(&approval.sealed_handshake).expect("conectar"),
    )
    .expect("JSON");
    assert_eq!(paired.channel_id, "ch-familia");
    assert!(
        complete_qr_web_session_core(&approval.sealed_handshake).is_err(),
        "la sesión se gasta"
    );
    destroy_web_session_core();
}
