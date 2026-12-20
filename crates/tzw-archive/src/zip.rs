// SPDX-License-Identifier: GPL-3.0-or-later

//! ZIP backend (`zip` crate, Deflate via `flate2`/miniz_oxide).
//!
//! Times: the extended timestamp extra field (UTC seconds) is written and
//! preferred when reading; otherwise the DOS time (two-second steps, local
//! time) is used. Names are written as raw bytes (the UTF-8 flag is set by
//! the library for valid UTF-8 names).

use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, Write};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ::zip::result::ZipError;
use ::zip::write::{FileOptions, SimpleFileOptions};
use ::zip::{CompressionMethod, DateTime, ExtraField, ZipArchive, ZipWriter};

use crate::{
    corrupt, ArchiveBackend, Cancel, EntryKind, Flow, Guarded, Member, Source, SourceOpen,
};

pub(crate) struct ZipBackend;

fn zip_err(e: ZipError) -> io::Error {
    match e {
        ZipError::Io(e) => e,
        ZipError::UnsupportedArchive(m) => crate::unsupported(format!("ZIP: {m}")),
        ZipError::CompressionMethodNotSupported(n) => {
            crate::unsupported(format!("ZIP: compression method {n} not supported"))
        }
        other => corrupt(other),
    }
}

const S_IFMT: u32 = 0o170000;
const S_IFLNK: u32 = 0o120000;
const S_IFREG: u32 = 0o100000;
const S_IFDIR: u32 = 0o040000;

/// Local DOS time to `SystemTime` (mktime with the local time zone).
fn dos_time(dt: DateTime) -> Option<SystemTime> {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = i32::from(dt.year()) - 1900;
    tm.tm_mon = i32::from(dt.month()) - 1;
    tm.tm_mday = i32::from(dt.day());
    tm.tm_hour = i32::from(dt.hour());
    tm.tm_min = i32::from(dt.minute());
    tm.tm_sec = i32::from(dt.second());
    tm.tm_isdst = -1;
    let t = unsafe { libc::mktime(&mut tm) };
    if t < 0 {
        return None;
    }
    Some(UNIX_EPOCH + Duration::from_secs(t as u64))
}

/// `SystemTime` to a local DOS time (clamped to 1980..2107).
fn to_dos_time(t: SystemTime) -> DateTime {
    let secs = t
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as libc::time_t)
        .unwrap_or(0);
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() {
        return DateTime::default();
    }
    let year = (tm.tm_year + 1900).clamp(1980, 2107) as u16;
    DateTime::from_date_and_time(
        year,
        (tm.tm_mon + 1) as u8,
        tm.tm_mday as u8,
        tm.tm_hour as u8,
        tm.tm_min as u8,
        tm.tm_sec.min(59) as u8,
    )
    .unwrap_or_default()
}

impl ArchiveBackend for ZipBackend {
    fn read(
        &self,
        archive: &Path,
        cancel: &dyn Cancel,
        visit: &mut dyn FnMut(&Member, &mut dyn Read) -> io::Result<Flow>,
    ) -> io::Result<()> {
        // Every read of the file checks `cancel` (central directory and
        // member data alike).
        let f = BufReader::new(Guarded::new(File::open(archive)?, cancel));
        let mut z = ZipArchive::new(f).map_err(zip_err)?;
        for i in 0..z.len() {
            let member = {
                let raw = z.by_index_raw(i).map_err(zip_err)?;
                let mode = raw.unix_mode();
                let kind = if raw.is_dir() {
                    EntryKind::Dir
                } else if mode.is_some_and(|m| m & S_IFMT == S_IFLNK) || raw.is_symlink() {
                    EntryKind::Symlink
                } else if mode.is_some_and(|m| m & S_IFMT != 0 && m & S_IFMT != S_IFREG) {
                    EntryKind::Other
                } else {
                    EntryKind::File
                };
                let ext = raw.extra_data_fields().find_map(|f| match f {
                    ExtraField::ExtendedTimestamp(ts) => ts.mod_time(),
                    _ => None,
                });
                let mtime = match ext {
                    Some(s) => Some(UNIX_EPOCH + Duration::from_secs(u64::from(s))),
                    None => raw.last_modified().and_then(dos_time),
                };
                Member {
                    index: i,
                    name: raw.name_raw().to_vec(),
                    kind,
                    size: raw.size(),
                    mtime,
                    mode: mode.map(|m| m & 0o777),
                    encrypted: raw.encrypted(),
                    link: None,
                }
            };
            let flow = if member.kind == EntryKind::File && !member.encrypted {
                let mut data = z.by_index(i).map_err(zip_err)?;
                visit(&member, &mut data)?
            } else {
                visit(&member, &mut io::empty())?
            };
            if flow == Flow::Stop {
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
        let mut z = ZipWriter::new(BufWriter::new(out));
        for s in sources {
            let mut opts: FileOptions<'_, '_, _> = SimpleFileOptions::default()
                .last_modified_time(to_dos_time(s.mtime))
                .large_file(s.size >= 0xFFFF_FFFF);
            opts = if s.is_dir {
                opts.compression_method(CompressionMethod::Stored)
                    .unix_permissions(S_IFDIR | s.mode)
            } else {
                opts.compression_method(CompressionMethod::Deflated)
                    .unix_permissions(S_IFREG | s.mode)
            };
            let mut full = opts.into_full_options();
            if let Ok(d) = s.mtime.duration_since(UNIX_EPOCH) {
                if let Ok(secs) = u32::try_from(d.as_secs()) {
                    full = full
                        .with_extended_timestamp(Some(secs), None, None)
                        .map_err(zip_err)?;
                }
            }
            let mut name = s.name.clone();
            if s.is_dir {
                name.push(b'/');
            }
            let mut reader = open(s)?;
            z.start_file_with_options(full.name(&name))
                .map_err(zip_err)?;
            if !s.is_dir {
                io::copy(&mut reader, &mut z)?;
            }
        }
        let mut w = z.finish().map_err(zip_err)?;
        w.flush()?;
        let mut f = w.into_inner().map_err(|e| e.into_error())?;
        f.flush()?;
        f.sync_all()?;
        let _ = f.stream_position();
        Ok(())
    }
}
