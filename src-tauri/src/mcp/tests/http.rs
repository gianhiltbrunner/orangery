//! The HTTP layer: the real server on a random port, driven over raw TCP.

use super::*;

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
    let pad = "x".repeat(MAX_BODY);
    let big = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"ping","params":{{"pad":"{pad}"}}}}"#);
    // 400 today (the cut-off JSON doesn't parse); 413 is the proper code.
    assert!(matches!(post(port, "/mcp", &token, &big).status, 400 | 413));
    let fits = "x".repeat(MAX_BODY - 100);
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
    let call =
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"open_file","arguments":{"path":"f.txt"}}}"#;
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
