use super::*;

#[test]
fn parses_worktree_list_without_bare_repos() {
    let out = "worktree /r\nHEAD abc\nbranch refs/heads/main\n\nworktree /r-wt\nHEAD def\ndetached\n\nworktree /bare.git\nbare\n";
    let w = |p: &str, b: Option<&str>, main| Worktree { path: PathBuf::from(p), branch: b.map(str::to_owned), main };
    assert_eq!(parse_worktrees(out), [w("/r", Some("main"), true), w("/r-wt", None, false)]);
}

#[test]
fn files_in_sibling_worktrees_count_as_the_repository() {
    let (_tmp, root) = repo(&[("a.txt", "a"), ("sub/b.txt", "b")]);
    let side = tempfile::tempdir().unwrap();
    let side = dunce::canonicalize(side.path()).unwrap();
    let wt = side.join("wt");
    run(&root, &["worktree", "add", "-q", "-b", "wt", wt.to_str().unwrap()]);
    fs::write(side.join("secret.txt"), "no").unwrap();

    assert_eq!(worktrees(&root), [wt.as_path()]);
    // A subfolder doesn't get the checkout around it, only the other work tree.
    assert_eq!(worktrees(&root.join("sub")), [wt.as_path()]);
    assert_eq!(worktrees(&wt), [root.as_path()]);

    let (base, file) = within_repo(&root, &wt.join("a.txt"), crate::fs::resolve_within).unwrap();
    assert_eq!((base, file), (wt.clone(), wt.join("a.txt")));
    let (base, _) = within_repo(&root, &root.join("a.txt"), crate::fs::resolve_within).unwrap();
    assert_eq!(base, root);
    assert!(within_repo(&root, &side.join("secret.txt"), crate::fs::resolve_within).is_err());
    assert!(within_repo(&root.join("sub"), &root.join("a.txt"), crate::fs::resolve_within).is_err());
    // Deleted files still resolve for diffs.
    fs::remove_file(wt.join("a.txt")).unwrap();
    let (base, gone) = within_repo(&root, &wt.join("a.txt"), resolve_within).unwrap();
    assert_eq!((base.clone(), gone.clone()), (wt.clone(), wt.join("a.txt")));
    assert_eq!(file_diff(&base, &gone, 1000).unwrap().status, Some(Status::Deleted));
}

#[test]
fn no_worktrees_outside_git() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(worktrees(tmp.path()).is_empty());
}

/// A repo at `<tmp>/repo` with `a.txt`, and work trees at `<tmp>/<name>`.
fn repo_with_worktrees(names: &[&str]) -> (tempfile::TempDir, PathBuf, Vec<PathBuf>) {
    let tmp = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(tmp.path()).unwrap();
    let root = base.join("repo");
    fs::create_dir(&root).unwrap();
    run(&root, &["init", "-q"]);
    fs::write(root.join("a.txt"), "a").unwrap();
    fs::create_dir(root.join("sub")).unwrap();
    fs::write(root.join("sub/b.txt"), "b").unwrap();
    run(&root, &["add", "-A"]);
    run(&root, &["commit", "-q", "-m", "init"]);
    let wts = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let wt = base.join(name);
            run(&root, &["worktree", "add", "-q", "-b", &format!("wt{i}"), wt.to_str().unwrap()]);
            wt
        })
        .collect();
    (tmp, root, wts)
}

#[test]
fn parses_empty_and_odd_worktree_lists() {
    assert!(parse_worktrees("").is_empty());
    assert!(parse_worktrees("\n").is_empty());
    // Locked and prunable entries are still work trees; paths may contain spaces.
    let out = "worktree /a b\nHEAD 1\nbranch refs/heads/feat/x\nlocked reason\n\nworktree /c\nHEAD 2\nprunable gone\n";
    let paths: Vec<_> = parse_worktrees(out).into_iter().map(|w| w.path).collect();
    assert_eq!(paths, [PathBuf::from("/a b"), PathBuf::from("/c")]);
    assert_eq!(parse_worktrees(out)[0].branch.as_deref(), Some("feat/x"));
    // Only a line that is exactly "bare" marks a bare repo.
    let out = "worktree /d\nbranch refs/heads/bare\n";
    assert_eq!(parse_worktrees(out)[0].branch.as_deref(), Some("bare"));
    // A bare main repository: its linked work trees are none of them main.
    let out = "worktree /repo.git\nbare\n\nworktree /wt\nbranch refs/heads/x\n";
    let ws = parse_worktrees(out);
    assert_eq!((ws.len(), ws[0].main), (1, false));
}

#[test]
fn lists_every_sibling_worktree_including_ones_with_spaces() {
    let (_tmp, root, wts) = repo_with_worktrees(&["one", "two words"]);
    let mut found = worktrees(&root);
    found.sort();
    assert_eq!(found, wts);
}

#[test]
fn a_linked_worktree_sees_the_main_checkout_and_its_siblings() {
    let (_tmp, root, wts) = repo_with_worktrees(&["one", "two"]);
    let mut found = worktrees(&wts[0]);
    found.sort();
    let mut expected = vec![root.clone(), wts[1].clone()];
    expected.sort();
    assert_eq!(found, expected);
    let (base, file) = within_repo(&wts[0], &root.join("a.txt"), crate::fs::resolve_within).unwrap();
    assert_eq!((base, file), (root.clone(), root.join("a.txt")));
}

#[test]
fn removed_worktree_folders_are_skipped() {
    let (_tmp, root, wts) = repo_with_worktrees(&["kept", "gone"]);
    fs::remove_dir_all(&wts[1]).unwrap();
    assert_eq!(worktrees(&root), [wts[0].clone()]);
}

#[test]
fn worktrees_inside_the_open_folder_are_already_covered() {
    let (_tmp, root, _) = repo_with_worktrees(&[]);
    let inner = root.join("inner");
    run(&root, &["worktree", "add", "-q", "-b", "inner", inner.to_str().unwrap()]);
    assert!(worktrees(&root).is_empty());
    let (base, _) = within_repo(&root, &inner.join("a.txt"), crate::fs::resolve_within).unwrap();
    assert_eq!(base, root);
}

#[test]
fn within_repo_keeps_errors_other_than_outside() {
    let (_tmp, root, _) = repo_with_worktrees(&["wt"]);
    // A missing file inside the folder is NotFound, not a permissions error.
    let e = within_repo(&root, &root.join("missing.txt"), crate::fs::resolve_within).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
    // Outside everything: the original "outside" error comes back.
    let e = within_repo(&root, Path::new("/"), crate::fs::resolve_within).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied);
}

#[test]
fn within_repo_outside_git_stays_in_the_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(tmp.path()).unwrap();
    fs::create_dir(base.join("open")).unwrap();
    fs::write(base.join("open/a.txt"), "a").unwrap();
    fs::write(base.join("b.txt"), "b").unwrap();
    assert!(within_repo(&base.join("open"), &base.join("open/a.txt"), crate::fs::resolve_within).is_ok());
    assert!(within_repo(&base.join("open"), &base.join("b.txt"), crate::fs::resolve_within).is_err());
}

#[test]
fn within_repo_refuses_traversal_and_symlinks_out_of_a_worktree() {
    let (tmp, root, wts) = repo_with_worktrees(&["wt"]);
    let base = dunce::canonicalize(tmp.path()).unwrap();
    fs::write(base.join("secret.txt"), "no").unwrap();
    let sneaky = wts[0].join("../secret.txt");
    assert!(within_repo(&root, &sneaky, crate::fs::resolve_within).is_err());
    // Missing paths with `..` never pass the diff check either.
    assert!(within_repo(&root, &wts[0].join("../gone.txt"), resolve_within).is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(base.join("secret.txt"), wts[0].join("link.txt")).unwrap();
        assert!(within_repo(&root, &wts[0].join("link.txt"), crate::fs::resolve_within).is_err());
    }
}

#[test]
fn diffs_files_in_a_worktree_against_its_own_branch() {
    let (_tmp, root, wts) = repo_with_worktrees(&["wt"]);
    let wt = &wts[0];
    fs::write(wt.join("a.txt"), "a\nmore\n").unwrap();
    fs::write(wt.join("new.txt"), "n\n").unwrap();
    let (base, file) = within_repo(&root, &wt.join("a.txt"), resolve_within).unwrap();
    let d = file_diff(&base, &file, 1000).unwrap();
    assert_eq!((d.status, d.added, d.removed), (Some(Status::Modified), 2, 1));
    let (base, file) = within_repo(&root, &wt.join("new.txt"), resolve_within).unwrap();
    assert_eq!(file_diff(&base, &file, 1000).unwrap().status, Some(Status::Untracked));
    // The main checkout is untouched by the worktree's edits.
    assert_eq!(file_diff(&root, &root.join("a.txt"), 1000).unwrap().status, None);
}

#[test]
fn lists_all_worktrees_with_branches_main_first() {
    let (_tmp, root, wts) = repo_with_worktrees(&["one", "two"]);
    run(&wts[1], &["checkout", "-q", "--detach"]);
    let all = list_worktrees(&wts[0]);
    assert_eq!(all.iter().map(|w| w.path.clone()).collect::<Vec<_>>(), [root.clone(), wts[0].clone(), wts[1].clone()]);
    assert!(all[0].main && !all[1].main && !all[2].main);
    assert_eq!(all[1].branch.as_deref(), Some("wt0"));
    assert_eq!(all[2].branch, None);
    // Same list from a subfolder.
    assert_eq!(list_worktrees(&root.join("sub")), all);
}

#[test]
fn lists_no_worktrees_outside_git() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(list_worktrees(tmp.path()).is_empty());
}
