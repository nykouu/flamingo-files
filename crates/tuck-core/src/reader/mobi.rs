// SPDX-License-Identifier: GPL-3.0-or-later
//! A Kindle book's text (MOBI, AZW, AZW3/KF8): its text records, unpacked
//! (PalmDOC's compression, or HUFF/CDIC's), read as HTML, with the pictures
//! it names from its image records. Written from the MOBI format's
//! description (wiki.mobileread.com/wiki/MOBI); books locked to a store's
//! reader (DRM) are said to be so, never opened.
//!
//! A book with both a MOBI and a KF8 part is read by its MOBI part. A KF8
//! book alone is read by its text as stored, which keeps its words in order
//! (its parts' places are not worked out).

use std::path::Path;

use super::html::{Builder, Tag, feed};
use super::{BookText, MAX_CHARS, Why};

fn be16(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize)
}

fn be32(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}

pub(super) fn read(p: &Path) -> Result<Option<BookText>, Why> {
    let Ok(meta) = std::fs::metadata(p) else { return Ok(None) };
    if meta.len() > 512 << 20 {
        return Ok(None);
    }
    let Ok(b) = std::fs::read(p) else { return Ok(None) };
    read_bytes(&b)
}

fn read_bytes(b: &[u8]) -> Result<Option<BookText>, Why> {
    Ok(unpack(b)?.map(|(text, cut, pictures)| {
        let mut builder = Builder::new();
        let mut pictures = pictures;
        feed(&text, &mut builder, &mut pictures);
        let mut t = builder.finish();
        t.cut |= cut;
        t
    }))
}

type Unpacked<'a> = (String, bool, Box<dyn FnMut(&Tag) -> Option<Vec<u8>> + 'a>);

fn unpack(b: &[u8]) -> Result<Option<Unpacked<'_>>, Why> {
    let none = Ok(None);
    if b.get(60..68) != Some(b"BOOKMOBI") && b.get(60..68) != Some(b"TEXtREAd") {
        return none;
    }
    let Some(records) = be16(b, 76) else { return none };
    let record = move |i: usize| -> Option<&[u8]> {
        if i >= records {
            return None;
        }
        let start = be32(b, 78 + i * 8)?;
        let end = if i + 1 < records { be32(b, 78 + (i + 1) * 8)? } else { b.len() };
        b.get(start..end)
    };
    let Some(r0) = record(0) else { return none };
    // PalmDOC's header: compression, text length, text records, encryption
    let (Some(compression), Some(text_records), Some(encryption)) = (be16(r0, 0), be16(r0, 8), be16(r0, 12)) else { return none };
    if encryption != 0 {
        return Err(Why::Protected);
    }
    // The MOBI header, when there is one (an old PalmDOC has none)
    let mobi = r0.get(16..20) == Some(b"MOBI");
    let header_len = if mobi { be32(r0, 20).unwrap_or(0) } else { 0 };
    let utf8 = mobi && be32(r0, 28) == Some(65001);
    let first_image = if mobi { be32(r0, 0x6C).unwrap_or(usize::MAX) } else { usize::MAX };
    // (what is added at the end of each text record: its flags)
    let extra = if mobi && header_len >= 0xE4 { be16(r0, 0xF2).unwrap_or(0) } else { 0 };
    let mut huff = match compression {
        1 | 2 => None,
        17480 => {
            let (Some(first), Some(count)) = (be32(r0, 0x70), be32(r0, 0x74)) else { return none };
            let Some(h) = Huff::new((first..first + count).filter_map(record).collect()) else { return none };
            Some(h)
        }
        _ => return none,
    };
    let mut raw = Vec::new();
    let mut cut = false;
    for i in 1..=text_records {
        let Some(rec) = record(i) else { break };
        let rec = &rec[..rec.len().saturating_sub(trailing(rec, extra))];
        let ok = match (&mut huff, compression) {
            (Some(h), _) => h.unpack(rec, &mut raw, 0),
            (None, 2) => palmdoc(rec, &mut raw),
            _ => {
                raw.extend_from_slice(rec);
                true
            }
        };
        if !ok {
            break;
        }
        // (a preview reads a few chapters, not the whole book)
        if raw.len() > MAX_CHARS * 3 {
            cut = i < text_records;
            break;
        }
    }
    let text = if utf8 { String::from_utf8_lossy(&raw).into_owned() } else { encoding_rs::WINDOWS_1252.decode(&raw).0.into_owned() };
    let pictures = move |t: &Tag| -> Option<Vec<u8>> {
        // MOBI's recindex="00012", KF8's src="kindle:embed:000C?mime=…"
        // (base 32: 0–9 then A–V), both counted from 1
        let n = match t.attr("recindex") {
            Some(r) => r.trim().parse::<usize>().ok()?,
            None => {
                let src = t.attr("src")?.strip_prefix("kindle:embed:")?;
                usize::from_str_radix(src.split(['?', '#']).next()?, 32).ok()?
            }
        };
        record(first_image.checked_add(n)?.checked_sub(1)?).map(<[u8]>::to_vec)
    };
    Ok(Some((text, cut, Box::new(pictures))))
}

/// How many bytes at a text record's end are not its text: the entries its
/// flags say follow it, each sized by a number written backwards, and, with
/// the first flag, a character's last bytes carried over
fn trailing(rec: &[u8], flags: usize) -> usize {
    let mut size = 0usize;
    for bit in 1..16 {
        if flags & (1 << bit) != 0 {
            // (from the end: 7 bits a byte, the first byte marked by its top bit)
            let mut n = 0usize;
            let mut shift = 0;
            let mut at = rec.len().saturating_sub(size);
            while at > 0 {
                let v = rec[at - 1];
                n |= ((v & 0x7F) as usize) << shift;
                shift += 7;
                at -= 1;
                if v & 0x80 != 0 || shift >= 28 {
                    break;
                }
            }
            size += n;
        }
    }
    if flags & 1 != 0
        && let Some(v) = rec.len().checked_sub(size + 1).and_then(|i| rec.get(i))
    {
        size += (v & 3) as usize + 1;
    }
    size.min(rec.len())
}

/// PalmDOC's compression: bytes as they are, runs of them copied from
/// before, and a space joined to the next letter
fn palmdoc(src: &[u8], out: &mut Vec<u8>) -> bool {
    let mut i = 0;
    while i < src.len() {
        let c = src[i];
        i += 1;
        match c {
            1..=8 => {
                let n = c as usize;
                let Some(lit) = src.get(i..i + n) else { return false };
                out.extend_from_slice(lit);
                i += n;
            }
            0x80..=0xBF => {
                let Some(&next) = src.get(i) else { return false };
                i += 1;
                let m = ((c as usize) << 8 | next as usize) & 0x3FFF;
                let (dist, len) = (m >> 3, (m & 7) + 3);
                if dist == 0 || dist > out.len() {
                    return false;
                }
                // (byte by byte: the run may copy what it writes)
                for _ in 0..len {
                    out.push(out[out.len() - dist]);
                }
            }
            0xC0..=0xFF => {
                out.push(b' ');
                out.push(c ^ 0x80);
            }
            _ => out.push(c),
        }
    }
    true
}

/// HUFF/CDIC compression: Huffman codes for phrases, the phrases kept in
/// CDIC records, themselves compressed the same way until first used
struct Huff {
    /// By a code's first byte: (code length, whether that is all of it, the
    /// highest code of that length)
    first: Vec<(u32, bool, u64)>,
    /// By code length, 1 to 32: the lowest and highest codes
    min: [u64; 33],
    max: [u64; 33],
    /// Each phrase, and whether it is unpacked yet
    phrases: Vec<(Vec<u8>, bool)>,
}

impl Huff {
    fn new(records: Vec<&[u8]>) -> Option<Huff> {
        let huff = records.first()?;
        if huff.get(0..4)? != b"HUFF" {
            return None;
        }
        let t1 = be32(huff, 8)?;
        let t2 = be32(huff, 12)?;
        let mut first = Vec::with_capacity(256);
        for i in 0..256 {
            let v = be32(huff, t1 + i * 4)? as u64;
            let len = (v & 0x1F) as u32;
            let term = v & 0x80 != 0;
            if len == 0 {
                return None;
            }
            let max = (((v >> 8) + 1) << (32 - len)).wrapping_sub(1);
            first.push((len, term, max));
        }
        let (mut min, mut max) = ([0u64; 33], [0u64; 33]);
        for len in 1..=32usize {
            let lo = be32(huff, t2 + (len - 1) * 8)? as u64;
            let hi = be32(huff, t2 + (len - 1) * 8 + 4)? as u64;
            min[len] = lo << (32 - len);
            max[len] = ((hi + 1) << (32 - len)).wrapping_sub(1);
        }
        let mut phrases = Vec::new();
        for cdic in &records[1..] {
            if cdic.get(0..4)? != b"CDIC" {
                return None;
            }
            let header = be32(cdic, 4)?;
            let total = be32(cdic, 8)?;
            let bits = be32(cdic, 12)?;
            let n = (1usize << bits.min(24)).min(total.saturating_sub(phrases.len()));
            for k in 0..n {
                let off = header + be16(cdic, header + k * 2)?;
                let blen = be16(cdic, off)?;
                let len = blen & 0x7FFF;
                phrases.push((cdic.get(off + 2..off + 2 + len)?.to_vec(), blen & 0x8000 != 0));
            }
        }
        Some(Huff { first, min, max, phrases })
    }

    fn unpack(&mut self, data: &[u8], out: &mut Vec<u8>, depth: u32) -> bool {
        if depth > 32 {
            return false;
        }
        let mut padded = data.to_vec();
        padded.extend_from_slice(&[0; 8]);
        let word = |at: usize| u64::from_be_bytes(padded[at..at + 8].try_into().unwrap());
        let mut bits_left = data.len() as i64 * 8;
        let mut pos = 0usize;
        let mut x = word(0);
        let mut n: i64 = 32;
        loop {
            if n <= 0 {
                pos += 4;
                if pos + 8 > padded.len() {
                    return true;
                }
                x = word(pos);
                n += 32;
            }
            let code = (x >> n) & 0xFFFF_FFFF;
            let (mut len, term, mut max) = self.first[(code >> 24) as usize];
            if !term {
                while len < 32 && code < self.min[len as usize] {
                    len += 1;
                }
                max = self.max[len as usize];
            }
            n -= len as i64;
            bits_left -= len as i64;
            if bits_left < 0 {
                return true;
            }
            let r = ((max.wrapping_sub(code)) >> (32 - len)) as usize;
            let Some((phrase, done)) = self.phrases.get(r).cloned() else { return false };
            if done {
                out.extend_from_slice(&phrase);
            } else {
                // (unpacked the first time it is used, then kept so)
                let mut unpacked = Vec::new();
                self.phrases[r].1 = true;
                if !self.unpack(&phrase, &mut unpacked, depth + 1) {
                    return false;
                }
                out.extend_from_slice(&unpacked);
                self.phrases[r] = (unpacked, true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Block;
    use super::*;

    #[test]
    fn palmdoc_runs_and_spaces() {
        let mut out = Vec::new();
        // "abc", the 3 before again, " A", 2 literal bytes
        assert!(palmdoc(&[b'a', b'b', b'c', 0x80, 0x18, 0xC1, 2, 0x01, b'z'], &mut out));
        assert_eq!(out, b"abcabc A\x01z");
        assert!(!palmdoc(&[0x80, 0x18], &mut Vec::new()));
    }

    #[test]
    fn trailing_entries() {
        // (an entry of 3 bytes, its size 0x83 written last; then one
        // carried-over byte, its count 0 in the low bits)
        assert_eq!(trailing(b"text\x00xy\x83", 0b11), 4);
        assert_eq!(trailing(b"text\x00", 0b1), 1);
        assert_eq!(trailing(b"text", 0), 0);
    }

    /// A MOBI book: PalmDB's header, record 0, the text records, a picture
    fn book(text: &[&[u8]], encryption: u16, picture: &[u8]) -> Vec<u8> {
        let mut r0 = vec![0u8; 16 + 0xE8];
        r0[0..2].copy_from_slice(&2u16.to_be_bytes());
        r0[8..10].copy_from_slice(&(text.len() as u16).to_be_bytes());
        r0[12..14].copy_from_slice(&encryption.to_be_bytes());
        r0[16..20].copy_from_slice(b"MOBI");
        r0[20..24].copy_from_slice(&0xE8u32.to_be_bytes());
        r0[28..32].copy_from_slice(&65001u32.to_be_bytes());
        r0[0x6C..0x70].copy_from_slice(&((text.len() + 1) as u32).to_be_bytes());
        r0[0xF2..0xF4].copy_from_slice(&1u16.to_be_bytes());
        let mut records: Vec<Vec<u8>> = vec![r0];
        records.extend(text.iter().map(|t| [*t, &[0u8][..]].concat()));
        records.push(picture.to_vec());
        let mut b = vec![0u8; 78 + records.len() * 8 + 2];
        b[60..68].copy_from_slice(b"BOOKMOBI");
        b[76..78].copy_from_slice(&(records.len() as u16).to_be_bytes());
        let mut at = b.len();
        for (i, r) in records.iter().enumerate() {
            b[78 + i * 8..82 + i * 8].copy_from_slice(&(at as u32).to_be_bytes());
            at += r.len();
        }
        for r in records {
            b.extend(r);
        }
        b
    }

    #[test]
    fn a_mobi_book_with_a_picture() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(30, 30, image::Rgba([9, 9, 9, 255])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        // ("<p>Hello hello" with its second "ello" a run of 4 from 6 back)
        let one: &[u8] = b"<html><body><h2>Ch 1</h2><p>Hello h\x80\x31</p><mbp:pagebreak/>";
        let two: &[u8] = b"<p><img recindex=\"00001\"></p><p>Bye</p></body></html>";
        let t = read_bytes(&book(&[one, two], 0, &png)).unwrap().unwrap();
        let shape: Vec<String> = t
            .blocks
            .iter()
            .map(|b| match b {
                Block::Text { spans, .. } => spans[0].text.clone(),
                Block::Picture { width, .. } => format!("picture {width}"),
                Block::Rule => "rule".into(),
            })
            .collect();
        assert_eq!(shape, ["Ch 1", "Hello hello", "picture 30", "Bye"]);
        assert_eq!(read_bytes(&book(&[one], 2, &png)).unwrap_err(), Why::Protected);
        assert!(read_bytes(b"not a book").unwrap().is_none());
    }
}
