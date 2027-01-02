//! Buzones compartidos (`BUZONES_SPEC.md`): identidad por buzón, registro firmado de miembros, claves
//! de época, invitaciones y recetas firmadas.
//!
//! El servidor y los móviles comprueban los permisos con este mismo código. Un servidor que mienta no
//! puede añadir miembros, cambiar recetas ni leerlas: solo dejar de entregar datos.

use std::collections::BTreeMap;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key as AeadKey, XChaCha20Poly1305, XNonce};
use recetario_domain::ShareBundleV1;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use zeroize::{Zeroize, Zeroizing};

use crate::{
    blake3_256, compress_zstd, decode_base64url, decompress_zstd_bounded, encode_base64url,
    fill_random_bytes, verify_and_seal_for_mailbox, CryptoError, HybridSignature,
    HybridSigningKeypair, HybridVerifyingKey, MailboxKeypair, MAX_DECOMPRESSED_SHARE_BYTES,
    SYMMETRIC_KEY_BYTES, XCHACHA20_NONCE_BYTES, XWING_PUBLIC_KEY_BYTES,
};

/// Miembros que puede tener un buzón a la vez.
pub const SPACE_MAX_MEMBERS: usize = 50;
/// Apuntes que admite el registro de un buzón.
pub const SPACE_MAX_EVENTS: u64 = 5_000;
/// Longitud máxima, en caracteres, del nombre de un buzón o de una persona.
pub const SPACE_MAX_NAME_CHARS: usize = 60;

const ID_BYTES: usize = 16;
const IDENTITY_BYTES: usize = 32 * 4;
const AEAD_TAG_BYTES: usize = 16;
const EVENT_DOMAIN: &[u8] = b"cocinametu-space-event-v1\0";
const RECIPE_DOMAIN: &[u8] = b"cocinametu-space-recipe-v1\0";
const INVITE_KEY_CONTEXT: &str = "cocinametu-space-invite-key-v1";
const INVITE_TOKEN_CONTEXT: &str = "cocinametu-space-invite-token-v1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum SpaceError {
    #[error(transparent)]
    Crypto(CryptoError),
    #[error("apunte del buzón mal formado: {0}")]
    Malformed(String),
    #[error("el apunte no es el siguiente del registro: se esperaba {expected} y es {actual}")]
    OutOfOrder { expected: u64, actual: u64 },
    #[error("el apunte no continúa el registro conocido")]
    BrokenChain,
    #[error("quien firma no es miembro del buzón")]
    NotAMember,
    #[error("quien firma no tiene permiso para este cambio")]
    NotAllowed,
    #[error("el buzón está cerrado")]
    Closed,
    #[error("el buzón ya tiene {max} miembros")]
    Full { max: usize },
    #[error("antes de salir hay que nombrar a otra persona encargada")]
    LastAdmin,
    #[error("falta la clave de la época {0}")]
    MissingEpochKey(u32),
    #[error("el nombre debe tener entre 1 y {max} caracteres")]
    InvalidName { max: usize },
    #[error("el enlace de invitación no es válido o se ha anulado")]
    InvalidInvite,
}

impl From<CryptoError> for SpaceError {
    fn from(err: CryptoError) -> Self {
        Self::Crypto(err)
    }
}

fn malformed(err: impl std::fmt::Display) -> SpaceError {
    SpaceError::Malformed(err.to_string())
}

fn random_bytes<const N: usize>() -> Result<[u8; N], SpaceError> {
    let mut out = [0_u8; N];
    fill_random_bytes(&mut out)?;
    Ok(out)
}

fn random_id() -> Result<String, SpaceError> {
    Ok(encode_base64url(&random_bytes::<ID_BYTES>()?))
}

/// Identificador aleatorio de una receta dentro de un buzón.
pub fn generate_space_recipe_id() -> Result<String, SpaceError> {
    random_id()
}

/// Comprueba que `id` tiene la forma de los identificadores de buzón, miembro y receta.
pub fn is_space_id(id: &str) -> bool {
    id.len() == 22 && decode_base64url(id).is_ok_and(|raw| raw.len() == ID_BYTES)
}

fn fixed_32(value_b64: &str, item: &str) -> Result<[u8; 32], SpaceError> {
    let raw = Zeroizing::new(decode_base64url(value_b64)?);
    <[u8; 32]>::try_from(raw.as_slice()).map_err(|_| {
        SpaceError::Crypto(CryptoError::InvalidLength {
            item: item.to_string(),
            expected: 32,
            actual: raw.len(),
        })
    })
}

fn clean_name(name: &str) -> Result<String, SpaceError> {
    let clean = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars = clean.chars().count();
    if chars == 0 || chars > SPACE_MAX_NAME_CHARS || clean.chars().any(char::is_control) {
        return Err(SpaceError::InvalidName {
            max: SPACE_MAX_NAME_CHARS,
        });
    }
    Ok(clean)
}

fn seal(key: &[u8; 32], aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, SpaceError> {
    let nonce = random_bytes::<XCHACHA20_NONCE_BYTES>()?;
    let sealed = XChaCha20Poly1305::new(AeadKey::from_slice(key))
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| CryptoError::AeadAuthenticationFailed)?;
    let mut out = Vec::with_capacity(nonce.len() + sealed.len());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    Ok(out)
}

fn open(key: &[u8; 32], aad: &[u8], sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, SpaceError> {
    if sealed.len() < XCHACHA20_NONCE_BYTES + AEAD_TAG_BYTES {
        return Err(CryptoError::AeadAuthenticationFailed.into());
    }
    let (nonce, ciphertext) = sealed.split_at(XCHACHA20_NONCE_BYTES);
    XChaCha20Poly1305::new(AeadKey::from_slice(key))
        .decrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| CryptoError::AeadAuthenticationFailed.into())
}

// ---------------------------------------------------------------------------
// Identidad y claves
// ---------------------------------------------------------------------------

/// Claves de una persona en un buzón. Cada buzón usa unas distintas.
pub struct SpaceIdentity {
    secret: Zeroizing<[u8; IDENTITY_BYTES]>,
    xwing: MailboxKeypair,
    signing: HybridSigningKeypair,
    verifying_key: HybridVerifyingKey,
    member_id: String,
}

impl SpaceIdentity {
    pub fn generate() -> Result<Self, SpaceError> {
        Self::from_secret(Zeroizing::new(random_bytes::<IDENTITY_BYTES>()?))
    }

    fn from_secret(secret: Zeroizing<[u8; IDENTITY_BYTES]>) -> Result<Self, SpaceError> {
        let part = |index: usize| {
            let mut out = [0_u8; 32];
            out.copy_from_slice(&secret[index * 32..(index + 1) * 32]);
            out
        };
        let signing = HybridSigningKeypair::from_seeds(part(1), part(2));
        let verifying_key = signing.verifying_key();
        let member_id = member_id_for(&verifying_key)?;
        Ok(Self {
            xwing: MailboxKeypair::from_secret_seed(part(0)),
            signing,
            verifying_key,
            member_id,
            secret,
        })
    }

    /// Recupera la identidad guardada con [`Self::to_secret_b64`].
    pub fn from_secret_b64(secret_b64: &str) -> Result<Self, SpaceError> {
        let raw = Zeroizing::new(decode_base64url(secret_b64)?);
        let secret = <[u8; IDENTITY_BYTES]>::try_from(raw.as_slice()).map_err(|_| {
            CryptoError::InvalidLength {
                item: "space_identity".to_string(),
                expected: IDENTITY_BYTES,
                actual: raw.len(),
            }
        })?;
        Self::from_secret(Zeroizing::new(secret))
    }

    pub fn to_secret_b64(&self) -> Zeroizing<String> {
        Zeroizing::new(encode_base64url(self.secret.as_slice()))
    }

    pub fn member_id(&self) -> &str {
        &self.member_id
    }

    /// Token con el que esta persona se identifica ante el servidor.
    pub fn access_token_b64(&self) -> Zeroizing<String> {
        Zeroizing::new(encode_base64url(&self.secret[96..]))
    }

    /// Claves públicas de esta persona, para pedir la entrada.
    pub fn public_keys(&self) -> MemberKeys {
        MemberKeys {
            verifying_key: self.verifying_key.clone(),
            xwing_pubkey_b64: encode_base64url(self.xwing.public_key_bytes()),
            access_token_hash_b64: encode_base64url(&blake3_256(&self.secret[96..])),
        }
    }

    /// Abre las claves de época que una persona encargada ha entregado a esta identidad.
    pub fn open_key_grant(&self, space_id: &str, grant_b64: &str) -> Result<EpochKeys, SpaceError> {
        let sealed = decode_base64url(grant_b64)?;
        let plain = Zeroizing::new(
            self.xwing
                .open_item(&grant_context(space_id, &self.member_id), &sealed)?,
        );
        EpochKeys::from_json(&plain)
    }
}

fn member_id_for(key: &HybridVerifyingKey) -> Result<String, SpaceError> {
    let json = serde_json::to_vec(key).map_err(malformed)?;
    Ok(encode_base64url(&blake3_256(&json)[..ID_BYTES]))
}

fn grant_context(space_id: &str, member_id: &str) -> String {
    format!("space-grant-v1|{space_id}|{member_id}")
}

/// Claves públicas y huella del token de una persona en un buzón.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberKeys {
    pub verifying_key: HybridVerifyingKey,
    pub xwing_pubkey_b64: String,
    pub access_token_hash_b64: String,
}

impl MemberKeys {
    pub fn member_id(&self) -> Result<String, SpaceError> {
        member_id_for(&self.verifying_key)
    }

    fn validate(&self) -> Result<(), SpaceError> {
        if decode_base64url(&self.xwing_pubkey_b64)?.len() != XWING_PUBLIC_KEY_BYTES {
            return Err(CryptoError::InvalidXWingMaterial.into());
        }
        fixed_32(&self.access_token_hash_b64, "access_token_hash").map(|_| ())
    }
}

/// Claves simétricas del buzón, una por época. Cada baja abre una época nueva.
#[derive(Clone, Default)]
pub struct EpochKeys(BTreeMap<u32, Zeroizing<[u8; SYMMETRIC_KEY_BYTES]>>);

impl EpochKeys {
    fn first() -> Result<Self, SpaceError> {
        let mut keys = Self::default();
        keys.add(1)?;
        Ok(keys)
    }

    fn add(&mut self, epoch: u32) -> Result<(), SpaceError> {
        self.0.insert(epoch, Zeroizing::new(random_bytes()?));
        Ok(())
    }

    fn get(&self, epoch: u32) -> Result<&[u8; SYMMETRIC_KEY_BYTES], SpaceError> {
        self.0
            .get(&epoch)
            .map(|key| &**key)
            .ok_or(SpaceError::MissingEpochKey(epoch))
    }

    fn only(&self, epoch: u32) -> Result<Self, SpaceError> {
        let key = Zeroizing::new(*self.get(epoch)?);
        Ok(Self(BTreeMap::from([(epoch, key)])))
    }

    pub fn contains(&self, epoch: u32) -> bool {
        self.0.contains_key(&epoch)
    }

    /// Añade las claves de `other` sin cambiar las que ya se tienen.
    pub fn merge(&mut self, other: Self) {
        for (epoch, key) in other.0 {
            self.0.entry(epoch).or_insert(key);
        }
    }

    pub fn to_json(&self) -> Result<Zeroizing<String>, SpaceError> {
        let plain: BTreeMap<u32, String> = self
            .0
            .iter()
            .map(|(epoch, key)| (*epoch, encode_base64url(key.as_slice())))
            .collect();
        serde_json::to_string(&plain)
            .map(Zeroizing::new)
            .map_err(malformed)
    }

    pub fn from_json(json: &[u8]) -> Result<Self, SpaceError> {
        let plain: BTreeMap<u32, String> = serde_json::from_slice(json).map_err(malformed)?;
        let mut keys = Self::default();
        for (epoch, mut value) in plain {
            keys.0
                .insert(epoch, Zeroizing::new(fixed_32(&value, "epoch_key")?));
            value.zeroize();
        }
        Ok(keys)
    }

    fn grant_to(
        &self,
        space_id: &str,
        member_id: &str,
        xwing_b64: &str,
    ) -> Result<String, SpaceError> {
        let public = decode_base64url(xwing_b64)?;
        let sealed = verify_and_seal_for_mailbox(
            &public,
            &encode_base64url(&blake3_256(&public)),
            &grant_context(space_id, member_id),
            self.to_json()?.as_bytes(),
        )?;
        Ok(encode_base64url(&sealed))
    }
}

/// Texto corto cifrado con la clave de una época: nombres y secreto de la invitación.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedText {
    pub epoch: u32,
    pub sealed_b64: String,
}

impl SealedText {
    fn new(keys: &EpochKeys, epoch: u32, aad: &str, text: &str) -> Result<Self, SpaceError> {
        Ok(Self {
            epoch,
            sealed_b64: encode_base64url(&seal(keys.get(epoch)?, aad.as_bytes(), text.as_bytes())?),
        })
    }

    fn open(&self, keys: &EpochKeys, aad: &str) -> Result<Zeroizing<String>, SpaceError> {
        let plain = open(
            keys.get(self.epoch)?,
            aad.as_bytes(),
            &decode_base64url(&self.sealed_b64)?,
        )?;
        std::str::from_utf8(&plain)
            .map(|text| Zeroizing::new(text.to_string()))
            .map_err(malformed)
    }
}

fn space_name_aad(space_id: &str) -> String {
    format!("space-name-v1|{space_id}")
}

fn member_name_aad(space_id: &str, member_id: &str) -> String {
    format!("space-member-name-v1|{space_id}|{member_id}")
}

fn invite_secret_aad(space_id: &str) -> String {
    format!("space-invite-secret-v1|{space_id}")
}

// ---------------------------------------------------------------------------
// Invitación y petición de entrada
// ---------------------------------------------------------------------------

/// Secreto del enlace `/b/{space_id}#{secreto}`. No llega al servidor ni abre las recetas.
#[derive(Clone)]
pub struct InviteSecret(Zeroizing<[u8; 32]>);

/// Lo que ve quien abre un enlace de invitación.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteInfo {
    pub space_name: String,
    pub invited_by: String,
    /// Huella del primer apunte del registro: fija qué buzón es.
    pub genesis_hash_b64: String,
}

/// Petición de entrada que lee una persona encargada.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinRequest {
    pub name: String,
    pub keys: MemberKeys,
}

impl InviteSecret {
    fn generate() -> Result<Self, SpaceError> {
        Ok(Self(Zeroizing::new(random_bytes()?)))
    }

    pub fn from_base64url(fragment: &str) -> Result<Self, SpaceError> {
        fixed_32(fragment, "invite_secret")
            .map(|raw| Self(Zeroizing::new(raw)))
            .map_err(|_| SpaceError::InvalidInvite)
    }

    pub fn to_base64url(&self) -> Zeroizing<String> {
        Zeroizing::new(encode_base64url(self.0.as_slice()))
    }

    pub fn link(&self, base_origin: &str, space_id: &str) -> Zeroizing<String> {
        Zeroizing::new(format!(
            "{}/b/{space_id}#{}",
            base_origin.trim_end_matches('/'),
            *self.to_base64url()
        ))
    }

    fn key(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(blake3::derive_key(INVITE_KEY_CONTEXT, self.0.as_slice()))
    }

    fn token(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(blake3::derive_key(INVITE_TOKEN_CONTEXT, self.0.as_slice()))
    }

    /// Token que acredita ante el servidor que se tiene el enlace vigente.
    pub fn token_b64(&self) -> Zeroizing<String> {
        Zeroizing::new(encode_base64url(self.token().as_slice()))
    }

    fn seal_json<T: Serialize>(&self, aad: &str, value: &T) -> Result<String, SpaceError> {
        let plain = serde_json::to_vec(value).map_err(malformed)?;
        Ok(encode_base64url(&seal(
            &self.key(),
            aad.as_bytes(),
            &plain,
        )?))
    }

    fn open_json<T: serde::de::DeserializeOwned>(
        &self,
        aad: &str,
        sealed_b64: &str,
    ) -> Result<T, SpaceError> {
        let sealed = decode_base64url(sealed_b64).map_err(|_| SpaceError::InvalidInvite)?;
        let plain =
            open(&self.key(), aad.as_bytes(), &sealed).map_err(|_| SpaceError::InvalidInvite)?;
        serde_json::from_slice(&plain).map_err(malformed)
    }

    pub fn open_info(&self, space_id: &str, info_b64: &str) -> Result<InviteInfo, SpaceError> {
        self.open_json(&format!("space-invite-info-v1|{space_id}"), info_b64)
    }

    /// Cifra la petición de entrada de `identity` con el nombre que verán los demás.
    pub fn seal_request(
        &self,
        space_id: &str,
        identity: &SpaceIdentity,
        name: &str,
    ) -> Result<String, SpaceError> {
        let request = JoinRequest {
            name: clean_name(name)?,
            keys: identity.public_keys(),
        };
        self.seal_json(&format!("space-request-v1|{space_id}"), &request)
    }

    pub fn open_request(
        &self,
        space_id: &str,
        sealed_b64: &str,
    ) -> Result<JoinRequest, SpaceError> {
        let mut request: JoinRequest =
            self.open_json(&format!("space-request-v1|{space_id}"), sealed_b64)?;
        request.keys.validate()?;
        request.name = clean_name(&request.name)?;
        Ok(request)
    }
}

/// Separa `https://…/b/{space_id}#{secreto}`. El texto puede llevar más palabras alrededor.
pub fn parse_space_invite(text: &str) -> Option<(String, InviteSecret)> {
    text.split_whitespace().find_map(|word| {
        let (path, fragment) = word.split_once('#')?;
        let (_, id) = path.rsplit_once("/b/")?;
        let fragment: String = fragment
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            .collect();
        let secret = InviteSecret::from_base64url(&fragment).ok()?;
        is_space_id(id).then(|| (id.to_string(), secret))
    })
}

/// Parte pública de la invitación vigente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteRecord {
    pub token_hash_b64: String,
    /// [`InviteInfo`] cifrado con el secreto del enlace.
    pub info_b64: String,
    /// Secreto del enlace cifrado para los miembros.
    pub secret: SealedText,
}

// ---------------------------------------------------------------------------
// Registro de miembros
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberCard {
    pub keys: MemberKeys,
    pub name: SealedText,
}

/// Cambios que se apuntan en el registro del buzón.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum SpaceAction {
    Found {
        founder: MemberCard,
        name: SealedText,
    },
    SetInvite {
        invite: InviteRecord,
    },
    Admit {
        member: MemberCard,
        grant_b64: String,
    },
    SetAdmin {
        member_id: String,
        admin: bool,
    },
    Rename {
        name: SealedText,
    },
    /// Saca a una persona y abre una época nueva para las que quedan.
    Remove {
        member_id: String,
        epoch: u32,
        grants: BTreeMap<String, String>,
    },
    /// Quien firma sale por su cuenta. Una persona encargada abre después la época nueva.
    Leave {},
    Rekey {
        epoch: u32,
        grants: BTreeMap<String, String>,
    },
    Close {},
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceEventBody {
    pub space_id: String,
    pub seq: u64,
    pub prev_hash_b64: String,
    pub signer: String,
    pub at: i64,
    #[serde(flatten)]
    pub action: SpaceAction,
}

/// Apunte firmado. `body` es el JSON exacto que se firmó.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedSpaceEvent {
    pub body: String,
    pub signature: HybridSignature,
}

impl SignedSpaceEvent {
    pub fn parse_body(&self) -> Result<SpaceEventBody, SpaceError> {
        serde_json::from_str(&self.body).map_err(malformed)
    }

    pub fn hash_b64(&self) -> String {
        encode_base64url(&blake3_256(self.body.as_bytes()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceMember {
    pub card: MemberCard,
    pub admin: bool,
    /// Lo es o lo fue. Las recetas que retiró entonces siguen retiradas.
    pub ever_admin: bool,
    pub active: bool,
    /// Última época en la que pudo firmar recetas, si ya no está.
    pub last_epoch: Option<u32>,
}

/// Estado del buzón tras aplicar su registro en orden.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceState {
    pub space_id: String,
    pub seq: u64,
    pub head_hash_b64: String,
    pub genesis_hash_b64: String,
    pub founder_id: String,
    pub name: SealedText,
    pub epoch: u32,
    pub members: BTreeMap<String, SpaceMember>,
    pub invite: Option<InviteRecord>,
    /// Alguien ha salido y falta abrir una época nueva.
    pub needs_rekey: bool,
    pub closed: bool,
}

/// Buzón recién creado.
pub struct FoundedSpace {
    pub state: SpaceState,
    pub event: SignedSpaceEvent,
    pub keys: EpochKeys,
}

fn sign_body(
    identity: &SpaceIdentity,
    body: &SpaceEventBody,
) -> Result<SignedSpaceEvent, SpaceError> {
    let body = serde_json::to_string(body).map_err(malformed)?;
    let signature = identity
        .signing
        .sign(&[EVENT_DOMAIN, body.as_bytes()].concat());
    Ok(SignedSpaceEvent { body, signature })
}

fn verify_event(key: &HybridVerifyingKey, event: &SignedSpaceEvent) -> Result<(), SpaceError> {
    key.verify(
        &[EVENT_DOMAIN, event.body.as_bytes()].concat(),
        &event.signature,
    )
    .map_err(SpaceError::from)
}

impl SpaceState {
    /// Crea un buzón con `identity` como primera persona encargada.
    pub fn found(
        identity: &SpaceIdentity,
        space_name: &str,
        member_name: &str,
        at: i64,
    ) -> Result<FoundedSpace, SpaceError> {
        let space_id = random_id()?;
        let keys = EpochKeys::first()?;
        let body = SpaceEventBody {
            seq: 1,
            prev_hash_b64: String::new(),
            signer: identity.member_id.clone(),
            at,
            action: SpaceAction::Found {
                founder: MemberCard {
                    keys: identity.public_keys(),
                    name: SealedText::new(
                        &keys,
                        1,
                        &member_name_aad(&space_id, &identity.member_id),
                        &clean_name(member_name)?,
                    )?,
                },
                name: SealedText::new(
                    &keys,
                    1,
                    &space_name_aad(&space_id),
                    &clean_name(space_name)?,
                )?,
            },
            space_id,
        };
        let event = sign_body(identity, &body)?;
        Ok(FoundedSpace {
            state: Self::from_genesis(&event)?,
            event,
            keys,
        })
    }

    /// Empieza el estado a partir del primer apunte.
    pub fn from_genesis(event: &SignedSpaceEvent) -> Result<Self, SpaceError> {
        let body = event.parse_body()?;
        let SpaceAction::Found { founder, name } = body.action else {
            return Err(SpaceError::BrokenChain);
        };
        founder.keys.validate()?;
        if body.seq != 1
            || !body.prev_hash_b64.is_empty()
            || !is_space_id(&body.space_id)
            || founder.keys.member_id()? != body.signer
            || name.epoch != 1
            || founder.name.epoch != 1
        {
            return Err(SpaceError::BrokenChain);
        }
        verify_event(&founder.keys.verifying_key, event)?;
        let hash = event.hash_b64();
        Ok(Self {
            space_id: body.space_id,
            seq: 1,
            head_hash_b64: hash.clone(),
            genesis_hash_b64: hash,
            founder_id: body.signer.clone(),
            name,
            epoch: 1,
            members: BTreeMap::from([(
                body.signer,
                SpaceMember {
                    card: founder,
                    admin: true,
                    ever_admin: true,
                    active: true,
                    last_epoch: None,
                },
            )]),
            invite: None,
            needs_rekey: false,
            closed: false,
        })
    }

    pub fn active_member(&self, member_id: &str) -> Option<&SpaceMember> {
        self.members.get(member_id).filter(|member| member.active)
    }

    pub fn active_count(&self) -> usize {
        self.members.values().filter(|member| member.active).count()
    }

    pub fn is_admin(&self, member_id: &str) -> bool {
        self.active_member(member_id)
            .is_some_and(|member| member.admin)
    }

    /// Cierra el buzón quien lo creó. Si ya no está, cualquier persona encargada.
    pub fn can_close(&self, member_id: &str) -> bool {
        self.is_admin(member_id)
            && (member_id == self.founder_id || self.active_member(&self.founder_id).is_none())
    }

    fn check_grants(
        &self,
        epoch: u32,
        grants: &BTreeMap<String, String>,
        leaving: Option<&str>,
    ) -> Result<(), SpaceError> {
        let expected = self
            .members
            .iter()
            .filter(|(id, member)| member.active && Some(id.as_str()) != leaving)
            .map(|(id, _)| id);
        if self.epoch.checked_add(1) != Some(epoch) || !expected.eq(grants.keys()) {
            return Err(SpaceError::Malformed(
                "la época o el reparto de claves no corresponde a los miembros".to_string(),
            ));
        }
        Ok(())
    }

    fn check_text_epoch(&self, text: &SealedText) -> Result<(), SpaceError> {
        if text.epoch == self.epoch {
            Ok(())
        } else {
            Err(SpaceError::Malformed("texto de otra época".to_string()))
        }
    }

    /// Comprueba firma, orden y permiso de `event` y lo aplica. Si falla, el estado no cambia.
    pub fn apply(&mut self, event: &SignedSpaceEvent) -> Result<SpaceEventBody, SpaceError> {
        let body = event.parse_body()?;
        if self.closed {
            return Err(SpaceError::Closed);
        }
        let expected = self.seq.saturating_add(1);
        if body.seq != expected || body.seq > SPACE_MAX_EVENTS {
            return Err(SpaceError::OutOfOrder {
                expected,
                actual: body.seq,
            });
        }
        if body.space_id != self.space_id || body.prev_hash_b64 != self.head_hash_b64 {
            return Err(SpaceError::BrokenChain);
        }
        let signer = self
            .active_member(&body.signer)
            .ok_or(SpaceError::NotAMember)?;
        verify_event(&signer.card.keys.verifying_key, event)?;
        if !signer.admin && !matches!(body.action, SpaceAction::Leave {}) {
            return Err(SpaceError::NotAllowed);
        }

        let mut next = self.clone();
        next.apply_action(&body)?;
        next.seq = body.seq;
        next.head_hash_b64 = event.hash_b64();
        *self = next;
        Ok(body)
    }

    fn apply_action(&mut self, body: &SpaceEventBody) -> Result<(), SpaceError> {
        match &body.action {
            SpaceAction::Found { .. } => return Err(SpaceError::BrokenChain),
            SpaceAction::SetInvite { invite } => {
                fixed_32(&invite.token_hash_b64, "invite_token_hash")?;
                self.check_text_epoch(&invite.secret)?;
                self.invite = Some(invite.clone());
            }
            SpaceAction::Admit { member, .. } => {
                member.keys.validate()?;
                self.check_text_epoch(&member.name)?;
                if self.active_count() >= SPACE_MAX_MEMBERS {
                    return Err(SpaceError::Full {
                        max: SPACE_MAX_MEMBERS,
                    });
                }
                let id = member.keys.member_id()?;
                // Quien salió vuelve con otra identidad: así sus claves antiguas no reviven.
                if self.members.contains_key(&id) {
                    return Err(SpaceError::NotAllowed);
                }
                self.members.insert(
                    id,
                    SpaceMember {
                        card: member.clone(),
                        admin: false,
                        ever_admin: false,
                        active: true,
                        last_epoch: None,
                    },
                );
            }
            SpaceAction::SetAdmin { member_id, admin } => {
                let others = self
                    .members
                    .iter()
                    .any(|(id, member)| id != member_id && member.active && member.admin);
                if !admin && !others {
                    return Err(SpaceError::LastAdmin);
                }
                let member = self
                    .members
                    .get_mut(member_id)
                    .filter(|member| member.active)
                    .ok_or(SpaceError::NotAMember)?;
                member.admin = *admin;
                member.ever_admin |= *admin;
            }
            SpaceAction::Rename { name } => {
                self.check_text_epoch(name)?;
                self.name = name.clone();
            }
            SpaceAction::Remove {
                member_id,
                epoch,
                grants,
            } => {
                if *member_id == body.signer {
                    return Err(SpaceError::NotAllowed);
                }
                self.check_grants(*epoch, grants, Some(member_id))?;
                self.deactivate(member_id)?;
                self.epoch = *epoch;
                self.needs_rekey = false;
            }
            SpaceAction::Leave {} => {
                let mut others = self
                    .members
                    .iter()
                    .filter(|(id, member)| **id != body.signer && member.active)
                    .peekable();
                if others.peek().is_none() {
                    self.closed = true;
                } else if !others.any(|(_, member)| member.admin) {
                    return Err(SpaceError::LastAdmin);
                }
                self.deactivate(&body.signer)?;
                self.needs_rekey = !self.closed;
            }
            SpaceAction::Rekey { epoch, grants } => {
                self.check_grants(*epoch, grants, None)?;
                self.epoch = *epoch;
                self.needs_rekey = false;
            }
            SpaceAction::Close {} => {
                if !self.can_close(&body.signer) {
                    return Err(SpaceError::NotAllowed);
                }
                self.closed = true;
            }
        }
        Ok(())
    }

    fn deactivate(&mut self, member_id: &str) -> Result<(), SpaceError> {
        let epoch = self.epoch;
        let member = self
            .members
            .get_mut(member_id)
            .filter(|member| member.active)
            .ok_or(SpaceError::NotAMember)?;
        member.active = false;
        member.admin = false;
        member.last_epoch = Some(epoch);
        Ok(())
    }

    /// Firma `action`, comprueba que se admite y la aplica a este estado.
    fn commit(
        &mut self,
        identity: &SpaceIdentity,
        action: SpaceAction,
        at: i64,
    ) -> Result<SignedSpaceEvent, SpaceError> {
        let event = sign_body(
            identity,
            &SpaceEventBody {
                space_id: self.space_id.clone(),
                seq: self.seq.saturating_add(1),
                prev_hash_b64: self.head_hash_b64.clone(),
                signer: identity.member_id.clone(),
                at,
                action,
            },
        )?;
        self.apply(&event)?;
        Ok(event)
    }

    /// Crea un enlace de invitación nuevo y anula el anterior.
    pub fn renew_invite(
        &mut self,
        identity: &SpaceIdentity,
        keys: &EpochKeys,
        at: i64,
    ) -> Result<(SignedSpaceEvent, InviteSecret), SpaceError> {
        let secret = InviteSecret::generate()?;
        let info = InviteInfo {
            space_name: self.space_name(keys)?,
            invited_by: self.member_name(&identity.member_id, keys)?,
            genesis_hash_b64: self.genesis_hash_b64.clone(),
        };
        let invite = InviteRecord {
            token_hash_b64: encode_base64url(&blake3_256(secret.token().as_slice())),
            info_b64: secret
                .seal_json(&format!("space-invite-info-v1|{}", self.space_id), &info)?,
            secret: SealedText::new(
                keys,
                self.epoch,
                &invite_secret_aad(&self.space_id),
                &secret.to_base64url(),
            )?,
        };
        let event = self.commit(identity, SpaceAction::SetInvite { invite }, at)?;
        Ok((event, secret))
    }

    /// Secreto del enlace vigente, para volver a compartirlo o leer las peticiones.
    pub fn invite_secret(&self, keys: &EpochKeys) -> Result<Option<InviteSecret>, SpaceError> {
        self.invite
            .as_ref()
            .map(|invite| {
                let text = invite
                    .secret
                    .open(keys, &invite_secret_aad(&self.space_id))?;
                InviteSecret::from_base64url(&text)
            })
            .transpose()
    }

    pub fn admit(
        &mut self,
        identity: &SpaceIdentity,
        keys: &EpochKeys,
        request: &JoinRequest,
        at: i64,
    ) -> Result<SignedSpaceEvent, SpaceError> {
        let member_id = request.keys.member_id()?;
        let action = SpaceAction::Admit {
            grant_b64: keys.grant_to(&self.space_id, &member_id, &request.keys.xwing_pubkey_b64)?,
            member: MemberCard {
                keys: request.keys.clone(),
                name: SealedText::new(
                    keys,
                    self.epoch,
                    &member_name_aad(&self.space_id, &member_id),
                    &clean_name(&request.name)?,
                )?,
            },
        };
        self.commit(identity, action, at)
    }

    pub fn set_admin(
        &mut self,
        identity: &SpaceIdentity,
        member_id: &str,
        admin: bool,
        at: i64,
    ) -> Result<SignedSpaceEvent, SpaceError> {
        let member_id = member_id.to_string();
        self.commit(identity, SpaceAction::SetAdmin { member_id, admin }, at)
    }

    pub fn rename(
        &mut self,
        identity: &SpaceIdentity,
        keys: &EpochKeys,
        name: &str,
        at: i64,
    ) -> Result<SignedSpaceEvent, SpaceError> {
        let name = SealedText::new(
            keys,
            self.epoch,
            &space_name_aad(&self.space_id),
            &clean_name(name)?,
        )?;
        self.commit(identity, SpaceAction::Rename { name }, at)
    }

    fn next_epoch(
        &self,
        keys: &EpochKeys,
        leaving: Option<&str>,
    ) -> Result<(u32, EpochKeys, BTreeMap<String, String>), SpaceError> {
        let epoch = self.epoch.saturating_add(1);
        let mut next = keys.clone();
        next.add(epoch)?;
        let fresh = next.only(epoch)?;
        let grants = self
            .members
            .iter()
            .filter(|(id, member)| member.active && Some(id.as_str()) != leaving)
            .map(|(id, member)| {
                fresh
                    .grant_to(&self.space_id, id, &member.card.keys.xwing_pubkey_b64)
                    .map(|grant| (id.clone(), grant))
            })
            .collect::<Result<_, _>>()?;
        Ok((epoch, next, grants))
    }

    /// Saca a `member_id`. Devuelve también las claves con la época nueva.
    pub fn remove(
        &mut self,
        identity: &SpaceIdentity,
        keys: &EpochKeys,
        member_id: &str,
        at: i64,
    ) -> Result<(SignedSpaceEvent, EpochKeys), SpaceError> {
        let (epoch, next, grants) = self.next_epoch(keys, Some(member_id))?;
        let member_id = member_id.to_string();
        let event = self.commit(
            identity,
            SpaceAction::Remove {
                member_id,
                epoch,
                grants,
            },
            at,
        )?;
        Ok((event, next))
    }

    /// Abre una época nueva después de que alguien haya salido.
    pub fn rekey(
        &mut self,
        identity: &SpaceIdentity,
        keys: &EpochKeys,
        at: i64,
    ) -> Result<(SignedSpaceEvent, EpochKeys), SpaceError> {
        let (epoch, next, grants) = self.next_epoch(keys, None)?;
        let event = self.commit(identity, SpaceAction::Rekey { epoch, grants }, at)?;
        Ok((event, next))
    }

    pub fn leave(
        &mut self,
        identity: &SpaceIdentity,
        at: i64,
    ) -> Result<SignedSpaceEvent, SpaceError> {
        self.commit(identity, SpaceAction::Leave {}, at)
    }

    pub fn close(
        &mut self,
        identity: &SpaceIdentity,
        at: i64,
    ) -> Result<SignedSpaceEvent, SpaceError> {
        self.commit(identity, SpaceAction::Close {}, at)
    }

    pub fn space_name(&self, keys: &EpochKeys) -> Result<String, SpaceError> {
        let text = self.name.open(keys, &space_name_aad(&self.space_id))?;
        clean_name(&text)
    }

    pub fn member_name(&self, member_id: &str, keys: &EpochKeys) -> Result<String, SpaceError> {
        let member = self.members.get(member_id).ok_or(SpaceError::NotAMember)?;
        let text = member
            .card
            .name
            .open(keys, &member_name_aad(&self.space_id, member_id))?;
        clean_name(&text)
    }

    // -----------------------------------------------------------------------
    // Recetas
    // -----------------------------------------------------------------------

    /// Cifra y firma una versión de una receta. `previous` es la versión que sustituye.
    pub fn seal_recipe(
        &self,
        identity: &SpaceIdentity,
        keys: &EpochKeys,
        recipe_id: &str,
        previous: Option<&SpaceRecipeHeader>,
        bundle: &ShareBundleV1,
        at: i64,
    ) -> Result<(SignedSpaceRecipe, Vec<u8>), SpaceError> {
        bundle.validate().map_err(malformed)?;
        if bundle.recipes.len() != 1 {
            return Err(SpaceError::Malformed(
                "cada envío lleva una sola receta".to_string(),
            ));
        }
        let version = previous.map_or(1, |header| header.version.saturating_add(1));
        let plain = Zeroizing::new(serde_json::to_vec(bundle).map_err(malformed)?);
        let blob = seal(
            keys.get(self.epoch)?,
            &recipe_aad(
                &self.space_id,
                recipe_id,
                version,
                self.epoch,
                &identity.member_id,
            ),
            &compress_zstd(&plain)?,
        )?;
        let header = SpaceRecipeHeader {
            space_id: self.space_id.clone(),
            recipe_id: recipe_id.to_string(),
            version,
            epoch: self.epoch,
            author: identity.member_id.clone(),
            signer: identity.member_id.clone(),
            blob_hash_b64: encode_base64url(&blake3_256(&blob)),
            deleted: false,
            at,
        };
        let signed = sign_recipe(identity, &header)?;
        self.verify_recipe(&signed, previous)?;
        Ok((signed, blob))
    }

    /// Firma la retirada de una receta: la puede firmar su autor o una persona encargada.
    pub fn retire_recipe(
        &self,
        identity: &SpaceIdentity,
        previous: &SpaceRecipeHeader,
        at: i64,
    ) -> Result<SignedSpaceRecipe, SpaceError> {
        let header = SpaceRecipeHeader {
            version: previous.version.saturating_add(1),
            epoch: self.epoch,
            signer: identity.member_id.clone(),
            blob_hash_b64: String::new(),
            deleted: true,
            at,
            ..previous.clone()
        };
        let signed = sign_recipe(identity, &header)?;
        self.verify_recipe(&signed, Some(previous))?;
        Ok(signed)
    }

    /// Comprueba que `recipe` puede sustituir a `previous`: firma, autor, permiso y versión.
    ///
    /// Con `previous: None` se admite cualquier versión, porque quien entra después no ha visto las
    /// anteriores. El servidor tiene que exigir además que la primera sea la 1.
    pub fn verify_recipe(
        &self,
        recipe: &SignedSpaceRecipe,
        previous: Option<&SpaceRecipeHeader>,
    ) -> Result<SpaceRecipeHeader, SpaceError> {
        let header = recipe.parse_header()?;
        if header.space_id != self.space_id
            || !is_space_id(&header.recipe_id)
            || header.version == 0
        {
            return Err(SpaceError::BrokenChain);
        }
        if let Some(previous) = previous {
            if previous.recipe_id != header.recipe_id || previous.author != header.author {
                return Err(SpaceError::NotAllowed);
            }
            if previous.deleted
                || header.version <= previous.version
                || header.epoch < previous.epoch
            {
                return Err(SpaceError::OutOfOrder {
                    expected: previous.version.saturating_add(1),
                    actual: header.version,
                });
            }
        }
        if !self.members.contains_key(&header.author) {
            return Err(SpaceError::NotAMember);
        }
        let signer = self
            .members
            .get(&header.signer)
            .ok_or(SpaceError::NotAMember)?;
        // Quien salió no puede firmar nada con una época posterior a su baja.
        if header.epoch == 0 || header.epoch > signer.last_epoch.unwrap_or(self.epoch) {
            return Err(SpaceError::NotAMember);
        }
        // Los móviles pueden ver la retirada cuando quien la firmó ya no es persona encargada. Que lo
        // sea en el momento de firmar lo comprueba el servidor.
        if header.signer != header.author && !(header.deleted && signer.ever_admin) {
            return Err(SpaceError::NotAllowed);
        }
        signer
            .card
            .keys
            .verifying_key
            .verify(
                &[RECIPE_DOMAIN, recipe.header.as_bytes()].concat(),
                &recipe.signature,
            )
            .map_err(SpaceError::from)?;
        Ok(header)
    }
}

// ---------------------------------------------------------------------------
// Recetas del buzón
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceRecipeHeader {
    pub space_id: String,
    pub recipe_id: String,
    pub version: u64,
    pub epoch: u32,
    pub author: String,
    pub signer: String,
    /// Huella del contenido cifrado. Vacía si la receta se ha retirado.
    pub blob_hash_b64: String,
    pub deleted: bool,
    pub at: i64,
}

/// Cabecera firmada de una receta. `header` es el JSON exacto que se firmó.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedSpaceRecipe {
    pub header: String,
    pub signature: HybridSignature,
}

impl SignedSpaceRecipe {
    pub fn parse_header(&self) -> Result<SpaceRecipeHeader, SpaceError> {
        serde_json::from_str(&self.header).map_err(malformed)
    }
}

fn recipe_aad(space_id: &str, recipe_id: &str, version: u64, epoch: u32, author: &str) -> Vec<u8> {
    format!("space-recipe-v1|{space_id}|{recipe_id}|{version}|{epoch}|{author}").into_bytes()
}

fn sign_recipe(
    identity: &SpaceIdentity,
    header: &SpaceRecipeHeader,
) -> Result<SignedSpaceRecipe, SpaceError> {
    let header = serde_json::to_string(header).map_err(malformed)?;
    let signature = identity
        .signing
        .sign(&[RECIPE_DOMAIN, header.as_bytes()].concat());
    Ok(SignedSpaceRecipe { header, signature })
}

impl SpaceRecipeHeader {
    /// Comprueba que `blob` es el contenido que se firmó, sin descifrarlo.
    pub fn check_blob(&self, blob: &[u8]) -> Result<(), SpaceError> {
        if self.deleted || encode_base64url(&blake3_256(blob)) != self.blob_hash_b64 {
            return Err(CryptoError::IntegrityHashMismatch.into());
        }
        Ok(())
    }

    /// Descifra el contenido de una cabecera ya comprobada con [`SpaceState::verify_recipe`].
    pub fn open_blob(&self, keys: &EpochKeys, blob: &[u8]) -> Result<ShareBundleV1, SpaceError> {
        self.check_blob(blob)?;
        let compressed = open(
            keys.get(self.epoch)?,
            &recipe_aad(
                &self.space_id,
                &self.recipe_id,
                self.version,
                self.epoch,
                &self.author,
            ),
            blob,
        )?;
        let plain = Zeroizing::new(decompress_zstd_bounded(
            &compressed,
            MAX_DECOMPRESSED_SHARE_BYTES,
        )?);
        let bundle: ShareBundleV1 = serde_json::from_slice(&plain).map_err(malformed)?;
        bundle.validate().map_err(malformed)?;
        if bundle.recipes.len() != 1 {
            return Err(SpaceError::Malformed(
                "cada envío lleva una sola receta".to_string(),
            ));
        }
        Ok(bundle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use recetario_domain::{RecipeDocV1, SharedRecipeEntry};

    const NOW: i64 = 1_800_000_000;

    fn bundle(title: &str) -> ShareBundleV1 {
        let doc = RecipeDocV1 {
            title: title.to_string(),
            ..crate::sharing::tests::realistic_recipe(3, 2)
        };
        ShareBundleV1::pack(
            None,
            None,
            vec![SharedRecipeEntry {
                doc,
                cover_webp: None,
            }],
            NOW,
        )
    }

    struct Person {
        identity: SpaceIdentity,
        keys: EpochKeys,
    }

    /// Buzón con Victor como creador y Rosa y Lola dentro, más el registro completo.
    fn family() -> (
        SpaceState,
        Vec<SignedSpaceEvent>,
        Person,
        Person,
        Person,
        InviteSecret,
    ) {
        let victor = SpaceIdentity::generate().expect("identidad");
        let founded =
            SpaceState::found(&victor, "  Familia   Zaragoza ", "Victor", NOW).expect("crear");
        let (mut state, keys) = (founded.state, founded.keys);
        let mut log = vec![founded.event];
        let (event, secret) = state.renew_invite(&victor, &keys, NOW).expect("invitar");
        log.push(event);
        let join = |name: &str, state: &mut SpaceState, log: &mut Vec<SignedSpaceEvent>| {
            let identity = SpaceIdentity::generate().expect("identidad");
            let sealed = secret
                .seal_request(&state.space_id, &identity, name)
                .expect("petición");
            let request = secret
                .open_request(&state.space_id, &sealed)
                .expect("leer petición");
            let event = state.admit(&victor, &keys, &request, NOW).expect("aceptar");
            let SpaceAction::Admit { grant_b64, .. } = event.parse_body().expect("cuerpo").action
            else {
                panic!("se esperaba un alta");
            };
            log.push(event);
            let keys = identity
                .open_key_grant(&state.space_id, &grant_b64)
                .expect("claves");
            Person { identity, keys }
        };
        let rosa = join("Rosa", &mut state, &mut log);
        let lola = join("Lola", &mut state, &mut log);
        (
            state,
            log,
            Person {
                identity: victor,
                keys,
            },
            rosa,
            lola,
            secret,
        )
    }

    fn replay(log: &[SignedSpaceEvent]) -> SpaceState {
        let mut state = SpaceState::from_genesis(&log[0]).expect("primer apunte");
        for event in &log[1..] {
            state.apply(event).expect("apunte");
        }
        state
    }

    #[test]
    fn a_guest_sees_the_name_and_reads_the_recipes_after_being_admitted() {
        let (state, log, victor, rosa, _, secret) = family();
        let link = secret.link("https://cocinametu.es/", &state.space_id);
        let (id, parsed) =
            parse_space_invite(&format!("Entra aquí: {} ¡gracias!", *link)).expect("enlace");
        assert_eq!(id, state.space_id);
        let info = parsed
            .open_info(&id, &state.invite.as_ref().expect("invitación").info_b64)
            .expect("info");
        assert_eq!(info.space_name, "Familia Zaragoza");
        assert_eq!(info.invited_by, "Victor");
        assert_eq!(info.genesis_hash_b64, log[0].hash_b64());

        let seen_by_rosa = replay(&log);
        assert_eq!(seen_by_rosa, state);
        assert_eq!(
            seen_by_rosa.space_name(&rosa.keys).expect("nombre"),
            "Familia Zaragoza"
        );
        assert_eq!(
            seen_by_rosa
                .member_name(victor.identity.member_id(), &rosa.keys)
                .expect("nombre"),
            "Victor"
        );

        let recipe_id = generate_space_recipe_id().expect("id");
        let (signed, blob) = state
            .seal_recipe(
                &victor.identity,
                &victor.keys,
                &recipe_id,
                None,
                &bundle("Arroz al horno"),
                NOW,
            )
            .expect("subir");
        let header = seen_by_rosa.verify_recipe(&signed, None).expect("válida");
        let opened = header.open_blob(&rosa.keys, &blob).expect("abrir");
        assert_eq!(opened.recipes[0].doc.title, "Arroz al horno");
        let text = format!("{}{}", log[0].body, signed.header);
        assert!(!text.contains("Zaragoza") && !text.contains("Victor") && !text.contains("Arroz"));
    }

    #[test]
    fn identity_and_keys_survive_being_saved() {
        let identity = SpaceIdentity::generate().expect("identidad");
        let again = SpaceIdentity::from_secret_b64(&identity.to_secret_b64()).expect("recuperar");
        assert_eq!(again.public_keys(), identity.public_keys());
        assert_eq!(*again.access_token_b64(), *identity.access_token_b64());
        let (state, _, victor, ..) = family();
        let keys =
            EpochKeys::from_json(victor.keys.to_json().expect("json").as_bytes()).expect("claves");
        assert_eq!(state.space_name(&keys).expect("nombre"), "Familia Zaragoza");
    }

    #[test]
    fn only_the_author_changes_a_recipe_and_an_admin_can_retire_it() {
        let (mut state, _, victor, rosa, lola, _) = family();
        let id = generate_space_recipe_id().expect("id");
        let (v1, _) = state
            .seal_recipe(&rosa.identity, &rosa.keys, &id, None, &bundle("Flan"), NOW)
            .expect("subir");
        let h1 = state.verify_recipe(&v1, None).expect("v1");
        // Ni siquiera quien creó el buzón puede corregir la receta de otra persona.
        for other in [&victor, &lola] {
            assert_eq!(
                state
                    .seal_recipe(
                        &other.identity,
                        &other.keys,
                        &id,
                        Some(&h1),
                        &bundle("Otro"),
                        NOW
                    )
                    .err(),
                Some(SpaceError::NotAllowed)
            );
        }
        let (v2, _) = state
            .seal_recipe(
                &rosa.identity,
                &rosa.keys,
                &id,
                Some(&h1),
                &bundle("Flan de huevo"),
                NOW,
            )
            .expect("corregir");
        let h2 = state.verify_recipe(&v2, Some(&h1)).expect("v2");
        assert!(matches!(
            state.verify_recipe(&v1, Some(&h2)),
            Err(SpaceError::OutOfOrder { .. })
        ));
        assert_eq!(
            state.retire_recipe(&lola.identity, &h2, NOW).err(),
            Some(SpaceError::NotAllowed)
        );
        state
            .set_admin(&victor.identity, lola.identity.member_id(), true, NOW)
            .expect("nombrar");
        let gone = state
            .retire_recipe(&lola.identity, &h2, NOW)
            .expect("quitar");
        let h3 = state.verify_recipe(&gone, Some(&h2)).expect("retirada");
        // Si Lola deja de ser encargada, lo que quitó sigue quitado.
        state
            .set_admin(&victor.identity, lola.identity.member_id(), false, NOW)
            .expect("quitar cargo");
        state.verify_recipe(&gone, Some(&h2)).expect("retirada");
        assert!(state
            .seal_recipe(
                &rosa.identity,
                &rosa.keys,
                &id,
                Some(&h3),
                &bundle("Flan"),
                NOW
            )
            .is_err());
    }

    #[test]
    fn a_removed_person_cannot_read_or_sign_what_comes_after() {
        let (mut state, _, victor, rosa, lola, secret) = family();
        let (event, keys) = state
            .remove(
                &victor.identity,
                &victor.keys,
                rosa.identity.member_id(),
                NOW,
            )
            .expect("sacar");
        let SpaceAction::Remove { grants, .. } = event.parse_body().expect("cuerpo").action else {
            panic!("se esperaba una baja");
        };
        assert!(!grants.contains_key(rosa.identity.member_id()));
        let lola_grant = &grants[lola.identity.member_id()];
        assert!(rosa
            .identity
            .open_key_grant(&state.space_id, lola_grant)
            .is_err());
        let mut lola_keys = lola.keys.clone();
        lola_keys.merge(
            lola.identity
                .open_key_grant(&state.space_id, lola_grant)
                .expect("clave nueva"),
        );

        let id = generate_space_recipe_id().expect("id");
        let (signed, blob) = state
            .seal_recipe(&victor.identity, &keys, &id, None, &bundle("Gachas"), NOW)
            .expect("subir");
        let header = state.verify_recipe(&signed, None).expect("válida");
        header.open_blob(&lola_keys, &blob).expect("Lola la lee");
        assert!(matches!(
            header.open_blob(&rosa.keys, &blob),
            Err(SpaceError::MissingEpochKey(2))
        ));
        let mut stolen = rosa.keys.clone();
        stolen.merge(keys.clone());
        assert_eq!(
            state
                .seal_recipe(
                    &rosa.identity,
                    &stolen,
                    &generate_space_recipe_id().expect("id"),
                    None,
                    &bundle("Intrusa"),
                    NOW
                )
                .err(),
            Some(SpaceError::NotAMember)
        );
        // Con las mismas claves no vuelve a entrar; con otras, sí.
        let same = JoinRequest {
            name: "Rosa".to_string(),
            keys: rosa.identity.public_keys(),
        };
        assert_eq!(
            state.admit(&victor.identity, &keys, &same, NOW).err(),
            Some(SpaceError::NotAllowed)
        );
        let fresh = SpaceIdentity::generate().expect("identidad");
        let sealed = secret
            .seal_request(&state.space_id, &fresh, "Rosa")
            .expect("petición");
        let request = secret.open_request(&state.space_id, &sealed).expect("leer");
        state
            .admit(&victor.identity, &keys, &request, NOW)
            .expect("vuelve");
    }

    #[test]
    fn members_without_the_role_cannot_manage_the_space() {
        let (mut state, _, victor, rosa, lola, _) = family();
        let before = state.clone();
        let rosa_id = rosa.identity.member_id().to_string();
        assert_eq!(
            state.set_admin(&rosa.identity, &rosa_id, true, NOW).err(),
            Some(SpaceError::NotAllowed)
        );
        assert!(state
            .remove(&rosa.identity, &rosa.keys, lola.identity.member_id(), NOW)
            .is_err());
        assert!(state.renew_invite(&rosa.identity, &rosa.keys, NOW).is_err());
        assert!(state.close(&rosa.identity, NOW).is_err());
        assert_eq!(state, before);

        // La persona encargada hace lo mismo que quien creó el buzón, salvo cerrarlo mientras siga.
        state
            .set_admin(&victor.identity, &rosa_id, true, NOW)
            .expect("nombrar");
        assert_eq!(
            state.close(&rosa.identity, NOW).err(),
            Some(SpaceError::NotAllowed)
        );
        state.leave(&victor.identity, NOW).expect("Victor sale");
        assert!(state.needs_rekey);
        let (_, keys) = state
            .rekey(&rosa.identity, &rosa.keys, NOW)
            .expect("época nueva");
        assert!(keys.contains(2) && !state.needs_rekey);
        state.close(&rosa.identity, NOW).expect("cerrar");
        assert_eq!(
            state.leave(&lola.identity, NOW).err(),
            Some(SpaceError::Closed)
        );
    }

    #[test]
    fn the_last_admin_names_another_before_leaving_and_the_last_member_closes() {
        let (mut state, _, victor, rosa, lola, _) = family();
        assert_eq!(
            state.leave(&victor.identity, NOW).err(),
            Some(SpaceError::LastAdmin)
        );
        state.leave(&rosa.identity, NOW).expect("sale");
        state.leave(&lola.identity, NOW).expect("sale");
        state.leave(&victor.identity, NOW).expect("sale");
        assert!(state.closed);
    }

    #[test]
    fn a_lying_server_cannot_change_the_log() {
        let (state, log, victor, rosa, _, _) = family();
        let mut short = replay(&log[..2]);
        assert!(matches!(
            short.apply(&log[3]),
            Err(SpaceError::OutOfOrder {
                expected: 3,
                actual: 4
            })
        ));
        let mut edited = log[2].clone();
        edited.body = edited.body.replace("1800000000", "1800000001");
        assert!(matches!(short.apply(&edited), Err(SpaceError::Crypto(_))));

        // Un alta firmada por alguien de fuera o la misma entrada de otro buzón no valen.
        let (other, other_log, ..) = family();
        assert_ne!(other.space_id, state.space_id);
        assert_eq!(
            short.apply(&other_log[2]).err(),
            Some(SpaceError::BrokenChain)
        );
        let mut forged = state.clone();
        let outsider = SpaceIdentity::generate().expect("identidad");
        assert_eq!(
            forged
                .set_admin(&outsider, rosa.identity.member_id(), true, NOW)
                .err(),
            Some(SpaceError::NotAMember)
        );

        // Dos apuntes distintos en el mismo puesto no se pueden encadenar los dos.
        let (mut a, mut b) = (state.clone(), state.clone());
        let id = rosa.identity.member_id();
        a.set_admin(&victor.identity, id, true, NOW).expect("a");
        b.rename(&victor.identity, &victor.keys, "Otro", NOW)
            .expect("b");
        let next = b
            .set_admin(&victor.identity, id, true, NOW)
            .expect("siguiente");
        assert_eq!(a.apply(&next).err(), Some(SpaceError::BrokenChain));
    }

    #[test]
    fn a_renewed_invite_cancels_the_old_link() {
        let (mut state, _, victor, _, _, old) = family();
        let (_, new) = state
            .renew_invite(&victor.identity, &victor.keys, NOW)
            .expect("renovar");
        let invite = state.invite.clone().expect("invitación");
        assert_eq!(
            old.open_info(&state.space_id, &invite.info_b64).err(),
            Some(SpaceError::InvalidInvite)
        );
        assert_eq!(
            invite.token_hash_b64,
            encode_base64url(&blake3_256(
                &decode_base64url(&new.token_b64()).expect("token")
            ))
        );
        let current = state
            .invite_secret(&victor.keys)
            .expect("abrir")
            .expect("hay");
        assert_eq!(*current.to_base64url(), *new.to_base64url());
        let guest = SpaceIdentity::generate().expect("identidad");
        let sealed = old
            .seal_request(&state.space_id, &guest, "Paco")
            .expect("petición");
        assert_eq!(
            new.open_request(&state.space_id, &sealed).err(),
            Some(SpaceError::InvalidInvite)
        );
        assert!(parse_space_invite("https://cocinametu.es/b/corto#abc").is_none());
        assert!(matches!(
            new.seal_request(&state.space_id, &guest, "  "),
            Err(SpaceError::InvalidName { .. })
        ));
    }

    #[test]
    fn a_swapped_or_altered_recipe_is_rejected() {
        let (state, _, victor, rosa, ..) = family();
        let seal_one = |title: &str| {
            state
                .seal_recipe(
                    &victor.identity,
                    &victor.keys,
                    &generate_space_recipe_id().expect("id"),
                    None,
                    &bundle(title),
                    NOW,
                )
                .expect("subir")
        };
        let ((signed, blob), (_, other_blob)) = (seal_one("Uno"), seal_one("Dos"));
        let header = state.verify_recipe(&signed, None).expect("válida");
        assert!(header.open_blob(&rosa.keys, &other_blob).is_err());
        let mut altered = signed.clone();
        altered.header = altered
            .header
            .replace(victor.identity.member_id(), rosa.identity.member_id());
        assert!(state.verify_recipe(&altered, None).is_err());
        assert!(header
            .open_blob(&rosa.keys, &blob[..blob.len() - 1])
            .is_err());
    }

    #[test]
    fn the_space_has_a_member_limit() {
        let (mut state, _, victor, ..) = family();
        for _ in state.active_count()..SPACE_MAX_MEMBERS {
            let request = JoinRequest {
                name: "Prima".to_string(),
                keys: SpaceIdentity::generate().expect("identidad").public_keys(),
            };
            state
                .admit(&victor.identity, &victor.keys, &request, NOW)
                .expect("cabe");
        }
        let request = JoinRequest {
            name: "Una más".to_string(),
            keys: SpaceIdentity::generate().expect("identidad").public_keys(),
        };
        assert_eq!(
            state
                .admit(&victor.identity, &victor.keys, &request, NOW)
                .err(),
            Some(SpaceError::Full {
                max: SPACE_MAX_MEMBERS
            })
        );
    }
}
