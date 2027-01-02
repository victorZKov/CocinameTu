use serde::{Deserialize, Serialize};
use tauri::plugin::{PluginApi, PluginHandle};
use tauri::{AppHandle, Runtime};

use crate::models::{BiometricPromptRequest, MobileSecurityError, SecurityStatus, WakeLockState};

#[cfg(target_os = "android")]
const PLUGIN_IDENTIFIER: &str = "app.cocinametu.security";

#[cfg(target_os = "ios")]
tauri::ios_plugin_binding!(init_plugin_mobile_security);

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct StoreSecretArgs<'a> {
    key_id: &'a str,
    secret: &'a str,
    title: &'a str,
    reason: &'a str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReadSecretArgs<'a> {
    key_id: &'a str,
    title: &'a str,
    reason: &'a str,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReadSecretResponse {
    secret: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DeleteSecretArgs<'a> {
    key_id: &'a str,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeleteSecretResponse {
    deleted: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SetWakeLockArgs {
    enabled: bool,
}

#[derive(Debug, Serialize)]
struct SetPrivacyScreenArgs {
    enabled: bool,
}

#[derive(Debug, Serialize)]
struct ShareTextArgs<'a> {
    text: &'a str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ShareFileArgs<'a> {
    path: &'a str,
    mime_type: &'a str,
}

pub struct MobileSecurity<R: Runtime>(PluginHandle<R>);

pub fn init<R: Runtime, C: serde::de::DeserializeOwned>(
    _app: &AppHandle<R>,
    api: PluginApi<R, C>,
) -> Result<MobileSecurity<R>, Box<dyn std::error::Error>> {
    #[cfg(target_os = "android")]
    let handle = api.register_android_plugin(PLUGIN_IDENTIFIER, "MobileSecurityPlugin")?;
    #[cfg(target_os = "ios")]
    let handle = api.register_ios_plugin(init_plugin_mobile_security)?;
    Ok(MobileSecurity(handle))
}

impl<R: Runtime> MobileSecurity<R> {
    pub fn status(&self) -> Result<SecurityStatus, MobileSecurityError> {
        self.0
            .run_mobile_plugin("status", ())
            .map_err(|e| map_security_bridge_err(&e.to_string()))
    }

    pub fn confirm_biometric(
        &self,
        prompt: &BiometricPromptRequest,
    ) -> Result<(), MobileSecurityError> {
        self.0
            .run_mobile_plugin::<()>("confirmBiometric", prompt)
            .map_err(|e| map_security_bridge_err(&e.to_string()))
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
        self.0
            .run_mobile_plugin::<()>(
                "vaultStoreSecret",
                StoreSecretArgs {
                    key_id,
                    secret,
                    title: &prompt.title,
                    reason: &prompt.reason,
                },
            )
            .map_err(|e| map_security_bridge_err(&e.to_string()))
    }

    pub fn vault_read_secret(
        &self,
        key_id: &str,
        prompt: &BiometricPromptRequest,
    ) -> Result<Option<String>, MobileSecurityError> {
        if key_id.trim().is_empty() {
            return Err(MobileSecurityError::InvalidVaultKeyId);
        }
        let resp: ReadSecretResponse = self
            .0
            .run_mobile_plugin(
                "vaultReadSecret",
                ReadSecretArgs {
                    key_id,
                    title: &prompt.title,
                    reason: &prompt.reason,
                },
            )
            .map_err(|e| map_security_bridge_err(&e.to_string()))?;
        Ok(resp.secret)
    }

    pub fn vault_delete_secret(&self, key_id: &str) -> Result<bool, MobileSecurityError> {
        if key_id.trim().is_empty() {
            return Err(MobileSecurityError::InvalidVaultKeyId);
        }
        let resp: DeleteSecretResponse = self
            .0
            .run_mobile_plugin("vaultDeleteSecret", DeleteSecretArgs { key_id })
            .map_err(|e| map_security_bridge_err(&e.to_string()))?;
        Ok(resp.deleted)
    }

    pub fn set_wake_lock(&self, enabled: bool) -> Result<WakeLockState, MobileSecurityError> {
        self.0
            .run_mobile_plugin("setWakeLock", SetWakeLockArgs { enabled })
            .map_err(|e| map_security_bridge_err(&e.to_string()))
    }

    /// Tapa el contenido en la imagen que el sistema enseña en el selector de aplicaciones.
    pub fn set_privacy_screen(&self, enabled: bool) -> Result<(), MobileSecurityError> {
        self.0
            .run_mobile_plugin::<()>("setPrivacyScreen", SetPrivacyScreenArgs { enabled })
            .map_err(|e| map_security_bridge_err(&e.to_string()))
    }

    pub fn share_text(&self, text: &str) -> Result<(), MobileSecurityError> {
        self.0
            .run_mobile_plugin::<()>("shareText", ShareTextArgs { text })
            .map_err(|e| map_security_bridge_err(&e.to_string()))
    }

    pub fn share_file(&self, path: &str, mime_type: &str) -> Result<(), MobileSecurityError> {
        self.0
            .run_mobile_plugin::<()>("shareFile", ShareFileArgs { path, mime_type })
            .map_err(|e| map_security_bridge_err(&e.to_string()))
    }

    pub fn wake_lock_state(&self) -> Result<WakeLockState, MobileSecurityError> {
        let st = self.status()?;
        Ok(WakeLockState {
            enabled: st.wake_lock_active,
        })
    }
}

fn map_security_bridge_err(raw: &str) -> MobileSecurityError {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("biometric_rejected")
        || lower.contains("cancel")
        || lower.contains("auth_failed")
    {
        MobileSecurityError::BiometricRejected
    } else if lower.contains("not_available") {
        MobileSecurityError::NotAvailable
    } else {
        MobileSecurityError::MobileBridge(raw.to_string())
    }
}
