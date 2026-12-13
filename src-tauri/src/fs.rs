//! Directory listing for the lazy file tree, capped text reads for the
//! preview, and a debounced watcher on the opened folder.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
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
/// skipping `.git` internals and anything git would ignore, so the watcher
/// agrees with the tree.
pub fn watch(root: &Path, on_change: impl Fn(Vec<String>) + Send + 'static) -> anyhow::Result<Watcher> {
    let mut ignores = IgnoreStack::new(root);
    let mut debouncer = new_debouncer(WATCH_DEBOUNCE, None, move |res: DebounceEventResult| {
        let Ok(events) = res else { return };
        let changed: Vec<&PathBuf> = events.iter().flat_map(|e| e.paths.iter()).collect();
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
    })?;
    debouncer.watch(root, RecursiveMode::Recursive)?;
    Ok(debouncer)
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
