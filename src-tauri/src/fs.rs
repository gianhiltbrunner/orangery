//! Directory listing for the lazy file tree.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use ignore::WalkBuilder;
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
}
