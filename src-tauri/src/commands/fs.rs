//! The file tree and preview: open a folder, list, read, write, create and
//! trash files, all confined to the open folder (see `AppState`).

use std::path::{Path, PathBuf};

use tauri::{Emitter, Manager};

use super::blocking;
use crate::error::Result;
use crate::state::{AppState, canonical_dir};
use crate::{fs, git};

/// Sets the opened folder: file commands and `pwfile://` are confined to it,
/// and changes inside it are emitted as `fs-changed` (plus `git-changed` for
/// commits, staging and checkouts).
///
/// Like the other file commands it runs off the main thread, which also
/// carries the terminals' input and output.
#[tauri::command]
pub async fn open_root(window: tauri::Window, path: String) -> Result<String> {
    blocking(move || {
        let root = canonical_dir(&path)?;
        let label = window.label().to_owned();
        let (emitter, git_emitter, to, git_to) = (window.clone(), window.clone(), label.clone(), label.clone());
        let git_root = root.clone();
        let watcher = fs::watch(
            &root,
            move |paths| {
                let _ = emitter.emit_to(to.as_str(), "fs-changed", paths);
            },
            move || {
                git::invalidate(&git_root);
                let _ = git_emitter.emit_to(git_to.as_str(), "git-changed", ());
            },
        )?;
        let state = window.state::<AppState>();
        state.watchers.lock().unwrap().insert(label.clone(), watcher);
        let shown = root.to_string_lossy().into_owned();
        state.roots.lock().unwrap().insert(label, root);
        Ok(shown)
    })
    .await
}

#[tauri::command]
pub async fn list_dir(window: tauri::Window, path: String) -> Result<Vec<fs::Entry>> {
    blocking(move || window.state::<AppState>().list_dir(window.label(), &path)).await
}

#[tauri::command]
pub async fn read_text(window: tauri::Window, path: String) -> Result<fs::TextFile> {
    blocking(move || window.state::<AppState>().read_text(window.label(), &path)).await
}

/// Creates an empty file (and missing folders) inside the open folder; never
/// replaces anything (an `exists` error). Returns its path.
#[tauri::command]
pub async fn create_file(window: tauri::Window, path: String) -> Result<String> {
    blocking(move || {
        let root = window.state::<AppState>().root(window.label())?;
        let file = fs::create_file(&root, Path::new(&path))?;
        Ok(file.to_string_lossy().into_owned())
    })
    .await
}

/// Saves an edit from the preview. `expected` is the token from `read_text`;
/// `None` overwrites whatever is on disk.
#[tauri::command]
pub async fn write_text(
    window: tauri::Window,
    path: String,
    contents: String,
    expected: Option<String>,
) -> Result<fs::WriteResult> {
    blocking(move || window.state::<AppState>().write_text(window.label(), &path, &contents, expected.as_deref())).await
}

/// Moves a file or folder in the open folder to the Trash (see
/// `AppState::delete_path`); the watcher then reports it gone.
#[tauri::command]
pub async fn delete_path(window: tauri::Window, path: String) -> Result<()> {
    blocking(move || window.state::<AppState>().delete_path(window.label(), &path)).await
}

/// The real location of a folder, so picking the open folder through a
/// symlink or a different spelling isn't treated as switching folders.
#[tauri::command]
pub fn resolve_folder(path: String) -> Result<String> {
    Ok(dunce::canonicalize(PathBuf::from(path))?.to_string_lossy().into_owned())
}
