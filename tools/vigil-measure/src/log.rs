//! Human-readable progress lines on stderr: UTC time, level, module, message.
//! Never an RPC URL, a key or a path outside the output folder.

use crate::clock;

fn line(level: &str, module: &str, message: &str) {
    let ms = clock::now_ms();
    eprintln!(
        "{}.{:03}Z {level:<5} [{module}] {message}",
        &clock::iso(ms / 1000)[..19],
        ms % 1000
    );
}

pub fn info(module: &str, message: &str) {
    line("INFO", module, message);
}

pub fn warn(module: &str, message: &str) {
    line("WARN", module, message);
}

pub fn error(module: &str, message: &str) {
    line("ERROR", module, message);
}
