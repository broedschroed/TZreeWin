// SPDX-License-Identifier: GPL-3.0-or-later

//! Case change of a file name for Tab / Ctrl-Tab in the rename line.

/// The case a name is changed to; Tab goes through them in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseState {
    Upper,
    Lower,
    /// Each word capitalised.
    Words,
    /// The name as it was.
    Keep,
}

impl CaseState {
    /// The state after this one (Upper, Lower, Words, Keep, Upper, ...).
    pub fn next(self) -> CaseState {
        match self {
            CaseState::Upper => CaseState::Lower,
            CaseState::Lower => CaseState::Words,
            CaseState::Words => CaseState::Keep,
            CaseState::Keep => CaseState::Upper,
        }
    }
}

/// The part of the name that is changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    All,
    /// The text after the last period, unless the period is the first or
    /// the last character.
    Extension,
}

fn change(text: &str, state: CaseState) -> String {
    match state {
        CaseState::Keep => text.to_owned(),
        CaseState::Upper => text.to_uppercase(),
        CaseState::Lower => text.to_lowercase(),
        CaseState::Words => {
            let mut out = String::with_capacity(text.len());
            let mut start = true;
            for c in text.chars() {
                if start {
                    out.extend(c.to_uppercase());
                } else {
                    out.extend(c.to_lowercase());
                }
                start = !c.is_alphanumeric();
            }
            out
        }
    }
}

/// `name` with `part` changed to `state`.
pub fn recase(name: &str, part: Part, state: CaseState) -> String {
    match part {
        Part::All => change(name, state),
        Part::Extension => match name.rfind('.') {
            Some(i) if i > 0 && i + 1 < name.len() => {
                format!("{}{}", &name[..=i], change(&name[i + 1..], state))
            }
            _ => name.to_owned(),
        },
    }
}

/// The Tab / Ctrl-Tab state of an open rename line: the text the case is
/// changed from and what the two keys have done to it so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CaseEdit {
    /// False if the name is not valid UTF-8 (the line holds a lossy copy).
    pub utf8: bool,
    original: String,
    name: Option<CaseState>,
    ext: Option<CaseState>,
    /// What the keys put into the line last; other text was typed.
    shown: String,
}

impl CaseEdit {
    pub fn new(original: &str, utf8: bool) -> CaseEdit {
        CaseEdit {
            utf8,
            original: original.to_owned(),
            name: None,
            ext: None,
            shown: original.to_owned(),
        }
    }

    /// Tab (`ext` false) or Ctrl-Tab: the new text of the line, whose
    /// current text is `line`.
    pub fn press(&mut self, line: &str, ext: bool) -> String {
        if line != self.shown {
            *self = CaseEdit::new(line, self.utf8);
        }
        let step = |s: Option<CaseState>| Some(s.map_or(CaseState::Upper, CaseState::next));
        if ext {
            self.ext = step(self.ext);
        } else {
            self.name = step(self.name);
        }
        let mut text = self.original.clone();
        if let Some(s) = self.name {
            text = recase(&text, Part::All, s);
        }
        if let Some(s) = self.ext {
            text = recase(&text, Part::Extension, s);
        }
        self.shown = text.clone();
        text
    }
}
