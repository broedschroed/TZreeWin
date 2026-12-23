// SPDX-License-Identifier: GPL-3.0-or-later

//! The places where the user interface depends on the operating system: where the program's
//! files live, which language the system speaks, which terminals and runners exist, what an
//! executable looks like, how keys arrive and which font is the default. Everything else in
//! this crate is the same on every system.
//!
//! Linux and macOS variants exist where the systems differ (`cfg(target_os)`); everything else
//! is shared. Each function is the one place a system-specific choice is made; the callers (`launch`, `manual`, `history`, `crash`, `gtk`) know no
//! system-specific list or path any more.

pub mod dirs;
#[cfg(feature = "gtk")]
pub mod font;
#[cfg(feature = "gtk")]
pub mod keys;
pub mod locale;
pub mod programs;
pub mod terminal;
