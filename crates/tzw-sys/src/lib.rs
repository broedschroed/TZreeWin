// SPDX-License-Identifier: GPL-3.0-or-later

//! The system-call layer of TZreeWin: everything that talks to the operating
//! system through `libc` (descriptors and names, no-replace renames, durability,
//! mounts, free space, errno, the targets of permission and date changes, the
//! hex editor's write open, the viewer's SIGBUS backstop, the archive opens).
//! The other crates call these functions.
//!
//! Each module holds the code of one operating system in an `imp` module and
//! re-exports it. Linux and macOS are written; a module may differ in what it can promise on
//! each system (the safety survey lists the differences).

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("TZreeWin supports Linux and macOS");

pub mod at;
pub mod durable;
pub mod errno;
pub mod fd;
pub mod mounts;
pub mod noreplace;
pub mod sigbus;
pub mod space;
pub mod stat;
pub mod target;
pub mod write_open;

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use fd::{Dir, Loc};
pub use stat::Stat;
