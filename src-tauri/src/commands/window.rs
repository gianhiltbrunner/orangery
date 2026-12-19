//! Windows and app-wide bits: quitting, new windows, the Dock icon, the
//! preview's selection and `orangery edit`, perf mode.

use tauri::State;

use crate::error::Result;
use crate::state::{AppState, config_dir};
use crate::window::{agree_to_quit, cancel_quit, finish_quit, open_window};
use crate::{app_icon, mcp, perf, settings};

/// A window agrees to quit (nothing unsaved, or the user said discard). The
/// app quits once every window asked has agreed, so a window without edits
/// can't quit while another still asks about its unsaved changes.
#[tauri::command]
pub fn quit_app(app: tauri::AppHandle, window: tauri::Window, state: State<AppState>) {
    if agree_to_quit(&state, window.label()) {
        finish_quit(&app);
    }
}

/// A window declined to quit (the user kept its unsaved edits): the whole
/// quit is off, so a window closed later doesn't finish it.
#[tauri::command]
pub fn quit_cancelled(_window: tauri::Window, state: State<AppState>) {
    cancel_quit(&state);
}

#[tauri::command]
pub fn new_window(app: tauri::AppHandle) -> Result<()> {
    Ok(open_window(&app)?)
}

/// A window the user closes takes its tabs with it, unless it's the last
/// one (closing that quits on Windows and Linux, and its tabs come back).
/// Quitting doesn't come through here, so every window's tabs are kept.
#[tauri::command]
pub fn forget_window(app: tauri::AppHandle, window: tauri::Window) -> Result<()> {
    use tauri::Manager;
    if app.webview_windows().len() <= 1 {
        return Ok(());
    }
    match settings::window_state(window.label()) {
        Some(name) => Ok(settings::remove(&config_dir(&app)?, &name)?),
        None => Ok(()),
    }
}

/// Light or dark Dock icon, following the theme's scheme (macOS only).
#[tauri::command]
pub fn set_app_icon(app: tauri::AppHandle, light: bool) -> Result<()> {
    Ok(app.run_on_main_thread(move || app_icon::set(light))?)
}

/// Whether Orangery's MCP server is running (it can be turned off).
#[tauri::command]
pub fn mcp_running(state: State<AppState>) -> bool {
    state.agents.get().is_some()
}

/// The user is done with a file `orangery edit` opened: a waiting
/// `orangery edit --wait` returns, and the preview loses access to the file.
#[tauri::command]
pub fn edit_done(state: State<AppState>, id: u64) {
    state.edits.finish(id);
}

/// The user's current preview selection, for the `get_selection` tool.
#[tauri::command]
pub fn set_selection(window: tauri::Window, state: State<AppState>, selection: Option<mcp::Selection>) {
    let mut all = state.selections.lock().unwrap();
    match selection {
        Some(s) => all.insert(window.label().to_owned(), s),
        None => all.remove(window.label()),
    };
}

/// Perf mode only: a named point an outside runner can sample at.
#[tauri::command]
pub fn perf_checkpoint(name: String) -> Result<()> {
    Ok(perf::get().ok_or("perf mode is off")?.checkpoint(&name)?)
}

/// Perf mode only: writes the report and quits.
#[tauri::command]
pub fn perf_finish(app: tauri::AppHandle, report: serde_json::Value) -> Result<()> {
    perf::get().ok_or("perf mode is off")?.finish(report)?;
    app.exit(0);
    Ok(())
}
