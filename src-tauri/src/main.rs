// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `pitwall <command>` runs the CLI and exits; anything else starts the app.
    if let Some(code) = pitwall_lib::cli::main() {
        std::process::exit(code);
    }
    pitwall_lib::run()
}
