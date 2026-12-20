// SPDX-License-Identifier: GPL-3.0-or-later

//! TAR backend (`tar` crate) with gzip (`flate2`), xz (`lzma-rust2`) and
//! bzip2 (`bzip2` with the pure-Rust libbz2-rs) compression.
//!
//! Reading uses the library's *raw* entries: GNU long names, long link
//! names and pax headers are handled here, so their size is capped
//! (`MAX_META`) instead of being read into memory whatever the header
//! claims. Only the pax `path` and `mtime` keys are used; the link name of a hard
//! link (header or GNU long link) is passed on. A member whose
//! data ends early is a damaged archive. (A plain TAR cut off exactly at a
//! member boundary cannot be told from a complete one.)

use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ::tar::{Archive, Builder, EntryType, Header};

use crate::{
    corrupt, ArchiveBackend, ArchiveError, Cancel, EntryKind, Flow, Format, Guarded, Member,
    Source, SourceOpen, MEMORY_LIMIT,
};

/// Largest GNU long name / pax header accepted.
const MAX_META: u64 = 1024 * 1024;

pub(crate) struct TarBackend(pub(crate) Format);

/// True if `head` starts with a valid TAR header block (ustar magic or a
/// correct header checksum).
pub(crate) fn is_tar_header(head: &[u8]) -> bool {
    if head.len() < 512 {
        return false;
    }
    let h = &head[..512];
    if h.iter().all(|&b| b == 0) {
        return false;
    }
    if &h[257..262] == b"ustar" {
        return true;
    }
    // Old (v7) header: check the checksum.
    let field = &h[148..156];
    let text: Vec<u8> = field
        .iter()
        .copied()
        .take_while(|&b| b != 0)
        .filter(|b| *b != b' ')
        .collect();
    let Ok(s) = std::str::from_utf8(&text) else {
        return false;
    };
    let Ok(want) = u32::from_str_radix(s, 8) else {
        return false;
    };
    let sum: u32 = h
        .iter()
        .enumerate()
        .map(|(i, &b)| {
            if (148..156).contains(&i) {
                32
            } else {
                u32::from(b)
            }
        })
        .sum();
    sum == want
}

/// The decompressing reader for `format`.
pub(crate) fn decoder<'a, R: BufRead + 'a>(format: Format, r: R) -> io::Result<Box<dyn Read + 'a>> {
    Ok(match format {
        Format::Tar => Box::new(r),
        Format::TarGz => Box::new(flate2::bufread::MultiGzDecoder::new(r)),
        Format::TarXz => Box::new(lzma_rust2::XzReader::new_mem_limit(
            r,
            true,
            (MEMORY_LIMIT / 1024) as u32,
        )),
        Format::TarBz2 => Box::new(bzip2::bufread::MultiBzDecoder::new(r)),
        _ => return Err(crate::unsupported("not a TAR format")),
    })
}

/// Errors of the archive data that are not ours become "damaged".
fn damaged(e: io::Error) -> io::Error {
    if ArchiveError::of(&e).is_some() {
        e
    } else {
        corrupt(e)
    }
}

fn read_capped(r: &mut dyn Read, what: &str) -> io::Result<Vec<u8>> {
    let mut v = Vec::new();
    r.take(MAX_META + 1).read_to_end(&mut v).map_err(damaged)?;
    if v.len() as u64 > MAX_META {
        return Err(corrupt(format!("{what} too long")));
    }
    Ok(v)
}

fn trim_nul(mut v: Vec<u8>) -> Vec<u8> {
    while v.last() == Some(&0) {
        v.pop();
    }
    v
}

/// Pax records `"<len> <key>=<value>\n"`: the `path` and `mtime` values.
fn parse_pax(data: &[u8]) -> io::Result<(Option<Vec<u8>>, Option<SystemTime>)> {
    let (mut path, mut mtime) = (None, None);
    let mut rest = data;
    while !rest.is_empty() {
        let sp = rest
            .iter()
            .position(|&b| b == b' ')
            .ok_or_else(|| corrupt("bad pax record"))?;
        let len: usize = std::str::from_utf8(&rest[..sp])
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| corrupt("bad pax record length"))?;
        if len <= sp + 1 || len > rest.len() || rest[len - 1] != b'\n' {
            return Err(corrupt("bad pax record length"));
        }
        let rec = &rest[sp + 1..len - 1];
        let eq = rec
            .iter()
            .position(|&b| b == b'=')
            .ok_or_else(|| corrupt("bad pax record"))?;
        let (key, value) = (&rec[..eq], &rec[eq + 1..]);
        match key {
            b"path" => path = Some(value.to_vec()),
            b"mtime" => {
                let secs = std::str::from_utf8(value)
                    .ok()
                    .and_then(|s| s.split('.').next())
                    .and_then(|s| s.parse::<i64>().ok());
                mtime = secs.and_then(secs_to_time);
            }
            _ => {}
        }
        rest = &rest[len..];
    }
    Ok((path, mtime))
}

/// Seconds since 1970 as a time; `None` if out of the representable range.
fn secs_to_time(s: i64) -> Option<SystemTime> {
    let d = Duration::from_secs(s.unsigned_abs());
    if s >= 0 {
        UNIX_EPOCH.checked_add(d)
    } else {
        UNIX_EPOCH.checked_sub(d)
    }
}

/// Reads exactly `left` bytes; an early end is a damaged archive.
struct Exact<'r> {
    inner: &'r mut dyn Read,
    left: u64,
}

impl Read for Exact<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 || buf.is_empty() {
            return Ok(0);
        }
        let want = buf.len().min(self.left.min(usize::MAX as u64) as usize);
        let n = self.inner.read(&mut buf[..want]).map_err(damaged)?;
        if n == 0 {
            return Err(corrupt("member data cut off"));
        }
        self.left -= n as u64;
        Ok(n)
    }
}

impl ArchiveBackend for TarBackend {
    fn read(
        &self,
        archive: &Path,
        cancel: &dyn Cancel,
        visit: &mut dyn FnMut(&Member, &mut dyn Read) -> io::Result<Flow>,
    ) -> io::Result<()> {
        // Both the compressed input and the decompressed stream check
        // `cancel` on every read: a long member is interruptible.
        let f = BufReader::new(Guarded::new(File::open(archive)?, cancel));
        let mut ar = Archive::new(Guarded::new(decoder(self.0, f)?, cancel));
        let entries = ar.entries().map_err(damaged)?.raw(true);
        let mut long_name: Option<Vec<u8>> = None;
        let mut long_link: Option<Vec<u8>> = None;
        let mut pax: Option<(Option<Vec<u8>>, Option<SystemTime>)> = None;
        let mut index = 0usize;
        for entry in entries {
            let mut entry = entry.map_err(damaged)?;
            let ty = entry.header().entry_type();
            match ty {
                EntryType::GNULongName => {
                    long_name = Some(trim_nul(read_capped(&mut entry, "long name")?));
                    continue;
                }
                EntryType::GNULongLink => {
                    long_link = Some(trim_nul(read_capped(&mut entry, "long link name")?));
                    continue;
                }
                EntryType::XHeader => {
                    let data = read_capped(&mut entry, "pax header")?;
                    pax = Some(parse_pax(&data)?);
                    continue;
                }
                EntryType::XGlobalHeader => {
                    read_capped(&mut entry, "pax global header")?;
                    continue;
                }
                _ => {}
            }
            let (pax_path, pax_mtime) = pax.take().unwrap_or((None, None));
            let name = pax_path
                .or(long_name.take())
                .unwrap_or_else(|| entry.path_bytes().into_owned());
            let header = entry.header();
            let mut kind = match ty {
                EntryType::Regular | EntryType::Continuous => EntryKind::File,
                EntryType::Directory => EntryKind::Dir,
                EntryType::Symlink => EntryKind::Symlink,
                EntryType::Link => EntryKind::Hardlink,
                _ => EntryKind::Other,
            };
            // Old archives mark directories with a trailing slash only.
            if kind == EntryKind::File && name.ends_with(b"/") {
                kind = EntryKind::Dir;
            }
            let size = header.entry_size().map_err(damaged)?;
            let mtime = pax_mtime.or_else(|| {
                header
                    .mtime()
                    .ok()
                    .and_then(|s| secs_to_time(i64::try_from(s).ok()?))
            });
            let link = long_link
                .take()
                .or_else(|| entry.link_name_bytes().map(|l| l.into_owned()));
            let mode = header.mode().ok().map(|m| m & 0o777);
            let member = Member {
                index,
                name,
                kind,
                size: if kind == EntryKind::File { size } else { 0 },
                mtime,
                mode,
                encrypted: false,
                link: if kind == EntryKind::Hardlink {
                    link
                } else {
                    None
                },
            };
            let flow = if kind == EntryKind::File {
                let mut data = Exact {
                    inner: &mut entry,
                    left: size,
                };
                visit(&member, &mut data)?
            } else {
                visit(&member, &mut io::empty())?
            };
            if flow == Flow::Stop {
                break;
            }
            index += 1;
        }
        Ok(())
    }

    fn cheap_listing(&self) -> bool {
        false
    }

    fn write<'a>(
        &self,
        out: File,
        sources: &[Source],
        open: &mut SourceOpen<'a>,
    ) -> io::Result<()> {
        let w = BufWriter::new(out);
        let w = match self.0 {
            Format::Tar => write_tar(w, sources, open)?,
            Format::TarGz => {
                let enc = flate2::write::GzEncoder::new(w, flate2::Compression::default());
                write_tar(enc, sources, open)?.finish()?
            }
            Format::TarXz => {
                let enc = lzma_rust2::XzWriter::new(w, lzma_rust2::XzOptions::with_preset(6))?;
                write_tar(enc, sources, open)?.finish()?
            }
            Format::TarBz2 => {
                let enc = bzip2::write::BzEncoder::new(w, bzip2::Compression::default());
                write_tar(enc, sources, open)?.finish()?
            }
            _ => return Err(crate::unsupported("not a TAR format")),
        };
        let f = w.into_inner().map_err(|e| e.into_error())?;
        f.sync_all()
    }
}

fn write_tar<'a, W: Write>(w: W, sources: &[Source], open: &mut SourceOpen<'a>) -> io::Result<W> {
    let mut b = Builder::new(w);
    for s in sources {
        let mut h = Header::new_gnu();
        let secs = s
            .mtime
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        h.set_mtime(secs);
        h.set_mode(s.mode & 0o777);
        let path = Path::new(std::ffi::OsStr::from_bytes(&s.name));
        let mut reader = open(s)?;
        if s.is_dir {
            h.set_entry_type(EntryType::Directory);
            h.set_size(0);
            b.append_data(&mut h, path, io::empty())?;
        } else {
            h.set_entry_type(EntryType::Regular);
            h.set_size(s.size);
            b.append_data(&mut h, path, &mut reader)?;
        }
    }
    b.into_inner()
}
