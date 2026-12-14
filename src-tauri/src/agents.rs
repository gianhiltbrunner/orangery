//! Per-session environment that connects agents to Orangery's MCP server.
//! Built-in profiles reference these variables, so no agent config is edited:
//!
//! - `ORANGERY_MCP_URL`, `ORANGERY_MCP_TOKEN`: the endpoint and this session's token
//!   (Codex: `-c mcp_servers.orangery.url=… bearer_token_env_var=ORANGERY_MCP_TOKEN`)
//! - `ORANGERY_MCP_CONFIG`: a Claude Code `--mcp-config` file
//! - `ORANGERY_OPENCODE_CONFIG`: inline config for `OPENCODE_CONFIG_CONTENT`
//! - `ORANGERY_PI_EXTENSION`: the pi extension to load with `-e`
//!
//! Sessions also get the `orangery` CLI (see cli.rs): a launcher for the app's
//! own executable in a folder put first on `PATH`, `ORANGERY_BIN` pointing at
//! the executable, `ORANGERY_CONFIG_DIR` where its settings live, and
//! `EDITOR=orangery edit --wait`.

use std::path::{Path, PathBuf};

use serde_json::json;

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
mod tests {
    use super::*;

    #[test]
    fn writes_session_files_and_cleans_up() {
        let tmp = tempfile::tempdir().unwrap();
        let agents = Agents::new(4321, tmp.path(), Path::new("/app/Orangery"), Path::new("/config")).unwrap();
        let env: std::collections::HashMap<_, _> = agents.session_env("abc").unwrap().into_iter().collect();
        assert_eq!(env["ORANGERY_MCP_URL"], "http://127.0.0.1:4321/mcp");

        let claude: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&env["ORANGERY_MCP_CONFIG"]).unwrap()).unwrap();
        assert_eq!(claude["mcpServers"]["orangery"]["headers"]["Authorization"], "Bearer abc");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&env["ORANGERY_MCP_CONFIG"]).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        let opencode: serde_json::Value = serde_json::from_str(&env["ORANGERY_OPENCODE_CONFIG"]).unwrap();
        assert_eq!(opencode["mcp"]["servers"]["orangery"]["type"], "remote");
        assert!(!env["ORANGERY_OPENCODE_CONFIG"].contains("abc"), "token comes from the environment");
        assert!(Path::new(&env["ORANGERY_PI_EXTENSION"]).is_file());

        agents.end_session("abc");
        assert!(!Path::new(&env["ORANGERY_MCP_CONFIG"]).exists());
    }

    #[test]
    fn sessions_get_separate_configs() {
        let tmp = tempfile::tempdir().unwrap();
        let agents = Agents::new(1, tmp.path(), Path::new("/app/Orangery"), Path::new("/config")).unwrap();
        let config = |token| {
            let env: std::collections::HashMap<_, _> = agents.session_env(token).unwrap().into_iter().collect();
            (env["ORANGERY_MCP_TOKEN"].clone(), env["ORANGERY_MCP_CONFIG"].clone())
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
        Agents::new(1, &dir, Path::new("/app/Orangery"), Path::new("/config")).unwrap();
        std::fs::write(dir.join("orangery-pi.ts"), "stale").unwrap();
        Agents::new(1, &dir, Path::new("/app/Orangery"), Path::new("/config")).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("orangery-pi.ts")).unwrap(), PI_EXTENSION);
    }

    #[test]
    fn unusable_folder_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("file");
        std::fs::write(&file, "").unwrap();
        assert!(Agents::new(1, &file, Path::new("/app/Orangery"), Path::new("/config")).is_err());
    }

    #[test]
    fn sessions_get_the_cli_on_path() {
        let tmp = tempfile::tempdir().unwrap();
        let agents = Agents::new(1, tmp.path(), Path::new("/app/Orangery"), Path::new("/config")).unwrap();
        let env: std::collections::HashMap<_, _> = agents.session_env("a").unwrap().into_iter().collect();
        assert_eq!(env["ORANGERY_BIN"], Path::new("/app/Orangery").to_string_lossy());
        assert_eq!(env["ORANGERY_CONFIG_DIR"], Path::new("/config").to_string_lossy());
        assert_eq!(env["EDITOR"], "orangery edit --wait");
        let first = std::env::split_paths(&env["PATH"]).next().unwrap();
        assert_eq!(first, tmp.path().join("bin"));
        #[cfg(unix)]
        assert!(tmp.path().join("bin/orangery").is_file());
        #[cfg(windows)]
        assert!(tmp.path().join("bin/orangery.cmd").is_file());
    }

    #[test]
    fn path_keeps_the_rest_once_and_tolerates_none() {
        let tmp = tempfile::tempdir().unwrap();
        let agents = Agents::new(1, tmp.path(), Path::new("/app/Orangery"), Path::new("/config")).unwrap();
        let bin = tmp.path().join("bin");
        let path = std::env::join_paths([bin.clone(), PathBuf::from("/usr/bin"), bin.clone(), PathBuf::from("/bin")]).unwrap();
        let out: Vec<PathBuf> = std::env::split_paths(&agents.path_with_bin(Some(path))).collect();
        assert_eq!(out, [bin.clone(), PathBuf::from("/usr/bin"), PathBuf::from("/bin")]);
        let out: Vec<PathBuf> = std::env::split_paths(&agents.path_with_bin(None)).collect();
        assert_eq!(out, [bin]);
    }

    #[cfg(unix)]
    #[test]
    fn the_launcher_runs_the_executable_with_all_arguments() {
        let tmp = tempfile::tempdir().unwrap();
        // A stand-in "app" (with a quote in its path) that prints its arguments.
        let app_dir = tmp.path().join("it's here");
        std::fs::create_dir(&app_dir).unwrap();
        let exe = app_dir.join("Orangery");
        std::fs::write(&exe, "#!/bin/sh\nfor a in \"$@\"; do echo \"[$a]\"; done\nexit 3\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        Agents::new(1, tmp.path(), &exe, Path::new("/config")).unwrap();
        let out = std::process::Command::new(tmp.path().join("bin/orangery")).args(["open", "a b.md:3"]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "[open]\n[a b.md:3]\n");
        assert_eq!(out.status.code(), Some(3), "exit code passes through");
    }
}
