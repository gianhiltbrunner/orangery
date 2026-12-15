use super::*;
use crate::error::ErrorKind;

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
    assert_eq!(state.list_dir("main", "/").unwrap_err(), Error::no_folder());
    assert_eq!(state.read_text("main", "/x").unwrap_err(), Error::no_folder());
    assert_eq!(state.write_text("main", "/x", "", None).unwrap_err(), Error::no_folder());
    assert_eq!(state.delete_path("main", "/x").unwrap_err().kind, ErrorKind::NoFolder);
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
    assert_eq!(state.read_text("main", &s(base.join("secret.txt"))).unwrap_err().kind, ErrorKind::OutsideRoot);
    assert_eq!(state.read_text("main", &s(root.join("missing.txt"))).unwrap_err().kind, ErrorKind::NotFound);
    assert!(state.read_text("main", &s(root.join("../secret.txt"))).is_err());
    assert!(state.write_text("main", &s(base.join("secret.txt")), "x", None).is_err());
    assert_eq!(state.write_text("main", &s(base.join("new.txt")), "x", None).unwrap_err().kind, ErrorKind::OutsideRoot);
    assert_eq!(std::fs::read_to_string(base.join("secret.txt")).unwrap(), "no");
    assert!(!base.join("new.txt").exists());

    assert!(matches!(
        state.write_text("main", &s(root.join("sub/new.txt")), "x", None),
        Ok(fs::WriteResult::Saved { .. })
    ));
    assert_eq!(
        state.write_text("main", &s(root.join("sub")), "x", None).unwrap_err(),
        Error::new(ErrorKind::IsDirectory, "is a directory")
    );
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
    // Deleting follows the same rules (refusals only: trashing is the OS's).
    assert!(state.delete_path("main", &s(other.join("secret.txt"))).is_err());
    assert!(state.delete_path("main", &s(root.join("../repo-wt/a.txt"))).is_err());
    assert!(state.delete_path("main", &s(root.clone())).is_err());
    assert!(state.delete_path("main", &s(wt.clone())).is_err(), "a work tree itself");
    assert!(other.join("secret.txt").exists() && wt.join("a.txt").exists() && root.is_dir());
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
fn opened_folders_must_be_existing_directories() {
    let tmp = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(tmp.path()).unwrap();
    std::fs::write(base.join("f"), "").unwrap();
    std::fs::create_dir(base.join("d")).unwrap();
    assert_eq!(canonical_dir(&s(base.join("d/../d"))).unwrap(), base.join("d"));
    assert_eq!(canonical_dir(&s(base.join("f"))).unwrap_err(), Error::invalid("not a directory"));
    assert!(canonical_dir(&s(base.join("missing"))).is_err());
}

#[test]
fn ending_a_pty_revokes_its_token_and_agent_files() {
    let tmp = tempfile::tempdir().unwrap();
    let state = AppState::default();
    let _ = state.agents.set(agents::Agents::new(1, tmp.path(), Path::new("/app/Orangery"), tmp.path()).unwrap());
    let token =
        state.mcp.register(mcp::Client { session: 1, folder: "/".into(), window: "main".into(), sandbox: None });
    let other =
        state.mcp.register(mcp::Client { session: 2, folder: "/".into(), window: "main".into(), sandbox: None });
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
    let tokens: Vec<String> = (1..=3)
        .map(|i| {
            state.mcp.register(mcp::Client { session: i, folder: "/".into(), window: "main".into(), sandbox: None })
        })
        .collect();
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
    let token =
        state.mcp.register(mcp::Client { session: 1, folder: "/".into(), window: "main".into(), sandbox: None });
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
    assert_eq!(state.read_text("win-3", &s(base.join("one/f.txt"))).unwrap_err().kind, ErrorKind::NoFolder);
}

#[cfg(unix)]
#[test]
fn ending_a_window_ends_only_its_shells_and_edits() {
    let state = AppState::default();
    let spawn = |window: &str| {
        let (tx, rx) = std::sync::mpsc::channel();
        let argv = ["/bin/sh".to_string(), "-c".into(), "exec sleep 60".into()];
        let id = state.ptys.spawn(&argv, Path::new("/"), &[], 80, 24, |_| {}, move || tx.send(()).unwrap()).unwrap();
        let token =
            state.mcp.register(mcp::Client { session: id, folder: "/".into(), window: window.into(), sandbox: None });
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
fn config_dir_override_takes_absolute_folders_only() {
    let abs = std::env::temp_dir().join("orangery-bench");
    assert_eq!(config_dir_override(Some(abs.clone().into_os_string())), Some(abs));
    assert_eq!(config_dir_override(Some("relative/dir".into())), None);
    assert_eq!(config_dir_override(Some("".into())), None);
    assert_eq!(config_dir_override(None), None);
}
