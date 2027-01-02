//! Preparación inicial de la aplicación y cierre con la huella, la cara o el código del móvil.

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};
use tauri_plugin_mobile_security::{BiometricKind, BiometricPromptRequest, MobileSecurityExt};

use crate::app::message_error;
use crate::{TauriBoundaryError, TauriCoreState};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Choices {
    /// La persona ya ha terminado el asistente de inicio.
    done: bool,
    /// Hay que identificarse para abrir la aplicación.
    lock: bool,
}

/// Lo elegido en el asistente. Vive en un archivo aparte porque se lee antes de abrir las recetas.
pub struct SetupStore {
    path: PathBuf,
    choices: Mutex<Choices>,
}

impl SetupStore {
    pub fn open(path: PathBuf) -> Self {
        let choices = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            path,
            choices: Mutex::new(choices),
        }
    }

    fn read(&self) -> Result<Choices, TauriBoundaryError> {
        self.choices
            .lock()
            .map(|choices| *choices)
            .map_err(|_| TauriBoundaryError::StatePoisoned)
    }

    fn change(&self, edit: impl FnOnce(&mut Choices)) -> Result<(), TauriBoundaryError> {
        let failed = || message_error("setup", "No se ha podido guardar. Prueba otra vez.");
        let mut guard = self
            .choices
            .lock()
            .map_err(|_| TauriBoundaryError::StatePoisoned)?;
        let mut next = *guard;
        edit(&mut next);
        let bytes = serde_json::to_vec(&next).map_err(|_| failed())?;
        // Se escribe aparte y se renombra: un corte a medias no puede quitar el cierre.
        let partial = self.path.with_extension("tmp");
        fs::write(&partial, bytes).map_err(|_| failed())?;
        fs::rename(&partial, &self.path).map_err(|_| failed())?;
        *guard = next;
        Ok(())
    }

    pub fn is_done(&self) -> bool {
        self.read().is_ok_and(|choices| choices.done)
    }

    pub fn is_locked_at_start(&self) -> bool {
        self.read().is_ok_and(|choices| choices.lock)
    }
}

/// Con qué se identifica la persona en este móvil.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UnlockWay {
    Face,
    Finger,
    FingerOrFace,
    Code,
}

#[derive(Debug, Clone, Serialize)]
pub struct SetupView {
    done: bool,
    lock: bool,
    locked: bool,
    /// `null` si el móvil no tiene huella, cara ni código, o en el ordenador.
    way: Option<UnlockWay>,
}

fn unlock_way(app: &AppHandle) -> Option<UnlockWay> {
    if !cfg!(mobile) {
        return None;
    }
    let status = app.mobile_security().status().ok()?;
    if !status.biometrics_available {
        return None;
    }
    Some(match status.biometric_kind {
        BiometricKind::FaceId => UnlockWay::Face,
        BiometricKind::TouchId => UnlockWay::Finger,
        BiometricKind::AndroidBiometric => UnlockWay::FingerOrFace,
        BiometricKind::DesktopSimulated | BiometricKind::None => UnlockWay::Code,
    })
}

fn identify(app: &AppHandle, title: &str) -> Result<(), TauriBoundaryError> {
    app.mobile_security()
        .confirm_biometric(&BiometricPromptRequest::new(title, "Confirma que eres tú"))
        .map_err(|_| message_error("not_identified", "No te hemos reconocido. Prueba otra vez."))
}

/// Con la identificación activada, las recetas tampoco deben verse en el selector de aplicaciones.
pub(crate) fn apply_privacy_screen(app: &AppHandle, enabled: bool) {
    if let Err(err) = app.mobile_security().set_privacy_screen(enabled) {
        eprintln!("cubierta del selector de aplicaciones: {err}");
    }
}

#[tauri::command(async)]
pub fn cmd_setup(
    app: AppHandle,
    store: State<'_, SetupStore>,
    state: State<'_, TauriCoreState>,
) -> Result<SetupView, TauriBoundaryError> {
    let choices = store.read()?;
    Ok(SetupView {
        done: choices.done,
        lock: choices.lock,
        locked: state.is_locked(),
        way: unlock_way(&app),
    })
}

#[tauri::command(async)]
pub fn cmd_finish_setup(store: State<'_, SetupStore>) -> Result<(), TauriBoundaryError> {
    store.change(|choices| choices.done = true)
}

/// Activa o quita el cierre. En los dos casos hay que identificarse antes.
#[tauri::command(async)]
pub fn cmd_set_lock(
    app: AppHandle,
    store: State<'_, SetupStore>,
    enabled: bool,
) -> Result<(), TauriBoundaryError> {
    if enabled && unlock_way(&app).is_none() {
        return Err(message_error(
            "no_way",
            "Este móvil no tiene huella, cara ni código. Ponlo antes en los ajustes del móvil.",
        ));
    }
    identify(
        &app,
        if enabled {
            "Proteger tus recetas"
        } else {
            "Dejar de proteger tus recetas"
        },
    )?;
    store.change(|choices| choices.lock = enabled)?;
    apply_privacy_screen(&app, enabled);
    Ok(())
}

#[tauri::command(async)]
pub fn cmd_unlock(
    app: AppHandle,
    state: State<'_, TauriCoreState>,
) -> Result<(), TauriBoundaryError> {
    // Si la persona ha quitado el código del móvil ya no hay con qué identificarse: el propio móvil
    // está abierto, y dejarla fuera de sus recetas no protegería nada.
    if app
        .mobile_security()
        .status()
        .is_ok_and(|status| status.biometrics_available)
    {
        identify(&app, "Abrir tus recetas")?;
    }
    state.set_locked(false);
    Ok(())
}

/// Cierra la aplicación tras un rato en segundo plano.
#[tauri::command(async)]
pub fn cmd_lock(store: State<'_, SetupStore>, state: State<'_, TauriCoreState>) -> bool {
    let lock = store.is_locked_at_start();
    if lock {
        state.set_locked(true);
    }
    lock
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("cocinametu-setup-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("inicio.json");
        let store = SetupStore::open(path.clone());
        assert!(!store.is_done() && !store.is_locked_at_start());
        store.change(|c| c.done = true).expect("done");
        store.change(|c| c.lock = true).expect("lock");
        let again = SetupStore::open(path);
        assert!(again.is_done() && again.is_locked_at_start());
        fs::remove_dir_all(dir).expect("clean");
    }
}
