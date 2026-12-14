mod agents;
mod app_icon;
mod aws;
mod sandbox;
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

/// Everything is per window (by label): each window has its own open folder,
/// watcher, preview selection and terminals.
#[derive(Default)]
struct AppState {
    roots: Mutex<HashMap<String, PathBuf>>,
    watchers: Mutex<HashMap<String, fs::Watcher>>,
    ptys: pty::PtyManager,
    mcp: Arc<mcp::Registry>,
    agents: OnceLock<agents::Agents>,
    /// Each PTY's MCP token (revoked when it ends) and window.
    tokens: Mutex<HashMap<u32, (String, String)>>,
    selections: Arc<Mutex<HashMap<String, mcp::Selection>>>,
    /// Reloads settings.json when the CLI (or a hand edit) changes it.
    settings_watcher: Mutex<Option<fs::Watcher>>,
    /// AWS for sandboxes: signs their requests with host credentials.
    aws: Arc<aws::Proxy>,
    aws_port: OnceLock<u16>,
    /// Windows that still have to agree to quitting (unsaved edits ask first).
    quitting: Mutex<std::collections::HashSet<String>>,
    /// Files opened by `orangery edit`, by edit id: they may be outside the
    /// open folder, so each grants the preview that one file until it's done.
    edits: Arc<Edits>,
}

#[derive(Default)]
struct Edits {
    next: std::sync::atomic::AtomicU64,
    /// By id: the file, the window showing it, and who waits for it.
    open: Mutex<HashMap<u64, (PathBuf, String, tokio::sync::oneshot::Sender<()>)>>,
}

impl Edits {
    fn start(&self, path: &Path, window: &str, done: tokio::sync::oneshot::Sender<()>) -> u64 {
        let id = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        self.open.lock().unwrap().insert(id, (path.to_path_buf(), window.to_owned(), done));
        id
    }

    /// Ends an edit, letting a waiting `orangery edit --wait` return.
    fn finish(&self, id: u64) {
        if let Some((_, _, done)) = self.open.lock().unwrap().remove(&id) {
            let _ = done.send(());
        }
    }

    /// Ends the edits shown in `window` (all of them for `None`).
    fn finish_window(&self, window: Option<&str>) {
        let ids: Vec<u64> = self
            .open
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, (_, w, _))| window.is_none_or(|win| w == win))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.finish(id);
        }
    }

    /// `path` if an open edit granted it (exact file, after canonicalizing).
    fn granted(&self, path: &Path) -> Option<PathBuf> {
        let path = dunce::canonicalize(path).ok()?;
        self.open.lock().unwrap().values().any(|(p, _, _)| *p == path).then_some(path)
    }
}

impl AppState {
    /// The window's open folder; file commands fail until one is opened.
    fn root(&self, window: &str) -> Result<PathBuf, String> {
        self.roots.lock().unwrap().get(window).cloned().ok_or_else(|| "no folder open".into())
    }

    fn list_dir(&self, window: &str, path: &str) -> Result<Vec<fs::Entry>, String> {
        let dir = fs::resolve_within(&self.root(window)?, Path::new(path)).map_err(err)?;
        fs::list_dir(&dir).map_err(err)
    }

    // Files can also come from the repository's other work trees (see
    // `git::within_repo`): agents often work in one next to the open folder.
    fn read_text(&self, window: &str, path: &str) -> Result<fs::TextFile, String> {
        let file = match self.edits.granted(Path::new(path)) {
            Some(file) => file,
            None => git::within_repo(&self.root(window)?, Path::new(path), fs::resolve_within).map_err(err)?.1,
        };
        fs::read_text(&file, MAX_TEXT_BYTES).map_err(err)
    }

    fn write_text(
        &self,
        window: &str,
        path: &str,
        contents: &str,
        expected: Option<&str>,
    ) -> Result<fs::WriteResult, String> {
        let file = match self.edits.granted(Path::new(path)) {
            Some(file) => file,
            None => git::within_repo(&self.root(window)?, Path::new(path), fs::resolve_writable).map_err(err)?.1,
        };
        if file.is_dir() {
            return Err("is a directory".into());
        }
        fs::write_text(&file, contents, expected).map_err(err)
    }

    /// What a sandboxed tab gets from Orangery, if it asks and the MCP server
    /// runs (off: nothing at all). Its token is made once and kept in its folder.
    fn injection(&self, spec: &sandbox::SandboxSpec) -> Option<sandbox::Injection> {
        let agents = self.agents.get().filter(|_| spec.inject)?;
        if !sandbox::valid_name(&spec.name) {
            return None;
        }
        let dir = agents.sandbox_dir(sandbox::tab_id(&spec.name));
        let token = std::fs::read_to_string(dir.join("token"))
            .ok()
            .map(|t| t.trim().to_owned())
            .filter(|t| mcp::is_token(t))
            .unwrap_or_else(mcp::new_token);
        // AWS: a placeholder key per tab (kept in its folder), registered with
        // the signing proxy for this host profile.
        let aws = spec.aws.as_ref().filter(|a| aws::valid_profile(&a.profile) && aws::valid_region(&a.region)).and_then(|a| {
            let port = *self.aws_port.get()?;
            let akid = std::fs::read_to_string(dir.join("aws-akid"))
                .ok()
                .map(|k| k.trim().to_owned())
                .filter(|k| aws::is_akid(k))
                .unwrap_or_else(aws::new_akid);
            let _ = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join("aws-akid"), &akid));
            let session = aws::Session { profile: a.profile.clone(), region: a.region.clone(), sandbox: spec.name.clone() };
            self.aws.register(&akid, session);
            Some((akid, port, a.region.clone()))
        });
        Some(sandbox::Injection { dir, port: agents.port(), token, mcp: spec.mcp, aws })
    }

    /// Records PTY `id`'s MCP token and window, so [`Self::end_pty`] can
    /// revoke it and [`end_window`] can find it.
    fn track_token(&self, id: u32, token: String, window: &str) {
        self.tokens.lock().unwrap().insert(id, (token, window.to_owned()));
    }

    fn end_pty(&self, id: u32) {
        if let Some((token, _)) = self.tokens.lock().unwrap().remove(&id) {
            self.mcp.unregister(&token);
            if let Some(a) = self.agents.get() {
                a.end_session(&token);
            }
        }
    }
}

/// What MCP tool calls and status reports do: they reach the UI as events.
/// Events go to the window of the session they're about.
struct AppHost {
    app: tauri::AppHandle,
    selections: Arc<Mutex<HashMap<String, mcp::Selection>>>,
    edits: Arc<Edits>,
}

impl mcp::Host for AppHost {
    fn selection(&self, client: &mcp::Client) -> Option<mcp::Selection> {
        self.selections.lock().unwrap().get(&client.window).cloned()
    }

    fn open_file(&self, client: &mcp::Client, path: &Path, line: Option<u32>, end_line: Option<u32>, diff: bool) {
        let mode = if diff { "diff" } else { "file" };
        let _ = self.app.emit_to(
            client.window.as_str(),
            "agent-open-file",
            serde_json::json!({
                "session": client.session, "path": path, "line": line, "endLine": end_line, "mode": mode
            }),
        );
    }

    fn edit_file(&self, client: &mcp::Client, path: &Path, done: tokio::sync::oneshot::Sender<()>) {
        let id = self.edits.start(path, &client.window, done);
        let event = serde_json::json!({ "session": client.session, "path": path, "id": id });
        let sent = self.app.emit_to(client.window.as_str(), "agent-edit-file", event);
        if sent.is_err() {
            self.edits.finish(id);
        }
    }

    fn request_access(&self, client: &mcp::Client, host: &str, reason: &str) {
        let event = serde_json::json!({ "session": client.session, "sandbox": client.sandbox, "host": host, "reason": reason });
        let _ = self.app.emit_to(client.window.as_str(), "agent-request-access", event);
    }

    fn status(&self, client: &mcp::Client, state: &str, message: Option<&str>) {
        let _ = self.app.emit_to(
            client.window.as_str(),
            "agent-status",
            serde_json::json!({ "session": client.session, "state": state, "message": message }),
        );
    }
    fn claude_session(&self, client: &mcp::Client, id: &str) {
        let _ = self.app.emit_to(
            client.window.as_str(),
            "agent-claude-session",
            serde_json::json!({ "session": client.session, "id": id }),
        );
    }
}

/// Claude settings every host session's Claude gets (`--settings`): a
/// SessionStart hook that tells Orangery which conversation the tab runs, so
/// a restart resumes it even after `/clear`, `/resume` or compaction. The
/// hook is quiet and harmless when Orangery's server is off.
const CLAUDE_SETTINGS: &str = r#"{
  "hooks": {
    "SessionStart": [
      { "hooks": [{ "type": "command", "command": "\"$ORANGERY_BIN\" claude-session", "timeout": 10 }] }
    ]
  }
}
"#;

/// Writes [`CLAUDE_SETTINGS`] into the config folder (once per run) and
/// returns its path.
fn claude_settings(app: &tauri::AppHandle) -> Option<PathBuf> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| {
        let path = config_dir(app).ok()?.join("claude-settings.json");
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::write(&path, CLAUDE_SETTINGS).ok()?;
        Some(path)
    })
    .clone()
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
fn open_root(window: tauri::Window, state: State<AppState>, path: String) -> Result<String, String> {
    let root = canonical_dir(&path)?;
    let label = window.label().to_owned();
    let (emitter, git_emitter, to, git_to) = (window.clone(), window.clone(), label.clone(), label.clone());
    let watcher = fs::watch(
        &root,
        move |paths| {
            let _ = emitter.emit_to(to.as_str(), "fs-changed", paths);
        },
        move || {
            let _ = git_emitter.emit_to(git_to.as_str(), "git-changed", ());
        },
    )
    .map_err(err)?;
    state.watchers.lock().unwrap().insert(label.clone(), watcher);
    let shown = root.to_string_lossy().into_owned();
    state.roots.lock().unwrap().insert(label, root);
    Ok(shown)
}

#[tauri::command]
fn list_dir(window: tauri::Window, state: State<AppState>, path: String) -> Result<Vec<fs::Entry>, String> {
    state.list_dir(window.label(), &path)
}

#[tauri::command]
fn read_text(window: tauri::Window, state: State<AppState>, path: String) -> Result<fs::TextFile, String> {
    state.read_text(window.label(), &path)
}

/// Creates an empty file (and missing folders) inside the open folder; never
/// replaces anything. Returns its path.
#[tauri::command]
fn create_file(window: tauri::Window, state: State<AppState>, path: String) -> Result<String, String> {
    let file = fs::create_file(&state.root(window.label())?, Path::new(&path)).map_err(err)?;
    Ok(file.to_string_lossy().into_owned())
}

/// Saves an edit from the preview. `expected` is the token from `read_text`;
/// `None` overwrites whatever is on disk.
#[tauri::command]
fn write_text(
    window: tauri::Window,
    state: State<AppState>,
    path: String,
    contents: String,
    expected: Option<String>,
) -> Result<fs::WriteResult, String> {
    state.write_text(window.label(), &path, &contents, expected.as_deref())
}

/// Uncommitted changes in the open folder. Git runs off the main thread.
#[tauri::command]
async fn git_status(window: tauri::Window, state: State<'_, AppState>) -> Result<Vec<git::Change>, String> {
    let root = state.root(window.label())?;
    tauri::async_runtime::spawn_blocking(move || git::status(&root)).await.map_err(err)?.map_err(err)
}

#[tauri::command]
async fn file_diff(window: tauri::Window, state: State<'_, AppState>, path: String) -> Result<git::FileDiff, String> {
    let root = state.root(window.label())?;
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
async fn git_worktrees(window: tauri::Window, state: State<'_, AppState>) -> Result<Vec<git::Worktree>, String> {
    let root = state.root(window.label())?;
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

/// A window agrees to quit (nothing unsaved, or the user said discard). The
/// app quits once every window asked has agreed, so a window without edits
/// can't quit while another still asks about its unsaved changes.
#[tauri::command]
fn quit_app(app: tauri::AppHandle, window: tauri::Window, state: State<AppState>) {
    if agree_to_quit(&state, window.label()) {
        app.exit(0);
    }
}

/// Records `window`'s agreement; true once no window is left to ask.
fn agree_to_quit(state: &AppState, window: &str) -> bool {
    let mut waiting = state.quitting.lock().unwrap();
    waiting.remove(window);
    waiting.is_empty()
}

/// Asks every window whether it may quit (see [`quit_app`]).
#[cfg(target_os = "macos")]
fn request_quit(app: &tauri::AppHandle) {
    let labels: std::collections::HashSet<String> = app.webview_windows().into_keys().collect();
    *app.state::<AppState>().quitting.lock().unwrap() = labels;
    let _ = app.emit("quit-requested", ());
}

/// Light or dark Dock icon, following the theme's scheme (macOS only).
#[tauri::command]
fn set_app_icon(app: tauri::AppHandle, light: bool) -> Result<(), String> {
    app.run_on_main_thread(move || app_icon::set(light)).map_err(err)
}

/// Which sandbox providers are installed (never installs anything).
#[tauri::command]
async fn sandbox_status() -> sandbox::Status {
    tauri::async_runtime::spawn_blocking(sandbox::status).await.unwrap_or_default()
}

/// `sbx policy ls --json`: the global network rules (the settings lay them out).
#[tauri::command]
async fn sandbox_policy() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(sandbox::policy_json).await.map_err(err)?
}

/// Allows or denies a host for every sandbox (`sbx policy allow|deny network`).
#[tauri::command]
async fn sandbox_policy_set(allow: bool, host: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || sandbox::policy_set(allow, &host, None)).await.map_err(err)?
}

/// Drops a global rule (`sbx policy rm network --resource`).
#[tauri::command]
async fn sandbox_policy_remove(host: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || sandbox::policy_remove(&host)).await.map_err(err)?
}

/// Creates a tab's sandbox with its agent's own network rules, before the
/// terminal attaches to it (see `sandbox::prepare`).
#[tauri::command]
async fn sandbox_prepare(state: State<'_, AppState>, spec: sandbox::SandboxSpec, cwd: String) -> Result<(), String> {
    let inj = state.injection(&spec);
    tauri::async_runtime::spawn_blocking(move || sandbox::prepare(&spec, Path::new(&cwd), inj.as_ref()))
        .await
        .map_err(err)?
}

/// Whether a Claude subscription login for sandboxes is stored.
#[tauri::command]
fn claude_login_status(app: tauri::AppHandle) -> Result<bool, String> {
    Ok(sandbox::claude_login_path(&config_dir(&app)?).is_file())
}

/// Stores a token from `claude setup-token` for Claude in sandboxes.
#[tauri::command]
fn claude_login_set(app: tauri::AppHandle, token: String) -> Result<(), String> {
    sandbox::set_claude_login(&config_dir(&app)?, &token)
}

#[tauri::command]
fn claude_login_remove(app: tauri::AppHandle) -> Result<(), String> {
    sandbox::remove_claude_login(&config_dir(&app)?)
}

/// The host's AWS profiles, for choosing which one signs a sandbox's requests.
#[tauri::command]
async fn aws_profiles() -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(aws::list_profiles).await.map_err(err)?
}

/// The user allowed a sandboxed agent's request: `host` for that sandbox only.
#[tauri::command]
async fn sandbox_allow(name: String, host: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || sandbox::policy_set(true, &host, Some(&name))).await.map_err(err)?
}

/// Removes a closed tab's sandbox, and the files Orangery gave it.
#[tauri::command]
fn sandbox_remove(state: State<AppState>, name: String) -> Result<(), String> {
    sandbox::remove(&name)?;
    state.aws.unregister_sandbox(&name);
    if let Some(agents) = state.agents.get() {
        let _ = std::fs::remove_dir_all(agents.sandbox_dir(sandbox::tab_id(&name)));
    }
    Ok(())
}

/// Whether Orangery's MCP server is running (it can be turned off).
#[tauri::command]
fn mcp_running(state: State<AppState>) -> bool {
    state.agents.get().is_some()
}

/// The user is done with a file `orangery edit` opened: a waiting
/// `orangery edit --wait` returns, and the preview loses access to the file.
#[tauri::command]
fn edit_done(state: State<AppState>, id: u64) {
    state.edits.finish(id);
}

/// The user's current preview selection, for the `get_selection` tool.
#[tauri::command]
fn set_selection(window: tauri::Window, state: State<AppState>, selection: Option<mcp::Selection>) {
    let mut all = state.selections.lock().unwrap();
    match selection {
        Some(s) => all.insert(window.label().to_owned(), s),
        None => all.remove(window.label()),
    };
}

/// Starts a shell for UI session `session` in `cwd` (its folder), or the home
/// folder if that is missing or gone. The shell gets its own MCP token.
#[tauri::command]
fn pty_spawn(
    app: tauri::AppHandle,
    window: tauri::Window,
    state: State<AppState>,
    session: u32,
    tab_id: Option<String>,
    cwd: Option<String>,
    cols: u16,
    rows: u16,
    sandbox: Option<sandbox::SandboxSpec>,
    claude_session: Option<String>,
    on_data: Channel<InvokeResponseBody>,
) -> Result<u32, String> {
    let cwd = session_cwd(cwd.as_deref(), app.path().home_dir().ok());
    let label = window.label().to_owned();
    // Sandboxed: `sbx run …` instead of a login shell, and none of Orangery's
    // variables (its MCP server, CLI and editor are on the host, out of reach).
    let client = mcp::Client { session, folder: cwd.clone(), window: label.clone(), sandbox: None };
    let (argv, env, token) = match &sandbox {
        Some(spec) => {
            let sbx = sandbox::find_sbx(std::env::var_os("PATH"))
                .ok_or("Docker Sandboxes (sbx) isn't installed. See Settings > Sandbox.")?;
            let inj = state.injection(spec);
            let client = mcp::Client { sandbox: Some(spec.name.clone()), ..client };
            // Claude's subscription login, if the user stored one.
            let login = config_dir(&app).ok().map(|d| sandbox::claude_login_path(&d)).filter(|p| p.is_file());
            let argv = sandbox::sbx_argv_full(&sbx, spec, &cwd, inj.as_ref(), login.as_deref())?;
            // The sandbox's token (from its folder) opens this session.
            let token = match &inj {
                Some(inj) => {
                    state.mcp.register_with(&inj.token, client);
                    inj.token.clone()
                }
                None => state.mcp.register(client),
            };
            (argv, vec![], token)
        }
        None => (pty::default_shell(), vec![], state.mcp.register(client)),
    };
    // Every PTY has a token, so its exit reaches its window; only host
    // sessions get it in their environment.
    let mut env = env;
    if sandbox.is_none() {
        if let Some(a) = state.agents.get() {
            env = a.session_env(&token).map_err(err)?;
        }
        let dir = config_dir(&app).ok();
        if let Some(id) = tab_id.filter(|id| is_tab_id(id)) {
            // The conversation Claude last reported for this tab: its hook's
            // file first (the latest word), then what the tab saved, else the
            // tab's own id.
            let resume = dir
                .as_deref()
                .and_then(|d| settings::read_claude_session(d, &id))
                .or_else(|| claude_session.filter(|s| mcp::is_uuid(s)))
                .unwrap_or_else(|| id.clone());
            env.push(("ORANGERY_CLAUDE_SESSION".into(), resume.to_ascii_lowercase()));
            env.push(("ORANGERY_TAB_ID".into(), id));
        }
        // Claude's `--settings` (the hook) works with or without the server.
        if let Some(path) = claude_settings(&app) {
            env.push(("ORANGERY_CLAUDE_SETTINGS".into(), path.to_string_lossy().into_owned()));
        }
        // Where the hook writes (the CLI needs it with the server off too).
        if let Some(d) = dir.filter(|_| !env.iter().any(|(k, _)| k == "ORANGERY_CONFIG_DIR")) {
            env.push(("ORANGERY_CONFIG_DIR".into(), d.to_string_lossy().into_owned()));
        }
        if !env.iter().any(|(k, _)| k == "ORANGERY_BIN") {
            if let Ok(exe) = std::env::current_exe() {
                env.push(("ORANGERY_BIN".into(), exe.to_string_lossy().into_owned()));
            }
        }
    }
    let id_cell = Arc::new(OnceLock::<u32>::new());
    let exit_id = id_cell.clone();
    let spawned = state.ptys.spawn(
            &argv,
            &cwd,
            &env,
            cols,
            rows,
            move |bytes| {
                let _ = on_data.send(InvokeResponseBody::Raw(bytes));
            },
            move || {
                if let Some(id) = exit_id.get() {
                    let state = app.state::<AppState>();
                    let window = state.tokens.lock().unwrap().get(id).map(|(_, w)| w.clone());
                    state.end_pty(*id);
                    if let Some(window) = window {
                        let _ = app.emit_to(window.as_str(), "pty-exit", *id);
                    }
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
    state.track_token(id, token, &label);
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

/// Kills every PTY and revokes its MCP token (quitting).
fn end_all(state: &AppState) {
    state.ptys.kill_all();
    let ids: Vec<u32> = state.tokens.lock().unwrap().keys().copied().collect();
    for id in ids {
        state.end_pty(id);
    }
    // The pages that showed them are gone: let waiting `orangery edit`s return.
    state.edits.finish_window(None);
}

/// Ends what `window` ran: its PTYs and their tokens, and its edits. On a
/// page reload the frontend's handles are gone, so these would be orphaned.
/// `closed`: the window is gone, so its folder, watcher and selection go too.
fn end_window(state: &AppState, window: &str, closed: bool) {
    let ids: Vec<u32> =
        state.tokens.lock().unwrap().iter().filter(|(_, (_, w))| w == window).map(|(id, _)| *id).collect();
    for id in ids {
        state.ptys.kill(id);
        state.end_pty(id);
    }
    state.edits.finish_window(Some(window));
    if closed {
        state.roots.lock().unwrap().remove(window);
        state.watchers.lock().unwrap().remove(window);
        state.selections.lock().unwrap().remove(window);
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
    // File menu (the default's second): New File and New Window on top.
    if let Some(MenuItemKind::Submenu(file)) = menu.items()?.into_iter().nth(1) {
        let new_file = MenuItem::with_id(app, "new-file", "New File…", true, Some("CmdOrCtrl+N"))?;
        let new_window = MenuItem::with_id(app, "new-window", "New Window", true, Some("CmdOrCtrl+Shift+N"))?;
        file.insert(&new_file, 0)?;
        file.insert(&new_window, 1)?;
        file.insert(&PredefinedMenuItem::separator(app)?, 2)?;
    }
    Ok(menu)
}

/// Sends a menu command to the focused window (else the main one).
#[cfg(target_os = "macos")]
fn emit_to_focused(app: &tauri::AppHandle, event: &str) {
    let windows = app.webview_windows();
    let label = windows
        .iter()
        .find(|(_, w)| w.is_focused().unwrap_or(false))
        .map(|(l, _)| l.clone())
        .unwrap_or_else(|| "main".into());
    let _ = app.emit_to(label.as_str(), event, ());
}

/// Opens another window ("win-2", "win-3", ...) like the main one: its own
/// folder and session tabs, which aren't restored after a restart.
fn open_window(app: &tauri::AppHandle) -> tauri::Result<()> {
    let taken = app.webview_windows();
    let n = (2..).find(|n| !taken.contains_key(&format!("win-{n}"))).unwrap_or(2);
    open_window_numbered(app, n)
}

/// Window `win-<n>`; it restores its own tabs (`sessions-win-<n>`), if any.
fn open_window_numbered(app: &tauri::AppHandle, n: u32) -> tauri::Result<()> {
    let mut config = app.config().app.windows.first().cloned().unwrap_or_default();
    config.label = format!("win-{n}");
    config.title = format!("{} ({n})", config.title);
    let window = tauri::WebviewWindowBuilder::from_config(app, &config)?.build()?;
    let _ = window.set_focus();
    Ok(())
}

#[tauri::command]
fn new_window(app: tauri::AppHandle) -> Result<(), String> {
    open_window(&app).map_err(err)
}

/// A window the user closes takes its tabs with it, unless it's the last
/// one (closing that quits on Windows and Linux, and its tabs come back).
/// Quitting doesn't come through here, so every window's tabs are kept.
#[tauri::command]
fn forget_window(app: tauri::AppHandle, window: tauri::Window) -> Result<(), String> {
    if app.webview_windows().len() <= 1 {
        return Ok(());
    }
    match settings::window_state(window.label()) {
        Some(name) => settings::remove(&config_dir(&app)?, &name).map_err(err),
        None => Ok(()),
    }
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
                .initialization_script(format!("window.__ORANGERY_PERF__ = {};", perf::page_config()))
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
            // Menu items act on the focused window.
            "settings" => emit_to_focused(app, "open-settings"),
            "new-file" => emit_to_focused(app, "new-file"),
            "new-window" => {
                let _ = open_window(app);
            }
            // The frontend checks for unsaved edits, then calls `quit_app`.
            "quit" => request_quit(app),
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
            if perf::get().is_none() {
                if let Ok(dir) = app.path().app_config_dir() {
                    settings::migrate_config_dir(&dir);
                }
            }
            main_window(app)?;
            perf::mark("window_created");
            if let Ok(dir) = config_dir(app.handle()) {
                settings::prune_claude_sessions(&dir, std::time::Duration::from_secs(90 * 24 * 3600));
            }
            // The other windows that had tabs when the app last quit.
            if perf::get().is_none() {
                if let Ok(dir) = config_dir(app.handle()) {
                    for label in settings::saved_windows(&dir) {
                        if let Some(n) = label.strip_prefix("win-").and_then(|n| n.parse().ok()) {
                            let _ = open_window_numbered(app.handle(), n);
                        }
                    }
                }
            }
            let state = app.state::<AppState>();
            let host = Arc::new(AppHost {
                app: app.handle().clone(),
                selections: state.selections.clone(),
                edits: state.edits.clone(),
            });
            // Agents still work as plain terminals if the server can't start,
            // or if the user turned it off (e.g. policies that allow local MCP
            // servers only in a sandbox): then it isn't started at all.
            let wanted = config_dir(app.handle())
                .ok()
                .and_then(|dir| settings::load(&dir, "settings").ok().flatten())
                .is_none_or(|s| s["mcpServer"] != false);
            let served = if wanted { mcp::serve(state.mcp.clone(), host) } else { Err(anyhow::anyhow!("turned off")) };
            match served {
                Ok(port) => {
                    // The AWS signing proxy comes and goes with the MCP server.
                    match aws::serve(state.aws.clone()) {
                        Ok(p) => {
                            let _ = state.aws_port.set(p);
                        }
                        Err(e) => eprintln!("orangery: AWS proxy failed to start: {e}"),
                    }
                    let dir = app.path().app_data_dir()?.join("agents");
                    let exe = std::env::current_exe()?;
                    let config = config_dir(app.handle()).map_err(anyhow::Error::msg)?;
                    match agents::Agents::new(port, &dir, &exe, &config) {
                        Ok(a) => {
                            let _ = state.agents.set(a);
                        }
                        Err(e) => eprintln!("orangery: agent files unavailable: {e}"),
                    }
                }
                Err(e) if wanted => eprintln!("orangery: MCP server failed to start: {e}"),
                Err(_) => {}
            }
            let emitter = app.handle().clone();
            let watched = config_dir(app.handle())
                .map_err(anyhow::Error::msg)
                .and_then(|dir| settings::watch(&dir, move || drop(emitter.emit("settings-changed", ()))));
            match watched {
                Ok(w) => *state.settings_watcher.lock().unwrap() = Some(w),
                Err(e) => eprintln!("orangery: settings changes from outside won't show until restart: {e}"),
            }
            perf::mark("setup_done");
            Ok(())
        })
        .register_asynchronous_uri_scheme_protocol(protocol::SCHEME, |ctx, request, responder| {
            // Each window's previews read from its own folder.
            let root = ctx.app_handle().state::<AppState>().roots.lock().unwrap().get(ctx.webview_label()).cloned();
            let path = request.uri().path().to_owned();
            // File reads stay off the webview's thread.
            std::thread::spawn(move || responder.respond(protocol::serve(root.as_deref(), &path)));
        })
        // A reload drops the frontend's handles, so its PTYs would be orphaned.
        .on_page_load(|webview, payload| {
            if payload.event() == tauri::webview::PageLoadEvent::Started {
                end_window(&webview.state::<AppState>(), webview.label(), false);
            } else {
                perf::mark("page_loaded");
            }
        })
        .invoke_handler(tauri::generate_handler![
            open_root,
            list_dir,
            read_text,
            write_text,
            create_file,
            git_status,
            file_diff,
            git_worktrees,
            edit_done,
            new_window,
            forget_window,
            sandbox_status,
            sandbox_remove,
            sandbox_policy,
            sandbox_policy_set,
            sandbox_policy_remove,
            sandbox_prepare,
            sandbox_allow,
            aws_profiles,
            claude_login_status,
            claude_login_set,
            claude_login_remove,
            mcp_running,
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
        .run(|app, event| match event {
            tauri::RunEvent::Exit => end_all(&app.state::<AppState>()),
            // A closed window's terminals, edits and folder go with it.
            tauri::RunEvent::WindowEvent { label, event: tauri::WindowEvent::Destroyed, .. } => {
                let state = app.state::<AppState>();
                end_window(&state, &label, true);
                // Closed while quitting: one less window to wait for.
                let was_waiting = state.quitting.lock().unwrap().contains(&label);
                if was_waiting && agree_to_quit(&state, &label) {
                    app.exit(0);
                }
            }
            _ => {}
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened(root: &Path) -> AppState {
        let state = AppState::default();
        state.roots.lock().unwrap().insert("main".into(), canonical_dir(&root.to_string_lossy()).unwrap());
        state
    }

    fn s(p: PathBuf) -> String {
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn file_commands_need_an_open_folder() {
        let state = AppState::default();
        assert_eq!(state.list_dir("main", "/").unwrap_err(), "no folder open");
        assert_eq!(state.read_text("main", "/x").unwrap_err(), "no folder open");
        assert_eq!(state.write_text("main", "/x", "", None).unwrap_err(), "no folder open");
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

        assert_eq!(state.list_dir("main", &s(root.clone())).unwrap().len(), 2);
        assert_eq!(state.read_text("main", &s(root.join("a.txt"))).unwrap().text, "hi");
        assert!(state.list_dir("main", &s(base.clone())).is_err());
        assert!(state.read_text("main", &s(base.join("secret.txt"))).is_err());
        assert!(state.read_text("main", &s(root.join("../secret.txt"))).is_err());
        assert!(state.write_text("main", &s(base.join("secret.txt")), "x", None).is_err());
        assert!(state.write_text("main", &s(base.join("new.txt")), "x", None).is_err());
        assert_eq!(std::fs::read_to_string(base.join("secret.txt")).unwrap(), "no");
        assert!(!base.join("new.txt").exists());

        assert!(matches!(state.write_text("main", &s(root.join("sub/new.txt")), "x", None), Ok(fs::WriteResult::Saved { .. })));
        assert_eq!(state.write_text("main", &s(root.join("sub")), "x", None).unwrap_err(), "is a directory");
        assert!(root.join("sub").is_dir());
    }



    #[test]
    fn previews_read_and_save_files_in_the_repositorys_other_worktrees() {
        let (_tmp, root, wt, _) = crate::git::testing::repo_and_worktree();
        std::fs::write(wt.join("plan.md"), "# Plan").unwrap();
        let state = opened(&root);

        assert_eq!(state.read_text("main", &s(wt.join("plan.md"))).unwrap().text, "# Plan");
        assert_eq!(state.read_text("main", &s(wt.join("a.txt"))).unwrap().text, "main");
        assert_eq!(state.read_text("main", &s(root.join("../repo-wt/plan.md"))).unwrap().text, "# Plan");

        let token = state.read_text("main", &s(wt.join("plan.md"))).unwrap().token;
        assert!(matches!(
            state.write_text("main", &s(wt.join("plan.md")), "# Plan v2", Some(&token)),
            Ok(fs::WriteResult::Saved { .. })
        ));
        assert_eq!(std::fs::read_to_string(wt.join("plan.md")).unwrap(), "# Plan v2");
        // A file the agent deleted can be saved again, in place.
        assert!(state.write_text("main", &s(wt.join("docs-new.md")), "x", None).is_ok());
        assert!(wt.join("docs-new.md").is_file());
    }

    #[test]
    fn other_folders_next_to_the_repository_stay_closed() {
        let (_tmp, root, wt, other) = crate::git::testing::repo_and_worktree();
        let state = opened(&root);
        assert!(state.read_text("main", &s(other.join("secret.txt"))).is_err());
        assert!(state.write_text("main", &s(other.join("secret.txt")), "x", None).is_err());
        assert!(state.write_text("main", &s(other.join("new.txt")), "x", None).is_err());
        assert_eq!(std::fs::read_to_string(other.join("secret.txt")).unwrap(), "no");
        assert!(!other.join("new.txt").exists());
        // The tree shows the open folder only, not the work tree.
        assert!(state.list_dir("main", &s(wt.clone())).is_err());
        assert!(state.list_dir("main", &s(root.clone())).is_ok());
        // `..` in a path to write is refused outright, even into a work tree.
        assert!(state.write_text("main", &s(root.join("../repo-wt/x.txt")), "x", None).is_err());
    }

    #[test]
    fn worktree_access_follows_the_open_folder() {
        let (_tmp, root, wt, other) = crate::git::testing::repo_and_worktree();
        let state = opened(&other);
        assert!(state.read_text("main", &s(wt.join("a.txt"))).is_err());
        state.roots.lock().unwrap().insert("main".into(), canonical_dir(&s(root.clone())).unwrap());
        assert!(state.read_text("main", &s(wt.join("a.txt"))).is_ok());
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
        assert!(state.read_text("main", &s(base.join("one/f.txt"))).is_ok());
        state.roots.lock().unwrap().insert("main".into(), canonical_dir(&s(base.join("two"))).unwrap());
        assert!(state.read_text("main", &s(base.join("one/f.txt"))).is_err());
        assert_eq!(state.read_text("main", &s(base.join("two/f.txt"))).unwrap().text, "two");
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
        let _ = state.agents.set(agents::Agents::new(1, tmp.path(), Path::new("/app/Orangery"), tmp.path()).unwrap());
        let token = state.mcp.register(mcp::Client { session: 1, folder: "/".into(), window: "main".into(), sandbox: None });
        let other = state.mcp.register(mcp::Client { session: 2, folder: "/".into(), window: "main".into(), sandbox: None });
        let env = state.agents.get().unwrap().session_env(&token).unwrap();
        let config = PathBuf::from(&env.iter().find(|(k, _)| k == "ORANGERY_MCP_CONFIG").unwrap().1);
        assert!(config.is_file());
        state.track_token(7, token.clone(), "main");
        state.track_token(8, other.clone(), "main");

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
            (1..=3).map(|i| state.mcp.register(mcp::Client { session: i, folder: "/".into(), window: "main".into(), sandbox: None })).collect();
        for (i, t) in tokens.iter().enumerate() {
            state.track_token(i as u32, t.clone(), "main");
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
        assert!(state.read_text("main", &s(msg.clone())).is_err());

        let (done, mut finished) = tokio::sync::oneshot::channel();
        let id = state.edits.start(&msg, "main", done);
        assert_eq!(state.read_text("main", &s(msg.clone())).unwrap().text, "wip");
        // Through another spelling of the same file, too.
        assert_eq!(state.read_text("main", &s(base.join("open/../COMMIT_EDITMSG"))).unwrap().text, "wip");
        assert!(matches!(state.write_text("main", &s(msg.clone()), "Fix it", None), Ok(fs::WriteResult::Saved { .. })));
        assert_eq!(std::fs::read_to_string(&msg).unwrap(), "Fix it");
        // Only that file.
        assert!(state.read_text("main", &s(base.join("other.txt"))).is_err());
        assert!(finished.try_recv().is_err(), "still open");

        state.edits.finish(id);
        assert!(finished.try_recv().is_ok(), "the waiting edit returns");
        assert!(state.read_text("main", &s(msg.clone())).is_err(), "access ends with the edit");
        state.edits.finish(id); // twice: no-op
    }

    #[test]
    fn end_all_releases_waiting_edits() {
        let state = AppState::default();
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("f");
        std::fs::write(&f, "").unwrap();
        let (done, mut finished) = tokio::sync::oneshot::channel();
        state.edits.start(&dunce::canonicalize(&f).unwrap(), "main", done);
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
        let token = state.mcp.register(mcp::Client { session: 1, folder: "/".into(), window: "main".into(), sandbox: None });
        state.track_token(id, token.clone(), "main");
        end_all(&state);
        rx.recv_timeout(std::time::Duration::from_secs(10)).expect("shell ended");
        assert!(state.ptys.write(id, b"x").is_err());
        assert!(state.mcp.get(&token).is_none());
    }

    #[test]
    fn each_window_reads_only_its_own_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(tmp.path()).unwrap();
        for d in ["one", "two"] {
            std::fs::create_dir(base.join(d)).unwrap();
            std::fs::write(base.join(d).join("f.txt"), d).unwrap();
        }
        let state = AppState::default();
        state.roots.lock().unwrap().insert("main".into(), base.join("one"));
        state.roots.lock().unwrap().insert("win-2".into(), base.join("two"));
        assert_eq!(state.read_text("main", &s(base.join("one/f.txt"))).unwrap().text, "one");
        assert_eq!(state.read_text("win-2", &s(base.join("two/f.txt"))).unwrap().text, "two");
        assert!(state.read_text("main", &s(base.join("two/f.txt"))).is_err());
        assert!(state.read_text("win-2", &s(base.join("one/f.txt"))).is_err());
        assert!(state.write_text("win-2", &s(base.join("one/f.txt")), "x", None).is_err());
        assert_eq!(state.read_text("win-3", &s(base.join("one/f.txt"))).unwrap_err(), "no folder open");
    }

    #[cfg(unix)]
    #[test]
    fn ending_a_window_ends_only_its_shells_and_edits() {
        let state = AppState::default();
        let spawn = |window: &str| {
            let (tx, rx) = std::sync::mpsc::channel();
            let argv = ["/bin/sh".to_string(), "-c".into(), "exec sleep 60".into()];
            let id = state.ptys.spawn(&argv, Path::new("/"), &[], 80, 24, |_| {}, move || tx.send(()).unwrap()).unwrap();
            let token = state.mcp.register(mcp::Client { session: id, folder: "/".into(), window: window.into(), sandbox: None });
            state.track_token(id, token.clone(), window);
            (id, token, rx)
        };
        let (main_id, main_token, main_exit) = spawn("main");
        let (other_id, other_token, other_exit) = spawn("win-2");
        let tmp = tempfile::tempdir().unwrap();
        let f = dunce::canonicalize(tmp.path()).unwrap();
        let (done_main, mut main_finished) = tokio::sync::oneshot::channel();
        let (done_other, mut other_finished) = tokio::sync::oneshot::channel();
        state.edits.start(&f, "main", done_main);
        state.edits.start(&f, "win-2", done_other);
        state.roots.lock().unwrap().insert("win-2".into(), f.clone());

        // A reload of win-2: its shell and edit end, its folder stays.
        end_window(&state, "win-2", false);
        other_exit.recv_timeout(std::time::Duration::from_secs(10)).expect("win-2's shell ended");
        assert!(state.mcp.get(&other_token).is_none());
        assert!(other_finished.try_recv().is_ok());
        assert!(state.roots.lock().unwrap().contains_key("win-2"));
        // main is untouched.
        assert!(state.ptys.write(main_id, b"").is_ok());
        assert!(state.mcp.get(&main_token).is_some());
        assert!(main_finished.try_recv().is_err());
        assert!(main_exit.try_recv().is_err());
        let _ = other_id;

        // Closing win-2 drops its folder too.
        end_window(&state, "win-2", true);
        assert!(!state.roots.lock().unwrap().contains_key("win-2"));
        end_all(&state);
        main_exit.recv_timeout(std::time::Duration::from_secs(10)).expect("main's shell ended at quit");
    }

    #[test]
    fn quitting_waits_for_every_window() {
        let state = AppState::default();
        *state.quitting.lock().unwrap() = ["main".to_string(), "win-2".to_string()].into();
        assert!(!agree_to_quit(&state, "win-2"), "main hasn't agreed yet");
        assert!(!agree_to_quit(&state, "win-2"), "agreeing twice doesn't count twice");
        assert!(agree_to_quit(&state, "main"));
        // Outside a quit request (e.g. non-macOS, one window) agreeing quits.
        assert!(agree_to_quit(&AppState::default(), "main"));
    }
}
