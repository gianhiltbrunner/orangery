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
        let pair = native_pty_system().openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })?;

        let (program, args) = argv.split_first().ok_or_else(|| anyhow::anyhow!("empty argv"))?;
        let mut cmd = CommandBuilder::new(program);
        cmd.args(args);
        cmd.cwd(cwd);
        for var in INHERITED_SESSION_VARS {
            cmd.env_remove(var);
        }
        for (k, v) in env {
            cmd.env(k, v);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "pitwall");
        // Apps launched from Finder get no locale, which breaks Unicode in TUIs.
        if std::env::var_os("LANG").is_none() {
            cmd.env("LANG", "en_US.UTF-8");
        }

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
}
