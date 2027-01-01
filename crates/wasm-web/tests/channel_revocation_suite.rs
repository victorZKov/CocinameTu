//! El navegador solo acepta como revocación el secreto cuyo hash recibió al vincularse.
//!
//! Este archivo tiene una sola prueba porque la sesión vinculada de `wasm-web` es estado global del
//! proceso.

use recetario_crypto::{
    approve_qr_session_from_mobile, encode_base64url, parse_qr_pairing_uri, HybridSigningKeypair,
};
use wasm_web::{
    begin_qr_web_session_core, complete_qr_web_session_core, destroy_web_session_core,
    open_device_vault_core, seal_device_vault_core, verify_channel_revocation_core,
    WasmQrSessionStarted,
};

#[test]
fn verify_channel_revocation_accepts_only_matching_secret() {
    // Sin vinculación activa no se acepta ningún secreto.
    destroy_web_session_core();
    assert!(!verify_channel_revocation_core(&encode_base64url(
        &[9_u8; 32]
    )));

    let started: WasmQrSessionStarted = serde_json::from_str(
        &begin_qr_web_session_core("qrs-0123456789abcdef0123").expect("sesión QR"),
    )
    .expect("JSON de la sesión");
    let parsed = parse_qr_pairing_uri(&started.qr_uri).expect("QR válido");
    let web_pk = recetario_crypto::decode_base64url(&started.xwing_pubkey_b64).expect("pk web");
    let mobile = HybridSigningKeypair::generate().expect("identidad del móvil");
    let approval =
        approve_qr_session_from_mobile(&parsed, &web_pk, &mobile, "ch-familia", "Móvil de Ana")
            .expect("aprobación");
    complete_qr_web_session_core(&approval.sealed_handshake).expect("handshake");

    let secret = approval.revoke_secret_b64.to_string();
    assert!(verify_channel_revocation_core(&secret));
    assert!(verify_channel_revocation_core(&format!(" {secret}\n")));
    assert!(!verify_channel_revocation_core(&encode_base64url(
        &[9_u8; 32]
    )));
    assert!(!verify_channel_revocation_core(""));
    assert!(!verify_channel_revocation_core("no es base64url!"));
    // El hash que guarda el servidor no es el secreto.
    assert!(!verify_channel_revocation_core(
        &approval.revoke_token_hash_b64
    ));

    // La comprobación sigue funcionando tras guardar la bóveda y volver a abrirla.
    let vault = seal_device_vault_core("token-del-equipo", "[]").expect("sellar bóveda");
    destroy_web_session_core();
    assert!(!verify_channel_revocation_core(&secret));
    open_device_vault_core("token-del-equipo", &vault).expect("abrir bóveda");
    assert!(verify_channel_revocation_core(&secret));

    destroy_web_session_core();
    assert!(!verify_channel_revocation_core(&secret));
}
