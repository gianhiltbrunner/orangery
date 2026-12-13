mod fs;
mod protocol;
mod pty;
mod settings;

use std::path::PathBuf;
use std::sync::Mutex;

use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{Emitter, Manager, State};

/// Largest text file the preview reads in full.
const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Default)]
struct AppState {
    root: Mutex<Option<PathBuf>>,
    watcher: Mutex<Option<fs::Watcher>>,
    ptys: pty::PtyManager,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Sets the opened folder: file commands and `pwfile://` are confined to it,
/// and changes inside it are emitted as `fs-changed`.
#[tauri::command]
fn open_root(app: tauri::AppHandle, state: State<AppState>, path: String) -> Result<String, String> {
    let root = PathBuf::from(path).canonicalize().map_err(err)?;
    if !root.is_dir() {
        return Err("not a directory".into());
    }
    let emitter = app.clone();
    let watcher = fs::watch(&root, move |paths| {
        let _ = emitter.emit("fs-changed", paths);
    })
    .map_err(err)?;
    *state.watcher.lock().unwrap() = Some(watcher);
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
fn read_text(state: State<AppState>, path: String) -> Result<fs::TextFile, String> {
    let root = state.root.lock().unwrap().clone().ok_or("no folder open")?;
    let file = fs::resolve_within(&root, &PathBuf::from(path)).map_err(err)?;
    fs::read_text(&file, MAX_TEXT_BYTES).map_err(err)
}

#[tauri::command]
fn load_state(app: tauri::AppHandle, name: String) -> Result<Option<serde_json::Value>, String> {
    settings::load(&app.path().app_config_dir().map_err(err)?, &name).map_err(err)
}

#[tauri::command]
fn save_state(app: tauri::AppHandle, name: String, value: serde_json::Value) -> Result<(), String> {
    settings::save(&app.path().app_config_dir().map_err(err)?, &name, &value).map_err(err)
}

/// Starts a shell in `cwd` (a session's folder), or the home folder if it is
/// missing or gone.
#[tauri::command]
fn pty_spawn(
    app: tauri::AppHandle,
    state: State<AppState>,
    cwd: Option<String>,
    cols: u16,
    rows: u16,
    on_data: Channel<InvokeResponseBody>,
) -> Result<u32, String> {
    let cwd = cwd
        .and_then(|c| PathBuf::from(c).canonicalize().ok())
        .filter(|c| c.is_dir())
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

/// macOS app menu with "Settings…" (⌘,) after "About". Other platforms keep
/// no menu bar and open settings from inside the app.
#[cfg(target_os = "macos")]
fn app_menu(app: &tauri::AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{Menu, MenuItem, MenuItemKind, PredefinedMenuItem};

    let menu = Menu::default(app)?;
    if let Some(MenuItemKind::Submenu(app_menu)) = menu.items()?.into_iter().next() {
        let settings = MenuItem::with_id(app, "settings", "Settings…", true, Some("CmdOrCtrl+,"))?;
        app_menu.insert(&settings, 2)?;
        app_menu.insert(&PredefinedMenuItem::separator(app)?, 3)?;
    }
    Ok(menu)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(target_os = "macos")]
    let builder = builder.menu(app_menu).on_menu_event(|app, event| {
        if event.id() == "settings" {
            let _ = app.emit("open-settings", ());
        }
    });
    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .manage(AppState::default())
        .register_asynchronous_uri_scheme_protocol(protocol::SCHEME, |ctx, request, responder| {
            let root = ctx.app_handle().state::<AppState>().root.lock().unwrap().clone();
            let path = request.uri().path().to_owned();
            // File reads stay off the webview's thread.
            std::thread::spawn(move || responder.respond(protocol::serve(root.as_deref(), &path)));
        })
        // A reload drops the frontend's handles, so its PTYs would be orphaned.
        .on_page_load(|webview, payload| {
            if payload.event() == tauri::webview::PageLoadEvent::Started {
                webview.state::<AppState>().ptys.kill_all();
            }
        })
        .invoke_handler(tauri::generate_handler![
            open_root,
            list_dir,
            read_text,
            load_state,
            save_state,
            pty_spawn,
            pty_write,
            pty_resize,
            pty_kill
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                app.state::<AppState>().ptys.kill_all();
            }
        });
}
