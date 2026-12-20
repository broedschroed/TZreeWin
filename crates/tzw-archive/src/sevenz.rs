// SPDX-License-Identifier: GPL-3.0-or-later

//! 7z backend (`sevenz-rust2`, LZMA2 via `lzma-rust2`).
//!
//! 7z stores names as UTF-16 (non-UTF-8 names cannot be written) and Unix
//! modes the way 7-Zip does on Unix: in the high 16 bits of the Windows
//! attributes, flagged by `0x8000`. Encrypted archives are not supported.

use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sevenz_rust2::{
    Archive, ArchiveEntry, ArchiveReader, ArchiveWriter, EntryDecision, Error, NtTime, Password,
};

use crate::{
    corrupt, ArchiveBackend, ArchiveError, Cancel, EntryKind, Flow, Guarded, Member, Source,
    SourceOpen,
};

/// The 7z backend. `memory_limit` (bytes) bounds the parsed header,
/// which includes the entry table, and each decoder's dictionary.
pub(crate) struct SevenZBackend {
    pub(crate) memory_limit: usize,
}

/// 100 ns steps between 1601-01-01 and 1970-01-01.
const NT_UNIX_OFFSET: u64 = 116_444_736_000_000_000;

fn nt_to_time(t: NtTime) -> SystemTime {
    let v = u64::from(t);
    if v >= NT_UNIX_OFFSET {
        let d = v - NT_UNIX_OFFSET;
        UNIX_EPOCH + Duration::new(d / 10_000_000, ((d % 10_000_000) * 100) as u32)
    } else {
        let d = NT_UNIX_OFFSET - v;
        UNIX_EPOCH - Duration::new(d / 10_000_000, ((d % 10_000_000) * 100) as u32)
    }
}

fn err(e: Error) -> io::Error {
    match e {
        Error::Io(e, _) | Error::FileOpen(e, _) => {
            if ArchiveError::of(&e).is_some() {
                e
            } else {
                corrupt(e)
            }
        }
        Error::UnsupportedCompressionMethod(m) => {
            crate::unsupported(format!("7z: compression method {m} not supported"))
        }
        Error::MaxMemLimited { max_kb, .. } => crate::unsupported(format!(
            "7z: archive needs more memory than the limit of {} MiB (too many entries or too large a dictionary)",
            max_kb / 1024
        )),
        Error::PasswordRequired | Error::MaybeBadPassword(_) => {
            crate::unsupported("encrypted 7z archives are not supported")
        }
        other => corrupt(other),
    }
}

fn member_of(index: usize, e: &ArchiveEntry, encrypted: bool) -> Member {
    let mode = (e.has_windows_attributes && e.windows_attributes & 0x8000 != 0)
        .then_some(e.windows_attributes >> 16);
    let kind = if e.is_anti_item {
        EntryKind::Other
    } else if e.is_directory {
        EntryKind::Dir
    } else if let Some(m) = mode.filter(|m| m & 0o170000 != 0) {
        match m & 0o170000 {
            0o100000 => EntryKind::File,
            0o040000 => EntryKind::Dir,
            0o120000 => EntryKind::Symlink,
            _ => EntryKind::Other,
        }
    } else {
        EntryKind::File
    };
    Member {
        index,
        name: e.name.as_bytes().to_vec(),
        kind,
        size: e.size,
        mtime: e
            .has_last_modified_date
            .then(|| nt_to_time(e.last_modified_date)),
        mode: mode.map(|m| m & 0o777),
        encrypted,
        link: None,
    }
}

impl ArchiveBackend for SevenZBackend {
    fn read(
        &self,
        archive: &Path,
        cancel: &dyn Cancel,
        visit: &mut dyn FnMut(&Member, &mut dyn Read) -> io::Result<Flow>,
    ) -> io::Result<()> {
        // Every read of the file checks `cancel` (headers and packed data).
        let f = BufReader::new(Guarded::new(File::open(archive)?, cancel));
        let mut r =
            ArchiveReader::new_with_memory_limit(f, Password::empty(), self.memory_limit / 1024)
                .map_err(err)?;
        if (0..r.archive().files.len()).any(|i| r.archive().is_file_encrypted(i)) {
            return Err(crate::unsupported(
                "encrypted 7z archives are not supported",
            ));
        }
        r.set_thread_count(1);
        // The library hands the members out by block (empty ones last), not
        // in the order of its list: the index is the entry's position in
        // that list, found by its address (the list does not move while
        // the entries are read).
        let base = r.archive().files.as_ptr() as usize;
        let count = r.archive().files.len();
        let size = std::mem::size_of::<ArchiveEntry>().max(1);
        let mut failure: Option<io::Error> = None;
        let res = r.for_each_entries_with_decision(|entry, data| {
            let addr = entry as *const ArchiveEntry as usize;
            let index = match addr.checked_sub(base) {
                Some(off) if off % size == 0 && off / size < count => off / size,
                _ => {
                    failure = Some(corrupt("7z: member outside the list"));
                    return Err(Error::Other("stopped".into()));
                }
            };
            let m = member_of(index, entry, false);
            let mut guarded = Damaged(data);
            match visit(&m, &mut guarded) {
                Ok(Flow::Continue) => Ok(EntryDecision::Continue),
                Ok(Flow::Stop) => Ok(EntryDecision::Stop),
                Err(e) => {
                    failure = Some(e);
                    Err(Error::Other("stopped".into()))
                }
            }
        });
        if let Some(e) = failure {
            return Err(e);
        }
        res.map_err(err)
    }

    fn list(
        &self,
        archive: &Path,
        cancel: &dyn Cancel,
        visit: &mut dyn FnMut(&Member) -> io::Result<Flow>,
    ) -> io::Result<()> {
        let mut f = BufReader::new(Guarded::new(File::open(archive)?, cancel));
        let a =
            Archive::read_with_memory_limit(&mut f, &Password::empty(), self.memory_limit / 1024)
                .map_err(err)?;
        for (i, e) in a.files.iter().enumerate() {
            if visit(&member_of(i, e, a.is_file_encrypted(i)))? == Flow::Stop {
                break;
            }
        }
        Ok(())
    }

    fn cheap_listing(&self) -> bool {
        true
    }

    fn write<'a>(
        &self,
        out: File,
        sources: &[Source],
        open: &mut SourceOpen<'a>,
    ) -> io::Result<()> {
        let mut w = ArchiveWriter::new(BufWriter::new(out)).map_err(err)?;
        for s in sources {
            let name = std::str::from_utf8(&s.name)
                .map_err(|_| crate::unsupported("7z: name is not UTF-8"))?;
            let mut e = if s.is_dir {
                ArchiveEntry::new_directory(name)
            } else {
                ArchiveEntry::new_file(name)
            };
            if let Ok(t) = NtTime::try_from(s.mtime) {
                e.last_modified_date = t;
                e.has_last_modified_date = true;
            }
            e.has_windows_attributes = true;
            let dos = if s.is_dir { 0x10 } else { 0x20 };
            let ifmt = if s.is_dir { 0o040000 } else { 0o100000 };
            e.windows_attributes = dos | 0x8000 | ((ifmt | (s.mode & 0o777)) << 16);
            let reader = open(s)?;
            let mut failure: Option<io::Error> = None;
            let res = {
                let tracked = Tracked {
                    inner: reader,
                    failure: &mut failure,
                };
                if s.is_dir {
                    w.push_archive_entry::<&[u8]>(e, None).map(|_| ())
                } else {
                    w.push_archive_entry(e, Some(tracked)).map(|_| ())
                }
            };
            if let Some(e) = failure {
                return Err(e);
            }
            res.map_err(err)?;
        }
        let bw = w.finish()?;
        let f = bw.into_inner().map_err(|e| e.into_error())?;
        f.sync_all()
    }
}

/// Keeps the source's own error (e.g. a cancellation), which the library
/// would otherwise wrap into its error type.
struct Tracked<'f, 'a> {
    inner: Box<dyn Read + 'a>,
    failure: &'f mut Option<io::Error>,
}

impl Read for Tracked<'_, '_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.inner.read(buf) {
            Ok(n) => Ok(n),
            Err(e) => {
                let copy = io::Error::new(e.kind(), e.to_string());
                *self.failure = Some(e);
                Err(copy)
            }
        }
    }
}

/// Decoder errors while reading a member are a damaged archive.
struct Damaged<'r>(&'r mut dyn Read);

impl Read for Damaged<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf).map_err(|e| {
            if ArchiveError::of(&e).is_some() {
                e
            } else {
                corrupt(e)
            }
        })
    }
}
