//! What other processes run: their arguments and environment (macOS, Linux).

/// The arguments of process `pid`, if this user may see them.
pub fn args(pid: i32) -> Option<Vec<String>> {
    #[cfg(target_os = "macos")]
    return Some(args_and_env(pid)?.0);
    #[cfg(target_os = "linux")]
    return Some(strings(&std::fs::read(format!("/proc/{pid}/cmdline")).ok()?).collect());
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

/// Whether a command line runs one of `programs`: as itself, or as a script
/// given to its interpreter (`node /opt/homebrew/bin/codex`).
pub fn runs(args: &[String], programs: &[String]) -> bool {
    // A program that renamed itself has its whole title in the first argument.
    let title = args.first().and_then(|a| a.split_whitespace().next());
    let names = args.iter().take(3).map(String::as_str).filter(|a| !a.starts_with("--")).chain(title);
    // `-zsh`: a login shell's name.
    let base = |a: &str| a.rsplit('/').next().unwrap_or(a).trim_start_matches(['-', '.']).to_owned();
    names.map(base).any(|name| programs.contains(&name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_args(s: &str) -> Vec<String> {
        s.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn recognises_a_program_however_its_started() {
        let claude = ["claude".to_string(), "my-claude".to_string()];
        for yes in [
            "claude",
            "/opt/homebrew/bin/claude --resume x",
            "node /opt/homebrew/bin/claude --resume",
            "node --no-warnings /x/claude",
            "/bin/sh /Users/x/bin/my-claude",
        ] {
            assert!(runs(&to_args(yes), &claude), "{yes}");
        }
        assert!(runs(&["claude resume".to_string(), String::new()], &claude));
        for no in ["-zsh -l", "bash", "ssh host", "vim CLAUDE.md", "node server.js", "grep -r x claude.txt"] {
            assert!(!runs(&to_args(no), &claude), "{no}");
        }
        assert!(!runs(&[], &claude));
    }

    #[cfg(unix)]
    #[test]
    fn reads_a_processs_arguments() {
        let mut child = std::process::Command::new("/bin/sleep").arg("20").spawn().unwrap();
        assert_eq!(args(child.id() as i32).unwrap()[..2], ["/bin/sleep", "20"]);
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
