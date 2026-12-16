//! `orangery profile`: lists and edits the session profiles in settings.json.

use std::path::PathBuf;

use crate::agents::{AgentKind, BUILTIN_PROFILES};

use std::io::Write;

use serde_json::{Value, json};

use super::settings::{SettingsFile, parse_setting};
use super::{Env, Error, Result, options, usage};

// --- Profiles ------------------------------------------------------------

pub(super) fn profile(args: &[String], env: &Env, out: &mut dyn Write) -> Result {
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
                let agent = AgentKind::detect(p["command"].as_str().unwrap_or(""), p["agent"].as_str());
                let mcp = if p["mcp"] == true && p["sandbox"] != "sbx" && agent.is_some() { " [mcp]" } else { "" };
                let boxed = if p["sandbox"] == "sbx" { " [sandbox]" } else { "" };
                text.push_str(&format!(
                    "{on}  {id:<12} {:<12} {command}{mcp}{boxed}{start}\n",
                    p["name"].as_str().unwrap_or("")
                ));
            }
            write!(out, "{text}").map_err(|e| Error::Failed(e.to_string()))
        }
        Some("add") => {
            let opts = options(rest, &["--name", "--command", "--resume", "--sandbox", "--agent"], &["--disabled"])?;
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
            let agent = get("--agent").map(agent_value).transpose()?.flatten();
            let id = unique_id(name, &file.profile_ids());
            let mut profile = json!({
                "id": id,
                "name": name,
                "command": command.trim(),
                "resume": get("--resume").unwrap_or("").trim(),
                "enabled": enabled,
                "sandbox": sandbox,
            });
            if let Some(agent) = agent {
                profile["agent"] = json!(agent);
            }
            file.profiles()?.push(profile);
            file.save()?;
            write(out, &id)
        }
        Some("edit") => {
            let Some((id, rest)) = rest.split_first() else { return usage("profile edit needs a profile id") };
            let valued = [
                "--name",
                "--command",
                "--resume",
                "--mcp",
                "--sandbox",
                "--allow-host",
                "--deny-host",
                "--unlist-host",
                "--aws",
                "--aws-default",
                "--aws-profile",
                "--aws-region",
                "--folder",
                "--unlist-folder",
                "--agent",
            ];
            let opts = options(rest, &valued, &["--no-aws"])?;
            if opts.is_empty() {
                return usage("profile edit needs --name, --command, --resume, --mcp, --sandbox or a host flag");
            }
            let p = find_profile(file.profiles()?, id)?;
            edit_aws(p, &opts)?;
            for (k, v) in opts {
                let v = v.unwrap_or("").trim();
                match k {
                    "--name" if v.is_empty() => return usage("--name can't be empty"),
                    "--sandbox" => p["sandbox"] = json!(sandbox_value(v)?),
                    "--agent" => match agent_value(v)? {
                        Some(agent) => p["agent"] = json!(agent),
                        None => {
                            if let Some(o) = p.as_object_mut() {
                                o.remove("agent");
                            }
                        }
                    },
                    "--aws" | "--aws-default" | "--no-aws" | "--aws-profile" | "--aws-region" => {}
                    "--folder" | "--unlist-folder" => {
                        let (raw, write) = match v.strip_suffix(":rw") {
                            Some(p) if k == "--folder" => (p, true),
                            _ => (v.strip_suffix(":ro").unwrap_or(v), false),
                        };
                        let home =
                            std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
                        let path = env.cwd.join(raw);
                        let path = if k == "--folder" {
                            crate::sandbox::valid_mount(&path.to_string_lossy(), home.as_deref())
                                .map_err(Error::Usage)?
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
                        // Only agents with an adapter know how; the app ignores it elsewhere.
                        let on = parse_setting("notifications", v, &[])
                            .map_err(|_| Error::Usage(format!("--mcp must be on or off, not {v:?}")))?;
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

/// A profile's AWS fields from before several host profiles (`awsProfile`,
/// `awsRegion`) as its list (`awsProfiles`, `awsDefault`), as the app reads them.
pub(super) fn migrate_aws(p: &mut Value) {
    let Some(o) = p.as_object_mut().filter(|o| o.contains_key("awsProfile") || o.contains_key("awsRegion")) else {
        return;
    };
    let old = o.remove("awsProfile");
    let region = o.remove("awsRegion");
    if o.get("awsProfiles").is_some_and(Value::is_array) {
        return;
    }
    let entry = old.as_ref().and_then(Value::as_str).filter(|n| crate::aws::valid_profile(n)).map(|n| {
        let region = region.as_ref().and_then(Value::as_str).filter(|r| crate::aws::valid_region(r)).unwrap_or("");
        json!({ "profile": n, "region": region })
    });
    o.insert("awsProfiles".into(), Value::Array(entry.into_iter().collect()));
    o.entry("awsDefault").or_insert(json!(""));
}

/// `--aws <profile>:<region>` (repeat: the list is replaced by these),
/// `--aws-default <profile>`, `--no-aws`, and the single-profile
/// `--aws-profile <name>|off` and `--aws-region <region>` from before.
fn edit_aws(p: &mut Value, opts: &[(&str, Option<&str>)]) -> Result {
    let aws_opts = ["--aws", "--aws-default", "--no-aws", "--aws-profile", "--aws-region"];
    if !opts.iter().any(|(k, _)| aws_opts.contains(k)) {
        return Ok(());
    }
    migrate_aws(p);
    let mut list: Vec<(String, String)> = p["awsProfiles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| Some((e["profile"].as_str()?.to_owned(), e["region"].as_str().unwrap_or("").to_owned())))
        .collect();
    let mut default = p["awsDefault"].as_str().unwrap_or("").to_owned();
    let mut replaced = false;
    for (k, v) in opts {
        let v = v.unwrap_or("").trim();
        match *k {
            "--no-aws" => {
                list.clear();
                default.clear();
            }
            "--aws" => {
                let Some((name, region)) = v.split_once(':') else {
                    return usage(format!("--aws needs <profile>:<region>, like dev:eu-central-1, not {v:?}"));
                };
                if !crate::aws::valid_profile(name) || !crate::aws::valid_region(region) {
                    return usage(format!("--aws needs <profile>:<region>, like dev:eu-central-1, not {v:?}"));
                }
                if !std::mem::replace(&mut replaced, true) {
                    list.clear();
                }
                list.retain(|(n, _)| n != name);
                list.push((name.to_owned(), region.to_owned()));
            }
            "--aws-default" => {
                if !crate::aws::valid_profile(v) {
                    return usage(format!("--aws-default needs a profile name, not {v:?}"));
                }
                default = v.to_owned();
            }
            "--aws-profile" => {
                if matches!(v, "off" | "none" | "") {
                    list.clear();
                    default.clear();
                    continue;
                }
                if !crate::aws::valid_profile(v) {
                    return usage(format!("--aws-profile needs a profile name or off, not {v:?}"));
                }
                // One profile, as before: it keeps its region if it had one.
                let region = list.iter().find(|(n, _)| n == v).map(|(_, r)| r.clone()).unwrap_or_default();
                list = vec![(v.to_owned(), region)];
                default.clear();
            }
            "--aws-region" => {
                if !crate::aws::valid_region(v) {
                    return usage(format!("--aws-region needs a region like eu-central-1, not {v:?}"));
                }
                let Some(i) = list.iter().position(|(n, _)| *n == default).or((!list.is_empty()).then_some(0)) else {
                    return usage("--aws-region needs an AWS profile: use --aws <profile>:<region>");
                };
                list[i].1 = v.to_owned();
            }
            _ => {}
        }
    }
    if list.len() > crate::aws::MAX_PROFILES {
        return usage(format!("at most {} AWS profiles per session profile", crate::aws::MAX_PROFILES));
    }
    if !default.is_empty() && !list.iter().any(|(n, _)| *n == default) {
        return usage(format!("--aws-default {default:?} isn't one of the profile's AWS profiles"));
    }
    p["awsProfiles"] = list.iter().map(|(n, r)| json!({ "profile": n, "region": r })).collect();
    p["awsDefault"] = json!(default);
    Ok(())
}

/// A profile's `agent`: an adapter's id or `none`; `auto` (or empty) drops
/// the field, so the agent is detected from the command.
pub(super) fn agent_value(v: &str) -> Result<Option<&str>> {
    match v.trim() {
        "" | "auto" => Ok(None),
        a if crate::agents::valid_agent_field(a) => Ok(Some(a)),
        a => usage(format!("--agent must be one of {}, none or auto, not {a:?}", crate::agents::AGENTS.join(", "))),
    }
}

/// `host` or `sbx` for a profile's `sandbox`.
pub(super) fn sandbox_value(v: &str) -> Result<&'static str> {
    match v {
        "host" | "off" | "none" => Ok("host"),
        "sbx" | "docker" | "on" => Ok("sbx"),
        _ => usage(format!("--sandbox must be host or sbx, not {v:?}")),
    }
}

/// A profile by id, or by name ignoring case.
pub(super) fn find_profile<'a>(list: &'a mut [Value], key: &str) -> Result<&'a mut Value> {
    let by_id = list.iter().position(|p| p["id"] == key);
    let by_name = || list.iter().position(|p| p["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(key)));
    match by_id.or_else(by_name) {
        Some(i) => Ok(&mut list[i]),
        None => usage(format!("no profile {key:?}; see `orangery profile list`")),
    }
}

/// A readable id from the name (`My Agent` → `my-agent`), unique among `taken`.
pub(super) fn unique_id(name: &str, taken: &[String]) -> String {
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
