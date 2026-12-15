//! A file's line diff, HEAD → working tree, for the preview.

use std::io::Read;
use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use similar::{ChangeTag, TextDiff};

use super::{Change, Status, from_git, git, git_path, git_status, parse_porcelain, status, toplevel};

/// Lines of unchanged context around each hunk.
const CONTEXT: usize = 3;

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
pub(super) fn change_of(root: &Path, top: &Path, rel: &Path) -> anyhow::Result<Option<Change>> {
    // Like the full status (`-- .` from `root`): nothing outside `root`.
    if !top.join(rel).starts_with(root) {
        return Ok(None);
    }
    let spec = git_path(rel);
    let out = git_status(
        top,
        &[
            "--literal-pathspecs",
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=all",
            "--",
            &spec,
        ],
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
    Ok(parse_porcelain(entry).into_iter().next().map(|(path, status, _)| Change {
        path: from_git(top, &path),
        status,
        old_path: None,
    }))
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
