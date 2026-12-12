// SPDX-License-Identifier: GPL-3.0-or-later

//! Panic reporting: a panic hook that keeps the default report on stderr
//! and also appends it to `$XDG_STATE_HOME/tzreewin/crash.log` (default
//! `~/.local/state/tzreewin/crash.log`, mode 0600, best effort), so
//! failures can be diagnosed afterwards. The UI thread catches panics
//! itself (see [`crate::session::Session::handle_key_guarded`]); the hook
//! only records them.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The crash log path from the values of `XDG_STATE_HOME` and `HOME`. A
/// relative or empty `XDG_STATE_HOME` is ignored (XDG base directory
/// specification). `None` without a usable base directory.
pub fn crash_log_path(xdg_state_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let base = xdg_state_home
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            home.map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".local/state"))
        })?;
    Some(base.join("tzreewin/crash.log"))
}

/// Appends `text` (one report) to the crash log at `path`, creating the
/// directory and the file (mode 0600) if needed. Never follows a symlink
/// in place of the file.
pub fn append_crash_log(path: &Path, text: &str) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)?;
    let secs = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    writeln!(
        f,
        "--- tzreewin {} panic at unix time {secs}\n{text}",
        env!("CARGO_PKG_VERSION")
    )
}

/// Installs the panic hook: the default report on stderr, then the same
/// text (with the location) appended to the crash log.
pub fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        let path = crash_log_path(std::env::var_os("XDG_STATE_HOME"), std::env::var_os("HOME"));
        if let Some(path) = path {
            let thread = std::thread::current();
            let text = format!("thread '{}' {info}", thread.name().unwrap_or("<unnamed>"));
            let _ = append_crash_log(&path, &text);
        }
    }));
}

/// Short text of a panic payload (first line, at most 120 characters).
pub fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    let s = payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown panic");
    let line = s.lines().next().unwrap_or("");
    line.chars().take(120).collect()
}
