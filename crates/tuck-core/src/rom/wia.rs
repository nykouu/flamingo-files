// SPDX-License-Identifier: GPL-3.0-or-later
//! Dolphin's WIA and RVZ disc images, read as the disc they hold: enough of
//! a GameCube disc to find its files (its banner). The format as Dolphin's
//! docs/WiaAndRvz.md describes it, read here from that description:
//!
//! - a file head (0x48 bytes) and a disc struct after it, big-endian: the
//!   compression, the chunk size, the disc's first 0x80 bytes, and where the
//!   raw data table and the group table are (each compressed with the
//!   image's own compression);
//! - raw data entries: a stretch of the disc (from a 0x8000 boundary) kept in
//!   consecutive groups of `chunk_size` bytes;
//! - groups: where their bytes are (offset / 4) and how many; RVZ marks the
//!   compressed ones with the top bit of the size, and a packed size other
//!   than 0 means RVZ's packing inside: runs of data, and runs of junk that
//!   Dolphin makes again from a seed (left zeros here: a banner or a file
//!   table is never junk).
//!
//! Wii discs (partitions, encrypted) and WIA's "purge" compression are not
//! read: None.

use std::io::Read;

use super::source::Source;
use super::{be32, take, upto};

fn be64(b: &[u8], at: usize) -> u64 {
    u64::from(be32(b, at)) << 32 | u64::from(be32(b, at + 4))
}

/// (a table longer than this is no image's)
const MAX_ENTRIES: u32 = 1 << 22;

#[derive(Clone, Copy, PartialEq)]
enum Packing {
    None,
    Bzip2,
    Lzma,
    Lzma2,
    Zstd,
}

pub struct Wia<'a> {
    of: &'a mut dyn Source,
    rvz: bool,
    packing: Packing,
    /// LZMA's and LZMA2's properties
    props: Vec<u8>,
    chunk: u64,
    len: u64,
    /// the disc's first 0x80 bytes
    head: Vec<u8>,
    /// (disc offset, its size, first group, how many)
    raw: Vec<(u64, u64, u32, u32)>,
    /// (offset in the file, bytes, compressed, RVZ's packed size)
    groups: Vec<(u64, u32, bool, u32)>,
    last: Option<(usize, Vec<u8>)>,
}

impl<'a> Wia<'a> {
    pub fn open(of: &'a mut dyn Source) -> Option<Self> {
        let h = take(of, 0, 0x48)?;
        let rvz = match &h[..4] {
            b"RVZ\x01" => true,
            b"WIA\x01" => false,
            _ => return None,
        };
        let disc_size = be32(&h, 0x0C) as usize;
        let d = take(of, 0x48, disc_size.clamp(0xDC, 0x1000))?;
        // GameCube only (Wii's partitions are encrypted, kept apart)
        if be32(&d, 0) != 1 {
            return None;
        }
        let packing = match be32(&d, 4) {
            0 => Packing::None,
            2 => Packing::Bzip2,
            3 => Packing::Lzma,
            4 => Packing::Lzma2,
            5 if rvz => Packing::Zstd,
            _ => return None,
        };
        let chunk = u64::from(be32(&d, 0x0C));
        if !(0x8000..=1 << 26).contains(&chunk) {
            return None;
        }
        let props_len = (d[0xD4] as usize).min(7);
        let props = d[0xD5..0xD5 + props_len].to_vec();
        let head = d[0x10..0x90].to_vec();
        let mut w = Wia { of, rvz, packing, props, chunk, len: be64(&h, 0x24), head, raw: Vec::new(), groups: Vec::new(), last: None };

        let (n_raw, raw_at, raw_size) = (be32(&d, 0xB4), be64(&d, 0xB8), be32(&d, 0xC0));
        let (n_groups, groups_at, groups_size) = (be32(&d, 0xC4), be64(&d, 0xC8), be32(&d, 0xD0));
        if n_raw > MAX_ENTRIES || n_groups > MAX_ENTRIES {
            return None;
        }
        let raw = w.table(raw_at, raw_size, n_raw as usize * 0x18)?;
        w.raw = raw
            .as_chunks::<0x18>()
            .0
            .iter()
            .map(|e| (be64(e, 0), be64(e, 8), be32(e, 0x10), be32(e, 0x14)))
            .collect();
        let size = if rvz { 12 } else { 8 };
        let g = w.table(groups_at, groups_size, n_groups as usize * size)?;
        w.groups = g
            .chunks_exact(size)
            .map(|e| {
                let n = be32(e, 4);
                if rvz {
                    (u64::from(be32(e, 0)) << 2, n & 0x7FFF_FFFF, n >> 31 == 1, be32(e, 8))
                } else {
                    (u64::from(be32(e, 0)) << 2, n, w.packing != Packing::None, 0)
                }
            })
            .collect();
        Some(w)
    }

    /// A table: `size` bytes at `at`, unpacked to `want`
    fn table(&mut self, at: u64, size: u32, want: usize) -> Option<Vec<u8>> {
        let b = take(self.of, at, size as usize)?;
        let mut out = if self.packing == Packing::None { b } else { self.unpack(&b, want)? };
        if out.len() < want {
            return None;
        }
        out.truncate(want);
        Some(out)
    }

    fn unpack(&self, b: &[u8], most: usize) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let most = most as u64;
        let ok = match self.packing {
            Packing::None => {
                out = b.to_vec();
                true
            }
            Packing::Zstd => zstd::stream::read::Decoder::new(b).ok()?.take(most).read_to_end(&mut out).is_ok(),
            Packing::Bzip2 => bzip2::read::BzDecoder::new(b).take(most).read_to_end(&mut out).is_ok(),
            Packing::Lzma | Packing::Lzma2 => {
                let mut f = liblzma::stream::Filters::new();
                if self.packing == Packing::Lzma {
                    f.lzma1_properties(&self.props).ok()?;
                } else {
                    f.lzma2_properties(&self.props).ok()?;
                }
                let s = liblzma::stream::Stream::new_raw_decoder(&f).ok()?;
                liblzma::read::XzDecoder::new_stream(b, s).take(most).read_to_end(&mut out).is_ok()
            }
        };
        // (a stream cut short still gives what it had)
        (ok || !out.is_empty()).then_some(out)
    }

    /// Group `i`'s bytes, as the disc has them (`chunk` of them)
    fn group(&mut self, i: usize) -> Option<&[u8]> {
        if self.last.as_ref().is_none_or(|(k, _)| *k != i) {
            let (at, n, packed, rvz_size) = *self.groups.get(i)?;
            let mut b = if n == 0 { Vec::new() } else { upto(self.of, at, n as usize) };
            if packed && !b.is_empty() {
                b = self.unpack(&b, if rvz_size > 0 { rvz_size as usize } else { self.chunk as usize })?;
            }
            if self.rvz && rvz_size > 0 {
                b = unpack_rvz(&b, self.chunk as usize);
            }
            b.resize(self.chunk as usize, 0);
            self.last = Some((i, b));
        }
        self.last.as_ref().map(|(_, b)| b.as_slice())
    }

    /// The byte at `p` of the disc lies in which group, and where in it
    fn locate(&self, p: u64) -> Option<(usize, usize, u64)> {
        for &(off, size, first, n) in &self.raw {
            // (each stretch starts at a 0x8000 boundary)
            let start = off - off % 0x8000;
            let end = off + size;
            if p >= start && p < end {
                let k = (p - start) / self.chunk;
                if k >= u64::from(n) {
                    return None;
                }
                let inside = (p - start) % self.chunk;
                let left = (self.chunk - inside).min(end - p);
                return Some((first as usize + k as usize, inside as usize, left));
            }
        }
        None
    }
}

/// RVZ's packing: runs of a 4-byte size, then that many bytes of data, or,
/// with the size's top bit, a junk run (its 68-byte seed): zeros here
fn unpack_rvz(b: &[u8], chunk: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(chunk);
    let mut i = 0;
    while i + 4 <= b.len() && out.len() < chunk {
        let n = be32(b, i);
        i += 4;
        let size = (n & 0x7FFF_FFFF) as usize;
        if n >> 31 == 1 {
            i += 68;
            out.resize(out.len() + size, 0);
        } else {
            let end = (i + size).min(b.len());
            out.extend_from_slice(&b[i..end]);
            i = end;
        }
    }
    out
}

impl Source for Wia<'_> {
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> usize {
        let mut n = 0;
        while n < buf.len() && at + (n as u64) < self.len {
            let p = at + n as u64;
            let left = buf.len() - n;
            // (the first 0x80 bytes are kept in the disc struct)
            if p < 0x80 {
                let k = ((0x80 - p) as usize).min(left);
                buf[n..n + k].copy_from_slice(&self.head[p as usize..p as usize + k]);
                n += k;
                continue;
            }
            let Some((g, inside, rest)) = self.locate(p) else {
                // (in no stretch: not kept, zeros)
                buf[n] = 0;
                n += 1;
                continue;
            };
            let Some(b) = self.group(g) else { break };
            let k = (rest as usize).min(left).min(b.len() - inside);
            buf[n..n + k].copy_from_slice(&b[inside..inside + k]);
            n += k;
        }
        n
    }
    fn len(&self) -> u64 {
        self.len
    }
}
