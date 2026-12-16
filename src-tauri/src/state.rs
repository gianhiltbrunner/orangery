//! What the app keeps per window (open folder, watcher, selection, PTYs and
//! their MCP tokens, `orangery edit` grants) and the confined file access
//! the commands go through.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use tauri::{Emitter, Manager};

use crate::error::{Error, Result};
use crate::{agents, aws, fs, git, mcp, perf, pty, sandbox};

/// Largest text file the preview reads in full.
pub const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;

/// Everything is per window (by label): each window has its own open folder,
/// watcher, preview selection and terminals.
#[derive(Default)]
pub struct AppState {
    pub roots: Mutex<HashMap<String, PathBuf>>,
    pub watchers: Mutex<HashMap<String, fs::Watcher>>,
    pub ptys: pty::PtyManager,
    pub mcp: Arc<mcp::Registry>,
    pub agents: OnceLock<agents::Agents>,
    /// Each PTY's MCP token (revoked when it ends) and window.
    pub tokens: Mutex<HashMap<u32, (String, String)>>,
    pub selections: Arc<Mutex<HashMap<String, mcp::Selection>>>,
    /// Reloads settings.json when the CLI (or a hand edit) changes it.
    pub settings_watcher: Mutex<Option<fs::Watcher>>,
    /// AWS for sandboxes: signs their requests with host credentials.
    pub aws: Arc<aws::Proxy>,
    pub aws_port: OnceLock<u16>,
    /// Windows that still have to agree to quitting (unsaved edits ask first).
    pub quitting: Mutex<HashSet<String>>,
    /// Files opened by `orangery edit`, by edit id: they may be outside the
    /// open folder, so each grants the preview that one file until it's done.
    pub edits: Arc<Edits>,
}

#[derive(Default)]
pub struct Edits {
    next: std::sync::atomic::AtomicU64,
    /// By id: the file, the window showing it, and who waits for it.
    open: Mutex<HashMap<u64, (PathBuf, String, tokio::sync::oneshot::Sender<()>)>>,
}

impl Edits {
    pub fn start(&self, path: &Path, window: &str, done: tokio::sync::oneshot::Sender<()>) -> u64 {
        let id = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        self.open.lock().unwrap().insert(id, (path.to_path_buf(), window.to_owned(), done));
        id
    }

    /// Ends an edit, letting a waiting `orangery edit --wait` return.
    pub fn finish(&self, id: u64) {
        if let Some((_, _, done)) = self.open.lock().unwrap().remove(&id) {
            let _ = done.send(());
        }
    }

    /// Ends the edits shown in `window` (all of them for `None`).
    pub fn finish_window(&self, window: Option<&str>) {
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
    pub fn root(&self, window: &str) -> Result<PathBuf> {
        self.roots.lock().unwrap().get(window).cloned().ok_or_else(Error::no_folder)
    }

    pub fn list_dir(&self, window: &str, path: &str) -> Result<Vec<fs::Entry>> {
        let dir = fs::resolve_within(&self.root(window)?, Path::new(path))?;
        Ok(fs::list_dir(&dir)?)
    }

    // Files can also come from the repository's other work trees (see
    // `git::within_repo`): agents often work in one next to the open folder.
    pub fn read_text(&self, window: &str, path: &str) -> Result<fs::TextFile> {
        let file = match self.edits.granted(Path::new(path)) {
            Some(file) => file,
            None => git::within_repo(&self.root(window)?, Path::new(path), fs::resolve_within)?.1,
        };
        Ok(fs::read_text(&file, MAX_TEXT_BYTES)?)
    }

    pub fn write_text(
        &self,
        window: &str,
        path: &str,
        contents: &str,
        expected: Option<&str>,
    ) -> Result<fs::WriteResult> {
        let file = match self.edits.granted(Path::new(path)) {
            Some(file) => file,
            None => git::within_repo(&self.root(window)?, Path::new(path), fs::resolve_writable)?.1,
        };
        if file.is_dir() {
            return Err(Error::new(crate::error::ErrorKind::IsDirectory, "is a directory"));
        }
        Ok(fs::write_text(&file, contents, expected)?)
    }

    /// Moves a file or folder to the Trash: inside the open folder (or, like
    /// `write_text`, one of its repository's other work trees), never the
    /// folder itself. Files granted by `orangery edit` aren't deletable.
    pub fn delete_path(&self, window: &str, path: &str) -> Result<()> {
        let target = git::within_repo(&self.root(window)?, Path::new(path), fs::resolve_deletable)?.1;
        Ok(fs::trash(&target)?)
    }

    /// What a sandboxed tab gets from Orangery, if it asks and the MCP server
    /// runs (off: nothing at all). Its token is made once and kept in its folder.
    pub fn injection(&self, spec: &sandbox::SandboxSpec) -> Option<sandbox::Injection> {
        let Some(agents) = self.agents.get().filter(|_| spec.inject) else {
            // Nothing from Orangery, AWS included: keys from an earlier start go.
            self.aws.unregister_sandbox(&spec.name);
            return None;
        };
        if !sandbox::valid_name(&spec.name) {
            return None;
        }
        let dir = agents.sandbox_dir(sandbox::tab_id(&spec.name));
        let token = std::fs::read_to_string(dir.join("token"))
            .ok()
            .map(|t| t.trim().to_owned())
            .filter(|t| mcp::is_token(t))
            .unwrap_or_else(mcp::new_token);
        // AWS: a placeholder key per host profile (kept in the tab's folder),
        // each registered with the signing proxy for that profile alone. The
        // tab's keys are replaced as a whole, so a profile taken off the list
        // stops working; without AWS (or a bad spec) the tab has none.
        let checked = spec.aws.as_ref().and_then(sandbox::AwsSpec::checked);
        let aws = checked.zip(self.aws_port.get().copied()).map(|((profiles, default), port)| {
            let keys = aws::tab_keys(&dir, &profiles, &default);
            aws::Access { port, keys, default }
        });
        let sessions = aws.iter().flat_map(|a| &a.keys).map(|k| {
            let session =
                aws::Session { profile: k.profile.clone(), region: k.region.clone(), sandbox: spec.name.clone() };
            (k.akid.clone(), session)
        });
        self.aws.register_sandbox(&spec.name, sessions.collect());
        Some(sandbox::Injection { dir, port: agents.port(), token, mcp: spec.mcp, aws })
    }

    /// Records PTY `id`'s MCP token and window, so [`Self::end_pty`] can
    /// revoke it and [`end_window`] can find it.
    pub fn track_token(&self, id: u32, token: String, window: &str) {
        self.tokens.lock().unwrap().insert(id, (token, window.to_owned()));
    }

    pub fn end_pty(&self, id: u32) {
        if let Some((token, _)) = self.tokens.lock().unwrap().remove(&id) {
            self.mcp.unregister(&token);
            if let Some(a) = self.agents.get() {
                a.end_session(&token);
            }
        }
    }
}

/// Kills every PTY and revokes its MCP token (quitting).
pub fn end_all(state: &AppState) {
    state.ptys.kill_all();
    git::clear_cache();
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
pub fn end_window(state: &AppState, window: &str, closed: bool) {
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

/// `path` canonicalized, if it is a directory.
pub fn canonical_dir(path: &str) -> Result<PathBuf> {
    let root = dunce::canonicalize(PathBuf::from(path))?;
    if !root.is_dir() {
        return Err(Error::invalid("not a directory"));
    }
    Ok(root)
}

/// Where settings live; a perf run uses its own folder instead, and so does
/// an app started with `ORANGERY_CONFIG_DIR` (e.g. a benchmark's fresh one).
pub fn config_dir(app: &tauri::AppHandle) -> Result<PathBuf> {
    match perf::get() {
        Some(p) => Ok(p.dir.clone()),
        None => match config_dir_override(std::env::var_os("ORANGERY_CONFIG_DIR")) {
            Some(dir) => Ok(dir),
            None => Ok(app.path().app_config_dir()?),
        },
    }
}

/// `ORANGERY_CONFIG_DIR`, if it names an absolute folder (else ignored).
pub fn config_dir_override(var: Option<std::ffi::OsString>) -> Option<PathBuf> {
    var.map(PathBuf::from).filter(|p| p.is_absolute())
}

/// What MCP tool calls and status reports do: they reach the UI as events.
/// Events go to the window of the session they're about.
pub struct AppHost {
    pub app: tauri::AppHandle,
    pub selections: Arc<Mutex<HashMap<String, mcp::Selection>>>,
    pub edits: Arc<Edits>,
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
        let event =
            serde_json::json!({ "session": client.session, "sandbox": client.sandbox, "host": host, "reason": reason });
        let _ = self.app.emit_to(client.window.as_str(), "agent-request-access", event);
    }

    fn status(&self, client: &mcp::Client, state: &str, message: Option<&str>) {
        let _ = self.app.emit_to(
            client.window.as_str(),
            "agent-status",
            serde_json::json!({ "session": client.session, "state": state, "message": message }),
        );
    }
}

#[cfg(test)]
mod tests;
