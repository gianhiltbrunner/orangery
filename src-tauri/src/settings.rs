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
    anyhow::ensure!(NAMES.contains(&name) || window_number(name).is_some(), "unknown state file {name:?}");
    Ok(dir.join(format!("{name}.json")))
}

/// `sessions-win-<n>` (another window's tabs) → n.
fn window_number(name: &str) -> Option<u32> {
    let n = name.strip_prefix("sessions-win-")?;
    (!n.is_empty() && n.len() <= 4 && n.bytes().all(|b| b.is_ascii_digit())).then(|| n.parse().ok()).flatten()
}

/// The app's identifier before it was renamed to Orangery: its config dir
/// (settings, saved tabs, Claude login) moves over on first start.
pub const OLD_IDENTIFIER: &str = "ch.hiltbrunner.pitwall";

/// Moves the old config dir to `dir` if there's no `dir` yet, and leaves a
/// link at the old path: sandboxes created before the rename mount folders
/// from there. Best effort: on failure the app starts with fresh settings.
pub fn migrate_config_dir(dir: &Path) {
    let Some(old) = dir.parent().map(|p| p.join(OLD_IDENTIFIER)) else { return };
    if dir.exists() || !old.is_dir() || old.is_symlink() {
        return;
    }
    if std::fs::rename(&old, dir).is_ok() {
        #[cfg(unix)]
        let _ = std::os::unix::fs::symlink(dir, &old);
    }
}

/// The state file of a window's tabs: `sessions` for the main window,
/// `sessions-win-<n>` for the others.
pub fn window_state(label: &str) -> Option<String> {
    if label == "main" {
        return Some("sessions".into());
    }
    let name = format!("sessions-{label}");
    window_number(&name).map(|_| name)
}

/// The other windows (labels `win-<n>`, in order) that had tabs when the app
/// last quit. Files of windows without tabs are deleted.
pub fn saved_windows(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    let mut found: Vec<(u32, String)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.strip_suffix(".json")?.to_owned();
            let n = window_number(&name)?;
            let tabs = load(dir, &name).ok().flatten().and_then(|v| v["sessions"].as_array().map(Vec::len)).unwrap_or(0);
            if tabs == 0 {
                let _ = remove(dir, &name);
                return None;
            }
            Some((n, format!("win-{n}")))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, label)| label).collect()
}

/// Deletes a state file (gone already is fine).
pub fn remove(dir: &Path, name: &str) -> anyhow::Result<()> {
    match std::fs::remove_file(file(dir, name)?) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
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

/// The conversation Claude last ran in a tab, as its SessionStart hook
/// wrote it: one small file per tab (`claude-sessions/<tab id>`), written
/// before the app hears of it, so it survives the server being off or the
/// app quitting right after a `/clear`.
fn claude_session_file(dir: &Path, tab: &str) -> Option<PathBuf> {
    crate::mcp::is_uuid(tab).then(|| dir.join("claude-sessions").join(tab.to_ascii_lowercase()))
}

pub fn write_claude_session(dir: &Path, tab: &str, id: &str) -> anyhow::Result<()> {
    anyhow::ensure!(crate::mcp::is_uuid(id), "not a session id");
    let path = claude_session_file(dir, tab).ok_or_else(|| anyhow::anyhow!("not a tab id"))?;
    std::fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, id.to_ascii_lowercase())?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

pub fn read_claude_session(dir: &Path, tab: &str) -> Option<String> {
    let id = std::fs::read_to_string(claude_session_file(dir, tab)?).ok()?;
    let id = id.trim();
    crate::mcp::is_uuid(id).then(|| id.to_ascii_lowercase())
}

/// Drops the files of tabs not used for `max_age` (closed long ago).
pub fn prune_claude_sessions(dir: &Path, max_age: std::time::Duration) {
    let Ok(entries) = std::fs::read_dir(dir.join("claude-sessions")) else { return };
    for e in entries.flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > max_age);
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Calls `on_change` when `settings.json` in `dir` changes, e.g. through
/// `orangery settings` or a hand edit, so the app can reload it. Saves by the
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
    #[test]
    fn the_old_config_dir_moves_over_once_and_leaves_a_link() {
        let base = tempfile::tempdir().unwrap();
        let (old, new) = (base.path().join(super::OLD_IDENTIFIER), base.path().join("ch.example.new"));
        std::fs::create_dir_all(old.join("sbx/t1")).unwrap();
        std::fs::write(old.join("settings.json"), "{}").unwrap();
        super::migrate_config_dir(&new);
        assert_eq!(std::fs::read_to_string(new.join("settings.json")).unwrap(), "{}");
        assert!(new.join("sbx/t1").is_dir());
        #[cfg(unix)]
        assert!(old.is_symlink() && old.join("settings.json").is_file(), "old paths still resolve");
        // Done once: a second start changes nothing, and an existing new dir is never replaced.
        std::fs::write(new.join("settings.json"), "{\"a\":1}").unwrap();
        super::migrate_config_dir(&new);
        assert_eq!(std::fs::read_to_string(new.join("settings.json")).unwrap(), "{\"a\":1}");
        // Nothing to move: nothing happens.
        let fresh = tempfile::tempdir().unwrap();
        super::migrate_config_dir(&fresh.path().join("x"));
        assert!(!fresh.path().join("x").exists());
    }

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

    #[test]
    fn each_window_has_its_own_tabs_file() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        assert_eq!(window_state("main").as_deref(), Some("sessions"));
        assert_eq!(window_state("win-3").as_deref(), Some("sessions-win-3"));
        for bad in ["win-", "win-x", "../x", "win-12345", "other"] {
            assert_eq!(window_state(bad), None, "{bad}");
        }
        assert!(save(dir, "sessions-../evil", &serde_json::json!({})).is_err());
        save(dir, "sessions-win-3", &serde_json::json!({ "sessions": [{}] })).unwrap();
        save(dir, "sessions-win-2", &serde_json::json!({ "sessions": [{}, {}] })).unwrap();
        save(dir, "sessions-win-5", &serde_json::json!({ "sessions": [] })).unwrap();
        save(dir, "sessions", &serde_json::json!({ "sessions": [{}] })).unwrap();
        assert_eq!(saved_windows(dir), ["win-2", "win-3"]);
        assert!(!dir.join("sessions-win-5.json").exists(), "a window without tabs isn't kept");
        remove(dir, "sessions-win-2").unwrap();
        remove(dir, "sessions-win-2").unwrap();
        assert_eq!(saved_windows(dir), ["win-3"]);
    }

    #[test]
    fn remembers_each_tabs_claude_conversation_in_its_own_file() {
        let tmp = tempfile::tempdir().unwrap();
        let (tab, id) = ("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee", "11111111-2222-4333-8444-555555555555");
        assert_eq!(read_claude_session(tmp.path(), tab), None);
        write_claude_session(tmp.path(), tab, &id.to_uppercase()).unwrap();
        assert_eq!(read_claude_session(tmp.path(), &tab.to_uppercase()).as_deref(), Some(id));
        assert!(write_claude_session(tmp.path(), "../../x", id).is_err());
        assert!(write_claude_session(tmp.path(), tab, "$(evil)").is_err());
        std::fs::write(tmp.path().join("claude-sessions").join(tab), "garbage").unwrap();
        assert_eq!(read_claude_session(tmp.path(), tab), None);
        prune_claude_sessions(tmp.path(), std::time::Duration::ZERO);
        assert!(!tmp.path().join("claude-sessions").join(tab).exists());
    }
}

