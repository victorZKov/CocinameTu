//! En el ordenador no hay huella, cara ni almacén seguro conectados: todo responde «no disponible».

use std::marker::PhantomData;

use tauri::plugin::PluginApi;
use tauri::{AppHandle, Runtime};

use crate::models::{
    BiometricKind, BiometricPromptRequest, MobileSecurityError, SecurityStatus, WakeLockState,
};

pub struct MobileSecurity<R: Runtime> {
    _marker: PhantomData<fn() -> R>,
}

pub fn init<R: Runtime, C: serde::de::DeserializeOwned>(
    _app: &AppHandle<R>,
    _api: PluginApi<R, C>,
) -> Result<MobileSecurity<R>, Box<dyn std::error::Error>> {
    Ok(MobileSecurity::unavailable())
}

impl<R: Runtime> MobileSecurity<R> {
    pub(crate) const fn unavailable() -> Self {
        Self {
            _marker: PhantomData,
        }
    }

    /// En el ordenador no se tapa nada.
    pub fn set_privacy_screen(&self, _enabled: bool) -> Result<(), MobileSecurityError> {
        Ok(())
    }

    pub fn status(&self) -> Result<SecurityStatus, MobileSecurityError> {
        Ok(SecurityStatus {
            biometrics_available: false,
            biometric_kind: BiometricKind::None,
            secure_storage_available: false,
            wake_lock_active: false,
        })
    }

    pub fn confirm_biometric(
        &self,
        _prompt: &BiometricPromptRequest,
    ) -> Result<(), MobileSecurityError> {
        Err(MobileSecurityError::NotAvailable)
    }

    pub fn vault_store_secret(
        &self,
        _key_id: &str,
        _secret: &str,
        _prompt: &BiometricPromptRequest,
    ) -> Result<(), MobileSecurityError> {
        Err(MobileSecurityError::NotAvailable)
    }

    pub fn vault_read_secret(
        &self,
        _key_id: &str,
        _prompt: &BiometricPromptRequest,
    ) -> Result<Option<String>, MobileSecurityError> {
        Err(MobileSecurityError::NotAvailable)
    }

    pub fn vault_delete_secret(&self, _key_id: &str) -> Result<bool, MobileSecurityError> {
        Err(MobileSecurityError::NotAvailable)
    }

    /// No evita que el ordenador se suspenda, así que responde `enabled: false`.
    pub fn set_wake_lock(&self, _enabled: bool) -> Result<WakeLockState, MobileSecurityError> {
        Ok(WakeLockState { enabled: false })
    }

    /// El menú de enviar solo existe en el móvil.
    pub fn share_text(&self, _text: &str) -> Result<(), MobileSecurityError> {
        Err(MobileSecurityError::NotAvailable)
    }

    pub fn share_file(&self, _path: &str, _mime_type: &str) -> Result<(), MobileSecurityError> {
        Err(MobileSecurityError::NotAvailable)
    }

    pub fn wake_lock_state(&self) -> Result<WakeLockState, MobileSecurityError> {
        Ok(WakeLockState { enabled: false })
    }
}
