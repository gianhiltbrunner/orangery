use super::*;

const TAB: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
const ID: &str = "11111111-2222-4333-8444-555555555555";

#[test]
fn detects_the_agent_by_the_program_a_profile_runs() {
    let d = |c: &str| AgentKind::detect(c, None);
    assert_eq!(d("claude"), Some(AgentKind::Claude));
    assert_eq!(d("claude --model opus"), Some(AgentKind::Claude), "a user's own Claude profile");
    assert_eq!(d("  FOO=1 BAR=x /usr/local/bin/claude -c"), Some(AgentKind::Claude));
    assert_eq!(d(r"C:\Tools\Codex.EXE resume"), None, "case matters for the name");
    assert_eq!(d(r"C:\Tools\codex.exe resume"), Some(AgentKind::Codex));
    assert_eq!(d("'opencode' --continue"), Some(AgentKind::Opencode));
    assert_eq!(d("pi"), Some(AgentKind::Pi));
    for other in ["", "bash", "aider --model x", "claude-wrapper", "cd x && claude", "FOO=1"] {
        assert_eq!(d(other), None, "{other}");
    }
    assert_eq!(program("FOO=1 /x/y/aider --yes"), Some("aider"));
}

#[test]
fn an_explicit_agent_field_wins() {
    assert_eq!(AgentKind::detect("my-wrapper --x", Some("claude")), Some(AgentKind::Claude));
    assert_eq!(AgentKind::detect("claude", Some("none")), None);
    assert_eq!(AgentKind::detect("claude", Some("codex")), Some(AgentKind::Codex));
    assert_eq!(AgentKind::detect("claude", Some("")), Some(AgentKind::Claude), "empty: detect");
    assert!(valid_agent_field("none") && valid_agent_field("pi") && !valid_agent_field("bash"));
    assert_eq!(AGENTS, AgentKind::ALL.map(AgentKind::id));
}

#[test]
fn sandbox_names_and_logins_go_through_the_adapters() {
    assert_eq!(AgentKind::from_sandbox_agent("claude"), Some(AgentKind::Claude));
    assert_eq!(AgentKind::from_sandbox_agent("pi"), None, "sandboxes can't run pi");
    assert_eq!(AgentKind::from_sandbox_agent("shell"), None);
    assert!(login_of("claude").is_ok() && login_of("codex").is_err() && login_of("x").is_err());
    let tmp = tempfile::tempdir().unwrap();
    let token = format!("sk-ant-oat01-{}", "A1b2_-".repeat(10));
    let login = login_of("claude").unwrap();
    assert!(login.set(tmp.path(), "sk-ant-x\nEVIL=1").is_err());
    assert!(login.set(tmp.path(), "not-a-token-at-all-really").is_err());
    assert_eq!(sandbox_login(tmp.path(), "claude"), None, "nothing stored");
    login.set(tmp.path(), &format!("  {token}\n")).unwrap();
    let path = sandbox_login(tmp.path(), "claude").unwrap();
    assert_eq!(path, tmp.path().join("secrets/claude-login.env"), "where earlier versions kept it");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("CLAUDE_CODE_OAUTH_TOKEN={token}\n"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert_eq!(sandbox_login(tmp.path(), "codex"), None, "only Claude gets Claude's login");
    login.remove(tmp.path()).unwrap();
    login.remove(tmp.path()).unwrap();
    assert!(!path.exists());
}

#[test]
fn remembers_each_tabs_conversation_in_its_own_file() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(conversation(tmp.path(), TAB), None);
    record_conversation(tmp.path(), TAB, &ID.to_uppercase()).unwrap();
    assert_eq!(conversation(tmp.path(), &TAB.to_uppercase()).as_deref(), Some(ID));
    assert!(record_conversation(tmp.path(), "../../x", ID).is_err());
    assert!(record_conversation(tmp.path(), TAB, "$(evil)").is_err());
    std::fs::write(tmp.path().join("claude-sessions").join(TAB), "garbage").unwrap();
    assert_eq!(conversation(tmp.path(), TAB), None);
    prune_conversations(tmp.path(), std::time::Duration::ZERO);
    assert!(!tmp.path().join("claude-sessions").join(TAB).exists());
}

#[test]
fn the_file_is_the_one_copy_and_a_tabs_saved_copy_moves_into_it() {
    let tmp = tempfile::tempdir().unwrap();
    let other = "99999999-2222-4333-8444-555555555555";
    // Nothing anywhere: the tab's own id.
    assert_eq!(resume_conversation(Some(tmp.path()), TAB, None), TAB);
    assert_eq!(resume_conversation(Some(tmp.path()), TAB, Some("$(evil)")), TAB);
    // A tab saved by an earlier version: its copy is used and moved into the file.
    assert_eq!(resume_conversation(Some(tmp.path()), TAB, Some(&ID.to_uppercase())), ID);
    assert_eq!(conversation(tmp.path(), TAB).as_deref(), Some(ID));
    // From then on the file wins.
    assert_eq!(resume_conversation(Some(tmp.path()), TAB, Some(other)), ID);
    assert_eq!(resume_conversation(None, TAB, Some(other)), other);
    let env: std::collections::HashMap<_, _> = tab_env(Some(tmp.path()), Some(TAB), None).into_iter().collect();
    assert_eq!(env["ORANGERY_CLAUDE_SESSION"], ID);
    let settings = std::fs::read_to_string(&env["ORANGERY_CLAUDE_SETTINGS"]).unwrap();
    let hook = &serde_json::from_str::<serde_json::Value>(&settings).unwrap()["hooks"]["SessionStart"][0]["hooks"][0];
    assert_eq!(hook["command"], format!("\"$ORANGERY_BIN\" {HOOK_COMMAND}"));
    assert!(!tab_env(None, None, None).iter().any(|(k, _)| k == "ORANGERY_CLAUDE_SESSION"));
}

#[test]
fn reads_the_conversation_from_a_hooks_input() {
    assert_eq!(
        conversation_from_hook(&format!(r#"{{"session_id":"{}","source":"clear"}}"#, ID.to_uppercase())).as_deref(),
        Some(ID)
    );
    for bad in ["", "{}", "not json", r#"{"session_id":"../../etc"}"#] {
        assert_eq!(conversation_from_hook(bad), None, "{bad}");
    }
}

#[test]
fn sandbox_mcp_configs_and_args() {
    let files: std::collections::HashMap<_, _> =
        sandbox_mcp_files("http://h:1/mcp", "tok").unwrap().into_iter().collect();
    let claude: serde_json::Value = serde_json::from_slice(&files["claude-mcp.json"]).unwrap();
    assert_eq!(claude["mcpServers"]["orangery"]["headers"]["Authorization"], "Bearer tok");
    let opencode: serde_json::Value = serde_json::from_slice(&files["opencode.json"]).unwrap();
    assert_eq!(opencode["mcp"]["orangery"]["url"], "http://h:1/mcp");
    let dir = Path::new("/d");
    assert_eq!(
        AgentKind::Claude.sandbox_mcp_args(dir, "u"),
        ["--mcp-config", &*dir.join("claude-mcp.json").to_string_lossy()]
    );
    assert_eq!(AgentKind::Codex.sandbox_mcp_args(dir, "u")[1], "mcp_servers.orangery.url=u");
    assert!(AgentKind::Opencode.sandbox_mcp_args(dir, "u").is_empty());
}

#[test]
fn writes_session_files_and_cleans_up() {
    let tmp = tempfile::tempdir().unwrap();
    let agents = Agents::new(4321, tmp.path(), Path::new("/app/Orangery"), Path::new("/config")).unwrap();
    let env: std::collections::HashMap<_, _> = agents.session_env("abc").unwrap().into_iter().collect();
    assert_eq!(env["ORANGERY_MCP_URL"], "http://127.0.0.1:4321/mcp");

    let claude: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&env["ORANGERY_MCP_CONFIG"]).unwrap()).unwrap();
    assert_eq!(claude["mcpServers"]["orangery"]["headers"]["Authorization"], "Bearer abc");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&env["ORANGERY_MCP_CONFIG"]).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    let opencode: serde_json::Value = serde_json::from_str(&env["ORANGERY_OPENCODE_CONFIG"]).unwrap();
    assert_eq!(opencode["mcp"]["servers"]["orangery"]["type"], "remote");
    assert!(!env["ORANGERY_OPENCODE_CONFIG"].contains("abc"), "token comes from the environment");
    assert!(Path::new(&env["ORANGERY_PI_EXTENSION"]).is_file());

    agents.end_session("abc");
    assert!(!Path::new(&env["ORANGERY_MCP_CONFIG"]).exists());
}

#[test]
fn sessions_get_separate_configs() {
    let tmp = tempfile::tempdir().unwrap();
    let agents = Agents::new(1, tmp.path(), Path::new("/app/Orangery"), Path::new("/config")).unwrap();
    let config = |token| {
        let env: std::collections::HashMap<_, _> = agents.session_env(token).unwrap().into_iter().collect();
        (env["ORANGERY_MCP_TOKEN"].clone(), env["ORANGERY_MCP_CONFIG"].clone())
    };
    let (ta, a) = config("a");
    let (tb, b) = config("b");
    assert_eq!((ta.as_str(), tb.as_str()), ("a", "b"));
    assert_ne!(a, b);
    agents.end_session("a");
    assert!(!Path::new(&a).exists() && Path::new(&b).exists());
    agents.end_session("a"); // already gone: no error
    agents.end_session("never-registered");
}

#[test]
fn pi_extension_matches_the_bundled_file() {
    let tmp = tempfile::tempdir().unwrap();
    // Created even when the folder doesn't exist yet; rewritten on each start.
    let dir = tmp.path().join("a/b");
    Agents::new(1, &dir, Path::new("/app/Orangery"), Path::new("/config")).unwrap();
    std::fs::write(dir.join("orangery-pi.ts"), "stale").unwrap();
    Agents::new(1, &dir, Path::new("/app/Orangery"), Path::new("/config")).unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("orangery-pi.ts")).unwrap(), PI_EXTENSION);
}

#[test]
fn unusable_folder_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("file");
    std::fs::write(&file, "").unwrap();
    assert!(Agents::new(1, &file, Path::new("/app/Orangery"), Path::new("/config")).is_err());
}

#[test]
fn sessions_get_the_cli_on_path() {
    let tmp = tempfile::tempdir().unwrap();
    let agents = Agents::new(1, tmp.path(), Path::new("/app/Orangery"), Path::new("/config")).unwrap();
    let env: std::collections::HashMap<_, _> = agents.session_env("a").unwrap().into_iter().collect();
    assert_eq!(env["ORANGERY_BIN"], Path::new("/app/Orangery").to_string_lossy());
    assert_eq!(env["ORANGERY_CONFIG_DIR"], Path::new("/config").to_string_lossy());
    assert_eq!(env["EDITOR"], "orangery edit --wait");
    let first = std::env::split_paths(&env["PATH"]).next().unwrap();
    assert_eq!(first, tmp.path().join("bin"));
    #[cfg(unix)]
    assert!(tmp.path().join("bin/orangery").is_file());
    #[cfg(windows)]
    assert!(tmp.path().join("bin/orangery.cmd").is_file());
}

#[test]
fn path_keeps_the_rest_once_and_tolerates_none() {
    let tmp = tempfile::tempdir().unwrap();
    let agents = Agents::new(1, tmp.path(), Path::new("/app/Orangery"), Path::new("/config")).unwrap();
    let bin = tmp.path().join("bin");
    let path =
        std::env::join_paths([bin.clone(), PathBuf::from("/usr/bin"), bin.clone(), PathBuf::from("/bin")]).unwrap();
    let out: Vec<PathBuf> = std::env::split_paths(&agents.path_with_bin(Some(path))).collect();
    assert_eq!(out, [bin.clone(), PathBuf::from("/usr/bin"), PathBuf::from("/bin")]);
    let out: Vec<PathBuf> = std::env::split_paths(&agents.path_with_bin(None)).collect();
    assert_eq!(out, [bin]);
}

#[cfg(unix)]
#[test]
fn the_launcher_runs_the_executable_with_all_arguments() {
    let tmp = tempfile::tempdir().unwrap();
    // A stand-in "app" (with a quote in its path) that prints its arguments.
    let app_dir = tmp.path().join("it's here");
    std::fs::create_dir(&app_dir).unwrap();
    let exe = app_dir.join("Orangery");
    std::fs::write(&exe, "#!/bin/sh\nfor a in \"$@\"; do echo \"[$a]\"; done\nexit 3\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    Agents::new(1, tmp.path(), &exe, Path::new("/config")).unwrap();
    let out = std::process::Command::new(tmp.path().join("bin/orangery")).args(["open", "a b.md:3"]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "[open]\n[a b.md:3]\n");
    assert_eq!(out.status.code(), Some(3), "exit code passes through");
}
