//! The frontend's commands (also listed in `build.rs` and allowed in
//! `capabilities/default.json`). They return [`crate::error::Error`]s.

pub mod fs;
pub mod git;
pub mod pty;
pub mod sandbox;
pub mod settings;
pub mod window;

use crate::error::Result;

/// Runs `f` on the blocking pool, off the main thread (which also carries
/// the terminals' input and output).
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tauri::async_runtime::spawn_blocking(f).await?
}
