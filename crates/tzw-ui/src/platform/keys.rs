// SPDX-License-Identifier: GPL-3.0-or-later

//! Keys as the windowing system delivers them. Linux: as they are.

use gtk4::gdk::{Key, ModifierType};

/// The key value and modifier state the key translation works on, from what the key event
/// carries (key value, hardware key code, modifier state). Identity on Linux.
pub fn normalise_key(key: Key, _keycode: u32, state: ModifierType) -> (Key, ModifierType) {
    (key, state)
}
