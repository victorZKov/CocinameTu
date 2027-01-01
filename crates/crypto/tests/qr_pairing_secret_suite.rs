//! La aprobación de un QR de vinculación solo es válida si quien la crea ha leído el QR.
//!
//! El relay recibe `session_id` y `pk_web` en `POST /v1/qr/session`, pero no el secreto `c`, que
//! solo viaja en el QR mostrado en pantalla.

use recetario_crypto::{
    approve_qr_session_from_mobile, blake3_256, build_qr_pairing_uri, encode_base64url,
    parse_qr_pairing_uri, verify_and_seal_for_mailbox, verify_revoke_secret,
    verify_sync_channel_token, CryptoError, HybridSigningKeypair, QrPairingSecret,
    QrWebEphemeralSession, SyncChannelKey, QR_PAIRING_SECRET_BYTES,
};

const SESSION_ID: &str = "qrs-0123456789abcdef0123";

#[test]
fn approval_with_qr_secret_completes_handshake() {
    let web = QrWebEphemeralSession::generate(SESSION_ID.to_string()).expect("sesión web");
    let parsed = parse_qr_pairing_uri(&web.qr_uri()).expect("QR válido");
    assert_eq!(parsed.session_id, SESSION_ID);

    let mobile = HybridSigningKeypair::generate().expect("identidad del móvil");
    let approval = approve_qr_session_from_mobile(
        &parsed,
        web.public_key_bytes(),
        &mobile,
        "ch-familia",
        "Móvil de Ana",
    )
    .expect("aprobación");

    let verified = web
        .complete_handshake(&approval.sealed_handshake)
        .expect("el navegador acepta la aprobación de quien leyó el QR");
    assert_eq!(verified.channel_id, "ch-familia");
    assert_eq!(verified.device_label, "Móvil de Ana");
    assert_eq!(
        verified.sync_key.to_base64url(),
        approval.sync_key.to_base64url()
    );
}

/// Los dos extremos obtienen el mismo token de canal a partir de la misma `K_sync`, el token no
/// es la clave y el servidor lo puede comprobar con el hash que registró el móvil.
#[test]
fn channel_token_is_deterministic_and_differs_from_sync_key() {
    let web = QrWebEphemeralSession::generate(SESSION_ID.to_string()).expect("sesión web");
    let parsed = parse_qr_pairing_uri(&web.qr_uri()).expect("QR válido");
    let mobile = HybridSigningKeypair::generate().expect("identidad del móvil");
    let approval = approve_qr_session_from_mobile(
        &parsed,
        web.public_key_bytes(),
        &mobile,
        "ch-familia",
        "Móvil de Ana",
    )
    .expect("aprobación");
    let verified = web
        .complete_handshake(&approval.sealed_handshake)
        .expect("handshake");

    let mobile_token = approval.sync_key.channel_token_b64("ch-familia");
    let web_token = verified.sync_key.channel_token_b64("ch-familia");
    assert_eq!(mobile_token.as_str(), web_token.as_str());
    assert_eq!(
        mobile_token.as_str(),
        approval.sync_key.channel_token_b64("ch-familia").as_str(),
        "la derivación es determinista"
    );

    let sync_key_b64 = approval.sync_key.to_base64url();
    assert_ne!(
        mobile_token.as_str(),
        sync_key_b64,
        "el token no es la clave"
    );
    assert_ne!(
        mobile_token.as_str(),
        approval.sync_key.channel_token_b64("ch-otra").as_str(),
        "otro canal con la misma clave da otro token"
    );
    let other_key = SyncChannelKey::generate().expect("otra clave");
    assert_ne!(
        mobile_token.as_str(),
        other_key.channel_token_b64("ch-familia").as_str(),
        "otra clave da otro token"
    );

    assert_eq!(
        approval.sync_token_hash_b64,
        verified.sync_key.channel_token_hash_b64("ch-familia")
    );
    assert!(verify_sync_channel_token(
        &web_token,
        &approval.sync_token_hash_b64
    ));
    assert!(!verify_sync_channel_token(
        &sync_key_b64,
        &approval.sync_token_hash_b64
    ));
    assert!(!verify_sync_channel_token(
        &other_key.channel_token_b64("ch-familia"),
        &approval.sync_token_hash_b64
    ));
    assert!(!verify_sync_channel_token(
        "",
        &approval.sync_token_hash_b64
    ));
    assert!(!verify_sync_channel_token(
        "no es base64url!",
        &approval.sync_token_hash_b64
    ));
}

/// El navegador obtiene de la aprobación cifrada el mismo hash del secreto de revocación que el
/// móvil envía al servidor, y con él reconoce el secreto del móvil y ningún otro.
#[test]
fn handshake_carries_revoke_token_hash() {
    let web = QrWebEphemeralSession::generate(SESSION_ID.to_string()).expect("sesión web");
    let parsed = parse_qr_pairing_uri(&web.qr_uri()).expect("QR válido");
    let mobile = HybridSigningKeypair::generate().expect("identidad del móvil");
    let approval = approve_qr_session_from_mobile(
        &parsed,
        web.public_key_bytes(),
        &mobile,
        "ch-familia",
        "Móvil de Ana",
    )
    .expect("aprobación");
    let verified = web
        .complete_handshake(&approval.sealed_handshake)
        .expect("handshake");

    assert_eq!(
        verified.revoke_token_hash_b64,
        approval.revoke_token_hash_b64
    );
    assert!(verify_revoke_secret(
        &approval.revoke_secret_b64,
        &verified.revoke_token_hash_b64
    ));
    assert!(!verify_revoke_secret(
        &encode_base64url(&[7_u8; 32]),
        &verified.revoke_token_hash_b64
    ));
    assert!(!verify_revoke_secret("", &verified.revoke_token_hash_b64));
}

#[test]
fn forged_approval_without_qr_secret_is_rejected() {
    let web = QrWebEphemeralSession::generate(SESSION_ID.to_string()).expect("sesión web");

    // Lo que conoce el relay: el identificador de sesión y la clave pública del navegador.
    let relay_session_id = web.session_id().to_string();
    let relay_pk = web.public_key_bytes().to_vec();
    let pk_hash_b64 = encode_base64url(&blake3_256(&relay_pk));

    // No ha visto el QR, así que tiene que inventarse el secreto.
    let guessed_secret = QrPairingSecret::generate().expect("secreto inventado");
    let forged_uri = build_qr_pairing_uri(&relay_session_id, &pk_hash_b64, &guessed_secret);
    let parsed = parse_qr_pairing_uri(&forged_uri).expect("URI bien formada");
    let attacker = HybridSigningKeypair::generate().expect("identidad del atacante");
    let forged = approve_qr_session_from_mobile(
        &parsed,
        &relay_pk,
        &attacker,
        "ch-atacante",
        "Móvil de Ana",
    )
    .expect("el atacante puede construir un sobre");

    assert!(matches!(
        web.complete_handshake(&forged.sealed_handshake),
        Err(CryptoError::QrPairingSecretMismatch)
    ));
}

#[test]
fn approval_in_the_previous_envelope_format_is_rejected() {
    let web = QrWebEphemeralSession::generate(SESSION_ID.to_string()).expect("sesión web");
    let pk_hash_b64 = encode_base64url(&blake3_256(web.public_key_bytes()));

    // Formato anterior: el JSON de la aprobación sellado directamente hacia `pk_web`.
    let v1_plain = br#"{"channel_id":"ch-atacante","sync_key_b64":"AAAA","device_label":"x"}"#;
    let v1_sealed =
        verify_and_seal_for_mailbox(web.public_key_bytes(), &pk_hash_b64, SESSION_ID, v1_plain)
            .expect("sobre en formato anterior");

    assert!(matches!(
        web.complete_handshake(&v1_sealed),
        Err(CryptoError::UnsupportedQrPairingVersion)
    ));
}

#[test]
fn approval_for_another_session_is_rejected() {
    // La aprobación de una sesión no sirve para otra aunque alguien reenvíe el sobre: cada sesión
    // tiene su clave y su secreto.
    let web_a =
        QrWebEphemeralSession::generate("qrs-aaaaaaaaaaaaaaaaaaaa".to_string()).expect("sesión a");
    let web_b =
        QrWebEphemeralSession::generate("qrs-bbbbbbbbbbbbbbbbbbbb".to_string()).expect("sesión b");
    let parsed_a = parse_qr_pairing_uri(&web_a.qr_uri()).expect("QR a");
    let mobile = HybridSigningKeypair::generate().expect("identidad del móvil");
    let approval_a = approve_qr_session_from_mobile(
        &parsed_a,
        web_a.public_key_bytes(),
        &mobile,
        "ch-a",
        "Móvil",
    )
    .expect("aprobación a");

    assert!(web_b
        .complete_handshake(&approval_a.sealed_handshake)
        .is_err());
    assert!(web_a
        .complete_handshake(&approval_a.sealed_handshake)
        .is_ok());
}

#[test]
fn v1_pairing_uri_is_rejected() {
    let web = QrWebEphemeralSession::generate(SESSION_ID.to_string()).expect("sesión web");
    let uri = web.qr_uri();
    let (without_secret, secret_b64) = uri.split_once("&c=").expect("el QR lleva el secreto");

    // 16 bytes en Base64URL sin relleno son 22 caracteres.
    assert_eq!(QR_PAIRING_SECRET_BYTES, 16);
    assert_eq!(secret_b64.len(), 22);

    match parse_qr_pairing_uri(without_secret) {
        Err(CryptoError::InvalidQrPairingUri(detail)) => {
            assert!(detail.contains("versión anterior"), "detalle: {detail}");
        }
        other => panic!("un QR sin secreto debe rechazarse, se obtuvo {other:?}"),
    }
    assert!(parse_qr_pairing_uri(&format!("{without_secret}&c=")).is_err());
    assert!(matches!(
        parse_qr_pairing_uri(&format!("{without_secret}&c=AAAA")),
        Err(CryptoError::InvalidLength { .. })
    ));
}

#[test]
fn each_session_gets_its_own_secret_and_debug_output_hides_it() {
    let a = QrWebEphemeralSession::generate(SESSION_ID.to_string()).expect("sesión a");
    let b = QrWebEphemeralSession::generate(SESSION_ID.to_string()).expect("sesión b");
    let secret_a = a.qr_uri().split_once("&c=").expect("c").1.to_string();
    let secret_b = b.qr_uri().split_once("&c=").expect("c").1.to_string();
    assert_ne!(secret_a, secret_b);

    let parsed = parse_qr_pairing_uri(&a.qr_uri()).expect("QR válido");
    let debug = format!("{parsed:?}");
    assert!(
        !debug.contains(&secret_a),
        "Debug no debe mostrar el secreto"
    );
}
