//! App settings stored as JSON in the app config dir. The frontend owns the
//! schema; this module only loads and saves the file atomically.

use std::path::Path;

use serde_json::Value;

pub const FILE_NAME: &str = "settings.json";

/// Returns the stored settings, or `None` if there is no file yet.
pub fn load(dir: &Path) -> anyhow::Result<Option<Value>> {
    match std::fs::read(dir.join(FILE_NAME)) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Writes to a temp file and renames it over the old one, so a crash never
/// leaves a half-written settings file.
pub fn save(dir: &Path, value: &Value) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{FILE_NAME}.tmp"));
    std::fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(&tmp, dir.join(FILE_NAME))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn missing_file_loads_as_none() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(load(tmp.path()).unwrap().is_none());
    }

    #[test]
    fn round_trips_and_creates_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("nested");
        let value = json!({ "profiles": [{ "name": "Claude", "command": "claude" }] });
        save(&dir, &value).unwrap();
        assert_eq!(load(&dir).unwrap(), Some(value));
        assert!(!dir.join("settings.json.tmp").exists());
    }

    #[test]
    fn corrupt_file_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join(FILE_NAME), "{not json").unwrap();
        assert!(load(tmp.path()).is_err());
    }
}
