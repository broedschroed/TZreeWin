// SPDX-License-Identifier: GPL-3.0-or-later

//! Archive round trips per format, malicious archives (zip-slip and
//! friends), damaged input, conflicts, cancel and detection.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tzw_archive::{
    create, create_with, detect, extract, extract_with, list, safe_member_path, ArchiveError,
    Conflict, CreateOptions, EntryKind, ExtractOptions, Format, NoCancel,
};

fn t(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn secs(st: SystemTime) -> u64 {
    st.duration_since(UNIX_EPOCH).unwrap().as_secs()
}

fn write_file(p: &Path, data: &[u8], mtime: u64) {
    fs::write(p, data).unwrap();
    File::options()
        .write(true)
        .open(p)
        .unwrap()
        .set_modified(t(mtime))
        .unwrap();
}

/// Odd mtimes on purpose (ZIP DOS times have two-second steps).
fn sample(src: &Path) -> Vec<(PathBuf, PathBuf)> {
    fs::create_dir_all(src.join("sub")).unwrap();
    write_file(&src.join("a.txt"), b"hello archive\n", 1_600_000_001);
    let big: Vec<u8> = (0..200_000u32).map(|i| (i * 7 % 251) as u8).collect();
    write_file(&src.join("sub/b.bin"), &big, 1_500_000_003);
    write_file(&src.join("empty.txt"), b"", 1_400_000_005);
    File::open(src.join("sub"))
        .unwrap()
        .set_modified(t(1_300_000_007))
        .unwrap();
    vec![
        (src.join("a.txt"), "a.txt".into()),
        (src.join("sub"), "sub".into()),
        (src.join("sub/b.bin"), "sub/b.bin".into()),
        (src.join("empty.txt"), "empty.txt".into()),
    ]
}

fn names(entries: &[tzw_archive::ArchiveEntry]) -> BTreeSet<PathBuf> {
    entries.iter().map(|e| e.path.clone()).collect()
}

fn round_trip(format: Format) {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    let pairs = sample(&src);
    let out = tmp.path().join(format!("test.{}", format.extension()));
    create(format, &out, &pairs, &NoCancel).unwrap();
    assert_eq!(detect(&out), Some(format));

    let entries = list(&out).unwrap();
    let want: BTreeSet<PathBuf> = ["a.txt", "sub", "sub/b.bin", "empty.txt"]
        .iter()
        .map(PathBuf::from)
        .collect();
    assert_eq!(names(&entries), want, "{format}");
    let sub = entries.iter().find(|e| e.path == Path::new("sub")).unwrap();
    assert!(sub.is_dir && sub.kind == EntryKind::Dir);
    let b = entries
        .iter()
        .find(|e| e.path == Path::new("sub/b.bin"))
        .unwrap();
    assert_eq!(b.size, 200_000);
    assert_eq!(secs(b.mtime), 1_500_000_003, "{format}");

    let dest = tmp.path().join("dest");
    fs::create_dir(&dest).unwrap();
    extract(&out, None, &dest, &NoCancel).unwrap();
    for (rel, mtime) in [
        ("a.txt", 1_600_000_001),
        ("sub/b.bin", 1_500_000_003),
        ("empty.txt", 1_400_000_005),
    ] {
        assert_eq!(
            fs::read(dest.join(rel)).unwrap(),
            fs::read(src.join(rel)).unwrap(),
            "{format} {rel}"
        );
        let m = fs::metadata(dest.join(rel)).unwrap();
        assert_eq!(secs(m.modified().unwrap()), mtime, "{format} {rel}");
    }
    let m = fs::metadata(dest.join("sub")).unwrap();
    assert!(m.is_dir());
    assert_eq!(
        secs(m.modified().unwrap()),
        1_300_000_007,
        "{format} dir time"
    );
    // No temporary files left behind.
    assert_eq!(dir_names(&dest), ["a.txt", "empty.txt", "sub"]);
}

fn dir_names(d: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(d)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn round_trip_zip() {
    round_trip(Format::Zip);
}

#[test]
fn round_trip_tar() {
    round_trip(Format::Tar);
}

#[test]
fn round_trip_tar_gz() {
    round_trip(Format::TarGz);
}

#[test]
fn round_trip_tar_xz() {
    round_trip(Format::TarXz);
}

#[test]
fn round_trip_tar_bz2() {
    round_trip(Format::TarBz2);
}

#[test]
fn round_trip_7z() {
    round_trip(Format::SevenZ);
}

#[test]
fn empty_archives() {
    for format in Format::WRITABLE {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join(format!("e.{}", format.extension()));
        create(format, &out, &[], &NoCancel).unwrap();
        assert_eq!(list(&out).unwrap(), vec![], "{format}");
        let dest = tmp.path().join("d");
        fs::create_dir(&dest).unwrap();
        extract(&out, None, &dest, &NoCancel).unwrap();
        assert!(dir_names(&dest).is_empty(), "{format}");
    }
}

#[test]
fn create_refuses_existing_output_and_overwrites_on_request() {
    let tmp = tempfile::tempdir().unwrap();
    let pairs = sample(&tmp.path().join("src"));
    let out = tmp.path().join("x.zip");
    fs::write(&out, b"precious").unwrap();
    let e = create(Format::Zip, &out, &pairs, &NoCancel).unwrap_err();
    assert!(matches!(
        ArchiveError::of(&e),
        Some(ArchiveError::Exists(_))
    ));
    assert_eq!(fs::read(&out).unwrap(), b"precious");
    create_with(
        Format::Zip,
        &out,
        &pairs,
        &CreateOptions { overwrite: true },
        &NoCancel,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(list(&out).unwrap().len(), 4);
    // No temporary file left in the directory.
    assert_eq!(dir_names(tmp.path()), ["src", "x.zip"]);
}

#[test]
fn create_skips_symlinks_and_specials_and_refuses_unsafe_names() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("real.txt"), b"x").unwrap();
    symlink("/etc/passwd", src.join("link")).unwrap();
    let fifo = src.join("fifo");
    let c = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o644) }, 0);
    for format in Format::WRITABLE {
        let out = tmp.path().join(format!("o.{}", format.extension()));
        let r = create_with(
            format,
            &out,
            &[
                (src.join("real.txt"), "real.txt".into()),
                (src.join("link"), "link".into()),
                (src.join("fifo"), "fifo".into()),
            ],
            &CreateOptions::default(),
            &NoCancel,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(r.added, vec![src.join("real.txt")]);
        assert_eq!(r.skipped.len(), 2, "{format}");
        assert_eq!(names(&list(&out).unwrap()).len(), 1);
    }
    for bad in ["../x", "/abs", "a/../../x", ""] {
        let out = tmp.path().join("bad.tar");
        let e = create(
            Format::Tar,
            &out,
            &[(src.join("real.txt"), bad.into())],
            &NoCancel,
        )
        .unwrap_err();
        assert!(
            matches!(ArchiveError::of(&e), Some(ArchiveError::UnsafePath(_))),
            "{bad}"
        );
        assert!(!out.exists());
    }
}

#[test]
fn non_utf8_names() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    fs::create_dir(&src).unwrap();
    let name = OsStr::from_bytes(b"caf\xe9.txt");
    write_file(&src.join(name), b"latin1", 1_600_000_000);
    let pairs = vec![(src.join(name), PathBuf::from(name))];
    for format in [Format::Zip, Format::Tar, Format::TarGz] {
        let out = tmp.path().join(format!("n.{}", format.extension()));
        create(format, &out, &pairs, &NoCancel).unwrap();
        let entries = list(&out).unwrap();
        assert_eq!(entries[0].path.as_os_str(), name, "{format}");
        let dest = tmp.path().join(format!("d-{}", format.extension()));
        fs::create_dir(&dest).unwrap();
        extract(&out, None, &dest, &NoCancel).unwrap();
        assert_eq!(fs::read(dest.join(name)).unwrap(), b"latin1");
    }
    // 7z cannot hold the name: skipped with a reason, not a panic.
    let out = tmp.path().join("n.7z");
    let r = create_with(
        Format::SevenZ,
        &out,
        &pairs,
        &CreateOptions::default(),
        &NoCancel,
        &mut |_| {},
    )
    .unwrap();
    assert!(r.added.is_empty());
    assert_eq!(r.skipped.len(), 1);
}

// -- hand-made archives --------------------------------------------------------

fn octal(field: &mut [u8], v: u64) {
    let w = field.len() - 1;
    let s = format!("{v:0w$o}");
    field[..w].copy_from_slice(s.as_bytes());
    field[w] = 0;
}

/// One ustar member (header + padded data).
fn tar_member(name: &[u8], typeflag: u8, data: &[u8], link: &[u8], mode: u64) -> Vec<u8> {
    let mut h = [0u8; 512];
    h[..name.len()].copy_from_slice(name);
    octal(&mut h[100..108], mode);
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
    let s = format!("{sum:06o}\0 ");
    h[148..156].copy_from_slice(s.as_bytes());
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

/// A stored ZIP; `mode` goes into the external attributes (Unix host).
fn zip_of(members: &[(&[u8], &[u8], Option<u32>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data, mode) in members {
        let off = out.len() as u32;
        let crc = crc32(data);
        let le16 = |v: &mut Vec<u8>, x: u16| v.extend_from_slice(&x.to_le_bytes());
        let le32 = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_le_bytes());
        out.extend_from_slice(b"PK\x03\x04");
        le16(&mut out, 20);
        le16(&mut out, 0);
        le16(&mut out, 0); // stored
        le16(&mut out, 0);
        le16(&mut out, 0x21);
        le32(&mut out, crc);
        le32(&mut out, data.len() as u32);
        le32(&mut out, data.len() as u32);
        le16(&mut out, name.len() as u16);
        le16(&mut out, 0);
        out.extend_from_slice(name);
        out.extend_from_slice(data);

        central.extend_from_slice(b"PK\x01\x02");
        le16(&mut central, 0x0314); // made by Unix
        le16(&mut central, 20);
        le16(&mut central, 0);
        le16(&mut central, 0);
        le16(&mut central, 0);
        le16(&mut central, 0x21);
        le32(&mut central, crc);
        le32(&mut central, data.len() as u32);
        le32(&mut central, data.len() as u32);
        le16(&mut central, name.len() as u16);
        le16(&mut central, 0);
        le16(&mut central, 0);
        le16(&mut central, 0);
        le16(&mut central, 0);
        le32(&mut central, mode.map(|m| m << 16).unwrap_or(0));
        le32(&mut central, off);
        central.extend_from_slice(name);
    }
    let cd_off = out.len() as u32;
    let cd_len = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(members.len() as u16).to_le_bytes());
    out.extend_from_slice(&(members.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_len.to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// A scratch area: `<tmp>/dest` (empty) and `<tmp>/outside` (empty);
/// absolute member names point into `outside`.
struct Arena {
    tmp: tempfile::TempDir,
}

impl Arena {
    fn new() -> Arena {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("dest")).unwrap();
        fs::create_dir(tmp.path().join("outside")).unwrap();
        Arena { tmp }
    }
    fn dest(&self) -> PathBuf {
        self.tmp.path().join("dest")
    }
    fn outside(&self) -> PathBuf {
        self.tmp.path().join("outside")
    }
    fn archive(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.tmp.path().join(name);
        fs::write(&p, bytes).unwrap();
        p
    }
    /// Nothing outside `dest` was created: the scratch root holds only
    /// dest, outside and the archives; `outside` is empty.
    fn assert_nothing_outside(&self) {
        assert!(dir_names(&self.outside()).is_empty(), "outside written");
        for n in dir_names(self.tmp.path()) {
            assert!(
                n == "dest" || n == "outside" || n.starts_with("evil."),
                "unexpected {n}"
            );
        }
        assert!(!self.tmp.path().join("evil.txt").exists());
    }
}

fn unsafe_names(a: &Arena) -> Vec<Vec<u8>> {
    let abs = a.outside().join("abs.txt");
    vec![
        b"../evil.txt".to_vec(),
        abs.as_os_str().as_bytes().to_vec(),
        b"a/../../evil.txt".to_vec(),
        b"..\\evil.txt".to_vec(),
        b"a\\..\\..\\evil.txt".to_vec(),
        b"sub/../../outside/evil.txt".to_vec(),
    ]
}

fn is_unsafe(e: &std::io::Error) -> bool {
    matches!(ArchiveError::of(e), Some(ArchiveError::UnsafePath(_)))
}

#[test]
fn tar_unsafe_names_are_refused() {
    let a = Arena::new();
    for name in unsafe_names(&a) {
        let bytes = tar_of(&[tar_member(&name, b'0', b"pwned", b"", 0o644)]);
        let p = a.archive("evil.tar", &bytes);
        let e = extract(&p, None, &a.dest(), &NoCancel).unwrap_err();
        assert!(is_unsafe(&e), "{}: {e}", String::from_utf8_lossy(&name));
        a.assert_nothing_outside();
        assert!(dir_names(&a.dest()).is_empty());
    }
}

#[test]
fn zip_unsafe_names_are_refused_before_anything_is_written() {
    let a = Arena::new();
    for name in unsafe_names(&a) {
        // A harmless member first: the pre-check must refuse the whole
        // archive before writing it.
        let bytes = zip_of(&[(b"ok.txt", b"fine", None), (&name, b"pwned", None)]);
        let p = a.archive("evil.zip", &bytes);
        let e = extract(&p, None, &a.dest(), &NoCancel).unwrap_err();
        assert!(is_unsafe(&e), "{}: {e}", String::from_utf8_lossy(&name));
        a.assert_nothing_outside();
        assert!(dir_names(&a.dest()).is_empty());
    }
}

#[test]
fn sevenz_unsafe_names_are_refused() {
    let a = Arena::new();
    for name in ["../evil.txt", "a/../../evil.txt", "..\\evil.txt"] {
        let p = a.tmp.path().join("evil.7z");
        let _ = fs::remove_file(&p);
        let mut w = sevenz_rust2::ArchiveWriter::create(&p).unwrap();
        w.push_archive_entry(
            sevenz_rust2::ArchiveEntry::new_file("ok.txt"),
            Some(&b"fine"[..]),
        )
        .unwrap();
        w.push_archive_entry(
            sevenz_rust2::ArchiveEntry::new_file(name),
            Some(&b"pwned"[..]),
        )
        .unwrap();
        w.finish().unwrap();
        let e = extract(&p, None, &a.dest(), &NoCancel).unwrap_err();
        assert!(is_unsafe(&e), "{name}: {e}");
        a.assert_nothing_outside();
        assert!(dir_names(&a.dest()).is_empty());
    }
}

#[test]
fn tar_symlink_escape_is_neutralised() {
    let a = Arena::new();
    let outside = a.outside();
    let bytes = tar_of(&[
        tar_member(b"link", b'2', b"", outside.as_os_str().as_bytes(), 0o777),
        tar_member(b"link/evil.txt", b'0', b"pwned", b"", 0o644),
        tar_member(b"hard", b'1', b"", b"/etc/passwd", 0o644),
        tar_member(b"dev", b'3', b"", b"", 0o644),
        tar_member(b"fifo", b'6', b"", b"", 0o644),
        tar_member(b"good.txt", b'0', b"good", b"", 0o644),
    ]);
    let p = a.archive("evil.tar", &bytes);
    let r = extract_with(
        &p,
        None,
        &a.dest(),
        &ExtractOptions::default(),
        &NoCancel,
        &mut |_| {},
    )
    .unwrap();
    a.assert_nothing_outside();
    // The link was never created; link/evil.txt became a real directory
    // inside dest.
    let link = a.dest().join("link");
    assert!(fs::symlink_metadata(&link).unwrap().is_dir());
    assert_eq!(fs::read(link.join("evil.txt")).unwrap(), b"pwned");
    assert!(fs::symlink_metadata(a.dest().join("hard")).is_err());
    assert!(fs::symlink_metadata(a.dest().join("dev")).is_err());
    assert!(fs::symlink_metadata(a.dest().join("fifo")).is_err());
    assert_eq!(fs::read(a.dest().join("good.txt")).unwrap(), b"good");
    let skipped: Vec<&Path> = r.skipped.iter().map(|(p, _)| p.as_path()).collect();
    assert_eq!(
        skipped,
        [
            Path::new("link"),
            Path::new("hard"),
            Path::new("dev"),
            Path::new("fifo")
        ]
    );
}

#[test]
fn zip_symlink_member_is_not_created() {
    let a = Arena::new();
    let bytes = zip_of(&[
        (b"link", b"../outside", Some(0o120777)),
        (b"link/evil.txt", b"pwned", Some(0o100644)),
    ]);
    let p = a.archive("evil.zip", &bytes);
    let r = extract_with(
        &p,
        None,
        &a.dest(),
        &ExtractOptions::default(),
        &NoCancel,
        &mut |_| {},
    )
    .unwrap();
    a.assert_nothing_outside();
    assert_eq!(r.skipped.len(), 1);
    assert!(fs::symlink_metadata(a.dest().join("link"))
        .unwrap()
        .is_dir());
}

#[test]
fn existing_symlink_in_dest_is_not_followed() {
    let a = Arena::new();
    symlink(a.outside(), a.dest().join("link")).unwrap();
    let bytes = tar_of(&[tar_member(b"link/evil.txt", b'0', b"pwned", b"", 0o644)]);
    let p = a.archive("evil.tar", &bytes);
    let r = extract_with(
        &p,
        None,
        &a.dest(),
        &ExtractOptions::default(),
        &NoCancel,
        &mut |_| {},
    )
    .unwrap();
    a.assert_nothing_outside();
    assert_eq!(r.failed.len(), 1);
    assert!(r.files.is_empty());
    // Also a symlink as the final name is replaced only by Overwrite and
    // never written through.
    symlink(a.outside().join("t.txt"), a.dest().join("f.txt")).unwrap();
    let bytes = tar_of(&[tar_member(b"f.txt", b'0', b"data", b"", 0o644)]);
    let p = a.archive("evil.tar", &bytes);
    let r = extract_with(
        &p,
        None,
        &a.dest(),
        &ExtractOptions {
            conflict: Conflict::Overwrite,
            max_bytes: None,
        },
        &NoCancel,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(r.files, vec![PathBuf::from("f.txt")]);
    assert!(fs::symlink_metadata(a.dest().join("f.txt"))
        .unwrap()
        .is_file());
    a.assert_nothing_outside();
}

#[test]
fn setuid_bits_are_stripped() {
    let a = Arena::new();
    // An empty member too: writing data would make the kernel drop the
    // bits by itself.
    let bytes = tar_of(&[
        tar_member(b"suid", b'0', b"#!/bin/sh\n", b"", 0o6755),
        tar_member(b"suid-empty", b'0', b"", b"", 0o7755),
    ]);
    let p = a.archive("evil.tar", &bytes);
    extract(&p, None, &a.dest(), &NoCancel).unwrap();
    for f in ["suid", "suid-empty"] {
        let mode = fs::metadata(a.dest().join(f)).unwrap().permissions().mode();
        assert_eq!(mode & 0o7000, 0, "{f} {mode:o}");
    }
}

#[test]
fn size_cap_stops_a_bomb_without_partial_file() {
    let a = Arena::new();
    let bytes = tar_of(&[
        tar_member(b"small", b'0', b"12345", b"", 0o644),
        tar_member(b"big", b'0', &[7u8; 5000], b"", 0o644),
    ]);
    let p = a.archive("bomb.tar", &bytes);
    let e = extract_with(
        &p,
        None,
        &a.dest(),
        &ExtractOptions {
            conflict: Conflict::Ask,
            max_bytes: Some(1000),
        },
        &NoCancel,
        &mut |_| {},
    )
    .unwrap_err();
    assert!(matches!(
        ArchiveError::of(&e),
        Some(ArchiveError::TooLarge(1000))
    ));
    assert_eq!(dir_names(&a.dest()), ["small"]);
}

#[test]
fn damaged_archives_are_errors_not_panics() {
    let tmp = tempfile::tempdir().unwrap();
    let pairs = sample(&tmp.path().join("src"));
    let dest = tmp.path().join("dest");
    fs::create_dir(&dest).unwrap();
    let mut cases: Vec<PathBuf> = Vec::new();
    for format in Format::WRITABLE {
        let good = tmp.path().join(format!("good.{}", format.extension()));
        create(format, &good, &pairs, &NoCancel).unwrap();
        let bytes = fs::read(&good).unwrap();
        // Truncated to half, and to a few bytes.
        for (i, len) in [bytes.len() / 2, 7].into_iter().enumerate() {
            let p = tmp.path().join(format!("cut{i}.{}", format.extension()));
            fs::write(&p, &bytes[..len]).unwrap();
            cases.push(p);
        }
        // Zero length.
        let p = tmp.path().join(format!("zero.{}", format.extension()));
        fs::write(&p, b"").unwrap();
        cases.push(p);
        // Garbage with the right extension.
        let p = tmp.path().join(format!("junk.{}", format.extension()));
        fs::write(&p, b"this is not an archive at all, just text").unwrap();
        cases.push(p);
    }
    // ZIP with a bogus central directory: the end record points past the
    // end and claims 65535 members.
    let mut z = zip_of(&[(b"a.txt", b"aaa", None)]);
    let n = z.len();
    z[n - 12..n - 10].copy_from_slice(&0xFFFFu16.to_le_bytes());
    z[n - 6..n - 2].copy_from_slice(&0x7FFF_FFF0u32.to_le_bytes());
    let p = tmp.path().join("bogus.zip");
    fs::write(&p, &z).unwrap();
    cases.push(p);
    // TAR member claiming a gigantic size with only a little data.
    let mut m = tar_member(b"huge", b'0', b"tiny", b"", 0o644);
    octal(&mut m[124..136], 0o77_777_777_777);
    m[148..156].copy_from_slice(b"        ");
    let sum: u32 = m[..512].iter().map(|&b| u32::from(b)).sum();
    m[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    let p = tmp.path().join("huge.tar");
    fs::write(&p, &m).unwrap();
    cases.push(p);
    // ZIP whose stored member is shorter than its sizes claim (bad CRC).
    let mut z = zip_of(&[(b"a.txt", b"aaaa", None)]);
    z[30 + 5] = b'X';
    let p = tmp.path().join("crc.zip");
    fs::write(&p, &z).unwrap();
    cases.push(p);

    for p in cases {
        let listed = list(&p);
        let extracted = extract(&p, None, &dest, &NoCancel);
        assert!(
            listed.is_err() || extracted.is_err(),
            "{} was accepted",
            p.display()
        );
        for f in dir_names(&dest) {
            assert!(!f.starts_with(".tzw-"), "temporary file left: {f}");
        }
        for f in dir_names(&dest) {
            let _ = fs::remove_dir_all(dest.join(&f));
            let _ = fs::remove_file(dest.join(&f));
        }
    }
}

/// Cancels after `n` checks.
fn cancel_after(n: usize) -> impl Fn() -> bool {
    let c = AtomicUsize::new(0);
    move || c.fetch_add(1, Ordering::Relaxed) >= n
}

#[test]
fn cancel_inside_a_large_file_leaves_nothing_partial() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    fs::create_dir(&src).unwrap();
    let big: Vec<u8> = (0..3 * 1024 * 1024u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    write_file(&src.join("big.bin"), &big, 1_600_000_000);
    let pairs = vec![(src.join("big.bin"), PathBuf::from("big.bin"))];
    for format in Format::WRITABLE {
        // Create, cancelled within the file: no output, no temporary.
        let out = tmp.path().join(format!("c.{}", format.extension()));
        let e = create(format, &out, &pairs, &cancel_after(20)).unwrap_err();
        assert!(ArchiveError::is_cancelled(&e), "{format}: {e}");
        assert!(!out.exists());
        assert!(dir_names(tmp.path())
            .iter()
            .all(|n| !n.starts_with(".tzw-")));

        create(format, &out, &pairs, &NoCancel).unwrap();
        let dest = tmp.path().join(format!("d-{}", format.extension()));
        fs::create_dir(&dest).unwrap();
        // A few checks pass (member start), then it stops inside the data.
        let e = extract(&out, None, &dest, &cancel_after(6)).unwrap_err();
        assert!(ArchiveError::is_cancelled(&e), "{format}: {e}");
        assert!(
            dir_names(&dest).is_empty(),
            "{format}: {:?}",
            dir_names(&dest)
        );
    }
}

fn conflict_run(policy: Conflict) -> (tempfile::TempDir, tzw_archive::ExtractReport) {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    fs::create_dir(&src).unwrap();
    write_file(&src.join("old.txt"), b"archive old", 1_500_000_000);
    write_file(&src.join("new.txt"), b"archive new", 1_700_000_000);
    let out = tmp.path().join("c.tar");
    create(
        Format::Tar,
        &out,
        &[
            (src.join("old.txt"), "old.txt".into()),
            (src.join("new.txt"), "new.txt".into()),
        ],
        &NoCancel,
    )
    .unwrap();
    let dest = tmp.path().join("dest");
    fs::create_dir(&dest).unwrap();
    // On disk: old.txt is newer than the member, new.txt older.
    write_file(&dest.join("old.txt"), b"disk", 1_600_000_000);
    write_file(&dest.join("new.txt"), b"disk", 1_600_000_000);
    let r = extract_with(
        &out,
        None,
        &dest,
        &ExtractOptions {
            conflict: policy,
            max_bytes: None,
        },
        &NoCancel,
        &mut |_| {},
    )
    .unwrap();
    (tmp, r)
}

fn read(tmp: &tempfile::TempDir, rel: &str) -> String {
    fs::read_to_string(tmp.path().join("dest").join(rel)).unwrap()
}

#[test]
fn conflict_policies() {
    let (tmp, r) = conflict_run(Conflict::Ask);
    assert_eq!(r.conflicts.len(), 2);
    assert!(r.files.is_empty());
    assert_eq!(read(&tmp, "old.txt"), "disk");

    let (tmp, r) = conflict_run(Conflict::Skip);
    assert_eq!(r.skipped.len(), 2);
    assert_eq!(read(&tmp, "new.txt"), "disk");

    let (tmp, r) = conflict_run(Conflict::Overwrite);
    assert_eq!(r.files.len(), 2);
    assert_eq!(read(&tmp, "old.txt"), "archive old");
    assert_eq!(read(&tmp, "new.txt"), "archive new");

    let (tmp, r) = conflict_run(Conflict::Newer);
    assert_eq!(r.files, vec![PathBuf::from("new.txt")]);
    assert_eq!(read(&tmp, "old.txt"), "disk");
    assert_eq!(read(&tmp, "new.txt"), "archive new");

    let (tmp, r) = conflict_run(Conflict::Diff);
    assert_eq!(r.files.len(), 2);
    assert_eq!(read(&tmp, "old.txt"), "archive old");

    let (tmp, r) = conflict_run(Conflict::Rename);
    assert_eq!(
        r.files,
        vec![PathBuf::from("old(2).txt"), PathBuf::from("new(2).txt")]
    );
    assert_eq!(read(&tmp, "old.txt"), "disk");
    assert_eq!(read(&tmp, "old(2).txt"), "archive old");
}

#[test]
fn extract_selected_entries_only() {
    let tmp = tempfile::tempdir().unwrap();
    let pairs = sample(&tmp.path().join("src"));
    let out = tmp.path().join("s.zip");
    create(Format::Zip, &out, &pairs, &NoCancel).unwrap();
    let dest = tmp.path().join("dest");
    fs::create_dir(&dest).unwrap();
    extract(&out, Some(&[PathBuf::from("sub")]), &dest, &NoCancel).unwrap();
    assert_eq!(dir_names(&dest), ["sub"]);
    assert!(dest.join("sub/b.bin").is_file());
}

#[test]
fn detection_by_magic_and_extension() {
    let tmp = tempfile::tempdir().unwrap();
    let pairs = sample(&tmp.path().join("src"));
    for format in Format::WRITABLE {
        let out = tmp.path().join(format!("m.{}", format.extension()));
        create(format, &out, &pairs, &NoCancel).unwrap();
        // Magic wins over a misleading name.
        let renamed = tmp.path().join(format!("m-{}.dat", format.extension()));
        fs::copy(&out, &renamed).unwrap();
        assert_eq!(detect(&renamed), Some(format), "{format}");
    }
    // Extension only (no magic yet).
    for (name, f) in [
        ("e.zip", Format::Zip),
        ("e.TGZ", Format::TarGz),
        ("e.tar.bz2", Format::TarBz2),
        ("e.7z", Format::SevenZ),
        ("e.tar", Format::Tar),
    ] {
        let p = tmp.path().join(name);
        fs::write(&p, b"").unwrap();
        assert_eq!(detect(&p), Some(f), "{name}");
    }
    // A text file and a gzip that is not a tar.
    let p = tmp.path().join("plain.txt");
    fs::write(&p, b"hello").unwrap();
    assert_eq!(detect(&p), None);
    let p = tmp.path().join("notes.gz");
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(b"just text, no tar header here").unwrap();
    fs::write(&p, enc.finish().unwrap()).unwrap();
    assert_eq!(detect(&p), None);
    // A text file pretending to be a zip by name is not one.
    let p = tmp.path().join("fake.zip");
    fs::write(&p, b"hello there").unwrap();
    assert_eq!(detect(&p), None);
}

#[test]
fn rar_is_recognised_and_refused_clearly() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("x.bin");
    fs::write(&p, b"Rar!\x1a\x07\x01\x00rest of a rar file").unwrap();
    assert_eq!(detect(&p), Some(Format::Rar));
    let e = list(&p).unwrap_err();
    assert!(matches!(
        ArchiveError::of(&e),
        Some(ArchiveError::Unsupported(_))
    ));
    assert!(e.to_string().contains("RAR"), "{e}");
    let dest = tmp.path().join("d");
    fs::create_dir(&dest).unwrap();
    assert!(extract(&p, None, &dest, &NoCancel).is_err());
    let e = create(Format::Rar, &tmp.path().join("o.rar"), &[], &NoCancel).unwrap_err();
    assert!(e.to_string().contains("RAR"));
}

#[test]
fn safe_member_path_rules() {
    let ok = |raw: &[u8], want: &str| {
        assert_eq!(
            safe_member_path(raw).unwrap(),
            PathBuf::from(want),
            "{}",
            String::from_utf8_lossy(raw)
        );
    };
    ok(b"a.txt", "a.txt");
    ok(b"a/b/c", "a/b/c");
    ok(b"./a//b/", "a/b");
    ok(b"./", "");
    ok(b"...", "...");
    ok(b"a..b/c", "a..b/c");
    ok(b"a\\b", "a\\b");
    ok(b"xy:z", "xy:z");
    let bad = |raw: &[u8]| {
        assert!(
            matches!(safe_member_path(raw), Err(ArchiveError::UnsafePath(_))),
            "{} accepted",
            String::from_utf8_lossy(raw)
        );
    };
    bad(b"");
    bad(b"a\0b");
    bad(b"/etc/passwd");
    bad(b"\\server\\x");
    bad(b"C:x");
    bad(b"c:/windows");
    bad(b"..");
    bad(b"../x");
    bad(b"a/..");
    bad(b"a/../b");
    bad(b"a/../../x");
    bad(b"..\\x");
    bad(b"a\\..\\..\\x");
    bad(b"a/b\\..\\..\\..\\x");
}
