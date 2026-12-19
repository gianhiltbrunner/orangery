mod agents;
mod app_icon;
mod aws;
pub mod cli;
mod commands;
mod error;
mod fs;
mod git;
#[cfg(target_os = "macos")]
mod leftovers;
mod mcp;
mod perf;
mod procs;
mod protocol;
mod pty;
mod sandbox;
mod settings;
mod state;
mod window;

#[cfg(test)]
mod perf_tests;
#[cfg(test)]
mod validator_cases_test;

use std::sync::Arc;

use tauri::{Emitter, Manager};

use commands::{
    fs as fs_cmd, git as git_cmd, pty as pty_cmd, sandbox as sandbox_cmd, settings as settings_cmd,
    window as window_cmd,
};
use state::{AppHost, AppState, config_dir, end_all, end_window};
use window::{closing_finishes_quit, finish_quit, main_window, open_window_numbered};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    perf::mark("main");
    let builder = tauri::Builder::default();
    // A perf run must never take focus from what the user is doing.
    #[cfg(target_os = "macos")]
    let builder = builder.activate_ignoring_other_apps(perf::get().is_none());
    #[cfg(target_os = "macos")]
    let builder = builder.menu(window::app_menu).on_menu_event(window::on_menu_event);
    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .manage(AppState::default())
        .setup(|app| {
            perf::mark("setup_start");
            if perf::get().is_none()
                && state::config_dir_override(std::env::var_os("ORANGERY_CONFIG_DIR")).is_none()
                && let Ok(dir) = app.path().app_config_dir()
            {
                settings::migrate_config_dir(&dir);
            }
            main_window(app)?;
            perf::mark("window_created");
            if let Ok(dir) = config_dir(app.handle()) {
                agents::prune_conversations(&dir, std::time::Duration::from_secs(90 * 24 * 3600));
            }
            // The other windows that had tabs when the app last quit.
            if perf::get().is_none()
                && let Ok(dir) = config_dir(app.handle())
            {
                for label in settings::saved_windows(&dir) {
                    if let Some(n) = label.strip_prefix("win-").and_then(|n| n.parse().ok()) {
                        let _ = open_window_numbered(app.handle(), n);
                    }
                }
            }
            let state = app.state::<AppState>();
            let host = Arc::new(AppHost {
                app: app.handle().clone(),
                selections: state.selections.clone(),
                edits: state.edits.clone(),
            });
            // Agents still work as plain terminals if the server can't start,
            // or if the user turned it off (e.g. policies that allow local MCP
            // servers only in a sandbox): then it isn't started at all.
            let wanted = config_dir(app.handle())
                .ok()
                .and_then(|dir| settings::load(&dir, "settings").ok().flatten())
                .is_none_or(|s| s["mcpServer"] != false);
            let served = if wanted { mcp::serve(state.mcp.clone(), host) } else { Err(anyhow::anyhow!("turned off")) };
            match served {
                Ok(port) => {
                    // The AWS signing proxy comes and goes with the MCP server.
                    match aws::serve(state.aws.clone()) {
                        Ok(p) => {
                            let _ = state.aws_port.set(p);
                        }
                        Err(e) => eprintln!("orangery: AWS proxy failed to start: {e}"),
                    }
                    let dir = app.path().app_data_dir()?.join("agents");
                    let exe = std::env::current_exe()?;
                    let config = config_dir(app.handle()).map_err(|e| anyhow::anyhow!(e))?;
                    match agents::Agents::new(port, &dir, &exe, &config) {
                        Ok(a) => {
                            let _ = state.agents.set(a);
                        }
                        Err(e) => eprintln!("orangery: agent files unavailable: {e}"),
                    }
                }
                Err(e) if wanted => eprintln!("orangery: MCP server failed to start: {e}"),
                Err(_) => {}
            }
            let emitter = app.handle().clone();
            let watched = config_dir(app.handle())
                .map_err(|e| anyhow::anyhow!(e))
                .and_then(|dir| settings::watch(&dir, move || drop(emitter.emit("settings-changed", ()))));
            match watched {
                Ok(w) => *state.settings_watcher.lock().unwrap() = Some(w),
                Err(e) => eprintln!("orangery: settings changes from outside won't show until restart: {e}"),
            }
            perf::mark("setup_done");
            Ok(())
        })
        .register_asynchronous_uri_scheme_protocol(protocol::SCHEME, |ctx, request, responder| {
            // Each window's previews read from its own folder.
            let root = ctx.app_handle().state::<AppState>().roots.lock().unwrap().get(ctx.webview_label()).cloned();
            let path = request.uri().path().to_owned();
            let range =
                request.headers().get(tauri::http::header::RANGE).and_then(|v| v.to_str().ok()).map(str::to_owned);
            // File reads stay off the webview's thread.
            std::thread::spawn(move || {
                let served = std::panic::catch_unwind(|| protocol::serve(root.as_deref(), &path, range.as_deref()));
                responder.respond(served.unwrap_or_else(|_| protocol::internal_error()));
            });
        })
        // A reload drops the frontend's handles, so its PTYs would be orphaned.
        .on_page_load(|webview, payload| {
            if payload.event() == tauri::webview::PageLoadEvent::Started {
                end_window(&webview.state::<AppState>(), webview.label(), false);
            } else {
                perf::mark("page_loaded");
            }
        })
        .invoke_handler(tauri::generate_handler![
            fs_cmd::open_root,
            fs_cmd::list_dir,
            fs_cmd::read_text,
            fs_cmd::write_text,
            fs_cmd::create_file,
            fs_cmd::delete_path,
            git_cmd::git_status,
            git_cmd::file_diff,
            git_cmd::git_worktrees,
            window_cmd::edit_done,
            window_cmd::new_window,
            window_cmd::forget_window,
            sandbox_cmd::sandbox_status,
            sandbox_cmd::sandbox_remove,
            sandbox_cmd::sandbox_policy,
            sandbox_cmd::sandbox_policy_set,
            sandbox_cmd::sandbox_policy_remove,
            sandbox_cmd::sandbox_prepare,
            sandbox_cmd::sandbox_allow,
            sandbox_cmd::aws_profiles,
            settings_cmd::agent_login_status,
            settings_cmd::agent_login_set,
            settings_cmd::agent_login_remove,
            window_cmd::mcp_running,
            window_cmd::set_app_icon,
            settings_cmd::load_state,
            settings_cmd::save_state,
            window_cmd::set_selection,
            fs_cmd::resolve_folder,
            window_cmd::quit_app,
            window_cmd::quit_cancelled,
            pty_cmd::pty_spawn,
            pty_cmd::pty_write,
            pty_cmd::pty_ack,
            pty_cmd::pty_resize,
            pty_cmd::pty_kill,
            window_cmd::perf_checkpoint,
            window_cmd::perf_finish
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| match event {
            tauri::RunEvent::Exit => end_all(&app.state::<AppState>()),
            // The last window closed: quits the same way as the menu does.
            #[cfg(target_os = "macos")]
            tauri::RunEvent::ExitRequested { code: None, api, .. } => {
                api.prevent_exit();
                finish_quit(app);
            }
            // A closed window's terminals, edits and folder go with it.
            tauri::RunEvent::WindowEvent { label, event: tauri::WindowEvent::Destroyed, .. } => {
                let state = app.state::<AppState>();
                end_window(&state, &label, true);
                if closing_finishes_quit(&state, &label) {
                    finish_quit(app);
                }
            }
            _ => {}
        });
}
