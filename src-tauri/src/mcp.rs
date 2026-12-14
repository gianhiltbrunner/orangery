//! A deliberately small MCP server (Streamable HTTP, JSON responses only) that
//! lets agents running in Orangery's terminals see what the user selected and
//! show files in the preview. Two tools, terse descriptions: every tool costs
//! context in every agent conversation.
//!
//! Each session gets its own bearer token, so a request identifies the tab it
//! came from. `POST /status` is a side channel for agents (or hooks) to report
//! working/idle without involving the model, and `POST /edit` opens a file in
//! the editor for `orangery edit` (the sessions' `$EDITOR`), optionally waiting
//! until the user is done with it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::extract::Request;
use axum::http::{header, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const MAX_BODY: usize = 1024 * 1024;
const MAX_SELECTION_CHARS: usize = 20_000;

const INSTRUCTIONS: &str = "Orangery is the editor hosting this terminal: when the user says \"the editor\" or \"the app\" \
     they mean Orangery, and $EDITOR opens files in it. Use its tools to read what the user selected and to show them \
     files. Its `orangery` CLI changes its settings and session profiles: see `orangery help`.";

/// What the user selected in the preview. Lines are 1-based and inclusive;
/// `None` when the preview has no line numbers (Markdown, PDF).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    pub path: String,
    pub start: Option<u32>,
    pub end: Option<u32>,
    pub text: String,
}

/// The session a token belongs to.
#[derive(Debug, Clone)]
pub struct Client {
    pub session: u32,
    pub folder: PathBuf,
    /// Label of the window the session's tab is in: its requests go there.
    pub window: String,
    /// The Docker Sandbox the session runs in (`orangery-<tab id>`), if any:
    /// it gets the sandbox's context and can ask for network access.
    pub sandbox: Option<String>,
}

/// Effects the tools have on the app; a trait so the protocol is testable.
pub trait Host: Send + Sync {
    /// What the user selected in the preview of `client`'s window.
    fn selection(&self, client: &Client) -> Option<Selection>;
    /// `diff`: show the file's uncommitted changes instead of its content.
    fn open_file(&self, client: &Client, path: &Path, line: Option<u32>, end_line: Option<u32>, diff: bool);
    fn status(&self, client: &Client, state: &str, message: Option<&str>);
    /// Opens `path` (an existing file) for editing. `done` fires when the
    /// user is done with it; dropping it ends a waiting request too.
    fn edit_file(&self, client: &Client, path: &Path, done: tokio::sync::oneshot::Sender<()>);
    /// A sandboxed agent asks the user to let its sandbox reach `host`.
    fn request_access(&self, client: &Client, host: &str, reason: &str);
    /// Claude in this session (re)started conversation `id` (its
    /// SessionStart hook: start, resume, /clear, compaction), so a restart
    /// resumes that one.
    fn claude_session(&self, _client: &Client, _id: &str) {}
}

/// A Claude session id: a UUID.
pub fn is_uuid(id: &str) -> bool {
    id.len() == 36
        && id.char_indices().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == '-' } else { c.is_ascii_hexdigit() })
}

/// A fresh random token: 32 hex characters.
pub fn new_token() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("OS random number generator");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether `s` looks like one of our tokens.
pub fn is_token(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Default)]
pub struct Registry {
    clients: Mutex<HashMap<String, Client>>,
}

impl Registry {
    /// Registers a session and returns its new token.
    pub fn register(&self, client: Client) -> String {
        let token = new_token();
        self.clients.lock().unwrap().insert(token.clone(), client);
        token
    }

    /// Registers a session under a token it already has (a sandboxed tab
    /// keeps one, so its sandbox keeps working across app restarts).
    pub fn register_with(&self, token: &str, client: Client) {
        self.clients.lock().unwrap().insert(token.to_owned(), client);
    }

    pub fn unregister(&self, token: &str) {
        self.clients.lock().unwrap().remove(token);
    }

    pub(crate) fn get(&self, token: &str) -> Option<Client> {
        self.clients.lock().unwrap().get(token).cloned()
    }
}

/// Starts the server on a random localhost port (on Tauri's tokio runtime)
/// and returns the port.
pub fn serve(registry: Arc<Registry>, host: Arc<dyn Host>) -> anyhow::Result<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    // One catch-all handler keeps the checks in a fixed order (origin, token,
    // method, body, path) instead of spreading them over routes and layers.
    let app = axum::Router::new().fallback(move |req: Request| {
        let (registry, host) = (registry.clone(), host.clone());
        async move { handle_http(&registry, host.as_ref(), req).await }
    });
    tauri::async_runtime::spawn(async move {
        match tokio::net::TcpListener::from_std(listener) {
            Ok(listener) => {
                if let Err(e) = axum::serve(listener, app).await {
                    eprintln!("orangery: MCP server stopped: {e}");
                }
            }
            Err(e) => eprintln!("orangery: MCP server failed to start: {e}"),
        }
    });
    Ok(port)
}

async fn handle_http(registry: &Registry, host: &dyn Host, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let header = |name: header::HeaderName| parts.headers.get(name).and_then(|v| v.to_str().ok());
    let token = header(header::AUTHORIZATION).and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
    let client = registry.get(token);
    let rejection = if header(header::ORIGIN).is_some_and(|o| !is_local_origin(o)) {
        // Browsers attach Origin; refuse cross-site pages (DNS rebinding).
        Some(StatusCode::FORBIDDEN)
    } else if client.is_none() {
        Some(StatusCode::UNAUTHORIZED)
    } else if parts.method != Method::POST {
        // No server-initiated stream: we never send requests to the client.
        Some(StatusCode::METHOD_NOT_ALLOWED)
    } else {
        None
    };
    // Read the body even when rejecting: closing with unread data makes some
    // systems (Windows) reset the connection, and the client loses the reply.
    let read = axum::body::to_bytes(body, MAX_BODY).await;
    if let Some(code) = rejection {
        return code.into_response();
    }
    let (Some(client), Ok(bytes)) = (client, read) else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let Ok(msg) = serde_json::from_slice::<Value>(&bytes) else { return StatusCode::BAD_REQUEST.into_response() };
    match parts.uri.path() {
        "/mcp" => match handle_rpc(&msg, &client, host) {
            Some(reply) => ([(header::CONTENT_TYPE, "application/json")], reply.to_string()).into_response(),
            None => StatusCode::ACCEPTED.into_response(),
        },
        "/status" => {
            let state = msg["state"].as_str().unwrap_or("");
            if !matches!(state, "busy" | "idle" | "attention") {
                return StatusCode::BAD_REQUEST.into_response();
            }
            host.status(&client, state, msg["message"].as_str());
            StatusCode::NO_CONTENT.into_response()
        }
        "/claude-session" => {
            let Some(id) = msg["session_id"].as_str().filter(|id| is_uuid(id)) else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            // A sandbox resumes its own latest conversation; only host tabs track ids.
            if client.sandbox.is_none() {
                host.claude_session(&client, &id.to_ascii_lowercase());
            }
            StatusCode::NO_CONTENT.into_response()
        }
        "/edit" => {
            // On this computer, any file the session names: its process can
            // read it anyway, and the app grants the preview that one file
            // only while it's open. A sandbox sees only its folder, and so
            // does its editor.
            let Some(path) = msg["path"].as_str().map(Path::new).filter(|p| p.is_absolute()) else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            let path = if client.sandbox.is_some() {
                crate::fs::resolve_within(&client.folder, path)
            } else {
                dunce::canonicalize(path)
            };
            let Ok(path) = path else { return StatusCode::NOT_FOUND.into_response() };
            if !path.is_file() {
                return StatusCode::NOT_FOUND.into_response();
            }
            let (done, finished) = tokio::sync::oneshot::channel();
            host.edit_file(&client, &path, done);
            if msg["wait"] == true {
                // Err: the app dropped the edit (closed window, reload); still done.
                let _ = finished.await;
            }
            StatusCode::NO_CONTENT.into_response()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// `http://127.0.0.1[:port]` or `http://localhost[:port]` exactly; a prefix
/// check would let `http://localhost.evil.example` through.
fn is_local_origin(origin: &str) -> bool {
    let Some(rest) = origin.strip_prefix("http://") else { return false };
    let (host, port) = rest.split_once(':').unwrap_or((rest, ""));
    matches!(host, "127.0.0.1" | "localhost") && port.chars().all(|c| c.is_ascii_digit())
}

/// Answers one JSON-RPC message; `None` for notifications.
pub fn handle_rpc(msg: &Value, client: &Client, host: &dyn Host) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let method = msg["method"].as_str().unwrap_or("");
    let result = match method {
        "initialize" => {
            let asked = msg["params"]["protocolVersion"].as_str().unwrap_or("");
            let version = PROTOCOL_VERSIONS.iter().find(|v| **v == asked).unwrap_or(&PROTOCOL_VERSIONS[0]);
            Ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "orangery", "version": env!("CARGO_PKG_VERSION") },
                "instructions": instructions(client),
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools(client) })),
        "tools/call" => Ok(call_tool(&msg["params"], client, host)),
        _ => Err((-32601, format!("Method not found: {method}"))),
    };
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
    })
}

/// What the agent is told about Orangery, and about its sandbox if it runs in one.
fn instructions(client: &Client) -> String {
    match &client.sandbox {
        None => INSTRUCTIONS.to_owned(),
        Some(name) => format!(
            "{INSTRUCTIONS} You run inside a Docker Sandbox ({name}), a microVM: only {folder} is shared with \
             the user's computer (same path), and network access is denied unless a rule allows it. Some API \
             keys are added by the sandbox's proxy, so you may see placeholder values instead of real \
             secrets: use them as they are. You can't change the sandbox or Orangery's settings. If you need \
             a host that is blocked, call request_access with the host and why; the user decides, and if \
             they allow it, retry after a few seconds. Commands: $ORANGERY_BIN (open, edit, selection, status).",
            folder = client.folder.display()
        ),
    }
}

fn tools(client: &Client) -> Value {
    let mut tools = base_tools();
    if client.sandbox.is_some() {
        tools.as_array_mut().unwrap().push(json!({
            "name": "request_access",
            "description": "Ask the user to let this sandbox reach a blocked host.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": { "type": "string", "description": "e.g. registry.npmjs.org or 192.168.1.10:1234" },
                    "reason": { "type": "string" }
                },
                "required": ["host", "reason"]
            }
        }));
    }
    tools
}

fn base_tools() -> Value {
    json!([
        {
            "name": "get_selection",
            "description": "Get the text the user selected in Orangery's file preview, with its path and lines.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "open_file",
            "description": "Show a file to the user in Orangery's preview, optionally highlighting lines.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "line": { "type": "integer", "minimum": 1 },
                    "end_line": { "type": "integer", "minimum": 1 },
                    "diff": { "type": "boolean", "description": "Show its uncommitted changes (git diff) instead" }
                },
                "required": ["path"]
            }
        }
    ])
}

fn text(s: impl Into<String>, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": s.into() }], "isError": is_error })
}

fn call_tool(params: &Value, client: &Client, host: &dyn Host) -> Value {
    let args = &params["arguments"];
    match params["name"].as_str().unwrap_or("") {
        "get_selection" => match host.selection(client) {
            Some(sel) => text(describe_selection(&sel, &client.folder), false),
            None => text("Nothing is selected in Orangery.", false),
        },
        "open_file" => {
            let Some(raw) = args["path"].as_str() else { return text("path is required", true) };
            let line = args["line"].as_u64().map(|n| n as u32);
            let end = args["end_line"].as_u64().map(|n| n as u32).or(line);
            let diff = args["diff"].as_bool().unwrap_or(false);
            // A deleted file has no content but still has a diff.
            let missing = || confine(&client, raw, crate::git::resolve_within);
            match confine(&client, raw, crate::fs::resolve_within).or_else(|| if diff { missing() } else { None }) {
                Some(path) if path.is_file() || (diff && !path.exists()) => {
                    host.open_file(client, &path, line, end, diff);
                    text("Shown to the user.", false)
                }
                Some(_) => text(format!("Not a file: {raw}"), true),
                None => text("Only files in the session's folder or its repository's worktrees can be shown.", true),
            }
        }
        "request_access" if client.sandbox.is_some() => {
            let host_name = args["host"].as_str().unwrap_or("").trim();
            if !crate::sandbox::valid_host(host_name) {
                return text("host must be a domain (*.wildcard ok), an IPv4 address or [v6], optionally :port", true);
            }
            let reason: String = args["reason"].as_str().unwrap_or("").chars().take(300).collect();
            host.request_access(client, host_name, reason.trim());
            text(
                format!(
                    "Asked the user to allow {host_name} for this sandbox. If they allow it, it becomes \
                     reachable within a few seconds: retry then. If it stays blocked, they said no."
                ),
                false,
            )
        }
        other => text(format!("Unknown tool: {other}"), true),
    }
}

/// `raw` relative to `folder` (or absolute), if it stays inside `folder` or
/// one of its repository's other work trees.
/// `raw` (absolute, or relative to the session's folder) if `check` puts it
/// inside the folder or, on this computer, one of its repository's other
/// worktrees. A sandboxed session gets its folder only: it can write that
/// folder's `.git`, so the list of worktrees is its to forge.
fn confine(client: &Client, raw: &str, check: fn(&Path, &Path) -> std::io::Result<PathBuf>) -> Option<PathBuf> {
    let path = client.folder.join(raw);
    if client.sandbox.is_some() {
        return check(&client.folder, &path).ok();
    }
    crate::git::within_repo(&client.folder, &path, check).ok().map(|(_, p)| p)
}

fn describe_selection(sel: &Selection, folder: &Path) -> String {
    let path = Path::new(&sel.path);
    let shown = path.strip_prefix(folder).unwrap_or(path).to_string_lossy();
    let place = match (sel.start, sel.end) {
        (Some(a), Some(b)) if a == b => format!("{shown} line {a}"),
        (Some(a), Some(b)) => format!("{shown} lines {a}-{b}"),
        _ => shown.into_owned(),
    };
    if sel.text.is_empty() {
        return place;
    }
    let mut body: String = sel.text.chars().take(MAX_SELECTION_CHARS).collect();
    if body.len() < sel.text.len() {
        body.push_str("\n[truncated]");
    }
    format!("{place}:\n{body}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[derive(Default)]
    struct FakeHost {
        selection: Option<Selection>,
        opened: Mutex<Vec<(PathBuf, Option<u32>, Option<u32>, bool)>>,
        statuses: Mutex<Vec<(u32, String, Option<String>)>>,
        /// Requested edits, with the sender a test fires to finish one.
        edits: Mutex<Vec<(PathBuf, Option<tokio::sync::oneshot::Sender<()>>)>>,
        requests: Mutex<Vec<(Option<String>, String, String)>>,
        claude_sessions: Mutex<Vec<(u32, String)>>,
    }

    impl Host for FakeHost {
        fn selection(&self, _: &Client) -> Option<Selection> {
            self.selection.clone()
        }
        fn open_file(&self, _: &Client, path: &Path, line: Option<u32>, end: Option<u32>, diff: bool) {
            self.opened.lock().unwrap().push((path.to_path_buf(), line, end, diff));
        }
        fn edit_file(&self, _: &Client, path: &Path, done: tokio::sync::oneshot::Sender<()>) {
            self.edits.lock().unwrap().push((path.to_path_buf(), Some(done)));
        }
        fn request_access(&self, client: &Client, host: &str, reason: &str) {
            self.requests.lock().unwrap().push((client.sandbox.clone(), host.into(), reason.into()));
        }
        fn status(&self, client: &Client, state: &str, message: Option<&str>) {
            self.statuses.lock().unwrap().push((client.session, state.into(), message.map(Into::into)));
        }
        fn claude_session(&self, client: &Client, id: &str) {
            self.claude_sessions.lock().unwrap().push((client.session, id.into()));
        }
    }

    fn rpc(method: &str, params: Value) -> Value {
        json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params })
    }

    fn client(folder: &Path) -> Client {
        Client { session: 1, folder: folder.to_path_buf(), window: "main".into(), sandbox: None }
    }

    #[test]
    fn negotiates_version_and_lists_two_tools() {
        let host = FakeHost::default();
        let c = client(Path::new("/"));
        let init = handle_rpc(&rpc("initialize", json!({ "protocolVersion": "2025-03-26" })), &c, &host).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(init["id"], 7);
        let unknown = handle_rpc(&rpc("initialize", json!({ "protocolVersion": "1999-01-01" })), &c, &host).unwrap();
        assert_eq!(unknown["result"]["protocolVersion"], PROTOCOL_VERSIONS[0]);

        let list = handle_rpc(&rpc("tools/list", json!({})), &c, &host).unwrap();
        let names: Vec<_> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].clone()).collect();
        assert_eq!(names, [json!("get_selection"), json!("open_file")]);
    }

    #[test]
    fn notifications_get_no_reply_and_unknown_methods_error() {
        let host = FakeHost::default();
        let c = client(Path::new("/"));
        let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert!(handle_rpc(&note, &c, &host).is_none());
        assert_eq!(handle_rpc(&rpc("resources/list", json!({})), &c, &host).unwrap()["error"]["code"], -32601);
    }

    #[test]
    fn reports_selection_relative_to_session_folder() {
        let host = FakeHost {
            selection: Some(Selection {
                path: "/repo/src/a.rs".into(),
                start: Some(3),
                end: Some(5),
                text: "fn a() {}".into(),
            }),
            ..Default::default()
        };
        let reply = handle_rpc(&rpc("tools/call", json!({ "name": "get_selection" })), &client(Path::new("/repo")), &host);
        assert_eq!(reply.unwrap()["result"]["content"][0]["text"], "src/a.rs lines 3-5:\nfn a() {}");

        let empty = FakeHost::default();
        let reply = handle_rpc(&rpc("tools/call", json!({ "name": "get_selection" })), &client(Path::new("/repo")), &empty);
        assert_eq!(reply.unwrap()["result"]["content"][0]["text"], "Nothing is selected in Orangery.");
    }

    #[test]
    fn opens_files_only_inside_the_session_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::create_dir(root.join("repo")).unwrap();
        std::fs::write(root.join("repo/a.rs"), "x").unwrap();
        std::fs::write(root.join("secret"), "x").unwrap();
        let host = FakeHost::default();
        let c = client(&root.join("repo"));
        let call = |args: Value| {
            handle_rpc(&rpc("tools/call", json!({ "name": "open_file", "arguments": args })), &c, &host).unwrap()
        };

        assert_eq!(call(json!({ "path": "a.rs", "line": 4 }))["result"]["isError"], false);
        assert_eq!(call(json!({ "path": "../secret" }))["result"]["isError"], true);
        assert_eq!(call(json!({ "path": "missing.rs" }))["result"]["isError"], true);
        assert_eq!(*host.opened.lock().unwrap(), [(root.join("repo/a.rs"), Some(4), Some(4), false)]);
    }

    #[test]
    fn opens_diffs_including_deleted_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::write(root.join("a.rs"), "x").unwrap();
        let host = FakeHost::default();
        let c = client(&root);
        let call = |args: Value| {
            handle_rpc(&rpc("tools/call", json!({ "name": "open_file", "arguments": args })), &c, &host).unwrap()
        };

        assert_eq!(call(json!({ "path": "a.rs", "diff": true }))["result"]["isError"], false);
        assert_eq!(call(json!({ "path": "gone.rs", "diff": true }))["result"]["isError"], false);
        assert_eq!(call(json!({ "path": "../x.rs", "diff": true }))["result"]["isError"], true);
        assert_eq!(call(json!({ "path": "gone.rs" }))["result"]["isError"], true);
        assert_eq!(
            *host.opened.lock().unwrap(),
            [(root.join("a.rs"), None, None, true), (root.join("gone.rs"), None, None, true)]
        );
    }

    fn open(c: &Client, host: &FakeHost, args: Value) -> Value {
        let msg = rpc("tools/call", json!({ "name": "open_file", "arguments": args }));
        handle_rpc(&msg, c, host).unwrap()["result"].clone()
    }

    #[test]
    fn opens_files_in_the_repositorys_other_worktrees() {
        let (_tmp, root, wt, _) = crate::git::testing::repo_and_worktree();
        std::fs::create_dir(wt.join("docs")).unwrap();
        std::fs::write(wt.join("docs/plan.md"), "# Plan").unwrap();
        let host = FakeHost::default();
        let c = client(&root);

        // Absolute, relative through `..`, and with a line range.
        assert_eq!(open(&c, &host, json!({ "path": wt.join("docs/plan.md") }))["isError"], false);
        assert_eq!(open(&c, &host, json!({ "path": "../repo-wt/docs/plan.md" }))["isError"], false);
        assert_eq!(open(&c, &host, json!({ "path": wt.join("a.txt"), "line": 1 }))["isError"], false);
        assert_eq!(
            *host.opened.lock().unwrap(),
            [
                (wt.join("docs/plan.md"), None, None, false),
                (wt.join("docs/plan.md"), None, None, false),
                (wt.join("a.txt"), Some(1), Some(1), false),
            ]
        );
        assert_eq!(open(&c, &host, json!({ "path": wt.join("docs/plan.md") }))["content"][0]["text"], "Shown to the user.");
    }

    #[test]
    fn refuses_folders_next_to_the_repository_that_are_not_worktrees() {
        let (_tmp, root, _, other) = crate::git::testing::repo_and_worktree();
        let host = FakeHost::default();
        let c = client(&root);
        for path in [json!(other.join("secret.txt")), json!("../other/secret.txt")] {
            let r = open(&c, &host, json!({ "path": path }));
            assert_eq!(r["isError"], true);
            assert_eq!(r["content"][0]["text"], "Only files in the session's folder or its repository's worktrees can be shown.");
        }
        assert!(host.opened.lock().unwrap().is_empty());
    }

    #[test]
    fn worktree_folders_and_missing_files_are_not_shown() {
        let (_tmp, root, wt, _) = crate::git::testing::repo_and_worktree();
        let host = FakeHost::default();
        let c = client(&root);
        let r = open(&c, &host, json!({ "path": wt.join("docs") }));
        assert_eq!(r["isError"], true);
        std::fs::create_dir(wt.join("docs")).unwrap();
        let r = open(&c, &host, json!({ "path": "../repo-wt/docs" }));
        assert_eq!(r["content"][0]["text"], "Not a file: ../repo-wt/docs");
        assert!(host.opened.lock().unwrap().is_empty());
    }

    #[test]
    fn shows_diffs_of_files_deleted_in_a_worktree() {
        let (_tmp, root, wt, _) = crate::git::testing::repo_and_worktree();
        std::fs::remove_file(wt.join("a.txt")).unwrap();
        let host = FakeHost::default();
        let c = client(&root);
        assert_eq!(open(&c, &host, json!({ "path": wt.join("a.txt"), "diff": true }))["isError"], false);
        // Without diff, a deleted file has nothing to show.
        assert_eq!(open(&c, &host, json!({ "path": wt.join("a.txt") }))["isError"], true);
        assert_eq!(*host.opened.lock().unwrap(), [(wt.join("a.txt"), None, None, true)]);
    }

    fn sandboxed(folder: &Path) -> Client {
        Client { session: 9, folder: folder.to_path_buf(), window: "main".into(), sandbox: Some("orangery-abc".into()) }
    }

    #[test]
    fn sandboxed_agents_learn_where_they_run_and_can_ask_for_access() {
        let host = FakeHost::default();
        let c = sandboxed(Path::new("/w/repo"));
        let init = handle_rpc(&rpc("initialize", json!({})), &c, &host).unwrap();
        let text = init["result"]["instructions"].as_str().unwrap();
        assert!(text.contains("Docker Sandbox (orangery-abc)") && text.contains("/w/repo"), "{text}");
        assert!(text.contains("request_access") && text.contains("placeholder"), "{text}");
        let names: Vec<String> = handle_rpc(&rpc("tools/list", json!({})), &c, &host).unwrap()["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(names, ["get_selection", "open_file", "request_access"]);
    }

    #[test]
    fn agents_on_the_host_get_neither_the_sandbox_text_nor_the_tool() {
        let host = FakeHost::default();
        let c = client(Path::new("/w"));
        let init = handle_rpc(&rpc("initialize", json!({})), &c, &host).unwrap();
        assert_eq!(init["result"]["instructions"], INSTRUCTIONS);
        let tools = handle_rpc(&rpc("tools/list", json!({})), &c, &host).unwrap();
        assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 2);
        let call = rpc("tools/call", json!({ "name": "request_access", "arguments": { "host": "a.com", "reason": "x" } }));
        let r = handle_rpc(&call, &c, &host).unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert!(host.requests.lock().unwrap().is_empty());
    }

    #[test]
    fn request_access_checks_the_host_and_reaches_the_app() {
        let host = FakeHost::default();
        let c = sandboxed(Path::new("/w"));
        let ask = |h: &str, reason: &str| {
            let call = rpc("tools/call", json!({ "name": "request_access", "arguments": { "host": h, "reason": reason } }));
            handle_rpc(&call, &c, &host).unwrap()["result"].clone()
        };
        let ok = ask("registry.npmjs.org", "install deps");
        assert_eq!(ok["isError"], false);
        assert!(ok["content"][0]["text"].as_str().unwrap().contains("retry"));
        for bad in ["--all", "a b", "", "$(x)"] {
            assert_eq!(ask(bad, "x")["isError"], true, "{bad}");
        }
        ask("192.168.1.10:1234", &"long ".repeat(200));
        let requests = host.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0], (Some("orangery-abc".to_string()), "registry.npmjs.org".to_string(), "install deps".to_string()));
        assert!(requests[1].2.chars().count() <= 300, "reasons are cut short");
    }

    /// Sends one raw HTTP/1.1 request and returns (status, body).
    fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
        use std::io::{Read, Write};
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let mut req = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        req.push_str(body);
        stream.write_all(req.as_bytes()).unwrap();
        let mut out = String::new();
        stream.read_to_string(&mut out).unwrap();
        let status = out[9..12].parse().unwrap();
        let body = out.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default();
        (status, body)
    }

    #[test]
    fn accepts_only_exact_local_origins() {
        for ok in ["http://localhost", "http://127.0.0.1", "http://localhost:1420", "http://127.0.0.1:8080"] {
            assert!(is_local_origin(ok), "{ok}");
        }
        for bad in [
            "http://localhost.evil.example",
            "http://127.0.0.1.evil.example",
            "http://localhost:80@evil.example",
            "http://localhost:1420/x",
            "https://localhost",
            "null",
        ] {
            assert!(!is_local_origin(bad), "{bad}");
        }
    }

    #[test]
    fn serves_mcp_over_http_with_auth_and_origin_checks() {
        let registry = Arc::new(Registry::default());
        let token = registry.register(Client { session: 1, folder: "/".into(), window: "main".into(), sandbox: None });
        let port = serve(registry.clone(), Arc::new(FakeHost::default())).unwrap();
        let auth = format!("Bearer {token}");
        let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#;

        let (status, body) = http(port, "POST", "/mcp", &[("Authorization", &auth)], init);
        assert_eq!(status, 200);
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["result"]["protocolVersion"], "2025-06-18");
        let note = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert_eq!(http(port, "POST", "/mcp", &[("Authorization", &auth)], note).0, 202);
        assert_eq!(http(port, "POST", "/mcp", &[], init).0, 401);
        assert_eq!(http(port, "POST", "/mcp", &[("Authorization", &auth), ("Origin", "https://evil.example")], init).0, 403);
        assert_eq!(http(port, "GET", "/mcp", &[("Authorization", &auth)], "").0, 405);
        assert_eq!(http(port, "POST", "/nope", &[("Authorization", &auth)], init).0, 404);
        assert_eq!(http(port, "POST", "/mcp", &[("Authorization", &auth)], "{not json").0, 400);
        assert_eq!(http(port, "POST", "/status", &[("Authorization", &auth)], r#"{"state":"busy"}"#).0, 204);
        assert_eq!(http(port, "POST", "/status", &[("Authorization", &auth)], r#"{"state":"x"}"#).0, 400);
        let big = format!(r#"{{"pad":"{}"}}"#, "x".repeat(MAX_BODY + 1));
        assert_eq!(http(port, "POST", "/mcp", &[("Authorization", &auth)], &big).0, 413);
        registry.unregister(&token);
        assert_eq!(http(port, "POST", "/mcp", &[("Authorization", &auth)], init).0, 401);
    }

    #[test]
    fn tokens_identify_sessions_until_unregistered() {
        let reg = Registry::default();
        let t = reg.register(Client { session: 9, folder: "/x".into(), window: "main".into(), sandbox: None });
        assert_eq!(t.len(), 32);
        assert_eq!(reg.get(&t).unwrap().session, 9);
        reg.unregister(&t);
        assert!(reg.get(&t).is_none());
    }

    #[test]
    fn accepts_only_local_origins() {
        for ok in ["http://127.0.0.1", "http://127.0.0.1:5173", "http://localhost", "http://localhost:1420"] {
            assert!(is_local_origin(ok), "{ok}");
        }
        for bad in [
            "https://evil.example",
            "http://localhost.evil.example",
            "http://127.0.0.1.evil.example:80",
            "http://localhost:80@evil.example",
            "https://localhost",
            "null",
            "",
        ] {
            assert!(!is_local_origin(bad), "{bad}");
        }
    }

    #[test]
    fn describes_selection_place_and_truncates_long_text() {
        let folder = Path::new("/repo");
        let sel = |start, end, text: &str| Selection { path: "/repo/a.md".into(), start, end, text: text.into() };
        assert_eq!(describe_selection(&sel(Some(2), Some(2), "x"), folder), "a.md line 2:\nx");
        assert_eq!(describe_selection(&sel(None, None, "x"), folder), "a.md:\nx");
        assert_eq!(describe_selection(&sel(Some(1), Some(3), ""), folder), "a.md lines 1-3");
        let outside = Selection { path: "/other/b.rs".into(), start: None, end: None, text: String::new() };
        assert_eq!(describe_selection(&outside, folder), "/other/b.rs");

        let long = "é".repeat(MAX_SELECTION_CHARS + 5);
        let shown = describe_selection(&sel(None, None, &long), folder);
        assert!(shown.ends_with("\n[truncated]"));
        assert_eq!(shown.chars().filter(|&c| c == 'é').count(), MAX_SELECTION_CHARS);
        // Exactly at the limit (multi-byte chars included) is not truncated.
        let exact = "é".repeat(MAX_SELECTION_CHARS);
        assert!(!describe_selection(&sel(None, None, &exact), folder).contains("[truncated]"));
    }

    #[test]
    fn tool_calls_reject_bad_arguments() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::create_dir(root.join("dir")).unwrap();
        let host = FakeHost::default();
        let c = client(&root);
        let call = |name: &str, args: Value| {
            let reply = handle_rpc(&rpc("tools/call", json!({ "name": name, "arguments": args })), &c, &host).unwrap();
            let r = &reply["result"];
            (r["isError"].as_bool().unwrap(), r["content"][0]["text"].as_str().unwrap().to_owned())
        };
        assert_eq!(call("open_file", json!({})), (true, "path is required".into()));
        assert_eq!(call("open_file", json!({ "path": 3 })), (true, "path is required".into()));
        assert_eq!(call("open_file", json!({ "path": "dir" })), (true, "Not a file: dir".into()));
        assert_eq!(call("open_file", json!({ "path": "dir", "diff": true })), (true, "Not a file: dir".into()));
        assert_eq!(call("nope", json!({})), (true, "Unknown tool: nope".into()));
        assert!(host.opened.lock().unwrap().is_empty());

        let ping = handle_rpc(&rpc("ping", json!({})), &c, &host).unwrap();
        assert_eq!(ping["result"], json!({}));
    }

    #[test]
    fn open_file_takes_absolute_paths_and_line_ranges() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::write(root.join("a.rs"), "x").unwrap();
        let host = FakeHost::default();
        let c = client(&root);
        let abs = root.join("a.rs").to_string_lossy().into_owned();
        let args = json!({ "path": abs, "line": 2, "end_line": 9 });
        handle_rpc(&rpc("tools/call", json!({ "name": "open_file", "arguments": args })), &c, &host).unwrap();
        assert_eq!(*host.opened.lock().unwrap(), [(root.join("a.rs"), Some(2), Some(9), false)]);
    }

    #[cfg(unix)]
    #[test]
    fn open_file_refuses_symlinks_leaving_the_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::create_dir(root.join("repo")).unwrap();
        std::fs::write(root.join("secret"), "x").unwrap();
        std::os::unix::fs::symlink(root.join("secret"), root.join("repo/link")).unwrap();
        let host = FakeHost::default();
        let c = client(&root.join("repo"));
        for diff in [false, true] {
            let args = json!({ "path": "link", "diff": diff });
            let reply = handle_rpc(&rpc("tools/call", json!({ "name": "open_file", "arguments": args })), &c, &host);
            assert_eq!(reply.unwrap()["result"]["isError"], true);
        }
        assert!(host.opened.lock().unwrap().is_empty());
    }

    // --- HTTP layer: the real server on a random port, driven over raw TCP. ---

    struct Reply {
        status: u16,
        headers: String,
        body: Vec<u8>,
    }

    impl Reply {
        fn json(&self) -> Value {
            serde_json::from_slice(&self.body).unwrap()
        }
    }

    fn start(host: Arc<FakeHost>) -> (Arc<Registry>, u16) {
        let registry = Arc::new(Registry::default());
        let port = serve(registry.clone(), host).unwrap();
        (registry, port)
    }

    fn request(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Reply {
        use std::io::Write;
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
        let mut head = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
        for (k, v) in headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
        stream.write_all(head.as_bytes()).unwrap();
        // The server may answer before reading all of an oversized body.
        let _ = stream.write_all(body);
        let mut raw = Vec::new();
        let _ = stream.read_to_end(&mut raw);
        let split = raw.windows(4).position(|w| w == b"\r\n\r\n").expect("complete HTTP response");
        let headers = String::from_utf8_lossy(&raw[..split]).into_owned();
        let status = headers.split(' ').nth(1).unwrap().parse().unwrap();
        Reply { status, headers, body: raw[split + 4..].to_vec() }
    }

    fn post(port: u16, path: &str, token: &str, body: &str) -> Reply {
        let auth = format!("Bearer {token}");
        request(port, "POST", path, &[("Authorization", &auth), ("Content-Type", "application/json")], body.as_bytes())
    }

    #[test]
    fn http_requires_a_registered_bearer_token() {
        let (reg, port) = start(Arc::default());
        let token = reg.register(client(Path::new("/")));
        let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        assert_eq!(request(port, "POST", "/mcp", &[], ping.as_bytes()).status, 401);
        assert_eq!(post(port, "/mcp", "wrong", ping).status, 401);
        assert_eq!(post(port, "/mcp", "", ping).status, 401);
        let raw_token = [("Authorization", token.as_str())];
        assert_eq!(request(port, "POST", "/mcp", &raw_token, ping.as_bytes()).status, 401, "missing Bearer prefix");
        let ok = post(port, "/mcp", &token, ping);
        assert_eq!(ok.status, 200);
        assert!(ok.headers.to_ascii_lowercase().contains("content-type: application/json"));
        assert_eq!(ok.json()["result"], json!({}));
        // Auth comes before the method check.
        assert_eq!(request(port, "GET", "/mcp", &[], b"").status, 401);
    }

    #[test]
    fn http_refuses_foreign_origins() {
        let (reg, port) = start(Arc::default());
        let token = reg.register(client(Path::new("/")));
        let auth = format!("Bearer {token}");
        let ping = br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        for (origin, code) in [
            ("https://evil.example", 403),
            ("http://localhost.evil.example", 403),
            ("http://127.0.0.1.evil.example", 403),
            ("http://localhost:1420", 200),
            ("http://127.0.0.1", 200),
        ] {
            let r = request(port, "POST", "/mcp", &[("Authorization", &auth), ("Origin", origin)], ping);
            assert_eq!(r.status, code, "{origin}");
        }
        assert_eq!(request(port, "POST", "/mcp", &[("Origin", "https://evil.example")], ping).status, 403);
    }

    #[test]
    fn http_rejects_bad_methods_paths_and_bodies() {
        let (reg, port) = start(Arc::default());
        let token = reg.register(client(Path::new("/")));
        let auth = format!("Bearer {token}");
        for method in ["GET", "DELETE", "PUT"] {
            assert_eq!(request(port, method, "/mcp", &[("Authorization", &auth)], b"").status, 405, "{method}");
        }
        assert_eq!(post(port, "/other", &token, "{}").status, 404);
        assert_eq!(post(port, "/mcp", &token, "{not json").status, 400);
        assert_eq!(post(port, "/mcp", &token, "").status, 400);
        let invalid_utf8 = request(port, "POST", "/mcp", &[("Authorization", &auth)], b"\"\xff\xfe\"");
        assert_eq!(invalid_utf8.status, 400);
        // A notification gets 202 and no body.
        let note = post(port, "/mcp", &token, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
        assert_eq!((note.status, note.body.len()), (202, 0));
        assert!(!note.headers.to_ascii_lowercase().contains("application/json"));
    }

    #[test]
    fn http_cuts_off_oversized_bodies() {
        let (reg, port) = start(Arc::default());
        let token = reg.register(client(Path::new("/")));
        // Valid JSON, but only its first MAX_BODY bytes are read.
        let pad = "x".repeat(MAX_BODY as usize);
        let big = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"ping","params":{{"pad":"{pad}"}}}}"#);
        // 400 today (the cut-off JSON doesn't parse); 413 is the proper code.
        assert!(matches!(post(port, "/mcp", &token, &big).status, 400 | 413));
        let fits = "x".repeat(MAX_BODY as usize - 100);
        let ok = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"ping","params":{{"pad":"{fits}"}}}}"#);
        assert_eq!(post(port, "/mcp", &token, &ok).status, 200);
    }

    #[test]
    fn http_status_reports_reach_the_host() {
        let host = Arc::new(FakeHost::default());
        let (reg, port) = start(host.clone());
        let token = reg.register(Client { session: 4, folder: "/".into(), window: "main".into(), sandbox: None });
        for state in ["busy", "idle"] {
            let r = post(port, "/status", &token, &format!(r#"{{"state":"{state}"}}"#));
            assert_eq!((r.status, r.body.len()), (204, 0));
        }
        assert_eq!(post(port, "/status", &token, r#"{"state":"attention","message":"Approve?"}"#).status, 204);
        assert_eq!(post(port, "/status", &token, r#"{"state":"sleeping"}"#).status, 400);
        assert_eq!(post(port, "/status", &token, r#"{"state":1}"#).status, 400);
        assert_eq!(post(port, "/status", &token, r#"{}"#).status, 400);
        assert_eq!(post(port, "/status", "nope", r#"{"state":"busy"}"#).status, 401);
        assert_eq!(
            *host.statuses.lock().unwrap(),
            [(4, "busy".into(), None), (4, "idle".into(), None), (4, "attention".into(), Some("Approve?".into()))]
        );
    }

    #[test]
    fn http_full_session_and_token_revocation() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::write(root.join("a.rs"), "x").unwrap();
        let host = Arc::new(FakeHost::default());
        let (reg, port) = start(host.clone());
        let token = reg.register(Client { session: 2, folder: root.clone(), window: "main".into(), sandbox: None });

        let init = post(
            port,
            "/mcp",
            &token,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#,
        );
        assert_eq!(init.status, 200);
        let init = init.json();
        assert_eq!(init["id"], 1);
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(init["result"]["serverInfo"]["name"], "orangery");
        assert_eq!(post(port, "/mcp", &token, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).status, 202);

        let list = post(port, "/mcp", &token, r#"{"jsonrpc":"2.0","id":"two","method":"tools/list"}"#).json();
        assert_eq!(list["id"], "two");
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 2);

        let call = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"open_file","arguments":{"path":"a.rs","line":1}}}"#;
        assert_eq!(post(port, "/mcp", &token, call).json()["result"]["isError"], false);
        assert_eq!(*host.opened.lock().unwrap(), [(root.join("a.rs"), Some(1), Some(1), false)]);

        let unknown = post(port, "/mcp", &token, r#"{"jsonrpc":"2.0","id":4,"method":"nope"}"#).json();
        assert_eq!(unknown["error"]["code"], -32601);

        reg.unregister(&token);
        assert_eq!(post(port, "/mcp", &token, call).status, 401);
        assert_eq!(host.opened.lock().unwrap().len(), 1);
    }

    #[test]
    fn http_tokens_map_to_their_own_sessions() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        for d in ["a", "b"] {
            std::fs::create_dir(root.join(d)).unwrap();
            std::fs::write(root.join(d).join("f.txt"), d).unwrap();
        }
        let host = Arc::new(FakeHost::default());
        let (reg, port) = start(host.clone());
        let ta = reg.register(Client { session: 10, folder: root.join("a"), window: "main".into(), sandbox: None });
        let tb = reg.register(Client { session: 20, folder: root.join("b"), window: "main".into(), sandbox: None });
        assert_ne!(ta, tb);

        post(port, "/status", &tb, r#"{"state":"busy"}"#);
        post(port, "/status", &ta, r#"{"state":"idle"}"#);
        let sessions: Vec<_> = host.statuses.lock().unwrap().iter().map(|s| (s.0, s.1.clone())).collect();
        assert_eq!(sessions, [(20, "busy".into()), (10, "idle".into())]);

        // Relative paths resolve against each token's own folder.
        let call = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"open_file","arguments":{"path":"f.txt"}}}"#;
        post(port, "/mcp", &ta, call);
        post(port, "/mcp", &tb, call);
        let opened: Vec<_> = host.opened.lock().unwrap().iter().map(|o| o.0.clone()).collect();
        assert_eq!(opened, [root.join("a/f.txt"), root.join("b/f.txt")]);

        reg.unregister(&ta);
        assert_eq!(post(port, "/status", &ta, r#"{"state":"busy"}"#).status, 401);
        assert_eq!(post(port, "/status", &tb, r#"{"state":"idle"}"#).status, 204);
    }

    #[test]
    fn http_edit_from_a_sandbox_stays_in_its_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(tmp.path()).unwrap();
        let (folder, outside) = (base.join("work"), base.join("secret.txt"));
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("a.txt"), "a").unwrap();
        std::fs::write(&outside, "s").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, folder.join("link.txt")).unwrap();
        let host = Arc::new(FakeHost::default());
        let (reg, port) = start(host.clone());
        let boxed = reg.register(sandboxed(&folder));
        let local = reg.register(client(&folder));
        let edit = |token: &str, p: &Path| post(port, "/edit", token, &json!({ "path": p }).to_string()).status;
        assert_eq!(edit(&boxed, &outside), 404, "a sandbox can't open (or probe) files outside its folder");
        assert_eq!(edit(&boxed, &folder.join("../secret.txt")), 404);
        #[cfg(unix)]
        assert_eq!(edit(&boxed, &folder.join("link.txt")), 404, "nor through a symlink it planted");
        assert_eq!(edit(&boxed, &folder.join("a.txt")), 204);
        assert_eq!(edit(&local, &outside), 204, "a session on this computer can read it anyway");
        let edited: Vec<PathBuf> = host.edits.lock().unwrap().iter().map(|(p, _)| p.clone()).collect();
        assert_eq!(edited, [folder.join("a.txt"), outside]);
    }

    #[test]
    fn a_sandbox_gets_its_folder_only_not_the_repositorys_worktrees() {
        let (_tmp, root, wt, _) = crate::git::testing::repo_and_worktree();
        let host = FakeHost::default();
        assert_eq!(open(&sandboxed(&root), &host, json!({ "path": wt.join("a.txt") }))["isError"], true);
        assert_eq!(open(&sandboxed(&root), &host, json!({ "path": wt.join("a.txt"), "diff": true }))["isError"], true);
        assert_eq!(open(&sandboxed(&root), &host, json!({ "path": "a.txt" }))["isError"], false);
        assert_eq!(open(&client(&root), &host, json!({ "path": wt.join("a.txt") }))["isError"], false);
    }

    #[test]
    fn http_claude_session_reports_the_conversation_a_host_tab_runs() {
        let host = Arc::new(FakeHost::default());
        let (reg, port) = start(host.clone());
        let local = reg.register(client(Path::new("/w")));
        let boxed = reg.register(sandboxed(Path::new("/w")));
        let id = "0AAAAAAA-1111-4222-8333-444444444444";
        let say = |token: &str, body: Value| post(port, "/claude-session", token, &body.to_string()).status;
        assert_eq!(say(&local, json!({ "session_id": id, "source": "clear" })), 204);
        assert_eq!(say(&local, json!({ "session_id": "../../etc" })), 400);
        assert_eq!(say(&local, json!({})), 400);
        assert_eq!(say(&boxed, json!({ "session_id": id })), 204, "accepted, but a sandbox resumes its own latest");
        assert_eq!(post(port, "/claude-session", "wrong", "{}").status, 401);
        assert_eq!(*host.claude_sessions.lock().unwrap(), [(1, id.to_ascii_lowercase())]);
    }
}

