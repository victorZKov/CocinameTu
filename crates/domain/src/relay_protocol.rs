use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

/// Cabecera con el secreto de borrado en base64url (`DELETE /v1/share/{id}` y confirmación de buzón).
pub const DELETE_SECRET_HEADER: &str = "x-delete-secret";

/// Cabecera con el token de canal en base64url (`POST` y `GET /v1/sync/{channel_id}`).
pub const SYNC_TOKEN_HEADER: &str = "x-sync-token";

/// Longitud en bytes del secreto de borrado que genera el cliente.
pub const DELETE_SECRET_BYTES: usize = 32;

/// Devuelve los segundos Unix actuales desde `UNIX_EPOCH` (0 si el reloj del sistema fuera anterior).
pub fn current_unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(0))
        .unwrap_or(0)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiErrorBody {
    pub error: String,
    pub detail: String,
}

/// Cuerpo de las respuestas `410` de `GET` y `POST /v1/sync/{channel_id}` cuando el canal está
/// revocado. Solo lo recibe quien ha presentado el token del canal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelRevokedBody {
    pub error: String,
    pub detail: String,
    /// Secreto de revocación que presentó el móvil en `DELETE /v1/sync/{channel_id}`. El navegador
    /// comprueba su hash contra el que recibió al vincularse: es la prueba de que la revocación
    /// la hizo el móvil. Tras la revocación el secreto ya no protege nada.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoke_secret_b64: Option<String>,
}

/// Parámetros opcionales de `POST /v1/share`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
pub struct ShareUploadQuery {
    pub ttl_seconds: Option<i64>,
    /// `base64url(BLAKE3(delete_secret))`. Sin él, el enlace no se puede anular antes de caducar.
    pub delete_hash: Option<String>,
    /// Título que el emisor acepta mostrar en claro en la vista previa OpenGraph (máx. 70 caracteres).
    pub public_hint_title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareUploadResponse {
    pub id: String,
    pub size_bytes: usize,
    pub expires_at_unix: i64,
    /// `true` si el enlace se subió con `delete_hash` y admite `DELETE /v1/share/{id}`.
    #[serde(default)]
    pub revocable: bool,
    /// Título en claro guardado para la vista previa, tal como quedó tras normalizarlo.
    #[serde(default)]
    pub public_hint_title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterMailboxRequest {
    pub box_id: String,
    pub xwing_pubkey_b64: String,
    /// `base64url(BLAKE3(owner_token))`. El organizador presenta `owner_token` en `X-Delete-Secret`
    /// para listar, descargar y borrar sobres. El servidor rechaza con `400` un registro sin este
    /// campo; es `Option` para que ese rechazo lleve un código de error propio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_token_hash_b64: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterMailboxResponse {
    pub box_id: String,
    pub pubkey_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostMailboxItemResponse {
    pub item_id: String,
    pub box_id: String,
    pub size_bytes: usize,
}

/// Metadatos de un sobre de buzón. No incluyen su contenido, que se descarga sobre a sobre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailboxItemMeta {
    pub item_id: String,
    pub size_bytes: u64,
    pub created_at_unix: i64,
    pub expires_at_unix: i64,
}

/// Respuesta de `GET /v1/mailbox/{box_id}/items`: una página de metadatos, sin el contenido de
/// los sobres. Cada sobre se descarga con `GET /v1/mailbox/{box_id}/items/{item_id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListMailboxItemsResponse {
    pub box_id: String,
    pub items: Vec<MailboxItemMeta>,
    /// Valor que hay que enviar como `after` para pedir la página siguiente. Ausente si no hay más.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_after: Option<String>,
}

/// Respuesta de `PUT /v1/print/files/{order_id}/{interior|cover}.pdf`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrintFileUploadResponse {
    pub order_id: String,
    pub file_name: String,
    pub size_bytes: usize,
    pub expires_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QrPairedNotification {
    pub session_id: String,
    pub channel_id: String,
    pub sealed_handshake_b64: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateQrSessionRequest {
    pub session_id: Option<String>,
    pub xwing_pubkey_b64: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateQrSessionResponse {
    pub session_id: String,
    pub ttl_seconds: u64,
}

/// `POST /v1/qr/code`: sesión para conectar con un código escrito. El plazo lo fija el servidor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateTypedCodeSessionRequest {
    pub xwing_pubkey_b64: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateTypedCodeSessionResponse {
    /// Identificador largo de la sesión. Solo lo recibe el navegador que la crea: con él espera la
    /// aprobación y registra el hash del token.
    pub session_id: String,
    /// Los 4 primeros caracteres del código, con los que el móvil encuentra la sesión.
    pub code_id: String,
    pub ttl_seconds: u64,
}

/// `PUT /v1/qr/session/{session_id}/approval-token`. Hasta que el navegador lo envía, el móvil no
/// puede encontrar la sesión.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterApprovalTokenRequest {
    /// `base64url(BLAKE3(token de aprobación))`.
    pub approval_token_hash_b64: String,
}

/// `POST /v1/qr/code/{code_id}/approve`. El token va en el cuerpo y no en una cabecera porque un
/// proxy puede anotar las cabeceras en su registro.
#[derive(Clone, Serialize, Deserialize)]
pub struct ApproveTypedCodeSessionRequest {
    /// Token derivado del código completo: prueba que quien aprueba lo ha leído en la pantalla.
    pub approval_token_b64: String,
    #[serde(flatten)]
    pub approval: ApproveQrSessionRequest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApproveQrSessionRequest {
    pub channel_id: String,
    pub revoke_token_hash_b64: String,
    /// `base64url(BLAKE3(token de canal))`. El servidor exige después ese token en la cabecera
    /// `X-Sync-Token` para leer o escribir en el canal.
    pub sync_token_hash_b64: String,
    pub sealed_handshake_b64: String,
    pub initial_sync_blob_b64: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApproveQrSessionResponse {
    pub session_id: String,
    pub channel_id: String,
    pub initial_seq: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
pub struct SyncFetchQuery {
    pub after_seq: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncDeltaWire {
    pub seq: u64,
    pub blob_b64: String,
    pub created_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListSyncDeltasResponse {
    pub channel_id: String,
    pub latest_seq: u64,
    pub deltas: Vec<SyncDeltaWire>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostSyncDeltaResponse {
    pub channel_id: String,
    pub seq: u64,
    pub size_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevokeSyncChannelResponse {
    pub channel_id: String,
    pub revoked: bool,
}
