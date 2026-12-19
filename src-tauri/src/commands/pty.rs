//! Terminals: spawn a shell (or a sandbox) for a session tab, and its input,
//! flow control, size and end.

use std::path::{Path, PathBuf};

use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{Emitter, Manager, State};

use crate::error::{Error, Result};
use crate::state::{AppState, config_dir};
use crate::{agents, mcp, pty, sandbox};

/// A tab id is a UUID; anything else stays out of the shell's environment.
fn is_tab_id(id: &str) -> bool {
    id.len() == 36
        && id.char_indices().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == '-' } else { c.is_ascii_hexdigit() })
}

/// Where a new shell starts: its session's folder if it still exists, else home.
fn session_cwd(cwd: Option<&str>, home: Option<PathBuf>) -> PathBuf {
    cwd.and_then(|c| dunce::canonicalize(PathBuf::from(c)).ok())
        .filter(|c| c.is_dir())
        .or(home)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// A host (not sandboxed) session's environment: `server` (the MCP server's
/// variables, empty with the server off), then the agents' own variables for
/// tab `tab_id` (if it is a UUID), e.g. the conversation it resumes
/// (`conversation`: a copy tabs saved before the file existed), and what the
/// CLI needs even with the server off: the config folder and `exe`.
fn host_session_env(
    server: Vec<(String, String)>,
    config_dir: Option<&Path>,
    tab_id: Option<String>,
    conversation: Option<&str>,
    exe: Option<&Path>,
) -> Vec<(String, String)> {
    let mut env = server;
    let tab = tab_id.filter(|id| is_tab_id(id));
    env.extend(agents::tab_env(config_dir, tab.as_deref(), conversation));
    if let Some(id) = tab {
        env.push(("ORANGERY_TAB_ID".into(), id));
    }
    // Where agents' hooks write (the CLI needs it with the server off too).
    if let Some(d) = config_dir.filter(|_| !env.iter().any(|(k, _)| k == "ORANGERY_CONFIG_DIR")) {
        env.push(("ORANGERY_CONFIG_DIR".into(), d.to_string_lossy().into_owned()));
    }
    if let Some(exe) = exe.filter(|_| !env.iter().any(|(k, _)| k == "ORANGERY_BIN")) {
        env.push(("ORANGERY_BIN".into(), exe.to_string_lossy().into_owned()));
    }
    env
}

/// Starts a shell for UI session `session` in `cwd` (its folder), or the home
/// folder if that is missing or gone. The shell gets its own MCP token.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn pty_spawn(
    app: tauri::AppHandle,
    window: tauri::Window,
    state: State<AppState>,
    session: u32,
    tab_id: Option<String>,
    cwd: Option<String>,
    cols: u16,
    rows: u16,
    sandbox: Option<sandbox::SandboxSpec>,
    conversation: Option<String>,
    on_data: Channel<InvokeResponseBody>,
) -> Result<u32> {
    let cwd = session_cwd(cwd.as_deref(), app.path().home_dir().ok());
    let label = window.label().to_owned();
    // Sandboxed: `sbx run …` instead of a login shell, and none of Orangery's
    // variables (its MCP server, CLI and editor are on the host, out of reach).
    let client = mcp::Client { session, folder: cwd.clone(), window: label.clone(), sandbox: None };
    let (argv, env, token) = match &sandbox {
        Some(spec) => {
            let provider = sandbox::Provider::of(spec).map_err(Error::invalid)?;
            provider.ensure_installed().map_err(Error::sandbox)?;
            let inj = state.injection(spec);
            let client = mcp::Client { sandbox: Some(spec.name.clone()), ..client };
            // The agent's subscription login, if the user stored one.
            let login = config_dir(&app).ok().and_then(|d| agents::sandbox_login(&d, &spec.agent));
            let argv = sandbox::run_argv(spec, &cwd, inj.as_ref(), login.as_deref()).map_err(Error::sandbox)?;
            // The sandbox's token (from its folder) opens this session.
            let token = match &inj {
                Some(inj) => {
                    state.mcp.register_with(&inj.token, client);
                    inj.token.clone()
                }
                None => state.mcp.register(client),
            };
            (argv, vec![], token)
        }
        None => {
            // Every PTY has a token, so its exit reaches its window; only
            // host sessions get it in their environment.
            let token = state.mcp.register(client);
            let server = match state.agents.get() {
                Some(a) => match a.session_env(&token) {
                    Ok(env) => env,
                    Err(e) => {
                        state.mcp.unregister(&token);
                        return Err(e.into());
                    }
                },
                None => vec![],
            };
            let dir = config_dir(&app).ok();
            let exe = std::env::current_exe().ok();
            let env = host_session_env(server, dir.as_deref(), tab_id, conversation.as_deref(), exe.as_deref());
            (pty::default_shell(), env, token)
        }
    };
    // The id and token are recorded before the child exists, so even a child
    // that exits at once has its exit reported and its token revoked.
    let id = state.ptys.reserve_id();
    state.track_token(id, token, &label);
    let spawned = state.ptys.spawn_with_id(
        id,
        &argv,
        &cwd,
        &env,
        cols,
        rows,
        move |bytes| {
            let _ = on_data.send(InvokeResponseBody::Raw(bytes));
        },
        move || {
            let state = app.state::<AppState>();
            // No token left: `pty_kill` ended it, and the UI knows.
            let window = state.tokens.lock().unwrap().get(&id).map(|(_, w)| w.clone());
            state.end_pty(id);
            if let Some(window) = window {
                let _ = app.emit_to(window.as_str(), "pty-exit", id);
            }
        },
    );
    if let Err(e) = spawned {
        state.end_pty(id);
        return Err(e.into());
    }
    Ok(id)
}

/// Sync on purpose (keystrokes stay in order); it only queues the data.
#[tauri::command]
pub fn pty_write(state: State<AppState>, id: u32, data: String, unless: Option<Unless>) -> Result<()> {
    let data = match unless {
        Some(u) if state.ptys.other_in_front(id, &u.programs) => u.data,
        _ => data,
    };
    Ok(state.ptys.write(id, data.as_bytes())?)
}

/// What to write instead when none of `programs` has the terminal.
#[derive(serde::Deserialize)]
pub struct Unless {
    programs: Vec<String>,
    data: String,
}

/// The terminal has parsed `bytes` more of PTY `id`'s output (flow control,
/// see `pty::Flow`).
#[tauri::command]
pub fn pty_ack(state: State<AppState>, id: u32, bytes: u32) {
    state.ptys.ack(id, bytes as usize);
}

#[tauri::command]
pub fn pty_resize(state: State<AppState>, id: u32, cols: u16, rows: u16) -> Result<()> {
    Ok(state.ptys.resize(id, cols, rows)?)
}

#[tauri::command]
pub fn pty_kill(state: State<AppState>, id: u32) {
    state.ptys.kill(id);
    state.end_pty(id);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(p: PathBuf) -> String {
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn only_uuids_become_tab_ids() {
        assert!(is_tab_id("0c07269b-e130-4f68-a77d-5d7e022b324f"));
        assert!(is_tab_id("0C07269B-E130-4F68-A77D-5D7E022B324F"));
        for bad in [
            "",
            "abc",
            "0c07269b-e130-4f68-a77d-5d7e022b324",
            "0c07269b-e130-4f68-a77d-5d7e022b324fa",
            "0c07269be-130-4f68-a77d-5d7e022b324f",
            "0c07269b-e130-4f68-a77d-5d7e022b324g",
            "0c07269b-e130-4f68-a77d-5d7e022b32;f",
            "$(rm -rf ~)-e130-4f68-a77d-5d7e022b3",
        ] {
            assert!(!is_tab_id(bad), "{bad}");
        }
    }

    #[test]
    fn shells_start_in_their_folder_or_fall_back_home() {
        let tmp = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(tmp.path()).unwrap();
        std::fs::write(base.join("f"), "").unwrap();
        let home = Some(PathBuf::from("/home/me"));
        assert_eq!(session_cwd(Some(&s(base.clone())), home.clone()), base);
        assert_eq!(session_cwd(Some(&s(base.join("gone"))), home.clone()), PathBuf::from("/home/me"));
        assert_eq!(session_cwd(Some(&s(base.join("f"))), home.clone()), PathBuf::from("/home/me"));
        assert_eq!(session_cwd(None, home), PathBuf::from("/home/me"));
        assert_eq!(session_cwd(None, None), PathBuf::from("/"));
    }

    fn get<'a>(env: &'a [(String, String)], key: &str) -> Option<&'a str> {
        env.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    const TAB: &str = "0c07269b-e130-4f68-a77d-5d7e022b324f";

    #[test]
    fn host_sessions_get_the_tab_config_and_cli() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let exe = Path::new("/app/Orangery");
        let env = host_session_env(vec![], Some(dir), Some(TAB.into()), None, Some(exe));
        assert_eq!(get(&env, "ORANGERY_TAB_ID"), Some(TAB));
        // A new tab resumes its own id.
        assert_eq!(get(&env, "ORANGERY_CLAUDE_SESSION"), Some(TAB));
        assert_eq!(get(&env, "ORANGERY_CONFIG_DIR"), Some(&*dir.to_string_lossy()));
        assert_eq!(get(&env, "ORANGERY_BIN"), Some("/app/Orangery"));
        // A conversation saved by an older version is resumed (and recorded).
        let old = "11111111-2222-4333-8444-555555555555";
        let env = host_session_env(vec![], Some(dir), Some(TAB.into()), Some(old), None);
        assert_eq!(get(&env, "ORANGERY_CLAUDE_SESSION"), Some(old));
        assert_eq!(get(&env, "ORANGERY_BIN"), None);
    }

    #[test]
    fn host_session_env_keeps_the_servers_variables_and_drops_bad_tab_ids() {
        let server = vec![
            ("ORANGERY_MCP_TOKEN".to_string(), "t".to_string()),
            ("ORANGERY_CONFIG_DIR".to_string(), "/server/config".to_string()),
            ("ORANGERY_BIN".to_string(), "/server/bin".to_string()),
        ];
        let env = host_session_env(
            server,
            Some(Path::new("/other")),
            Some("$(rm -rf ~)".into()),
            None,
            Some(Path::new("/x")),
        );
        assert_eq!(get(&env, "ORANGERY_MCP_TOKEN"), Some("t"));
        assert_eq!(env.iter().filter(|(k, _)| k == "ORANGERY_CONFIG_DIR").count(), 1);
        assert_eq!(get(&env, "ORANGERY_CONFIG_DIR"), Some("/server/config"));
        assert_eq!(get(&env, "ORANGERY_BIN"), Some("/server/bin"));
        assert_eq!(get(&env, "ORANGERY_TAB_ID"), None);
        assert_eq!(get(&env, "ORANGERY_CLAUDE_SESSION"), None);
        // No config folder: nothing that points into it.
        let env = host_session_env(vec![], None, None, None, None);
        assert!(env.iter().all(|(k, _)| k != "ORANGERY_CONFIG_DIR" && k != "ORANGERY_CLAUDE_SETTINGS"));
    }
}
