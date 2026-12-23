// SPDX-License-Identifier: GPL-3.0-or-later

//! Keys as the windowing system delivers them. Identity on every system today (there is no special mapping for the Command and Option keys of macOS).

use gtk4::gdk::{Key, ModifierType};

/// The key value and modifier state the key translation works on, from what the key event
/// carries (key value, hardware key code, modifier state). Identity on every system today.
pub fn normalise_key(key: Key, _keycode: u32, state: ModifierType) -> (Key, ModifierType) {
    (key, state)
}
