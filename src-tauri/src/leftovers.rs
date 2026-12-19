//! macOS: programs started in a tab that outlive it. Closing a tab ends its
//! process group; a program that detached itself (a dev server an agent left
//! behind) keeps running, and the Dock shows Orangery as "Running in
//! Background" until it ends. Quitting offers to stop those.
//!
//! They're found by a variable every tab's programs inherit. macOS hides the
//! environment of its own programs (`/bin/sleep`), so those go unnoticed.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use tauri::Manager;

use crate::state::{AppState, end_all};

/// Which Orangery (its pid) a tab belongs to: another one running at the same
/// time, or one started in a tab, has its own.
pub const APP_VAR: &str = "ORANGERY_APP_PID";
/// How long programs get to end by themselves once their tabs have.
const GRACE: Duration = Duration::from_millis(1500);
/// How many the question names.
const SHOWN: usize = 5;

/// A program started in a tab. `started` tells a reused pid apart.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Leftover {
    pub pid: i32,
    started: (u64, u64),
    pub command: String,
}

/// Quits, every window having agreed: ends the tabs and asks about what's
/// still there. The windows go first, so nothing new starts meanwhile.
pub fn quit(app: tauri::AppHandle) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static QUITTING: AtomicBool = AtomicBool::new(false);
    if QUITTING.swap(true, Ordering::SeqCst) {
        return; // already asking
    }
    std::thread::spawn(move || {
        let id = std::process::id();
        if !running(id).is_empty() {
            for w in app.webview_windows().values() {
                let _ = w.hide();
            }
            end_all(&app.state::<AppState>());
            let left = wait_until_gone(id, GRACE);
            if !left.is_empty() && ask(&app, &left) {
                stop(id, &left);
            }
        }
        app.exit(0);
    });
}

/// True to stop them. The app's own alert, not the dialog plugin's: that one
/// is the system's, which the app's windows and other users' sessions can hide.
fn ask(app: &tauri::AppHandle, left: &[Leftover]) -> bool {
    let (answer, answered) = std::sync::mpsc::channel();
    let text = question(left);
    let asked = app.run_on_main_thread(move || {
        let _ = answer.send(alert(&text));
    });
    asked.is_ok() && answered.recv().unwrap_or(false)
}

/// Blocks the app until it's answered. Return, the first button, leaves them running.
fn alert(text: &str) -> bool {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSAlert, NSAlertSecondButtonReturn, NSApplication};
    use objc2_foundation::NSString;

    let Some(mtm) = MainThreadMarker::new() else { return false };
    NSApplication::sharedApplication(mtm).activate();
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str("Programs from your tabs are still running"));
    alert.setInformativeText(&NSString::from_str(text));
    alert.addButtonWithTitle(&NSString::from_str("Leave Running"));
    alert.addButtonWithTitle(&NSString::from_str("Stop Them"));
    alert.runModal() == NSAlertSecondButtonReturn
}

fn question(left: &[Leftover]) -> String {
    let mut lines: Vec<String> = left.iter().take(SHOWN).map(|l| format!("{} (pid {})", l.command, l.pid)).collect();
    if left.len() > SHOWN {
        lines.push(format!("and {} more", left.len() - SHOWN));
    }
    format!("{}\n\nUntil they end, the Dock shows Orangery as running in the background.", lines.join("\n"))
}

fn wait_until_gone(id: u32, grace: Duration) -> Vec<Leftover> {
    let deadline = Instant::now() + grace;
    loop {
        let left = running(id);
        if left.is_empty() || Instant::now() >= deadline {
            return left;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Asks `left` to end (SIGTERM), except what has ended since: its pid may be another program's now.
fn stop(id: u32, left: &[Leftover]) {
    let now: HashSet<Leftover> = running(id).into_iter().collect();
    for l in left.iter().filter(|l| now.contains(l)) {
        unsafe { libc::kill(l.pid, libc::SIGTERM) };
    }
}

/// This user's programs that were started in a tab of the Orangery with pid
/// `id`. Not a sandbox provider's service, nor what that runs: it's meant to stay.
pub fn running(id: u32) -> Vec<Leftover> {
    let marker = format!("{APP_VAR}={id}");
    let uid = unsafe { libc::getuid() };
    pids()
        .into_iter()
        .filter_map(|pid| {
            let info = bsd_info(pid)?;
            if info.pbi_uid != uid || pid as u32 == id {
                return None;
            }
            let (args, env) = parse_args(&raw_args(pid)?)?;
            if !env.contains(&marker) || in_service(pid) {
                return None;
            }
            Some(Leftover { pid, started: (info.pbi_start_tvsec, info.pbi_start_tvusec), command: shown(&args) })
        })
        .collect()
}

/// Whether `pid` or one of its ancestors is a sandbox provider's service.
fn in_service(mut pid: i32) -> bool {
    // Bounded: processes come and go while this looks.
    for _ in 0..32 {
        if pid <= 1 {
            return false;
        }
        if raw_args(pid).and_then(|r| parse_args(&r)).is_some_and(|(args, _)| crate::sandbox::is_service(&args)) {
            return true;
        }
        let Some(info) = bsd_info(pid) else { return false };
        pid = info.pbi_ppid as i32;
    }
    false
}

/// One short line for the dialog, whatever the program calls itself; of a path
/// only its last part, so `node /long/path/vite --port 1` shows what it is.
fn shown(args: &[String]) -> String {
    let words: Vec<&str> = args
        .iter()
        .filter(|a| !a.is_empty())
        .map(|a| if a.starts_with('/') { a.rsplit('/').next().unwrap_or(a) } else { a })
        .collect();
    let clean: String = words.join(" ").chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let clean = clean.trim();
    if clean.chars().count() <= 80 { clean.to_owned() } else { clean.chars().take(79).chain(['…']).collect() }
}

fn pids() -> Vec<i32> {
    unsafe {
        let n = libc::proc_listallpids(std::ptr::null_mut(), 0).max(0) as usize;
        // Room for some that start in between.
        let mut pids = vec![0i32; n + 64];
        let n = libc::proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * size_of::<i32>()) as i32).max(0);
        pids.truncate(n as usize);
        pids.retain(|p| *p > 0);
        pids
    }
}

fn bsd_info(pid: i32) -> Option<libc::proc_bsdinfo> {
    let size = size_of::<libc::proc_bsdinfo>() as i32;
    unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let n = libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size);
        (n == size).then_some(info)
    }
}

/// `KERN_PROCARGS2`: argc, the executable's path, the arguments, then the environment.
fn raw_args(pid: i32) -> Option<Vec<u8>> {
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
        Some(buf)
    }
}

fn parse_args(raw: &[u8]) -> Option<(Vec<String>, Vec<String>)> {
    let (argc, rest) = raw.split_at_checked(4)?;
    let argc = usize::try_from(i32::from_ne_bytes(argc.try_into().ok()?)).ok()?;
    // The path is padded with NULs.
    let path_end = rest.iter().position(|b| *b == 0)?;
    let args_at = path_end + rest[path_end..].iter().position(|b| *b != 0)?;
    let mut strings = rest[args_at..].split(|b| *b == 0).map(|s| String::from_utf8_lossy(s).into_owned());
    let args = strings.by_ref().take(argc).collect();
    // A program that renamed itself (Node's process.title) leaves NULs in between.
    Some((args, strings.skip_while(|s| s.is_empty()).take_while(|s| !s.is_empty()).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};

    /// This test binary, sleeping, detached from any terminal: unlike
    /// `/bin/sleep`, macOS lets its environment be read.
    fn detached(id: u32) -> Child {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["leftovers::tests::sleeper", "--exact", "--ignored"]).env(APP_VAR, id.to_string());
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        unsafe {
            cmd.pre_exec(|| if libc::setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) });
        }
        cmd.spawn().unwrap()
    }

    /// Not a test: what [`detached`] runs.
    #[test]
    #[ignore]
    fn sleeper() {
        if std::env::var_os(APP_VAR).is_some() {
            std::thread::sleep(Duration::from_secs(20));
        }
    }

    #[test]
    fn finds_and_stops_only_this_apps_programs() {
        // Ids no real pid has.
        let (ours, others) = (4_000_000_001, 4_000_000_002);
        let (mut a, mut b) = (detached(ours), detached(others));
        let deadline = Instant::now() + Duration::from_secs(5);
        while (running(ours).is_empty() || running(others).is_empty()) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let found = running(ours);
        assert_eq!(found.iter().map(|l| l.pid).collect::<Vec<_>>(), [a.id() as i32]);
        assert!(found[0].command.contains("leftovers::tests::sleeper"));

        // A pid that was reused since isn't touched.
        let reused = Leftover { started: (1, 1), ..found[0].clone() };
        stop(ours, &[reused]);
        assert_eq!(wait_until_gone(ours, Duration::from_millis(200)), found);

        stop(ours, &found);
        a.wait().unwrap();
        assert!(wait_until_gone(ours, Duration::from_secs(5)).is_empty());
        assert_eq!(running(others).len(), 1);
        b.kill().unwrap();
        b.wait().unwrap();
    }

    #[test]
    fn reads_arguments_and_environment() {
        let mut raw = 2i32.to_ne_bytes().to_vec();
        raw.extend(b"/bin/x\0\0\0\0x\0\0A=1\0B=2\0\0junk\0");
        // An empty argument is one too.
        assert_eq!(parse_args(&raw), Some((vec!["x".into(), "".into()], vec!["A=1".into(), "B=2".into()])));
        // Renamed (Node's process.title): the rest of its arguments is NULs.
        let mut raw2 = 3i32.to_ne_bytes().to_vec();
        raw2.extend(b"/bin/x\0\0npm run dev\0\0\0\0\0\0\0\0A=1\0\0");
        let (args, env) = parse_args(&raw2).unwrap();
        assert_eq!((shown(&args).as_str(), env), ("npm run dev", vec!["A=1".to_string()]));
        assert_eq!(parse_args(&raw[..3]), None);
        assert_eq!(parse_args(&raw[..8]), None);
    }

    #[test]
    fn the_question_stays_short() {
        let shown = |args: &[&str]| shown(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
        assert_eq!(shown(&["node", "/a/b/.bin/vite", "--port", "5174"]), "node vite --port 5174");
        assert_eq!(shown(&["a\x1b[31m\nb"]), "a [31m b");
        assert_eq!(shown(&[&"é".repeat(200)]).chars().count(), 80);
        let l = Leftover { pid: 7, started: (0, 0), command: "npm".into() };
        assert!(question(&vec![l.clone(); 5]).starts_with("npm (pid 7)\n"));
        assert!(question(&vec![l; 8]).contains("and 3 more"));
    }
}
