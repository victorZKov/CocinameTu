use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Tipo de autenticación biométrica o de dispositivo disponible localmente.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BiometricKind {
    FaceId,
    TouchId,
    AndroidBiometric,
    DesktopSimulated,
    None,
}

/// Estado actual de seguridad biométrica, almacén seguro y bloqueo de pantalla (`WakeLock`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityStatus {
    pub biometrics_available: bool,
    pub biometric_kind: BiometricKind,
    pub secure_storage_available: bool,
    pub wake_lock_active: bool,
}

/// Textos mostrados al usuario durante la verificación biométrica (FaceID / TouchID / BiometricPrompt).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BiometricPromptRequest {
    pub title: String,
    pub reason: String,
}

impl BiometricPromptRequest {
    pub fn new(title: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            reason: reason.into(),
        }
    }
}

/// Estado del bloqueo de apagado de pantalla (`WakeLock`) para el Modo Cocina ("Manos Sucias").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WakeLockState {
    pub enabled: bool,
}

/// Errores tipados y serializables del plugin `tauri-plugin-mobile-security`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum MobileSecurityError {
    #[error("identificador de clave de bóveda inválido o vacío")]
    InvalidVaultKeyId,

    #[error("autenticación biométrica cancelada o rechazada por el dispositivo")]
    BiometricRejected,

    #[error("biometría o almacén seguro no disponible en este dispositivo")]
    NotAvailable,

    #[error("error en el puente nativo de seguridad móvil: {0}")]
    MobileBridge(String),

    #[error("error interno de sincronización en estado de seguridad: {0}")]
    InternalState(String),
}
