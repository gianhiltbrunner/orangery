//! A sandboxed agent can write a shared repository's `.git`: nothing it
//! plants there may run.

use super::*;

/// What a sandboxed agent can write into a shared repository's `.git` to
/// have programs run: fsmonitor, a clean filter and a long-running
/// filter process, picked by both kinds of attributes file. Orangery's
/// status must run none of them and still see the change.
#[cfg(unix)]
fn plant_programs(top: &Path, common: &Path, marker: &Path) {
    let touch = |what: &str| format!("touch '{}.{what}'; cat", marker.display());
    run(top, &["config", "core.fsmonitor", &format!("touch '{}.fsmonitor'; false", marker.display())]);
    run(top, &["config", "filter.x.clean", &touch("clean")]);
    run(top, &["config", "filter.y.process", &touch("process")]);
    run(top, &["config", "include.path", "/nonexistent-but-harmless"]);
    fs::create_dir_all(common.join("info")).unwrap();
    fs::write(common.join("info/attributes"), "*.txt filter=x\n").unwrap();
    fs::write(top.join(".gitattributes"), "*.md filter=y\n").unwrap();
}

#[cfg(unix)]
fn ran(marker: &Path) -> Vec<String> {
    ["fsmonitor", "clean", "process"]
        .into_iter()
        .filter(|w| marker.with_extension(w).exists())
        .map(String::from)
        .collect()
}

#[test]
#[cfg(unix)]
fn status_runs_nothing_a_repository_names() {
    let (tmp, root) = repo(&[("a.txt", "one"), ("b.md", "two")]);
    let marker = tmp.path().join("ran");
    plant_programs(&root, &root.join(".git"), &marker);
    // Same size, newer mtime: git must look at the content.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    fs::write(root.join("a.txt"), "uno").unwrap();
    fs::write(root.join("b.md"), "dos").unwrap();
    // A plain git status would run them all (the attack is real).
    let plain = Command::new("git").args(["status", "--porcelain"]).current_dir(&root).output().unwrap();
    assert!(plain.status.success());
    assert_eq!(ran(&marker), ["fsmonitor", "clean", "process"], "the planted programs work with plain git");
    for w in ["fsmonitor", "clean", "process"] {
        fs::remove_file(marker.with_extension(w)).unwrap();
    }
    let changes = statuses(&root);
    assert!(changes.contains(&("a.txt".into(), Status::Modified)), "{changes:?}");
    assert!(changes.contains(&("b.md".into(), Status::Modified)), "{changes:?}");
    assert!(change_of(&root, &root, Path::new("a.txt")).unwrap().is_some());
    assert_eq!(ran(&marker), Vec::<String>::new(), "Orangery's status ran a program the repository named");
}

/// A submodule is a repository of its own, with its own config, and
/// plain `git status` runs a child git in it: that one must not run what
/// a sandboxed agent planted there either.
#[test]
#[cfg(unix)]
fn status_and_diffs_never_run_a_submodules_programs() {
    let (tmp, root) = repo(&[("a.txt", "one")]);
    // A nested repository, registered as a submodule (its .git stays inside).
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    run(&sub, &["init", "-q"]);
    fs::write(sub.join("s.txt"), "uno").unwrap();
    run(&sub, &["add", "-A"]);
    run(&sub, &["commit", "-q", "-m", "sub"]);
    run(&root, &["-c", "protocol.file.allow=always", "submodule", "add", "-q", "./sub", "sub"]);
    run(&root, &["commit", "-q", "-m", "add sub"]);
    let marker = tmp.path().join("ran");
    let touch = |what: &str| format!("touch '{}.{what}'; cat", marker.display());
    run(&sub, &["config", "filter.x.clean", &touch("clean")]);
    run(&sub, &["config", "core.fsmonitor", &format!("touch '{}.fsmonitor'; false", marker.display())]);
    fs::create_dir_all(sub.join(".git/info")).unwrap();
    fs::write(sub.join(".git/info/attributes"), "*.txt filter=x\n").unwrap();
    fs::write(sub.join(".gitattributes"), "*.txt filter=x\n").unwrap();
    // Same size, newer mtime: git must look at the content.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    fs::write(sub.join("s.txt"), "dos").unwrap();
    fs::write(root.join("a.txt"), "uno").unwrap();
    // The attack is real: plain git status runs the submodule's filter.
    let plain = Command::new("git").args(["status", "--porcelain"]).current_dir(&root).output().unwrap();
    assert!(plain.status.success());
    assert!(!ran(&marker).is_empty(), "the planted programs work with plain git");
    for w in ["fsmonitor", "clean", "process"] {
        let _ = fs::remove_file(marker.with_extension(w));
    }

    let changes = statuses(&root);
    assert!(changes.contains(&("a.txt".into(), Status::Modified)), "{changes:?}");
    assert!(!changes.iter().any(|(p, _)| p.starts_with("sub")), "submodules aren't looked into: {changes:?}");
    assert!(file_diff(&root, &root.join("a.txt"), 1024).unwrap().status.is_some());
    assert!(file_diff(&root, &sub, 1024).unwrap().status.is_none());
    let _ = file_diff(&root, &sub.join("s.txt"), 1024);
    assert_eq!(ran(&marker), Vec::<String>::new(), "Orangery's status ran a submodule's program");
}

#[test]
#[cfg(unix)]
fn programs_planted_after_the_first_status_dont_run_either() {
    let (tmp, root) = repo(&[("a.txt", "one"), ("b.md", "two")]);
    // Cached from here on...
    assert!(statuses(&root).is_empty());
    let marker = tmp.path().join("ran");
    // ...but a changed config gets a newly sanitized shadow.
    plant_programs(&root, &root.join(".git"), &marker);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    fs::write(root.join("a.txt"), "uno").unwrap();
    assert!(statuses(&root).contains(&("a.txt".into(), Status::Modified)));
    assert!(file_diff(&root, &root.join("a.txt"), 1024).unwrap().status.is_some());
    assert_eq!(ran(&marker), Vec::<String>::new());
}

#[test]
fn the_shadow_is_reused_until_the_repository_changes() {
    let (_tmp, root) = repo(&[("a.txt", "one")]);
    let common = repo_paths(&root).unwrap().common;
    let first = shadow(&root, &common).unwrap();
    let again = shadow(&root, &common).unwrap();
    #[cfg(unix)]
    assert!(Arc::ptr_eq(&first, &again), "nothing changed: reused");
    // A config change rebuilds it, with the new (sanitized) value.
    std::thread::sleep(std::time::Duration::from_millis(20));
    run(&root, &["config", "core.ignorecase", "true"]);
    let rebuilt = shadow(&root, &common).unwrap();
    assert!(!Arc::ptr_eq(&first, &rebuilt));
    let cfg = fs::read_to_string(rebuilt.dir.path().join("config")).unwrap();
    assert!(cfg.contains("ignorecase = true") && cfg.contains("ignoreSubmodules = all"), "{cfg}");
    // New entries in the shared git dir (e.g. packed-refs) rebuild it too.
    std::thread::sleep(std::time::Duration::from_millis(20));
    run(&root, &["pack-refs", "--all"]);
    let packed = shadow(&root, &common).unwrap();
    assert!(packed.dir.path().join("packed-refs").exists());
    // Statuses still work across rebuilds, and after a cache flush.
    fs::write(root.join("a.txt"), "two").unwrap();
    assert_eq!(statuses(&root), vec![("a.txt".into(), Status::Modified)]);
    invalidate(&root);
    clear_cache();
    assert_eq!(statuses(&root), vec![("a.txt".into(), Status::Modified)]);
}

#[test]
fn finds_the_git_dirs_of_worktrees_and_subfolders() {
    let (_tmp, root, wt, other) = testing::repo_and_worktree();
    let dot_git = root.join(".git");
    assert_eq!(state_dirs(&root), Some((dot_git.clone(), dot_git.clone())));
    fs::create_dir(root.join("sub")).unwrap();
    assert_eq!(state_dirs(&root.join("sub")), Some((dot_git.clone(), dot_git.clone())));
    assert_eq!(state_dirs(&wt), Some((dot_git.join("worktrees/repo-wt"), dot_git.clone())));
    assert_eq!(state_dirs(&other), None);
}

#[test]
#[cfg(unix)]
fn status_in_a_linked_worktree_runs_nothing_either() {
    let (tmp, root, wt, _) = testing::repo_and_worktree();
    let marker = tmp.path().join("ran");
    plant_programs(&wt, &root.join(".git"), &marker);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    fs::write(wt.join("a.txt"), "mian").unwrap();
    let changes = status(&wt).unwrap();
    assert!(
        changes.iter().any(|c| c.path == wt.join("a.txt").to_string_lossy() && c.status == Status::Modified),
        "{changes:?}"
    );
    assert_eq!(ran(&marker), Vec::<String>::new());
}

#[test]
fn safe_config_keeps_only_plain_known_keys() {
    let (_tmp, root) = repo(&[("a.txt", "x")]);
    run(&root, &["config", "core.ignorecase", "true"]);
    run(&root, &["config", "core.autocrlf", "input"]);
    run(&root, &["config", "core.bare", "true"]);
    run(&root, &["config", "core.fsmonitor", "evil"]);
    run(&root, &["config", "core.eol", "lf\n[filter \"z\"]\n\tclean = evil"]);
    run(&root, &["config", "extensions.worktreeConfig", "true"]);
    let cfg = safe_config(&root, &root.join(".git/config")).unwrap();
    assert!(cfg.starts_with("[core]\n\tbare = false\n"), "{cfg}");
    assert!(cfg.ends_with(SUBMODULES_OFF), "{cfg}");
    assert!(cfg.contains("\tignorecase = true\n") && cfg.contains("\tautocrlf = input\n"), "{cfg}");
    assert!(cfg.contains("\trepositoryformatversion = 0\n"), "{cfg}");
    for bad in ["fsmonitor", "evil", "filter", "eol", "worktree", "bare = true"] {
        assert!(!cfg.contains(bad), "{bad} in {cfg}");
    }
}

#[test]
fn copies_folders_without_their_symlinks() {
    let tmp = tempfile::tempdir().unwrap();
    let from = tmp.path().join("refs");
    fs::create_dir_all(from.join("heads")).unwrap();
    fs::write(from.join("heads/main"), "abc\n").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/", from.join("heads/escape")).unwrap();
    let to = tmp.path().join("copy");
    copy_all(&from, &to).unwrap();
    assert_eq!(fs::read_to_string(to.join("heads/main")).unwrap(), "abc\n");
    assert!(!to.join("heads/escape").exists());
}
