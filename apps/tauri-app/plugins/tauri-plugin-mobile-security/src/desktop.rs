use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::sync::{Arc, Mutex};

use tauri::plugin::PluginApi;
use tauri::{AppHandle, Runtime};

use crate::models::{
    BiometricKind, BiometricPromptRequest, MobileSecurityError, SecurityStatus, WakeLockState,
};

#[derive(Debug)]
struct DesktopSecurityInner {
    biometrics_approved: bool,
    wake_lock_active: bool,
    vault: BTreeMap<String, String>,
}

impl Default for DesktopSecurityInner {
    fn default() -> Self {
        Self {
            biometrics_approved: true,
            wake_lock_active: false,
            vault: BTreeMap::new(),
        }
    }
}

/// Motor de seguridad simulado en memoria para Linux/macOS (permite verificar bóveda biométrica
/// y denegación biométrica; en escritorio `WakeLock` no inhibe la suspensión del SO y devuelve `false`).
#[derive(Debug, Clone, Default)]
pub struct DesktopSecurityEngine {
    inner: Arc<Mutex<DesktopSecurityInner>>,
}

impl DesktopSecurityEngine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Configura si el simulador aprueba o rechaza los prompts biométricos (útil para tests).
    pub fn set_biometric_approval(&self, approved: bool) -> Result<(), MobileSecurityError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|e| MobileSecurityError::InternalState(e.to_string()))?;
        guard.biometrics_approved = approved;
        Ok(())
    }

    pub fn status(&self) -> Result<SecurityStatus, MobileSecurityError> {
        let guard = self
            .inner
            .lock()
            .map_err(|e| MobileSecurityError::InternalState(e.to_string()))?;
        Ok(SecurityStatus {
            biometrics_available: true,
            biometric_kind: BiometricKind::DesktopSimulated,
            secure_storage_available: true,
            wake_lock_active: guard.wake_lock_active,
        })
    }

    pub fn confirm_biometric(
        &self,
        _prompt: &BiometricPromptRequest,
    ) -> Result<(), MobileSecurityError> {
        let guard = self
            .inner
            .lock()
            .map_err(|e| MobileSecurityError::InternalState(e.to_string()))?;
        if guard.biometrics_approved {
            Ok(())
        } else {
            Err(MobileSecurityError::BiometricRejected)
        }
    }

    pub fn vault_store_secret(
        &self,
        key_id: &str,
        secret: &str,
        prompt: &BiometricPromptRequest,
    ) -> Result<(), MobileSecurityError> {
        if key_id.trim().is_empty() {
            return Err(MobileSecurityError::InvalidVaultKeyId);
        }
        let _ = prompt;
        let mut guard = self
            .inner
            .lock()
            .map_err(|e| MobileSecurityError::InternalState(e.to_string()))?;
        if !guard.biometrics_approved {
            return Err(MobileSecurityError::BiometricRejected);
        }
        guard
            .vault
            .insert(key_id.trim().to_string(), secret.to_string());
        Ok(())
    }

    pub fn vault_read_secret(
        &self,
        key_id: &str,
        prompt: &BiometricPromptRequest,
    ) -> Result<Option<String>, MobileSecurityError> {
        if key_id.trim().is_empty() {
            return Err(MobileSecurityError::InvalidVaultKeyId);
        }
        let _ = prompt;
        let guard = self
            .inner
            .lock()
            .map_err(|e| MobileSecurityError::InternalState(e.to_string()))?;
        if !guard.biometrics_approved {
            return Err(MobileSecurityError::BiometricRejected);
        }
        Ok(guard.vault.get(key_id.trim()).cloned())
    }

    pub fn vault_delete_secret(&self, key_id: &str) -> Result<bool, MobileSecurityError> {
        if key_id.trim().is_empty() {
            return Err(MobileSecurityError::InvalidVaultKeyId);
        }
        let mut guard = self
            .inner
            .lock()
            .map_err(|e| MobileSecurityError::InternalState(e.to_string()))?;
        Ok(guard.vault.remove(key_id.trim()).is_some())
    }

    /// En escritorio no inhibe la suspensión del sistema operativo, por lo que devuelve `enabled: false`
    /// para no mostrar un estado falso en la interfaz del Modo Cocina.
    pub fn set_wake_lock(&self, enabled: bool) -> Result<WakeLockState, MobileSecurityError> {
        let _ = enabled;
        let mut guard = self
            .inner
            .lock()
            .map_err(|e| MobileSecurityError::InternalState(e.to_string()))?;
        guard.wake_lock_active = false;
        Ok(WakeLockState { enabled: false })
    }

    pub fn wake_lock_state(&self) -> Result<WakeLockState, MobileSecurityError> {
        let guard = self
            .inner
            .lock()
            .map_err(|e| MobileSecurityError::InternalState(e.to_string()))?;
        Ok(WakeLockState {
            enabled: guard.wake_lock_active,
        })
    }
}

pub struct MobileSecurity<R: Runtime> {
    engine: DesktopSecurityEngine,
    _marker: PhantomData<fn() -> R>,
}

pub fn init<R: Runtime, C: serde::de::DeserializeOwned>(
    _app: &AppHandle<R>,
    _api: PluginApi<R, C>,
) -> Result<MobileSecurity<R>, Box<dyn std::error::Error>> {
    Ok(MobileSecurity {
        engine: DesktopSecurityEngine::new(),
        _marker: PhantomData,
    })
}

impl<R: Runtime> MobileSecurity<R> {
    pub fn status(&self) -> Result<SecurityStatus, MobileSecurityError> {
        self.engine.status()
    }

    pub fn confirm_biometric(
        &self,
        prompt: &BiometricPromptRequest,
    ) -> Result<(), MobileSecurityError> {
        self.engine.confirm_biometric(prompt)
    }

    pub fn vault_store_secret(
        &self,
        key_id: &str,
        secret: &str,
        prompt: &BiometricPromptRequest,
    ) -> Result<(), MobileSecurityError> {
        self.engine.vault_store_secret(key_id, secret, prompt)
    }

    pub fn vault_read_secret(
        &self,
        key_id: &str,
        prompt: &BiometricPromptRequest,
    ) -> Result<Option<String>, MobileSecurityError> {
        self.engine.vault_read_secret(key_id, prompt)
    }

    pub fn vault_delete_secret(&self, key_id: &str) -> Result<bool, MobileSecurityError> {
        self.engine.vault_delete_secret(key_id)
    }

    pub fn set_wake_lock(&self, enabled: bool) -> Result<WakeLockState, MobileSecurityError> {
        self.engine.set_wake_lock(enabled)
    }

    /// El menú de enviar solo existe en el móvil.
    pub fn share_text(&self, _text: &str) -> Result<(), MobileSecurityError> {
        Err(MobileSecurityError::NotAvailable)
    }

    pub fn share_file(&self, _path: &str, _mime_type: &str) -> Result<(), MobileSecurityError> {
        Err(MobileSecurityError::NotAvailable)
    }

    pub fn wake_lock_state(&self) -> Result<WakeLockState, MobileSecurityError> {
        self.engine.wake_lock_state()
    }

    pub const fn engine(&self) -> &DesktopSecurityEngine {
        &self.engine
    }
}
