//! What a sandbox gets for AWS: a placeholder key per host profile (kept in
//! the tab's folder, so it stays the same across restarts) and the config and
//! credentials files that point the SDKs at Orangery's proxy.

use std::collections::BTreeMap;
use std::path::Path;

use super::{PLACEHOLDER_SECRET, is_akid, new_akid, valid_profile, valid_region};

/// Most host profiles one session profile may list.
pub const MAX_PROFILES: usize = 8;

/// The file in a tab's folder that maps its host profiles to their keys.
const KEYS_FILE: &str = "aws-keys.json";
/// The one key of tabs from before several profiles: kept for the default.
const LEGACY_KEY_FILE: &str = "aws-akid";

/// One host profile a sandbox may use: its placeholder key and region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    pub profile: String,
    pub region: String,
    pub akid: String,
}

/// AWS for a tab's sandbox: the proxy's port, its host profiles, and which
/// one requests without `--profile` use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Access {
    pub port: u16,
    pub keys: Vec<Key>,
    pub default: String,
}

/// The host profiles a tab may use, checked again (the spec comes from the
/// page): valid names and regions, none twice, at most [`MAX_PROFILES`].
/// Anything off and the tab gets no AWS at all. Returns them with the default:
/// a profile named `default` always is (the sandbox has one `[default]`),
/// else `default` if listed, else the first.
pub fn checked(profiles: &[(String, String)], default: &str) -> Option<(Vec<(String, String)>, String)> {
    if profiles.is_empty() || profiles.len() > MAX_PROFILES {
        return None;
    }
    let mut seen = std::collections::HashSet::new();
    if !profiles.iter().all(|(p, r)| valid_profile(p) && valid_region(r) && seen.insert(p.as_str())) {
        return None;
    }
    let named = |n: &str| profiles.iter().any(|(p, _)| p == n);
    let default = if named("default") {
        "default"
    } else if named(default) {
        default
    } else {
        &profiles[0].0
    };
    Some((profiles.to_vec(), default.to_owned()))
}

/// The tab's placeholder key for each of `profiles` (checked names): those it
/// had, new ones for the rest, saved back. Profiles no longer listed lose theirs.
pub fn tab_keys(dir: &Path, profiles: &[(String, String)], default: &str) -> Vec<Key> {
    let mut saved: BTreeMap<String, String> = std::fs::read_to_string(dir.join(KEYS_FILE))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    saved.retain(|p, k| valid_profile(p) && is_akid(k));
    if !saved.contains_key(default)
        && let Some(old) = std::fs::read_to_string(dir.join(LEGACY_KEY_FILE)).ok().map(|k| k.trim().to_owned())
        && is_akid(&old)
        && !saved.values().any(|k| *k == old)
    {
        saved.insert(default.to_owned(), old);
    }
    let keys: Vec<Key> = profiles
        .iter()
        .map(|(profile, region)| Key {
            profile: profile.clone(),
            region: region.clone(),
            akid: saved.get(profile).cloned().unwrap_or_else(new_akid),
        })
        .collect();
    let map: BTreeMap<&str, &str> = keys.iter().map(|k| (k.profile.as_str(), k.akid.as_str())).collect();
    let _ = std::fs::create_dir_all(dir)
        .and_then(|_| std::fs::write(dir.join(KEYS_FILE), serde_json::to_string(&map).unwrap_or_default()));
    keys
}

/// The sandbox's AWS config and credentials files (in its read-only folder):
/// a section per host profile (named after it) with Orangery's endpoint,
/// path-style S3, its region and placeholder key; `[default]` repeats the
/// default one. With `None`, files that say AWS isn't set up, so the paths
/// always exist. Section names are checked profile names: letters, digits
/// and `-_.@+` only, nothing that could end a section or start another.
pub fn write_config(dir: &Path, access: Option<&Access>) -> std::io::Result<()> {
    let (config, credentials) = match access {
        Some(a) => {
            let mut config = String::from(
                "# Written by Orangery. Requests go to Orangery on the host, which signs them\n\
                 # with the real credentials; the keys below are placeholders.\n",
            );
            let mut credentials = String::from("# Written by Orangery: placeholder keys, see aws-config.\n");
            // Checked before, and again here: these become section names and values.
            let keys: Vec<&Key> = a
                .keys
                .iter()
                .filter(|k| valid_profile(&k.profile) && valid_region(&k.region) && is_akid(&k.akid))
                .collect();
            let default = keys.iter().find(|k| k.profile == a.default);
            let sections = default.map(|k| ("default".to_owned(), "default".to_owned(), *k)).into_iter().chain(
                keys.iter()
                    .filter(|k| k.profile != "default")
                    .map(|k| (format!("profile {}", k.profile), k.profile.clone(), *k)),
            );
            for (config_name, credentials_name, k) in sections {
                config.push_str(&format!(
                    "\n[{config_name}]\nregion = {}\nendpoint_url = http://host.docker.internal:{}\n\
                     s3 =\n    addressing_style = path\n",
                    k.region, a.port
                ));
                credentials.push_str(&format!(
                    "\n[{credentials_name}]\naws_access_key_id = {}\naws_secret_access_key = {PLACEHOLDER_SECRET}\n",
                    k.akid
                ));
            }
            (config, credentials)
        }
        None => (
            "# Written by Orangery: AWS isn't set up for this profile.\n".into(),
            "# Written by Orangery: AWS isn't set up for this profile.\n".into(),
        ),
    };
    std::fs::write(dir.join("aws-config"), config)?;
    std::fs::write(dir.join("aws-credentials"), credentials)
}
