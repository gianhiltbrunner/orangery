//! `git status` without running anything the repository names: git reads a
//! sanitized shadow of the shared git dir (see [`git_status`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::{Arc, Mutex};

use super::{CACHE_MAX, git, git_env, repo_paths};

/// Config keys `git status` needs to read a repository correctly. None of
/// them names a program, and their values are checked before use.
const SAFE_CONFIG: &str = r"^(core\.(repositoryformatversion|ignorecase|precomposeunicode|filemode|symlinks|autocrlf|eol|safecrlf|checkstat|trustctime|quotepath|sparsecheckout|sparsecheckoutcone)|index\.(version|sparse|skiphash)|extensions\.(objectformat|compatobjectformat|refstorage))$";

/// A shadow of a repository's shared git dir for [`git_status`], and what it
/// was built from.
pub(super) struct Shadow {
    pub(super) dir: tempfile::TempDir,
    stamp: Stamp,
    /// Everything in it is a link to the real thing. Copies (Windows without
    /// symlinks) go stale, so such a shadow is never reused.
    linked: bool,
}

/// Modification time, size and file id of what a shadow depends on: the
/// shared git dir's entries (the folder itself), its config, and
/// `info/exclude`.
type Stamp = Vec<Option<(std::time::SystemTime, u64, u64)>>;

fn stamp(common: &Path) -> Stamp {
    let one = |p: PathBuf| {
        let m = std::fs::metadata(p).ok()?;
        #[cfg(unix)]
        let id = std::os::unix::fs::MetadataExt::ino(&m);
        #[cfg(not(unix))]
        let id = 0;
        Some((m.modified().ok()?, m.len(), id))
    };
    let info = common.join("info");
    vec![one(common.to_path_buf()), one(common.join("config")), one(info.join("exclude")), one(info)]
}

/// Shadows by shared git dir.
static SHADOWS: std::sync::LazyLock<Mutex<HashMap<PathBuf, Arc<Shadow>>>> = std::sync::LazyLock::new(Default::default);

/// The shadow for `common`: the cached one while nothing it was built from
/// changed, else a new one (so the config in it is always a sanitized copy
/// of the current one).
pub(super) fn shadow(dir: &Path, common: &Path) -> anyhow::Result<Arc<Shadow>> {
    let now = stamp(common);
    if let Some(s) = SHADOWS.lock().unwrap().get(common).filter(|s| s.linked && s.stamp == now) {
        return Ok(s.clone());
    }
    let built = Arc::new(build_shadow(dir, common, now)?);
    let mut cache = SHADOWS.lock().unwrap();
    if cache.len() >= CACHE_MAX {
        cache.clear();
    }
    cache.insert(common.to_path_buf(), built.clone());
    Ok(built)
}

fn build_shadow(dir: &Path, common: &Path, stamp: Stamp) -> anyhow::Result<Shadow> {
    let shadow = tempfile::Builder::new().prefix("orangery-git-").tempdir()?;
    let mut linked = true;
    for entry in std::fs::read_dir(common)? {
        let entry = entry?;
        let name = entry.file_name();
        // Not config (written below), not what can name programs or
        // attributes (hooks, info), not what git status doesn't read.
        if matches!(
            name.to_str(),
            Some("config" | "config.worktree" | "info" | "hooks" | "objects" | "logs" | "worktrees" | "modules")
        ) {
            continue;
        }
        linked &= link_or_copy(&entry.path(), &shadow.path().join(&name))?;
    }
    std::fs::create_dir(shadow.path().join("info"))?;
    let exclude = common.join("info").join("exclude");
    if exclude.is_file() {
        linked &= link_or_copy(&exclude, &shadow.path().join("info").join("exclude"))?;
    }
    std::fs::write(shadow.path().join("config"), safe_config(dir, &common.join("config"))?)?;
    Ok(Shadow { dir: shadow, stamp, linked })
}

/// `git status` that runs nothing the repository asks for. Refreshing the
/// index makes git run `core.fsmonitor` and the clean filters (`filter.*`,
/// picked by `.gitattributes` or `.git/info/attributes`) from the
/// repository's own config, and a sandboxed agent can write that config:
/// it would be code running on this computer. git can't be told to skip a
/// repository's config, so this points it (`GIT_COMMON_DIR`) at a temporary
/// copy of the shared part of `.git` with a config of only [`SAFE_CONFIG`]
/// and no `info/attributes` or hooks; objects, refs and the index are the
/// repository's own. No check-then-run gap: what git reads is ours.
///
/// Submodules are never looked into: git would run a child git there, on
/// the submodule's own (unsanitized) config. Callers pass
/// `--ignore-submodules=all`, and the shadow config says so too.
pub(super) fn git_status(dir: &Path, args: &[&str]) -> anyhow::Result<Output> {
    let Some(repo) = repo_paths(dir) else {
        anyhow::bail!("not in a git work tree");
    };
    let shadow = shadow(dir, &repo.common)?;
    let objects = repo.common.join("objects");
    git_env(
        dir,
        args,
        &[
            ("GIT_DIR", &repo.git_dir),
            ("GIT_COMMON_DIR", shadow.dir.path()),
            ("GIT_OBJECT_DIRECTORY", &objects),
            ("GIT_WORK_TREE", &repo.top),
        ],
    )
    .map_err(Into::into)
}

/// The repository's [`SAFE_CONFIG`] keys as a config file, plus `bare =
/// false`. Reading a config file with `--file` runs nothing.
pub(super) fn safe_config(dir: &Path, file: &Path) -> anyhow::Result<String> {
    let mut sections: Vec<(String, Vec<(String, String)>)> =
        vec![("core".into(), vec![("bare".into(), "false".into())])];
    let file = file.to_string_lossy();
    let out = git(dir, &["config", "--file", &file, "--null", "--get-regexp", SAFE_CONFIG])?;
    // Exit 1: none of the keys is set.
    for item in out.stdout.split(|&b| b == 0).filter(|i| !i.is_empty()) {
        let item = String::from_utf8_lossy(item);
        let Some((key, value)) = item.split_once('\n') else { continue };
        let Some((section, name)) = key.split_once('.') else { continue };
        let plain = |s: &str| {
            !s.is_empty() && s.len() <= 40 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        };
        if !plain(value) || !plain(name) || name == "bare" {
            continue;
        }
        match sections.iter_mut().find(|(s, _)| s == section) {
            Some((_, keys)) => keys.push((name.into(), value.into())),
            None => sections.push((section.into(), vec![(name.into(), value.into())])),
        }
    }
    let mut text: String = sections
        .iter()
        .map(|(s, keys)| format!("[{s}]\n{}", keys.iter().map(|(k, v)| format!("\t{k} = {v}\n")).collect::<String>()))
        .collect();
    // Never into submodules (see [`git_status`]).
    text.push_str(SUBMODULES_OFF);
    Ok(text)
}

/// Keeps `git status` and diffs out of submodules, whose own config would
/// be read by a child git.
pub(super) const SUBMODULES_OFF: &str = "[diff]\n\tignoreSubmodules = all\n[status]\n\tsubmoduleSummary = false\n";

/// A symlink to `from` (`true`), or where that's not allowed (Windows
/// without developer mode), a copy (`false`).
fn link_or_copy(from: &Path, to: &Path) -> std::io::Result<bool> {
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
        Ok(()) => Ok(true),
        Err(_) => copy_all(from, to).map(|()| false),
    }
}

/// Copies a file or folder; symlinks inside are left out.
pub(super) fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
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

/// Drops the shadow folders (quitting).
pub(super) fn clear() {
    SHADOWS.lock().unwrap().clear();
}
