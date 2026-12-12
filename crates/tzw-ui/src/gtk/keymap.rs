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
//! | `KP_Begin` `KP_5` (Numpad-5)           | `Center`                    |
//! | anything with a printable Unicode char | `Char(c)`                   |
//! | modifiers, dead keys, unknown          | `None`                      |
//!
//! Modifiers: Control = ctrl, Alt (GTK's `ALT_MASK`, X11 Mod1) = alt,
//! Shift = shift. AltGr (ISO_Level3_Shift, X11 Mod5) is not Alt: the layout
//! already produced the character (`\`, `[`, `@` on German keyboards), so it
//! arrives as that plain character. Letters keep the case GDK reports and
//! the Shift flag (see `tzw_core::keys` for how the key table reads them);
//! Caps Lock without Shift gives the lower-case letter, so commands such as
//! `T` (tag) keep working with Caps Lock on. Other Numpad keys with NumLock
//! on arrive as their characters (`KP_1` gives `'1'`).

use gtk4::gdk::{Key as G, ModifierType as M};
use gtk4::glib::translate::IntoGlib;
use gtk4::glib::value::ToValue;
use tzw_core::keys::{Key, KeyCode, Mods};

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
    let mut mods = Mods {
        ctrl: state.contains(M::CONTROL_MASK),
        alt: state.contains(M::ALT_MASK),
        shift: state.contains(M::SHIFT_MASK),
    };
    let raw = key.into_glib();
    if is_dead_key(raw) {
        return None;
    }
    if key == G::ISO_Left_Tab {
        mods.shift = true;
        return Some(Key::new(KeyCode::Tab, mods));
    }
    let code = special(key).or_else(|| {
        let c = key.to_unicode().filter(|c| !c.is_control())?;
        let lock = state.contains(M::LOCK_MASK);
        Some(KeyCode::Char(if lock && !mods.shift && c.is_uppercase() {
            c.to_lowercase().next().unwrap_or(c)
        } else {
            c
        }))
    })?;
    Some(Key::new(code, mods))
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
        (G::KP_5, KeyCode::Center),
    ];
    TABLE.iter().find(|(g, _)| *g == key).map(|(_, c)| *c)
}
