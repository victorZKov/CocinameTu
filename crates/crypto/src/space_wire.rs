//! Mensajes HTTP de los buzones compartidos (`BUZONES_SPEC.md` §5), comunes al servidor y a la app.

use serde::{Deserialize, Serialize};

use crate::spaces::{SignedSpaceEvent, SignedSpaceRecipe, SpaceError};

/// Quien llama: identificador de miembro y su token.
pub const SPACE_MEMBER_HEADER: &str = "x-space-member";
pub const SPACE_TOKEN_HEADER: &str = "x-space-token";
/// Acredita que se tiene el enlace de invitación vigente.
pub const SPACE_INVITE_HEADER: &str = "x-space-invite";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateSpaceRequest {
    pub genesis: SignedSpaceEvent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceSeqResponse {
    pub seq: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceInviteResponse {
    pub info_b64: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutJoinRequest {
    pub sealed_b64: String,
    pub access_token_hash_b64: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingJoinRequest {
    pub member_id: String,
    pub sealed_b64: String,
    pub created_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinRequestsResponse {
    pub requests: Vec<PendingJoinRequest>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JoinStatus {
    Waiting,
    Admitted,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinStatusResponse {
    pub status: JoinStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceRecipeChange {
    /// Número creciente del cambio: sirve de cursor.
    pub change: u64,
    pub recipe: SignedSpaceRecipe,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceChangesResponse {
    pub events: Vec<SignedSpaceEvent>,
    /// Última versión de cada receta que ha cambiado desde el cursor, en orden de `change`.
    pub recipes: Vec<SpaceRecipeChange>,
    /// Quedan más páginas.
    pub more: bool,
    /// Peticiones de entrada sin contestar. Cero para quien no es persona encargada.
    pub pending_requests: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutSpaceRecipeResponse {
    pub change: u64,
}

/// Cuerpo de `PUT …/recipes/{id}`: longitud (`u32` big-endian), cabecera firmada en JSON y contenido.
pub fn encode_space_recipe_body(
    recipe: &SignedSpaceRecipe,
    blob: &[u8],
) -> Result<Vec<u8>, SpaceError> {
    let header =
        serde_json::to_vec(recipe).map_err(|err| SpaceError::Malformed(err.to_string()))?;
    let length =
        u32::try_from(header.len()).map_err(|err| SpaceError::Malformed(err.to_string()))?;
    let mut body = Vec::with_capacity(4 + header.len() + blob.len());
    body.extend_from_slice(&length.to_be_bytes());
    body.extend_from_slice(&header);
    body.extend_from_slice(blob);
    Ok(body)
}

pub fn decode_space_recipe_body(body: &[u8]) -> Result<(SignedSpaceRecipe, &[u8]), SpaceError> {
    let short = || SpaceError::Malformed("el cuerpo está incompleto".to_string());
    let (length, rest) = body.split_first_chunk::<4>().ok_or_else(short)?;
    let length = usize::try_from(u32::from_be_bytes(*length)).map_err(|_| short())?;
    let (header, blob) = rest.split_at_checked(length).ok_or_else(short)?;
    let recipe =
        serde_json::from_slice(header).map_err(|err| SpaceError::Malformed(err.to_string()))?;
    Ok((recipe, blob))
}
