//! Runs the real executable as `orangery <command>`: it must answer and exit
//! without starting the app.

use std::path::Path;
use std::process::{Command, Output};

fn orangery(config: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_Orangery"))
        .args(args)
        .env("ORANGERY_CONFIG_DIR", config)
        .env_remove("ORANGERY_MCP_URL")
        .env_remove("ORANGERY_MCP_TOKEN")
        .output()
        .expect("run the executable")
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn version_and_help_print_and_exit() {
    let tmp = tempfile::tempdir().unwrap();
    let o = orangery(tmp.path(), &["--version"]);
    assert!(o.status.success());
    assert_eq!(stdout(&o).trim(), format!("orangery {}", env!("CARGO_PKG_VERSION")));
    let o = orangery(tmp.path(), &["help"]);
    assert!(o.status.success());
    assert!(stdout(&o).starts_with("Usage: orangery"));
}

#[test]
fn settings_round_trip_through_the_file() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(orangery(tmp.path(), &["settings", "set", "theme", "nord"]).status.success());
    assert!(orangery(tmp.path(), &["settings", "set", "ui-scale", "120"]).status.success());
    assert_eq!(stdout(&orangery(tmp.path(), &["settings", "get", "theme"])).trim(), "nord");
    let file: serde_json::Value =
        serde_json::from_slice(&std::fs::read(tmp.path().join("settings.json")).unwrap()).unwrap();
    assert_eq!(file, serde_json::json!({ "theme": "nord", "uiScale": 120 }));
}

#[test]
fn errors_exit_non_zero_with_a_message() {
    let tmp = tempfile::tempdir().unwrap();
    let o = orangery(tmp.path(), &["settings", "set", "theme", "neon"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("theme must be one of"));
    let o = orangery(tmp.path(), &["open", "a.rs"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("not inside a Orangery session"));
}
