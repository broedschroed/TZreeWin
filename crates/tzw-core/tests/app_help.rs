// SPDX-License-Identifier: GPL-3.0-or-later

//! F1 asks for the manual, Shift-F1 says what program this is.

mod common;

use common::*;
use tzw_core::app::Effect;

#[test]
fn f1_asks_for_the_manual_and_keeps_what_was_open() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a"]);
    let mut app = app_on(t.path());
    assert_eq!(press(&mut app, "F1"), [Effect::OpenManual]);
    press(&mut app, "Enter f");
    set_line(&mut app, "*.x");
    assert_eq!(press(&mut app, "F1"), [Effect::OpenManual]);
    assert_eq!(app.input().unwrap().1.text, "*.x");
}

#[test]
fn shift_f1_names_program_version_and_licence() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a"]);
    let mut app = app_on(t.path());
    press(&mut app, "S-F1");
    let message = app.message().unwrap();
    for wanted in ["TZreeWin", env!("CARGO_PKG_VERSION"), "GPL-3.0-or-later"] {
        assert!(message.contains(wanted), "{message}");
    }
}
