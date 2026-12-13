//! Directory listing for the lazy file tree, capped text reads for the
//! preview, and a debounced watcher on the opened folder.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ignore::gitignore::Gitignore;
use ignore::WalkBuilder;
use notify_debouncer_full::notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{new_debouncer, DebounceEventResult, Debouncer, RecommendedCache};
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
    let resolved = path.canonicalize()?;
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
}

/// Reads at most `max_bytes` of `path` as text. Files with a NUL byte in the
/// first 8 KB are reported as binary with no text.
pub fn read_text(path: &Path, max_bytes: usize) -> std::io::Result<TextFile> {
    let file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let mut buf = Vec::with_capacity(max_bytes.min(size as usize));
    file.take(max_bytes as u64).read_to_end(&mut buf)?;
    let binary = buf[..buf.len().min(8192)].contains(&0);
    Ok(TextFile {
        text: if binary { String::new() } else { String::from_utf8_lossy(&buf).into_owned() },
        size,
        truncated: size > buf.len() as u64,
        binary,
    })
}

pub type Watcher = Debouncer<RecommendedWatcher, RecommendedCache>;

/// How long changes are coalesced before the UI hears about them.
pub const WATCH_DEBOUNCE: Duration = Duration::from_millis(75);

/// Watches `root` recursively and calls `on_change` with the changed paths,
/// skipping `.git` internals and anything the root .gitignore excludes.
pub fn watch(root: &Path, on_change: impl Fn(Vec<String>) + Send + 'static) -> anyhow::Result<Watcher> {
    let root_buf = root.to_path_buf();
    let (ignore, _) = Gitignore::new(root.join(".gitignore"));
    let mut debouncer = new_debouncer(WATCH_DEBOUNCE, None, move |res: DebounceEventResult| {
        let Ok(events) = res else { return };
        let paths: BTreeSet<String> = events
            .iter()
            .flat_map(|e| e.paths.iter())
            .filter(|p| is_relevant(&root_buf, &ignore, p))
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        if !paths.is_empty() {
            on_change(paths.into_iter().collect());
        }
    })?;
    debouncer.watch(root, RecursiveMode::Recursive)?;
    Ok(debouncer)
}

fn is_relevant(root: &Path, ignore: &Gitignore, path: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(root) else { return false };
    if rel.components().any(|c| c.as_os_str() == ".git") {
        return false;
    }
    // A deleted path no longer exists, so it is matched as a file.
    !ignore.matched_path_or_any_parents(rel, path.is_dir()).is_ignore()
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
        let root = tmp.path().canonicalize().unwrap();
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
    fn filters_git_internals_and_ignored_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join(".gitignore"), "target/\n*.log\n").unwrap();
        let (gi, _) = Gitignore::new(root.join(".gitignore"));
        assert!(is_relevant(root, &gi, &root.join("src/main.rs")));
        assert!(!is_relevant(root, &gi, &root.join(".git/index")));
        assert!(!is_relevant(root, &gi, &root.join("target/debug/x")));
        assert!(!is_relevant(root, &gi, &root.join("app.log")));
        assert!(!is_relevant(root, &gi, Path::new("/elsewhere/file")));
    }

    #[test]
    fn watcher_reports_new_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let _w = watch(&root, move |paths| {
            let _ = tx.send(paths);
        })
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
}
