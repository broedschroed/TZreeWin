// SPDX-License-Identifier: GPL-3.0-or-later

//! The manual, German and English: PDFs built into the program
//! (`docs/handbuch/`, made by `packaging/handbuch.sh`), written to the cache
//! directory for the PDF viewer.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::Path;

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

/// The setting `manual` of the configuration wins; without it the system's language
/// ([`crate::platform::locale::system_language`]) decides: German if it starts with `de`,
/// else English.
pub fn language_of(config: Option<Language>, system: Option<OsString>) -> Language {
    config.unwrap_or_else(|| match system {
        Some(v) if v.as_encoded_bytes().starts_with(b"de") => Language::German,
        _ => Language::English,
    })
}

/// [`language_of`] with the system's language chosen from the three locale variables
/// (`LC_ALL`, `LC_MESSAGES`, `LANG`: the first non-empty one).
pub fn language(
    config: Option<Language>,
    lc_all: Option<OsString>,
    lc_messages: Option<OsString>,
    lang: Option<OsString>,
) -> Language {
    language_of(
        config,
        crate::platform::locale::system_language_of(lc_all, lc_messages, lang),
    )
}

/// `$XDG_CACHE_HOME/tzreewin` (default `~/.cache`); relative or empty
/// values are ignored (XDG base directory rules;
/// [`crate::platform::dirs::cache_dir`]).
pub use crate::platform::dirs::cache_dir;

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
