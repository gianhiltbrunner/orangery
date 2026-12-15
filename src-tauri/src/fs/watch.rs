//! The debounced watcher on the open folder, filtered by git's ignore rules.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ignore::gitignore::Gitignore;
use notify_debouncer_full::notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{Config, DebounceEventResult, Debouncer, NoCache, new_debouncer_opt};

pub type Watcher = Debouncer<RecommendedWatcher, NoCache>;

/// How long changes are coalesced before the UI hears about them.
pub const WATCH_DEBOUNCE: Duration = Duration::from_millis(75);

/// Watches `root` recursively and calls `on_change` with the changed paths,
/// skipping `.git` internals and anything git would ignore, so the watcher
/// agrees with the tree. `on_git` hears about commits, staging and checkouts
/// (the repository's index, HEAD and refs), which change `git status` without
/// touching the work tree. Those live outside `root` for a linked work tree
/// or a subfolder of a repository; their folders are watched too.
///
/// When events were lost (a watcher error, or the OS asking for a rescan)
/// `on_change` gets `root` itself, meaning "refresh everything", and
/// `on_git` is called as well.
pub fn watch(
    root: &Path,
    on_change: impl Fn(Vec<String>) + Send + 'static,
    on_git: impl Fn() + Send + 'static,
) -> anyhow::Result<Watcher> {
    let state = crate::git::state_dirs(root);
    // `.git` under the root always counts: a repository may be made later.
    let mut git_dirs = vec![root.join(".git")];
    if let Some((own, common)) = &state {
        git_dirs.push(own.clone());
        git_dirs.push(common.clone());
    }
    git_dirs.dedup();
    let mut handler = Handler { root: root.to_string_lossy().into_owned(), git_dirs, ignores: IgnoreStack::new(root) };
    // No file-ID cache: on macOS and Windows the default one walks and stats
    // the whole folder (node_modules, target/ and all) when watching starts,
    // and every new folder later. It only pairs up renames, and both paths of
    // a rename reach us without it.
    let config = Config::default().with_timeout(WATCH_DEBOUNCE);
    let mut debouncer = new_debouncer_opt(
        config,
        move |res: DebounceEventResult| {
            // A bug in here must not take the app down; it costs these events only.
            let handled =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handler.handle(res, &on_change, &on_git)));
            if handled.is_err() {
                eprintln!("orangery: the file watcher's handler failed; these changes were dropped");
            }
        },
        NoCache,
    )?;
    debouncer.watch(root, RecursiveMode::Recursive)?;
    // Git state outside the folder: just the files git changes (HEAD, index,
    // packed-refs, in the folder itself) and the refs.
    if let Some((own, common)) = state {
        for dir in [own, common] {
            if dir.starts_with(root) {
                continue;
            }
            if let Err(e) = debouncer.watch(&dir, RecursiveMode::NonRecursive) {
                eprintln!("orangery: can't watch {}: {e}", dir.display());
            }
            let refs = dir.join("refs");
            if refs.is_dir()
                && let Err(e) = debouncer.watch(&refs, RecursiveMode::Recursive)
            {
                eprintln!("orangery: can't watch {}: {e}", refs.display());
            }
        }
    }
    Ok(debouncer)
}

/// Turns the debouncer's batches into `on_change` and `on_git` calls.
struct Handler {
    /// The root as reported to `on_change` ("refresh everything").
    root: String,
    git_dirs: Vec<PathBuf>,
    ignores: IgnoreStack,
}

impl Handler {
    fn handle(&mut self, res: DebounceEventResult, on_change: &dyn Fn(Vec<String>), on_git: &dyn Fn()) {
        let events = match res {
            Ok(events) => events,
            Err(errors) => {
                for e in &errors {
                    eprintln!("orangery: watching {}: {e}; refreshing everything", self.root);
                }
                on_git();
                on_change(vec![self.root.clone()]);
                return;
            }
        };
        let changed: Vec<&PathBuf> = events.iter().flat_map(|e| e.paths.iter()).collect();
        let rescan = events.iter().any(|e| e.need_rescan());
        if rescan || changed.iter().any(|p| is_git_state(&self.git_dirs, p)) {
            on_git();
        }
        for p in &changed {
            if p.file_name().is_some_and(|n| n == ".gitignore") {
                self.ignores.invalidate(p.parent().unwrap_or(p));
            }
        }
        let mut paths: BTreeSet<String> = changed
            .into_iter()
            .filter(|p| self.ignores.is_relevant(p))
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        if rescan {
            eprintln!("orangery: watching {}: events were lost; refreshing everything", self.root);
            paths.insert(self.root.clone());
        }
        if !paths.is_empty() {
            on_change(paths.into_iter().collect());
        }
    }
}

/// Whether `path` is git state (index, HEAD, refs) in one of `git_dirs`.
fn is_git_state(git_dirs: &[PathBuf], path: &Path) -> bool {
    if path.extension().is_some_and(|e| e == "lock") {
        return false;
    }
    git_dirs.iter().any(|dir| {
        path.strip_prefix(dir).is_ok_and(|rel| {
            rel == Path::new("index")
                || rel == Path::new("HEAD")
                || rel == Path::new("packed-refs")
                || rel.starts_with("refs")
        })
    })
}

/// Most folders [`IgnoreStack`] remembers before it starts over.
const IGNORE_CACHE_MAX: usize = 10_000;

/// Git's ignore rules for paths under `root`: the global excludes file,
/// `info/exclude` in the repository's shared git dir, and every `.gitignore` from the root down to the path's
/// folder, with deeper files taking precedence. A path inside an ignored
/// folder is ignored, whatever deeper rules say (git doesn't look inside
/// it). Parsed files and each folder's verdict are cached until a
/// `.gitignore` changes.
pub struct IgnoreStack {
    root: PathBuf,
    /// `root` relative to its work tree's top (empty unless a subfolder of a
    /// repository is open): the global and exclude rules are rooted there.
    top_rel: PathBuf,
    global: Gitignore,
    exclude: Gitignore,
    /// Parsed `.gitignore` by folder (empty where there is none).
    files: HashMap<PathBuf, Gitignore>,
    /// Whether a folder (relative to root) is ignored, its parents being not.
    dirs: HashMap<PathBuf, bool>,
}

impl IgnoreStack {
    pub fn new(root: &Path) -> Self {
        let (global, _) = Gitignore::global();
        // A linked work tree's `.git` is a file, and a subfolder has none: the
        // exclude file is in the shared git dir (git runs nothing for this).
        let repo = crate::git::repo_paths(root);
        let exclude_file = match &repo {
            Some(p) => p.common.join("info/exclude"),
            None => root.join(".git/info/exclude"),
        };
        let (exclude, _) = Gitignore::new(exclude_file);
        let top_rel =
            repo.and_then(|p| root.strip_prefix(&p.top_canonical).ok().map(Path::to_path_buf)).unwrap_or_default();
        Self { root: root.to_path_buf(), top_rel, global, exclude, files: HashMap::new(), dirs: HashMap::new() }
    }

    /// The `.gitignore` in `dir` changed.
    pub fn invalidate(&mut self, dir: &Path) {
        self.files.remove(dir);
        // Any folder's verdict may depend on it.
        self.dirs.clear();
    }

    pub fn is_relevant(&mut self, path: &Path) -> bool {
        let Ok(rel) = path.strip_prefix(&self.root) else { return false };
        if rel.as_os_str().is_empty() || rel.components().any(|c| c.as_os_str() == ".git") {
            return false;
        }
        if self.files.len() > IGNORE_CACHE_MAX || self.dirs.len() > IGNORE_CACHE_MAX {
            self.files.clear();
            self.dirs.clear();
        }
        // The folders above it, root down; stop at the first ignored one.
        let mut dir = PathBuf::new();
        for c in rel.parent().unwrap_or(Path::new("")).components() {
            dir.push(c);
            let ignored = match self.dirs.get(&dir) {
                Some(&v) => v,
                None => {
                    let v = self.ignored_here(&dir, true);
                    self.dirs.insert(dir.clone(), v);
                    v
                }
            };
            if ignored {
                return false;
            }
        }
        // A deleted path no longer exists, so it is matched as a file.
        !self.ignored_here(rel, path.is_dir())
    }

    /// Whether the rules ignore `rel` itself (not looking at its parents).
    fn ignored_here(&mut self, rel: &Path, is_dir: bool) -> bool {
        let mut ignored = false;
        // These two aren't rooted at `root`, so they match on the path
        // relative to the work tree's top.
        let from_top = self.top_rel.join(rel);
        for m in [&self.global, &self.exclude] {
            let r = m.matched(&from_top, is_dir);
            if !r.is_none() {
                ignored = r.is_ignore();
            }
        }
        // Walk root → parent folder; a deeper match overrides a shallower one.
        let path = self.root.join(rel);
        let mut dir = self.root.clone();
        let parent_rel = rel.parent().unwrap_or(Path::new(""));
        for part in std::iter::once(None).chain(parent_rel.components().map(Some)) {
            if let Some(c) = part {
                dir.push(c);
            }
            let gi = self.files.entry(dir.clone()).or_insert_with(|| Gitignore::new(dir.join(".gitignore")).0);
            let r = gi.matched(&path, is_dir);
            if !r.is_none() {
                ignored = r.is_ignore();
            }
        }
        ignored
    }
}

#[cfg(test)]
mod tests;
