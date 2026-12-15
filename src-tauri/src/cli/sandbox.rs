//! `orangery sandbox`: the sandbox provider's status, its global network
//! rules, and agents' stored sandbox logins.

use std::io::Write;

use serde_json::{Value, json};

use crate::agents::AgentKind;

use super::settings::SettingsFile;
use super::{Env, Error, Result, no_more, options, usage};

/// `orangery sandbox …`: sbx's status and global network rules.
pub(super) fn sandbox_cmd(args: &[String], env: &Env, out: &mut dyn Write) -> Result {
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
            let s = crate::sandbox::Provider::DEFAULT.status();
            let file = SettingsFile::load(env).ok();
            let flag = |key: &str, default: bool| {
                file.as_ref().and_then(|f| f.data.get(key)).and_then(Value::as_bool).unwrap_or(default)
            };
            let (require, mcp) = (flag("requireSandbox", false), flag("mcpServer", true));
            // Agents with a sandbox login, and whether one is stored.
            let logins: Vec<(AgentKind, bool)> = AgentKind::ALL
                .into_iter()
                .filter_map(|a| a.login().map(|l| (a, env.config_dir.as_deref().is_some_and(|d| l.stored(d)))))
                .collect();
            if json_out {
                let mut v =
                    json!({ "sbx": s.sbx, "sbxVersion": s.sbx_version, "requireSandbox": require, "mcpServer": mcp });
                for (a, stored) in &logins {
                    v[format!("{}Login", a.id())] = json!(stored);
                }
                return write(out, &serde_json::to_string_pretty(&v).unwrap_or_default());
            }
            let installed = match (&s.sbx, &s.sbx_version) {
                (Some(p), Some(v)) => format!("installed: {v} ({p})"),
                (Some(p), None) => format!("installed ({p}), but `sbx version` didn't answer"),
                _ => "not installed (macOS: brew trust docker/tap && brew install docker/tap/sbx; \
                      Windows: winget install -h Docker.sbx)"
                    .into(),
            };
            let mut text = format!(
                "Docker Sandboxes: {installed}\nAgents must run in a sandbox: {}\nOrangery's MCP server: {}",
                if require { "yes" } else { "no" },
                if mcp { "on" } else { "off" },
            );
            for (a, stored) in &logins {
                let state = if *stored { "stored".to_owned() } else { format!("none (see sandbox {}-login)", a.id()) };
                text.push_str(&format!("\n{} login for sandboxes: {state}", a.name()));
            }
            write(out, &text)
        }
        Some("rules") => {
            no_more(rest)?;
            let rules = crate::sandbox::Provider::DEFAULT.policy_list().map_err(Error::Failed)?;
            write(out, if rules.is_empty() { "(no rules)" } else { &rules })
        }
        Some(action @ ("allow" | "block")) => {
            let host = host_arg(rest, action)?;
            let said =
                crate::sandbox::Provider::DEFAULT.policy_set(action == "allow", &host, None).map_err(Error::Failed)?;
            write(out, if said.is_empty() { "done" } else { &said })
        }
        Some("remove") => {
            let host = host_arg(rest, "remove")?;
            let said = crate::sandbox::Provider::DEFAULT.policy_remove(&host).map_err(Error::Failed)?;
            write(out, if said.is_empty() { "done" } else { &said })
        }
        Some(sub) if sub.ends_with("-login") => {
            let agent = sub.trim_end_matches("-login");
            let login = crate::agents::login_of(agent).map_err(Error::Usage)?;
            let dir = env.config_dir.as_deref().ok_or_else(|| Error::Failed("no config folder".into()))?;
            match rest.first().map(String::as_str) {
                Some("set") => {
                    no_more(&rest[1..])?;
                    let token = match &env.input {
                        Some(s) => s.clone(),
                        None => {
                            let mut s = String::new();
                            std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)
                                .map_err(|e| Error::Failed(e.to_string()))?;
                            s
                        }
                    };
                    login.set(dir, &token).map_err(Error::Usage)?;
                    let name = AgentKind::from_id(agent).map_or(agent.to_owned(), |a| a.name().to_owned());
                    write(out, &format!("Stored. New {name} tabs in sandboxes are signed in with it."))
                }
                Some("remove") => {
                    no_more(&rest[1..])?;
                    login.remove(dir).map_err(Error::Failed)?;
                    write(out, "Removed.")
                }
                _ => usage(format!("sandbox {sub} needs set (token on stdin) or remove")),
            }
        }
        Some(other) => usage(format!("unknown sandbox command {other:?}")),
        None => usage("sandbox needs a command: status, rules, allow, block, remove or <agent>-login"),
    }
}
