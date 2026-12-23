// SPDX-License-Identifier: GPL-3.0-or-later

//! Terminals: the ones looked for when nothing says which to use, and the one the desktop's
//! settings name.

/// Terminals looked for when nothing else says which one to use (Linux).
#[cfg(not(target_os = "macos"))]
const CANDIDATES: [&str; 8] = [
    "x-terminal-emulator",
    "gnome-terminal",
    "konsole",
    "xfce4-terminal",
    "mate-terminal",
    "alacritty",
    "kitty",
    "xterm",
];

/// On macOS the system-provided `open` command opens Terminal.app; the
/// terminal logic in [`crate::launch`] handles the Terminal.app specifics.
#[cfg(target_os = "macos")]
const CANDIDATES: [&str; 1] = ["open"];

/// The terminals tried in this order, the first one in the search path wins.
pub fn terminal_candidates() -> &'static [&'static str] {
    &CANDIDATES
}

/// The settings schemas that name the desktop's terminal (Cinnamon, GNOME), key `exec`.
#[cfg(feature = "gtk")]
pub(crate) const DESKTOP_SCHEMAS: [&str; 2] = [
    "org.cinnamon.desktop.default-applications.terminal",
    "org.gnome.desktop.default-applications.terminal",
];

/// The terminal chosen in the desktop's settings, as its command line, if any.
#[cfg(feature = "gtk")]
pub fn desktop_terminal() -> Option<String> {
    use gtk4::gio;
    use gtk4::prelude::*;
    DESKTOP_SCHEMAS.into_iter().find_map(|schema| {
        let source = gio::SettingsSchemaSource::default()?;
        source.lookup(schema, true)?;
        Some(gio::Settings::new(schema).string("exec").to_string())
    })
}

#[cfg(all(test, feature = "gtk"))]
mod tests {
    #[test]
    fn the_desktop_schemas_are_asked_in_order_cinnamon_first() {
        assert_eq!(
            super::DESKTOP_SCHEMAS,
            [
                "org.cinnamon.desktop.default-applications.terminal",
                "org.gnome.desktop.default-applications.terminal"
            ]
        );
    }
}
