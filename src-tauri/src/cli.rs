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

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Map, Value};

/// Must match `identifier` in tauri.conf.json: Tauri names the config dir after it.
pub const IDENTIFIER: &str = "ch.hiltbrunner.orangery";

/// Theme ids, as in src/lib/themes.ts (a frontend test keeps them in sync).
pub const THEMES: &[&str] =
    &["system", "light", "paper", "fog", "solarized-light", "dark", "midnight", "nord", "solarized-dark", "mocha"];
/// As `UiFont` in src/lib/settings.svelte.ts.
pub const UI_FONTS: &[&str] = &["geist", "system", "mono"];
/// As `UI_SCALE` and `FONT_SIZE` in src/lib/settings.svelte.ts.
pub const UI_SCALE: (i64, i64) = (80, 150);
pub const FONT_SIZE: (i64, i64) = (9, 24);
/// Built-in profile ids, as `BUILTIN_PROFILES` in src/lib/settings.svelte.ts.
pub const BUILTIN_PROFILES: &[&str] = &["claude", "codex", "opencode", "pi", "shell"];

/// Every command `run` answers. A name missing here starts the whole app
/// instead (a hook calling it would open a window each time), so a test
/// checks `run`'s match against this list.
const COMMANDS: &[&str] =
    &["open", "edit", "selection", "status", "settings", "profile", "sandbox", "claude-session", "help"];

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
  profile edit <id> [--name <n>] [--command <c>] [--resume <c>] [--mcp on|off]
                    [--sandbox host|sbx] [--allow-host <h>] [--deny-host <h>]
                    [--unlist-host <h>]     (host flags repeat; they're this
                                            agent's own sandbox network rules)
                    [--aws-profile <name>|off] [--aws-region <region>]
                                           (AWS in its sandbox, signed on this
                                            computer as that host profile; the
                                            secret never enters the sandbox)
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
  sandbox claude-login set|remove    Claude's subscription login for every
                                     Claude sandbox: run `claude setup-token`,
                                     then pipe the token in (stdin), e.g.
                                     pbpaste | orangery sandbox claude-login set
  Hosts: a domain (*.wildcard ok), an IPv4 address or [v6], optionally :port.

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
    args.first().is_some_and(|a| COMMANDS.contains(&a.as_str()) || matches!(a.as_str(), "-h" | "--help" | "--version"))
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
        None | Some("help" | "-h" | "--help") => write!(out, "{HELP}").map_err(|e| Error::Failed(e.to_string())),
        Some("--version") => say(out, &format!("orangery {}", env!("CARGO_PKG_VERSION"))),
        Some("open") => open(rest, env, out),
        Some("edit") => edit(rest, env),
        Some("selection") => {
            no_more(rest)?;
            let text = call_tool(env, "get_selection", json!({}))?;
            say(out, &text)
        }
        Some("status") => status(rest, env),
        Some("claude-session") => claude_session(env),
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

// --- Session commands --------------------------------------------------

fn open(args: &[String], env: &Env, out: &mut dyn Write) -> Result {
    let mut diff = false;
    let mut spec = None;
    for a in args {
        match a.as_str() {
            "--diff" => diff = true,
            s if s.starts_with("--") => return usage(format!("unknown option {s:?}")),
            s if spec.is_none() => spec = Some(s),
            s => return usage(format!("unexpected argument {s:?}")),
        }
    }
    let Some(spec) = spec else { return usage("open needs a path") };
    let (path, line, end) = split_lines(spec, &env.cwd)?;
    let path = env.cwd.join(path);
    let mut args = json!({ "path": path.to_string_lossy(), "diff": diff });
    if let Some(line) = line {
        args["line"] = json!(line);
        args["end_line"] = json!(end.unwrap_or(line));
    }
    let text = call_tool(env, "open_file", args)?;
    writeln!(out, "{text}").map_err(|e| Error::Failed(e.to_string()))
}

/// `file.rs:10` or `file.rs:10-20` → path and lines. A path that exists as
/// written is taken whole, so names containing `:` still open.
fn split_lines(spec: &str, cwd: &Path) -> Result<(String, Option<u32>, Option<u32>)> {
    let whole = (spec.to_owned(), None, None);
    if cwd.join(spec).exists() {
        return Ok(whole);
    }
    let Some((path, lines)) = spec.rsplit_once(':') else { return Ok(whole) };
    let num = |s: &str| (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse::<u32>().ok()).flatten();
    let (start, end) = match lines.split_once('-') {
        Some((a, b)) => (num(a), num(b)),
        None => (num(lines), num(lines)),
    };
    match (start, end) {
        (Some(s), Some(e)) if s >= 1 && e >= s && !path.is_empty() => Ok((path.to_owned(), Some(s), Some(e))),
        (Some(_), Some(_)) => usage(format!("bad line range in {spec:?}")),
        // Not a line suffix (e.g. `C:\file` on Windows): the whole thing is the path.
        _ => Ok(whole),
    }
}

/// `orangery edit [--wait] <path>`: what `$EDITOR` runs in Orangery sessions.
fn edit(args: &[String], env: &Env) -> Result {
    let mut wait = false;
    let mut path = None;
    for a in args {
        match a.as_str() {
            "--wait" | "-w" => wait = true,
            // Editors are often called as `$EDITOR +12 file`; the line is ignored.
            s if s.starts_with('+') && s[1..].bytes().all(|b| b.is_ascii_digit()) => {}
            s if s.starts_with('-') => return usage(format!("unknown option {s:?}")),
            s if path.is_none() => path = Some(s),
            s => return usage(format!("edit takes one file, not also {s:?}")),
        }
    }
    let Some(path) = path else { return usage("edit needs a file") };
    let path = env.cwd.join(path);
    if !path.is_file() {
        return failed(format!("no such file: {}", path.display()));
    }
    let body = json!({ "path": path.to_string_lossy(), "wait": wait });
    let timeout = if wait { None } else { Some(Duration::from_secs(15)) };
    let (code, reply) = post_with(env, "/edit", &body, timeout)?;
    match code {
        204 => Ok(()),
        _ => failed(format!("Orangery answered {code}: {}", reply.trim())),
    }
}

/// Claude's SessionStart hook (Orangery adds it to Claude's settings): the
/// hook's JSON on stdin names the conversation; tell the app, so a restart
/// resumes it. Never fails: a hook must not get in Claude's way.
fn claude_session(env: &Env) -> Result {
    let input = match &env.input {
        Some(s) => s.clone(),
        None => {
            let mut s = String::new();
            let _ = std::io::Read::take(std::io::stdin(), 1 << 16).read_to_string(&mut s);
            s
        }
    };
    let id = serde_json::from_str::<Value>(&input).ok().and_then(|v| v["session_id"].as_str().map(str::to_owned));
    if let Some(id) = id.filter(|id| crate::mcp::is_uuid(id)) {
        // First the file (works with Orangery's server off, survives a quit),
        // then the running app, briefly.
        if let (Some(dir), Some(tab)) = (&env.config_dir, &env.tab_id) {
            let _ = crate::settings::write_claude_session(dir, tab, &id);
        }
        if env.url.is_some() {
            let _ = post_with(env, "/claude-session", &json!({ "session_id": id }), Some(Duration::from_secs(2)));
        }
    }
    Ok(())
}

fn status(args: &[String], env: &Env) -> Result {
    let Some((state, message)) = args.split_first() else { return usage("status needs busy, idle or attention") };
    if !matches!(state.as_str(), "busy" | "idle" | "attention") {
        return usage(format!("status must be busy, idle or attention, not {state:?}"));
    }
    let mut body = json!({ "state": state });
    if !message.is_empty() {
        body["message"] = json!(message.join(" "));
    }
    let (code, reply) = post(env, "/status", &body)?;
    match code {
        204 => Ok(()),
        _ => failed(format!("Orangery answered {code}: {}", reply.trim())),
    }
}

/// Calls one of the MCP server's tools and returns its text.
fn call_tool(env: &Env, name: &str, arguments: Value) -> Result<String> {
    let msg = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } });
    let (code, reply) = post(env, "/mcp", &msg)?;
    if code != 200 {
        return failed(format!("Orangery answered {code}: {}", reply.trim()));
    }
    let reply: Value = serde_json::from_str(&reply).map_err(|e| Error::Failed(format!("bad reply: {e}")))?;
    if let Some(e) = reply.get("error") {
        return failed(e["message"].as_str().unwrap_or("unknown error").to_owned());
    }
    let result = &reply["result"];
    let text = result["content"][0]["text"].as_str().unwrap_or("").to_owned();
    if result["isError"] == true { failed(text) } else { Ok(text) }
}

/// POSTs JSON to the running app; only ever to localhost.
fn post(env: &Env, path: &str, body: &Value) -> Result<(u16, String)> {
    post_with(env, path, body, Some(Duration::from_secs(15)))
}

/// `post` with a read timeout; `None` waits as long as the app takes.
fn post_with(env: &Env, path: &str, body: &Value, timeout: Option<Duration>) -> Result<(u16, String)> {
    let (Some(url), Some(token)) = (&env.url, &env.token) else {
        return failed("not inside a Orangery session (ORANGERY_MCP_URL and ORANGERY_MCP_TOKEN are not set)");
    };
    let addr = url.strip_prefix("http://").and_then(|r| r.split('/').next()).unwrap_or("");
    let host = addr.rsplit_once(':').map_or("", |(h, _)| h);
    if !matches!(host, "127.0.0.1" | "localhost") {
        return failed(format!("ORANGERY_MCP_URL must point to this machine, not {url:?}"));
    }
    let unreachable = |e: std::io::Error| Error::Failed(format!("Orangery isn't reachable at {addr} ({e}); is it still running?"));
    let mut stream = TcpStream::connect(addr).map_err(unreachable)?;
    stream.set_read_timeout(timeout).map_err(unreachable)?;
    let body = body.to_string();
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\n\
         Accept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).map_err(unreachable)?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).map_err(unreachable)?;
    let raw = String::from_utf8_lossy(&raw);
    let (head, reply) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let code = head.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    if code == 401 {
        return failed("Orangery doesn't know this session's token (was the app restarted? Open a new tab)");
    }
    Ok((code, reply.to_owned()))
}

// --- Settings ------------------------------------------------------------

struct SettingsFile {
    dir: PathBuf,
    data: Map<String, Value>,
}

impl SettingsFile {
    fn load(env: &Env) -> Result<Self> {
        let Some(dir) = env.config_dir.clone() else { return failed("can't tell where Orangery keeps its settings") };
        let data = match crate::settings::load(&dir, "settings") {
            Ok(Some(Value::Object(map))) => map,
            Ok(None) => Map::new(),
            Ok(Some(_)) => return failed("settings.json isn't a JSON object; fix or delete it"),
            Err(e) => return failed(format!("can't read settings.json: {e}")),
        };
        Ok(Self { dir, data })
    }

    fn save(&self) -> Result {
        crate::settings::save(&self.dir, "settings", &Value::Object(self.data.clone()))
            .map_err(|e| Error::Failed(format!("can't write settings.json: {e}")))
    }

    /// The saved profiles; a file without them gets the built-ins from the app.
    fn profiles(&mut self) -> Result<&mut Vec<Value>> {
        match self.data.get_mut("profiles") {
            Some(Value::Array(list)) => Ok(list),
            _ => failed("Orangery hasn't saved its session profiles yet: start it once, then try again"),
        }
    }

    fn profile_ids(&self) -> Vec<String> {
        match self.data.get("profiles") {
            Some(Value::Array(list)) => list.iter().filter_map(|p| p["id"].as_str().map(str::to_owned)).collect(),
            _ => BUILTIN_PROFILES.iter().map(|s| (*s).to_owned()).collect(),
        }
    }
}

/// The settings `settings set` can change: canonical key, description.
const KEYS: &[(&str, &str)] = &[
    ("theme", "system or a theme id"),
    ("uiFont", "geist, system or mono"),
    ("uiScale", "interface text size in percent, 80-150"),
    ("terminalFontSize", "terminal font size in px, 9-24"),
    ("editorVim", "vim keys in the editor and preview: true or false"),
    ("requireSandbox", "agents only in a Docker Sandbox, never on this computer: true or false"),
    ("mcpServer", "run Orangery's MCP server for agents: true or false (applies at the next start)"),
    ("notifications", "true or false"),
    ("reopenLastFolder", "true or false"),
    ("startup", "profile id to open on start, or none"),
];

/// `ui-scale`, `ui_scale` and `UISCALE` all mean `uiScale`.
fn canonical_key(key: &str) -> Option<&'static str> {
    let squash = |s: &str| s.chars().filter(|c| *c != '-' && *c != '_').collect::<String>().to_lowercase();
    KEYS.iter().map(|(k, _)| *k).find(|k| squash(k) == squash(key))
}

fn settings(args: &[String], env: &Env, out: &mut dyn Write) -> Result {
    let print = |out: &mut dyn Write, v: &Value| {
        let s = match v {
            Value::String(s) => s.clone(),
            v => serde_json::to_string_pretty(v).unwrap_or_default(),
        };
        writeln!(out, "{s}").map_err(|e| Error::Failed(e.to_string()))
    };
    match args.first().map(String::as_str) {
        None | Some("get") if args.len() <= 1 => print(out, &Value::Object(SettingsFile::load(env)?.data)),
        Some("get") => {
            no_more(&args[2..])?;
            let file = SettingsFile::load(env)?;
            let key = canonical_key(&args[1]).unwrap_or(args[1].as_str());
            match file.data.get(key) {
                Some(v) => print(out, v),
                None if canonical_key(key).is_some() => failed(format!("{key} isn't set (the app uses its default)")),
                None => usage(format!("unknown setting {:?}", args[1])),
            }
        }
        Some("set") => {
            let [_, key, value] = args else { return usage("settings set needs a key and a value") };
            let Some(key) = canonical_key(key) else { return usage(format!("unknown setting {key:?}; see `orangery settings keys`")) };
            let mut file = SettingsFile::load(env)?;
            let value = parse_setting(key, value, &file.profile_ids())?;
            file.data.insert(key.to_owned(), value);
            file.save()
        }
        Some("keys") => {
            no_more(&args[1..])?;
            let mut text = String::new();
            for (k, d) in KEYS {
                text.push_str(&format!("{k:<18} {d}\n"));
            }
            text.push_str(&format!("\nThemes: {}", THEMES.join(", ")));
            writeln!(out, "{text}").map_err(|e| Error::Failed(e.to_string()))
        }
        Some("path") => {
            no_more(&args[1..])?;
            let Some(dir) = &env.config_dir else { return failed("can't tell where Orangery keeps its settings") };
            writeln!(out, "{}", dir.join("settings.json").display()).map_err(|e| Error::Failed(e.to_string()))
        }
        Some(other) => usage(format!("unknown settings command {other:?}")),
        None => unreachable!("handled by the first arm"),
    }
}

/// Checks a value the way the app's `normalize` would accept it, so a typo
/// fails here instead of silently falling back to a default.
fn parse_setting(key: &str, raw: &str, profile_ids: &[String]) -> Result<Value> {
    // `120%` and `15px` are fine too.
    let number = raw.strip_suffix('%').or_else(|| raw.strip_suffix("px")).unwrap_or(raw);
    let int = |(min, max): (i64, i64)| match number.parse::<i64>() {
        Ok(n) if (min..=max).contains(&n) => Ok(json!(n)),
        _ => usage(format!("{key} must be a whole number from {min} to {max}, not {raw:?}")),
    };
    let one_of = |allowed: &[&str]| {
        if allowed.contains(&raw) {
            Ok(json!(raw))
        } else {
            usage(format!("{key} must be one of {}, not {raw:?}", allowed.join(", ")))
        }
    };
    match key {
        "theme" => one_of(THEMES),
        "uiFont" => one_of(UI_FONTS),
        "uiScale" => int(UI_SCALE),
        "terminalFontSize" => int(FONT_SIZE),
        "notifications" | "reopenLastFolder" | "editorVim" | "requireSandbox" | "mcpServer" => match raw {
            "true" | "on" | "yes" => Ok(json!(true)),
            "false" | "off" | "no" => Ok(json!(false)),
            _ => usage(format!("{key} must be true or false, not {raw:?}")),
        },
        "startup" => match raw {
            "none" | "null" | "" => Ok(Value::Null),
            id if profile_ids.iter().any(|p| p == id) => Ok(json!(id)),
            _ => usage(format!("no profile {raw:?}; see `orangery profile list`")),
        },
        _ => usage(format!("unknown setting {key:?}")),
    }
}

// --- Profiles ------------------------------------------------------------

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

fn profile(args: &[String], env: &Env, out: &mut dyn Write) -> Result {
    let write = |out: &mut dyn Write, s: &str| writeln!(out, "{s}").map_err(|e| Error::Failed(e.to_string()));
    let sub = args.first().map(String::as_str);
    let rest = &args[1.min(args.len())..];
    let mut file = SettingsFile::load(env)?;
    match sub {
        Some("list") => {
            let json = options(rest, &[], &["--json"])?.iter().any(|(n, _)| *n == "--json");
            let startup = file.data.get("startup").and_then(Value::as_str).map(str::to_owned);
            let list = file.profiles()?.clone();
            if json {
                return write(out, &serde_json::to_string_pretty(&list).unwrap_or_default());
            }
            let mut text = String::new();
            for p in &list {
                let id = p["id"].as_str().unwrap_or("?");
                let on = if p["enabled"] == true { "on " } else { "off" };
                let start = if startup.as_deref() == Some(id) { " (opens on start)" } else { "" };
                let command = p["command"].as_str().filter(|c| !c.is_empty()).unwrap_or("(shell)");
                let mcp = if p["mcp"] == true && p["sandbox"] != "sbx" { " [mcp]" } else { "" };
                let boxed = if p["sandbox"] == "sbx" { " [sandbox]" } else { "" };
                text.push_str(&format!(
                    "{on}  {id:<12} {:<12} {command}{mcp}{boxed}{start}\n",
                    p["name"].as_str().unwrap_or("")
                ));
            }
            write!(out, "{text}").map_err(|e| Error::Failed(e.to_string()))
        }
        Some("add") => {
            let opts = options(rest, &["--name", "--command", "--resume", "--sandbox"], &["--disabled"])?;
            let get = |n: &str| opts.iter().find(|(k, _)| *k == n).and_then(|(_, v)| *v);
            let name = get("--name").map(str::trim).unwrap_or("");
            if name.is_empty() {
                return usage("profile add needs --name");
            }
            let Some(command) = get("--command") else {
                return usage("profile add needs --command (use --command \"\" for a plain shell)");
            };
            let enabled = !opts.iter().any(|(k, _)| *k == "--disabled");
            let sandbox = sandbox_value(get("--sandbox").unwrap_or("host"))?;
            let id = unique_id(name, &file.profile_ids());
            let profile = json!({
                "id": id,
                "name": name,
                "command": command.trim(),
                "resume": get("--resume").unwrap_or("").trim(),
                "enabled": enabled,
                "sandbox": sandbox,
            });
            file.profiles()?.push(profile);
            file.save()?;
            write(out, &id)
        }
        Some("edit") => {
            let Some((id, rest)) = rest.split_first() else { return usage("profile edit needs a profile id") };
            let valued = [
                "--name", "--command", "--resume", "--mcp", "--sandbox", "--allow-host", "--deny-host", "--unlist-host",
                "--aws-profile", "--aws-region", "--folder", "--unlist-folder",
            ];
            let opts = options(rest, &valued, &[])?;
            if opts.is_empty() {
                return usage("profile edit needs --name, --command, --resume, --mcp, --sandbox or a host flag");
            }
            let p = find_profile(file.profiles()?, id)?;
            for (k, v) in opts {
                let v = v.unwrap_or("").trim();
                match k {
                    "--name" if v.is_empty() => return usage("--name can't be empty"),
                    "--sandbox" => p["sandbox"] = json!(sandbox_value(v)?),
                    "--aws-profile" => {
                        let off = matches!(v, "off" | "none" | "");
                        if !off && !crate::aws::valid_profile(v) {
                            return usage(format!("--aws-profile needs a profile name or off, not {v:?}"));
                        }
                        p["awsProfile"] = json!(if off { "" } else { v });
                    }
                    "--aws-region" => {
                        if !crate::aws::valid_region(v) {
                            return usage(format!("--aws-region needs a region like eu-central-1, not {v:?}"));
                        }
                        p["awsRegion"] = json!(v);
                    }
                    "--folder" | "--unlist-folder" => {
                        let (raw, write) = match v.strip_suffix(":rw") {
                            Some(p) if k == "--folder" => (p, true),
                            _ => (v.strip_suffix(":ro").unwrap_or(v), false),
                        };
                        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
                        let path = env.cwd.join(raw);
                        let path = if k == "--folder" {
                            crate::sandbox::valid_mount(&path.to_string_lossy(), home.as_deref()).map_err(Error::Usage)?
                        } else {
                            dunce::canonicalize(&path).unwrap_or(path)
                        };
                        let path = path.to_string_lossy().into_owned();
                        if !p["sandboxMounts"].is_array() {
                            p["sandboxMounts"] = json!([]);
                        }
                        let mounts = p["sandboxMounts"].as_array_mut().unwrap();
                        mounts.retain(|m| m["path"] != path.as_str());
                        if k == "--folder" {
                            mounts.push(json!({ "path": path, "write": write }));
                        }
                    }
                    "--allow-host" | "--deny-host" | "--unlist-host" => {
                        if !crate::sandbox::valid_host(v) {
                            return usage(format!("{k} needs a host name or address, not {v:?}"));
                        }
                        for list in ["sandboxAllow", "sandboxDeny"] {
                            if let Some(hosts) = p[list].as_array_mut() {
                                hosts.retain(|h| h != v);
                            }
                        }
                        let list = match k {
                            "--allow-host" => "sandboxAllow",
                            "--deny-host" => "sandboxDeny",
                            _ => continue,
                        };
                        if !p[list].is_array() {
                            p[list] = json!([]);
                        }
                        p[list].as_array_mut().unwrap().push(json!(v));
                    }
                    "--mcp" => {
                        // Only Claude, Codex, opencode and pi know how; the app ignores it elsewhere.
                        let on = parse_setting("notifications", v, &[]).map_err(|_| {
                            Error::Usage(format!("--mcp must be on or off, not {v:?}"))
                        })?;
                        p["mcp"] = on;
                    }
                    _ => p[&k[2..]] = json!(v),
                }
            }
            file.save()
        }
        Some(action @ ("enable" | "disable" | "remove")) => {
            let [id] = rest else { return usage(format!("profile {action} needs one profile id")) };
            let list = file.profiles()?;
            let p = find_profile(list, id)?;
            let id = p["id"].as_str().unwrap_or("").to_owned();
            match action {
                "enable" => p["enabled"] = json!(true),
                "disable" => p["enabled"] = json!(false),
                _ => list.retain(|p| p["id"] != id.as_str()),
            }
            // The app opens nothing for a startup profile that is gone or off.
            if action != "enable" && file.data.get("startup").and_then(Value::as_str) == Some(id.as_str()) {
                file.data.insert("startup".into(), Value::Null);
            }
            file.save()
        }
        Some(other) => usage(format!("unknown profile command {other:?}")),
        None => usage("profile needs a command: list, add, edit, enable, disable or remove"),
    }
}

/// `host` or `sbx` for a profile's `sandbox`.
fn sandbox_value(v: &str) -> Result<&'static str> {
    match v {
        "host" | "off" | "none" => Ok("host"),
        "sbx" | "docker" | "on" => Ok("sbx"),
        _ => usage(format!("--sandbox must be host or sbx, not {v:?}")),
    }
}

/// `orangery sandbox …`: sbx's status and global network rules.
fn sandbox_cmd(args: &[String], env: &Env, out: &mut dyn Write) -> Result {
    let write = |out: &mut dyn Write, s: &str| writeln!(out, "{s}").map_err(|e| Error::Failed(e.to_string()));
    let host_arg = |rest: &[String], what: &str| -> Result<String> {
        let [host] = rest else { return usage(format!("sandbox {what} needs one host")) };
        if !crate::sandbox::valid_host(host) {
            return usage(format!("not a host name or address: {host:?}"));
        }
        Ok(host.clone())
    };
    let rest = &args[1.min(args.len())..];
    match args.first().map(String::as_str) {
        Some("status") => {
            let json_out = options(rest, &[], &["--json"])?.iter().any(|(n, _)| *n == "--json");
            let s = crate::sandbox::status();
            let file = SettingsFile::load(env).ok();
            let flag = |key: &str, default: bool| {
                file.as_ref().and_then(|f| f.data.get(key)).and_then(Value::as_bool).unwrap_or(default)
            };
            let (require, mcp) = (flag("requireSandbox", false), flag("mcpServer", true));
            let login = env.config_dir.as_deref().is_some_and(|d| crate::sandbox::claude_login_path(d).is_file());
            if json_out {
                let v = json!({ "sbx": s.sbx, "sbxVersion": s.sbx_version, "requireSandbox": require, "mcpServer": mcp, "claudeLogin": login });
                return write(out, &serde_json::to_string_pretty(&v).unwrap_or_default());
            }
            let installed = match (&s.sbx, &s.sbx_version) {
                (Some(p), Some(v)) => format!("installed: {v} ({p})"),
                (Some(p), None) => format!("installed ({p}), but `sbx version` didn't answer"),
                _ => "not installed (macOS: brew trust docker/tap && brew install docker/tap/sbx; \
                      Windows: winget install -h Docker.sbx)"
                    .into(),
            };
            write(
                out,
                &format!(
                    "Docker Sandboxes: {installed}\nAgents must run in a sandbox: {}\nOrangery's MCP server: {}\nClaude login for sandboxes: {}",
                    if require { "yes" } else { "no" },
                    if mcp { "on" } else { "off" },
                    if login { "stored" } else { "none (see sandbox claude-login)" }
                ),
            )
        }
        Some("rules") => {
            no_more(rest)?;
            let rules = crate::sandbox::policy_list().map_err(Error::Failed)?;
            write(out, if rules.is_empty() { "(no rules)" } else { &rules })
        }
        Some(action @ ("allow" | "block")) => {
            let host = host_arg(rest, action)?;
            let said = crate::sandbox::policy_set(action == "allow", &host, None).map_err(Error::Failed)?;
            write(out, if said.is_empty() { "done" } else { &said })
        }
        Some("remove") => {
            let host = host_arg(rest, "remove")?;
            let said = crate::sandbox::policy_remove(&host).map_err(Error::Failed)?;
            write(out, if said.is_empty() { "done" } else { &said })
        }
        Some("claude-login") => {
            let dir = env.config_dir.as_deref().ok_or_else(|| Error::Failed("no config folder".into()))?;
            match rest.first().map(String::as_str) {
                Some("set") => {
                    no_more(&rest[1..])?;
                    let token = match &env.input {
                        Some(s) => s.clone(),
                        None => {
                            let mut s = String::new();
                            std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).map_err(|e| Error::Failed(e.to_string()))?;
                            s
                        }
                    };
                    crate::sandbox::set_claude_login(dir, &token).map_err(Error::Usage)?;
                    write(out, "Stored. New Claude tabs in sandboxes are signed in with it.")
                }
                Some("remove") => {
                    no_more(&rest[1..])?;
                    crate::sandbox::remove_claude_login(dir).map_err(Error::Failed)?;
                    write(out, "Removed.")
                }
                _ => usage("sandbox claude-login needs set (token on stdin) or remove"),
            }
        }
        Some(other) => usage(format!("unknown sandbox command {other:?}")),
        None => usage("sandbox needs a command: status, rules, allow, block, remove or claude-login"),
    }
}

/// A profile by id, or by name ignoring case.
fn find_profile<'a>(list: &'a mut [Value], key: &str) -> Result<&'a mut Value> {
    let by_id = list.iter().position(|p| p["id"] == key);
    let by_name = || list.iter().position(|p| p["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(key)));
    match by_id.or_else(by_name) {
        Some(i) => Ok(&mut list[i]),
        None => usage(format!("no profile {key:?}; see `orangery profile list`")),
    }
}

/// A readable id from the name (`My Agent` → `my-agent`), unique among `taken`.
fn unique_id(name: &str, taken: &[String]) -> String {
    let mut slug = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-');
    let base = if slug.is_empty() { "profile" } else { slug };
    // Built-in ids stay free even when removed, so the app never mistakes a
    // custom profile for a built-in it can upgrade.
    let free = |id: &str| !taken.iter().any(|t| t == id) && !BUILTIN_PROFILES.contains(&id);
    if free(base) {
        return base.to_owned();
    }
    (2..).map(|n| format!("{base}-{n}")).find(|id| free(id)).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(dir: &Path) -> Env {
        Env { url: None, token: None, config_dir: Some(dir.to_path_buf()), cwd: dir.to_path_buf(), input: None, tab_id: None }
    }

    /// Runs `orangery <args>` and returns (exit code, stdout, stderr).
    fn cli(env: &Env, args: &[&str]) -> (i32, String, String) {
        let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&args, env, &mut out, &mut err);
        (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
    }

    fn read(dir: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(dir.join("settings.json")).unwrap()).unwrap()
    }

    /// A settings file as the app writes it: built-in profiles, Claude on.
    fn saved(dir: &Path) {
        let profiles: Vec<Value> = BUILTIN_PROFILES
            .iter()
            .map(|id| json!({ "id": id, "name": id, "command": if *id == "shell" { "" } else { id }, "resume": "", "enabled": *id == "claude" }))
            .collect();
        let data = json!({ "profiles": profiles, "startup": null, "theme": "system", "uiScale": 100, "builtins": BUILTIN_PROFILES });
        crate::settings::save(dir, "settings", &data).unwrap();
    }

    #[test]
    fn only_known_commands_are_cli_calls() {
        let args = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        for yes in [&["open", "x"][..], &["status"], &["settings"], &["profile", "list"], &["help"], &["--help"], &["-h"], &["--version"]] {
            assert!(is_cli(&args(yes)), "{yes:?}");
        }
        // No arguments, or what macOS and dev tools pass, starts the app.
        for no in [&[][..], &["-psn_0_12345"], &["--some-flag"], &["unknown"], &["Open"]] {
            assert!(!is_cli(&args(no)), "{no:?}");
        }
    }

    #[test]
    fn help_and_version() {
        let tmp = tempfile::tempdir().unwrap();
        let (code, out, _) = cli(&env(tmp.path()), &["help"]);
        assert_eq!(code, 0);
        assert!(out.starts_with("Usage: orangery"));
        for cmd in ["open", "selection", "status", "settings set", "profile add"] {
            assert!(out.contains(cmd), "{cmd}");
        }
        assert_eq!(cli(&env(tmp.path()), &["--help"]).1, out);
        let (code, out, _) = cli(&env(tmp.path()), &["--version"]);
        assert_eq!((code, out.trim()), (0, format!("orangery {}", env!("CARGO_PKG_VERSION")).as_str()));
    }

    #[test]
    fn unknown_commands_and_arguments_are_usage_errors() {
        let tmp = tempfile::tempdir().unwrap();
        let e = env(tmp.path());
        for args in [
            &["settings", "frobnicate"][..],
            &["settings", "set", "theme"],
            &["settings", "set", "colour", "red"],
            &["settings", "keys", "extra"],
            &["profile"],
            &["profile", "fly"],
            &["selection", "extra"],
            &["status"],
            &["status", "sleeping"],
            &["open"],
            &["open", "a", "b"],
            &["open", "a", "--force"],
        ] {
            let (code, out, err) = cli(&e, args);
            assert_eq!(code, 2, "{args:?}: {err}");
            assert!(out.is_empty());
            assert!(err.starts_with("orangery: ") && err.contains("orangery help"), "{err}");
        }
    }

    #[test]
    fn identifier_matches_tauri_config() {
        let conf: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["identifier"], IDENTIFIER);
    }

    #[test]
    fn default_config_dir_ends_in_the_identifier() {
        if let Some(dir) = default_config_dir() {
            // The old one until the app has moved it (see settings::migrate_config_dir).
            assert!(dir.ends_with(IDENTIFIER) || dir.ends_with(crate::settings::OLD_IDENTIFIER), "{dir:?}");
        }
    }

    // --- settings ---

    #[test]
    fn settings_set_writes_valid_values_and_get_reads_them() {
        let tmp = tempfile::tempdir().unwrap();
        let e = env(tmp.path());
        for (key, value, stored) in [
            ("theme", "nord", json!("nord")),
            ("theme", "system", json!("system")),
            ("ui-scale", "120", json!(120)),
            ("uiScale", "130%", json!(130)),
            ("terminal_font_size", "15px", json!(15)),
            ("uifont", "mono", json!("mono")),
            ("notifications", "off", json!(false)),
            ("reopenLastFolder", "true", json!(true)),
            ("editor-vim", "on", json!(true)),
            ("startup", "codex", json!("codex")),
            ("startup", "none", Value::Null),
        ] {
            let (code, _, err) = cli(&e, &["settings", "set", key, value]);
            assert_eq!(code, 0, "{key}={value}: {err}");
            let canonical = canonical_key(key).unwrap();
            assert_eq!(read(tmp.path())[canonical], stored, "{key}={value}");
        }
        assert_eq!(cli(&e, &["settings", "get", "theme"]).1.trim(), "system");
        assert_eq!(cli(&e, &["settings", "get", "ui_scale"]).1.trim(), "130");
        assert_eq!(cli(&e, &["settings", "get", "notifications"]).1.trim(), "false");
        let all: Value = serde_json::from_str(&cli(&e, &["settings"]).1).unwrap();
        assert_eq!(all["uiFont"], "mono");
        assert_eq!(cli(&e, &["settings", "get"]).1, cli(&e, &["settings"]).1);
    }

    #[test]
    fn settings_set_refuses_what_the_app_would_drop() {
        let tmp = tempfile::tempdir().unwrap();
        let e = env(tmp.path());
        for (key, value) in [
            ("theme", "neon"),
            ("theme", "Nord"),
            ("uiFont", "comic"),
            ("uiScale", "79"),
            ("uiScale", "151"),
            ("uiScale", "1.2"),
            ("uiScale", "big"),
            ("terminalFontSize", "8"),
            ("terminalFontSize", "25"),
            ("notifications", "maybe"),
            ("startup", "nobody"),
        ] {
            let (code, _, err) = cli(&e, &["settings", "set", key, value]);
            assert_eq!(code, 2, "{key}={value}");
            assert!(err.contains(value), "{err}");
        }
        assert!(!tmp.path().join("settings.json").exists(), "nothing written");
    }

    #[test]
    fn settings_set_keeps_everything_else_in_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        saved(tmp.path());
        let before = read(tmp.path());
        cli(&env(tmp.path()), &["settings", "set", "theme", "mocha"]);
        let mut after = read(tmp.path());
        assert_eq!(after["theme"], "mocha");
        after["theme"] = before["theme"].clone();
        assert_eq!(after, before);
    }

    #[test]
    fn startup_must_name_a_saved_profile() {
        let tmp = tempfile::tempdir().unwrap();
        saved(tmp.path());
        let e = env(tmp.path());
        cli(&e, &["profile", "add", "--name", "Aider", "--command", "aider"]);
        assert_eq!(cli(&e, &["settings", "set", "startup", "aider"]).0, 0);
        cli(&e, &["profile", "remove", "codex"]);
        assert_eq!(cli(&e, &["settings", "set", "startup", "codex"]).0, 2);
    }

    #[test]
    fn settings_get_reports_unset_and_unknown_keys() {
        let tmp = tempfile::tempdir().unwrap();
        let e = env(tmp.path());
        let (code, _, err) = cli(&e, &["settings", "get", "theme"]);
        assert_eq!(code, 1);
        assert!(err.contains("isn't set"));
        assert_eq!(cli(&e, &["settings", "get", "colour"]).0, 2);
        assert_eq!(cli(&e, &["settings"]).1.trim(), "{}");
    }

    #[test]
    fn settings_keys_and_path() {
        let tmp = tempfile::tempdir().unwrap();
        let e = env(tmp.path());
        let keys = cli(&e, &["settings", "keys"]).1;
        for (k, _) in KEYS {
            assert!(keys.contains(k));
        }
        assert!(keys.contains("solarized-dark"));
        assert_eq!(cli(&e, &["settings", "path"]).1.trim(), tmp.path().join("settings.json").to_string_lossy());
    }

    #[test]
    fn broken_settings_files_are_reported_not_overwritten() {
        let tmp = tempfile::tempdir().unwrap();
        let e = env(tmp.path());
        std::fs::write(tmp.path().join("settings.json"), "{oops").unwrap();
        let (code, _, err) = cli(&e, &["settings", "set", "theme", "nord"]);
        assert_eq!(code, 1);
        assert!(err.contains("can't read settings.json"));
        std::fs::write(tmp.path().join("settings.json"), "[1]").unwrap();
        assert_eq!(cli(&e, &["settings"]).0, 1);
        assert_eq!(std::fs::read_to_string(tmp.path().join("settings.json")).unwrap(), "[1]");
    }

    #[test]
    fn no_config_dir_is_an_error() {
        let e = Env { url: None, token: None, config_dir: None, cwd: PathBuf::from("."), input: None, tab_id: None };
        assert_eq!(cli(&e, &["settings"]).0, 1);
        assert_eq!(cli(&e, &["settings", "path"]).0, 1);
    }

    // --- profiles ---

    #[test]
    fn profile_add_appends_an_enabled_profile_with_a_readable_id() {
        let tmp = tempfile::tempdir().unwrap();
        saved(tmp.path());
        let e = env(tmp.path());
        let (code, out, _) = cli(&e, &["profile", "add", "--name", " My Agent ", "--command", " aider --yes ", "--resume", "aider --restore"]);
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
        assert_eq!((p["id"].clone(), p["name"].clone(), p["command"].clone()), (json!("codex"), json!("Codex!"), json!("codex --full-auto")));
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
        assert_eq!(cli(&e, &["profile", "edit", "codex", "--sandbox", "sbx", "--allow-host", "registry.npmjs.org", "--allow-host", "192.168.1.10:1234", "--deny-host", "*.example.com"]).0, 0);
        let p = read(tmp.path())["profiles"][1].clone();
        assert_eq!(p["sandbox"], "sbx");
        assert_eq!(p["sandboxAllow"], json!(["registry.npmjs.org", "192.168.1.10:1234"]));
        assert_eq!(p["sandboxDeny"], json!(["*.example.com"]));
        assert!(cli(&e, &["profile", "list"]).1.lines().nth(1).unwrap().contains("[sandbox]"));
        // Moving a host between lists, and dropping it.
        cli(&e, &["profile", "edit", "codex", "--deny-host", "registry.npmjs.org"]);
        let p = read(tmp.path())["profiles"][1].clone();
        assert_eq!((p["sandboxAllow"].clone(), p["sandboxDeny"].clone()), (json!(["192.168.1.10:1234"]), json!(["*.example.com", "registry.npmjs.org"])));
        cli(&e, &["profile", "edit", "codex", "--unlist-host", "*.example.com", "--sandbox", "host"]);
        let p = read(tmp.path())["profiles"][1].clone();
        assert_eq!((p["sandbox"].clone(), p["sandboxDeny"].clone()), (json!("host"), json!(["registry.npmjs.org"])));
        // Bad input is refused before anything is written.
        let before = read(tmp.path());
        for args in [&["profile", "edit", "codex", "--allow-host", "--all"][..], &["profile", "edit", "codex", "--sandbox", "vm"], &["profile", "edit", "codex", "--deny-host", "a b"]] {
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
        assert!(crate::sandbox::claude_login_path(tmp.path()).is_file());
        assert!(cli(&e, &["sandbox", "status"]).1.contains("Claude login for sandboxes: stored"));
        assert_eq!(cli(&e, &["sandbox", "claude-login", "remove"]).0, 0);
        assert!(!crate::sandbox::claude_login_path(tmp.path()).exists());
    }

    #[test]
    fn profile_aws_settings() {
        let tmp = tempfile::tempdir().unwrap();
        saved(tmp.path());
        let e = env(tmp.path());
        assert_eq!(cli(&e, &["profile", "edit", "claude", "--aws-profile", "bafu-agent-test", "--aws-region", "eu-central-2"]).0, 0);
        let p = read(tmp.path())["profiles"][0].clone();
        assert_eq!((p["awsProfile"].clone(), p["awsRegion"].clone()), (json!("bafu-agent-test"), json!("eu-central-2")));
        assert_eq!(cli(&e, &["profile", "edit", "claude", "--aws-profile", "off"]).0, 0);
        assert_eq!(read(tmp.path())["profiles"][0]["awsProfile"], "");
        for args in [&["profile", "edit", "claude", "--aws-profile", "--debug"][..], &["profile", "edit", "claude", "--aws-region", "EU Central"]] {
            assert_eq!(cli(&e, args).0, 2, "{args:?}");
        }
    }

    #[test]
    fn sandbox_settings_and_status() {
        let tmp = tempfile::tempdir().unwrap();
        let e = env(tmp.path());
        assert_eq!(cli(&e, &["settings", "set", "requireSandbox", "true"]).0, 0);
        assert_eq!(cli(&e, &["settings", "set", "mcp-server", "off"]).0, 0);
        assert_eq!(read(tmp.path())["requireSandbox"], true);
        assert_eq!(read(tmp.path())["mcpServer"], false);
        let (code, out, _) = cli(&e, &["sandbox", "status", "--json"]);
        assert_eq!(code, 0);
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!((v["requireSandbox"].clone(), v["mcpServer"].clone()), (json!(true), json!(false)));
        assert!(v.get("sbx").is_some() && v.get("sbxVersion").is_some());
        let (_, text, _) = cli(&e, &["sandbox", "status"]);
        assert!(text.contains("Docker Sandboxes:") && text.contains("Agents must run in a sandbox: yes") && text.contains("MCP server: off"));
    }

    #[test]
    fn sandbox_rule_commands_check_their_arguments() {
        let tmp = tempfile::tempdir().unwrap();
        let e = env(tmp.path());
        for args in [&["sandbox"][..], &["sandbox", "fly"], &["sandbox", "allow"], &["sandbox", "allow", "a", "b"], &["sandbox", "block", "--all"], &["sandbox", "remove", "$(x)"], &["sandbox", "rules", "x"]] {
            assert_eq!(cli(&e, args).0, 2, "{args:?}");
        }
        assert!(cli(&e, &["help"]).1.contains("sandbox allow|block <host>"));
    }

    // --- session commands ---

    #[test]
    fn splits_line_suffixes_unless_the_file_exists() {
        let tmp = tempfile::tempdir().unwrap();
        let cwd = tmp.path();
        let s = |spec: &str| split_lines(spec, cwd);
        assert_eq!(s("a.rs"), Ok(("a.rs".into(), None, None)));
        assert_eq!(s("a.rs:10"), Ok(("a.rs".into(), Some(10), Some(10))));
        assert_eq!(s("src/a.rs:10-20"), Ok(("src/a.rs".into(), Some(10), Some(20))));
        assert_eq!(s("C:\\x\\a.rs"), Ok(("C:\\x\\a.rs".into(), None, None)));
        assert_eq!(s("a.rs:x"), Ok(("a.rs:x".into(), None, None)));
        assert_eq!(s("a:b:3"), Ok(("a:b".into(), Some(3), Some(3))));
        assert!(matches!(s("a.rs:20-10"), Err(Error::Usage(_))));
        assert!(matches!(s("a.rs:0"), Err(Error::Usage(_))));
        assert!(matches!(s(":5"), Err(Error::Usage(_))));
        #[cfg(unix)]
        {
            std::fs::write(cwd.join("odd:12"), "").unwrap();
            assert_eq!(s("odd:12"), Ok(("odd:12".into(), None, None)));
        }
    }

    #[test]
    fn session_commands_need_a_session() {
        let tmp = tempfile::tempdir().unwrap();
        let e = env(tmp.path());
        std::fs::write(tmp.path().join("msg.txt"), "").unwrap();
        for args in [&["open", "a.rs"][..], &["selection"], &["status", "busy"], &["edit", "msg.txt"]] {
            let (code, _, err) = cli(&e, args);
            assert_eq!(code, 1, "{args:?}");
            assert!(err.contains("not inside a Orangery session"), "{err}");
        }
    }

    #[test]
    fn refuses_to_send_the_token_off_this_machine() {
        let tmp = tempfile::tempdir().unwrap();
        let mut e = env(tmp.path());
        e.token = Some("t".into());
        for url in ["http://example.com:80/mcp", "https://127.0.0.1:1/mcp", "http://127.0.0.1.evil:1/mcp", "nonsense"] {
            e.url = Some(url.into());
            let (code, _, err) = cli(&e, &["status", "busy"]);
            assert_eq!(code, 1, "{url}");
            assert!(err.contains("must point to this machine"), "{url}: {err}");
        }
    }

    #[test]
    fn reports_an_unreachable_app() {
        let tmp = tempfile::tempdir().unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut e = env(tmp.path());
        e.token = Some("t".into());
        e.url = Some(format!("http://127.0.0.1:{port}/mcp"));
        let (code, _, err) = cli(&e, &["status", "idle"]);
        assert_eq!(code, 1);
        assert!(err.contains("isn't reachable"), "{err}");
    }

    // --- against the real server ---

    use crate::mcp;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Host {
        selection: Mutex<Option<mcp::Selection>>,
        opened: Mutex<Vec<(PathBuf, Option<u32>, Option<u32>, bool)>>,
        statuses: Mutex<Vec<(u32, String, Option<String>)>>,
        edits: Mutex<Vec<(PathBuf, Option<tokio::sync::oneshot::Sender<()>>)>>,
        claude_sessions: Mutex<Vec<(u32, String)>>,
    }

    impl mcp::Host for Host {
        fn claude_session(&self, client: &mcp::Client, id: &str) {
            self.claude_sessions.lock().unwrap().push((client.session, id.into()));
        }
        fn selection(&self, _: &mcp::Client) -> Option<mcp::Selection> {
            self.selection.lock().unwrap().clone()
        }
        fn open_file(&self, _: &mcp::Client, path: &Path, line: Option<u32>, end: Option<u32>, diff: bool) {
            self.opened.lock().unwrap().push((path.to_path_buf(), line, end, diff));
        }
        fn status(&self, client: &mcp::Client, state: &str, message: Option<&str>) {
            self.statuses.lock().unwrap().push((client.session, state.into(), message.map(str::to_owned)));
        }
        fn edit_file(&self, _: &mcp::Client, path: &Path, done: tokio::sync::oneshot::Sender<()>) {
            self.edits.lock().unwrap().push((path.to_path_buf(), Some(done)));
        }
        fn request_access(&self, _: &mcp::Client, _: &str, _: &str) {}
    }

    /// A running server with one session in `folder`, and an Env for it.
    fn session(folder: &Path) -> (Arc<Host>, Arc<mcp::Registry>, Env) {
        let host = Arc::new(Host::default());
        let registry = Arc::new(mcp::Registry::default());
        let port = mcp::serve(registry.clone(), host.clone()).unwrap();
        let token = registry.register(mcp::Client { session: 7, folder: folder.to_path_buf(), window: "main".into(), sandbox: None });
        let env = Env {
            url: Some(format!("http://127.0.0.1:{port}/mcp")),
            token: Some(token),
            config_dir: None,
            cwd: folder.to_path_buf(),
            input: None,
            tab_id: None,
        };
        (host, registry, env)
    }

    #[test]
    fn open_shows_files_relative_to_the_shell_with_lines_and_diffs() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::create_dir(root.join("src")).unwrap();
        std::fs::write(root.join("src/a.rs"), "x").unwrap();
        let (host, _registry, mut env) = session(&root);
        // The shell may have cd'ed into a subfolder: paths are relative to it.
        env.cwd = root.join("src");

        let (code, out, err) = cli(&env, &["open", "a.rs"]);
        assert_eq!((code, out.trim(), err.as_str()), (0, "Shown to the user.", ""));
        assert_eq!(cli(&env, &["open", "a.rs:3"]).0, 0);
        assert_eq!(cli(&env, &["open", "--diff", "a.rs:3-9"]).0, 0);
        assert_eq!(cli(&env, &["open", &root.join("src/a.rs").to_string_lossy()]).0, 0);
        let a = root.join("src/a.rs");
        assert_eq!(
            *host.opened.lock().unwrap(),
            [(a.clone(), None, None, false), (a.clone(), Some(3), Some(3), false), (a.clone(), Some(3), Some(9), true), (a, None, None, false)]
        );
    }

    #[test]
    fn open_reports_what_the_app_refuses() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::create_dir(root.join("dir")).unwrap();
        let (host, _registry, env) = session(&root);
        let (code, _, err) = cli(&env, &["open", "missing.rs"]);
        assert_eq!(code, 1);
        assert!(err.contains("Only files in the session's folder"), "{err}");
        let (code, _, err) = cli(&env, &["open", "dir"]);
        assert_eq!(code, 1);
        assert!(err.contains("Not a file"), "{err}");
        assert!(host.opened.lock().unwrap().is_empty());
    }

    #[test]
    fn selection_prints_the_preview_selection() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        let (host, _registry, env) = session(&root);
        assert_eq!(cli(&env, &["selection"]).1.trim(), "Nothing is selected in Orangery.");
        *host.selection.lock().unwrap() = Some(mcp::Selection {
            path: root.join("a.rs").to_string_lossy().into_owned(),
            start: Some(2),
            end: Some(3),
            text: "fn a() {}".into(),
        });
        let (code, out, _) = cli(&env, &["selection"]);
        assert_eq!(code, 0);
        assert_eq!(out, "a.rs lines 2-3:\nfn a() {}\n");
    }

    #[test]
    fn status_reports_this_sessions_state_with_a_message() {
        let tmp = tempfile::tempdir().unwrap();
        let (host, _registry, env) = session(tmp.path());
        assert_eq!(cli(&env, &["status", "busy"]).0, 0);
        assert_eq!(cli(&env, &["status", "attention", "Allow", "edit?"]).0, 0);
        assert_eq!(cli(&env, &["status", "idle"]).0, 0);
        assert_eq!(
            *host.statuses.lock().unwrap(),
            [(7, "busy".into(), None), (7, "attention".into(), Some("Allow edit?".into())), (7, "idle".into(), None)]
        );
    }

    #[test]
    fn edit_opens_a_file_and_returns_at_once_without_wait() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::write(root.join("msg.txt"), "").unwrap();
        let (host, _registry, env) = session(&root);
        let (code, _, err) = cli(&env, &["edit", "msg.txt"]);
        assert_eq!((code, err.as_str()), (0, ""));
        let edits = host.edits.lock().unwrap();
        assert_eq!(edits.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>(), [root.join("msg.txt")]);
    }

    #[test]
    fn edit_wait_returns_only_when_the_user_is_done() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        // Outside the session's folder, like git's or Claude's temp files can be.
        let elsewhere = tempfile::tempdir().unwrap();
        let file = dunce::canonicalize(elsewhere.path()).unwrap().join("COMMIT_EDITMSG");
        std::fs::write(&file, "").unwrap();
        let (host, _registry, env) = session(&root);
        let (tx, rx) = std::sync::mpsc::channel();
        let path = file.to_string_lossy().into_owned();
        std::thread::spawn(move || tx.send(cli(&env, &["edit", "--wait", "+1", &path])).unwrap());
        // Wait until the app has the edit, then check the CLI is still blocked.
        let done = loop {
            if let Some((p, done)) = host.edits.lock().unwrap().first_mut() {
                assert_eq!(*p, file);
                break done.take().unwrap();
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "still waiting for Done");
        done.send(()).unwrap();
        let (code, _, err) = rx.recv_timeout(Duration::from_secs(10)).expect("returns after Done");
        assert_eq!((code, err.as_str()), (0, ""));
    }

    #[test]
    fn edit_wait_returns_when_the_app_drops_the_edit() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::write(root.join("a"), "").unwrap();
        let (host, _registry, env) = session(&root);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(cli(&env, &["edit", "--wait", "a"])).unwrap());
        loop {
            let mut edits = host.edits.lock().unwrap();
            if let Some((_, done)) = edits.first_mut() {
                drop(done.take()); // e.g. the window reloaded
                break;
            }
            drop(edits);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)).expect("returns").0, 0);
    }

    #[test]
    fn edit_checks_its_arguments_and_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::create_dir(root.join("dir")).unwrap();
        let (host, _registry, env) = session(&root);
        for args in [&["edit"][..], &["edit", "--force", "x"], &["edit", "a", "b"]] {
            assert_eq!(cli(&env, args).0, 2, "{args:?}");
        }
        let (code, _, err) = cli(&env, &["edit", "missing.txt"]);
        assert_eq!(code, 1);
        assert!(err.contains("no such file"), "{err}");
        assert_eq!(cli(&env, &["edit", "dir"]).0, 1);
        assert!(host.edits.lock().unwrap().is_empty());
    }

    #[test]
    fn a_revoked_token_gets_a_helpful_error() {
        let tmp = tempfile::tempdir().unwrap();
        let (host, registry, env) = session(tmp.path());
        registry.unregister(env.token.as_deref().unwrap());
        let (code, _, err) = cli(&env, &["status", "busy"]);
        assert_eq!(code, 1);
        assert!(err.contains("doesn't know this session"), "{err}");
        assert!(host.statuses.lock().unwrap().is_empty());
    }

    #[test]
    fn claude_session_hook_reports_the_conversation_and_never_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let (host, _reg, mut env) = session(tmp.path());
        let id = "11111111-2222-4333-8444-555555555555";
        env.input = Some(json!({ "session_id": id, "source": "clear", "hook_event_name": "SessionStart" }).to_string());
        assert_eq!(cli(&env, &["claude-session"]), (0, String::new(), String::new()));
        assert_eq!(*host.claude_sessions.lock().unwrap(), [(7, id.to_string())]);
        // Garbage, a bad id, or no Orangery at all: quietly nothing.
        for input in ["not json", r#"{"session_id":"x; rm -rf /"}"#, "{}"] {
            env.input = Some(input.into());
            assert_eq!(cli(&env, &["claude-session"]), (0, String::new(), String::new()), "{input}");
        }
        env.url = None;
        env.input = Some(json!({ "session_id": id }).to_string());
        assert_eq!(cli(&env, &["claude-session"]).0, 0);
        assert_eq!(host.claude_sessions.lock().unwrap().len(), 1);
        // The file, written even without the app: what a restart resumes.
        let tab = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
        env.config_dir = Some(tmp.path().to_path_buf());
        env.tab_id = Some(tab.into());
        let other = "99999999-2222-4333-8444-555555555555";
        env.input = Some(json!({ "session_id": other, "source": "clear" }).to_string());
        assert_eq!(cli(&env, &["claude-session"]).0, 0);
        assert_eq!(crate::settings::read_claude_session(tmp.path(), tab).as_deref(), Some(other));
    }

    /// Each command `dispatch` matches is a CLI call, never an app start.
    #[test]
    fn every_command_is_recognised_as_a_cli_call() {
        let src = include_str!("cli.rs");
        let body = &src[src.find("fn dispatch(").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        let mut found = 0;
        for line in body.lines() {
            if let Some(rest) = line.trim().strip_prefix("Some(\"") {
                let name = &rest[..rest.find('"').unwrap()];
                assert!(is_cli(&[name.to_string()]), "{name} would start the app instead of the CLI");
                found += 1;
            }
        }
        assert!(found >= 8, "found {found} commands in run()");
        assert!(is_cli(&["claude-session".to_string()]));
    }
}

