//! App state stored as JSON files in the app config dir: `settings.json`
//! (user settings) and `sessions.json` (open session tabs). The frontend owns
//! the schemas; this module only loads and saves the files atomically.

use std::path::{Path, PathBuf};

use notify_debouncer_full::notify::RecursiveMode;
use notify_debouncer_full::{new_debouncer_opt, Config, DebounceEventResult, NoCache};
use serde_json::Value;

/// The only files the frontend may read or write.
pub const NAMES: &[&str] = &["settings", "sessions"];

fn file(dir: &Path, name: &str) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(NAMES.contains(&name), "unknown state file {name:?}");
    Ok(dir.join(format!("{name}.json")))
}

/// Returns the stored value, or `None` if there is no file yet.
pub fn load(dir: &Path, name: &str) -> anyhow::Result<Option<Value>> {
    match std::fs::read(file(dir, name)?) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Writes to a temp file and renames it over the old one, so a crash never
/// leaves a half-written settings file.
pub fn save(dir: &Path, name: &str, value: &Value) -> anyhow::Result<()> {
    let path = file(dir, name)?;
    std::fs::create_dir_all(dir)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Calls `on_change` when `settings.json` in `dir` changes, e.g. through
/// `pitwall settings` or a hand edit, so the app can reload it. Saves by the
/// app itself also fire; reloading what was just saved is harmless.
pub fn watch(dir: &Path, on_change: impl Fn() + Send + 'static) -> anyhow::Result<crate::fs::Watcher> {
    std::fs::create_dir_all(dir)?;
    let config = Config::default().with_timeout(crate::fs::WATCH_DEBOUNCE);
    let mut debouncer = new_debouncer_opt(
        config,
        move |res: DebounceEventResult| {
            let Ok(events) = res else { return };
            let ours = events.iter().flat_map(|e| e.paths.iter()).any(|p| p.file_name().is_some_and(|n| n == "settings.json"));
            if ours {
                on_change();
            }
        },
        NoCache,
    )?;
    debouncer.watch(dir, RecursiveMode::NonRecursive)?;
    Ok(debouncer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn missing_file_loads_as_none() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(load(tmp.path(), "settings").unwrap().is_none());
    }

    #[test]
    fn round_trips_and_creates_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("nested");
        let value = json!({ "profiles": [{ "name": "Claude", "command": "claude" }] });
        save(&dir, "settings", &value).unwrap();
        assert_eq!(load(&dir, "settings").unwrap(), Some(value));
        assert!(!dir.join("settings.json.tmp").exists());
    }

    #[test]
    fn corrupt_file_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("settings.json"), "{not json").unwrap();
        assert!(load(tmp.path(), "settings").is_err());
    }

    #[test]
    fn rejects_names_outside_the_allowlist() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(load(tmp.path(), "../etc/passwd").is_err());
        assert!(save(tmp.path(), "other", &json!({})).is_err());
    }

    #[test]
    fn both_allowed_files_are_independent() {
        let tmp = tempfile::tempdir().unwrap();
        save(tmp.path(), "settings", &json!({ "a": 1 })).unwrap();
        save(tmp.path(), "sessions", &json!([1, 2])).unwrap();
        save(tmp.path(), "settings", &json!({ "a": 2 })).unwrap();
        assert_eq!(load(tmp.path(), "settings").unwrap(), Some(json!({ "a": 2 })));
        assert_eq!(load(tmp.path(), "sessions").unwrap(), Some(json!([1, 2])));
    }

    #[test]
    fn io_errors_other_than_missing_are_reported() {
        let tmp = tempfile::tempdir().unwrap();
        // A folder where the file should be can't be read or replaced.
        std::fs::create_dir(tmp.path().join("settings.json")).unwrap();
        assert!(load(tmp.path(), "settings").is_err());
        // A file where the config folder should be.
        let not_dir = tmp.path().join("file");
        std::fs::write(&not_dir, "").unwrap();
        assert!(save(&not_dir, "settings", &json!({})).is_err());
    }

    #[test]
    fn watch_reports_settings_changes_only() {
        use std::sync::mpsc;
        use std::time::Duration;
        let tmp = tempfile::tempdir().unwrap();
        let dir = dunce::canonicalize(tmp.path()).unwrap();
        let (tx, rx) = mpsc::channel();
        let _watcher = watch(&dir, move || tx.send(()).unwrap()).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        std::fs::write(dir.join("sessions.json"), "{}").unwrap();
        std::fs::write(dir.join("other.txt"), "x").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(600)).is_err(), "other files don't count");
        save(&dir, "settings", &serde_json::json!({ "theme": "nord" })).unwrap();
        rx.recv_timeout(Duration::from_secs(5)).expect("a change to settings.json is reported");
    }

    #[test]
    fn watch_creates_a_missing_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("not/yet");
        let _watcher = watch(&dir, || {}).unwrap();
        assert!(dir.is_dir());
    }
}
