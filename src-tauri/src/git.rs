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
    Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .output()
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
    let out = git(root, &["status", "--porcelain=v1", "-z", "--untracked-files=all", "--", "."])?;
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
    let out = git(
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
}
