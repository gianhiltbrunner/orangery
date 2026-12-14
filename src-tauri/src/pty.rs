//! PTY sessions: spawn a login shell, stream its output to the UI in batches,
//! forward keystrokes and resizes, and kill everything on exit.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};

/// Flush at least this often while output is pending.
pub const FLUSH_INTERVAL: Duration = Duration::from_millis(4);
/// Flush immediately once this much output is buffered.
pub const FLUSH_BYTES: usize = 64 * 1024;

/// Coalesces PTY reads into larger chunks so the UI gets one message per
/// ~4 ms or per 64 KB instead of one per read.
pub struct Batcher {
    buf: Vec<u8>,
    max_bytes: usize,
    interval: Duration,
    first_at: Option<Instant>,
}

impl Batcher {
    pub fn new(max_bytes: usize, interval: Duration) -> Self {
        Self { buf: Vec::with_capacity(max_bytes), max_bytes, interval, first_at: None }
    }

    /// Adds data; returns a batch if the size threshold is reached.
    pub fn push(&mut self, data: &[u8], now: Instant) -> Option<Vec<u8>> {
        if data.is_empty() {
            return None;
        }
        self.first_at.get_or_insert(now);
        self.buf.extend_from_slice(data);
        (self.buf.len() >= self.max_bytes).then(|| self.take()).flatten()
    }

    /// When the pending batch must be flushed, if anything is pending.
    pub fn deadline(&self) -> Option<Instant> {
        self.first_at.map(|t| t + self.interval)
    }

    /// Takes the pending batch, if any.
    pub fn take(&mut self) -> Option<Vec<u8>> {
        self.first_at = None;
        if self.buf.is_empty() {
            None
        } else {
            Some(std::mem::replace(&mut self.buf, Vec::with_capacity(self.max_bytes)))
        }
    }
}

/// Reads chunks from `rx` and calls `emit` with batches until the sender hangs up.
///
/// Output after a quiet spell (nothing sent for a whole interval, e.g. the
/// echo of a keystroke) goes out at once instead of waiting out the interval;
/// only what follows it closely is batched.
pub fn run_batcher(rx: mpsc::Receiver<Vec<u8>>, mut batcher: Batcher, mut emit: impl FnMut(Vec<u8>)) {
    let mut last_emit: Option<Instant> = None;
    loop {
        let msg = match batcher.deadline() {
            Some(d) => rx.recv_timeout(d.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let out = match msg {
            Ok(chunk) => {
                let now = Instant::now();
                let quiet = batcher.deadline().is_none()
                    && last_emit.is_none_or(|t| now.duration_since(t) >= batcher.interval);
                if quiet && !chunk.is_empty() { Some(chunk) } else { batcher.push(&chunk, now) }
            }
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                if let Some(out) = batcher.take() {
                    emit(out);
                }
                return;
            }
        };
        let out = out.or_else(|| batcher.deadline().is_some_and(|d| Instant::now() >= d).then(|| batcher.take()).flatten());
        if let Some(out) = out {
            last_emit = Some(Instant::now());
            emit(out);
        }
    }
}

/// Set by a running Claude Code for its own children. If the app was launched
/// from inside a Claude session they would leak into ours and make `claude`
/// think it is a sub-session. User config like `CLAUDE_CODE_USE_BEDROCK` stays.
const INHERITED_SESSION_VARS: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_PID",
    "CLAUDE_EFFORT",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
];

/// The user's shell as an argv, started as a login shell so `claude` is on PATH.
pub fn default_shell() -> Vec<String> {
    #[cfg(windows)]
    {
        vec!["powershell.exe".into(), "-NoLogo".into()]
    }
    #[cfg(not(windows))]
    {
        let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".into());
        vec![shell, "-l".into()]
    }
}

/// The command for `argv` in `cwd`: inherited Claude session vars removed,
/// then `env`, then the terminal's own variables.
fn build_command(argv: &[String], cwd: &Path, env: &[(String, String)]) -> anyhow::Result<CommandBuilder> {
    let (program, args) = argv.split_first().ok_or_else(|| anyhow::anyhow!("empty argv"))?;
    let mut cmd = CommandBuilder::new(program);
    cmd.args(args);
    cmd.cwd(cwd);
    strip_inherited_session_vars(&mut cmd);
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd.env("TERM_PROGRAM", "orangery");
    // Apps launched from Finder get no locale, which breaks Unicode in TUIs.
    if std::env::var_os("LANG").is_none() {
        cmd.env("LANG", "en_US.UTF-8");
    }
    Ok(cmd)
}

fn strip_inherited_session_vars(cmd: &mut CommandBuilder) {
    for var in INHERITED_SESSION_VARS {
        cmd.env_remove(var);
    }
}

struct Session {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
}

#[derive(Default)]
pub struct PtyManager {
    next_id: AtomicU32,
    sessions: Mutex<HashMap<u32, Session>>,
}

impl PtyManager {
    /// Spawns `argv` in a new PTY. `on_data` receives output batches; `on_exit`
    /// runs once the output stream ends.
    pub fn spawn(
        &self,
        argv: &[String],
        cwd: &Path,
        env: &[(String, String)],
        cols: u16,
        rows: u16,
        on_data: impl FnMut(Vec<u8>) + Send + 'static,
        on_exit: impl FnOnce() + Send + 'static,
    ) -> anyhow::Result<u32> {
        let cmd = build_command(argv, cwd, env)?;
        let pair = native_pty_system().openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })?;
        let child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;

        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        thread::Builder::new().name("pty-read".into()).spawn(move || {
            let mut buf = vec![0u8; 16 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        })?;
        thread::Builder::new().name("pty-flush".into()).spawn(move || {
            run_batcher(rx, Batcher::new(FLUSH_BYTES, FLUSH_INTERVAL), on_data);
            on_exit();
        })?;

        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        self.sessions.lock().unwrap().insert(id, Session { master: pair.master, writer, child });
        Ok(id)
    }

    pub fn write(&self, id: u32, data: &[u8]) -> anyhow::Result<()> {
        let mut sessions = self.sessions.lock().unwrap();
        let s = sessions.get_mut(&id).ok_or_else(|| anyhow::anyhow!("no pty {id}"))?;
        s.writer.write_all(data)?;
        s.writer.flush()?;
        Ok(())
    }

    pub fn resize(&self, id: u32, cols: u16, rows: u16) -> anyhow::Result<()> {
        let sessions = self.sessions.lock().unwrap();
        let s = sessions.get(&id).ok_or_else(|| anyhow::anyhow!("no pty {id}"))?;
        s.master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })?;
        Ok(())
    }

    pub fn kill(&self, id: u32) {
        if let Some(s) = self.sessions.lock().unwrap().remove(&id) {
            kill_session(s);
        }
    }

    pub fn kill_all(&self) {
        for (_, s) in self.sessions.lock().unwrap().drain() {
            kill_session(s);
        }
    }
}

fn kill_session(mut s: Session) {
    // Hang up the whole process group first so children like `claude` exit too.
    #[cfg(unix)]
    if let Some(pid) = s.child.process_id() {
        unsafe {
            libc::killpg(pid as libc::pid_t, libc::SIGHUP);
        }
    }
    let _ = s.child.kill();
    drop(s.writer);
    drop(s.master);
    // Reap in the background so we never block the UI thread.
    thread::spawn(move || {
        let _ = s.child.wait();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batches_small_reads_until_deadline() {
        let mut b = Batcher::new(1024, Duration::from_millis(4));
        let t0 = Instant::now();
        assert!(b.deadline().is_none());
        assert_eq!(b.push(b"ab", t0), None);
        assert_eq!(b.push(b"cd", t0 + Duration::from_millis(1)), None);
        assert_eq!(b.deadline(), Some(t0 + Duration::from_millis(4)));
        assert_eq!(b.take().as_deref(), Some(&b"abcd"[..]));
        assert!(b.deadline().is_none());
        assert_eq!(b.take(), None);
    }

    #[test]
    fn flushes_on_size_threshold() {
        let mut b = Batcher::new(4, Duration::from_secs(1));
        let now = Instant::now();
        assert_eq!(b.push(b"abc", now), None);
        assert_eq!(b.push(b"de", now).as_deref(), Some(&b"abcde"[..]));
        assert!(b.deadline().is_none());
    }

    #[test]
    fn ignores_empty_pushes() {
        let mut b = Batcher::new(4, Duration::from_secs(1));
        assert_eq!(b.push(b"", Instant::now()), None);
        assert!(b.deadline().is_none());
    }

    #[test]
    fn run_batcher_coalesces_and_drains_on_hangup() {
        let (tx, rx) = mpsc::channel();
        for _ in 0..1000 {
            tx.send(vec![b'x'; 10]).unwrap();
        }
        drop(tx);
        let mut batches = Vec::new();
        run_batcher(rx, Batcher::new(FLUSH_BYTES, FLUSH_INTERVAL), |b| batches.push(b));
        assert_eq!(batches.iter().map(Vec::len).sum::<usize>(), 10_000);
        assert!(batches.len() < 10, "expected coalescing, got {} batches", batches.len());
    }

    #[test]
    fn run_batcher_sends_output_after_a_quiet_spell_at_once() {
        let (tx, rx) = mpsc::channel();
        let (out_tx, out_rx) = mpsc::channel();
        let interval = Duration::from_millis(200);
        let worker = std::thread::spawn(move || {
            run_batcher(rx, Batcher::new(FLUSH_BYTES, interval), |b| out_tx.send((Instant::now(), b)).unwrap())
        });
        // A keystroke echo after silence isn't held for the interval.
        let sent = Instant::now();
        tx.send(b"a".to_vec()).unwrap();
        let (at, batch) = out_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(batch, b"a");
        assert!(at - sent < interval / 2, "echo waited {:?}", at - sent);
        // Output right behind it is batched as before.
        tx.send(b"b".to_vec()).unwrap();
        tx.send(b"c".to_vec()).unwrap();
        let (at, batch) = out_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(batch, b"bc");
        assert!(at - sent >= interval / 2);
        drop(tx);
        worker.join().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn spawns_and_streams_output() {
        let mgr = PtyManager::default();
        let (tx, rx) = mpsc::channel();
        let out = std::sync::Arc::new(Mutex::new(Vec::new()));
        let sink = out.clone();
        mgr.spawn(
            // The short sleep avoids racing the reader against an instant exit under load.
            &["/bin/sh".into(), "-c".into(), "printf hello-pty:${CLAUDECODE:-unset}; sleep 0.2".into()],
            Path::new("/"),
            &[],
            80,
            24,
            move |b| sink.lock().unwrap().extend(b),
            move || tx.send(()).unwrap(),
        )
        .unwrap();
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // CLAUDECODE is stripped even when the test itself runs under Claude Code.
        assert!(String::from_utf8_lossy(&out.lock().unwrap()).contains("hello-pty:unset"));
    }

    /// Generous: CI machines can be slow, and passing tests never wait this long.
    const WAIT: Duration = Duration::from_secs(10);

    /// Runs `run_batcher` on a thread; batches come out of the returned receiver.
    fn spawn_batcher(max_bytes: usize, interval: Duration) -> (mpsc::Sender<Vec<u8>>, mpsc::Receiver<Vec<u8>>) {
        let (in_tx, in_rx) = mpsc::channel();
        let (out_tx, out_rx) = mpsc::channel();
        thread::spawn(move || {
            run_batcher(in_rx, Batcher::new(max_bytes, interval), move |b| {
                let _ = out_tx.send(b);
            })
        });
        (in_tx, out_rx)
    }

    #[test]
    fn run_batcher_flushes_at_the_deadline_while_the_sender_lives() {
        let (tx, out) = spawn_batcher(1024, Duration::from_millis(20));
        // The first output after a quiet spell goes out at once...
        tx.send(b"ab".to_vec()).unwrap();
        assert_eq!(out.recv_timeout(WAIT).unwrap(), b"ab");
        // ...what follows right behind it waits for the deadline.
        tx.send(b"cd".to_vec()).unwrap();
        tx.send(b"ef".to_vec()).unwrap();
        assert_eq!(out.recv_timeout(WAIT).unwrap(), b"cdef");
        // Nothing pending: no empty batches while idle.
        assert!(out.recv_timeout(Duration::from_millis(100)).is_err());
        tx.send(b"e".to_vec()).unwrap();
        assert_eq!(out.recv_timeout(WAIT).unwrap(), b"e");
        drop(tx);
        assert!(out.recv_timeout(WAIT).is_err(), "hangup with nothing pending emits nothing");
    }

    #[test]
    fn run_batcher_flushes_on_size_without_waiting_for_the_deadline() {
        // An interval far longer than the test: only the size can trigger a flush.
        let (tx, out) = spawn_batcher(4, Duration::from_secs(3600));
        // The first chunk goes out at once (nothing was sent before it).
        tx.send(b"x".to_vec()).unwrap();
        assert_eq!(out.recv_timeout(WAIT).unwrap(), b"x");
        tx.send(b"abc".to_vec()).unwrap();
        tx.send(b"de".to_vec()).unwrap();
        assert_eq!(out.recv_timeout(WAIT).unwrap(), b"abcde");
        tx.send(b"f".to_vec()).unwrap();
        assert!(out.recv_timeout(Duration::from_millis(100)).is_err(), "below the size: held back");
        drop(tx);
        assert_eq!(out.recv_timeout(WAIT).unwrap(), b"f", "drained on hangup");
    }

    #[test]
    fn run_batcher_with_nothing_sent_returns_on_hangup() {
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        drop(tx);
        let mut emitted = 0;
        run_batcher(rx, Batcher::new(16, Duration::from_millis(4)), |_| emitted += 1);
        assert_eq!(emitted, 0);
    }

    #[test]
    fn strips_inherited_claude_session_vars_but_keeps_user_config() {
        let mut cmd = CommandBuilder::new("x");
        for var in INHERITED_SESSION_VARS {
            cmd.env(var, "1");
        }
        cmd.env("CLAUDE_CODE_USE_BEDROCK", "1");
        strip_inherited_session_vars(&mut cmd);
        for var in INHERITED_SESSION_VARS {
            assert!(cmd.get_env(var).is_none(), "{var}");
        }
        assert_eq!(cmd.get_env("CLAUDE_CODE_USE_BEDROCK").unwrap(), "1");
    }

    #[test]
    fn builds_commands_with_session_env_and_terminal_vars() {
        let env = [("ORANGERY_MCP_TOKEN".to_string(), "t".to_string()), ("TERM".to_string(), "dumb".to_string())];
        let cmd = build_command(&["prog".into(), "-a".into(), "b c".into()], Path::new("/tmp"), &env).unwrap();
        assert_eq!(cmd.get_argv(), &["prog", "-a", "b c"]);
        assert_eq!(cmd.get_cwd().unwrap(), "/tmp");
        assert_eq!(cmd.get_env("ORANGERY_MCP_TOKEN").unwrap(), "t");
        // The terminal's own variables win over the session env.
        assert_eq!(cmd.get_env("TERM").unwrap(), "xterm-256color");
        assert_eq!(cmd.get_env("COLORTERM").unwrap(), "truecolor");
        assert_eq!(cmd.get_env("TERM_PROGRAM").unwrap(), "orangery");
        assert!(cmd.get_env("LANG").is_some());
        assert!(build_command(&[], Path::new("/"), &[]).is_err());
    }

    #[test]
    fn operations_on_unknown_ids_fail_or_do_nothing() {
        let mgr = PtyManager::default();
        assert!(mgr.write(42, b"x").unwrap_err().to_string().contains("no pty 42"));
        assert!(mgr.resize(42, 80, 24).is_err());
        mgr.kill(42);
        mgr.kill_all();
    }

    #[test]
    fn empty_argv_is_an_error() {
        let mgr = PtyManager::default();
        assert!(mgr.spawn(&[], Path::new("/"), &[], 80, 24, |_| {}, || {}).is_err());
    }

    /// A PTY whose output goes to a channel and whose exit is counted.
    #[cfg(unix)]
    struct Probe {
        id: u32,
        out: mpsc::Receiver<Vec<u8>>,
        exited: mpsc::Receiver<()>,
        exits: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        seen: Vec<u8>,
    }

    #[cfg(unix)]
    impl Probe {
        fn spawn(mgr: &PtyManager, script: &str, env: &[(String, String)]) -> Self {
            let (out_tx, out) = mpsc::channel();
            let (exit_tx, exited) = mpsc::channel();
            let exits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let counter = exits.clone();
            let argv = ["/bin/sh".to_string(), "-c".into(), script.into()];
            let id = mgr
                .spawn(
                    &argv,
                    Path::new("/"),
                    env,
                    80,
                    24,
                    move |b| {
                        let _ = out_tx.send(b);
                    },
                    move || {
                        counter.fetch_add(1, Ordering::SeqCst);
                        let _ = exit_tx.send(());
                    },
                )
                .unwrap();
            Self { id, out, exited, exits, seen: Vec::new() }
        }

        /// Waits until the output so far contains `needle`.
        fn expect(&mut self, needle: &str) {
            let deadline = Instant::now() + WAIT;
            while !String::from_utf8_lossy(&self.seen).contains(needle) {
                let left = deadline.saturating_duration_since(Instant::now());
                match self.out.recv_timeout(left) {
                    Ok(b) => self.seen.extend(b),
                    Err(_) => panic!("no {needle:?} in {:?}", String::from_utf8_lossy(&self.seen)),
                }
            }
        }

        fn expect_exit(&self) {
            self.exited.recv_timeout(WAIT).expect("exit callback");
            assert_eq!(self.exits.load(Ordering::SeqCst), 1);
        }
    }

    #[cfg(unix)]
    #[test]
    fn writes_reach_the_child_and_exit_is_reported_once() {
        let mgr = PtyManager::default();
        let mut p = Probe::spawn(&mgr, "read line; echo \"got:$line\"; sleep 0.2", &[]);
        mgr.write(p.id, b"abc\n").unwrap();
        p.expect("got:abc");
        p.expect_exit();
        assert!(p.exited.recv_timeout(Duration::from_millis(100)).is_err(), "exit reported once");
    }

    #[cfg(unix)]
    #[test]
    fn resize_reaches_the_child() {
        let mgr = PtyManager::default();
        let mut p = Probe::spawn(&mgr, "stty size; read l; stty size; sleep 0.2", &[]);
        p.expect("24 80");
        mgr.resize(p.id, 100, 40).unwrap();
        mgr.write(p.id, b"\n").unwrap();
        p.expect("40 100");
        p.expect_exit();
    }

    #[cfg(unix)]
    #[test]
    fn session_env_reaches_the_child() {
        let mgr = PtyManager::default();
        let env = [("ORANGERY_TEST_VAR".to_string(), "v 1".to_string())];
        let mut p = Probe::spawn(&mgr, "printf \"[$ORANGERY_TEST_VAR|$TERM|$TERM_PROGRAM]\"; sleep 0.2", &env);
        p.expect("[v 1|xterm-256color|orangery]");
        p.expect_exit();
    }

    #[cfg(unix)]
    #[test]
    fn kill_ends_the_child_and_forgets_the_session() {
        let mgr = PtyManager::default();
        let mut p = Probe::spawn(&mgr, "echo ready; exec sleep 60", &[]);
        p.expect("ready");
        mgr.kill(p.id);
        p.expect_exit();
        assert!(mgr.write(p.id, b"x").is_err());
        assert!(mgr.resize(p.id, 80, 24).is_err());
        mgr.kill(p.id);
    }

    #[cfg(unix)]
    #[test]
    fn kill_hangs_up_the_whole_process_group() {
        let mgr = PtyManager::default();
        // The background `sleep` must get the group's SIGHUP too; otherwise it
        // would hold the PTY open and the exit would never be reported.
        let mut p = Probe::spawn(&mgr, "sleep 60 & echo ready; wait", &[]);
        p.expect("ready");
        mgr.kill(p.id);
        p.expect_exit();
    }

    #[cfg(unix)]
    #[test]
    fn kill_all_ends_every_session() {
        let mgr = PtyManager::default();
        let mut a = Probe::spawn(&mgr, "echo ready; exec sleep 60", &[]);
        let mut b = Probe::spawn(&mgr, "echo ready; exec sleep 60", &[]);
        assert_ne!(a.id, b.id);
        a.expect("ready");
        b.expect("ready");
        mgr.kill_all();
        a.expect_exit();
        b.expect_exit();
        assert!(mgr.write(a.id, b"x").is_err() && mgr.write(b.id, b"x").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn missing_program_is_an_error() {
        let mgr = PtyManager::default();
        let argv = ["/nonexistent/orangery-test-binary".to_string()];
        assert!(mgr.spawn(&argv, Path::new("/"), &[], 80, 24, |_| {}, || {}).is_err());
    }
}
