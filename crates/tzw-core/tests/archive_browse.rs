// SPDX-License-Identifier: GPL-3.0-or-later

//! Browsing an archive as a tree: Shift-F5 / Alt-F5 / Alt-Shift-F5 open
//! it, every window works on it, the guard refuses everything that would
//! touch the disk, run a program or change the tree, Esc leaves it and the
//! real tree comes back as it was.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tzw_archive::Format;
use tzw_core::app::{App, Effect, NOT_IN_ARCHIVE};
use tzw_core::archive_tree::{self, Limits};
use tzw_core::keys::{Command, Key, KeyCode, Mods, Scope, Window, BINDINGS};
use tzw_core::tree::{log_dir, CancelToken, LogOptions, Tree};
use tzw_core::view::WindowKind;

fn key(tok: &str) -> Key {
    let mut mods = Mods::default();
    let mut rest = tok;
    loop {
        if rest.len() > 2 && rest.starts_with("C-") {
            mods.ctrl = true;
        } else if rest.len() > 2 && rest.starts_with("A-") {
            mods.alt = true;
        } else if rest.len() > 2 && rest.starts_with("S-") {
            mods.shift = true;
        } else {
            break;
        }
        rest = &rest[2..];
    }
    let code = match rest {
        "Up" => KeyCode::Up,
        "Down" => KeyCode::Down,
        "Enter" => KeyCode::Enter,
        "Esc" => KeyCode::Esc,
        "Tab" => KeyCode::Tab,
        "Backspace" => KeyCode::Backspace,
        "Home" => KeyCode::Home,
        "End" => KeyCode::End,
        f if f.len() > 1 && f.starts_with('F') => KeyCode::F(f[1..].parse().unwrap()),
        c if c.chars().count() == 1 => KeyCode::Char(c.chars().next().unwrap()),
        other => panic!("unknown key token {other:?}"),
    };
    Key { code, mods }
}

fn press(app: &mut App, seq: &str) -> Vec<Effect> {
    seq.split_whitespace()
        .flat_map(|t| app.handle_key(key(t)))
        .collect()
}

fn typed(app: &mut App, text: &str) {
    for c in text.chars() {
        app.handle_key(Key::char(c));
    }
}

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

/// The members of the sample archives: two files at the top (one
/// hidden), a directory with a file and a subdirectory with two more.
const MEMBERS: [(&str, &str); 6] = [
    ("in.txt", "inside"),
    (".hidden", "h"),
    ("d/e.txt", "deep"),
    ("d/f/g.txt", "ggg"),
    ("d/f/h.dat", "hhhhhh"),
    ("z.dat", "zz"),
];

fn make_archive(dir: &Path, name: &str, format: Format) -> PathBuf {
    let src = tempfile::tempdir().unwrap();
    let mut pairs = Vec::new();
    for (n, data) in MEMBERS {
        let p = src.path().join(n);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, data).unwrap();
        pairs.push((p, PathBuf::from(n)));
    }
    let out = dir.join(name);
    tzw_archive::create(format, &out, &pairs, &tzw_archive::NoCancel).unwrap();
    out
}

/// root: a.txt, b.txt, pack.zip, dst/ (empty). Starts in the Normal File
/// Window of the root with pack.zip highlighted (a.txt b.txt pack.zip).
fn setup() -> (tempfile::TempDir, App) {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    fs::create_dir(p.join("dst")).unwrap();
    fs::write(p.join("a.txt"), "aaa").unwrap();
    fs::write(p.join("b.txt"), "bbb").unwrap();
    make_archive(p, "pack.zip", Format::Zip);
    let mut app = App::new(logged(p));
    press(&mut app, "Enter Down Down");
    assert_eq!(highlighted(&app), "pack.zip");
    (t, app)
}

fn highlighted(app: &App) -> String {
    let r = app.cursor().file.expect("a file window");
    app.tree().files(r.dir)[r.idx]
        .name
        .to_string_lossy()
        .into_owned()
}

fn listed(app: &App) -> Vec<String> {
    app.visible_files()
        .iter()
        .map(|r| {
            app.tree().files(r.dir)[r.idx]
                .name
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

fn dir_names(app: &App) -> Vec<String> {
    app.dir_rows()
        .iter()
        .map(|d| app.tree().dir_name(*d).to_string_lossy().into_owned())
        .collect()
}

/// Every file below `root` with its content (to see that nothing on disk
/// changed).
fn snapshot(root: &Path) -> BTreeSet<(PathBuf, Vec<u8>)> {
    let mut out = BTreeSet::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                out.insert((p.clone(), Vec::new()));
                stack.push(p);
            } else {
                out.insert((p.clone(), fs::read(&p).unwrap()));
            }
        }
    }
    out
}

fn member_strings(v: &[PathBuf]) -> Vec<String> {
    v.iter().map(|p| p.display().to_string()).collect()
}

// -- opening ------------------------------------------------------------------

#[test]
fn shift_f5_opens_the_archive_as_a_tree() {
    for k in ["S-F5", "A-F5", "A-S-F5"] {
        let (t, mut app) = setup();
        let fx = press(&mut app, k);
        assert!(fx.contains(&Effect::Redraw), "{k}: {fx:?}");
        assert!(app.in_archive(), "{k}");
        let archive = t.path().join("pack.zip");
        assert_eq!(app.archive_path(), Some(archive.as_path()));
        assert_eq!(app.archive_format(), Some(Format::Zip));
        assert_eq!(*app.window(), Window::Dir);
        let tree = app.tree();
        assert_eq!(tree.dir_name(tree.root()), "pack.zip");
        assert_eq!(tree.path(tree.root()), archive);
        assert_eq!(dir_names(&app), ["pack.zip", "d", "f"]);
        assert_eq!(
            app.message(),
            Some("pack.zip: 6 files, 2 directories"),
            "{k}"
        );
        // The real tree is parked unchanged.
        assert_eq!(app.real_tree().path(app.real_tree().root()), t.path());
    }
}

#[test]
fn tar_gz_and_7z_open_too() {
    for (name, format) in [
        ("p.tar.gz", Format::TarGz),
        ("p.7z", Format::SevenZ),
        ("p.tar", Format::Tar),
    ] {
        let t = tempfile::tempdir().unwrap();
        make_archive(t.path(), name, format);
        let mut app = App::new(logged(t.path()));
        press(&mut app, "Enter S-F5");
        assert!(app.in_archive(), "{name}");
        assert_eq!(app.archive_format(), Some(format));
        assert_eq!(dir_names(&app), [name, "d", "f"]);
        press(&mut app, "s");
        let mut all = listed(&app);
        all.sort();
        assert_eq!(
            all,
            [".hidden", "e.txt", "g.txt", "h.dat", "in.txt", "z.dat"],
            "{name}"
        );
    }
}

#[test]
fn a_non_archive_opens_in_the_viewer_and_rar_is_refused() {
    let (t, mut app) = setup();
    let fx = press(&mut app, "Up S-F5");
    assert!(fx.contains(&Effect::OpenViewer(t.path().join("b.txt"))));
    assert!(!app.in_archive());

    fs::write(t.path().join("old.rar"), b"Rar!\x1a\x07\x00junk").unwrap();
    let root = app.tree().root();
    app.install_log(root, logged(t.path()));
    press(&mut app, "Home Down Down"); // a.txt b.txt old.rar
    assert_eq!(highlighted(&app), "old.rar");
    let fx = press(&mut app, "A-F5");
    assert!(fx.contains(&Effect::Beep));
    assert!(
        app.message().unwrap().contains("RAR"),
        "{:?}",
        app.message()
    );
    assert!(!app.in_archive());
}

#[test]
fn a_damaged_archive_is_refused_with_a_message() {
    let (t, mut app) = setup();
    fs::write(t.path().join("bad.zip"), b"PK\x03\x04garbage").unwrap();
    let root = app.tree().root();
    app.install_log(root, logged(t.path()));
    press(&mut app, "Home Down Down"); // a.txt b.txt bad.zip
    assert_eq!(highlighted(&app), "bad.zip");
    let fx = press(&mut app, "S-F5");
    assert!(fx.contains(&Effect::Beep));
    assert!(
        app.message().unwrap().starts_with("Cannot open bad.zip"),
        "{:?}",
        app.message()
    );
    assert!(!app.in_archive());
}

#[test]
fn ctrl_shift_f5_is_gone() {
    let (_t, mut app) = setup();
    press(&mut app, "t");
    let fx = press(&mut app, "C-S-F5");
    assert!(fx.is_empty(), "{fx:?}");
    assert!(!app.in_archive());
    assert!(app.prompt().is_none());
}

// -- windows ------------------------------------------------------------------

#[test]
fn every_window_works_on_the_archive() {
    let (_t, mut app) = setup();
    press(&mut app, "S-F5 Enter");
    assert_eq!(*app.window(), Window::File(WindowKind::Normal));
    assert_eq!(listed(&app), [".hidden", "in.txt", "z.dat"]);
    press(&mut app, "Esc");
    assert_eq!(*app.window(), Window::Dir);
    assert!(app.in_archive(), "Esc in a File Window only closes it");
    // d: its Branch window.
    press(&mut app, "Down b");
    assert_eq!(*app.window(), Window::File(WindowKind::Branch));
    assert_eq!(listed(&app), ["e.txt", "g.txt", "h.dat"]);
    press(&mut app, "Esc s");
    assert_eq!(listed(&app).len(), 6);
    press(&mut app, "Esc g");
    assert_eq!(listed(&app).len(), 6);
    // The filter.
    press(&mut app, "f C-Backspace");
    typed(&mut app, "*.txt");
    press(&mut app, "Enter");
    assert_eq!(listed(&app), ["e.txt", "g.txt", "in.txt"]);
    // Navigation in the Directory Window, Backspace up to the top.
    press(&mut app, "Esc Down Down");
    assert_eq!(app.tree().dir_name(app.pane().dir), "f");
    press(&mut app, "Backspace Backspace");
    assert_eq!(app.pane().dir, app.tree().root());
    assert!(app.in_archive());
}

#[test]
fn hidden_files_toggle_inside_the_archive() {
    let (_t, mut app) = setup();
    press(&mut app, "S-F5 Enter");
    press(&mut app, "C-h");
    assert_eq!(listed(&app), ["in.txt", "z.dat"]);
    press(&mut app, "C-h");
    assert_eq!(listed(&app), [".hidden", "in.txt", "z.dat"]);
}

// -- tags and member paths -----------------------------------------------------

#[test]
fn tags_map_to_the_exact_members() {
    let (_t, mut app) = setup();
    press(&mut app, "S-F5 s");
    // Sort by size, descending order: the list order differs from names.
    press(&mut app, "A-s s");
    let order = listed(&app);
    assert_eq!(order.len(), 6);
    // Tag the first and the third.
    press(&mut app, "Home t Down t");
    let tagged = member_strings(&app.archive_tagged_members());
    let all: Vec<String> = app
        .visible_files()
        .iter()
        .map(|r| app.archive_member(*r).unwrap().display().to_string())
        .collect();
    assert_eq!(tagged, vec![all[0].clone(), all[2].clone()]);
    // A highlighted file's member path.
    let hl = member_strings(&app.archive_highlighted_members());
    assert_eq!(hl, vec![all[3].clone()]);
    // The filter keeps the mapping exact.
    press(&mut app, "f C-Backspace");
    typed(&mut app, "*.dat");
    press(&mut app, "Enter");
    let tagged_dat = member_strings(&app.archive_tagged_members());
    for t in &tagged_dat {
        assert!(t.ends_with(".dat") && tagged.contains(t), "{t}");
    }
}

#[test]
fn branch_selection_and_tag_all() {
    let (_t, mut app) = setup();
    press(&mut app, "S-F5");
    // The top: the whole archive (empty member path).
    assert_eq!(app.archive_highlighted_members(), vec![PathBuf::new()]);
    press(&mut app, "Down Down");
    assert_eq!(member_strings(&app.archive_highlighted_members()), ["d/f"]);
    // Ctrl-F7 tags the branch of d/f; Global lists them as tagged.
    press(&mut app, "Up");
    app.handle_key(Key::ctrl(KeyCode::F(7)));
    press(&mut app, "g");
    let mut tagged = member_strings(&app.archive_tagged_members());
    tagged.sort();
    assert_eq!(tagged, ["d/e.txt", "d/f/g.txt", "d/f/h.dat"]);
    // Ctrl-T in the Directory Window tags the whole (archive) tree.
    press(&mut app, "Esc C-t g");
    assert_eq!(app.archive_tagged_members().len(), 6);
}

// -- the guard -----------------------------------------------------------------

/// Commands the archive allows (a second, independent list: the test
/// fails if the implementation lets anything else through).
fn allowed(c: &Command) -> bool {
    use Command::*;
    matches!(
        c,
        Up | Down
            | Home
            | End
            | PageUp
            | PageDown
            | ScrollPageUp
            | ScrollPageDown
            | JumpLogged { .. }
            | ScrollLine(_)
            | ScrollEdge(_)
            | CenterRow
            | JumpTenth(_)
            | DirLeft
            | DirDown
            | NextSibling
            | PrevSibling
            | FirstSibling
            | LastSibling
            | Backspace
            | SpellSearch
            | SpellJump(_)
            | OpenFiles(_)
            | OpenFilesTagged(_)
            | CloseFiles
            | Collapse(_)
            | Tag
            | Untag
            | TagAll
            | UntagAll
            | TagBranch(_)
            | InvertBranch
            | InvertMenu
            | InvertAllMenu
            | TagMenu
            | UntagMenu
            | TagsOnly
            | Filter
            | PreviousFilter
            | SortMenu
            | ToggleHidden
            | DisplayFormat
            | ExtColumn(_)
            | Quit
            | Statistics
            | Refresh(_)
            // Extraction (see `extract`): C / Ctrl-C / Alt-C, the C keys of
            // the Directory Window, V and O on a member.
            | Copy(_)
            | Compare(_)
            | View
            | Open(false)
    )
}

/// Every key of the table that is refused in an archive says so, has no
/// effect but a beep, opens nothing and changes nothing on the disk or in
/// the trees; in the Directory Window and in every File Window.
#[test]
fn every_refused_key_is_refused_in_every_window() {
    let (t, mut app) = setup();
    // A tag in the real tree, to see it untouched.
    press(&mut app, "Up t Down");
    let before = snapshot(t.path());
    press(&mut app, "S-F5 Down");
    press(&mut app, "C-t"); // all archive files tagged
    let gen = app.tree().structure_generation();
    let real_gen = app.real_tree().structure_generation();
    let windows: [(&str, Scope); 5] = [
        ("", Scope::Dir),
        ("Enter", Scope::File),
        ("b", Scope::File),
        ("s", Scope::File),
        ("g", Scope::File),
    ];
    let mut refused = 0;
    for (open, scope) in windows {
        for bd in BINDINGS {
            let applies = bd.scope == scope || bd.scope == Scope::Both;
            if !applies || allowed(&bd.cmd) {
                continue;
            }
            press(&mut app, open);
            let fx = app.handle_key(bd.key);
            assert_eq!(
                app.message(),
                Some(NOT_IN_ARCHIVE),
                "{:?} {:?} in {open:?}",
                bd.key,
                bd.cmd
            );
            assert!(
                fx.iter()
                    .all(|e| matches!(e, Effect::Beep | Effect::Redraw)),
                "{:?}: {fx:?}",
                bd.cmd
            );
            assert!(app.prompt().is_none(), "{:?}", bd.cmd);
            assert!(app.in_archive());
            assert!(!app.is_split());
            refused += 1;
            if !open.is_empty() {
                press(&mut app, "Esc");
            }
        }
    }
    assert!(refused > 100, "{refused}");
    assert_eq!(app.tree().structure_generation(), gen);
    assert_eq!(app.real_tree().structure_generation(), real_gen);
    assert_eq!(snapshot(t.path()), before);
    // Spell jumps and Shift-digits are moves, not refused.
    press(&mut app, "S-d");
    assert_ne!(app.message(), Some(NOT_IN_ARCHIVE));
}

#[test]
fn allowed_keys_do_not_touch_the_disk() {
    let (t, mut app) = setup();
    let before = snapshot(t.path());
    press(&mut app, "S-F5");
    for seq in [
        "Down Up Home End",
        "Enter t u C-t C-u Esc",
        "b A-f A-f A-f Esc",
        "s i t i f Esc",
        "F5 F5 F3",
        "C-F7 C-F8 C-F9",
        "S-F3",
    ] {
        press(&mut app, seq);
        assert!(app.in_archive(), "{seq}");
        assert_ne!(app.message(), Some(NOT_IN_ARCHIVE), "{seq}");
    }
    assert_eq!(snapshot(t.path()), before);
}

// -- leaving -------------------------------------------------------------------

#[test]
fn esc_in_the_directory_window_restores_the_real_tree() {
    let (t, mut app) = setup();
    press(&mut app, "Up Up t Down Down"); // a.txt tagged, pack.zip highlighted
    let real_root = app.tree().root();
    press(&mut app, "S-F5 Enter C-t Esc Down");
    assert!(app.in_archive());
    press(&mut app, "Esc");
    assert!(!app.in_archive());
    assert_eq!(app.tree().path(real_root), t.path());
    assert_eq!(*app.window(), Window::File(WindowKind::Normal));
    assert_eq!(highlighted(&app), "pack.zip");
    assert_eq!(listed(&app), ["a.txt", "b.txt", "pack.zip"]);
    let tagged: Vec<bool> = app
        .visible_files()
        .iter()
        .map(|r| app.tree().is_tagged(&app.tree().files(r.dir)[r.idx]))
        .collect();
    assert_eq!(tagged, [true, false, false]);
    // Commands work on the disk again.
    let fx = press(&mut app, "v");
    assert!(fx.contains(&Effect::OpenViewer(t.path().join("pack.zip"))));
}

#[test]
fn a_split_screen_is_parked_and_comes_back() {
    let (t, mut app) = setup();
    // Right side: dst. Left side: the Normal File Window, pack.zip.
    press(&mut app, "Esc F8 Tab Down Tab Enter Down Down");
    assert!(app.is_split());
    press(&mut app, "S-F5");
    assert!(app.in_archive());
    assert!(!app.is_split());
    assert_eq!(
        app.archive_dest_default(),
        Some(t.path().join("dst").as_path())
    );
    press(&mut app, "F8");
    assert_eq!(app.message(), Some(NOT_IN_ARCHIVE));
    press(&mut app, "Esc");
    assert!(app.is_split());
    assert_eq!(highlighted(&app), "pack.zip");
    let other = app.inactive_pane().unwrap();
    assert_eq!(app.tree().dir_name(other.dir), "dst");
}

#[test]
fn default_destination_without_a_split_is_the_archives_directory() {
    let (t, mut app) = setup();
    press(&mut app, "S-F5");
    assert_eq!(app.archive_dest_default(), Some(t.path()));
}

#[test]
fn a_log_finishing_inside_the_archive_goes_to_the_real_tree() {
    let (t, mut app) = setup();
    press(&mut app, "S-F5");
    fs::write(t.path().join("new.txt"), "n").unwrap();
    let root = app.real_tree().root();
    assert!(app.install_log(root, logged(t.path())));
    assert!(app.in_archive());
    assert_eq!(dir_names(&app), ["pack.zip", "d", "f"]);
    press(&mut app, "Esc");
    assert!(listed(&app).contains(&"new.txt".to_string()));
    assert_eq!(highlighted(&app), "pack.zip");
}

#[test]
fn reset_after_error_leaves_the_archive() {
    let (_t, mut app) = setup();
    press(&mut app, "S-F5");
    app.reset_after_error();
    assert!(!app.in_archive());
}

// -- F3 ----------------------------------------------------------------------

#[test]
fn f3_reads_the_archive_again_keeping_tags_and_place() {
    let (t, mut app) = setup();
    press(&mut app, "S-F5 Down Down Enter t");
    // g.txt tagged, h.dat highlighted, in d/f.
    let archive = t.path().join("pack.zip");
    fs::remove_file(&archive).unwrap();
    let src = tempfile::tempdir().unwrap();
    for n in ["d/f/g.txt", "d/f/h.dat", "d/f/new.txt"] {
        let p = src.path().join(n);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, "x").unwrap();
    }
    let pairs: Vec<(PathBuf, PathBuf)> = ["d/f/g.txt", "d/f/h.dat", "d/f/new.txt"]
        .iter()
        .map(|n| (src.path().join(n), PathBuf::from(n)))
        .collect();
    tzw_archive::create(Format::Zip, &archive, &pairs, &tzw_archive::NoCancel).unwrap();
    press(&mut app, "F3");
    assert!(app.in_archive());
    assert_eq!(listed(&app), ["g.txt", "h.dat", "new.txt"]);
    assert_eq!(highlighted(&app), "h.dat");
    assert_eq!(member_strings(&app.archive_tagged_members()), ["d/f/g.txt"]);
    assert_eq!(app.message(), Some("pack.zip: 3 files, 2 directories"));
    // An archive that is gone: a message, the tree stays.
    fs::remove_file(&archive).unwrap();
    let fx = press(&mut app, "F3");
    assert!(fx.contains(&Effect::Beep));
    assert!(app.message().unwrap().starts_with("Cannot read"));
    assert_eq!(listed(&app), ["g.txt", "h.dat", "new.txt"]);
}

// -- hostile archives and limits ------------------------------------------------

fn octal(field: &mut [u8], v: u64) {
    let w = field.len() - 1;
    let s = format!("{v:0w$o}");
    field[..w].copy_from_slice(s.as_bytes());
    field[w] = 0;
}

fn tar_member(name: &[u8], typeflag: u8, data: &[u8], link: &[u8]) -> Vec<u8> {
    let mut h = [0u8; 512];
    h[..name.len()].copy_from_slice(name);
    octal(&mut h[100..108], 0o644);
    octal(&mut h[108..116], 0);
    octal(&mut h[116..124], 0);
    octal(&mut h[124..136], data.len() as u64);
    octal(&mut h[136..148], 1_600_000_000);
    h[156] = typeflag;
    h[157..157 + link.len()].copy_from_slice(link);
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    h[148..156].copy_from_slice(b"        ");
    let sum: u32 = h.iter().map(|&b| u32::from(b)).sum();
    h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    let mut v = h.to_vec();
    v.extend_from_slice(data);
    v.resize(v.len().div_ceil(512) * 512, 0);
    v
}

fn tar_of(members: &[Vec<u8>]) -> Vec<u8> {
    let mut v: Vec<u8> = members.concat();
    v.extend_from_slice(&[0u8; 1024]);
    v
}

/// Unsafe names are not shown and counted; links and specials are shown
/// with their kind; duplicates and file/directory collisions resolve to
/// one entry per path.
#[test]
fn a_hostile_tar_shows_only_safe_names() {
    let t = tempfile::tempdir().unwrap();
    let long = [b"x/".repeat(10), vec![b'n'; 4100]].concat();
    let bytes = tar_of(&[
        tar_member(b"../evil.txt", b'0', b"x", b""),
        tar_member(b"/etc/passwd", b'0', b"x", b""),
        tar_member(b"a/../../evil", b'0', b"x", b""),
        tar_member(b"C:/x", b'0', b"x", b""),
        tar_member(b"ok/file", b'0', b"1", b""),
        tar_member(b"ok/file", b'0', b"22", b""), // duplicate: the last
        tar_member(b"ok/link", b'2', b"", b"/etc/passwd"),
        tar_member(b"ok/hard", b'1', b"", b"../../x"),
        tar_member(b"ok/fifo", b'6', b"", b""),
        tar_member(b"col", b'0', b"file", b""),
        tar_member(b"col/inner", b'0', b"in", b""),
        tar_member(b"new\nline", b'0', b"n", b""),
    ]);
    let mut all = bytes[..bytes.len() - 1024].to_vec();
    let mut ll = tar_member(b"././@LongLink", b'L', &long, b"");
    ll.extend(tar_member(b"short", b'0', b"y", b""));
    all.extend(ll);
    all.extend_from_slice(&[0u8; 1024]);
    fs::write(t.path().join("evil.tar"), &all).unwrap();
    let mut app = App::new(logged(t.path()));
    press(&mut app, "Enter S-F5");
    assert!(app.in_archive(), "{:?}", app.message());
    let msg = app.message().unwrap().to_string();
    assert!(msg.contains("5 unsafe names not shown"), "{msg}");
    assert!(msg.contains("1 duplicate name"), "{msg}");
    assert!(
        msg.contains("1 file not shown (a directory has its name)"),
        "{msg}"
    );
    press(&mut app, "g");
    let mut names: Vec<String> = app
        .visible_files()
        .iter()
        .map(|r| app.archive_member(*r).unwrap().display().to_string())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "col/inner",
            "new\nline",
            "ok/fifo",
            "ok/file",
            "ok/hard",
            "ok/link"
        ]
    );
    let mode = |n: &str| {
        let r = app
            .visible_files()
            .iter()
            .find(|r| app.tree().files(r.dir)[r.idx].name == n)
            .unwrap();
        let f = &app.tree().files(r.dir)[r.idx];
        (f.mode & 0o170000, f.size)
    };
    assert_eq!(mode("file"), (0o100000, 2));
    assert_eq!(mode("link").0, 0o120000);
    assert_eq!(mode("hard").0, 0o120000);
    assert_eq!(mode("fifo").0, 0o010000);
    // No member path leaves the archive.
    for r in app.visible_files() {
        let p = app.archive_member(*r).unwrap();
        assert!(p.is_relative());
        assert!(p
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_))));
    }
}

#[test]
fn non_utf8_member_names() {
    let t = tempfile::tempdir().unwrap();
    let bytes = tar_of(&[tar_member(b"d/\xff\xfe.txt", b'0', b"x", b"")]);
    fs::write(t.path().join("b.tar"), bytes).unwrap();
    let mut app = App::new(logged(t.path()));
    press(&mut app, "Enter S-F5 g");
    let m = app.archive_member(app.visible_files()[0]).unwrap();
    assert_eq!(m.as_os_str().as_bytes(), b"d/\xff\xfe.txt");
}

#[test]
fn listing_limits_make_the_tree_incomplete() {
    let t = tempfile::tempdir().unwrap();
    let p = make_archive(t.path(), "p.zip", Format::Zip);
    let lim = Limits {
        max_entries: 3,
        ..Limits::default()
    };
    let at = archive_tree::read(&p, &lim).unwrap();
    assert_eq!(at.members, 3);
    assert_eq!(at.incomplete.as_deref(), Some("more than 3 entries"));
    assert!(at
        .summary()
        .contains("listing incomplete: more than 3 entries"));

    let lim = Limits {
        max_name_bytes: 10,
        ..Limits::default()
    };
    let at = archive_tree::read(&p, &lim).unwrap();
    assert!(at.incomplete.unwrap().contains("MiB of member names"));

    let lim = Limits {
        time: Duration::ZERO,
        ..Limits::default()
    };
    // A deadline already passed: nothing or little is read; the listing
    // says it stopped (or no member at all could be read).
    match archive_tree::read(&p, &lim) {
        Ok(at) => assert!(at.incomplete.unwrap().contains("stopped after")),
        Err(e) => assert!(tzw_archive::ArchiveError::is_cancelled(&e), "{e}"),
    }
    // The real limits are those of the V listing.
    assert_eq!(
        Limits::default(),
        Limits {
            max_entries: 100_000,
            max_name_bytes: 16 * 1024 * 1024,
            time: Duration::from_secs(2),
        }
    );
}

/// A small archive of deep names cannot make millions of directories:
/// directories count against the entry limit (review I1).
#[test]
fn deep_names_are_bounded_by_the_entry_limit() {
    let t = tempfile::tempdir().unwrap();
    let mut members = Vec::new();
    for i in 0..200 {
        let name = format!("{i:05}/{}f", "x/".repeat(126));
        members.push(tar_member(b"././@LongLink", b'L', name.as_bytes(), b""));
        members.push(tar_member(b"short", b'0', b"", b""));
    }
    let p = t.path().join("deep.tar");
    fs::write(&p, tar_of(&members)).unwrap();
    let lim = Limits {
        max_entries: 1000,
        ..Limits::default()
    };
    let at = archive_tree::read(&p, &lim).unwrap();
    assert!(at.tree.dir_count() <= 1000 + 128, "{}", at.tree.dir_count());
    assert_eq!(at.incomplete.as_deref(), Some("more than 1000 entries"));
    assert!(at.members < 20, "{}", at.members);
}

/// The Extended Statistics window works on the archive; Esc closes it,
/// the next Esc leaves the archive (review I2).
#[test]
fn statistics_window_in_the_archive() {
    let (_t, mut app) = setup();
    press(&mut app, "S-F5 /");
    assert_ne!(app.message(), Some(NOT_IN_ARCHIVE));
    assert_eq!(app.statistics_drive(), Some(app.tree().root()));
    press(&mut app, "Esc");
    assert!(app.statistics_drive().is_none());
    assert!(app.in_archive());
    press(&mut app, "Esc");
    assert!(!app.in_archive());
    // Leaving closes an open window too.
    press(&mut app, "S-F5 /");
    assert!(app.leave_archive());
    assert!(app.statistics_drive().is_none());
}

/// Ctrl-H inside the archive is the user's preference and carries over;
/// filter changes inside stay there (review M4, M8).
#[test]
fn ctrl_h_carries_over_and_the_filter_does_not() {
    let (_t, mut app) = setup();
    assert!(app.tree().show_hidden());
    press(&mut app, "S-F5 C-h f C-Backspace");
    typed(&mut app, "*.dat");
    press(&mut app, "Enter Esc");
    assert!(!app.in_archive());
    assert!(!app.tree().show_hidden());
    assert!(!app.hidden_preference());
    assert_eq!(listed(&app), ["a.txt", "b.txt", "pack.zip"]);
}
