// SPDX-License-Identifier: GPL-3.0-or-later

//! The manual, German and English: PDFs built into the program
//! (`docs/handbuch/`, made by `packaging/handbuch.sh`), written to the cache
//! directory for the PDF viewer.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const PDF_DE: &[u8] = include_bytes!("../../../docs/handbuch/TZreeWin-Handbuch.pdf");
const PDF_EN: &[u8] = include_bytes!("../../../docs/handbuch/TZreeWin-Manual.pdf");

/// The language of the manual.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    German,
    English,
}

impl Language {
    /// The name of the copy in the cache directory.
    pub fn file_name(self) -> &'static str {
        match self {
            Language::German => "TZreeWin-Handbuch.pdf",
            Language::English => "TZreeWin-Manual.pdf",
        }
    }

    fn pdf(self) -> &'static [u8] {
        match self {
            Language::German => PDF_DE,
            Language::English => PDF_EN,
        }
    }
}

/// The setting `manual` of the configuration wins; without it the first
/// non-empty of `LC_ALL`, `LC_MESSAGES` and `LANG` decides: German if it
/// starts with `de`, else English.
pub fn language(
    config: Option<Language>,
    lc_all: Option<OsString>,
    lc_messages: Option<OsString>,
    lang: Option<OsString>,
) -> Language {
    config.unwrap_or_else(|| {
        let locale = [lc_all, lc_messages, lang]
            .into_iter()
            .flatten()
            .find(|v| !v.is_empty());
        match locale {
            Some(v) if v.as_encoded_bytes().starts_with(b"de") => Language::German,
            _ => Language::English,
        }
    })
}

/// `$XDG_CACHE_HOME/tzreewin` (default `~/.cache`); relative or empty
/// values are ignored (XDG base directory rules).
pub fn cache_dir(xdg_cache_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let absolute = |v: Option<OsString>| v.map(PathBuf::from).filter(|p| p.is_absolute());
    let base = absolute(xdg_cache_home).or_else(|| Some(absolute(home)?.join(".cache")))?;
    Some(base.join("tzreewin"))
}

/// Makes `file` hold the manual of this version in `language`.
pub fn put(file: &Path, language: Language) -> io::Result<()> {
    let pdf = language.pdf();
    if fs::read(file).is_ok_and(|old| old == pdf) {
        return Ok(());
    }
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    // In one step: a viewer may have the old one open.
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(format!(".tmp{}", std::process::id()));
    let written = fs::write(&tmp, pdf).and_then(|()| fs::rename(&tmp, file));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}
