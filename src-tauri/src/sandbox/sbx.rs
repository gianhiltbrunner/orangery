//! Docker Sandboxes' `sbx` CLI as a sandbox provider: finding it, `sbx
//! create`/`run` argv, `sbx policy` network rules and `sbx rm`. One microVM
//! per tab; the project folder is mounted at the same path, live.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::*;

#[cfg(target_os = "macos")]
mod daemon;

/// Whether a command line is `sbx`'s background service.
#[cfg(target_os = "macos")]
pub fn is_service(args: &[String]) -> bool {
    matches!(args, [p, rest @ ..] if Path::new(p).file_name().is_some_and(|n| n == EXE) && rest.iter().any(|a| a == "daemon"))
}

/// Runs `sbx --no-input <args>` (never prompting) with a timeout; its output.
fn run_sbx(args: &[&str], timeout: Duration) -> Result<String, String> {
    let sbx = find_sbx(std::env::var_os("PATH")).ok_or("Docker Sandboxes (sbx) isn't installed")?;
    #[cfg(target_os = "macos")]
    daemon::ensure(&sbx);
    let mut child = Command::new(sbx)
        .arg("--no-input")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                return Err(format!("sbx {} took too long", args.join(" ")));
            }
        }
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if out.status.success() { Ok(text.trim().to_owned()) } else { Err(text.trim().to_owned()) }
}

/// `sbx policy ls --wide`: every rule (one row each, with its scope), as sbx prints them.
pub fn policy_list() -> Result<String, String> {
    run_sbx(&["policy", "ls", "--wide"], Duration::from_secs(15))
}

/// `sbx policy ls --json`: every rule as sbx's JSON (`{"rules":[…]}`), for
/// the settings to lay out. An sbx without `--json` gives its table instead.
pub fn policy_json() -> Result<String, String> {
    match run_sbx(&["policy", "ls", "--json"], Duration::from_secs(15)) {
        Err(e) if e.contains("unknown flag") => policy_list(),
        r => r,
    }
}

/// `sbx policy ls --wide <sandbox>`: the rules that apply to one sandbox.
#[cfg(test)]
pub fn sandbox_policy_list(name: &str) -> Result<String, String> {
    if !valid_name(name) {
        return Err(format!("bad sandbox name {name:?}"));
    }
    run_sbx(&["policy", "ls", "--wide", name], Duration::from_secs(15))
}

/// `sbx policy allow|deny network [--sandbox N] <host>`.
pub fn policy_set(allow: bool, host: &str, sandbox: Option<&str>) -> Result<String, String> {
    if !valid_host(host) {
        return Err(format!("not a host name or address: {host:?}"));
    }
    let mut args = vec!["policy", if allow { "allow" } else { "deny" }, "network"];
    if let Some(name) = sandbox {
        if !valid_name(name) {
            return Err(format!("bad sandbox name {name:?}"));
        }
        args.extend(["--sandbox", name]);
    }
    args.push(host);
    run_sbx(&args, Duration::from_secs(15))
}

/// `sbx policy rm network --resource <host> --force`: drops a global rule.
/// `--force` skips sbx's own prompt: the user confirmed in Orangery (the
/// Remove button, or `orangery sandbox remove`), and Orangery never prompts.
pub fn policy_remove(host: &str) -> Result<String, String> {
    if !valid_host(host) {
        return Err(format!("not a host name or address: {host:?}"));
    }
    run_sbx(&["policy", "rm", "network", "--resource", host, "--force"], Duration::from_secs(15))
}

/// Before a tab starts: creates its sandbox (`sbx create`, if it isn't there
/// yet: with Orangery's folder and environment when `inj` is given) and gives
/// it the agent's own allow/deny rules, plus Orangery's port. Slow (the first
/// create pulls an image), so the frontend runs it before the terminal,
/// which then only attaches (see `sbx_argv_with`).
pub fn prepare(spec: &SandboxSpec, folder: &Path, inj: Option<&Injection>) -> Result<(), String> {
    let create = create_args(spec, folder, inj)?; // validates
    for host in spec.allow.iter().chain(&spec.deny) {
        if !valid_host(host) {
            return Err(format!("not a host name or address: {host:?}"));
        }
    }
    if let Some(inj) = inj {
        write_injection(inj).map_err(|e| format!("can't write Orangery's files for the sandbox: {e}"))?;
    }
    // Already there (a restored tab): sbx says so, and that's fine; any
    // other failure (not signed in, …) is reported.
    let create: Vec<&str> = create.iter().map(String::as_str).collect();
    if let Err(e) = run_sbx(&create, Duration::from_secs(600))
        && !e.contains("already exists")
    {
        return Err(e);
    }
    for host in &spec.allow {
        policy_set(true, host, Some(&spec.name))?;
    }
    for host in &spec.deny {
        policy_set(false, host, Some(&spec.name))?;
    }
    if let Some(inj) = inj {
        // sbx's proxy turns host.docker.internal:<port> into localhost:<port>.
        let port_file = inj.dir.join("port");
        if let Some(old) = std::fs::read_to_string(&port_file).ok().and_then(|p| p.trim().parse::<u16>().ok())
            && old != inj.port
        {
            let old = format!("localhost:{old}");
            let _ = run_sbx(
                &["policy", "rm", "network", "--sandbox", &spec.name, "--resource", &old, "--force"],
                Duration::from_secs(15),
            );
        }
        policy_set(true, &format!("localhost:{}", inj.port), Some(&spec.name))?;
        let _ = std::fs::write(port_file, inj.port.to_string());
        // The AWS signing proxy's port, the same way.
        let aws_file = inj.dir.join("aws-port");
        let old = std::fs::read_to_string(&aws_file).ok().and_then(|p| p.trim().parse::<u16>().ok());
        let new = inj.aws.as_ref().map(|a| a.port);
        if let Some(old) = old.filter(|o| Some(*o) != new) {
            let old = format!("localhost:{old}");
            let _ = run_sbx(
                &["policy", "rm", "network", "--sandbox", &spec.name, "--resource", &old, "--force"],
                Duration::from_secs(15),
            );
            let _ = std::fs::remove_file(&aws_file);
        }
        if let Some(port) = new {
            policy_set(true, &format!("localhost:{port}"), Some(&spec.name))?;
            let _ = std::fs::write(aws_file, port.to_string());
        }
    }
    Ok(())
}

#[cfg(windows)]
const EXE: &str = "sbx.exe";
#[cfg(not(windows))]
const EXE: &str = "sbx";

/// Finds `sbx`: on `PATH`, then where its installers put it. Apps started
/// from the Finder get a minimal PATH, so the usual folders are checked too.
pub fn find_sbx(path: Option<std::ffi::OsString>) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = path.iter().flat_map(std::env::split_paths).collect();
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join("Microsoft").join("WinGet").join("Links"));
    }
    dirs.into_iter().map(|d| d.join(EXE)).find(|p| p.is_file())
}

/// Runs `sbx version` with a timeout; its first line, or None.
fn version(sbx: &Path) -> Option<String> {
    let mut child = Command::new(sbx)
        .arg("version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                return None;
            }
        }
    }
    let out = child.wait_with_output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_owned)
}

/// What's installed. Never installs anything.
pub fn status() -> Status {
    let Some(sbx) = find_sbx(std::env::var_os("PATH")) else { return Status::default() };
    Status { sbx_version: version(&sbx), sbx: Some(sbx.to_string_lossy().into_owned()) }
}

/// `sbx run --name <name> [-- <args>]`: the argv a sandboxed session's PTY
/// runs instead of a login shell. It attaches to the sandbox `prepare`
/// created: sbx refuses to give an existing sandbox its workspaces again,
/// even the same ones, so agent and folders are only named at create.
#[cfg(test)]
pub fn sbx_argv(sbx: &Path, spec: &SandboxSpec, folder: &Path) -> Result<Vec<String>, String> {
    sbx_argv_with(sbx, spec, folder, None)
}

pub fn sbx_argv_with(
    sbx: &Path,
    spec: &SandboxSpec,
    folder: &Path,
    inj: Option<&Injection>,
) -> Result<Vec<String>, String> {
    sbx_argv_full(sbx, spec, folder, inj, None)
}

/// [`sbx_argv_with`], plus an env file read by sbx on each attach (an
/// agent's login, see `agents::sandbox_login`).
pub fn sbx_argv_full(
    sbx: &Path,
    spec: &SandboxSpec,
    folder: &Path,
    inj: Option<&Injection>,
    login: Option<&Path>,
) -> Result<Vec<String>, String> {
    if spec.provider != "sbx" {
        return Err(format!("unknown sandbox provider {:?}", spec.provider));
    }
    let known = super::agents();
    if !known.contains(&spec.agent.as_str()) {
        return Err(format!("sbx can't run {:?}; it knows {}", spec.agent, known.join(", ")));
    }
    if !valid_name(&spec.name) {
        return Err(format!("bad sandbox name {:?}", spec.name));
    }
    if !folder.is_absolute() {
        return Err("the session folder must be absolute".into());
    }
    let mut argv = vec![sbx.to_string_lossy().into_owned(), "run".into(), "--name".into(), spec.name.clone()];
    if let Some(file) = login {
        argv.extend(["--env-file".into(), file.to_string_lossy().into_owned()]);
    }
    let mut args = inj.map(|inj| inj.agent_args(&spec.agent)).unwrap_or_default();
    args.extend(spec.args.iter().cloned());
    if !args.is_empty() {
        argv.push("--".into());
        argv.extend(args);
    }
    Ok(argv)
}

/// `sbx create --name <name> [-e …] <agent> <folder> [<folders>] [<orangery dir>:ro]`.
pub fn create_args(spec: &SandboxSpec, folder: &Path, inj: Option<&Injection>) -> Result<Vec<String>, String> {
    sbx_argv_with(Path::new("sbx"), spec, folder, inj)?; // validates
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    let mounts = spec
        .mounts
        .iter()
        .map(|m| valid_mount(&m.path, home.as_deref()).map(|p| (p, m.write)))
        .collect::<Result<Vec<_>, _>>()?;
    let mut create: Vec<String> = vec!["create".into(), "--name".into(), spec.name.clone()];
    if let Some(inj) = inj {
        for e in inj.env(tab_id(&spec.name)) {
            create.extend(["-e".into(), e]);
        }
    }
    create.push(spec.agent.clone());
    create.push(folder.to_string_lossy().into_owned());
    for (path, write) in mounts {
        create.push(if write { path.to_string_lossy().into_owned() } else { format!("{}:ro", path.display()) });
    }
    if let Some(inj) = inj {
        create.push(format!("{}:ro", inj.dir.display()));
    }
    Ok(create)
}

/// Removals that haven't started `sbx rm` yet.
#[cfg(target_os = "macos")]
static REMOVING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(target_os = "macos")]
struct Removing;

#[cfg(target_os = "macos")]
impl Removing {
    fn new() -> Self {
        REMOVING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Self
    }
}

#[cfg(target_os = "macos")]
impl Drop for Removing {
    fn drop(&mut self) {
        REMOVING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(target_os = "macos")]
pub fn wait_for_removals(timeout: Duration) {
    let deadline = std::time::Instant::now() + timeout;
    while REMOVING.load(std::sync::atomic::Ordering::SeqCst) > 0 && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Removes a tab's sandbox (`sbx rm --force <name>`) in the background, when
/// its tab is closed for good.
pub fn remove(name: &str) -> Result<(), String> {
    if !valid_name(name) {
        return Err(format!("bad sandbox name {name:?}"));
    }
    let sbx = find_sbx(std::env::var_os("PATH")).ok_or("sbx isn't installed")?;
    // Quitting waits for this: starting the service can take a while.
    #[cfg(target_os = "macos")]
    let _removing = Removing::new();
    #[cfg(target_os = "macos")]
    daemon::ensure(&sbx);
    let mut child = Command::new(sbx)
        .args(["rm", "--force", name])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    // Reaped when it's done, so it doesn't linger as a zombie.
    std::thread::spawn(move || drop(child.wait()));
    Ok(())
}

#[cfg(test)]
mod tests;

/// Tests against the real `sbx`, ignored by default (`npm run test:sbx`).
#[cfg(test)]
mod live;
