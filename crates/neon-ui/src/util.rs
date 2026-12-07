//! Small helpers shared by the apps.

use std::io::Write;

/// Scale a size given in 96-DPI units to the monitor's actual DPI.
pub fn scale(value: i32, dpi: u32) -> i32 {
    (i64::from(value) * i64::from(dpi) / 96) as i32
}

/// Append a line to `%TEMP%\<app>.log`. Best effort: logging must never take the app down.
pub fn log_to(app: &str, message: &str) {
    let path = std::env::temp_dir().join(format!("{app}.log"));
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{message}");
    }
}
