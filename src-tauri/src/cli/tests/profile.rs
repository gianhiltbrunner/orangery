use super::*;
use crate::cli::profile::unique_id;

// --- profiles ---

#[test]
fn profile_add_appends_an_enabled_profile_with_a_readable_id() {
    let tmp = tempfile::tempdir().unwrap();
    saved(tmp.path());
    let e = env(tmp.path());
    let (code, out, _) = cli(
        &e,
        &["profile", "add", "--name", " My Agent ", "--command", " aider --yes ", "--resume", "aider --restore"],
    );
    assert_eq!((code, out.trim()), (0, "my-agent"));
    let p = read(tmp.path())["profiles"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(
        p,
        json!({ "id": "my-agent", "name": "My Agent", "command": "aider --yes", "resume": "aider --restore", "enabled": true, "sandbox": "host" })
    );
    // Same name again: a fresh id. Disabled on request. Plain shell allowed.
    let (_, out, _) = cli(&e, &["profile", "add", "--name", "My Agent", "--command", "", "--disabled"]);
    assert_eq!(out.trim(), "my-agent-2");
    let p = read(tmp.path())["profiles"].as_array().unwrap().last().unwrap().clone();
    assert_eq!((p["enabled"].clone(), p["command"].clone()), (json!(false), json!("")));
}

#[test]
fn profile_ids_never_reuse_built_in_ids() {
    let taken: Vec<String> = vec![];
    assert_eq!(unique_id("Claude", &taken), "claude-2");
    assert_eq!(unique_id("Shell", &taken), "shell-2");
    assert_eq!(unique_id("Ünïcode ✨", &taken), "n-code");
    assert_eq!(unique_id("!!!", &taken), "profile");
    assert_eq!(unique_id("a  b--c", &taken), "a-b-c");
    let taken = vec!["x".to_owned(), "x-2".to_owned()];
    assert_eq!(unique_id("X", &taken), "x-3");
}

#[test]
fn profile_add_needs_a_name_and_a_command() {
    let tmp = tempfile::tempdir().unwrap();
    saved(tmp.path());
    let e = env(tmp.path());
    let before = read(tmp.path());
    assert_eq!(cli(&e, &["profile", "add", "--command", "x"]).0, 2);
    assert_eq!(cli(&e, &["profile", "add", "--name", "  ", "--command", "x"]).0, 2);
    assert_eq!(cli(&e, &["profile", "add", "--name", "X"]).0, 2);
    assert_eq!(cli(&e, &["profile", "add", "--name"]).0, 2);
    assert_eq!(cli(&e, &["profile", "add", "--name", "X", "--command", "x", "--bogus"]).0, 2);
    assert_eq!(read(tmp.path()), before);
}

#[test]
fn profiles_need_a_file_the_app_has_saved() {
    let tmp = tempfile::tempdir().unwrap();
    let e = env(tmp.path());
    let (code, _, err) = cli(&e, &["profile", "add", "--name", "X", "--command", "x"]);
    assert_eq!(code, 1);
    assert!(err.contains("start it once"));
    assert!(!tmp.path().join("settings.json").exists());
}

#[test]
fn profile_list_shows_state_command_and_startup() {
    let tmp = tempfile::tempdir().unwrap();
    saved(tmp.path());
    let e = env(tmp.path());
    cli(&e, &["settings", "set", "startup", "claude"]);
    let out = cli(&e, &["profile", "list"]).1;
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), BUILTIN_PROFILES.len());
    assert!(lines[0].starts_with("on ") && lines[0].contains("claude") && lines[0].ends_with("(opens on start)"));
    assert!(lines[1].starts_with("off") && lines[1].contains("codex"));
    assert!(lines[4].contains("(shell)"));
    let json: Value = serde_json::from_str(&cli(&e, &["profile", "list", "--json"]).1).unwrap();
    assert_eq!(json.as_array().unwrap().len(), BUILTIN_PROFILES.len());
}

#[test]
fn profile_enable_disable_remove_by_id_or_name() {
    let tmp = tempfile::tempdir().unwrap();
    saved(tmp.path());
    let e = env(tmp.path());
    let enabled = |id: &str| {
        read(tmp.path())["profiles"].as_array().unwrap().iter().find(|p| p["id"] == id).map(|p| p["enabled"].clone())
    };
    assert_eq!(cli(&e, &["profile", "enable", "codex"]).0, 0);
    assert_eq!(enabled("codex"), Some(json!(true)));
    assert_eq!(cli(&e, &["profile", "disable", "CODEX"]).0, 0, "names match ignoring case");
    assert_eq!(enabled("codex"), Some(json!(false)));
    assert_eq!(cli(&e, &["profile", "remove", "pi"]).0, 0);
    assert_eq!(enabled("pi"), None);
    assert_eq!(cli(&e, &["profile", "remove", "pi"]).0, 2);
    assert_eq!(cli(&e, &["profile", "enable"]).0, 2);
    assert_eq!(cli(&e, &["profile", "enable", "a", "b"]).0, 2);
}

#[test]
fn disabling_or_removing_the_startup_profile_clears_startup() {
    let tmp = tempfile::tempdir().unwrap();
    saved(tmp.path());
    let e = env(tmp.path());
    cli(&e, &["settings", "set", "startup", "claude"]);
    cli(&e, &["profile", "enable", "claude"]);
    assert_eq!(read(tmp.path())["startup"], "claude");
    cli(&e, &["profile", "disable", "claude"]);
    assert_eq!(read(tmp.path())["startup"], Value::Null);
    cli(&e, &["settings", "set", "startup", "codex"]);
    cli(&e, &["profile", "remove", "codex"]);
    assert_eq!(read(tmp.path())["startup"], Value::Null);
}

#[test]
fn profile_edit_changes_only_given_fields() {
    let tmp = tempfile::tempdir().unwrap();
    saved(tmp.path());
    let e = env(tmp.path());
    assert_eq!(cli(&e, &["profile", "edit", "codex", "--command", " codex --full-auto ", "--name", "Codex!"]).0, 0);
    let p = read(tmp.path())["profiles"][1].clone();
    assert_eq!(
        (p["id"].clone(), p["name"].clone(), p["command"].clone()),
        (json!("codex"), json!("Codex!"), json!("codex --full-auto"))
    );
    assert_eq!(p["resume"], "");
    assert_eq!(cli(&e, &["profile", "edit", "codex"]).0, 2);
    assert_eq!(cli(&e, &["profile", "edit", "codex", "--name", ""]).0, 2);
    assert_eq!(cli(&e, &["profile", "edit", "codex", "--enabled", "x"]).0, 2);
    assert_eq!(cli(&e, &["profile", "edit", "nobody", "--name", "x"]).0, 2);
    assert_eq!(cli(&e, &["profile", "edit"]).0, 2);
}

#[test]
fn profile_edit_turns_mcp_on_and_off() {
    let tmp = tempfile::tempdir().unwrap();
    saved(tmp.path());
    let e = env(tmp.path());
    assert_eq!(cli(&e, &["profile", "edit", "claude", "--mcp", "off"]).0, 0);
    assert_eq!(read(tmp.path())["profiles"][0]["mcp"], false);
    assert!(!cli(&e, &["profile", "list"]).1.lines().next().unwrap().contains("[mcp]"));
    assert_eq!(cli(&e, &["profile", "edit", "claude", "--mcp", "on"]).0, 0);
    assert_eq!(read(tmp.path())["profiles"][0]["mcp"], true);
    assert!(cli(&e, &["profile", "list"]).1.lines().next().unwrap().contains("[mcp]"));
    let (code, _, err) = cli(&e, &["profile", "edit", "claude", "--mcp", "sometimes"]);
    assert_eq!(code, 2);
    assert!(err.contains("--mcp must be on or off"), "{err}");
}

#[test]
fn profile_sandbox_and_its_hosts() {
    let tmp = tempfile::tempdir().unwrap();
    saved(tmp.path());
    let e = env(tmp.path());
    assert_eq!(
        cli(
            &e,
            &[
                "profile",
                "edit",
                "codex",
                "--sandbox",
                "sbx",
                "--allow-host",
                "registry.npmjs.org",
                "--allow-host",
                "192.168.1.10:1234",
                "--deny-host",
                "*.example.com"
            ]
        )
        .0,
        0
    );
    let p = read(tmp.path())["profiles"][1].clone();
    assert_eq!(p["sandbox"], "sbx");
    assert_eq!(p["sandboxAllow"], json!(["registry.npmjs.org", "192.168.1.10:1234"]));
    assert_eq!(p["sandboxDeny"], json!(["*.example.com"]));
    assert!(cli(&e, &["profile", "list"]).1.lines().nth(1).unwrap().contains("[sandbox]"));
    // Moving a host between lists, and dropping it.
    cli(&e, &["profile", "edit", "codex", "--deny-host", "registry.npmjs.org"]);
    let p = read(tmp.path())["profiles"][1].clone();
    assert_eq!(
        (p["sandboxAllow"].clone(), p["sandboxDeny"].clone()),
        (json!(["192.168.1.10:1234"]), json!(["*.example.com", "registry.npmjs.org"]))
    );
    cli(&e, &["profile", "edit", "codex", "--unlist-host", "*.example.com", "--sandbox", "host"]);
    let p = read(tmp.path())["profiles"][1].clone();
    assert_eq!((p["sandbox"].clone(), p["sandboxDeny"].clone()), (json!("host"), json!(["registry.npmjs.org"])));
    // Bad input is refused before anything is written.
    let before = read(tmp.path());
    for args in [
        &["profile", "edit", "codex", "--allow-host", "--all"][..],
        &["profile", "edit", "codex", "--sandbox", "vm"],
        &["profile", "edit", "codex", "--deny-host", "a b"],
    ] {
        assert_eq!(cli(&e, args).0, 2, "{args:?}");
    }
    assert_eq!(read(tmp.path()), before);
    // add takes --sandbox too.
    let (_, id, _) = cli(&e, &["profile", "add", "--name", "Boxed", "--command", "claude", "--sandbox", "sbx"]);
    let added = read(tmp.path())["profiles"].as_array().unwrap().iter().find(|p| p["id"] == id.trim()).unwrap().clone();
    assert_eq!(added["sandbox"], "sbx");
}

#[test]
fn profile_folders_and_claude_login() {
    let tmp = tempfile::tempdir().unwrap();
    saved(tmp.path());
    let base = dunce::canonicalize(tmp.path()).unwrap();
    std::fs::create_dir_all(base.join("docs")).unwrap();
    std::fs::create_dir_all(base.join("out")).unwrap();
    let mut e = env(tmp.path());
    assert_eq!(cli(&e, &["profile", "edit", "claude", "--folder", "docs", "--folder", "out:rw"]).0, 0);
    let mounts = read(tmp.path())["profiles"][0]["sandboxMounts"].clone();
    assert_eq!(
        mounts,
        json!([
            { "path": base.join("docs").to_string_lossy(), "write": false },
            { "path": base.join("out").to_string_lossy(), "write": true }
        ])
    );
    assert_eq!(cli(&e, &["profile", "edit", "claude", "--unlist-folder", "docs"]).0, 0);
    assert_eq!(read(tmp.path())["profiles"][0]["sandboxMounts"].as_array().unwrap().len(), 1);
    assert_eq!(cli(&e, &["profile", "edit", "claude", "--folder", "missing"]).0, 2);
    assert_eq!(cli(&e, &["profile", "edit", "claude", "--folder", "/"]).0, 2);

    e.input = Some("not a token".into());
    assert_eq!(cli(&e, &["sandbox", "claude-login", "set"]).0, 2);
    e.input = Some(format!("sk-ant-oat01-{}\n", "x".repeat(40)));
    let (code, said, _) = cli(&e, &["sandbox", "claude-login", "set"]);
    assert_eq!((code, said.contains("Stored")), (0, true));
    assert!(crate::agents::sandbox_login(tmp.path(), "claude").is_some());
    assert!(cli(&e, &["sandbox", "status"]).1.contains("Claude login for sandboxes: stored"));
    assert_eq!(cli(&e, &["sandbox", "claude-login", "remove"]).0, 0);
    assert!(crate::agents::sandbox_login(tmp.path(), "claude").is_none());
    assert_eq!(cli(&e, &["sandbox", "codex-login", "remove"]).0, 2, "codex has no sandbox login");
}

#[test]
fn profile_agent_override() {
    let tmp = tempfile::tempdir().unwrap();
    saved(tmp.path());
    let e = env(tmp.path());
    let profile =
        |id: &str| read(tmp.path())["profiles"].as_array().unwrap().iter().find(|p| p["id"] == id).cloned().unwrap();
    let (code, id, _) =
        cli(&e, &["profile", "add", "--name", "Wrapped", "--command", "my-claude", "--agent", "claude"]);
    assert_eq!(code, 0);
    assert_eq!(profile(id.trim())["agent"], "claude");
    assert_eq!(cli(&e, &["profile", "edit", "Wrapped", "--agent", "none"]).0, 0);
    assert_eq!(profile(id.trim())["agent"], "none");
    assert_eq!(cli(&e, &["profile", "edit", "Wrapped", "--agent", "auto"]).0, 0);
    assert!(profile(id.trim()).get("agent").is_none(), "auto drops the field");
    let (code, _, err) = cli(&e, &["profile", "edit", "Wrapped", "--agent", "aider"]);
    assert_eq!(code, 2);
    assert!(err.contains("claude, codex, opencode, pi"), "{err}");
    assert_eq!(cli(&e, &["profile", "add", "--name", "X", "--command", "x", "--agent", "bash"]).0, 2);
    // `[mcp]` only for profiles that run an agent.
    cli(&e, &["profile", "add", "--name", "Opus", "--command", "claude --model opus"]);
    cli(&e, &["profile", "edit", "Opus", "--mcp", "on"]);
    cli(&e, &["profile", "edit", "Wrapped", "--mcp", "on"]);
    let list = cli(&e, &["profile", "list"]).1;
    let line = |name: &str| list.lines().find(|l| l.contains(name)).unwrap().to_owned();
    assert!(line("Opus").contains("[mcp]") && !line("Wrapped").contains("[mcp]"), "{list}");
}

#[test]
fn profile_aws_settings() {
    let tmp = tempfile::tempdir().unwrap();
    saved(tmp.path());
    let e = env(tmp.path());
    let aws = || {
        let p = read(tmp.path())["profiles"][0].clone();
        (p["awsProfiles"].clone(), p["awsDefault"].clone())
    };
    let entry = |p: &str, r: &str| json!({ "profile": p, "region": r });
    // Several profiles, one the default; --aws replaces the whole list.
    let args =
        ["profile", "edit", "claude", "--aws", "dev:eu-central-2", "--aws", "prod:us-east-1", "--aws-default", "prod"];
    assert_eq!(cli(&e, &args).0, 0);
    assert_eq!(aws(), (json!([entry("dev", "eu-central-2"), entry("prod", "us-east-1")]), json!("prod")));
    assert_eq!(cli(&e, &["profile", "edit", "claude", "--aws", "ops:eu-west-1"]).0, 2, "the default would be gone");
    assert_eq!(cli(&e, &["profile", "edit", "claude", "--aws", "ops:eu-west-1", "--aws-default", "ops"]).0, 0);
    assert_eq!(aws(), (json!([entry("ops", "eu-west-1")]), json!("ops")));
    assert_eq!(cli(&e, &["profile", "edit", "claude", "--no-aws"]).0, 0);
    assert_eq!(aws(), (json!([]), json!("")));
    // The single-profile flags from before still work.
    assert_eq!(
        cli(&e, &["profile", "edit", "claude", "--aws-profile", "bafu-agent-test", "--aws-region", "eu-central-2"]).0,
        0
    );
    assert_eq!(aws(), (json!([entry("bafu-agent-test", "eu-central-2")]), json!("")));
    assert_eq!(cli(&e, &["profile", "edit", "claude", "--aws-profile", "off"]).0, 0);
    assert_eq!(aws().0, json!([]));
    let too_many: Vec<String> =
        (0..=crate::aws::MAX_PROFILES).flat_map(|i| ["--aws".into(), format!("p{i}:eu-west-1")]).collect();
    let mut args: Vec<&str> = vec!["profile", "edit", "claude"];
    args.extend(too_many.iter().map(String::as_str));
    for args in [
        &args[..],
        &["profile", "edit", "claude", "--aws-profile", "--debug"],
        &["profile", "edit", "claude", "--aws-region", "EU Central"],
        &["profile", "edit", "claude", "--aws-region", "eu-west-1"],
        &["profile", "edit", "claude", "--aws", "dev"],
        &["profile", "edit", "claude", "--aws", "a]b:eu-west-1"],
        &["profile", "edit", "claude", "--aws", "dev:EU"],
        &["profile", "edit", "claude", "--aws-default", "a b"],
    ] {
        assert_eq!(cli(&e, args).0, 2, "{args:?}");
    }
    assert_eq!(aws().0, json!([]), "nothing saved from refused edits");
}

#[test]
fn settings_from_before_several_aws_profiles_move_to_the_list() {
    let tmp = tempfile::tempdir().unwrap();
    let data = json!({ "profiles": [
        { "id": "a", "name": "A", "command": "claude", "awsProfile": "dev-role", "awsRegion": "eu-west-1" },
        { "id": "b", "name": "B", "command": "claude", "awsProfile": "--debug", "awsRegion": "x" },
        { "id": "c", "name": "C", "command": "claude", "awsProfile": "", "awsRegion": "" },
    ] });
    crate::settings::save(tmp.path(), "settings", &data).unwrap();
    let e = env(tmp.path());
    let list: Value = serde_json::from_str(&cli(&e, &["profile", "list", "--json"]).1).unwrap();
    assert_eq!(list[0]["awsProfiles"], json!([{ "profile": "dev-role", "region": "eu-west-1" }]));
    assert_eq!(list[0]["awsDefault"], "");
    assert!(list[0].get("awsProfile").is_none() && list[0].get("awsRegion").is_none());
    assert_eq!((list[1]["awsProfiles"].clone(), list[2]["awsProfiles"].clone()), (json!([]), json!([])));
    // Editing the region of a migrated profile keeps its name.
    assert_eq!(cli(&e, &["profile", "edit", "a", "--aws-region", "eu-central-2"]).0, 0);
    assert_eq!(
        read(tmp.path())["profiles"][0]["awsProfiles"],
        json!([{ "profile": "dev-role", "region": "eu-central-2" }])
    );
}
