// SPDX-License-Identifier: GPL-3.0-or-later
//! What a game's file says about itself: title, game ID, publisher, region,
//! hardware… read from the header of cartridge dumps, disc images and
//! packages, for the information panel.
//!
//! After rom-properties by David Korth
//! (<https://github.com/GerbilSoft/rom-properties>, GPL-2.0-or-later), whose
//! sources are the reference for the formats, the names of the fields and
//! the tables in `data/`. Written anew in Rust; only what is read without
//! keys is here (an encrypted Wii or 3DS partition is left alone).

mod cart;
mod console;
mod disc;
mod handheld;
mod icon;
mod source;
mod wia;

use crate::n_;
use std::path::Path;

use source::Source;

pub use icon::{icon, may_have as may_have_icon, may_have_named as may_have_icon_named};

/// What was read from one file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RomInfo {
    /// The machine it is for ("Super Nintendo")
    pub system: String,
    /// The facts, in the order they are shown: (name, value)
    pub rows: Vec<(String, String)>,
}

impl RomInfo {
    fn new(system: &str) -> Self {
        Self { system: system.to_string(), rows: Vec::new() }
    }

    /// A row, unless there is nothing to say.
    fn add(&mut self, key: &str, value: impl Into<String>) -> &mut Self {
        let v: String = value.into();
        let v = v.trim();
        if !v.is_empty() {
            self.rows.push((key.to_string(), v.to_string()));
        }
        self
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.rows.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
}

/// The extensions looked into (lower case). The content decides: a `.bin`
/// or a `.md` that is no game gives nothing.
const EXTENSIONS: &[&str] = &[
    // Nintendo
    "nes", "nez", "unf", "unif", "fds", "qd", "tds", "sfc", "smc", "swc", "fig", "ufo", "bs", "bsx", "z64", "n64", "v64", "ndd", "gcm", "gcz", "rvz", "wia",
    "wbfs", "ciso", "tgc", "wud", "wux", "wad", "gb", "gbc", "sgb", "cgb", "gba", "agb", "srl", "mb", "nds", "dsi", "ids", "3ds", "cci", "cia", "cxi", "app", "3dsx",
    "smdh", "vb", "vboy", "min", "nro",
    // Sega
    "md", "gen", "smd", "32x", "68k", "sgd", "pco", "sms", "gg", "gdi", "cdi",
    // Sony
    "cso", "pbp", "sfo", "pkg", "vpk",
    // Microsoft
    "xbe", "xex", "con", "live", "pirs", "xiso",
    // Others
    "a78", "lnx", "ws", "wsc", "pc2", "ngp", "ngc", "ngpc",
    // Discs
    "iso", "bin", "img", "cue", "chd", "mdf",
];

/// As [`is_candidate`] from the name alone, for the main thread
pub fn is_candidate_named(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Whether a file of this name is worth opening for it.
pub fn is_candidate(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        && !crate::model3d::is_3d_studio(path)
}

/// Read a file's game information; `None` when it is not a game this knows.
/// Reads little (headers, and small cartridges whole to check them), but a
/// slow drive is a slow drive: not for the main thread.
pub fn read(path: &Path) -> Option<RomInfo> {
    if !is_candidate(path) {
        return None;
    }
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    // a list of tracks: the one with the game
    if ext == "cue" || ext == "gdi" {
        return disc::from_track_list(path, &ext);
    }
    if ext == "vpk" {
        return handheld::vpk(path);
    }
    if ext == "chd" {
        return disc::chd(path);
    }
    let mut s = source::File::open(path)?;
    read_from(&mut s, &ext)
}

fn read_from(s: &mut dyn Source, ext: &str) -> Option<RomInfo> {
    if s.len() < 16 {
        return None;
    }
    let by_ext = match ext {
        "nes" | "nez" | "unf" | "unif" | "fds" | "qd" | "tds" => cart::nes(s),
        "sfc" | "smc" | "swc" | "fig" | "ufo" | "bs" | "bsx" => cart::snes(s),
        "z64" | "n64" | "v64" | "ndd" => cart::n64(s),
        "gb" | "gbc" | "sgb" | "cgb" => handheld::gb(s),
        "gba" | "agb" | "srl" | "mb" => handheld::gba(s).or_else(|| handheld::nds(s)),
        "nds" | "dsi" | "ids" => handheld::nds(s),
        "3ds" | "cci" | "cia" | "cxi" | "app" | "3dsx" | "smdh" => handheld::n3ds(s),
        "nro" => handheld::nro(s),
        "vb" | "vboy" => handheld::virtual_boy(s),
        "min" => handheld::pokemon_mini(s),
        "md" | "gen" | "smd" | "32x" | "68k" | "sgd" | "pco" => cart::mega_drive(s),
        "sms" | "gg" => cart::sega8(s, ext == "gg"),
        "a78" => cart::atari7800(s),
        "lnx" => handheld::lynx(s),
        "ws" | "wsc" | "pc2" => handheld::wonderswan(s),
        "ngp" | "ngpc" => handheld::ngpc(s),
        // (also a GameCube disc's, as Nintendo's own ".ngc" files are)
        "ngc" => handheld::ngpc(s).or_else(|| console::gamecube(s)),
        "gcm" | "gcz" | "rvz" | "wia" | "wbfs" | "ciso" | "tgc" => console::gamecube(s).or_else(|| disc::image(s)),
        "wud" | "wux" => console::wiiu(s),
        "wad" => console::wii_wad(s),
        "sfo" => handheld::sfo_file(s),
        "pbp" => handheld::pbp(s),
        "pkg" => handheld::pkg(s),
        "xbe" => console::xbe(s),
        "xex" => console::xex(s),
        "con" | "live" | "pirs" => console::stfs(s),
        "cdi" => disc::cdi(s),
        _ => None,
    };
    by_ext.or_else(|| match ext {
        "iso" | "bin" | "img" | "cso" | "xiso" | "mdf" => disc::image(s).or_else(|| if ext == "bin" { cart::mega_drive(s).or_else(|| cart::sega8(s, false)) } else { None }),
        _ => None,
    })
}

// ------------------------------------------------------------- helpers

/// "Code|Name" tables (comments with #)
fn table(data: &'static str, code: &str) -> Option<&'static str> {
    data.lines().filter(|l| !l.starts_with('#')).find_map(|l| {
        let (c, n) = l.split_once('|')?;
        (c == code && !n.is_empty()).then_some(n)
    })
}

/// A Nintendo publisher's two characters
fn nintendo_publisher(code: &[u8]) -> String {
    let (Some(a), Some(b)) = (code.first(), code.get(1)) else { return String::new() };
    if a.is_ascii_alphanumeric() && b.is_ascii_alphanumeric() {
        let s = format!("{}{}", *a as char, *b as char);
        table(include_str!("data/nintendo-publishers.txt"), &s).map_or_else(|| format!("Unknown ({s})"), str::to_string)
    } else {
        format!("Unknown ({a:02X} {b:02X})")
    }
}

/// The older, one-byte code
fn nintendo_publisher_old(code: u8) -> String {
    table(include_str!("data/nintendo-publishers.txt"), &format!("{code:02X}")).map_or_else(|| format!("Unknown ({code:02X})"), str::to_string)
}

/// Text that ends at its first NUL, without what cannot be printed
fn clean(s: &str) -> String {
    s.split('\0').next().unwrap_or("").replace("\r\n", "\n").replace('\r', "\n").chars().filter(|c| !c.is_control() || *c == '\n').collect::<String>().trim().to_string()
}

/// Western text (Windows-1252)
fn latin(b: &[u8]) -> String {
    clean(&encoding_rs::WINDOWS_1252.decode_without_bom_handling(b).0)
}

/// Japanese text where it is (Shift-JIS), else western
fn sjis(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    let (s, bad) = encoding_rs::SHIFT_JIS.decode_without_bom_handling(&b[..end]);
    if bad { latin(b) } else { clean(&s) }
}

fn utf16le(b: &[u8]) -> String {
    let u: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    clean(&String::from_utf16_lossy(&u))
}

fn utf16be(b: &[u8]) -> String {
    let u: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    clean(&String::from_utf16_lossy(&u))
}

/// UTF-8 up to its first NUL
fn utf8(b: &[u8]) -> String {
    clean(&String::from_utf8_lossy(b))
}

fn be16(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2).map_or(0, |x| u16::from_be_bytes([x[0], x[1]]))
}
fn le16(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2).map_or(0, |x| u16::from_le_bytes([x[0], x[1]]))
}
fn be32(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |x| u32::from_be_bytes([x[0], x[1], x[2], x[3]]))
}
fn le32(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
}
fn le64(b: &[u8], at: usize) -> u64 {
    u64::from(le32(b, at)) | u64::from(le32(b, at + 4)) << 32
}

/// Sizes as cartridges count them: "256 KiB", "4 MiB"
fn kib(n: u64) -> String {
    if n == 0 {
        String::new()
    } else if n >= 1 << 20 && n.is_multiple_of(1 << 20) {
        format!("{} MiB", n >> 20)
    } else if n >= 1024 {
        format!("{} KiB", n / 1024)
    } else {
        format!("{n} bytes")
    }
}

/// The names whose bit is set, in order
fn bits(value: u32, names: &[&str]) -> String {
    names.iter().enumerate().filter(|(i, n)| value >> i & 1 == 1 && !n.is_empty()).map(|(_, n)| *n).collect::<Vec<_>>().join(", ")
}

/// Regions by their bits; every one of them is "Region-Free"
fn regions(value: u32, names: &[&str]) -> String {
    let all = names.iter().enumerate().filter(|(_, n)| !n.is_empty()).fold(0u32, |a, (i, _)| a | 1 << i);
    if value & all == all { "Region-Free".to_string() } else { bits(value, names) }
}

/// "20011118" as "Nov 18, 2001"
fn date8(b: &[u8]) -> String {
    let s = latin(b);
    chrono::NaiveDate::parse_from_str(&s, "%Y%m%d").map_or(String::new(), |d| d.format(&crate::format::local_format(n_!("%b %-d, %Y"), &d)).to_string())
}

fn unix_date(t: u32) -> String {
    if t == 0 {
        return String::new();
    }
    chrono::DateTime::from_timestamp(i64::from(t), 0).map_or(String::new(), |d| d.format(&crate::format::local_format(n_!("%b %-d, %Y"), &d)).to_string())
}

/// Read `n` bytes at `at`; `None` when the file ends before
fn take(s: &mut dyn Source, at: u64, n: usize) -> Option<Vec<u8>> {
    let mut b = vec![0u8; n];
    (s.read_at(at, &mut b) == n).then_some(b)
}

/// What is there of it, up to `n`
fn upto(s: &mut dyn Source, at: u64, n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    let got = s.read_at(at, &mut b);
    b.truncate(got);
    b
}

#[cfg(test)]
mod tests;
