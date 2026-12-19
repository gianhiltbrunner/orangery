//! What other processes run: their arguments and environment (macOS, Linux).

/// The arguments of process `pid`, if this user may see them.
pub fn args(pid: i32) -> Option<Vec<String>> {
    #[cfg(target_os = "macos")]
    return Some(args_and_env(pid)?.0);
    #[cfg(target_os = "linux")]
    {
        // Empty for a program that has ended but isn't reaped yet.
        let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        raw.strip_suffix(b"\0").map(|raw| strings(raw).collect())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = pid;
        None
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn strings(raw: &[u8]) -> impl Iterator<Item = String> + '_ {
    raw.split(|b| *b == 0).map(|s| String::from_utf8_lossy(s).into_owned())
}

/// Arguments and environment. macOS leaves out the environment of its own programs.
#[cfg(target_os = "macos")]
pub fn args_and_env(pid: i32) -> Option<(Vec<String>, Vec<String>)> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut len: libc::size_t = 0;
    unsafe {
        let null = std::ptr::null_mut();
        if libc::sysctl(mib.as_mut_ptr(), 3, null, &mut len, null, 0) != 0 {
            return None;
        }
        let mut buf = vec![0u8; len];
        if libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut len, null, 0) != 0 {
            return None;
        }
        buf.truncate(len);
        parse(&buf)
    }
}

/// `KERN_PROCARGS2`: argc, the executable's path, the arguments, then the environment.
#[cfg(target_os = "macos")]
fn parse(raw: &[u8]) -> Option<(Vec<String>, Vec<String>)> {
    let (argc, rest) = raw.split_at_checked(4)?;
    let argc = usize::try_from(i32::from_ne_bytes(argc.try_into().ok()?)).ok()?;
    // The path is padded with NULs.
    let path_end = rest.iter().position(|b| *b == 0)?;
    let args_at = path_end + rest[path_end..].iter().position(|b| *b != 0)?;
    let mut strings = strings(&rest[args_at..]);
    let args = strings.by_ref().take(argc).collect();
    // A program that renamed itself (Node's process.title) leaves NULs in between.
    Some((args, strings.skip_while(|s| s.is_empty()).take_while(|s| !s.is_empty()).collect()))
}

/// The arguments of the programs in process group `group` this user may see.
/// Its leader can be gone: `cat notes | claude`.
#[cfg(unix)]
pub fn group_args(group: i32) -> Vec<Vec<String>> {
    if let Some(args) = args(group) {
        return vec![args];
    }
    #[cfg(target_os = "macos")]
    {
        let mut pids = [0i32; 64];
        let n = unsafe { libc::proc_listpgrppids(group, pids.as_mut_ptr().cast(), size_of_val(&pids) as i32) };
        let n = usize::try_from(n).unwrap_or(0).min(pids.len());
        pids[..n].iter().filter(|p| **p > 0).filter_map(|p| args(*p)).collect()
    }
    #[cfg(target_os = "linux")]
    {
        let pids = std::fs::read_dir("/proc").into_iter().flatten().flatten();
        let pids = pids.filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok());
        pids.filter(|p| linux_group(*p) == Some(group)).filter_map(args).collect()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    vec![]
}

/// The process group in `/proc/<pid>/stat`: `pid (name) state ppid pgrp …`,
/// where the name can contain anything.
#[cfg(target_os = "linux")]
fn linux_group(pid: i32) -> Option<i32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(')')?.1.split_whitespace().nth(2)?.parse().ok()
}

/// Shells, when they wait for commands themselves.
const SHELLS: [&str; 9] = ["zsh", "bash", "sh", "fish", "dash", "ksh", "tcsh", "nu", "pwsh"];
/// Interpreters: without a script they're a prompt too.
const REPLS: [&str; 6] = ["python", "python3", "Python", "node", "irb", "sqlite3"];
/// Programs people type into themselves in a tab, next to its agent.
const OTHERS: [&str; 21] = [
    "ssh",
    "mosh",
    "mosh-client",
    "tmux",
    "screen",
    "sudo",
    "su",
    "vim",
    "nvim",
    "vi",
    "view",
    "nano",
    "pico",
    "emacs",
    "hx",
    "less",
    "micro",
    "psql",
    "lazygit",
    "tig",
    "fzf",
];

/// Whether a command line is a shell's prompt or one of [`OTHERS`]. A shell
/// with a script or `-c` runs something (an agent's wrapper, say).
pub fn is_shell_or_editor(args: &[String]) -> bool {
    let Some((program, rest)) = args.split_first() else { return false };
    // `-zsh`: a login shell's name.
    let name = program.rsplit('/').next().unwrap_or(program).trim_start_matches('-');
    let runs = |a: &String| !a.starts_with('-') || (!a.starts_with("--") && a.contains('c'));
    OTHERS.contains(&name)
        || (REPLS.contains(&name) && rest.iter().all(|a| a.is_empty()))
        || (SHELLS.contains(&name) && !rest.iter().filter(|a| !a.is_empty()).any(runs))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_args(s: &str) -> Vec<String> {
        s.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn tells_prompts_and_editors_from_whatever_runs_an_agent() {
        for yes in [
            "-zsh",
            "/bin/zsh -l",
            "bash",
            "fish -i",
            "ssh claude",
            "vim claude",
            "/usr/bin/nano x",
            "sudo -s",
            "python3",
        ] {
            assert!(is_shell_or_editor(&to_args(yes)), "{yes}");
        }
        for no in [
            "claude",
            "node --no-warnings --enable-source-maps /x/my-claude",
            "node /x/@openai/codex/bin/codex.js",
            "npm exec @anthropic-ai/claude-code",
            "/bin/sh /Users/x/bin/.claude-work",
            "zsh -ic claude",
            "bash -lc claude",
        ] {
            assert!(!is_shell_or_editor(&to_args(no)), "{no}");
        }
        assert!(!is_shell_or_editor(&[]));
    }

    #[cfg(unix)]
    #[test]
    fn reads_a_processs_arguments() {
        let mut child = std::process::Command::new("/bin/sleep").arg("20").spawn().unwrap();
        let pid = child.id() as i32;
        // Right after the start it may not have its arguments yet.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while args(pid).is_none_or(|a| a.len() < 2) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(args(pid).unwrap()[..2], ["/bin/sleep", "20"]);
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(args(-5), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn parses_arguments_and_environment() {
        let mut raw = 2i32.to_ne_bytes().to_vec();
        raw.extend(b"/bin/x\0\0\0\0x\0\0A=1\0B=2\0\0junk\0");
        // An empty argument is one too.
        assert_eq!(parse(&raw), Some((vec!["x".into(), "".into()], vec!["A=1".into(), "B=2".into()])));
        // Renamed: the rest of its arguments is NULs.
        let mut renamed = 3i32.to_ne_bytes().to_vec();
        renamed.extend(b"/bin/x\0\0npm run dev\0\0\0\0\0\0\0\0A=1\0\0");
        let (args, env) = parse(&renamed).unwrap();
        assert_eq!((args[0].as_str(), env), ("npm run dev", vec!["A=1".to_string()]));
        assert_eq!(parse(&raw[..3]), None);
        assert_eq!(parse(&raw[..8]), None);
    }
}
