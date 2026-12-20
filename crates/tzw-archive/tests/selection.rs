// SPDX-License-Identifier: GPL-3.0-or-later

//! Exact member selection ([`extract_picks`]): a file selects only itself,
//! a directory its branch; the last member of a path wins (kind
//! included); a directory beats a file of the same path; targets place
//! the members (flat, with or without the first level); unsafe names can
//! be skipped instead of refusing the archive.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use tzw_archive::{
    extract, extract_picks, extract_with, ArchiveError, Conflict, ExtractOptions, NoCancel, Pick,
    Step,
};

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

fn file(name: &str, data: &str) -> Vec<u8> {
    tar_member(name.as_bytes(), b'0', data.as_bytes(), b"")
}

fn dir(name: &str) -> Vec<u8> {
    tar_member(name.as_bytes(), b'5', b"", b"")
}

fn tar_of(members: &[Vec<u8>]) -> Vec<u8> {
    let mut v: Vec<u8> = members.concat();
    v.extend_from_slice(&[0u8; 1024]);
    v
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A stored ZIP of `(name, data)` members (duplicates allowed).
fn zip_of(members: &[(&[u8], &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    let le16 = |v: &mut Vec<u8>, x: u16| v.extend_from_slice(&x.to_le_bytes());
    let le32 = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_le_bytes());
    for (name, data) in members {
        let off = out.len() as u32;
        let crc = crc32(data);
        out.extend_from_slice(b"PK\x03\x04");
        for x in [20, 0, 0, 0, 0x21] {
            le16(&mut out, x);
        }
        for x in [crc, data.len() as u32, data.len() as u32] {
            le32(&mut out, x);
        }
        le16(&mut out, name.len() as u16);
        le16(&mut out, 0);
        out.extend_from_slice(name);
        out.extend_from_slice(data);
        central.extend_from_slice(b"PK\x01\x02");
        for x in [0x0314, 20, 0, 0, 0, 0x21] {
            le16(&mut central, x);
        }
        for x in [crc, data.len() as u32, data.len() as u32] {
            le32(&mut central, x);
        }
        le16(&mut central, name.len() as u16);
        for _ in 0..4 {
            le16(&mut central, 0);
        }
        le32(&mut central, 0o100644 << 16);
        le32(&mut central, off);
        central.extend_from_slice(name);
    }
    let (cd_off, cd_len) = (out.len() as u32, central.len() as u32);
    out.extend_from_slice(&central);
    out.extend_from_slice(b"PK\x05\x06");
    le16(&mut out, 0);
    le16(&mut out, 0);
    le16(&mut out, members.len() as u16);
    le16(&mut out, members.len() as u16);
    le32(&mut out, cd_len);
    le32(&mut out, cd_off);
    le16(&mut out, 0);
    out
}

/// Everything below `root`: relative path -> content (`None`: directory).
fn contents(root: &Path) -> BTreeMap<String, Option<String>> {
    fn walk(root: &Path, d: &Path, out: &mut BTreeMap<String, Option<String>>) {
        for e in fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            let rel = p.strip_prefix(root).unwrap().display().to_string();
            let m = fs::symlink_metadata(&p).unwrap();
            if m.is_dir() {
                out.insert(rel, None);
                walk(root, &p, out);
            } else {
                out.insert(rel, Some(fs::read_to_string(&p).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn expect(items: &[(&str, Option<&str>)]) -> BTreeMap<String, Option<String>> {
    items
        .iter()
        .map(|(k, v)| (k.to_string(), v.map(str::to_string)))
        .collect()
}

struct Scratch {
    tmp: tempfile::TempDir,
}

impl Scratch {
    fn new() -> Scratch {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("dest")).unwrap();
        Scratch { tmp }
    }
    fn dest(&self) -> PathBuf {
        self.tmp.path().join("dest")
    }
    fn archive(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.tmp.path().join(name);
        fs::write(&p, bytes).unwrap();
        p
    }
    fn clear(&self) {
        fs::remove_dir_all(self.dest()).unwrap();
        fs::create_dir(self.dest()).unwrap();
    }
}

fn pick(member: &str, target: &str) -> Pick {
    Pick {
        member: member.into(),
        target: target.into(),
    }
}

fn run(archive: &Path, picks: &[Pick], dest: &Path) -> tzw_archive::ExtractReport {
    extract_picks(
        archive,
        picks,
        dest,
        &ExtractOptions::default(),
        &NoCancel,
        &mut |_| {},
    )
    .unwrap()
}

/// The sample tree: d/e.txt, d/f/g.txt, d/f/h.dat, top.txt, d/f.txt (a
/// file whose name starts like the directory f).
fn sample(s: &Scratch) -> PathBuf {
    s.archive(
        "s.tar",
        &tar_of(&[
            dir("d/"),
            file("d/e.txt", "e"),
            dir("d/f/"),
            file("d/f/g.txt", "g"),
            file("d/f/h.dat", "h"),
            file("d/f.txt", "ff"),
            file("top.txt", "t"),
        ]),
    )
}

#[test]
fn a_file_selects_only_itself_and_a_directory_its_branch() {
    let s = Scratch::new();
    let a = sample(&s);
    run(&a, &[pick("d/f.txt", "d/f.txt")], &s.dest());
    assert_eq!(
        contents(&s.dest()),
        expect(&[("d", None), ("d/f.txt", Some("ff"))])
    );
    s.clear();
    run(&a, &[pick("d/f", "d/f")], &s.dest());
    assert_eq!(
        contents(&s.dest()),
        expect(&[
            ("d", None),
            ("d/f", None),
            ("d/f/g.txt", Some("g")),
            ("d/f/h.dat", Some("h")),
        ])
    );
    // The old prefix list of extract_with means the same.
    s.clear();
    extract(&a, Some(&[PathBuf::from("d/e.txt")]), &s.dest(), &NoCancel).unwrap();
    assert_eq!(
        contents(&s.dest()),
        expect(&[("d", None), ("d/e.txt", Some("e"))])
    );
}

#[test]
fn targets_place_files_flat_and_branches_with_or_without_their_name() {
    let s = Scratch::new();
    let a = sample(&s);
    // Flat (Ctrl-C): only the names.
    run(
        &a,
        &[pick("d/f/g.txt", "g.txt"), pick("d/e.txt", "e.txt")],
        &s.dest(),
    );
    assert_eq!(
        contents(&s.dest()),
        expect(&[("e.txt", Some("e")), ("g.txt", Some("g"))])
    );
    // A branch with its name as the first level (Current) ...
    s.clear();
    run(&a, &[pick("d/f", "f")], &s.dest());
    assert_eq!(
        contents(&s.dest()),
        expect(&[("f", None), ("f/g.txt", Some("g")), ("f/h.dat", Some("h"))])
    );
    // ... and without it (Relative).
    s.clear();
    run(&a, &[pick("d/f", "")], &s.dest());
    assert_eq!(
        contents(&s.dest()),
        expect(&[("g.txt", Some("g")), ("h.dat", Some("h"))])
    );
    // The whole archive under a name of its own.
    s.clear();
    let r = run(&a, &[pick("", "s")], &s.dest());
    assert_eq!(r.files.len(), 5);
    assert_eq!(contents(&s.dest()).len(), 8);
    assert_eq!(contents(&s.dest())["s/d/f/h.dat"], Some("h".into()));
}

#[test]
fn targets_must_be_plain_relative_paths() {
    let s = Scratch::new();
    let a = sample(&s);
    for bad in ["../x", "/abs", "a/../../x", "./x"] {
        let e = extract_picks(
            &a,
            &[pick("top.txt", bad)],
            &s.dest(),
            &ExtractOptions::default(),
            &NoCancel,
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput, "{bad}");
        assert!(contents(s.tmp.path())
            .keys()
            .all(|k| k == "dest" || k == "s.tar"));
    }
}

#[test]
fn the_last_member_of_a_path_wins_in_tar_and_zip() {
    let s = Scratch::new();
    let t = s.archive(
        "dup.tar",
        &tar_of(&[file("x", "first"), file("./x", "second"), file("y", "y")]),
    );
    let r = run(&t, &[pick("", "")], &s.dest());
    assert_eq!(r.files, [PathBuf::from("x"), PathBuf::from("y")]);
    assert!(r.conflicts.is_empty() && r.skipped.is_empty());
    assert_eq!(fs::read_to_string(s.dest().join("x")).unwrap(), "second");
    // Selected by name: the last one too.
    s.clear();
    run(&t, &[pick("x", "x")], &s.dest());
    assert_eq!(contents(&s.dest()), expect(&[("x", Some("second"))]));

    s.clear();
    let z = s.archive(
        "dup.zip",
        &zip_of(&[(b"x", b"first"), (b"y", b"y"), (b"x", b"third")]),
    );
    let r = run(&z, &[pick("", "")], &s.dest());
    assert_eq!(r.files.len(), 2);
    assert_eq!(fs::read_to_string(s.dest().join("x")).unwrap(), "third");
}

#[test]
fn the_last_members_kind_wins_too() {
    let s = Scratch::new();
    // A file replaced by a link: the link is skipped, the file is not
    // written.
    let t = s.archive(
        "k.tar",
        &tar_of(&[
            file("x", "data"),
            tar_member(b"x", b'2', b"", b"/etc/passwd"),
        ]),
    );
    let r = run(&t, &[pick("", "")], &s.dest());
    assert!(r.files.is_empty());
    assert_eq!(r.skipped.len(), 1);
    assert!(fs::symlink_metadata(s.dest().join("x")).is_err());
    // A link replaced by a file: the file.
    s.clear();
    let t = s.archive(
        "k2.tar",
        &tar_of(&[
            tar_member(b"x", b'2', b"", b"/etc/passwd"),
            file("x", "data"),
        ]),
    );
    let r = run(&t, &[pick("x", "x")], &s.dest());
    assert!(r.skipped.is_empty());
    assert_eq!(contents(&s.dest()), expect(&[("x", Some("data"))]));
}

#[test]
fn a_directory_beats_a_file_of_its_path_in_either_order() {
    let s = Scratch::new();
    for (i, order) in [[0, 1], [1, 0]].iter().enumerate() {
        let ms = [file("a/b", "file"), file("a/b/c", "c")];
        let t = s.archive(
            &format!("c{i}.tar"),
            &tar_of(&[ms[order[0]].clone(), ms[order[1]].clone()]),
        );
        s.clear();
        let r = run(&t, &[pick("", "")], &s.dest());
        assert_eq!(
            contents(&s.dest()),
            expect(&[("a", None), ("a/b", None), ("a/b/c", Some("c"))]),
            "{order:?}"
        );
        assert_eq!(r.skipped.len(), 1, "{order:?}");
        assert_eq!(r.skipped[0].0, Path::new("a/b"));
        assert!(r.failed.is_empty(), "{order:?}: {:?}", r.failed);
        // Selecting `a/b` selects the directory.
        s.clear();
        run(&t, &[pick("a/b", "b")], &s.dest());
        assert_eq!(
            contents(&s.dest()),
            expect(&[("b", None), ("b/c", Some("c"))])
        );
    }
}

/// 7z hands members without data out last; the index still names the
/// right one, so the last member of the list wins.
#[test]
fn sevenz_duplicates_follow_the_list_order() {
    let s = Scratch::new();
    for (i, (first, second)) in [("", "data"), ("data", "")].into_iter().enumerate() {
        let p = s.tmp.path().join(format!("d{i}.7z"));
        let mut w = sevenz_rust2::ArchiveWriter::create(&p).unwrap();
        for d in [first, second] {
            let mut e = sevenz_rust2::ArchiveEntry::new_file("x");
            e.has_stream = !d.is_empty();
            w.push_archive_entry(e, (!d.is_empty()).then_some(d.as_bytes()))
                .unwrap();
        }
        w.finish().unwrap();
        s.clear();
        run(&p, &[pick("", "")], &s.dest());
        assert_eq!(
            fs::read_to_string(s.dest().join("x")).unwrap(),
            second,
            "{i}"
        );
    }
}

#[test]
fn unsafe_names_refuse_by_default_and_are_counted_when_skipped() {
    let s = Scratch::new();
    let outside = s.tmp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let abs = outside.join("abs.txt");
    let t = s.archive(
        "u.tar",
        &tar_of(&[
            file("ok.txt", "ok"),
            file("../evil.txt", "x"),
            tar_member(abs.as_os_str().as_bytes(), b'0', b"x", b""),
            file("a/../../evil2.txt", "x"),
            file("sub/fine.txt", "fine"),
        ]),
    );
    let e = extract_with(
        &t,
        None,
        &s.dest(),
        &ExtractOptions::default(),
        &NoCancel,
        &mut |_| {},
    )
    .unwrap_err();
    assert!(matches!(
        ArchiveError::of(&e),
        Some(ArchiveError::UnsafePath(_))
    ));
    // Nothing written: the names are checked first, for TAR too.
    assert!(contents(&s.dest()).is_empty());

    let r = extract_with(
        &t,
        None,
        &s.dest(),
        &ExtractOptions {
            skip_unsafe: true,
            ..Default::default()
        },
        &NoCancel,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(r.unsafe_names, 3);
    assert_eq!(
        contents(&s.dest()),
        expect(&[
            ("ok.txt", Some("ok")),
            ("sub", None),
            ("sub/fine.txt", Some("fine"))
        ])
    );
    assert!(contents(&outside).is_empty());
    let top = contents(s.tmp.path());
    assert!(!top.contains_key("evil.txt") && !top.contains_key("evil2.txt"));
}

#[test]
fn progress_says_what_happened_to_each_member() {
    let s = Scratch::new();
    let a = sample(&s);
    fs::write(s.dest().join("e.txt"), "disk").unwrap();
    let mut seen: Vec<(PathBuf, Step)> = Vec::new();
    extract_picks(
        &a,
        &[pick("d/e.txt", "e.txt"), pick("d/f/g.txt", "g.txt")],
        &s.dest(),
        &ExtractOptions {
            conflict: Conflict::Ask,
            ..Default::default()
        },
        &NoCancel,
        &mut |p| seen.push((p.path.clone(), p.step)),
    )
    .unwrap();
    let checking = seen.iter().filter(|(_, s)| *s == Step::Checking).count();
    assert_eq!(checking, 7);
    assert!(seen[..7].iter().all(|(_, s)| *s == Step::Checking));
    let rest: Vec<(&str, Step)> = seen[7..]
        .iter()
        .filter(|(_, s)| *s != Step::Unselected)
        .map(|(p, s)| (p.to_str().unwrap(), *s))
        .collect();
    assert_eq!(
        rest,
        [
            ("d/e.txt", Step::NotExtracted),
            ("d/f/g.txt", Step::Extracted)
        ]
    );
    assert_eq!(seen.len(), 14);
}

#[test]
fn a_cancel_while_checking_writes_nothing() {
    let s = Scratch::new();
    let a = sample(&s);
    let n = std::sync::atomic::AtomicUsize::new(0);
    let cancel = move || n.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 3;
    let e = extract_picks(
        &a,
        &[pick("", "")],
        &s.dest(),
        &ExtractOptions::default(),
        &cancel,
        &mut |_| {},
    )
    .unwrap_err();
    assert!(ArchiveError::is_cancelled(&e));
    assert!(contents(&s.dest()).is_empty());
}

/// The archive is replaced between the check of the names and the
/// extraction (after the last `Checking` report): the extraction stops
/// as corrupt and nothing is written outside the destination.
#[test]
fn an_archive_changed_between_the_passes_is_refused() {
    let swaps: [Vec<Vec<u8>>; 2] = [
        vec![file("a", "a"), file("../b", "evil")],
        vec![file("a", "a"), tar_member(b"b", b'2', b"", b"/etc/passwd")],
    ];
    for (i, swap) in swaps.into_iter().enumerate() {
        let s = Scratch::new();
        let a = s.archive("t.tar", &tar_of(&[file("a", "a"), file("b", "b")]));
        let swapped = tar_of(&swap);
        let mut checked = 0;
        let e = extract_picks(
            &a,
            &[pick("", "")],
            &s.dest(),
            &ExtractOptions::default(),
            &NoCancel,
            &mut |p| {
                if p.step == Step::Checking {
                    checked += 1;
                    if checked == 2 {
                        fs::write(&a, &swapped).unwrap();
                    }
                }
            },
        )
        .unwrap_err();
        assert!(
            matches!(ArchiveError::of(&e), Some(ArchiveError::Corrupt(_))),
            "{i}: {e}"
        );
        assert!(e.to_string().contains("changed"), "{i}: {e}");
        let outside = contents(s.tmp.path());
        let names: Vec<&String> = outside.keys().collect();
        assert!(
            names
                .iter()
                .all(|k| *k == "dest" || *k == "t.tar" || k.starts_with("dest/")),
            "{i}: {names:?}"
        );
        assert!(fs::symlink_metadata(s.dest().join("b")).is_err(), "{i}");
    }
}
