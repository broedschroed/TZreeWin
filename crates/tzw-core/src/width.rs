// SPDX-License-Identifier: GPL-3.0-or-later

//! Terminal column widths of characters, shared by the renderer (the
//! character grid) and the viewer layout (Wrap mode, horizontal limits).

/// Terminal columns of `c`: 0 for combining marks and other zero-width
/// characters, 2 for East Asian wide / fullwidth characters and common
/// emoji, 1 otherwise. A conservative table, not full Unicode
/// `EastAsianWidth`: rare wide characters outside the listed blocks count
/// as 1.
pub fn char_width(c: char) -> usize {
    let u = c as u32;
    if u < 0x300 {
        return 1;
    }
    let zero = matches!(u,
        0x0300..=0x036F | 0x0483..=0x0489 | 0x0591..=0x05BD | 0x0610..=0x061A
        | 0x064B..=0x065F | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064
        | 0x20D0..=0x20FF | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F | 0xFEFF
        | 0xE0100..=0xE01EF);
    if zero {
        return 0;
    }
    let wide = matches!(u,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF | 0xA000..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F300..=0x1F64F
        | 0x1F900..=0x1F9FF | 0x20000..=0x3FFFD);
    if wide {
        2
    } else {
        1
    }
}

/// Terminal columns of `s` (control characters count as 1).
pub fn str_width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}
