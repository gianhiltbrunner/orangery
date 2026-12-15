use super::*;
use std::fs;
use std::time::Duration;

fn names(dir: &Path) -> Vec<String> {
    list_dir(dir).unwrap().into_iter().map(|e| e.name).collect()
}

#[test]
fn sorts_dirs_first_and_respects_gitignore() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join(".git")).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::create_dir(root.join("Docs")).unwrap();
    fs::create_dir(root.join("target")).unwrap();
    fs::write(root.join(".gitignore"), "target/\n*.log\n").unwrap();
    fs::write(root.join("b.txt"), "").unwrap();
    fs::write(root.join("A.md"), "").unwrap();
    fs::write(root.join("debug.log"), "").unwrap();

    assert_eq!(names(root), ["Docs", "src", ".gitignore", "A.md", "b.txt"]);
}

#[test]
fn applies_parent_gitignore_to_subdirs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("sub")).unwrap();
    fs::write(root.join(".gitignore"), "*.tmp\n").unwrap();
    fs::write(root.join("sub/keep.rs"), "").unwrap();
    fs::write(root.join("sub/drop.tmp"), "").unwrap();

    assert_eq!(names(&root.join("sub")), ["keep.rs"]);
}

#[test]
fn rejects_paths_outside_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    fs::create_dir(root.join("inner")).unwrap();
    assert!(resolve_within(&root, &root.join("inner")).is_ok());
    assert!(resolve_within(&root, &root.join("inner/..")).is_ok());
    assert!(resolve_within(&root, &root.join("..")).is_err());
}

#[test]
fn reads_text_with_cap_and_detects_binary() {
    let tmp = tempfile::tempdir().unwrap();
    let text = tmp.path().join("a.txt");
    fs::write(&text, "hello world").unwrap();
    let full = read_text(&text, 1024).unwrap();
    assert_eq!((full.text.as_str(), full.truncated, full.binary, full.size), ("hello world", false, false, 11));
    let capped = read_text(&text, 5).unwrap();
    assert_eq!((capped.text.as_str(), capped.truncated), ("hello", true));

    let bin = tmp.path().join("b.bin");
    fs::write(&bin, [0x89, b'P', b'N', b'G', 0, 1, 2]).unwrap();
    let b = read_text(&bin, 1024).unwrap();
    assert!(b.binary && b.text.is_empty());
}

#[test]
fn detects_same_size_rewrites_within_one_timestamp_tick() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("a.txt");
    fs::write(&path, "one").unwrap();
    let loaded = read_text(&path, 1024).unwrap();
    // No sleep: on coarse-mtime filesystems both writes share a timestamp.
    fs::write(&path, "two").unwrap();
    assert_ne!(read_text(&path, 1024).unwrap().token, loaded.token);
    assert_eq!(write_text(&path, "mine", Some(&loaded.token)).unwrap(), WriteResult::Conflict);
    assert_eq!(fs::read_to_string(&path).unwrap(), "two");
}

#[test]
fn capped_reads_have_the_same_token_as_full_reads() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("a.txt");
    fs::write(&path, "hello world").unwrap();
    let capped = read_text(&path, 3).unwrap();
    assert!(capped.truncated);
    assert_eq!(capped.token, read_text(&path, 1024).unwrap().token);
    assert!(matches!(write_text(&path, "x", Some(&capped.token)).unwrap(), WriteResult::Saved { .. }));
}

#[test]
fn writes_atomically_and_refuses_stale_tokens() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("a.txt");
    fs::write(&path, "one").unwrap();
    let loaded = read_text(&path, 1024).unwrap();

    let WriteResult::Saved { token } = write_text(&path, "two", Some(&loaded.token)).unwrap() else {
        panic!("expected save")
    };
    assert_eq!(fs::read_to_string(&path).unwrap(), "two");
    assert_eq!(read_text(&path, 1024).unwrap().token, token);
    // The old token no longer matches what is on disk.
    assert_eq!(write_text(&path, "three", Some(&loaded.token)).unwrap(), WriteResult::Conflict);
    assert_eq!(fs::read_to_string(&path).unwrap(), "two");
    // Someone else rewrote it: same size, but a new token.
    std::thread::sleep(Duration::from_millis(10));
    fs::write(&path, "TWO").unwrap();
    assert_eq!(write_text(&path, "mine", Some(&token)).unwrap(), WriteResult::Conflict);
    // No token: overwrite whatever is there.
    assert!(matches!(write_text(&path, "mine", None).unwrap(), WriteResult::Saved { .. }));
    assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
    // No temp files left behind.
    assert_eq!(names(tmp.path()), ["a.txt"]);
}

#[test]
fn write_conflicts_when_file_was_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("a.txt");
    fs::write(&path, "x").unwrap();
    let token = read_text(&path, 1024).unwrap().token;
    fs::remove_file(&path).unwrap();
    assert_eq!(write_text(&path, "y", Some(&token)).unwrap(), WriteResult::Conflict);
    assert!(matches!(write_text(&path, "y", None).unwrap(), WriteResult::Saved { .. }));
    assert_eq!(fs::read_to_string(&path).unwrap(), "y");
}

#[cfg(unix)]
#[test]
fn write_keeps_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("run.sh");
    fs::write(&path, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();
    write_text(&path, "#!/bin/sh\necho hi\n", None).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o750);
}

#[test]
fn writable_paths_stay_inside_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    fs::create_dir(root.join("sub")).unwrap();
    assert_eq!(resolve_writable(&root, &root.join("sub/new.txt")).unwrap(), root.join("sub/new.txt"));
    assert!(resolve_writable(&root, &root.join("../evil.txt")).is_err());
    assert!(resolve_writable(&root, &root.join("missing/x.txt")).is_err());
}

#[test]
fn list_dir_rejects_files_and_missing_paths() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("f.txt"), "").unwrap();
    assert_eq!(list_dir(&tmp.path().join("f.txt")).unwrap_err().kind(), std::io::ErrorKind::NotFound);
    assert!(list_dir(&tmp.path().join("missing")).is_err());
    assert!(list_dir(tmp.path()).unwrap().iter().all(|e| !e.is_dir));
}

#[test]
fn list_dir_reports_full_paths_and_hides_nested_git() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("sub/.git")).unwrap();
    fs::write(root.join("sub/a.txt"), "").unwrap();
    fs::write(root.join(".hidden"), "").unwrap();
    let sub = list_dir(&root.join("sub")).unwrap();
    assert_eq!(
        sub,
        [Entry { name: "a.txt".into(), path: root.join("sub").join("a.txt").to_string_lossy().into(), is_dir: false }]
    );
    assert_eq!(names(root), ["sub", ".hidden"], "dotfiles are listed");
}

#[test]
fn sort_breaks_case_ties_by_bytes() {
    let e = |name: &str, is_dir| Entry { name: name.into(), path: String::new(), is_dir };
    let mut v = [e("b", false), e("a", false), e("A", false), e("z", true), e("B", true)];
    v.sort_by(compare);
    let order: Vec<_> = v.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(order, ["B", "z", "A", "a", "b"]);
}

#[cfg(unix)]
#[test]
fn unreadable_dir_lists_as_empty() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("locked");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("a.txt"), "").unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
    let readable = fs::read_dir(&dir).is_ok(); // root ignores permissions
    let listed = list_dir(&dir);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    if !readable {
        // The walker's read error is skipped: the tree shows an empty folder.
        assert_eq!(listed.unwrap(), []);
    }
}

#[cfg(unix)]
#[test]
fn symlinks_leaving_the_root_are_rejected() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(tmp.path()).unwrap();
    let root = base.join("root");
    fs::create_dir_all(root.join("inner")).unwrap();
    fs::write(base.join("secret.txt"), "s").unwrap();
    fs::write(root.join("inner/ok.txt"), "o").unwrap();
    symlink(base.join("secret.txt"), root.join("file-out")).unwrap();
    symlink(&base, root.join("dir-out")).unwrap();
    symlink(root.join("inner/ok.txt"), root.join("file-in")).unwrap();

    for link in ["file-out", "dir-out", "dir-out/secret.txt"] {
        let err = resolve_within(&root, &root.join(link)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied, "{link}");
        assert!(resolve_writable(&root, &root.join(link)).is_err(), "{link}");
    }
    assert_eq!(resolve_within(&root, &root.join("file-in")).unwrap(), root.join("inner/ok.txt"));
    // A new file inside a symlinked folder that leaves the root.
    assert!(resolve_writable(&root, &root.join("dir-out/new.txt")).is_err());
    // A non-canonical root never matches canonical paths.
    assert!(resolve_within(&root.join("inner/.."), &root.join("inner/ok.txt")).is_err());
}

#[cfg(unix)]
#[test]
fn writing_a_dangling_symlink_replaces_the_link_not_its_target() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(tmp.path()).unwrap();
    let root = base.join("root");
    fs::create_dir(&root).unwrap();
    symlink(base.join("outside.txt"), root.join("link")).unwrap();
    let file = resolve_writable(&root, &root.join("link")).unwrap();
    assert_eq!(file, root.join("link"));
    write_text(&file, "x", None).unwrap();
    assert!(!base.join("outside.txt").exists(), "nothing written outside the root");
    assert!(!fs::symlink_metadata(root.join("link")).unwrap().file_type().is_symlink());
}

#[test]
fn resolve_writable_needs_a_file_name() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    assert!(resolve_writable(&root, &root.join("missing/..")).is_err());
}

#[test]
fn reads_edge_case_files() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("f");

    fs::write(&p, "").unwrap();
    let empty = read_text(&p, 1024).unwrap();
    assert_eq!((empty.text.as_str(), empty.size, empty.truncated, empty.binary), ("", 0, false, false));
    assert!(read_text(&p, 0).is_ok());

    fs::write(&p, b"ok \xff\xfe end").unwrap();
    let lossy = read_text(&p, 1024).unwrap();
    assert!(!lossy.binary);
    assert_eq!(lossy.text, "ok \u{fffd}\u{fffd} end");

    fs::write(&p, "12345").unwrap();
    assert!(!read_text(&p, 5).unwrap().truncated, "exactly at the cap");
    let over = read_text(&p, 4).unwrap();
    assert_eq!((over.text.as_str(), over.truncated, over.size), ("1234", true, 5));

    // A NUL past the first 8 KB doesn't make a file binary.
    let mut late = vec![b'a'; 8192];
    late.push(0);
    fs::write(&p, &late).unwrap();
    assert!(!read_text(&p, 1 << 20).unwrap().binary);
    late[8191] = 0;
    fs::write(&p, &late).unwrap();
    assert!(read_text(&p, 1 << 20).unwrap().binary);

    assert_eq!(read_text(&tmp.path().join("missing"), 10).unwrap_err().kind(), std::io::ErrorKind::NotFound);
}

#[test]
fn tokens_cover_the_whole_file_not_the_read_part() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("f");
    fs::write(&p, "abc").unwrap();
    let full = read_text(&p, 1024).unwrap().token;
    assert_eq!(read_text(&p, 1).unwrap().token, full);
    assert_eq!(read_text(&p, 1024).unwrap().token, full, "stable while unchanged");
    fs::write(&p, "abcd").unwrap();
    assert_ne!(read_text(&p, 1024).unwrap().token, full);
}

#[test]
fn capped_reads_of_big_files_keep_matching_tokens() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("big.log");
    // Over the read cap, under the hash limit: hashed, read once.
    fs::write(&p, "x".repeat(3 * 1024 * 1024)).unwrap();
    let capped = read_text(&p, 1024).unwrap();
    assert_eq!((capped.text.len(), capped.truncated), (1024, true));
    assert_eq!(capped.token, token_on_disk(&p, &fs::metadata(&p).unwrap()).unwrap());
    assert_eq!(capped.token.matches('-').count(), 2, "hashed");
    // Over the hash limit: mtime and size only.
    fs::write(&p, "x".repeat(HASH_LIMIT as usize + 1)).unwrap();
    let huge = read_text(&p, 1024).unwrap();
    assert_eq!((huge.text.len(), huge.truncated, huge.token.matches('-').count()), (1024, true, 1));
}

#[test]
fn writes_new_files_and_refuses_tokens_for_them() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("new.txt");
    assert_eq!(write_text(&p, "x", Some("0-0")).unwrap(), WriteResult::Conflict);
    assert!(!p.exists());
    assert!(matches!(write_text(&p, "", None).unwrap(), WriteResult::Saved { .. }));
    assert_eq!(fs::read(&p).unwrap(), b"");
}

#[test]
fn failed_writes_leave_no_temp_files() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("dir")).unwrap();
    fs::write(tmp.path().join("dir/inner"), "").unwrap();
    // Renaming a file over a non-empty directory fails after the temp file exists.
    assert!(write_text(&tmp.path().join("dir"), "x", None).is_err());
    assert_eq!(names(tmp.path()), ["dir"]);
    // No parent folder to write into.
    assert!(write_text(&tmp.path().join("missing/a.txt"), "x", None).is_err());
    assert!(write_text(Path::new("/"), "x", None).is_err());
}

#[cfg(unix)]
#[test]
fn write_into_a_read_only_folder_fails_cleanly() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("ro");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("a.txt"), "old").unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    let writable = fs::File::create(dir.join("probe")).is_ok(); // root ignores permissions
    let result = write_text(&dir.join("a.txt"), "new", None);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    if !writable {
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "old");
        assert_eq!(names(&dir), ["a.txt"]);
    }
}

#[test]
fn create_file_makes_new_files_and_folders_inside_root_only() {
    let tmp = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(tmp.path()).unwrap();
    let root = base.join("open");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("old.txt"), "keep").unwrap();

    assert_eq!(create_file(&root, &root.join("new.ts")).unwrap(), root.join("new.ts"));
    assert_eq!(fs::read_to_string(root.join("new.ts")).unwrap(), "");
    // Missing folders on the way are created.
    assert_eq!(create_file(&root, &root.join("a/b/c.md")).unwrap(), root.join("a/b/c.md"));
    assert!(root.join("a/b").is_dir());

    // Never replaces anything.
    let e = create_file(&root, &root.join("old.txt")).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read_to_string(root.join("old.txt")).unwrap(), "keep");
    assert!(create_file(&root, &root.join("a")).is_err());

    // Outside the root, through .., relative or nameless: refused, nothing made.
    for bad in [base.join("x.txt"), root.join("../y.txt"), PathBuf::from("rel.txt"), base.join("z/new.txt")] {
        assert!(create_file(&root, &bad).is_err(), "{bad:?}");
    }
    assert!(!base.join("x.txt").exists() && !base.join("y.txt").exists() && !base.join("z").exists());
    assert!(create_file(&root, &root).is_err());
}

#[cfg(unix)]
#[test]
fn create_file_doesnt_follow_symlinks_out_of_root() {
    let tmp = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(tmp.path()).unwrap();
    let (root, outside) = (base.join("open"), base.join("outside"));
    fs::create_dir(&root).unwrap();
    fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
    assert!(create_file(&root, &root.join("link/x.txt")).is_err());
    assert!(create_file(&root, &root.join("link/sub/x.txt")).is_err());
    assert!(!outside.join("x.txt").exists() && !outside.join("sub").exists());
}

#[test]
fn deletable_paths_stay_inside_root() {
    let tmp = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(tmp.path()).unwrap();
    let root = base.join("root");
    fs::create_dir_all(root.join("sub/deep")).unwrap();
    fs::write(root.join("sub/a.txt"), "a").unwrap();
    fs::write(base.join("outside.txt"), "o").unwrap();

    assert_eq!(resolve_deletable(&root, &root.join("sub/a.txt")).unwrap(), root.join("sub/a.txt"));
    assert_eq!(resolve_deletable(&root, &root.join("sub")).unwrap(), root.join("sub"));
    assert_eq!(resolve_deletable(&root, &root.join("sub/deep/")).unwrap(), root.join("sub/deep"));
    // The open folder itself, anything outside it, and `..` are refused.
    for bad in [root.clone(), root.join("."), base.clone(), base.join("outside.txt"), PathBuf::from("/")] {
        assert!(resolve_deletable(&root, &bad).is_err(), "{bad:?}");
    }
    for bad in ["sub/..", "sub/../a.txt", "../outside.txt", "sub/deep/../../sub"] {
        let err = resolve_deletable(&root, &root.join(bad)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied, "{bad}");
    }
    assert!(resolve_deletable(&root, Path::new("sub/a.txt")).is_err(), "relative");
    assert!(resolve_deletable(&root, &root.join("missing.txt")).is_err());
}

#[cfg(unix)]
#[test]
fn deleting_a_symlink_targets_the_link_not_what_it_points_to() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(tmp.path()).unwrap();
    let root = base.join("root");
    fs::create_dir(&root).unwrap();
    fs::write(base.join("outside.txt"), "o").unwrap();
    symlink(base.join("outside.txt"), root.join("file-out")).unwrap();
    symlink(&base, root.join("dir-out")).unwrap();
    symlink(base.join("gone.txt"), root.join("dangling")).unwrap();

    for link in ["file-out", "dir-out", "dangling"] {
        assert_eq!(resolve_deletable(&root, &root.join(link)).unwrap(), root.join(link), "{link}");
    }
    // Through a symlinked folder that leaves the root: refused.
    assert!(resolve_deletable(&root, &root.join("dir-out/outside.txt")).is_err());
    // A symlink to the root's parent can't name the root's siblings either.
    assert!(resolve_deletable(&root, &root.join("dir-out/root")).is_err());
}

/// Uses the real Trash, so it's left out of CI (and leaves items there).
#[cfg(unix)]
#[test]
#[ignore]
fn trashes_files_folders_and_links_only() {
    use std::os::unix::fs::symlink;
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap();
    // Inside the home folder, so it goes to the user's own Trash.
    let tmp = tempfile::tempdir_in(&home).unwrap();
    let base = dunce::canonicalize(tmp.path()).unwrap();
    let root = base.join("root");
    fs::create_dir_all(root.join("orangery-trash-dir/sub")).unwrap();
    fs::write(root.join("orangery-trash-dir/sub/x.txt"), "x").unwrap();
    fs::write(root.join("orangery-trash-test.txt"), "f").unwrap();
    fs::write(base.join("target.txt"), "t").unwrap();
    symlink(base.join("target.txt"), root.join("orangery-trash-link")).unwrap();

    for name in ["orangery-trash-test.txt", "orangery-trash-dir", "orangery-trash-link"] {
        trash(&resolve_deletable(&root, &root.join(name)).unwrap()).unwrap();
        assert!(fs::symlink_metadata(root.join(name)).is_err(), "{name}");
    }
    assert_eq!(fs::read_to_string(base.join("target.txt")).unwrap(), "t");
}
