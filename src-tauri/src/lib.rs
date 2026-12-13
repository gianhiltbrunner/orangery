mod agents;
mod fs;
mod git;
mod mcp;
mod perf;
mod protocol;
mod pty;
mod settings;

#[cfg(test)]
mod perf_tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{Emitter, Manager, State};

/// Largest text file the preview reads in full.
const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Default)]
struct AppState {
    root: Mutex<Option<PathBuf>>,
    watcher: Mutex<Option<fs::Watcher>>,
    ptys: pty::PtyManager,
    mcp: Arc<mcp::Registry>,
    agents: OnceLock<agents::Agents>,
    /// MCP token of each PTY, revoked when it ends.
    tokens: Mutex<HashMap<u32, String>>,
    selection: Arc<Mutex<Option<mcp::Selection>>>,
}

impl AppState {
    fn end_pty(&self, id: u32) {
        if let Some(token) = self.tokens.lock().unwrap().remove(&id) {
            self.mcp.unregister(&token);
            if let Some(a) = self.agents.get() {
                a.end_session(&token);
            }
        }
    }
}

/// What MCP tool calls and status reports do: they reach the UI as events.
struct AppHost {
    app: tauri::AppHandle,
    selection: Arc<Mutex<Option<mcp::Selection>>>,
}

impl mcp::Host for AppHost {
    fn selection(&self) -> Option<mcp::Selection> {
        self.selection.lock().unwrap().clone()
    }

    fn open_file(&self, client: &mcp::Client, path: &Path, line: Option<u32>, end_line: Option<u32>, diff: bool) {
        let mode = if diff { "diff" } else { "file" };
        let _ = self.app.emit(
            "agent-open-file",
            serde_json::json!({
                "session": client.session, "path": path, "line": line, "endLine": end_line, "mode": mode
            }),
        );
    }

    fn status(&self, client: &mcp::Client, state: &str, message: Option<&str>) {
        let _ = self.app.emit(
            "agent-status",
            serde_json::json!({ "session": client.session, "state": state, "message": message }),
        );
    }
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Sets the opened folder: file commands and `pwfile://` are confined to it,
/// and changes inside it are emitted as `fs-changed` (plus `git-changed` for
/// commits, staging and checkouts).
#[tauri::command]
fn open_root(app: tauri::AppHandle, state: State<AppState>, path: String) -> Result<String, String> {
    let root = PathBuf::from(path).canonicalize().map_err(err)?;
    if !root.is_dir() {
        return Err("not a directory".into());
    }
    let (emitter, git_emitter) = (app.clone(), app.clone());
    let watcher = fs::watch(
        &root,
        move |paths| {
            let _ = emitter.emit("fs-changed", paths);
        },
        move || {
            let _ = git_emitter.emit("git-changed", ());
        },
    )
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

/// Saves an edit from the preview. `expected` is the token from `read_text`;
/// `None` overwrites whatever is on disk.
#[tauri::command]
fn write_text(
    state: State<AppState>,
    path: String,
    contents: String,
    expected: Option<String>,
) -> Result<fs::WriteResult, String> {
    let root = state.root.lock().unwrap().clone().ok_or("no folder open")?;
    let file = fs::resolve_writable(&root, &PathBuf::from(path)).map_err(err)?;
    if file.is_dir() {
        return Err("is a directory".into());
    }
    fs::write_text(&file, &contents, expected.as_deref()).map_err(err)
}

/// Uncommitted changes in the open folder. Git runs off the main thread.
#[tauri::command]
async fn git_status(state: State<'_, AppState>) -> Result<Vec<git::Change>, String> {
    let root = state.root.lock().unwrap().clone().ok_or("no folder open")?;
    tauri::async_runtime::spawn_blocking(move || git::status(&root)).await.map_err(err)?.map_err(err)
}

#[tauri::command]
async fn file_diff(state: State<'_, AppState>, path: String) -> Result<git::FileDiff, String> {
    let root = state.root.lock().unwrap().clone().ok_or("no folder open")?;
    let file = git::resolve_within(&root, &PathBuf::from(path)).map_err(err)?;
    tauri::async_runtime::spawn_blocking(move || git::file_diff(&root, &file, MAX_TEXT_BYTES as u64))
        .await
        .map_err(err)?
        .map_err(err)
}

/// Where settings live; a perf run uses its own folder instead.
fn config_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    match perf::get() {
        Some(p) => Ok(p.dir.clone()),
        None => app.path().app_config_dir().map_err(err),
    }
}

#[tauri::command]
fn load_state(app: tauri::AppHandle, name: String) -> Result<Option<serde_json::Value>, String> {
    settings::load(&config_dir(&app)?, &name).map_err(err)
}

#[tauri::command]
fn save_state(app: tauri::AppHandle, name: String, value: serde_json::Value) -> Result<(), String> {
    settings::save(&config_dir(&app)?, &name, &value).map_err(err)
}

/// Perf mode only: a named point an outside runner can sample at.
#[tauri::command]
fn perf_checkpoint(name: String) -> Result<(), String> {
    perf::get().ok_or("perf mode is off")?.checkpoint(&name).map_err(err)
}

/// Perf mode only: writes the report and quits.
#[tauri::command]
fn perf_finish(app: tauri::AppHandle, report: serde_json::Value) -> Result<(), String> {
    perf::get().ok_or("perf mode is off")?.finish(report).map_err(err)?;
    app.exit(0);
    Ok(())
}

/// The user's current preview selection, for the `get_selection` tool.
#[tauri::command]
fn set_selection(state: State<AppState>, selection: Option<mcp::Selection>) {
    *state.selection.lock().unwrap() = selection;
}

/// Starts a shell for UI session `session` in `cwd` (its folder), or the home
/// folder if that is missing or gone. The shell gets its own MCP token.
#[tauri::command]
fn pty_spawn(
    app: tauri::AppHandle,
    state: State<AppState>,
    session: u32,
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
    let token = state.mcp.register(mcp::Client { session, folder: cwd.clone() });
    let env = match state.agents.get() {
        Some(a) => a.session_env(&token).map_err(err)?,
        None => vec![],
    };
    let id_cell = Arc::new(OnceLock::<u32>::new());
    let exit_id = id_cell.clone();
    let spawned = state.ptys.spawn(
            &pty::default_shell(),
            &cwd,
            &env,
            cols,
            rows,
            move |bytes| {
                let _ = on_data.send(InvokeResponseBody::Raw(bytes));
            },
            move || {
                if let Some(id) = exit_id.get() {
                    app.state::<AppState>().end_pty(*id);
                    let _ = app.emit("pty-exit", *id);
                }
            },
        );
    let id = match spawned {
        Ok(id) => id,
        Err(e) => {
            state.mcp.unregister(&token);
            return Err(err(e));
        }
    };
    state.tokens.lock().unwrap().insert(id, token);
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
    state.end_pty(id);
}

/// Kills every PTY and revokes its MCP token.
fn end_all(state: &AppState) {
    state.ptys.kill_all();
    let ids: Vec<u32> = state.tokens.lock().unwrap().keys().copied().collect();
    for id in ids {
        state.end_pty(id);
    }
}

/// macOS app menu with "Settings…" (⌘,) after "About". Other platforms keep
/// no menu bar and open settings from inside the app.
#[cfg(target_os = "macos")]
fn app_menu(app: &tauri::AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{Menu, MenuItem, MenuItemKind, PredefinedMenuItem};

    perf::mark("menu_start");
    let menu = Menu::default(app)?;
    if let Some(MenuItemKind::Submenu(app_menu)) = menu.items()?.into_iter().next() {
        let settings = MenuItem::with_id(app, "settings", "Settings…", true, Some("CmdOrCtrl+,"))?;
        app_menu.insert(&settings, 2)?;
        app_menu.insert(&PredefinedMenuItem::separator(app)?, 3)?;
    }
    Ok(menu)
}

/// The window from tauri.conf.json (created here rather than by Tauri, so a
/// perf run can open it unfocused, off-screen and with its timing hook).
fn main_window(app: &mut tauri::App) -> tauri::Result<()> {
    // No Dock icon or menu bar for a perf run, so it can't be activated.
    #[cfg(target_os = "macos")]
    if perf::get().is_some() {
        app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    }
    let config = app.config().app.windows.first().cloned().unwrap_or_default();
    let builder = tauri::WebviewWindowBuilder::from_config(app.handle(), &config)?;
    let builder = match perf::get() {
        None => builder,
        Some(_) => {
            builder
                .focused(false)
                .focusable(false)
                .position(-20_000.0, -20_000.0)
                .initialization_script(format!("window.__PITWALL_PERF__ = {};", perf::page_config()))
        }
    };
    builder.build()?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    perf::mark("main");
    let builder = tauri::Builder::default();
    // A perf run must never take focus from what the user is doing.
    #[cfg(target_os = "macos")]
    let builder = builder.activate_ignoring_other_apps(perf::get().is_none());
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
        .setup(|app| {
            perf::mark("setup_start");
            main_window(app)?;
            perf::mark("window_created");
            let state = app.state::<AppState>();
            let host = Arc::new(AppHost { app: app.handle().clone(), selection: state.selection.clone() });
            // Agents still work as plain terminals if the server can't start.
            match mcp::serve(state.mcp.clone(), host) {
                Ok(port) => {
                    let dir = app.path().app_data_dir()?.join("agents");
                    match agents::Agents::new(port, &dir) {
                        Ok(a) => {
                            let _ = state.agents.set(a);
                        }
                        Err(e) => eprintln!("pitwall: agent files unavailable: {e}"),
                    }
                }
                Err(e) => eprintln!("pitwall: MCP server failed to start: {e}"),
            }
            perf::mark("setup_done");
            Ok(())
        })
        .register_asynchronous_uri_scheme_protocol(protocol::SCHEME, |ctx, request, responder| {
            let root = ctx.app_handle().state::<AppState>().root.lock().unwrap().clone();
            let path = request.uri().path().to_owned();
            // File reads stay off the webview's thread.
            std::thread::spawn(move || responder.respond(protocol::serve(root.as_deref(), &path)));
        })
        // A reload drops the frontend's handles, so its PTYs would be orphaned.
        .on_page_load(|webview, payload| {
            if payload.event() == tauri::webview::PageLoadEvent::Started {
                end_all(&webview.state::<AppState>());
            } else {
                perf::mark("page_loaded");
            }
        })
        .invoke_handler(tauri::generate_handler![
            open_root,
            list_dir,
            read_text,
            write_text,
            git_status,
            file_diff,
            load_state,
            save_state,
            set_selection,
            pty_spawn,
            pty_write,
            pty_resize,
            pty_kill,
            perf_checkpoint,
            perf_finish
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                end_all(&app.state::<AppState>());
            }
        });
}
