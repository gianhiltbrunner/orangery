//! Windows, quitting and the macOS menu: every window agrees to a quit first
//! (unsaved edits ask), and new windows are numbered `win-<n>`.

#[cfg(target_os = "macos")]
use tauri::Emitter;
use tauri::Manager;

use crate::perf;
use crate::state::AppState;

pub fn cancel_quit(state: &AppState) {
    state.quitting.lock().unwrap().clear();
}

/// Records `window`'s agreement; true once no window is left to ask. A window
/// that wasn't asked (no quit pending, or another window already declined)
/// never finishes a quit.
pub fn agree_to_quit(state: &AppState, window: &str) -> bool {
    let mut waiting = state.quitting.lock().unwrap();
    waiting.remove(window) && waiting.is_empty()
}

/// A window closed while a quit waits for it: one less to wait for. True
/// if that was the last one (never outside a quit, or after a cancel).
pub fn closing_finishes_quit(state: &AppState, window: &str) -> bool {
    let was_waiting = state.quitting.lock().unwrap().contains(window);
    was_waiting && agree_to_quit(state, window)
}

/// Every window has agreed: quits. On macOS programs that outlive their tabs
/// are asked about first (see leftovers.rs).
pub fn finish_quit(app: &tauri::AppHandle) {
    #[cfg(target_os = "macos")]
    crate::leftovers::quit(app.clone());
    #[cfg(not(target_os = "macos"))]
    app.exit(0);
}

/// Asks every window whether it may quit (see `commands::window::quit_app`).
#[cfg(target_os = "macos")]
pub fn request_quit(app: &tauri::AppHandle) {
    let labels: std::collections::HashSet<String> = app.webview_windows().into_keys().collect();
    *app.state::<AppState>().quitting.lock().unwrap() = labels;
    let _ = app.emit("quit-requested", ());
}

/// macOS app menu with "Settings…" (⌘,) after "About", and a Quit that asks
/// the frontend first (the built-in one quits even with unsaved edits). Other
/// platforms keep no menu bar and open settings from inside the app.
#[cfg(target_os = "macos")]
pub fn app_menu(app: &tauri::AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{Menu, MenuItem, MenuItemKind, PredefinedMenuItem};

    perf::mark("menu_start");
    let menu = Menu::default(app)?;
    if let Some(MenuItemKind::Submenu(app_menu)) = menu.items()?.into_iter().next() {
        let settings = MenuItem::with_id(app, "settings", "Settings…", true, Some("CmdOrCtrl+,"))?;
        app_menu.insert(&settings, 2)?;
        app_menu.insert(&PredefinedMenuItem::separator(app)?, 3)?;
        let items = app_menu.items()?;
        if let Some(MenuItemKind::Predefined(_)) = items.last() {
            app_menu.remove_at(items.len() - 1)?;
        }
        let quit =
            MenuItem::with_id(app, "quit", format!("Quit {}", app.package_info().name), true, Some("CmdOrCtrl+Q"))?;
        app_menu.append(&quit)?;
    }
    // File menu (the default's second): New File and New Window on top.
    if let Some(MenuItemKind::Submenu(file)) = menu.items()?.into_iter().nth(1) {
        let new_file = MenuItem::with_id(app, "new-file", "New File…", true, Some("CmdOrCtrl+N"))?;
        let new_window = MenuItem::with_id(app, "new-window", "New Window", true, Some("CmdOrCtrl+Shift+N"))?;
        file.insert(&new_file, 0)?;
        file.insert(&new_window, 1)?;
        file.insert(&PredefinedMenuItem::separator(app)?, 2)?;
    }
    Ok(menu)
}

/// What the menu's items do.
#[cfg(target_os = "macos")]
pub fn on_menu_event(app: &tauri::AppHandle, event: tauri::menu::MenuEvent) {
    match event.id().as_ref() {
        // Menu items act on the focused window.
        "settings" => emit_to_focused(app, "open-settings"),
        "new-file" => emit_to_focused(app, "new-file"),
        "new-window" => {
            let _ = open_window(app);
        }
        // The frontend checks for unsaved edits, then calls `quit_app`.
        "quit" => request_quit(app),
        _ => {}
    }
}

/// Sends a menu command to the focused window (else the main one).
#[cfg(target_os = "macos")]
fn emit_to_focused(app: &tauri::AppHandle, event: &str) {
    let windows = app.webview_windows();
    let label = windows
        .iter()
        .find(|(_, w)| w.is_focused().unwrap_or(false))
        .map(|(l, _)| l.clone())
        .unwrap_or_else(|| "main".into());
    let _ = app.emit_to(label.as_str(), event, ());
}

/// Opens another window ("win-2", "win-3", ...) like the main one: its own
/// folder and session tabs, which aren't restored after a restart.
pub fn open_window(app: &tauri::AppHandle) -> tauri::Result<()> {
    let taken = app.webview_windows();
    let n = (2..).find(|n| !taken.contains_key(&format!("win-{n}"))).unwrap_or(2);
    open_window_numbered(app, n)
}

/// Window `win-<n>`; it restores its own tabs (`sessions-win-<n>`), if any.
pub fn open_window_numbered(app: &tauri::AppHandle, n: u32) -> tauri::Result<()> {
    let mut config = app.config().app.windows.first().cloned().unwrap_or_default();
    config.label = format!("win-{n}");
    config.title = format!("{} ({n})", config.title);
    let window = tauri::WebviewWindowBuilder::from_config(app, &config)?.build()?;
    let _ = window.set_focus();
    Ok(())
}

/// The window from tauri.conf.json (created here rather than by Tauri, so a
/// perf run can open it unfocused, off-screen and with its timing hook).
pub fn main_window(app: &mut tauri::App) -> tauri::Result<()> {
    // No Dock icon or menu bar for a perf run, so it can't be activated.
    #[cfg(target_os = "macos")]
    if perf::get().is_some() {
        app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    }
    let config = app.config().app.windows.first().cloned().unwrap_or_default();
    let builder = tauri::WebviewWindowBuilder::from_config(app.handle(), &config)?;
    let builder = match perf::get() {
        None => builder,
        Some(_) => builder
            .focused(false)
            .focusable(false)
            .position(-20_000.0, -20_000.0)
            .initialization_script(format!("window.__ORANGERY_PERF__ = {};", perf::page_config())),
    };
    builder.build()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_declined_quit_doesnt_finish_later() {
        let state = AppState::default();
        *state.quitting.lock().unwrap() = ["main".to_string(), "win-2".to_string(), "win-3".to_string()].into();
        assert!(!agree_to_quit(&state, "win-3"));
        // main keeps its unsaved edits: the quit is off.
        cancel_quit(&state);
        assert!(state.quitting.lock().unwrap().is_empty());
        // Closing the other windows afterwards doesn't quit the app.
        assert!(!closing_finishes_quit(&state, "win-2"));
        assert!(!closing_finishes_quit(&state, "main"));
        // A window agreeing after another declined doesn't quit either.
        *state.quitting.lock().unwrap() = ["main".to_string(), "win-2".to_string()].into();
        cancel_quit(&state);
        assert!(!agree_to_quit(&state, "win-2"));
        // A new quit request starts over.
        *state.quitting.lock().unwrap() = ["main".to_string(), "win-2".to_string()].into();
        assert!(!closing_finishes_quit(&state, "win-2"));
        assert!(closing_finishes_quit(&state, "main"));
    }

    #[test]
    fn quitting_waits_for_every_window() {
        let state = AppState::default();
        *state.quitting.lock().unwrap() = ["main".to_string(), "win-2".to_string()].into();
        assert!(!agree_to_quit(&state, "win-2"), "main hasn't agreed yet");
        assert!(!agree_to_quit(&state, "win-2"), "agreeing twice doesn't count twice");
        assert!(agree_to_quit(&state, "main"));
        // Outside a quit request agreeing does nothing.
        assert!(!agree_to_quit(&AppState::default(), "main"));
    }
}
