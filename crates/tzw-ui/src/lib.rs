// SPDX-License-Identifier: GPL-3.0-or-later

//! TZreeWin user interface.

pub mod colors;
pub mod crash;
pub mod grid;
#[cfg(feature = "gtk")]
pub mod gtk;
pub mod history;
pub mod launch;
pub mod manual;
pub mod paint;
pub mod platform;
pub mod render;
pub mod session;
pub mod settings;
