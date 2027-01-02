//! Fallos de los buzones y las frases que ve la persona.

use recetario_crypto::spaces::SpaceError;
use recetario_db::DbError;
use thiserror::Error;

use super::transport::TransportError;
use crate::sharing::{offline_error, sharing_error};
use crate::TauriBoundaryError;

#[derive(Debug, Clone, Error)]
pub enum SpaceFailure {
    #[error("sin respuesta del servidor")]
    Offline(TransportError),
    /// El registro o la receta han cambiado en el servidor: hay que ponerse al día y repetir.
    #[error("el buzón ha cambiado en el servidor")]
    Outdated,
    #[error("el servidor no admite la petición: {status} {code}")]
    Refused { status: u16, code: String },
    #[error(transparent)]
    Space(#[from] SpaceError),
    #[error(transparent)]
    Local(#[from] TauriBoundaryError),
}

impl From<DbError> for SpaceFailure {
    fn from(err: DbError) -> Self {
        Self::Local(db_failure(err))
    }
}

impl SpaceFailure {
    pub(super) fn is_offline(&self) -> bool {
        matches!(self, Self::Offline(_))
    }

    /// El servidor no atiende ahora, pero puede hacerlo más tarde.
    pub(super) fn is_server_trouble(&self) -> bool {
        matches!(self, Self::Refused { status, .. } if *status == 429 || (*status >= 500 && *status != 507))
    }

    /// El servidor ya no reconoce a esta persona en el buzón, o el buzón ya no existe.
    pub(super) fn is_unknown_member(&self) -> bool {
        matches!(self, Self::Refused { code, .. } if code == "space_access_denied")
    }

    pub(super) fn is_refused_with(&self, expected: &str) -> bool {
        matches!(self, Self::Refused { code, .. } if code == expected)
    }

    /// No cabe: en el buzón o en el servidor.
    pub(super) fn is_limit(&self) -> bool {
        matches!(self, Self::Refused { status, .. } if matches!(*status, 413 | 507))
    }
}

fn read_only_error() -> TauriBoundaryError {
    sharing_error(
        "read_only_recipe",
        "Esta receta es de un buzón y no se puede cambiar. Guárdala en tus recetas y cambia tu copia.",
    )
}

/// Traduce un fallo de la base de datos. Cambiar una receta de un buzón tiene su propia frase.
pub(crate) fn db_failure(err: DbError) -> TauriBoundaryError {
    match err {
        DbError::ReadOnlyRecipe(_) => read_only_error(),
        other => TauriBoundaryError::Db(other.to_string()),
    }
}

pub(super) fn invalid_invite() -> TauriBoundaryError {
    sharing_error(
        "space_invite_invalid",
        "Esta invitación ya no sirve. Pide que te manden otra.",
    )
}

fn members_full() -> TauriBoundaryError {
    sharing_error(
        "space_members_full",
        "En este buzón ya no cabe nadie más. Hay que sacar a alguien antes.",
    )
}

fn last_admin() -> TauriBoundaryError {
    sharing_error(
        "space_last_admin",
        "Eres la única persona encargada. Antes de dejarlo, nombra a otra.",
    )
}

fn not_allowed() -> TauriBoundaryError {
    sharing_error(
        "space_not_allowed",
        "Esto solo puede hacerlo una persona encargada del buzón.",
    )
}

pub(super) fn not_a_member() -> TauriBoundaryError {
    sharing_error("space_not_member", "Ya no estás en este buzón.")
}

fn closed() -> TauriBoundaryError {
    sharing_error("space_closed", "Este buzón se ha cerrado.")
}

fn busy() -> TauriBoundaryError {
    sharing_error(
        "space_busy",
        "Ahora mismo no se ha podido. Espera un momento y prueba otra vez.",
    )
}

fn damaged() -> TauriBoundaryError {
    sharing_error(
        "space_damaged",
        "Los datos de este buzón no se pueden leer bien. Prueba otra vez más tarde.",
    )
}

impl From<SpaceFailure> for TauriBoundaryError {
    fn from(err: SpaceFailure) -> Self {
        match err {
            SpaceFailure::Offline(_) => offline_error(),
            SpaceFailure::Outdated => busy(),
            SpaceFailure::Local(err) => err,
            SpaceFailure::Space(err) => match err {
                SpaceError::NotAMember => not_a_member(),
                SpaceError::NotAllowed => not_allowed(),
                SpaceError::Closed => closed(),
                SpaceError::Full { .. } => members_full(),
                SpaceError::LastAdmin => last_admin(),
                SpaceError::InvalidInvite => invalid_invite(),
                SpaceError::InvalidName { max } => sharing_error(
                    "space_invalid_name",
                    &format!("Escribe un nombre de {max} letras como mucho."),
                ),
                SpaceError::MissingEpochKey(_) => sharing_error(
                    "space_keys_pending",
                    "El buzón se está poniendo al día. Prueba otra vez dentro de un rato.",
                ),
                other => {
                    eprintln!("buzones: {other}");
                    damaged()
                }
            },
            SpaceFailure::Refused { status, code } => match code.as_str() {
                "invite_not_found" => invalid_invite(),
                "space_last_admin" => last_admin(),
                "space_not_allowed" => not_allowed(),
                "space_closed" => closed(),
                "space_access_denied" | "space_member_inactive" => not_a_member(),
                "space_members_full" => members_full(),
                "space_recipes_full" => sharing_error(
                    "space_recipes_full",
                    "En este buzón ya no caben más recetas. Hay que quitar alguna antes.",
                ),
                "space_full" | "space_events_full" => sharing_error(
                    "space_full",
                    "Este buzón está lleno. Quita alguna receta o crea otro buzón.",
                ),
                "space_requests_full" => sharing_error(
                    "space_requests_full",
                    "Hay demasiada gente esperando para entrar. Prueba otra vez dentro de unos días.",
                ),
                "space_create_rate_limited" => sharing_error(
                    "space_create_rate_limited",
                    "Hoy ya se han creado muchos buzones desde aquí. Prueba otra vez mañana.",
                ),
                "space_request_rejected" => sharing_error(
                    "space_request_rejected",
                    "No te han aceptado en este buzón.",
                ),
                "space_limit_reached" | "space_storage_full" => sharing_error(
                    "server_full",
                    "Ahora mismo no caben más cosas en CocinameTu. Prueba otra vez más tarde.",
                ),
                "space_recipe_too_large" | "space_body_too_large" => sharing_error(
                    "too_large",
                    "Esta receta ocupa demasiado para el buzón. Prueba con otra foto o sin foto.",
                ),
                _ => {
                    eprintln!("buzones: el servidor ha respondido {status} {code}");
                    busy()
                }
            },
        }
    }
}
