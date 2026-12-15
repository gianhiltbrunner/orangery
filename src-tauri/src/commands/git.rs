//! Git for the tree and preview: status, a file's diff, the work trees.

use std::path::PathBuf;

use tauri::State;

use crate::error::{Error, Result};
use crate::git;
use crate::state::{AppState, MAX_TEXT_BYTES};

/// Uncommitted changes in the open folder. Git runs off the main thread.
#[tauri::command]
pub async fn git_status(window: tauri::Window, state: State<'_, AppState>) -> Result<Vec<git::Change>> {
    let root = state.root(window.label())?;
    tauri::async_runtime::spawn_blocking(move || git::status(&root)).await?.map_err(Error::git)
}

#[tauri::command]
pub async fn file_diff(window: tauri::Window, state: State<'_, AppState>, path: String) -> Result<git::FileDiff> {
    let root = state.root(window.label())?;
    tauri::async_runtime::spawn_blocking(move || {
        let (root, file) = git::within_repo(&root, &PathBuf::from(path), git::resolve_within)?;
        git::file_diff(&root, &file, MAX_TEXT_BYTES as u64).map_err(Error::git)
    })
    .await?
}

/// The open folder's repository's work trees, for the worktree switcher.
#[tauri::command]
pub async fn git_worktrees(window: tauri::Window, state: State<'_, AppState>) -> Result<Vec<git::Worktree>> {
    let root = state.root(window.label())?;
    tauri::async_runtime::spawn_blocking(move || git::list_worktrees(&root)).await.map_err(Error::from)
}
