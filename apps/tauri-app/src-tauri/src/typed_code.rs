//! Conexión de un ordenador escribiendo el código de su pantalla, para quien no puede hacer la foto.
//!
//! El código solo sustituye a la lectura del QR. A partir de ahí el camino es el mismo: la misma
//! confirmación obligatoria y la misma aprobación, ligadas a la sesión y a la clave que se
//! obtuvieron con ese código.

use recetario_crypto::{CryptoError, ParsedQrPairingUri, TypedPairingCode, XWING_PUBLIC_KEY_BYTES};
use recetario_domain::new_uuid_v7;
use recetario_domain::relay_protocol::{ApproveQrSessionRequest, ApproveTypedCodeSessionRequest};
use reqwest::StatusCode;
use zeroize::Zeroizing;

use crate::{sharing, TauriBoundaryError, TauriCoreState};

const REFERENCE_PREFIX: &str = "typed-code:";

/// Distingue la referencia de un código escrito de la URI de un QR.
pub(crate) fn is_reference(value: &str) -> bool {
    value.starts_with(REFERENCE_PREFIX)
}

/// Código ya comprobado, a la espera de que la persona confirme. La interfaz solo conoce
/// `reference`: el secreto derivado no sale de Rust.
#[derive(Clone)]
pub(crate) struct ResolvedTypedCode {
    pub(crate) reference: String,
    relay_base_url: String,
    pub(crate) pairing: ParsedQrPairingUri,
    pub(crate) public_key: Vec<u8>,
}

impl ResolvedTypedCode {
    /// La clave pública la dio un servidor concreto: la aprobación solo se envía a ese.
    pub(crate) fn check_server(&self, base: &str) -> Result<(), TauriBoundaryError> {
        if self.relay_base_url == base {
            Ok(())
        } else {
            Err(sharing::invalid_server_error())
        }
    }

    /// Envía la aprobación. Devuelve la respuesta solo si el servidor la ha aceptado.
    pub(crate) async fn send_approval(
        &self,
        client: &reqwest::Client,
        approval_token_b64: Option<Zeroizing<String>>,
        approval: ApproveQrSessionRequest,
    ) -> Result<reqwest::Response, TauriBoundaryError> {
        let body = ApproveTypedCodeSessionRequest {
            approval_token_b64: approval_token_b64
                .map(|token| token.to_string())
                .unwrap_or_default(),
            approval,
        };
        let response = client
            .post(format!(
                "{}/v1/qr/code/{}/approve",
                self.relay_base_url, self.pairing.session_id
            ))
            .json(&body)
            .send()
            .await
            .map_err(|_| sharing::offline_error())?;
        if response.status().is_success() {
            Ok(response)
        } else {
            Err(rejected_code_error(response.status()))
        }
    }
}

/// Explica a la persona qué le pasa al código que ha escrito.
fn invalid_code_error(error: &CryptoError) -> TauriBoundaryError {
    let message = match error {
        CryptoError::TypedCodeInvalidLength { actual: 0, .. } => {
            "Escribe el código que sale en el ordenador.".to_string()
        }
        CryptoError::TypedCodeInvalidLength { expected, actual } => format!(
            "El código tiene {expected} letras y números y has escrito {actual}. Compruébalo en el ordenador."
        ),
        CryptoError::TypedCodeInvalidCharacter { character } => {
            format!("El código no lleva «{character}». Compruébalo en el ordenador.")
        }
        _ => return bad_server_answer_error(),
    };
    sharing::sharing_error("invalid_pairing_code", &message)
}

/// Explica a la persona por qué el servidor no ha aceptado el código.
fn rejected_code_error(status: StatusCode) -> TauriBoundaryError {
    let (code, message) = match status {
        StatusCode::NOT_FOUND => (
            "pairing_code_not_found",
            "Ese código no vale. Puede haber cambiado: mira el que sale ahora en el ordenador y escríbelo otra vez.",
        ),
        StatusCode::FORBIDDEN => (
            "pairing_code_mismatch",
            "El código no coincide con el del ordenador. Compruébalo letra a letra.",
        ),
        StatusCode::GONE | StatusCode::CONFLICT => (
            "pairing_code_used",
            "Ese código ya se ha usado. Cierra la ventana del ordenador y ábrela otra vez para tener uno nuevo.",
        ),
        StatusCode::TOO_MANY_REQUESTS => (
            "too_many_attempts",
            "Has probado muchas veces. Espera un minuto y prueba otra vez.",
        ),
        _ => return bad_server_answer_error(),
    };
    sharing::sharing_error(code, message)
}

fn bad_server_answer_error() -> TauriBoundaryError {
    sharing::sharing_error(
        "server_error",
        "El servidor de CocinameTu no ha respondido bien. Prueba otra vez dentro de un rato.",
    )
}

impl TauriCoreState {
    /// Comprueba el código escrito, pide al servidor la clave pública de esa sesión y deriva el
    /// secreto. Devuelve una referencia que se usa en lugar de la URI del QR en la confirmación y
    /// en la vinculación. Aquí no se aprueba nada ni se envía el secreto.
    pub async fn resolve_typed_pairing_code(
        &self,
        relay_base_url: &str,
        code: &str,
    ) -> Result<String, TauriBoundaryError> {
        self.set_resolved_typed_code(None)?;
        let code = TypedPairingCode::parse(code).map_err(|e| invalid_code_error(&e))?;
        let base = relay_base_url.trim_end_matches('/').to_string();
        if !sharing::is_allowed_server_origin(&base) {
            return Err(sharing::invalid_server_error());
        }

        let response = sharing::http_client()?
            .get(format!("{base}/v1/qr/code/{}/pubkey", code.session_id()))
            .send()
            .await
            .map_err(|_| sharing::offline_error())?;
        if !response.status().is_success() {
            return Err(rejected_code_error(response.status()));
        }
        let public_key = sharing::read_body_bounded(response, XWING_PUBLIC_KEY_BYTES).await?;

        // Argon2id ocupa el procesador varias décimas de segundo.
        let (pairing, public_key) = tauri::async_runtime::spawn_blocking(move || {
            code.bind_to_public_key(&public_key)
                .map(|pairing| (pairing, public_key))
        })
        .await
        .map_err(|_| bad_server_answer_error())?
        .map_err(|_| bad_server_answer_error())?;

        let reference = format!("{REFERENCE_PREFIX}{}", new_uuid_v7());
        self.set_resolved_typed_code(Some(ResolvedTypedCode {
            reference: reference.clone(),
            relay_base_url: base,
            pairing,
            public_key,
        }))?;
        Ok(reference)
    }

    pub(crate) fn set_resolved_typed_code(
        &self,
        resolved: Option<ResolvedTypedCode>,
    ) -> Result<(), TauriBoundaryError> {
        self.inner
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?
            .resolved_typed_code = resolved;
        Ok(())
    }
}
