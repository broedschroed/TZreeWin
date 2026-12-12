// SPDX-License-Identifier: GPL-3.0-or-later

//! GDK key events to core [`Key`]s (pure; needs no display).
//!
//! | GDK key value                          | Core key                    |
//! |----------------------------------------|-----------------------------|
//! | `F1`..`F12`                            | `F(1)`..`F(12)`             |
//! | `Up` `Down` `Left` `Right` (+ `KP_`)    | arrows                      |
//! | `Home` `End` `Page_Up` `Page_Down` (+ `KP_`) | same                   |
//! | `Return` `KP_Enter` `ISO_Enter`        | `Enter`                     |
//! | `Tab` `KP_Tab`; `ISO_Left_Tab`         | `Tab`; `Tab` with Shift     |
//! | `Escape` `BackSpace` `Delete` `Insert` (+ `KP_`) | same              |
//! | `KP_Begin` (Numpad-5, NumLock off)     | `Center`                    |
//! | `dead_circumflex` `dead_grave` `dead_acute` `dead_tilde` `dead_diaeresis` | `^` `` ` `` `´` `~` `¨` |
//! | anything with a printable Unicode char | `Char(c)`                   |
//! | modifiers, other dead keys, unknown    | `None`                      |
//!
//! Modifiers: Control = ctrl, Alt (GTK's `ALT_MASK`, X11 Mod1) = alt,
//! Shift = shift. Any key with Super or Hyper held gives `None` (desktop
//! shortcuts); Meta is ignored, since X11 may report it together with Alt.
//! AltGr (ISO_Level3_Shift, X11 Mod5) is not Alt: the layout already
//! produced the character (`\`, `[`, `@` on German keyboards), so it arrives
//! as that plain character. NumLock (Mod2) is ignored; with NumLock on the
//! Numpad keys arrive as their characters (`KP_5` gives `'5'`, `KP_Add`
//! `'+'`). Letters keep the case GDK reports, which already reflects Caps
//! Lock, and the Shift flag says whether Shift was held (see
//! `tzw_core::keys`: Shift is authoritative, so Caps Lock `T` is the plain
//! `t` command but types `T` into prompts).

use gtk4::gdk::{Key as G, ModifierType as M};
use gtk4::glib::translate::IntoGlib;
use gtk4::glib::value::ToValue;
use tzw_core::keys::{Key, KeyCode, Mods};

use crate::render::Held;

/// The modifier menu to show after `key` went down (`pressed`) or up, with
/// the event's `state` (which does not yet include a change made by the
/// event itself). Ctrl wins over Alt; AltGr is neither.
pub fn held_after(key: G, pressed: bool, state: M) -> Option<Held> {
    let mut ctrl = state.contains(M::CONTROL_MASK);
    let mut alt = state.contains(M::ALT_MASK);
    match key {
        G::Control_L | G::Control_R => ctrl = pressed,
        G::Alt_L | G::Alt_R => alt = pressed,
        _ => {}
    }
    if ctrl {
        Some(Held::Ctrl)
    } else if alt {
        Some(Held::Alt)
    } else {
        None
    }
}

/// Translates a GDK key value and modifier state into a core key; `None`
/// for keys the App does not use (modifier-only presses, dead keys).
pub fn translate_key(keyval: u32, state: u32) -> Option<Key> {
    // gdk::Key has no safe constructor from a raw value; the GValue of a
    // u32 converts without unsafe code.
    let key: G = keyval.to_value().get().ok()?;
    translate(key, M::from_bits_truncate(state))
}

/// [`translate_key`] on typed GDK values (as the key controller passes
/// them).
pub fn translate(key: G, state: M) -> Option<Key> {
    // Super/Hyper chords belong to the desktop, not to TZreeWin. (Not Meta:
    // X11 may report Meta together with Alt.)
    if state.intersects(M::SUPER_MASK | M::HYPER_MASK) {
        return None;
    }
    let mut mods = Mods {
        ctrl: state.contains(M::CONTROL_MASK),
        alt: state.contains(M::ALT_MASK),
        shift: state.contains(M::SHIFT_MASK),
    };
    if let Some(c) = dead_key_char(key) {
        return Some(Key::new(KeyCode::Char(c), mods));
    }
    if is_dead_key(key.into_glib()) {
        return None;
    }
    if key == G::ISO_Left_Tab {
        mods.shift = true;
        return Some(Key::new(KeyCode::Tab, mods));
    }
    let code = special(key).or_else(|| {
        key.to_unicode()
            .filter(|c| !c.is_control())
            .map(KeyCode::Char)
    })?;
    Some(Key::new(code, mods))
}

/// Dead keys that type their spacing character (no compose support; on a
/// German keyboard `^` and the accents are dead keys).
fn dead_key_char(key: G) -> Option<char> {
    const TABLE: &[(G, char)] = &[
        (G::dead_circumflex, '^'),
        (G::dead_grave, '`'),
        (G::dead_acute, '´'),
        (G::dead_tilde, '~'),
        (G::dead_diaeresis, '¨'),
    ];
    TABLE.iter().find(|(g, _)| *g == key).map(|(_, c)| *c)
}

/// GDK dead key range (`dead_grave` 0xfe50 .. `dead_greek` and friends).
fn is_dead_key(raw: u32) -> bool {
    (0xfe50..=0xfe9f).contains(&raw)
}

/// Non-character keys.
fn special(key: G) -> Option<KeyCode> {
    const FS: [G; 12] = [
        G::F1,
        G::F2,
        G::F3,
        G::F4,
        G::F5,
        G::F6,
        G::F7,
        G::F8,
        G::F9,
        G::F10,
        G::F11,
        G::F12,
    ];
    if let Some(i) = FS.iter().position(|f| *f == key) {
        return Some(KeyCode::F(i as u8 + 1));
    }
    const TABLE: &[(G, KeyCode)] = &[
        (G::Up, KeyCode::Up),
        (G::KP_Up, KeyCode::Up),
        (G::Down, KeyCode::Down),
        (G::KP_Down, KeyCode::Down),
        (G::Left, KeyCode::Left),
        (G::KP_Left, KeyCode::Left),
        (G::Right, KeyCode::Right),
        (G::KP_Right, KeyCode::Right),
        (G::Home, KeyCode::Home),
        (G::KP_Home, KeyCode::Home),
        (G::End, KeyCode::End),
        (G::KP_End, KeyCode::End),
        (G::Page_Up, KeyCode::PgUp),
        (G::KP_Page_Up, KeyCode::PgUp),
        (G::Page_Down, KeyCode::PgDn),
        (G::KP_Page_Down, KeyCode::PgDn),
        (G::Return, KeyCode::Enter),
        (G::KP_Enter, KeyCode::Enter),
        (G::ISO_Enter, KeyCode::Enter),
        (G::Tab, KeyCode::Tab),
        (G::KP_Tab, KeyCode::Tab),
        (G::Escape, KeyCode::Esc),
        (G::BackSpace, KeyCode::Backspace),
        (G::Delete, KeyCode::Delete),
        (G::KP_Delete, KeyCode::Delete),
        (G::Insert, KeyCode::Insert),
        (G::KP_Insert, KeyCode::Insert),
        (G::KP_Begin, KeyCode::Center),
    ];
    TABLE.iter().find(|(g, _)| *g == key).map(|(_, c)| *c)
}
