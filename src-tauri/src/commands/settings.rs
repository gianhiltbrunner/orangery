//! The app's JSON state files and agents' stored sandbox logins.

use crate::error::{Error, Result};
use crate::state::config_dir;
use crate::{agents, settings};

#[tauri::command]
pub async fn load_state(app: tauri::AppHandle, name: String) -> Result<Option<serde_json::Value>> {
    super::blocking(move || Ok(settings::load(&config_dir(&app)?, &name)?)).await
}

/// Sync on purpose: successive saves of a file must land in order.
#[tauri::command]
pub fn save_state(app: tauri::AppHandle, name: String, value: serde_json::Value) -> Result<()> {
    Ok(settings::save(&config_dir(&app)?, &name, &value)?)
}

/// Whether `agent`'s subscription login for sandboxes is stored.
#[tauri::command]
pub fn agent_login_status(app: tauri::AppHandle, agent: String) -> Result<bool> {
    Ok(agents::login_of(&agent).map_err(Error::invalid)?.stored(&config_dir(&app)?))
}

/// Stores a token for `agent`'s sandbox login (see `agents::Login`).
#[tauri::command]
pub fn agent_login_set(app: tauri::AppHandle, agent: String, token: String) -> Result<()> {
    agents::login_of(&agent).map_err(Error::invalid)?.set(&config_dir(&app)?, &token).map_err(Error::invalid)
}

#[tauri::command]
pub fn agent_login_remove(app: tauri::AppHandle, agent: String) -> Result<()> {
    Ok(agents::login_of(&agent).map_err(Error::invalid)?.remove(&config_dir(&app)?)?)
}
