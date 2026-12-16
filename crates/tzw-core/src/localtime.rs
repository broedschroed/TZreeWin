// SPDX-License-Identifier: GPL-3.0-or-later

//! The time zone file times and the clock are shown in.
//!
//! The file windows, the date filter, `TODAY` and the date the filter line
//! suggests all take the calendar date and the time of day from one
//! [`Zone`], so a file shown as 16.12. 00:30 matches `=2026-12-16`.
//! [`Zone::Local`] asks the C library for the offset of each moment, so a
//! file from the summer gets the summer offset even in the winter.

use crate::filter::Date;
use std::time::SystemTime;

/// Where calendar dates and times of day are taken from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    /// The system's time zone (`TZ`, `/etc/localtime`); the offset (summer
    /// time or not) is worked out for each moment on its own.
    Local,
    /// A fixed offset east of UTC, in seconds (UTC, tests).
    Fixed(i64),
}

impl Default for Zone {
    /// UTC: deterministic. The program itself uses [`Zone::Local`].
    fn default() -> Zone {
        Zone::UTC
    }
}

impl Zone {
    pub const UTC: Zone = Zone::Fixed(0);

    /// Offset east of UTC in seconds at the moment `secs` (seconds since
    /// 1970). [`Zone::Local`] falls back to 0 if the C library cannot
    /// express the moment.
    pub fn offset_at(self, secs: i64) -> i64 {
        match self {
            Zone::Fixed(o) => o,
            Zone::Local => local_offset(secs).unwrap_or(0),
        }
    }

    /// Seconds since 1970 of `t` as a wall clock in this zone shows them
    /// (the date is `div_euclid(86_400)`, the time of day the rest).
    pub fn wall_secs(self, t: SystemTime) -> i64 {
        let s = unix_secs(t);
        s.saturating_add(self.offset_at(s))
    }

    /// Calendar date of `t` in this zone.
    pub fn date(self, t: SystemTime) -> Date {
        Date::from_days(self.wall_secs(t).div_euclid(86_400))
    }

    /// The current date in this zone.
    pub fn today(self) -> Date {
        self.date(SystemTime::now())
    }
}

/// Whole seconds since 1970 of `t`, rounded down (also before 1970).
pub fn unix_secs(t: SystemTime) -> i64 {
    match t.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX / 2),
        Err(e) => {
            let d = e.duration();
            let s = i64::try_from(d.as_secs()).unwrap_or(i64::MAX / 2);
            -s - i64::from(d.subsec_nanos() > 0)
        }
    }
}

/// UTC offset of the local time zone at `secs`; `None` if the C library
/// cannot express that moment.
fn local_offset(secs: i64) -> Option<i64> {
    let t = libc::time_t::try_from(secs).ok()?;
    // SAFETY: a plain C struct of integers (and a pointer that may be
    // null); all-zero bytes are a valid value.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are to live locals of the right types.
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return None;
    }
    // `c_long` is `i64` here but `i32` on 32-bit targets.
    #[allow(clippy::useless_conversion)]
    Some(i64::from(tm.tm_gmtoff))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_fixed_offset_moves_the_date() {
        // 2026-12-15 23:30 UTC = 2026-12-16 00:30 at UTC+1.
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_797_377_400);
        let d = |y, m, d| Date { y, m, d };
        assert_eq!(Zone::UTC.date(t), d(2026, 12, 15));
        assert_eq!(Zone::Fixed(3600).date(t), d(2026, 12, 16));
        assert_eq!(Zone::Fixed(-3600).date(t), d(2026, 12, 15));
    }

    #[test]
    fn seconds_before_1970_round_down() {
        let t = SystemTime::UNIX_EPOCH - Duration::from_millis(500);
        assert_eq!(unix_secs(t), -1);
        assert_eq!(
            Zone::UTC.date(t),
            Date {
                y: 1969,
                m: 12,
                d: 31
            }
        );
    }
}
