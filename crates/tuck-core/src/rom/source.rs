// SPDX-License-Identifier: GPL-3.0-or-later
//! Where a game's bytes come from: a file, a part of one, or an image packed
//! in one of the ways disc images are, read as if it were not.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::{le16, le32, le64, take, upto};

pub trait Source {
    /// Fill `buf` from `at`; how much there was
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> usize;
    fn len(&self) -> u64;
}

pub struct File {
    f: std::fs::File,
    len: u64,
}

impl File {
    pub fn open(path: &Path) -> Option<Self> {
        let f = std::fs::File::open(path).ok()?;
        let m = f.metadata().ok()?;
        m.is_file().then_some(Self { f, len: m.len() })
    }
}

fn fill(r: &mut impl Read, buf: &mut [u8]) -> usize {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    n
}

impl Source for File {
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> usize {
        if at >= self.len || self.f.seek(SeekFrom::Start(at)).is_err() {
            return 0;
        }
        fill(&mut self.f, buf)
    }
    fn len(&self) -> u64 {
        self.len
    }
}

/// Bytes already here
#[cfg(test)]
pub struct Bytes(pub Vec<u8>);

#[cfg(test)]
impl Source for Bytes {
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> usize {
        let at = (at as usize).min(self.0.len());
        let n = buf.len().min(self.0.len() - at);
        buf[..n].copy_from_slice(&self.0[at..at + n]);
        n
    }
    fn len(&self) -> u64 {
        self.0.len() as u64
    }
}

/// A part of another, from `start` on
pub struct Part<'a> {
    pub of: &'a mut dyn Source,
    pub start: u64,
}

impl Source for Part<'_> {
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> usize {
        self.start.checked_add(at).map_or(0, |p| self.of.read_at(p, buf))
    }
    fn len(&self) -> u64 {
        self.of.len().saturating_sub(self.start)
    }
}

/// A CD's raw sectors (2352 or 2448 bytes) read as their 2048 of data
pub struct Raw<'a> {
    pub of: &'a mut dyn Source,
    /// The size of a sector in the file, and where its data starts
    pub sector: u64,
    pub data: u64,
}

impl Source for Raw<'_> {
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> usize {
        let mut n = 0;
        while n < buf.len() {
            let p = at + n as u64;
            let inside = p % 2048;
            let k = ((2048 - inside) as usize).min(buf.len() - n);
            let from = p / 2048 * self.sector + self.data + inside;
            let got = self.of.read_at(from, &mut buf[n..n + k]);
            n += got;
            if got < k {
                break;
            }
        }
        n
    }
    fn len(&self) -> u64 {
        self.of.len() / self.sector * 2048
    }
}

/// An image in blocks, some packed or left out
pub struct Blocks<'a> {
    of: &'a mut dyn Source,
    size: u64,
    len: u64,
    /// Where each block is: (offset, bytes there, packed); no bytes: zeros
    at: Vec<(u64, u32, bool)>,
    last: Option<(usize, Vec<u8>)>,
}

/// (an index longer than this is no image's)
const MAX_BLOCKS: u64 = 1 << 24;

impl<'a> Blocks<'a> {
    /// The PSP's .cso (CISO): deflated sectors
    pub fn cso(of: &'a mut dyn Source) -> Option<Self> {
        let h = take(of, 0, 24)?;
        let (len, size, shift) = (le64(&h, 8), u64::from(le32(&h, 16)), h[21]);
        if &h[..4] != b"CISO" || !(512..=1 << 20).contains(&size) || shift > 16 {
            return None;
        }
        let n = len.div_ceil(size);
        if n == 0 || n > MAX_BLOCKS {
            return None;
        }
        let idx = take(of, 24, (n as usize + 1) * 4)?;
        let place = |i: usize| u64::from(le32(&idx, i * 4) & 0x7FFF_FFFF) << shift;
        let at = (0..n as usize)
            .map(|i| (place(i), place(i + 1).saturating_sub(place(i)).min(size * 2) as u32, le32(&idx, i * 4) >> 31 == 0))
            .collect();
        Some(Self { of, size, len, at, last: None })
    }

    /// Dolphin's .gcz
    pub fn gcz(of: &'a mut dyn Source) -> Option<Self> {
        let h = take(of, 0, 32)?;
        let (len, size, n) = (le64(&h, 16), u64::from(le32(&h, 24)), u64::from(le32(&h, 28)));
        if le32(&h, 0) != 0xB10B_C001 || !(512..=1 << 24).contains(&size) || n == 0 || n > MAX_BLOCKS {
            return None;
        }
        let idx = take(of, 32, n as usize * 8)?;
        let packed_len = le64(&h, 8);
        let base = 32 + n * 12;
        let place = |i: usize| if (i as u64) < n { le64(&idx, i * 8) & !(1 << 63) } else { packed_len };
        let at = (0..n as usize)
            .map(|i| (base + place(i), place(i + 1).saturating_sub(place(i)).min(size * 2) as u32, le64(&idx, i * 8) >> 63 == 0))
            .collect();
        Some(Self { of, size, len, at, last: None })
    }

    /// GameCube and Wii .ciso: the blocks that hold anything, after a map
    pub fn gc_ciso(of: &'a mut dyn Source) -> Option<Self> {
        let h = take(of, 0, 0x8000)?;
        let size = u64::from(le32(&h, 4));
        if &h[..4] != b"CISO" || !size.is_power_of_two() || !(0x8000..=1 << 25).contains(&size) {
            return None;
        }
        let mut next = 0x8000;
        let at: Vec<_> = h[8..]
            .iter()
            .map(|b| {
                if *b == 1 {
                    next += size;
                    (next - size, size as u32, false)
                } else {
                    (0, 0, false)
                }
            })
            .collect();
        Some(Self { of, size, len: at.len() as u64 * size, at, last: None })
    }

    /// The first disc of a .wbfs
    pub fn wbfs(of: &'a mut dyn Source) -> Option<Self> {
        let h = take(of, 0, 12)?;
        if &h[..4] != b"WBFS" || !(9..=12).contains(&h[8]) || !(15..=28).contains(&h[9]) {
            return None;
        }
        let (hd, size) = (1u64 << h[8], 1u64 << h[9]);
        // (a disc's entry: its header, then where each of its blocks is)
        let n = (143_432u64 * 2 * 0x8000).div_ceil(size);
        let map = take(of, hd + 0x100, n as usize * 2)?;
        let at: Vec<_> = (0..n as usize)
            .map(|i| match super::be16(&map, i * 2) {
                0 => (0, 0, false),
                b => (u64::from(b) * size, size as u32, false),
            })
            .collect();
        Some(Self { of, size, len: n * size, at, last: None })
    }

    /// Cemu's .wux: each sector kept once
    pub fn wux(of: &'a mut dyn Source) -> Option<Self> {
        let h = take(of, 0, 32)?;
        let (size, len) = (u64::from(le32(&h, 8)), le64(&h, 16));
        if &h[..4] != b"WUX0" || le32(&h, 4) != 0x1099_D02E || !(256..1 << 28).contains(&size) {
            return None;
        }
        let n = len.div_ceil(size);
        if n == 0 || n > MAX_BLOCKS {
            return None;
        }
        // (only its start is ever asked for)
        let here = n.min(4096);
        let idx = upto(of, 32, here as usize * 4);
        let base = (32 + n * 4).div_ceil(size) * size;
        let at = (0..idx.len() / 4).map(|i| (base + u64::from(le32(&idx, i * 4)) * size, size as u32, false)).collect();
        Some(Self { of, size, len, at, last: None })
    }

    fn block(&mut self, i: usize) -> Option<&[u8]> {
        if self.last.as_ref().is_none_or(|(k, _)| *k != i) {
            let (at, n, packed) = *self.at.get(i)?;
            let mut b = if n == 0 { Vec::new() } else { upto(self.of, at, n as usize) };
            if packed {
                let mut out = Vec::new();
                // (deflated; Dolphin's with zlib's header)
                let zlib = b.len() > 2 && b[0] & 0x0F == 8 && le16(&[b[1], b[0]], 0).is_multiple_of(31);
                let ok = if zlib {
                    flate2::read::ZlibDecoder::new(&b[..]).take(self.size).read_to_end(&mut out).is_ok()
                } else {
                    flate2::read::DeflateDecoder::new(&b[..]).take(self.size).read_to_end(&mut out).is_ok()
                };
                if !ok && out.is_empty() {
                    return None;
                }
                b = out;
            }
            b.resize(self.size as usize, 0);
            self.last = Some((i, b));
        }
        self.last.as_ref().map(|(_, b)| b.as_slice())
    }
}

impl Source for Blocks<'_> {
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> usize {
        let mut n = 0;
        while n < buf.len() && at + (n as u64) < self.len {
            let p = at + n as u64;
            let (size, inside) = (self.size, (p % self.size) as usize);
            let left = buf.len() - n;
            let Some(b) = self.block((p / size) as usize) else { break };
            let k = (b.len() - inside).min(left);
            buf[n..n + k].copy_from_slice(&b[inside..inside + k]);
            n += k;
        }
        n
    }
    fn len(&self) -> u64 {
        self.len
    }
}
