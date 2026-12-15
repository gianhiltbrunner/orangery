//! Uncommitted changes in the opened folder: `git status` for the tree and a
//! line diff (HEAD → working tree) for the preview. Git runs with argv arrays
//! and never takes optional locks, so it doesn't fight agents running git.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Mutex;

use serde::Serialize;

mod diff;
mod shadow;

pub use diff::{FileDiff, file_diff};
use shadow::git_status;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Modified,
    Added,
    Deleted,
    Untracked,
    Renamed,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub path: String,
    pub status: Status,
    /// Where a renamed file came from.
    pub old_path: Option<String>,
}

fn git(dir: &Path, args: &[&str]) -> std::io::Result<Output> {
    git_env(dir, args, &[])
}

fn git_env(dir: &Path, args: &[&str], env: &[(&str, &Path)]) -> std::io::Result<Output> {
    Command::new("git")
        // A repository's config can name programs for git to run. The folder
        // may be shared with a sandboxed agent, which can write its `.git`:
        // Orangery's own git calls must never run them. Only `status` reads
        // the index in a way that runs any (see [`git_status`]); this is a
        // second line of defence for the rest.
        .args(["-c", "core.fsmonitor=false"])
        .args(args)
        .current_dir(dir)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("LC_ALL", "C")
        .envs(env.iter().map(|(k, v)| (*k, *v)))
        .output()
}

/// Where a folder's repository keeps its parts (absolute paths, as git
/// prints them).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoPaths {
    /// This work tree's own git dir (`.git`, or `.git/worktrees/<name>` for a
    /// linked work tree): its HEAD and index.
    pub git_dir: PathBuf,
    /// The shared part: config, refs, objects.
    pub common: PathBuf,
    /// The work tree's top folder.
    pub top: PathBuf,
    /// `top`, canonicalized (how the file tree spells paths).
    pub top_canonical: PathBuf,
}

/// Most cached entries before a cache starts over (roots, work trees).
const CACHE_MAX: usize = 64;

/// [`RepoPaths`] by folder, until [`invalidate`]d. Folders outside git
/// aren't cached, so a `git init` shows up at once.
static PATHS: std::sync::LazyLock<Mutex<HashMap<PathBuf, RepoPaths>>> = std::sync::LazyLock::new(Default::default);

/// The repository `dir` is in, or `None` if it isn't in a work tree (or git
/// isn't installed). Cached; `git rev-parse` runs nothing a repository names.
pub fn repo_paths(dir: &Path) -> Option<RepoPaths> {
    if let Some(p) = PATHS.lock().unwrap().get(dir).filter(|p| p.git_dir.is_dir() && p.common.is_dir()) {
        return Some(p.clone());
    }
    let out =
        git(dir, &["rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir", "--show-toplevel"]).ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    let mut lines = text.lines().map(PathBuf::from);
    let (Some(git_dir), Some(common), Some(top)) = (lines.next(), lines.next(), lines.next()) else { return None };
    let top_canonical = dunce::canonicalize(&top).ok()?;
    let paths = RepoPaths { git_dir, common, top, top_canonical };
    let mut cache = PATHS.lock().unwrap();
    if cache.len() >= CACHE_MAX {
        cache.clear();
    }
    cache.insert(dir.to_path_buf(), paths.clone());
    Some(paths)
}

/// Forgets what is cached about the repository of `root` (and of the folders
/// in it), e.g. after git state changed under it. The next status asks
/// git again.
pub fn invalidate(root: &Path) {
    PATHS.lock().unwrap().retain(|dir, p| {
        !dir.starts_with(root) && !p.top_canonical.starts_with(root) && !root.starts_with(&p.top_canonical)
    });
}

/// Drops every cache and the temporary shadow folders (quitting).
pub fn clear_cache() {
    PATHS.lock().unwrap().clear();
    shadow::clear();
}
/// The repository's top folder (canonical), or `None` if `dir` isn't in a
/// work tree (or git isn't installed).
fn toplevel(dir: &Path) -> Option<PathBuf> {
    repo_paths(dir).map(|p| p.top_canonical)
}

/// The git dirs whose changes mean a new `git status` for `root`: its work
/// tree's own git dir and the shared one (the same folder outside linked
/// work trees), canonicalized. `None` outside git.
pub fn state_dirs(root: &Path) -> Option<(PathBuf, PathBuf)> {
    let p = repo_paths(root)?;
    Some((dunce::canonicalize(&p.git_dir).ok()?, dunce::canonicalize(&p.common).ok()?))
}

/// `rel` with forward slashes, as git wants it in `HEAD:<path>`.
fn git_path(rel: &Path) -> String {
    rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// Parses `git status --porcelain=v1 -z` output. Paths stay relative to the
/// repository top; a rename's entry is followed by its source path.
pub fn parse_porcelain(out: &[u8]) -> Vec<(String, Status, Option<String>)> {
    let mut fields = out.split(|&b| b == 0).filter(|f| !f.is_empty());
    let mut changes = Vec::new();
    while let Some(f) = fields.next() {
        if f.len() < 4 {
            continue;
        }
        let (x, y) = (f[0], f[1]);
        let path = String::from_utf8_lossy(&f[3..]).into_owned();
        let renamed = x == b'R' || y == b'R';
        let copied = x == b'C' || y == b'C';
        // Renames and copies are followed by their source path.
        let source =
            if renamed || copied { fields.next().map(|o| String::from_utf8_lossy(o).into_owned()) } else { None };
        let status = if x == b'?' {
            Status::Untracked
        } else if renamed {
            Status::Renamed
        } else if x == b'A' && y == b'D' {
            // Added to the index, then deleted: nothing to show against HEAD.
            continue;
        } else if x == b'D' || y == b'D' {
            Status::Deleted
        } else if x == b'A' || copied {
            Status::Added
        } else {
            Status::Modified
        };
        let old = if renamed { source } else { None };
        changes.push((path, status, old));
    }
    changes
}

/// Absolute path for `rel` as git prints it (forward slashes), with the
/// platform's separators so it matches the file tree's paths on Windows.
fn from_git(top: &Path, rel: &str) -> String {
    rel.split('/').fold(top.to_path_buf(), |p, c| p.join(c)).to_string_lossy().into_owned()
}

/// Changed files under `root` (absolute paths, sorted). Empty, not an error,
/// for folders outside git.
pub fn status(root: &Path) -> anyhow::Result<Vec<Change>> {
    let Some(top) = toplevel(root) else { return Ok(vec![]) };
    let out = git_status(
        root,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all", "--ignore-submodules=all", "--", "."],
    )?;
    if !out.status.success() {
        anyhow::bail!("git status failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let abs = |rel: &str| from_git(&top, rel);
    let mut changes: Vec<Change> = parse_porcelain(&out.stdout)
        .into_iter()
        .map(|(path, status, old)| Change { path: abs(&path), status, old_path: old.as_deref().map(abs) })
        .collect();
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(changes)
}

/// Checks `path` lies inside `root` without requiring it to exist (a deleted
/// file still has a diff). Existing paths are canonicalized; missing ones must
/// be absolute with no `..`.
pub fn resolve_within(root: &Path, path: &Path) -> std::io::Result<PathBuf> {
    if path.exists() {
        return crate::fs::resolve_within(root, path);
    }
    let plain = path.is_absolute() && path.components().all(|c| !matches!(c, Component::ParentDir));
    // Rebuilding from components drops `.` and doubled separators, so the
    // path matches the tree's and git's spelling of it.
    let normal: PathBuf = path.components().filter(|c| !matches!(c, Component::CurDir)).collect();
    if plain && normal.starts_with(root) {
        Ok(normal)
    } else {
        Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "path outside opened folder"))
    }
}

/// The repository's other work trees (`git worktree add`, which agents use
/// for parallel work), as canonical paths. They usually sit next to `root`,
/// not inside it. A work tree that contains `root` is left out: opening a
/// subfolder shouldn't widen access to the whole checkout.
pub fn worktrees(root: &Path) -> Vec<PathBuf> {
    list_worktrees(root).into_iter().map(|w| w.path).filter(|p| !root.starts_with(p) && !p.starts_with(root)).collect()
}

/// A work tree of the open folder's repository, for the worktree switcher.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Worktree {
    /// Canonical path.
    pub path: PathBuf,
    /// Checked-out branch (without `refs/heads/`); `None` when detached.
    pub branch: Option<String>,
    /// The repository's main work tree (the one with the `.git` folder).
    pub main: bool,
}

/// Every existing work tree of `dir`'s repository, main first (git's order).
/// Empty outside git.
pub fn list_worktrees(dir: &Path) -> Vec<Worktree> {
    let Ok(out) = git(dir, &["worktree", "list", "--porcelain"]) else { return vec![] };
    if !out.status.success() {
        return vec![];
    }
    parse_worktrees(&String::from_utf8_lossy(&out.stdout))
        .into_iter()
        .filter_map(|w| Some(Worktree { path: dunce::canonicalize(&w.path).ok().filter(|p| p.is_dir())?, ..w }))
        .collect()
}

/// Work trees from `git worktree list --porcelain`, without bare repos. Git
/// lists the main work tree first (a bare repository has none).
fn parse_worktrees(out: &str) -> Vec<Worktree> {
    out.split("\n\n")
        .enumerate()
        .filter(|(_, rec)| !rec.lines().any(|l| l == "bare"))
        .filter_map(|(i, rec)| {
            let path = rec.lines().find_map(|l| l.strip_prefix("worktree "))?;
            let branch = rec
                .lines()
                .find_map(|l| l.strip_prefix("branch "))
                .map(|b| b.strip_prefix("refs/heads/").unwrap_or(b).to_owned());
            Some(Worktree { path: PathBuf::from(path), branch, main: i == 0 })
        })
        .collect()
}

/// Runs `check(root, path)`; if `path` is outside `root`, tries the
/// repository's other work trees instead. Returns the folder that matched.
/// Git only runs for paths outside `root`.
pub fn within_repo<T>(
    root: &Path,
    path: &Path,
    check: impl Fn(&Path, &Path) -> std::io::Result<T>,
) -> std::io::Result<(PathBuf, T)> {
    match check(root, path) {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            worktrees(root).into_iter().find_map(|wt| check(&wt, path).ok().map(|v| (wt, v))).ok_or(e)
        }
        r => r.map(|v| (root.to_path_buf(), v)),
    }
}

/// Fixtures for tests in other modules that need a repository with a work tree.
#[cfg(test)]
pub(crate) mod testing {
    use std::path::{Path, PathBuf};

    /// Runs git in `dir` with a throwaway identity, failing the test on error.
    pub fn git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    /// `<tmp>/repo` (one commit with `a.txt`), a work tree `<tmp>/repo-wt`,
    /// and a plain folder `<tmp>/other` with `secret.txt`.
    pub fn repo_and_worktree() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(tmp.path()).unwrap();
        let (root, wt, other) = (base.join("repo"), base.join("repo-wt"), base.join("other"));
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&other).unwrap();
        std::fs::write(root.join("a.txt"), "main").unwrap();
        std::fs::write(other.join("secret.txt"), "no").unwrap();
        git(&root, &["init", "-q"]);
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "init"]);
        git(&root, &["worktree", "add", "-q", "-b", "wt", wt.to_str().unwrap()]);
        (tmp, root, wt, other)
    }
}

#[cfg(test)]
mod tests;
