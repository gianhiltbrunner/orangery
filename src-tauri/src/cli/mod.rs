//! `orangery <command>`: a small CLI in the app's own executable, so agents
//! (and scripts) can drive Orangery from a shell without MCP tools costing
//! context in every conversation.
//!
//! - `open`, `selection`, `status` talk to the running app through the same
//!   localhost server and per-session token as MCP (`ORANGERY_MCP_URL`,
//!   `ORANGERY_MCP_TOKEN`), so they work from inside a Orangery session only.
//! - `settings`, `profile` edit `settings.json` directly, with the same
//!   limits the app applies; the app watches the file and reloads it.
//!
//! Without a known command the executable starts the app as usual.

use std::io::Write;
use std::path::PathBuf;

use serde_json::json;

/// Must match `identifier` in tauri.conf.json: Tauri names the config dir after it.
pub const IDENTIFIER: &str = "ch.hiltbrunner.orangery";

use crate::agents::AgentKind;

mod profile;
mod sandbox;
mod session;
mod settings;

use profile::profile;
use sandbox::sandbox_cmd;
use session::{call_tool, conversation, edit, open, status};
use settings::settings;
pub use settings::{FONT_SIZE, THEMES, UI_FONTS, UI_SCALE};

/// Every command `run` answers. A name missing here starts the whole app
/// instead (a hook calling it would open a window each time), so a test
/// checks `run`'s match against this list.
const COMMANDS: &[&str] =
    &["open", "edit", "selection", "status", "settings", "profile", "sandbox", crate::agents::HOOK_COMMAND, "help"];

const HELP: &str = "\
Usage: orangery <command> [args]

Inside a Orangery session:
  open <path>[:line[-end]] [--diff]   Show a file in the preview (--diff: its changes)
  edit [--wait] <path>               Open a file in Orangery's editor; --wait returns when
                                     you click Done (sessions have EDITOR='orangery edit --wait')
  selection                          Print the text selected in the preview
  status busy|idle|attention [msg]   Report this session's state (e.g. from agent hooks)

Settings (applied to the running app at once):
  settings [get [key]]               Print all settings, or one
  settings set <key> <value>         Change one: theme, uiFont, uiScale,
                                     terminalFontSize, editorVim,
                                     notifications, reopenLastFolder, startup,
                                     requireSandbox, mcpServer
  settings keys                      List keys and allowed values
  settings path                      Print the settings file's path
  profile list [--json]              List session profiles
  profile add --name <n> --command <c> [--resume <c>] [--disabled] [--sandbox host|sbx]
                    [--agent <agent>|none|auto]
  profile edit <id> [--name <n>] [--command <c>] [--resume <c>] [--mcp on|off]
                    [--agent <agent>|none|auto] (which agent it runs; auto:
                                            the program its command starts)
                    [--sandbox host|sbx] [--allow-host <h>] [--deny-host <h>]
                    [--unlist-host <h>]     (host flags repeat; they're this
                                            agent's own sandbox network rules)
                    [--aws <profile>:<region>] [--aws-default <profile>]
                    [--no-aws]              (AWS in its sandbox, signed on this
                                            computer as these host profiles;
                                            --aws repeats and replaces the list,
                                            up to 8; the agent picks one with
                                            --profile, else the default; the
                                            secrets never enter the sandbox)
                    [--folder <path>[:rw]] [--unlist-folder <path>]
                                           (more folders for its sandbox, read-
                                            only unless :rw; repeat to add more)
  profile enable|disable|remove <id>

Sandbox (Docker Sandboxes' sbx, installed separately; Orangery never installs it):
  sandbox status [--json]            Is sbx installed, are agents forced into it,
                                     is Orangery's MCP server on
  sandbox rules                      sbx's global network rules (sbx policy ls)
  sandbox allow|block <host>         Allow / block a host for every sandbox
  sandbox remove <host>              Drop a global rule
{LOGINS}  Hosts: a domain (*.wildcard ok), an IPv4 address or [v6], optionally :port.

  help, --help                       This text
  --version                          Print the version
";

/// What the CLI reads from its environment, injectable for tests.
pub struct Env {
    /// `ORANGERY_MCP_URL`: the running app's endpoint, set in its sessions.
    pub url: Option<String>,
    /// `ORANGERY_MCP_TOKEN`: this session's token.
    pub token: Option<String>,
    /// Where settings.json lives.
    pub config_dir: Option<PathBuf>,
    /// Relative paths given to `open` are resolved against this.
    pub cwd: PathBuf,
    /// What stdin holds, for tests; `None` reads the real stdin.
    pub input: Option<String>,
    /// `ORANGERY_TAB_ID`: the tab this session belongs to.
    pub tab_id: Option<String>,
}

impl Env {
    pub fn from_process() -> Self {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        Self {
            url: var("ORANGERY_MCP_URL"),
            token: var("ORANGERY_MCP_TOKEN"),
            config_dir: var("ORANGERY_CONFIG_DIR").map(PathBuf::from).or_else(default_config_dir),
            cwd: std::env::current_dir().unwrap_or_default(),
            input: None,
            tab_id: var("ORANGERY_TAB_ID"),
        }
    }
}

/// Tauri's app config dir, for when the CLI runs outside a session.
fn default_config_dir() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let base = var("HOME").map(|h| h.join("Library/Application Support"));
    #[cfg(windows)]
    let base = var("APPDATA");
    #[cfg(all(unix, not(target_os = "macos")))]
    let base = var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|h| h.join(".config")));
    let base = base?;
    // Until the app first starts under its new name and moves its settings.
    let (new, old) = (base.join(IDENTIFIER), base.join(crate::settings::OLD_IDENTIFIER));
    Some(if !new.exists() && old.is_dir() { old } else { new })
}

/// Whether these arguments (without the program name) are a CLI call
/// rather than a normal app start.
pub fn is_cli(args: &[String]) -> bool {
    args.first().is_some_and(|a| {
        COMMANDS.contains(&a.as_str())
            || crate::agents::HOOK_ALIASES.contains(&a.as_str())
            || matches!(a.as_str(), "-h" | "--help" | "--version")
    })
}

/// [`HELP`] with a line per agent that has a sandbox login.
fn help() -> String {
    let logins: String = AgentKind::ALL
        .into_iter()
        .filter_map(|a| a.login().map(|l| (a, l)))
        .map(|(a, l)| {
            let cmd = format!("sandbox {}-login set|remove", a.id());
            format!(
                "  {cmd:<35}{name}'s subscription login for every\n{pad}{name} sandbox: run `{how}`,\n{pad}then pipe the token in (stdin), e.g.\n{pad}pbpaste | orangery sandbox {id}-login set\n",
                name = a.name(),
                how = l.how,
                id = a.id(),
                pad = " ".repeat(37),
            )
        })
        .collect();
    HELP.replace("{LOGINS}", &logins)
}

/// Runs the CLI if the process arguments ask for it; `None` starts the app.
pub fn main() -> Option<i32> {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    if !is_cli(&args) {
        // Inside a Orangery session (a tab, or a hook an agent runs there) a
        // command Orangery doesn't know is an error, never a second app that
        // restores the same tabs, whose agents run the same hooks again.
        // (No arguments still starts the app: `npm run tauri dev` in a tab.)
        let inside = std::env::var_os("ORANGERY_TAB_ID").is_some() || std::env::var_os("ORANGERY_MCP_TOKEN").is_some();
        if let Some(cmd) = args.first().filter(|a| inside && !a.starts_with("-psn")) {
            eprintln!("orangery: unknown command {cmd:?}\nRun `orangery help` for usage.");
            return Some(2);
        }
        return None;
    }
    #[cfg(windows)]
    attach_console();
    let code = run(&args, &Env::from_process(), &mut std::io::stdout(), &mut std::io::stderr());
    Some(code)
}

/// Release builds on Windows are GUI programs with no console of their own;
/// borrow the one of the shell that started us so output shows up.
#[cfg(windows)]
fn attach_console() {
    unsafe extern "system" {
        fn AttachConsole(process_id: u32) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    // Fails harmlessly when there is no parent console or one is attached.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[derive(Debug, PartialEq)]
enum Error {
    /// Wrong arguments: exit 2 with a usage hint.
    Usage(String),
    /// The command couldn't be done: exit 1.
    Failed(String),
}

type Result<T = ()> = std::result::Result<T, Error>;

fn usage<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Usage(msg.into()))
}

fn failed<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Failed(msg.into()))
}

/// Runs one CLI call and returns its exit code.
pub fn run(args: &[String], env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    match dispatch(args, env, out) {
        Ok(()) => 0,
        Err(Error::Usage(msg)) => {
            let _ = writeln!(err, "orangery: {msg}\nRun `orangery help` for usage.");
            2
        }
        Err(Error::Failed(msg)) => {
            let _ = writeln!(err, "orangery: {msg}");
            1
        }
    }
}

fn dispatch(args: &[String], env: &Env, out: &mut dyn Write) -> Result {
    let rest = &args[1.min(args.len())..];
    let say = |out: &mut dyn Write, s: &str| writeln!(out, "{s}").map_err(|e| Error::Failed(e.to_string()));
    match args.first().map(String::as_str) {
        None | Some("help" | "-h" | "--help") => write!(out, "{}", help()).map_err(|e| Error::Failed(e.to_string())),
        Some("--version") => say(out, &format!("orangery {}", env!("CARGO_PKG_VERSION"))),
        Some("open") => open(rest, env, out),
        Some("edit") => edit(rest, env),
        Some("selection") => {
            no_more(rest)?;
            let text = call_tool(env, "get_selection", json!({}))?;
            say(out, &text)
        }
        Some("status") => status(rest, env),
        Some("conversation") => conversation(env),
        Some(alias) if crate::agents::HOOK_ALIASES.contains(&alias) => conversation(env),
        Some("settings") => settings(rest, env, out),
        Some("profile") => profile(rest, env, out),
        Some("sandbox") => sandbox_cmd(rest, env, out),
        Some(other) => usage(format!("unknown command {other:?}")),
    }
}

fn no_more(rest: &[String]) -> Result {
    match rest.first() {
        Some(extra) => usage(format!("unexpected argument {extra:?}")),
        None => Ok(()),
    }
}

/// `--name x --command y` → pairs; flags without values listed in `switches`.
fn options<'a>(args: &'a [String], valued: &[&str], switches: &[&str]) -> Result<Vec<(&'a str, Option<&'a str>)>> {
    let mut found = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let name = a.as_str();
        if switches.contains(&name) {
            found.push((name, None));
        } else if valued.contains(&name) {
            let Some(v) = it.next() else { return usage(format!("{name} needs a value")) };
            found.push((name, Some(v.as_str())));
        } else {
            return usage(format!("unexpected argument {name:?}"));
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests;
