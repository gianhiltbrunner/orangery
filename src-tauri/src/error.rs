//! The error every command returns: a kind the frontend can branch on (see
//! `src/lib/errors.ts`) and the message it shows.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// The window has no open folder yet.
    NoFolder,
    NotFound,
    /// Something is already there (creating never replaces anything).
    Exists,
    /// The path lies outside the open folder (and its repository's work trees).
    OutsideRoot,
    IsDirectory,
    /// Bad input: an unknown id, a malformed token, not a directory, …
    Invalid,
    /// The sandbox provider failed or isn't installed.
    Sandbox,
    Git,
    Io,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }

    pub fn no_folder() -> Self {
        Self::new(ErrorKind::NoFolder, "no folder open")
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Invalid, message)
    }

    pub fn sandbox(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Sandbox, message)
    }

    /// A git failure (whatever failed underneath: git missing is one too).
    pub fn git(e: anyhow::Error) -> Self {
        Self::new(ErrorKind::Git, e.to_string())
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

/// The kind of an I/O error. The confinement checks (`fs::resolve_within`
/// and friends) refuse with a `PermissionDenied` error of their own, which
/// the OS's permission errors (they carry an errno) are not.
fn io_kind(e: &std::io::Error) -> ErrorKind {
    use std::io::ErrorKind as Io;
    match e.kind() {
        Io::NotFound => ErrorKind::NotFound,
        Io::AlreadyExists => ErrorKind::Exists,
        Io::IsADirectory => ErrorKind::IsDirectory,
        Io::InvalidInput => ErrorKind::Invalid,
        Io::PermissionDenied if e.raw_os_error().is_none() => ErrorKind::OutsideRoot,
        _ => ErrorKind::Io,
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::new(io_kind(&e), e.to_string())
    }
}

impl From<anyhow::Error> for Error {
    fn from(e: anyhow::Error) -> Self {
        match e.downcast_ref::<std::io::Error>() {
            Some(io) => Self::new(io_kind(io), e.to_string()),
            None => Self::new(ErrorKind::Other, e.to_string()),
        }
    }
}

impl From<String> for Error {
    fn from(message: String) -> Self {
        Self::new(ErrorKind::Other, message)
    }
}

impl From<&str> for Error {
    fn from(message: &str) -> Self {
        Self::new(ErrorKind::Other, message)
    }
}

impl From<tauri::Error> for Error {
    fn from(e: tauri::Error) -> Self {
        Self::new(ErrorKind::Other, e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    fn kind_of(e: io::Error) -> ErrorKind {
        Error::from(e).kind
    }

    #[test]
    fn io_errors_keep_their_kind_and_message() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = std::fs::read(tmp.path().join("missing")).unwrap_err();
        let msg = missing.to_string();
        let e = Error::from(missing);
        assert_eq!((e.kind, e.message), (ErrorKind::NotFound, msg));
        std::fs::write(tmp.path().join("f"), "").unwrap();
        let exists = std::fs::OpenOptions::new().write(true).create_new(true).open(tmp.path().join("f")).unwrap_err();
        assert_eq!(kind_of(exists), ErrorKind::Exists);
        assert_eq!(kind_of(io::Error::new(io::ErrorKind::InvalidInput, "no file name")), ErrorKind::Invalid);
        assert_eq!(kind_of(io::Error::other("disk on fire")), ErrorKind::Io);
        // The OS refusing is an I/O error, not a confinement one.
        assert_eq!(kind_of(io::Error::from_raw_os_error(13)), ErrorKind::Io);
    }

    #[test]
    fn confinement_errors_are_outside_root() {
        let tmp = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::create_dir(base.join("open")).unwrap();
        std::fs::write(base.join("secret"), "").unwrap();
        let root = base.join("open");
        let e = Error::from(crate::fs::resolve_within(&root, &base.join("secret")).unwrap_err());
        assert_eq!((e.kind, e.message.as_str()), (ErrorKind::OutsideRoot, "path outside opened folder"));
        let e = Error::from(crate::fs::resolve_writable(&root, &root.join("../secret")).unwrap_err());
        assert_eq!(e.kind, ErrorKind::OutsideRoot);
        let e = Error::from(crate::fs::create_file(&root, &base.join("new")).unwrap_err());
        assert_eq!(e.kind, ErrorKind::OutsideRoot);
        std::fs::write(root.join("a"), "").unwrap();
        assert_eq!(Error::from(crate::fs::create_file(&root, &root.join("a")).unwrap_err()).kind, ErrorKind::Exists);
    }

    #[test]
    fn wrapped_io_errors_keep_their_kind() {
        let e: anyhow::Error = io::Error::new(io::ErrorKind::NotFound, "gone").into();
        assert_eq!(Error::from(e).kind, ErrorKind::NotFound);
        assert_eq!(Error::from(anyhow::anyhow!("boom")), Error::new(ErrorKind::Other, "boom"));
        assert_eq!(Error::git(anyhow::anyhow!("bad object")).kind, ErrorKind::Git);
        assert_eq!(Error::from("x".to_string()).kind, ErrorKind::Other);
    }

    #[test]
    fn serializes_as_kind_and_message() {
        let json = serde_json::to_value(Error::new(ErrorKind::OutsideRoot, "nope")).unwrap();
        assert_eq!(json, serde_json::json!({ "kind": "outside_root", "message": "nope" }));
        assert_eq!(serde_json::to_value(Error::no_folder()).unwrap()["kind"], "no_folder");
        assert_eq!(serde_json::to_value(ErrorKind::IsDirectory).unwrap(), "is_directory");
    }
}
