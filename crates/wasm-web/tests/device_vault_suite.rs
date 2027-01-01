//! Lo que la web guarda en el navegador se puede leer con datos que están a su lado, así que no
//! puede incluir nada de la vinculación con el móvil.
//!
//! Solo una prueba de este archivo vincula una sesión, porque es estado global del proceso.

use recetario_crypto::{
    approve_qr_session_from_mobile, blake3_256, open_direct_share, parse_qr_pairing_uri,
    seal_direct_share_with_key, HybridSigningKeypair, ShareSymmetricKey,
};
use wasm_web::{
    active_sync_channel_token_core, begin_qr_web_session_core, complete_qr_web_session_core,
    destroy_web_session_core, open_device_vault_core, seal_device_vault_core, WasmQrSessionStarted,
};

const TOKEN: &str = "token-del-equipo";

fn vault_key() -> ShareSymmetricKey {
    ShareSymmetricKey::from_bytes(blake3_256(
        format!("cocinametu-opfs-vault-v1:{TOKEN}").as_bytes(),
    ))
}

#[test]
fn persisted_vault_does_not_contain_sync_key() {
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
    assert!(active_sync_channel_token_core().is_ok());

    // Con la sesión vinculada, lo guardado solo lleva las recetas.
    let vault = seal_device_vault_core(TOKEN, "[]", "[]").expect("sellar bóveda");
    let plain = open_direct_share(&vault, &vault_key()).expect("leer con la clave del navegador");
    let stored: serde_json::Value = serde_json::from_slice(&plain).expect("JSON");
    assert_eq!(stored, serde_json::json!({ "recipes_json": "[]" }));

    destroy_web_session_core();
    let opened = open_device_vault_core(TOKEN, &vault).expect("abrir bóveda");
    assert!(opened.contains("\"needs_rewrite\":false"));
    assert!(active_sync_channel_token_core().is_err());

    // Una bóveda anterior, con la clave, se abre sin restaurar la vinculación.
    let old = serde_json::to_vec(&serde_json::json!({
        "channel_id": "ch-familia",
        "sync_key_b64": "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE",
        "device_label": "Móvil de Ana",
        "recipes_json": "[\"paella\"]",
        "revoke_token_hash_b64": "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE"
    }))
    .expect("JSON antiguo");
    let old_vault = seal_direct_share_with_key(&old, &vault_key()).expect("sellar antigua");
    let opened: serde_json::Value = serde_json::from_str(
        &open_device_vault_core(TOKEN, &old_vault).expect("abrir bóveda antigua"),
    )
    .expect("JSON");
    assert_eq!(
        opened,
        serde_json::json!({
            "recipes_json": "[\"paella\"]",
            "share_links": [],
            "needs_rewrite": true
        })
    );
    assert!(active_sync_channel_token_core().is_err());
}

#[test]
fn vault_keeps_created_share_links() {
    let links = serde_json::json!([{
        "view": {
            "share_id": "0123456789abcdef0123456789abcdef",
            "share_url": "https://cocinametu.es/s/0123456789abcdef0123456789abcdef#clave",
            "label": "Paella",
            "recipe_ids": ["r-1"],
            "recipe_count": 1,
            "public_hint_title": null,
            "created_at_unix": 1_800_000_000_u64,
            "expires_at_unix": 1_807_776_000_u64,
            "can_revoke": true
        },
        "delete_secret": "secreto-de-borrado"
    }]);
    let vault = seal_device_vault_core(TOKEN, "[]", &links.to_string()).expect("sellar bóveda");
    let opened: serde_json::Value =
        serde_json::from_str(&open_device_vault_core(TOKEN, &vault).expect("abrir bóveda"))
            .expect("JSON");
    assert_eq!(opened["share_links"], links);
}
