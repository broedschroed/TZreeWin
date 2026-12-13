// SPDX-License-Identifier: GPL-3.0-or-later

//! `ls -l` style mode strings, directory modes in the tree and the display
//! format of the file window.

mod common;

use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};

use common::*;
use tzw_core::attrs::mode_string;
use tzw_core::view::DisplayMode;

#[test]
fn modes_look_like_ls() {
    for (mode, text) in [
        (0o100644, "-rw-r--r--"),
        (0o100755, "-rwxr-xr-x"),
        (0o040750, "drwxr-x---"),
        (0o120777, "lrwxrwxrwx"),
        (0o010600, "prw-------"),
        (0o140755, "srwxr-xr-x"),
        (0o060660, "brw-rw----"),
        (0o020666, "crw-rw-rw-"),
        (0o104755, "-rwsr-xr-x"),
        (0o104644, "-rwSr--r--"),
        (0o102755, "-rwxr-sr-x"),
        (0o102745, "-rwxr-Sr-x"),
        (0o041777, "drwxrwxrwt"),
        (0o041776, "drwxrwxrwT"),
        (0o107000, "---S--S--T"),
    ] {
        assert_eq!(mode_string(mode), text, "{mode:o}");
    }
}

fn set(p: &std::path::Path, mode: u32) {
    fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn the_tree_knows_the_modes_of_its_directories() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["d/sub/"]);
    set(t.path(), 0o755);
    set(&t.path().join("d"), 0o750);
    set(&t.path().join("d/sub"), 0o700);
    let mut app = app_on(t.path());
    let root = app.tree().root();
    assert_eq!(app.tree().dir_mode(root) & 0o7777, 0o755);
    let d = find(&app, "d").unwrap();
    assert_eq!(app.tree().dir_mode(d), 0o040750);
    assert_eq!(
        app.tree().dir_mode(find(&app, "d/sub").unwrap()) & 0o777,
        0o700
    );
    // A background log installs them too.
    set(&t.path().join("d"), 0o711);
    let fresh = logged(t.path(), true);
    app.install_log(root, fresh);
    assert_eq!(app.tree().dir_mode(d) & 0o777, 0o711);
    // And a newly made directory has its mode.
    press(&mut app, "m n e w");
    act(&mut app, "Enter");
    assert_eq!(
        app.tree().dir_mode(find(&app, "new").unwrap()) & 0o170000,
        0o040000
    );
}

#[test]
fn a_link_is_shown_as_a_link() {
    let t = tempfile::tempdir().unwrap();
    symlink("nowhere", t.path().join("l")).unwrap();
    let app = app_on(t.path());
    let f = &app.tree().files(app.tree().root())[0];
    assert!(mode_string(f.mode).starts_with('l'));
}

#[test]
fn alt_f_cycles_the_display_format_of_one_side() {
    let t = tempfile::tempdir().unwrap();
    make(t.path(), &["a"]);
    let mut app = app_on(t.path());
    assert_eq!(app.pane().display, DisplayMode::Standard);
    press(&mut app, "A-f");
    assert_eq!(app.pane().display, DisplayMode::Attributes);
    press(&mut app, "Enter A-f");
    assert_eq!(app.pane().display, DisplayMode::LongName);
    press(&mut app, "F8 Tab A-f");
    assert_eq!(app.pane().display, DisplayMode::Standard);
    assert_eq!(app.inactive_pane().unwrap().display, DisplayMode::LongName);
}
