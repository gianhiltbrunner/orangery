//! Timing harness for the Rust hot paths (see docs/PERFORMANCE.md). Ignored by
//! default; run in release mode:
//!
//! ```sh
//! cargo test --release perf_ -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Each test prints one `perf:` line per measurement and only asserts loose
//! sanity bounds, so it never flakes on a busy machine.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use crate::{fs, git, mcp, pty};

const MB: usize = 1024 * 1024;

fn report(what: &str, value: impl std::fmt::Display) {
    println!("perf: {what:<52} {value}");
}

fn ms(d: Duration) -> String {
    format!("{:.2} ms", d.as_secs_f64() * 1000.0)
}

/// Median and max of `n` runs of `f`.
fn time_n(n: usize, mut f: impl FnMut()) -> (Duration, Duration) {
    let mut v: Vec<Duration> = (0..n)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed()
        })
        .collect();
    v.sort();
    (v[n / 2], v[n - 1])
}

/// `count` source-like files spread over nested folders under `root`.
fn generate_tree(root: &Path, count: usize) {
    let body = "fn main() {\n    println!(\"hello\");\n}\n".repeat(20);
    for i in 0..count {
        let dir = root.join(format!("src/m{:02}/s{:02}", i % 50, (i / 50) % 20));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("f{i}.rs")), &body).unwrap();
    }
}

fn git_cmd(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

#[test]
#[ignore]
fn perf_batcher_10mb() {
    for chunk in [1024usize, 16 * 1024] {
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let total = 10 * MB;
        let producer = std::thread::spawn(move || {
            let data = vec![b'x'; chunk];
            for _ in 0..total / chunk {
                tx.send(data.clone()).unwrap();
            }
        });
        let (mut batches, mut bytes) = (0usize, 0usize);
        let t = Instant::now();
        pty::run_batcher(rx, pty::Batcher::new(pty::FLUSH_BYTES, pty::FLUSH_INTERVAL), |b| {
            batches += 1;
            bytes += b.len();
        });
        let took = t.elapsed();
        producer.join().unwrap();
        assert_eq!(bytes, total);
        report(&format!("run_batcher 10 MB in {} KB reads", chunk / 1024), format!("{} , {batches} batches", ms(took)));
    }
}

#[cfg(unix)]
#[test]
#[ignore]
fn perf_pty_10mb() {
    // ~10 MB of short lines, like a build log; the PTY turns \n into \r\n.
    let tmp = tempfile::tempdir().unwrap();
    let log = tmp.path().join("build.log");
    let line = "   Compiling some-crate v1.2.3 (/path/to/some/crate/that/is/long)\n";
    std::fs::write(&log, line.repeat(10 * MB / line.len())).unwrap();
    for script in [format!("cat '{}'", log.display()), "seq 1 1400000".to_string()] {
        let mgr = Arc::new(pty::PtyManager::default());
        let (tx, rx) = mpsc::channel();
        let stats = Arc::new(Mutex::new((0usize, 0usize, 0usize)));
        let sink = stats.clone();
        let t = Instant::now();
        // Acknowledged at once, like a UI that keeps up.
        let (id, acks) = (mgr.reserve_id(), mgr.clone());
        mgr.spawn_with_id(
            id,
            &["/bin/sh".into(), "-c".into(), script.clone()],
            Path::new("/"),
            &[],
            120,
            40,
            move |b| {
                let mut s = sink.lock().unwrap();
                s.0 += 1;
                s.1 += b.len();
                s.2 = s.2.max(b.len());
                acks.ack(id, b.len());
            },
            move || tx.send(()).unwrap(),
        )
        .unwrap();
        rx.recv_timeout(Duration::from_secs(60)).unwrap();
        let took = t.elapsed();
        let (batches, bytes, biggest) = *stats.lock().unwrap();
        assert!(bytes > 9 * MB);
        report(
            &format!("PtyManager `{}` end to end", script.split(' ').next().unwrap()),
            format!(
                "{} , {:.1} MB, {batches} batches (max {} KB), {:.0} MB/s",
                ms(took),
                bytes as f64 / MB as f64,
                biggest / 1024,
                bytes as f64 / MB as f64 / took.as_secs_f64()
            ),
        );
    }
}

#[cfg(unix)]
#[test]
#[ignore]
fn perf_pty_echo_latency() {
    // Keystroke round trip: write to the PTY, wait for the echo to be emitted.
    let mgr = pty::PtyManager::default();
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let (etx, _erx) = mpsc::channel();
    let id = mgr
        .spawn(
            &["/bin/cat".into()],
            Path::new("/"),
            &[],
            80,
            24,
            move |b| {
                let _ = tx.send(b);
            },
            move || {
                let _ = etx.send(());
            },
        )
        .unwrap();
    std::thread::sleep(Duration::from_millis(100));
    while rx.try_recv().is_ok() {}
    let mut samples = Vec::new();
    for i in 0..200 {
        let c = [b'a' + (i % 26) as u8];
        let t = Instant::now();
        mgr.write(id, &c).unwrap();
        let got = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        samples.push(t.elapsed());
        assert!(got.contains(&c[0]));
        // Typing speed, not machine speed: keys arrive tens of ms apart.
        std::thread::sleep(Duration::from_millis(20));
    }
    mgr.kill(id);
    samples.sort();
    report(
        "PTY keystroke echo (write → batch emitted)",
        format!("p50 {} , p95 {} , max {}", ms(samples[100]), ms(samples[190]), ms(samples[199])),
    );
}

#[test]
#[ignore]
fn perf_list_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    // A wide folder, and a root whose ignored node_modules is huge.
    let wide = root.join("wide");
    std::fs::create_dir(&wide).unwrap();
    for i in 0..10_000 {
        std::fs::write(wide.join(format!("file{i}.txt")), "").unwrap();
    }
    for i in 0..30_000 {
        let d = root.join(format!("node_modules/p{}", i % 300));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(format!("{i}.js")), "").unwrap();
    }
    std::fs::write(root.join(".gitignore"), "node_modules/\n").unwrap();
    generate_tree(&root, 2000);

    let (med, max) = time_n(10, || assert_eq!(fs::list_dir(&wide).unwrap().len(), 10_000));
    report("list_dir 10k-entry folder", format!("median {} , max {}", ms(med), ms(max)));
    let (med, max) = time_n(20, || assert_eq!(fs::list_dir(&root).unwrap().len(), 3));
    report("list_dir root with 30k-file ignored node_modules", format!("median {} , max {}", ms(med), ms(max)));
    let (med, max) = time_n(20, || {
        fs::list_dir(&root.join("node_modules")).unwrap();
    });
    report("list_dir inside node_modules (300 entries)", format!("median {} , max {}", ms(med), ms(max)));
    let deep = root.join("src/m07/s03");
    let (med, max) = time_n(50, || {
        fs::list_dir(&deep).unwrap();
    });
    report("list_dir nested folder (parent .gitignore lookup)", format!("median {} , max {}", ms(med), ms(max)));
}

#[test]
#[ignore]
fn perf_read_text() {
    let tmp = tempfile::tempdir().unwrap();
    let line = "let value = compute(alpha, beta, gamma); // a typical line of code\n";
    for (name, size) in [("100k.rs", 100 * 1024), ("2m.rs", 2 * MB), ("10m.log", 10 * MB)] {
        let p = tmp.path().join(name);
        std::fs::write(&p, line.repeat(size / line.len() + 1)).unwrap();
        let (med, max) = time_n(20, || {
            let f = fs::read_text(&p, 2 * MB).unwrap();
            assert!(!f.binary);
        });
        report(&format!("read_text {name} (2 MB cap)"), format!("median {} , max {}", ms(med), ms(max)));
        // What the IPC layer does with it.
        let f = fs::read_text(&p, 2 * MB).unwrap();
        let (med, _) = time_n(20, || {
            serde_json::to_vec(&f).unwrap();
        });
        report(&format!("  + serialize to JSON for IPC ({name})"), format!("median {}", ms(med)));
    }
}

/// Waits until `pred` holds for the collected paths or `timeout` passes.
fn wait_for(
    seen: &Mutex<Vec<(Instant, Vec<String>)>>,
    timeout: Duration,
    pred: impl Fn(&[String]) -> bool,
) -> Option<Instant> {
    let end = Instant::now() + timeout;
    while Instant::now() < end {
        if let Some((t, _)) = seen.lock().unwrap().iter().find(|(_, p)| pred(p)) {
            return Some(*t);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    None
}

#[test]
#[ignore]
fn perf_watcher() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("target/debug")).unwrap();
    let seen = Arc::new(Mutex::new(Vec::<(Instant, Vec<String>)>::new()));
    let calls = Arc::new(AtomicUsize::new(0));
    let (sink, count) = (seen.clone(), calls.clone());
    let _w = fs::watch(
        &root,
        move |paths| {
            count.fetch_add(1, Ordering::Relaxed);
            sink.lock().unwrap().push((Instant::now(), paths));
        },
        || {},
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));

    // Single edits: write → callback.
    let mut lat = Vec::new();
    for i in 0..15 {
        seen.lock().unwrap().clear();
        let name = format!("edit{i}.rs");
        let t = Instant::now();
        std::fs::write(root.join("src").join(&name), "x").unwrap();
        let at = wait_for(&seen, Duration::from_secs(3), |p| p.iter().any(|x| x.ends_with(&name))).expect("no event");
        lat.push(at - t);
        std::thread::sleep(Duration::from_millis(150));
    }
    lat.sort();
    report("watcher write → callback", format!("p50 {} , max {}", ms(lat[7]), ms(lat[14])));

    // A burst of 5000 new files.
    std::thread::sleep(Duration::from_millis(300));
    seen.lock().unwrap().clear();
    calls.store(0, Ordering::Relaxed);
    let t = Instant::now();
    for i in 0..5000 {
        std::fs::write(root.join(format!("src/burst{i}.txt")), "x").unwrap();
    }
    let wrote = t.elapsed();
    let last = wait_for(&seen, Duration::from_secs(10), |p| p.iter().any(|x| x.ends_with("burst4999.txt")));
    std::thread::sleep(Duration::from_millis(500));
    let paths: usize = seen.lock().unwrap().iter().map(|(_, p)| p.len()).sum();
    report(
        "watcher burst 5000 files (write time / last event)",
        format!(
            "{} / {} , {} callbacks, {paths} paths",
            ms(wrote),
            last.map_or("missed".into(), |l| ms(l - t)),
            calls.load(Ordering::Relaxed)
        ),
    );

    // Churn in an ignored build folder: should reach the UI as nothing.
    seen.lock().unwrap().clear();
    calls.store(0, Ordering::Relaxed);
    let t = Instant::now();
    for round in 0..5 {
        for i in 0..2000 {
            std::fs::write(root.join(format!("target/debug/o{i}.o")), format!("{round}")).unwrap();
        }
    }
    std::fs::write(root.join("src/after-churn.rs"), "x").unwrap();
    let after = wait_for(&seen, Duration::from_secs(10), |p| p.iter().any(|x| x.ends_with("after-churn.rs")));
    std::thread::sleep(Duration::from_millis(300));
    let leaked: usize = seen.lock().unwrap().iter().flat_map(|(_, p)| p).filter(|p| p.contains("/target/")).count();
    report(
        "watcher 10k writes in ignored target/ then 1 edit",
        format!(
            "edit seen after {} , {} callbacks, {leaked} ignored paths leaked",
            after.map_or("missed".into(), |a| ms(a - t)),
            calls.load(Ordering::Relaxed)
        ),
    );
}

#[test]
#[ignore]
fn perf_watch_setup_big_tree() {
    // Opening a folder starts the watcher; it must not walk node_modules.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    std::fs::write(root.join(".gitignore"), "node_modules/\ntarget/\n").unwrap();
    generate_tree(&root, 10_000);
    for i in 0..50_000 {
        let d = root.join(format!("node_modules/p{}/lib", i % 1000));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(format!("{i}.js")), "").unwrap();
    }
    let (med, max) = time_n(5, || {
        let w = fs::watch(&root, |_| {}, || {}).unwrap();
        drop(w);
    });
    report("fs::watch setup, 10k files + 50k in node_modules", format!("median {} , max {}", ms(med), ms(max)));

    // `npm install`-like: a new folder with many files appears.
    let seen = Arc::new(Mutex::new(Vec::<(Instant, Vec<String>)>::new()));
    let sink = seen.clone();
    let _w = fs::watch(&root, move |p| sink.lock().unwrap().push((Instant::now(), p)), || {}).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let t = Instant::now();
    for i in 0..5000 {
        let d = root.join(format!("vendor/pkg{}", i % 100));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(format!("{i}.js")), "").unwrap();
    }
    std::fs::write(root.join("after-install.txt"), "x").unwrap();
    let at = wait_for(&seen, Duration::from_secs(20), |p| p.iter().any(|x| x.ends_with("after-install.txt")));
    report(
        "watcher: 5000 files in new folders, then 1 edit",
        at.map_or("missed".into(), |a| format!("edit seen after {}", ms(a - t))),
    );
}

#[test]
#[ignore]
fn perf_ignore_filter() {
    // The watcher callback's per-path cost (runs on the debouncer thread).
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    std::fs::write(root.join(".gitignore"), "target/\nnode_modules/\n*.log\n").unwrap();
    let paths: Vec<PathBuf> = (0..10_000)
        .map(|i| root.join(format!("target/debug/deps/build/x{}/o{i}.o", i % 100)))
        .chain((0..10_000).map(|i| root.join(format!("src/a/b/c/f{i}.rs"))))
        .collect();
    let mut ig = fs::IgnoreStack::new(&root);
    let t = Instant::now();
    let kept = paths.iter().filter(|p| ig.is_relevant(p)).count();
    let took = t.elapsed();
    assert_eq!(kept, 10_000);
    report(
        "IgnoreStack::is_relevant x20k paths",
        format!("{} ({:.1} µs/path)", ms(took), took.as_secs_f64() * 1e6 / 20_000.0),
    );
}

#[test]
#[ignore]
fn perf_git_large_repo() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let n = 30_000;
    let t = Instant::now();
    generate_tree(&root, n);
    git_cmd(&root, &["init", "-q"]);
    git_cmd(&root, &["add", "-A"]);
    git_cmd(&root, &["commit", "-q", "-m", "init"]);
    report(&format!("(setup: {n}-file repo)"), ms(t.elapsed()));
    // 50 modified, 50 untracked, plus an untracked ignored build folder.
    for i in 0..50 {
        let dir = root.join(format!("src/m{:02}/s{:02}", i % 50, (i / 50) % 20));
        std::fs::write(dir.join(format!("f{i}.rs")), "changed\n").unwrap();
        std::fs::write(root.join(format!("new{i}.txt")), "x").unwrap();
    }
    std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
    for i in 0..5000 {
        let d = root.join(format!("target/d{}", i % 50));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(format!("{i}.o")), "").unwrap();
    }
    let (med, max) = time_n(10, || assert_eq!(git::status(&root).unwrap().len(), 101));
    report(&format!("git::status {n} files, 101 changes"), format!("median {} , max {}", ms(med), ms(max)));

    let big = root.join("src/m00/s00/f0.rs");
    let text: String = (0..20_000).map(|i| format!("line {i} of a big file\n")).collect();
    std::fs::write(&big, &text).unwrap();
    git_cmd(&root, &["add", "src/m00/s00/f0.rs"]);
    git_cmd(&root, &["commit", "-q", "-m", "big"]);
    let edited: String = text
        .lines()
        .enumerate()
        .map(|(i, l)| if i % 100 == 0 { "edited\n".into() } else { format!("{l}\n") })
        .collect();
    std::fs::write(&big, edited).unwrap();
    let (med, max) = time_n(10, || {
        let d = git::file_diff(&root, &big, 2 * MB as u64).unwrap();
        assert_eq!(d.added, 200);
    });
    report("git::file_diff 20k-line file, 200 edits", format!("median {} , max {}", ms(med), ms(max)));
    let small = root.join("src/m01/s00/f1.rs");
    let (med, max) = time_n(10, || {
        git::file_diff(&root, &small, 2 * MB as u64).unwrap();
    });
    report("git::file_diff small file", format!("median {} , max {}", ms(med), ms(max)));
}

#[test]
#[ignore]
fn perf_mcp_latency() {
    struct Host;
    impl mcp::Host for Host {
        fn selection(&self, _: &mcp::Client) -> Option<mcp::Selection> {
            None
        }
        fn open_file(&self, _: &mcp::Client, _: &Path, _: Option<u32>, _: Option<u32>, _: bool) {}
        fn status(&self, _: &mcp::Client, _: &str, _: Option<&str>) {}
        fn edit_file(&self, _: &mcp::Client, _: &Path, _: tokio::sync::oneshot::Sender<()>) {}
        fn request_access(&self, _: &mcp::Client, _: &str, _: &str) {}
    }
    let registry = Arc::new(mcp::Registry::default());
    let token =
        registry.register(mcp::Client { session: 1, folder: PathBuf::from("/"), window: "main".into(), sandbox: None });
    let port = mcp::serve(registry, Arc::new(Host)).unwrap();
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_selection","arguments":{}}}"#;
    let request = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let (med, max) = time_n(200, || {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(request.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        assert!(out.starts_with("HTTP/1.1 200"), "{out}");
    });
    report("MCP tools/call over HTTP (new connection)", format!("median {} , max {}", ms(med), ms(max)));
}
