// SPDX-License-Identifier: GPL-3.0-or-later

//! Keys as the windowing system delivers them.

use gtk4::gdk::{Key, ModifierType};

/// The key value and modifier state to pass to key translation, derived from
/// what the key event carries (key value, hardware key code, modifier state).
#[cfg(not(target_os = "macos"))]
pub fn normalise_key(key: Key, _keycode: u32, state: ModifierType) -> (Key, ModifierType) {
    (key, state)
}

/// macOS: when the Option key (= Alt) is held with another key, GDK may
/// deliver the composed Unicode character the combination produces in the
/// current keyboard layout (e.g. Option+X → ≈ on a US layout) rather than
/// the plain base character. The core key bindings expect the base character,
/// so look it up via `Display::map_keycode` (hardware keycode, level 0).
#[cfg(target_os = "macos")]
pub fn normalise_key(key: Key, keycode: u32, state: ModifierType) -> (Key, ModifierType) {
    use gtk4::gdk::prelude::DisplayExtManual;
    use gtk4::gdk::Display;
    if state.contains(ModifierType::ALT_MASK) {
        if let Some(entries) = Display::default().and_then(|d| d.map_keycode(keycode)) {
            if let Some((_, base)) = entries
                .iter()
                .find(|(km, _)| km.group() == 0 && km.level() == 0)
            {
                return (*base, state);
            }
        }
    }
    (key, state)
}
