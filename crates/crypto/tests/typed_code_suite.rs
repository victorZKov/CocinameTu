//! Emparejamiento con un código escrito: lectura del código y qué aprobaciones acepta el navegador.

use recetario_crypto::{
    approve_qr_session_from_mobile, blake3_256, encode_base64url, generate_typed_code_session_id,
    is_typed_code_session_id, parse_qr_pairing_uri, verify_and_seal_for_mailbox,
    verify_typed_code_approval_token, CryptoError, HybridSigningKeypair, MailboxKeypair,
    MobileQrApprovalBundle, PairingMethod, ParsedQrPairingUri, QrWebEphemeralSession,
    TypedCodeWebSession, TypedCodeWebSetup, TypedPairingCode, TYPED_CODE_CHARS,
};

const CODE_ID: &str = "7K3M";

struct Web {
    public_key: Vec<u8>,
    session: TypedCodeWebSession,
}

impl Web {
    fn start(code_id: &str) -> Self {
        let setup = TypedCodeWebSetup::generate().expect("preparación");
        let public_key =
            recetario_crypto::decode_base64url(&setup.public_key_b64()).expect("clave pública");
        Self {
            public_key,
            session: setup.into_session(code_id).expect("sesión"),
        }
    }

    fn shown_code(&self) -> String {
        self.session.code().groups().join("-")
    }
}

fn approve(parsed: &ParsedQrPairingUri, public_key: &[u8]) -> MobileQrApprovalBundle {
    let mobile = HybridSigningKeypair::generate().expect("identidad del móvil");
    approve_qr_session_from_mobile(parsed, public_key, &mobile, "ch-familia", "Móvil de Ana")
        .expect("aprobación")
}

fn groups(input: &str) -> Vec<String> {
    TypedPairingCode::parse(input)
        .expect("código válido")
        .groups()
        .to_vec()
}

#[test]
fn typed_code_is_read_in_every_usual_way_of_writing_it() {
    let expected = vec!["7K3M", "01W1", "4RTY", "6ZXC"];
    for written in [
        "7K3M-01W1-4RTY-6ZXC",
        "7K3M01W14RTY6ZXC",
        "7k3m-01w1-4rty-6zxc",
        "  7K3M 01W1\t4RTY 6ZXC\n",
        "7K3M – 01W1 — 4RTY\u{00a0}‑ 6ZXC",
        "7K3M-OIWL-4RTY-6ZXC",
        "7k3m-oiwl-4rty-6zxc",
    ] {
        assert_eq!(groups(written), expected, "escrito como {written:?}");
    }
    assert_eq!(
        TypedPairingCode::parse("7K3M-01W1-4RTY-6ZXC")
            .expect("código")
            .spoken()
            .as_str(),
        "7, K, 3, M. 0, 1, W, 1. 4, R, T, Y. 6, Z, X, C"
    );
}

#[test]
fn incomplete_or_impossible_codes_are_rejected() {
    for (written, actual) in [
        ("", 0),
        (" - ", 0),
        ("7K3M-01W1-4RTY-6ZX", 15),
        ("7K3M-01W1-4RTY-6ZXC-9", 17),
    ] {
        assert_eq!(
            TypedPairingCode::parse(written).err(),
            Some(CryptoError::TypedCodeInvalidLength {
                expected: TYPED_CODE_CHARS,
                actual
            }),
            "escrito como {written:?}"
        );
    }
    for (written, character) in [
        ("7K3M-01W1-4RTY-6ZXU", 'U'),
        ("7K3M-01W1-4RTY-6ZXñ", 'ñ'),
        ("7K3M.01W1.4RTY.6ZXC", '.'),
    ] {
        assert_eq!(
            TypedPairingCode::parse(written).err(),
            Some(CryptoError::TypedCodeInvalidCharacter { character })
        );
    }
}

#[test]
fn session_ids_are_four_crockford_characters() {
    for _ in 0..200 {
        let id = generate_typed_code_session_id().expect("identificador");
        assert!(is_typed_code_session_id(&id), "{id}");
    }
    for bad in ["", "7K3", "7K3MM", "7k3m", "7K3U", "7K3Ñ"] {
        assert!(!is_typed_code_session_id(bad), "{bad}");
    }
    assert!(TypedCodeWebSetup::generate()
        .expect("preparación")
        .into_session("7k3m")
        .is_err());
}

#[test]
fn right_code_completes_handshake_and_passes_the_relay_check() {
    let web = Web::start(CODE_ID);
    let code = TypedPairingCode::parse(&web.shown_code().to_lowercase()).expect("código");
    assert_eq!(code.session_id(), CODE_ID);

    let parsed = code.bind_to_public_key(&web.public_key).expect("unir");
    assert_eq!(parsed.expected_pk_hash, blake3_256(&web.public_key));
    let approval = approve(&parsed, &web.public_key);

    let token = approval.relay_approval_token_b64.expect("token");
    assert!(verify_typed_code_approval_token(
        &token,
        &web.session.approval_token_hash_b64()
    ));
    assert_ne!(token.as_str(), parsed.pairing_secret.to_base64url());

    let verified = web
        .session
        .complete_handshake(&approval.sealed_handshake)
        .expect("el navegador acepta la aprobación");
    assert_eq!(verified.channel_id, "ch-familia");
    assert_eq!(
        verified.sync_key.to_base64url(),
        approval.sync_key.to_base64url()
    );
}

#[test]
fn wrong_code_is_rejected_by_relay_and_browser() {
    let web = Web::start(CODE_ID);
    let shown = web.shown_code();
    let last = if shown.ends_with('0') { '1' } else { '0' };
    let wrong = format!("{}{last}", &shown[..shown.len() - 1]);

    let parsed = TypedPairingCode::parse(&wrong)
        .expect("código bien formado")
        .bind_to_public_key(&web.public_key)
        .expect("unir");
    let approval = approve(&parsed, &web.public_key);
    assert!(!verify_typed_code_approval_token(
        &approval.relay_approval_token_b64.expect("token"),
        &web.session.approval_token_hash_b64()
    ));
    assert!(matches!(
        web.session.complete_handshake(&approval.sealed_handshake),
        Err(CryptoError::QrPairingSecretMismatch)
    ));
}

/// El relay entrega al móvil su propia clave, abre el sobre exterior y lo vuelve a sellar hacia la
/// clave verdadera del navegador. El código que ha escrito la persona es el correcto.
#[test]
fn approval_made_for_a_key_swapped_by_the_relay_is_rejected() {
    let web = Web::start(CODE_ID);
    let relay = MailboxKeypair::generate().expect("clave del relay");

    let parsed = TypedPairingCode::parse(&web.shown_code())
        .expect("código")
        .bind_to_public_key(relay.public_key_bytes())
        .expect("el móvil no puede notar el cambio");
    let approval = approve(&parsed, relay.public_key_bytes());

    let inner = relay
        .open_item(CODE_ID, &approval.sealed_handshake)
        .expect("el relay abre la capa exterior");
    let sync_key = approval.sync_key.to_base64url();
    assert!(
        !inner
            .windows(sync_key.len())
            .any(|window| window == sync_key.as_bytes()),
        "la clave del canal sigue cifrada con el secreto del código"
    );
    let resealed = verify_and_seal_for_mailbox(
        &web.public_key,
        &encode_base64url(&blake3_256(&web.public_key)),
        CODE_ID,
        &inner,
    )
    .expect("volver a sellar");

    assert!(matches!(
        web.session.complete_handshake(&resealed),
        Err(CryptoError::QrPairingSecretMismatch)
    ));
    assert!(!verify_typed_code_approval_token(
        &approval.relay_approval_token_b64.expect("token"),
        &web.session.approval_token_hash_b64()
    ));
}

#[test]
fn code_of_another_session_is_rejected() {
    let web_a = Web::start("7K3M");
    let web_b = Web::start("9QWE");

    // El secreto de A con el identificador y la clave pública de B.
    let secret_a = web_a.session.code().groups()[1..].concat();
    let parsed = TypedPairingCode::parse(&format!("9QWE{secret_a}"))
        .expect("código")
        .bind_to_public_key(&web_b.public_key)
        .expect("unir");
    let approval = approve(&parsed, &web_b.public_key);
    assert!(matches!(
        web_b.session.complete_handshake(&approval.sealed_handshake),
        Err(CryptoError::QrPairingSecretMismatch)
    ));
    assert!(web_a
        .session
        .complete_handshake(&approval.sealed_handshake)
        .is_err());
}

/// Con el mismo secreto, sesión y clave pública, una aprobación de una vía no vale en la otra.
#[test]
fn qr_and_typed_code_approvals_are_not_interchangeable() {
    let web = Web::start(CODE_ID);
    let typed = TypedPairingCode::parse(&web.shown_code())
        .expect("código")
        .bind_to_public_key(&web.public_key)
        .expect("unir");
    let as_qr = ParsedQrPairingUri {
        method: PairingMethod::Qr,
        ..typed
    };
    let approval = approve(&as_qr, &web.public_key);
    assert!(approval.relay_approval_token_b64.is_none());
    assert!(matches!(
        web.session.complete_handshake(&approval.sealed_handshake),
        Err(CryptoError::UnsupportedQrPairingVersion)
    ));

    let qr_web = QrWebEphemeralSession::generate("qrs-0123456789".to_string()).expect("sesión QR");
    let as_typed = ParsedQrPairingUri {
        method: PairingMethod::TypedCode,
        ..parse_qr_pairing_uri(&qr_web.qr_uri()).expect("QR")
    };
    let approval = approve(&as_typed, qr_web.public_key_bytes());
    assert!(matches!(
        qr_web.complete_handshake(&approval.sealed_handshake),
        Err(CryptoError::UnsupportedQrPairingVersion)
    ));
}

#[test]
fn debug_output_hides_the_code() {
    let web = Web::start(CODE_ID);
    let code = TypedPairingCode::parse(&web.shown_code()).expect("código");
    let parsed = code.bind_to_public_key(&web.public_key).expect("unir");
    let printed = format!("{code:?} {parsed:?}");
    assert!(!printed.contains(&web.session.code().groups()[1..].concat()));
    assert!(!printed.contains(&parsed.pairing_secret.to_base64url()));
}
