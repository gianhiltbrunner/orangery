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

use crate::procs;
use crate::state::{AppState, end_all};

/// Which Orangery (its pid) a tab belongs to: another one running at the same
/// time, or one started in a tab, has its own.
pub const APP_VAR: &str = "ORANGERY_APP_PID";
/// How long programs get to end by themselves once their tabs have.
const GRACE: Duration = Duration::from_millis(1500);
/// How long quitting waits for a closed tab's sandbox to start being removed.
const REMOVALS: Duration = Duration::from_secs(15);
/// How many the question names.
const SHOWN: usize = 5;

/// A program started in a tab. `started` tells a reused pid apart.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// Quits even if asking fails: the windows are hidden by then.
    struct Exit(tauri::AppHandle);
    impl Drop for Exit {
        fn drop(&mut self) {
            self.0.exit(0);
        }
    }
    std::thread::spawn(move || {
        let exit = Exit(app);
        let app = &exit.0;
        let id = std::process::id();
        crate::sandbox::wait_for_removals(REMOVALS);
        if !running(id).is_empty() {
            for w in app.webview_windows().values() {
                let _ = w.hide();
            }
            end_all(&app.state::<AppState>());
            let left = wait_until_gone(id, GRACE);
            if !left.is_empty() && ask(&left) {
                stop(id, &left);
            }
        }
    });
}

/// True to stop them. The app's own alert, not the dialog plugin's: that one
/// is the system's, which the app's windows and other users' sessions can hide.
fn ask(left: &[Leftover]) -> bool {
    let (answer, answered) = std::sync::mpsc::channel();
    let text = question(left);
    on_main_queue(move || {
        let _ = answer.send(alert(&text));
    });
    answered.recv().unwrap_or(false)
}

/// Runs `f` on the main thread, outside Tauri's event handling:
/// `run_on_main_thread` would hold its lock while the alert is open, and a
/// click on the Dock icon then waits for that lock forever.
fn on_main_queue(f: impl FnOnce() + Send + 'static) {
    use std::ffi::c_void;
    type Job = Box<dyn FnOnce() + Send>;
    #[repr(C)]
    struct Queue {
        _private: [u8; 0],
    }
    unsafe extern "C" {
        static _dispatch_main_q: Queue;
        fn dispatch_async_f(queue: *const Queue, context: *mut c_void, work: extern "C" fn(*mut c_void));
    }
    extern "C" fn run(job: *mut c_void) {
        // SAFETY: the box leaked below, and the queue runs it once.
        let job = unsafe { Box::from_raw(job.cast::<Job>()) };
        // A panic must not unwind into the queue.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
    }
    let job: *mut Job = Box::into_raw(Box::new(Box::new(f)));
    unsafe { dispatch_async_f(&raw const _dispatch_main_q, job.cast(), run) };
}

/// Blocks the app until it's answered. Return, the first button, leaves them running.
fn alert(text: &str) -> bool {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSAlert, NSAlertSecondButtonReturn, NSApplication};
    use objc2_foundation::NSString;

    let Some(mtm) = MainThreadMarker::new() else { return false };
    // `activate` needs macOS 14.
    #[allow(deprecated)]
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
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
    // Not by command: programs change their titles.
    let now: HashSet<_> = running(id).into_iter().map(|l| (l.pid, l.started)).collect();
    for l in left.iter().filter(|l| now.contains(&(l.pid, l.started))) {
        unsafe { libc::kill(l.pid, libc::SIGTERM) };
    }
}

/// This user's programs that were started in a tab of the Orangery with pid
/// `id`. Not what runs on its own (see `independent`).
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
            let (args, env) = procs::args_and_env(pid)?;
            if !env.contains(&marker) || independent(pid, id) {
                return None;
            }
            Some(Leftover { pid, started: (info.pbi_start_tvsec, info.pbi_start_tvusec), command: shown(&args) })
        })
        .collect()
}

/// Whether `pid` or one of its ancestors isn't Orangery's to stop: a sandbox
/// provider's service, or an app opened from a tab (`open -a …` passes the
/// environment on), which runs on its own and doesn't keep the Dock icon.
fn independent(mut pid: i32, app: u32) -> bool {
    // Bounded: processes come and go while this looks.
    for _ in 0..32 {
        if pid <= 1 || pid as u32 == app {
            return false;
        }
        let Some(parent) = bsd_info(pid).map(|i| i.pbi_ppid as i32) else { return false };
        if procs::args(pid).is_some_and(|a| crate::sandbox::is_service(&a) || (parent == 1 && is_app(&a))) {
            return true;
        }
        pid = parent;
    }
    false
}

/// Whether a command line is a program in an app's bundle (the app itself, or
/// a helper it detached). Python's framework runs scripts through one of its own.
fn is_app(args: &[String]) -> bool {
    args.first().is_some_and(|p| p.contains(".app/Contents/") && !p.contains("/Python.app/"))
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

        // Apps opened from a tab run on their own.
        assert!(is_app(&["/Applications/Spotify.app/Contents/MacOS/Spotify".into()]));
        let helper = "/Applications/Code.app/Contents/Frameworks/E.framework/Helpers/chrome_crashpad_handler";
        assert!(is_app(&[helper.into()]));
        let python =
            "/opt/homebrew/Frameworks/Python.framework/Versions/3.13/Resources/Python.app/Contents/MacOS/Python";
        assert!(!is_app(&[python.into(), "-m".into(), "http.server".into()]));
        assert!(!is_app(&["node".into(), "/x/Y.app/Contents/MacOS/y.js".into()]));

        // A pid that was reused since isn't touched.
        let reused = Leftover { started: (1, 1), ..found[0].clone() };
        stop(ours, &[reused]);
        assert_eq!(wait_until_gone(ours, Duration::from_millis(200)), found);

        // A changed title doesn't matter.
        stop(ours, &[Leftover { command: "other".into(), ..found[0].clone() }]);
        a.wait().unwrap();
        assert!(wait_until_gone(ours, Duration::from_secs(5)).is_empty());
        assert_eq!(running(others).len(), 1);
        b.kill().unwrap();
        b.wait().unwrap();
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
