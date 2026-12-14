//! Uncommitted changes in the opened folder: `git status` for the tree and a
//! line diff (HEAD → working tree) for the preview. Git runs with argv arrays
//! and never takes optional locks, so it doesn't fight agents running git.

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use serde::Serialize;
use similar::{ChangeTag, TextDiff};

/// Lines of unchanged context around each hunk.
const CONTEXT: usize = 3;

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

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum LineKind {
    Context,
    Added,
    Removed,
}

#[derive(Debug, Serialize)]
pub struct Line {
    pub kind: LineKind,
    /// 1-based line numbers; `None` on the side the line doesn't exist.
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub text: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hunk {
    pub old_start: usize,
    pub old_lines: usize,
    pub new_start: usize,
    pub new_lines: usize,
    pub lines: Vec<Line>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDiff {
    /// `None` when the file has no uncommitted changes.
    pub status: Option<Status>,
    pub old_path: Option<String>,
    /// Either side is binary or over the size cap: no hunks, just the flag.
    pub binary: bool,
    pub too_large: bool,
    pub added: usize,
    pub removed: usize,
    pub hunks: Vec<Hunk>,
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

/// Config keys `git status` needs to read a repository correctly. None of
/// them names a program, and their values are checked before use.
const SAFE_CONFIG: &str = r"^(core\.(repositoryformatversion|ignorecase|precomposeunicode|filemode|symlinks|autocrlf|eol|safecrlf|checkstat|trustctime|quotepath|sparsecheckout|sparsecheckoutcone)|index\.(version|sparse|skiphash)|extensions\.(objectformat|compatobjectformat|refstorage))$";

/// `git status` that runs nothing the repository asks for. Refreshing the
/// index makes git run `core.fsmonitor` and the clean filters (`filter.*`,
/// picked by `.gitattributes` or `.git/info/attributes`) from the
/// repository's own config, and a sandboxed agent can write that config:
/// it would be code running on this computer. git can't be told to skip a
/// repository's config, so this points it (`GIT_COMMON_DIR`) at a temporary
/// copy of the shared part of `.git` with a config of only [`SAFE_CONFIG`]
/// and no `info/attributes` or hooks; objects, refs and the index are the
/// repository's own. No check-then-run gap: what git reads is ours.
fn git_status(dir: &Path, args: &[&str]) -> anyhow::Result<Output> {
    let out = git(dir, &["rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir", "--show-toplevel"])?;
    if !out.status.success() {
        anyhow::bail!("not in a git work tree: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let text = String::from_utf8(out.stdout)?;
    let mut lines = text.lines().map(PathBuf::from);
    let (Some(git_dir), Some(common), Some(top)) = (lines.next(), lines.next(), lines.next()) else {
        anyhow::bail!("unexpected git rev-parse output");
    };
    let shadow = tempfile::Builder::new().prefix("orangery-git-").tempdir()?;
    for entry in std::fs::read_dir(&common)? {
        let entry = entry?;
        let name = entry.file_name();
        // Not config (written below), not what can name programs or
        // attributes (hooks, info), not what git status doesn't read.
        if matches!(name.to_str(), Some("config" | "config.worktree" | "info" | "hooks" | "objects" | "logs" | "worktrees")) {
            continue;
        }
        link_or_copy(&entry.path(), &shadow.path().join(&name))?;
    }
    std::fs::create_dir(shadow.path().join("info"))?;
    let exclude = common.join("info").join("exclude");
    if exclude.is_file() {
        link_or_copy(&exclude, &shadow.path().join("info").join("exclude"))?;
    }
    std::fs::write(shadow.path().join("config"), safe_config(dir, &common.join("config"))?)?;
    let objects = common.join("objects");
    git_env(
        dir,
        args,
        &[
            ("GIT_DIR", &git_dir),
            ("GIT_COMMON_DIR", shadow.path()),
            ("GIT_OBJECT_DIRECTORY", &objects),
            ("GIT_WORK_TREE", &top),
        ],
    )
    .map_err(Into::into)
}

/// The repository's [`SAFE_CONFIG`] keys as a config file, plus `bare =
/// false`. Reading a config file with `--file` runs nothing.
fn safe_config(dir: &Path, file: &Path) -> anyhow::Result<String> {
    let mut sections: Vec<(String, Vec<(String, String)>)> = vec![("core".into(), vec![("bare".into(), "false".into())])];
    let file = file.to_string_lossy();
    let out = git(dir, &["config", "--file", &file, "--null", "--get-regexp", SAFE_CONFIG])?;
    // Exit 1: none of the keys is set.
    for item in out.stdout.split(|&b| b == 0).filter(|i| !i.is_empty()) {
        let item = String::from_utf8_lossy(item);
        let Some((key, value)) = item.split_once('\n') else { continue };
        let Some((section, name)) = key.split_once('.') else { continue };
        let plain = |s: &str| !s.is_empty() && s.len() <= 40 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b));
        if !plain(value) || !plain(name) || name == "bare" {
            continue;
        }
        match sections.iter_mut().find(|(s, _)| s == section) {
            Some((_, keys)) => keys.push((name.into(), value.into())),
            None => sections.push((section.into(), vec![(name.into(), value.into())])),
        }
    }
    Ok(sections
        .iter()
        .map(|(s, keys)| format!("[{s}]\n{}", keys.iter().map(|(k, v)| format!("\t{k} = {v}\n")).collect::<String>()))
        .collect())
}

/// A symlink to `from`, or where that's not allowed (Windows without
/// developer mode), a copy.
fn link_or_copy(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(from, to);
    #[cfg(windows)]
    let linked = if from.is_dir() {
        std::os::windows::fs::symlink_dir(from, to)
    } else {
        std::os::windows::fs::symlink_file(from, to)
    };
    #[cfg(not(any(unix, windows)))]
    let linked: std::io::Result<()> = Err(std::io::ErrorKind::Unsupported.into());
    match linked {
        Ok(()) => Ok(()),
        Err(_) => copy_all(from, to),
    }
}

/// Copies a file or folder; symlinks inside are left out.
fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(from)?;
    if meta.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            if !entry.file_type()?.is_symlink() {
                copy_all(&entry.path(), &to.join(entry.file_name()))?;
            }
        }
        Ok(())
    } else if meta.is_file() {
        std::fs::copy(from, to).map(drop)
    } else {
        Ok(())
    }
}

/// The repository's top folder, or `None` if `dir` isn't in a work tree
/// (or git isn't installed).
fn toplevel(dir: &Path) -> Option<PathBuf> {
    let out = git(dir, &["rev-parse", "--show-toplevel"]).ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8(out.stdout).ok()?;
    dunce::canonicalize(PathBuf::from(s.trim_end_matches(['\n', '\r']))).ok()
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
        let source = if renamed || copied {
            fields.next().map(|o| String::from_utf8_lossy(o).into_owned())
        } else {
            None
        };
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
    let out = git_status(root, &["status", "--porcelain=v1", "-z", "--untracked-files=all", "--", "."])?;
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
    list_worktrees(root)
        .into_iter()
        .map(|w| w.path)
        .filter(|p| !root.starts_with(p) && !p.starts_with(root))
        .collect()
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
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => worktrees(root)
            .into_iter()
            .find_map(|wt| check(&wt, path).ok().map(|v| (wt, v)))
            .ok_or(e),
        r => r.map(|v| (root.to_path_buf(), v)),
    }
}

enum Side {
    Text(String),
    Binary,
    TooLarge,
}

fn classify(bytes: Vec<u8>) -> Side {
    if bytes[..bytes.len().min(8192)].contains(&0) {
        Side::Binary
    } else {
        Side::Text(String::from_utf8_lossy(&bytes).into_owned())
    }
}

/// The file as committed in HEAD; empty if it isn't (new file, no commits).
fn head_side(top: &Path, rel: &str, max_bytes: u64) -> anyhow::Result<Side> {
    let spec = format!("HEAD:{rel}");
    let size = git(top, &["cat-file", "-s", &spec])?;
    if !size.status.success() {
        return Ok(Side::Text(String::new()));
    }
    let n: u64 = String::from_utf8_lossy(&size.stdout).trim().parse().unwrap_or(0);
    if n > max_bytes {
        return Ok(Side::TooLarge);
    }
    let blob = git(top, &["cat-file", "blob", &spec])?;
    if !blob.status.success() {
        anyhow::bail!("git cat-file failed: {}", String::from_utf8_lossy(&blob.stderr).trim());
    }
    Ok(classify(blob.stdout))
}

/// The working-tree file; empty if it was deleted.
fn work_side(path: &Path, max_bytes: u64) -> std::io::Result<Side> {
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Side::Text(String::new())),
        Err(e) => return Err(e),
    };
    if file.metadata()?.len() > max_bytes {
        return Ok(Side::TooLarge);
    }
    let mut buf = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > max_bytes {
        return Ok(Side::TooLarge);
    }
    Ok(classify(buf))
}

/// The uncommitted change to `rel` (relative to `top`), if any. Asks git about
/// just that path, which is much faster than a full `git status` in a big
/// repository. Entries that may be one side of a rename (added or deleted)
/// fall back to the full status, since rename detection needs both paths.
fn change_of(root: &Path, top: &Path, rel: &Path) -> anyhow::Result<Option<Change>> {
    // Like the full status (`-- .` from `root`): nothing outside `root`.
    if !top.join(rel).starts_with(root) {
        return Ok(None);
    }
    let spec = git_path(rel);
    let out = git_status(
        top,
        &["--literal-pathspecs", "status", "--porcelain=v1", "-z", "--untracked-files=all", "--", &spec],
    )?;
    if !out.status.success() {
        anyhow::bail!("git status failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let entry = out.stdout.split(|&b| b == 0).find(|f| f.len() > 3 && f[3..] == *spec.as_bytes());
    let Some(entry) = entry else { return Ok(None) };
    if entry[..2].iter().any(|c| b"ADRC".contains(c)) {
        let shown = top.join(rel).to_string_lossy().into_owned();
        return Ok(status(root)?.into_iter().find(|c| c.path == shown));
    }
    Ok(parse_porcelain(entry)
        .into_iter()
        .next()
        .map(|(path, status, _)| Change { path: from_git(top, &path), status, old_path: None }))
}

/// Line diff of `path` between HEAD and the working tree. Untracked files are
/// all added, deleted files all removed. `path` must already be confined to
/// `root` (see [`resolve_within`]).
pub fn file_diff(root: &Path, path: &Path, max_bytes: u64) -> anyhow::Result<FileDiff> {
    let Some(top) = toplevel(root) else { return Ok(FileDiff::default()) };
    let rel = path.strip_prefix(&top).map_err(|_| anyhow::anyhow!("path outside repository"))?;
    let Some(change) = change_of(root, &top, rel)? else { return Ok(FileDiff::default()) };

    let old_rel = match &change.old_path {
        Some(old) => git_path(Path::new(old).strip_prefix(&top).unwrap_or(Path::new(old))),
        None => git_path(rel),
    };
    let old = if change.status == Status::Untracked {
        Side::Text(String::new())
    } else {
        head_side(&top, &old_rel, max_bytes)?
    };
    let new = work_side(path, max_bytes)?;
    let mut diff = FileDiff { status: Some(change.status), old_path: change.old_path, ..Default::default() };
    match (old, new) {
        (Side::Text(a), Side::Text(b)) => {
            diff.hunks = hunks(&a, &b);
            for l in diff.hunks.iter().flat_map(|h| &h.lines) {
                match l.kind {
                    LineKind::Added => diff.added += 1,
                    LineKind::Removed => diff.removed += 1,
                    LineKind::Context => {}
                }
            }
        }
        (Side::TooLarge, _) | (_, Side::TooLarge) => diff.too_large = true,
        _ => diff.binary = true,
    }
    Ok(diff)
}

/// Unified-diff hunks with [`CONTEXT`] lines around each change.
pub fn hunks(old: &str, new: &str) -> Vec<Hunk> {
    // Pathological inputs fall back to a coarser diff rather than stall.
    let diff = TextDiff::configure().timeout(Duration::from_secs(1)).diff_lines(old, new);
    diff.grouped_ops(CONTEXT)
        .iter()
        .filter(|group| !group.is_empty())
        .map(|group| {
            let (first, last) = (&group[0], &group[group.len() - 1]);
            let old_range = first.old_range().start..last.old_range().end;
            let new_range = first.new_range().start..last.new_range().end;
            let lines = group
                .iter()
                .flat_map(|op| diff.iter_changes(op))
                .map(|c| Line {
                    kind: match c.tag() {
                        ChangeTag::Equal => LineKind::Context,
                        ChangeTag::Insert => LineKind::Added,
                        ChangeTag::Delete => LineKind::Removed,
                    },
                    old: c.old_index().map(|i| i + 1),
                    new: c.new_index().map(|i| i + 1),
                    text: c.value().trim_end_matches('\n').trim_end_matches('\r').to_owned(),
                })
                .collect();
            Hunk {
                // Like `diff -u`, an empty side starts at line 0.
                old_start: if old_range.is_empty() { old_range.start } else { old_range.start + 1 },
                old_lines: old_range.len(),
                new_start: if new_range.is_empty() { new_range.start } else { new_range.start + 1 },
                new_lines: new_range.len(),
                lines,
            }
        })
        .collect()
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
mod tests {
    use super::*;
    use std::fs;

    fn run(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    /// A repo with one commit holding `files`.
    fn repo(files: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        run(&root, &["init", "-q"]);
        for (name, text) in files {
            let p = root.join(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        run(&root, &["add", "-A"]);
        run(&root, &["commit", "-q", "-m", "init"]);
        (tmp, root)
    }

    fn statuses(root: &Path) -> Vec<(String, Status)> {
        status(root)
            .unwrap()
            .into_iter()
            // Forward slashes so expectations read the same on Windows.
            .map(|c| (Path::new(&c.path).strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"), c.status))
            .collect()
    }

    #[test]
    fn parses_porcelain_with_renames_and_spaces() {
        let out = b"R  d e.txt\0b c.txt\0 M sub/a.txt\0?? new file.txt\0D  gone.rs\0A  added.rs\0AD tmp.rs\0";
        assert_eq!(
            parse_porcelain(out),
            vec![
                ("d e.txt".into(), Status::Renamed, Some("b c.txt".into())),
                ("sub/a.txt".into(), Status::Modified, None),
                ("new file.txt".into(), Status::Untracked, None),
                ("gone.rs".into(), Status::Deleted, None),
                ("added.rs".into(), Status::Added, None),
            ]
        );
    }

    #[test]
    fn non_git_folder_has_no_changes() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a.txt"), "x").unwrap();
        assert!(status(tmp.path()).unwrap().is_empty());
        assert!(file_diff(tmp.path(), &tmp.path().join("a.txt"), 1024).unwrap().status.is_none());
    }

    #[test]
    fn normalises_missing_paths_inside_root() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        let weird = PathBuf::from(format!("{}/./src//gone.rs", root.display()));
        assert_eq!(resolve_within(&root, &weird).unwrap(), root.join("src").join("gone.rs"));
        assert!(resolve_within(&root, &root.join("../x.rs")).is_err());
        assert!(resolve_within(&root, Path::new("relative/gone.rs")).is_err());
    }

    #[test]
    fn reports_each_kind_of_change() {
        let (_tmp, root) = repo(&[("keep.txt", "k\n"), ("mod.txt", "a\n"), ("del.txt", "d\n"), ("old name.txt", "r\n")]);
        fs::write(root.join("mod.txt"), "b\n").unwrap();
        fs::remove_file(root.join("del.txt")).unwrap();
        fs::create_dir(root.join("new dir")).unwrap();
        fs::write(root.join("new dir/new file.txt"), "n\n").unwrap();
        fs::write(root.join("staged.txt"), "s\n").unwrap();
        run(&root, &["add", "staged.txt"]);
        run(&root, &["mv", "old name.txt", "new name.txt"]);

        assert_eq!(
            statuses(&root),
            vec![
                ("del.txt".into(), Status::Deleted),
                ("mod.txt".into(), Status::Modified),
                ("new dir/new file.txt".into(), Status::Untracked),
                ("new name.txt".into(), Status::Renamed),
                ("staged.txt".into(), Status::Added),
            ]
        );
        let renamed = status(&root).unwrap().into_iter().find(|c| c.status == Status::Renamed).unwrap();
        assert_eq!(renamed.old_path.unwrap(), root.join("old name.txt").to_string_lossy());
    }

    #[test]
    fn status_is_limited_to_a_subfolder() {
        let (_tmp, root) = repo(&[("a.txt", "a\n"), ("sub/b.txt", "b\n")]);
        fs::write(root.join("a.txt"), "A\n").unwrap();
        fs::write(root.join("sub/b.txt"), "B\n").unwrap();
        let sub = root.join("sub");
        let changes = status(&sub).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].path, sub.join("b.txt").to_string_lossy());
    }

    fn render(d: &FileDiff) -> Vec<String> {
        d.hunks
            .iter()
            .flat_map(|h| &h.lines)
            .map(|l| {
                let sign = match l.kind {
                    LineKind::Context => ' ',
                    LineKind::Added => '+',
                    LineKind::Removed => '-',
                };
                format!("{sign}{:?}/{:?} {}", l.old, l.new, l.text)
            })
            .collect()
    }

    #[test]
    fn diffs_modified_file_with_context_and_line_numbers() {
        let old: String = (1..=20).map(|i| format!("line {i}\n")).collect();
        let (_tmp, root) = repo(&[("f.txt", &old)]);
        fs::write(root.join("f.txt"), old.replace("line 10\n", "ten\nten and a half\n")).unwrap();
        let d = file_diff(&root, &root.join("f.txt"), 1024 * 1024).unwrap();
        assert_eq!(d.status, Some(Status::Modified));
        assert_eq!((d.added, d.removed, d.hunks.len()), (2, 1, 1));
        let h = &d.hunks[0];
        assert_eq!((h.old_start, h.old_lines, h.new_start, h.new_lines), (7, 7, 7, 8));
        assert_eq!(
            render(&d),
            [
                " Some(7)/Some(7) line 7",
                " Some(8)/Some(8) line 8",
                " Some(9)/Some(9) line 9",
                "-Some(10)/None line 10",
                "+None/Some(10) ten",
                "+None/Some(11) ten and a half",
                " Some(11)/Some(12) line 11",
                " Some(12)/Some(13) line 12",
                " Some(13)/Some(14) line 13",
            ]
        );
    }

    #[test]
    fn untracked_is_all_added_and_deleted_all_removed() {
        let (_tmp, root) = repo(&[("gone.txt", "a\nb\n")]);
        fs::remove_file(root.join("gone.txt")).unwrap();
        fs::write(root.join("new.txt"), "x\ny\nz").unwrap();

        let gone = root.join("gone.txt");
        assert!(resolve_within(&root, &gone).is_ok(), "deleted files can still be diffed");
        let d = file_diff(&root, &gone, 1024).unwrap();
        assert_eq!((d.status, d.added, d.removed), (Some(Status::Deleted), 0, 2));
        assert_eq!((d.hunks[0].old_start, d.hunks[0].new_start, d.hunks[0].new_lines), (1, 0, 0));

        let d = file_diff(&root, &root.join("new.txt"), 1024).unwrap();
        assert_eq!((d.status, d.added, d.removed), (Some(Status::Untracked), 3, 0));
        assert_eq!(d.hunks[0].lines[2].text, "z");
    }

    #[test]
    fn renamed_file_diffs_against_its_old_path() {
        let (_tmp, root) = repo(&[("a.txt", "one\ntwo\n")]);
        run(&root, &["mv", "a.txt", "b.txt"]);
        fs::write(root.join("b.txt"), "one\nTWO\n").unwrap();
        let d = file_diff(&root, &root.join("b.txt"), 1024).unwrap();
        assert_eq!((d.status, d.added, d.removed), (Some(Status::Renamed), 1, 1));
    }

    #[test]
    fn reports_binary_and_oversized_files_instead_of_diffing() {
        let (_tmp, root) = repo(&[("img.bin", "\0\x01"), ("big.txt", "small\n")]);
        fs::write(root.join("img.bin"), [0u8, 2, 3]).unwrap();
        fs::write(root.join("big.txt"), "x".repeat(4096)).unwrap();
        let bin = file_diff(&root, &root.join("img.bin"), 1024).unwrap();
        assert!(bin.binary && bin.hunks.is_empty());
        let big = file_diff(&root, &root.join("big.txt"), 1024).unwrap();
        assert!(big.too_large && big.hunks.is_empty());
    }

    #[test]
    fn unchanged_file_has_no_diff() {
        let (_tmp, root) = repo(&[("a.txt", "a\n")]);
        let d = file_diff(&root, &root.join("a.txt"), 1024).unwrap();
        assert!(d.status.is_none() && d.hunks.is_empty());
    }

    #[test]
    fn missing_paths_must_stay_inside_root() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        assert!(resolve_within(&root, &root.join("gone/file.txt")).is_ok());
        assert!(resolve_within(&root, &root.join("gone/../../x")).is_err());
        assert!(resolve_within(&root, Path::new("relative.txt")).is_err());
        assert!(resolve_within(&root, Path::new("/elsewhere/x")).is_err());
    }

    #[test]
    fn parses_copies_and_skips_malformed_fields() {
        let out = b"C  copy.txt\0orig.txt\0XY\0 M ok.txt\0MM both.txt\0 T link\0";
        assert_eq!(
            parse_porcelain(out),
            vec![
                ("copy.txt".into(), Status::Added, None),
                ("ok.txt".into(), Status::Modified, None),
                ("both.txt".into(), Status::Modified, None),
                ("link".into(), Status::Modified, None),
            ]
        );
        assert!(parse_porcelain(b"").is_empty());
        // A rename whose source is missing (truncated output) still parses.
        assert_eq!(parse_porcelain(b"R  new.txt\0"), vec![("new.txt".into(), Status::Renamed, None)]);
    }

    #[test]
    fn git_paths_use_forward_slashes() {
        assert_eq!(git_path(&Path::new("a").join("b").join("c d.txt")), "a/b/c d.txt");
        assert_eq!(git_path(Path::new("")), "");
    }

    #[test]
    fn empty_repo_without_commits() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        run(&root, &["init", "-q"]);
        fs::write(root.join("new.txt"), "a\nb\n").unwrap();
        fs::write(root.join("staged.txt"), "s\n").unwrap();
        run(&root, &["add", "staged.txt"]);
        assert_eq!(
            statuses(&root),
            vec![("new.txt".into(), Status::Untracked), ("staged.txt".into(), Status::Added)]
        );
        // No HEAD to compare against: everything is added.
        let d = file_diff(&root, &root.join("staged.txt"), 1024).unwrap();
        assert_eq!((d.status, d.added, d.removed), (Some(Status::Added), 1, 0));
    }

    #[test]
    fn staged_new_file_diffs_against_nothing() {
        let (_tmp, root) = repo(&[("a.txt", "a\n")]);
        fs::write(root.join("b.txt"), "one\ntwo\n").unwrap();
        run(&root, &["add", "b.txt"]);
        let d = file_diff(&root, &root.join("b.txt"), 1024).unwrap();
        assert_eq!((d.status, d.added, d.removed), (Some(Status::Added), 2, 0));
        assert_eq!((d.hunks[0].old_start, d.hunks[0].old_lines), (0, 0));
    }

    #[test]
    fn works_on_a_detached_head() {
        let (_tmp, root) = repo(&[("a.txt", "a\n")]);
        run(&root, &["checkout", "-q", "--detach"]);
        fs::write(root.join("a.txt"), "b\n").unwrap();
        assert_eq!(statuses(&root), vec![("a.txt".into(), Status::Modified)]);
        let d = file_diff(&root, &root.join("a.txt"), 1024).unwrap();
        assert_eq!((d.added, d.removed), (1, 1));
    }

    #[test]
    fn handles_unicode_and_spaces_in_names() {
        let name = "dïr ü/fïlé 名前.txt";
        let (_tmp, root) = repo(&[(name, "alt\n")]);
        fs::write(root.join(name), "neu\n").unwrap();
        assert_eq!(statuses(&root), vec![(name.into(), Status::Modified)]);
        let d = file_diff(&root, &root.join(name), 1024).unwrap();
        assert_eq!((d.status, d.added, d.removed), (Some(Status::Modified), 1, 1));
        assert_eq!(d.hunks[0].lines[0].text, "alt");
    }

    #[test]
    fn diffs_from_a_subfolder_root() {
        let (_tmp, root) = repo(&[("sub/deep/a.txt", "1\n2\n"), ("top.txt", "t\n")]);
        fs::write(root.join("sub/deep/a.txt"), "1\n3\n").unwrap();
        fs::write(root.join("top.txt"), "T\n").unwrap();
        let sub = root.join("sub");
        let d = file_diff(&sub, &sub.join("deep/a.txt"), 1024).unwrap();
        assert_eq!((d.status, d.added, d.removed), (Some(Status::Modified), 1, 1));
        // Outside the subfolder: not part of its status, so no diff.
        assert!(file_diff(&sub, &root.join("top.txt"), 1024).unwrap().status.is_none());
    }

    #[test]
    fn path_outside_the_repository_is_an_error() {
        let (_tmp, root) = repo(&[("a.txt", "a\n")]);
        let other = tempfile::tempdir().unwrap();
        assert!(file_diff(&root, &other.path().join("x.txt"), 1024).is_err());
    }

    #[test]
    fn crlf_lines_lose_their_line_endings() {
        let h = hunks("a\r\nb\r\n", "a\r\nc\r\n");
        let texts: Vec<_> = h[0].lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["a", "b", "c"]);
        assert!(hunks("same\n", "same\n").is_empty());
        let added = hunks("", "x");
        assert_eq!((added[0].old_start, added[0].old_lines, added[0].new_start, added[0].new_lines), (0, 0, 1, 1));
    }

    #[test]
    fn separate_hunks_for_distant_changes() {
        let line = |i: usize| match i {
            2 => "two\n".to_string(),
            28 => "twenty-eight\n".to_string(),
            _ => format!("{i}\n"),
        };
        let old: String = (1..=30).map(|i| format!("{i}\n")).collect();
        let new: String = (1..=30).map(line).collect();
        let h = hunks(&old, &new);
        assert_eq!(h.len(), 2);
        assert_eq!((h[0].old_start, h[1].old_start), (1, 25));
    }

    #[test]
    fn oversized_head_side_is_too_large() {
        let (_tmp, root) = repo(&[("big.txt", &"x".repeat(4096))]);
        fs::write(root.join("big.txt"), "small\n").unwrap();
        let d = file_diff(&root, &root.join("big.txt"), 1024).unwrap();
        assert!(d.too_large && !d.binary && d.hunks.is_empty());
        assert_eq!(d.status, Some(Status::Modified));
    }

    #[test]
    fn binary_on_either_side_is_binary() {
        let (_tmp, root) = repo(&[("a.dat", "text\n")]);
        fs::write(root.join("a.dat"), b"bin\0ary").unwrap();
        let d = file_diff(&root, &root.join("a.dat"), 1024).unwrap();
        assert!(d.binary && !d.too_large);
        assert_eq!((d.added, d.removed), (0, 0));
    }

    #[test]
    fn corrupt_index_is_an_error() {
        let (_tmp, root) = repo(&[("a.txt", "a\n")]);
        fs::write(root.join(".git/index"), "garbage").unwrap();
        assert!(status(&root).is_err());
        assert!(file_diff(&root, &root.join("a.txt"), 1024).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_work_file_is_an_error() {
        use std::os::unix::fs::PermissionsExt;
        let (_tmp, root) = repo(&[("a.txt", "a\n")]);
        let path = root.join("a.txt");
        fs::write(&path, "changed\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        let readable = fs::File::open(&path).is_ok(); // root ignores permissions
        let d = file_diff(&root, &path, 1024);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        if !readable {
            assert!(d.is_err());
        }
    }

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

        assert_eq!(worktrees(&root), [wt.clone()]);
        // A subfolder doesn't get the checkout around it, only the other work tree.
        assert_eq!(worktrees(&root.join("sub")), [wt.clone()]);
        assert_eq!(worktrees(&wt), [root.clone()]);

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

    #[test]
    #[cfg(unix)]
    fn status_in_a_linked_worktree_runs_nothing_either() {
        let (tmp, root, wt, _) = testing::repo_and_worktree();
        let marker = tmp.path().join("ran");
        plant_programs(&wt, &root.join(".git"), &marker);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        fs::write(wt.join("a.txt"), "mian").unwrap();
        let changes = status(&wt).unwrap();
        assert!(changes.iter().any(|c| c.path == wt.join("a.txt").to_string_lossy() && c.status == Status::Modified), "{changes:?}");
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
}
