// SPDX-License-Identifier: GPL-3.0-or-later

//! TAR backend (`tar` crate) with gzip (`flate2`), xz (`lzma-rust2`) and
//! bzip2 (`bzip2` with the pure-Rust libbz2-rs) compression.
//!
//! Reading steps from header to header here ([`Blocks`]) and uses the
//! library only to decode a header block. Its iterator does not fit: raw
//! entries take the position of the next header from the size field alone (a
//! pax `size` cannot be given to them), and the processed ones read GNU long
//! names and pax headers into memory whatever size the header claims. Here
//! those are capped (`MAX_META`). Only the pax `path`, `mtime` and `size` keys
//! are used, and `GNU.sparse.*` to recognise sparse files (listed, never
//! extracted); the link name of a hard link (header or GNU long link) is
//! passed on. A member whose data ends early is a damaged archive. (A plain
//! TAR cut off exactly at a member boundary cannot be told from a complete one.)

use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ::tar::{Builder, EntryType, Header};

use crate::{
    corrupt, ArchiveBackend, ArchiveError, Cancel, EntryKind, Flow, Format, Guarded, Member,
    Source, SourceOpen, CHUNK, MEMORY_LIMIT,
};

/// Largest GNU long name / pax header accepted.
const MAX_META: u64 = 1024 * 1024;

/// Most extension blocks accepted for the map of one GNU sparse member:
/// 64 MiB, room for 2.7 million pieces of data. They are read past, never
/// kept, so this is far above `MAX_META`: big, much fragmented disk images
/// are real.
const MAX_SPARSE_BLOCKS: usize = 128 * 1024;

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

/// The records of a pax header that are used.
#[derive(Debug, Default, PartialEq)]
struct Pax {
    path: Option<Vec<u8>>,
    mtime: Option<SystemTime>,
    size: Option<u64>,
    /// Any `GNU.sparse.*` record: a sparse file of GNU tar in the pax formats
    /// 0.0, 0.1 or 1.0. The member's data is not the content of the file.
    sparse: bool,
    /// Its real name (`GNU.sparse.name`; in 0.1 and 1.0 the header has a
    /// made-up one). It counts before `path`, as in GNU tar.
    sparse_name: Option<Vec<u8>>,
}

/// A pax `size` value: decimal digits only, at most `i64::MAX` (no file is
/// larger). Anything else is an error: with a wrong size the data of the
/// member would be taken for the headers of the next ones.
fn pax_size(value: &[u8]) -> io::Result<u64> {
    std::str::from_utf8(value)
        .ok()
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|&n| i64::try_from(n).is_ok())
        .ok_or_else(|| corrupt("bad pax size"))
}

/// Links, devices, directories and FIFOs (types 1 to 6): their size field
/// says nothing about data after the header, some programs fill it in all the
/// same. GNU tar ignores it too; only a pax `size` gives them data.
fn no_data(ty: EntryType) -> bool {
    use EntryType::{Block, Char, Directory, Fifo, Link, Symlink};
    matches!(ty, Link | Symlink | Char | Block | Directory | Fifo)
}

/// The size of the data after a header by its size field: octal, or base-256 (GNU) up to `i64::MAX`
/// like a pax size. The library decodes only the last 8 bytes of a base-256
/// field, so a negative or larger value must be recognised here. The field
/// must be readable; it may be blank for the types without data.
fn size_field(h: &Header) -> io::Result<u64> {
    let no_data = no_data(h.entry_type());
    let blank = |b: &u8| matches!(b, 0 | b' ');
    if no_data && h.as_bytes()[124..136].iter().all(blank) {
        return Ok(0);
    }
    let size = h.entry_size().map_err(damaged)?;
    let head = &h.as_bytes()[124..128];
    let binary = head[0] & 0x80 != 0;
    if (binary && head != [0x80, 0, 0, 0]) || i64::try_from(size).is_err() {
        return Err(corrupt("bad size field"));
    }
    Ok(if no_data { 0 } else { size })
}

/// Pax records `"<len> <key>=<value>\n"`: the `path`, `mtime` and `size`
/// values. Of several records with one key the last one counts. A NUL where
/// a record would start ends them (padding; GNU tar, Python and 7-Zip stop
/// there too).
fn parse_pax(data: &[u8]) -> io::Result<Pax> {
    let mut pax = Pax::default();
    let mut rest = data;
    while rest.first().is_some_and(|&b| b != 0) {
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
            b"path" => pax.path = Some(value.to_vec()),
            b"mtime" => {
                let secs = std::str::from_utf8(value)
                    .ok()
                    .and_then(|s| s.split('.').next())
                    .and_then(|s| s.parse::<i64>().ok());
                pax.mtime = secs.and_then(secs_to_time);
            }
            b"size" => pax.size = Some(pax_size(value)?),
            b"GNU.sparse.name" => pax.sparse_name = Some(value.to_vec()),
            _ => {}
        }
        pax.sparse |= key.starts_with(b"GNU.sparse.");
        rest = &rest[len..];
    }
    Ok(pax)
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

/// Bytes of a TAR block; headers and data start at a multiple of it.
const BLOCK: usize = 512;

/// The blocks of a TAR stream, read strictly forwards.
struct Blocks<'a> {
    inner: Box<dyn Read + 'a>,
    /// For skipping data; no member size ever sets the size of a buffer.
    buf: Vec<u8>,
}

impl Blocks<'_> {
    /// Fills `block`; false if the stream ends before it, an error with
    /// `cut` if it ends inside.
    fn block(&mut self, block: &mut [u8; BLOCK], cut: &str) -> io::Result<bool> {
        let mut got = 0;
        while got < BLOCK {
            match self.inner.read(&mut block[got..]) {
                Ok(0) if got == 0 => return Ok(false),
                Ok(0) => return Err(corrupt(cut)),
                Ok(n) => got += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(damaged(e)),
            }
        }
        Ok(true)
    }

    /// The next header block, its checksum verified. `None` at the end: a
    /// block of zeros or the end of the stream at a block boundary.
    fn header(&mut self) -> io::Result<Option<Header>> {
        let mut h = Header::new_old();
        if !self.block(h.as_mut_bytes(), "header cut off")? {
            return Ok(None);
        }
        let b = h.as_bytes();
        if b.iter().all(|&b| b == 0) {
            return Ok(None);
        }
        // The checksum counts its own field as spaces.
        let sum: u32 = b[..148]
            .iter()
            .chain(&b[156..])
            .map(|&b| u32::from(b))
            .sum();
        if sum + 8 * 32 != h.cksum().map_err(damaged)? {
            return Err(corrupt("header checksum mismatch"));
        }
        Ok(Some(h))
    }

    /// Reads past the extension blocks of an old GNU sparse member (`S`):
    /// where its map has more than four entries it goes on between the
    /// header and the data, in blocks its size does not count.
    fn skip_sparse_map(&mut self, h: &Header) -> io::Result<()> {
        let sparse = h.entry_type() == EntryType::GNUSparse;
        let mut more = sparse && h.as_gnu().is_some_and(|g| g.isextended[0] != 0);
        let mut count = 0;
        while more {
            if count == MAX_SPARSE_BLOCKS {
                return Err(corrupt("sparse map too long"));
            }
            count += 1;
            let mut block = [0; BLOCK];
            if !self.block(&mut block, "sparse map cut off")? {
                return Err(corrupt("sparse map cut off"));
            }
            more = block[504] != 0;
        }
        Ok(())
    }

    /// The `size` data bytes of a member.
    fn data(&mut self, size: u64) -> Exact<'_> {
        Exact {
            inner: &mut *self.inner,
            left: size,
        }
    }

    /// Reads past `left` data bytes of a member of `size` bytes and past the
    /// padding of its last block.
    fn skip(&mut self, left: u64, size: u64) -> io::Result<()> {
        let block = BLOCK as u64;
        let pad = (block - size % block) % block;
        for left in [left, pad] {
            let mut data = Exact {
                inner: &mut *self.inner,
                left,
            };
            loop {
                match data.read(&mut self.buf) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(())
    }

    /// The data of a long name or pax header of `size` bytes.
    fn meta(&mut self, size: u64, what: &str) -> io::Result<Vec<u8>> {
        let v = read_capped(&mut self.data(size), what)?;
        self.skip(0, size)?;
        Ok(v)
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
        let mut blocks = Blocks {
            inner: Box::new(Guarded::new(decoder(self.0, f)?, cancel)),
            buf: vec![0; CHUNK],
        };
        let mut long_name: Option<Vec<u8>> = None;
        let mut long_link: Option<Vec<u8>> = None;
        let mut pax: Option<Pax> = None;
        let mut index = 0usize;
        while let Some(header) = blocks.header()? {
            let ty = header.entry_type();
            // For a member a pax `size` overrides it (below), but a field that
            // cannot be read is damage in any case.
            let field = size_field(&header)?;
            match ty {
                EntryType::GNULongName => {
                    long_name = Some(trim_nul(blocks.meta(field, "long name")?));
                    continue;
                }
                EntryType::GNULongLink => {
                    long_link = Some(trim_nul(blocks.meta(field, "long link name")?));
                    continue;
                }
                EntryType::XHeader => {
                    let new = parse_pax(&blocks.meta(field, "pax header")?)?;
                    // Programs disagree on whether the first one still
                    // counts; a size or a sparse file must not get lost
                    // silently.
                    if pax.is_some_and(|p| p.size.is_some() || p.sparse) {
                        return Err(corrupt("two pax headers for one member"));
                    }
                    pax = Some(new);
                    continue;
                }
                EntryType::XGlobalHeader => {
                    // Its records would hold for all following members (they
                    // are not used). One size for all of them makes no sense
                    // but other programs may apply it: it is refused,
                    // neither applied nor ignored. Damaged records are an
                    // error too: one of them may have been a size.
                    let data = blocks.meta(field, "pax global header")?;
                    if parse_pax(&data)?.size.is_some() {
                        return Err(corrupt("size in a pax global header"));
                    }
                    continue;
                }
                _ => {}
            }
            // A pax header is for the next member only: taken, not kept.
            let pax = pax.take().unwrap_or_default();
            let size = pax.size.unwrap_or(field);
            let name = pax
                .sparse_name
                .or(pax.path)
                .or(long_name.take())
                .unwrap_or_else(|| header.path_bytes().into_owned());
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
            // Like an old GNU sparse member (`S`): listed, not extracted.
            if kind == EntryKind::File && pax.sparse {
                kind = EntryKind::Other;
            }
            let mtime = pax.mtime.or_else(|| {
                header
                    .mtime()
                    .ok()
                    .and_then(|s| secs_to_time(i64::try_from(s).ok()?))
            });
            let link = long_link
                .take()
                .or_else(|| header.link_name_bytes().map(|l| l.into_owned()));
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
            // (The data of an `S` member starts after its map, but it is not
            // handed out.)
            let mut data = blocks.data(size);
            let flow = if kind == EntryKind::File {
                visit(&member, &mut data)?
            } else {
                visit(&member, &mut io::empty())?
            };
            let left = data.left;
            if flow == Flow::Stop {
                break;
            }
            blocks.skip_sparse_map(&header)?;
            blocks.skip(left, size)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks<'a>(inner: impl Read + 'a) -> Blocks<'a> {
        Blocks {
            inner: Box::new(inner),
            buf: vec![0; CHUNK],
        }
    }

    /// A header may claim any size: not more than `MAX_META` is read (else
    /// this would come to the end of the data).
    #[test]
    fn long_name_and_pax_data_are_read_only_up_to_the_cap() {
        let mut b = blocks(io::repeat(b'n').take(4 * MAX_META));
        let e = b.meta(1 << 40, "long name").unwrap_err();
        assert!(e.to_string().contains("long name too long"), "{e}");
    }

    /// A map of 128 Ki blocks is read past, one of more blocks is an error.
    #[test]
    fn sparse_map_is_read_only_up_to_the_cap() {
        let mut h = Header::new_gnu();
        h.set_entry_type(EntryType::GNUSparse);
        h.as_gnu_mut().unwrap().isextended[0] = 1;
        // `n` blocks that say "more", a last one that does not, one of data.
        let map = |n: u64| io::repeat(1).take(n * 512).chain(io::repeat(0).take(1024));
        let mut b = blocks(map(128 * 1024 - 1));
        b.skip_sparse_map(&h).unwrap();
        assert_eq!(io::copy(&mut b.inner, &mut io::sink()).unwrap(), 512);
        let e = blocks(map(128 * 1024)).skip_sparse_map(&h).unwrap_err();
        assert!(e.to_string().contains("sparse map too long"), "{e}");
    }

    fn record(key: &str, value: &str) -> Vec<u8> {
        let rest = format!(" {key}={value}\n");
        let len = (rest.len()..).find(|n| n.to_string().len() + rest.len() == *n);
        format!("{}{rest}", len.unwrap()).into_bytes()
    }

    fn size_of(value: &str) -> io::Result<Option<u64>> {
        parse_pax(&record("size", value)).map(|p| p.size)
    }

    #[test]
    fn pax_size_values() {
        assert_eq!(parse_pax(b"").unwrap(), Pax::default());
        assert_eq!(size_of("0").unwrap(), Some(0));
        assert_eq!(size_of("0005").unwrap(), Some(5));
        assert_eq!(size_of("8600000000").unwrap(), Some(8_600_000_000));
        let max = i64::MAX as u64;
        assert_eq!(size_of(&max.to_string()).unwrap(), Some(max));
        let over = (max + 1).to_string();
        let huge = "9".repeat(100);
        for bad in [
            "", "-1", "+1", " 1", "1 ", "1.0", "0x1", "junk", &over, &huge,
        ] {
            let e = size_of(bad).unwrap_err();
            assert!(e.to_string().contains("bad pax size"), "{bad:?}: {e}");
        }
        let e = parse_pax(b"10 size=\xff\n").unwrap_err();
        assert!(e.to_string().contains("bad pax size"), "{e}");
    }

    #[test]
    fn pax_last_record_of_a_key_counts() {
        let mut data = record("size", "5");
        data.extend(record("path", "a"));
        data.extend(record("size", "7"));
        data.extend(record("path", "b"));
        let pax = parse_pax(&data).unwrap();
        assert_eq!((pax.size, pax.path), (Some(7), Some(b"b".to_vec())));
        // A bad one is an error even if a good one follows.
        let mut data = record("size", "-5");
        data.extend(record("size", "7"));
        assert!(parse_pax(&data).is_err());
    }
}
