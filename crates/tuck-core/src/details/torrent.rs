// SPDX-License-Identifier: GPL-3.0-or-later
//! A .torrent's details (BEP 3, 12, 27, 52): what it downloads, how big,
//! how many files, its trackers, who made it and when, and its info hash
//! with the magnet link it makes.

use crate::i18n::t;
use crate::tr;
use std::collections::BTreeMap;
use std::path::Path;

use sha1::Digest;

use super::{Section, count};

/// A bencoded value; a dictionary keeps where its "info" was, for the hash
#[derive(Debug, Clone, PartialEq)]
enum B {
    Int(i64),
    Bytes(Vec<u8>),
    List(Vec<B>),
    Dict(BTreeMap<Vec<u8>, B>),
}

impl B {
    fn get(&self, k: &str) -> Option<&B> {
        match self {
            B::Dict(d) => d.get(k.as_bytes()),
            _ => None,
        }
    }
    fn int(&self) -> Option<i64> {
        if let B::Int(i) = self { Some(*i) } else { None }
    }
    fn text(&self) -> Option<String> {
        if let B::Bytes(b) = self { Some(String::from_utf8_lossy(b).into_owned()) } else { None }
    }
    fn list(&self) -> &[B] {
        if let B::List(l) = self { l } else { &[] }
    }
}

struct Parser<'a> {
    data: &'a [u8],
    at: usize,
    /// Where the top dictionary's "info" value starts and ends
    info: Option<(usize, usize)>,
    depth: usize,
}

impl Parser<'_> {
    fn value(&mut self) -> Option<B> {
        // (no torrent nests this deep: a bad file is not followed down)
        if self.depth > 64 {
            return None;
        }
        match *self.data.get(self.at)? {
            b'i' => {
                let end = self.at + self.data[self.at..].iter().position(|&c| c == b'e')?;
                let n = std::str::from_utf8(&self.data[self.at + 1..end]).ok()?.parse().ok()?;
                self.at = end + 1;
                Some(B::Int(n))
            }
            b'l' => {
                self.at += 1;
                self.depth += 1;
                let mut l = Vec::new();
                while *self.data.get(self.at)? != b'e' {
                    l.push(self.value()?);
                }
                self.at += 1;
                self.depth -= 1;
                Some(B::List(l))
            }
            b'd' => {
                self.at += 1;
                self.depth += 1;
                let mut d = BTreeMap::new();
                while *self.data.get(self.at)? != b'e' {
                    let B::Bytes(k) = self.value()? else { return None };
                    let start = self.at;
                    let v = self.value()?;
                    if self.depth == 1 && k == b"info" {
                        self.info = Some((start, self.at));
                    }
                    d.insert(k, v);
                }
                self.at += 1;
                self.depth -= 1;
                Some(B::Dict(d))
            }
            b'0'..=b'9' => {
                let colon = self.at + self.data[self.at..].iter().position(|&c| c == b':')?;
                let len: usize = std::str::from_utf8(&self.data[self.at..colon]).ok()?.parse().ok()?;
                let start = colon + 1;
                let bytes = self.data.get(start..start.checked_add(len)?)?.to_vec();
                self.at = start + len;
                Some(B::Bytes(bytes))
            }
            _ => None,
        }
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub(super) fn read(p: &Path) -> Option<Section> {
    let meta = std::fs::metadata(p).ok()?;
    // (a torrent is small: a big file is not one)
    if meta.len() > 64 << 20 {
        return None;
    }
    let data = std::fs::read(p).ok()?;
    parse(&data)
}

fn parse(data: &[u8]) -> Option<Section> {
    let mut parser = Parser { data, at: 0, info: None, depth: 0 };
    let top = parser.value()?;
    let info = top.get("info").filter(|i| matches!(i, B::Dict(_)))?;
    let mut s = Section::new(t("Torrent"));
    let name = info.get("name.utf-8").or_else(|| info.get("name")).and_then(B::text).unwrap_or_default();
    s.row(t("Name"), name.clone());
    // Its files: v1's "length" or "files", or v2's "file tree"
    let mut sizes: Vec<i64> = Vec::new();
    if let Some(n) = info.get("length").and_then(B::int) {
        sizes.push(n);
    } else if let Some(files) = info.get("files") {
        sizes.extend(files.list().iter().filter_map(|f| f.get("length").and_then(B::int)));
    } else if let Some(tree) = info.get("file tree") {
        fn walk(b: &B, out: &mut Vec<i64>, depth: usize) {
            if depth > 64 {
                return;
            }
            if let B::Dict(d) = b {
                for (k, v) in d {
                    if k.is_empty() {
                        if let Some(n) = v.get("length").and_then(B::int) {
                            out.push(n);
                        }
                    } else {
                        walk(v, out, depth + 1);
                    }
                }
            }
        }
        walk(tree, &mut sizes, 0);
    }
    let total: i64 = sizes.iter().filter(|n| **n > 0).sum();
    if total > 0 {
        s.row(t("Size"), crate::format::size(total as u64));
    }
    if sizes.len() > 1 {
        s.row(t("Files"), count(sizes.len(), "file", "files"));
    }
    if let Some(piece) = info.get("piece length").and_then(B::int).filter(|n| *n > 0) {
        let pieces = info.get("pieces").map(|p| if let B::Bytes(b) = p { b.len() / 20 } else { 0 }).unwrap_or(0);
        let mut v = crate::format::size(piece as u64);
        if pieces > 0 {
            v += &format!(" ({})", count(pieces, "piece", "pieces"));
        }
        s.row(t("Piece Size"), v);
    }
    if info.get("private").and_then(B::int) == Some(1) {
        s.row(t("Private"), t("Yes (its trackers only)"));
    }
    // Trackers: announce-list's (tiers), else announce
    let mut trackers: Vec<String> = top.get("announce-list").map(|l| l.list().iter().flat_map(|tier| tier.list().iter().filter_map(B::text)).collect()).unwrap_or_default();
    if let Some(a) = top.get("announce").and_then(B::text)
        && !trackers.contains(&a)
    {
        trackers.insert(0, a);
    }
    trackers.dedup();
    if !trackers.is_empty() {
        let mut shown: Vec<String> = trackers.iter().take(4).cloned().collect();
        if trackers.len() > 4 {
            shown.push(tr!("and {} more", trackers.len() - 4));
        }
        s.row(if trackers.len() == 1 { t("Tracker") } else { t("Trackers") }, shown.join("\n"));
    }
    let web = top.get("url-list").map(|u| match u {
        B::List(l) => l.iter().filter_map(B::text).count(),
        B::Bytes(_) => 1,
        _ => 0,
    });
    if let Some(n) = web.filter(|n| *n > 0) {
        s.row(t("Web Seeds"), n.to_string());
    }
    if let Some(c) = top.get("comment.utf-8").or_else(|| top.get("comment")).and_then(B::text) {
        s.row(t("Comment"), c);
    }
    if let Some(by) = top.get("created by").and_then(B::text) {
        s.row(t("Created By"), by);
    }
    if let Some(t) = top.get("creation date").and_then(B::int).filter(|t| *t > 0) {
        s.row(crate::i18n::t("Created"), crate::format::date_full(t));
    }
    // The info hash: SHA-1 of the info dictionary's bytes (v1), SHA-256
    // for a v2-only torrent; the magnet link from it
    let (start, end) = parser.info?;
    let raw = &data[start..end];
    let v2_only = info.get("meta version").and_then(B::int) == Some(2) && info.get("pieces").is_none();
    let (hash, magnet) = if v2_only {
        let h = hex(&sha2::Sha256::digest(raw));
        (h.clone(), format!("magnet:?xt=urn:btmh:1220{h}"))
    } else {
        let h = hex(&sha1::Sha1::digest(raw));
        (h.clone(), format!("magnet:?xt=urn:btih:{h}"))
    };
    let magnet = if name.is_empty() { magnet } else { format!("{magnet}&dn={}", encode(&name)) };
    s.row(t("Info Hash"), hash);
    s.row(t("Magnet"), t("Magnet link"));
    s.links.push((t("Magnet"), magnet));
    s.some()
}

/// Percent-encoding for a magnet link's name
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(s: &Section) -> Vec<(&str, &str)> {
        s.rows.iter().map(|(k, v)| (*k, v.as_str())).collect()
    }

    #[test]
    fn a_torrent_of_two_files() {
        let info = b"d5:filesld6:lengthi1000e4:pathl5:a.txteed6:lengthi2000e4:pathl5:b.txteee4:name5:stuff12:piece lengthi16384e6:pieces20:aaaaaaaaaaaaaaaaaaaa7:privatei1ee";
        let mut t = b"d8:announce14:http://t.org/a13:announce-listll14:http://t.org/ael13:udp://u.org:1ee7:comment2:hi10:created by6:mktool13:creation datei1700000000e4:info".to_vec();
        t.extend_from_slice(info);
        t.push(b'e');
        let s = parse(&t).unwrap();
        let r = rows(&s);
        assert_eq!(r[0], ("Name", "stuff"));
        assert_eq!(r[2], ("Files", "2 files"));
        assert_eq!(r[3].0, "Piece Size");
        assert!(r[3].1.ends_with("(1 piece)"));
        assert_eq!(r[4], ("Private", "Yes (its trackers only)"));
        assert_eq!(r[5], ("Trackers", "http://t.org/a\nudp://u.org:1"));
        assert_eq!(r[6], ("Comment", "hi"));
        assert_eq!(r[7], ("Created By", "mktool"));
        // (the hash is the info dictionary's own bytes')
        let want = hex(&sha1::Sha1::digest(info));
        assert_eq!(s.rows.iter().find(|r| r.0 == "Info Hash").unwrap().1, want);
        assert_eq!(s.links[0].1, format!("magnet:?xt=urn:btih:{want}&dn=stuff"));
    }

    #[test]
    fn not_a_torrent() {
        assert!(parse(b"hello").is_none());
        assert!(parse(b"d4:infoi3ee").is_none());
        assert!(parse(b"d4:infod4:name1:xee").is_some_and(|s| s.rows.iter().any(|r| r.0 == "Info Hash")));
        assert!(parse(b"d4:info").is_none());
        // (a list nested past any torrent's depth stops)
        assert!(parse(&[b'l'; 200]).is_none());
        assert_eq!(encode("a b/c"), "a%20b%2Fc");
    }
}
