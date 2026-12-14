mod agents;
mod app_icon;
pub mod cli;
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
    /// Reloads settings.json when the CLI (or a hand edit) changes it.
    settings_watcher: Mutex<Option<fs::Watcher>>,
    /// Files opened by `pitwall edit`, by edit id: they may be outside the
    /// open folder, so each grants the preview that one file until it's done.
    edits: Arc<Edits>,
}

#[derive(Default)]
struct Edits {
    next: std::sync::atomic::AtomicU64,
    open: Mutex<HashMap<u64, (PathBuf, tokio::sync::oneshot::Sender<()>)>>,
}

impl Edits {
    fn start(&self, path: &Path, done: tokio::sync::oneshot::Sender<()>) -> u64 {
        let id = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        self.open.lock().unwrap().insert(id, (path.to_path_buf(), done));
        id
    }

    /// Ends an edit, letting a waiting `pitwall edit --wait` return.
    fn finish(&self, id: u64) {
        if let Some((_, done)) = self.open.lock().unwrap().remove(&id) {
            let _ = done.send(());
        }
    }

    /// `path` if an open edit granted it (exact file, after canonicalizing).
    fn granted(&self, path: &Path) -> Option<PathBuf> {
        let path = dunce::canonicalize(path).ok()?;
        self.open.lock().unwrap().values().any(|(p, _)| *p == path).then_some(path)
    }
}

impl AppState {
    /// The open folder; file commands fail until one is opened.
    fn root(&self) -> Result<PathBuf, String> {
        self.root.lock().unwrap().clone().ok_or_else(|| "no folder open".into())
    }

    fn list_dir(&self, path: &str) -> Result<Vec<fs::Entry>, String> {
        let dir = fs::resolve_within(&self.root()?, Path::new(path)).map_err(err)?;
        fs::list_dir(&dir).map_err(err)
    }

    // Files can also come from the repository's other work trees (see
    // `git::within_repo`): agents often work in one next to the open folder.
    fn read_text(&self, path: &str) -> Result<fs::TextFile, String> {
        let file = match self.edits.granted(Path::new(path)) {
            Some(file) => file,
            None => git::within_repo(&self.root()?, Path::new(path), fs::resolve_within).map_err(err)?.1,
        };
        fs::read_text(&file, MAX_TEXT_BYTES).map_err(err)
    }

    fn write_text(&self, path: &str, contents: &str, expected: Option<&str>) -> Result<fs::WriteResult, String> {
        let file = match self.edits.granted(Path::new(path)) {
            Some(file) => file,
            None => git::within_repo(&self.root()?, Path::new(path), fs::resolve_writable).map_err(err)?.1,
        };
        if file.is_dir() {
            return Err("is a directory".into());
        }
        fs::write_text(&file, contents, expected).map_err(err)
    }

    /// Records the MCP token of PTY `id` so [`Self::end_pty`] can revoke it.
    fn track_token(&self, id: u32, token: String) {
        self.tokens.lock().unwrap().insert(id, token);
    }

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
    edits: Arc<Edits>,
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

    fn edit_file(&self, client: &mcp::Client, path: &Path, done: tokio::sync::oneshot::Sender<()>) {
        let id = self.edits.start(path, done);
        let sent = self.app.emit("agent-edit-file", serde_json::json!({ "session": client.session, "path": path, "id": id }));
        if sent.is_err() {
            self.edits.finish(id);
        }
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

/// `path` canonicalized, if it is a directory.
fn canonical_dir(path: &str) -> Result<PathBuf, String> {
    let root = dunce::canonicalize(PathBuf::from(path)).map_err(err)?;
    if !root.is_dir() {
        return Err("not a directory".into());
    }
    Ok(root)
}

/// A tab id is a UUID; anything else stays out of the shell's environment.
fn is_tab_id(id: &str) -> bool {
    id.len() == 36
        && id.char_indices().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == '-' } else { c.is_ascii_hexdigit() })
}

/// Where a new shell starts: its session's folder if it still exists, else home.
fn session_cwd(cwd: Option<&str>, home: Option<PathBuf>) -> PathBuf {
    cwd.and_then(|c| dunce::canonicalize(PathBuf::from(c)).ok())
        .filter(|c| c.is_dir())
        .or(home)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Sets the opened folder: file commands and `pwfile://` are confined to it,
/// and changes inside it are emitted as `fs-changed` (plus `git-changed` for
/// commits, staging and checkouts).
#[tauri::command]
fn open_root(app: tauri::AppHandle, state: State<AppState>, path: String) -> Result<String, String> {
    let root = canonical_dir(&path)?;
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
    state.list_dir(&path)
}

#[tauri::command]
fn read_text(state: State<AppState>, path: String) -> Result<fs::TextFile, String> {
    state.read_text(&path)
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
    state.write_text(&path, &contents, expected.as_deref())
}

/// Uncommitted changes in the open folder. Git runs off the main thread.
#[tauri::command]
async fn git_status(state: State<'_, AppState>) -> Result<Vec<git::Change>, String> {
    let root = state.root()?;
    tauri::async_runtime::spawn_blocking(move || git::status(&root)).await.map_err(err)?.map_err(err)
}

#[tauri::command]
async fn file_diff(state: State<'_, AppState>, path: String) -> Result<git::FileDiff, String> {
    let root = state.root()?;
    tauri::async_runtime::spawn_blocking(move || {
        let (root, file) = git::within_repo(&root, &PathBuf::from(path), git::resolve_within)?;
        git::file_diff(&root, &file, MAX_TEXT_BYTES as u64)
    })
        .await
        .map_err(err)?
        .map_err(err)
}

/// The open folder's repository's work trees, for the worktree switcher.
#[tauri::command]
async fn git_worktrees(state: State<'_, AppState>) -> Result<Vec<git::Worktree>, String> {
    let root = state.root()?;
    tauri::async_runtime::spawn_blocking(move || git::list_worktrees(&root)).await.map_err(err)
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

/// The real location of a folder, so picking the open folder through a
/// symlink or a different spelling isn't treated as switching folders.
#[tauri::command]
fn resolve_folder(path: String) -> Result<String, String> {
    Ok(dunce::canonicalize(PathBuf::from(path)).map_err(err)?.to_string_lossy().into_owned())
}

/// Quits after the frontend confirmed nothing unsaved is lost.
#[tauri::command]
fn quit_app(app: tauri::AppHandle) {
    app.exit(0);
}

/// Light or dark Dock icon, following the theme's scheme (macOS only).
#[tauri::command]
fn set_app_icon(app: tauri::AppHandle, light: bool) -> Result<(), String> {
    app.run_on_main_thread(move || app_icon::set(light)).map_err(err)
}

/// The user is done with a file `pitwall edit` opened: a waiting
/// `pitwall edit --wait` returns, and the preview loses access to the file.
#[tauri::command]
fn edit_done(state: State<AppState>, id: u64) {
    state.edits.finish(id);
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
    tab_id: Option<String>,
    cwd: Option<String>,
    cols: u16,
    rows: u16,
    on_data: Channel<InvokeResponseBody>,
) -> Result<u32, String> {
    let cwd = session_cwd(cwd.as_deref(), app.path().home_dir().ok());
    let token = state.mcp.register(mcp::Client { session, folder: cwd.clone() });
    let mut env = match state.agents.get() {
        Some(a) => a.session_env(&token).map_err(err)?,
        None => vec![],
    };
    if let Some(id) = tab_id.filter(|id| is_tab_id(id)) {
        env.push(("PITWALL_TAB_ID".into(), id));
    }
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
    state.track_token(id, token);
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
    // The page that showed them is gone: let waiting `pitwall edit`s return.
    let edits: Vec<u64> = state.edits.open.lock().unwrap().keys().copied().collect();
    for id in edits {
        state.edits.finish(id);
    }
}

/// macOS app menu with "Settings…" (⌘,) after "About", and a Quit that asks
/// the frontend first (the built-in one quits even with unsaved edits). Other
/// platforms keep no menu bar and open settings from inside the app.
#[cfg(target_os = "macos")]
fn app_menu(app: &tauri::AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{Menu, MenuItem, MenuItemKind, PredefinedMenuItem};

    perf::mark("menu_start");
    let menu = Menu::default(app)?;
    if let Some(MenuItemKind::Submenu(app_menu)) = menu.items()?.into_iter().next() {
        let settings = MenuItem::with_id(app, "settings", "Settings…", true, Some("CmdOrCtrl+,"))?;
        app_menu.insert(&settings, 2)?;
        app_menu.insert(&PredefinedMenuItem::separator(app)?, 3)?;
        let items = app_menu.items()?;
        if let Some(MenuItemKind::Predefined(_)) = items.last() {
            app_menu.remove_at(items.len() - 1)?;
        }
        let quit = MenuItem::with_id(app, "quit", format!("Quit {}", app.package_info().name), true, Some("CmdOrCtrl+Q"))?;
        app_menu.append(&quit)?;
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
        match event.id().as_ref() {
            "settings" => {
                let _ = app.emit("open-settings", ());
            }
            // The frontend checks for unsaved edits, then calls `quit_app`.
            "quit" => {
                let _ = app.emit("quit-requested", ());
            }
            _ => {}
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
            let host = Arc::new(AppHost {
                app: app.handle().clone(),
                selection: state.selection.clone(),
                edits: state.edits.clone(),
            });
            // Agents still work as plain terminals if the server can't start.
            match mcp::serve(state.mcp.clone(), host) {
                Ok(port) => {
                    let dir = app.path().app_data_dir()?.join("agents");
                    let exe = std::env::current_exe()?;
                    let config = config_dir(app.handle()).map_err(anyhow::Error::msg)?;
                    match agents::Agents::new(port, &dir, &exe, &config) {
                        Ok(a) => {
                            let _ = state.agents.set(a);
                        }
                        Err(e) => eprintln!("pitwall: agent files unavailable: {e}"),
                    }
                }
                Err(e) => eprintln!("pitwall: MCP server failed to start: {e}"),
            }
            let emitter = app.handle().clone();
            let watched = config_dir(app.handle())
                .map_err(anyhow::Error::msg)
                .and_then(|dir| settings::watch(&dir, move || drop(emitter.emit("settings-changed", ()))));
            match watched {
                Ok(w) => *state.settings_watcher.lock().unwrap() = Some(w),
                Err(e) => eprintln!("pitwall: settings changes from outside won't show until restart: {e}"),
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
            git_worktrees,
            edit_done,
            set_app_icon,
            load_state,
            save_state,
            set_selection,
            resolve_folder,
            quit_app,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn opened(root: &Path) -> AppState {
        let state = AppState::default();
        *state.root.lock().unwrap() = Some(canonical_dir(&root.to_string_lossy()).unwrap());
        state
    }

    fn s(p: PathBuf) -> String {
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn file_commands_need_an_open_folder() {
        let state = AppState::default();
        assert_eq!(state.list_dir("/").unwrap_err(), "no folder open");
        assert_eq!(state.read_text("/x").unwrap_err(), "no folder open");
        assert_eq!(state.write_text("/x", "", None).unwrap_err(), "no folder open");
    }

    #[test]
    fn file_commands_stay_inside_the_open_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(tmp.path()).unwrap();
        let root = base.join("open");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("a.txt"), "hi").unwrap();
        std::fs::write(base.join("secret.txt"), "no").unwrap();
        let state = opened(&root);

        assert_eq!(state.list_dir(&s(root.clone())).unwrap().len(), 2);
        assert_eq!(state.read_text(&s(root.join("a.txt"))).unwrap().text, "hi");
        assert!(state.list_dir(&s(base.clone())).is_err());
        assert!(state.read_text(&s(base.join("secret.txt"))).is_err());
        assert!(state.read_text(&s(root.join("../secret.txt"))).is_err());
        assert!(state.write_text(&s(base.join("secret.txt")), "x", None).is_err());
        assert!(state.write_text(&s(base.join("new.txt")), "x", None).is_err());
        assert_eq!(std::fs::read_to_string(base.join("secret.txt")).unwrap(), "no");
        assert!(!base.join("new.txt").exists());

        assert!(matches!(state.write_text(&s(root.join("sub/new.txt")), "x", None), Ok(fs::WriteResult::Saved { .. })));
        assert_eq!(state.write_text(&s(root.join("sub")), "x", None).unwrap_err(), "is a directory");
        assert!(root.join("sub").is_dir());
    }



    #[test]
    fn previews_read_and_save_files_in_the_repositorys_other_worktrees() {
        let (_tmp, root, wt, _) = crate::git::testing::repo_and_worktree();
        std::fs::write(wt.join("plan.md"), "# Plan").unwrap();
        let state = opened(&root);

        assert_eq!(state.read_text(&s(wt.join("plan.md"))).unwrap().text, "# Plan");
        assert_eq!(state.read_text(&s(wt.join("a.txt"))).unwrap().text, "main");
        assert_eq!(state.read_text(&s(root.join("../repo-wt/plan.md"))).unwrap().text, "# Plan");

        let token = state.read_text(&s(wt.join("plan.md"))).unwrap().token;
        assert!(matches!(
            state.write_text(&s(wt.join("plan.md")), "# Plan v2", Some(&token)),
            Ok(fs::WriteResult::Saved { .. })
        ));
        assert_eq!(std::fs::read_to_string(wt.join("plan.md")).unwrap(), "# Plan v2");
        // A file the agent deleted can be saved again, in place.
        assert!(state.write_text(&s(wt.join("docs-new.md")), "x", None).is_ok());
        assert!(wt.join("docs-new.md").is_file());
    }

    #[test]
    fn other_folders_next_to_the_repository_stay_closed() {
        let (_tmp, root, wt, other) = crate::git::testing::repo_and_worktree();
        let state = opened(&root);
        assert!(state.read_text(&s(other.join("secret.txt"))).is_err());
        assert!(state.write_text(&s(other.join("secret.txt")), "x", None).is_err());
        assert!(state.write_text(&s(other.join("new.txt")), "x", None).is_err());
        assert_eq!(std::fs::read_to_string(other.join("secret.txt")).unwrap(), "no");
        assert!(!other.join("new.txt").exists());
        // The tree shows the open folder only, not the work tree.
        assert!(state.list_dir(&s(wt.clone())).is_err());
        assert!(state.list_dir(&s(root.clone())).is_ok());
        // `..` in a path to write is refused outright, even into a work tree.
        assert!(state.write_text(&s(root.join("../repo-wt/x.txt")), "x", None).is_err());
    }

    #[test]
    fn worktree_access_follows_the_open_folder() {
        let (_tmp, root, wt, other) = crate::git::testing::repo_and_worktree();
        let state = opened(&other);
        assert!(state.read_text(&s(wt.join("a.txt"))).is_err());
        *state.root.lock().unwrap() = Some(canonical_dir(&s(root.clone())).unwrap());
        assert!(state.read_text(&s(wt.join("a.txt"))).is_ok());
    }

    #[test]
    fn switching_folders_revokes_the_old_one() {
        let tmp = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(tmp.path()).unwrap();
        for d in ["one", "two"] {
            std::fs::create_dir(base.join(d)).unwrap();
            std::fs::write(base.join(d).join("f.txt"), d).unwrap();
        }
        let state = opened(&base.join("one"));
        assert!(state.read_text(&s(base.join("one/f.txt"))).is_ok());
        *state.root.lock().unwrap() = Some(canonical_dir(&s(base.join("two"))).unwrap());
        assert!(state.read_text(&s(base.join("one/f.txt"))).is_err());
        assert_eq!(state.read_text(&s(base.join("two/f.txt"))).unwrap().text, "two");
    }

    #[test]
    fn only_uuids_become_tab_ids() {
        assert!(is_tab_id("0c07269b-e130-4f68-a77d-5d7e022b324f"));
        assert!(is_tab_id("0C07269B-E130-4F68-A77D-5D7E022B324F"));
        for bad in ["", "abc", "0c07269b-e130-4f68-a77d-5d7e022b324", "0c07269b-e130-4f68-a77d-5d7e022b324fa",
            "0c07269be-130-4f68-a77d-5d7e022b324f", "0c07269b-e130-4f68-a77d-5d7e022b324g", "0c07269b-e130-4f68-a77d-5d7e022b32;f",
            "$(rm -rf ~)-e130-4f68-a77d-5d7e022b3"] {
            assert!(!is_tab_id(bad), "{bad}");
        }
    }

    #[test]
    fn opened_folders_must_be_existing_directories() {
        let tmp = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::write(base.join("f"), "").unwrap();
        std::fs::create_dir(base.join("d")).unwrap();
        assert_eq!(canonical_dir(&s(base.join("d/../d"))).unwrap(), base.join("d"));
        assert_eq!(canonical_dir(&s(base.join("f"))).unwrap_err(), "not a directory");
        assert!(canonical_dir(&s(base.join("missing"))).is_err());
    }

    #[test]
    fn shells_start_in_their_folder_or_fall_back_home() {
        let tmp = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::write(base.join("f"), "").unwrap();
        let home = Some(PathBuf::from("/home/me"));
        assert_eq!(session_cwd(Some(&s(base.clone())), home.clone()), base);
        assert_eq!(session_cwd(Some(&s(base.join("gone"))), home.clone()), PathBuf::from("/home/me"));
        assert_eq!(session_cwd(Some(&s(base.join("f"))), home.clone()), PathBuf::from("/home/me"));
        assert_eq!(session_cwd(None, home), PathBuf::from("/home/me"));
        assert_eq!(session_cwd(None, None), PathBuf::from("/"));
    }

    #[test]
    fn ending_a_pty_revokes_its_token_and_agent_files() {
        let tmp = tempfile::tempdir().unwrap();
        let state = AppState::default();
        let _ = state.agents.set(agents::Agents::new(1, tmp.path(), Path::new("/app/Pitwall"), tmp.path()).unwrap());
        let token = state.mcp.register(mcp::Client { session: 1, folder: "/".into() });
        let other = state.mcp.register(mcp::Client { session: 2, folder: "/".into() });
        let env = state.agents.get().unwrap().session_env(&token).unwrap();
        let config = PathBuf::from(&env.iter().find(|(k, _)| k == "PITWALL_MCP_CONFIG").unwrap().1);
        assert!(config.is_file());
        state.track_token(7, token.clone());
        state.track_token(8, other.clone());

        state.end_pty(7);
        assert!(state.mcp.get(&token).is_none());
        assert!(!config.exists());
        assert!(state.mcp.get(&other).is_some(), "other sessions keep their token");
        // Ending twice (pty_kill, then the exit callback) is harmless.
        state.end_pty(7);
        state.end_pty(99);
        assert!(state.mcp.get(&other).is_some());
    }

    #[test]
    fn end_all_revokes_every_token() {
        let state = AppState::default();
        let tokens: Vec<String> =
            (1..=3).map(|i| state.mcp.register(mcp::Client { session: i, folder: "/".into() })).collect();
        for (i, t) in tokens.iter().enumerate() {
            state.track_token(i as u32, t.clone());
        }
        end_all(&state);
        assert!(tokens.iter().all(|t| state.mcp.get(t).is_none()));
        assert!(state.tokens.lock().unwrap().is_empty());
    }

    #[test]
    fn edits_grant_exactly_their_file_until_done() {
        let tmp = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::create_dir(base.join("open")).unwrap();
        let msg = base.join("COMMIT_EDITMSG");
        std::fs::write(&msg, "wip").unwrap();
        std::fs::write(base.join("other.txt"), "no").unwrap();
        let state = opened(&base.join("open"));
        assert!(state.read_text(&s(msg.clone())).is_err());

        let (done, mut finished) = tokio::sync::oneshot::channel();
        let id = state.edits.start(&msg, done);
        assert_eq!(state.read_text(&s(msg.clone())).unwrap().text, "wip");
        // Through another spelling of the same file, too.
        assert_eq!(state.read_text(&s(base.join("open/../COMMIT_EDITMSG"))).unwrap().text, "wip");
        assert!(matches!(state.write_text(&s(msg.clone()), "Fix it", None), Ok(fs::WriteResult::Saved { .. })));
        assert_eq!(std::fs::read_to_string(&msg).unwrap(), "Fix it");
        // Only that file.
        assert!(state.read_text(&s(base.join("other.txt"))).is_err());
        assert!(finished.try_recv().is_err(), "still open");

        state.edits.finish(id);
        assert!(finished.try_recv().is_ok(), "the waiting edit returns");
        assert!(state.read_text(&s(msg.clone())).is_err(), "access ends with the edit");
        state.edits.finish(id); // twice: no-op
    }

    #[test]
    fn end_all_releases_waiting_edits() {
        let state = AppState::default();
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("f");
        std::fs::write(&f, "").unwrap();
        let (done, mut finished) = tokio::sync::oneshot::channel();
        state.edits.start(&dunce::canonicalize(&f).unwrap(), done);
        end_all(&state);
        assert!(finished.try_recv().is_ok());
        assert!(state.edits.open.lock().unwrap().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn end_all_kills_running_shells() {
        let state = AppState::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let argv = ["/bin/sh".to_string(), "-c".into(), "exec sleep 60".into()];
        let id = state.ptys.spawn(&argv, Path::new("/"), &[], 80, 24, |_| {}, move || tx.send(()).unwrap()).unwrap();
        let token = state.mcp.register(mcp::Client { session: 1, folder: "/".into() });
        state.track_token(id, token.clone());
        end_all(&state);
        rx.recv_timeout(std::time::Duration::from_secs(10)).expect("shell ended");
        assert!(state.ptys.write(id, b"x").is_err());
        assert!(state.mcp.get(&token).is_none());
    }
}
