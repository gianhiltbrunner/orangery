use std::time::Duration;

use super::*;
use crate::cli::session::split_lines;

// --- session commands ---

#[test]
fn splits_line_suffixes_unless_the_file_exists() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path();
    let s = |spec: &str| split_lines(spec, cwd);
    assert_eq!(s("a.rs"), Ok(("a.rs".into(), None, None)));
    assert_eq!(s("a.rs:10"), Ok(("a.rs".into(), Some(10), Some(10))));
    assert_eq!(s("src/a.rs:10-20"), Ok(("src/a.rs".into(), Some(10), Some(20))));
    assert_eq!(s("C:\\x\\a.rs"), Ok(("C:\\x\\a.rs".into(), None, None)));
    assert_eq!(s("a.rs:x"), Ok(("a.rs:x".into(), None, None)));
    assert_eq!(s("a:b:3"), Ok(("a:b".into(), Some(3), Some(3))));
    assert!(matches!(s("a.rs:20-10"), Err(Error::Usage(_))));
    assert!(matches!(s("a.rs:0"), Err(Error::Usage(_))));
    assert!(matches!(s(":5"), Err(Error::Usage(_))));
    #[cfg(unix)]
    {
        std::fs::write(cwd.join("odd:12"), "").unwrap();
        assert_eq!(s("odd:12"), Ok(("odd:12".into(), None, None)));
    }
}

#[test]
fn session_commands_need_a_session() {
    let tmp = tempfile::tempdir().unwrap();
    let e = env(tmp.path());
    std::fs::write(tmp.path().join("msg.txt"), "").unwrap();
    for args in [&["open", "a.rs"][..], &["selection"], &["status", "busy"], &["edit", "msg.txt"]] {
        let (code, _, err) = cli(&e, args);
        assert_eq!(code, 1, "{args:?}");
        assert!(err.contains("not inside a Orangery session"), "{err}");
    }
}

#[test]
fn refuses_to_send_the_token_off_this_machine() {
    let tmp = tempfile::tempdir().unwrap();
    let mut e = env(tmp.path());
    e.token = Some("t".into());
    for url in ["http://example.com:80/mcp", "https://127.0.0.1:1/mcp", "http://127.0.0.1.evil:1/mcp", "nonsense"] {
        e.url = Some(url.into());
        let (code, _, err) = cli(&e, &["status", "busy"]);
        assert_eq!(code, 1, "{url}");
        assert!(err.contains("must point to this machine"), "{url}: {err}");
    }
}

#[test]
fn reports_an_unreachable_app() {
    let tmp = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut e = env(tmp.path());
    e.token = Some("t".into());
    e.url = Some(format!("http://127.0.0.1:{port}/mcp"));
    let (code, _, err) = cli(&e, &["status", "idle"]);
    assert_eq!(code, 1);
    assert!(err.contains("isn't reachable"), "{err}");
}

// --- against the real server ---

use crate::mcp;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Host {
    selection: Mutex<Option<mcp::Selection>>,
    opened: Mutex<Vec<(PathBuf, Option<u32>, Option<u32>, bool)>>,
    statuses: Mutex<Vec<(u32, String, Option<String>)>>,
    edits: Mutex<Vec<(PathBuf, Option<tokio::sync::oneshot::Sender<()>>)>>,
}

impl mcp::Host for Host {
    fn selection(&self, _: &mcp::Client) -> Option<mcp::Selection> {
        self.selection.lock().unwrap().clone()
    }
    fn open_file(&self, _: &mcp::Client, path: &Path, line: Option<u32>, end: Option<u32>, diff: bool) {
        self.opened.lock().unwrap().push((path.to_path_buf(), line, end, diff));
    }
    fn status(&self, client: &mcp::Client, state: &str, message: Option<&str>) {
        self.statuses.lock().unwrap().push((client.session, state.into(), message.map(str::to_owned)));
    }
    fn edit_file(&self, _: &mcp::Client, path: &Path, done: tokio::sync::oneshot::Sender<()>) {
        self.edits.lock().unwrap().push((path.to_path_buf(), Some(done)));
    }
    fn request_access(&self, _: &mcp::Client, _: &str, _: &str) {}
}

/// A running server with one session in `folder`, and an Env for it.
fn session(folder: &Path) -> (Arc<Host>, Arc<mcp::Registry>, Env) {
    let host = Arc::new(Host::default());
    let registry = Arc::new(mcp::Registry::default());
    let port = mcp::serve(registry.clone(), host.clone()).unwrap();
    let token = registry.register(mcp::Client {
        session: 7,
        folder: folder.to_path_buf(),
        window: "main".into(),
        sandbox: None,
    });
    let env = Env {
        url: Some(format!("http://127.0.0.1:{port}/mcp")),
        token: Some(token),
        config_dir: None,
        cwd: folder.to_path_buf(),
        input: None,
        tab_id: None,
    };
    (host, registry, env)
}

#[test]
fn open_shows_files_relative_to_the_shell_with_lines_and_diffs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(root.join("src/a.rs"), "x").unwrap();
    let (host, _registry, mut env) = session(&root);
    // The shell may have cd'ed into a subfolder: paths are relative to it.
    env.cwd = root.join("src");

    let (code, out, err) = cli(&env, &["open", "a.rs"]);
    assert_eq!((code, out.trim(), err.as_str()), (0, "Shown to the user.", ""));
    assert_eq!(cli(&env, &["open", "a.rs:3"]).0, 0);
    assert_eq!(cli(&env, &["open", "--diff", "a.rs:3-9"]).0, 0);
    assert_eq!(cli(&env, &["open", &root.join("src/a.rs").to_string_lossy()]).0, 0);
    let a = root.join("src/a.rs");
    assert_eq!(
        *host.opened.lock().unwrap(),
        [
            (a.clone(), None, None, false),
            (a.clone(), Some(3), Some(3), false),
            (a.clone(), Some(3), Some(9), true),
            (a, None, None, false)
        ]
    );
}

#[test]
fn open_reports_what_the_app_refuses() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    std::fs::create_dir(root.join("dir")).unwrap();
    let (host, _registry, env) = session(&root);
    let (code, _, err) = cli(&env, &["open", "missing.rs"]);
    assert_eq!(code, 1);
    assert!(err.contains("Only files in the session's folder"), "{err}");
    let (code, _, err) = cli(&env, &["open", "dir"]);
    assert_eq!(code, 1);
    assert!(err.contains("Not a file"), "{err}");
    assert!(host.opened.lock().unwrap().is_empty());
}

#[test]
fn selection_prints_the_preview_selection() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    let (host, _registry, env) = session(&root);
    assert_eq!(cli(&env, &["selection"]).1.trim(), "Nothing is selected in Orangery.");
    *host.selection.lock().unwrap() = Some(mcp::Selection {
        path: root.join("a.rs").to_string_lossy().into_owned(),
        start: Some(2),
        end: Some(3),
        text: "fn a() {}".into(),
    });
    let (code, out, _) = cli(&env, &["selection"]);
    assert_eq!(code, 0);
    assert_eq!(out, "a.rs lines 2-3:\nfn a() {}\n");
}

#[test]
fn status_reports_this_sessions_state_with_a_message() {
    let tmp = tempfile::tempdir().unwrap();
    let (host, _registry, env) = session(tmp.path());
    assert_eq!(cli(&env, &["status", "busy"]).0, 0);
    assert_eq!(cli(&env, &["status", "attention", "Allow", "edit?"]).0, 0);
    assert_eq!(cli(&env, &["status", "idle"]).0, 0);
    assert_eq!(
        *host.statuses.lock().unwrap(),
        [(7, "busy".into(), None), (7, "attention".into(), Some("Allow edit?".into())), (7, "idle".into(), None)]
    );
}

#[test]
fn edit_opens_a_file_and_returns_at_once_without_wait() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    std::fs::write(root.join("msg.txt"), "").unwrap();
    let (host, _registry, env) = session(&root);
    let (code, _, err) = cli(&env, &["edit", "msg.txt"]);
    assert_eq!((code, err.as_str()), (0, ""));
    let edits = host.edits.lock().unwrap();
    assert_eq!(edits.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>(), [root.join("msg.txt")]);
}

#[test]
fn edit_wait_returns_only_when_the_user_is_done() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    // Outside the session's folder, like git's or Claude's temp files can be.
    let elsewhere = tempfile::tempdir().unwrap();
    let file = dunce::canonicalize(elsewhere.path()).unwrap().join("COMMIT_EDITMSG");
    std::fs::write(&file, "").unwrap();
    let (host, _registry, env) = session(&root);
    let (tx, rx) = std::sync::mpsc::channel();
    let path = file.to_string_lossy().into_owned();
    std::thread::spawn(move || tx.send(cli(&env, &["edit", "--wait", "+1", &path])).unwrap());
    // Wait until the app has the edit, then check the CLI is still blocked.
    let done = loop {
        if let Some((p, done)) = host.edits.lock().unwrap().first_mut() {
            assert_eq!(*p, file);
            break done.take().unwrap();
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "still waiting for Done");
    done.send(()).unwrap();
    let (code, _, err) = rx.recv_timeout(Duration::from_secs(10)).expect("returns after Done");
    assert_eq!((code, err.as_str()), (0, ""));
}

#[test]
fn edit_wait_returns_when_the_app_drops_the_edit() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    std::fs::write(root.join("a"), "").unwrap();
    let (host, _registry, env) = session(&root);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(cli(&env, &["edit", "--wait", "a"])).unwrap());
    loop {
        let mut edits = host.edits.lock().unwrap();
        if let Some((_, done)) = edits.first_mut() {
            drop(done.take()); // e.g. the window reloaded
            break;
        }
        drop(edits);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)).expect("returns").0, 0);
}

#[test]
fn edit_checks_its_arguments_and_the_file() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    std::fs::create_dir(root.join("dir")).unwrap();
    let (host, _registry, env) = session(&root);
    for args in [&["edit"][..], &["edit", "--force", "x"], &["edit", "a", "b"]] {
        assert_eq!(cli(&env, args).0, 2, "{args:?}");
    }
    let (code, _, err) = cli(&env, &["edit", "missing.txt"]);
    assert_eq!(code, 1);
    assert!(err.contains("no such file"), "{err}");
    assert_eq!(cli(&env, &["edit", "dir"]).0, 1);
    assert!(host.edits.lock().unwrap().is_empty());
}

#[test]
fn a_revoked_token_gets_a_helpful_error() {
    let tmp = tempfile::tempdir().unwrap();
    let (host, registry, env) = session(tmp.path());
    registry.unregister(env.token.as_deref().unwrap());
    let (code, _, err) = cli(&env, &["status", "busy"]);
    assert_eq!(code, 1);
    assert!(err.contains("doesn't know this session"), "{err}");
    assert!(host.statuses.lock().unwrap().is_empty());
}

#[test]
fn the_conversation_hook_writes_the_tabs_file_and_never_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let (_host, _reg, mut env) = session(tmp.path());
    let tab = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    let id = "11111111-2222-4333-8444-555555555555";
    env.config_dir = Some(tmp.path().to_path_buf());
    env.tab_id = Some(tab.into());
    // Garbage, a bad id: quietly nothing.
    for input in ["not json", r#"{"session_id":"x; rm -rf /"}"#, "{}"] {
        env.input = Some(input.into());
        assert_eq!(cli(&env, &["conversation"]), (0, String::new(), String::new()), "{input}");
    }
    assert_eq!(crate::agents::conversation(tmp.path(), tab), None);
    // Written even without the app: what a restart resumes.
    env.url = None;
    env.input = Some(json!({ "session_id": id, "source": "clear", "hook_event_name": "SessionStart" }).to_string());
    assert_eq!(cli(&env, &["conversation"]), (0, String::new(), String::new()));
    assert_eq!(crate::agents::conversation(tmp.path(), tab).as_deref(), Some(id));
    // The name Claude settings files of earlier versions call.
    let other = "99999999-2222-4333-8444-555555555555";
    env.input = Some(json!({ "session_id": other }).to_string());
    assert_eq!(cli(&env, &["claude-session"]).0, 0);
    assert_eq!(crate::agents::conversation(tmp.path(), tab).as_deref(), Some(other));
    // No tab or config folder: nothing to write, still fine.
    env.tab_id = None;
    assert_eq!(cli(&env, &["conversation"]).0, 0);
}
