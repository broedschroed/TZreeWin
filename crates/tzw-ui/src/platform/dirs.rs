// SPDX-License-Identifier: GPL-3.0-or-later

//! The program's own directories (configuration, cache, state). Linux: the XDG base
//! directories, `$XDG_CONFIG_HOME` (default `~/.config`), `$XDG_CACHE_HOME` (default
//! `~/.cache`), `$XDG_STATE_HOME` (default `~/.local/state`), each with the subdirectory
//! `tzreewin`. A relative or empty value is ignored (XDG base directory rules), so is a
//! relative `HOME`.
//!
//! The functions with arguments are the pure choice (tested with every combination); the
//! `*_from_env` functions read the process environment.

use std::ffi::OsString;
use std::path::PathBuf;

/// `base/tzreewin`, `base` being the XDG variable if it is an absolute path, else
/// `$HOME/fallback` (`HOME` also absolute).
fn dir(xdg: Option<OsString>, home: Option<OsString>, fallback: &str) -> Option<PathBuf> {
    let absolute = |v: Option<OsString>| v.map(PathBuf::from).filter(|p| p.is_absolute());
    let base = absolute(xdg).or_else(|| Some(absolute(home)?.join(fallback)))?;
    Some(base.join("tzreewin"))
}

/// The configuration directory `.../tzreewin` from the values of `XDG_CONFIG_HOME` and `HOME`.
pub fn config_dir(xdg_config_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    dir(xdg_config_home, home, ".config")
}

/// The cache directory `.../tzreewin` from the values of `XDG_CACHE_HOME` and `HOME`.
pub fn cache_dir(xdg_cache_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    dir(xdg_cache_home, home, ".cache")
}

/// The state directory `.../tzreewin` from the values of `XDG_STATE_HOME` and `HOME`.
pub fn state_dir(xdg_state_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    dir(xdg_state_home, home, ".local/state")
}

/// [`config_dir`] of this process's environment.
pub fn config_dir_from_env() -> Option<PathBuf> {
    config_dir(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
}

/// [`cache_dir`] of this process's environment.
pub fn cache_dir_from_env() -> Option<PathBuf> {
    cache_dir(std::env::var_os("XDG_CACHE_HOME"), std::env::var_os("HOME"))
}

/// [`state_dir`] of this process's environment.
pub fn state_dir_from_env() -> Option<PathBuf> {
    state_dir(std::env::var_os("XDG_STATE_HOME"), std::env::var_os("HOME"))
}
