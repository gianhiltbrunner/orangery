use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::*;
use crate::agents::BUILTIN_PROFILES;

fn env(dir: &Path) -> Env {
    Env {
        url: None,
        token: None,
        config_dir: Some(dir.to_path_buf()),
        cwd: dir.to_path_buf(),
        input: None,
        tab_id: None,
    }
}

/// Runs `orangery <args>` and returns (exit code, stdout, stderr).
fn cli(env: &Env, args: &[&str]) -> (i32, String, String) {
    let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(&args, env, &mut out, &mut err);
    (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
}

fn read(dir: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join("settings.json")).unwrap()).unwrap()
}

/// A settings file as the app writes it: built-in profiles, Claude on.
fn saved(dir: &Path) {
    let profiles: Vec<Value> = BUILTIN_PROFILES
        .iter()
        .map(|id| json!({ "id": id, "name": id, "command": if *id == "shell" { "" } else { id }, "resume": "", "enabled": *id == "claude" }))
        .collect();
    let data = json!({ "profiles": profiles, "startup": null, "theme": "system", "uiScale": 100, "builtins": BUILTIN_PROFILES });
    crate::settings::save(dir, "settings", &data).unwrap();
}

#[test]
fn only_known_commands_are_cli_calls() {
    let args = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    for yes in [
        &["open", "x"][..],
        &["status"],
        &["settings"],
        &["profile", "list"],
        &["help"],
        &["--help"],
        &["-h"],
        &["--version"],
    ] {
        assert!(is_cli(&args(yes)), "{yes:?}");
    }
    // No arguments, or what macOS and dev tools pass, starts the app.
    for no in [&[][..], &["-psn_0_12345"], &["--some-flag"], &["unknown"], &["Open"]] {
        assert!(!is_cli(&args(no)), "{no:?}");
    }
}

#[test]
fn help_and_version() {
    let tmp = tempfile::tempdir().unwrap();
    let (code, out, _) = cli(&env(tmp.path()), &["help"]);
    assert_eq!(code, 0);
    assert!(out.starts_with("Usage: orangery"));
    for cmd in ["open", "selection", "status", "settings set", "profile add", "--aws <profile>:<region>", "--no-aws"] {
        assert!(out.contains(cmd), "{cmd}");
    }
    assert_eq!(cli(&env(tmp.path()), &["--help"]).1, out);
    let (code, out, _) = cli(&env(tmp.path()), &["--version"]);
    assert_eq!((code, out.trim()), (0, format!("orangery {}", env!("CARGO_PKG_VERSION")).as_str()));
}

#[test]
fn unknown_commands_and_arguments_are_usage_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let e = env(tmp.path());
    for args in [
        &["settings", "frobnicate"][..],
        &["settings", "set", "theme"],
        &["settings", "set", "colour", "red"],
        &["settings", "keys", "extra"],
        &["profile"],
        &["profile", "fly"],
        &["selection", "extra"],
        &["status"],
        &["status", "sleeping"],
        &["open"],
        &["open", "a", "b"],
        &["open", "a", "--force"],
    ] {
        let (code, out, err) = cli(&e, args);
        assert_eq!(code, 2, "{args:?}: {err}");
        assert!(out.is_empty());
        assert!(err.starts_with("orangery: ") && err.contains("orangery help"), "{err}");
    }
}

#[test]
fn identifier_matches_tauri_config() {
    let conf: Value = serde_json::from_str(include_str!("../../../tauri.conf.json")).unwrap();
    assert_eq!(conf["identifier"], IDENTIFIER);
}

#[test]
fn default_config_dir_ends_in_the_identifier() {
    if let Some(dir) = default_config_dir() {
        // The old one until the app has moved it (see settings::migrate_config_dir).
        assert!(dir.ends_with(IDENTIFIER) || dir.ends_with(crate::settings::OLD_IDENTIFIER), "{dir:?}");
    }
}

/// Each command `dispatch` matches is a CLI call, never an app start.
#[test]
fn every_command_is_recognised_as_a_cli_call() {
    // A Windows checkout may have CRLF line endings.
    let src = include_str!("../mod.rs").replace("\r\n", "\n");
    let body = &src[src.find("fn dispatch(").unwrap()..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let mut found = 0;
    for line in body.lines() {
        if let Some(rest) = line.trim().strip_prefix("Some(\"") {
            let name = &rest[..rest.find('"').unwrap()];
            assert!(is_cli(&[name.to_string()]), "{name} would start the app instead of the CLI");
            found += 1;
        }
    }
    assert!(found >= 8, "found {found} commands in run()");
    assert!(is_cli(&["claude-session".to_string()]));
}

mod profile;
mod session;
mod settings;
