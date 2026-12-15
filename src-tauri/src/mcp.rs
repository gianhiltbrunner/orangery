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
use axum::http::{Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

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
}

/// A UUID (tab ids, agents' conversation ids).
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
        guarded("MCP server", async move { handle_http(&registry, host.as_ref(), req).await })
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

/// Runs a request's handler as its own task, so a panic in it (a bug) ends
/// that request with a 500 instead of the server or the app.
pub(crate) async fn guarded(what: &'static str, handler: impl Future<Output = Response> + Send + 'static) -> Response {
    match tauri::async_runtime::spawn(handler).await {
        Ok(response) => response,
        Err(e) => {
            eprintln!("orangery: {what}: a request failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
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
            let missing = || confine(client, raw, crate::git::resolve_within);
            match confine(client, raw, crate::fs::resolve_within).or_else(|| if diff { missing() } else { None }) {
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
mod tests;
