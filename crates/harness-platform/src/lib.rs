//! Host workspace and process isolation services.
pub mod diffview;
mod mentions;
mod paths;
mod pty;
mod secrets;
mod shell;
pub mod text;
mod workspace;
pub use mentions::{MentionFileIndex, fuzzy_filter_files};
pub use paths::{
    DATA_DIR_NAME, default_data_dir, home_dir, list_files, read_file, read_file_bounded,
    read_file_bounded_sized, read_file_with_bom, resolve_data_dir, resolve_path, write_file,
    write_file_preserving, write_file_with_bom,
};
pub use pty::{OutputBuffer, PtyService, READ_CAP, SandboxedPty};
pub use secrets::{delete_secret, get_secret, set_secret};
pub use shell::{
    ProcessOutput, SandboxedStdio, ShellService, classify_sandbox_denial, ensure_world_read_execute,
};
pub use workspace::{WorkspaceLease, WorkspaceManager};
pub(crate) fn io(e: impl std::fmt::Display) -> harness_contracts::AppError {
    harness_contracts::AppError::new("IO", e.to_string())
}
