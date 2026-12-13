// SPDX-License-Identifier: GPL-3.0-or-later

//! Rename with sequential numbers (manual 3.3.1).

mod common;

use common::*;

#[test]
fn tagged_files_are_numbered_in_list_order() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["b.jpg", "a.jpg", "c.jpg"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter C-t C-r");
    set_line(&mut app, "shot:01:.*");
    act(&mut app, "Enter");
    for name in ["shot01.jpg", "shot02.jpg", "shot03.jpg"] {
        assert!(t.path().join(name).exists(), "{name}");
    }
    // `make` puts the name into the file: the first of the list was a.jpg.
    assert_eq!(
        std::fs::read(t.path().join("shot01.jpg")).unwrap(),
        b"a.jpg"
    );
}

#[test]
fn a_name_that_has_colons_is_edited_as_it_is() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["at 10:30:00.log"]);
    let mut app = app_on(t.path());
    press(&mut app, "Enter r");
    set_line(&mut app, "was 10:30:00.log");
    act(&mut app, "Enter");
    assert!(t.path().join("was 10:30:00.log").exists());
}
