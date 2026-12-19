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
    for var in crate::agents::INHERITED_VARS {
        cmd.env(var, "1");
    }
    cmd.env("CLAUDE_CODE_USE_BEDROCK", "1");
    strip_inherited_session_vars(&mut cmd);
    for var in crate::agents::INHERITED_VARS {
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
    #[cfg(target_os = "macos")]
    assert_eq!(cmd.get_env(crate::leftovers::APP_VAR).unwrap(), std::process::id().to_string().as_str());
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
fn a_child_that_exits_at_once_still_reports_its_exit_and_is_forgotten() {
    let mgr = PtyManager::default();
    for _ in 0..5 {
        let p = Probe::spawn(&mgr, "exit 0", &[]);
        p.expect_exit();
        // Gone by the time the exit is reported: nothing left to leak.
        assert!(!mgr.has(p.id));
        assert!(mgr.write(p.id, b"x").is_err());
        mgr.kill(p.id); // harmless
    }
    assert!(mgr.sessions.lock().unwrap().is_empty());
}

#[test]
fn reserved_ids_are_unique() {
    let mgr = PtyManager::default();
    let a = mgr.reserve_id();
    assert_ne!(a, mgr.reserve_id());
}

#[cfg(unix)]
#[test]
fn writing_to_a_child_that_never_reads_doesnt_block() {
    let mgr = PtyManager::default();
    let mut p = Probe::spawn(&mgr, "echo ready; exec sleep 60", &[]);
    p.expect("ready");
    let t = Instant::now();
    // Far more than the PTY's buffer holds.
    for _ in 0..64 {
        mgr.write(p.id, &[b'x'; 64 * 1024]).unwrap();
    }
    assert!(t.elapsed() < Duration::from_secs(2), "writes blocked for {:?}", t.elapsed());
    mgr.kill(p.id);
    p.expect_exit();
}

#[test]
fn flow_control_pauses_after_the_high_mark_until_acked() {
    let flow = Arc::new(Flow::new(100, 50));
    let (tx, rx) = mpsc::channel();
    let (out_tx, out) = mpsc::channel();
    let f = flow.clone();
    let worker = thread::spawn(move || {
        run_flow_batcher(rx, Batcher::new(64, Duration::from_secs(3600)), &f, |b| out_tx.send(b.len()).unwrap())
    });
    for _ in 0..10 {
        tx.send(vec![b'x'; 64]).unwrap();
    }
    // 64 (under the mark), then 128 (over it): the third batch waits.
    assert_eq!(out.recv_timeout(WAIT).unwrap(), 64);
    assert_eq!(out.recv_timeout(WAIT).unwrap(), 64);
    assert!(out.recv_timeout(Duration::from_millis(200)).is_err(), "kept sending without acks");
    assert_eq!(flow.unacked(), 128);
    // An ack that leaves it above the low mark doesn't release it...
    flow.ack(40);
    assert!(out.recv_timeout(Duration::from_millis(200)).is_err());
    // ...one below does.
    flow.ack(40);
    assert_eq!(out.recv_timeout(WAIT).unwrap(), 64);
    // 48 + 64 is over the mark again.
    assert!(out.recv_timeout(Duration::from_millis(200)).is_err());
    // Closing (kill, exit) releases a waiter for good.
    flow.close();
    drop(tx);
    let rest: usize = (0..7).map(|_| out.recv_timeout(WAIT).unwrap()).sum();
    assert_eq!(rest, 7 * 64);
    worker.join().unwrap();
}

#[cfg(unix)]
#[test]
fn a_flood_stops_without_acks_and_resumes_with_them() {
    let mgr = PtyManager::default();
    // Far more than FLOW_HIGH.
    let mut p = Probe::spawn(&mgr, "head -c 6000000 /dev/zero | tr '\\0' x; echo; echo done", &[]);
    let deadline = Instant::now() + WAIT;
    // Let it run into the limit.
    while let Ok(b) = p.out.recv_timeout(Duration::from_millis(300)) {
        p.seen.extend(b);
        assert!(Instant::now() < deadline, "never paused");
    }
    let paused = p.seen.len();
    assert!(paused > FLOW_HIGH && paused < FLOW_HIGH + 2 * FLUSH_BYTES, "paused after {paused} bytes");
    assert!(p.exited.try_recv().is_err());
    // Acknowledging what arrived lets the rest through.
    let mut acked = 0;
    let deadline = Instant::now() + WAIT;
    while !String::from_utf8_lossy(&p.seen[p.seen.len().saturating_sub(16)..]).contains("done") {
        mgr.ack(p.id, p.seen.len() - acked);
        acked = p.seen.len();
        if let Ok(b) = p.out.recv_timeout(Duration::from_millis(100)) {
            p.seen.extend(b);
        }
        assert!(Instant::now() < deadline, "didn't resume");
    }
    p.expect_exit();
    mgr.ack(p.id, 1); // after the end: ignored
}

#[cfg(unix)]
#[test]
fn kill_releases_a_paused_session() {
    let mgr = PtyManager::default();
    let mut p = Probe::spawn(&mgr, "exec yes", &[]);
    p.expect("y");
    // No acks: it pauses at the limit; killing must still end it.
    thread::sleep(Duration::from_millis(300));
    mgr.kill(p.id);
    p.expect_exit();
}

#[cfg(unix)]
#[test]
fn missing_program_is_an_error() {
    let mgr = PtyManager::default();
    let argv = ["/nonexistent/orangery-test-binary".to_string()];
    assert!(mgr.spawn(&argv, Path::new("/"), &[], 80, 24, |_| {}, || {}).is_err());
}

/// Debugging aid (ignored): keystroke echo through the PTY layer while 5
/// other sessions flood output that is acknowledged at once, as if the UI
/// parsed it instantly. Shows whether Rust's side slows down under load.
#[cfg(unix)]
#[test]
#[ignore]
fn perf_echo_under_flood_in_the_pty_layer() {
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    let mgr = Arc::new(PtyManager::default());
    let flooded = Arc::new(AtomicUsize::new(0));
    let mut floods = Vec::new();
    for _ in 0..5 {
        let id = mgr.reserve_id();
        let (m, f) = (mgr.clone(), flooded.clone());
        let argv = ["/bin/sh".to_string(), "-c".into(), "while true; do cat /usr/share/dict/words; done".into()];
        mgr.spawn_with_id(
            id,
            &argv,
            Path::new("/"),
            &[],
            200,
            50,
            move |b| {
                f.fetch_add(b.len(), Ordering::Relaxed);
                m.ack(id, b.len());
            },
            || {},
        )
        .unwrap();
        floods.push(id);
    }
    let mut echo = Probe::spawn(&mgr, "stty -icanon; cat", &[]);
    std::thread::sleep(Duration::from_secs(2));
    let start_bytes = flooded.load(Ordering::Relaxed);
    let t_start = Instant::now();
    let mut lat = Vec::new();
    for i in 0..50 {
        let marker = format!("k{i:03}");
        let t0 = Instant::now();
        mgr.write(echo.id, marker.as_bytes()).unwrap();
        echo.expect(&marker);
        lat.push(t0.elapsed());
        std::thread::sleep(Duration::from_millis(20));
    }
    let mb_s = (flooded.load(Ordering::Relaxed) - start_bytes) as f64 / t_start.elapsed().as_secs_f64() / 1e6;
    lat.sort();
    eprintln!(
        "echo under 5 floods: p50 {:?}, p95 {:?}, max {:?}; floods delivered {mb_s:.0} MB/s",
        lat[25], lat[47], lat[49]
    );
    for id in floods {
        mgr.kill(id);
    }
    mgr.kill(echo.id);
}

#[cfg(unix)]
#[test]
fn knows_whether_the_agent_is_away() {
    let mgr = PtyManager::default();
    assert!(!mgr.agent_away(42));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("my-agent");
    std::fs::write(&path, "printf agent; read y; printf done\n").unwrap();
    let (tx, rx) = mpsc::channel();
    let mut p = Probe { id: 0, out: rx, exited: mpsc::channel().1, exits: Default::default(), seen: Vec::new() };
    // An interactive shell, which gives each command its own process group.
    let shell = ["/bin/bash", "--norc", "--noprofile", "-i"].map(String::from);
    p.id = mgr.spawn(&shell, Path::new("/"), &[], 200, 24, move |b| drop(tx.send(b)), || {}).unwrap();
    // Each step waits for the prompt: a shell drops what is typed before it.
    const PROMPT: &str = "bash-";
    p.expect(PROMPT);
    let mut run = |line: &str, wait_for: &str, away: bool| {
        p.seen.clear();
        mgr.write(p.id, format!("{line}\r").as_bytes()).unwrap();
        p.expect(wait_for);
        let deadline = Instant::now() + WAIT;
        while mgr.agent_away(p.id) != away {
            assert!(Instant::now() < deadline, "{line}: expected away = {away}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let agent = path.display();
    run("echo", PROMPT, true);
    run(&format!("sh {agent}"), "agent", false);
    run("", PROMPT, true);
    run(&format!("(cd / && sh {agent} || true)"), "agent", false);
    run("", PROMPT, true);
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        // The first program of a pipeline leads the group, and is gone by then.
        run(&format!("true | sh -c 'sleep 0.2; sh {agent} </dev/tty'"), "agent", false);
        run("", PROMPT, true);
    }
    run("PS1=nes''ted sh -i", "nested", true);
    run("exit", PROMPT, true);
    // An agent that replaces the shell has its pid.
    run(&format!("exec sh {agent}"), "agent", false);
    mgr.kill(p.id);
}
