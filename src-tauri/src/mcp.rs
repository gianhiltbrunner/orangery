//! A deliberately small MCP server (Streamable HTTP, JSON responses only) that
//! lets agents running in Pitwall's terminals see what the user selected and
//! show files in the preview. Two tools, terse descriptions: every tool costs
//! context in every agent conversation.
//!
//! Each session gets its own bearer token, so a request identifies the tab it
//! came from. `POST /status` is a side channel for agents (or hooks) to report
//! working/idle without involving the model.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const MAX_BODY: u64 = 1024 * 1024;
const MAX_SELECTION_CHARS: usize = 20_000;

const INSTRUCTIONS: &str =
    "Pitwall is the app hosting this terminal. Use its tools to read what the user selected and to show them files.";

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
}

/// Effects the tools have on the app; a trait so the protocol is testable.
pub trait Host: Send + Sync {
    fn selection(&self) -> Option<Selection>;
    /// `diff`: show the file's uncommitted changes instead of its content.
    fn open_file(&self, client: &Client, path: &Path, line: Option<u32>, end_line: Option<u32>, diff: bool);
    fn status(&self, client: &Client, state: &str, message: Option<&str>);
}

#[derive(Default)]
pub struct Registry {
    clients: Mutex<HashMap<String, Client>>,
}

impl Registry {
    /// Registers a session and returns its new token.
    pub fn register(&self, client: Client) -> String {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).expect("OS random number generator");
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        self.clients.lock().unwrap().insert(token.clone(), client);
        token
    }

    pub fn unregister(&self, token: &str) {
        self.clients.lock().unwrap().remove(token);
    }

    fn get(&self, token: &str) -> Option<Client> {
        self.clients.lock().unwrap().get(token).cloned()
    }
}

/// Starts the server on a random localhost port and returns the port.
pub fn serve(registry: Arc<Registry>, host: Arc<dyn Host>) -> anyhow::Result<u16> {
    let server = tiny_http::Server::http("127.0.0.1:0").map_err(|e| anyhow::anyhow!("{e}"))?;
    let port = server.server_addr().to_ip().map(|a| a.port()).ok_or_else(|| anyhow::anyhow!("no port"))?;
    std::thread::Builder::new().name("mcp".into()).spawn(move || {
        for mut req in server.incoming_requests() {
            let (status, body) = handle_http(&registry, host.as_ref(), &mut req);
            let mut resp = tiny_http::Response::from_data(body).with_status_code(status);
            if status == 200 {
                resp.add_header(tiny_http::Header::from_bytes("Content-Type", "application/json").unwrap());
            }
            let _ = req.respond(resp);
        }
    })?;
    Ok(port)
}

fn header<'a>(req: &'a tiny_http::Request, name: &str) -> Option<&'a str> {
    req.headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str())
}

fn handle_http(registry: &Registry, host: &dyn Host, req: &mut tiny_http::Request) -> (u16, Vec<u8>) {
    // Browsers attach Origin; refuse cross-site pages (DNS rebinding).
    if header(req, "Origin").is_some_and(|o| !o.starts_with("http://127.0.0.1") && !o.starts_with("http://localhost")) {
        return (403, vec![]);
    }
    let token = header(req, "Authorization").and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
    let Some(client) = registry.get(token) else { return (401, vec![]) };
    if *req.method() != tiny_http::Method::Post {
        // No server-initiated stream: we never send requests to the client.
        return (405, vec![]);
    }
    let mut body = String::new();
    if req.as_reader().take(MAX_BODY).read_to_string(&mut body).is_err() {
        return (400, vec![]);
    }
    let Ok(msg) = serde_json::from_str::<Value>(&body) else { return (400, vec![]) };
    match req.url() {
        "/mcp" => match handle_rpc(&msg, &client, host) {
            Some(reply) => (200, reply.to_string().into_bytes()),
            None => (202, vec![]),
        },
        "/status" => {
            let state = msg["state"].as_str().unwrap_or("");
            if !matches!(state, "busy" | "idle" | "attention") {
                return (400, vec![]);
            }
            host.status(&client, state, msg["message"].as_str());
            (204, vec![])
        }
        _ => (404, vec![]),
    }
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
                "serverInfo": { "name": "pitwall", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS,
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => Ok(call_tool(&msg["params"], client, host)),
        _ => Err((-32601, format!("Method not found: {method}"))),
    };
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
    })
}

fn tools() -> Value {
    json!([
        {
            "name": "get_selection",
            "description": "Get the text the user selected in Pitwall's file preview, with its path and lines.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "open_file",
            "description": "Show a file to the user in Pitwall's preview, optionally highlighting lines.",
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
        "get_selection" => match host.selection() {
            Some(sel) => text(describe_selection(&sel, &client.folder), false),
            None => text("Nothing is selected in Pitwall.", false),
        },
        "open_file" => {
            let Some(raw) = args["path"].as_str() else { return text("path is required", true) };
            let line = args["line"].as_u64().map(|n| n as u32);
            let end = args["end_line"].as_u64().map(|n| n as u32).or(line);
            let diff = args["diff"].as_bool().unwrap_or(false);
            // A deleted file has no content but still has a diff.
            let missing = || crate::git::resolve_within(&client.folder, &client.folder.join(raw)).ok();
            match resolve(&client.folder, raw).or_else(|| if diff { missing() } else { None }) {
                Some(path) if path.is_file() || (diff && !path.exists()) => {
                    host.open_file(client, &path, line, end, diff);
                    text("Shown to the user.", false)
                }
                Some(_) => text(format!("Not a file: {raw}"), true),
                None => text("Only files inside the session's folder can be shown.", true),
            }
        }
        other => text(format!("Unknown tool: {other}"), true),
    }
}

/// `raw` relative to `folder` (or absolute), if it stays inside `folder`.
fn resolve(folder: &Path, raw: &str) -> Option<PathBuf> {
    let path = folder.join(raw).canonicalize().ok()?;
    path.starts_with(folder).then_some(path)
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

    #[derive(Default)]
    struct FakeHost {
        selection: Option<Selection>,
        opened: Mutex<Vec<(PathBuf, Option<u32>, Option<u32>, bool)>>,
    }

    impl Host for FakeHost {
        fn selection(&self) -> Option<Selection> {
            self.selection.clone()
        }
        fn open_file(&self, _: &Client, path: &Path, line: Option<u32>, end: Option<u32>, diff: bool) {
            self.opened.lock().unwrap().push((path.to_path_buf(), line, end, diff));
        }
        fn status(&self, _: &Client, _: &str, _: Option<&str>) {}
    }

    fn rpc(method: &str, params: Value) -> Value {
        json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params })
    }

    fn client(folder: &Path) -> Client {
        Client { session: 1, folder: folder.to_path_buf() }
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
        assert_eq!(reply.unwrap()["result"]["content"][0]["text"], "Nothing is selected in Pitwall.");
    }

    #[test]
    fn opens_files_only_inside_the_session_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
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
        let root = tmp.path().canonicalize().unwrap();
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

    #[test]
    fn tokens_identify_sessions_until_unregistered() {
        let reg = Registry::default();
        let t = reg.register(Client { session: 9, folder: "/x".into() });
        assert_eq!(t.len(), 32);
        assert_eq!(reg.get(&t).unwrap().session, 9);
        reg.unregister(&t);
        assert!(reg.get(&t).is_none());
    }
}
