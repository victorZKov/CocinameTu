#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

pub mod models;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop;
#[cfg(any(target_os = "android", target_os = "ios"))]
mod mobile;
#[cfg(any(test, feature = "simulator"))]
mod simulated;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use desktop::MobileSecurity;
#[cfg(any(target_os = "android", target_os = "ios"))]
pub use mobile::MobileSecurity;
pub use models::{
    BiometricKind, BiometricPromptRequest, MobileSecurityError, SecurityStatus, WakeLockState,
};

#[cfg(any(test, feature = "simulator"))]
pub use simulated::DesktopSecurityEngine;

use tauri::plugin::{Builder, TauriPlugin};
use tauri::{Manager, Runtime};

/// Extensión sobre `AppHandle` / `Window` para gestionar biometría, Keychain/Keystore y `WakeLock`.
pub trait MobileSecurityExt<R: Runtime> {
    fn mobile_security(&self) -> &MobileSecurity<R>;
}

impl<R: Runtime, T: Manager<R>> MobileSecurityExt<R> for T {
    fn mobile_security(&self) -> &MobileSecurity<R> {
        self.state::<MobileSecurity<R>>().inner()
    }
}

/// Inicializa el plugin `tauri-plugin-mobile-security`.
#[must_use]
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("mobile-security")
        .setup(|app, api| {
            #[cfg(any(target_os = "android", target_os = "ios"))]
            let handle = mobile::init(app, api)?;
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            let handle = desktop::init(app, api)?;
            app.manage(handle);
            Ok(())
        })
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn desktop_never_approves_nor_claims_secure_storage() {
        let security = MobileSecurity::<tauri::test::MockRuntime>::unavailable();
        let prompt = BiometricPromptRequest::new("Abrir", "Confirma que eres tú");
        let status = security.status().expect("status");
        assert!(!status.biometrics_available);
        assert!(!status.secure_storage_available);
        assert_eq!(
            security.confirm_biometric(&prompt),
            Err(MobileSecurityError::NotAvailable)
        );
        assert_eq!(
            security.vault_store_secret("clave", "secreto", &prompt),
            Err(MobileSecurityError::NotAvailable)
        );
    }

    #[test]
    fn vault_roundtrip_biometric_rejection_and_cooking_mode_wakelock() {
        let engine = DesktopSecurityEngine::new();
        let prompt = BiometricPromptRequest::new(
            "Desbloquear Recetario",
            "Confirma tu identidad para acceder a la clave de backup familiar",
        );

        assert!(!engine.wake_lock_state().expect("wl").enabled);
        assert!(!engine.set_wake_lock(true).expect("enable wl").enabled);
        assert!(!engine.status().expect("status").wake_lock_active);
        assert!(!engine.wake_lock_state().expect("wl remains false").enabled);

        engine
            .vault_store_secret("backup_master_key", "xchacha20_secret_b64", &prompt)
            .expect("store secret");
        assert_eq!(
            engine
                .vault_read_secret("backup_master_key", &prompt)
                .expect("read"),
            Some("xchacha20_secret_b64".to_string())
        );

        // Simular fallo o cancelación de FaceID / BiometricPrompt
        engine.set_biometric_approval(false).expect("lock");
        assert_eq!(
            engine.vault_read_secret("backup_master_key", &prompt),
            Err(MobileSecurityError::BiometricRejected)
        );

        engine.set_biometric_approval(true).expect("unlock");
        assert!(engine
            .vault_delete_secret("backup_master_key")
            .expect("delete"));
        assert_eq!(
            engine
                .vault_read_secret("backup_master_key", &prompt)
                .expect("after del"),
            None
        );
        assert!(!engine.set_wake_lock(false).expect("disable wl").enabled);
    }
}
