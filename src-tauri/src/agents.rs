//! Everything vendor-specific about the agents Orangery knows, behind one
//! adapter per agent ([`AgentKind`]): how a profile is recognised, the
//! variables a session gets, Claude's settings/hook file and its per-tab
//! conversation file, sandbox logins, MCP configs inside a sandbox and the
//! inherited variables to strip. The rest of the app calls the generic
//! functions here and never names an agent (src/lib/agents.ts is the
//! frontend's copy of the table).
//!
//! Per-session environment that connects agents to Orangery's MCP server.
//! Built-in profiles reference these variables, so no agent config is edited:
//!
//! - `ORANGERY_MCP_URL`, `ORANGERY_MCP_TOKEN`: the endpoint and this session's token
//!   (Codex: `-c mcp_servers.orangery.url=… bearer_token_env_var=ORANGERY_MCP_TOKEN`)
//! - `ORANGERY_MCP_CONFIG`: a Claude Code `--mcp-config` file
//! - `ORANGERY_OPENCODE_CONFIG`: inline config for `OPENCODE_CONFIG_CONTENT`
//! - `ORANGERY_PI_EXTENSION`: the pi extension to load with `-e`
//! - `ORANGERY_CLAUDE_SESSION`, `ORANGERY_CLAUDE_SETTINGS`: the conversation a
//!   Claude tab resumes, and Claude settings with Orangery's SessionStart hook
//!
//! Sessions also get the `orangery` CLI (see cli/): a launcher for the app's
//! own executable in a folder put first on `PATH`, `ORANGERY_BIN` pointing at
//! the executable, `ORANGERY_CONFIG_DIR` where its settings live, and
//! `EDITOR=orangery edit --wait`.

use std::path::{Path, PathBuf};

use serde_json::json;

// --- The adapter table ----------------------------------------------------

/// The agents with an adapter, by id: as `AGENT_KINDS` in src/lib/agents.ts
/// (a frontend test keeps them in sync). A profile's optional `agent` field
/// takes one of these, or `none`.
pub const AGENTS: &[&str] = &["claude", "codex", "opencode", "pi"];
/// Built-in profile ids, as `BUILTIN_PROFILES` in src/lib/settings.svelte.ts.
pub const BUILTIN_PROFILES: &[&str] = &["claude", "codex", "opencode", "pi", "shell"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentKind {
    Claude,
    Codex,
    Opencode,
    Pi,
}

impl AgentKind {
    pub const ALL: [AgentKind; 4] = [AgentKind::Claude, AgentKind::Codex, AgentKind::Opencode, AgentKind::Pi];

    pub fn id(self) -> &'static str {
        AGENTS[self as usize]
    }

    /// For messages: "Claude login for sandboxes".
    pub fn name(self) -> &'static str {
        match self {
            AgentKind::Claude => "Claude",
            AgentKind::Codex => "Codex",
            AgentKind::Opencode => "opencode",
            AgentKind::Pi => "pi",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.id() == id)
    }

    /// The agent a profile runs: its explicit `agent` field if it has one
    /// (`none`: no agent), else the program its command starts.
    pub fn detect(command: &str, explicit: Option<&str>) -> Option<Self> {
        match explicit.map(str::trim).filter(|e| !e.is_empty()) {
            Some(e) => Self::from_id(e),
            None => program(command).and_then(Self::from_id),
        }
    }

    /// The agent's name for sandbox providers (`sbx run <name>`), if they can run it.
    pub fn sandbox_agent(self) -> Option<&'static str> {
        match self {
            AgentKind::Pi => None,
            a => Some(a.id()),
        }
    }

    pub fn from_sandbox_agent(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.sandbox_agent() == Some(name))
    }

    /// Arguments, before its own, that connect the agent in a sandbox to
    /// Orangery's MCP server at `mcp_url`, with files from
    /// [`sandbox_mcp_files`] in `dir`.
    pub fn sandbox_mcp_args(self, dir: &Path, mcp_url: &str) -> Vec<String> {
        match self {
            AgentKind::Claude => {
                vec!["--mcp-config".into(), dir.join(CLAUDE_SANDBOX_MCP).to_string_lossy().into_owned()]
            }
            AgentKind::Codex => vec![
                "-c".into(),
                format!("mcp_servers.orangery.url={mcp_url}"),
                "-c".into(),
                "mcp_servers.orangery.bearer_token_env_var=ORANGERY_MCP_TOKEN".into(),
            ],
            // opencode: OPENCODE_CONFIG (see `sandbox_mcp_env`).
            AgentKind::Opencode | AgentKind::Pi => vec![],
        }
    }

    /// The subscription login a sandbox of this agent can be given, if any.
    pub fn login(self) -> Option<&'static Login> {
        match self {
            AgentKind::Claude => Some(&CLAUDE_LOGIN),
            _ => None,
        }
    }
}

/// Whether `v` is a valid `agent` field of a profile.
pub fn valid_agent_field(v: &str) -> bool {
    v == "none" || AGENTS.contains(&v)
}

/// The program a shell command starts: the base name of its first word,
/// after any `NAME=value` assignments (`FOO=1 /usr/bin/claude -c` → `claude`),
/// without a Windows extension. As `programName` in src/lib/agents.ts.
pub fn program(command: &str) -> Option<&str> {
    let is_assignment = |w: &str| {
        w.split_once('=').is_some_and(|(name, _)| {
            name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
    };
    let word = command.split_whitespace().find(|w| !is_assignment(w))?;
    let word = word.trim_matches(|c| c == '"' || c == '\'');
    let base = word.rsplit(['/', '\\']).next().unwrap_or(word);
    let lower = base.to_ascii_lowercase();
    let base =
        [".exe", ".cmd", ".ps1"].iter().find(|e| lower.ends_with(*e)).map_or(base, |e| &base[..base.len() - e.len()]);
    (!base.is_empty()).then_some(base)
}

/// Variables a running agent sets for its own children. If the app was
/// launched from inside such a session they would leak into ours and make
/// the agent think it is a sub-session (Claude Code's). User config like
/// `CLAUDE_CODE_USE_BEDROCK` stays.
pub const INHERITED_VARS: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_PID",
    "CLAUDE_EFFORT",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
];

// --- Per-tab conversations (Claude) ----------------------------------------

/// The CLI command agents' hooks call to report the conversation a tab runs
/// (see [`conversation_from_hook`]), and older names for it: Claude settings
/// files written by earlier versions call `orangery claude-session`.
pub const HOOK_COMMAND: &str = "conversation";
pub const HOOK_ALIASES: &[&str] = &["claude-session"];

/// Claude settings every host session's Claude gets (`--settings`): a
/// SessionStart hook that tells Orangery which conversation the tab runs, so
/// a restart resumes it even after `/clear`, `/resume` or compaction. The
/// hook is quiet and harmless when Orangery's server is off.
const CLAUDE_SETTINGS: &str = r#"{
  "hooks": {
    "SessionStart": [
      { "hooks": [{ "type": "command", "command": "\"$ORANGERY_BIN\" conversation", "timeout": 10 }] }
    ]
  }
}
"#;

/// Writes [`CLAUDE_SETTINGS`] into `config_dir` (once per run) and returns its path.
fn claude_settings(config_dir: &Path) -> Option<PathBuf> {
    static PATH: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        let path = config_dir.join("claude-settings.json");
        std::fs::create_dir_all(config_dir).ok()?;
        std::fs::write(&path, CLAUDE_SETTINGS).ok()?;
        Some(path)
    })
    .clone()
}

/// The conversation id in a hook's JSON on stdin (Claude's SessionStart
/// hook: `{"session_id": "<uuid>", …}`), lowercase.
pub fn conversation_from_hook(input: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(input).ok()?;
    v["session_id"].as_str().filter(|id| crate::mcp::is_uuid(id)).map(str::to_ascii_lowercase)
}

/// The conversation an agent last ran in a tab, as its hook wrote it: one
/// small file per tab (`claude-sessions/<tab id>`, the only copy), written
/// as soon as the agent starts one, so it survives the app quitting right
/// after a `/clear`.
fn conversation_file(dir: &Path, tab: &str) -> Option<PathBuf> {
    crate::mcp::is_uuid(tab).then(|| dir.join("claude-sessions").join(tab.to_ascii_lowercase()))
}

pub fn record_conversation(dir: &Path, tab: &str, id: &str) -> anyhow::Result<()> {
    anyhow::ensure!(crate::mcp::is_uuid(id), "not a conversation id");
    let path = conversation_file(dir, tab).ok_or_else(|| anyhow::anyhow!("not a tab id"))?;
    std::fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, id.to_ascii_lowercase())?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

pub fn conversation(dir: &Path, tab: &str) -> Option<String> {
    let id = std::fs::read_to_string(conversation_file(dir, tab)?).ok()?;
    let id = id.trim();
    crate::mcp::is_uuid(id).then(|| id.to_ascii_lowercase())
}

/// Drops the files of tabs not used for `max_age` (closed long ago).
pub fn prune_conversations(dir: &Path, max_age: std::time::Duration) {
    let Ok(entries) = std::fs::read_dir(dir.join("claude-sessions")) else { return };
    for e in entries.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > max_age);
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The conversation tab `tab` resumes: the file's. Tabs saved by earlier
/// versions kept their own copy (`legacy`): with no file yet it is moved
/// into one. Else the tab's own id (its first conversation's).
pub fn resume_conversation(dir: Option<&Path>, tab: &str, legacy: Option<&str>) -> String {
    if let Some(id) = dir.and_then(|d| conversation(d, tab)) {
        return id;
    }
    match legacy.filter(|id| crate::mcp::is_uuid(id)) {
        Some(id) => {
            if let Some(d) = dir {
                let _ = record_conversation(d, tab, id);
            }
            id.to_ascii_lowercase()
        }
        None => tab.to_ascii_lowercase(),
    }
}

/// What the adapters give every host tab, whatever its profile runs (only
/// the matching agent reads its own variables): the conversation a Claude tab
/// resumes and Claude's hook settings. `tab` is the tab's id, if valid.
pub fn tab_env(config_dir: Option<&Path>, tab: Option<&str>, legacy: Option<&str>) -> Vec<(String, String)> {
    let mut env = vec![];
    if let Some(tab) = tab {
        env.push(("ORANGERY_CLAUDE_SESSION".into(), resume_conversation(config_dir, tab, legacy)));
    }
    // The hook works with or without the MCP server.
    if let Some(path) = config_dir.and_then(claude_settings) {
        env.push(("ORANGERY_CLAUDE_SETTINGS".into(), path.to_string_lossy().into_owned()));
    }
    env
}

// --- Sandboxes ----------------------------------------------------------

const CLAUDE_SANDBOX_MCP: &str = "claude-mcp.json";

/// The agents' MCP configs for a sandbox's Orangery folder (file name,
/// contents), for Orangery's server at `mcp_url` with the tab's `token`.
pub fn sandbox_mcp_files(mcp_url: &str, token: &str) -> anyhow::Result<Vec<(&'static str, Vec<u8>)>> {
    let auth = format!("Bearer {token}");
    let claude = json!({ "mcpServers": { "orangery": { "type": "http", "url": mcp_url, "headers": { "Authorization": auth } } } });
    let opencode = json!({ "mcp": { "orangery": { "type": "remote", "url": mcp_url, "enabled": true, "headers": { "Authorization": auth } } } });
    Ok(vec![
        (CLAUDE_SANDBOX_MCP, serde_json::to_vec_pretty(&claude)?),
        ("opencode.json", serde_json::to_vec_pretty(&opencode)?),
    ])
}

/// Environment, set when a sandbox is created, that points agents at the
/// files of [`sandbox_mcp_files`] in `dir`.
pub fn sandbox_mcp_env(dir: &Path) -> Vec<String> {
    vec![format!("OPENCODE_CONFIG={}", dir.join("opencode.json").display())]
}

/// A subscription login for an agent in sandboxes: an env file only this
/// user can read, handed to the sandbox provider (`sbx run --env-file`) so
/// the token is never on a command line.
pub struct Login {
    file: &'static str,
    var: &'static str,
    prefix: &'static str,
    /// What gives the user a token.
    pub how: &'static str,
}

/// Claude's (`CLAUDE_CODE_OAUTH_TOKEN=…`, from `claude setup-token`).
const CLAUDE_LOGIN: Login =
    Login { file: "claude-login.env", var: "CLAUDE_CODE_OAUTH_TOKEN", prefix: "sk-ant-", how: "claude setup-token" };

impl Login {
    pub fn path(&self, config_dir: &Path) -> PathBuf {
        config_dir.join("secrets").join(self.file)
    }

    pub fn stored(&self, config_dir: &Path) -> bool {
        self.path(config_dir).is_file()
    }

    /// A token, loosely: the prefix, then URL-safe characters only, so it
    /// can't break the env file.
    pub fn valid(&self, t: &str) -> bool {
        t.starts_with(self.prefix)
            && (20..=400).contains(&t.len())
            && t.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    }

    /// Stores the token (0600, written then renamed into place).
    pub fn set(&self, config_dir: &Path, token: &str) -> Result<(), String> {
        let token = token.trim();
        if !self.valid(token) {
            return Err(format!("that isn't a token from `{}` (it starts with {})", self.how, self.prefix));
        }
        let path = self.path(config_dir);
        let dir = path.parent().unwrap();
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let tmp = dir.join(format!(".{}.tmp", self.file));
        let mut open = std::fs::OpenOptions::new();
        open.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            open.mode(0o600);
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
        let mut f = open.open(&tmp).map_err(|e| e.to_string())?;
        std::io::Write::write_all(&mut f, format!("{}={token}\n", self.var).as_bytes()).map_err(|e| e.to_string())?;
        drop(f);
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
    }

    pub fn remove(&self, config_dir: &Path) -> Result<(), String> {
        match std::fs::remove_file(self.path(config_dir)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}

/// The agent (by id) whose sandbox login is meant, if it has one.
pub fn login_of(agent: &str) -> Result<&'static Login, String> {
    AgentKind::from_id(agent).and_then(AgentKind::login).ok_or_else(|| format!("{agent:?} has no sandbox login"))
}

/// The stored login file to give a sandbox running `sandbox_agent`, if any.
pub fn sandbox_login(config_dir: &Path, sandbox_agent: &str) -> Option<PathBuf> {
    let login = AgentKind::from_sandbox_agent(sandbox_agent)?.login()?;
    Some(login.path(config_dir)).filter(|p| p.is_file())
}

// --- Host sessions --------------------------------------------------------

const PI_EXTENSION: &str = include_str!("../agents/orangery-pi.ts");

pub struct Agents {
    url: String,
    port: u16,
    dir: PathBuf,
    pi_extension: PathBuf,
    /// Holds the `orangery` launcher.
    bin: PathBuf,
    exe: PathBuf,
    config_dir: PathBuf,
}

impl Agents {
    /// `dir` holds generated files; it must not be writable from a sandbox.
    /// `exe` is the app's executable, which is also the CLI; `config_dir`
    /// holds settings.json.
    pub fn new(port: u16, dir: &Path, exe: &Path, config_dir: &Path) -> anyhow::Result<Self> {
        std::fs::create_dir_all(dir.join("mcp"))?;
        let pi_extension = dir.join("orangery-pi.ts");
        std::fs::write(&pi_extension, PI_EXTENSION)?;
        let bin = dir.join("bin");
        write_launcher(&bin, exe)?;
        Ok(Self {
            url: format!("http://127.0.0.1:{port}/mcp"),
            port,
            dir: dir.to_path_buf(),
            pi_extension,
            bin,
            exe: exe.to_path_buf(),
            config_dir: config_dir.to_path_buf(),
        })
    }

    /// The MCP server's port on 127.0.0.1.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Where a sandboxed tab's files live (see `sandbox::Injection`).
    pub fn sandbox_dir(&self, tab_id: &str) -> PathBuf {
        self.dir.join("sbx").join(tab_id)
    }

    fn claude_config(&self, token: &str) -> PathBuf {
        self.dir.join("mcp").join(format!("{token}.json"))
    }

    /// Writes the session's files and returns its environment.
    pub fn session_env(&self, token: &str) -> anyhow::Result<Vec<(String, String)>> {
        let claude = self.claude_config(token);
        let config = json!({
            "mcpServers": {
                "orangery": { "type": "http", "url": self.url, "headers": { "Authorization": format!("Bearer {token}") } }
            }
        });
        write_private(&claude, &serde_json::to_vec_pretty(&config)?)?;
        let opencode = json!({
            "mcp": { "servers": { "orangery": {
                "type": "remote",
                "url": self.url,
                "oauth": false,
                "headers": { "Authorization": "Bearer {env:ORANGERY_MCP_TOKEN}" }
            } } }
        });
        Ok(vec![
            ("ORANGERY_MCP_URL".into(), self.url.clone()),
            ("ORANGERY_MCP_TOKEN".into(), token.into()),
            ("ORANGERY_MCP_CONFIG".into(), claude.to_string_lossy().into_owned()),
            ("ORANGERY_OPENCODE_CONFIG".into(), opencode.to_string()),
            ("ORANGERY_PI_EXTENSION".into(), self.pi_extension.to_string_lossy().into_owned()),
            ("ORANGERY_BIN".into(), self.exe.to_string_lossy().into_owned()),
            ("ORANGERY_CONFIG_DIR".into(), self.config_dir.to_string_lossy().into_owned()),
            ("PATH".into(), self.path_with_bin(std::env::var_os("PATH"))),
            // Programs that open an editor (git commit, Claude's Ctrl+G) use
            // Orangery's. A user's own `export EDITOR=…` in their shell config
            // runs later and wins; $VISUAL is left alone for the same reason.
            ("EDITOR".into(), "orangery edit --wait".into()),
        ])
    }

    /// `PATH` with the launcher's folder first.
    fn path_with_bin(&self, path: Option<std::ffi::OsString>) -> String {
        let rest = path.iter().flat_map(std::env::split_paths);
        let all: Vec<PathBuf> = std::iter::once(self.bin.clone()).chain(rest.filter(|p| *p != self.bin)).collect();
        std::env::join_paths(all).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
    }

    pub fn end_session(&self, token: &str) {
        let _ = std::fs::remove_file(self.claude_config(token));
    }
}

/// Writes `orangery` (`orangery.cmd` on Windows) into `bin`, running `exe`.
fn write_launcher(bin: &Path, exe: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(bin)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let quoted = exe.to_string_lossy().replace('\'', "'\\''");
        let path = bin.join("orangery");
        std::fs::write(&path, format!("#!/bin/sh\nexec '{quoted}' \"$@\"\n"))?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(windows)]
    std::fs::write(bin.join("orangery.cmd"), format!("@echo off\r\n\"{}\" %*\r\n", exe.display()))?;
    Ok(())
}

/// The Claude config holds the token, so only the user may read it.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
        f.write_all(bytes)
    }
    #[cfg(not(unix))]
    std::fs::write(path, bytes)
}

#[cfg(test)]
mod tests;
