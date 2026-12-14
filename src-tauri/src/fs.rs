//! Directory listing for the lazy file tree, capped text reads and atomic
//! writes for the preview, and a debounced watcher on the opened folder.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ignore::gitignore::Gitignore;
use ignore::WalkBuilder;
use notify_debouncer_full::notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{new_debouncer_opt, Config, DebounceEventResult, Debouncer, NoCache};
use serde::Serialize;

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
}

/// Lists one level of `dir`: directories first, then case-insensitive by name.
/// Respects .gitignore (including parent ignore files) and always hides `.git`.
pub fn list_dir(dir: &Path) -> std::io::Result<Vec<Entry>> {
    if !dir.is_dir() {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "not a directory"));
    }
    let mut entries: Vec<Entry> = WalkBuilder::new(dir)
        .max_depth(Some(1))
        .hidden(false)
        .require_git(false)
        .parents(true)
        .filter_entry(|e| e.file_name() != ".git")
        .build()
        .filter_map(Result::ok)
        .filter(|e| e.depth() == 1)
        .map(|e| Entry {
            name: e.file_name().to_string_lossy().into_owned(),
            path: e.path().to_string_lossy().into_owned(),
            is_dir: e.file_type().is_some_and(|t| t.is_dir()),
        })
        .collect();
    entries.sort_by(compare);
    Ok(entries)
}

fn compare(a: &Entry, b: &Entry) -> Ordering {
    b.is_dir
        .cmp(&a.is_dir)
        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        .then_with(|| a.name.cmp(&b.name))
}

/// Canonicalizes `path` and checks it lies inside `root`.
pub fn resolve_within(root: &Path, path: &Path) -> std::io::Result<PathBuf> {
    // dunce: Windows' std canonicalize returns `\\?\C:\…` paths, which other
    // paths (watcher events, user input) never match.
    let resolved = dunce::canonicalize(path)?;
    if resolved.starts_with(root) {
        Ok(resolved)
    } else {
        Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "path outside opened folder"))
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextFile {
    pub text: String,
    pub size: u64,
    pub truncated: bool,
    pub binary: bool,
    /// Identifies this version on disk; `write_text` refuses to overwrite a
    /// file whose token has changed since.
    pub token: String,
}

/// Files up to this size get a content hash in their token; larger ones (only
/// ever shown truncated, never edited) use mtime and size alone.
const HASH_LIMIT: u64 = 8 * 1024 * 1024;

/// Modification time (ns), size and, for files up to [`HASH_LIMIT`], a hash of
/// the whole contents. Timestamps alone aren't enough: on coarse-grained
/// filesystems a same-size rewrite within one tick keeps the mtime, and an
/// agent's edit would be overwritten. `contents` must be the whole file when
/// it is within the limit, so reads and writes produce the same token.
fn version_token(meta: &std::fs::Metadata, contents: Option<&[u8]>) -> String {
    use std::hash::{Hash, Hasher};
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    match contents {
        Some(bytes) if meta.len() <= HASH_LIMIT => {
            let mut h = std::hash::DefaultHasher::new();
            bytes.hash(&mut h);
            format!("{mtime}-{}-{:016x}", meta.len(), h.finish())
        }
        _ => format!("{mtime}-{}", meta.len()),
    }
}

/// The current token of the file at `path`, reading it if it is small enough.
fn token_on_disk(path: &Path, meta: &std::fs::Metadata) -> std::io::Result<String> {
    if meta.len() <= HASH_LIMIT {
        Ok(version_token(meta, Some(&std::fs::read(path)?)))
    } else {
        Ok(version_token(meta, None))
    }
}

/// Reads at most `max_bytes` of `path` as text. Files with a NUL byte in the
/// first 8 KB are reported as binary with no text.
pub fn read_text(path: &Path, max_bytes: usize) -> std::io::Result<TextFile> {
    let file = std::fs::File::open(path)?;
    let meta = file.metadata()?;
    let size = meta.len();
    let mut buf = Vec::with_capacity(max_bytes.min(size as usize));
    file.take(max_bytes as u64).read_to_end(&mut buf)?;
    let binary = buf[..buf.len().min(8192)].contains(&0);
    Ok(TextFile {
        text: if binary { String::new() } else { String::from_utf8_lossy(&buf).into_owned() },
        size,
        truncated: size > buf.len() as u64,
        binary,
        // A capped read still has to hash the whole file to match writes.
        token: if size <= buf.len() as u64 { version_token(&meta, Some(&buf)) } else { token_on_disk(path, &meta)? },
    })
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", tag = "status")]
pub enum WriteResult {
    Saved { token: String },
    /// The file changed (or vanished) since `expected` was read; nothing written.
    Conflict,
}

/// Replaces `path` with `contents` atomically (temp file in the same folder,
/// then rename), keeping its permissions. With `expected`, refuses unless the
/// file on disk still has that token. `path` must already be confined to the
/// open folder (see [`resolve_writable`]).
pub fn write_text(path: &Path, contents: &str, expected: Option<&str>) -> std::io::Result<WriteResult> {
    let current = match std::fs::metadata(path) {
        Ok(m) => Some(m),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    if let Some(expected) = expected {
        let on_disk = match &current {
            Some(m) => Some(token_on_disk(path, m)?),
            None => None,
        };
        if on_disk.as_deref() != Some(expected) {
            return Ok(WriteResult::Conflict);
        }
    }
    let dir = path.parent().ok_or_else(|| std::io::Error::other("no parent folder"))?;
    let name = path.file_name().ok_or_else(|| std::io::Error::other("no file name"))?.to_string_lossy();
    let (tmp, mut file) = create_temp(dir, &name)?;
    let written = (|| {
        use std::io::Write;
        file.write_all(contents.as_bytes())?;
        if let Some(m) = &current {
            file.set_permissions(m.permissions())?;
        }
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(WriteResult::Saved { token: version_token(&std::fs::metadata(path)?, Some(contents.as_bytes())) })
}

/// A new hidden file next to the target, named so it can't collide.
fn create_temp(dir: &Path, name: &str) -> std::io::Result<(PathBuf, std::fs::File)> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static SEQ: AtomicU32 = AtomicU32::new(0);
    loop {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!(".{name}.orangery-{}-{n}.tmp", std::process::id()));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(f) => return Ok((tmp, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

/// Resolves a file to write: an existing one must canonicalize inside `root`;
/// a missing one (deleted since it was opened) must have its folder inside.
pub fn resolve_writable(root: &Path, path: &Path) -> std::io::Result<PathBuf> {
    // Windows collapses `..` before checking existence (`missing/..` "exists"
    // as its parent), so refuse it outright: a file to write never needs it.
    if path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "path contains .."));
    }
    if path.exists() {
        return resolve_within(root, path);
    }
    let name = path.file_name().ok_or_else(|| std::io::Error::other("no file name"))?;
    let dir = resolve_within(root, path.parent().unwrap_or(Path::new("")))?;
    Ok(dir.join(name))
}

/// Creates an empty file at `path` (and any missing folders on the way), if
/// it lies inside `root`. Never replaces anything: an existing file or folder
/// there is an error. Returns the new file's canonical path.
pub fn create_file(root: &Path, path: &Path) -> std::io::Result<PathBuf> {
    use std::io::{Error, ErrorKind};
    if !path.is_absolute() || path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return Err(Error::new(ErrorKind::PermissionDenied, "path must be absolute, without .."));
    }
    let name = path.file_name().ok_or_else(|| Error::new(ErrorKind::InvalidInput, "no file name"))?;
    // The deepest folder that exists must be inside the root (after following
    // symlinks), so new folders can't be created outside it either.
    let parent = path.parent().unwrap_or(path);
    let existing = parent.ancestors().find(|a| a.exists()).unwrap_or(parent);
    resolve_within(root, existing)?;
    std::fs::create_dir_all(parent)?;
    let dir = resolve_within(root, parent)?;
    let file = dir.join(name);
    std::fs::OpenOptions::new().write(true).create_new(true).open(&file)?;
    Ok(file)
}

pub type Watcher = Debouncer<RecommendedWatcher, NoCache>;

/// How long changes are coalesced before the UI hears about them.
pub const WATCH_DEBOUNCE: Duration = Duration::from_millis(75);

/// Watches `root` recursively and calls `on_change` with the changed paths,
/// skipping `.git` internals and anything git would ignore, so the watcher
/// agrees with the tree. `on_git` hears about commits, staging and checkouts
/// (the root repo's index, HEAD and refs), which change `git status` without
/// touching the work tree.
pub fn watch(
    root: &Path,
    on_change: impl Fn(Vec<String>) + Send + 'static,
    on_git: impl Fn() + Send + 'static,
) -> anyhow::Result<Watcher> {
    let mut ignores = IgnoreStack::new(root);
    let git_dir = root.join(".git");
    // No file-ID cache: on macOS and Windows the default one walks and stats
    // the whole folder (node_modules, target/ and all) when watching starts,
    // and every new folder later. It only pairs up renames, and both paths of
    // a rename reach us without it.
    let config = Config::default().with_timeout(WATCH_DEBOUNCE);
    let mut debouncer = new_debouncer_opt(config, move |res: DebounceEventResult| {
        let Ok(events) = res else { return };
        let changed: Vec<&PathBuf> = events.iter().flat_map(|e| e.paths.iter()).collect();
        if changed.iter().any(|p| is_git_state(&git_dir, p)) {
            on_git();
        }
        for p in &changed {
            if p.file_name().is_some_and(|n| n == ".gitignore") {
                ignores.invalidate(p.parent().unwrap_or(p));
            }
        }
        let paths: BTreeSet<String> = changed
            .into_iter()
            .filter(|p| ignores.is_relevant(p))
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        if !paths.is_empty() {
            on_change(paths.into_iter().collect());
        }
    }, NoCache)?;
    debouncer.watch(root, RecursiveMode::Recursive)?;
    Ok(debouncer)
}

fn is_git_state(git_dir: &Path, path: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(git_dir) else { return false };
    if path.extension().is_some_and(|e| e == "lock") {
        return false;
    }
    rel == Path::new("index") || rel == Path::new("HEAD") || rel == Path::new("packed-refs") || rel.starts_with("refs")
}

/// Git's ignore rules for paths under `root`: the global excludes file,
/// `.git/info/exclude`, and every `.gitignore` from the root down to the path's
/// folder, with deeper files taking precedence. Parsed files are cached until
/// they change.
pub struct IgnoreStack {
    root: PathBuf,
    global: Gitignore,
    exclude: Gitignore,
    dirs: HashMap<PathBuf, Gitignore>,
}

impl IgnoreStack {
    pub fn new(root: &Path) -> Self {
        let (global, _) = Gitignore::global();
        let (exclude, _) = Gitignore::new(root.join(".git/info/exclude"));
        Self { root: root.to_path_buf(), global, exclude, dirs: HashMap::new() }
    }

    pub fn invalidate(&mut self, dir: &Path) {
        self.dirs.remove(dir);
    }

    pub fn is_relevant(&mut self, path: &Path) -> bool {
        let Ok(rel) = path.strip_prefix(&self.root) else { return false };
        if rel.as_os_str().is_empty() || rel.components().any(|c| c.as_os_str() == ".git") {
            return false;
        }
        // A deleted path no longer exists, so it is matched as a file.
        let is_dir = path.is_dir();
        let mut ignored = false;
        // These two aren't rooted at `root`, so they match on the relative path.
        for m in [&self.global, &self.exclude] {
            let r = m.matched_path_or_any_parents(rel, is_dir);
            if !r.is_none() {
                ignored = r.is_ignore();
            }
        }
        // Walk root → parent folder; a deeper match overrides a shallower one.
        let mut dir = self.root.clone();
        let parent_rel = rel.parent().unwrap_or(Path::new(""));
        for part in std::iter::once(None).chain(parent_rel.components().map(Some)) {
            if let Some(c) = part {
                dir.push(c);
            }
            let gi = self
                .dirs
                .entry(dir.clone())
                .or_insert_with(|| Gitignore::new(dir.join(".gitignore")).0);
            let r = gi.matched_path_or_any_parents(path, is_dir);
            if !r.is_none() {
                ignored = r.is_ignore();
            }
        }
        !ignored
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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
    fn recognizes_git_state_files() {
        let git = Path::new("/r/.git");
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
        let mut v = vec![e("b", false), e("a", false), e("A", false), e("z", true), e("B", true)];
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
}
