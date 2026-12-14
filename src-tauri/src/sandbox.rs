//! Sandbox providers: run a session's agent outside the host, in something
//! Orangery doesn't ship but can start. First provider: Docker Sandboxes'
//! `sbx` CLI (one microVM per sandbox; the project folder is mounted at the
//! same path, live, so previews and paths work unchanged).
//!
//! Orangery comes along unless its MCP server is off: each tab's sandbox gets
//! a read-only folder (the `orangery` script as `$EDITOR` and CLI, the agent's
//! MCP config, this tab's token) and an allow rule for Orangery's port, which
//! sbx's proxy turns into `localhost:<port>` on the host. With the server
//! off, none of that happens.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Agents `sbx run` knows, by the name Orangery profiles start with.
pub const SBX_AGENTS: &[&str] = &["claude", "codex", "opencode", "shell"];

/// What the frontend asks for: run `agent` with `args` in sandbox `name`.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SandboxSpec {
    pub provider: String,
    pub agent: String,
    pub args: Vec<String>,
    pub name: String,
    /// Hosts this agent's sandbox may reach, on top of sbx's global policy.
    #[serde(default)]
    pub allow: Vec<String>,
    /// Hosts it may not reach.
    #[serde(default)]
    pub deny: Vec<String>,
    /// Bring Orangery along (script, `$EDITOR`, token, port rule). The app
    /// only honours it while its MCP server runs.
    #[serde(default)]
    pub inject: bool,
    /// Also connect the agent itself to Orangery's MCP server.
    #[serde(default)]
    pub mcp: bool,
    /// AWS through Orangery's signing proxy, as this host profile.
    #[serde(default)]
    pub aws: Option<AwsSpec>,
    /// More host folders for the sandbox, at the same path, read-only
    /// unless `write`. Given when the sandbox is created.
    #[serde(default)]
    pub mounts: Vec<Mount>,
}

/// A host folder a sandbox also gets.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Mount {
    pub path: String,
    #[serde(default)]
    pub write: bool,
}

/// A folder a sandbox may get: an existing folder, absolute, not the whole
/// disk or the home folder (keys, cloud logins, shell history), and without
/// the `:` sbx uses to separate options. Returns it canonical.
pub fn valid_mount(path: &str, home: Option<&Path>) -> Result<PathBuf, String> {
    let p = Path::new(path);
    if !p.is_absolute() {
        return Err(format!("{path}: give the full path"));
    }
    let canon = dunce::canonicalize(p).map_err(|_| format!("{path}: no such folder"))?;
    if !canon.is_dir() {
        return Err(format!("{path}: not a folder"));
    }
    let text = canon.to_string_lossy();
    let colon_ok = |i: usize| cfg!(windows) && i == 1;
    if text.char_indices().any(|(i, c)| c == ':' && !colon_ok(i)) || text.contains(',') {
        return Err(format!("{path}: sbx can't take a path with ':' or ','"));
    }
    if canon.parent().is_none() || home.and_then(|h| dunce::canonicalize(h).ok()).is_some_and(|h| h == canon) {
        return Err(format!("{path}: too broad; pick the folder the agent needs"));
    }
    Ok(canon)
}

/// Where the Claude subscription login for sandboxes is kept: an env file
/// (`CLAUDE_CODE_OAUTH_TOKEN=…`, from `claude setup-token`) only this user
/// can read, handed to `sbx run --env-file` so it's never on a command line.
pub fn claude_login_path(config_dir: &Path) -> PathBuf {
    config_dir.join("secrets").join("claude-login.env")
}

/// A token from `claude setup-token` (`sk-ant-oat01-…`), loosely: the
/// prefix, then URL-safe characters only, so it can't break the env file.
pub fn valid_claude_token(t: &str) -> bool {
    t.starts_with("sk-ant-")
        && (20..=400).contains(&t.len())
        && t.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

/// Stores the token (0600, written then renamed into place).
pub fn set_claude_login(config_dir: &Path, token: &str) -> Result<(), String> {
    let token = token.trim();
    if !valid_claude_token(token) {
        return Err("that isn't a token from `claude setup-token` (it starts with sk-ant-)".into());
    }
    let path = claude_login_path(config_dir);
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(".claude-login.env.tmp");
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        open.mode(0o600);
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    let mut f = open.open(&tmp).map_err(|e| e.to_string())?;
    std::io::Write::write_all(&mut f, format!("CLAUDE_CODE_OAUTH_TOKEN={token}\n").as_bytes()).map_err(|e| e.to_string())?;
    drop(f);
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

pub fn remove_claude_login(config_dir: &Path) -> Result<(), String> {
    match std::fs::remove_file(claude_login_path(config_dir)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

/// AWS for a sandbox: the host profile whose credentials sign its requests.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AwsSpec {
    pub profile: String,
    pub region: String,
}

/// What a tab's sandbox gets from Orangery: its folder on the host (mounted
/// read-only at the same path), the server's port and the tab's token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Injection {
    pub dir: PathBuf,
    pub port: u16,
    pub token: String,
    pub mcp: bool,
    /// AWS: the tab's placeholder key, the signing proxy's port, the region.
    pub aws: Option<(String, u16, String)>,
}

const SCRIPT: &str = include_str!("../agents/orangery-sandbox.sh");

impl Injection {
    /// Orangery's server as the sandbox reaches it.
    pub fn url(&self) -> String {
        format!("http://host.docker.internal:{}", self.port)
    }

    fn script(&self) -> PathBuf {
        self.dir.join("orangery")
    }

    /// `sbx create`/`run` environment: the script as `$EDITOR`, the tab's
    /// token for Codex, the opencode config. Values that change between app
    /// starts (the port) live in files instead, since env is set at create.
    pub fn env(&self, tab_id: &str) -> Vec<String> {
        let script = self.script().to_string_lossy().into_owned();
        let mut env = vec![
            format!("EDITOR={script} edit --wait"),
            format!("ORANGERY_BIN={script}"),
            format!("ORANGERY_TAB_ID={tab_id}"),
            // Always set (the files say whether AWS is on), so turning AWS on
            // later works for a sandbox that already exists.
            format!("AWS_CONFIG_FILE={}", self.dir.join("aws-config").display()),
            format!("AWS_SHARED_CREDENTIALS_FILE={}", self.dir.join("aws-credentials").display()),
        ];
        if self.mcp {
            env.push(format!("ORANGERY_MCP_TOKEN={}", self.token));
            env.push(format!("OPENCODE_CONFIG={}", self.dir.join("opencode.json").display()));
        }
        env
    }

    /// Arguments that connect `agent` to Orangery's MCP server, before its own.
    pub fn agent_args(&self, agent: &str) -> Vec<String> {
        if !self.mcp {
            return vec![];
        }
        let mcp = format!("{}/mcp", self.url());
        match agent {
            "claude" => vec!["--mcp-config".into(), self.dir.join("claude-mcp.json").to_string_lossy().into_owned()],
            "codex" => vec![
                "-c".into(),
                format!("mcp_servers.orangery.url={mcp}"),
                "-c".into(),
                "mcp_servers.orangery.bearer_token_env_var=ORANGERY_MCP_TOKEN".into(),
            ],
            _ => vec![], // opencode: OPENCODE_CONFIG; shell: none
        }
    }
}

/// Writes (or refreshes) a tab's folder: the script, the server's address
/// and the tab's token, and the agents' MCP configs. Rewritten at every
/// start, so a new port reaches an existing sandbox through the live mount.
pub fn write_injection(inj: &Injection) -> std::io::Result<()> {
    std::fs::create_dir_all(&inj.dir)?;
    let write = |name: &str, body: &[u8], mode: u32| -> std::io::Result<()> {
        let path = inj.dir.join(name);
        std::fs::write(&path, body)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))?;
        }
        #[cfg(not(unix))]
        let _ = mode;
        Ok(())
    };
    // Readable by the sandbox's own user; the folder sits in the user's
    // private app data, and the token only opens this tab's session.
    write("orangery", SCRIPT.as_bytes(), 0o755)?;
    write("url", inj.url().as_bytes(), 0o644)?;
    write("token", inj.token.as_bytes(), 0o644)?;
    let mcp = format!("{}/mcp", inj.url());
    let claude = serde_json::json!({
        "mcpServers": { "orangery": { "type": "http", "url": mcp, "headers": { "Authorization": format!("Bearer {}", inj.token) } } }
    });
    write("claude-mcp.json", serde_json::to_vec_pretty(&claude)?.as_slice(), 0o644)?;
    let opencode = serde_json::json!({
        "mcp": { "orangery": { "type": "remote", "url": mcp, "enabled": true, "headers": { "Authorization": format!("Bearer {}", inj.token) } } }
    });
    write("opencode.json", serde_json::to_vec_pretty(&opencode)?.as_slice(), 0o644)?;
    crate::aws::write_config(&inj.dir, inj.aws.as_ref().map(|(akid, port, region)| (akid.as_str(), *port, region.as_str())))?;
    Ok(())
}

/// Sandbox names: `orangery-<tab id>`; tabs from before the rename keep
/// their `pitwall-…` sandbox (sbx can't rename one, and it holds the tab's
/// conversation).
const PREFIXES: [&str; 2] = ["orangery-", "pitwall-"];

/// The tab id in a sandbox name (`orangery-<tab id>`).
pub fn tab_id(name: &str) -> &str {
    PREFIXES.iter().find_map(|p| name.strip_prefix(p)).unwrap_or(name)
}

/// A host for `sbx policy … network`: a domain (`*.` wildcard allowed), an
/// IPv4 address or `[v6]`, optionally `:port`. Nothing that could pass for a
/// flag or carry anything else.
pub fn valid_host(host: &str) -> bool {
    let port_ok = |p: &str| !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit());
    // [v6] or [v6]:port
    if let Some(rest) = host.strip_prefix('[') {
        let Some((addr, after)) = rest.split_once(']') else { return false };
        let addr_ok = !addr.is_empty() && addr.contains(':') && addr.bytes().all(|b| b.is_ascii_hexdigit() || b == b':');
        return addr_ok && (after.is_empty() || after.strip_prefix(':').is_some_and(port_ok));
    }
    // name or name:port (one colon at most: bare IPv6 must be bracketed)
    let (name, port) = match host.split_once(':') {
        Some((n, p)) => (n, Some(p)),
        None => (host, None),
    };
    let name = name.strip_prefix("*.").unwrap_or(name);
    port.is_none_or(port_ok)
        && !name.is_empty()
        && name.len() <= 253
        && !name.starts_with(['-', '.'])
        && !name.ends_with(['-', '.'])
        && !name.contains("..")
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
}

/// Runs `sbx --no-input <args>` (never prompting) with a timeout; its output.
fn run_sbx(args: &[&str], timeout: Duration) -> Result<String, String> {
    let sbx = find_sbx(std::env::var_os("PATH")).ok_or("Docker Sandboxes (sbx) isn't installed")?;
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
    if let Err(e) = run_sbx(&create, Duration::from_secs(600)) {
        if !e.contains("already exists") {
            return Err(e);
        }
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
        if let Some(old) = std::fs::read_to_string(&port_file).ok().and_then(|p| p.trim().parse::<u16>().ok()) {
            if old != inj.port {
                let old = format!("localhost:{old}");
                let _ = run_sbx(
                    &["policy", "rm", "network", "--sandbox", &spec.name, "--resource", &old, "--force"],
                    Duration::from_secs(15),
                );
            }
        }
        policy_set(true, &format!("localhost:{}", inj.port), Some(&spec.name))?;
        let _ = std::fs::write(port_file, inj.port.to_string());
        // The AWS signing proxy's port, the same way.
        let aws_file = inj.dir.join("aws-port");
        let old = std::fs::read_to_string(&aws_file).ok().and_then(|p| p.trim().parse::<u16>().ok());
        let new = inj.aws.as_ref().map(|(_, port, _)| *port);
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

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// Where `sbx` was found, if anywhere.
    pub sbx: Option<String>,
    /// `sbx version` output (first line), if it ran.
    pub sbx_version: Option<String>,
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

/// What's installed, for the settings UI. Never installs anything.
pub fn status() -> Status {
    let Some(sbx) = find_sbx(std::env::var_os("PATH")) else { return Status::default() };
    Status { sbx_version: version(&sbx), sbx: Some(sbx.to_string_lossy().into_owned()) }
}

/// A sandbox name sbx accepts and Orangery made: `orangery-` and 2-63 of
/// `[a-z0-9-]` in all, so it can't be mistaken for a flag or another sandbox.
pub fn valid_name(name: &str) -> bool {
    name.len() <= 63
        && PREFIXES.iter().any(|p| name.strip_prefix(p).is_some_and(|rest| !rest.is_empty()))
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `sbx run --name <name> [-- <args>]`: the argv a sandboxed session's PTY
/// runs instead of a login shell. It attaches to the sandbox `prepare`
/// created: sbx refuses to give an existing sandbox its workspaces again,
/// even the same ones, so agent and folders are only named at create.
#[cfg(test)]
pub fn sbx_argv(sbx: &Path, spec: &SandboxSpec, folder: &Path) -> Result<Vec<String>, String> {
    sbx_argv_with(sbx, spec, folder, None)
}

pub fn sbx_argv_with(sbx: &Path, spec: &SandboxSpec, folder: &Path, inj: Option<&Injection>) -> Result<Vec<String>, String> {
    sbx_argv_full(sbx, spec, folder, inj, None)
}

/// [`sbx_argv_with`], plus Claude's login for Claude sandboxes (an env
/// file, read by sbx on each attach).
pub fn sbx_argv_full(
    sbx: &Path,
    spec: &SandboxSpec,
    folder: &Path,
    inj: Option<&Injection>,
    claude_login: Option<&Path>,
) -> Result<Vec<String>, String> {
    if spec.provider != "sbx" {
        return Err(format!("unknown sandbox provider {:?}", spec.provider));
    }
    if !SBX_AGENTS.contains(&spec.agent.as_str()) {
        return Err(format!("sbx can't run {:?}; it knows {}", spec.agent, SBX_AGENTS.join(", ")));
    }
    if !valid_name(&spec.name) {
        return Err(format!("bad sandbox name {:?}", spec.name));
    }
    if !folder.is_absolute() {
        return Err("the session folder must be absolute".into());
    }
    let mut argv = vec![sbx.to_string_lossy().into_owned(), "run".into(), "--name".into(), spec.name.clone()];
    if let Some(file) = claude_login.filter(|_| spec.agent == "claude") {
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

/// Removes a tab's sandbox (`sbx rm --force <name>`) in the background, when
/// its tab is closed for good.
pub fn remove(name: &str) -> Result<(), String> {
    if !valid_name(name) {
        return Err(format!("bad sandbox name {name:?}"));
    }
    let sbx = find_sbx(std::env::var_os("PATH")).ok_or("sbx isn't installed")?;
    Command::new(sbx)
        .args(["rm", "--force", name])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let argv = sbx_argv(Path::new("/opt/homebrew/bin/sbx"), &spec("claude", &["--continue"]), Path::new("/w/repo")).unwrap();
        assert_eq!(argv, ["/opt/homebrew/bin/sbx", "run", "--name", "orangery-0c07269b", "--", "--continue"]);
        // No args: no `--`.
        let argv = sbx_argv(Path::new("sbx"), &spec("shell", &[]), Path::new("/w/repo")).unwrap();
        assert_eq!(argv, ["sbx", "run", "--name", "orangery-0c07269b"]);
        // Creating names the agent and the folder.
        let create = create_args(&spec("claude", &[]), Path::new("/w/repo"), None).unwrap();
        assert_eq!(create, ["create", "--name", "orangery-0c07269b", "claude", "/w/repo"]);
    }

    #[test]
    fn args_are_passed_as_they_are_never_through_a_shell() {
        let argv = sbx_argv(Path::new("sbx"), &spec("codex", &["resume", "--last", "$(rm -rf ~)"]), Path::new("/w")).unwrap();
        assert_eq!(argv.last().unwrap(), "$(rm -rf ~)");
    }

    #[test]
    fn refuses_unknown_providers_agents_names_and_relative_folders() {
        let sbx = Path::new("sbx");
        let mut s = spec("claude", &[]);
        s.provider = "docker".into();
        assert!(sbx_argv(sbx, &s, Path::new("/w")).is_err());
        assert!(sbx_argv(sbx, &spec("aider", &[]), Path::new("/w")).is_err());
        assert!(sbx_argv(sbx, &spec("--privileged", &[]), Path::new("/w")).is_err());
        assert!(sbx_argv(sbx, &spec("claude", &[]), Path::new("relative")).is_err());
        for name in ["", "orangery-", "other-name", "orangery-ABC", "orangery-a b", "--rm", &format!("orangery-{}", "a".repeat(60))] {
            let mut s = spec("claude", &[]);
            s.name = name.into();
            assert!(sbx_argv(sbx, &s, Path::new("/w")).is_err(), "{name:?}");
        }
    }

    #[test]
    fn valid_names() {
        assert!(valid_name("orangery-0c07269b"));
        assert!(valid_name("orangery-a-1"));
        assert!(!valid_name("orangery-"));
        assert!(valid_name("pitwall-0c07269b"), "a tab's sandbox from before the rename");
        assert!(!valid_name("pitwall-"));
        assert!(!valid_name("my-sandbox"));
        assert!(remove("not-ours").is_err());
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
    fn hosts_are_plain_names_addresses_or_wildcards() {
        for ok in ["api.anthropic.com", "*.npmjs.org", "192.168.1.10", "192.168.1.10:1234", "localhost", "[::1]", "[::1]:8080", "a-b.example"] {
            assert!(valid_host(ok), "{ok}");
        }
        for bad in ["", "-rm", "--all", "a b", "a;b", "$(x)", "a/b", ".x", "x.", "a..b", "*", "*.", "x:", "x:abc", "x:123456", "[]", "[zz]", "[::1", "[::1]x", "::1", "a:1:2", "a\nb", "*.*.x"] {
            assert!(!valid_host(bad), "{bad:?}");
        }
    }

    #[test]
    fn policy_commands_refuse_bad_input_before_running_anything() {
        assert!(policy_set(true, "--all", None).unwrap_err().contains("not a host"));
        assert!(policy_set(true, "ok.example", Some("not-ours")).unwrap_err().contains("bad sandbox name"));
        assert!(policy_remove("x y").unwrap_err().contains("not a host"));
        let mut s = spec("claude", &[]);
        s.allow = vec!["good.example".into(), "--evil".into()];
        assert!(prepare(&s, Path::new("/w"), None).unwrap_err().contains("not a host"));
        // Bad specs never reach sbx either.
        assert!(prepare(&spec("aider", &[]), Path::new("/w"), None).is_err());
    }

    fn injection(dir: &Path, mcp: bool) -> Injection {
        Injection { dir: dir.to_path_buf(), port: 47_123, token: "ab".repeat(16), mcp, aws: None }
    }

    #[test]
    fn injection_writes_the_script_address_token_and_configs() {
        let tmp = tempfile::tempdir().unwrap();
        let inj = injection(&tmp.path().join("tab"), true);
        write_injection(&inj).unwrap();
        let read = |n: &str| std::fs::read_to_string(inj.dir.join(n)).unwrap();
        assert_eq!(read("orangery"), SCRIPT);
        assert_eq!(read("url"), "http://host.docker.internal:47123");
        assert_eq!(read("token"), "ab".repeat(16));
        let claude: serde_json::Value = serde_json::from_str(&read("claude-mcp.json")).unwrap();
        assert_eq!(claude["mcpServers"]["orangery"]["url"], "http://host.docker.internal:47123/mcp");
        assert_eq!(claude["mcpServers"]["orangery"]["headers"]["Authorization"], format!("Bearer {}", "ab".repeat(16)));
        let opencode: serde_json::Value = serde_json::from_str(&read("opencode.json")).unwrap();
        assert_eq!(opencode["mcp"]["orangery"]["type"], "remote");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(inj.dir.join("orangery")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o755);
        }
        // A new port (an app restart) rewrites the address in place.
        write_injection(&Injection { port: 50_000, ..inj.clone() }).unwrap();
        assert_eq!(read("url"), "http://host.docker.internal:50000");
    }

    #[test]
    fn injection_env_and_agent_args() {
        let dir = Path::new("/data/sbx/t1");
        let inj = injection(dir, true);
        let env = inj.env("t1");
        assert!(env.contains(&"EDITOR=/data/sbx/t1/orangery edit --wait".to_string()));
        assert!(env.contains(&"ORANGERY_BIN=/data/sbx/t1/orangery".to_string()));
        assert!(env.contains(&"ORANGERY_TAB_ID=t1".to_string()));
        assert!(env.contains(&format!("ORANGERY_MCP_TOKEN={}", "ab".repeat(16))));
        assert!(env.contains(&"OPENCODE_CONFIG=/data/sbx/t1/opencode.json".to_string()));
        assert_eq!(inj.agent_args("claude"), ["--mcp-config", "/data/sbx/t1/claude-mcp.json"]);
        assert_eq!(
            inj.agent_args("codex"),
            ["-c", "mcp_servers.orangery.url=http://host.docker.internal:47123/mcp", "-c", "mcp_servers.orangery.bearer_token_env_var=ORANGERY_MCP_TOKEN"]
        );
        assert!(inj.agent_args("opencode").is_empty() && inj.agent_args("shell").is_empty());
        // Without MCP for the agent: still the editor and CLI, no token in env, no MCP args.
        let plain = injection(dir, false);
        assert!(plain.agent_args("claude").is_empty());
        assert!(plain.env("t1").iter().all(|e| !e.starts_with("ORANGERY_MCP_TOKEN") && !e.starts_with("OPENCODE_CONFIG")));
        assert!(plain.env("t1").iter().any(|e| e.starts_with("EDITOR=")));
    }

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
            ["sbx", "run", "--name", "orangery-0c07269b", "--", "--mcp-config", "/data/sbx/t1/claude-mcp.json", "--continue"]
        );
        let argv = sbx_argv_with(Path::new("sbx"), &spec("shell", &[]), Path::new("/w"), Some(&injection(Path::new("/d"), true))).unwrap();
        assert_eq!(argv, ["sbx", "run", "--name", "orangery-0c07269b"]);
    }

    #[test]
    fn tab_ids_come_from_sandbox_names() {
        assert_eq!(tab_id("orangery-0c07269b-e130"), "0c07269b-e130");
        assert_eq!(tab_id("pitwall-0c07269b-e130"), "0c07269b-e130");
    }
}

/// Tests against the real `sbx`: ignored by default (CI can't sign in to
/// Docker or nest VMs on macOS). Run them with `npm run test:sbx` after
/// `sbx login` and `sbx policy init balanced`. They use Orangery's own code
/// paths (detection, argv, PTY, policy commands) and clean up after themselves.
#[cfg(test)]
mod live {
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
        let dir = tempfile::Builder::new().prefix(".orangery-sbx-test-").tempdir_in(home).unwrap();
        dir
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
        let added = json["rules"].as_array().unwrap().iter().find(|r| r["resources"][0] == host.as_str()).expect("listed in the JSON");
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
            .spawn(&argv, &folder, &[], 120, 30, move |b| sink.lock().unwrap().extend(b), move || {
                let _ = exited_tx.send(());
            })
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
        let inj = Injection { dir: dunce::canonicalize(files.path()).unwrap().join("tab"), port, token: mcp::new_token(), mcp: true, aws: None };
        registry.register_with(&inj.token, mcp::Client { session: 3, folder: folder.clone(), window: "main".into(), sandbox: Some(name.clone()) });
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
            let r = run_sbx(&["exec", &n, "sh", "-c", &format!("cd {} && {s} edit --wait notes.md", f.display())], Duration::from_secs(120));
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
        let asked = mcp_call(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"request_access","arguments":{"host":"example.org","reason":"docs"}}}"#);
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
        let env = run_sbx(&["exec", &name, "sh", "-c", "echo \"[$EDITOR][$ORANGERY_BIN][$ORANGERY_MCP_TOKEN]\""], Duration::from_secs(120)).unwrap();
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
        let id = ptys.spawn(&argv, &folder, &[], 120, 30, move |b| sink.lock().unwrap().extend(b), || {}).expect("spawn sbx run");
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
        wait_for("the result", Duration::from_secs(30), || std::fs::read_to_string(&result).is_ok_and(|s| s.contains("writable")));
        let r = std::fs::read_to_string(&result).unwrap();
        assert!(r.contains("env=reached-the-sandbox"), "the env file reaches the session: {r}");
        assert!(r.contains("from the host"), "the extra folder is there, same path: {r}");
        assert!(r.contains("docs-read-only") && !docs.join("new").exists(), "read-only stays read-only: {r}");
        assert!(r.contains("out-writable") && out.join("made-inside").exists(), "writable is writable: {r}");
        let _ = ptys.kill(id);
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
        proxy.register(&akid, crate::aws::Session { profile: profile.clone(), region: region.clone(), sandbox: name.clone() });
        let inj = Injection {
            dir: dunce::canonicalize(files.path()).unwrap().join("tab"),
            port: 1, // no MCP server in this test
            token: crate::mcp::new_token(),
            mcp: false,
            aws: Some((akid.clone(), aws_port, region.clone())),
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
}

#[cfg(test)]
mod folders_and_login {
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
        let args = create_args(&spec(vec![m(&docs, false), m(&out, true)]), Path::new("/w/repo"), None).unwrap();
        assert_eq!(
            args[args.len() - 3..],
            ["/w/repo".to_string(), format!("{}:ro", docs.display()), out.to_string_lossy().into_owned()]
        );
    }

    #[test]
    fn refuses_folders_that_are_missing_too_broad_or_unsafe_for_sbx() {
        let tmp = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(tmp.path()).unwrap();
        let odd = base.join("a:b");
        std::fs::create_dir(&odd).unwrap();
        std::fs::write(base.join("file"), "").unwrap();
        for (path, why) in [
            ("relative/path".to_string(), "full path"),
            (base.join("missing").to_string_lossy().into_owned(), "no such folder"),
            (base.join("file").to_string_lossy().into_owned(), "not a folder"),
            (odd.to_string_lossy().into_owned(), "':'"),
            ("/".to_string(), "too broad"),
            (base.to_string_lossy().into_owned(), "too broad"),
        ] {
            let err = valid_mount(&path, Some(&base)).unwrap_err();
            assert!(err.contains(why), "{path}: {err}");
        }
        assert!(create_args(&spec(vec![Mount { path: "/nope/x".into(), write: false }]), Path::new("/w"), None).is_err());
    }

    #[test]
    fn claude_login_is_a_private_env_file_given_to_claude_only() {
        let tmp = tempfile::tempdir().unwrap();
        let token = format!("sk-ant-oat01-{}", "A1b2_-".repeat(10));
        assert!(set_claude_login(tmp.path(), "sk-ant-x\nEVIL=1").is_err());
        assert!(set_claude_login(tmp.path(), "not-a-token-at-all-really").is_err());
        set_claude_login(tmp.path(), &format!("  {token}\n")).unwrap();
        let path = claude_login_path(tmp.path());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("CLAUDE_CODE_OAUTH_TOKEN={token}\n"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let argv = |agent: &str| {
            let s = SandboxSpec { agent: agent.into(), ..spec(vec![]) };
            sbx_argv_full(Path::new("/bin/sbx"), &s, Path::new("/w"), None, Some(&path)).unwrap()
        };
        assert_eq!(argv("claude")[..6], ["/bin/sbx", "run", "--name", "orangery-abc", "--env-file", &path.to_string_lossy()]);
        assert!(!argv("codex").contains(&"--env-file".to_string()), "only Claude gets Claude's login");
        assert!(!argv("claude").iter().any(|a| a.contains("sk-ant")), "never on the command line");
        remove_claude_login(tmp.path()).unwrap();
        remove_claude_login(tmp.path()).unwrap();
        assert!(!path.exists());
    }
}

