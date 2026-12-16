//! Tests against the real `sbx`: ignored by default (CI can't sign in to
//! Docker or nest VMs on macOS). Run them with `npm run test:sbx` after
//! `sbx login` and `sbx policy init balanced`. They use Orangery's own code
//! paths (detection, argv, PTY, policy commands) and clean up after themselves.

use super::*;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// `sbx`, or a clear failure saying what's missing.
fn sbx() -> PathBuf {
    find_sbx(std::env::var_os("PATH"))
        .expect("sbx isn't installed: brew trust docker/tap && brew install docker/tap/sbx")
}

/// A unique name for this run (`orangery-test-<random>`).
fn unique(prefix: &str) -> String {
    let mut b = [0u8; 4];
    getrandom::fill(&mut b).unwrap();
    format!("{prefix}{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>())
}

/// Removes a sandbox when the test ends, even if it fails.
struct Cleanup(String);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = run_sbx(&["rm", "--force", &self.0], Duration::from_secs(120));
    }
}

/// A folder under the home directory: sbx mounts host paths, and some
/// setups don't share the system temp dir with the VM.
fn workspace() -> tempfile::TempDir {
    let home = PathBuf::from(std::env::var_os("HOME").expect("HOME"));

    tempfile::Builder::new().prefix(".orangery-sbx-test-").tempdir_in(home).unwrap()
}

fn wait_for(what: &str, timeout: Duration, mut ok: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ok() {
        assert!(start.elapsed() < timeout, "timed out after {timeout:?} waiting for {what}");
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[test]
#[ignore = "needs a signed-in sbx; run with npm run test:sbx"]
fn sbx_live_detects_sbx_and_its_version() {
    let s = status();
    assert_eq!(s.sbx.as_deref(), Some(sbx().to_string_lossy().as_ref()));
    let v = s.sbx_version.expect("sbx version answered");
    assert!(!v.is_empty());
    eprintln!("sbx: {v}");
}

#[test]
#[ignore = "needs a signed-in sbx; run with npm run test:sbx"]
fn sbx_live_global_rules_round_trip() {
    let before = policy_list().expect("sbx policy ls (signed in? `sbx login`)");
    let host = format!("{}.example.com", unique("orangery-test-"));
    policy_set(true, &host, None).expect("allow");
    let with = policy_list().unwrap();
    let json: serde_json::Value = serde_json::from_str(&policy_json().unwrap()).expect("sbx policy ls --json");
    let added = json["rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["resources"][0] == host.as_str())
        .expect("listed in the JSON");
    assert_eq!((added["decision"].as_str(), added["scope"].as_str()), (Some("allow"), Some("global")));
    assert_eq!(added["provenance"]["created_via"].as_str(), Some("added"));
    policy_remove(&host).expect("remove");
    let after = policy_list().unwrap();
    assert!(with.contains(&host), "the new rule is listed:\n{with}");
    assert!(!after.contains(&host), "and gone after remove:\n{after}");
    assert!(!before.contains(&host));
}

/// The app's path: a PTY running `sbx run --name … shell <folder>`.
#[test]
#[ignore = "needs a signed-in sbx; run with npm run test:sbx"]
fn sbx_live_runs_a_tab_with_the_folder_at_the_same_path_live() {
    let dir = workspace();
    let folder = dunce::canonicalize(dir.path()).unwrap();
    let name = unique("orangery-test-");
    let _cleanup = Cleanup(name.clone());
    let spec = SandboxSpec {
        provider: "sbx".into(),
        agent: "shell".into(),
        args: vec![],
        name: name.clone(),
        allow: vec![],
        deny: vec![],
        inject: false,
        mcp: false,
        aws: None,
        mounts: vec![],
    };
    prepare(&spec, &folder, None).expect("create the sandbox");
    // Twice, as for a restored tab: an existing sandbox is fine.
    prepare(&spec, &folder, None).expect("prepare an existing sandbox");
    let argv = sbx_argv(&sbx(), &spec, &folder).unwrap();
    let ptys = crate::pty::PtyManager::default();
    let output = Arc::new(Mutex::new(Vec::<u8>::new()));
    let sink = output.clone();
    let (exited_tx, exited) = std::sync::mpsc::channel();
    let id = ptys
        .spawn(
            &argv,
            &folder,
            &[],
            120,
            30,
            move |b| sink.lock().unwrap().extend(b),
            move || {
                let _ = exited_tx.send(());
            },
        )
        .expect("spawn sbx run");
    let text = || String::from_utf8_lossy(&output.lock().unwrap()).into_owned();

    // The shell is up once arithmetic comes back evaluated (the typed text
    // itself would only show the expression). First runs pull an image.
    wait_for("a shell in the sandbox", Duration::from_secs(600), || {
        let _ = ptys.write(id, b"echo ORANGERY_$((6*7))_OK\r");
        std::thread::sleep(Duration::from_millis(750));
        text().contains("ORANGERY_42_OK")
    });
    // Written inside, at what the sandbox calls the current folder...
    ptys.write(id, b"pwd > orangery-pwd.txt && uname -s > orangery-uname.txt\r").unwrap();
    let pwd_file = folder.join("orangery-pwd.txt");
    // ...shows up on the host right away (live mount, not a copy).
    wait_for("the file on the host", Duration::from_secs(30), || {
        std::fs::read_to_string(&pwd_file).is_ok_and(|s| !s.trim().is_empty())
    });
    assert_eq!(std::fs::read_to_string(&pwd_file).unwrap().trim(), folder.to_string_lossy(), "same path inside");
    wait_for("uname", Duration::from_secs(10), || folder.join("orangery-uname.txt").exists());
    let kernel = std::fs::read_to_string(folder.join("orangery-uname.txt")).unwrap();
    assert_eq!(kernel.trim(), "Linux", "runs in the sandbox's Linux VM, not on the host");
    // Nothing outside the folder: the home directory's other files aren't there.
    let home = std::env::var("HOME").unwrap();
    ptys.write(id, format!("ls {home} > orangery-home.txt 2>&1; echo done >> orangery-home.txt\r").as_bytes()).unwrap();
    wait_for("the home listing", Duration::from_secs(10), || {
        std::fs::read_to_string(folder.join("orangery-home.txt")).is_ok_and(|s| s.contains("done"))
    });
    let listing = std::fs::read_to_string(folder.join("orangery-home.txt")).unwrap();
    assert!(!listing.contains("Library") && !listing.contains("Documents"), "home isn't mounted:\n{listing}");

    ptys.write(id, b"exit\r").unwrap();
    let _ = exited.recv_timeout(Duration::from_secs(60));
    ptys.kill(id);
}

/// Per-agent rules: `prepare` creates the sandbox and sets its own rules.
#[test]
#[ignore = "needs a signed-in sbx; run with npm run test:sbx"]
fn sbx_live_prepares_a_sandbox_with_its_own_rules() {
    let dir = workspace();
    let folder = dunce::canonicalize(dir.path()).unwrap();
    let name = unique("orangery-test-");
    let _cleanup = Cleanup(name.clone());
    let allowed = format!("{}.example.com", unique("orangery-allow-"));
    let spec = SandboxSpec {
        provider: "sbx".into(),
        agent: "shell".into(),
        args: vec![],
        name: name.clone(),
        allow: vec![allowed.clone()],
        deny: vec!["blocked.example.com".into()],
        inject: false,
        mcp: false,
        aws: None,
        mounts: vec![],
    };
    prepare(&spec, &folder, None).expect("create the sandbox and set its rules");
    let listed = run_sbx(&["ls"], Duration::from_secs(30)).expect("sbx ls");
    assert!(listed.contains(&name), "the sandbox exists:\n{listed}");
    // Its rules apply to it...
    let own = sandbox_policy_list(&name).expect("sbx policy ls --wide <sandbox>");
    assert!(own.contains(&allowed), "the allow rule applies to the sandbox:\n{own}");
    assert!(own.contains("blocked.example.com"), "so does the deny rule:\n{own}");
    // ...and to it only: the global listing shows every rule, with the
    // scope in its APPLIES TO column.
    let global = policy_list().unwrap();
    let row = global.lines().find(|l| l.contains(&allowed)).expect("listed");
    assert!(row.contains(&format!("sandbox:{name}")), "scoped to the sandbox, not global:\n{row}");
    assert!(!row.split_whitespace().any(|w| w == "all"), "not for all sandboxes:\n{row}");
    // Preparing again (a restored tab) works too.
    prepare(&spec, &folder, None).expect("prepare again");
    // And removing it as the app does when its tab closes.
    remove(&name).unwrap();
    wait_for("the sandbox to be removed", Duration::from_secs(120), || {
        run_sbx(&["ls"], Duration::from_secs(30)).is_ok_and(|l| !l.contains(&name))
    });
}

/// Orangery inside a sandbox: a real MCP server on the host, a sandbox with
/// the injected folder, and the `orangery` script talking to it.
#[test]
#[ignore = "needs a signed-in sbx; run with npm run test:sbx"]
fn sbx_live_injected_orangery_reaches_the_host() {
    use crate::mcp;
    #[derive(Default)]
    struct Host {
        opened: Mutex<Vec<PathBuf>>,
        statuses: Mutex<Vec<(String, Option<String>)>>,
        edits: Mutex<Vec<(PathBuf, Option<tokio::sync::oneshot::Sender<()>>)>>,
        requests: Mutex<Vec<(Option<String>, String)>>,
    }
    impl mcp::Host for Host {
        fn selection(&self, _: &mcp::Client) -> Option<mcp::Selection> {
            Some(mcp::Selection { path: "/x/a.rs".into(), start: Some(1), end: Some(2), text: "SELECTED_TEXT".into() })
        }
        fn open_file(&self, _: &mcp::Client, path: &Path, _: Option<u32>, _: Option<u32>, _: bool) {
            self.opened.lock().unwrap().push(path.to_path_buf());
        }
        fn status(&self, _: &mcp::Client, state: &str, message: Option<&str>) {
            self.statuses.lock().unwrap().push((state.into(), message.map(str::to_owned)));
        }
        fn edit_file(&self, _: &mcp::Client, path: &Path, done: tokio::sync::oneshot::Sender<()>) {
            self.edits.lock().unwrap().push((path.to_path_buf(), Some(done)));
        }
        fn request_access(&self, client: &mcp::Client, host: &str, _: &str) {
            self.requests.lock().unwrap().push((client.sandbox.clone(), host.to_owned()));
        }
    }

    let dir = workspace();
    let folder = dunce::canonicalize(dir.path()).unwrap();
    std::fs::write(folder.join("notes.md"), "hello").unwrap();
    let host = Arc::new(Host::default());
    let registry = Arc::new(mcp::Registry::default());
    let port = mcp::serve(registry.clone(), host.clone()).unwrap();
    let name = unique("orangery-test-");
    let _cleanup = Cleanup(name.clone());
    let files = workspace();
    let inj = Injection {
        dir: dunce::canonicalize(files.path()).unwrap().join("tab"),
        port,
        token: mcp::new_token(),
        mcp: true,
        aws: None,
    };
    registry.register_with(
        &inj.token,
        mcp::Client { session: 3, folder: folder.clone(), window: "main".into(), sandbox: Some(name.clone()) },
    );
    let spec = SandboxSpec {
        provider: "sbx".into(),
        agent: "shell".into(),
        args: vec![],
        name: name.clone(),
        allow: vec![],
        deny: vec![],
        inject: true,
        mcp: true,
        aws: None,
        mounts: vec![],
    };
    prepare(&spec, &folder, Some(&inj)).expect("create with Orangery's folder, env and port rule");
    let script = inj.dir.join("orangery").to_string_lossy().into_owned();
    let exec = |cmd: &str| run_sbx(&["exec", &name, "sh", "-c", cmd], Duration::from_secs(120));

    // $EDITOR is Orangery's script, and the folder is read-only inside.
    let editor = exec("echo \"$EDITOR\"").unwrap();
    assert_eq!(editor.trim(), format!("{script} edit --wait"));
    assert!(exec(&format!("touch {}/x", inj.dir.display())).is_err(), "Orangery's folder is read-only in the sandbox");
    // Status, open and selection reach the host.
    exec(&format!("{script} status attention 'Allow edit?'")).expect("orangery status");
    assert_eq!(*host.statuses.lock().unwrap(), [("attention".to_string(), Some("Allow edit?".to_string()))]);
    exec(&format!("cd {} && {script} open notes.md", folder.display())).expect("orangery open");
    assert_eq!(*host.opened.lock().unwrap(), [folder.join("notes.md")]);
    let selection = exec(&format!("{script} selection")).expect("orangery selection");
    assert!(selection.contains("SELECTED_TEXT"), "{selection}");
    // edit --wait (git's $EDITOR) returns only once the user is done.
    let (tx, rx) = std::sync::mpsc::channel();
    let (n, s, f) = (name.clone(), script.clone(), folder.clone());
    std::thread::spawn(move || {
        let r = run_sbx(
            &["exec", &n, "sh", "-c", &format!("cd {} && {s} edit --wait notes.md", f.display())],
            Duration::from_secs(120),
        );
        tx.send(r).unwrap();
    });
    let done = {
        let start = Instant::now();
        loop {
            if let Some((p, d)) = host.edits.lock().unwrap().first_mut() {
                assert_eq!(*p, folder.join("notes.md"));
                break d.take().unwrap();
            }
            assert!(start.elapsed() < Duration::from_secs(60), "the edit reached the host");
            std::thread::sleep(Duration::from_millis(200));
        }
    };
    assert!(rx.recv_timeout(Duration::from_secs(2)).is_err(), "still waiting for Done");
    done.send(()).unwrap();
    rx.recv_timeout(Duration::from_secs(60)).expect("returns after Done").expect("edit succeeded");
    // The app's own path: a PTY attached with `sbx run … <files>:ro`.
    let argv = sbx_argv_with(&sbx(), &spec, &folder, Some(&inj)).unwrap();
    let ptys = crate::pty::PtyManager::default();
    let output = Arc::new(Mutex::new(Vec::<u8>::new()));
    let sink = output.clone();
    let id = ptys.spawn(&argv, &folder, &[], 120, 30, move |b| sink.lock().unwrap().extend(b), || {}).expect("sbx run");
    wait_for("the attached shell", Duration::from_secs(300), || {
        let _ = ptys.write(id, b"\"$ORANGERY_BIN\" status busy 'from the tab' && echo ORANGERY_$((6*7))_TAB\r");
        std::thread::sleep(Duration::from_millis(750));
        String::from_utf8_lossy(&output.lock().unwrap()).contains("ORANGERY_42_TAB")
    });
    assert!(host.statuses.lock().unwrap().contains(&("busy".to_string(), Some("from the tab".to_string()))));
    let _ = ptys.write(id, b"exit\r");
    ptys.kill(id);
    // The agent learns it's sandboxed and asks for a blocked host over MCP;
    // the user's "Allow" (sandbox_allow) opens it for this sandbox.
    let mcp_call = |body: &str| {
        exec(&format!(
            "curl -s -H 'Authorization: Bearer {}' -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' --data '{body}' $(cat {}/url)/mcp",
            inj.token,
            inj.dir.display()
        ))
        .unwrap()
    };
    let init = mcp_call(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
    assert!(init.contains(&format!("Docker Sandbox ({name})")), "{init}");
    let asked = mcp_call(
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"request_access","arguments":{"host":"example.org","reason":"docs"}}}"#,
    );
    assert!(asked.contains("Asked the user"), "{asked}");
    assert_eq!(*host.requests.lock().unwrap(), [(Some(name.clone()), "example.org".to_string())]);
    let fetch = || exec("curl -s -o /dev/null -m 20 -w '%{http_code}' https://example.org/").unwrap_or_default();
    let before = fetch();
    assert_ne!(before.trim(), "200", "blocked until allowed (got {before})");
    policy_set(true, "example.org", Some(&name)).expect("allow for this sandbox");
    wait_for("example.org to become reachable", Duration::from_secs(30), || fetch().trim() == "200");
    // A wrong token is refused (the server checks it, not just the proxy).
    let refused = exec(&format!("curl -s -o /dev/null -w '%{{http_code}}' -X POST -H 'Authorization: Bearer {}' --data '{{}}' $(cat {}/url)/status", "0".repeat(32), inj.dir.display())).unwrap();
    assert_eq!(refused.trim(), "401");
}

/// With Orangery's MCP server off nothing is injected: no folder, no rule.
#[test]
#[ignore = "needs a signed-in sbx; run with npm run test:sbx"]
fn sbx_live_without_injection_the_sandbox_gets_nothing_from_orangery() {
    let dir = workspace();
    let folder = dunce::canonicalize(dir.path()).unwrap();
    let name = unique("orangery-test-");
    let _cleanup = Cleanup(name.clone());
    let spec = SandboxSpec {
        provider: "sbx".into(),
        agent: "shell".into(),
        args: vec![],
        name: name.clone(),
        allow: vec!["example.org".into()], // so prepare creates it
        deny: vec![],
        inject: false,
        mcp: false,
        aws: None,
        mounts: vec![],
    };
    prepare(&spec, &folder, None).unwrap();
    let env = run_sbx(
        &["exec", &name, "sh", "-c", "echo \"[$EDITOR][$ORANGERY_BIN][$ORANGERY_MCP_TOKEN]\""],
        Duration::from_secs(120),
    )
    .unwrap();
    assert_eq!(env.trim(), "[][][]");
    let rules = sandbox_policy_list(&name).unwrap();
    assert!(!rules.contains("localhost:"), "no rule for Orangery's port:\n{rules}");
}

/// Extra folders (read-only and writable) and an env file on attach, the
/// way Claude's login reaches a sandbox (a dummy variable here).
#[test]
#[ignore = "needs a signed-in sbx; run with npm run test:sbx"]
fn sbx_live_extra_folders_and_an_env_file() {
    let dir = workspace();
    let folder = dunce::canonicalize(dir.path()).unwrap();
    let extra = workspace();
    let base = dunce::canonicalize(extra.path()).unwrap();
    let (docs, out) = (base.join("docs"), base.join("out"));
    std::fs::create_dir(&docs).unwrap();
    std::fs::create_dir(&out).unwrap();
    std::fs::write(docs.join("readme.txt"), "from the host").unwrap();
    let env_file = base.join("login.env");
    std::fs::write(&env_file, "ORANGERY_ENV_TEST=reached-the-sandbox\n").unwrap();
    let name = unique("orangery-test-");
    let _cleanup = Cleanup(name.clone());
    let spec = SandboxSpec {
        provider: "sbx".into(),
        agent: "shell".into(),
        args: vec![],
        name: name.clone(),
        allow: vec![],
        deny: vec![],
        inject: false,
        mcp: false,
        aws: None,
        mounts: vec![
            Mount { path: docs.to_string_lossy().into_owned(), write: false },
            Mount { path: out.to_string_lossy().into_owned(), write: true },
        ],
    };
    prepare(&spec, &folder, None).expect("create the sandbox with its folders");
    let mut argv = sbx_argv(&sbx(), &spec, &folder).unwrap();
    argv.splice(4..4, ["--env-file".to_string(), env_file.to_string_lossy().into_owned()]);
    let ptys = crate::pty::PtyManager::default();
    let output = Arc::new(Mutex::new(Vec::<u8>::new()));
    let sink = output.clone();
    let id = ptys
        .spawn(&argv, &folder, &[], 120, 30, move |b| sink.lock().unwrap().extend(b), || {})
        .expect("spawn sbx run");
    let text = || String::from_utf8_lossy(&output.lock().unwrap()).into_owned();
    wait_for("a shell in the sandbox", Duration::from_secs(600), || {
        let _ = ptys.write(id, b"echo ORANGERY_$((6*7))_OK\r");
        std::thread::sleep(Duration::from_millis(750));
        text().contains("ORANGERY_42_OK")
    });
    let cmd = format!(
        "{{ echo \"env=$ORANGERY_ENV_TEST\"; cat '{docs}/readme.txt'; touch '{docs}/new' 2>/dev/null && echo docs-writable || echo docs-read-only; echo hi > '{out}/made-inside' && echo out-writable; }} > '{folder}/result.txt' 2>&1\r",
        docs = docs.display(),
        out = out.display(),
        folder = folder.display()
    );
    ptys.write(id, cmd.as_bytes()).unwrap();
    let result = folder.join("result.txt");
    wait_for("the result", Duration::from_secs(30), || {
        std::fs::read_to_string(&result).is_ok_and(|s| s.contains("writable"))
    });
    let r = std::fs::read_to_string(&result).unwrap();
    assert!(r.contains("env=reached-the-sandbox"), "the env file reaches the session: {r}");
    assert!(r.contains("from the host"), "the extra folder is there, same path: {r}");
    assert!(r.contains("docs-read-only") && !docs.join("new").exists(), "read-only stays read-only: {r}");
    assert!(r.contains("out-writable") && out.join("made-inside").exists(), "writable is writable: {r}");
    ptys.kill(id);
}

/// AWS in a sandbox through Orangery's signing proxy, against real AWS.
/// Needs ORANGERY_AWS_TEST_PROFILE (a host profile; ideally a dedicated,
/// minimal role) and optionally ORANGERY_AWS_TEST_REGION. Calls only STS
/// GetCallerIdentity (needs no permissions) and an S3 bucket listing.
#[test]
#[ignore = "needs a signed-in sbx and ORANGERY_AWS_TEST_PROFILE; run with npm run test:sbx"]
fn sbx_live_aws_is_signed_on_the_host_and_the_secret_stays_out() {
    let Ok(profile) = std::env::var("ORANGERY_AWS_TEST_PROFILE") else {
        eprintln!("skipped: set ORANGERY_AWS_TEST_PROFILE to a host AWS profile");
        return;
    };
    let region = std::env::var("ORANGERY_AWS_TEST_REGION").unwrap_or_else(|_| "eu-central-1".into());
    // What the host sees for this profile.
    let host_out = std::process::Command::new(crate::aws::find_aws().expect("aws CLI on the host"))
        .args(["sts", "get-caller-identity", "--profile", &profile, "--output", "json"])
        .output()
        .unwrap();
    assert!(
        host_out.status.success(),
        "the host profile works (`aws sso login --profile {profile}`?): {}{}",
        String::from_utf8_lossy(&host_out.stdout),
        String::from_utf8_lossy(&host_out.stderr)
    );
    let host_id: serde_json::Value = serde_json::from_slice(&host_out.stdout).unwrap();
    let account = host_id["Account"].as_str().unwrap().to_owned();
    let real = std::process::Command::new(crate::aws::find_aws().unwrap())
        .args(["configure", "export-credentials", "--profile", &profile, "--format", "process"])
        .output()
        .unwrap();
    let real: serde_json::Value = serde_json::from_slice(&real.stdout).unwrap();
    let real_key = real["AccessKeyId"].as_str().unwrap().to_owned();
    let real_secret = real["SecretAccessKey"].as_str().unwrap().to_owned();

    let proxy = Arc::new(crate::aws::Proxy::default());
    let aws_port = crate::aws::serve(proxy.clone()).unwrap();
    let dir = workspace();
    let folder = dunce::canonicalize(dir.path()).unwrap();
    let files = workspace();
    let name = unique("orangery-test-");
    let _cleanup = Cleanup(name.clone());
    let akid = crate::aws::new_akid();
    proxy.register(
        &akid,
        crate::aws::Session { profile: profile.clone(), region: region.clone(), sandbox: name.clone() },
    );
    let inj = Injection {
        dir: dunce::canonicalize(files.path()).unwrap().join("tab"),
        port: 1, // no MCP server in this test
        token: crate::mcp::new_token(),
        mcp: false,
        aws: Some(crate::aws::Access {
            port: aws_port,
            keys: vec![crate::aws::config::Key {
                profile: profile.clone(),
                region: region.clone(),
                akid: akid.clone(),
            }],
            default: profile.clone(),
        }),
    };
    let spec = SandboxSpec {
        provider: "sbx".into(),
        agent: "shell".into(),
        args: vec![],
        name: name.clone(),
        allow: vec![],
        deny: vec![],
        inject: true,
        mcp: false,
        aws: None,
        mounts: vec![],
    };
    prepare(&spec, &folder, Some(&inj)).expect("sandbox with AWS files and the proxy's port");
    let exec = |cmd: &str| run_sbx(&["exec", &name, "sh", "-c", cmd], Duration::from_secs(120));

    // The sandbox only has the placeholder, as an SDK would read it.
    let creds = exec("cat \"$AWS_SHARED_CREDENTIALS_FILE\"; cat \"$AWS_CONFIG_FILE\"").unwrap();
    assert!(creds.contains(&akid) && creds.contains(&format!("host.docker.internal:{aws_port}")), "{creds}");
    // Sign with the placeholder (as the SDK does) and call STS through Orangery.
    let call = |service: &str, path_query: &str| {
        exec(&format!(
            "curl -s -m 60 --aws-sigv4 'aws:amz:{region}:{service}' --user '{akid}:{secret}' 'http://host.docker.internal:{aws_port}{path_query}'",
            secret = crate::aws::PLACEHOLDER_SECRET
        ))
        .unwrap()
    };
    let sts = call("sts", "/?Action=GetCallerIdentity&Version=2011-06-15");
    assert!(sts.contains(&format!("<Account>{account}</Account>")), "same account as on the host:\n{sts}");
    // S3 (path-style, its own signing rules): AWS must accept the signature.
    let s3 = call("s3", "/");
    assert!(!s3.contains("SignatureDoesNotMatch") && !s3.contains("OrangeryAwsProxy"), "S3 signing works:\n{s3}");
    // The real key and secret are nowhere in the sandbox.
    let everything = exec("env; cat \"$AWS_SHARED_CREDENTIALS_FILE\" \"$AWS_CONFIG_FILE\"; ls -la ~/.aws 2>/dev/null; cat ~/.aws/* 2>/dev/null; true").unwrap();
    assert!(!everything.contains(&real_key), "the real access key isn't in the sandbox");
    assert!(!everything.contains(&real_secret), "nor the secret");
    // Calls that would hand the sandbox credentials of its own are refused
    // before they reach AWS.
    let minted = exec(&format!(
        "curl -s -m 30 --aws-sigv4 'aws:amz:{region}:sts' --user '{akid}:{secret}' 'http://host.docker.internal:{aws_port}/?Action=GetSessionToken&Version=2011-06-15'",
        secret = crate::aws::PLACEHOLDER_SECRET
    ))
    .unwrap();
    assert!(minted.contains("doesn't forward sts:GetSessionToken") && !minted.contains("SecretAccessKey"), "{minted}");
    // An unknown placeholder key is refused.
    let forged = exec(&format!(
        "curl -s -m 30 --aws-sigv4 'aws:amz:{region}:sts' --user 'PWAKFORGEDFORGEDFORG:x' 'http://host.docker.internal:{aws_port}/?Action=GetCallerIdentity&Version=2011-06-15'"
    ))
    .unwrap();
    assert!(forged.contains("unknown access key"), "{forged}");
}
