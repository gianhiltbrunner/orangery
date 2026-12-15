//! Directory listing for the lazy file tree, capped text reads and atomic
//! writes for the preview, and a debounced watcher on the opened folder.

use std::cmp::Ordering;
use std::io::Read;
use std::path::{Path, PathBuf};

use ignore::WalkBuilder;
use serde::Serialize;

mod watch;

#[cfg(test)]
pub use watch::IgnoreStack;
pub use watch::{WATCH_DEBOUNCE, Watcher, watch};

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
    let mtime =
        meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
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
    // The token hashes the whole file (up to HASH_LIMIT) to match writes, so
    // such a file is read once in full and the text cut from that.
    let hashed = size <= HASH_LIMIT;
    let limit = if hashed { size.max(max_bytes as u64) } else { max_bytes as u64 };
    let mut buf = Vec::with_capacity(limit.min(size) as usize);
    file.take(limit).read_to_end(&mut buf)?;
    let token = if hashed && buf.len() as u64 == size {
        version_token(&meta, Some(&buf))
    } else if hashed {
        // It changed while we read: hash what is there now.
        token_on_disk(path, &meta)?
    } else {
        version_token(&meta, None)
    };
    buf.truncate(max_bytes);
    let binary = buf[..buf.len().min(8192)].contains(&0);
    Ok(TextFile {
        text: if binary { String::new() } else { String::from_utf8_lossy(&buf).into_owned() },
        size,
        truncated: size > buf.len() as u64,
        binary,
        token,
    })
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", tag = "status")]
pub enum WriteResult {
    Saved {
        token: String,
    },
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

/// Resolves a file or folder to delete: `path` itself must exist (a dangling
/// symlink counts) and its folder must canonicalize inside `root`. The name
/// is kept as given, so a symlink is the link itself, never its target, and
/// the result is never `root` itself (it is always inside a folder in it).
pub fn resolve_deletable(root: &Path, path: &Path) -> std::io::Result<PathBuf> {
    use std::io::{Error, ErrorKind};
    if !path.is_absolute() || path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return Err(Error::new(ErrorKind::PermissionDenied, "path must be absolute, without .."));
    }
    // `file_name` is None for `/` (and paths ending in `..`, refused above).
    let name = path.file_name().ok_or_else(|| Error::new(ErrorKind::PermissionDenied, "no file name"))?;
    let dir = resolve_within(root, path.parent().unwrap_or(path))?;
    let target = dir.join(name);
    std::fs::symlink_metadata(&target)?;
    Ok(target)
}

/// Moves `path` (already confined, see [`resolve_deletable`]) to the Trash or
/// Recycle Bin; a symlink goes there itself, its target stays.
pub fn trash(path: &Path) -> std::io::Result<()> {
    #[allow(unused_mut)]
    let mut ctx = trash::TrashContext::default();
    // The Finder method (the crate's default) runs `osascript`, which needs
    // the Automation permission; the file manager call needs none.
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        ctx.set_delete_method(DeleteMethod::NsFileManager);
    }
    ctx.delete(path).map_err(std::io::Error::other)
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

#[cfg(test)]
mod tests;
