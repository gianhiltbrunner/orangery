//! Sandbox providers (see `sandbox`): status, network rules, a tab's
//! sandbox, and the host's AWS profiles for signing its requests.

use std::path::Path;

use tauri::{Manager, State};

use crate::error::{Error, Result};
use crate::state::AppState;
use crate::{aws, sandbox};

fn provider(id: Option<String>) -> Result<sandbox::Provider> {
    sandbox::Provider::parse(id.as_deref()).map_err(Error::invalid)
}

/// Whether a sandbox provider is installed (never installs anything).
/// Sandbox commands take the provider's id; none means the default (`sbx`).
#[tauri::command]
pub async fn sandbox_status(provider: Option<String>) -> Result<sandbox::Status> {
    let p = self::provider(provider)?;
    Ok(tauri::async_runtime::spawn_blocking(move || p.status()).await.unwrap_or_default())
}

/// The provider's global network rules (sbx: its JSON), for the settings to lay out.
#[tauri::command]
pub async fn sandbox_policy(provider: Option<String>) -> Result<String> {
    let p = self::provider(provider)?;
    tauri::async_runtime::spawn_blocking(move || p.policy_json()).await?.map_err(Error::sandbox)
}

/// Allows or denies a host for every sandbox.
#[tauri::command]
pub async fn sandbox_policy_set(provider: Option<String>, allow: bool, host: String) -> Result<String> {
    let p = self::provider(provider)?;
    tauri::async_runtime::spawn_blocking(move || p.policy_set(allow, &host, None)).await?.map_err(Error::sandbox)
}

/// Drops a global rule.
#[tauri::command]
pub async fn sandbox_policy_remove(provider: Option<String>, host: String) -> Result<String> {
    let p = self::provider(provider)?;
    tauri::async_runtime::spawn_blocking(move || p.policy_remove(&host)).await?.map_err(Error::sandbox)
}

/// Creates a tab's sandbox with its agent's own network rules, before the
/// terminal attaches to it (see `sandbox::prepare`).
#[tauri::command]
pub async fn sandbox_prepare(state: State<'_, AppState>, spec: sandbox::SandboxSpec, cwd: String) -> Result<()> {
    let inj = state.injection(&spec);
    tauri::async_runtime::spawn_blocking(move || sandbox::prepare(&spec, Path::new(&cwd), inj.as_ref()))
        .await?
        .map_err(Error::sandbox)
}

/// The host's AWS profiles, for choosing which one signs a sandbox's requests.
#[tauri::command]
pub async fn aws_profiles() -> Result<Vec<String>> {
    Ok(tauri::async_runtime::spawn_blocking(aws::list_profiles).await??)
}

/// The user allowed a sandboxed agent's request: `host` for that sandbox only.
#[tauri::command]
pub async fn sandbox_allow(provider: Option<String>, name: String, host: String) -> Result<String> {
    let p = self::provider(provider)?;
    tauri::async_runtime::spawn_blocking(move || p.policy_set(true, &host, Some(&name))).await?.map_err(Error::sandbox)
}

/// Removes a closed tab's sandbox, and the files Orangery gave it.
#[tauri::command]
pub async fn sandbox_remove(app: tauri::AppHandle, provider: Option<String>, name: String) -> Result<()> {
    let p = self::provider(provider)?;
    super::blocking(move || {
        let state = app.state::<AppState>();
        p.remove(&name).map_err(Error::sandbox)?;
        state.aws.unregister_sandbox(&name);
        if let Some(agents) = state.agents.get() {
            let _ = std::fs::remove_dir_all(agents.sandbox_dir(sandbox::tab_id(&name)));
        }
        Ok(())
    })
    .await
}
