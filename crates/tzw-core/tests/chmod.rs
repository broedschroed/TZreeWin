// SPDX-License-Identifier: GPL-3.0-or-later

//! Mode input: octal and chmod notation.

use tzw_core::chmod::ModeSpec;

const FILE: u32 = 0o100000;
const DIR: u32 = 0o040000;

#[track_caller]
fn check(spec: &str, from: u32, to: u32) {
    let s = ModeSpec::parse(spec).unwrap_or_else(|| panic!("{spec} refused"));
    let got = s.apply(from);
    assert_eq!(got, to, "{spec} on {from:o}: {got:o}");
}

#[test]
fn octal() {
    check("644", FILE | 0o777, 0o644);
    check("0755", FILE, 0o755);
    check("4755", FILE, 0o4755);
    check("1777", DIR, 0o1777);
    // Up to four digits clear the special bits of a file, but keep the
    // set-id bits of a directory, as chmod does; five digits clear them.
    check("755", FILE | 0o6755, 0o755);
    check("0755", FILE | 0o6755, 0o755);
    check("755", DIR | 0o3755, 0o2755);
    check("0755", DIR | 0o6755, 0o6755);
    check("1755", DIR | 0o2755, 0o3755);
    check("00755", DIR | 0o6755, 0o755);
    check("02755", DIR | 0o4755, 0o2755);
    check("00644", FILE | 0o4755, 0o644);
    check("g-s", DIR | 0o2755, 0o755);
}

#[test]
fn symbolic() {
    check("+x", FILE | 0o644, 0o755);
    check("-x", FILE | 0o755, 0o644);
    check("go-w", FILE | 0o666, 0o644);
    check("u=rw,go=r", FILE | 0o777, 0o644);
    check("a=r", FILE | 0o700, 0o444);
    check("=rw", FILE | 0o700, 0o666);
    check("u=", FILE | 0o777, 0o077);
    check("u+x-w", FILE | 0o600, 0o500);
    // X: execute for directories and for what anybody may execute already.
    check("a+X", FILE | 0o644, 0o644);
    check("a+X", FILE | 0o744, 0o755);
    check("a+X", DIR | 0o644, 0o755);
    check("u+x,go+X", FILE | 0o600, 0o711);
    check("u+s", FILE | 0o755, 0o4755);
    check("g+s", DIR | 0o755, 0o2755);
    check("o+s", FILE | 0o755, 0o755);
    check("+t", DIR | 0o777, 0o1777);
    check("u+t", DIR | 0o777, 0o777);
    check("o-t", DIR | 0o1777, 0o777);
    check("u=rwx", FILE | 0o4000, 0o700);
    check("o=r", FILE | 0o1777, 0o774);
    // A directory keeps its set-id bits under `=`.
    check("g=rx", DIR | 0o2775, 0o2755);
}

#[test]
fn invalid_input_is_refused() {
    for spec in [
        "",
        " ",
        "7",
        "77",
        "888",
        "12345",
        "000755",
        "0o755",
        "0o644",
        "+",
        "u",
        "u+",
        "x",
        "rw-r--r--",
        "u+q",
        "u+x,",
        ",u+x",
        "u+x go-w",
        "+x ",
        "g=u",
        "a+x;",
        "-",
        "64a",
    ] {
        assert!(ModeSpec::parse(spec).is_none(), "{spec:?}");
    }
}
