use chacha20poly1305::aead::{Aead, KeyInit as AeadKeyInit, Payload};
use chacha20poly1305::{Key as AeadKey, XChaCha20Poly1305, XNonce};
use qrcodegen::{QrCode, QrCodeEcc};
use serde::{Deserialize, Serialize};
use x_wing::EncapsulationKey as XWingEncapsulationKey;
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::{
    blake3_256, compress_zstd, decode_base64url, decompress_zstd_bounded, encode_base64url,
    fill_random_bytes, CryptoError, HybridSignature, HybridSigningKeypair, HybridVerifyingKey,
    MailboxKeypair, SharedRecipeBundle, BLAKE3_HASH_BYTES, MAX_DECOMPRESSED_SHARE_BYTES,
    SYMMETRIC_KEY_BYTES, XCHACHA20_NONCE_BYTES, XWING_PUBLIC_KEY_BYTES,
};

/// Esquema compacto de baja densidad visual para emparejamiento QR instantáneo (`SPEC.md` §10).
pub const QR_PAIRING_URI_PREFIX: &str = "cocinametu://pair";
const QR_TRANSCRIPT_DOMAIN: &[u8] = b"cocinametu-qr-pair-v1|";
const SYNC_INNER_MAGIC: &[u8; 8] = b"CMTSYN01";

/// Bytes del secreto de emparejamiento que solo viaja dentro del QR (parámetro `c`).
pub const QR_PAIRING_SECRET_BYTES: usize = 16;
/// Cabecera del sobre de aprobación v2, cifrado con una clave derivada del secreto del QR.
const QR_APPROVAL_MAGIC_V2: &[u8; 8] = b"CMTQRP02";
const QR_APPROVAL_KEY_CONTEXT: &str = "cocinametu qr pairing v2 approval key";
const QR_APPROVAL_AAD_DOMAIN: &[u8] = b"cocinametu-qr-approval-v2|";
/// Constantes del emparejamiento con código escrito. Son distintas de las del QR: un sobre, una
/// clave o una firma de una vía no sirven en la otra.
const TYPED_CODE_TRANSCRIPT_DOMAIN: &[u8] = b"cocinametu-typed-code-pair-v1|";
const TYPED_CODE_APPROVAL_MAGIC: &[u8; 8] = b"CMTTCP01";
const TYPED_CODE_APPROVAL_KEY_CONTEXT: &str = "cocinametu typed code pairing v1 approval key";
const TYPED_CODE_APPROVAL_AAD_DOMAIN: &[u8] = b"cocinametu-typed-code-approval-v1|";
const TYPED_CODE_RELAY_TOKEN_CONTEXT: &str =
    "cocinametu typed code pairing v1 relay approval token";
/// Contexto de derivación del token de canal. Es distinto del de cualquier clave de cifrado, de
/// modo que el token no sirve para descifrar ni para obtener `K_sync`.
const SYNC_CHANNEL_TOKEN_CONTEXT: &str = "cocinametu sync channel v1 relay token";
const AEAD_TAG_BYTES: usize = 16;

/// Vía por la que el móvil ha obtenido el secreto de emparejamiento.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairingMethod {
    /// Foto del código QR, que lleva el secreto y el hash de la clave pública.
    Qr,
    /// Código escrito a mano ([`crate::typed_code`]).
    TypedCode,
}

impl PairingMethod {
    const fn approval_magic(self) -> &'static [u8; 8] {
        match self {
            Self::Qr => QR_APPROVAL_MAGIC_V2,
            Self::TypedCode => TYPED_CODE_APPROVAL_MAGIC,
        }
    }

    const fn approval_key_context(self) -> &'static str {
        match self {
            Self::Qr => QR_APPROVAL_KEY_CONTEXT,
            Self::TypedCode => TYPED_CODE_APPROVAL_KEY_CONTEXT,
        }
    }

    const fn approval_aad_domain(self) -> &'static [u8] {
        match self {
            Self::Qr => QR_APPROVAL_AAD_DOMAIN,
            Self::TypedCode => TYPED_CODE_APPROVAL_AAD_DOMAIN,
        }
    }

    const fn transcript_domain(self) -> &'static [u8] {
        match self {
            Self::Qr => QR_TRANSCRIPT_DOMAIN,
            Self::TypedCode => TYPED_CODE_TRANSCRIPT_DOMAIN,
        }
    }
}

/// Secreto de 128 bits de una sesión de emparejamiento.
///
/// Con el QR es aleatorio y solo se transmite por la pantalla, dentro del QR: el navegador no lo
/// envía en ninguna petición y el relay no lo ve. Con el código escrito lo derivan los dos extremos
/// del código ([`crate::typed_code`]). El móvil cifra con él su aprobación, de modo que el navegador
/// solo acepta la aprobación de quien ha leído la pantalla.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct QrPairingSecret([u8; QR_PAIRING_SECRET_BYTES]);

impl QrPairingSecret {
    pub fn generate() -> Result<Self, CryptoError> {
        let mut raw = [0_u8; QR_PAIRING_SECRET_BYTES];
        fill_random_bytes(&mut raw)?;
        Ok(Self(raw))
    }

    pub(crate) const fn from_bytes(bytes: [u8; QR_PAIRING_SECRET_BYTES]) -> Self {
        Self(bytes)
    }

    pub fn from_base64url(s: &str) -> Result<Self, CryptoError> {
        let mut vec = decode_base64url(s)?;
        if vec.len() != QR_PAIRING_SECRET_BYTES {
            let actual = vec.len();
            vec.zeroize();
            return Err(CryptoError::InvalidLength {
                item: "qr_pairing_secret".to_string(),
                expected: QR_PAIRING_SECRET_BYTES,
                actual,
            });
        }
        let mut out = [0_u8; QR_PAIRING_SECRET_BYTES];
        out.copy_from_slice(&vec);
        vec.zeroize();
        Ok(Self(out))
    }

    pub fn to_base64url(&self) -> String {
        encode_base64url(&self.0)
    }

    /// Clave AEAD del sobre de aprobación, derivada del secreto con `BLAKE3 derive_key`.
    fn approval_key(&self, method: PairingMethod) -> zeroize::Zeroizing<[u8; SYMMETRIC_KEY_BYTES]> {
        zeroize::Zeroizing::new(blake3::derive_key(method.approval_key_context(), &self.0))
    }

    /// Token con el que el móvil demuestra al relay que conoce el código escrito completo. No sirve
    /// para obtener el secreto ni la clave del sobre.
    fn relay_approval_token(&self) -> zeroize::Zeroizing<[u8; BLAKE3_HASH_BYTES]> {
        zeroize::Zeroizing::new(blake3::derive_key(TYPED_CODE_RELAY_TOKEN_CONTEXT, &self.0))
    }

    pub(crate) fn relay_approval_token_hash_b64(&self) -> String {
        encode_base64url(&blake3_256(self.relay_approval_token().as_ref()))
    }
}

impl std::fmt::Debug for QrPairingSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("QrPairingSecret(<oculto>)")
    }
}

/// Datos autenticados del sobre de aprobación: lo atan a la sesión y a la clave pública del navegador.
fn approval_aad(method: PairingMethod, session_id: &str, pk_hash_b64: &str) -> Vec<u8> {
    let domain = method.approval_aad_domain();
    let mut out = Vec::with_capacity(domain.len() + session_id.len() + pk_hash_b64.len() + 1);
    out.extend_from_slice(domain);
    out.extend_from_slice(session_id.as_bytes());
    out.push(b'|');
    out.extend_from_slice(pk_hash_b64.as_bytes());
    out
}

/// Clave simétrica de canal E2EE `K_sync` de 256 bits (limpiada con `zeroize` al destruirse).
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct SyncChannelKey([u8; SYMMETRIC_KEY_BYTES]);

impl SyncChannelKey {
    pub fn generate() -> Result<Self, CryptoError> {
        let mut raw = [0_u8; SYMMETRIC_KEY_BYTES];
        fill_random_bytes(&mut raw)?;
        Ok(Self(raw))
    }

    pub const fn from_bytes(bytes: [u8; SYMMETRIC_KEY_BYTES]) -> Self {
        Self(bytes)
    }

    pub fn from_base64url(s: &str) -> Result<Self, CryptoError> {
        let mut vec = decode_base64url(s)?;
        if vec.len() != SYMMETRIC_KEY_BYTES {
            let actual = vec.len();
            vec.zeroize();
            return Err(CryptoError::InvalidLength {
                item: "sync_channel_key".to_string(),
                expected: SYMMETRIC_KEY_BYTES,
                actual,
            });
        }
        let mut out = [0_u8; SYMMETRIC_KEY_BYTES];
        out.copy_from_slice(&vec);
        vec.zeroize();
        Ok(Self(out))
    }

    pub fn to_base64url(&self) -> String {
        encode_base64url(&self.0)
    }

    pub const fn as_bytes(&self) -> &[u8; SYMMETRIC_KEY_BYTES] {
        &self.0
    }

    fn channel_token_raw(&self, channel_id: &str) -> zeroize::Zeroizing<[u8; BLAKE3_HASH_BYTES]> {
        let mut hasher = blake3::Hasher::new_derive_key(SYNC_CHANNEL_TOKEN_CONTEXT);
        hasher.update(&self.0);
        hasher.update(channel_id.as_bytes());
        zeroize::Zeroizing::new(*hasher.finalize().as_bytes())
    }

    /// Token con el que los dos extremos de un canal se identifican ante el servidor (cabecera
    /// `X-Sync-Token`), en base64url.
    ///
    /// Sale de `K_sync` y del identificador del canal con `BLAKE3 derive_key` y un contexto propio.
    /// El servidor recibe el token, pero no puede obtener de él la clave con la que se cifran los
    /// bloques.
    pub fn channel_token_b64(&self, channel_id: &str) -> zeroize::Zeroizing<String> {
        zeroize::Zeroizing::new(encode_base64url(
            self.channel_token_raw(channel_id).as_ref(),
        ))
    }

    /// `base64url(BLAKE3(token de canal))`: lo que el móvil registra en el servidor al aprobar la
    /// vinculación. El servidor guarda este valor, no el token.
    pub fn channel_token_hash_b64(&self, channel_id: &str) -> String {
        encode_base64url(&blake3_256(self.channel_token_raw(channel_id).as_ref()))
    }
}

/// Sesión que el móvil va a aprobar: una URI de QR parseada y validada, o un código escrito ya
/// unido a la clave pública ([`crate::TypedPairingCode::bind_to_public_key`]).
///
/// `pairing_secret` no debe salir del dispositivo que ha leído el QR: no se serializa ni se envía
/// al relay.
#[derive(Debug, Clone)]
pub struct ParsedQrPairingUri {
    pub session_id: String,
    pub pk_hash_b64: String,
    pub expected_pk_hash: [u8; BLAKE3_HASH_BYTES],
    pub pairing_secret: QrPairingSecret,
    pub method: PairingMethod,
}

/// Construye el payload QR compacto
/// `cocinametu://pair?s={session_id}&h={base64url(blake3_256(pk_web))}&c={base64url(secreto)}`.
pub fn build_qr_pairing_uri(
    session_id: &str,
    pk_web_hash_b64: &str,
    pairing_secret: &QrPairingSecret,
) -> String {
    format!(
        "{QR_PAIRING_URI_PREFIX}?s={session_id}&h={pk_web_hash_b64}&c={}",
        pairing_secret.to_base64url()
    )
}

/// Parsea y valida estrictamente un código QR `cocinametu://pair?s=...&h=...&c=...`.
///
/// Un QR sin el parámetro `c` es de la versión anterior del protocolo y se rechaza.
pub fn parse_qr_pairing_uri(uri: &str) -> Result<ParsedQrPairingUri, CryptoError> {
    let trimmed = uri.trim();
    let Some(rest) = trimmed.strip_prefix(QR_PAIRING_URI_PREFIX) else {
        return Err(CryptoError::InvalidQrPairingUri(
            "esquema desconocido; se esperaba cocinametu://pair".to_string(),
        ));
    };
    let query = rest.strip_prefix('?').ok_or_else(|| {
        CryptoError::InvalidQrPairingUri("faltan parámetros ?s=...&h=...&c=...".to_string())
    })?;

    let mut session_id: Option<String> = None;
    let mut pk_hash_b64: Option<String> = None;
    let mut pairing_secret_b64: Option<String> = None;

    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            match k {
                "s" if !v.is_empty() => session_id = Some(v.to_string()),
                "h" if !v.is_empty() => pk_hash_b64 = Some(v.to_string()),
                "c" if !v.is_empty() => pairing_secret_b64 = Some(v.to_string()),
                _ => {}
            }
        }
    }

    let sid = session_id.ok_or_else(|| {
        CryptoError::InvalidQrPairingUri("parámetro 's' (session_id) ausente".to_string())
    })?;
    if !(3..=64).contains(&sid.len())
        || !sid
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(CryptoError::InvalidQrPairingUri(
            "session_id contiene caracteres no permitidos".to_string(),
        ));
    }

    let hash_str = pk_hash_b64.ok_or_else(|| {
        CryptoError::InvalidQrPairingUri("parámetro 'h' (BLAKE3 hash) ausente".to_string())
    })?;
    let raw_hash = decode_base64url(&hash_str)?;
    if raw_hash.len() != BLAKE3_HASH_BYTES {
        return Err(CryptoError::InvalidLength {
            item: "qr_pk_web_hash".to_string(),
            expected: BLAKE3_HASH_BYTES,
            actual: raw_hash.len(),
        });
    }
    let mut expected_pk_hash = [0_u8; BLAKE3_HASH_BYTES];
    expected_pk_hash.copy_from_slice(&raw_hash);

    let mut secret_str = pairing_secret_b64.ok_or_else(|| {
        CryptoError::InvalidQrPairingUri(
            "parámetro 'c' (secreto de emparejamiento) ausente: el código QR es de una versión anterior"
                .to_string(),
        )
    })?;
    let pairing_secret = QrPairingSecret::from_base64url(&secret_str);
    secret_str.zeroize();

    Ok(ParsedQrPairingUri {
        session_id: sid,
        pk_hash_b64: hash_str,
        expected_pk_hash,
        pairing_secret: pairing_secret?,
        method: PairingMethod::Qr,
    })
}

/// Datos geométricos puros de un código QR (`view_box_size` y comandos SVG `<path d="...">`) para renderizar sin `innerHTML`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QrSvgGeometry {
    pub view_box_size: i32,
    pub path_d: String,
}

/// Calcula los módulos exactos de un código QR ISO/IEC 18004 en Rust puro.
pub fn encode_qr_svg_geometry(
    payload: &str,
    border_modules: i32,
) -> Result<QrSvgGeometry, CryptoError> {
    let border = border_modules.clamp(1, 8);
    let qr = QrCode::encode_text(payload, QrCodeEcc::Medium)
        .map_err(|e| CryptoError::InvalidQrPairingUri(format!("error codificando QR: {e:?}")))?;
    let size = qr.size();
    let total = size + border * 2;

    let mut path_data = String::with_capacity((size as usize) * (size as usize) * 8);
    for y in 0..size {
        for x in 0..size {
            if qr.get_module(x, y) {
                let px = x + border;
                let py = y + border;
                path_data.push_str(&format!("M{px},{py}h1v1h-1z "));
            }
        }
    }

    Ok(QrSvgGeometry {
        view_box_size: total,
        path_d: path_data.trim_end().to_string(),
    })
}

/// Renderiza en Rust puro un código QR ISO/IEC 18004 en SVG vectorial nítido (cero dependencias JS/CDN).
pub fn render_qr_code_svg(payload: &str, border_modules: i32) -> Result<String, CryptoError> {
    let geom = encode_qr_svg_geometry(payload, border_modules)?;
    Ok(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {0} {0}\" shape-rendering=\"crispEdges\" role=\"img\" aria-label=\"Código QR de vinculación familiar post-cuántica\"><rect width=\"100%\" height=\"100%\" fill=\"#FFFFFF\" rx=\"2\"/><path d=\"{1}\" fill=\"#1E1916\"/></svg>",
        geom.view_box_size, geom.path_d
    ))
}

#[derive(Serialize, Deserialize)]
struct QrHandshakeInner {
    channel_id: String,
    sync_key_b64: String,
    /// `base64url(BLAKE3(secreto de revocación))`, el mismo valor que el móvil registra en el
    /// servidor. Con él el navegador comprueba que una revocación la ha hecho el móvil.
    revoke_token_hash_b64: String,
    device_label: String,
    mobile_verifying_key: HybridVerifyingKey,
    pairing_signature: HybridSignature,
}

fn pairing_transcript_bytes(
    method: PairingMethod,
    session_id: &str,
    pk_hash_b64: &str,
    channel_id: &str,
) -> Vec<u8> {
    let domain = method.transcript_domain();
    let mut out = Vec::with_capacity(
        domain.len() + session_id.len() + pk_hash_b64.len() + channel_id.len() + 2,
    );
    out.extend_from_slice(domain);
    out.extend_from_slice(session_id.as_bytes());
    out.push(b'|');
    out.extend_from_slice(pk_hash_b64.as_bytes());
    out.push(b'|');
    out.extend_from_slice(channel_id.as_bytes());
    out
}

/// Sesión efímera generada en RAM por el navegador (`wasm-web`) con par híbrido `X-Wing` (`1.216` B pubkey).
/// Al destruirse o cerrarse la sesión, `MailboxKeypair` limpia su semilla secreta con `zeroize`.
pub struct QrWebEphemeralSession {
    session_id: String,
    xwing_kp: MailboxKeypair,
    pk_hash_b64: String,
    pairing_secret: QrPairingSecret,
    method: PairingMethod,
}

/// Canal E2EE establecido en el navegador tras abrir una aprobación cifrada con el secreto del QR.
///
/// `mobile_verifying_key` es la clave con la que el móvil firmó el emparejamiento. Llega dentro de
/// la propia aprobación, así que no es lo que autentica la aprobación: eso lo hace el secreto del
/// QR. Quien reciba este valor puede guardarla para reconocer después al mismo móvil.
pub struct VerifiedWebSyncChannel {
    pub channel_id: String,
    pub sync_key: SyncChannelKey,
    /// `base64url(BLAKE3(secreto de revocación))`. Llega dentro de la aprobación cifrada, así que
    /// el servidor no puede cambiarlo. Ver [`verify_revoke_secret`].
    pub revoke_token_hash_b64: String,
    pub device_label: String,
    pub mobile_verifying_key: HybridVerifyingKey,
}

impl QrWebEphemeralSession {
    pub fn generate(session_id: String) -> Result<Self, CryptoError> {
        Ok(Self::from_parts(
            session_id,
            MailboxKeypair::generate()?,
            QrPairingSecret::generate()?,
            PairingMethod::Qr,
        ))
    }

    pub(crate) fn from_parts(
        session_id: String,
        xwing_kp: MailboxKeypair,
        pairing_secret: QrPairingSecret,
        method: PairingMethod,
    ) -> Self {
        let pk_hash_b64 = xwing_kp.public_key_fingerprint_b64();
        Self {
            session_id,
            xwing_kp,
            pk_hash_b64,
            pairing_secret,
            method,
        }
    }

    pub(crate) const fn pairing_secret(&self) -> &QrPairingSecret {
        &self.pairing_secret
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn public_key_bytes(&self) -> &[u8] {
        self.xwing_kp.public_key_bytes()
    }

    pub fn public_key_b64(&self) -> String {
        encode_base64url(self.xwing_kp.public_key_bytes())
    }

    pub fn public_key_hash_b64(&self) -> &str {
        &self.pk_hash_b64
    }

    /// Texto del QR. Contiene el secreto de emparejamiento: solo debe mostrarse en pantalla, nunca
    /// enviarse al relay.
    pub fn qr_uri(&self) -> String {
        build_qr_pairing_uri(&self.session_id, &self.pk_hash_b64, &self.pairing_secret)
    }

    /// Decapsula el sobre `X-Wing` enviado por el móvil, descifra la aprobación con la clave derivada
    /// del secreto del QR y verifica la firma híbrida `Ed25519 + ML-DSA-65` sobre
    /// `(session_id || pk_web_hash || channel_id)`.
    ///
    /// Una aprobación creada sin conocer el secreto del QR (por ejemplo, por el relay, que conoce
    /// `session_id` y `pk_web`) no se descifra y devuelve [`CryptoError::QrPairingSecretMismatch`].
    pub fn complete_handshake(
        &self,
        sealed_handshake: &[u8],
    ) -> Result<VerifiedWebSyncChannel, CryptoError> {
        let mut envelope = self
            .xwing_kp
            .open_item(&self.session_id, sealed_handshake)?;
        let magic = self.method.approval_magic();
        let header_len = magic.len() + XCHACHA20_NONCE_BYTES;
        if envelope.get(..magic.len()) != Some(magic.as_slice())
            || envelope.len() < header_len + AEAD_TAG_BYTES
        {
            envelope.zeroize();
            return Err(CryptoError::UnsupportedQrPairingVersion);
        }
        let (nonce, ct) = envelope[magic.len()..].split_at(XCHACHA20_NONCE_BYTES);
        let approval_key = self.pairing_secret.approval_key(self.method);
        let cipher = XChaCha20Poly1305::new(AeadKey::from_slice(approval_key.as_ref()));
        let opened = cipher.decrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: ct,
                aad: &approval_aad(self.method, &self.session_id, &self.pk_hash_b64),
            },
        );
        envelope.zeroize();
        let mut plain = opened.map_err(|_| CryptoError::QrPairingSecretMismatch)?;
        let parsed_res: Result<QrHandshakeInner, _> = serde_json::from_slice(&plain);
        plain.zeroize();

        let mut inner = parsed_res.map_err(|e| CryptoError::Serialization(e.to_string()))?;
        let transcript = pairing_transcript_bytes(
            self.method,
            &self.session_id,
            &self.pk_hash_b64,
            &inner.channel_id,
        );
        inner
            .mobile_verifying_key
            .verify(&transcript, &inner.pairing_signature)?;

        let sync_key = SyncChannelKey::from_base64url(&inner.sync_key_b64)?;
        inner.sync_key_b64.zeroize();

        Ok(VerifiedWebSyncChannel {
            channel_id: inner.channel_id,
            sync_key,
            revoke_token_hash_b64: inner.revoke_token_hash_b64,
            device_label: inner.device_label,
            mobile_verifying_key: inner.mobile_verifying_key,
        })
    }
}

/// Resultado generado en la app móvil (`tauri-app`) tras verificar biometría y `BLAKE3(pk_web) == h`.
pub struct MobileQrApprovalBundle {
    pub channel_id: String,
    pub sync_key: SyncChannelKey,
    pub revoke_secret_b64: zeroize::Zeroizing<String>,
    pub revoke_token_hash_b64: String,
    /// `base64url(BLAKE3(token de canal))`, para `sync_token_hash_b64` de la aprobación.
    pub sync_token_hash_b64: String,
    pub sealed_handshake: Vec<u8>,
    /// Token que el relay exige para aceptar la aprobación de un código escrito. `None` con el QR.
    pub relay_approval_token_b64: Option<zeroize::Zeroizing<String>>,
}

/// Comprueba que `fetched_pk_web` es una clave pública `X-Wing` válida y devuelve su `BLAKE3`.
pub(crate) fn parse_pairing_public_key(
    fetched_pk_web: &[u8],
) -> Result<[u8; BLAKE3_HASH_BYTES], CryptoError> {
    if fetched_pk_web.len() != XWING_PUBLIC_KEY_BYTES {
        return Err(CryptoError::InvalidLength {
            item: "qr_xwing_pk_web".to_string(),
            expected: XWING_PUBLIC_KEY_BYTES,
            actual: fetched_pk_web.len(),
        });
    }
    let _ = XWingEncapsulationKey::try_from(fetched_pk_web)
        .map_err(|_| CryptoError::InvalidXWingMaterial)?;
    Ok(blake3_256(fetched_pk_web))
}

/// Verifica en tiempo constante `BLAKE3(fetched_pk_web) == h`, genera `K_sync` (256 bits) y secreto de revocación,
/// firma el emparejamiento con `Ed25519 + ML-DSA-65`, cifra la aprobación con la clave derivada del
/// secreto del QR (`parsed_qr.pairing_secret`) y encapsula el resultado hacia `pk_web` usando `X-Wing`.
pub fn approve_qr_session_from_mobile(
    parsed_qr: &ParsedQrPairingUri,
    fetched_pk_web: &[u8],
    mobile_signing_kp: &HybridSigningKeypair,
    channel_id: &str,
    device_label: &str,
) -> Result<MobileQrApprovalBundle, CryptoError> {
    if fetched_pk_web.len() != XWING_PUBLIC_KEY_BYTES {
        return Err(CryptoError::InvalidLength {
            item: "qr_xwing_pk_web".to_string(),
            expected: XWING_PUBLIC_KEY_BYTES,
            actual: fetched_pk_web.len(),
        });
    }

    // Verificación anti-MITM en tiempo constante antes de encapsular
    let actual_hash = blake3::hash(fetched_pk_web);
    if actual_hash != blake3::Hash::from_bytes(parsed_qr.expected_pk_hash) {
        return Err(CryptoError::QrPublicKeyMitmDetected);
    }

    // Comprobar además que los bytes forman una clave de encapsulación X-Wing válida
    let _ = XWingEncapsulationKey::try_from(fetched_pk_web)
        .map_err(|_| CryptoError::InvalidXWingMaterial)?;

    let sync_key = SyncChannelKey::generate()?;
    let mut revoke_raw = [0_u8; 32];
    fill_random_bytes(&mut revoke_raw)?;
    let revoke_token_hash_b64 = encode_base64url(&blake3_256(&revoke_raw));
    let revoke_secret_b64 = zeroize::Zeroizing::new(encode_base64url(&revoke_raw));
    revoke_raw.zeroize();

    let method = parsed_qr.method;
    let transcript = pairing_transcript_bytes(
        method,
        &parsed_qr.session_id,
        &parsed_qr.pk_hash_b64,
        channel_id,
    );
    let pairing_signature = mobile_signing_kp.sign(&transcript);
    let mobile_verifying_key = mobile_signing_kp.verifying_key();

    let mut inner = QrHandshakeInner {
        channel_id: channel_id.to_string(),
        sync_key_b64: sync_key.to_base64url(),
        revoke_token_hash_b64: revoke_token_hash_b64.clone(),
        device_label: device_label.to_string(),
        mobile_verifying_key,
        pairing_signature,
    };
    let mut inner_bytes =
        serde_json::to_vec(&inner).map_err(|e| CryptoError::Serialization(e.to_string()))?;
    inner.sync_key_b64.zeroize();

    // Capa que autentica la aprobación: solo quien ha leído el QR conoce el secreto del que sale
    // la clave. El relay conoce `session_id` y `pk_web`, pero no puede producir este cifrado.
    let mut nonce = [0_u8; XCHACHA20_NONCE_BYTES];
    fill_random_bytes(&mut nonce)?;
    let approval_key = parsed_qr.pairing_secret.approval_key(method);
    let cipher = XChaCha20Poly1305::new(AeadKey::from_slice(approval_key.as_ref()));
    let encrypted = cipher.encrypt(
        XNonce::from_slice(&nonce),
        Payload {
            msg: &inner_bytes,
            aad: &approval_aad(method, &parsed_qr.session_id, &parsed_qr.pk_hash_b64),
        },
    );
    inner_bytes.zeroize();
    let ct = encrypted.map_err(|_| CryptoError::AeadAuthenticationFailed)?;

    let magic = method.approval_magic();
    let mut envelope = Vec::with_capacity(magic.len() + XCHACHA20_NONCE_BYTES + ct.len());
    envelope.extend_from_slice(magic);
    envelope.extend_from_slice(&nonce);
    envelope.extend_from_slice(&ct);

    let sealed_handshake = crate::verify_and_seal_for_mailbox(
        fetched_pk_web,
        &parsed_qr.pk_hash_b64,
        &parsed_qr.session_id,
        &envelope,
    )?;

    let sync_token_hash_b64 = sync_key.channel_token_hash_b64(channel_id);
    let relay_approval_token_b64 = match method {
        PairingMethod::Qr => None,
        PairingMethod::TypedCode => Some(zeroize::Zeroizing::new(encode_base64url(
            parsed_qr.pairing_secret.relay_approval_token().as_ref(),
        ))),
    };

    Ok(MobileQrApprovalBundle {
        channel_id: channel_id.to_string(),
        sync_key,
        revoke_secret_b64,
        revoke_token_hash_b64,
        sync_token_hash_b64,
        sealed_handshake,
        relay_approval_token_b64,
    })
}

/// Verifica en tiempo constante un `X-Revoke-Secret` recibido contra el `revoke_token_hash_b64` registrado.
pub fn verify_revoke_secret(revoke_secret_b64: &str, expected_hash_b64: &str) -> bool {
    secret_matches_blake3_hash(revoke_secret_b64, expected_hash_b64)
}

/// Verifica en tiempo constante un `X-Sync-Token` recibido contra el `sync_token_hash_b64`
/// registrado al aprobar la vinculación.
pub fn verify_sync_channel_token(token_b64: &str, expected_hash_b64: &str) -> bool {
    secret_matches_blake3_hash(token_b64, expected_hash_b64)
}

/// Verifica en tiempo constante el token con el que el móvil aprueba un código escrito contra el
/// hash que registró el navegador.
pub fn verify_typed_code_approval_token(token_b64: &str, expected_hash_b64: &str) -> bool {
    secret_matches_blake3_hash(token_b64, expected_hash_b64)
}

/// `true` si `BLAKE3(secret)` coincide con el hash esperado. La comparación de `blake3::Hash`
/// es en tiempo constante.
fn secret_matches_blake3_hash(secret_b64: &str, expected_hash_b64: &str) -> bool {
    let Ok(mut raw_secret) = decode_base64url(secret_b64) else {
        return false;
    };
    let Ok(expected_raw) = decode_base64url(expected_hash_b64) else {
        raw_secret.zeroize();
        return false;
    };
    if expected_raw.len() != BLAKE3_HASH_BYTES {
        raw_secret.zeroize();
        return false;
    }
    let mut exp_arr = [0_u8; BLAKE3_HASH_BYTES];
    exp_arr.copy_from_slice(&expected_raw);
    let actual = blake3::hash(&raw_secret);
    raw_secret.zeroize();
    actual == blake3::Hash::from_bytes(exp_arr)
}

/// Extremo del canal de sincronización que crea un delta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncSender {
    Mobile,
    Web,
}

impl SyncSender {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mobile => "mobile",
            Self::Web => "web",
        }
    }

    /// El otro extremo del canal.
    pub const fn peer(self) -> Self {
        match self {
            Self::Mobile => Self::Web,
            Self::Web => Self::Mobile,
        }
    }
}

fn sync_delta_aad(channel_id: &str, sender: SyncSender) -> String {
    format!("cocinametu-sync-v2:{channel_id}:{}", sender.as_str())
}

/// Snapshot o delta diferencial de recetas sincronizado entre móvil y navegador vinculado (`SPEC.md` §10).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncDeltaPayloadV1 {
    pub sender: SyncSender,
    /// Contador del emisor en este canal: crece de uno en uno a partir de 1.
    pub sequence: u64,
    pub exported_at_unix: i64,
    pub upserted_recipes: Vec<SharedRecipeBundle>,
    pub deleted_recipe_ids: Vec<String>,
}

/// Comprime (`zstd`), añade huella `BLAKE3` y cifra un delta diferencial con `K_sync` (`XChaCha20-Poly1305`),
/// produciendo un blob opaco `nonce_24 || ciphertext || tag_16` ilegible para el relay. Los datos
/// autenticados incluyen el canal y el emisor.
pub fn seal_sync_delta(
    channel_id: &str,
    key: &SyncChannelKey,
    delta: &SyncDeltaPayloadV1,
) -> Result<Vec<u8>, CryptoError> {
    let mut plain =
        serde_json::to_vec(delta).map_err(|e| CryptoError::Serialization(e.to_string()))?;
    let digest = blake3_256(&plain);
    let compressed = compress_zstd(&plain)?;
    plain.zeroize();

    let mut inner =
        Vec::with_capacity(SYNC_INNER_MAGIC.len() + BLAKE3_HASH_BYTES + compressed.len());
    inner.extend_from_slice(SYNC_INNER_MAGIC);
    inner.extend_from_slice(&digest);
    inner.extend_from_slice(&compressed);

    let mut nonce = [0_u8; XCHACHA20_NONCE_BYTES];
    fill_random_bytes(&mut nonce)?;
    let aad = sync_delta_aad(channel_id, delta.sender);

    let cipher = XChaCha20Poly1305::new(AeadKey::from_slice(key.as_bytes()));
    let ct = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: &inner,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| CryptoError::AeadAuthenticationFailed)?;
    inner.zeroize();

    let mut out = Vec::with_capacity(XCHACHA20_NONCE_BYTES + ct.len());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Descifra y valida un delta diferencial `SyncDeltaPayloadV1` creado por `sender`.
///
/// No comprueba el contador: los receptores usan [`accept_sync_delta`].
pub fn open_sync_delta(
    channel_id: &str,
    key: &SyncChannelKey,
    sender: SyncSender,
    opaque_blob: &[u8],
) -> Result<SyncDeltaPayloadV1, CryptoError> {
    let min_len = XCHACHA20_NONCE_BYTES + 16 + SYNC_INNER_MAGIC.len() + BLAKE3_HASH_BYTES;
    if opaque_blob.len() < min_len {
        return Err(CryptoError::InvalidLength {
            item: "opaque_sync_delta".to_string(),
            expected: min_len,
            actual: opaque_blob.len(),
        });
    }

    let (nonce, ct) = opaque_blob.split_at(XCHACHA20_NONCE_BYTES);
    let aad = sync_delta_aad(channel_id, sender);
    let cipher = XChaCha20Poly1305::new(AeadKey::from_slice(key.as_bytes()));
    let mut inner = cipher
        .decrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: ct,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| CryptoError::AeadAuthenticationFailed)?;

    if inner.get(..8) != Some(SYNC_INNER_MAGIC.as_slice()) {
        inner.zeroize();
        return Err(CryptoError::AeadAuthenticationFailed);
    }

    let mut exp_hash = [0_u8; BLAKE3_HASH_BYTES];
    exp_hash.copy_from_slice(&inner[8..40]);
    let compressed = &inner[40..];

    let mut plain = decompress_zstd_bounded(compressed, MAX_DECOMPRESSED_SHARE_BYTES)?;
    inner.zeroize();

    if blake3::hash(&plain) != blake3::Hash::from_bytes(exp_hash) {
        plain.zeroize();
        return Err(CryptoError::IntegrityHashMismatch);
    }

    let delta: SyncDeltaPayloadV1 =
        serde_json::from_slice(&plain).map_err(|e| CryptoError::Serialization(e.to_string()))?;
    plain.zeroize();

    if delta.sender != sender {
        return Err(CryptoError::AeadAuthenticationFailed);
    }

    for entry in &delta.upserted_recipes {
        entry
            .recipe
            .validate()
            .map_err(|e| CryptoError::Serialization(e.to_string()))?;
    }

    Ok(delta)
}

/// Delta que ha superado las comprobaciones del receptor.
#[derive(Debug, Clone, PartialEq)]
pub struct AcceptedSyncDelta {
    pub payload: SyncDeltaPayloadV1,
    /// Deltas del emisor que faltan entre el último aceptado y este; 0 si es consecutivo.
    pub skipped: u64,
}

/// Abre un delta del otro extremo del canal y aplica las comprobaciones de orden.
///
/// Rechaza los deltas creados por el propio receptor y los que no tienen un contador mayor que
/// `last_accepted`. Solo si acepta el delta actualiza `last_accepted`.
pub fn accept_sync_delta(
    channel_id: &str,
    key: &SyncChannelKey,
    receiver: SyncSender,
    last_accepted: &mut u64,
    opaque_blob: &[u8],
) -> Result<AcceptedSyncDelta, CryptoError> {
    let payload = match open_sync_delta(channel_id, key, receiver.peer(), opaque_blob) {
        Ok(payload) => payload,
        Err(CryptoError::AeadAuthenticationFailed)
            if open_sync_delta(channel_id, key, receiver, opaque_blob).is_ok() =>
        {
            return Err(CryptoError::SyncDeltaOwnSender);
        }
        Err(e) => return Err(e),
    };
    if payload.sequence <= *last_accepted {
        return Err(CryptoError::SyncDeltaReplayed {
            counter: payload.sequence,
            last_accepted: *last_accepted,
        });
    }
    let skipped = payload.sequence - *last_accepted - 1;
    *last_accepted = payload.sequence;
    Ok(AcceptedSyncDelta { payload, skipped })
}

#[cfg(test)]
mod sync_delta_tests {
    use super::*;

    fn delta(sender: SyncSender, sequence: u64) -> SyncDeltaPayloadV1 {
        SyncDeltaPayloadV1 {
            sender,
            sequence,
            exported_at_unix: 1,
            upserted_recipes: Vec::new(),
            deleted_recipe_ids: vec!["r-1".to_string()],
        }
    }

    fn seal(key: &SyncChannelKey, sender: SyncSender, sequence: u64) -> Vec<u8> {
        seal_sync_delta("ch", key, &delta(sender, sequence)).expect("sellar")
    }

    #[test]
    fn sync_delta_aad_binds_sender() {
        let key = SyncChannelKey::generate().expect("clave");
        let blob = seal(&key, SyncSender::Mobile, 1);
        assert_eq!(
            open_sync_delta("ch", &key, SyncSender::Web, &blob),
            Err(CryptoError::AeadAuthenticationFailed)
        );
        assert!(open_sync_delta("ch", &key, SyncSender::Mobile, &blob).is_ok());
    }

    #[test]
    fn sync_delta_rejects_replay_reorder_own_and_other_channel() {
        let key = SyncChannelKey::generate().expect("clave");
        for receiver in [SyncSender::Web, SyncSender::Mobile] {
            let first = seal(&key, receiver.peer(), 1);
            let second = seal(&key, receiver.peer(), 2);
            let mut last = 0;

            let accepted = accept_sync_delta("ch", &key, receiver, &mut last, &second)
                .expect("aceptar el segundo");
            assert_eq!(accepted.skipped, 1);
            for old in [&second, &first] {
                assert!(matches!(
                    accept_sync_delta("ch", &key, receiver, &mut last, old),
                    Err(CryptoError::SyncDeltaReplayed { .. })
                ));
            }

            let own = seal(&key, receiver, 3);
            assert_eq!(
                accept_sync_delta("ch", &key, receiver, &mut last, &own),
                Err(CryptoError::SyncDeltaOwnSender)
            );

            let next = seal(&key, receiver.peer(), 3);
            assert_eq!(
                accept_sync_delta("otro", &key, receiver, &mut last, &next),
                Err(CryptoError::AeadAuthenticationFailed)
            );
            assert_eq!(last, 2, "un delta rechazado no cambia el contador");
            let accepted = accept_sync_delta("ch", &key, receiver, &mut last, &next)
                .expect("aceptar el consecutivo");
            assert_eq!(accepted.skipped, 0);
        }
    }
}
