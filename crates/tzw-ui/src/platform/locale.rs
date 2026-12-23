// SPDX-License-Identifier: GPL-3.0-or-later

//! The language the system speaks, for the choice of the manual's language. Linux: the first
//! non-empty of `LC_ALL`, `LC_MESSAGES` and `LANG`.

use std::ffi::OsString;

/// The first non-empty of the three locale variables (the pure choice).
pub fn system_language_of(
    lc_all: Option<OsString>,
    lc_messages: Option<OsString>,
    lang: Option<OsString>,
) -> Option<OsString> {
    [lc_all, lc_messages, lang]
        .into_iter()
        .flatten()
        .find(|v| !v.is_empty())
}

/// The system's language setting as a locale name (`de_DE.UTF-8`), `None` if there is none.
pub fn system_language() -> Option<OsString> {
    let env = std::env::var_os;
    system_language_of(env("LC_ALL"), env("LC_MESSAGES"), env("LANG"))
}
