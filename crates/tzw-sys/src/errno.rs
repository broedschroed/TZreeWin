// SPDX-License-Identifier: GPL-3.0-or-later

//! The `errno` of the calling thread.

#[cfg(target_os = "linux")]
mod imp {
    /// Sets `errno` of this thread to 0: for C functions that report an error
    /// only there (`readdir`, `mktime`).
    pub fn clear_errno() {
        // SAFETY: errno is a thread-local int.
        unsafe { *libc::__errno_location() = 0 };
    }
}

#[cfg(target_os = "macos")]
mod imp {
    pub fn clear_errno() {
        // SAFETY: errno is a thread-local int.
        unsafe { *libc::__error() = 0 };
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use imp::*;
