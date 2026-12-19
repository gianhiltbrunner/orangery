//! Sandbox providers: run a session's agent outside the host, in something
//! Orangery doesn't ship but can start. This module is the generic part
//! (specs, validation, the per-tab folder Orangery gives a sandbox, and the
//! operations the app calls, routed by [`Provider`]); each provider has its
//! own module. The first and only one so far: Docker Sandboxes' `sbx` CLI
//! ([`sbx`]: one microVM per sandbox; the project folder is mounted at the
//! same path, live, so previews and paths work unchanged).
//!
//! Orangery comes along unless its MCP server is off: each tab's sandbox gets
//! a read-only folder (the `orangery` script as `$EDITOR` and CLI, the agent's
//! MCP config, this tab's token) and an allow rule for Orangery's port, which
//! the provider's proxy turns into `localhost:<port>` on the host. With the
//! server off, none of that happens. What an agent needs in there (its MCP
//! flags, its login) comes from its adapter in agents.rs.

pub mod sbx;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// A sandbox provider. Specs and commands name one by id; none named means
/// [`Provider::DEFAULT`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    /// Docker Sandboxes (`sbx`), installed separately.
    Sbx,
}

fn default_provider() -> String {
    Provider::DEFAULT.id().into()
}

/// Waits (at most `timeout`) until removals asked for have started their
/// provider's command, which then outlives Orangery.
#[cfg(target_os = "macos")]
pub fn wait_for_removals(timeout: std::time::Duration) {
    sbx::wait_for_removals(timeout);
}

/// Whether a command line is a provider's background service, which is meant
/// to outlive the tab that started it.
#[cfg(target_os = "macos")]
pub fn is_service(args: &[String]) -> bool {
    Provider::ALL.iter().any(|p| match p {
        Provider::Sbx => sbx::is_service(args),
    })
}

impl Provider {
    pub const ALL: [Provider; 1] = [Provider::Sbx];
    pub const DEFAULT: Provider = Provider::Sbx;

    pub fn id(self) -> &'static str {
        match self {
            Provider::Sbx => "sbx",
        }
    }

    /// The provider `id` names; `None` (or empty) is the default.
    pub fn parse(id: Option<&str>) -> Result<Self, String> {
        match id.map(str::trim).filter(|s| !s.is_empty()) {
            None => Ok(Self::DEFAULT),
            Some(id) => {
                Self::ALL.into_iter().find(|p| p.id() == id).ok_or_else(|| format!("unknown sandbox provider {id:?}"))
            }
        }
    }

    /// The provider that runs `spec`.
    pub fn of(spec: &SandboxSpec) -> Result<Self, String> {
        Self::parse(Some(&spec.provider))
    }

    /// What's installed, for the settings UI. Never installs anything.
    pub fn status(self) -> Status {
        match self {
            Provider::Sbx => sbx::status(),
        }
    }

    /// An error saying how to get the provider, if it isn't installed.
    pub fn ensure_installed(self) -> Result<(), String> {
        match self {
            Provider::Sbx => sbx::find_sbx(std::env::var_os("PATH"))
                .map(drop)
                .ok_or_else(|| "Docker Sandboxes (sbx) isn't installed. See Settings > Sandbox.".into()),
        }
    }

    /// Every network rule, as the provider prints them.
    pub fn policy_list(self) -> Result<String, String> {
        match self {
            Provider::Sbx => sbx::policy_list(),
        }
    }

    /// Every network rule, for the settings to lay out (sbx: its JSON).
    pub fn policy_json(self) -> Result<String, String> {
        match self {
            Provider::Sbx => sbx::policy_json(),
        }
    }

    /// Allows or blocks `host` for every sandbox, or only for sandbox `sandbox`.
    pub fn policy_set(self, allow: bool, host: &str, sandbox: Option<&str>) -> Result<String, String> {
        match self {
            Provider::Sbx => sbx::policy_set(allow, host, sandbox),
        }
    }

    /// Drops a global rule.
    pub fn policy_remove(self, host: &str) -> Result<String, String> {
        match self {
            Provider::Sbx => sbx::policy_remove(host),
        }
    }

    /// Removes a tab's sandbox, in the background.
    pub fn remove(self, name: &str) -> Result<(), String> {
        match self {
            Provider::Sbx => sbx::remove(name),
        }
    }
}

/// Before a tab starts: creates its sandbox if needed, with its agent's own
/// rules and Orangery's folder (`inj`). Slow the first time, so the frontend
/// runs it before the terminal, which then only attaches ([`run_argv`]).
pub fn prepare(spec: &SandboxSpec, folder: &Path, inj: Option<&Injection>) -> Result<(), String> {
    match Provider::of(spec)? {
        Provider::Sbx => sbx::prepare(spec, folder, inj),
    }
}

/// The argv a sandboxed session's PTY runs instead of a login shell.
/// `login`: an env file with the agent's login (see `agents::sandbox_login`).
pub fn run_argv(
    spec: &SandboxSpec,
    folder: &Path,
    inj: Option<&Injection>,
    login: Option<&Path>,
) -> Result<Vec<String>, String> {
    match Provider::of(spec)? {
        Provider::Sbx => {
            let exe = sbx::find_sbx(std::env::var_os("PATH"))
                .ok_or("Docker Sandboxes (sbx) isn't installed. See Settings > Sandbox.")?;
            sbx::sbx_argv_full(&exe, spec, folder, inj, login)
        }
    }
}

/// Agents a sandbox can run, by their sandbox names (`shell`: a plain shell).
pub fn agents() -> Vec<&'static str> {
    let mut all: Vec<&str> = crate::agents::AgentKind::ALL.into_iter().filter_map(|a| a.sandbox_agent()).collect();
    all.push("shell");
    all
}

/// What the frontend asks for: run `agent` with `args` in sandbox `name`.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SandboxSpec {
    /// Which provider runs it ([`Provider`]); missing in specs saved
    /// before there was a choice: `sbx`.
    #[serde(default = "default_provider")]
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

/// AWS for a sandbox: the host profiles whose credentials sign its requests
/// (each with its region), and the one used without `--profile`.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AwsSpec {
    pub profiles: Vec<AwsProfile>,
    #[serde(default)]
    pub default: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AwsProfile {
    pub profile: String,
    pub region: String,
}

impl AwsSpec {
    /// The profiles (name, region) and the default, if all are valid (see [`crate::aws::checked`]).
    pub fn checked(&self) -> Option<(Vec<(String, String)>, String)> {
        let list: Vec<(String, String)> = self.profiles.iter().map(|p| (p.profile.clone(), p.region.clone())).collect();
        crate::aws::checked(&list, &self.default)
    }
}

/// What a tab's sandbox gets from Orangery: its folder on the host (mounted
/// read-only at the same path), the server's port and the tab's token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Injection {
    pub dir: PathBuf,
    pub port: u16,
    pub token: String,
    pub mcp: bool,
    /// AWS: the signing proxy's port and the tab's placeholder key per host profile.
    pub aws: Option<crate::aws::Access>,
}

const SCRIPT: &str = include_str!("../../agents/orangery-sandbox.sh");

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
            env.extend(crate::agents::sandbox_mcp_env(&self.dir));
        }
        env
    }

    /// Arguments that connect `agent` (a sandbox agent name) to Orangery's
    /// MCP server, before its own.
    pub fn agent_args(&self, agent: &str) -> Vec<String> {
        match crate::agents::AgentKind::from_sandbox_agent(agent) {
            Some(a) if self.mcp => a.sandbox_mcp_args(&self.dir, &format!("{}/mcp", self.url())),
            _ => vec![],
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
    let files =
        crate::agents::sandbox_mcp_files(&format!("{}/mcp", inj.url()), &inj.token).map_err(std::io::Error::other)?;
    for (name, body) in files {
        write(name, &body, 0o644)?;
    }
    crate::aws::write_config(&inj.dir, inj.aws.as_ref())?;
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

/// A host for a sandbox network rule (`sbx policy … network`): a domain (`*.` wildcard allowed), an
/// IPv4 address or `[v6]`, optionally `:port`. Nothing that could pass for a
/// flag or carry anything else.
pub fn valid_host(host: &str) -> bool {
    let port_ok = |p: &str| !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit());
    // [v6] or [v6]:port
    if let Some(rest) = host.strip_prefix('[') {
        let Some((addr, after)) = rest.split_once(']') else { return false };
        let addr_ok =
            !addr.is_empty() && addr.contains(':') && addr.bytes().all(|b| b.is_ascii_hexdigit() || b == b':');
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

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// Where `sbx` was found, if anywhere.
    pub sbx: Option<String>,
    /// `sbx version` output (first line), if it ran.
    pub sbx_version: Option<String>,
}

/// A sandbox name sbx accepts and Orangery made: `orangery-` and 2-63 of
/// `[a-z0-9-]` in all, so it can't be mistaken for a flag or another sandbox.
pub fn valid_name(name: &str) -> bool {
    name.len() <= 63
        && PREFIXES.iter().any(|p| name.strip_prefix(p).is_some_and(|rest| !rest.is_empty()))
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_by_provider_and_defaults_to_sbx() {
        assert_eq!(Provider::parse(None), Ok(Provider::Sbx));
        assert_eq!(Provider::parse(Some("")), Ok(Provider::Sbx));
        assert_eq!(Provider::parse(Some("sbx")), Ok(Provider::Sbx));
        assert!(Provider::parse(Some("docker")).unwrap_err().contains("unknown sandbox provider"));
        // Specs saved without a provider are sbx's.
        let spec: SandboxSpec =
            serde_json::from_value(serde_json::json!({ "agent": "claude", "args": [], "name": "orangery-a" })).unwrap();
        assert_eq!((spec.provider.as_str(), Provider::of(&spec)), ("sbx", Ok(Provider::Sbx)));
        let other = SandboxSpec { provider: "vm".into(), ..spec };
        assert!(prepare(&other, Path::new("/w"), None).unwrap_err().contains("unknown sandbox provider"));
        assert!(run_argv(&other, Path::new("/w"), None, None).unwrap_err().contains("unknown sandbox provider"));
        assert_eq!(agents(), ["claude", "codex", "opencode", "shell"]);
    }

    #[test]
    fn hosts_are_plain_names_addresses_or_wildcards() {
        for ok in [
            "api.anthropic.com",
            "*.npmjs.org",
            "192.168.1.10",
            "192.168.1.10:1234",
            "localhost",
            "[::1]",
            "[::1]:8080",
            "a-b.example",
        ] {
            assert!(valid_host(ok), "{ok}");
        }
        for bad in [
            "", "-rm", "--all", "a b", "a;b", "$(x)", "a/b", ".x", "x.", "a..b", "*", "*.", "x:", "x:abc", "x:123456",
            "[]", "[zz]", "[::1", "[::1]x", "::1", "a:1:2", "a\nb", "*.*.x",
        ] {
            assert!(!valid_host(bad), "{bad:?}");
        }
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

    // Paths inside the (Linux) sandbox: how sbx maps a Windows host folder
    // there isn't verified yet, so this runs on Unix hosts only.
    #[cfg(unix)]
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
            [
                "-c",
                "mcp_servers.orangery.url=http://host.docker.internal:47123/mcp",
                "-c",
                "mcp_servers.orangery.bearer_token_env_var=ORANGERY_MCP_TOKEN"
            ]
        );
        assert!(inj.agent_args("opencode").is_empty() && inj.agent_args("shell").is_empty());
        // Without MCP for the agent: still the editor and CLI, no token in env, no MCP args.
        let plain = injection(dir, false);
        assert!(plain.agent_args("claude").is_empty());
        assert!(
            plain.env("t1").iter().all(|e| !e.starts_with("ORANGERY_MCP_TOKEN") && !e.starts_with("OPENCODE_CONFIG"))
        );
        assert!(plain.env("t1").iter().any(|e| e.starts_with("EDITOR=")));
    }

    #[test]
    fn aws_specs_from_the_page_are_checked_again() {
        let spec = |aws: serde_json::Value| -> SandboxSpec {
            serde_json::from_value(serde_json::json!({
                "agent": "claude", "args": [], "name": "orangery-a", "aws": aws,
            }))
            .unwrap()
        };
        let two = spec(serde_json::json!({
            "profiles": [{ "profile": "dev", "region": "eu-west-1" }, { "profile": "prod", "region": "us-east-1" }],
            "default": "prod",
        }));
        let (list, default) = two.aws.unwrap().checked().unwrap();
        assert_eq!((list.len(), default.as_str()), (2, "prod"));
        let dup = spec(serde_json::json!({
            "profiles": [{ "profile": "dev", "region": "eu-west-1" }, { "profile": "dev", "region": "us-east-1" }],
        }));
        assert_eq!(dup.aws.unwrap().checked(), None);
        let bad = spec(serde_json::json!({ "profiles": [{ "profile": "x]\n[y", "region": "eu-west-1" }] }));
        assert_eq!(bad.aws.unwrap().checked(), None);
        assert_eq!(spec(serde_json::Value::Null).aws, None);
    }

    #[test]
    fn tab_ids_come_from_sandbox_names() {
        assert_eq!(tab_id("orangery-0c07269b-e130"), "0c07269b-e130");
        assert_eq!(tab_id("pitwall-0c07269b-e130"), "0c07269b-e130");
    }

    #[test]
    fn valid_names() {
        assert!(valid_name("orangery-0c07269b"));
        assert!(valid_name("orangery-a-1"));
        assert!(!valid_name("orangery-"));
        assert!(valid_name("pitwall-0c07269b"), "a tab's sandbox from before the rename");
        assert!(!valid_name("pitwall-"));
        assert!(!valid_name("my-sandbox"));
        assert!(Provider::Sbx.remove("not-ours").is_err());
    }
}
