//! Small helpers shared by the other modules. The generic ones live in `neon_ui::util`.

pub use neon_ui::util::scale;

/// Append a line to `%TEMP%\shellbar.log`. Best effort: logging must never take the shell down.
pub fn log(message: &str) {
    neon_ui::util::log_to("shellbar", message);
}
