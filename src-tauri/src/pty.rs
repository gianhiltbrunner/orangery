//! PTY sessions: spawn a login shell, stream its output to the UI in batches,
//! forward keystrokes and resizes, and kill everything on exit.
//!
//! Nothing here blocks the caller: keystrokes go to a writer thread per
//! session, and output flows back through a reader and a flush thread. The
//! flush thread pauses once the UI is [`FLOW_HIGH`] bytes behind (see
//! [`PtyManager::ack`]), which in turn stops the reader, so a flood of output
//! ends up blocking the child in the kernel rather than piling up in memory.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

/// Flush at least this often while output is pending.
pub const FLUSH_INTERVAL: Duration = Duration::from_millis(8);
/// Flush immediately once this much output is buffered.
pub const FLUSH_BYTES: usize = 64 * 1024;
/// Output the UI may be behind on (sent, not yet acknowledged) before the
/// flush thread waits for it...
pub const FLOW_HIGH: usize = 2 * 1024 * 1024;
/// ...until it is back below this.
pub const FLOW_LOW: usize = 512 * 1024;
/// Reads (of up to 16 KB) queued between the reader and the flush thread.
/// Bounded, so a paused flush thread stops the reader too.
const READ_QUEUE: usize = 64;

/// Coalesces PTY reads into larger chunks so the UI gets one message per
/// ~8 ms or per 64 KB instead of one per read.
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
                let quiet =
                    batcher.deadline().is_none() && last_emit.is_none_or(|t| now.duration_since(t) >= batcher.interval);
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
        let out =
            out.or_else(|| batcher.deadline().is_some_and(|d| Instant::now() >= d).then(|| batcher.take()).flatten());
        if let Some(out) = out {
            last_emit = Some(Instant::now());
            emit(out);
        }
    }
}

/// Output sent to the UI but not yet acknowledged by it.
pub struct Flow {
    high: usize,
    low: usize,
    state: Mutex<FlowState>,
    changed: Condvar,
}

#[derive(Default)]
struct FlowState {
    unacked: usize,
    /// The session ended: nobody waits any more.
    closed: bool,
}

impl Flow {
    pub fn new(high: usize, low: usize) -> Self {
        Self { high, low, state: Mutex::default(), changed: Condvar::new() }
    }

    /// Counts `n` bytes as sent.
    pub fn sent(&self, n: usize) {
        self.state.lock().unwrap().unacked += n;
    }

    /// The UI has processed `n` bytes.
    pub fn ack(&self, n: usize) {
        let mut s = self.state.lock().unwrap();
        s.unacked = s.unacked.saturating_sub(n);
        if s.unacked < self.low {
            self.changed.notify_all();
        }
    }

    /// Wakes any waiter for good (kill or exit).
    pub fn close(&self) {
        self.state.lock().unwrap().closed = true;
        self.changed.notify_all();
    }

    /// Once more than `high` bytes are unacknowledged, blocks until fewer
    /// than `low` are (or the session is closed).
    pub fn wait(&self) {
        let mut s = self.state.lock().unwrap();
        if s.unacked > self.high {
            while s.unacked >= self.low && !s.closed {
                s = self.changed.wait(s).unwrap();
            }
        }
    }

    #[cfg(test)]
    pub fn unacked(&self) -> usize {
        self.state.lock().unwrap().unacked
    }
}

/// [`run_batcher`] with flow control: each batch counts against `flow`, and
/// the next one waits while the UI is too far behind.
pub fn run_flow_batcher(rx: mpsc::Receiver<Vec<u8>>, batcher: Batcher, flow: &Flow, mut emit: impl FnMut(Vec<u8>)) {
    run_batcher(rx, batcher, |b| {
        let n = b.len();
        emit(b);
        flow.sent(n);
        flow.wait();
    });
}

/// The user's shell as an argv, started as a login shell so agents are on PATH.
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

/// The command for `argv` in `cwd`: inherited agent session vars removed,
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
    // Finds what a tab's programs leave behind when quitting.
    #[cfg(target_os = "macos")]
    cmd.env(crate::leftovers::APP_VAR, std::process::id().to_string());
    // Apps launched from Finder get no locale, which breaks Unicode in TUIs.
    if std::env::var_os("LANG").is_none() {
        cmd.env("LANG", "en_US.UTF-8");
    }
    Ok(cmd)
}

fn strip_inherited_session_vars(cmd: &mut CommandBuilder) {
    for var in crate::agents::INHERITED_VARS {
        cmd.env_remove(var);
    }
}

struct Session {
    /// Shared so a resize needn't hold the sessions lock.
    master: Arc<Mutex<Box<dyn MasterPty + Send>>>,
    /// Keystrokes for the session's writer thread.
    input: mpsc::Sender<Vec<u8>>,
    child: Box<dyn Child + Send + Sync>,
    flow: Arc<Flow>,
}

type Sessions = Arc<Mutex<HashMap<u32, Session>>>;

#[derive(Default)]
pub struct PtyManager {
    next_id: AtomicU32,
    sessions: Sessions,
}

impl PtyManager {
    /// A fresh id for [`Self::spawn_with_id`], so callers can record what
    /// belongs to a session before its child can possibly exit.
    pub fn reserve_id(&self) -> u32 {
        self.next_id.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// [`Self::spawn_with_id`] with a new id.
    #[cfg(test)]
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
        let id = self.reserve_id();
        self.spawn_with_id(id, argv, cwd, env, cols, rows, on_data, on_exit)?;
        Ok(id)
    }

    /// Spawns `argv` in a new PTY as session `id` (from [`Self::reserve_id`]).
    /// `on_data` receives output batches (acknowledge them with [`Self::ack`]);
    /// `on_exit` runs once the output stream ends, after the session is gone
    /// from the manager and its child reaped. On error nothing runs.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_with_id(
        &self,
        id: u32,
        argv: &[String],
        cwd: &Path,
        env: &[(String, String)],
        cols: u16,
        rows: u16,
        on_data: impl FnMut(Vec<u8>) + Send + 'static,
        on_exit: impl FnOnce() + Send + 'static,
    ) -> anyhow::Result<()> {
        let cmd = build_command(argv, cwd, env)?;
        let pair = native_pty_system().openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })?;
        let mut reader = pair.master.try_clone_reader()?;
        let mut writer = pair.master.take_writer()?;
        let child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);

        let (input, keys) = mpsc::channel::<Vec<u8>>();
        let flow = Arc::new(Flow::new(FLOW_HIGH, FLOW_LOW));
        // In the map before any thread runs, so an instant exit finds it.
        self.sessions
            .lock()
            .unwrap()
            .insert(id, Session { master: Arc::new(Mutex::new(pair.master)), input, child, flow: flow.clone() });
        let started = (|| -> std::io::Result<()> {
            thread::Builder::new().name("pty-write".into()).spawn(move || {
                // Blocks here, never in the UI, when the child doesn't read.
                for data in keys {
                    if writer.write_all(&data).and_then(|_| writer.flush()).is_err() {
                        break;
                    }
                }
            })?;
            let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(READ_QUEUE);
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
            let sessions = self.sessions.clone();
            let flow = flow.clone();
            thread::Builder::new().name("pty-flush".into()).spawn(move || {
                run_flow_batcher(rx, Batcher::new(FLUSH_BYTES, FLUSH_INTERVAL), &flow, on_data);
                flow.close();
                // Gone by itself (not killed): forget it and reap the child.
                let ended = sessions.lock().unwrap().remove(&id);
                if let Some(s) = ended {
                    reap(s);
                }
                on_exit();
            })?;
            Ok(())
        })();
        if let Err(e) = started {
            // A thread that did start ends once the session is killed.
            self.kill(id);
            return Err(e.into());
        }
        Ok(())
    }

    /// Queues `data` for the child; never blocks on it.
    pub fn write(&self, id: u32, data: &[u8]) -> anyhow::Result<()> {
        let sessions = self.sessions.lock().unwrap();
        let s = sessions.get(&id).ok_or_else(|| anyhow::anyhow!("no pty {id}"))?;
        s.input.send(data.to_vec()).map_err(|_| anyhow::anyhow!("pty {id} is closed"))
    }

    /// Whether session `id`'s terminal is at a shell's prompt, or an editor or
    /// the like has it, rather than the tab's agent. False on Windows, which
    /// doesn't say who has it.
    pub fn agent_away(&self, id: u32) -> bool {
        #[cfg(unix)]
        {
            let session = self.sessions.lock().unwrap().get(&id).map(|s| (s.master.clone(), s.child.process_id()));
            let Some((master, shell)) = session else { return false };
            let Some(front) = master.lock().unwrap().process_group_leader() else { return false };
            // Not readable: another user's (`sudo`), or a pipeline whose first program has ended.
            let Some(args) = crate::procs::args(front) else { return true };
            // A copy of the tab's shell runs a subshell: `(cd x && claude)`.
            let shell = shell.map(|p| p as libc::pid_t).filter(|p| *p != front);
            let subshell = shell.and_then(crate::procs::args).is_some_and(|a| a == args);
            !subshell && crate::procs::is_shell_or_editor(&args)
        }
        #[cfg(not(unix))]
        {
            let _ = id;
            false
        }
    }

    pub fn resize(&self, id: u32, cols: u16, rows: u16) -> anyhow::Result<()> {
        let master = {
            let sessions = self.sessions.lock().unwrap();
            sessions.get(&id).ok_or_else(|| anyhow::anyhow!("no pty {id}"))?.master.clone()
        };
        master.lock().unwrap().resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })?;
        Ok(())
    }

    /// The UI has processed `bytes` of session `id`'s output. Unknown ids
    /// (ended sessions) are ignored.
    pub fn ack(&self, id: u32, bytes: usize) {
        let flow = self.sessions.lock().unwrap().get(&id).map(|s| s.flow.clone());
        if let Some(flow) = flow {
            flow.ack(bytes);
        }
    }

    pub fn kill(&self, id: u32) {
        let s = self.sessions.lock().unwrap().remove(&id);
        if let Some(s) = s {
            kill_session(s);
        }
    }

    pub fn kill_all(&self) {
        let all: Vec<Session> = self.sessions.lock().unwrap().drain().map(|(_, s)| s).collect();
        for s in all {
            kill_session(s);
        }
    }

    #[cfg(test)]
    fn has(&self, id: u32) -> bool {
        self.sessions.lock().unwrap().contains_key(&id)
    }
}

/// Reaps a session whose output ended: at once if the child is gone (the
/// usual case), else in the background so the exit is reported right away.
fn reap(s: Session) {
    let Session { mut child, flow, .. } = s;
    flow.close();
    if !matches!(child.try_wait(), Ok(Some(_))) {
        thread::spawn(move || drop(child.wait()));
    }
}

fn kill_session(s: Session) {
    let Session { master, input, mut child, flow } = s;
    flow.close();
    // Hang up the whole process group first so children like agents exit too.
    #[cfg(unix)]
    if let Some(pid) = child.process_id() {
        unsafe {
            libc::killpg(pid as libc::pid_t, libc::SIGHUP);
        }
    }
    drop(input);
    drop(master);
    // Kill (which waits up to 200 ms for SIGHUP to work) and reap in the
    // background, so we never block the UI thread.
    thread::spawn(move || {
        let _ = child.kill();
        let _ = child.wait();
    });
}

#[cfg(test)]
mod tests;
