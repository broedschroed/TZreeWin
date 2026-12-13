// SPDX-License-Identifier: GPL-3.0-or-later

//! The color of every area (manual 3.7.8): the scheme, its file
//! `~/.config/tzreewin/colors` and the keys of the Ctrl-F10 screen.
//!
//! A color of an area can be left open ("inherit"): the area below shows
//! through, so the delivered scheme needs only one background.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;

use tzw_core::keys::{Key, KeyCode};

use crate::grid::{Color, Palette, Style};

/// The colors F5 and F6 go through.
pub const CHOICES: [(&str, Color); 18] = [
    ("Black", Color::rgb(0x00, 0x00, 0x00)),
    ("Dark blue", Color::rgb(0x00, 0x00, 0x80)),
    ("Blue", Color::rgb(0x00, 0x00, 0xaa)),
    ("Green", Color::rgb(0x00, 0xaa, 0x00)),
    ("Cyan", Color::rgb(0x00, 0xaa, 0xaa)),
    ("Red", Color::rgb(0xaa, 0x00, 0x00)),
    ("Magenta", Color::rgb(0xaa, 0x00, 0xaa)),
    ("Brown", Color::rgb(0xaa, 0x55, 0x00)),
    ("Light gray", Color::rgb(0xaa, 0xaa, 0xaa)),
    ("Off white", Color::rgb(0xe6, 0xe6, 0xe6)),
    ("Dark gray", Color::rgb(0x55, 0x55, 0x55)),
    ("Bright blue", Color::rgb(0x55, 0x55, 0xff)),
    ("Bright green", Color::rgb(0x55, 0xff, 0x55)),
    ("Bright cyan", Color::rgb(0x55, 0xff, 0xff)),
    ("Bright red", Color::rgb(0xff, 0x55, 0x55)),
    ("Bright magenta", Color::rgb(0xff, 0x55, 0xff)),
    ("Yellow", Color::rgb(0xff, 0xff, 0x55)),
    ("White", Color::rgb(0xff, 0xff, 0xff)),
];

const DARK_BLUE: Color = CHOICES[1].1;
const OFF_WHITE: Color = CHOICES[9].1;
const LIGHT_GRAY: Color = CHOICES[8].1;
const CYAN: Color = CHOICES[13].1;
const RED: Color = CHOICES[14].1;
const YELLOW: Color = CHOICES[16].1;
const WHITE: Color = CHOICES[17].1;

/// An area with colors of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    General,
    Border,
    Title,
    Keys,
    Dir,
    Tree,
    File,
    Global,
    Bar,
    Tag,
    Alert,
    History,
    View,
    Hit,
    OtherHit,
}

/// In the order of the screen.
pub const ITEMS: [Item; 15] = [
    Item::General,
    Item::Border,
    Item::Title,
    Item::Keys,
    Item::Dir,
    Item::Tree,
    Item::File,
    Item::Global,
    Item::Bar,
    Item::Tag,
    Item::Alert,
    Item::History,
    Item::View,
    Item::Hit,
    Item::OtherHit,
];

impl Item {
    /// The name in the file and on the screen.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Item::General => ("general", "General text"),
            Item::Border => ("frames", "Frames"),
            Item::Title => ("titles", "Titles and labels"),
            Item::Keys => ("keys", "Command keys"),
            Item::Dir => ("dir", "Directory window"),
            Item::Tree => ("tree", "Tree lines"),
            Item::File => ("file", "File window"),
            Item::Global => ("global", "Branch/Showall/Global"),
            Item::Bar => ("bar", "Highlight bar"),
            Item::Tag => ("tag", "Tagged files"),
            Item::Alert => ("alert", "Filter and errors"),
            Item::History => ("history", "History and lists"),
            Item::View => ("viewer", "Viewer"),
            Item::Hit => ("hit", "Search hit"),
            Item::OtherHit => ("otherhit", "Other search hits"),
        }
    }

    pub fn label(self) -> &'static str {
        self.names().1
    }

    /// False for the areas with nothing below them.
    pub fn may_inherit(self) -> bool {
        !matches!(self, Item::General | Item::Bar)
    }

    fn bold(self) -> bool {
        matches!(
            self,
            Item::Title | Item::Keys | Item::Tag | Item::Alert | Item::OtherHit
        )
    }
}

/// Text and background color; `None` = inherit.
pub type Colors = (Option<Color>, Option<Color>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scheme {
    colors: [Colors; ITEMS.len()],
    /// The whole line of a tagged file takes the tag color, not only the
    /// diamond.
    pub tagged_line: bool,
}

impl Default for Scheme {
    fn default() -> Scheme {
        let mut s = Scheme {
            colors: [(None, None); ITEMS.len()],
            tagged_line: false,
        };
        let text = |c| (Some(c), None);
        for (item, colors) in [
            (Item::General, (Some(OFF_WHITE), Some(DARK_BLUE))),
            (Item::Border, text(LIGHT_GRAY)),
            (Item::Title, text(WHITE)),
            (Item::Keys, text(YELLOW)),
            (Item::Tree, text(CYAN)),
            (Item::Bar, (Some(DARK_BLUE), Some(OFF_WHITE))),
            (Item::Tag, text(YELLOW)),
            (Item::Alert, text(RED)),
            (Item::Hit, (Some(DARK_BLUE), Some(OFF_WHITE))),
            (Item::OtherHit, text(YELLOW)),
        ] {
            s.colors[item as usize] = colors;
        }
        s
    }
}

/// `over` with its open colors taken from `base`.
fn on(over: Colors, base: Style, bold: bool) -> Style {
    Style::new(over.0.unwrap_or(base.fg), over.1.unwrap_or(base.bg), bold)
}

impl Scheme {
    pub fn get(&self, item: Item) -> Colors {
        self.colors[item as usize]
    }

    /// Ignores an open color where there is nothing to inherit.
    pub fn set(&mut self, item: Item, fg: Option<Color>, bg: Option<Color>) {
        let old = self.get(item);
        let keep = |new: Option<Color>, old| {
            if new.is_none() && !item.may_inherit() {
                old
            } else {
                new
            }
        };
        self.colors[item as usize] = (keep(fg, old.0), keep(bg, old.1));
    }

    fn style(&self, item: Item, base: Style) -> Style {
        on(self.get(item), base, item.bold())
    }

    fn general(&self) -> Style {
        self.style(Item::General, Style::new(OFF_WHITE, DARK_BLUE, false))
    }

    /// The styles outside the lists; `list` is the general one until
    /// [`Scheme::palette_of`] puts an area there.
    pub fn palette(&self) -> Palette {
        self.palette_of(Item::General)
    }

    /// The styles with `area` (the general text, a file or directory window)
    /// as the list.
    pub fn palette_of(&self, area: Item) -> Palette {
        let normal = self.general();
        let list = self.style(area, normal);
        let view = self.style(Item::View, normal);
        let alert = self.style(Item::Alert, normal);
        Palette {
            normal,
            highlight: self.style(Item::Bar, normal),
            tag: self.style(Item::Tag, normal),
            directory: self.style(Item::Tree, list),
            border: self.style(Item::Border, normal),
            filter_active: alert,
            tags_only: self.style(Item::Tag, normal),
            error: alert,
            title: self.style(Item::Title, normal),
            menu_key: self.style(Item::Keys, normal),
            list,
            list_title: self.style(Item::Title, list),
            tag_bg: self.get(Item::Tag).1,
            tagged_line: self.tagged_line,
            history: self.style(Item::History, normal),
            view,
            hit: self.style(Item::Hit, view),
            other_hit: self.style(Item::OtherHit, view),
        }
    }

    /// The scheme in `path`; what is missing or not understood there is as
    /// delivered.
    pub fn load(path: &Path) -> Scheme {
        let mut s = Scheme::default();
        let text = fs::read_to_string(path).unwrap_or_default();
        let lines = text.lines().filter_map(|l| l.split_once('='));
        for (key, value) in lines {
            let (key, value) = (key.trim(), value.trim());
            if key == "tagged_line" {
                s.tagged_line = value == "true";
            }
            let Some(&item) = ITEMS.iter().find(|i| i.names().0 == key) else {
                continue;
            };
            let mut words = value.split_whitespace().map(parse_color);
            if let (Some(Some(fg)), Some(Some(bg)), None) =
                (words.next(), words.next(), words.next())
            {
                s.set(item, fg, bg);
            }
        }
        s
    }

    /// Replaces the file in one step.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)?;
        }
        let mut out =
            String::from("# TZreeWin colors: area = text background (#rrggbb, or - to inherit)\n");
        for item in ITEMS {
            let (fg, bg) = self.get(item);
            let (fg, bg) = (hex(fg), hex(bg));
            out.push_str(&format!("{} = {fg} {bg}\n", item.names().0));
        }
        out.push_str(&format!("tagged_line = {}\n", self.tagged_line));
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(format!(".tmp{}", std::process::id()));
        let tmp = Path::new(&tmp);
        // A leftover of an earlier crash with the same process id.
        let _ = fs::remove_file(tmp);
        let written = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(tmp)
            .and_then(|mut f| f.write_all(out.as_bytes()))
            .and_then(|()| fs::rename(tmp, path));
        if written.is_err() {
            let _ = fs::remove_file(tmp);
        }
        written
    }
}

fn hex(c: Option<Color>) -> String {
    match c {
        Some(c) => format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b),
        None => "-".into(),
    }
}

/// `-` is "inherit"; `None` if `s` is no color.
fn parse_color(s: &str) -> Option<Option<Color>> {
    if s == "-" {
        return Some(None);
    }
    let digits = s.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let part = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
    Some(Some(Color::rgb(part(0)?, part(2)?, part(4)?)))
}

/// What the screen calls a color.
pub fn color_name(c: Option<Color>) -> String {
    let Some(color) = c else {
        return "(inherit)".into();
    };
    match CHOICES.iter().find(|(_, x)| *x == color) {
        Some((name, _)) => (*name).to_owned(),
        None => hex(c),
    }
}

/// The color after `c` (before it with `back`); a color of the user's own
/// continues at the first one.
fn next_color(c: Option<Color>, inherit: bool, back: bool) -> Option<Color> {
    let mut all: Vec<Option<Color>> = CHOICES.iter().map(|&(_, c)| Some(c)).collect();
    if inherit {
        all.insert(0, None);
    }
    let n = all.len();
    let i = match all.iter().position(|&x| x == c) {
        Some(i) if back => (i + n - 1) % n,
        Some(i) => (i + 1) % n,
        None => 0,
    };
    all[i]
}

/// The open color screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Editor {
    /// The scheme being changed; shown, not yet kept.
    pub draft: Scheme,
    before: Scheme,
    /// Index into [`ITEMS`].
    pub selected: usize,
    /// Esc was pressed on changes: Y discards them.
    pub confirm: bool,
}

/// What a key did to the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Changed,
    Beep,
    /// Leave with this scheme, and keep it.
    Save(Scheme),
    /// Leave as before.
    Cancel,
}

impl Editor {
    pub fn new(scheme: Scheme) -> Editor {
        Editor {
            draft: scheme.clone(),
            before: scheme,
            selected: 0,
            confirm: false,
        }
    }

    pub fn key(&mut self, k: Key) -> Outcome {
        let m = k.mods;
        if self.confirm {
            self.confirm = false;
            return match k.code {
                KeyCode::Char('y' | 'Y') => Outcome::Cancel,
                _ => Outcome::Changed,
            };
        }
        let item = ITEMS[self.selected];
        let n = ITEMS.len();
        match k.code {
            KeyCode::Up | KeyCode::Left => self.selected = (self.selected + n - 1) % n,
            KeyCode::Down | KeyCode::Right => self.selected = (self.selected + 1) % n,
            KeyCode::Home => self.selected = 0,
            KeyCode::End => self.selected = n - 1,
            KeyCode::F(5) | KeyCode::F(6) if !m.ctrl && !m.alt => {
                let (mut fg, mut bg) = self.draft.get(item);
                let c = if k.code == KeyCode::F(5) {
                    &mut fg
                } else {
                    &mut bg
                };
                *c = next_color(*c, item.may_inherit(), m.shift);
                self.draft.set(item, fg, bg);
            }
            KeyCode::Enter | KeyCode::Char(' ') if item == Item::Tag => {
                self.draft.tagged_line = !self.draft.tagged_line;
            }
            KeyCode::F(3) if m.alt => self.draft = Scheme::default(),
            KeyCode::F(3) if !m.ctrl && !m.shift => return Outcome::Save(self.draft.clone()),
            KeyCode::Esc => {
                if self.draft == self.before {
                    return Outcome::Cancel;
                }
                self.confirm = true;
            }
            _ => return Outcome::Beep,
        }
        Outcome::Changed
    }
}
