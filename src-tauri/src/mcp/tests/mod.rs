use super::*;

#[test]
fn a_panicking_request_gets_a_500_and_nothing_else_breaks() {
    let r = tauri::async_runtime::block_on(guarded("test", async { panic!("a bug in a handler") }));
    assert_eq!(r.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let r = tauri::async_runtime::block_on(guarded("test", async { StatusCode::OK.into_response() }));
    assert_eq!(r.status(), StatusCode::OK);
}
use std::io::Read;

#[derive(Default)]
struct FakeHost {
    selection: Option<Selection>,
    opened: Mutex<Vec<(PathBuf, Option<u32>, Option<u32>, bool)>>,
    statuses: Mutex<Vec<(u32, String, Option<String>)>>,
    /// Requested edits, with the sender a test fires to finish one.
    edits: Mutex<Vec<(PathBuf, Option<tokio::sync::oneshot::Sender<()>>)>>,
    requests: Mutex<Vec<(Option<String>, String, String)>>,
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
        assert_eq!(
            r["content"][0]["text"],
            "Only files in the session's folder or its repository's worktrees can be shown."
        );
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
    assert_eq!(
        requests[0],
        (Some("orangery-abc".to_string()), "registry.npmjs.org".to_string(), "install deps".to_string())
    );
    assert!(requests[1].2.chars().count() <= 300, "reasons are cut short");
}

/// Sends one raw HTTP/1.1 request and returns (status, body).
fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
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
    assert_eq!(
        http(port, "POST", "/mcp", &[("Authorization", &auth), ("Origin", "https://evil.example")], init).0,
        403
    );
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

mod http;
