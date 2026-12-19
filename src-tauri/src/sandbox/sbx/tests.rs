use super::*;
use std::path::PathBuf;

/// An absolute host folder on this platform: `/w/repo` here, `C:\w\repo` on Windows.
fn w(path: &str) -> PathBuf {
    if cfg!(windows) { PathBuf::from(format!("C:{}", path.replace('/', "\\"))) } else { PathBuf::from(path) }
}

fn ws(path: &str) -> String {
    w(path).to_string_lossy().into_owned()
}

fn spec(agent: &str, args: &[&str]) -> SandboxSpec {
    SandboxSpec {
        provider: "sbx".into(),
        agent: agent.into(),
        args: args.iter().map(|s| (*s).to_owned()).collect(),
        name: "orangery-0c07269b".into(),
        allow: vec![],
        deny: vec![],
        inject: false,
        mcp: false,
        aws: None,
        mounts: vec![],
    }
}

#[test]
fn builds_sbx_run_with_name_agent_folder_and_args() {
    // Attaches by name (prepare created it with its agent and folder).
    let argv = sbx_argv(Path::new("/opt/homebrew/bin/sbx"), &spec("claude", &["--continue"]), &w("/w/repo")).unwrap();
    assert_eq!(argv, ["/opt/homebrew/bin/sbx", "run", "--name", "orangery-0c07269b", "--", "--continue"]);
    // No args: no `--`.
    let argv = sbx_argv(Path::new("sbx"), &spec("shell", &[]), &w("/w/repo")).unwrap();
    assert_eq!(argv, ["sbx", "run", "--name", "orangery-0c07269b"]);
    // Creating names the agent and the folder.
    let create = create_args(&spec("claude", &[]), &w("/w/repo"), None).unwrap();
    assert_eq!(create, ["create", "--name", "orangery-0c07269b", "claude", &ws("/w/repo")]);
}

#[test]
fn args_are_passed_as_they_are_never_through_a_shell() {
    let argv = sbx_argv(Path::new("sbx"), &spec("codex", &["resume", "--last", "$(rm -rf ~)"]), &w("/w")).unwrap();
    assert_eq!(argv.last().unwrap(), "$(rm -rf ~)");
}

#[test]
fn refuses_unknown_providers_agents_names_and_relative_folders() {
    let sbx = Path::new("sbx");
    let mut s = spec("claude", &[]);
    s.provider = "docker".into();
    assert!(sbx_argv(sbx, &s, &w("/w")).is_err());
    assert!(sbx_argv(sbx, &spec("aider", &[]), &w("/w")).is_err());
    assert!(sbx_argv(sbx, &spec("--privileged", &[]), &w("/w")).is_err());
    assert!(sbx_argv(sbx, &spec("claude", &[]), Path::new("relative")).is_err());
    for name in
        ["", "orangery-", "other-name", "orangery-ABC", "orangery-a b", "--rm", &format!("orangery-{}", "a".repeat(60))]
    {
        let mut s = spec("claude", &[]);
        s.name = name.into();
        assert!(sbx_argv(sbx, &s, &w("/w")).is_err(), "{name:?}");
    }
}

#[test]
fn finds_sbx_on_the_given_path_first() {
    let tmp = tempfile::tempdir().unwrap();
    let exe = tmp.path().join(EXE);
    std::fs::write(&exe, "").unwrap();
    let path = std::env::join_paths([tmp.path()]).unwrap();
    assert_eq!(find_sbx(Some(path)), Some(exe));
}

#[cfg(unix)]
#[test]
fn version_reads_the_first_line_and_gives_up_on_hangs() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let good = tmp.path().join("good");
    std::fs::write(&good, "#!/bin/sh\necho\necho 'sbx v0.60.1'\necho more\n").unwrap();
    std::fs::set_permissions(&good, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(version(&good).as_deref(), Some("sbx v0.60.1"));
    let hang = tmp.path().join("hang");
    std::fs::write(&hang, "#!/bin/sh\nexec sleep 30\n").unwrap();
    std::fs::set_permissions(&hang, std::fs::Permissions::from_mode(0o755)).unwrap();
    let started = std::time::Instant::now();
    assert_eq!(version(&hang), None);
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(version(&tmp.path().join("missing")), None);
}

#[test]
fn policy_commands_refuse_bad_input_before_running_anything() {
    assert!(policy_set(true, "--all", None).unwrap_err().contains("not a host"));
    assert!(policy_set(true, "ok.example", Some("not-ours")).unwrap_err().contains("bad sandbox name"));
    assert!(policy_remove("x y").unwrap_err().contains("not a host"));
    let mut s = spec("claude", &[]);
    s.allow = vec!["good.example".into(), "--evil".into()];
    assert!(prepare(&s, &w("/w"), None).unwrap_err().contains("not a host"));
    // Bad specs never reach sbx either.
    assert!(prepare(&spec("aider", &[]), &w("/w"), None).is_err());
}

fn injection(dir: &Path, mcp: bool) -> Injection {
    Injection { dir: dir.to_path_buf(), port: 47_123, token: "ab".repeat(16), mcp, aws: None }
}

// Paths inside the (Linux) sandbox: how sbx maps a Windows host folder there
// isn't verified yet, so this runs on Unix hosts only.
#[cfg(unix)]
#[test]
fn create_mounts_orangerys_folder_read_only_with_env_and_run_puts_mcp_args_first() {
    let inj = injection(Path::new("/data/sbx/t1"), true);
    let create = create_args(&spec("claude", &[]), Path::new("/w"), Some(&inj)).unwrap();
    assert_eq!(&create[..3], ["create", "--name", "orangery-0c07269b"]);
    assert_eq!(&create[create.len() - 3..], ["claude", "/w", "/data/sbx/t1:ro"]);
    assert!(create.windows(2).any(|w| w[0] == "-e" && w[1] == "EDITOR=/data/sbx/t1/orangery edit --wait"));
    let argv = sbx_argv_with(Path::new("sbx"), &spec("claude", &["--continue"]), Path::new("/w"), Some(&inj)).unwrap();
    assert_eq!(
        argv,
        [
            "sbx",
            "run",
            "--name",
            "orangery-0c07269b",
            "--",
            "--mcp-config",
            "/data/sbx/t1/claude-mcp.json",
            "--continue"
        ]
    );
    let argv =
        sbx_argv_with(Path::new("sbx"), &spec("shell", &[]), Path::new("/w"), Some(&injection(Path::new("/d"), true)))
            .unwrap();
    assert_eq!(argv, ["sbx", "run", "--name", "orangery-0c07269b"]);
}

mod folders_and_env_files {
    use super::*;

    fn spec(mounts: Vec<Mount>) -> SandboxSpec {
        SandboxSpec {
            provider: "sbx".into(),
            agent: "claude".into(),
            args: vec![],
            name: "orangery-abc".into(),
            allow: vec![],
            deny: vec![],
            inject: false,
            mcp: false,
            aws: None,
            mounts,
        }
    }

    #[test]
    fn extra_folders_are_read_only_unless_writable() {
        let tmp = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(tmp.path()).unwrap();
        let (docs, out) = (base.join("docs"), base.join("out"));
        std::fs::create_dir(&docs).unwrap();
        std::fs::create_dir(&out).unwrap();
        let m = |p: &Path, write| Mount { path: p.to_string_lossy().into_owned(), write };
        let args = create_args(&spec(vec![m(&docs, false), m(&out, true)]), &w("/w/repo"), None).unwrap();
        assert_eq!(
            args[args.len() - 3..],
            [ws("/w/repo"), format!("{}:ro", docs.display()), out.to_string_lossy().into_owned()]
        );
    }

    #[test]
    fn refuses_folders_that_are_missing_too_broad_or_unsafe_for_sbx() {
        let tmp = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::write(base.join("file"), "").unwrap();
        let mut cases = vec![
            ("relative/path".to_string(), "full path"),
            (base.join("missing").to_string_lossy().into_owned(), "no such folder"),
            (base.join("file").to_string_lossy().into_owned(), "not a folder"),
            (base.to_string_lossy().into_owned(), "too broad"),
        ];
        // Windows can't name a folder "a:b", and its root is a drive.
        if cfg!(unix) {
            let odd = base.join("a:b");
            std::fs::create_dir(&odd).unwrap();
            cases.push((odd.to_string_lossy().into_owned(), "':'"));
            cases.push(("/".to_string(), "too broad"));
        }
        for (path, why) in cases {
            let err = valid_mount(&path, Some(&base)).unwrap_err();
            assert!(err.contains(why), "{path}: {err}");
        }
        assert!(create_args(&spec(vec![Mount { path: "/nope/x".into(), write: false }]), &w("/w"), None).is_err());
    }

    #[test]
    fn a_login_env_file_is_given_on_attach_never_its_contents() {
        let path = Path::new("/config/secrets/login.env");
        let argv = sbx_argv_full(Path::new("/bin/sbx"), &spec(vec![]), &w("/w"), None, Some(path)).unwrap();
        assert_eq!(argv[..6], ["/bin/sbx", "run", "--name", "orangery-abc", "--env-file", &path.to_string_lossy()]);
        let argv = sbx_argv_full(Path::new("/bin/sbx"), &spec(vec![]), &w("/w"), None, None).unwrap();
        assert!(!argv.contains(&"--env-file".to_string()));
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn knows_its_background_service() {
        let args = |s: &str| s.split(' ').map(str::to_owned).collect::<Vec<_>>();
        assert!(is_service(&args("/opt/homebrew/bin/sbx daemon start")));
        assert!(!is_service(&args("sbx run --name x")));
        assert!(!is_service(&args("npm daemon")));
        assert!(!is_service(&[]));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn quitting_waits_for_removals_but_not_forever() {
        let started = std::time::Instant::now();
        let removing = Removing::new();
        wait_for_removals(Duration::from_millis(60));
        assert!(started.elapsed() >= Duration::from_millis(60));
        let done = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            drop(removing);
        });
        wait_for_removals(Duration::from_secs(20));
        assert!(started.elapsed() < Duration::from_secs(10));
        done.join().unwrap();
    }
}
