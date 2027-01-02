#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

pub mod qr_pairing;
pub mod sharing;
pub mod space_wire;
pub mod spaces;
pub mod typed_code;
pub mod zstd_codec;

use argon2::{Algorithm, Argon2, Params, Version};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chacha20poly1305::aead::{Aead, KeyInit as AeadKeyInit, Payload};
use chacha20poly1305::{Key as AeadKey, XChaCha20Poly1305, XNonce};
use ed25519_dalek::{
    Signature as Ed25519Signature, Signer as _, SigningKey as Ed25519SigningKey, Verifier as _,
    VerifyingKey as Ed25519VerifyingKey,
};
use ml_dsa::{
    EncodedSignature as MlDsaEncodedSig, EncodedVerifyingKey as MlDsaEncodedVk,
    Keypair as MlDsaKeypair, MlDsa65, Signature as MlDsaSignature, SigningKey as MlDsaSigningKey,
    VerifyingKey as MlDsaVerifyingKey,
};
use recetario_domain::RecipeDocV1;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use x_wing::kem::{Decapsulate, Decapsulator, Encapsulate, KeyExport};
use x_wing::{
    Ciphertext as XWingCiphertext, DecapsulationKey as XWingDecapsulationKey,
    EncapsulationKey as XWingEncapsulationKey,
};
use zeroize::{Zeroize, ZeroizeOnDrop};

pub use qr_pairing::{
    accept_sync_delta, approve_qr_session_from_mobile, build_qr_pairing_uri,
    encode_qr_svg_geometry, open_sync_delta, parse_qr_pairing_uri, render_qr_code_svg,
    seal_sync_delta, verify_revoke_secret, verify_sync_channel_token,
    verify_typed_code_approval_token, AcceptedSyncDelta, MobileQrApprovalBundle, PairingMethod,
    ParsedQrPairingUri, QrPairingSecret, QrSvgGeometry, QrWebEphemeralSession, SyncChannelKey,
    SyncDeltaPayloadV1, SyncSender, VerifiedWebSyncChannel, QR_PAIRING_SECRET_BYTES,
    QR_PAIRING_URI_PREFIX,
};
pub use recetario_domain::{ShareBundleV1, SharedRecipeEntry, SHARE_BUNDLE_VERSION_V1};
pub use sharing::{
    cover_bytes_from_data_url, cover_data_url_from_bytes, cover_image_mime_type,
    decode_offline_recipe_qr, encode_offline_recipe_qr, export_cocina_bundle, import_cocina_bundle,
    is_cocina_bundle_encrypted, open_share_bundle_v1, parse_share_link, seal_share_bundle_v1,
    OfflineQrEncoded, ParsedShareLink, SealedShareBundleV1, SharedPackView, SharedRecipeView,
    COCINA_ENCRYPTED_MAGIC, COCINA_MIME_TYPE, COCINA_PLAIN_MAGIC, MAX_OFFLINE_QR_BYTES,
    OFFLINE_QR_PREFIX,
};
pub use typed_code::{
    generate_typed_code_session_id, is_typed_code_session_id, TypedCodeWebSession,
    TypedCodeWebSetup, TypedPairingCode, TYPED_CODE_CHARS, TYPED_CODE_SESSION_CHARS,
};
pub use zstd_codec::{
    compress_zstd, compress_zstd_pure_rust, compress_zstd_with_level, decompress_zstd_bounded,
    encode_rfc8878_raw_frame, DEFAULT_ZSTD_LEVEL, MAX_DECOMPRESSED_COCINA_BYTES,
    MAX_DECOMPRESSED_SHARE_BYTES, OFFLINE_QR_ZSTD_LEVEL,
};

/// Tamaños canónicos de primitivas criptográficas post-cuánticas y simétricas.
pub const SYMMETRIC_KEY_BYTES: usize = 32;
pub const XCHACHA20_NONCE_BYTES: usize = 24;
pub const BLAKE3_HASH_BYTES: usize = 32;
pub const XWING_PUBLIC_KEY_BYTES: usize = x_wing::ENCAPSULATION_KEY_SIZE; // 1.216 bytes
pub const XWING_SECRET_SEED_BYTES: usize = x_wing::DECAPSULATION_KEY_SIZE; // 32 bytes
pub const XWING_CIPHERTEXT_BYTES: usize = x_wing::CIPHERTEXT_SIZE; // 1.120 bytes
pub const ED25519_PUBLIC_KEY_BYTES: usize = 32;
pub const ED25519_SIGNATURE_BYTES: usize = 64;
pub const MLDSA65_PUBLIC_KEY_BYTES: usize = 1_952;
pub const MLDSA65_SIGNATURE_BYTES: usize = 3_309;

const SHARE_AAD: &[u8] = b"cocinametu-share-v1";
const SHARE_INNER_MAGIC: &[u8; 8] = b"CMTSHR01";
const HYBRID_SIG_DOMAIN: &[u8] = b"cocinametu-hybrid-pqt-sig-v1\0";
const BACKUP_MAGIC: &[u8; 8] = b"CMTBAK01";
const BACKUP_HEADER_BYTES: usize = 8 + 4 + 4 + 4 + 16 + XCHACHA20_NONCE_BYTES; // 60 bytes

/// Errores tipados y serializables del motor criptográfico E2EE híbrido post-cuántico.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum CryptoError {
    #[error("fallo obteniendo entropía segura del sistema/navegador: {0}")]
    Entropy(String),

    #[error("formato Base64URL o fragmento de clave inválido: {0}")]
    InvalidBase64Url(String),

    #[error("longitud inválida para '{item}': se esperaban {expected} bytes, recibidos {actual}")]
    InvalidLength {
        item: String,
        expected: usize,
        actual: usize,
    },

    #[error("autenticación AEAD XChaCha20-Poly1305 fallida: clave incorrecta o datos manipulados")]
    AeadAuthenticationFailed,

    #[error("verificación de integridad BLAKE3 fallida tras descifrar")]
    IntegrityHashMismatch,

    #[error("¡ALERTA MITM! el hash BLAKE3 de la clave pública del buzón no coincide con el #fragment del enlace")]
    MailboxPublicKeyMitmDetected,

    #[error("¡ALERTA MITM EN QR! el hash BLAKE3 de pk_web devuelto por el relay no coincide con el QR escaneado")]
    QrPublicKeyMitmDetected,

    #[error("URI de emparejamiento QR inválida: {0}")]
    InvalidQrPairingUri(String),

    #[error("el código de emparejamiento tiene {expected} caracteres y se han escrito {actual}")]
    TypedCodeInvalidLength { expected: usize, actual: usize },

    #[error("el código de emparejamiento no usa el carácter '{character}'")]
    TypedCodeInvalidCharacter { character: char },

    #[error("la aprobación recibida no se ha creado a partir de este código QR")]
    QrPairingSecretMismatch,

    #[error("aprobación de código QR de una versión anterior del protocolo; hay que actualizar la aplicación")]
    UnsupportedQrPairingVersion,

    #[error("clave pública o ciphertext post-cuántico X-Wing inválido")]
    InvalidXWingMaterial,

    #[error("clave pública o firma híbrida PQ/T (Ed25519 + ML-DSA-65) inválida")]
    InvalidHybridSignature,

    #[error("error de compresión Zstandard: {0}")]
    Compression(String),

    #[error("error de descompresión Zstandard: {0}")]
    Decompression(String),

    #[error("tamaño descomprimido excede el límite de seguridad ({max_bytes} bytes)")]
    DecompressionLimitExceeded { max_bytes: usize },

    #[error("error en derivación de clave Argon2id: {0}")]
    KeyDerivation(String),

    #[error("cabecera de archivo de backup cifrado inválida o versión no soportada")]
    InvalidBackupHeader,

    #[error("archivo creado con parámetros de contraseña que esta versión no admite (memoria {m_cost_kib} KiB, {t_cost_iterations} iteraciones, {p_cost_lanes} hilos)")]
    UnsupportedBackupParams {
        m_cost_kib: u32,
        t_cost_iterations: u32,
        p_cost_lanes: u32,
    },

    #[error("cabecera de archivo .cocina inválida o versión no reconocida")]
    InvalidCocinaHeader,

    #[error("las recetas y sus fotos ({actual} bytes) no caben en un archivo .cocina ({max_bytes} bytes)")]
    CocinaFileTooLarge { actual: usize, max_bytes: usize },

    #[error("este archivo .cocina está cifrado y requiere contraseña para abrirse")]
    CocinaPassphraseRequired,

    #[error("la receta comprimida ({actual} bytes) supera el límite de QR offline ({max_bytes} bytes); usa un archivo .cocina")]
    OfflineQrTooLarge { actual: usize, max_bytes: usize },

    #[error("payload de código QR offline COCINA1: inválido: {0}")]
    InvalidOfflineQrPayload(String),

    #[error("foto de portada no válida para compartir: {0}")]
    InvalidCoverImage(String),

    #[error("error de serialización JSON del paquete cifrado: {0}")]
    Serialization(String),

    #[error("el delta de sincronización lo ha creado este mismo dispositivo")]
    SyncDeltaOwnSender,

    #[error("delta de sincronización repetido o anterior: contador {counter}, ya aceptado {last_accepted}")]
    SyncDeltaReplayed { counter: u64, last_accepted: u64 },
}

pub fn fill_random_bytes(buf: &mut [u8]) -> Result<(), CryptoError> {
    getrandom::fill(buf).map_err(|e| CryptoError::Entropy(e.to_string()))
}

/// Codifica bytes en `base64url` sin relleno (`=`), apto para fragmentos `#key` y `#pk_hash`.
pub fn encode_base64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Decodifica una cadena `base64url` (ignorando un prefijo opcional `'#'`).
pub fn decode_base64url(fragment: &str) -> Result<Vec<u8>, CryptoError> {
    let trimmed = fragment.trim().trim_start_matches('#');
    URL_SAFE_NO_PAD
        .decode(trimmed)
        .map_err(|e| CryptoError::InvalidBase64Url(e.to_string()))
}

/// Hash `BLAKE3` de 256 bits (`32` bytes).
pub fn blake3_256(data: &[u8]) -> [u8; BLAKE3_HASH_BYTES] {
    *blake3::hash(data).as_bytes()
}

// ============================================================================
// 1. COMPARTICIÓN DIRECTA POR ENLACE (#key: zstd + BLAKE3 + XChaCha20-Poly1305)
// ============================================================================

/// Clave simétrica efímera de 256 bits para enlaces `#key` (limpiada automáticamente en memoria al salir de ámbito).
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct ShareSymmetricKey([u8; SYMMETRIC_KEY_BYTES]);

impl ShareSymmetricKey {
    pub fn generate() -> Result<Self, CryptoError> {
        let mut bytes = [0_u8; SYMMETRIC_KEY_BYTES];
        fill_random_bytes(&mut bytes)?;
        Ok(Self(bytes))
    }

    pub const fn from_bytes(bytes: [u8; SYMMETRIC_KEY_BYTES]) -> Self {
        Self(bytes)
    }

    pub fn from_base64url(fragment: &str) -> Result<Self, CryptoError> {
        let mut raw = decode_base64url(fragment)?;
        if raw.len() != SYMMETRIC_KEY_BYTES {
            let actual = raw.len();
            raw.zeroize();
            return Err(CryptoError::InvalidLength {
                item: "share_key".to_string(),
                expected: SYMMETRIC_KEY_BYTES,
                actual,
            });
        }
        let mut key = [0_u8; SYMMETRIC_KEY_BYTES];
        key.copy_from_slice(&raw);
        raw.zeroize();
        Ok(Self(key))
    }

    pub fn to_base64url(&self) -> String {
        encode_base64url(&self.0)
    }

    pub const fn as_bytes(&self) -> &[u8; SYMMETRIC_KEY_BYTES] {
        &self.0
    }
}

/// Paquete estructurado para compartir una receta junto a una foto de portada WebP opcional.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SharedRecipeBundle {
    pub recipe: RecipeDocV1,
    pub cover_webp: Option<Vec<u8>>,
}

/// Comprime (`zstd`), añade huella `BLAKE3` interna y cifra con `XChaCha20-Poly1305` (256 bits).
///
/// El blob devuelto tiene formato `nonce_aleatorio (24B) || ciphertext || poly1305_tag (16B)` sin
/// cabeceras mágicas en texto claro, por lo que para un servidor ciego es matemáticamente indistinguible
/// de ruido uniforme aleatorio (`SPEC.md` §6.4 y §9).
pub fn seal_direct_share(plaintext: &[u8]) -> Result<(Vec<u8>, ShareSymmetricKey), CryptoError> {
    let key = ShareSymmetricKey::generate()?;
    let blob = seal_direct_share_with_key(plaintext, &key)?;
    Ok((blob, key))
}

/// Variante determinista en clave cuando el llamador ya generó una `ShareSymmetricKey`.
pub fn seal_direct_share_with_key(
    plaintext: &[u8],
    key: &ShareSymmetricKey,
) -> Result<Vec<u8>, CryptoError> {
    let digest = blake3_256(plaintext);
    let compressed = compress_zstd(plaintext)?;

    let mut inner =
        Vec::with_capacity(SHARE_INNER_MAGIC.len() + BLAKE3_HASH_BYTES + compressed.len());
    inner.extend_from_slice(SHARE_INNER_MAGIC);
    inner.extend_from_slice(&digest);
    inner.extend_from_slice(&compressed);

    let mut nonce_bytes = [0_u8; XCHACHA20_NONCE_BYTES];
    fill_random_bytes(&mut nonce_bytes)?;

    let cipher = XChaCha20Poly1305::new(AeadKey::from_slice(key.as_bytes()));
    let ciphertext = cipher
        .encrypt(
            XNonce::from_slice(&nonce_bytes),
            Payload {
                msg: &inner,
                aad: SHARE_AAD,
            },
        )
        .map_err(|_| CryptoError::AeadAuthenticationFailed)?;
    inner.zeroize();

    let mut opaque_blob = Vec::with_capacity(XCHACHA20_NONCE_BYTES + ciphertext.len());
    opaque_blob.extend_from_slice(&nonce_bytes);
    opaque_blob.extend_from_slice(&ciphertext);
    Ok(opaque_blob)
}

/// Descifra un blob opaco de compartición usando la clave del `#fragment`, descomprime (`zstd`) y verifica `BLAKE3`.
pub fn open_direct_share(
    opaque_blob: &[u8],
    key: &ShareSymmetricKey,
) -> Result<Vec<u8>, CryptoError> {
    if opaque_blob.len() < XCHACHA20_NONCE_BYTES + 16 + SHARE_INNER_MAGIC.len() + BLAKE3_HASH_BYTES
    {
        return Err(CryptoError::InvalidLength {
            item: "opaque_share_blob".to_string(),
            expected: XCHACHA20_NONCE_BYTES + 16 + 40,
            actual: opaque_blob.len(),
        });
    }

    let (nonce_bytes, ciphertext) = opaque_blob.split_at(XCHACHA20_NONCE_BYTES);
    let cipher = XChaCha20Poly1305::new(AeadKey::from_slice(key.as_bytes()));
    let mut inner = cipher
        .decrypt(
            XNonce::from_slice(nonce_bytes),
            Payload {
                msg: ciphertext,
                aad: SHARE_AAD,
            },
        )
        .map_err(|_| CryptoError::AeadAuthenticationFailed)?;

    if inner.get(..8) != Some(SHARE_INNER_MAGIC.as_slice()) {
        inner.zeroize();
        return Err(CryptoError::AeadAuthenticationFailed);
    }

    let mut expected_hash = [0_u8; BLAKE3_HASH_BYTES];
    expected_hash.copy_from_slice(&inner[8..40]);
    let compressed = &inner[40..];

    let plaintext = decompress_zstd_bounded(compressed, MAX_DECOMPRESSED_SHARE_BYTES)?;
    inner.zeroize();

    let actual_hash = blake3::hash(&plaintext);
    if actual_hash != blake3::Hash::from_bytes(expected_hash) {
        return Err(CryptoError::IntegrityHashMismatch);
    }

    Ok(plaintext)
}

/// Empaqueta y cifra un `SharedRecipeBundle` devolviendo `(blob_opaco, fragmento_base64url)`.
pub fn seal_recipe_bundle(bundle: &SharedRecipeBundle) -> Result<(Vec<u8>, String), CryptoError> {
    let mut json_bytes =
        serde_json::to_vec(bundle).map_err(|e| CryptoError::Serialization(e.to_string()))?;
    let (blob, key) = seal_direct_share(&json_bytes)?;
    json_bytes.zeroize();
    Ok((blob, key.to_base64url()))
}

/// Descifra y valida un `SharedRecipeBundle` a partir del blob opaco y el fragmento `#key`.
pub fn open_recipe_bundle(
    opaque_blob: &[u8],
    key_fragment_b64: &str,
) -> Result<SharedRecipeBundle, CryptoError> {
    let key = ShareSymmetricKey::from_base64url(key_fragment_b64)?;
    let mut plain = open_direct_share(opaque_blob, &key)?;
    let bundle: SharedRecipeBundle =
        serde_json::from_slice(&plain).map_err(|e| CryptoError::Serialization(e.to_string()))?;
    plain.zeroize();
    bundle
        .recipe
        .validate()
        .map_err(|e| CryptoError::Serialization(e.to_string()))?;
    Ok(bundle)
}

/// Construye el enlace completo `https://.../s/{share_id}#{base64url(K)}` (la clave queda tras `#` y no viaja por HTTP).
pub fn build_share_link(base_origin: &str, share_id: &str, key: &ShareSymmetricKey) -> String {
    let origin = base_origin.trim_end_matches('/');
    format!("{origin}/s/{share_id}#{}", key.to_base64url())
}

// ============================================================================
// 2. BUZÓN FAMILIAR COLABORATIVO POST-CUÁNTICO (X-Wing: X25519 + ML-KEM-768)
// ============================================================================

/// Par de claves híbrido post-cuántico `X-Wing` (`X25519` + `ML-KEM-768` FIPS 203) para un Buzón Colaborativo.
/// La semilla privada de 32 bytes se limpia con `zeroize` automáticamente al liberarse.
pub struct MailboxKeypair {
    decapsulation_key: XWingDecapsulationKey,
    public_key_bytes: Vec<u8>, // 1.216 bytes
}

impl MailboxKeypair {
    /// Genera un nuevo buzón post-cuántico `X-Wing` con entropía del sistema/navegador.
    pub fn generate() -> Result<Self, CryptoError> {
        let mut seed = [0_u8; XWING_SECRET_SEED_BYTES];
        fill_random_bytes(&mut seed)?;
        let kp = Self::from_secret_seed(seed);
        seed.zeroize();
        Ok(kp)
    }

    /// Reconstruye determinísticamente el par `X-Wing` desde su semilla secreta de 32 bytes (guardada en Keychain/Keystore).
    pub fn from_secret_seed(mut seed: [u8; XWING_SECRET_SEED_BYTES]) -> Self {
        let dk = XWingDecapsulationKey::from(seed);
        seed.zeroize();
        let pk_bytes = dk.encapsulation_key().to_bytes().to_vec();
        Self {
            decapsulation_key: dk,
            public_key_bytes: pk_bytes,
        }
    }

    /// Exporta la semilla privada de 32 bytes envuelta en un contenedor `Zeroizing`.
    pub fn export_secret_seed(&self) -> zeroize::Zeroizing<[u8; XWING_SECRET_SEED_BYTES]> {
        zeroize::Zeroizing::new(*self.decapsulation_key.as_bytes())
    }

    /// Clave pública `X-Wing` (`1.216` bytes) para registrar en el relay (`POST /v1/mailbox`).
    pub fn public_key_bytes(&self) -> &[u8] {
        &self.public_key_bytes
    }

    /// Huella `BLAKE3` de 256 bits en `base64url` para incluir en el `#fragment` del enlace de invitación corto.
    pub fn public_key_fingerprint_b64(&self) -> String {
        encode_base64url(&blake3_256(&self.public_key_bytes))
    }

    /// Genera el enlace corto verificable `https://.../m/{box_id}#{base64url(blake3_256(pubkey))}`.
    pub fn build_invite_link(&self, base_origin: &str, box_id: &str) -> String {
        let origin = base_origin.trim_end_matches('/');
        format!("{origin}/m/{box_id}#{}", self.public_key_fingerprint_b64())
    }

    /// Descifra un sobre depositado en este buzón (`kem_ct (1120B) || nonce (24B) || aead_ct`).
    pub fn open_item(&self, box_id: &str, sealed_envelope: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let min_len = XWING_CIPHERTEXT_BYTES + XCHACHA20_NONCE_BYTES + 16 + BLAKE3_HASH_BYTES;
        if sealed_envelope.len() < min_len {
            return Err(CryptoError::InvalidLength {
                item: "xwing_mailbox_envelope".to_string(),
                expected: min_len,
                actual: sealed_envelope.len(),
            });
        }

        let (kem_ct_slice, rest) = sealed_envelope.split_at(XWING_CIPHERTEXT_BYTES);
        let (nonce_slice, aead_ct) = rest.split_at(XCHACHA20_NONCE_BYTES);

        let kem_ct = XWingCiphertext::try_from(kem_ct_slice)
            .map_err(|_| CryptoError::InvalidXWingMaterial)?;
        let mut shared_secret = self.decapsulation_key.decapsulate(&kem_ct);

        let mut derived_aead_key =
            blake3::derive_key("cocinametu-xwing-mailbox-aead-v1", shared_secret.as_slice());
        shared_secret.zeroize();

        let cipher = XChaCha20Poly1305::new(AeadKey::from_slice(&derived_aead_key));
        derived_aead_key.zeroize();

        let mut inner = cipher
            .decrypt(
                XNonce::from_slice(nonce_slice),
                Payload {
                    msg: aead_ct,
                    aad: box_id.as_bytes(),
                },
            )
            .map_err(|_| CryptoError::AeadAuthenticationFailed)?;

        if inner.len() < BLAKE3_HASH_BYTES {
            inner.zeroize();
            return Err(CryptoError::IntegrityHashMismatch);
        }

        let mut expected_hash = [0_u8; BLAKE3_HASH_BYTES];
        expected_hash.copy_from_slice(&inner[..BLAKE3_HASH_BYTES]);
        let compressed = &inner[BLAKE3_HASH_BYTES..];

        let plaintext = decompress_zstd_bounded(compressed, MAX_DECOMPRESSED_SHARE_BYTES)?;
        inner.zeroize();

        if blake3::hash(&plaintext) != blake3::Hash::from_bytes(expected_hash) {
            return Err(CryptoError::IntegrityHashMismatch);
        }

        Ok(plaintext)
    }
}

/// Verifica en tiempo constante que la clave pública `X-Wing` (`1.216` bytes) descargada del relay
/// coincida exactamente con el `#pk_hash` (`BLAKE3`) del enlace de invitación, y solo entonces encapsula
/// una clave efímera post-cuántica y cifra el envío con `XChaCha20-Poly1305` vinculado a `box_id`.
pub fn verify_and_seal_for_mailbox(
    fetched_pubkey_bytes: &[u8],
    expected_pk_hash_fragment_b64: &str,
    box_id: &str,
    plaintext: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    if fetched_pubkey_bytes.len() != XWING_PUBLIC_KEY_BYTES {
        return Err(CryptoError::InvalidLength {
            item: "xwing_public_key".to_string(),
            expected: XWING_PUBLIC_KEY_BYTES,
            actual: fetched_pubkey_bytes.len(),
        });
    }

    let expected_vec = decode_base64url(expected_pk_hash_fragment_b64)?;
    if expected_vec.len() != BLAKE3_HASH_BYTES {
        return Err(CryptoError::InvalidLength {
            item: "mailbox_pk_hash_fragment".to_string(),
            expected: BLAKE3_HASH_BYTES,
            actual: expected_vec.len(),
        });
    }
    let mut expected_arr = [0_u8; BLAKE3_HASH_BYTES];
    expected_arr.copy_from_slice(&expected_vec);

    // Comparación en tiempo constante proporcionada por `blake3::Hash`
    let actual_hash = blake3::hash(fetched_pubkey_bytes);
    if actual_hash != blake3::Hash::from_bytes(expected_arr) {
        return Err(CryptoError::MailboxPublicKeyMitmDetected);
    }

    let ek = XWingEncapsulationKey::try_from(fetched_pubkey_bytes)
        .map_err(|_| CryptoError::InvalidXWingMaterial)?;

    let (kem_ct, mut shared_secret) = ek.encapsulate();
    let mut derived_aead_key =
        blake3::derive_key("cocinametu-xwing-mailbox-aead-v1", shared_secret.as_slice());
    shared_secret.zeroize();

    let digest = blake3_256(plaintext);
    let compressed = compress_zstd(plaintext)?;
    let mut inner = Vec::with_capacity(BLAKE3_HASH_BYTES + compressed.len());
    inner.extend_from_slice(&digest);
    inner.extend_from_slice(&compressed);

    let mut nonce_bytes = [0_u8; XCHACHA20_NONCE_BYTES];
    fill_random_bytes(&mut nonce_bytes)?;

    let cipher = XChaCha20Poly1305::new(AeadKey::from_slice(&derived_aead_key));
    derived_aead_key.zeroize();

    let aead_ct = cipher
        .encrypt(
            XNonce::from_slice(&nonce_bytes),
            Payload {
                msg: &inner,
                aad: box_id.as_bytes(),
            },
        )
        .map_err(|_| CryptoError::AeadAuthenticationFailed)?;
    inner.zeroize();

    let mut envelope =
        Vec::with_capacity(XWING_CIPHERTEXT_BYTES + XCHACHA20_NONCE_BYTES + aead_ct.len());
    envelope.extend_from_slice(kem_ct.as_slice());
    envelope.extend_from_slice(&nonce_bytes);
    envelope.extend_from_slice(&aead_ct);
    Ok(envelope)
}

// ============================================================================
// 3. FIRMAS DIGITALES HÍBRIDAS PQ/T (Ed25519 + ML-DSA-65 FIPS 204)
// ============================================================================

/// Clave pública híbrida de verificación (`32` bytes `Ed25519` + `1.952` bytes `ML-DSA-65`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HybridVerifyingKey {
    pub ed25519_pk_b64: String,
    pub mldsa65_pk_b64: String,
}

/// Firma digital híbrida (`64` bytes `Ed25519` + `3.309` bytes `ML-DSA-65`).
/// Para considerarse válida, AMBAS firmas deben superar la verificación criptográfica.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HybridSignature {
    pub ed25519_sig_b64: String,
    pub mldsa65_sig_b64: String,
}

/// Par de claves de firma híbrida PQ/T (`Ed25519` + `ML-DSA-65` FIPS 204) con limpieza `zeroize` al destruirse.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct HybridSigningKeypair {
    ed25519_seed: [u8; 32],
    mldsa65_seed: [u8; 32],
}

impl HybridSigningKeypair {
    pub fn generate() -> Result<Self, CryptoError> {
        let mut ed_seed = [0_u8; 32];
        let mut pq_seed = [0_u8; 32];
        fill_random_bytes(&mut ed_seed)?;
        fill_random_bytes(&mut pq_seed)?;
        Ok(Self {
            ed25519_seed: ed_seed,
            mldsa65_seed: pq_seed,
        })
    }

    pub const fn from_seeds(ed25519_seed: [u8; 32], mldsa65_seed: [u8; 32]) -> Self {
        Self {
            ed25519_seed,
            mldsa65_seed,
        }
    }

    pub fn verifying_key(&self) -> HybridVerifyingKey {
        let ed_sk = Ed25519SigningKey::from_bytes(&self.ed25519_seed);
        let ed_pk = ed_sk.verifying_key();

        let pq_seed_arr = ml_dsa::B32::from(self.mldsa65_seed);
        let pq_sk = MlDsaSigningKey::<MlDsa65>::from_seed(&pq_seed_arr);
        let pq_vk_encoded = pq_sk.verifying_key().encode();

        HybridVerifyingKey {
            ed25519_pk_b64: encode_base64url(ed_pk.as_bytes()),
            mldsa65_pk_b64: encode_base64url(pq_vk_encoded.as_slice()),
        }
    }

    /// Firma un mensaje con separación de dominio tanto con `Ed25519` como con `ML-DSA-65`.
    pub fn sign(&self, message: &[u8]) -> HybridSignature {
        let domain_msg = build_domain_separated_message(message);

        let ed_sk = Ed25519SigningKey::from_bytes(&self.ed25519_seed);
        let ed_sig = ed_sk.sign(&domain_msg);

        let pq_seed_arr = ml_dsa::B32::from(self.mldsa65_seed);
        let pq_sk = MlDsaSigningKey::<MlDsa65>::from_seed(&pq_seed_arr);
        let pq_sig: MlDsaSignature<MlDsa65> = ml_dsa::Signer::sign(&pq_sk, &domain_msg);
        let pq_sig_encoded = pq_sig.encode();

        HybridSignature {
            ed25519_sig_b64: encode_base64url(&ed_sig.to_bytes()),
            mldsa65_sig_b64: encode_base64url(pq_sig_encoded.as_slice()),
        }
    }
}

impl HybridVerifyingKey {
    /// Verifica obligatoriamente AMBAS firmas (`Ed25519` clásica Y `ML-DSA-65` post-cuántica).
    /// Falla inmediatamente si cualquiera de las dos mitades o el mensaje han sido alterados.
    pub fn verify(&self, message: &[u8], signature: &HybridSignature) -> Result<(), CryptoError> {
        let ed_pk_raw = decode_base64url(&self.ed25519_pk_b64)?;
        let ed_pk_arr: [u8; ED25519_PUBLIC_KEY_BYTES] = ed_pk_raw
            .try_into()
            .map_err(|_| CryptoError::InvalidHybridSignature)?;
        let ed_vk = Ed25519VerifyingKey::from_bytes(&ed_pk_arr)
            .map_err(|_| CryptoError::InvalidHybridSignature)?;

        let ed_sig_raw = decode_base64url(&signature.ed25519_sig_b64)?;
        let ed_sig_arr: [u8; ED25519_SIGNATURE_BYTES] = ed_sig_raw
            .try_into()
            .map_err(|_| CryptoError::InvalidHybridSignature)?;
        let ed_sig = Ed25519Signature::from_bytes(&ed_sig_arr);

        let pq_pk_raw = decode_base64url(&self.mldsa65_pk_b64)?;
        if pq_pk_raw.len() != MLDSA65_PUBLIC_KEY_BYTES {
            return Err(CryptoError::InvalidHybridSignature);
        }
        let pq_pk_enc = MlDsaEncodedVk::<MlDsa65>::try_from(pq_pk_raw.as_slice())
            .map_err(|_| CryptoError::InvalidHybridSignature)?;
        let pq_vk = MlDsaVerifyingKey::<MlDsa65>::decode(&pq_pk_enc);

        let pq_sig_raw = decode_base64url(&signature.mldsa65_sig_b64)?;
        if pq_sig_raw.len() != MLDSA65_SIGNATURE_BYTES {
            return Err(CryptoError::InvalidHybridSignature);
        }
        let pq_sig_enc = MlDsaEncodedSig::<MlDsa65>::try_from(pq_sig_raw.as_slice())
            .map_err(|_| CryptoError::InvalidHybridSignature)?;
        let pq_sig = MlDsaSignature::<MlDsa65>::decode(&pq_sig_enc)
            .ok_or(CryptoError::InvalidHybridSignature)?;

        let domain_msg = build_domain_separated_message(message);

        // 1. Verificación clásica Ed25519
        ed_vk
            .verify(&domain_msg, &ed_sig)
            .map_err(|_| CryptoError::InvalidHybridSignature)?;

        // 2. Verificación post-cuántica FIPS 204 ML-DSA-65
        ml_dsa::Verifier::verify(&pq_vk, &domain_msg, &pq_sig)
            .map_err(|_| CryptoError::InvalidHybridSignature)?;

        Ok(())
    }
}

fn build_domain_separated_message(message: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HYBRID_SIG_DOMAIN.len() + message.len());
    out.extend_from_slice(HYBRID_SIG_DOMAIN);
    out.extend_from_slice(message);
    out
}

// ============================================================================
// 4. CIFRADO DE BACKUPS LOCALES (.tar.zst + Argon2id + XChaCha20-Poly1305)
// ============================================================================

/// Memoria mínima de `Argon2id`, en KiB, admitida en un archivo cifrado con contraseña (8 MiB).
pub const MIN_BACKUP_ARGON2_M_COST_KIB: u32 = 8_192;
/// Memoria máxima de `Argon2id`, en KiB, admitida en un archivo cifrado con contraseña (128 MiB).
///
/// Los parámetros se leen de la cabecera antes de poder autenticar el archivo, así que los máximos
/// acotan la memoria y el tiempo que un archivo cualquiera puede hacer gastar al abrirlo. La app
/// escribe 64 MiB, 3 iteraciones y 1 hilo.
pub const MAX_BACKUP_ARGON2_M_COST_KIB: u32 = 131_072;
/// Número máximo de iteraciones de `Argon2id` admitido en un archivo cifrado con contraseña.
pub const MAX_BACKUP_ARGON2_T_COST_ITERATIONS: u32 = 6;
/// Número máximo de hilos de `Argon2id` admitido en un archivo cifrado con contraseña.
pub const MAX_BACKUP_ARGON2_P_COST_LANES: u32 = 4;

/// Parámetros de endurecimiento `Argon2id` para proteger copias de seguridad `.tar.zst` con contraseña.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Argon2BackupParams {
    pub m_cost_kib: u32,
    pub t_cost_iterations: u32,
    pub p_cost_lanes: u32,
}

impl Argon2BackupParams {
    /// Indica si los parámetros están dentro de los límites con los que esta versión cifra y descifra.
    pub const fn is_supported(&self) -> bool {
        self.m_cost_kib >= MIN_BACKUP_ARGON2_M_COST_KIB
            && self.m_cost_kib <= MAX_BACKUP_ARGON2_M_COST_KIB
            && self.t_cost_iterations >= 1
            && self.t_cost_iterations <= MAX_BACKUP_ARGON2_T_COST_ITERATIONS
            && self.p_cost_lanes >= 1
            && self.p_cost_lanes <= MAX_BACKUP_ARGON2_P_COST_LANES
    }

    fn ensure_supported(self) -> Result<(), CryptoError> {
        if self.is_supported() {
            Ok(())
        } else {
            Err(CryptoError::UnsupportedBackupParams {
                m_cost_kib: self.m_cost_kib,
                t_cost_iterations: self.t_cost_iterations,
                p_cost_lanes: self.p_cost_lanes,
            })
        }
    }
}

impl Default for Argon2BackupParams {
    fn default() -> Self {
        // Parámetros OWASP recomendados para dispositivos móviles y escritorio (64 MiB, 3 iteraciones)
        Self {
            m_cost_kib: 65_536,
            t_cost_iterations: 3,
            p_cost_lanes: 1,
        }
    }
}

#[cfg(any(test, feature = "test-params"))]
impl Argon2BackupParams {
    /// Perfil reducido (16 MiB, 2 iteraciones) para que los tests automatizados tarden menos.
    ///
    /// Solo existe al compilar tests: en `crates/crypto` con `cfg(test)` y en los demás crates
    /// con la feature `test-params`, que se activa únicamente desde `[dev-dependencies]`. El
    /// código de la app usa `Argon2BackupParams::default()`.
    pub const fn interactive_fast() -> Self {
        Self {
            m_cost_kib: 16_384,
            t_cost_iterations: 2,
            p_cost_lanes: 1,
        }
    }
}

/// Cifra un archivo `.tar.zst` con clave de 256 bits derivada mediante `Argon2id` + `XChaCha20-Poly1305`,
/// autenticando los parámetros de coste y la sal en la cabecera como AAD.
pub fn encrypt_backup_with_passphrase(
    archive_bytes: &[u8],
    passphrase: &str,
    params: Argon2BackupParams,
) -> Result<Vec<u8>, CryptoError> {
    if passphrase.is_empty() {
        return Err(CryptoError::KeyDerivation(
            "la contraseña de backup no puede estar vacía".to_string(),
        ));
    }
    // Un archivo cifrado con parámetros fuera de los límites no se podría volver a abrir.
    params.ensure_supported()?;

    let mut salt = [0_u8; 16];
    let mut nonce = [0_u8; XCHACHA20_NONCE_BYTES];
    fill_random_bytes(&mut salt)?;
    fill_random_bytes(&mut nonce)?;

    let mut derived_key = derive_argon2id_key(passphrase.as_bytes(), &salt, params)?;

    let mut header = Vec::with_capacity(BACKUP_HEADER_BYTES);
    header.extend_from_slice(BACKUP_MAGIC);
    header.extend_from_slice(&params.m_cost_kib.to_le_bytes());
    header.extend_from_slice(&params.t_cost_iterations.to_le_bytes());
    header.extend_from_slice(&params.p_cost_lanes.to_le_bytes());
    header.extend_from_slice(&salt);
    header.extend_from_slice(&nonce);

    let cipher = XChaCha20Poly1305::new(AeadKey::from_slice(&derived_key));
    derived_key.zeroize();

    let ciphertext = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: archive_bytes,
                aad: &header,
            },
        )
        .map_err(|_| CryptoError::AeadAuthenticationFailed)?;

    let mut out = Vec::with_capacity(header.len() + ciphertext.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Descifra un backup `.tar.zst.enc` derivando la clave `Argon2id` con los parámetros de su cabecera.
///
/// Si los parámetros están fuera de los límites admitidos (`MIN_BACKUP_ARGON2_M_COST_KIB`,
/// `MAX_BACKUP_ARGON2_M_COST_KIB`, `MAX_BACKUP_ARGON2_T_COST_ITERATIONS`,
/// `MAX_BACKUP_ARGON2_P_COST_LANES`) devuelve `CryptoError::UnsupportedBackupParams` sin ejecutar
/// `Argon2id`.
pub fn decrypt_backup_with_passphrase(
    encrypted_bytes: &[u8],
    passphrase: &str,
) -> Result<Vec<u8>, CryptoError> {
    if encrypted_bytes.len() < BACKUP_HEADER_BYTES + 16 {
        return Err(CryptoError::InvalidBackupHeader);
    }
    if encrypted_bytes.get(..8) != Some(BACKUP_MAGIC.as_slice()) {
        return Err(CryptoError::InvalidBackupHeader);
    }

    let m_cost_kib = u32::from_le_bytes([
        encrypted_bytes[8],
        encrypted_bytes[9],
        encrypted_bytes[10],
        encrypted_bytes[11],
    ]);
    let t_cost_iterations = u32::from_le_bytes([
        encrypted_bytes[12],
        encrypted_bytes[13],
        encrypted_bytes[14],
        encrypted_bytes[15],
    ]);
    let p_cost_lanes = u32::from_le_bytes([
        encrypted_bytes[16],
        encrypted_bytes[17],
        encrypted_bytes[18],
        encrypted_bytes[19],
    ]);

    // La cabecera todavía no está autenticada. Se comprueba que los parámetros están dentro de los
    // límites admitidos antes de ejecutar Argon2id con ellos.
    let params = Argon2BackupParams {
        m_cost_kib,
        t_cost_iterations,
        p_cost_lanes,
    };
    params.ensure_supported()?;

    let salt = &encrypted_bytes[20..36];
    let nonce = &encrypted_bytes[36..60];
    let header_aad = &encrypted_bytes[..BACKUP_HEADER_BYTES];
    let ciphertext = &encrypted_bytes[BACKUP_HEADER_BYTES..];

    let mut derived_key = derive_argon2id_key(passphrase.as_bytes(), salt, params)?;
    let cipher = XChaCha20Poly1305::new(AeadKey::from_slice(&derived_key));
    derived_key.zeroize();

    cipher
        .decrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: ciphertext,
                aad: header_aad,
            },
        )
        .map_err(|_| CryptoError::AeadAuthenticationFailed)
}

fn derive_argon2id_key(
    passphrase: &[u8],
    salt: &[u8],
    params: Argon2BackupParams,
) -> Result<[u8; SYMMETRIC_KEY_BYTES], CryptoError> {
    let argon_params = Params::new(
        params.m_cost_kib,
        params.t_cost_iterations,
        params.p_cost_lanes,
        Some(SYMMETRIC_KEY_BYTES),
    )
    .map_err(|e| CryptoError::KeyDerivation(e.to_string()))?;

    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params);
    let mut key = [0_u8; SYMMETRIC_KEY_BYTES];
    argon2
        .hash_password_into(passphrase, salt, &mut key)
        .map_err(|e| CryptoError::KeyDerivation(e.to_string()))?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc8878_pure_rust_frame_is_compatible_with_both_ruzstd_and_libzstd() {
        let sample =
            b"Receta secreta de la abuela con azafran, pimenton de la Vera y AOVE. ".repeat(400);
        let raw_frame = encode_rfc8878_raw_frame(&sample).expect("rfc8878 frame");
        let via_ruzstd = decompress_zstd_bounded(&raw_frame, 1024 * 1024).expect("ruzstd");
        assert_eq!(via_ruzstd, sample);

        let via_libzstd = zstd::decode_all(raw_frame.as_slice()).expect("libzstd");
        assert_eq!(via_libzstd, sample);
    }

    #[test]
    fn direct_share_is_indistinguishable_from_noise_and_roundtrips() {
        // Incluir texto repetitivo + foto simulada no trivial (~4 KiB) para muestra estadística suficiente (> 256 símbolos)
        let mut secret_recipe =
            b"Flan casero secreto: 6 huevos, 500ml leche entera, 120g azucar.".repeat(16);
        for i in 0..4_096_u32 {
            secret_recipe.push(((i.wrapping_mul(2_654_435_761)) >> 24) as u8);
        }
        let (opaque_blob, key) = seal_direct_share(&secret_recipe).expect("seal");

        // Verificar ausencia total de texto plano o cabeceras mágicas y alta entropía de Shannon (> 7.8 bits/byte)
        assert!(!opaque_blob
            .windows(4)
            .any(|w| w == b"Flan" || w == SHARE_INNER_MAGIC));
        let entropy = shannon_entropy_bits_per_byte(&opaque_blob);
        assert!(
            entropy > 7.8,
            "el blob cifrado debe parecer ruido uniforme (entropía > 7.8 bits/byte), obtenido {entropy}"
        );

        let wrong_key = ShareSymmetricKey::generate().expect("wrong key");
        assert_eq!(
            open_direct_share(&opaque_blob, &wrong_key),
            Err(CryptoError::AeadAuthenticationFailed)
        );

        let recovered = open_direct_share(&opaque_blob, &key).expect("open");
        assert_eq!(recovered, secret_recipe);
    }

    #[test]
    fn xwing_post_quantum_mailbox_roundtrip_and_mitm_pubkey_substitution_abort() {
        let owner_mailbox = MailboxKeypair::generate().expect("xwing keygen");
        assert_eq!(owner_mailbox.public_key_bytes().len(), 1_216);

        let pk_hash_fragment = owner_mailbox.public_key_fingerprint_b64();
        let box_id = "familia-garcia-2026";
        let payload = b"{\"title\":\"Roscon de Reyes de la tia Pilar\"}";

        // 1. Envío legítimo verificando #pk_hash
        let envelope = verify_and_seal_for_mailbox(
            owner_mailbox.public_key_bytes(),
            &format!("#{pk_hash_fragment}"),
            box_id,
            payload,
        )
        .expect("seal for mailbox");

        let opened = owner_mailbox
            .open_item(box_id, &envelope)
            .expect("open item");
        assert_eq!(opened, payload);

        // No debe abrirse si un relay reubica el sobre en otro box_id (AAD mismatch)
        assert_eq!(
            owner_mailbox.open_item("otro-buzon", &envelope),
            Err(CryptoError::AeadAuthenticationFailed)
        );

        // 2. Ataque MITM: el servidor sustituye la clave pública X-Wing por la del atacante
        let attacker_mailbox = MailboxKeypair::generate().expect("attacker keygen");
        let mitm_attempt = verify_and_seal_for_mailbox(
            attacker_mailbox.public_key_bytes(),
            &pk_hash_fragment,
            box_id,
            payload,
        );
        assert_eq!(mitm_attempt, Err(CryptoError::MailboxPublicKeyMitmDetected));
    }

    #[test]
    fn hybrid_ed25519_plus_mldsa65_signature_fails_if_either_half_is_tampered() {
        let signer = HybridSigningKeypair::generate().expect("hybrid keygen");
        let vk = signer.verifying_key();
        let message = b"Emparejamiento soberano libro familiar #42";

        let sig = signer.sign(message);
        assert_eq!(vk.verify(message, &sig), Ok(()));

        // Alterar 1 byte de la firma clásica Ed25519 manteniendo ML-DSA-65 intacta -> DEBE FALLAR
        let mut bad_ed = sig.clone();
        let mut ed_bytes = decode_base64url(&bad_ed.ed25519_sig_b64).expect("b64");
        ed_bytes[0] ^= 0x01;
        bad_ed.ed25519_sig_b64 = encode_base64url(&ed_bytes);
        assert_eq!(
            vk.verify(message, &bad_ed),
            Err(CryptoError::InvalidHybridSignature)
        );

        // Alterar 1 byte de la firma post-cuántica ML-DSA-65 manteniendo Ed25519 intacta -> DEBE FALLAR
        let mut bad_pq = sig.clone();
        let mut pq_bytes = decode_base64url(&bad_pq.mldsa65_sig_b64).expect("b64");
        pq_bytes[100] ^= 0x01;
        bad_pq.mldsa65_sig_b64 = encode_base64url(&pq_bytes);
        assert_eq!(
            vk.verify(message, &bad_pq),
            Err(CryptoError::InvalidHybridSignature)
        );

        // Alterar 1 byte del mensaje -> DEBE FALLAR
        assert_eq!(
            vk.verify(b"Emparejamiento soberano libro familiar #43", &sig),
            Err(CryptoError::InvalidHybridSignature)
        );
    }

    #[test]
    fn argon2id_encrypted_backup_roundtrip_and_wrong_passphrase_rejection() {
        let tar_zst_mock = b"snapshot-sqlite-and-dedup-media-bytes".repeat(50);
        let encrypted = encrypt_backup_with_passphrase(
            &tar_zst_mock,
            "clave-familiar-soberana-2026",
            Argon2BackupParams::interactive_fast(),
        )
        .expect("encrypt backup");

        assert_eq!(
            decrypt_backup_with_passphrase(&encrypted, "contraseña-incorrecta"),
            Err(CryptoError::AeadAuthenticationFailed)
        );

        let decrypted = decrypt_backup_with_passphrase(&encrypted, "clave-familiar-soberana-2026")
            .expect("decrypt backup");
        assert_eq!(decrypted, tar_zst_mock);
    }

    #[test]
    fn backup_created_with_reduced_profile_still_decrypts() {
        let archive = b"copia creada por una version anterior de la app".repeat(20);
        let reduced = Argon2BackupParams {
            m_cost_kib: 16_384,
            t_cost_iterations: 2,
            p_cost_lanes: 1,
        };
        let encrypted =
            encrypt_backup_with_passphrase(&archive, "clave-de-una-copia-antigua", reduced)
                .expect("encrypt with reduced profile");

        assert_eq!(&encrypted[8..12], &16_384_u32.to_le_bytes());
        assert_eq!(&encrypted[12..16], &2_u32.to_le_bytes());
        assert_eq!(&encrypted[16..20], &1_u32.to_le_bytes());

        let decrypted = decrypt_backup_with_passphrase(&encrypted, "clave-de-una-copia-antigua")
            .expect("a backup written with the reduced profile must still open");
        assert_eq!(decrypted, archive);
    }

    /// Cabecera de backup cifrado con los parámetros indicados y 32 bytes de relleno como cifrado.
    fn backup_header_with_params(m_cost_kib: u32, t_cost: u32, p_cost: u32) -> Vec<u8> {
        let mut f = BACKUP_MAGIC.to_vec();
        f.extend_from_slice(&m_cost_kib.to_le_bytes());
        f.extend_from_slice(&t_cost.to_le_bytes());
        f.extend_from_slice(&p_cost.to_le_bytes());
        f.extend_from_slice(&[7_u8; 16]); // sal
        f.extend_from_slice(&[9_u8; 24]); // nonce
        f.extend_from_slice(&[0_u8; 32]); // relleno
        f
    }

    #[test]
    fn decrypt_rejects_oversized_argon2_params_without_running_kdf() {
        // 92 bytes que piden 512 MiB de memoria. Ejecutar Argon2id con ellos tarda cientos de
        // milisegundos; rechazarlos antes, microsegundos. Se toma el mejor de tres intentos para
        // que una pausa del planificador no cuente.
        let oversized = backup_header_with_params(524_288, 1, 1);
        assert_eq!(oversized.len(), 92);
        let mut best = std::time::Duration::MAX;
        for _ in 0..3 {
            let started = std::time::Instant::now();
            let res = decrypt_backup_with_passphrase(&oversized, "x");
            best = best.min(started.elapsed());
            assert_eq!(
                res,
                Err(CryptoError::UnsupportedBackupParams {
                    m_cost_kib: 524_288,
                    t_cost_iterations: 1,
                    p_cost_lanes: 1,
                })
            );
        }
        assert!(
            best < std::time::Duration::from_millis(50),
            "the header must be rejected before running Argon2id; took {best:?}"
        );

        for (m, t, p) in [
            (MAX_BACKUP_ARGON2_M_COST_KIB + 1, 1, 1),
            (MIN_BACKUP_ARGON2_M_COST_KIB - 1, 1, 1),
            (65_536, MAX_BACKUP_ARGON2_T_COST_ITERATIONS + 1, 1),
            (65_536, 0, 1),
            (65_536, 3, MAX_BACKUP_ARGON2_P_COST_LANES + 1),
            (65_536, 3, 0),
        ] {
            assert_eq!(
                decrypt_backup_with_passphrase(&backup_header_with_params(m, t, p), "x"),
                Err(CryptoError::UnsupportedBackupParams {
                    m_cost_kib: m,
                    t_cost_iterations: t,
                    p_cost_lanes: p,
                }),
                "m={m} t={t} p={p}"
            );
        }

        // Dentro de los límites, la cabecera se acepta y el fallo es el de autenticación.
        assert_eq!(
            decrypt_backup_with_passphrase(
                &backup_header_with_params(MIN_BACKUP_ARGON2_M_COST_KIB, 1, 1),
                "x"
            ),
            Err(CryptoError::AeadAuthenticationFailed)
        );
    }

    #[test]
    fn decrypt_accepts_default_and_reduced_profiles() {
        let archive = b"copia de seguridad de prueba".repeat(30);
        let profiles = [
            Argon2BackupParams::default(),
            Argon2BackupParams {
                m_cost_kib: 16_384,
                t_cost_iterations: 2,
                p_cost_lanes: 1,
            },
            Argon2BackupParams {
                m_cost_kib: MAX_BACKUP_ARGON2_M_COST_KIB,
                t_cost_iterations: 1,
                p_cost_lanes: MAX_BACKUP_ARGON2_P_COST_LANES,
            },
        ];
        for params in profiles {
            assert!(params.is_supported(), "{params:?}");
            let encrypted = encrypt_backup_with_passphrase(&archive, "clave-de-prueba", params)
                .expect("encrypt");
            let decrypted =
                decrypt_backup_with_passphrase(&encrypted, "clave-de-prueba").expect("decrypt");
            assert_eq!(decrypted, archive, "{params:?}");
        }
        assert!(Argon2BackupParams {
            m_cost_kib: MAX_BACKUP_ARGON2_M_COST_KIB,
            t_cost_iterations: MAX_BACKUP_ARGON2_T_COST_ITERATIONS,
            p_cost_lanes: MAX_BACKUP_ARGON2_P_COST_LANES,
        }
        .is_supported());
    }

    #[test]
    fn encrypt_rejects_params_outside_accepted_range() {
        let params = Argon2BackupParams {
            m_cost_kib: MAX_BACKUP_ARGON2_M_COST_KIB + 1,
            t_cost_iterations: 3,
            p_cost_lanes: 1,
        };
        assert_eq!(
            encrypt_backup_with_passphrase(b"contenido", "clave-de-prueba", params),
            Err(CryptoError::UnsupportedBackupParams {
                m_cost_kib: MAX_BACKUP_ARGON2_M_COST_KIB + 1,
                t_cost_iterations: 3,
                p_cost_lanes: 1,
            })
        );
    }

    fn shannon_entropy_bits_per_byte(data: &[u8]) -> f64 {
        let mut counts = [0_usize; 256];
        for &b in data {
            counts[usize::from(b)] += 1;
        }
        let len = data.len() as f64;
        let mut entropy = 0.0;
        for &c in &counts {
            if c > 0 {
                let p = (c as f64) / len;
                entropy -= p * p.log2();
            }
        }
        entropy
    }
}
