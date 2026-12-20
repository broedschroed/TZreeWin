// SPDX-License-Identifier: GPL-3.0-or-later

//! Viewer keys (manual 3.8.1 to 3.8.5) and its two prompts: the search
//! string (3.8.4) and Offset (3.8.3). `docs/keymap-v1.md` lists the same
//! keys for humans; keep both in sync.

use super::layout;
use super::search::SearchSpec;
use super::{Mode, Viewer};
use crate::app::prompt::{edit_line, history_key};
use crate::input::{History, InputLine};
use crate::keys::{Key, KeyCode};

/// What the App has to do after a viewer key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Redraw,
    Beep,
    /// Leave the viewer (Esc, Q).
    Close,
    /// Copy (or append) text to the clipboard (F4 / F5 in Line mode).
    Copy {
        text: String,
        append: bool,
    },
    /// The hex editor wrote to the viewed file in place: its entry in the
    /// tree (size, time) is to be read again.
    Written,
}

/// Where a search started from the prompt begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchFrom {
    /// Find: forward from the beginning of the file.
    FileStart,
    /// Backward: backward from the end of the file.
    FileEnd,
    /// `/`, S, F9: forward from the top of the page.
    PageTop,
    /// `\`: backward from the bottom of the page.
    PageBottom,
}

impl SearchFrom {
    fn forward(self) -> bool {
        matches!(self, SearchFrom::FileStart | SearchFrom::PageTop)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptKind {
    Search(SearchFrom),
    /// Line number or offset.
    Offset,
}

/// An open viewer prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewerPrompt {
    pub kind: PromptKind,
    pub line: InputLine,
}

const NOT_IN_V1: &str = "not available in this version";

fn plain(k: Key) -> bool {
    !k.mods.ctrl && !k.mods.alt && !k.mods.shift
}

fn is(k: Key, code: KeyCode) -> bool {
    k.code == code && plain(k)
}

impl Viewer {
    /// Label of the open prompt.
    pub fn prompt_label(&self) -> Option<String> {
        let p = self.prompt.as_ref()?;
        Some(match p.kind {
            PromptKind::Search(from) => {
                let st = &self.search;
                format!(
                    "Search {} ({}, {}, {}):",
                    if from.forward() { "↓" } else { "↑" },
                    st.kind.name(),
                    if st.case_insensitive {
                        "any case"
                    } else {
                        "case sensitive"
                    },
                    if st.page_hits {
                        "pages of hits"
                    } else {
                        "each hit"
                    }
                )
            }
            PromptKind::Offset if self.mode.is_text() => "Line (or 0x offset):".into(),
            PromptKind::Offset => "Offset (hex):".into(),
        })
    }

    /// Key hints for the open prompt.
    pub fn prompt_hint(&self) -> Option<&'static str> {
        Some(match self.prompt.as_ref()?.kind {
            PromptKind::Search(_) => {
                "Enter search (empty clears)  Esc cancel  F2 case  F4 text/hex/unicode  F8 hits  F3 Up Down history"
            }
            PromptKind::Offset => "Enter go  Esc cancel",
        })
    }

    /// Handles a key. `history` is the viewer search history.
    pub fn handle_key(&mut self, k: Key, history: &mut History) -> Vec<Outcome> {
        self.message = None;
        if self.edit.is_some() {
            return self.edit_key(k);
        }
        if self.prompt.is_some() {
            return self.prompt_key(k, history);
        }
        // Any key stops pending work; Esc only stops it, other keys then
        // do their own job.
        if self.pending.take().is_some() && is(k, KeyCode::Esc) {
            self.message = Some("Stopped".into());
            return vec![Outcome::Redraw];
        }
        let out = self.command_key(k, history);
        // Line mode shows the line number of the highlighted row: index up
        // to it, bounded in time (the timer continues).
        if self.line_mode && self.pending.is_none() {
            self.work(&mut super::deadline(super::KEY_TIME));
        }
        if self.changed_on_disk() && self.message.is_none() && self.prompt.is_none() {
            self.message = Some("File changed on disk - F3 reloads".into());
        }
        out
    }

    fn command_key(&mut self, k: Key, history: &mut History) -> Vec<Outcome> {
        let m = k.mods;
        let redraw = vec![Outcome::Redraw];
        // Digits: bookmarks, percent jumps (Shift-Numpad), Offset.
        if let KeyCode::Char(c @ '0'..='9') = k.code {
            let d = c as u8 - b'0';
            if m.ctrl && !m.alt {
                self.set_bookmark(d);
                self.message = Some(format!("Bookmark {d} set"));
                return redraw;
            }
            if m.alt && !m.ctrl {
                if self.goto_bookmark(d) {
                    return redraw;
                }
                self.message = Some(format!("Bookmark {d} is not set"));
                return vec![Outcome::Beep, Outcome::Redraw];
            }
            if m.shift && d > 0 {
                self.goto_percent(d as usize * 10);
                return redraw;
            }
            if !m.shift {
                self.open_prompt(PromptKind::Offset, history);
                if let Some(p) = self.prompt.as_mut() {
                    p.line.insert(c);
                }
                return redraw;
            }
            return Vec::new();
        }
        let ctrl = m.ctrl && !m.alt;
        match k.code {
            KeyCode::Esc if plain(k) => return vec![Outcome::Close],
            KeyCode::Up if plain(k) => self.line_up(),
            KeyCode::Down if plain(k) => self.line_down(),
            KeyCode::Up | KeyCode::Down if ctrl => {
                if !self.line_mode {
                    return Vec::new();
                }
                self.scroll_keep_line(k.code == KeyCode::Down);
            }
            KeyCode::PgUp if plain(k) => self.page_up(),
            KeyCode::PgDn if plain(k) => self.page_down(),
            KeyCode::PgUp | KeyCode::PgDn if ctrl => {
                if !self.line_mode {
                    return Vec::new();
                }
                self.page_keep_line(k.code == KeyCode::PgDn);
            }
            KeyCode::Home if plain(k) => self.home(),
            KeyCode::End if plain(k) => self.end(),
            KeyCode::Home | KeyCode::End if ctrl => self.hscroll_edge(k.code == KeyCode::End),
            KeyCode::Left if plain(k) => self.hscroll(-2),
            KeyCode::Right if plain(k) => self.hscroll(2),
            KeyCode::Left if ctrl => self.hscroll(-20),
            KeyCode::Right if ctrl => self.hscroll(20),
            KeyCode::Center if plain(k) => {
                if self.line_mode {
                    self.center_line();
                } else {
                    self.goto_percent(50);
                }
            }
            KeyCode::Tab if plain(k) => {
                if !self.mode.is_text() {
                    self.message = Some("Tab width: Alpha and Wrap modes only".into());
                    return vec![Outcome::Beep, Outcome::Redraw];
                }
                self.cycle_tab_width();
                self.message = Some(format!("Tab width {}", self.tab));
            }
            KeyCode::F(3) if plain(k) => match self.reload() {
                Ok(()) => self.message = Some("Reloaded".into()),
                Err(e) => {
                    self.message = Some(format!("Cannot reload: {e}"));
                    return vec![Outcome::Beep, Outcome::Redraw];
                }
            },
            KeyCode::F(4) | KeyCode::F(5) if plain(k) => {
                let append = k.code == KeyCode::F(5);
                if !self.line_mode {
                    return self.deferred("Gather");
                }
                let off = self.cursor_offset();
                let text = self.charset().decode_text(layout::line_at(&self.src, off));
                self.message = Some(if append {
                    "Line appended to the clipboard".into()
                } else {
                    "Line copied to the clipboard".into()
                });
                return vec![Outcome::Copy { text, append }, Outcome::Redraw];
            }
            KeyCode::F(8) if plain(k) => {
                self.search.page_hits = !self.search.page_hits;
                self.message = Some(if self.search.page_hits {
                    "Search advances by pages of hits".into()
                } else {
                    "Search stops at each hit".into()
                });
            }
            KeyCode::F(9) if plain(k) => {
                self.open_prompt(PromptKind::Search(SearchFrom::PageTop), history)
            }
            KeyCode::F(3) if ctrl => return self.deferred("Auto reload"),
            KeyCode::F(2..=7) if k.mods.shift && !m.ctrl && !m.alt => {
                return self.deferred("Auto-scroll")
            }
            KeyCode::Char('c' | 'C') if !m.alt && !ctrl => return self.cycle_charset(m.shift),
            KeyCode::Char(c) if !m.alt => return self.char_key(c, ctrl, history),
            _ => return Vec::new(),
        }
        redraw
    }

    fn char_key(&mut self, c: char, ctrl: bool, history: &mut History) -> Vec<Outcome> {
        let redraw = vec![Outcome::Redraw];
        let c = c.to_ascii_lowercase();
        if ctrl {
            if c == 's' {
                return self.toggle_search_strings();
            }
            return Vec::new();
        }
        match c {
            'q' => return vec![Outcome::Close],
            'a' => self.toggle_mode(Mode::Alpha),
            'd' => self.toggle_mode(Mode::Dump),
            'h' => self.toggle_mode(Mode::Hex),
            'j' => self.toggle_mode(Mode::Junk),
            'w' => self.toggle_mode(Mode::Wrap),
            'l' => {
                if !self.set_line_mode(!self.line_mode) {
                    self.message = Some("Line: Alpha and Wrap modes only".into());
                    return vec![Outcome::Beep, Outcome::Redraw];
                }
            }
            'm' => {
                let on = !self.mask;
                self.set_mask(on);
            }
            'r' => {
                let on = !self.ruler;
                self.set_ruler(on);
            }
            'o' => self.open_prompt(PromptKind::Offset, history),
            'f' => self.open_prompt(PromptKind::Search(SearchFrom::FileStart), history),
            'b' => self.open_prompt(PromptKind::Search(SearchFrom::FileEnd), history),
            's' | '/' => self.open_prompt(PromptKind::Search(SearchFrom::PageTop), history),
            '\\' => self.open_prompt(PromptKind::Search(SearchFrom::PageBottom), history),
            '+' => return self.continue_search(true),
            '-' => return self.continue_search(false),
            ' ' => return self.continue_search(self.search.forward),
            'e' if self.mode == Mode::Hex => return self.start_edit(),
            'e' => return self.deferred("Edit"),
            'g' => return self.deferred("Gather"),
            'x' => return self.deferred("eXecute"),
            _ => return Vec::new(),
        }
        redraw
    }

    /// `C` / Shift-C.
    fn cycle_charset(&mut self, backward: bool) -> Vec<Outcome> {
        if self.shown.is_some() {
            self.message = Some("An archive listing is always UTF-8".into());
            return vec![Outcome::Beep, Outcome::Redraw];
        }
        let now = self.charset();
        self.set_charset(if backward { now.prev() } else { now.next() });
        vec![Outcome::Redraw]
    }

    fn deferred(&mut self, what: &str) -> Vec<Outcome> {
        self.message = Some(format!("{what}: {NOT_IN_V1}"));
        vec![Outcome::Beep, Outcome::Redraw]
    }

    fn open_prompt(&mut self, kind: PromptKind, history: &mut History) {
        history.end_browse();
        self.prompt = Some(ViewerPrompt {
            kind,
            line: InputLine::default(),
        });
    }

    /// Ctrl-Search: swaps the two most recent search strings.
    fn toggle_search_strings(&mut self) -> Vec<Outcome> {
        match self.search.previous.take() {
            Some(prev) => {
                let cur = self.search.spec.replace(prev);
                self.search.previous = cur;
                self.search.hit = None;
                let text = self
                    .search
                    .spec
                    .as_ref()
                    .map(|s| s.text.clone())
                    .unwrap_or_default();
                self.message = Some(format!("Search string: {text}"));
                vec![Outcome::Redraw]
            }
            None => {
                self.message = Some("No previous search string".into());
                vec![Outcome::Beep, Outcome::Redraw]
            }
        }
    }

    /// `+`, `-`, Space: continue the search.
    fn continue_search(&mut self, forward: bool) -> Vec<Outcome> {
        if self.search.spec.is_none() {
            self.message = Some("No search string (F, B, / or \\ starts a search)".into());
            return vec![Outcome::Beep, Outcome::Redraw];
        }
        let page_hits = self.search.page_hits;
        let from = match (self.search.hit, forward) {
            (Some(_), true) if page_hits => self.page_end(),
            (Some((s, _)), true) => s + 1,
            (Some(_), false) if page_hits => self.top,
            (Some((s, _)), false) => s,
            (None, true) => self.top,
            (None, false) => self.page_end(),
        };
        self.start_search(from, forward);
        vec![Outcome::Redraw]
    }

    fn prompt_key(&mut self, k: Key, history: &mut History) -> Vec<Outcome> {
        let Some(kind) = self.prompt.as_ref().map(|p| p.kind) else {
            return Vec::new();
        };
        let redraw = vec![Outcome::Redraw];
        if is(k, KeyCode::Esc) {
            self.prompt = None;
            return redraw;
        }
        if is(k, KeyCode::Enter) {
            return self.prompt_enter(kind, history);
        }
        if let PromptKind::Search(_) = kind {
            if is(k, KeyCode::F(2)) {
                self.search.case_insensitive = !self.search.case_insensitive;
                return redraw;
            }
            if is(k, KeyCode::F(4)) {
                self.search.kind = self.search.kind.next();
                return redraw;
            }
            if is(k, KeyCode::F(8)) {
                self.search.page_hits = !self.search.page_hits;
                return redraw;
            }
            if let Some(entry) = history_key(history, k) {
                return match (entry, self.prompt.as_mut()) {
                    (Some(s), Some(p)) => {
                        p.line.set(&s);
                        redraw
                    }
                    _ => vec![Outcome::Beep],
                };
            }
        }
        if let Some(p) = self.prompt.as_mut() {
            if edit_line(&mut p.line, k) {
                return redraw;
            }
        }
        Vec::new()
    }

    fn prompt_enter(&mut self, kind: PromptKind, history: &mut History) -> Vec<Outcome> {
        let text = self
            .prompt
            .as_ref()
            .map(|p| p.line.text.clone())
            .unwrap_or_default();
        match kind {
            PromptKind::Search(from) => {
                if text.is_empty() {
                    self.prompt = None;
                    self.search.spec = None;
                    self.search.hit = None;
                    self.message = Some("Search cleared".into());
                    return vec![Outcome::Redraw];
                }
                let spec = match SearchSpec::parse_in(
                    &text,
                    self.search.kind,
                    self.search.case_insensitive,
                    self.charset(),
                ) {
                    Ok(s) => s,
                    Err(e) => {
                        self.message = Some(e);
                        return vec![Outcome::Beep, Outcome::Redraw];
                    }
                };
                self.prompt = None;
                history.push(&text);
                if self.search.spec.as_ref() != Some(&spec) {
                    self.search.previous = self.search.spec.take();
                }
                self.search.spec = Some(spec);
                self.search.hit = None;
                let start = match from {
                    SearchFrom::FileStart => 0,
                    SearchFrom::FileEnd => self.src.len(),
                    SearchFrom::PageTop => self.top,
                    SearchFrom::PageBottom => self.page_end(),
                };
                self.start_search(start, from.forward());
                vec![Outcome::Redraw]
            }
            PromptKind::Offset => {
                let t = text.trim();
                if t.is_empty() {
                    self.prompt = None;
                    return vec![Outcome::Redraw];
                }
                match parse_target(t, self.mode) {
                    Some(Target::Line(n)) => {
                        self.prompt = None;
                        self.start_goto_line(n);
                    }
                    Some(Target::Offset(o)) => {
                        self.prompt = None;
                        self.goto_offset(o);
                    }
                    None => {
                        self.message = Some(format!("Invalid line number or offset: {t}"));
                        return vec![Outcome::Beep, Outcome::Redraw];
                    }
                }
                vec![Outcome::Redraw]
            }
        }
    }

    /// Stops pending work without a message (the App leaving the viewer).
    pub fn stop(&mut self) {
        self.pending = None;
    }
}

enum Target {
    Line(u64),
    Offset(usize),
}

/// Offset prompt input (ruling, the manual does not say): in Alpha and
/// Wrap a decimal line number, or a hex offset with `0x` / `$`; in the
/// other modes a hex offset (`0x`, `$` or a trailing `h` allowed).
fn parse_target(t: &str, mode: Mode) -> Option<Target> {
    let hex = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .or_else(|| t.strip_prefix('$'));
    if let Some(h) = hex {
        return usize::from_str_radix(h, 16).ok().map(Target::Offset);
    }
    if mode.is_text() {
        return t.parse::<u64>().ok().map(Target::Line);
    }
    let h = t.strip_suffix(['h', 'H']).unwrap_or(t);
    usize::from_str_radix(h, 16).ok().map(Target::Offset)
}
