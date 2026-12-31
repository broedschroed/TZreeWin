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
    Conflict, CreateOptions, EntryKind, ExtractOptions, Format, NoCancel, Space,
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
    // Unstorable in-archive names are skipped with a reason; the rest of
    // the archive is still written (review M2).
    for bad in ["../x", "/abs", "a/../../x", ""] {
        let out = tmp.path().join("bad.tar");
        let _ = fs::remove_file(&out);
        let r = create_with(
            Format::Tar,
            &out,
            &[
                (src.join("real.txt"), bad.into()),
                (src.join("real.txt"), "ok.txt".into()),
            ],
            &CreateOptions::default(),
            &NoCancel,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(r.added.len(), 1, "{bad}");
        assert_eq!(r.skipped.len(), 1, "{bad}");
        assert!(r.skipped[0].1.contains("name"), "{:?}", r.skipped);
        assert_eq!(list(&out).unwrap().len(), 1);
    }
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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

/// `Conflict::Diff` replaces a file unless size and whole-second time are the
/// member's.
#[test]
fn conflict_diff_skips_only_the_same_size_and_time() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    fs::create_dir(&src).unwrap();
    let names = ["same.txt", "size.txt", "time.txt"];
    let mut pairs = Vec::new();
    for n in names {
        write_file(&src.join(n), b"archive", 1_500_000_000);
        pairs.push((src.join(n), PathBuf::from(n)));
    }
    let out = tmp.path().join("c.tar");
    create(Format::Tar, &out, &pairs, &NoCancel).unwrap();
    let dest = tmp.path().join("dest");
    fs::create_dir(&dest).unwrap();
    write_file(&dest.join("same.txt"), b"on disk", 1_500_000_000); // 7 bytes: same size
    write_file(&dest.join("size.txt"), b"longer on disk", 1_500_000_000);
    write_file(&dest.join("time.txt"), b"on disk", 1_500_000_001);
    let r = extract_with(
        &out,
        None,
        &dest,
        &ExtractOptions {
            conflict: Conflict::Diff,
            max_bytes: None,
            ..Default::default()
        },
        &NoCancel,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(r.skipped.len(), 1, "{:?}", r.skipped);
    assert_eq!(r.files.len(), 2, "{:?}", r.files);
    let read = |n: &str| fs::read_to_string(dest.join(n)).unwrap();
    assert_eq!(read("same.txt"), "on disk");
    assert_eq!(read("size.txt"), "archive");
    assert_eq!(read("time.txt"), "archive");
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
    // Only a real drive prefix is refused (review M2).
    ok(b"a:b.txt", "a:b.txt");
    ok(b"C:x", "C:x");
    // Length and depth bounds (review C1/I2).
    let long = vec![b'n'; 4096];
    ok(&long, std::str::from_utf8(&long).unwrap());
    let deep = vec!["d"; 128].join("/");
    ok(deep.as_bytes(), &deep);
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
    bad(b"C:");
    bad(b"C:\\x");
    bad(b"c:/windows");
    bad(&[b'n'; 4097]);
    bad(vec!["d"; 129].join("/").as_bytes());
    bad(b"..");
    bad(b"../x");
    bad(b"a/..");
    bad(b"a/../b");
    bad(b"a/../../x");
    bad(b"..\\x");
    bad(b"a\\..\\..\\x");
    bad(b"a/b\\..\\..\\..\\x");
}

// ---------------------------------------------------------------------------
// Review fix round 1: resource bounds
// ---------------------------------------------------------------------------

/// A pax header member setting `key=value` for the next member.
fn pax(key: &str, value: &[u8]) -> Vec<u8> {
    pax_records(&[(key, value)])
}

/// A pax header member with several records.
fn pax_records(records: &[(&str, &[u8])]) -> Vec<u8> {
    let mut data = Vec::new();
    for (key, value) in records {
        let mut rec = format!(" {key}=").into_bytes();
        rec.extend_from_slice(value);
        rec.push(b'\n');
        // The length counts itself.
        let mut len = rec.len() + 1;
        while format!("{len}").len() + rec.len() != len {
            len += 1;
        }
        data.extend_from_slice(format!("{len}").as_bytes());
        data.extend_from_slice(&rec);
    }
    tar_member(b"PaxHeader", b'x', &data, b"", 0o644)
}

#[test]
fn overlong_and_too_deep_names_are_refused_everywhere() {
    let a = Arena::new();
    let long = vec![b'x'; 5000];
    let deep = vec!["d"; 129].join("/").into_bytes();
    for name in [long, deep] {
        let bytes = tar_of(&[
            pax("path", &name),
            tar_member(b"short", b'0', b"data", b"", 0o644),
        ]);
        let p = a.archive("evil.tar", &bytes);
        let e = list(&p).unwrap_err();
        assert!(is_unsafe(&e), "list: {e}");
        let e = extract(&p, None, &a.dest(), &NoCancel).unwrap_err();
        assert!(is_unsafe(&e), "extract: {e}");
        assert!(dir_names(&a.dest()).is_empty());
    }
    // ZIP: refused by the listing too.
    let deep = vec!["d"; 129].join("/").into_bytes();
    let p = a.archive("evil.zip", &zip_of(&[(&deep, b"x", None)]));
    assert!(is_unsafe(&list(&p).unwrap_err()));
}

#[test]
fn listing_deadline_applies_inside_a_huge_member() {
    // One 1 GiB member of zeros: ~1 MiB of gzip, seconds to decompress.
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("huge.tar.gz");
    let mut enc =
        flate2::write::GzEncoder::new(File::create(&p).unwrap(), flate2::Compression::fast());
    let size: u64 = 1 << 30;
    let mut h = tar_member(b"zeros", b'0', b"", b"", 0o644);
    octal(&mut h[124..136], size);
    h[148..156].copy_from_slice(b"        ");
    let sum: u32 = h[..512].iter().map(|&b| u32::from(b)).sum();
    h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    enc.write_all(&h[..512]).unwrap();
    let chunk = vec![0u8; 1 << 20];
    for _ in 0..1024 {
        enc.write_all(&chunk).unwrap();
    }
    enc.write_all(&[0u8; 1024]).unwrap();
    enc.finish().unwrap();

    let start = std::time::Instant::now();
    let deadline = move || start.elapsed() > Duration::from_millis(10);
    let (entries, res) = tzw_archive::list_partial(&p, &deadline);
    let took = start.elapsed();
    let e = res.unwrap_err();
    assert!(ArchiveError::is_cancelled(&e), "{e}");
    // At most the one member (a stall before its header may list none).
    assert!(entries.len() <= 1, "{entries:?}");
    // Generous: a full decode of the member is what must not happen.
    assert!(took < Duration::from_secs(2), "took {took:?}");
}

#[test]
fn free_space_headroom() {
    use tzw_archive::{space_limit, HEADROOM_MIN};
    const G: u64 = 1 << 30;
    // 5 % of a 100 GiB file system is 5 GiB.
    assert_eq!(space_limit(20 * G, 100 * G), 15 * G);
    // At least 1 GiB of headroom (on a file system of 10 GiB or more).
    assert_eq!(space_limit(3 * G, 20 * G), 2 * G);
    assert_eq!(HEADROOM_MIN, G);
    // ... but never more than 10 % of the file system: small media (a
    // 2 GiB stick) keep 10 %, not half of their size.
    assert_eq!(space_limit(2 * G, 2 * G), 2 * G - (2 * G / 100) * 10);
    assert_eq!(space_limit(3 * G, 4 * G), 3 * G - (4 * G / 100) * 10);
    // Never below zero.
    assert_eq!(space_limit(G / 2, 20 * G), 0);

    // Extraction with an injected probe: 100 bytes above the headroom
    // (10 % of a 2 GiB file system).
    let a = Arena::new();
    let bytes = tar_of(&[
        tar_member(b"small", b'0', &[1u8; 60], b"", 0o644),
        tar_member(b"big", b'0', &[2u8; 60], b"", 0o644),
    ]);
    let p = a.archive("fill.tar", &bytes);
    fn probe(_: &Path) -> Option<Space> {
        Some(Space {
            avail: (2u64 << 30) / 100 * 10 + 100,
            total: 2 << 30,
            block: 1,
            ..Space::default()
        })
    }
    let e = extract_with(
        &p,
        None,
        &a.dest(),
        &ExtractOptions {
            space_probe: Some(probe),
            ..Default::default()
        },
        &NoCancel,
        &mut |_| {},
    )
    .unwrap_err();
    assert!(
        matches!(ArchiveError::of(&e), Some(ArchiveError::NoSpace(_))),
        "{e}"
    );
    assert!(e.to_string().contains("not enough free space"), "{e}");
    // The completed member stays, the partial one is gone.
    assert_eq!(dir_names(&a.dest()), ["small"]);
}

#[test]
fn cancel_is_checked_while_creating_deep_directories() {
    let a = Arena::new();
    let deep = format!("{}/f.txt", vec!["d"; 100].join("/"));
    let bytes = tar_of(&[tar_member(deep.as_bytes(), b'0', b"x", b"", 0o644)]);
    let p = a.archive("deep.tar", &bytes);
    let e = extract(&p, None, &a.dest(), &cancel_after(10)).unwrap_err();
    assert!(ArchiveError::is_cancelled(&e), "{e}");
    // Stopped well before the whole chain was made.
    let mut depth = 0;
    let mut cur = a.dest();
    while cur.join("d").is_dir() {
        cur = cur.join("d");
        depth += 1;
    }
    assert!(depth < 20, "depth {depth}");
}

#[test]
fn extreme_times_do_not_panic() {
    let a = Arena::new();
    for v in [i64::MIN.to_string(), i64::MAX.to_string(), "-1".into()] {
        let bytes = tar_of(&[
            pax("mtime", v.as_bytes()),
            tar_member(b"t.txt", b'0', b"x", b"", 0o644),
        ]);
        let p = a.archive("time.tar", &bytes);
        let entries = list(&p).unwrap();
        assert_eq!(entries.len(), 1);
        let _ = fs::remove_file(a.dest().join("t.txt"));
        extract(&p, None, &a.dest(), &NoCancel).unwrap();
        assert!(a.dest().join("t.txt").is_file(), "{v}");
    }
}

#[test]
fn replacing_an_archive_keeps_its_mode() {
    let tmp = tempfile::tempdir().unwrap();
    let pairs = sample(&tmp.path().join("src"));
    let out = tmp.path().join("x.zip");
    fs::write(&out, b"old").unwrap();
    fs::set_permissions(&out, fs::Permissions::from_mode(0o640)).unwrap();
    create_with(
        Format::Zip,
        &out,
        &pairs,
        &CreateOptions { overwrite: true },
        &NoCancel,
        &mut |_| {},
    )
    .unwrap();
    let mode = fs::metadata(&out).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o640, "{mode:o}");
}

#[test]
fn create_refuses_to_write_into_a_source() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("a.zip");
    fs::write(&src, b"data").unwrap();
    symlink(&src, tmp.path().join("alias.zip")).unwrap();
    let e = create_with(
        Format::Zip,
        &tmp.path().join("alias.zip"),
        &[(src.clone(), "a.zip".into())],
        &CreateOptions { overwrite: true },
        &NoCancel,
        &mut |_| {},
    )
    .unwrap_err();
    assert!(e.to_string().contains("itself"), "{e}");
    assert_eq!(fs::read(&src).unwrap(), b"data");
}

#[test]
fn tar_hard_links_become_copies_of_extracted_members() {
    let a = Arena::new();
    let bytes = tar_of(&[
        tar_member(b"dir/a.txt", b'0', b"shared", b"", 0o644),
        tar_member(b"b.txt", b'1', b"", b"dir/a.txt", 0o644),
        tar_member(b"c.txt", b'1', b"", b"/etc/passwd", 0o644),
        tar_member(b"d.txt", b'1', b"", b"missing.txt", 0o644),
        tar_member(b"e.txt", b'1', b"", b"../outside/x", 0o644),
    ]);
    let p = a.archive("evil.links.tar", &bytes);
    let r = extract_with(
        &p,
        None,
        &a.dest(),
        &ExtractOptions::default(),
        &NoCancel,
        &mut |_| {},
    )
    .unwrap();
    use std::os::unix::fs::MetadataExt;
    assert_eq!(fs::read(a.dest().join("b.txt")).unwrap(), b"shared");
    // A copy, not a link.
    assert_eq!(fs::metadata(a.dest().join("b.txt")).unwrap().nlink(), 1);
    assert_eq!(fs::metadata(a.dest().join("dir/a.txt")).unwrap().nlink(), 1);
    let skipped: Vec<&Path> = r.skipped.iter().map(|(p, _)| p.as_path()).collect();
    assert_eq!(
        skipped,
        [Path::new("c.txt"), Path::new("d.txt"), Path::new("e.txt")]
    );
    assert!(r.skipped.iter().all(|(_, why)| why.contains("hard link")));
    a.assert_nothing_outside();
}

// ---------------------------------------------------------------------------
// Review fix round 2
// ---------------------------------------------------------------------------

fn extract_probed(p: &Path, dest: &Path, probe: tzw_archive::SpaceProbe) -> std::io::Result<()> {
    extract_with(
        p,
        None,
        dest,
        &ExtractOptions {
            space_probe: Some(probe),
            ..Default::default()
        },
        &NoCancel,
        &mut |_| {},
    )
    .map(|_| ())
}

fn many_empty_files(n: usize) -> Vec<u8> {
    let members: Vec<Vec<u8>> = (0..n)
        .map(|i| tar_member(format!("e{i}").as_bytes(), b'0', b"", b"", 0o644))
        .collect();
    tar_of(&members)
}

/// Every created file and directory costs at least one block of the
/// free-space budget, so empty files cannot fill the disk (review R2).
#[test]
fn empty_files_and_directories_are_charged_a_block() {
    let a = Arena::new();
    let p = a.archive("empties.tar", &many_empty_files(500));
    // Room for 100 blocks above the headroom (1 GiB on 20 GiB).
    fn probe(_: &Path) -> Option<Space> {
        Some(Space {
            avail: (1 << 30) + 100 * 4096,
            total: 20 << 30,
            block: 4096,
            ..Space::default()
        })
    }
    let e = extract_probed(&p, &a.dest(), probe).unwrap_err();
    assert!(
        matches!(ArchiveError::of(&e), Some(ArchiveError::NoSpace(_))),
        "{e}"
    );
    let n = dir_names(&a.dest()).len();
    assert!(n <= 100, "{n} files created");
    assert!(n >= 90, "{n} files created");

    // Directories too.
    let b = Arena::new();
    let members: Vec<Vec<u8>> = (0..500)
        .map(|i| tar_member(format!("d{i}/").as_bytes(), b'5', b"", b"", 0o755))
        .collect();
    let p = b.archive("dirs.tar", &tar_of(&members));
    let e = extract_probed(&p, &b.dest(), probe).unwrap_err();
    assert!(
        matches!(ArchiveError::of(&e), Some(ArchiveError::NoSpace(_))),
        "{e}"
    );
    assert!(dir_names(&b.dest()).len() <= 100);
}

/// Free inodes are budgeted with a headroom as well (review R2).
#[test]
fn inode_budget_is_kept() {
    use tzw_archive::inode_limit;
    // 5 % of the inodes or at least INODE_HEADROOM_MIN stay free.
    assert_eq!(inode_limit(1_000_000, 10_000_000), 500_000);
    assert_eq!(inode_limit(tzw_archive::INODE_HEADROOM_MIN + 7, 100), 7);
    assert_eq!(inode_limit(5, 100), 0);
    // Unknown inode counts (0 total, e.g. btrfs): no inode limit.
    assert_eq!(inode_limit(0, 0), u64::MAX);

    let a = Arena::new();
    let p = a.archive("empties.tar", &many_empty_files(300));
    fn probe(_: &Path) -> Option<Space> {
        Some(Space {
            avail: 100 << 30,
            total: 200 << 30,
            block: 4096,
            files_avail: tzw_archive::INODE_HEADROOM_MIN + 50,
            files_total: 1000,
        })
    }
    let e = extract_probed(&p, &a.dest(), probe).unwrap_err();
    assert!(
        matches!(ArchiveError::of(&e), Some(ArchiveError::NoSpace(_))),
        "{e}"
    );
    let n = dir_names(&a.dest()).len();
    assert!((40..=50).contains(&n), "{n} files created");
}

fn sevenz_with_entries(path: &Path, n: usize) {
    // Empty entries straight through the library (fast to build).
    let mut w = sevenz_rust2::ArchiveWriter::create(path).unwrap();
    for i in 0..n {
        w.push_archive_entry::<&[u8]>(sevenz_rust2::ArchiveEntry::new_file(&format!("f{i}")), None)
            .unwrap();
    }
    w.finish().unwrap();
}

/// The 7z header of a listing is parsed under a small memory limit: a
/// header too big for it is refused with an error, not read into memory
/// (review R1).
#[test]
fn sevenz_listing_header_is_bounded() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("many.7z");
    sevenz_with_entries(&p, 20_000);
    // The default listing limit is fine for this archive.
    assert_eq!(list(&p).unwrap().len(), 20_000);
    assert_eq!(tzw_archive::LIST_MEMORY_LIMIT, 64 * 1024 * 1024);
    // With a 64 KiB limit the same header is refused cleanly.
    let mut n = 0usize;
    let e = tzw_archive::for_each_entry_limited(&p, &NoCancel, 64 * 1024, &mut |_| {
        n += 1;
        Ok(tzw_archive::Flow::Continue)
    })
    .unwrap_err();
    assert_eq!(n, 0);
    assert!(e.to_string().contains("limit"), "{e}");
}

/// `for_each_member` hands out the raw names (unsafe ones too, overlong
/// ones included, without stopping), kinds, modes and the encryption flag.
#[test]
fn for_each_member_reports_raw_members_and_goes_on_past_unsafe_names() {
    let a = Arena::new();
    let long = vec![b'n'; tzw_archive::MAX_NAME_LEN + 1];
    let bytes = tar_of(&[
        tar_member(b"../evil.txt", b'0', b"x", b"", 0o644),
        tar_member(b"ok.txt", b'0', b"fine", b"", 0o640),
        tar_member(b"l", b'2', b"", b"ok.txt", 0o777),
        tar_member(b"h", b'1', b"", b"ok.txt", 0o644),
        tar_member(b"d/", b'5', b"", b"", 0o750),
    ]);
    // A GNU long name for the overlong member.
    let mut ll = tar_member(b"././@LongLink", b'L', &long, b"", 0o644);
    ll.extend(tar_member(b"short", b'0', b"y", b"", 0o644));
    let mut all = ll;
    all.extend(&bytes[..bytes.len() - 1024]);
    all.extend_from_slice(&[0u8; 1024]);
    let p = a.archive("m.tar", &all);
    let mut seen = Vec::new();
    tzw_archive::for_each_member(&p, &NoCancel, &mut |m| {
        seen.push((m.name.clone(), m.kind, m.mode, m.encrypted));
        Ok(tzw_archive::Flow::Continue)
    })
    .unwrap();
    let names: Vec<&[u8]> = seen.iter().map(|s| s.0.as_slice()).collect();
    assert_eq!(names.len(), 6, "{names:?}");
    assert_eq!(names[0], long.as_slice());
    assert_eq!(names[1], b"../evil.txt");
    assert_eq!(seen[2].1, EntryKind::File);
    assert_eq!(seen[2].2, Some(0o640));
    assert_eq!(seen[3].1, EntryKind::Symlink);
    assert_eq!(seen[4].1, EntryKind::Hardlink);
    assert_eq!(seen[5].1, EntryKind::Dir);
    // The checked listing stops at the overlong name instead.
    assert!(list(&p).is_err());
}

// ---------------------------------------------------------------------------
// pax `size` records
// ---------------------------------------------------------------------------

/// `member` (header first) with another value in its size field.
fn with_size_field(mut member: Vec<u8>, size: u64) -> Vec<u8> {
    octal(&mut member[124..136], size);
    fix_checksum(&mut member);
    member
}

fn fix_checksum(member: &mut [u8]) {
    member[148..156].copy_from_slice(b"        ");
    let sum: u32 = member[..512].iter().map(|&b| u32::from(b)).sum();
    member[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
}

/// A pax *global* header setting `key=value`.
fn pax_global(key: &str, value: &[u8]) -> Vec<u8> {
    let mut m = pax(key, value);
    m[156] = b'g';
    fix_checksum(&mut m);
    m
}

fn listed(p: &Path) -> Vec<(String, u64)> {
    list(p)
        .unwrap()
        .iter()
        .map(|e| (e.path.display().to_string(), e.size))
        .collect()
}

/// `list` and `extract` both refuse `p` as damaged, with `msg` in the
/// text, and nothing is written.
fn refused_as_damaged(a: &Arena, p: &Path, msg: &str) {
    for e in [
        list(p).expect_err(msg),
        extract(p, None, &a.dest(), &NoCancel).expect_err(msg),
    ] {
        assert!(
            matches!(ArchiveError::of(&e), Some(ArchiveError::Corrupt(m)) if m.contains(msg)),
            "{msg}: {e}"
        );
    }
    assert!(dir_names(&a.dest()).is_empty(), "{msg}");
}

/// The pax size counts for the member's data and for where the next
/// member starts, whatever the header's size field says.
#[test]
fn tar_pax_size_overrides_the_header_size() {
    for (field, data) in [
        (0, b"hello".to_vec()),
        (3, b"hello".to_vec()),
        (4096, b"hello".to_vec()),
        (0, vec![7u8; 512]),
        (1, vec![7u8; 1500]),
    ] {
        let a = Arena::new();
        let bytes = tar_of(&[
            pax("size", data.len().to_string().as_bytes()),
            with_size_field(tar_member(b"m", b'0', &data, b"", 0o644), field),
            tar_member(b"next", b'0', b"second", b"", 0o644),
        ]);
        let p = a.archive("size.tar", &bytes);
        let want = [
            ("m".to_string(), data.len() as u64),
            ("next".to_string(), 6),
        ];
        assert_eq!(listed(&p), want, "size field {field}");
        extract(&p, None, &a.dest(), &NoCancel).unwrap();
        assert_eq!(fs::read(a.dest().join("m")).unwrap(), data);
        assert_eq!(fs::read(a.dest().join("next")).unwrap(), b"second");
    }
}

/// A pax size is no way around the byte limit of an extraction.
#[test]
fn tar_pax_size_counts_against_the_size_cap() {
    let a = Arena::new();
    let bytes = tar_of(&[
        pax("size", b"5000"),
        with_size_field(tar_member(b"big", b'0', &[7u8; 5000], b"", 0o644), 0),
    ]);
    let p = a.archive("cap.tar", &bytes);
    let opts = ExtractOptions {
        max_bytes: Some(1000),
        ..Default::default()
    };
    let e = extract_with(&p, None, &a.dest(), &opts, &NoCancel, &mut |_| {}).unwrap_err();
    assert!(matches!(
        ArchiveError::of(&e),
        Some(ArchiveError::TooLarge(1000))
    ));
    assert!(dir_names(&a.dest()).is_empty());
}

/// More than the 8 GiB the size field can hold, but the archive ends
/// early: an error, not a member of size 0 and a silently short listing.
#[test]
fn tar_pax_size_over_8_gib_without_the_data_is_an_error() {
    let a = Arena::new();
    let max = i64::MAX.to_string();
    for size in ["8589934592", "8600000000", max.as_str()] {
        let bytes = tar_of(&[
            pax("size", size.as_bytes()),
            with_size_field(tar_member(b"big", b'0', &[0u8; 2048], b"", 0o644), 0),
            tar_member(b"next", b'0', b"second", b"", 0o644),
        ]);
        let p = a.archive("cut.tar", &bytes);
        refused_as_damaged(&a, &p, "member data cut off");
        let (found, _) = tzw_archive::list_partial(&p, &NoCancel);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].size, size.parse::<u64>().unwrap());
    }
}

#[test]
fn tar_bad_pax_size_is_an_error() {
    let a = Arena::new();
    for size in [
        "",
        "-1",
        "+5",
        " 5",
        "5 ",
        "5.0",
        "0x5",
        "junk",
        "9223372036854775808",
        "18446744073709551615",
        "99999999999999999999999999",
    ] {
        let bytes = tar_of(&[
            pax("size", size.as_bytes()),
            tar_member(b"m", b'0', b"hello", b"", 0o644),
            tar_member(b"next", b'0', b"second", b"", 0o644),
        ]);
        let p = a.archive("bad.tar", &bytes);
        refused_as_damaged(&a, &p, "bad pax size");
    }
}

/// The size belongs to the next member only, and to the member itself, not
/// to a long name or global header standing in between.
#[test]
fn tar_pax_size_applies_to_the_next_member_only() {
    let a = Arena::new();
    let bytes = tar_of(&[
        tar_member(b"before", b'0', b"1", b"", 0o644),
        pax("size", b"600"),
        pax_global("comment", b"text"),
        tar_member(b"././@LongLink", b'L', b"long\0", b"", 0o644),
        with_size_field(tar_member(b"m", b'0', &[7u8; 600], b"", 0o644), 0),
        tar_member(b"after", b'0', b"22", b"", 0o644),
        tar_member(b"last", b'0', b"333", b"", 0o644),
    ]);
    let p = a.archive("next.tar", &bytes);
    let want = [("before", 1), ("long", 600), ("after", 2), ("last", 3)];
    assert_eq!(listed(&p), want.map(|(n, s)| (n.to_string(), s)));
}

#[test]
fn tar_pax_size_in_a_global_header_is_refused() {
    let a = Arena::new();
    let bytes = tar_of(&[
        pax_global("size", b"5"),
        tar_member(b"m", b'0', b"hello", b"", 0o644),
    ]);
    let p = a.archive("global.tar", &bytes);
    refused_as_damaged(&a, &p, "size in a pax global header");
}

/// A second pax header must not make the size of the first one disappear.
#[test]
fn tar_pax_size_followed_by_another_pax_header_is_refused() {
    let a = Arena::new();
    let bytes = tar_of(&[
        pax("size", b"600"),
        pax("path", b"other"),
        with_size_field(tar_member(b"m", b'0', &[0u8; 600], b"", 0o644), 0),
        tar_member(b"next", b'0', b"second", b"", 0o644),
    ]);
    let p = a.archive("two.tar", &bytes);
    refused_as_damaged(&a, &p, "two pax headers");
}

/// GNU's binary size field (what TZreeWin writes above 8 GiB) still works.
#[test]
fn tar_gnu_binary_size_field_is_read() {
    let a = Arena::new();
    let mut m = tar_member(b"m", b'0', &[7u8; 600], b"", 0o644);
    m[124..136].fill(0);
    m[124] = 0x80;
    m[128..136].copy_from_slice(&600u64.to_be_bytes());
    fix_checksum(&mut m);
    let next = tar_member(b"next", b'0', b"second", b"", 0o644);
    let p = a.archive("gnu.tar", &tar_of(&[m.clone(), next.clone()]));
    let want = [("m".to_string(), 600), ("next".to_string(), 6)];
    assert_eq!(listed(&p), want);
    m[128..136].copy_from_slice(&8_600_000_000u64.to_be_bytes());
    fix_checksum(&mut m);
    let p = a.archive("gnubig.tar", &tar_of(&[m, next]));
    refused_as_damaged(&a, &p, "member data cut off");
}

/// A changed or cut off header block is an error, not the end of the
/// archive.
#[test]
fn tar_damaged_header_block_is_an_error() {
    let a = Arena::new();
    let first = tar_member(b"m", b'0', b"hello", b"", 0o644);
    let next = tar_member(b"next", b'0', b"second", b"", 0o644);
    let mut changed = next.clone();
    changed[0] = b'N';
    let p = a.archive("changed.tar", &tar_of(&[first.clone(), changed]));
    refused_as_damaged(&a, &p, "header checksum mismatch");
    let p = a.archive("cut.tar", &[&first[..], &next[..300]].concat());
    refused_as_damaged(&a, &p, "header cut off");
}

/// A base-256 value in the size field of `member`.
fn with_binary_size(mut member: Vec<u8>, field: [u8; 12]) -> Vec<u8> {
    member[124..136].copy_from_slice(&field);
    fix_checksum(&mut member);
    member
}

/// Binary size fields no file can have: above `i64::MAX`, negative, or with
/// digits above the 64 bits the library decodes (it would read 5).
#[test]
fn tar_oversized_binary_size_field_is_an_error() {
    let a = Arena::new();
    let binary = |head: [u8; 4], low: u64| {
        let mut f = [0u8; 12];
        f[..4].copy_from_slice(&head);
        f[4..].copy_from_slice(&low.to_be_bytes());
        f
    };
    let next = tar_member(b"next", b'0', b"second", b"", 0o644);
    for field in [
        binary([0x80, 0, 0, 0], 1 << 63),
        binary([0x80, 0, 0, 0], u64::MAX),
        binary([0xff; 4], u64::MAX),
        binary([0xff; 4], 5),
        binary([0x80, 0, 0, 1], 5),
        binary([0x81, 0, 0, 0], 5),
    ] {
        let m = with_binary_size(tar_member(b"m", b'0', b"hello", b"", 0o644), field);
        let p = a.archive("size.tar", &tar_of(&[m, next.clone()]));
        refused_as_damaged(&a, &p, "bad size field");
        let (found, _) = tzw_archive::list_partial(&p, &NoCancel);
        assert!(found.is_empty(), "{found:?}");
    }
    let m = tar_member(b"m", b'0', b"hello", b"", 0o644);
    let m = with_binary_size(m, binary([0x80, 0, 0, 0], i64::MAX as u64));
    let p = a.archive("max.tar", &tar_of(&[m, next]));
    refused_as_damaged(&a, &p, "member data cut off");
}

/// An unreadable size field is damage even where a pax size exists (GNU
/// tar reports an error there too, 7-Zip stops).
#[test]
fn tar_pax_size_does_not_excuse_a_bad_size_field() {
    let a = Arena::new();
    let mut m = tar_member(b"m", b'0', b"hello", b"", 0o644);
    m[124..136].copy_from_slice(b"zzzzzzzzzzz\0");
    fix_checksum(&mut m);
    let next = tar_member(b"next", b'0', b"second", b"", 0o644);
    let p = a.archive("field.tar", &tar_of(&[pax("size", b"5"), m, next]));
    refused_as_damaged(&a, &p, "numeric field");
}

/// The pax size counts for members of every type, as in GNU tar 1.35 and
/// 7-Zip (both list `m` and `next` here): a hard link may carry the data.
#[test]
fn tar_pax_size_counts_for_members_of_every_type() {
    for (typeflag, name, kind) in [
        (b'1', "m", EntryKind::Hardlink),
        (b'2', "m", EntryKind::Symlink),
        (b'3', "m", EntryKind::Other),
        (b'4', "m", EntryKind::Other),
        (b'5', "m/", EntryKind::Dir),
        (b'6', "m", EntryKind::Other),
    ] {
        let a = Arena::new();
        let m = tar_member(name.as_bytes(), typeflag, &[0u8; 600], b"first", 0o644);
        let bytes = tar_of(&[
            tar_member(b"first", b'0', b"1", b"", 0o644),
            pax("size", b"600"),
            with_size_field(m, 0),
            tar_member(b"next", b'0', b"second", b"", 0o644),
        ]);
        let p = a.archive("types.tar", &bytes);
        let want = [("first", 1), ("m", 0), ("next", 6)];
        assert_eq!(listed(&p), want.map(|(n, s)| (n.to_string(), s)));
        assert_eq!(list(&p).unwrap()[1].kind, kind);
    }
}

/// Global headers padded with NULs are read (as by GNU tar, Python and
/// 7-Zip); one that is damaged is refused, for the bad record may be a size.
#[test]
fn tar_global_header_padding_is_accepted_and_damage_refused() {
    let a = Arena::new();
    let global = |data: &[u8]| {
        let next = tar_member(b"next", b'0', b"second", b"", 0o644);
        tar_of(&[tar_member(b"g", b'g', data, b"", 0o644), next])
    };
    let good: [&[u8]; 3] = [b"", b"14 comment=hi\n\0\0\0\0", b"\0\0\0"];
    for data in good {
        let p = a.archive("good.tar", &global(data));
        assert_eq!(listed(&p), [("next".to_string(), 6)]);
    }
    // What follows a NUL is not read, a size neither (nor in GNU tar, 7-Zip).
    for typeflag in *b"gx" {
        let bytes = tar_of(&[
            tar_member(
                b"h",
                typeflag,
                b"14 comment=hi\n\0\x0010 size=1\n",
                b"",
                0o644,
            ),
            tar_member(b"next", b'0', b"second", b"", 0o644),
        ]);
        let p = a.archive("nul.tar", &bytes);
        assert_eq!(listed(&p), [("next".to_string(), 6)]);
    }
    let bad: [(&[u8], &str); 5] = [
        (b"14 comment=hi\njunk", "bad pax record"),
        (b"99 size=5\n", "bad pax record length"),
        (b"x size=5\n", "bad pax record length"),
        (b"10 size=-\n\0\0", "bad pax size"),
        (b"10 size=5\n\0\0", "size in a pax global header"),
    ];
    for (data, msg) in bad {
        let p = a.archive("bad.tar", &global(data));
        refused_as_damaged(&a, &p, msg);
    }
}

/// Long names and pax headers of more than 1 MiB are refused, though
/// complete and well-formed; exactly 1 MiB is accepted.
#[test]
fn tar_oversized_extension_headers_are_refused() {
    const MAX: usize = 1024 * 1024;
    let a = Arena::new();
    let next = tar_member(b"next", b'0', b"second", b"", 0o644);
    // "1048576 comment=" and the newline.
    let value = vec![b'c'; MAX - 17];
    for global in [false, true] {
        let make = if global { pax_global } else { pax };
        let what = if global {
            "pax global header too long"
        } else {
            "pax header too long"
        };
        let p = a.archive("max.tar", &tar_of(&[make("comment", &value), next.clone()]));
        assert_eq!(listed(&p), [("next".to_string(), 6)]);
        let over = [&value[..], b"c"].concat();
        let p = a.archive("over.tar", &tar_of(&[make("comment", &over), next.clone()]));
        refused_as_damaged(&a, &p, what);
    }
    for (typeflag, what) in [
        (b'L', "long name too long"),
        (b'K', "long link name too long"),
    ] {
        let long = tar_member(b"././@LongLink", typeflag, &vec![b'n'; MAX + 1], b"", 0o644);
        let p = a.archive("over.tar", &tar_of(&[long, next.clone()]));
        refused_as_damaged(&a, &p, what);
    }
}

/// An old GNU sparse member (`S`) as GNU tar 1.35 writes and reads it:
/// `pieces` blocks of zeros with a hole of the same length between them.
/// The map has four entries in the header and 21 in every extension block.
fn gnu_sparse(name: &[u8], pieces: usize, flag: u8) -> Vec<u8> {
    let entry = |field: &mut [u8], i: usize| {
        octal(&mut field[..12], i as u64 * 1024);
        octal(&mut field[12..24], 512);
    };
    let mut m = tar_member(name, b'S', &vec![0u8; pieces * 512], b"", 0o644);
    m[257..265].copy_from_slice(b"ustar  \0");
    for i in 0..pieces.min(4) {
        entry(&mut m[386 + i * 24..], i);
    }
    let ext = pieces.saturating_sub(4).div_ceil(21);
    m[482] = if ext > 0 { flag } else { 0 };
    octal(&mut m[483..495], pieces as u64 * 1024 - 512);
    fix_checksum(&mut m);
    let mut map = vec![0u8; ext * 512];
    for (b, block) in map.chunks_mut(512).enumerate() {
        for i in 0..21.min(pieces - 4 - b * 21) {
            entry(&mut block[i * 24..], 4 + b * 21 + i);
        }
        block[504] = if b + 1 < ext { flag } else { 0 };
    }
    m.splice(512..512, map);
    m
}

/// The extension blocks of a sparse map are not part of the member's size.
/// The data here is zeros: read from one block early it would look like the
/// end of the archive, and the next members would be missing silently.
#[test]
fn tar_members_after_a_gnu_sparse_member_are_listed() {
    let next = tar_member(b"next", b'0', b"second", b"", 0o644);
    // The flag is any byte but 0, as in GNU tar.
    for (pieces, flag) in [
        (3, 1),
        (4, 1),
        (5, 1),
        (25, 1),
        (26, 1),
        (90, 1),
        (47, 0x80),
    ] {
        let sparse = gnu_sparse(b"sparse", pieces, flag);
        // The size in the header, or in a pax header.
        let with_pax = [
            pax("size", (pieces * 512).to_string().as_bytes()),
            with_size_field(sparse.clone(), 0),
        ]
        .concat();
        for sparse in [sparse, with_pax] {
            let a = Arena::new();
            let p = a.archive("sparse.tar", &tar_of(&[sparse, next.clone()]));
            let want = [("sparse".to_string(), 0), ("next".to_string(), 6)];
            assert_eq!(listed(&p), want, "{pieces} pieces");
            assert_eq!(list(&p).unwrap()[0].kind, EntryKind::Other);
            extract(&p, None, &a.dest(), &NoCancel).unwrap();
            assert_eq!(dir_names(&a.dest()), ["next"]);
        }
    }
}

/// Only an `S` member with GNU magic has the flag; elsewhere the byte is
/// something else (in a POSIX header a part of the name prefix).
#[test]
fn tar_sparse_flag_counts_only_in_a_gnu_sparse_header() {
    for (typeflag, magic) in [
        (b'0', b"ustar  \0"),
        (b'0', b"ustar\x0000"),
        (b'S', b"ustar\x0000"),
    ] {
        let a = Arena::new();
        let mut m = tar_member(b"m", typeflag, b"hello", b"", 0o644);
        m[257..265].copy_from_slice(magic);
        m[482] = 1;
        fix_checksum(&mut m);
        let next = tar_member(b"next", b'0', b"second", b"", 0o644);
        let p = a.archive("flag.tar", &tar_of(&[m, next]));
        let names: Vec<String> = listed(&p).into_iter().map(|e| e.0).collect();
        assert_eq!(names, ["m", "next"], "{}", typeflag as char);
    }
}

#[test]
fn tar_cut_off_sparse_map_is_an_error_after_the_member() {
    let a = Arena::new();
    // Three extension blocks.
    let sparse = gnu_sparse(b"sparse", 47, 1);
    // At a block boundary and inside a block; the last block says "more".
    for len in [512, 1024, 1300, 1536] {
        let p = a.archive("cut.tar", &sparse[..len]);
        refused_as_damaged(&a, &p, "sparse map cut off");
        let (found, _) = tzw_archive::list_partial(&p, &NoCancel);
        assert_eq!(names(&found), BTreeSet::from(["sparse".into()]));
    }
}

/// Sparse files in the pax formats 0.0, 0.1 and 1.0 of GNU tar are ordinary
/// members with `GNU.sparse.*` records. Their data is not the content of the
/// file (holes left out, in 1.0 the map in front): like `S` members they are
/// listed under their real name and skipped, never extracted wrongly.
#[test]
fn tar_pax_sparse_members_are_skipped_with_a_reason() {
    let data = [[b'A'; 512], [b'B'; 512]].concat();
    let mut with_map = b"2\n0\n512\n1024\n512\n".to_vec();
    with_map.resize(512, 0);
    with_map.extend_from_slice(&data);
    let v00 = pax_records(&[
        ("GNU.sparse.size", b"1536"),
        ("GNU.sparse.numblocks", b"2"),
        ("GNU.sparse.offset", b"0"),
        ("GNU.sparse.numbytes", b"512"),
        ("GNU.sparse.offset", b"1024"),
        ("GNU.sparse.numbytes", b"512"),
    ]);
    let v01 = pax_records(&[
        ("GNU.sparse.size", b"1536"),
        ("GNU.sparse.numblocks", b"2"),
        ("GNU.sparse.name", b"d/sparse"),
        ("GNU.sparse.map", b"0,512,1024,512"),
    ]);
    // The real name counts even beside a `path`, as in GNU tar.
    let v10 = pax_records(&[
        ("GNU.sparse.major", b"1"),
        ("GNU.sparse.minor", b"0"),
        ("GNU.sparse.name", b"d/sparse"),
        ("GNU.sparse.realsize", b"1536"),
        ("path", b"GNUSparseFile.7/sparse"),
    ]);
    let stored: &[u8] = b"d/GNUSparseFile.7/sparse";
    for (header, name, data) in [
        (v00, &b"d/sparse"[..], &data),
        (v01, stored, &data),
        (v10, stored, &with_map),
    ] {
        let a = Arena::new();
        let bytes = tar_of(&[
            header,
            tar_member(name, b'0', data, b"", 0o644),
            tar_member(b"next", b'0', b"second", b"", 0o644),
        ]);
        let p = a.archive("sparse.tar", &bytes);
        let want = [("d/sparse".to_string(), 0), ("next".to_string(), 6)];
        assert_eq!(listed(&p), want);
        assert_eq!(list(&p).unwrap()[0].kind, EntryKind::Other);
        let opts = ExtractOptions::default();
        let r = extract_with(&p, None, &a.dest(), &opts, &NoCancel, &mut |_| {}).unwrap();
        let reason = "special file not extracted".to_string();
        assert_eq!(r.skipped, [(PathBuf::from("d/sparse"), reason)]);
        assert_eq!(dir_names(&a.dest()), ["next"]);
        assert_eq!(fs::read(a.dest().join("next")).unwrap(), b"second");
    }
    // A second pax header must not hide that the member is sparse.
    let a = Arena::new();
    let bytes = tar_of(&[
        pax("GNU.sparse.major", b"1"),
        pax("path", b"other"),
        tar_member(stored, b'0', &with_map, b"", 0o644),
    ]);
    let p = a.archive("two.tar", &bytes);
    refused_as_damaged(&a, &p, "two pax headers");
}

/// Links, devices, directories and FIFOs have no data: a size in their
/// header means nothing (as in GNU tar), and it may be blank.
#[test]
fn tar_size_field_of_members_without_data_is_not_skipped() {
    for typeflag in b'1'..=b'6' {
        for size in [&b"00000001750\0"[..], &[0; 12], &[b' '; 12]] {
            let a = Arena::new();
            let mut m = tar_member(b"m", typeflag, b"", b"first", 0o644);
            m[124..136].copy_from_slice(size);
            fix_checksum(&mut m);
            let bytes = tar_of(&[
                tar_member(b"first", b'0', b"1", b"", 0o644),
                m,
                tar_member(b"next", b'0', b"second", b"", 0o644),
            ]);
            let p = a.archive("size.tar", &bytes);
            let want = [("first", 1), ("m", 0), ("next", 6)];
            let want = want.map(|(n, s)| (n.to_string(), s));
            assert_eq!(listed(&p), want, "type {}", typeflag as char);
        }
    }
    // A file must say its size, and junk is damage for every type.
    for (typeflag, size) in [(b'0', [0; 12]), (b'0', [b' '; 12]), (b'5', [b'z'; 12])] {
        let a = Arena::new();
        let mut m = tar_member(b"m", typeflag, b"", b"", 0o644);
        m[124..136].copy_from_slice(&size);
        fix_checksum(&mut m);
        let p = a.archive("blank.tar", &tar_of(&[m]));
        refused_as_damaged(&a, &p, "numeric field");
    }
}

/// `cancel` ends a TAR.GZ read through the decompressed stream (long
/// output from little input) and through the compressed file (input that
/// gives no output).
#[test]
fn tar_gz_read_is_cancelled_on_both_sides_of_the_decoder() {
    use std::cell::Cell;
    let gz = |data: &[u8]| {
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    };
    let a = Arena::new();
    // Compressed to less than the 8 KiB read from the file at once.
    let output = gz(&tar_of(&[tar_member(
        b"m",
        b'0',
        &[0u8; 400_000],
        b"",
        0o644,
    )]));
    assert!(output.len() < 8192);
    // No end blocks: empty gzip members up to the end of the file.
    let mut input = gz(&tar_member(b"m", b'0', b"", b"", 0o644));
    for _ in 0..1000 {
        input.extend(gz(b""));
    }
    // Checks after the first member that still say "go on".
    for (bytes, go_on) in [(output, 0), (input, 1)] {
        let p = a.archive("cancel.tar.gz", &bytes);
        let left = Cell::new(None);
        let cancel = || match left.get() {
            None => false,
            Some(0) => true,
            Some(n) => {
                left.set(Some(n - 1));
                false
            }
        };
        let e = (tzw_archive::backend(Format::TarGz).unwrap())
            .read(&p, &cancel, &mut |_, _| {
                left.set(Some(go_on));
                Ok(tzw_archive::Flow::Continue)
            })
            .expect_err("not cancelled");
        assert!(ArchiveError::is_cancelled(&e), "{e}");
    }
}

/// A real member over 8 GiB with its size only in the pax header. The
/// archive is a sparse file (a few KiB on disk), read in full several times.
/// Not in every run: on a file system without holes it would fill 8.6 GB.
/// `cargo test --release -p tzw-archive -- --ignored tar_pax_member`.
#[test]
#[ignore = "needs an 8.6 GB sparse file"]
fn tar_pax_member_over_8_gib_is_read_completely() {
    use std::io::{Seek, SeekFrom};
    const SIZE: u64 = 8_600_000_001;
    let a = Arena::new();
    let p = a.tmp.path().join("big.tar");
    let mut f = File::create(&p).unwrap();
    f.write_all(&pax("size", SIZE.to_string().as_bytes()))
        .unwrap();
    f.write_all(&tar_member(b"big", b'0', b"", b"", 0o644))
        .unwrap();
    // Zeros (a hole) up to the last byte of the data.
    f.seek(SeekFrom::Current(SIZE as i64 - 1)).unwrap();
    f.write_all(b"E").unwrap();
    let pad = SIZE.next_multiple_of(512) - SIZE;
    f.seek(SeekFrom::Current(pad as i64)).unwrap();
    f.write_all(&tar_of(&[tar_member(b"next", b'0', b"second", b"", 0o644)]))
        .unwrap();
    drop(f);

    let want = [("big".to_string(), SIZE), ("next".to_string(), 6)];
    assert_eq!(listed(&p), want);
    // The data is complete, to the last byte.
    let mut got = Vec::new();
    let be = tzw_archive::backend(Format::Tar).unwrap();
    be.read(&p, &NoCancel, &mut |_, data| {
        let (mut buf, mut n, mut last) = (vec![0u8; 1 << 20], 0u64, 0u8);
        loop {
            let k = data.read(&mut buf)?;
            if k == 0 {
                break;
            }
            n += k as u64;
            last = buf[k - 1];
        }
        got.push((n, last));
        Ok(tzw_archive::Flow::Continue)
    })
    .unwrap();
    assert_eq!(got, [(SIZE, b'E'), (6, b'd')]);
    extract(&p, Some(&["next".into()]), &a.dest(), &NoCancel).unwrap();
    assert_eq!(fs::read(a.dest().join("next")).unwrap(), b"second");
}
