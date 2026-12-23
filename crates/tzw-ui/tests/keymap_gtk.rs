// SPDX-License-Identifier: GPL-3.0-or-later

//! `translate_key`: GDK key values and modifier states to core keys. Pure,
//! runs without a display.

#![cfg(feature = "gtk")]

use gtk4::gdk::{Key as G, ModifierType as M};
use gtk4::glib::translate::IntoGlib;
use tzw_core::keys::{Key, KeyCode, Mods};
use tzw_ui::gtk::{held_after, translate_key};
use tzw_ui::render::Held;

fn tr(k: G, m: M) -> Option<Key> {
    translate_key(k.into_glib(), m.bits())
}

/// X11 Mod2: NumLock on (GTK 4 does not name it).
const NUMLOCK: u32 = 1 << 4;
/// X11 Mod5: AltGr (ISO_Level3_Shift).
const ALTGR: u32 = 1 << 7;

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

/// Split Screen keys (manual 1.8): F8, Tab, Ctrl-Tab, Shift-Tab and
/// Ctrl-Shift-Tab reach the App's key table.
#[test]
fn split_screen_keys() {
    use tzw_core::keys::{Command, KeyMap, Window};
    let km = KeyMap::default();
    let w = Window::Dir;
    let look = |k: G, m: M| km.lookup_split(&w, tr(k, m).unwrap(), true);
    assert_eq!(look(G::F8, M::empty()), Some(Command::Split));
    assert_eq!(look(G::Tab, M::empty()), Some(Command::SwitchSide));
    assert_eq!(look(G::KP_Tab, M::empty()), Some(Command::SwitchSide));
    assert_eq!(look(G::Tab, M::CONTROL_MASK), Some(Command::NextSibling));
    assert_eq!(
        look(G::ISO_Left_Tab, M::SHIFT_MASK),
        Some(Command::PrevSibling)
    );
    assert_eq!(
        look(G::ISO_Left_Tab, M::SHIFT_MASK | M::CONTROL_MASK),
        Some(Command::PrevSibling)
    );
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
fn numpad_5_centers_only_with_numlock_off() {
    // NumLock off: Numpad-5 is KP_Begin, the center command.
    assert_eq!(
        tr(G::KP_Begin, M::empty()),
        Some(Key::plain(KeyCode::Center))
    );
    // NumLock on: KP_5 types the digit.
    assert_eq!(
        translate_key(G::KP_5.into_glib(), NUMLOCK),
        Some(Key::char('5'))
    );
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
fn caps_lock_keeps_the_typed_case_and_shift_flag() {
    // Caps Lock alone: GDK reports 'T' with the Lock bit, no Shift.
    let caps_t = tr(G::T, M::LOCK_MASK).unwrap();
    assert_eq!(caps_t, Key::char('T'));
    assert_eq!(caps_t.normalized(), Key::char('t'), "plain t command");
    // Caps Lock + Shift: GDK reports 't' with Shift.
    let caps_shift_t = tr(G::t, M::LOCK_MASK | M::SHIFT_MASK).unwrap();
    assert_eq!(caps_shift_t, Key::shift(KeyCode::Char('t')));
    assert_eq!(caps_shift_t.normalized(), Key::shift(KeyCode::Char('t')));
    // Caps Lock with Ctrl: still Ctrl-t.
    assert_eq!(
        tr(G::T, M::LOCK_MASK | M::CONTROL_MASK)
            .unwrap()
            .normalized(),
        Key::ctrl(KeyCode::Char('t'))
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
fn common_dead_keys_type_their_spacing_character() {
    let cases = [
        (G::dead_circumflex, '^'),
        (G::dead_grave, '`'),
        (G::dead_acute, '´'),
        (G::dead_tilde, '~'),
        (G::dead_diaeresis, '¨'),
    ];
    for (k, c) in cases {
        assert_eq!(tr(k, M::empty()), Some(Key::char(c)), "{k:?}");
    }
    // German layout: Shift + the acute dead key gives dead_grave.
    assert_eq!(
        tr(G::dead_grave, M::SHIFT_MASK).unwrap().normalized(),
        Key::char('`')
    );
}

#[test]
fn other_dead_keys_are_ignored() {
    for k in [
        G::dead_cedilla,
        G::dead_ogonek,
        G::dead_caron,
        G::dead_abovedot,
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

#[test]
fn super_and_hyper_chords_are_dropped() {
    assert_eq!(tr(G::t, M::SUPER_MASK), None);
    assert_eq!(tr(G::F7, M::HYPER_MASK), None);
    assert_eq!(tr(G::Left, M::SUPER_MASK | M::CONTROL_MASK), None);
    // X11 sometimes reports Meta together with Alt: still Alt.
    assert_eq!(
        tr(G::s, M::ALT_MASK | M::META_MASK),
        Some(Key::alt(KeyCode::Char('s')))
    );
}

#[test]
fn numpad_with_numlock_on_types_characters() {
    let nl = |k: G, extra: u32| translate_key(k.into_glib(), NUMLOCK | extra);
    assert_eq!(nl(G::KP_1, 0), Some(Key::char('1')));
    assert_eq!(nl(G::KP_Add, 0), Some(Key::char('+')));
    assert_eq!(nl(G::KP_Multiply, 0), Some(Key::char('*')));
    assert_eq!(nl(G::KP_Separator, 0), Some(Key::char(',')));
    assert_eq!(nl(G::KP_Decimal, 0), Some(Key::char('.')));
    assert_eq!(nl(G::KP_Enter, 0), Some(Key::plain(KeyCode::Enter)));
}

#[test]
fn numlock_does_not_break_ctrl_and_alt() {
    let nl = |k: G, m: M| translate_key(k.into_glib(), NUMLOCK | m.bits());
    assert_eq!(nl(G::Left, M::CONTROL_MASK), Some(Key::ctrl(KeyCode::Left)));
    assert_eq!(nl(G::F7, M::CONTROL_MASK), Some(Key::ctrl(KeyCode::F(7))));
    assert_eq!(
        nl(G::t, M::CONTROL_MASK),
        Some(Key::ctrl(KeyCode::Char('t')))
    );
    assert_eq!(nl(G::_3, M::ALT_MASK), Some(Key::alt(KeyCode::Char('3'))));
    assert_eq!(nl(G::F10, M::ALT_MASK), Some(Key::alt(KeyCode::F(10))));
    assert_eq!(
        nl(G::ISO_Left_Tab, M::SHIFT_MASK),
        Some(Key::shift(KeyCode::Tab))
    );
}

#[test]
fn german_layout_symbols_arrive_as_typed() {
    let shift = M::SHIFT_MASK.bits();
    // (key value, state as GDK reports it on a German keyboard, char)
    let cases = [
        (G::slash, shift, '/'),       // Shift-7
        (G::question, shift, '?'),    // Shift-ß
        (G::semicolon, shift, ';'),   // Shift-,
        (G::greater, shift, '>'),     // Shift-<
        (G::less, 0, '<'),            // <
        (G::bar, ALTGR, '|'),         // AltGr-<
        (G::backslash, ALTGR, '\\'),  // AltGr-ß
        (G::asterisk, shift, '*'),    // Shift-+
        (G::plus, 0, '+'),            // +
        (G::numbersign, 0, '#'),      // #
        (G::apostrophe, shift, '\''), // Shift-#
        (G::quotedbl, shift, '"'),    // Shift-2
    ];
    for (k, state, c) in cases {
        let key = translate_key(k.into_glib(), state).unwrap();
        assert_eq!(key.code, KeyCode::Char(c), "{k:?}");
        assert!(!key.mods.alt && !key.mods.ctrl, "{k:?}");
        assert_eq!(key.normalized(), Key::char(c), "{k:?}");
    }
}

#[test]
fn holding_ctrl_or_alt_is_tracked() {
    let c = M::CONTROL_MASK;
    let a = M::ALT_MASK;
    let held = |k: G, down, state| held_after(k, down, state);
    // The state of a modifier's own event does not include the change yet.
    assert_eq!(held(G::Control_L, true, M::empty()), Some(Held::Ctrl));
    assert_eq!(held(G::Control_R, false, c), None);
    assert_eq!(held(G::Alt_L, true, M::empty()), Some(Held::Alt));
    assert_eq!(held(G::Alt_L, false, a), None);
    assert_eq!(held(G::Control_L, false, c | a), Some(Held::Alt));
    // Other keys report the state; AltGr is not Alt.
    assert_eq!(held(G::a, true, c), Some(Held::Ctrl));
    assert_eq!(held(G::ISO_Level3_Shift, true, M::empty()), None);
    assert_eq!(held(G::Shift_L, true, M::empty()), None);
}

#[test]
fn jump_and_scroll_keys() {
    let shift = |code| Some(Key::shift(code));
    let cases = [
        (G::Up, KeyCode::Up),
        (G::Down, KeyCode::Down),
        (G::Page_Up, KeyCode::PgUp),
        (G::Page_Down, KeyCode::PgDn),
    ];
    for (g, code) in cases {
        assert_eq!(tr(g, M::SHIFT_MASK), shift(code));
        assert_eq!(tr(g, M::CONTROL_MASK), Some(Key::ctrl(code)));
    }
    // NumLock off, Shift held: the keypad types its digit, Shift reported.
    assert_eq!(tr(G::KP_1, M::SHIFT_MASK), shift(KeyCode::Char('1')));
    assert_eq!(tr(G::KP_5, M::SHIFT_MASK), shift(KeyCode::Char('5')));
    assert_eq!(tr(G::KP_9, M::SHIFT_MASK), shift(KeyCode::Char('9')));
}

#[test]
fn normalise_key_is_the_identity_on_linux() {
    use tzw_ui::platform::keys::normalise_key;
    for (k, code, m) in [
        (G::a, 38, M::empty()),
        (G::F1, 67, M::CONTROL_MASK),
        (G::ccedilla, 54, M::ALT_MASK | M::SHIFT_MASK),
        (G::Left, 113, M::SUPER_MASK),
    ] {
        assert_eq!(normalise_key(k, code, m), (k, m));
    }
}
