// SPDX-License-Identifier: GPL-3.0-or-later

//! The manual: a PDF built into the program (`docs/handbuch/`, made by
//! `packaging/handbuch.sh`), written to the cache directory for the PDF
//! viewer.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const PDF: &[u8] = include_bytes!("../../../docs/handbuch/TZreeWin-Handbuch.pdf");

/// `$XDG_CACHE_HOME/tzreewin/...` (default `~/.cache`); relative or empty
/// values are ignored (XDG base directory rules).
pub fn cache_file(xdg_cache_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let absolute = |v: Option<OsString>| v.map(PathBuf::from).filter(|p| p.is_absolute());
    let base = absolute(xdg_cache_home).or_else(|| Some(absolute(home)?.join(".cache")))?;
    Some(base.join("tzreewin/TZreeWin-Handbuch.pdf"))
}

/// Makes `file` hold the manual of this version.
pub fn put(file: &Path) -> io::Result<()> {
    if fs::read(file).is_ok_and(|old| old == PDF) {
        return Ok(());
    }
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    // In one step: a viewer may have the old one open.
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(format!(".tmp{}", std::process::id()));
    let written = fs::write(&tmp, PDF).and_then(|()| fs::rename(&tmp, file));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}
