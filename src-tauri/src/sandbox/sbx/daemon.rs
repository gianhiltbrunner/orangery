//! macOS: starts `sbx`'s background service through launchd. Any `sbx`
//! command starts it when it isn't running, but then macOS counts it as part
//! of Orangery, whose Dock icon says "Running in Background" after quitting
//! for as long as the service runs (it's meant to keep running).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The service was running this recently: don't ask again.
const FRESH: Duration = Duration::from_secs(10);
/// How long a single command may take.
const CALL: Duration = Duration::from_secs(5);
/// How long a start may take before `sbx` is left to do it itself.
const START: Duration = Duration::from_secs(10);

/// Before an `sbx` command: starts the service if it's stopped. Best effort,
/// since the command starts it itself otherwise. Callers wait for each other,
/// so tabs opened together start it once.
pub fn ensure(sbx: &Path) {
    static SEEN: Mutex<Option<Instant>> = Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.is_some_and(|t| t.elapsed() < FRESH) {
        return;
    }
    if stopped(sbx)
        && let Err(e) = start(sbx, &env(), START)
    {
        eprintln!("orangery: starting sbx through launchd: {e}");
    }
    *seen = Some(Instant::now());
}

/// What the service gets from Orangery's environment: what sbx reads, as if
/// it had started the service itself. Nothing else goes into the job's file.
fn env() -> Vec<(String, String)> {
    std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .filter(|(k, _)| wanted(k))
        .collect()
}

fn wanted(name: &str) -> bool {
    const NAMES: [&str; 5] = ["HOME", "PATH", "LANG", "TMPDIR", "SSH_AUTH_SOCK"];
    const PROXY: [&str; 4] = ["HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY", "ALL_PROXY"];
    NAMES.contains(&name)
        || PROXY.iter().any(|p| p.eq_ignore_ascii_case(name))
        || ["SBX_", "DOCKER_", "XDG_", "SSL_CERT_"].iter().any(|p| name.starts_with(p))
}

/// Whether sbx says its service is stopped (anything unclear is a no).
fn stopped(sbx: &Path) -> bool {
    output(Command::new(sbx).args(["--no-input", "daemon", "status"]))
        .is_ok_and(|o| says_stopped(&String::from_utf8_lossy(&o.stdout)))
}

/// Runs `cmd` for at most [`CALL`]: other sandbox calls wait for `ensure`.
fn output(cmd: &mut Command) -> Result<std::process::Output, String> {
    let mut child =
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let deadline = Instant::now() + CALL;
    while matches!(child.try_wait(), Ok(None)) {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("took too long".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    child.wait_with_output().map_err(|e| e.to_string())
}

/// `sbx daemon status` has a line `Status:  stopped` (or `● running`).
pub(super) fn says_stopped(status: &str) -> bool {
    status.lines().filter_map(|l| l.trim().strip_prefix("Status:")).any(|s| s.trim().ends_with("stopped"))
}

/// Runs `sbx daemon start --detach` as a one-off launchd job and waits until
/// it has finished. The job is removed again; the service stays.
pub(super) fn start(sbx: &Path, env: &[(String, String)], timeout: Duration) -> Result<(), String> {
    let label = format!("ch.hiltbrunner.orangery.sbx-start.{}", std::process::id());
    let file = job_file(&label, &plist(&label, sbx, env))?;
    let domain = format!("gui/{}", unsafe { libc::getuid() });
    let booted = launchctl(&["bootstrap", &domain, &file.to_string_lossy()]);
    let _ = std::fs::remove_file(&file);
    booted?;
    let job = format!("{domain}/{label}");
    let deadline = Instant::now() + timeout;
    let done = loop {
        match launchctl(&["print", &job]) {
            Ok(text) if ran(&text) => break Ok(()),
            Err(e) => break Err(e),
            Ok(_) if Instant::now() >= deadline => break Err("took too long".into()),
            Ok(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    let _ = launchctl(&["bootout", &job]);
    done
}

/// Whether `launchctl print` shows a job that has run and ended.
pub(super) fn ran(print: &str) -> bool {
    let has = |line: &str| print.lines().any(|l| l.trim() == line);
    has("state = not running") && !has("runs = 0")
}

/// A new file only this user can read; an existing one (or a link) is never written to.
fn job_file(label: &str, plist: &str) -> Result<PathBuf, String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let path = std::env::temp_dir().join(format!("{label}.plist"));
    let _ = std::fs::remove_file(&path);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .and_then(|mut f| f.write_all(plist.as_bytes()))
        .map_err(|e| e.to_string())?;
    Ok(path)
}

/// The launchd job. `AbandonProcessGroup`: what it started outlives it.
/// `ProcessType`: sandboxes aren't throttled like background jobs.
pub(super) fn plist(label: &str, sbx: &Path, env: &[(String, String)]) -> String {
    let args: String = [&*sbx.to_string_lossy(), "--no-input", "daemon", "start", "--detach"]
        .map(|a| format!("<string>{}</string>", escape(a)))
        .concat();
    let env: String =
        env.iter().map(|(k, v)| format!("<key>{}</key><string>{}</string>", escape(k), escape(v))).collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>{}</string>
<key>ProgramArguments</key><array>{args}</array>
<key>EnvironmentVariables</key><dict>{env}</dict>
<key>RunAtLoad</key><true/>
<key>AbandonProcessGroup</key><true/>
<key>ProcessType</key><string>Interactive</string>
</dict></plist>
"#,
        escape(label)
    )
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn launchctl(args: &[&str]) -> Result<String, String> {
    let out = output(Command::new("/bin/launchctl").args(args)).map_err(|e| format!("launchctl: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!("launchctl {}: {}", args[0], String::from_utf8_lossy(&out.stderr).trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_only_a_service_that_says_its_stopped() {
        assert!(says_stopped("  Status:  stopped\n  Socket:  /x/sandboxd.sock (not connected)\n"));
        assert!(!says_stopped("  Status:  ● running\n  Logs: /stopped\n"));
        assert!(!says_stopped(""));
        assert!(!says_stopped("unknown command \"daemon\""));
    }

    #[test]
    fn passes_on_only_what_sbx_reads() {
        for k in ["HOME", "PATH", "https_proxy", "NO_PROXY", "SBX_NO_TELEMETRY", "XDG_CONFIG_HOME"] {
            assert!(wanted(k), "{k}");
        }
        for k in ["ORANGERY_MCP_TOKEN", "ANTHROPIC_API_KEY", "AWS_SECRET_ACCESS_KEY"] {
            assert!(!wanted(k), "{k}");
        }
    }

    #[test]
    fn waits_for_the_job_to_end() {
        assert!(ran("x = {\n\tstate = not running\n\truns = 1\n}"));
        assert!(!ran("x = {\n\tstate = running\n\truns = 1\n}"));
        assert!(!ran("x = {\n\tstate = not running\n\truns = 0\n}"));
    }

    #[test]
    fn paths_cant_add_to_the_job() {
        let p = plist("l", Path::new("/a</string><string>b&c"), &[("PATH".into(), "/x<y".into())]);
        assert!(p.contains("<string>/a&lt;/string&gt;&lt;string&gt;b&amp;c</string><string>--no-input</string>"));
        assert!(p.contains("<key>PATH</key><string>/x&lt;y</string>"));
    }

    /// Needs a logged-in desktop session, which CI machines may not have.
    #[test]
    #[ignore]
    fn launchd_runs_it_outside_this_apps_processes() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (sbx, out) = (dir.path().join("sbx"), dir.path().join("out"));
        std::fs::write(&sbx, format!("#!/bin/sh\necho \"$PPID $MARK $*\" > '{}'\n", out.display())).unwrap();
        std::fs::set_permissions(&sbx, std::fs::Permissions::from_mode(0o755)).unwrap();
        start(&sbx, &[("MARK".into(), "here".into())], START).unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap().trim(), "1 here --no-input daemon start --detach");
    }
}
