// SPDX-License-Identifier: GPL-3.0-or-later

//! Keys, commands and the static key table (manual 1.3, 2.2 to 2.7 and the
//! Quick Command Table in section 4). `docs/keymap-v1.md` documents the same
//! table for humans; keep both in sync.
//!
//! Letter convention: `KeyCode::Char` carries the character exactly as typed
//! (case preserved, so prompts insert it unchanged, Caps Lock included), and
//! `mods.shift` alone says whether Shift was held. For the command table
//! ([`Key::normalized`]) letters are lower-cased and Shift is NOT inferred
//! from the case: with Caps Lock on, `T` without Shift is the plain `t`
//! command; Shift-t arrives as `Char('T')` with Shift and Caps+Shift-t as
//! `Char('t')` with Shift, both are Shift-T. For non-letter characters
//! (`|`, `\`, `"`, digits, ...) Shift is ignored, since it is part of how
//! they are typed.

use crate::view::WindowKind;

/// Modifier keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

/// A key without modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyCode {
    Char(char),
    /// Function key F1..F12.
    F(u8),
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PgUp,
    PgDn,
    Enter,
    Esc,
    Tab,
    Backspace,
    Delete,
    Insert,
    /// Numpad-5 (centers the highlight, manual 2.2).
    Center,
}

/// A key press.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    pub code: KeyCode,
    pub mods: Mods,
}

impl Key {
    pub fn new(code: KeyCode, mods: Mods) -> Key {
        Key { code, mods }
    }

    /// Key without modifiers.
    pub fn plain(code: KeyCode) -> Key {
        Key::new(code, Mods::default())
    }

    /// A typed character without modifiers.
    pub fn char(c: char) -> Key {
        Key::plain(KeyCode::Char(c))
    }

    pub fn ctrl(code: KeyCode) -> Key {
        Key::new(
            code,
            Mods {
                ctrl: true,
                ..Mods::default()
            },
        )
    }

    pub fn alt(code: KeyCode) -> Key {
        Key::new(
            code,
            Mods {
                alt: true,
                ..Mods::default()
            },
        )
    }

    pub fn shift(code: KeyCode) -> Key {
        Key::new(
            code,
            Mods {
                shift: true,
                ..Mods::default()
            },
        )
    }

    /// Canonical form used for table lookup (see the module docs).
    pub fn normalized(self) -> Key {
        let mut k = self;
        if let KeyCode::Char(c) = k.code {
            if c.is_alphabetic() {
                k.code = KeyCode::Char(lower(c));
            } else {
                k.mods.shift = false;
            }
        }
        k
    }
}

/// Lower-case form of a single character (first char of the lowercase
/// mapping; never panics).
fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// The window that receives keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    Dir,
    File(WindowKind),
    /// Internal viewer (Task 12).
    Viewer,
    /// Modal dialog such as a replace confirmation (Task 8).
    Dialog,
}

/// Commands bound to keys. Variants are added by the tasks that implement
/// them; see `docs/keymap-v1.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Up / Down / Space: one line.
    Up,
    Down,
    /// First / last entry.
    Home,
    End,
    /// PgUp / PgDn: highlight to the top / bottom of the window, then a page.
    PageUp,
    PageDown,
    /// File window Left / Right: scroll a page, highlight keeps its row.
    ScrollPageUp,
    ScrollPageDown,
    /// Directory window Shift-Up / Shift-Down (`logged`) and Shift-PgUp /
    /// Shift-PgDn (not): previous / `next` such directory.
    JumpLogged {
        next: bool,
        logged: bool,
    },
    /// Ctrl-Up / Ctrl-Down (`true` = down): scroll one line, the highlight
    /// keeps its entry until it reaches the edge.
    ScrollLine(bool),
    /// Ctrl-PgUp / Ctrl-PgDn (`true` = down): the highlighted entry to the
    /// bottom / top of the window, then a page.
    ScrollEdge(bool),
    /// Numpad-5: the highlighted entry to the middle of the window.
    CenterRow,
    /// Shift-1..9: to 10 % .. 90 % of the list.
    JumpTenth(u8),
    /// Directory window Left: parent directory, but stop at the first level
    /// under the root (manual 2.2).
    DirLeft,
    /// Directory window Right: next directory within the first-level branch.
    DirDown,
    /// Directory window Tab / Shift-Tab: next / previous at the same level.
    NextSibling,
    PrevSibling,
    /// Directory window Ctrl-Home / Ctrl-End.
    FirstSibling,
    LastSibling,
    /// Backspace: parent directory (file window: Normal only).
    Backspace,
    /// Enter / B / S / G in the directory window.
    OpenFiles(WindowKind),
    /// Ctrl-Enter / Ctrl-B / Ctrl-S / Ctrl-G in the directory window.
    OpenFilesTagged(WindowKind),
    /// Enter / Esc in a file window.
    CloseFiles,
    /// T / U: file window = current file, directory window = current dir.
    Tag,
    Untag,
    /// Ctrl-T / Ctrl-U: file window = listed files, directory window = tree.
    TagAll,
    UntagAll,
    /// Ctrl-F7 / Ctrl-F8 in the directory window: tag (`true`) or untag the
    /// matching files of the current directory and everything below it.
    TagBranch(bool),
    /// Ctrl-F9 in the directory window: invert the tags of that branch.
    InvertBranch,
    /// I / Ctrl-I: invert menu (tags or filter).
    InvertMenu,
    InvertAllMenu,
    /// Alt-T / Alt-U menus (file window).
    TagMenu,
    UntagMenu,
    /// Ctrl-Enter / Ctrl-F4 in a file window (rule 1.7.1).
    TagsOnly,
    /// F: filter prompt.
    Filter,
    /// Ctrl-F: toggle the two most recent filters.
    PreviousFilter,
    /// Alt-S: sort menu.
    SortMenu,
    /// Q: quit (with confirmation).
    Quit,
    /// V: view the highlighted file.
    View,
    /// Ctrl-S in a file window: search in the tagged files.
    SearchTagged,
    /// O, Alt-O / Ctrl-O in a file window. `true` = tagged files.
    Open(bool),
    /// E / Ctrl-E in a file window. `true` = tagged files.
    Edit(bool),
    /// Alt-E in a file window: the alternate editor.
    AltEdit,
    /// E / Alt-E in the directory window. `true` = alternate editor.
    EditName(bool),
    /// X / Alt-X: run a command line (`true`: in a terminal).
    Execute(bool),
    /// Alt-T in the directory window: a terminal in the highlighted
    /// directory.
    TerminalHere,
    /// O / Alt-O in the directory window: the highlighted directory in the
    /// desktop's file manager.
    OpenDir,
    /// `*`: log the entire branch.
    LogBranch,
    /// `+` / `=`: log one level of the current directory.
    Expand,
    /// F6 (1) / F5 (2) in the directory window: collapse or expand the
    /// subdirectories, keeping none or one level of them.
    Collapse(u8),
    /// `-` / `_`: release (unlog) the current directory and its branch.
    Release,
    /// `\` or `;`.
    Treespec,
    /// Ctrl-`\` or Ctrl-`;`: toggle between the two most recent Treespecs.
    PreviousTreespec,
    /// `|`: prompted spell search.
    SpellSearch,
    /// Shift-letter or digit: jump to the next entry starting with it.
    SpellJump(char),
    /// C / Ctrl-C / Alt-C in a file window (manual 3.1).
    Copy(OpScope),
    /// M / Ctrl-M / Alt-M in a file window (manual 3.1).
    Move(OpScope),
    /// D, Del / Ctrl-D, Ctrl-Del in a file window. `true` = tagged files.
    Delete(bool),
    /// R / Ctrl-R in a file window (manual 3.3). `true` = tagged files.
    Rename(bool),
    /// M in the directory window: make a directory.
    MakeDir,
    /// R in the directory window: rename the current directory.
    DirRename,
    /// D, Del in the directory window: delete the current (empty)
    /// directory.
    DirDelete,
    /// Alt-P in the directory window: delete the branch.
    Prune,
    /// Alt-G in the directory window: move the branch.
    Graft,
    /// Alt-M in the directory window: copy the branch.
    Mirror,
    /// C / Alt-C in the directory window: compare the directory (`true`:
    /// the branch) with a second one and tag the matching files.
    Compare(bool),
    /// Alt-D in a file window: the Compare filter (Branch, Showall,
    /// Global); in a Normal File Window C of the directory window.
    CompareFilter,
    /// F3 / Shift-F3: read again what is shown. `true` = only the next
    /// level (directory window).
    Refresh(bool),
    /// Ctrl-H: show or hide hidden files (TZreeWin extension).
    ToggleHidden,
    /// Alt-F: the next display format of the file window.
    DisplayFormat,
    /// Shift-Left (`true`, wider) / Shift-Right (narrower): the column the
    /// extensions start in, up to none.
    ExtColumn(bool),
    /// A / Ctrl-A in a file window. `true` = tagged files.
    Attributes(bool),
    /// A / Alt-A in the directory window: the current directory.
    DirAttributes,
    /// N: new date of the highlighted file (directory window: of the
    /// highlighted directory); Ctrl-N in a file window (`true`): of the
    /// tagged files.
    NewDate(bool),
    /// F8: split / unsplit the display (manual 1.8).
    Split,
    /// Tab in a Split Screen: move the highlight to the opposite side.
    SwitchSide,
    /// F5 / Ctrl-F5 in a file window: archive the highlighted / the tagged
    /// files (manual 2.5, 2.6). `true` = tagged files.
    Pack(bool),
    /// Alt-F5, Alt-Shift-F5: extract the highlighted archive (manual 2.7,
    /// "Alt-F5 Extract"); Ctrl-Shift-F5 (TZreeWin extension): extract the
    /// tagged archives. `true` = tagged files.
    Unpack(bool),
    /// L: log a directory as a drive (manual 2.8).
    Log,
    /// `<` or `,`: the previous logged drive.
    PrevDrive,
    /// `>` or `.`: the next logged drive.
    NextDrive,
    /// Alt-R: release the current drive.
    ReleaseDrive,
    /// `/` or `?`: the Extended Statistics window.
    Statistics,
    /// J / Ctrl-J / Alt-J in a file window: compare two files in an
    /// external program.
    CompareFiles(CompareScope),
}

/// Which two files J and its forms compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareScope {
    /// J: the highlighted file and one asked for.
    Ask,
    /// Alt-J: as J, with the alternate compare program.
    AskAlt,
    /// Ctrl-J: two tagged files, or the highlighted and the one tagged.
    Tagged,
}

/// Which files a Copy or Move command works on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpScope {
    /// The highlighted file (plain key, manual 3.1.1).
    One,
    /// The tagged files into one directory (Ctrl, manual 3.1.2).
    Tagged,
    /// The tagged files keeping their directory structure (Alt, 3.1.3).
    TaggedPaths,
}

/// Where a binding applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Dir,
    File,
    /// Directory and file windows.
    Both,
}

/// One row of the key table.
#[derive(Debug, Clone, Copy)]
pub struct Binding {
    pub scope: Scope,
    pub key: Key,
    pub cmd: Command,
}

const NO: Mods = Mods {
    ctrl: false,
    alt: false,
    shift: false,
};
const C: Mods = Mods {
    ctrl: true,
    alt: false,
    shift: false,
};
const A: Mods = Mods {
    ctrl: false,
    alt: true,
    shift: false,
};
const S: Mods = Mods {
    ctrl: false,
    alt: false,
    shift: true,
};
const CS: Mods = Mods {
    ctrl: true,
    alt: false,
    shift: true,
};
const AS: Mods = Mods {
    ctrl: false,
    alt: true,
    shift: true,
};

const fn b(scope: Scope, code: KeyCode, mods: Mods, cmd: Command) -> Binding {
    Binding {
        scope,
        key: Key { code, mods },
        cmd,
    }
}

use Command as Cmd;
use KeyCode::*;
use Scope::{Both, Dir as D, File as Fw};

/// The v1 key table. Shift-letters and digits (spell search, jumps to tenths)
/// are handled in [`KeyMap::lookup`] rather than listed here.
pub static BINDINGS: &[Binding] = &[
    // Both windows
    b(Both, Up, NO, Cmd::Up),
    b(Both, Down, NO, Cmd::Down),
    b(Both, Char(' '), NO, Cmd::Down),
    b(Both, Home, NO, Cmd::Home),
    b(Both, End, NO, Cmd::End),
    b(Both, PgUp, NO, Cmd::PageUp),
    b(Both, PgDn, NO, Cmd::PageDown),
    b(Both, Up, C, Cmd::ScrollLine(false)),
    b(Both, Down, C, Cmd::ScrollLine(true)),
    b(Both, PgUp, C, Cmd::ScrollEdge(false)),
    b(Both, PgDn, C, Cmd::ScrollEdge(true)),
    b(Both, Center, NO, Cmd::CenterRow),
    b(Both, Backspace, NO, Cmd::Backspace),
    b(Both, Char('f'), NO, Cmd::Filter),
    b(Both, Char('f'), C, Cmd::PreviousFilter),
    b(Both, Char('q'), NO, Cmd::Quit),
    b(Both, Char('i'), NO, Cmd::InvertMenu),
    b(Both, Char('i'), C, Cmd::InvertAllMenu),
    b(Both, Char('t'), NO, Cmd::Tag),
    b(Both, Char('u'), NO, Cmd::Untag),
    b(Both, Char('t'), C, Cmd::TagAll),
    b(Both, Char('u'), C, Cmd::UntagAll),
    b(Both, Char('\\'), NO, Cmd::Treespec),
    b(Both, Char(';'), NO, Cmd::Treespec),
    b(Both, Char('\\'), C, Cmd::PreviousTreespec),
    b(Both, Char(';'), C, Cmd::PreviousTreespec),
    b(Both, Char('|'), NO, Cmd::SpellSearch),
    b(Both, F(3), NO, Cmd::Refresh(false)),
    b(D, F(3), S, Cmd::Refresh(true)),
    b(Both, Char('h'), C, Cmd::ToggleHidden),
    b(Both, Char('f'), A, Cmd::DisplayFormat),
    b(Both, Left, S, Cmd::ExtColumn(true)),
    b(Both, Right, S, Cmd::ExtColumn(false)),
    b(Both, F(8), NO, Cmd::Split),
    b(Both, Char('l'), NO, Cmd::Log),
    b(Both, Char('<'), NO, Cmd::PrevDrive),
    b(Both, Char(','), NO, Cmd::PrevDrive),
    b(Both, Char('>'), NO, Cmd::NextDrive),
    b(Both, Char('.'), NO, Cmd::NextDrive),
    b(Both, Char('r'), A, Cmd::ReleaseDrive),
    b(Both, Char('/'), NO, Cmd::Statistics),
    b(Both, Char('?'), NO, Cmd::Statistics),
    // Directory window
    b(D, Enter, NO, Cmd::OpenFiles(WindowKind::Normal)),
    b(D, Char('b'), NO, Cmd::OpenFiles(WindowKind::Branch)),
    b(D, Char('s'), NO, Cmd::OpenFiles(WindowKind::Showall)),
    b(D, Char('g'), NO, Cmd::OpenFiles(WindowKind::Global)),
    b(D, Enter, C, Cmd::OpenFilesTagged(WindowKind::Normal)),
    b(D, Char('b'), C, Cmd::OpenFilesTagged(WindowKind::Branch)),
    b(D, Char('s'), C, Cmd::OpenFilesTagged(WindowKind::Showall)),
    b(D, Char('g'), C, Cmd::OpenFilesTagged(WindowKind::Global)),
    b(
        D,
        Up,
        S,
        Cmd::JumpLogged {
            next: false,
            logged: true,
        },
    ),
    b(
        D,
        Down,
        S,
        Cmd::JumpLogged {
            next: true,
            logged: true,
        },
    ),
    b(
        D,
        PgUp,
        S,
        Cmd::JumpLogged {
            next: false,
            logged: false,
        },
    ),
    b(
        D,
        PgDn,
        S,
        Cmd::JumpLogged {
            next: true,
            logged: false,
        },
    ),
    b(D, Left, NO, Cmd::DirLeft),
    b(D, Right, NO, Cmd::DirDown),
    b(D, Tab, NO, Cmd::NextSibling),
    b(D, Tab, S, Cmd::PrevSibling),
    b(D, Tab, C, Cmd::NextSibling),
    b(D, Tab, CS, Cmd::PrevSibling),
    b(D, Home, C, Cmd::FirstSibling),
    b(D, End, C, Cmd::LastSibling),
    b(D, Char('*'), NO, Cmd::LogBranch),
    b(D, Char('+'), NO, Cmd::Expand),
    b(D, Char('='), NO, Cmd::Expand),
    b(D, Char('-'), NO, Cmd::Release),
    b(D, Char('_'), NO, Cmd::Release),
    b(D, F(6), NO, Cmd::Collapse(1)),
    b(D, F(5), NO, Cmd::Collapse(2)),
    b(D, F(7), C, Cmd::TagBranch(true)),
    b(D, F(8), C, Cmd::TagBranch(false)),
    b(D, F(9), C, Cmd::InvertBranch),
    b(D, Char('m'), NO, Cmd::MakeDir),
    b(D, Char('r'), NO, Cmd::DirRename),
    b(D, Char('d'), NO, Cmd::DirDelete),
    b(D, Delete, NO, Cmd::DirDelete),
    b(D, Char('p'), A, Cmd::Prune),
    b(D, Char('g'), A, Cmd::Graft),
    b(D, Char('m'), A, Cmd::Mirror),
    b(D, Char('c'), NO, Cmd::Compare(false)),
    b(D, Char('c'), A, Cmd::Compare(true)),
    b(D, Char('a'), NO, Cmd::DirAttributes),
    b(D, Char('a'), A, Cmd::DirAttributes),
    // File windows
    b(Fw, Char('a'), NO, Cmd::Attributes(false)),
    b(Fw, Char('a'), C, Cmd::Attributes(true)),
    b(D, Char('n'), NO, Cmd::NewDate(false)),
    b(Fw, Char('n'), NO, Cmd::NewDate(false)),
    b(Fw, Char('n'), C, Cmd::NewDate(true)),
    b(Fw, Enter, NO, Cmd::CloseFiles),
    b(Fw, Esc, NO, Cmd::CloseFiles),
    b(Fw, Left, NO, Cmd::ScrollPageUp),
    b(Fw, Right, NO, Cmd::ScrollPageDown),
    b(Fw, Enter, C, Cmd::TagsOnly),
    b(Fw, F(4), C, Cmd::TagsOnly),
    b(Fw, Char('t'), A, Cmd::TagMenu),
    b(Fw, Char('u'), A, Cmd::UntagMenu),
    b(Both, Char('s'), A, Cmd::SortMenu),
    b(Fw, Char('v'), NO, Cmd::View),
    b(Fw, Char('s'), C, Cmd::SearchTagged),
    b(Fw, Char('o'), NO, Cmd::Open(false)),
    b(Fw, Char('o'), A, Cmd::Open(false)),
    b(Fw, Char('o'), C, Cmd::Open(true)),
    b(Fw, Char('e'), NO, Cmd::Edit(false)),
    b(Fw, Char('e'), C, Cmd::Edit(true)),
    b(Fw, Char('e'), A, Cmd::AltEdit),
    b(D, Char('e'), NO, Cmd::EditName(false)),
    b(D, Char('e'), A, Cmd::EditName(true)),
    b(Both, Char('x'), NO, Cmd::Execute(false)),
    b(Both, Char('x'), A, Cmd::Execute(true)),
    b(D, Char('t'), A, Cmd::TerminalHere),
    b(D, Char('o'), NO, Cmd::OpenDir),
    b(D, Char('o'), A, Cmd::OpenDir),
    b(Fw, Char('c'), NO, Cmd::Copy(OpScope::One)),
    b(Fw, Char('c'), C, Cmd::Copy(OpScope::Tagged)),
    b(Fw, Char('c'), A, Cmd::Copy(OpScope::TaggedPaths)),
    b(Fw, Char('m'), NO, Cmd::Move(OpScope::One)),
    b(Fw, Char('m'), C, Cmd::Move(OpScope::Tagged)),
    b(Fw, Char('m'), A, Cmd::Move(OpScope::TaggedPaths)),
    b(Fw, Char('d'), A, Cmd::CompareFilter),
    b(Fw, Char('j'), NO, Cmd::CompareFiles(CompareScope::Ask)),
    b(Fw, Char('j'), C, Cmd::CompareFiles(CompareScope::Tagged)),
    b(Fw, Char('j'), A, Cmd::CompareFiles(CompareScope::AskAlt)),
    b(Fw, Char('d'), NO, Cmd::Delete(false)),
    b(Fw, Delete, NO, Cmd::Delete(false)),
    b(Fw, Char('d'), C, Cmd::Delete(true)),
    b(Fw, Delete, C, Cmd::Delete(true)),
    b(Fw, Char('r'), NO, Cmd::Rename(false)),
    b(Fw, Char('r'), C, Cmd::Rename(true)),
    b(Fw, F(5), NO, Cmd::Pack(false)),
    b(Fw, F(5), C, Cmd::Pack(true)),
    b(Fw, F(5), S, Cmd::Unpack(false)),
    b(Fw, F(5), A, Cmd::Unpack(false)),
    b(Fw, F(5), AS, Cmd::Unpack(false)),
    b(Fw, F(5), CS, Cmd::Unpack(true)),
];

/// Key table lookup.
#[derive(Debug, Clone, Copy)]
pub struct KeyMap {
    bindings: &'static [Binding],
}

impl Default for KeyMap {
    fn default() -> KeyMap {
        KeyMap { bindings: BINDINGS }
    }
}

impl KeyMap {
    /// Like [`KeyMap::lookup`], for a screen that may be split: in a Split
    /// Screen plain Tab moves to the opposite side in the directory and
    /// file windows (manual 1.8; Ctrl-Tab then moves to the next directory
    /// at the same level, Shift-Tab and Ctrl-Shift-Tab keep their meaning).
    pub fn lookup_split(&self, w: &Window, k: Key, split: bool) -> Option<Command> {
        if split
            && matches!(w, Window::Dir | Window::File(_))
            && k.normalized() == Key::plain(KeyCode::Tab)
        {
            return Some(Command::SwitchSide);
        }
        self.lookup(w, k)
    }

    /// The command bound to `k` in window `w`, if any, on an unsplit
    /// screen.
    pub fn lookup(&self, w: &Window, k: Key) -> Option<Command> {
        let scope_ok = |s: Scope| {
            matches!(
                (s, w),
                (Scope::Both, Window::Dir | Window::File(_))
                    | (Scope::Dir, Window::Dir)
                    | (Scope::File, Window::File(_))
            )
        };
        // Normalizing drops Shift from digits.
        let shift = k.mods.shift;
        let k = k.normalized();
        if let Some(found) = self
            .bindings
            .iter()
            .find(|bd| scope_ok(bd.scope) && bd.key == k)
        {
            return Some(found.cmd);
        }
        // Shift-digit jumps to tenths (2.2: Shift-Numpad with NumLock off
        // arrives as that); spell search jumps (1.3.4, Active mode
        // disabled): Shift-letter and digits. Directory and file windows.
        if let (KeyCode::Char(c), Window::Dir | Window::File(_)) = (k.code, w) {
            let plain = !k.mods.ctrl && !k.mods.alt;
            if let (true, true, Some(n @ 1..=9)) = (plain, shift, c.to_digit(10)) {
                return Some(Command::JumpTenth(n as u8));
            }
            if plain && ((k.mods.shift && c.is_alphabetic()) || c.is_ascii_digit()) {
                return Some(Command::SpellJump(c));
            }
        }
        None
    }
}
