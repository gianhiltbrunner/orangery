const COMMANDS: &[&str] = &[
    "open_root",
    "list_dir",
    "read_text",
    "load_state",
    "save_state",
    "set_selection",
    "pty_spawn",
    "pty_write",
    "pty_resize",
    "pty_kill",
];

fn main() {
    // Declaring the app's commands makes them deny-by-default; capabilities opt in.
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
