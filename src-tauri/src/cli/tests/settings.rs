use super::*;
use crate::cli::settings::{KEYS, canonical_key};

// --- settings ---

#[test]
fn settings_set_writes_valid_values_and_get_reads_them() {
    let tmp = tempfile::tempdir().unwrap();
    let e = env(tmp.path());
    for (key, value, stored) in [
        ("theme", "nord", json!("nord")),
        ("theme", "system", json!("system")),
        ("ui-scale", "120", json!(120)),
        ("uiScale", "130%", json!(130)),
        ("terminal_font_size", "15px", json!(15)),
        ("uifont", "mono", json!("mono")),
        ("notifications", "off", json!(false)),
        ("reopenLastFolder", "true", json!(true)),
        ("editor-vim", "on", json!(true)),
        ("startup", "codex", json!("codex")),
        ("startup", "none", Value::Null),
    ] {
        let (code, _, err) = cli(&e, &["settings", "set", key, value]);
        assert_eq!(code, 0, "{key}={value}: {err}");
        let canonical = canonical_key(key).unwrap();
        assert_eq!(read(tmp.path())[canonical], stored, "{key}={value}");
    }
    assert_eq!(cli(&e, &["settings", "get", "theme"]).1.trim(), "system");
    assert_eq!(cli(&e, &["settings", "get", "ui_scale"]).1.trim(), "130");
    assert_eq!(cli(&e, &["settings", "get", "notifications"]).1.trim(), "false");
    let all: Value = serde_json::from_str(&cli(&e, &["settings"]).1).unwrap();
    assert_eq!(all["uiFont"], "mono");
    assert_eq!(cli(&e, &["settings", "get"]).1, cli(&e, &["settings"]).1);
}

#[test]
fn settings_set_refuses_what_the_app_would_drop() {
    let tmp = tempfile::tempdir().unwrap();
    let e = env(tmp.path());
    for (key, value) in [
        ("theme", "neon"),
        ("theme", "Nord"),
        ("uiFont", "comic"),
        ("uiScale", "79"),
        ("uiScale", "151"),
        ("uiScale", "1.2"),
        ("uiScale", "big"),
        ("terminalFontSize", "8"),
        ("terminalFontSize", "25"),
        ("notifications", "maybe"),
        ("startup", "nobody"),
    ] {
        let (code, _, err) = cli(&e, &["settings", "set", key, value]);
        assert_eq!(code, 2, "{key}={value}");
        assert!(err.contains(value), "{err}");
    }
    assert!(!tmp.path().join("settings.json").exists(), "nothing written");
}

#[test]
fn settings_set_keeps_everything_else_in_the_file() {
    let tmp = tempfile::tempdir().unwrap();
    saved(tmp.path());
    let before = read(tmp.path());
    cli(&env(tmp.path()), &["settings", "set", "theme", "mocha"]);
    let mut after = read(tmp.path());
    assert_eq!(after["theme"], "mocha");
    after["theme"] = before["theme"].clone();
    assert_eq!(after, before);
}

#[test]
fn startup_must_name_a_saved_profile() {
    let tmp = tempfile::tempdir().unwrap();
    saved(tmp.path());
    let e = env(tmp.path());
    cli(&e, &["profile", "add", "--name", "Aider", "--command", "aider"]);
    assert_eq!(cli(&e, &["settings", "set", "startup", "aider"]).0, 0);
    cli(&e, &["profile", "remove", "codex"]);
    assert_eq!(cli(&e, &["settings", "set", "startup", "codex"]).0, 2);
}

#[test]
fn settings_get_reports_unset_and_unknown_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let e = env(tmp.path());
    let (code, _, err) = cli(&e, &["settings", "get", "theme"]);
    assert_eq!(code, 1);
    assert!(err.contains("isn't set"));
    assert_eq!(cli(&e, &["settings", "get", "colour"]).0, 2);
    assert_eq!(cli(&e, &["settings"]).1.trim(), "{}");
}

#[test]
fn settings_keys_and_path() {
    let tmp = tempfile::tempdir().unwrap();
    let e = env(tmp.path());
    let keys = cli(&e, &["settings", "keys"]).1;
    for (k, _) in KEYS {
        assert!(keys.contains(k));
    }
    assert!(keys.contains("solarized-dark"));
    assert_eq!(cli(&e, &["settings", "path"]).1.trim(), tmp.path().join("settings.json").to_string_lossy());
}

#[test]
fn broken_settings_files_are_reported_not_overwritten() {
    let tmp = tempfile::tempdir().unwrap();
    let e = env(tmp.path());
    std::fs::write(tmp.path().join("settings.json"), "{oops").unwrap();
    let (code, _, err) = cli(&e, &["settings", "set", "theme", "nord"]);
    assert_eq!(code, 1);
    assert!(err.contains("can't read settings.json"));
    std::fs::write(tmp.path().join("settings.json"), "[1]").unwrap();
    assert_eq!(cli(&e, &["settings"]).0, 1);
    assert_eq!(std::fs::read_to_string(tmp.path().join("settings.json")).unwrap(), "[1]");
}

#[test]
fn no_config_dir_is_an_error() {
    let e = Env { url: None, token: None, config_dir: None, cwd: PathBuf::from("."), input: None, tab_id: None };
    assert_eq!(cli(&e, &["settings"]).0, 1);
    assert_eq!(cli(&e, &["settings", "path"]).0, 1);
}

#[test]
fn sandbox_settings_and_status() {
    let tmp = tempfile::tempdir().unwrap();
    let e = env(tmp.path());
    assert_eq!(cli(&e, &["settings", "set", "requireSandbox", "true"]).0, 0);
    assert_eq!(cli(&e, &["settings", "set", "mcp-server", "off"]).0, 0);
    assert_eq!(read(tmp.path())["requireSandbox"], true);
    assert_eq!(read(tmp.path())["mcpServer"], false);
    let (code, out, _) = cli(&e, &["sandbox", "status", "--json"]);
    assert_eq!(code, 0);
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!((v["requireSandbox"].clone(), v["mcpServer"].clone()), (json!(true), json!(false)));
    assert!(v.get("sbx").is_some() && v.get("sbxVersion").is_some());
    let (_, text, _) = cli(&e, &["sandbox", "status"]);
    assert!(
        text.contains("Docker Sandboxes:")
            && text.contains("Agents must run in a sandbox: yes")
            && text.contains("MCP server: off")
    );
}

#[test]
fn sandbox_rule_commands_check_their_arguments() {
    let tmp = tempfile::tempdir().unwrap();
    let e = env(tmp.path());
    for args in [
        &["sandbox"][..],
        &["sandbox", "fly"],
        &["sandbox", "allow"],
        &["sandbox", "allow", "a", "b"],
        &["sandbox", "block", "--all"],
        &["sandbox", "remove", "$(x)"],
        &["sandbox", "rules", "x"],
    ] {
        assert_eq!(cli(&e, args).0, 2, "{args:?}");
    }
    assert!(cli(&e, &["help"]).1.contains("sandbox allow|block <host>"));
}
