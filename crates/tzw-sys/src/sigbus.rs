// SPDX-License-Identifier: GPL-3.0-or-later

//! The process-wide `SIGBUS` backstop of the viewer's memory maps (J1).
//!
//! A mapped file that another process truncates makes every access to a
//! page past the new end raise `SIGBUS`. For a `BUS_ADRERR` fault inside a
//! registered range, the handler replaces the page by an anonymous zero
//! page (`mmap(MAP_FIXED)`) and the read resumes, returning zeros. Every
//! other fault goes to the previously installed handler (Rust's stack
//! overflow handler) or the default action, unchanged. Ranges are
//! registered in a table of [`SLOTS`] slots.
//!
//! Calling `mmap` in a signal handler is not formally async-signal-safe in
//! POSIX; on Linux it is a plain system call and this is an established
//! technique.

/// Ranges protected at the same time.
pub const SLOTS: usize = 256;

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod imp {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Once, OnceLock};

    use super::SLOTS;

    static STARTS: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
    static LENS: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
    static HIT: [AtomicBool; SLOTS] = [const { AtomicBool::new(false) }; SLOTS];
    static PAGE: AtomicUsize = AtomicUsize::new(4096);
    static PREVIOUS: OnceLock<libc::sigaction> = OnceLock::new();
    static INSTALL: Once = Once::new();

    /// Installs the handler once per process.
    pub fn install() {
        INSTALL.call_once(|| {
            // SAFETY: plain libc calls with valid, zero-initialised structs.
            unsafe {
                let page = libc::sysconf(libc::_SC_PAGESIZE);
                if page > 0 {
                    PAGE.store(page as usize, Ordering::Relaxed);
                }
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = handler as *const () as usize;
                action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
                libc::sigemptyset(&mut action.sa_mask);
                let mut previous: libc::sigaction = std::mem::zeroed();
                if libc::sigaction(libc::SIGBUS, &action, &mut previous) == 0 {
                    let _ = PREVIOUS.set(previous);
                }
            }
        });
    }

    /// Registers a mapped range; `None` if all slots are taken (the size
    /// check still applies then).
    pub fn register(start: usize, len: usize) -> Option<usize> {
        for i in 0..SLOTS {
            if STARTS[i]
                .compare_exchange(0, usize::MAX, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
            {
                HIT[i].store(false, Ordering::Relaxed);
                LENS[i].store(len, Ordering::Release);
                STARTS[i].store(start, Ordering::Release);
                return Some(i);
            }
        }
        None
    }

    /// Frees the slot of a range (before the range is unmapped).
    pub fn unregister(slot: usize) {
        LENS[slot].store(0, Ordering::Release);
        STARTS[slot].store(0, Ordering::Release);
    }

    /// True once a page of the slot's range was replaced.
    pub fn was_hit(slot: usize) -> bool {
        HIT[slot].load(Ordering::Acquire)
    }

    extern "C" fn handler(sig: libc::c_int, info: *mut libc::siginfo_t, ctx: *mut libc::c_void) {
        // SAFETY: the kernel passes a valid siginfo for SA_SIGINFO handlers.
        let (addr, code) = unsafe { ((*info).si_addr() as usize, (*info).si_code) };
        let page = PAGE.load(Ordering::Relaxed);
        // Only "nonexistent physical address" (access past the end of the
        // file) is ours; other bus errors are chained.
        let ours = code == libc::BUS_ADRERR;
        for i in 0..SLOTS {
            if !ours {
                break;
            }
            let start = STARTS[i].load(Ordering::Acquire);
            let len = LENS[i].load(Ordering::Acquire);
            if start == 0 || start == usize::MAX || addr < start || addr - start >= len {
                continue;
            }
            let at = addr & !(page - 1);
            // SAFETY: replaces one page of our own read-only map with a
            // zero page; mmap is a plain system call on Linux.
            let r = unsafe {
                libc::mmap(
                    at as *mut libc::c_void,
                    page,
                    libc::PROT_READ,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED,
                    -1,
                    0,
                )
            };
            if r != libc::MAP_FAILED {
                HIT[i].store(true, Ordering::Release);
                return;
            }
        }
        // Not ours: hand over to the previous handler or the default.
        if let Some(prev) = PREVIOUS.get() {
            let f = prev.sa_sigaction;
            if f != libc::SIG_DFL && f != libc::SIG_IGN {
                // SAFETY: the previous handler was installed with these
                // signatures (SA_SIGINFO decides which).
                unsafe {
                    if prev.sa_flags & libc::SA_SIGINFO != 0 {
                        let f: extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void) =
                            std::mem::transmute(f);
                        f(sig, info, ctx);
                    } else {
                        let f: extern "C" fn(libc::c_int) = std::mem::transmute(f);
                        f(sig);
                    }
                }
                return;
            }
        }
        // Default action: restore it; the faulting access repeats and
        // terminates the process as it would have without us.
        // SAFETY: plain libc call with a zero-initialised struct.
        unsafe {
            let mut dfl: libc::sigaction = std::mem::zeroed();
            dfl.sa_sigaction = libc::SIG_DFL;
            libc::sigaction(libc::SIGBUS, &dfl, std::ptr::null_mut());
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use imp::*;
