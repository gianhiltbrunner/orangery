//! Per-session environment that connects agents to Pitwall's MCP server.
//! Built-in profiles reference these variables, so no agent config is edited:
//!
//! - `PITWALL_MCP_URL`, `PITWALL_MCP_TOKEN`: the endpoint and this session's token
//!   (Codex: `-c mcp_servers.pitwall.url=… bearer_token_env_var=PITWALL_MCP_TOKEN`)
//! - `PITWALL_MCP_CONFIG`: a Claude Code `--mcp-config` file
//! - `PITWALL_OPENCODE_CONFIG`: inline config for `OPENCODE_CONFIG_CONTENT`
//! - `PITWALL_PI_EXTENSION`: the pi extension to load with `-e`

use std::path::{Path, PathBuf};

use serde_json::json;

const PI_EXTENSION: &str = include_str!("../agents/pitwall-pi.ts");

pub struct Agents {
    url: String,
    dir: PathBuf,
    pi_extension: PathBuf,
}

impl Agents {
    /// `dir` holds generated files; it must not be writable from a sandbox.
    pub fn new(port: u16, dir: &Path) -> anyhow::Result<Self> {
        std::fs::create_dir_all(dir.join("mcp"))?;
        let pi_extension = dir.join("pitwall-pi.ts");
        std::fs::write(&pi_extension, PI_EXTENSION)?;
        Ok(Self { url: format!("http://127.0.0.1:{port}/mcp"), dir: dir.to_path_buf(), pi_extension })
    }

    fn claude_config(&self, token: &str) -> PathBuf {
        self.dir.join("mcp").join(format!("{token}.json"))
    }

    /// Writes the session's files and returns its environment.
    pub fn session_env(&self, token: &str) -> anyhow::Result<Vec<(String, String)>> {
        let claude = self.claude_config(token);
        let config = json!({
            "mcpServers": {
                "pitwall": { "type": "http", "url": self.url, "headers": { "Authorization": format!("Bearer {token}") } }
            }
        });
        write_private(&claude, &serde_json::to_vec_pretty(&config)?)?;
        let opencode = json!({
            "mcp": { "servers": { "pitwall": {
                "type": "remote",
                "url": self.url,
                "oauth": false,
                "headers": { "Authorization": "Bearer {env:PITWALL_MCP_TOKEN}" }
            } } }
        });
        Ok(vec![
            ("PITWALL_MCP_URL".into(), self.url.clone()),
            ("PITWALL_MCP_TOKEN".into(), token.into()),
            ("PITWALL_MCP_CONFIG".into(), claude.to_string_lossy().into_owned()),
            ("PITWALL_OPENCODE_CONFIG".into(), opencode.to_string()),
            ("PITWALL_PI_EXTENSION".into(), self.pi_extension.to_string_lossy().into_owned()),
        ])
    }

    pub fn end_session(&self, token: &str) {
        let _ = std::fs::remove_file(self.claude_config(token));
    }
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
mod tests {
    use super::*;

    #[test]
    fn writes_session_files_and_cleans_up() {
        let tmp = tempfile::tempdir().unwrap();
        let agents = Agents::new(4321, tmp.path()).unwrap();
        let env: std::collections::HashMap<_, _> = agents.session_env("abc").unwrap().into_iter().collect();
        assert_eq!(env["PITWALL_MCP_URL"], "http://127.0.0.1:4321/mcp");

        let claude: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&env["PITWALL_MCP_CONFIG"]).unwrap()).unwrap();
        assert_eq!(claude["mcpServers"]["pitwall"]["headers"]["Authorization"], "Bearer abc");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&env["PITWALL_MCP_CONFIG"]).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        let opencode: serde_json::Value = serde_json::from_str(&env["PITWALL_OPENCODE_CONFIG"]).unwrap();
        assert_eq!(opencode["mcp"]["servers"]["pitwall"]["type"], "remote");
        assert!(!env["PITWALL_OPENCODE_CONFIG"].contains("abc"), "token comes from the environment");
        assert!(Path::new(&env["PITWALL_PI_EXTENSION"]).is_file());

        agents.end_session("abc");
        assert!(!Path::new(&env["PITWALL_MCP_CONFIG"]).exists());
    }

    #[test]
    fn sessions_get_separate_configs() {
        let tmp = tempfile::tempdir().unwrap();
        let agents = Agents::new(1, tmp.path()).unwrap();
        let config = |token| {
            let env: std::collections::HashMap<_, _> = agents.session_env(token).unwrap().into_iter().collect();
            (env["PITWALL_MCP_TOKEN"].clone(), env["PITWALL_MCP_CONFIG"].clone())
        };
        let (ta, a) = config("a");
        let (tb, b) = config("b");
        assert_eq!((ta.as_str(), tb.as_str()), ("a", "b"));
        assert_ne!(a, b);
        agents.end_session("a");
        assert!(!Path::new(&a).exists() && Path::new(&b).exists());
        agents.end_session("a"); // already gone: no error
        agents.end_session("never-registered");
    }

    #[test]
    fn pi_extension_matches_the_bundled_file() {
        let tmp = tempfile::tempdir().unwrap();
        // Created even when the folder doesn't exist yet; rewritten on each start.
        let dir = tmp.path().join("a/b");
        Agents::new(1, &dir).unwrap();
        std::fs::write(dir.join("pitwall-pi.ts"), "stale").unwrap();
        Agents::new(1, &dir).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("pitwall-pi.ts")).unwrap(), PI_EXTENSION);
    }

    #[test]
    fn unusable_folder_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("file");
        std::fs::write(&file, "").unwrap();
        assert!(Agents::new(1, &file).is_err());
    }
}
