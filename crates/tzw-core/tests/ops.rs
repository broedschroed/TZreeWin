// SPDX-License-Identifier: GPL-3.0-or-later

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{symlink, FileTypeExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use tzw_core::ops::{
    rename_seq, run, run_with, validate, Conflict, DestLayout, FsInfo, Loc, OpEnv, OpError, OpKind,
    OpPlan, OpProgress, OpReport, Phase, RENAME_SEQ_FIRST,
};
use tzw_core::tree::{log_dir, CancelToken, DirId, LogOptions, Tree};
use tzw_core::view::FileRef;

/// A fixed, recognisable modification time (2001-09-09).
fn old_time() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000)
}

fn write(path: &Path, data: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

fn set_mtime(path: &Path, t: SystemTime) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(t)
        .unwrap();
}

fn mtime(path: &Path) -> SystemTime {
    fs::symlink_metadata(path).unwrap().modified().unwrap()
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

/// Directory id for a path relative to the tree root ("" = root).
fn dir(tree: &Tree, rel: &str) -> DirId {
    let mut cur = tree.root();
    for part in Path::new(rel).iter() {
        cur = *tree
            .children(cur)
            .iter()
            .find(|c| tree.dir_name(**c) == part)
            .unwrap_or_else(|| panic!("no dir {rel}"));
    }
    cur
}

fn fref(tree: &Tree, rel_dir: &str, name: impl AsRef<OsStr>) -> FileRef {
    let d = dir(tree, rel_dir);
    let idx = tree
        .files(d)
        .iter()
        .position(|f| f.name == name.as_ref())
        .unwrap_or_else(|| panic!("no file {:?}", name.as_ref()));
    FileRef { dir: d, idx }
}

/// Tags the files and returns their refs.
fn tag(tree: &mut Tree, files: &[(&str, &str)]) -> Vec<FileRef> {
    files
        .iter()
        .map(|(d, n)| {
            let r = fref(tree, d, n);
            tree.files_mut(r.dir)[r.idx].set_tagged_on(0, true);
            r
        })
        .collect()
}

fn is_tagged(tree: &Tree, rel_dir: &str, name: impl AsRef<OsStr>) -> bool {
    let d = dir(tree, rel_dir);
    tree.files(d)
        .iter()
        .find(|f| f.name == name.as_ref())
        .unwrap_or_else(|| panic!("no entry {:?}", name.as_ref()))
        .tagged_on(0)
}

fn has_entry(tree: &Tree, rel_dir: &str, name: impl AsRef<OsStr>) -> bool {
    let d = dir(tree, rel_dir);
    tree.files(d).iter().any(|f| f.name == name.as_ref())
}

fn listing(dir: &Path) -> Vec<OsString> {
    let mut v: Vec<OsString> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    v.sort();
    v
}

fn plan(kind: OpKind, items: Vec<FileRef>, dest: &Path, conflict: Conflict) -> OpPlan {
    OpPlan {
        kind,
        items,
        dest: dest.to_path_buf(),
        layout: DestLayout::Flat,
        conflict,
        target_names: Vec::new(),
    }
}

fn go(tree: &mut Tree, p: &OpPlan) -> OpReport {
    run(tree, p, &CancelToken::default(), &mut |_| {})
}

/// `src/` (logged tree) and `dst/` (outside the tree) in a temp dir.
struct Fixture {
    _t: tempfile::TempDir,
    src: PathBuf,
    dst: PathBuf,
}

fn fixture() -> Fixture {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("src");
    let dst = t.path().join("dst");
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&dst).unwrap();
    Fixture { _t: t, src, dst }
}

// --- Copy / Move / Delete -------------------------------------------------

#[test]
fn copy_flat_copies_three_tagged_files_from_two_dirs() {
    let f = fixture();
    write(&f.src.join("x/a.txt"), b"aaa");
    write(&f.src.join("x/b.txt"), b"bb");
    write(&f.src.join("x/untagged.txt"), b"u");
    write(&f.src.join("y/c.txt"), b"c");
    set_mtime(&f.src.join("x/a.txt"), old_time());
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("x", "a.txt"), ("x", "b.txt"), ("y", "c.txt")]);
    let p = plan(OpKind::Copy, items, &f.dst, Conflict::Ask);
    assert!(validate(&tree, &p).is_ok());
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.skipped, r.failed.len()), (3, 0, 0));
    assert!(r.conflicts.is_empty());
    assert_eq!(listing(&f.dst), ["a.txt", "b.txt", "c.txt"]);
    assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"aaa");
    assert_eq!(fs::read(f.dst.join("c.txt")).unwrap(), b"c");
    assert_eq!(mtime(&f.dst.join("a.txt")), old_time(), "mtime preserved");
    // Sources stay, successful files lose their tag.
    assert_eq!(fs::read(f.src.join("x/a.txt")).unwrap(), b"aaa");
    assert!(!is_tagged(&tree, "x", "a.txt"));
    assert!(!is_tagged(&tree, "x", "b.txt"));
    assert!(!is_tagged(&tree, "y", "c.txt"));
}

#[test]
fn copy_creates_a_missing_destination_directory() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"a");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let dest = f.dst.join("new/deeper");
    let p = plan(OpKind::Copy, items, &dest, Conflict::Ask);
    assert!(validate(&tree, &p).is_ok());
    let r = go(&mut tree, &p);
    assert_eq!(r.done, 1);
    assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"a");
}

#[test]
fn keep_relative_keeps_subdirectory_structure() {
    let f = fixture();
    write(&f.src.join("sub/x.txt"), b"x");
    write(&f.src.join("top.txt"), b"t");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("sub", "x.txt"), ("", "top.txt")]);
    let root = tree.root();
    let mut p = plan(OpKind::Copy, items, &f.dst, Conflict::Ask);
    p.layout = DestLayout::KeepRelative(root);
    assert!(validate(&tree, &p).is_ok());
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (2, 0));
    assert_eq!(fs::read(f.dst.join("sub/x.txt")).unwrap(), b"x");
    assert_eq!(fs::read(f.dst.join("top.txt")).unwrap(), b"t");
}

#[test]
fn keep_current_duplicates_the_current_directory_name() {
    let f = fixture();
    write(&f.src.join("cur/sub/x.txt"), b"x");
    write(&f.src.join("cur/y.txt"), b"y");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("cur/sub", "x.txt"), ("cur", "y.txt")]);
    let mut p = plan(OpKind::Copy, items, &f.dst, Conflict::Ask);
    p.layout = DestLayout::KeepCurrent(dir(&tree, "cur"));
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (2, 0));
    assert_eq!(fs::read(f.dst.join("cur/sub/x.txt")).unwrap(), b"x");
    assert_eq!(fs::read(f.dst.join("cur/y.txt")).unwrap(), b"y");
}

#[test]
fn keep_full_duplicates_the_full_path() {
    let f = fixture();
    write(&f.src.join("d/x.txt"), b"x");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("d", "x.txt")]);
    let mut p = plan(OpKind::Copy, items, &f.dst, Conflict::Ask);
    p.layout = DestLayout::KeepFull;
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (1, 0));
    let full = f.src.join("d/x.txt");
    let rel = full.strip_prefix("/").unwrap();
    assert_eq!(fs::read(f.dst.join(rel)).unwrap(), b"x");
}

#[test]
fn keep_relative_rejects_files_outside_the_base() {
    let f = fixture();
    write(&f.src.join("a/x.txt"), b"x");
    write(&f.src.join("b/y.txt"), b"y");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("a", "x.txt"), ("b", "y.txt")]);
    let mut p = plan(OpKind::Copy, items, &f.dst, Conflict::Ask);
    p.layout = DestLayout::KeepRelative(dir(&tree, "a"));
    assert!(matches!(validate(&tree, &p), Err(OpError::OutsideBase(_))));
}

#[test]
fn move_removes_the_source_and_its_tree_entry() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"aaa");
    write(&f.src.join("keep.txt"), b"k");
    set_mtime(&f.src.join("a.txt"), old_time());
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Ask);
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (1, 0));
    assert!(!f.src.join("a.txt").exists());
    assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"aaa");
    assert_eq!(mtime(&f.dst.join("a.txt")), old_time());
    assert!(!has_entry(&tree, "", "a.txt"));
    assert!(has_entry(&tree, "", "keep.txt"));
}

#[test]
fn delete_removes_files_and_failed_ones_keep_their_tag() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"a");
    write(&f.src.join("gone.txt"), b"g");
    write(&f.src.join("z.txt"), b"z");
    write(&f.src.join("keep.txt"), b"k");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt"), ("", "gone.txt"), ("", "z.txt")]);
    fs::remove_file(f.src.join("gone.txt")).unwrap();
    let p = plan(OpKind::Delete, items, Path::new(""), Conflict::Ask);
    assert!(validate(&tree, &p).is_ok());
    let r = go(&mut tree, &p);
    assert_eq!(r.done, 2);
    assert_eq!(r.failed.len(), 1);
    assert_eq!(r.failed[0].0, f.src.join("gone.txt"));
    assert_eq!(listing(&f.src), ["keep.txt"]);
    assert!(!has_entry(&tree, "", "a.txt"));
    assert!(!has_entry(&tree, "", "z.txt"));
    assert!(is_tagged(&tree, "", "gone.txt"));
    assert!(!is_tagged(&tree, "", "keep.txt"));
}

// --- Review Focus 3: destination inside source --------------------------

#[test]
fn dest_inside_source_is_rejected_and_nothing_changes() {
    let f = fixture();
    write(&f.src.join("a/x.txt"), b"x");
    write(&f.src.join("a/sub/y.txt"), b"y");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("a", "x.txt"), ("a/sub", "y.txt")]);
    let before = listing(&f.src.join("a"));
    let mut p = plan(OpKind::Move, items, &f.src.join("a/b"), Conflict::Overwrite);
    p.layout = DestLayout::KeepRelative(dir(&tree, "a"));
    assert!(matches!(
        validate(&tree, &p),
        Err(OpError::DestInsideSource)
    ));
    // run validates too and refuses to do anything.
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.skipped), (0, 0));
    assert_eq!(r.failed.len(), 1);
    assert_eq!(listing(&f.src.join("a")), before);
    assert!(!f.src.join("a/b").exists());
    assert!(f.src.join("a/sub/y.txt").exists());
    assert!(is_tagged(&tree, "a", "x.txt"));
    assert!(is_tagged(&tree, "a/sub", "y.txt"));
}

#[test]
fn dest_equal_to_the_base_is_rejected() {
    let f = fixture();
    write(&f.src.join("a/x.txt"), b"x");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("a", "x.txt")]);
    let mut p = plan(OpKind::Copy, items, &f.src.join("a"), Conflict::Overwrite);
    p.layout = DestLayout::KeepRelative(dir(&tree, "a"));
    assert!(matches!(
        validate(&tree, &p),
        Err(OpError::DestInsideSource)
    ));
}

#[test]
fn flat_copy_into_a_subdirectory_of_the_source_dir_is_allowed() {
    let f = fixture();
    write(&f.src.join("a/x.txt"), b"x");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("a", "x.txt")]);
    let p = plan(OpKind::Copy, items, &f.src.join("a/backup"), Conflict::Ask);
    assert!(validate(&tree, &p).is_ok());
    let r = go(&mut tree, &p);
    assert_eq!(r.done, 1);
    assert_eq!(fs::read(f.src.join("a/backup/x.txt")).unwrap(), b"x");
}

#[test]
fn dest_that_is_a_file_is_rejected() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"a");
    write(&f.dst.join("file"), b"f");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = plan(
        OpKind::Copy,
        items,
        &f.dst.join("file"),
        Conflict::Overwrite,
    );
    assert!(matches!(validate(&tree, &p), Err(OpError::DestNotDir)));
    let r = go(&mut tree, &p);
    assert_eq!(r.done, 0);
    assert_eq!(fs::read(f.dst.join("file")).unwrap(), b"f");
}

#[test]
fn stale_file_refs_are_rejected() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"a");
    let tree = logged(&f.src);
    let bad = FileRef {
        dir: tree.root(),
        idx: 7,
    };
    let p = plan(OpKind::Delete, vec![bad], Path::new(""), Conflict::Ask);
    assert!(matches!(validate(&tree, &p), Err(OpError::BadItem(_))));
}

// --- Review Focus 4: move across filesystems ----------------------------

fn exdev_rename(_: &Loc, _: &Loc) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(18)) // EXDEV
}

fn failing_copy(_: &fs::File, mut to: &fs::File, _: &CancelToken) -> io::Result<u64> {
    io::Write::write_all(&mut to, b"par")?;
    Err(io::Error::other("simulated disk full"))
}

fn short_copy(_: &fs::File, mut to: &fs::File, _: &CancelToken) -> io::Result<u64> {
    io::Write::write_all(&mut to, b"s")?;
    Ok(1)
}

#[test]
fn move_across_filesystems_falls_back_to_copy_and_delete() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"payload");
    set_mtime(&f.src.join("a.txt"), old_time());
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Ask);
    let env = OpEnv {
        rename: exdev_rename,
        hard_link: exdev_rename,
        rename_noreplace: exdev_rename,
        ..OpEnv::default()
    };
    let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
    assert_eq!((r.done, r.failed.len()), (1, 0));
    assert!(!f.src.join("a.txt").exists());
    assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"payload");
    assert_eq!(mtime(&f.dst.join("a.txt")), old_time());
    assert!(!has_entry(&tree, "", "a.txt"));
}

#[test]
fn move_across_filesystems_keeps_the_source_when_the_copy_fails() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"payload");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Ask);
    let env = OpEnv {
        rename: exdev_rename,
        hard_link: exdev_rename,
        rename_noreplace: exdev_rename,
        copy_file: failing_copy,
        ..OpEnv::default()
    };
    let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
    assert_eq!((r.done, r.failed.len()), (0, 1));
    assert_eq!(r.failed[0].0, f.src.join("a.txt"));
    assert_eq!(fs::read(f.src.join("a.txt")).unwrap(), b"payload");
    assert!(listing(&f.dst).is_empty(), "partial copy removed");
    assert!(is_tagged(&tree, "", "a.txt"));
}

#[test]
fn move_across_filesystems_keeps_the_source_on_a_short_copy() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"payload");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Ask);
    let env = OpEnv {
        rename: exdev_rename,
        hard_link: exdev_rename,
        rename_noreplace: exdev_rename,
        copy_file: short_copy,
        ..OpEnv::default()
    };
    let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
    assert_eq!((r.done, r.failed.len()), (0, 1));
    assert_eq!(fs::read(f.src.join("a.txt")).unwrap(), b"payload");
    assert!(listing(&f.dst).is_empty());
    assert!(is_tagged(&tree, "", "a.txt"));
}

// --- Flush before the source is removed ---------------------------------

/// A fake view of the destination file systems: which device and type a
/// directory has, and a log of the flushes. A directory component named
/// `fuse` makes a FUSE file system, `dst2` device 2, `same` the real
/// device (the source's file system); everything else is device 1.
#[derive(Default)]
struct FakeFs {
    /// Directory whose entry count each flush records.
    watch: PathBuf,
    log: Vec<String>,
    /// syncfs fails for directories with a component of this name.
    fail_sync: Option<&'static str>,
    /// fsync of a file fails.
    fail_file_fsync: bool,
    /// fsync of a directory fails with this errno.
    dir_fsync_errno: Option<i32>,
}

thread_local! {
    static FAKE: RefCell<FakeFs> = RefCell::new(FakeFs::default());
}

fn fake(watch: &Path, set: impl FnOnce(&mut FakeFs)) {
    FAKE.with(|f| {
        let mut f = f.borrow_mut();
        *f = FakeFs {
            watch: watch.to_path_buf(),
            ..FakeFs::default()
        };
        set(&mut f);
    });
}

fn fake_log() -> Vec<String> {
    FAKE.with(|f| f.borrow().log.clone())
}

fn fd_path(f: &fs::File) -> PathBuf {
    use std::os::fd::AsRawFd;
    #[cfg(target_os = "linux")]
    {
        fs::read_link(format!("/proc/self/fd/{}", f.as_raw_fd())).unwrap()
    }
    #[cfg(target_os = "macos")]
    {
        let mut buf = [0u8; libc::PATH_MAX as usize];
        // SAFETY: buf is PATH_MAX bytes; F_GETPATH fills a NUL-terminated path.
        let r = unsafe { libc::fcntl(f.as_raw_fd(), libc::F_GETPATH, buf.as_mut_ptr()) };
        assert!(r == 0, "F_GETPATH failed: {}", io::Error::last_os_error());
        let nul = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        PathBuf::from(std::ffi::OsString::from(
            String::from_utf8_lossy(&buf[..nul]).into_owned(),
        ))
    }
}

fn has_part(p: &Path, part: &str) -> bool {
    p.iter().any(|c| c == part)
}

fn fake_fs_info(f: &fs::File) -> io::Result<FsInfo> {
    use std::os::unix::fs::MetadataExt;
    let p = fd_path(f);
    let dev = if has_part(&p, "same") {
        f.metadata()?.dev()
    } else if has_part(&p, "dst2") {
        2
    } else {
        1
    };
    Ok(FsInfo {
        dev,
        fuse: has_part(&p, "fuse"),
    })
}

/// Logs `<what> <name> <entries of the watched directory>`.
fn fake_note(what: &str, p: &Path) {
    FAKE.with(|f| {
        let mut f = f.borrow_mut();
        let n = listing(&f.watch).len();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        f.log.push(format!("{what} {name} {n}"));
    });
}

fn fake_syncfs(f: &fs::File) -> io::Result<()> {
    let p = fd_path(f);
    fake_note("syncfs", &p);
    match FAKE.with(|f| f.borrow().fail_sync) {
        Some(part) if has_part(&p, part) => Err(io::Error::from_raw_os_error(5)),
        _ => Ok(()),
    }
}

fn fake_fsync(f: &fs::File) -> io::Result<()> {
    let p = fd_path(f);
    let is_dir = f.metadata()?.is_dir();
    fake_note(if is_dir { "fsync-dir" } else { "fsync" }, &p);
    let (fail_file, dir_errno) = FAKE.with(|f| {
        let f = f.borrow();
        (f.fail_file_fsync, f.dir_fsync_errno)
    });
    match dir_errno {
        Some(errno) if is_dir => Err(io::Error::from_raw_os_error(errno)),
        _ if fail_file && !is_dir => Err(io::Error::from_raw_os_error(5)),
        _ => Ok(()),
    }
}

/// Every Move copies; the file systems are the fake ones.
fn fake_env() -> OpEnv {
    OpEnv {
        rename: exdev_rename,
        hard_link: exdev_rename,
        rename_noreplace: exdev_rename,
        fs_info: fake_fs_info,
        syncfs: fake_syncfs,
        fsync: fake_fsync,
        ..OpEnv::default()
    }
}

/// The progress events as `start|done|kept|flush <name>`.
fn event(p: &OpProgress) -> String {
    let name = p.path.file_name().unwrap().to_string_lossy();
    let what = match p.phase {
        Phase::Start => "start",
        Phase::End { untag: true } => "done",
        Phase::End { untag: false } => "kept",
        Phase::Flushing => "flush",
    };
    format!("{what} {name}")
}

/// Moves the tagged `files` of `f.src` into `dest` with `env`.
fn move_files(
    f: &Fixture,
    files: &[&str],
    dest: &Path,
    conflict: Conflict,
    env: &OpEnv,
) -> (Tree, OpReport, Vec<String>) {
    let mut tree = logged(&f.src);
    let named: Vec<(&str, &str)> = files.iter().map(|n| ("", *n)).collect();
    let items = tag(&mut tree, &named);
    let p = plan(OpKind::Move, items, dest, conflict);
    let mut seen = Vec::new();
    let r = run_with(
        &mut tree,
        &p,
        &CancelToken::default(),
        &mut |pr| seen.push(event(&pr)),
        env,
    );
    (tree, r, seen)
}

fn abc(f: &Fixture) {
    for n in ["a.txt", "b.txt", "c.txt"] {
        write(&f.src.join(n), n.as_bytes());
    }
}

#[test]
fn move_across_filesystems_flushes_once_before_removing_the_sources() {
    let f = fixture();
    abc(&f);
    fake(&f.src, |_| {});
    let (tree, r, seen) = move_files(
        &f,
        &["a.txt", "b.txt", "c.txt"],
        &f.dst,
        Conflict::Ask,
        &fake_env(),
    );
    assert_eq!((r.done, r.failed.len()), (3, 0));
    // One flush of the destination file system, all sources still there.
    assert_eq!(fake_log(), ["syncfs dst 3"]);
    assert!(listing(&f.src).is_empty());
    assert_eq!(listing(&f.dst), ["a.txt", "b.txt", "c.txt"]);
    assert!(!has_entry(&tree, "", "b.txt"));
    // Every file gets one Start and, after the flush, one End.
    let want = [
        "start a.txt",
        "start b.txt",
        "start c.txt",
        "flush dst",
        "done a.txt",
        "done b.txt",
        "done c.txt",
    ];
    assert_eq!(seen, want);
}

#[test]
fn hard_links_moved_in_one_batch_are_all_removed_after_the_flush() {
    // Two names of one inode wait together; removing the first changes
    // the link count (and ctime) of the second, which must not count as
    // "changed after it was copied".
    let f = fixture();
    write(&f.src.join("a.txt"), b"shared");
    fs::hard_link(f.src.join("a.txt"), f.src.join("b.txt")).unwrap();
    write(&f.src.join("c.txt"), b"c.txt");
    fake(&f.src, |_| {});
    let (tree, r, _seen) = move_files(
        &f,
        &["a.txt", "b.txt", "c.txt"],
        &f.dst,
        Conflict::Ask,
        &fake_env(),
    );
    assert_eq!((r.done, r.failed.len()), (3, 0), "{:?}", r.failed);
    assert_eq!(fake_log(), ["syncfs dst 3"]);
    assert!(listing(&f.src).is_empty());
    assert_eq!(listing(&f.dst), ["a.txt", "b.txt", "c.txt"]);
    assert_eq!(fs::read(f.dst.join("b.txt")).unwrap(), b"shared");
    assert!(!has_entry(&tree, "", "a.txt") && !has_entry(&tree, "", "b.txt"));
}

#[test]
fn a_failed_flush_keeps_every_waiting_source_and_removes_new_copies() {
    let f = fixture();
    abc(&f);
    fake(&f.src, |s| s.fail_sync = Some("dst"));
    let (tree, r, seen) = move_files(
        &f,
        &["a.txt", "b.txt", "c.txt"],
        &f.dst,
        Conflict::Ask,
        &fake_env(),
    );
    assert_eq!((r.done, r.failed.len()), (0, 3));
    for (i, n) in ["a.txt", "b.txt", "c.txt"].iter().enumerate() {
        assert_eq!(r.failed[i].0, f.src.join(n));
        let why = r.failed[i].1.to_string();
        assert!(why.contains("source kept"), "{why}");
        assert!(why.contains("disk") && why.contains("removed"), "{why}");
        assert_eq!(fs::read(f.src.join(n)).unwrap(), n.as_bytes());
        assert!(is_tagged(&tree, "", n));
    }
    assert!(listing(&f.dst).is_empty(), "unconfirmed copies removed");
    assert_eq!(
        &seen[3..],
        ["flush dst", "kept a.txt", "kept b.txt", "kept c.txt"]
    );
}

#[test]
fn a_failed_flush_over_a_replaced_file_keeps_the_copy_and_says_so() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"payload");
    write(&f.dst.join("a.txt"), b"old");
    fake(&f.src, |s| s.fail_sync = Some("dst"));
    let (tree, r, _) = move_files(&f, &["a.txt"], &f.dst, Conflict::Overwrite, &fake_env());
    assert_eq!((r.done, r.failed.len()), (0, 1));
    let why = r.failed[0].1.to_string();
    assert!(
        why.contains("source kept") && why.contains("incomplete"),
        "{why}"
    );
    assert_eq!(fs::read(f.src.join("a.txt")).unwrap(), b"payload");
    assert_eq!(listing(&f.dst), ["a.txt"]);
    assert!(is_tagged(&tree, "", "a.txt"));
}

#[test]
fn the_flush_comes_when_the_batch_is_full() {
    for limits in [(2, u64::MAX), (usize::MAX, 10)] {
        let f = fixture();
        abc(&f);
        fake(&f.src, |_| {});
        let env = OpEnv {
            flush_after: limits,
            ..fake_env()
        };
        let (_, r, seen) = move_files(
            &f,
            &["a.txt", "b.txt", "c.txt"],
            &f.dst,
            Conflict::Ask,
            &env,
        );
        assert_eq!(r.done, 3, "{limits:?}");
        // 5 + 5 bytes reach the byte limit after b like 2 files do.
        assert_eq!(fake_log(), ["syncfs dst 3", "syncfs dst 1"], "{limits:?}");
        let want = [
            "start a.txt",
            "start b.txt",
            "flush dst",
            "done a.txt",
            "done b.txt",
            "start c.txt",
            "flush dst",
            "done c.txt",
        ];
        assert_eq!(seen, want, "{limits:?}");
    }
}

#[test]
fn each_destination_file_system_is_flushed_once_and_fails_alone() {
    let f = fixture();
    for d in ["one", "dst2"] {
        write(&f.src.join(d).join("x.txt"), b"x");
        write(&f.src.join(d).join("y.txt"), b"y");
    }
    fake(&f.src, |s| s.fail_sync = Some("dst2"));
    let mut tree = logged(&f.src);
    let items = tag(
        &mut tree,
        &[
            ("one", "x.txt"),
            ("dst2", "x.txt"),
            ("one", "y.txt"),
            ("dst2", "y.txt"),
        ],
    );
    let p = OpPlan {
        layout: DestLayout::KeepRelative(dir(&tree, "")),
        ..plan(OpKind::Move, items, &f.dst, Conflict::Ask)
    };
    let r = run_with(
        &mut tree,
        &p,
        &CancelToken::default(),
        &mut |_| {},
        &fake_env(),
    );
    assert_eq!((r.done, r.failed.len()), (2, 2));
    let log = fake_log();
    assert_eq!(log.len(), 2, "{log:?}");
    assert!(log.iter().any(|l| l.starts_with("syncfs one ")), "{log:?}");
    assert!(log.iter().any(|l| l.starts_with("syncfs dst2 ")), "{log:?}");
    assert!(listing(&f.src.join("one")).is_empty());
    assert_eq!(listing(&f.src.join("dst2")), ["x.txt", "y.txt"]);
    assert!(listing(&f.dst.join("dst2")).is_empty());
}

#[test]
fn a_waiting_source_that_changed_is_kept() {
    let f = fixture();
    abc(&f);
    fake(&f.src, |_| {});
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt"), ("", "b.txt"), ("", "c.txt")]);
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Ask);
    let r = run_with(
        &mut tree,
        &p,
        &CancelToken::default(),
        &mut |pr| {
            if pr.phase == Phase::Start && pr.path.ends_with("c.txt") {
                // a.txt rewritten in place, b.txt replaced by a new file of
                // the same size and time.
                let mtime = mtime(&f.src.join("b.txt"));
                fs::OpenOptions::new()
                    .append(true)
                    .open(f.src.join("a.txt"))
                    .and_then(|mut h| io::Write::write_all(&mut h, b"more"))
                    .unwrap();
                fs::remove_file(f.src.join("b.txt")).unwrap();
                write(&f.src.join("b.txt"), b"new!!");
                set_mtime(&f.src.join("b.txt"), mtime);
            }
        },
        &fake_env(),
    );
    assert_eq!((r.done, r.failed.len()), (1, 2));
    for (i, n) in ["a.txt", "b.txt"].iter().enumerate() {
        assert_eq!(r.failed[i].0, f.src.join(n));
        let why = r.failed[i].1.to_string();
        assert!(why.contains("changed after it was copied"), "{why}");
        assert!(is_tagged(&tree, "", n));
    }
    assert_eq!(fs::read(f.src.join("a.txt")).unwrap(), b"a.txtmore");
    assert_eq!(fs::read(f.src.join("b.txt")).unwrap(), b"new!!");
    // The copies stay.
    assert_eq!(listing(&f.dst), ["a.txt", "b.txt", "c.txt"]);
    assert_eq!(listing(&f.src), ["a.txt", "b.txt"]);
}

#[test]
fn a_fuse_destination_is_flushed_file_by_file_with_fsync() {
    let f = fixture();
    abc(&f);
    let fuse = f.dst.join("fuse");
    fs::create_dir(&fuse).unwrap();
    // Some FUSE file systems refuse fsync on directories.
    fake(&f.src, |s| s.dir_fsync_errno = Some(libc_einval()));
    let (_, r, seen) = move_files(&f, &["a.txt", "b.txt"], &fuse, Conflict::Ask, &fake_env());
    assert_eq!((r.done, r.failed.len()), (2, 0));
    let want = [
        "fsync a.txt 3",
        "fsync-dir fuse 3",
        "fsync b.txt 2",
        "fsync-dir fuse 2",
    ];
    assert_eq!(fake_log(), want);
    // Each flush is shown ("Writing to disk"): a slow stick does not look
    // frozen.
    assert_eq!(
        seen,
        [
            "start a.txt",
            "flush fuse",
            "done a.txt",
            "start b.txt",
            "flush fuse",
            "done b.txt"
        ]
    );
}

#[test]
fn a_failed_fsync_on_fuse_keeps_the_source() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"payload");
    let fuse = f.dst.join("fuse");
    fs::create_dir(&fuse).unwrap();
    fake(&f.src, |s| s.fail_file_fsync = true);
    let (tree, r, _) = move_files(&f, &["a.txt"], &fuse, Conflict::Ask, &fake_env());
    assert_eq!((r.done, r.failed.len()), (0, 1));
    assert!(r.failed[0].1.to_string().contains("source kept"));
    assert_eq!(fs::read(f.src.join("a.txt")).unwrap(), b"payload");
    assert!(listing(&fuse).is_empty());
    assert!(is_tagged(&tree, "", "a.txt"));
}

#[test]
fn a_copying_move_on_one_file_system_removes_each_source_at_once() {
    // vfat: no renameat2 flags, no hard links; every source goes right
    // after its copy is on the disk, so the move needs no extra space.
    let f = fixture();
    abc(&f);
    let same = f.dst.join("same");
    fs::create_dir(&same).unwrap();
    fake(&f.src, |_| {});
    let (_, r, _) = move_files(
        &f,
        &["a.txt", "b.txt", "c.txt"],
        &same,
        Conflict::Ask,
        &fake_env(),
    );
    assert_eq!(r.done, 3);
    let want = [
        "fsync a.txt 3",
        "fsync-dir same 3",
        "fsync b.txt 2",
        "fsync-dir same 2",
        "fsync c.txt 1",
        "fsync-dir same 1",
    ];
    assert_eq!(fake_log(), want);
}

#[test]
fn without_directory_fsync_the_file_system_is_synced() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"payload");
    let same = f.dst.join("same");
    fs::create_dir(&same).unwrap();
    fake(&f.src, |s| s.dir_fsync_errno = Some(libc_einval()));
    let (_, r, _) = move_files(&f, &["a.txt"], &same, Conflict::Ask, &fake_env());
    assert_eq!(r.done, 1);
    let want = ["fsync a.txt 1", "fsync-dir same 1", "syncfs same 1"];
    assert_eq!(fake_log(), want);
}

fn libc_einval() -> i32 {
    22
}

#[test]
fn a_cancelled_cross_device_move_still_finishes_the_copied_files() {
    let f = fixture();
    abc(&f);
    fake(&f.src, |_| {});
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt"), ("", "b.txt"), ("", "c.txt")]);
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Ask);
    let cancel = CancelToken::default();
    let r = run_with(
        &mut tree,
        &p,
        &cancel,
        &mut |pr| {
            if pr.phase == Phase::Start && pr.done == 1 {
                cancel.cancel();
            }
        },
        &fake_env(),
    );
    assert_eq!(r.done, 1);
    assert_eq!(fake_log(), ["syncfs dst 3"]);
    assert_eq!(listing(&f.dst), ["a.txt"]);
    assert_eq!(listing(&f.src), ["b.txt", "c.txt"]);
    assert!(!has_entry(&tree, "", "a.txt"));
    assert!(is_tagged(&tree, "", "b.txt"));
}

#[test]
fn copy_and_same_filesystem_move_do_not_flush() {
    for kind in [OpKind::Copy, OpKind::Move] {
        let f = fixture();
        write(&f.src.join("a.txt"), b"payload");
        let mut tree = logged(&f.src);
        let items = tag(&mut tree, &[("", "a.txt")]);
        let p = plan(kind, items, &f.dst, Conflict::Ask);
        fake(&f.src, |_| {});
        let env = OpEnv {
            fs_info: fake_fs_info,
            syncfs: fake_syncfs,
            fsync: fake_fsync,
            ..OpEnv::default()
        };
        let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
        assert_eq!(r.done, 1, "{kind:?}");
        assert!(fake_log().is_empty(), "{kind:?}");
    }
}

#[test]
fn failed_overwrite_keeps_the_existing_destination() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"new content");
    write(&f.dst.join("a.txt"), b"old");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = plan(OpKind::Copy, items, &f.dst, Conflict::Overwrite);
    let env = OpEnv {
        copy_file: failing_copy,
        ..OpEnv::default()
    };
    let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
    assert_eq!(r.failed.len(), 1);
    assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"old");
    assert_eq!(listing(&f.dst), ["a.txt"], "no temp file left behind");
}

// --- Review Focus 5: conflicts, vanished sources, cancel -----------------

#[test]
fn rename_seq_inserts_the_number_before_the_extension() {
    assert_eq!(RENAME_SEQ_FIRST, 2);
    assert_eq!(rename_seq(OsStr::new("a.txt"), 2), OsStr::new("a(2).txt"));
    assert_eq!(
        rename_seq(OsStr::new("a.tar.gz"), 3),
        OsStr::new("a.tar(3).gz")
    );
    assert_eq!(rename_seq(OsStr::new("README"), 2), OsStr::new("README(2)"));
    assert_eq!(
        rename_seq(OsStr::new(".bashrc"), 2),
        OsStr::new(".bashrc(2)")
    );
    assert_eq!(
        rename_seq(OsStr::from_bytes(b"\xff.x"), 2),
        OsStr::from_bytes(b"\xff(2).x")
    );
}

fn same_name_fixture() -> (Fixture, Tree, Vec<FileRef>) {
    let f = fixture();
    write(&f.src.join("x/a.txt"), b"from x");
    write(&f.src.join("y/a.txt"), b"from y");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("x", "a.txt"), ("y", "a.txt")]);
    (f, tree, items)
}

#[test]
fn same_names_into_a_flat_dest_with_rename_get_sequence_numbers() {
    let (f, mut tree, items) = same_name_fixture();
    let p = plan(OpKind::Copy, items, &f.dst, Conflict::Rename);
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.skipped, r.failed.len()), (2, 0, 0));
    assert_eq!(listing(&f.dst), ["a(2).txt", "a.txt"]);
    assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"from x");
    assert_eq!(fs::read(f.dst.join("a(2).txt")).unwrap(), b"from y");
}

#[test]
fn same_names_into_a_flat_dest_with_skip_skip_the_second() {
    let (f, mut tree, items) = same_name_fixture();
    let p = plan(OpKind::Copy, items, &f.dst, Conflict::Skip);
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.skipped, r.failed.len()), (1, 1, 0));
    assert_eq!(listing(&f.dst), ["a.txt"]);
    assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"from x");
    assert!(!is_tagged(&tree, "x", "a.txt"));
    assert!(
        is_tagged(&tree, "y", "a.txt"),
        "skipped files keep their tag"
    );
}

#[test]
fn ask_reports_conflicts_and_changes_nothing_for_them() {
    let (f, mut tree, items) = same_name_fixture();
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Ask);
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.skipped, r.failed.len()), (1, 0, 0));
    assert_eq!(
        r.conflicts,
        vec![(f.src.join("y/a.txt"), f.dst.join("a.txt"))]
    );
    assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"from x");
    assert_eq!(fs::read(f.src.join("y/a.txt")).unwrap(), b"from y");
    assert!(is_tagged(&tree, "y", "a.txt"));
}

#[test]
fn overwrite_replaces_the_destination() {
    for kind in [OpKind::Copy, OpKind::Move] {
        let f = fixture();
        write(&f.src.join("a.txt"), b"new");
        write(&f.dst.join("a.txt"), b"old file");
        let mut tree = logged(&f.src);
        let items = tag(&mut tree, &[("", "a.txt")]);
        let r = go(&mut tree, &plan(kind, items, &f.dst, Conflict::Overwrite));
        assert_eq!((r.done, r.failed.len()), (1, 0), "{kind:?}");
        assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"new");
        assert_eq!(listing(&f.dst), ["a.txt"]);
    }
}

#[test]
fn newer_replaces_only_older_destination_files() {
    let f = fixture();
    write(&f.src.join("new.txt"), b"src new");
    write(&f.src.join("old.txt"), b"src old");
    write(&f.src.join("same.txt"), b"src same");
    write(&f.dst.join("new.txt"), b"dst");
    write(&f.dst.join("old.txt"), b"dst");
    write(&f.dst.join("same.txt"), b"dst");
    let t0 = old_time();
    let t1 = t0 + Duration::from_secs(100);
    set_mtime(&f.src.join("new.txt"), t1);
    set_mtime(&f.dst.join("new.txt"), t0);
    set_mtime(&f.src.join("old.txt"), t0);
    set_mtime(&f.dst.join("old.txt"), t1);
    set_mtime(&f.src.join("same.txt"), t0);
    set_mtime(&f.dst.join("same.txt"), t0);
    let mut tree = logged(&f.src);
    let items = tag(
        &mut tree,
        &[("", "new.txt"), ("", "old.txt"), ("", "same.txt")],
    );
    let p = plan(OpKind::Copy, items, &f.dst, Conflict::Newer);
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.skipped), (1, 2));
    assert_eq!(fs::read(f.dst.join("new.txt")).unwrap(), b"src new");
    assert_eq!(fs::read(f.dst.join("old.txt")).unwrap(), b"dst");
    assert_eq!(fs::read(f.dst.join("same.txt")).unwrap(), b"dst");
}

#[test]
fn diff_replaces_files_with_different_size_or_time() {
    let f = fixture();
    write(&f.src.join("equal.txt"), b"abc");
    write(&f.src.join("size.txt"), b"abcd");
    write(&f.src.join("time.txt"), b"abc");
    write(&f.dst.join("equal.txt"), b"xyz");
    write(&f.dst.join("size.txt"), b"xyz");
    write(&f.dst.join("time.txt"), b"xyz");
    for n in ["equal.txt", "size.txt"] {
        set_mtime(&f.src.join(n), old_time());
        set_mtime(&f.dst.join(n), old_time());
    }
    set_mtime(&f.src.join("time.txt"), old_time());
    let mut tree = logged(&f.src);
    let items = tag(
        &mut tree,
        &[("", "equal.txt"), ("", "size.txt"), ("", "time.txt")],
    );
    let p = plan(OpKind::Copy, items, &f.dst, Conflict::Diff);
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.skipped), (2, 1));
    assert_eq!(fs::read(f.dst.join("equal.txt")).unwrap(), b"xyz");
    assert_eq!(fs::read(f.dst.join("size.txt")).unwrap(), b"abcd");
    assert_eq!(fs::read(f.dst.join("time.txt")).unwrap(), b"abc");
}

#[test]
fn a_vanished_source_is_reported_and_the_operation_continues() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"a");
    write(&f.src.join("b.txt"), b"b");
    write(&f.src.join("c.txt"), b"c");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt"), ("", "b.txt"), ("", "c.txt")]);
    fs::remove_file(f.src.join("b.txt")).unwrap();
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Ask);
    let r = go(&mut tree, &p);
    assert_eq!(r.done, 2);
    assert_eq!(r.failed.len(), 1);
    assert_eq!(r.failed[0].0, f.src.join("b.txt"));
    assert_eq!(listing(&f.dst), ["a.txt", "c.txt"]);
    assert!(is_tagged(&tree, "", "b.txt"));
}

#[test]
fn cancel_mid_run_leaves_a_consistent_state() {
    let f = fixture();
    for n in ["a.txt", "b.txt", "c.txt"] {
        write(&f.src.join(n), n.as_bytes());
    }
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt"), ("", "b.txt"), ("", "c.txt")]);
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Ask);
    let cancel = CancelToken::default();
    let mut seen = Vec::new();
    let r = run(&mut tree, &p, &cancel, &mut |pr| {
        if pr.phase == Phase::Start {
            return;
        }
        seen.push((pr.done, pr.total));
        if pr.done == 1 {
            cancel.cancel();
        }
    });
    assert_eq!(seen, [(1, 3)]);
    assert_eq!(r.done, 1);
    assert_eq!(listing(&f.dst), ["a.txt"]);
    assert_eq!(listing(&f.src), ["b.txt", "c.txt"]);
    assert!(!has_entry(&tree, "", "a.txt"));
    assert!(is_tagged(&tree, "", "b.txt"));
    assert!(is_tagged(&tree, "", "c.txt"));
}

#[test]
fn every_file_gets_one_start_and_one_end() {
    for kind in [OpKind::Copy, OpKind::Move, OpKind::Delete] {
        let f = fixture();
        for n in ["done", "gone", "kept"] {
            write(&f.src.join(n), b"x");
        }
        write(&f.dst.join("kept"), b"old");
        let mut tree = logged(&f.src);
        let items = tag(&mut tree, &[("", "done"), ("", "gone"), ("", "kept")]);
        fs::remove_file(f.src.join("gone")).unwrap();
        let p = plan(kind, items, &f.dst, Conflict::Skip);
        let mut seen = Vec::new();
        run(&mut tree, &p, &CancelToken::default(), &mut |pr| {
            let name = pr.path.file_name().unwrap().to_owned();
            seen.push((name, pr.done, pr.phase));
        });
        // Delete knows no existing destination.
        let kept = kind == OpKind::Delete;
        let want = [
            ("done", 0, Phase::Start),
            ("done", 1, Phase::End { untag: true }),
            ("gone", 1, Phase::Start),
            ("gone", 2, Phase::End { untag: false }),
            ("kept", 2, Phase::Start),
            ("kept", 3, Phase::End { untag: kept }),
        ]
        .map(|(n, d, p)| (OsString::from(n), d, p));
        assert_eq!(seen, want, "{kind:?}");
    }
}

// --- Same file, special names, tree updates -----------------------------

#[test]
fn copy_onto_itself_never_truncates_the_file() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"precious");
    for conflict in [Conflict::Overwrite, Conflict::Newer, Conflict::Diff] {
        let mut tree = logged(&f.src);
        let items = tag(&mut tree, &[("", "a.txt")]);
        let p = plan(OpKind::Copy, items, &f.src, conflict);
        let r = go(&mut tree, &p);
        assert_eq!(r.done, 0);
        assert_eq!(r.failed.len(), 1, "{conflict:?}");
        assert_eq!(fs::read(f.src.join("a.txt")).unwrap(), b"precious");
        assert_eq!(listing(&f.src), ["a.txt"]);
        assert!(is_tagged(&tree, "", "a.txt"));
    }
}

#[test]
fn move_onto_itself_through_a_symlinked_dest_is_detected() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"precious");
    symlink(&f.src, f.dst.join("alias")).unwrap();
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = plan(
        OpKind::Move,
        items,
        &f.dst.join("alias"),
        Conflict::Overwrite,
    );
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (0, 1));
    assert_eq!(fs::read(f.src.join("a.txt")).unwrap(), b"precious");
}

#[test]
fn copy_onto_itself_with_rename_makes_a_numbered_copy() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"precious");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = plan(OpKind::Copy, items, &f.src, Conflict::Rename);
    let r = go(&mut tree, &p);
    assert_eq!(r.done, 1);
    assert_eq!(listing(&f.src), ["a(2).txt", "a.txt"]);
    assert_eq!(fs::read(f.src.join("a(2).txt")).unwrap(), b"precious");
    // The destination dir is logged: the copy appears in the tree.
    assert!(has_entry(&tree, "", "a(2).txt"));
    assert!(!is_tagged(&tree, "", "a.txt"));
}

#[test]
fn move_onto_itself_fails_and_keeps_the_file() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"precious");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = plan(OpKind::Move, items, &f.src, Conflict::Rename);
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (0, 1));
    assert_eq!(listing(&f.src), ["a.txt"]);
    assert!(is_tagged(&tree, "", "a.txt"));
}

#[test]
fn an_existing_directory_is_never_replaced_by_a_file() {
    let f = fixture();
    write(&f.src.join("a"), b"file");
    write(&f.dst.join("a/inner.txt"), b"keep");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a")]);
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Overwrite);
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (0, 1));
    assert_eq!(fs::read(f.dst.join("a/inner.txt")).unwrap(), b"keep");
    assert_eq!(fs::read(f.src.join("a")).unwrap(), b"file");
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn non_utf8_names_are_copied_and_moved() {
    let f = fixture();
    let name = OsStr::from_bytes(b"\xff.txt");
    let other = OsStr::from_bytes(b"\xfe\xff");
    write(&f.src.join(name), b"bytes");
    write(&f.src.join(other), b"other");
    let mut tree = logged(&f.src);
    let a = fref(&tree, "", name);
    tree.files_mut(a.dir)[a.idx].set_tagged_on(0, true);
    let r = go(
        &mut tree,
        &plan(OpKind::Copy, vec![a], &f.dst, Conflict::Rename),
    );
    assert_eq!(r.done, 1);
    let b = fref(&tree, "", other);
    tree.files_mut(b.dir)[b.idx].set_tagged_on(0, true);
    let r = go(
        &mut tree,
        &plan(OpKind::Move, vec![b], &f.dst, Conflict::Ask),
    );
    assert_eq!(r.done, 1);
    assert_eq!(fs::read(f.dst.join(name)).unwrap(), b"bytes");
    assert_eq!(fs::read(f.dst.join(other)).unwrap(), b"other");
    assert!(!has_entry(&tree, "", other));
    assert!(has_entry(&tree, "", name));
}

#[test]
fn symlinks_are_copied_as_links() {
    let f = fixture();
    write(&f.src.join("target.txt"), b"t");
    symlink("target.txt", f.src.join("link")).unwrap();
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "link")]);
    let r = go(&mut tree, &plan(OpKind::Copy, items, &f.dst, Conflict::Ask));
    assert_eq!(r.done, 1);
    assert_eq!(
        fs::read_link(f.dst.join("link")).unwrap(),
        Path::new("target.txt")
    );
}

#[test]
fn logged_destination_directories_are_updated_in_the_tree() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(&root.join("from/a.txt"), b"aaa");
    write(&root.join("from/sub/b.txt"), b"b");
    write(&root.join("to/z.txt"), b"z");
    let mut tree = logged(root);
    let items = tag(&mut tree, &[("from", "a.txt"), ("from/sub", "b.txt")]);
    let mut p = plan(OpKind::Move, items, &root.join("to"), Conflict::Ask);
    p.layout = DestLayout::KeepRelative(dir(&tree, "from"));
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (2, 0));
    // Existing logged destination: entry inserted in sorted order, untagged.
    let to = dir(&tree, "to");
    let names: Vec<_> = tree.files(to).iter().map(|e| e.name.clone()).collect();
    assert_eq!(names, ["a.txt", "z.txt"]);
    assert_eq!(tree.files(to)[0].size, 3);
    assert!(!tree.files(to)[0].tagged_on(0));
    // Newly created subdirectory appears as a child with its file.
    assert!(has_entry(&tree, "to/sub", "b.txt"));
    assert_eq!(tree.path(dir(&tree, "to/sub")), root.join("to/sub"));
    // Sources are gone from the tree.
    assert!(tree.files(dir(&tree, "from")).is_empty());
    assert!(tree.files(dir(&tree, "from/sub")).is_empty());
}

// --- Fix round 1: data-safety -------------------------------------------

#[test]
fn copy_onto_itself_through_a_symlinked_dest_is_detected() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"precious");
    symlink(&f.src, f.dst.join("alias")).unwrap();
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = plan(
        OpKind::Copy,
        items,
        &f.dst.join("alias"),
        Conflict::Overwrite,
    );
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (0, 1));
    assert_eq!(fs::read(f.src.join("a.txt")).unwrap(), b"precious");
    assert_eq!(listing(&f.src), ["a.txt"]);
}

#[test]
fn a_hard_link_of_the_source_counts_as_the_same_file() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"precious");
    fs::hard_link(f.src.join("a.txt"), f.dst.join("a.txt")).unwrap();
    for kind in [OpKind::Copy, OpKind::Move] {
        let mut tree = logged(&f.src);
        let items = tag(&mut tree, &[("", "a.txt")]);
        let r = go(&mut tree, &plan(kind, items, &f.dst, Conflict::Overwrite));
        assert_eq!((r.done, r.failed.len()), (0, 1), "{kind:?}");
        assert_eq!(fs::read(f.src.join("a.txt")).unwrap(), b"precious");
        assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"precious");
        assert!(is_tagged(&tree, "", "a.txt"));
    }
}

#[test]
fn a_symlink_is_never_copied_or_moved_onto_its_own_target() {
    let f = fixture();
    write(&f.src.join("b/link.txt"), b"precious");
    let absolute = f.src.join("b/link.txt");
    let links: [(&str, PathBuf); 2] = [
        ("relative", PathBuf::from("../b/link.txt")),
        ("absolute", absolute),
    ];
    for (what, text) in links {
        for kind in [OpKind::Copy, OpKind::Move] {
            for conflict in [Conflict::Overwrite, Conflict::Diff] {
                let _ = fs::remove_file(f.src.join("a/link.txt"));
                fs::create_dir_all(f.src.join("a")).unwrap();
                symlink(&text, f.src.join("a/link.txt")).unwrap();
                let mut tree = logged(&f.src);
                let items = tag(&mut tree, &[("a", "link.txt")]);
                let p = plan(kind, items, &f.src.join("b"), conflict);
                let r = go(&mut tree, &p);
                let case = format!("{what} {kind:?} {conflict:?}");
                assert_eq!((r.done, r.failed.len()), (0, 1), "{case}");
                let meta = fs::symlink_metadata(f.src.join("b/link.txt")).unwrap();
                assert!(meta.is_file(), "{case}: target replaced");
                assert_eq!(fs::read(f.src.join("b/link.txt")).unwrap(), b"precious");
                assert_eq!(fs::read_link(f.src.join("a/link.txt")).unwrap(), text);
                assert!(is_tagged(&tree, "a", "link.txt"), "{case}");
            }
        }
    }
}

fn no_rename(_: &Loc, _: &Loc) -> io::Result<()> {
    Err(io::Error::other(
        "rename must not be used without replacement",
    ))
}

fn einval_rename(_: &Loc, _: &Loc) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(22)) // EINVAL: no RENAME_NOREPLACE here
}

fn unsupported_link(_: &Loc, _: &Loc) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(libc::EOPNOTSUPP))
}

fn eperm_link(_: &Loc, _: &Loc) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(1)) // EPERM, e.g. vfat
}

/// Simulates another process creating the target just before the link.
fn racing_link(from: &Loc, to: &Loc) -> io::Result<()> {
    if to.stat_follow().is_err() && to.name() == "a.txt" {
        to.write_file(b"intruder")?;
    }
    from.hard_link_to(to)
}

#[test]
fn move_without_replacement_does_not_use_rename() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"payload");
    set_mtime(&f.src.join("a.txt"), old_time());
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let env = OpEnv {
        rename: no_rename,
        ..OpEnv::default()
    };
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Ask);
    let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
    assert_eq!((r.done, r.failed.len()), (1, 0));
    assert!(!f.src.join("a.txt").exists());
    assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"payload");
    assert_eq!(mtime(&f.dst.join("a.txt")), old_time());
}

#[test]
fn move_falls_back_to_copy_when_hard_links_are_unsupported() {
    for link in [
        unsupported_link as fn(&Loc, &Loc) -> io::Result<()>,
        eperm_link,
    ] {
        let f = fixture();
        write(&f.src.join("a.txt"), b"payload");
        set_mtime(&f.src.join("a.txt"), old_time());
        let mut tree = logged(&f.src);
        let items = tag(&mut tree, &[("", "a.txt")]);
        let env = OpEnv {
            rename: no_rename,
            hard_link: link,
            rename_noreplace: einval_rename,
            ..OpEnv::default()
        };
        let p = plan(OpKind::Move, items, &f.dst, Conflict::Ask);
        let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
        assert_eq!((r.done, r.failed.len()), (1, 0));
        assert!(!f.src.join("a.txt").exists());
        assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"payload");
        assert_eq!(mtime(&f.dst.join("a.txt")), old_time());
    }
}

#[test]
fn a_target_appearing_during_a_move_is_never_replaced() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"payload");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let env = OpEnv {
        rename: no_rename,
        hard_link: racing_link,
        rename_noreplace: einval_rename,
        ..OpEnv::default()
    };
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Skip);
    let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
    assert_eq!(r.done, 0);
    assert_eq!(
        r.conflicts,
        vec![(f.src.join("a.txt"), f.dst.join("a.txt"))]
    );
    assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"intruder");
    assert_eq!(fs::read(f.src.join("a.txt")).unwrap(), b"payload");
    assert!(is_tagged(&tree, "", "a.txt"));
}

#[test]
fn a_target_appearing_during_a_rename_move_takes_the_next_number() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"payload");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let env = OpEnv {
        rename: no_rename,
        hard_link: racing_link,
        rename_noreplace: einval_rename,
        ..OpEnv::default()
    };
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Rename);
    let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
    assert_eq!((r.done, r.failed.len()), (1, 0));
    assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"intruder");
    assert_eq!(fs::read(f.dst.join("a(2).txt")).unwrap(), b"payload");
    assert!(!f.src.join("a.txt").exists());
}

fn mkfifo(path: &Path) -> bool {
    std::process::Command::new("mkfifo")
        .arg(path)
        .status()
        .is_ok_and(|s| s.success())
}

/// Runs the plan on a thread; panics if it does not finish in time.
fn run_bounded(tree: Tree, p: OpPlan, env: OpEnv) -> (Tree, OpReport) {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut tree = tree;
        let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
        let _ = tx.send((tree, r));
    });
    rx.recv_timeout(Duration::from_secs(5))
        .expect("operation hung on a special file")
}

#[test]
fn special_files_are_not_copied() {
    let f = fixture();
    if !mkfifo(&f.src.join("fifo")) {
        eprintln!("mkfifo unavailable, skipping");
        return;
    }
    write(&f.src.join("z.txt"), b"z");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "fifo"), ("", "z.txt")]);
    let p = plan(OpKind::Copy, items, &f.dst, Conflict::Ask);
    let (tree, r) = run_bounded(tree, p, OpEnv::default());
    assert_eq!((r.done, r.failed.len()), (1, 1));
    assert_eq!(r.failed[0].0, f.src.join("fifo"));
    assert_eq!(listing(&f.dst), ["z.txt"]);
    assert!(is_tagged(&tree, "", "fifo"));
}

#[test]
fn special_files_are_not_moved_across_filesystems() {
    let f = fixture();
    if !mkfifo(&f.src.join("fifo")) {
        eprintln!("mkfifo unavailable, skipping");
        return;
    }
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "fifo")]);
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Ask);
    let env = OpEnv {
        rename: exdev_rename,
        hard_link: exdev_rename,
        rename_noreplace: exdev_rename,
        ..OpEnv::default()
    };
    let (_, r) = run_bounded(tree, p, env);
    assert_eq!((r.done, r.failed.len()), (0, 1));
    assert!(listing(&f.dst).is_empty());
    assert!(fs::symlink_metadata(f.src.join("fifo")).is_ok());
}

#[test]
fn special_files_can_be_moved_on_the_same_filesystem() {
    let f = fixture();
    if !mkfifo(&f.src.join("fifo")) {
        eprintln!("mkfifo unavailable, skipping");
        return;
    }
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "fifo")]);
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Ask);
    let (_, r) = run_bounded(tree, p, OpEnv::default());
    assert_eq!((r.done, r.failed.len()), (1, 0));
    assert_eq!(listing(&f.dst), ["fifo"]);
}

#[test]
fn a_file_written_in_this_run_is_never_overwritten_by_the_same_run() {
    for kind in [OpKind::Copy, OpKind::Move] {
        for conflict in [Conflict::Overwrite, Conflict::Diff, Conflict::Newer] {
            let (f, _, _) = same_name_fixture();
            set_mtime(&f.src.join("x/a.txt"), old_time());
            // Logged again: Move refuses a file changed since it was logged.
            let mut tree = logged(&f.src);
            let items = tag(&mut tree, &[("x", "a.txt"), ("y", "a.txt")]);
            let p = plan(kind, items, &f.dst, conflict);
            let r = go(&mut tree, &p);
            let case = format!("{kind:?} {conflict:?}");
            assert_eq!((r.done, r.failed.len()), (1, 0), "{case}");
            assert_eq!(
                r.conflicts,
                vec![(f.src.join("y/a.txt"), f.dst.join("a.txt"))],
                "{case}"
            );
            assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"from x", "{case}");
            assert_eq!(fs::read(f.src.join("y/a.txt")).unwrap(), b"from y");
            assert!(is_tagged(&tree, "y", "a.txt"), "{case}");
        }
    }
}

#[test]
fn a_pending_source_is_never_replaced_by_another_file_of_the_run() {
    // `x/a.txt` would replace `a.txt`, which is itself a source of the run
    // that is not done (later in the order, or earlier but failed).
    let orders: [&[(&str, &str)]; 2] = [
        &[("x", "a.txt"), ("", "a.txt")],
        &[("", "a.txt"), ("x", "a.txt")],
    ];
    for kind in [OpKind::Copy, OpKind::Move] {
        for conflict in [Conflict::Overwrite, Conflict::Diff] {
            for (n, order) in orders.iter().enumerate() {
                let f = fixture();
                write(&f.src.join("x/a.txt"), b"from x");
                write(&f.src.join("a.txt"), b"root");
                let mut tree = logged(&f.src);
                let items = tag(&mut tree, order);
                let r = go(&mut tree, &plan(kind, items, &f.src, conflict));
                let case = format!("{kind:?} {conflict:?} order {n}");
                assert_eq!(r.done, 0, "{case}");
                assert_eq!(
                    r.conflicts,
                    vec![(f.src.join("x/a.txt"), f.src.join("a.txt"))],
                    "{case}"
                );
                // `a.txt` onto itself fails, as before.
                assert_eq!(r.failed.len(), 1, "{case}");
                assert_eq!(r.failed[0].0, f.src.join("a.txt"), "{case}");
                assert_eq!(fs::read(f.src.join("a.txt")).unwrap(), b"root", "{case}");
                assert_eq!(fs::read(f.src.join("x/a.txt")).unwrap(), b"from x");
                assert!(is_tagged(&tree, "x", "a.txt"), "{case}");
                assert!(is_tagged(&tree, "", "a.txt"), "{case}");
            }
        }
    }
}

#[test]
fn progress_is_sent_for_skipped_and_failed_files_too() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"a");
    write(&f.src.join("b.txt"), b"b");
    write(&f.src.join("c.txt"), b"c");
    write(&f.dst.join("a.txt"), b"exists");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt"), ("", "b.txt"), ("", "c.txt")]);
    fs::remove_file(f.src.join("b.txt")).unwrap();
    let p = plan(OpKind::Copy, items, &f.dst, Conflict::Skip);
    let mut seen = Vec::new();
    let r = run(&mut tree, &p, &CancelToken::default(), &mut |pr| {
        if pr.phase != Phase::Start {
            seen.push((pr.done, pr.total, pr.path))
        }
    });
    assert_eq!((r.done, r.skipped, r.failed.len()), (1, 1, 1));
    assert_eq!(
        seen,
        [
            (1, 3, f.src.join("a.txt")),
            (2, 3, f.src.join("b.txt")),
            (3, 3, f.src.join("c.txt")),
        ]
    );
}

// --- renameat2 (RENAME_NOREPLACE) in Move -----------------------------------

fn real_noreplace_after_intruder(from: &Loc, to: &Loc) -> io::Result<()> {
    // Another process creates the target after the existence check.
    to.write_file(b"intruder")?;
    (OpEnv::default().rename_noreplace)(from, to)
}

fn count_calls_link(from: &Loc, to: &Loc) -> io::Result<()> {
    LINK_CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    from.hard_link_to(to)
}

static LINK_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[test]
fn move_uses_atomic_noreplace_even_when_hard_links_are_refused() {
    // protected_hardlinks: link() gives EPERM for files of other users.
    let f = fixture();
    write(&f.src.join("a.txt"), b"payload");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let env = OpEnv {
        rename: no_rename,
        hard_link: eperm_link,
        ..OpEnv::default()
    };
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Ask);
    let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
    assert_eq!((r.done, r.failed.len()), (1, 0));
    assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"payload");
    assert!(!f.src.join("a.txt").exists());
}

#[test]
fn move_falls_back_to_hard_link_when_noreplace_is_unsupported() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"payload");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    LINK_CALLS.store(0, std::sync::atomic::Ordering::SeqCst);
    let env = OpEnv {
        rename: no_rename,
        hard_link: count_calls_link,
        rename_noreplace: einval_rename,
        ..OpEnv::default()
    };
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Ask);
    let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
    assert_eq!((r.done, r.failed.len()), (1, 0));
    assert_eq!(LINK_CALLS.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"payload");
    assert!(!f.src.join("a.txt").exists());
}

#[test]
fn move_copies_when_neither_noreplace_nor_hard_link_work() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"payload");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let env = OpEnv {
        rename: no_rename,
        hard_link: eperm_link,
        rename_noreplace: einval_rename,
        ..OpEnv::default()
    };
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Ask);
    let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
    assert_eq!((r.done, r.failed.len()), (1, 0));
    assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"payload");
    assert!(!f.src.join("a.txt").exists());
}

#[test]
fn a_target_appearing_before_the_atomic_rename_is_never_replaced() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"payload");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let env = OpEnv {
        rename: no_rename,
        rename_noreplace: real_noreplace_after_intruder,
        ..OpEnv::default()
    };
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Skip);
    let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
    assert_eq!(r.done, 0);
    assert_eq!(
        r.conflicts,
        vec![(f.src.join("a.txt"), f.dst.join("a.txt"))]
    );
    assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"intruder");
    assert_eq!(fs::read(f.src.join("a.txt")).unwrap(), b"payload");
}

// --- Final review I3: copies appear under their name only when complete ---

use std::cell::{Cell, RefCell};

thread_local! {
    /// Final target path the observing copy hooks look at.
    static WATCH: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    /// Whether the watched path existed while the contents were copied.
    static SEEN: Cell<Option<bool>> = const { Cell::new(None) };
}

fn watch(p: PathBuf) {
    WATCH.with(|w| *w.borrow_mut() = Some(p));
    SEEN.with(|s| s.set(None));
}

fn watched_exists() -> bool {
    WATCH.with(|w| {
        w.borrow()
            .as_ref()
            .is_some_and(|p| fs::symlink_metadata(p).is_ok())
    })
}

/// Records whether the final name exists, then fails half-way.
fn observing_failing_copy(_: &fs::File, mut to: &fs::File, _: &CancelToken) -> io::Result<u64> {
    SEEN.with(|s| s.set(Some(watched_exists())));
    io::Write::write_all(&mut to, b"par")?;
    Err(io::Error::other("simulated crash mid-copy"))
}

/// Records whether the final name exists, then copies everything.
fn observing_copy(from: &fs::File, to: &fs::File, _: &CancelToken) -> io::Result<u64> {
    SEEN.with(|s| s.set(Some(watched_exists())));
    let (mut from, mut to) = (from, to);
    io::copy(&mut from, &mut to)
}

/// Another process creates the final name while the contents are copied.
fn intruding_copy(from: &fs::File, to: &fs::File, _: &CancelToken) -> io::Result<u64> {
    WATCH.with(|w| {
        if let Some(p) = w.borrow().as_ref() {
            let _ = fs::remove_file(p);
            fs::write(p, b"intruder").unwrap();
        }
    });
    let (mut from, mut to) = (from, to);
    io::copy(&mut from, &mut to)
}

/// The user cancels while the contents are copied.
fn cancelling_copy(_: &fs::File, mut to: &fs::File, cancel: &CancelToken) -> io::Result<u64> {
    io::Write::write_all(&mut to, b"par")?;
    cancel.cancel();
    Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"))
}

#[test]
fn a_copy_never_exists_under_its_final_name_before_it_is_complete() {
    for kind in [OpKind::Copy, OpKind::Move] {
        let f = fixture();
        write(&f.src.join("a.txt"), b"payload");
        let mut tree = logged(&f.src);
        let items = tag(&mut tree, &[("", "a.txt")]);
        let p = plan(kind, items, &f.dst, Conflict::Ask);
        watch(f.dst.join("a.txt"));
        let env = OpEnv {
            rename: exdev_rename,
            hard_link: exdev_rename,
            rename_noreplace: exdev_rename,
            copy_file: observing_failing_copy,
            ..OpEnv::default()
        };
        let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
        assert_eq!(
            SEEN.with(Cell::get),
            Some(false),
            "{kind:?}: name visible mid-copy"
        );
        assert_eq!((r.done, r.failed.len()), (0, 1), "{kind:?}");
        assert!(
            listing(&f.dst).is_empty(),
            "{kind:?}: leftovers {:?}",
            listing(&f.dst)
        );
        assert_eq!(fs::read(f.src.join("a.txt")).unwrap(), b"payload");

        // The same with a complete copy: the name appears at the end only.
        let f = fixture();
        write(&f.src.join("a.txt"), b"payload");
        set_mtime(&f.src.join("a.txt"), old_time());
        let mut tree = logged(&f.src);
        let items = tag(&mut tree, &[("", "a.txt")]);
        let p = plan(kind, items, &f.dst, Conflict::Ask);
        watch(f.dst.join("a.txt"));
        let env = OpEnv {
            copy_file: observing_copy,
            ..env
        };
        let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
        assert_eq!(SEEN.with(Cell::get), Some(false), "{kind:?}");
        assert_eq!((r.done, r.failed.len()), (1, 0), "{kind:?}");
        assert_eq!(listing(&f.dst), ["a.txt"], "{kind:?}");
        assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"payload");
        assert_eq!(mtime(&f.dst.join("a.txt")), old_time(), "{kind:?}");
    }
}

#[test]
fn a_target_appearing_during_the_copy_is_never_replaced() {
    for conflict in [
        Conflict::Ask,
        Conflict::Skip,
        Conflict::Newer,
        Conflict::Diff,
    ] {
        let f = fixture();
        write(&f.src.join("a.txt"), b"payload");
        let mut tree = logged(&f.src);
        let items = tag(&mut tree, &[("", "a.txt")]);
        let p = plan(OpKind::Copy, items, &f.dst, conflict);
        watch(f.dst.join("a.txt"));
        let env = OpEnv {
            copy_file: intruding_copy,
            ..OpEnv::default()
        };
        let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
        assert_eq!(r.done, 0, "{conflict:?}");
        assert_eq!(
            r.conflicts,
            vec![(f.src.join("a.txt"), f.dst.join("a.txt"))],
            "{conflict:?}"
        );
        assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"intruder");
        assert_eq!(listing(&f.dst), ["a.txt"], "{conflict:?}: temp left");
        assert!(is_tagged(&tree, "", "a.txt"));
    }
}

#[test]
fn cancel_during_a_copy_removes_the_partial_file() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"payload");
    write(&f.src.join("b.txt"), b"b");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt"), ("", "b.txt")]);
    let p = plan(OpKind::Copy, items, &f.dst, Conflict::Ask);
    let env = OpEnv {
        copy_file: cancelling_copy,
        ..OpEnv::default()
    };
    let cancel = CancelToken::default();
    let r = run_with(&mut tree, &p, &cancel, &mut |_| {}, &env);
    assert!(cancel.is_cancelled());
    assert_eq!((r.done, r.failed.len(), r.skipped), (0, 0, 0));
    assert!(
        listing(&f.dst).is_empty(),
        "leftovers {:?}",
        listing(&f.dst)
    );
    assert!(is_tagged(&tree, "", "a.txt"));
    assert!(is_tagged(&tree, "", "b.txt"));
}

/// Swaps the source for a FIFO between the planning lstat and the copy,
/// then reports another filesystem so Move copies.
fn fifo_swapping_rename(from: &Loc, _: &Loc) -> io::Result<()> {
    from.unlink()?;
    let c = std::ffi::CString::new(from.name().as_bytes()).unwrap();
    // SAFETY: `c` is a live NUL-terminated string, the directory is open.
    assert_eq!(
        unsafe { libc::mkfifoat(from.dir_fd(), c.as_ptr(), 0o644) },
        0
    );
    Err(io::Error::from_raw_os_error(18))
}

/// Swaps the source for another regular file of the same size.
/// (Written before the old one goes, so the inode number differs.)
fn file_swapping_rename(from: &Loc, _: &Loc) -> io::Result<()> {
    let name = Path::new(from.name()).with_extension("swap");
    let tmp = from.sibling(name.as_os_str())?;
    tmp.write_file(b"swapped")?;
    tmp.rename_to(from)?;
    Err(io::Error::from_raw_os_error(18))
}

#[test]
fn a_source_swapped_for_a_fifo_is_refused_without_hanging() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"payload");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Ask);
    let env = OpEnv {
        rename: fifo_swapping_rename,
        hard_link: exdev_rename,
        rename_noreplace: fifo_swapping_rename,
        ..OpEnv::default()
    };
    let (_, r) = run_bounded(tree, p, env);
    assert_eq!((r.done, r.failed.len()), (0, 1));
    assert!(
        listing(&f.dst).is_empty(),
        "leftovers {:?}",
        listing(&f.dst)
    );
    assert!(fs::symlink_metadata(f.src.join("a.txt"))
        .unwrap()
        .file_type()
        .is_fifo());
}

#[test]
fn a_source_replaced_by_another_file_is_not_copied_or_deleted() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"payload");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = plan(OpKind::Move, items, &f.dst, Conflict::Ask);
    let env = OpEnv {
        rename: file_swapping_rename,
        hard_link: exdev_rename,
        rename_noreplace: file_swapping_rename,
        ..OpEnv::default()
    };
    let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
    assert_eq!((r.done, r.failed.len()), (0, 1));
    assert!(listing(&f.dst).is_empty());
    assert_eq!(fs::read(f.src.join("a.txt")).unwrap(), b"swapped");
}

#[test]
fn copies_drop_setuid_and_setgid_bits() {
    use std::os::unix::fs::PermissionsExt;
    let f = fixture();
    write(&f.src.join("a.sh"), b"#!/bin/sh\n");
    fs::set_permissions(f.src.join("a.sh"), fs::Permissions::from_mode(0o6755)).unwrap();
    if fs::metadata(f.src.join("a.sh"))
        .unwrap()
        .permissions()
        .mode()
        & 0o7777
        != 0o6755
    {
        eprintln!("cannot set setuid/setgid here, skipping");
        return;
    }
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.sh")]);
    let r = go(&mut tree, &plan(OpKind::Copy, items, &f.dst, Conflict::Ask));
    assert_eq!(r.done, 1);
    let mode = fs::metadata(f.dst.join("a.sh"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o7777, 0o755);
}

// --- Final review F2: tree updates stay linear in files per directory ----

fn many_files(n: usize) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let base = if Path::new("/dev/shm").is_dir() {
        tempfile::tempdir_in("/dev/shm").unwrap()
    } else {
        tempfile::tempdir().unwrap()
    };
    let src = base.path().join("src");
    let dst = base.path().join("src/dst");
    fs::create_dir_all(&dst).unwrap();
    for i in 0..n {
        fs::write(src.join(format!("f{i:06}")), "").unwrap();
    }
    (base, src, dst)
}

#[test]
fn deleting_and_moving_many_files_of_one_directory_is_fast() {
    const N: usize = 50_000;
    // Delete.
    let (_b, src, _) = many_files(N);
    let mut tree = logged(&src);
    let root = tree.root();
    let items: Vec<FileRef> = (0..N).rev().map(|idx| FileRef { dir: root, idx }).collect();
    let p = plan(OpKind::Delete, items, &src, Conflict::Ask);
    let t = std::time::Instant::now();
    let r = go(&mut tree, &p);
    let took = t.elapsed();
    assert_eq!((r.done, r.failed.len()), (N, 0));
    assert!(tree.files(root).is_empty());
    eprintln!("Delete of {N} files: {took:?}");
    // Other systems (macOS) can be slower; 30 s still catches O(n²) regressions.
    let limit = Duration::from_secs(if cfg!(target_os = "linux") { 5 } else { 30 });
    assert!(took < limit, "Delete of {N} files took {took:?}");

    // Move into a logged subdirectory: removals and sorted inserts.
    let (_b, src, dst) = many_files(N);
    let mut tree = logged(&src);
    let root = tree.root();
    let items: Vec<FileRef> = (0..N).rev().map(|idx| FileRef { dir: root, idx }).collect();
    let p = plan(OpKind::Move, items, &dst, Conflict::Ask);
    let t = std::time::Instant::now();
    let r = go(&mut tree, &p);
    let took = t.elapsed();
    assert_eq!((r.done, r.failed.len()), (N, 0));
    assert!(tree.files(root).is_empty());
    let sub = dir(&tree, "dst");
    let names: Vec<_> = tree.files(sub).iter().map(|f| f.name.clone()).collect();
    assert_eq!(names.len(), N);
    assert!(names.windows(2).all(|w| w[0] < w[1]), "not sorted");
    eprintln!("Move of {N} files: {took:?}");
    assert!(took < limit, "Move of {N} files took {took:?}");
}

/// The times and sizes of a link say nothing about a file, so "newer" and
/// "different" never exchange the two.
#[test]
fn older_and_diff_do_not_exchange_a_link_and_a_file() {
    use std::os::unix::fs::symlink;
    for conflict in [Conflict::Newer, Conflict::Diff] {
        let t = tempfile::tempdir().unwrap();
        let p = t.path();
        for d in ["src", "dst"] {
            std::fs::create_dir(p.join(d)).unwrap();
        }
        // A newer link over a file, and a newer file over a link.
        write(&p.join("dst/a"), b"precious");
        set_mtime(&p.join("dst/a"), old_time());
        symlink("elsewhere", p.join("src/a")).unwrap();
        symlink("target", p.join("dst/b")).unwrap();
        write(&p.join("src/b"), b"data");
        set_mtime(
            &p.join("src/b"),
            SystemTime::now() + Duration::from_secs(3600),
        );

        let mut tree = logged(p);
        let items = vec![fref(&tree, "src", "a"), fref(&tree, "src", "b")];
        let report = go(
            &mut tree,
            &plan(OpKind::Copy, items, &p.join("dst"), conflict),
        );

        assert_eq!(report.done, 0, "{conflict:?}");
        assert_eq!(report.conflicts.len(), 2, "{conflict:?}");
        assert_eq!(std::fs::read(p.join("dst/a")).unwrap(), b"precious");
        assert_eq!(
            std::fs::read_link(p.join("dst/b")).unwrap(),
            std::path::Path::new("target")
        );
    }
}

thread_local! {
    /// The permissions of the temporary copy while its contents are written.
    static TEMP_MODE: Cell<Option<u32>> = const { Cell::new(None) };
}

/// Notes the permissions of the copy being written, then copies.
fn mode_noting_copy(from: &fs::File, to: &fs::File, _: &CancelToken) -> io::Result<u64> {
    use std::os::unix::fs::PermissionsExt;
    let mode = to.metadata()?.permissions().mode() & 0o777;
    TEMP_MODE.with(|m| m.set(Some(mode)));
    let (mut from, mut to) = (from, to);
    io::copy(&mut from, &mut to)
}

#[test]
fn only_the_owner_can_read_a_copy_while_it_is_written() {
    use std::os::unix::fs::PermissionsExt;
    let f = fixture();
    write(&f.src.join("a.txt"), b"payload");
    fs::set_permissions(f.src.join("a.txt"), fs::Permissions::from_mode(0o644)).unwrap();
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = plan(OpKind::Copy, items, &f.dst, Conflict::Ask);
    let env = OpEnv {
        copy_file: mode_noting_copy,
        ..OpEnv::default()
    };
    TEMP_MODE.with(|m| m.set(None));
    let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
    assert_eq!((r.done, r.failed.len()), (1, 0), "{:?}", r.failed);
    assert_eq!(TEMP_MODE.with(Cell::get), Some(0o600));
    let done = fs::metadata(f.dst.join("a.txt"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(done & 0o777, 0o644);
}

/// No `RENAME_NOREPLACE` here (`EINVAL`), and another program puts a file
/// under the final name just before the copy would get it.
fn intruding_einval(_: &Loc, to: &Loc) -> io::Result<()> {
    to.write_file(b"intruder")?;
    Err(io::Error::from_raw_os_error(22))
}

#[test]
fn without_noreplace_a_file_appearing_under_the_final_name_is_kept() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"payload");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = plan(OpKind::Copy, items, &f.dst, Conflict::Ask);
    let env = OpEnv {
        commit_noreplace: intruding_einval,
        ..OpEnv::default()
    };
    let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
    assert_eq!(r.done, 0, "{:?}", r.failed);
    assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"intruder");
    assert_eq!(listing(&f.dst), ["a.txt"], "no temporary file left");
    assert_eq!(fs::read(f.src.join("a.txt")).unwrap(), b"payload");
}

// --- target names (Copy/Move "as") ---------------------------------------

fn named(mut p: OpPlan, names: &[&str]) -> OpPlan {
    p.target_names = names.iter().map(OsString::from).collect();
    p
}

#[test]
fn copy_with_target_name_creates_renamed_file_and_keeps_source() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"data");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = named(plan(OpKind::Copy, items, &f.dst, Conflict::Ask), &["b.txt"]);
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (1, 0));
    assert_eq!(fs::read(f.dst.join("b.txt")).unwrap(), b"data");
    assert!(!f.dst.join("a.txt").exists());
    assert!(f.src.join("a.txt").exists());
    assert!(!is_tagged(&tree, "", "a.txt"));
}

#[test]
fn move_with_target_name_removes_source() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"data");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = named(plan(OpKind::Move, items, &f.dst, Conflict::Ask), &["b.txt"]);
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (1, 0));
    assert_eq!(fs::read(f.dst.join("b.txt")).unwrap(), b"data");
    assert!(!f.src.join("a.txt").exists());
    assert!(!has_entry(&tree, "", "a.txt"));
}

#[test]
fn target_name_into_same_directory_is_allowed_for_copy() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"data");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = named(plan(OpKind::Copy, items, &f.src, Conflict::Ask), &["c.txt"]);
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (1, 0));
    assert_eq!(fs::read(f.src.join("c.txt")).unwrap(), b"data");
    assert_eq!(fs::read(f.src.join("a.txt")).unwrap(), b"data");
    assert!(has_entry(&tree, "", "c.txt"));
}

#[test]
fn same_name_into_same_directory_still_refused_or_renumbered() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"data");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    // Explicit target name equal to the source name: as without names.
    let p = named(
        plan(OpKind::Copy, items.clone(), &f.src, Conflict::Ask),
        &["a.txt"],
    );
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (0, 1));
    assert_eq!(listing(&f.src), vec![OsString::from("a.txt")]);
    let p = named(
        plan(OpKind::Copy, items, &f.src, Conflict::Rename),
        &["a.txt"],
    );
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (1, 0));
    assert_eq!(
        fs::read(
            f.src
                .join(rename_seq(OsStr::new("a.txt"), RENAME_SEQ_FIRST))
        )
        .unwrap(),
        b"data"
    );
}

#[test]
fn existing_target_under_new_name_is_a_conflict_and_untouched() {
    for kind in [OpKind::Copy, OpKind::Move] {
        let f = fixture();
        write(&f.src.join("a.txt"), b"new");
        write(&f.dst.join("b.txt"), b"old");
        write(&f.dst.join("a.txt"), b"other");
        let mut tree = logged(&f.src);
        let items = tag(&mut tree, &[("", "a.txt")]);
        let p = named(plan(kind, items, &f.dst, Conflict::Ask), &["b.txt"]);
        let r = go(&mut tree, &p);
        assert_eq!(r.done, 0);
        assert_eq!(
            r.conflicts,
            vec![(f.src.join("a.txt"), f.dst.join("b.txt"))]
        );
        assert_eq!(fs::read(f.dst.join("b.txt")).unwrap(), b"old");
        assert_eq!(fs::read(f.dst.join("a.txt")).unwrap(), b"other");
        assert!(f.src.join("a.txt").exists());
        assert!(is_tagged(&tree, "", "a.txt"));
    }
}

#[test]
fn replace_rules_apply_to_the_new_name() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"new");
    write(&f.dst.join("b.txt"), b"old");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = named(
        plan(OpKind::Copy, items.clone(), &f.dst, Conflict::Skip),
        &["b.txt"],
    );
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.skipped), (0, 1));
    assert_eq!(fs::read(f.dst.join("b.txt")).unwrap(), b"old");
    let p = named(
        plan(OpKind::Copy, items.clone(), &f.dst, Conflict::Overwrite),
        &["b.txt"],
    );
    assert_eq!(go(&mut tree, &p).done, 1);
    assert_eq!(fs::read(f.dst.join("b.txt")).unwrap(), b"new");
    let p = named(
        plan(OpKind::Copy, items, &f.dst, Conflict::Rename),
        &["b.txt"],
    );
    assert_eq!(go(&mut tree, &p).done, 1);
    assert_eq!(
        fs::read(
            f.dst
                .join(rename_seq(OsStr::new("b.txt"), RENAME_SEQ_FIRST))
        )
        .unwrap(),
        b"new"
    );
}

#[test]
fn duplicate_target_names_are_refused_before_anything_is_written() {
    let f = fixture();
    for n in ["a.txt", "b.txt", "c.txt"] {
        write(&f.src.join(n), n.as_bytes());
    }
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt"), ("", "b.txt"), ("", "c.txt")]);
    let p = named(
        plan(OpKind::Copy, items, &f.dst, Conflict::Overwrite),
        &["x.txt", "x.txt", "x.txt"],
    );
    assert_eq!(
        validate(&tree, &p),
        Err(OpError::DuplicateTarget(f.dst.join("x.txt")))
    );
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (0, 1));
    assert!(listing(&f.dst).is_empty());
    assert!(is_tagged(&tree, "", "a.txt"));
}

#[test]
fn duplicate_check_is_per_destination_directory() {
    let f = fixture();
    write(&f.src.join("p/x.txt"), b"p");
    write(&f.src.join("q/x.txt"), b"q");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("p", "x.txt"), ("q", "x.txt")]);
    let root = tree.root();
    let mut p = named(
        plan(OpKind::Copy, items.clone(), &f.dst, Conflict::Ask),
        &["y.txt", "y.txt"],
    );
    p.layout = DestLayout::KeepRelative(root);
    assert_eq!(validate(&tree, &p), Ok(()));
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (2, 0));
    assert_eq!(fs::read(f.dst.join("p/y.txt")).unwrap(), b"p");
    assert_eq!(fs::read(f.dst.join("q/y.txt")).unwrap(), b"q");
    // Flat: the same two names collide.
    let p = named(
        plan(OpKind::Copy, items, &f.dst, Conflict::Ask),
        &["y.txt", "y.txt"],
    );
    assert!(matches!(
        validate(&tree, &p),
        Err(OpError::DuplicateTarget(_))
    ));
}

#[test]
fn bad_target_names_are_refused() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"a");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let bad: [&[u8]; 6] = [b"", b".", b"..", b"a/b", b"a\0b", b"/etc/x"];
    for name in bad {
        let mut p = plan(OpKind::Move, items.clone(), &f.dst, Conflict::Overwrite);
        p.target_names = vec![OsStr::from_bytes(name).to_owned()];
        assert_eq!(
            validate(&tree, &p),
            Err(OpError::BadTargetName(OsStr::from_bytes(name).to_owned())),
            "{name:?}"
        );
        let r = go(&mut tree, &p);
        assert_eq!(r.done, 0, "{name:?}");
        assert!(f.src.join("a.txt").exists());
    }
    assert!(listing(&f.dst).is_empty());
    assert!(!f.dst.parent().unwrap().join("x").exists());
}

#[test]
fn target_names_length_mismatch_is_refused() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"a");
    write(&f.src.join("b.txt"), b"b");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt"), ("", "b.txt")]);
    let p = named(plan(OpKind::Copy, items, &f.dst, Conflict::Ask), &["x.txt"]);
    assert_eq!(validate(&tree, &p), Err(OpError::TargetNames));
    assert_eq!(go(&mut tree, &p).done, 0);
    assert!(listing(&f.dst).is_empty());
}

#[test]
#[cfg(target_os = "linux")] // APFS enforces UTF-8; non-UTF-8 bytes are rejected
fn non_utf8_target_name_works() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"a");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let weird = OsStr::from_bytes(b"caf\xe9 \xff.txt").to_owned();
    let mut p = plan(OpKind::Copy, items, &f.dst, Conflict::Ask);
    p.target_names = vec![weird.clone()];
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (1, 0));
    assert_eq!(fs::read(f.dst.join(&weird)).unwrap(), b"a");
}

#[test]
fn target_names_are_ignored_for_delete() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"a");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = named(plan(OpKind::Delete, items, &f.dst, Conflict::Ask), &[".."]);
    assert_eq!(validate(&tree, &p), Ok(()));
    assert_eq!(go(&mut tree, &p).done, 1);
    assert!(!f.src.join("a.txt").exists());
}

fn racing_link_n(from: &Loc, to: &Loc) -> io::Result<()> {
    if to.stat_follow().is_err() && to.name() == "n.txt" {
        to.write_file(b"intruder")?;
    }
    from.hard_link_to(to)
}

fn content(d: &Path) -> Vec<(String, String)> {
    listing(d)
        .into_iter()
        .map(|n| {
            let s = fs::read_to_string(d.join(&n)).unwrap_or_default();
            (n.to_string_lossy().into_owned(), s)
        })
        .collect()
}

#[test]
fn base_out_of_range_with_names_is_outside_base_not_a_panic() {
    for keep_current in [false, true] {
        let f = fixture();
        write(&f.src.join("a.txt"), b"a");
        let mut tree = logged(&f.src);
        let items = tag(&mut tree, &[("", "a.txt")]);
        let mut p = named(plan(OpKind::Copy, items, &f.dst, Conflict::Ask), &["y.txt"]);
        let b = DirId(9999);
        p.layout = if keep_current {
            DestLayout::KeepCurrent(b)
        } else {
            DestLayout::KeepRelative(b)
        };
        assert_eq!(
            validate(&tree, &p),
            Err(OpError::OutsideBase(PathBuf::new()))
        );
    }
}

#[test]
fn items_outside_the_base_with_names_are_outside_base_not_duplicates() {
    let f = fixture();
    write(&f.src.join("p/x"), b"p");
    write(&f.src.join("q/x"), b"q");
    write(&f.src.join("r/x"), b"r");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("p", "x"), ("q", "x")]);
    let mut p = named(
        plan(OpKind::Copy, items, &f.dst, Conflict::Ask),
        &["y", "y"],
    );
    p.layout = DestLayout::KeepRelative(dir(&tree, "r"));
    assert!(matches!(validate(&tree, &p), Err(OpError::OutsideBase(_))));
}

#[test]
fn delayed_source_removal_after_a_cross_device_move_uses_the_source_name() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"A");
    write(&f.src.join("b.txt"), b"B");
    fake(&f.src, |_| {});
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let p = named(plan(OpKind::Move, items, &f.dst, Conflict::Ask), &["b.txt"]);
    let r = run_with(
        &mut tree,
        &p,
        &CancelToken::default(),
        &mut |_| {},
        &fake_env(),
    );
    assert_eq!((r.done, r.failed.len()), (1, 0));
    assert_eq!(content(&f.src), [("b.txt".to_string(), "B".to_string())]);
    assert_eq!(content(&f.dst), [("b.txt".to_string(), "A".to_string())]);
    assert!(!has_entry(&tree, "", "a.txt"));
    assert!(has_entry(&tree, "", "b.txt"));
}

#[test]
fn chains_a_to_b_and_b_to_c_in_one_directory_lose_nothing() {
    // The order matters and is pinned: a source still waiting for its own
    // turn is never replaced, but one already handled can be.
    for kind in [OpKind::Copy, OpKind::Move] {
        // [a->b, b->c]: b is still pending, so a->b is a conflict.
        let f = fixture();
        write(&f.src.join("a"), b"A");
        write(&f.src.join("b"), b"B");
        let mut tree = logged(&f.src);
        let items = tag(&mut tree, &[("", "a"), ("", "b")]);
        let p = named(plan(kind, items, &f.src, Conflict::Overwrite), &["b", "c"]);
        let r = go(&mut tree, &p);
        assert_eq!(
            (r.done, r.conflicts.len(), r.failed.len()),
            (1, 1, 0),
            "{kind:?}"
        );
        assert_eq!(fs::read(f.src.join("a")).unwrap(), b"A");
        assert_eq!(f.src.join("b").exists(), kind == OpKind::Copy, "{kind:?}");
        assert_eq!(fs::read(f.src.join("c")).unwrap(), b"B");
        assert!(is_tagged(&tree, "", "a"));
        // [b->c, a->b]: b is handled first, then replaced by a.
        let f = fixture();
        write(&f.src.join("a"), b"A");
        write(&f.src.join("b"), b"B");
        let mut tree = logged(&f.src);
        let items = tag(&mut tree, &[("", "b"), ("", "a")]);
        let p = named(plan(kind, items, &f.src, Conflict::Overwrite), &["c", "b"]);
        let r = go(&mut tree, &p);
        assert_eq!(
            (r.done, r.conflicts.len(), r.failed.len()),
            (2, 0, 0),
            "{kind:?}"
        );
        assert_eq!(fs::read(f.src.join("b")).unwrap(), b"A");
        assert_eq!(fs::read(f.src.join("c")).unwrap(), b"B");
        assert_eq!(f.src.join("a").exists(), kind == OpKind::Copy, "{kind:?}");
        assert!(!is_tagged(&tree, "", "b"));
    }
}

#[test]
fn rename_seq_after_a_race_uses_the_target_name() {
    let f = fixture();
    write(&f.src.join("a.txt"), b"payload");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a.txt")]);
    let env = OpEnv {
        rename: no_rename,
        hard_link: racing_link_n,
        rename_noreplace: einval_rename,
        ..OpEnv::default()
    };
    let p = named(
        plan(OpKind::Move, items, &f.dst, Conflict::Rename),
        &["n.txt"],
    );
    let r = run_with(&mut tree, &p, &CancelToken::default(), &mut |_| {}, &env);
    assert_eq!((r.done, r.failed.len()), (1, 0));
    assert_eq!(fs::read(f.dst.join("n.txt")).unwrap(), b"intruder");
    assert_eq!(fs::read(f.dst.join("n(2).txt")).unwrap(), b"payload");
    assert!(!f.src.join("a.txt").exists());
}

#[test]
fn an_item_listed_twice_is_handled_once_with_its_first_name() {
    let f = fixture();
    write(&f.src.join("a"), b"A");
    write(&f.src.join("b"), b"B");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a"), ("", "b")]);
    let items = vec![items[0], items[0], items[1]];
    let p = named(
        plan(OpKind::Copy, items, &f.dst, Conflict::Ask),
        &["y", "y", "w"],
    );
    assert_eq!(validate(&tree, &p), Ok(()));
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (2, 0));
    assert_eq!(
        content(&f.dst),
        [
            ("w".to_string(), "B".to_string()),
            ("y".to_string(), "A".to_string())
        ]
    );
}

#[test]
fn more_names_than_items_are_refused() {
    let f = fixture();
    write(&f.src.join("a"), b"A");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a")]);
    let p = named(
        plan(OpKind::Copy, items, &f.dst, Conflict::Ask),
        &["x", "y"],
    );
    assert_eq!(validate(&tree, &p), Err(OpError::TargetNames));
    assert_eq!(go(&mut tree, &p).done, 0);
    assert!(listing(&f.dst).is_empty());
}

#[test]
fn a_written_target_that_is_not_an_item_loses_its_tag() {
    let f = fixture();
    write(&f.src.join("a"), b"A");
    write(&f.src.join("w"), b"W");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a")]);
    tag(&mut tree, &[("", "w")]);
    let p = named(
        plan(OpKind::Copy, items, &f.src, Conflict::Overwrite),
        &["w"],
    );
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (1, 0));
    assert_eq!(fs::read(f.src.join("w")).unwrap(), b"A");
    assert!(!is_tagged(&tree, "", "w"));
}

#[test]
fn a_written_target_named_like_a_still_open_item_keeps_its_tag() {
    let f = fixture();
    write(&f.src.join("a"), b"A");
    write(&f.src.join("b"), b"B");
    write(&f.src.join("c"), b"C");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("", "a"), ("", "b")]);
    // b vanishes after it was listed: a->b is written, b->c fails.
    fs::remove_file(f.src.join("b")).unwrap();
    let p = named(
        plan(OpKind::Copy, items, &f.src, Conflict::Ask),
        &["b", "c"],
    );
    let r = go(&mut tree, &p);
    assert_eq!(r.done, 1);
    assert_eq!(fs::read(f.src.join("b")).unwrap(), b"A");
    assert!(is_tagged(&tree, "", "b"));
}

// --- Structure-preserving layouts into the source with new names --------

/// src/a/x.txt, src/a/sub/y.txt (tagged), base dir `a`.
fn base_fixture() -> (Fixture, Tree, Vec<FileRef>) {
    let f = fixture();
    write(&f.src.join("a/x.txt"), b"x");
    write(&f.src.join("a/sub/y.txt"), b"y");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("a", "x.txt"), ("a/sub", "y.txt")]);
    (f, tree, items)
}

fn named_in(mut p: OpPlan, layout: DestLayout, names: &[&str]) -> OpPlan {
    p.layout = layout;
    p.target_names = names.iter().map(OsString::from).collect();
    p
}

#[test]
fn relative_with_new_names_into_a_subdirectory_of_the_base_works() {
    let (f, mut tree, items) = base_fixture();
    let base = dir(&tree, "a");
    let p = named_in(
        plan(OpKind::Copy, items, &f.src.join("a/b"), Conflict::Ask),
        DestLayout::KeepRelative(base),
        &["x.bak", "y.bak"],
    );
    assert_eq!(validate(&tree, &p), Ok(()));
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (2, 0), "{r:?}");
    assert_eq!(fs::read(f.src.join("a/b/x.bak")).unwrap(), b"x");
    assert_eq!(fs::read(f.src.join("a/b/sub/y.bak")).unwrap(), b"y");
    assert!(f.src.join("a/x.txt").exists() && f.src.join("a/sub/y.txt").exists());
    assert!(!is_tagged(&tree, "a", "x.txt"));
}

#[test]
fn current_and_full_with_new_names_into_the_source_work() {
    let (f, mut tree, items) = base_fixture();
    let base = dir(&tree, "a");
    let p = named_in(
        plan(
            OpKind::Copy,
            items.clone(),
            &f.src.join("a/b"),
            Conflict::Ask,
        ),
        DestLayout::KeepCurrent(base),
        &["x.bak", "y.bak"],
    );
    assert_eq!(validate(&tree, &p), Ok(()));
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (2, 0), "{r:?}");
    assert_eq!(fs::read(f.src.join("a/b/a/x.bak")).unwrap(), b"x");
    assert_eq!(fs::read(f.src.join("a/b/a/sub/y.bak")).unwrap(), b"y");
    // Full: the whole path of the source below the destination.
    let (f, mut tree, items) = base_fixture();
    let p = named_in(
        plan(OpKind::Copy, items, &f.src.join("a/b"), Conflict::Ask),
        DestLayout::KeepFull,
        &["x.bak", "y.bak"],
    );
    assert_eq!(validate(&tree, &p), Ok(()));
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (2, 0), "{r:?}");
    let abs = f.src.strip_prefix("/").unwrap();
    assert_eq!(
        fs::read(f.src.join("a/b").join(abs).join("a/x.bak")).unwrap(),
        b"x"
    );
}

#[test]
fn into_the_same_directory_with_new_names_works_for_copy_and_move() {
    for kind in [OpKind::Copy, OpKind::Move] {
        let (f, mut tree, items) = base_fixture();
        let base = dir(&tree, "a");
        let p = named_in(
            plan(kind, items, &f.src.join("a"), Conflict::Ask),
            DestLayout::KeepRelative(base),
            &["x.bak", "y.bak"],
        );
        assert_eq!(validate(&tree, &p), Ok(()), "{kind:?}");
        let r = go(&mut tree, &p);
        assert_eq!((r.done, r.failed.len()), (2, 0), "{kind:?} {r:?}");
        assert_eq!(fs::read(f.src.join("a/x.bak")).unwrap(), b"x");
        assert_eq!(fs::read(f.src.join("a/sub/y.bak")).unwrap(), b"y");
        let gone = kind == OpKind::Move;
        assert_eq!(f.src.join("a/x.txt").exists(), !gone, "{kind:?}");
        assert_eq!(f.src.join("a/sub/y.txt").exists(), !gone, "{kind:?}");
    }
}

#[test]
fn move_with_new_names_into_a_subdirectory_of_the_source_works() {
    let (f, mut tree, items) = base_fixture();
    let base = dir(&tree, "a");
    let p = named_in(
        plan(OpKind::Move, items, &f.src.join("a/b"), Conflict::Ask),
        DestLayout::KeepRelative(base),
        &["x.bak", "y.bak"],
    );
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (2, 0), "{r:?}");
    assert!(!f.src.join("a/x.txt").exists());
    assert!(!f.src.join("a/sub/y.txt").exists());
    assert_eq!(fs::read(f.src.join("a/b/x.bak")).unwrap(), b"x");
    assert_eq!(fs::read(f.src.join("a/b/sub/y.bak")).unwrap(), b"y");
}

#[test]
fn a_target_that_is_its_own_source_is_refused_before_anything_is_written() {
    // `x.txt` keeps its name, `y.txt` would get a new one.
    for kind in [OpKind::Copy, OpKind::Move] {
        let (f, mut tree, items) = base_fixture();
        let base = dir(&tree, "a");
        let p = named_in(
            plan(kind, items, &f.src.join("a"), Conflict::Overwrite),
            DestLayout::KeepRelative(base),
            &["x.txt", "y.bak"],
        );
        assert_eq!(
            validate(&tree, &p),
            Err(OpError::TargetIsSource(resolve_path(
                &f.src.join("a/x.txt")
            )))
        );
        let r = go(&mut tree, &p);
        assert_eq!((r.done, r.skipped), (0, 0), "{kind:?}");
        assert_eq!(r.failed.len(), 1, "{kind:?}");
        assert!(!f.src.join("a/sub/y.bak").exists());
        assert_eq!(fs::read(f.src.join("a/x.txt")).unwrap(), b"x");
        assert!(is_tagged(&tree, "a", "x.txt"));
    }
}

fn resolve_path(p: &Path) -> PathBuf {
    fs::canonicalize(p.parent().unwrap())
        .unwrap()
        .join(p.file_name().unwrap())
}

#[test]
fn the_message_of_a_target_that_is_its_own_source() {
    let e = OpError::TargetIsSource(PathBuf::from("/s/a/x.txt"));
    assert_eq!(e.to_string(), "/s/a/x.txt is its own target");
}

#[test]
fn unchanged_names_into_the_source_stay_refused() {
    let (f, tree, items) = base_fixture();
    let base = dir(&tree, "a");
    for layout in [
        DestLayout::KeepRelative(base),
        DestLayout::KeepCurrent(base),
        DestLayout::KeepFull,
    ] {
        let mut p = plan(
            OpKind::Copy,
            items.clone(),
            &f.src.join("a/b"),
            Conflict::Ask,
        );
        p.layout = layout;
        assert_eq!(validate(&tree, &p), Err(OpError::DestInsideSource));
    }
}

#[test]
fn an_existing_target_under_the_new_name_in_the_same_directory_is_a_conflict() {
    let f = fixture();
    write(&f.src.join("a/x.txt"), b"x");
    write(&f.src.join("a/x.bak"), b"old");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("a", "x.txt")]);
    let base = dir(&tree, "a");
    let p = named_in(
        plan(OpKind::Copy, items, &f.src.join("a"), Conflict::Ask),
        DestLayout::KeepRelative(base),
        &["x.bak"],
    );
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.conflicts.len()), (0, 1), "{r:?}");
    assert_eq!(fs::read(f.src.join("a/x.bak")).unwrap(), b"old");
    assert!(is_tagged(&tree, "a", "x.txt"));
}

#[test]
fn a_symlinked_destination_into_the_source_is_judged_by_its_target() {
    let (f, mut tree, items) = base_fixture();
    let base = dir(&tree, "a");
    // A link to a/b (inside the source) and one to a itself.
    fs::create_dir(f.src.join("a/b")).unwrap();
    let outside = f.src.parent().unwrap().join("link-b");
    symlink(f.src.join("a/b"), &outside).unwrap();
    let outside_a = f.src.parent().unwrap().join("link-a");
    symlink(f.src.join("a"), &outside_a).unwrap();
    // Names changed: allowed through the link.
    let p = named_in(
        plan(OpKind::Copy, items.clone(), &outside, Conflict::Ask),
        DestLayout::KeepRelative(base),
        &["x.bak", "y.bak"],
    );
    assert_eq!(validate(&tree, &p), Ok(()));
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (2, 0), "{r:?}");
    assert_eq!(fs::read(f.src.join("a/b/x.bak")).unwrap(), b"x");
    // Unchanged names: refused as before.
    let mut p = plan(OpKind::Copy, items.clone(), &outside, Conflict::Ask);
    p.layout = DestLayout::KeepRelative(base);
    assert_eq!(validate(&tree, &p), Err(OpError::DestInsideSource));
    // The link to a itself with a name that is the source's own: refused.
    let p = named_in(
        plan(OpKind::Copy, items, &outside_a, Conflict::Ask),
        DestLayout::KeepRelative(base),
        &["x.txt", "y.bak"],
    );
    assert!(matches!(
        validate(&tree, &p),
        Err(OpError::TargetIsSource(_))
    ));
}

#[test]
fn duplicates_are_still_refused_inside_the_source() {
    let f = fixture();
    write(&f.src.join("a/x.txt"), b"x");
    write(&f.src.join("a/z.txt"), b"z");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("a", "x.txt"), ("a", "z.txt")]);
    let base = dir(&tree, "a");
    let p = named_in(
        plan(OpKind::Copy, items, &f.src.join("a/b"), Conflict::Ask),
        DestLayout::KeepRelative(base),
        &["same.bak", "same.bak"],
    );
    assert!(matches!(
        validate(&tree, &p),
        Err(OpError::DuplicateTarget(_))
    ));
}

#[test]
fn a_kept_name_into_a_subdirectory_of_the_source_is_allowed() {
    // x.bak under `*.bak` keeps its name; below `a/sub` that is another path.
    let f = fixture();
    write(&f.src.join("a/x.bak"), b"x");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("a", "x.bak")]);
    let base = dir(&tree, "a");
    let p = named_in(
        plan(OpKind::Copy, items, &f.src.join("a/sub"), Conflict::Ask),
        DestLayout::KeepRelative(base),
        &["x.bak"],
    );
    assert_eq!(validate(&tree, &p), Ok(()));
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (1, 0), "{r:?}");
    assert_eq!(fs::read(f.src.join("a/sub/x.bak")).unwrap(), b"x");
}

#[test]
fn keep_current_counts_the_base_name_in_the_target_path() {
    // Dest == base: the target is a/a/x.bak, not the source a/x.bak.
    let f = fixture();
    write(&f.src.join("a/x.bak"), b"x");
    let mut tree = logged(&f.src);
    let items = tag(&mut tree, &[("a", "x.bak")]);
    let base = dir(&tree, "a");
    let p = named_in(
        plan(OpKind::Copy, items, &f.src.join("a"), Conflict::Ask),
        DestLayout::KeepCurrent(base),
        &["x.bak"],
    );
    assert_eq!(validate(&tree, &p), Ok(()));
    let r = go(&mut tree, &p);
    assert_eq!((r.done, r.failed.len()), (1, 0), "{r:?}");
    assert_eq!(fs::read(f.src.join("a/a/x.bak")).unwrap(), b"x");
}

#[test]
fn the_source_is_resolved_when_the_tree_root_is_a_symlink() {
    let f = fixture();
    write(&f.src.join("a/x.bak"), b"x");
    let link = f.src.parent().unwrap().join("link-root");
    symlink(&f.src, &link).unwrap();
    let mut tree = logged(&link);
    let items = tag(&mut tree, &[("a", "x.bak")]);
    let base = dir(&tree, "a");
    // The destination is the same directory by its real path.
    let p = named_in(
        plan(OpKind::Copy, items, &f.src.join("a"), Conflict::Ask),
        DestLayout::KeepRelative(base),
        &["x.bak"],
    );
    assert!(matches!(
        validate(&tree, &p),
        Err(OpError::TargetIsSource(_))
    ));
}

#[test]
fn an_item_listed_twice_counts_once_in_the_target_check() {
    let f = fixture();
    write(&f.src.join("a/x.txt"), b"x");
    let mut tree = logged(&f.src);
    let r = fref(&tree, "a", "x.txt");
    tree.files_mut(r.dir)[r.idx].set_tagged_on(0, true);
    let base = dir(&tree, "a");
    // Only the first entry counts: its name x.bak is fine; the second
    // would be x.txt (its own source) if it were looked at.
    let p = named_in(
        plan(OpKind::Copy, vec![r, r], &f.src.join("a"), Conflict::Ask),
        DestLayout::KeepRelative(base),
        &["x.bak", "x.txt"],
    );
    assert_eq!(validate(&tree, &p), Ok(()));
}
