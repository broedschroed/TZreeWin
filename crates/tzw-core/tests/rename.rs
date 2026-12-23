// SPDX-License-Identifier: GPL-3.0-or-later

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

use tzw_core::ops::{Loc, OpEnv};
use tzw_core::rename::{
    apply_mask, change_case, find_replace, find_replace_ops, rename_tagged, rename_tagged_with,
    CaseMode,
};
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_core::view::FileRef;

fn mask(name: &str, m: &str) -> String {
    apply_mask(OsStr::new(name), m).into_string().unwrap()
}

/// Examples of manual 3.3.1.2 to 3.3.1.13, all applied to "ABC.DEF.XYZ".
#[test]
fn mask_manual_examples() {
    let cases: &[(&str, &str)] = &[
        // 3.3.1.2 substitution
        ("1*.*", "1BC.DEF.XYZ"),
        ("1*.2*", "1BC.DEF.2YZ"),
        ("1*.", "1BC.DEF"),
        ("1*", "1BC.DEF"),
        // 3.3.1.3 asterisk
        ("12*.*", "12C.DEF.XYZ"),
        ("*12.*", "ABC.D12.XYZ"),
        ("1*2.*3", "1BC.DE2.XY3"),
        ("1.*.2*3", "1.C.DEF.2Y3"),
        (".*1.2*", ".BC.DE1.2YZ"),
        // 3.3.1.5 question mark
        ("12345??.6??", "12345EF.6YZ"),
        ("??12345.?67", "AB12345.X67"),
        ("12??345.6?7", "12C.345.6Y7"),
        ("?1*2?.*", "A1C.D2F.XYZ"),
        ("?1*2???.*", "A1C2DEF.XYZ"),
        ("??1*2??.*", "AB1.2EF.XYZ"),
        (".??1.?2.*", ".BC1.E2.XYZ"),
        // 3.3.1.6 slash
        ("/*.*", "BC.DEF.XYZ"),
        ("*/.?/*", "ABC.DE.XZ"),
        ("??//*./*", "ABDEF.YZ"),
        ("1?///??.?/?", "1BEF.XZ"),
        // 3.3.1.7 excess substitution
        ("???.???123.*", "ABC.DEF123.XYZ"),
        ("1234??5678.*", "1234DE5678.XYZ"),
        ("1234/?/5678.?987*", "1234E5678.X987"),
        // 3.3.1.8 insufficient substitution
        ("123?.?", "123..X"),
        ("??123.?4", "AB123.X4"),
        ("12??34.5?", "12C.34.5Y"),
        // 3.3.1.9 excess wildcards
        ("12345678*.*9", "12345678.XY9"),
        ("*12345678.9*8", "12345678.9Y8"),
        ("1234*5678.9*87", "12345678.987"),
        ("1234????????.7?????*", "1234DEF.7YZ"),
        ("?????????123.?????4*", "ABC.DEF123.XYZ4"),
        ("12????????34.5????6*", "12C.DEF34.5YZ6"),
        ("??123????456??.*", "AB123EF456.XYZ"),
        ("1234////////.*", "1234.XYZ"),
        ("////////1234.*", "1234.XYZ"),
        ("////1234////.*", "1234.XYZ"),
        ("1??2//????3.*", "1BC2F3.XYZ"),
        // 3.3.1.10 priorities
        ("12???3456*.*", "12C.D3456.XYZ"),
        ("*12???3456.*", "12C.D3456.XYZ"),
        ("12???3*456.*", "12C.D3456.XYZ"),
        ("?1*2?????.*", "A12.DEF.XYZ"),
        ("?123*456?.*", "A123456.XYZ"),
        ("?12*34???.*", "A1234EF.XYZ"),
        ("?1234*5678?.9*876", "A12345678.9876"),
        ("12///3456*.*", "123456.XYZ"),
        ("*12///3456.*", "123456.XYZ"),
        ("//123*456/.*", "123456.XYZ"),
        // 3.3.1.11 insertion pair
        ("<12>*.<34>*", "12ABC.DEF.34XYZ"),
        ("<12>*", "12ABC.DEF"),
        ("*.<12>", "ABC.DEF.12"),
        ("*<12>.*<34>", "ABC.DEF12.XYZ34"),
        ("<12>??.<34>?", "12AB.34X"),
        ("??<12>.??<34>", "AB12.XY34"),
        ("?<12>?.?<3>?", "A12B.X3Y"),
        ("*<12>??.*<3>?", "ABC.D12EF.XY3Z"),
        ("??<12>*.?<3>*", "AB12C.DEF.X3YZ"),
        // 3.3.1.12 wildcards inside the insertion pair
        ("<12*34>.<5?6*>", "12ABC.DEF34.5X6YZ"),
        ("<*12>.<*3>", "ABC.DEF12.XYZ3"),
        ("<?1??2*3??>.<4?5>", "A1BC2.D3EF.4X5"),
        ("<?12/?34?/5>*.<?/6?>", "A12C34.5EF.X6Z"),
        // 3.3.1.13 period in insertion
        ("*.*<.123>", "ABC.DEF.XYZ.123"),
        ("1*.*<.234>", "1BC.DEF.XYZ.234"),
        ("*.*<1.2>", "ABC.DEF.XYZ1.2"),
        ("*.<1.2>*", "ABC.DEF.1.2XYZ"),
        ("*.??<1.2>*", "ABC.DEF.XY1.2Z"),
        ("*12?.?<.34>*", "ABC.12F.X.34YZ"),
    ];
    for (m, want) in cases {
        assert_eq!(mask("ABC.DEF.XYZ", m), *want, "mask {m}");
    }
}

#[test]
fn mask_invalid_leaves_name_unchanged() {
    for m in ["*123*.*", "*.*.123", "1*.23*.*", "*<12.*", "<1<2>>", "1>*"] {
        assert_eq!(mask("ABC.DEF.XYZ", m), "ABC.DEF.XYZ", "mask {m}");
    }
}

#[test]
fn mask_without_extension_and_dotfiles() {
    assert_eq!(mask("ABC", "1*"), "1BC");
    assert_eq!(mask("ABC", "*.txt"), "ABC.txt");
    // A leading dot does not start an extension section.
    assert_eq!(mask(".rc", "x*"), "xrc");
    // A mask without a period has an empty extension mask: the extension
    // is deleted (manual 3.3.1.2: "1*" = 1BC.DEF).
    assert_eq!(mask("a.txt", "*"), "a");
}

#[test]
fn mask_multibyte_and_non_utf8() {
    assert_eq!(mask("äb.txt", "?x*.*"), "äx.txt");
    let raw = OsString::from_vec(b"\xff.txt".to_vec());
    // Invalid bytes count as one position each and are kept verbatim.
    assert_eq!(apply_mask(&raw, "*.*").as_bytes(), b"\xff.txt");
    assert_eq!(apply_mask(&raw, "?<1>*.*").as_bytes(), b"\xff1.txt");
    assert_eq!(apply_mask(&raw, "x*.*").as_bytes(), b"x.txt");
}

fn fr(name: &str, find: &str, repl: &str) -> String {
    find_replace(OsStr::new(name), find, repl)
        .into_string()
        .unwrap()
}

fn fro(name: &str, find: &str, repl: &str, ops: &str) -> String {
    find_replace_ops(OsStr::new(name), find, repl, ops)
        .into_string()
        .unwrap()
}

#[test]
fn find_replace_defaults() {
    // Default: name section only, ignore case, all occurrences.
    assert_eq!(fr("ABC.DEF.XYZ", "def", "123"), "ABC.123.XYZ");
    assert_eq!(fr("abcABCabc.txt", "abc", "x"), "xxx.txt");
    // Periods never match the extension period; extension is untouched.
    assert_eq!(fr("a.txt", "txt", "doc"), "a.txt");
    // The replacement is not searched again.
    assert_eq!(fr("aa.x", "a", "aa"), "aaaa.x");
    // Empty replacement deletes; empty find does nothing.
    assert_eq!(fr("a-b.x", "-", ""), "ab.x");
    assert_eq!(fr("a.x", "", "z"), "a.x");
}

#[test]
fn find_replace_operation_codes() {
    assert_eq!(fro("a.txt", "txt", "doc", "E"), "a.doc");
    assert_eq!(fro("txt.txt", "txt", "doc", "B"), "doc.doc");
    assert_eq!(fro("a.b.txt", ".", "_", "N"), "a_b.txt");
    assert_eq!(fro("a.b.txt", ".", "_", "X"), "a_b_txt");
    assert_eq!(fro("Ab.ab", "AB", "x", "C"), "Ab.ab");
    assert_eq!(fro("AB.ab", "AB", "x", "c"), "x.ab");
    // Occurrence limits, forward and from the end.
    assert_eq!(fro("aaaa.x", "a", "b", "2"), "bbaa.x");
    assert_eq!(fro("aaaa.x", "a", "b", "-1"), "aaab.x");
    assert_eq!(fro("aaaa.x", "a", "b", "-2"), "aabb.x");
    // Separate strings only.
    assert_eq!(
        fro("cat concat cat.x", "cat", "dog", "S"),
        "dog concat dog.x"
    );
    // Change case after the replacement, only on the targeted section.
    assert_eq!(fro("abc.def", "b", "X", "U"), "AXC.def");
    assert_eq!(fro("abc.def", "", "", "BU"), "ABC.DEF");
    assert_eq!(fro("ABC.DEF", "", "", "EL"), "ABC.def");
    assert_eq!(
        fro("hello big world.txt", "", "", "W"),
        "Hello Big World.txt"
    );
    // Invalid codes (two name operators, unknown letter): unchanged.
    assert_eq!(fro("a.txt", "a", "b", "NE"), "a.txt");
    assert_eq!(fro("a.txt", "a", "b", "Q"), "a.txt");
}

#[test]
fn find_replace_non_utf8_is_lossless() {
    let raw = OsString::from_vec(b"\xffa.txt".to_vec());
    assert_eq!(find_replace(&raw, "a", "b").as_bytes(), b"\xffb.txt");
    assert_eq!(find_replace(&raw, "zz", "b").as_bytes(), b"\xffa.txt");
}

#[test]
fn case_changes() {
    let c = |n: &str, m| change_case(OsStr::new(n), m).into_string().unwrap();
    assert_eq!(c("Abc Def.TxT", CaseMode::Upper), "ABC DEF.TXT");
    assert_eq!(c("Abc Def.TxT", CaseMode::Lower), "abc def.txt");
    assert_eq!(
        c("aBC dEF-gHI_jkl.TXT", CaseMode::Title),
        "Abc Def-Ghi_Jkl.Txt"
    );
    assert_eq!(c("äbc.txt", CaseMode::Upper), "ÄBC.TXT");
    let raw = OsString::from_vec(b"\xffab.txt".to_vec());
    assert_eq!(change_case(&raw, CaseMode::Upper).as_bytes(), b"\xffAB.TXT");
}

// --- rename_tagged -----------------------------------------------------------

fn logged(root: &Path) -> Tree {
    let mut tree = Tree::new(root.to_path_buf());
    let r = tree.root();
    log_dir(
        &mut tree,
        r,
        true,
        &LogOptions::default(),
        &CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    tree
}

fn fref(tree: &Tree, name: impl AsRef<OsStr>) -> FileRef {
    let d = tree.root();
    let idx = tree
        .files(d)
        .iter()
        .position(|f| f.name == name.as_ref())
        .unwrap_or_else(|| panic!("no file {:?}", name.as_ref()));
    FileRef { dir: d, idx }
}

fn names(tree: &Tree) -> Vec<OsString> {
    tree.files(tree.root())
        .iter()
        .map(|f| f.name.clone())
        .collect()
}

fn tagged(tree: &Tree, name: &str) -> bool {
    tree.files(tree.root())
        .iter()
        .find(|f| f.name == name)
        .unwrap()
        .tagged_on(0)
}

fn upper(n: &OsStr) -> OsString {
    change_case(n, CaseMode::Upper)
}

fn setup(files: &[(&str, &str)]) -> (tempfile::TempDir, Tree) {
    let t = tempfile::tempdir().unwrap();
    for (n, c) in files {
        fs::write(t.path().join(n), c).unwrap();
    }
    let tree = logged(t.path());
    (t, tree)
}

#[test]
#[cfg(target_os = "linux")] // macOS APFS is case-insensitive; a.txt and A.TXT are the same file
fn renames_files_and_keeps_tags() {
    let (t, mut tree) = setup(&[("a.txt", "A"), ("b.txt", "B")]);
    let items = [fref(&tree, "a.txt"), fref(&tree, "b.txt")];
    for r in &items {
        tree.files_mut(r.dir)[r.idx].set_tagged_on(0, true);
    }
    let rep = rename_tagged(&mut tree, &items, upper, &CancelToken::default());
    assert_eq!((rep.done, rep.skipped), (2, 0));
    assert!(rep.failed.is_empty() && rep.conflicts.is_empty());
    assert_eq!(fs::read_to_string(t.path().join("A.TXT")).unwrap(), "A");
    assert_eq!(fs::read_to_string(t.path().join("B.TXT")).unwrap(), "B");
    assert!(!t.path().join("a.txt").exists());
    assert_eq!(names(&tree), ["A.TXT", "B.TXT"]);
    assert!(tagged(&tree, "A.TXT") && tagged(&tree, "B.TXT"));
}

#[test]
fn entries_stay_sorted_after_rename() {
    let (_t, mut tree) = setup(&[("a", ""), ("b", ""), ("c", "")]);
    let items = [fref(&tree, "a")];
    let rep = rename_tagged(&mut tree, &items, |_| "z".into(), &CancelToken::default());
    assert_eq!(rep.done, 1);
    assert_eq!(names(&tree), ["b", "c", "z"]);
}

#[test]
fn unchanged_name_is_skipped() {
    let (t, mut tree) = setup(&[("A.TXT", "x")]);
    let items = [fref(&tree, "A.TXT")];
    tree.files_mut(items[0].dir)[0].set_tagged_on(0, true);
    let rep = rename_tagged(&mut tree, &items, upper, &CancelToken::default());
    assert_eq!((rep.done, rep.skipped), (0, 1));
    assert!(rep.failed.is_empty() && rep.conflicts.is_empty());
    assert!(t.path().join("A.TXT").exists());
    assert!(tagged(&tree, "A.TXT"));
}

#[test]
#[cfg(target_os = "linux")] // macOS APFS is case-insensitive; a.txt and A.TXT are the same file
fn existing_target_is_a_conflict_not_overwritten() {
    let (t, mut tree) = setup(&[("a.txt", "A"), ("A.TXT", "other")]);
    let items = [fref(&tree, "a.txt")];
    tree.files_mut(items[0].dir)[items[0].idx].set_tagged_on(0, true);
    let rep = rename_tagged(&mut tree, &items, upper, &CancelToken::default());
    assert_eq!(rep.done, 0);
    assert_eq!(rep.conflicts.len(), 1);
    assert_eq!(rep.conflicts[0].0, t.path().join("a.txt"));
    assert_eq!(rep.conflicts[0].1, t.path().join("A.TXT"));
    assert_eq!(fs::read_to_string(t.path().join("A.TXT")).unwrap(), "other");
    assert_eq!(fs::read_to_string(t.path().join("a.txt")).unwrap(), "A");
    assert!(tagged(&tree, "a.txt"));
}

#[test]
fn two_files_to_the_same_name_second_conflicts() {
    let (t, mut tree) = setup(&[("a", "A"), ("b", "B")]);
    let items = [fref(&tree, "a"), fref(&tree, "b")];
    let rep = rename_tagged(&mut tree, &items, |_| "z".into(), &CancelToken::default());
    assert_eq!((rep.done, rep.conflicts.len()), (1, 1));
    assert_eq!(fs::read_to_string(t.path().join("z")).unwrap(), "A");
    assert_eq!(fs::read_to_string(t.path().join("b")).unwrap(), "B");
}

#[test]
fn chain_a_to_b_and_b_to_c_loses_nothing() {
    let (t, mut tree) = setup(&[("a", "A"), ("b", "B")]);
    let items = [fref(&tree, "a"), fref(&tree, "b")];
    let f = |n: &OsStr| {
        if n == "a" {
            "b".into()
        } else {
            "c".into()
        }
    };
    let rep = rename_tagged(&mut tree, &items, f, &CancelToken::default());
    assert_eq!(rep.done, 2, "{:?}", rep.conflicts);
    assert_eq!(fs::read_to_string(t.path().join("b")).unwrap(), "A");
    assert_eq!(fs::read_to_string(t.path().join("c")).unwrap(), "B");
    assert!(!t.path().join("a").exists());
    assert_eq!(names(&tree), ["b", "c"]);
}

#[test]
fn swap_cycle_is_reported_and_nothing_is_lost() {
    let (t, mut tree) = setup(&[("a", "A"), ("b", "B")]);
    let items = [fref(&tree, "a"), fref(&tree, "b")];
    let f = |n: &OsStr| {
        if n == "a" {
            "b".into()
        } else {
            "a".into()
        }
    };
    let rep = rename_tagged(&mut tree, &items, f, &CancelToken::default());
    assert_eq!(rep.done, 0);
    assert_eq!(rep.conflicts.len(), 2);
    assert_eq!(fs::read_to_string(t.path().join("a")).unwrap(), "A");
    assert_eq!(fs::read_to_string(t.path().join("b")).unwrap(), "B");
}

#[test]
fn invalid_new_names_fail_and_run_continues() {
    let (t, mut tree) = setup(&[("a", ""), ("b", ""), ("c", ""), ("d", ""), ("e", "")]);
    let items: Vec<FileRef> = ["a", "b", "c", "d", "e"]
        .iter()
        .map(|n| fref(&tree, n))
        .collect();
    let f = |n: &OsStr| -> OsString {
        match n.to_str().unwrap() {
            "a" => "".into(),
            "b" => "x/y".into(),
            "c" => OsString::from_vec(b"n\0m".to_vec()),
            "d" => "..".into(),
            _ => "ok".into(),
        }
    };
    let rep = rename_tagged(&mut tree, &items, f, &CancelToken::default());
    assert_eq!(rep.failed.len(), 4);
    assert_eq!(rep.done, 1);
    assert!(t.path().join("ok").exists());
    for n in ["a", "b", "c", "d"] {
        assert!(t.path().join(n).exists(), "{n}");
    }
}

#[test]
fn dot_new_name_is_rejected() {
    let (_t, mut tree) = setup(&[("a", "")]);
    let items = [fref(&tree, "a")];
    let rep = rename_tagged(&mut tree, &items, |_| ".".into(), &CancelToken::default());
    assert_eq!((rep.done, rep.failed.len()), (0, 1));
}

#[test]
#[cfg(target_os = "linux")] // macOS APFS is case-insensitive; a→A and b→B are same-name renames
fn missing_file_is_reported_failed() {
    let (t, mut tree) = setup(&[("a", ""), ("b", "")]);
    let items = [fref(&tree, "a"), fref(&tree, "b")];
    fs::remove_file(t.path().join("a")).unwrap();
    let rep = rename_tagged(&mut tree, &items, upper, &CancelToken::default());
    assert_eq!((rep.done, rep.failed.len()), (1, 1));
    assert_eq!(rep.failed[0].0, t.path().join("a"));
    assert!(t.path().join("B").exists());
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn non_utf8_name_is_unchanged_when_nothing_changes() {
    let t = tempfile::tempdir().unwrap();
    let raw = OsString::from_vec(b"\xff.txt".to_vec());
    fs::write(t.path().join(&raw), "x").unwrap();
    let mut tree = logged(t.path());
    let items = [fref(&tree, &raw)];
    // The mask keeps everything: no-op, the odd bytes survive.
    let rep = rename_tagged(
        &mut tree,
        &items,
        |n| apply_mask(n, "*.*"),
        &CancelToken::default(),
    );
    assert_eq!((rep.done, rep.skipped), (0, 1));
    assert!(t.path().join(&raw).exists());
    // Upper-casing changes only the valid part.
    let rep = rename_tagged(&mut tree, &items, upper, &CancelToken::default());
    assert_eq!(rep.done, 1);
    assert!(t
        .path()
        .join(OsString::from_vec(b"\xff.TXT".to_vec()))
        .exists());
}

#[test]
fn cancel_leaves_everything_untouched() {
    let (t, mut tree) = setup(&[("a", ""), ("b", "")]);
    let items = [fref(&tree, "a"), fref(&tree, "b")];
    let cancel = CancelToken::default();
    cancel.cancel();
    let rep = rename_tagged(&mut tree, &items, upper, &cancel);
    assert_eq!(rep.done, 0);
    assert!(t.path().join("a").exists() && t.path().join("b").exists());
    assert_eq!(names(&tree), ["a", "b"]);
}

#[test]
#[cfg(target_os = "linux")] // macOS APFS is case-insensitive; a and A are the same file
fn duplicate_items_are_renamed_once() {
    let (_t, mut tree) = setup(&[("a", "")]);
    let r = fref(&tree, "a");
    let rep = rename_tagged(&mut tree, &[r, r], upper, &CancelToken::default());
    assert_eq!((rep.done, rep.failed.len(), rep.conflicts.len()), (1, 0, 0));
}

#[test]
fn mask_through_rename_tagged() {
    let (t, mut tree) = setup(&[("ABC.DEF", "")]);
    let items = [fref(&tree, "ABC.DEF")];
    let rep = rename_tagged(
        &mut tree,
        &items,
        |n| apply_mask(n, "1*.2*"),
        &CancelToken::default(),
    );
    assert_eq!(rep.done, 1);
    assert!(t.path().join("1BC.2EF").exists());
}

// --- atomic no-replace (renameat2) ------------------------------------------

fn eperm(_: &Loc, _: &Loc) -> std::io::Result<()> {
    Err(std::io::Error::from_raw_os_error(1))
}

fn einval(_: &Loc, _: &Loc) -> std::io::Result<()> {
    Err(std::io::Error::from_raw_os_error(22))
}

fn intruder_then_real(from: &Loc, to: &Loc) -> std::io::Result<()> {
    to.write_file(b"intruder")?;
    (OpEnv::default().rename_noreplace)(from, to)
}

fn run_env(
    files: &[(&str, &str)],
    env: OpEnv,
) -> (tempfile::TempDir, Tree, tzw_core::ops::OpReport) {
    let (t, mut tree) = setup(files);
    let items: Vec<FileRef> = files.iter().map(|(n, _)| fref(&tree, n)).collect();
    let rep = rename_tagged_with(&mut tree, &items, upper, &CancelToken::default(), &env);
    (t, tree, rep)
}

#[test]
#[cfg(target_os = "linux")] // macOS APFS is case-insensitive; a and A are the same file
fn rename_is_atomic_when_hard_links_are_refused() {
    // protected_hardlinks: link() gives EPERM for files of other users.
    use std::os::unix::fs::MetadataExt;
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a"), "A").unwrap();
    let ino = fs::metadata(t.path().join("a")).unwrap().ino();
    let mut tree = logged(t.path());
    let items = [fref(&tree, "a")];
    let env = OpEnv {
        hard_link: eperm,
        copy_file: |_, _, _| Err(std::io::Error::other("copy must not be used")),
        ..OpEnv::default()
    };
    let rep = rename_tagged_with(&mut tree, &items, upper, &CancelToken::default(), &env);
    assert_eq!((rep.done, rep.failed.len()), (1, 0));
    assert_eq!(fs::metadata(t.path().join("A")).unwrap().ino(), ino);
}

#[test]
#[cfg(target_os = "linux")] // macOS APFS is case-insensitive; a and A are the same file
fn rename_falls_back_to_hard_link_when_noreplace_is_unsupported() {
    let env = OpEnv {
        rename_noreplace: einval,
        ..OpEnv::default()
    };
    let (t, _, rep) = run_env(&[("a", "A")], env);
    assert_eq!((rep.done, rep.failed.len()), (1, 0));
    assert_eq!(fs::read_to_string(t.path().join("A")).unwrap(), "A");
    assert!(!t.path().join("a").exists());
}

#[test]
#[cfg(target_os = "linux")] // macOS APFS is case-insensitive; a and A are the same file
fn rename_without_noreplace_and_links_uses_the_exclusive_copy() {
    let env = OpEnv {
        rename_noreplace: einval,
        hard_link: eperm,
        ..OpEnv::default()
    };
    let (t, tree, rep) = run_env(&[("a", "A")], env);
    assert_eq!((rep.done, rep.failed.len()), (1, 0));
    assert_eq!(fs::read_to_string(t.path().join("A")).unwrap(), "A");
    assert!(!t.path().join("a").exists());
    assert_eq!(names(&tree), ["A"]);
}

thread_local! {
    /// The directory the flush hooks list, and per call `<what> <entries>`.
    static FLUSHED: std::cell::RefCell<(std::path::PathBuf, Vec<String>)> =
        std::cell::RefCell::new(Default::default());
}

fn watch_flushes(dir: &Path) {
    FLUSHED.with(|f| *f.borrow_mut() = (dir.to_path_buf(), Vec::new()));
}

fn flushes() -> Vec<String> {
    FLUSHED.with(|f| f.borrow().1.clone())
}

fn note_flush(what: &str) {
    FLUSHED.with(|f| {
        let mut f = f.borrow_mut();
        let mut names: Vec<String> = fs::read_dir(&f.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        f.1.push(format!("{what} {}", names.join(",")));
    });
}

fn recording_fsync(f: &fs::File) -> std::io::Result<()> {
    note_flush(if f.metadata()?.is_dir() {
        "fsync-dir"
    } else {
        "fsync"
    });
    Ok(())
}

fn recording_syncfs(_: &fs::File) -> std::io::Result<()> {
    note_flush("syncfs");
    Ok(())
}

/// No renameat2 flags, no hard links: the copy fallback.
fn copying_env() -> OpEnv {
    OpEnv {
        rename_noreplace: einval,
        hard_link: eperm,
        fsync: recording_fsync,
        syncfs: recording_syncfs,
        ..OpEnv::default()
    }
}

#[test]
#[cfg(target_os = "linux")] // macOS APFS is case-insensitive; a and A are the same file
fn the_copy_fallback_flushes_before_the_old_name_is_removed() {
    let (t, mut tree) = setup(&[("a", "A")]);
    watch_flushes(t.path());
    let items = vec![fref(&tree, "a")];
    let rep = rename_tagged_with(
        &mut tree,
        &items,
        upper,
        &CancelToken::default(),
        &copying_env(),
    );
    assert_eq!((rep.done, rep.failed.len()), (1, 0));
    assert_eq!(flushes(), ["fsync A,a", "fsync-dir A,a"]);
    assert!(!t.path().join("a").exists());
}

#[test]
#[cfg(target_os = "linux")] // macOS APFS is case-insensitive; a and A are the same file
fn a_failed_flush_keeps_the_old_name_and_removes_the_copy() {
    let env = OpEnv {
        fsync: |_| Err(std::io::Error::from_raw_os_error(5)),
        ..copying_env()
    };
    let (t, tree, rep) = run_env(&[("a", "A")], env);
    assert_eq!((rep.done, rep.failed.len()), (0, 1));
    let why = rep.failed[0].1.to_string();
    assert!(why.contains("disk"), "{why}");
    assert_eq!(fs::read_to_string(t.path().join("a")).unwrap(), "A");
    assert!(!t.path().join("A").exists());
    assert_eq!(names(&tree), ["a"]);
}

#[test]
#[cfg(target_os = "linux")] // macOS APFS is case-insensitive; a and A are the same file
fn a_file_changed_while_it_was_copied_keeps_its_old_name() {
    thread_local! {
        static SRC: std::cell::RefCell<std::path::PathBuf> = Default::default();
    }
    fn copy_and_append(from: &fs::File, to: &fs::File, _: &CancelToken) -> std::io::Result<u64> {
        let (mut from, mut to) = (from, to);
        let n = std::io::copy(&mut from, &mut to)?;
        let src = SRC.with(|s| s.borrow().clone());
        let mut h = fs::OpenOptions::new().append(true).open(src)?;
        std::io::Write::write_all(&mut h, b"more")?;
        Ok(n)
    }
    let (t, mut tree) = setup(&[("a", "A")]);
    SRC.with(|s| *s.borrow_mut() = t.path().join("a"));
    watch_flushes(t.path());
    let items = vec![fref(&tree, "a")];
    let env = OpEnv {
        copy_file: copy_and_append,
        ..copying_env()
    };
    let rep = rename_tagged_with(&mut tree, &items, upper, &CancelToken::default(), &env);
    assert_eq!((rep.done, rep.failed.len()), (0, 1));
    let why = rep.failed[0].1.to_string();
    assert!(why.contains("changed after it was copied"), "{why}");
    assert_eq!(fs::read_to_string(t.path().join("a")).unwrap(), "Amore");
    assert!(!t.path().join("A").exists());
}

#[test]
#[cfg(target_os = "linux")] // macOS APFS is case-insensitive; a and A are the same file
fn renames_without_a_copy_do_not_flush() {
    let (t, mut tree) = setup(&[("a", "A")]);
    watch_flushes(t.path());
    let items = vec![fref(&tree, "a")];
    let env = OpEnv {
        fsync: recording_fsync,
        syncfs: recording_syncfs,
        ..OpEnv::default()
    };
    let rep = rename_tagged_with(&mut tree, &items, upper, &CancelToken::default(), &env);
    assert_eq!(rep.done, 1);
    assert!(flushes().is_empty());
}

#[test]
#[cfg(target_os = "linux")] // macOS APFS is case-insensitive; a and A are the same file
fn exclusive_copy_fallback_never_replaces_an_intruder() {
    fn link_and_intrude(_: &Loc, to: &Loc) -> std::io::Result<()> {
        to.write_file(b"intruder")?;
        Err(std::io::Error::from_raw_os_error(1))
    }
    let env = OpEnv {
        rename_noreplace: einval,
        hard_link: link_and_intrude,
        ..OpEnv::default()
    };
    let (t, _, rep) = run_env(&[("a", "A")], env);
    assert_eq!((rep.done, rep.conflicts.len()), (0, 1));
    assert_eq!(fs::read(t.path().join("A")).unwrap(), b"intruder");
    assert_eq!(fs::read_to_string(t.path().join("a")).unwrap(), "A");
}

#[test]
#[cfg(target_os = "linux")] // macOS APFS is case-insensitive; a and A are the same file
fn a_target_appearing_before_the_atomic_rename_is_never_replaced() {
    let env = OpEnv {
        rename_noreplace: intruder_then_real,
        ..OpEnv::default()
    };
    let (t, tree, rep) = run_env(&[("a", "A")], env);
    assert_eq!((rep.done, rep.conflicts.len()), (0, 1));
    assert_eq!(rep.conflicts[0].1, t.path().join("A"));
    assert_eq!(fs::read(t.path().join("A")).unwrap(), b"intruder");
    assert_eq!(fs::read_to_string(t.path().join("a")).unwrap(), "A");
    assert_eq!(names(&tree), ["a"]);
}

#[test]
#[cfg(target_os = "linux")] // macOS APFS is case-insensitive; a and A are the same file
fn failed_unlink_after_link_keeps_the_only_link() {
    // The source vanishes between link and unlink: the new name is then
    // the only link and must not be removed by the cleanup.
    fn link_then_steal(from: &Loc, to: &Loc) -> std::io::Result<()> {
        from.hard_link_to(to)?;
        from.unlink()
    }
    let env = OpEnv {
        rename_noreplace: einval,
        hard_link: link_then_steal,
        ..OpEnv::default()
    };
    let (t, _, rep) = run_env(&[("a", "A")], env);
    assert_eq!(rep.failed.len(), 1);
    assert_eq!(fs::read_to_string(t.path().join("A")).unwrap(), "A");
}

#[test]
fn valid_ops_accepts_exactly_what_find_replace_ops_accepts() {
    use tzw_core::rename::valid_ops;
    for ok in ["", "N", "eu", "X C 3", "-2S", "BW", "i"] {
        let ok = ok.replace(' ', "");
        assert!(valid_ops(&ok), "{ok}");
    }
    for bad in ["Q", "NE", "IC", "LU", "-", "12", "--1"] {
        assert!(!valid_ops(bad), "{bad}");
        // Invalid codes leave the name unchanged in find_replace_ops.
        assert_eq!(
            tzw_core::rename::find_replace_ops(OsStr::new("abc"), "a", "x", bad),
            "abc"
        );
    }
}
