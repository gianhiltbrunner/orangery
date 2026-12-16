//! `orangery settings`: reads and changes settings.json with the limits the
//! app applies (a frontend test, cli-sync.test.ts, keeps these copies in step).

use std::path::PathBuf;

use crate::agents::BUILTIN_PROFILES;

use std::io::Write;

use serde_json::{Map, Value, json};

use super::{Env, Error, Result, failed, no_more, usage};

/// Theme ids, as in src/lib/themes.ts (a frontend test keeps them in sync).
pub const THEMES: &[&str] =
    &["system", "light", "paper", "fog", "solarized-light", "dark", "midnight", "nord", "solarized-dark", "mocha"];
/// As `UiFont` in src/lib/settings.svelte.ts.
pub const UI_FONTS: &[&str] = &["geist", "system", "mono"];
/// As `UI_SCALE` and `FONT_SIZE` in src/lib/settings.svelte.ts.
pub const UI_SCALE: (i64, i64) = (80, 150);
pub const FONT_SIZE: (i64, i64) = (9, 24);

// --- Settings ------------------------------------------------------------

pub(super) struct SettingsFile {
    dir: PathBuf,
    pub(super) data: Map<String, Value>,
}

impl SettingsFile {
    pub(super) fn load(env: &Env) -> Result<Self> {
        let Some(dir) = env.config_dir.clone() else { return failed("can't tell where Orangery keeps its settings") };
        let data = match crate::settings::load(&dir, "settings") {
            Ok(Some(Value::Object(map))) => map,
            Ok(None) => Map::new(),
            Ok(Some(_)) => return failed("settings.json isn't a JSON object; fix or delete it"),
            Err(e) => return failed(format!("can't read settings.json: {e}")),
        };
        let mut data = data;
        if let Some(Value::Array(list)) = data.get_mut("profiles") {
            list.iter_mut().for_each(super::profile::migrate_aws);
        }
        Ok(Self { dir, data })
    }

    pub(super) fn save(&self) -> Result {
        crate::settings::save(&self.dir, "settings", &Value::Object(self.data.clone()))
            .map_err(|e| Error::Failed(format!("can't write settings.json: {e}")))
    }

    /// The saved profiles; a file without them gets the built-ins from the app.
    pub(super) fn profiles(&mut self) -> Result<&mut Vec<Value>> {
        match self.data.get_mut("profiles") {
            Some(Value::Array(list)) => Ok(list),
            _ => failed("Orangery hasn't saved its session profiles yet: start it once, then try again"),
        }
    }

    pub(super) fn profile_ids(&self) -> Vec<String> {
        match self.data.get("profiles") {
            Some(Value::Array(list)) => list.iter().filter_map(|p| p["id"].as_str().map(str::to_owned)).collect(),
            _ => BUILTIN_PROFILES.iter().map(|s| (*s).to_owned()).collect(),
        }
    }
}

/// The settings `settings set` can change: canonical key, description.
pub(super) const KEYS: &[(&str, &str)] = &[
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
pub(super) fn canonical_key(key: &str) -> Option<&'static str> {
    let squash = |s: &str| s.chars().filter(|c| *c != '-' && *c != '_').collect::<String>().to_lowercase();
    KEYS.iter().map(|(k, _)| *k).find(|k| squash(k) == squash(key))
}

pub(super) fn settings(args: &[String], env: &Env, out: &mut dyn Write) -> Result {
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
            let Some(key) = canonical_key(key) else {
                return usage(format!("unknown setting {key:?}; see `orangery settings keys`"));
            };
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
pub(super) fn parse_setting(key: &str, raw: &str, profile_ids: &[String]) -> Result<Value> {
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
