//! Photoshop documents (.psd, and .psb, the large format), read for their
//! thumbnails: the merged picture every file carries after its layers (its
//! "image data" section), as Photoshop saved it. Read from Adobe's format
//! specification ("Adobe Photoshop File Formats Specification", the file
//! header, colour mode data, image resources, layer and mask information
//! and image data sections), written here, not taken from another reader.
//!
//! What is read: RGB, grayscale and CMYK, 8 or 16 bits a channel, raw or
//! RLE (PackBits) compressed; a fourth RGB channel (a second for grayscale)
//! is the picture's transparency. When that picture can't be read (a mode
//! or compression not handled here), the small JPEG preview Photoshop keeps
//! among the image resources (resource 1036) is used instead.

use std::path::Path;

/// The picture as RGBA, at most `max_px` on its longer side
pub fn thumbnail(path: &Path, max_px: u32) -> Option<(u32, u32, Vec<u8>)> {
    // (a thumbnail only: a file past 2 GiB is left to its program)
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > 2 << 30 {
        return None;
    }
    let data = std::fs::read(path).ok()?;
    let (w, h, px) = decode(&data).or_else(|| preview(&data))?;
    Some(fit(w, h, px, max_px))
}

/// True for a file that starts as a Photoshop document does
pub fn is_psd(head: &[u8]) -> bool {
    head.len() >= 6 && &head[..4] == b"8BPS" && matches!(u16::from_be_bytes([head[4], head[5]]), 1 | 2)
}

struct Reader<'a> {
    d: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.d.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> Option<u64> {
        self.take(8).map(|b| u64::from_be_bytes(b.try_into().unwrap()))
    }
    /// Skip a section that starts with its length (4 bytes; 8 in a .psb's
    /// layer section)
    fn skip_section(&mut self, wide: bool) -> Option<()> {
        let n = if wide { self.u64()? } else { self.u32()? as u64 };
        self.take(usize::try_from(n).ok()?).map(|_| ())
    }
}

struct Header {
    version: u16,
    channels: usize,
    w: usize,
    h: usize,
    depth: u16,
    mode: u16,
}

fn header(r: &mut Reader) -> Option<Header> {
    if r.take(4)? != b"8BPS" {
        return None;
    }
    let version = r.u16()?;
    if !matches!(version, 1 | 2) {
        return None;
    }
    r.take(6)?;
    let channels = r.u16()? as usize;
    let h = r.u32()? as usize;
    let w = r.u32()? as usize;
    let depth = r.u16()?;
    let mode = r.u16()?;
    if channels == 0 || w == 0 || h == 0 || w > 300_000 || h > 300_000 {
        return None;
    }
    Some(Header { version, channels, w, h, depth, mode })
}

fn decode(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut r = Reader { d: data, at: 0 };
    let hd = header(&mut r)?;
    // (bitmap 0, grayscale 1, indexed 2, RGB 3, CMYK 4, multichannel 7, duotone 8, Lab 9)
    if !matches!(hd.mode, 1 | 3 | 4) || !matches!(hd.depth, 8 | 16) {
        return None;
    }
    r.skip_section(false)?; // colour mode data
    r.skip_section(false)?; // image resources
    r.skip_section(hd.version == 2)?; // layer and mask information
    let compression = r.u16()?;
    let bpc = (hd.depth / 8) as usize;
    let row = hd.w * bpc;
    // (a picture too big to hold here is left to the preview)
    let plane = row.checked_mul(hd.h)?;
    if plane.checked_mul(hd.channels)? > 1 << 31 {
        return None;
    }
    let wanted = match hd.mode {
        1 => 1,
        3 => 3,
        _ => 4,
    };
    let alpha = match hd.mode {
        1 => hd.channels >= 2,
        3 => hd.channels >= 4,
        _ => hd.channels >= 5,
    };
    let keep = (wanted + alpha as usize).min(hd.channels);
    let mut planes: Vec<Vec<u8>> = Vec::with_capacity(keep);
    match compression {
        0 => {
            for _ in 0..keep {
                planes.push(r.take(plane)?.to_vec());
            }
        }
        1 => {
            // the rows' lengths, every channel's, then the rows
            let wide = hd.version == 2;
            let mut lens = Vec::with_capacity(hd.h * hd.channels);
            for _ in 0..hd.h * hd.channels {
                lens.push(if wide { r.u32()? as usize } else { r.u16()? as usize });
            }
            for c in 0..keep {
                let mut out = Vec::with_capacity(plane);
                for y in 0..hd.h {
                    let src = r.take(lens[c * hd.h + y])?;
                    packbits(src, row, &mut out)?;
                }
                planes.push(out);
            }
        }
        _ => return None,
    }
    if planes.len() < wanted {
        return None;
    }
    let v = |p: &Vec<u8>, i: usize| -> u8 { if bpc == 2 { p[i * 2] } else { p[i] } };
    let n = hd.w * hd.h;
    let mut px = Vec::with_capacity(n * 4);
    for i in 0..n {
        let a = if alpha { v(&planes[wanted], i) } else { 255 };
        match hd.mode {
            1 => {
                let g = v(&planes[0], i);
                px.extend_from_slice(&[g, g, g, a]);
            }
            3 => px.extend_from_slice(&[v(&planes[0], i), v(&planes[1], i), v(&planes[2], i), a]),
            _ => {
                // (Photoshop keeps CMYK inverted: 255 is no ink)
                let (c, m, y, k) = (v(&planes[0], i) as u32, v(&planes[1], i) as u32, v(&planes[2], i) as u32, v(&planes[3], i) as u32);
                let ch = |x: u32| (x * k / 255) as u8;
                px.extend_from_slice(&[ch(c), ch(m), ch(y), a]);
            }
        }
    }
    Some((hd.w as u32, hd.h as u32, px))
}

/// One PackBits row, appended to `out` (exactly `len` bytes)
fn packbits(src: &[u8], len: usize, out: &mut Vec<u8>) -> Option<()> {
    let end = out.len() + len;
    let mut i = 0;
    while out.len() < end && i < src.len() {
        let n = src[i] as i8;
        i += 1;
        if n >= 0 {
            let k = n as usize + 1;
            out.extend_from_slice(src.get(i..i + k)?);
            i += k;
        } else if n != -128 {
            let b = *src.get(i)?;
            i += 1;
            out.extend(std::iter::repeat_n(b, (1 - n as isize) as usize));
        }
    }
    out.truncate(end);
    out.resize(end, 0);
    Some(())
}

/// The JPEG preview among the image resources (1036; 1033 in Photoshop 4,
/// its colours BGR)
fn preview(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut r = Reader { d: data, at: 0 };
    header(&mut r)?;
    r.skip_section(false)?;
    let len = r.u32()? as usize;
    let end = r.at.checked_add(len)?;
    while r.at + 12 <= end {
        if r.take(4)? != b"8BIM" {
            return None;
        }
        let id = r.u16()?;
        let nlen = r.take(1)?[0] as usize;
        // (a Pascal string, padded to an even length with its length byte)
        r.take(nlen + (nlen + 1) % 2)?;
        let size = r.u32()? as usize;
        let body = r.take(size)?;
        if size % 2 == 1 {
            r.take(1);
        }
        if (id == 1036 || id == 1033) && body.len() > 28 {
            // (a 28-byte header, then the JPEG)
            let img = image::load_from_memory_with_format(&body[28..], image::ImageFormat::Jpeg).ok()?.to_rgba8();
            let (w, h) = img.dimensions();
            let mut px = img.into_raw();
            if id == 1033 {
                for p in px.as_chunks_mut::<4>().0 {
                    p.swap(0, 2);
                }
            }
            return Some((w, h, px));
        }
    }
    None
}

fn fit(w: u32, h: u32, px: Vec<u8>, max_px: u32) -> (u32, u32, Vec<u8>) {
    if w.max(h) <= max_px {
        return (w, h, px);
    }
    let Some(img) = image::RgbaImage::from_raw(w, h, px) else { return (0, 0, Vec::new()) };
    let s = max_px as f64 / w.max(h) as f64;
    let (nw, nh) = (((w as f64 * s).round() as u32).max(1), ((h as f64 * s).round() as u32).max(1));
    let out = image::imageops::thumbnail(&img, nw, nh);
    (nw, nh, out.into_raw())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 3 × 2 RGB document, RLE compressed, with no layers
    fn sample(rle: bool) -> Vec<u8> {
        let mut d = Vec::new();
        d.extend_from_slice(b"8BPS");
        d.extend_from_slice(&1u16.to_be_bytes());
        d.extend_from_slice(&[0; 6]);
        d.extend_from_slice(&3u16.to_be_bytes());
        d.extend_from_slice(&2u32.to_be_bytes());
        d.extend_from_slice(&3u32.to_be_bytes());
        d.extend_from_slice(&8u16.to_be_bytes());
        d.extend_from_slice(&3u16.to_be_bytes());
        for _ in 0..3 {
            d.extend_from_slice(&0u32.to_be_bytes());
        }
        let rows = [[10u8, 10, 10], [20, 20, 20]];
        if rle {
            d.extend_from_slice(&1u16.to_be_bytes());
            for _ in 0..6 {
                d.extend_from_slice(&2u16.to_be_bytes());
            }
            for c in 0..3u8 {
                for r in rows {
                    d.extend_from_slice(&[(-2i8) as u8, r[0] + c]);
                }
            }
        } else {
            d.extend_from_slice(&0u16.to_be_bytes());
            for c in 0..3u8 {
                for r in rows {
                    d.extend(r.iter().map(|v| v + c));
                }
            }
        }
        d
    }

    #[test]
    fn reads_the_merged_picture() {
        for rle in [false, true] {
            let (w, h, px) = decode(&sample(rle)).expect("decoded");
            assert_eq!((w, h), (3, 2));
            assert_eq!(&px[..4], &[10, 11, 12, 255]);
            assert_eq!(&px[12..16], &[20, 21, 22, 255]);
        }
        assert!(is_psd(&sample(true)));
    }

    #[test]
    fn packbits_rows() {
        let mut out = Vec::new();
        packbits(&[2, 1, 2, 3, (-3i8) as u8, 9], 7, &mut out).unwrap();
        assert_eq!(out, [1, 2, 3, 9, 9, 9, 9]);
    }
}
