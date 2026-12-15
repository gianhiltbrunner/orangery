const COMMANDS: &[&str] = &[
    "open_root",
    "list_dir",
    "read_text",
    "write_text",
    "create_file",
    "delete_path",
    "git_status",
    "file_diff",
    "git_worktrees",
    "edit_done",
    "new_window",
    "forget_window",
    "sandbox_status",
    "sandbox_remove",
    "sandbox_policy",
    "sandbox_policy_set",
    "sandbox_policy_remove",
    "sandbox_prepare",
    "sandbox_allow",
    "aws_profiles",
    "agent_login_status",
    "agent_login_set",
    "agent_login_remove",
    "mcp_running",
    "set_app_icon",
    "load_state",
    "save_state",
    "set_selection",
    "resolve_folder",
    "quit_app",
    "quit_cancelled",
    "pty_spawn",
    "pty_write",
    "pty_ack",
    "pty_resize",
    "pty_kill",
    "perf_checkpoint",
    "perf_finish",
];

fn main() {
    // Declaring the app's commands makes them deny-by-default; capabilities opt in.
    tauri_build::try_build(
        tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
