// SPDX-License-Identifier: GPL-3.0-or-later

//! The character set the viewer reads text in (`C`): UTF-8, Latin-1 or
//! Windows-1252.

use super::layout::oem_glyph;

/// The characters of the bytes 80..9F in Windows-1252; `\0` where the byte
/// has none.
const CP1252_C1: [char; 32] = [
    '€', '\0', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\0', 'Ž', '\0', //
    '\0', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\0', 'ž', 'Ÿ',
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Charset {
    #[default]
    Utf8,
    Latin1,
    Windows1252,
}

impl Charset {
    pub fn next(self) -> Charset {
        match self {
            Charset::Utf8 => Charset::Latin1,
            Charset::Latin1 => Charset::Windows1252,
            Charset::Windows1252 => Charset::Utf8,
        }
    }

    pub fn prev(self) -> Charset {
        self.next().next()
    }

    pub fn name(self) -> &'static str {
        match self {
            Charset::Utf8 => "UTF-8",
            Charset::Latin1 => "Latin-1",
            Charset::Windows1252 => "Windows-1252",
        }
    }

    /// The character of a byte in a single-byte set (for UTF-8: of an ASCII
    /// byte, else the Latin-1 one). Controls stay controls.
    pub(crate) fn decode(self, b: u8) -> char {
        match (self, b) {
            (Charset::Windows1252, 0x80..=0x9F) => match CP1252_C1[(b - 0x80) as usize] {
                '\0' => char::from(b),
                c => c,
            },
            _ => char::from(b),
        }
    }

    /// What a byte looks like on screen in the character columns and, in a
    /// single-byte set, in text. UTF-8 shows the OEM glyphs.
    pub(crate) fn glyph(self, b: u8) -> char {
        if self == Charset::Utf8 {
            return oem_glyph(b);
        }
        match self.decode(b) {
            c if c.is_control() => oem_glyph(b),
            // A soft hyphen takes no column of its own.
            '\u{AD}' => '-',
            c => c,
        }
    }

    /// The text of `bytes`, for the clipboard.
    pub(crate) fn decode_text(self, bytes: &[u8]) -> String {
        match self {
            Charset::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
            _ => bytes.iter().map(|&b| self.decode(b)).collect(),
        }
    }

    /// The bytes of `c`, if the set has it.
    pub(crate) fn encode(self, c: char) -> Option<Vec<u8>> {
        match self {
            Charset::Utf8 => Some(c.to_string().into_bytes()),
            Charset::Latin1 => u8::try_from(c).ok().map(|b| vec![b]),
            Charset::Windows1252 => (0..=u8::MAX)
                .find(|&b| self.decode(b) == c)
                .map(|b| vec![b]),
        }
    }
}
