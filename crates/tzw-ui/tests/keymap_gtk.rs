// SPDX-License-Identifier: GPL-3.0-or-later

//! `translate_key`: GDK key values and modifier states to core keys. Pure,
//! runs without a display.

#![cfg(feature = "gtk")]

use gtk4::gdk::{Key as G, ModifierType as M};
use gtk4::glib::translate::IntoGlib;
use tzw_core::keys::{Key, KeyCode, Mods};
use tzw_ui::gtk::translate_key;

fn tr(k: G, m: M) -> Option<Key> {
    translate_key(k.into_glib(), m.bits())
}

fn mods(ctrl: bool, alt: bool, shift: bool) -> Mods {
    Mods { ctrl, alt, shift }
}

#[test]
fn ctrl_f7() {
    assert_eq!(tr(G::F7, M::CONTROL_MASK), Some(Key::ctrl(KeyCode::F(7))));
}

#[test]
fn function_keys_f1_to_f12() {
    let fs = [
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
    for (i, k) in fs.into_iter().enumerate() {
        assert_eq!(tr(k, M::empty()), Some(Key::plain(KeyCode::F(i as u8 + 1))));
    }
}

#[test]
fn alt_digit() {
    assert_eq!(tr(G::_3, M::ALT_MASK), Some(Key::alt(KeyCode::Char('3'))));
}

#[test]
fn alt_f10() {
    assert_eq!(tr(G::F10, M::ALT_MASK), Some(Key::alt(KeyCode::F(10))));
}

#[test]
fn shift_tab_arrives_as_iso_left_tab() {
    let want = Some(Key::shift(KeyCode::Tab));
    assert_eq!(tr(G::ISO_Left_Tab, M::SHIFT_MASK), want);
    // Some setups report ISO_Left_Tab without the Shift bit.
    assert_eq!(tr(G::ISO_Left_Tab, M::empty()), want);
    assert_eq!(tr(G::Tab, M::empty()), Some(Key::plain(KeyCode::Tab)));
    assert_eq!(
        tr(G::ISO_Left_Tab, M::SHIFT_MASK | M::CONTROL_MASK),
        Some(Key::new(KeyCode::Tab, mods(true, false, true)))
    );
}

#[test]
fn ctrl_arrows_and_keypad_arrows() {
    assert_eq!(tr(G::Left, M::CONTROL_MASK), Some(Key::ctrl(KeyCode::Left)));
    assert_eq!(
        tr(G::Right, M::CONTROL_MASK),
        Some(Key::ctrl(KeyCode::Right))
    );
    assert_eq!(tr(G::Up, M::CONTROL_MASK), Some(Key::ctrl(KeyCode::Up)));
    assert_eq!(tr(G::Down, M::CONTROL_MASK), Some(Key::ctrl(KeyCode::Down)));
    assert_eq!(tr(G::KP_Up, M::empty()), Some(Key::plain(KeyCode::Up)));
    assert_eq!(
        tr(G::KP_Page_Down, M::empty()),
        Some(Key::plain(KeyCode::PgDn))
    );
    assert_eq!(
        tr(G::KP_Home, M::CONTROL_MASK),
        Some(Key::ctrl(KeyCode::Home))
    );
}

#[test]
fn numpad_5_centers() {
    assert_eq!(
        tr(G::KP_Begin, M::empty()),
        Some(Key::plain(KeyCode::Center))
    );
    assert_eq!(tr(G::KP_5, M::empty()), Some(Key::plain(KeyCode::Center)));
}

#[test]
fn navigation_and_editing_keys() {
    let cases = [
        (G::Home, KeyCode::Home),
        (G::End, KeyCode::End),
        (G::Page_Up, KeyCode::PgUp),
        (G::Page_Down, KeyCode::PgDn),
        (G::Return, KeyCode::Enter),
        (G::KP_Enter, KeyCode::Enter),
        (G::Escape, KeyCode::Esc),
        (G::BackSpace, KeyCode::Backspace),
        (G::Delete, KeyCode::Delete),
        (G::KP_Delete, KeyCode::Delete),
        (G::Insert, KeyCode::Insert),
    ];
    for (g, code) in cases {
        assert_eq!(tr(g, M::empty()), Some(Key::plain(code)), "{g:?}");
    }
    assert_eq!(
        tr(G::Return, M::CONTROL_MASK),
        Some(Key::ctrl(KeyCode::Enter))
    );
}

#[test]
fn letters_keep_case_and_shift_flag() {
    assert_eq!(tr(G::t, M::empty()), Some(Key::char('t')));
    // Shift-T: GDK reports the upper-case key value with the Shift bit.
    let shift_t = tr(G::T, M::SHIFT_MASK).unwrap();
    assert_eq!(shift_t, Key::shift(KeyCode::Char('T')));
    assert_eq!(shift_t.normalized(), Key::shift(KeyCode::Char('t')));
    assert_eq!(
        tr(G::t, M::CONTROL_MASK),
        Some(Key::ctrl(KeyCode::Char('t')))
    );
    assert_eq!(tr(G::s, M::ALT_MASK), Some(Key::alt(KeyCode::Char('s'))));
    assert_eq!(tr(G::space, M::empty()), Some(Key::char(' ')));
    assert_eq!(
        tr(G::asterisk, M::SHIFT_MASK).unwrap().normalized(),
        Key::char('*')
    );
    assert_eq!(tr(G::adiaeresis, M::empty()), Some(Key::char('ä')));
}

#[test]
fn caps_lock_does_not_turn_commands_into_shift_letters() {
    // Caps Lock alone: GDK reports 'T' with the Lock bit; a plain letter.
    assert_eq!(tr(G::T, M::LOCK_MASK), Some(Key::char('t')));
    assert_eq!(
        tr(G::T, M::LOCK_MASK | M::SHIFT_MASK),
        Some(Key::shift(KeyCode::Char('T')))
    );
}

#[test]
fn altgr_is_not_alt() {
    // AltGr is ISO_Level3_Shift (X11 Mod5, bit 7, which GTK 4 does not name);
    // the layout already produced the character.
    let mod5 = 1 << 7;
    assert_eq!(
        translate_key(G::backslash.into_glib(), mod5),
        Some(Key::char('\\'))
    );
    assert_eq!(
        translate_key(G::bracketleft.into_glib(), mod5),
        Some(Key::char('['))
    );
    assert_eq!(
        translate_key(G::braceleft.into_glib(), mod5 | M::SHIFT_MASK.bits()),
        Some(Key::shift(KeyCode::Char('{')))
    );
    assert_eq!(tr(G::ISO_Level3_Shift, M::empty()), None);
    assert_eq!(tr(G::at, M::empty()), Some(Key::char('@')));
}

#[test]
fn modifier_only_presses_are_ignored() {
    for k in [
        G::Shift_L,
        G::Shift_R,
        G::Control_L,
        G::Control_R,
        G::Alt_L,
        G::Alt_R,
        G::Meta_L,
        G::Super_L,
        G::ISO_Level3_Shift,
        G::ISO_Level5_Shift,
        G::Caps_Lock,
        G::Num_Lock,
        G::Mode_switch,
    ] {
        assert_eq!(tr(k, M::empty()), None, "{k:?}");
        assert_eq!(tr(k, M::CONTROL_MASK), None, "{k:?}");
    }
}

#[test]
fn dead_keys_are_ignored() {
    for k in [
        G::dead_acute,
        G::dead_grave,
        G::dead_circumflex,
        G::dead_diaeresis,
        G::dead_tilde,
    ] {
        assert_eq!(tr(k, M::empty()), None, "{k:?}");
    }
}

#[test]
fn unknown_key_values_are_ignored() {
    assert_eq!(tr(G::F13, M::empty()), None);
    assert_eq!(translate_key(0, 0), None);
    assert_eq!(tr(G::VoidSymbol, M::empty()), None);
}
