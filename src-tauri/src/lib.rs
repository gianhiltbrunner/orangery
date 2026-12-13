mod fs;
mod pty;

use std::path::PathBuf;
use std::sync::Mutex;

use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{Emitter, Manager, State};

#[derive(Default)]
struct AppState {
    root: Mutex<Option<PathBuf>>,
    ptys: pty::PtyManager,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Sets the opened folder; all file commands are confined to it.
#[tauri::command]
fn open_root(state: State<AppState>, path: String) -> Result<String, String> {
    let root = PathBuf::from(path).canonicalize().map_err(err)?;
    if !root.is_dir() {
        return Err("not a directory".into());
    }
    let shown = root.to_string_lossy().into_owned();
    *state.root.lock().unwrap() = Some(root);
    Ok(shown)
}

#[tauri::command]
fn list_dir(state: State<AppState>, path: String) -> Result<Vec<fs::Entry>, String> {
    let root = state.root.lock().unwrap().clone().ok_or("no folder open")?;
    let dir = fs::resolve_within(&root, &PathBuf::from(path)).map_err(err)?;
    fs::list_dir(&dir).map_err(err)
}

#[tauri::command]
fn pty_spawn(
    app: tauri::AppHandle,
    state: State<AppState>,
    cols: u16,
    rows: u16,
    on_data: Channel<InvokeResponseBody>,
) -> Result<u32, String> {
    let cwd = state
        .root
        .lock()
        .unwrap()
        .clone()
        .or_else(|| app.path().home_dir().ok())
        .unwrap_or_else(|| PathBuf::from("/"));
    let id_cell = std::sync::Arc::new(std::sync::OnceLock::<u32>::new());
    let exit_id = id_cell.clone();
    let id = state
        .ptys
        .spawn(
            &pty::default_shell(),
            &cwd,
            cols,
            rows,
            move |bytes| {
                let _ = on_data.send(InvokeResponseBody::Raw(bytes));
            },
            move || {
                if let Some(id) = exit_id.get() {
                    let _ = app.emit("pty-exit", *id);
                }
            },
        )
        .map_err(err)?;
    let _ = id_cell.set(id);
    Ok(id)
}

#[tauri::command]
fn pty_write(state: State<AppState>, id: u32, data: String) -> Result<(), String> {
    state.ptys.write(id, data.as_bytes()).map_err(err)
}

#[tauri::command]
fn pty_resize(state: State<AppState>, id: u32, cols: u16, rows: u16) -> Result<(), String> {
    state.ptys.resize(id, cols, rows).map_err(err)
}

#[tauri::command]
fn pty_kill(state: State<AppState>, id: u32) {
    state.ptys.kill(id);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            open_root, list_dir, pty_spawn, pty_write, pty_resize, pty_kill
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                app.state::<AppState>().ptys.kill_all();
            }
        });
}
