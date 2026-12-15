// SPDX-License-Identifier: GPL-3.0-or-later

//! Case change of a file name (Tab in the rename line).

use tzw_core::casing::{recase, CaseState, Part};

#[test]
fn whole_name() {
    assert_eq!(
        recase("Foo bar.TXT", Part::All, CaseState::Upper),
        "FOO BAR.TXT"
    );
    assert_eq!(
        recase("Foo bar.TXT", Part::All, CaseState::Lower),
        "foo bar.txt"
    );
    assert_eq!(
        recase("Foo bar.TXT", Part::All, CaseState::Words),
        "Foo Bar.Txt"
    );
    assert_eq!(
        recase("Foo bar.TXT", Part::All, CaseState::Keep),
        "Foo bar.TXT"
    );
}

#[test]
fn extension_only() {
    assert_eq!(
        recase("Foo.TXT", Part::Extension, CaseState::Lower),
        "Foo.txt"
    );
    assert_eq!(
        recase("Foo.txt", Part::Extension, CaseState::Upper),
        "Foo.TXT"
    );
    assert_eq!(
        recase("a.tar.gz", Part::Extension, CaseState::Upper),
        "a.tar.GZ"
    );
    assert_eq!(
        recase(".profile", Part::Extension, CaseState::Upper),
        ".profile"
    );
    assert_eq!(recase("name.", Part::Extension, CaseState::Upper), "name.");
    assert_eq!(recase("noext", Part::Extension, CaseState::Upper), "noext");
    assert_eq!(
        recase("Foo.TXT", Part::Extension, CaseState::Keep),
        "Foo.TXT"
    );
}

#[test]
fn umlauts_and_order() {
    assert_eq!(recase("ärger", Part::All, CaseState::Upper), "ÄRGER");
    assert_eq!(recase("ÄRGER öl", Part::All, CaseState::Words), "Ärger Öl");
    let mut s = CaseState::Upper;
    let mut seen = vec![s];
    for _ in 0..4 {
        s = s.next();
        seen.push(s);
    }
    assert_eq!(
        seen,
        [
            CaseState::Upper,
            CaseState::Lower,
            CaseState::Words,
            CaseState::Keep,
            CaseState::Upper
        ]
    );
}
