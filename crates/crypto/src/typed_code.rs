//! Emparejamiento con un código escrito, para quien no puede fotografiar el QR (`SPEC.md` §10).
//!
//! El código tiene 16 caracteres de Crockford base32. Los 4 primeros identifican la sesión y los
//! asigna el relay. Los 12 siguientes son un secreto de 60 bits que genera el navegador y que solo
//! sale de él por la pantalla. 60 bits son pocos para usarlos directamente como clave: quien
//! sustituya la clave pública del navegador recibe un sobre con el que comprobar intentos sin
//! límite. Por eso el secreto de emparejamiento sale de `Argon2id`, que encarece cada intento.

use argon2::{Algorithm, Argon2, Block, Params, Version};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::qr_pairing::{
    parse_pairing_public_key, PairingMethod, ParsedQrPairingUri, QrPairingSecret,
    QrWebEphemeralSession, VerifiedWebSyncChannel, QR_PAIRING_SECRET_BYTES,
};
use crate::{encode_base64url, fill_random_bytes, CryptoError, MailboxKeypair, BLAKE3_HASH_BYTES};

/// Caracteres del código que identifican la sesión.
pub const TYPED_CODE_SESSION_CHARS: usize = 4;
/// Caracteres del código que forman el secreto (60 bits).
pub const TYPED_CODE_SECRET_CHARS: usize = 12;
/// Caracteres del código completo, sin contar guiones ni espacios.
pub const TYPED_CODE_CHARS: usize = TYPED_CODE_SESSION_CHARS + TYPED_CODE_SECRET_CHARS;
/// Caracteres de cada grupo con el que se muestra el código.
const TYPED_CODE_GROUP_CHARS: usize = 4;

/// Crockford base32: sin `I`, `L`, `O` ni `U`.
const CROCKFORD_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Memoria de `Argon2id`, en KiB (64 MiB).
pub const TYPED_CODE_ARGON2_M_COST_KIB: u32 = 65_536;
/// Pasadas de `Argon2id`: 0,14 s en Wasm en un ordenador rápido y 0,9 s en uno seis veces más lento.
/// Los dos extremos tienen que usar el mismo valor: cambiarlo deja sin conexión con código a las
/// versiones anteriores de la aplicación.
pub const TYPED_CODE_ARGON2_T_COST: u32 = 4;
/// Hilos de `Argon2id`. Wasm no tiene hilos en el navegador.
pub const TYPED_CODE_ARGON2_P_COST: u32 = 1;
/// Prefijo de la sal: separa esta derivación de la de las copias con contraseña.
const TYPED_CODE_SALT_CONTEXT: &[u8] = b"cocinametu typed code pairing v1 argon2id salt|";

/// Genera `len` caracteres de Crockford base32, con 5 bits aleatorios cada uno.
fn random_crockford(len: usize) -> Result<Zeroizing<String>, CryptoError> {
    let mut raw = Zeroizing::new(vec![0_u8; len]);
    fill_random_bytes(&mut raw)?;
    Ok(Zeroizing::new(
        raw.iter()
            .map(|byte| char::from(CROCKFORD_ALPHABET[usize::from(byte & 0x1f)]))
            .collect(),
    ))
}

/// Identificador de sesión que el relay asigna a un código. Quien llama comprueba que no está en uso.
pub fn generate_typed_code_session_id() -> Result<String, CryptoError> {
    Ok(random_crockford(TYPED_CODE_SESSION_CHARS)?.to_string())
}

/// `true` si `id` es un identificador de sesión de código en su forma normalizada.
pub fn is_typed_code_session_id(id: &str) -> bool {
    id.len() == TYPED_CODE_SESSION_CHARS && id.bytes().all(|b| CROCKFORD_ALPHABET.contains(&b))
}

/// Carácter normalizado, o `None` si es un separador. Los teclados de móvil cambian a veces dos
/// guiones por una raya, así que se aceptan todos los guiones.
fn normalize_code_char(raw: char) -> Result<Option<char>, CryptoError> {
    if raw.is_whitespace() || raw == '-' || ('\u{2010}'..='\u{2015}').contains(&raw) {
        return Ok(None);
    }
    let normalized = match raw.to_ascii_uppercase() {
        'O' => '0',
        'I' | 'L' => '1',
        other => other,
    };
    if u8::try_from(normalized).is_ok_and(|b| CROCKFORD_ALPHABET.contains(&b)) {
        Ok(Some(normalized))
    } else {
        Err(CryptoError::TypedCodeInvalidCharacter { character: raw })
    }
}

/// Código de emparejamiento completo y normalizado. Contiene el secreto: no se serializa ni se
/// registra.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct TypedPairingCode {
    session_id: String,
    secret: String,
}

impl TypedPairingCode {
    /// Normaliza lo que ha escrito o pegado la persona: no distingue mayúsculas, ignora guiones y
    /// espacios, y lee `O` como `0` y `I` o `L` como `1`.
    pub fn parse(input: &str) -> Result<Self, CryptoError> {
        let mut chars = Zeroizing::new(String::with_capacity(TYPED_CODE_CHARS));
        let mut count = 0_usize;
        for raw in input.chars() {
            if let Some(normalized) = normalize_code_char(raw)? {
                count += 1;
                // Con más caracteres de la cuenta solo importa cuántos hay, para el aviso.
                if count <= TYPED_CODE_CHARS {
                    chars.push(normalized);
                }
            }
        }
        if count != TYPED_CODE_CHARS {
            return Err(CryptoError::TypedCodeInvalidLength {
                expected: TYPED_CODE_CHARS,
                actual: count,
            });
        }
        let (session_id, secret) = chars.split_at(TYPED_CODE_SESSION_CHARS);
        Ok(Self {
            session_id: session_id.to_string(),
            secret: secret.to_string(),
        })
    }

    /// Los 4 primeros caracteres: lo único del código que se envía al relay.
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// El código en grupos de 4 caracteres, para mostrarlo.
    pub fn groups(&self) -> Zeroizing<Vec<String>> {
        let chars: Zeroizing<Vec<char>> =
            Zeroizing::new(self.session_id.chars().chain(self.secret.chars()).collect());
        Zeroizing::new(
            chars
                .chunks(TYPED_CODE_GROUP_CHARS)
                .map(|group| group.iter().collect())
                .collect(),
        )
    }

    /// El código separado carácter a carácter, para que un lector de pantalla no lo lea como palabras.
    pub fn spoken(&self) -> Zeroizing<String> {
        let mut out = Zeroizing::new(String::new());
        for (index, group) in self.groups().iter().enumerate() {
            if index > 0 {
                out.push_str(". ");
            }
            for (position, character) in group.chars().enumerate() {
                if position > 0 {
                    out.push_str(", ");
                }
                out.push(character);
            }
        }
        out
    }

    /// Deriva el secreto de emparejamiento. La sal incluye el hash de la clave pública: con otra
    /// clave, el mismo código da otro secreto.
    fn derive_pairing_secret(
        &self,
        pk_hash: &[u8; BLAKE3_HASH_BYTES],
    ) -> Result<QrPairingSecret, CryptoError> {
        let params = Params::new(
            TYPED_CODE_ARGON2_M_COST_KIB,
            TYPED_CODE_ARGON2_T_COST,
            TYPED_CODE_ARGON2_P_COST,
            Some(QR_PAIRING_SECRET_BYTES),
        )
        .map_err(|e| CryptoError::KeyDerivation(e.to_string()))?;

        let mut salt = Vec::with_capacity(
            TYPED_CODE_SALT_CONTEXT.len() + TYPED_CODE_SESSION_CHARS + 1 + BLAKE3_HASH_BYTES,
        );
        salt.extend_from_slice(TYPED_CODE_SALT_CONTEXT);
        salt.extend_from_slice(self.session_id.as_bytes());
        salt.push(b'|');
        salt.extend_from_slice(pk_hash);

        // Reserva explícita: si al dispositivo no le quedan 64 MiB se devuelve un error, en lugar
        // de cerrarse la aplicación o la página.
        let mut blocks: Vec<Block> = Vec::new();
        blocks
            .try_reserve_exact(params.block_count())
            .map_err(|_| CryptoError::KeyDerivation("memoria insuficiente".to_string()))?;
        blocks.resize(params.block_count(), Block::default());

        let mut raw = Zeroizing::new([0_u8; QR_PAIRING_SECRET_BYTES]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into_with_memory(
                self.secret.as_bytes(),
                &salt,
                raw.as_mut(),
                &mut blocks,
            )
            .map_err(|e| CryptoError::KeyDerivation(e.to_string()))?;
        Ok(QrPairingSecret::from_bytes(*raw))
    }

    /// Une el código a la clave pública que ha entregado el relay. El resultado sigue el mismo
    /// camino que un QR leído: [`crate::approve_qr_session_from_mobile`].
    ///
    /// Aquí no se puede saber si el relay ha cambiado la clave, porque el código no lleva su hash.
    /// Lo que garantiza es que, si la ha cambiado, el navegador no acepta la aprobación.
    ///
    /// Ejecuta `Argon2id` (64 MiB): no debe llamarse desde el hilo de la interfaz.
    pub fn bind_to_public_key(
        &self,
        fetched_pk_web: &[u8],
    ) -> Result<ParsedQrPairingUri, CryptoError> {
        let pk_hash = parse_pairing_public_key(fetched_pk_web)?;
        Ok(ParsedQrPairingUri {
            session_id: self.session_id.clone(),
            pk_hash_b64: encode_base64url(&pk_hash),
            expected_pk_hash: pk_hash,
            pairing_secret: self.derive_pairing_secret(&pk_hash)?,
            method: PairingMethod::TypedCode,
        })
    }
}

impl std::fmt::Debug for TypedPairingCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TypedPairingCode(<oculto>)")
    }
}

/// Navegador, primer paso: clave pública y secreto ya generados, a la espera de que el relay
/// asigne el identificador de la sesión.
pub struct TypedCodeWebSetup {
    xwing_kp: MailboxKeypair,
    secret: Zeroizing<String>,
}

impl TypedCodeWebSetup {
    pub fn generate() -> Result<Self, CryptoError> {
        Ok(Self {
            xwing_kp: MailboxKeypair::generate()?,
            secret: random_crockford(TYPED_CODE_SECRET_CHARS)?,
        })
    }

    pub fn public_key_b64(&self) -> String {
        encode_base64url(self.xwing_kp.public_key_bytes())
    }

    /// Distingue esta preparación de otra empezada a la vez.
    pub fn public_key_hash_b64(&self) -> String {
        self.xwing_kp.public_key_fingerprint_b64()
    }

    /// Segundo paso: con el identificador que ha asignado el relay, forma el código y deriva el
    /// secreto de emparejamiento.
    pub fn into_session(self, session_id: &str) -> Result<TypedCodeWebSession, CryptoError> {
        if !is_typed_code_session_id(session_id) {
            return Err(CryptoError::InvalidQrPairingUri(
                "identificador de código no válido".to_string(),
            ));
        }
        let code = TypedPairingCode {
            session_id: session_id.to_string(),
            secret: self.secret.to_string(),
        };
        let pk_hash = parse_pairing_public_key(self.xwing_kp.public_key_bytes())?;
        let pairing_secret = code.derive_pairing_secret(&pk_hash)?;
        Ok(TypedCodeWebSession {
            session: QrWebEphemeralSession::from_parts(
                session_id.to_string(),
                self.xwing_kp,
                pairing_secret,
                PairingMethod::TypedCode,
            ),
            code,
        })
    }
}

/// Sesión del navegador que espera la aprobación de un código escrito.
pub struct TypedCodeWebSession {
    session: QrWebEphemeralSession,
    code: TypedPairingCode,
}

impl TypedCodeWebSession {
    /// Código para mostrar en pantalla. No debe enviarse al relay.
    pub fn code(&self) -> &TypedPairingCode {
        &self.code
    }

    /// `base64url(BLAKE3(token de aprobación))`, para registrarlo en el relay antes de mostrar el
    /// código. Con él, el relay rechaza una aprobación de quien no conoce el código completo.
    pub fn approval_token_hash_b64(&self) -> String {
        self.session
            .pairing_secret()
            .relay_approval_token_hash_b64()
    }

    /// Igual que [`QrWebEphemeralSession::complete_handshake`], con las claves propias del código.
    pub fn complete_handshake(
        &self,
        sealed_handshake: &[u8],
    ) -> Result<VerifiedWebSyncChannel, CryptoError> {
        self.session.complete_handshake(sealed_handshake)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Valor calculado con otra implementación:
    /// `openssl kdf -keylen 16 -kdfopt memcost:65536 -kdfopt iter:4 -kdfopt lanes:1 … ARGON2ID`.
    #[test]
    fn typed_code_secret_matches_an_independent_argon2id() {
        let code = TypedPairingCode::parse("7K3M-9QWE-4RTY-6ZXC").expect("código");
        let secret = code.derive_pairing_secret(&[0x11; 32]).expect("derivar");
        let expected: [u8; 16] = [
            0xc1, 0x73, 0x5f, 0x73, 0x3c, 0xe6, 0x09, 0x29, 0xa3, 0x5c, 0xf6, 0x64, 0x6c, 0x9c,
            0xcf, 0xc2,
        ];
        assert_eq!(secret.to_base64url(), encode_base64url(&expected));
    }
}
