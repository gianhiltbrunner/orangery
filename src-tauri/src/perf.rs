//! Opt-in timing mode for measuring the real app (see docs/PERFORMANCE.md).
//!
//! `ORANGERY_PERF=<dir>` makes the app read its settings from `<dir>` instead
//! of the user's config, open its window unfocused and off-screen, record
//! timestamps (epoch ms) from Rust and the frontend, write them to
//! `<dir>/report.json` and quit. Off by default; when the variable is unset
//! nothing here runs beyond one env lookup.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

pub struct Perf {
    pub dir: PathBuf,
    marks: Mutex<Map<String, Value>>,
}

static PERF: OnceLock<Option<Perf>> = OnceLock::new();

/// The perf session, if `ORANGERY_PERF` is set.
pub fn get() -> Option<&'static Perf> {
    PERF.get_or_init(|| {
        let dir = PathBuf::from(std::env::var_os("ORANGERY_PERF")?);
        let perf = Perf { dir, marks: Mutex::new(Map::new()) };
        if let Some(t) = process_start_ms() {
            perf.marks.lock().unwrap().insert("process_start".into(), json!(t));
        }
        Some(perf)
    })
    .as_ref()
}

pub fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

/// What the page's scenario needs: `ORANGERY_PERF_SCENARIO` (startup, full or
/// idle), `ORANGERY_PERF_IDLE_MS` and `ORANGERY_PERF_FILL` (lines per tab).
pub fn page_config() -> Value {
    let num = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<f64>().ok());
    json!({
        "scenario": std::env::var("ORANGERY_PERF_SCENARIO").unwrap_or_else(|_| "startup".into()),
        "idleMs": num("ORANGERY_PERF_IDLE_MS"),
        "fill": num("ORANGERY_PERF_FILL"),
    })
}

/// Records `name` now (first time only).
pub fn mark(name: &str) {
    if let Some(p) = get() {
        p.marks.lock().unwrap().entry(name.to_string()).or_insert_with(|| json!(now_ms()));
    }
}

impl Perf {
    /// Records a frontend checkpoint and drops a `<dir>/mark-<name>` file, so
    /// an outside runner can sample CPU and memory at that moment.
    pub fn checkpoint(&self, name: &str) -> std::io::Result<()> {
        check_name(name)?;
        let t = now_ms();
        self.marks.lock().unwrap().insert(format!("checkpoint_{name}"), json!(t));
        let usage = cpu_ms();
        std::fs::write(self.dir.join(format!("mark-{name}")), json!({ "t": t, "rust_cpu_ms": usage }).to_string())
    }

    /// Writes the Rust marks plus the frontend's `report` to `report.json`.
    pub fn finish(&self, report: Value) -> std::io::Result<()> {
        let out = json!({
            "rust": Value::Object(self.marks.lock().unwrap().clone()),
            "rust_cpu_ms": cpu_ms(),
            "frontend": report,
        });
        std::fs::write(self.dir.join("report.json"), serde_json::to_vec_pretty(&out)?)
    }
}

fn check_name(name: &str) -> std::io::Result<()> {
    if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        Ok(())
    } else {
        Err(std::io::Error::other("bad checkpoint name"))
    }
}

/// User + system CPU time of this process so far.
fn cpu_ms() -> f64 {
    #[cfg(unix)]
    unsafe {
        let mut ru: libc::rusage = std::mem::zeroed();
        if libc::getrusage(libc::RUSAGE_SELF, &mut ru) == 0 {
            let tv = |t: libc::timeval| t.tv_sec as f64 * 1000.0 + t.tv_usec as f64 / 1000.0;
            return tv(ru.ru_utime) + tv(ru.ru_stime);
        }
    }
    0.0
}

/// When the OS started this process, so pre-`main` time (dyld, Rust init)
/// counts too.
fn process_start_ms() -> Option<f64> {
    #[cfg(target_os = "macos")]
    unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        let n = libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDTBSDINFO,
            0,
            &mut info as *mut _ as *mut libc::c_void,
            size,
        );
        if n == size {
            return Some(info.pbi_start_tvsec as f64 * 1000.0 + info.pbi_start_tvusec as f64 / 1000.0);
        }
    }
    None
}
