use super::*;
use std::fs;

#[test]
fn recognizes_git_state_files() {
    let git = &[PathBuf::from("/r/.git")][..];
    assert!(is_git_state(git, Path::new("/r/.git/index")));
    assert!(is_git_state(git, Path::new("/r/.git/HEAD")));
    assert!(is_git_state(git, Path::new("/r/.git/refs/heads/main")));
    assert!(!is_git_state(git, Path::new("/r/.git/index.lock")));
    assert!(!is_git_state(git, Path::new("/r/.git/objects/ab/cdef")));
    assert!(!is_git_state(git, Path::new("/r/src/index")));
}

#[test]
fn filters_git_internals_and_ignored_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join(".gitignore"), "target/\n*.log\n").unwrap();
    let mut ig = IgnoreStack::new(root);
    assert!(ig.is_relevant(&root.join("src/main.rs")));
    assert!(!ig.is_relevant(&root.join(".git/index")));
    assert!(!ig.is_relevant(&root.join("target/debug/x")));
    assert!(!ig.is_relevant(&root.join("app.log")));
    assert!(!ig.is_relevant(Path::new("/elsewhere/file")));
}

#[test]
fn applies_nested_gitignores_with_precedence() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("web/dist")).unwrap();
    fs::write(root.join(".gitignore"), "*.tmp\n").unwrap();
    fs::write(root.join("web/.gitignore"), "dist/\n!keep.tmp\n").unwrap();
    let mut ig = IgnoreStack::new(root);
    assert!(!ig.is_relevant(&root.join("web/dist/app.js")), "nested dir rule");
    assert!(!ig.is_relevant(&root.join("web/x.tmp")), "root rule applies below");
    assert!(ig.is_relevant(&root.join("web/keep.tmp")), "deeper negation wins");
    assert!(ig.is_relevant(&root.join("dist/app.js")), "nested rule stays local");
    assert!(ig.is_relevant(&root.join("web/src/main.ts")));
}

#[test]
fn picks_up_gitignore_changes_after_invalidate() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("sub")).unwrap();
    let mut ig = IgnoreStack::new(root);
    assert!(ig.is_relevant(&root.join("sub/out.bin")));
    fs::write(root.join("sub/.gitignore"), "*.bin\n").unwrap();
    ig.invalidate(&root.join("sub"));
    assert!(!ig.is_relevant(&root.join("sub/out.bin")));
}

#[test]
fn watcher_reports_new_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let _w = watch(
        &root,
        move |paths| {
            let _ = tx.send(paths);
        },
        || {},
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(200));
    fs::write(root.join("new.txt"), "x").unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let paths = rx.recv_timeout(deadline - std::time::Instant::now()).expect("no fs event");
        if paths.iter().any(|p| p.ends_with("new.txt")) {
            break;
        }
    }
}

#[test]
fn watcher_reports_both_sides_of_a_rename() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    fs::write(root.join("old.txt"), "x").unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let _w = watch(
        &root,
        move |paths| {
            let _ = tx.send(paths);
        },
        || {},
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(200));
    fs::rename(root.join("old.txt"), root.join("renamed.txt")).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut seen = BTreeSet::new();
    while !(seen.iter().any(|p: &String| p.ends_with("old.txt")) && seen.iter().any(|p| p.ends_with("renamed.txt"))) {
        seen.extend(rx.recv_timeout(deadline - std::time::Instant::now()).expect("rename not reported"));
    }
}

#[test]
fn global_and_exclude_rules_apply() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join(".git/info")).unwrap();
    fs::write(root.join(".git/info/exclude"), "secret/\nlocal.txt\n").unwrap();
    fs::write(root.join(".gitignore"), "!local.txt\n").unwrap();
    fs::create_dir(root.join("secret")).unwrap();
    let mut ig = IgnoreStack::new(root);
    assert!(!ig.is_relevant(&root.join("secret")), "excluded dir");
    assert!(!ig.is_relevant(&root.join("secret/x.txt")), "inside an excluded dir");
    assert!(ig.is_relevant(&root.join("local.txt")), ".gitignore negation beats exclude");
    assert!(!ig.is_relevant(root), "the root itself is not a change");
}

#[test]
fn exclude_rules_come_from_the_shared_git_dir() {
    let (_tmp, root, wt, _) = crate::git::testing::repo_and_worktree();
    fs::create_dir_all(root.join(".git/info")).unwrap();
    fs::write(root.join(".git/info/exclude"), "secret.log\n/sub/build/\n").unwrap();
    // A linked work tree (its `.git` is a file) shares the main one's rules.
    let mut ig = IgnoreStack::new(&wt);
    assert!(!ig.is_relevant(&wt.join("secret.log")));
    assert!(ig.is_relevant(&wt.join("a.txt")));
    // A subfolder opened on its own: the rules stay rooted at the work tree's top.
    fs::create_dir_all(root.join("sub/build")).unwrap();
    let sub = root.join("sub");
    let mut ig = IgnoreStack::new(&sub);
    assert!(!ig.is_relevant(&sub.join("build/out.o")), "anchored at the top");
    assert!(!ig.is_relevant(&sub.join("secret.log")));
    assert!(ig.is_relevant(&sub.join("x.txt")));
    // ... so `/sub/build/` doesn't match the subfolder's own `sub/build`.
    fs::create_dir_all(sub.join("sub/build")).unwrap();
    assert!(ig.is_relevant(&sub.join("sub/build/out.o")));
}

/// Collects watcher batches until one contains `until`, then a little
/// longer so late events for earlier writes are caught too.
fn collect_until(rx: &std::sync::mpsc::Receiver<Vec<String>>, until: &str) -> Vec<String> {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let mut all = Vec::new();
    while !all.iter().any(|p: &String| p.ends_with(until)) {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        all.extend(rx.recv_timeout(left).unwrap_or_else(|_| panic!("no event for {until}; got {all:?}")));
    }
    while let Ok(more) = rx.recv_timeout(WATCH_DEBOUNCE * 4) {
        all.extend(more);
    }
    all
}

fn watched(root: &Path) -> (Watcher, std::sync::mpsc::Receiver<Vec<String>>, std::sync::mpsc::Receiver<()>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let (git_tx, git_rx) = std::sync::mpsc::channel();
    let w = watch(
        root,
        move |paths| {
            let _ = tx.send(paths);
        },
        move || {
            let _ = git_tx.send(());
        },
    )
    .unwrap();
    // Let the backend settle so setup writes aren't reported.
    std::thread::sleep(Duration::from_millis(200));
    (w, rx, git_rx)
}

#[test]
fn watcher_skips_git_internals_and_ignored_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    fs::create_dir_all(root.join(".git/objects")).unwrap();
    fs::create_dir(root.join("target")).unwrap();
    fs::write(root.join(".gitignore"), "target/\n*.log\n").unwrap();
    let (_w, rx, _git) = watched(&root);

    fs::write(root.join(".git/objects/ab"), "x").unwrap();
    fs::write(root.join("target/out.o"), "x").unwrap();
    fs::write(root.join("debug.log"), "x").unwrap();
    fs::write(root.join("seen.txt"), "x").unwrap();
    let all = collect_until(&rx, "seen.txt");
    for p in &all {
        assert!(!p.contains(".git/") && !p.contains("target") && !p.ends_with(".log"), "{p} in {all:?}");
    }
}

#[test]
fn watcher_reports_git_state_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    fs::create_dir_all(root.join(".git/refs/heads")).unwrap();
    let (_w, rx, git) = watched(&root);

    fs::write(root.join(".git/refs/heads/main"), "abc\n").unwrap();
    git.recv_timeout(Duration::from_secs(10)).expect("on_git for a ref");
    // Git state alone is not a work tree change.
    assert!(rx.recv_timeout(WATCH_DEBOUNCE * 4).is_err());
    fs::write(root.join(".git/index"), "x").unwrap();
    git.recv_timeout(Duration::from_secs(10)).expect("on_git for the index");
}

#[test]
fn watcher_applies_gitignore_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    fs::create_dir(root.join("sub")).unwrap();
    let (_w, rx, _git) = watched(&root);

    // Seen before the rule exists (and caches sub/'s empty ignore file).
    fs::write(root.join("sub/a.bin"), "x").unwrap();
    collect_until(&rx, "a.bin");

    fs::write(root.join("sub/.gitignore"), "*.bin\n").unwrap();
    collect_until(&rx, ".gitignore");
    fs::write(root.join("sub/b.bin"), "x").unwrap();
    fs::write(root.join("sub/seen.txt"), "x").unwrap();
    let all = collect_until(&rx, "seen.txt");
    assert!(!all.iter().any(|p| p.ends_with("b.bin")), "{all:?}");
}

#[test]
fn nothing_inside_an_ignored_folder_comes_back() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("build/sub")).unwrap();
    // git can't re-include a file under an ignored folder, whatever a
    // deeper .gitignore says.
    fs::write(root.join(".gitignore"), "build/\n!build/keep.txt\n").unwrap();
    fs::write(root.join("build/sub/.gitignore"), "!*\n").unwrap();
    let mut ig = IgnoreStack::new(root);
    assert!(!ig.is_relevant(&root.join("build/keep.txt")));
    assert!(!ig.is_relevant(&root.join("build/sub/x.txt")));
    assert!(ig.is_relevant(&root.join("src/build.rs")));
    // Its verdict is remembered; the walk stopped there.
    assert_eq!(ig.dirs.get(Path::new("build")), Some(&true));
    assert!(!ig.files.contains_key(&root.join("build/sub")), "never read below an ignored folder");
}

#[test]
fn ignore_caches_stay_bounded_and_follow_gitignore_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut ig = IgnoreStack::new(root);
    for i in 0..IGNORE_CACHE_MAX + 50 {
        assert!(ig.is_relevant(&root.join(format!("gone{i}/f.txt"))));
    }
    assert!(ig.dirs.len() <= IGNORE_CACHE_MAX + 1 && ig.files.len() <= IGNORE_CACHE_MAX + 2);
    assert!(ig.is_relevant(&root.join("out/x.txt")));
    fs::write(root.join(".gitignore"), "out/\n").unwrap();
    ig.invalidate(root);
    assert!(!ig.is_relevant(&root.join("out/x.txt")), "cached folder verdicts are dropped too");
}

#[test]
fn lost_events_refresh_everything() {
    use notify_debouncer_full::DebouncedEvent;
    use notify_debouncer_full::notify::event::{Event, EventKind, Flag};
    use std::cell::RefCell;
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    let shown = root.to_string_lossy().into_owned();
    let mut h = Handler { root: shown.clone(), git_dirs: vec![root.join(".git")], ignores: IgnoreStack::new(&root) };
    let (changes, gits) = (RefCell::new(Vec::new()), RefCell::new(0));
    let on_change = |p: Vec<String>| changes.borrow_mut().push(p);
    let on_git = || *gits.borrow_mut() += 1;

    h.handle(Err(vec![notify_debouncer_full::notify::Error::generic("queue overflow")]), &on_change, &on_git);
    assert_eq!(changes.borrow_mut().pop(), Some(vec![shown.clone()]));
    assert_eq!(*gits.borrow(), 1);

    let rescan = Event::new(EventKind::Other).set_flag(Flag::Rescan);
    let file = Event::new(EventKind::Any).add_path(root.join("a.txt"));
    let events = vec![
        DebouncedEvent::new(rescan, std::time::Instant::now()),
        DebouncedEvent::new(file, std::time::Instant::now()),
    ];
    h.handle(Ok(events), &on_change, &on_git);
    let got = changes.borrow_mut().pop().unwrap();
    assert!(got.contains(&shown) && got.iter().any(|p| p.ends_with("a.txt")), "{got:?}");
    assert_eq!(*gits.borrow(), 2);

    // An ordinary batch: just its paths.
    let file = Event::new(EventKind::Any).add_path(root.join("b.txt"));
    h.handle(Ok(vec![DebouncedEvent::new(file, std::time::Instant::now())]), &on_change, &on_git);
    assert_eq!(changes.borrow_mut().pop().unwrap(), vec![root.join("b.txt").to_string_lossy().into_owned()]);
    assert_eq!(*gits.borrow(), 2);
}

/// Waits for `on_git` after `act`, ignoring any that came before.
fn expect_git(git: &std::sync::mpsc::Receiver<()>, what: &str) {
    git.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| panic!("no git-changed for {what}"));
}

#[test]
fn watcher_sees_git_state_of_a_linked_worktree() {
    let (_tmp, _root, wt, _) = crate::git::testing::repo_and_worktree();
    let (_w, _rx, git) = watched(&wt);
    // Staging writes `<repo>/.git/worktrees/repo-wt/index`, outside the work tree.
    fs::write(wt.join("a.txt"), "changed").unwrap();
    crate::git::testing::git(&wt, &["add", "a.txt"]);
    expect_git(&git, "staging");
    while git.recv_timeout(WATCH_DEBOUNCE * 4).is_ok() {}
    // Committing moves the branch ref in the shared `.git/refs`.
    crate::git::testing::git(&wt, &["commit", "-q", "-m", "wt"]);
    expect_git(&git, "a commit");
}

#[test]
fn watcher_sees_git_state_when_a_subfolder_is_open() {
    let (_tmp, root, _, _) = crate::git::testing::repo_and_worktree();
    fs::create_dir(root.join("sub")).unwrap();
    fs::write(root.join("sub/b.txt"), "b").unwrap();
    let (_w, _rx, git) = watched(&root.join("sub"));
    crate::git::testing::git(&root, &["add", "sub/b.txt"]);
    expect_git(&git, "staging");
    while git.recv_timeout(WATCH_DEBOUNCE * 4).is_ok() {}
    crate::git::testing::git(&root, &["commit", "-q", "-m", "sub"]);
    expect_git(&git, "a commit");
    while git.recv_timeout(WATCH_DEBOUNCE * 4).is_ok() {}
    crate::git::testing::git(&root, &["checkout", "-q", "--detach"]);
    expect_git(&git, "a checkout");
}
