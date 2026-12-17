// SPDX-License-Identifier: GPL-3.0-or-later
//! Handhelds: cartridges, and the packages of Sony's.

use std::path::Path;

use super::source::Source;
use super::{
    RomInfo, be16, be32, bits, kib, latin, le16, le32, le64, nintendo_publisher, nintendo_publisher_old, regions, sjis, take, upto, utf8, utf16le,
};

// ------------------------------------------------------------- Game Boy

pub fn gb(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0x100, 0x50)?;
    // (the logo the console checks: its first bytes, Nintendo's or a clone's)
    if !matches!(&h[4..8], [0xCE, 0xED, 0x66, 0x66] | [0x00, 0x00, 0x00, 0x00] | [0x03, 0x73, 0x00, 0x83]) && (!header_sum_ok(&h) || h[0x34..0x4D].iter().all(|b| *b == 0)) {
        return None;
    }
    let color = h[0x43] & 0xC0;
    let mut r = RomInfo::new(if color & 0x80 != 0 { "Game Boy Color" } else { "Game Boy" });
    let new = h[0x4B] == 0x33;
    // three kinds: 16 letters, 15 and the Color flag, 11 and a game's code
    let id_ok = color & 0x80 != 0 && h[0x3F..0x43].iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) && h[0x42].is_ascii_uppercase() && matches!(h[0x3F], b'A' | b'B' | b'H' | b'K' | b'V');
    let end = if id_ok { 0x3F } else if h[0x43] < 0x80 { 0x44 } else { 0x43 };
    r.add("Title", sjis(&h[0x34..end]));
    if id_ok {
        r.add("Game ID", format!("{}{}", latin(&h[0x3F..0x43]), if new { latin(&h[0x44..0x46]) } else { format!("{:02X}", h[0x4B]) }));
    }
    r.add("Publisher", if new { nintendo_publisher(&h[0x44..0x46]) } else { nintendo_publisher_old(h[0x4B]) });
    let mut sys = Vec::new();
    if color != 0xC0 {
        sys.push("Game Boy");
    }
    if h[0x46] == 3 && new {
        sys.push("Super Game Boy");
    }
    if color & 0x80 != 0 {
        sys.push("Game Boy Color");
    }
    r.add("Runs on", sys.join(", "));
    r.add("Region Code", match h[0x4A] {
        0 => "Japanese",
        1 => "Non-Japanese",
        _ => "",
    });
    r.add("Revision", format!("{:02}", h[0x4C]));
    // RAM 1, Battery 2, Timer 4, Rumble 8, Tilt Sensor 16
    let (hw, f) = match h[0x47] {
        0 => ("ROM", 0),
        1 => ("MBC1", 0),
        2 => ("MBC1", 1),
        3 => ("MBC1", 3),
        5 => ("MBC2", 0),
        6 => ("MBC2", 2),
        8 => ("ROM", 1),
        9 => ("ROM", 3),
        0x0B => ("MMM01", 0),
        0x0C => ("MMM01", 1),
        0x0D => ("MMM01", 3),
        0x0F => ("MBC3", 6),
        0x10 => ("MBC3", 7),
        0x11 => ("MBC3", 0),
        0x12 => ("MBC3", 1),
        0x13 => ("MBC3", 3),
        0x15 => ("MBC4", 0),
        0x16 => ("MBC4", 1),
        0x17 => ("MBC4", 3),
        0x19 => ("MBC5", 0),
        0x1A => ("MBC5", 1),
        0x1B => ("MBC5", 3),
        0x1C => ("MBC5", 8),
        0x1D => ("MBC5", 9),
        0x1E => ("MBC5", 11),
        0x20 => ("MBC6", 0),
        0x22 => ("MBC7", 19),
        0xFC => ("POCKET CAMERA", 0),
        0xFD => ("BANDAI TAMA5", 0),
        0xFE => ("HuC3", 0),
        0xFF => ("HuC1", 3),
        _ => ("Unknown", 0),
    };
    r.add("Hardware", hw);
    r.add("Features", bits(f, &["RAM", "Battery", "Timer", "Rumble", "Tilt Sensor"]));
    r.add("ROM Size", match h[0x48] {
        n @ 0..=7 => kib(32768 << n),
        n @ 0x52..=0x54 => format!("{} KiB", [1152, 1280, 1536][usize::from(n - 0x52)]),
        _ => String::new(),
    });
    r.add("RAM Size", if hw == "MBC2" {
        "512 × 4 bits".to_string()
    } else {
        kib([0, 2048, 8192, 32768, 131_072, 65536].get(usize::from(h[0x49])).copied().unwrap_or(0))
    });
    r.add("Checksum", format!("0x{:02X} ({})", h[0x4D], if header_sum_ok(&h) { "valid" } else { "wrong" }));
    let want = be16(&h, 0x4E);
    let n = s.len() as usize;
    if (0x8000..=8 << 20).contains(&n)
        && let Some(d) = take(s, 0, n)
    {
        let sum = d.iter().enumerate().filter(|(i, _)| !matches!(i, 0x14E | 0x14F)).fold(0u16, |a, (_, b)| a.wrapping_add(u16::from(*b)));
        r.add("ROM Checksum", format!("0x{want:04X} ({})", if sum == want { "valid" } else { "wrong" }));
    }
    Some(r)
}

fn header_sum_ok(h: &[u8]) -> bool {
    h[0x34..0x4D].iter().fold(0u8, |a, b| a.wrapping_sub(*b).wrapping_sub(1)) == h[0x4D]
}

pub fn gba(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 0xC0)?;
    if h[0xB2] != 0x96 || (h[4..8] != [0x24, 0xFF, 0xAE, 0x51] && h[3] != 0xEA) {
        return None;
    }
    let mut r = RomInfo::new("Game Boy Advance");
    r.add("Title", latin(&h[0xA0..0xAC]));
    let id = &h[0xAC..0xB2];
    if id.iter().all(u8::is_ascii_alphanumeric) {
        r.add("Game ID", latin(id));
    }
    r.add("Publisher", nintendo_publisher(&h[0xB0..0xB2]));
    r.add("Region Code", gba_region(h[0xAF]));
    r.add("Revision", format!("{:02}", h[0xBC]));
    if h[3] == 0xEA {
        r.add("Entry Point", format!("0x{:08X}", (le32(&h, 0) & 0x00FF_FFFF) * 4 + 8));
    }
    let sum = h[0xA0..0xBD].iter().fold(0u8, |a, b| a.wrapping_sub(*b)).wrapping_sub(0x19);
    r.add("Checksum", format!("0x{:02X} ({})", h[0xBD], if sum == h[0xBD] { "valid" } else { "wrong" }));
    Some(r)
}

/// The fourth letter of Nintendo's game codes
pub(super) fn gba_region(c: u8) -> &'static str {
    match c {
        b'J' => "Japan",
        b'E' => "USA",
        b'P' | b'X' | b'Y' | b'Z' | b'V' => "Europe",
        b'D' => "Germany",
        b'F' => "France",
        b'S' => "Spain",
        b'I' => "Italy",
        b'H' => "Netherlands",
        b'K' => "South Korea",
        b'C' => "China",
        b'U' => "Australia",
        b'R' => "Russia",
        b'W' => "Taiwan",
        b'O' => "USA, Europe",
        b'A' => "Region-Free",
        _ => "",
    }
}

// --------------------------------------------------------------- DS, DSi

pub fn nds(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 0x200)?;
    if be16(&h, 0x15C) != 0x56CF && (h[0xC0..0xC4] != [0x24, 0xFF, 0xAE, 0x51] || h[0x15D] == 0) {
        return None;
    }
    let dsi = h[0x12] & 2 != 0;
    let mut r = RomInfo::new(if h[0x12] & 3 == 3 { "Nintendo DSi" } else { "Nintendo DS" });
    // the names the menu shows: "Title\nSubtitle\nCompany"
    let (icon, mut lines) = (le32(&h, 0x68), String::new());
    if icon != 0
        && let Some(b) = take(s, u64::from(icon), 0x440)
        && matches!(le16(&b, 0), 1..=3 | 0x103)
    {
        // (Japanese, then English)
        let (ja, en) = (utf16le(&b[0x240..0x340]), utf16le(&b[0x340..0x440]));
        lines = if en.is_empty() { ja } else { en };
    }
    r.add("Title", latin(&h[..12]));
    r.add("Full Title", lines);
    r.add("Game ID", latin(&h[0x0C..0x12]));
    r.add("Publisher", nintendo_publisher(&h[0x10..0x12]));
    r.add("Region Code", gba_region(h[0x0F]));
    r.add("Revision", format!("{:02}", h[0x1E]));
    r.add("Runs on", match h[0x12] & 3 {
        0 => "Nintendo DS",
        3 => "Nintendo DSi",
        _ => "Nintendo DS, Nintendo DSi",
    });
    r.add("DS Region Code", match h[0x1D] {
        0 => "Region-Free",
        0x40 => "South Korea",
        0x80 => "China",
        0xC0 => "South Korea, China",
        _ => "",
    });
    if dsi {
        let d = le32(&h, 0x1B0);
        r.add("DSi Region Code", if d == 0xFFFF_FFFF { "Region-Free".into() } else { regions(d, &["Japan", "USA", "Europe", "Australia", "China", "South Korea"]) });
    }
    if h[0x14] < 16 && h[0x14] > 0 {
        r.add("Card Size", kib(0x20000 << h[0x14]));
    }
    r.add("Used", kib(u64::from(le32(&h, 0x80)).next_multiple_of(1024)));
    if let Some(a) = take(s, 0x4000, 8) {
        r.add("Secure Area", if a == [0xFF, 0xDE, 0xFF, 0xE7, 0xFF, 0xDE, 0xFF, 0xE7] {
            "Decrypted"
        } else if le32(&h, 0x20) >= 0x8000 || a == [0; 8] {
            "None"
        } else {
            "Encrypted"
        });
    }
    Some(r)
}

// ------------------------------------------------------------------- 3DS

const N3DS_REGIONS: [&str; 7] = ["Japan", "USA", "Europe", "", "China", "South Korea", "Taiwan"];

/// The names and regions the HOME Menu shows
fn smdh(r: &mut RomInfo, b: &[u8]) -> bool {
    if b.len() < 0x2040 || &b[..4] != b"SMDH" {
        return false;
    }
    // English, or else the first there is
    let name = |i: usize| utf16le(&b[8 + i * 0x200..8 + i * 0x200 + 0x80]);
    let i = if name(1).is_empty() { (0..16).find(|i| !name(*i).is_empty()).unwrap_or(1) } else { 1 };
    let t = &b[8 + i * 0x200..];
    let (short, long) = (utf16le(&t[..0x80]), utf16le(&t[0x80..0x180]));
    r.add("Title", short.clone());
    if long != short {
        r.add("Full Title", long);
    }
    r.add("Publisher", utf16le(&t[0x180..0x200]));
    let reg = le32(b, 0x2018);
    r.add("Region Code", if reg == 0x7FFF_FFFF { "Region-Free".into() } else { regions(reg, &N3DS_REGIONS) });
    let f = le32(b, 0x2028);
    r.add("Features", bits(f, &["", "", "3D", "", "", "", "", "Save Data", "", "", "", "", "New 3DS only"]));
    true
}

fn ncch(r: &mut RomInfo, s: &mut dyn Source, at: u64) -> bool {
    let Some(h) = take(s, at, 0x200).filter(|h| &h[0x100..0x104] == b"NCCH") else { return false };
    // the icon's file, where nothing is encrypted
    if h[0x18F] & 4 != 0 {
        let exefs = at + u64::from(le32(&h, 0x1A0)) * 512;
        if let Some(d) = take(s, exefs, 0xA0)
            && let Some(f) = d.as_chunks::<16>().0.iter().find(|f| f.starts_with(b"icon\0"))
            && let Some(b) = take(s, exefs + 0x200 + u64::from(le32(f, 8)), 0x2040)
        {
            smdh(r, &b);
        }
    }
    let product = latin(&h[0x150..0x160]);
    r.add("Product Code", product.clone());
    if r.get("Region Code").is_none() && product.len() == 10 {
        r.add("Region Code", gba_region(product.as_bytes()[9]));
    }
    r.add("Title ID", title_id(le64(&h, 0x118)));
    if r.get("Publisher").is_none() {
        r.add("Publisher", nintendo_publisher(&h[0x110..0x112]));
    }
    r.add("Content Type", match h[0x18D] >> 2 {
        0 => "Application",
        1 => "System Update",
        2 => "Manual",
        3 => "Download Play",
        4 => "Trial",
        _ => "",
    });
    r.add("Runs on", if h[0x18C] == 2 { "New Nintendo 3DS" } else { "Nintendo 3DS" });
    r.add("Encryption", if h[0x18F] & 4 != 0 {
        "None"
    } else if h[0x18F] & 1 != 0 {
        "Fixed key"
    } else if h[0x18F] & 0x20 != 0 {
        "Seed"
    } else {
        "Standard"
    });
    true
}

fn title_id(id: u64) -> String {
    format!("{:08X}-{:08X}", id >> 32, id as u32)
}

pub fn n3ds(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 0x200)?;
    let mut r = RomInfo::new("Nintendo 3DS");
    if &h[0x100..0x104] == b"NCSD" {
        ncch(&mut r, s, u64::from(le32(&h, 0x120)) * 512);
        r.add("Card Size", kib(u64::from(le32(&h, 0x104)) * 512));
        r.add("Media ID", title_id(le64(&h, 0x108)));
        r.add("Card Type", match h[0x18D] {
            0 => "Inner Device",
            1 => "Card1",
            2 => "Card2",
            3 => "Extended Device",
            _ => "",
        });
        r.add("Format", "Cartridge image (CCI)");
        return Some(r);
    }
    if &h[0x100..0x104] == b"NCCH" {
        ncch(&mut r, s, 0);
        return Some(r);
    }
    if &h[..4] == b"3DSX" {
        r.system = "Nintendo 3DS Homebrew".into();
        if le16(&h, 4) >= 0x2C
            && let Some(b) = take(s, u64::from(le32(&h, 0x20)), 0x2040)
        {
            smdh(&mut r, &b);
        }
        return Some(r);
    }
    if &h[..4] == b"SMDH" {
        let b = take(s, 0, 0x2040)?;
        smdh(&mut r, &b);
        return Some(r);
    }
    // a CIA: certificates, ticket, the title's contents, then its icon
    if le32(&h, 0) == 0x2020 {
        let up = |n: u32| u64::from(n).next_multiple_of(64);
        let ticket = up(0x2020) + up(le32(&h, 8));
        let tmd = ticket + up(le32(&h, 12));
        let content = tmd + up(le32(&h, 16));
        let t = take(s, tmd, 0x208)?;
        if le32(&h, 0x14) != 0
            && let Some(b) = take(s, content + le64(&h, 0x18).next_multiple_of(64) + 0x400, 0x2040)
        {
            smdh(&mut r, &b);
        }
        if !ncch(&mut r, s, content) {
            r.add("Title ID", title_id(u64::from(be32(&t, 0x18C)) << 32 | u64::from(be32(&t, 0x190))));
        }
        let v = be16(&t, 0x1DC);
        r.add("Version", format!("{}.{}.{}", v >> 10, v >> 4 & 0x3F, v & 15));
        r.add("Format", "Installable package (CIA)");
        return Some(r);
    }
    None
}

/// Switch homebrew: the words in its NACP
pub fn nro(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 0x80)?;
    if &h[0x10..0x14] != b"NRO0" {
        return None;
    }
    let mut r = RomInfo::new("Nintendo Switch Homebrew");
    let at = u64::from(le32(&h, 0x18));
    if let Some(a) = take(s, at, 0x38).filter(|a| &a[..4] == b"ASET")
        && let Some(n) = take(s, at + le64(&a, 0x18), 0x3070)
    {
        if let Some(e) = n[..0x3000].as_chunks::<0x300>().0.iter().find(|e| e[0] != 0) {
            r.add("Title", utf8(&e[..0x200]));
            r.add("Author", utf8(&e[0x200..]));
        }
        r.add("Version", utf8(&n[0x3060..0x3070]));
    }
    Some(r)
}

// ----------------------------------------------------- other handhelds

pub fn virtual_boy(s: &mut dyn Source) -> Option<RomInfo> {
    let at = s.len().checked_sub(0x220)?;
    let h = take(s, at, 32)?;
    if h[0x19..0x1F].iter().any(|c| !c.is_ascii_alphanumeric()) && h[21..25] != [0; 4] {
        return None;
    }
    let mut r = RomInfo::new("Virtual Boy");
    r.add("Title", sjis(&h[..21]));
    r.add("Game ID", latin(&h[0x1B..0x1F]));
    r.add("Publisher", nintendo_publisher(&h[0x19..0x1B]));
    r.add("Region Code", gba_region(h[0x1E]));
    r.add("Revision", format!("{:02}", h[0x1F]));
    Some(r)
}

pub fn pokemon_mini(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0x2100, 0xD0)?;
    if &h[0xA4..0xAC] != b"NINTENDO" {
        return None;
    }
    let mut r = RomInfo::new("Pokémon mini");
    r.add("Title", sjis(&h[0xB0..0xBC]));
    r.add("Game ID", latin(&h[0xAC..0xB0]));
    r.add("Region Code", gba_region(h[0xAF]));
    Some(r)
}

pub fn lynx(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 64)?;
    if &h[..4] != b"LYNX" {
        return None;
    }
    let mut r = RomInfo::new("Atari Lynx");
    r.add("Title", latin(&h[0x0A..0x2A]));
    r.add("Manufacturer", latin(&h[0x2A..0x3A]));
    r.add("Rotation", match h[0x3A] {
        0 => "None",
        1 => "Left",
        2 => "Right",
        _ => "Unknown",
    });
    r.add("Bank 0 Size", kib(u64::from(le16(&h, 4)) * 256));
    r.add("Bank 1 Size", kib(u64::from(le16(&h, 6)) * 256));
    Some(r)
}

pub fn wonderswan(s: &mut dyn Source) -> Option<RomInfo> {
    let at = s.len().checked_sub(16)?;
    let h = take(s, at, 16)?;
    if h[5] != 0 || h[7] > 1 || h[10] > 9 {
        return None;
    }
    let color = h[7] == 1;
    let mut r = RomInfo::new(if color { "WonderSwan Color" } else { "WonderSwan" });
    let line = format!("{:02X}", h[6]);
    let entry = include_str!("data/wonderswan-publishers.txt").lines().find_map(|l| {
        let mut p = l.split('|');
        (p.next() == Some(line.as_str())).then(|| (p.next().unwrap_or(""), p.next().unwrap_or("")))
    });
    let code = entry.map_or("???", |e| e.0);
    if h[6] != 0 {
        r.add("Game ID", format!("SWJ-{code}{}{:02X}", if color { 'C' } else { '0' }, h[8]));
    }
    r.add("Publisher", entry.map_or_else(|| format!("Unknown ({})", h[6]), |e| e.1.to_string()));
    r.add("Revision", h[9].to_string());
    r.add("ROM Size", kib([128u64, 256, 512, 1024, 2048, 3072, 4096, 6144, 8192, 16384].get(usize::from(h[10])).copied().unwrap_or(0) * 1024));
    r.add("Save Memory", match h[11] {
        1 => "8 KiB (SRAM)",
        2 => "32 KiB (SRAM)",
        3 => "128 KiB (SRAM)",
        4 => "256 KiB (SRAM)",
        5 => "512 KiB (SRAM)",
        0x10 => "128 bytes (EEPROM)",
        0x20 => "2 KiB (EEPROM)",
        0x50 => "1 KiB (EEPROM)",
        _ => "None",
    });
    r.add("Features", if h[13] == 1 { "Real-Time Clock" } else { "" });
    r.add("Orientation", if h[12] & 1 != 0 { "Vertical" } else { "Horizontal" });
    let want = le16(&h, 14);
    let n = s.len() as usize;
    let sum = (n <= 16 << 20).then(|| take(s, 0, n)).flatten().map(|d| d[..n - 2].iter().fold(0u16, |a, b| a.wrapping_add(u16::from(*b))));
    r.add("Checksum", format!("0x{want:04X}{}", sum.map_or("", |c| if c == want { " (valid)" } else { " (wrong)" })));
    Some(r)
}

pub fn ngpc(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 64)?;
    if &h[..28] != b"COPYRIGHT BY SNK CORPORATION" && &h[..28] != b" LICENSED BY SNK CORPORATION" {
        return None;
    }
    let color = h[0x23] == 0x10;
    let mut r = RomInfo::new(if color { "Neo Geo Pocket Color" } else { "Neo Geo Pocket" });
    r.add("Title", latin(&h[0x24..0x30]));
    r.add("Product ID", format!("NEOP{:02X}{:02X}", h[0x21], h[0x20]));
    r.add("Publisher", if h[0] == b'C' { "SNK" } else { "Licensed by SNK" });
    r.add("Revision", format!("{:02}", h[0x22]));
    r.add("Entry Point", format!("0x{:08X}", le32(&h, 0x1C) & 0x00FF_FFFF));
    Some(r)
}

// ------------------------------------------------------------------ Sony

/// PARAM.SFO: names and values, as PSP, PS3 and Vita games have them
pub(super) fn sfo(b: &[u8]) -> Option<Vec<(String, String)>> {
    if b.len() < 20 || &b[..4] != b"\0PSF" {
        return None;
    }
    let (keys, data, n) = (le32(b, 8) as usize, le32(b, 12) as usize, le32(b, 16).min(256) as usize);
    let mut out = Vec::new();
    for i in 0..n {
        let e = b.get(20 + i * 16..36 + i * 16)?;
        let key = utf8(b.get(keys + usize::from(le16(e, 0))..)?.split(|c| *c == 0).next()?);
        let at = data + le32(e, 12) as usize;
        let v = match e[2..4] {
            [4, 4] => le32(b, at).to_string(),
            _ => utf8(b.get(at..(at + le32(e, 4) as usize).min(b.len())).unwrap_or(&[])),
        };
        out.push((key, v));
    }
    Some(out)
}

/// What an SFO says, as rows
pub(super) fn sfo_rows(r: &mut RomInfo, b: &[u8]) -> bool {
    let Some(kv) = sfo(b) else { return false };
    let get = |k: &str| kv.iter().find(|(n, _)| n == k).map_or(String::new(), |(_, v)| v.clone());
    let first = |ks: &[&str]| ks.iter().map(|k| get(k)).find(|v| !v.is_empty()).unwrap_or_default();
    r.add("Title", first(&["TITLE", "TITLE_01"]));
    let id = first(&["TITLE_ID", "DISC_ID"]);
    r.add("Game ID", id.clone());
    r.add("Region Code", sony_region(&id));
    r.add("Type", match get("CATEGORY").as_str() {
        "UG" => "UMD game",
        "EG" | "MG" => "PSP game (digital)",
        "ME" => "PS one Classic",
        "MS" => "Save data",
        "DG" => "PS3 disc game",
        "HG" => "PS3 game (digital)",
        "GD" => "Game data",
        "SD" => "Save data",
        "AP" | "AM" | "AV" | "AT" => "Application",
        "gd" | "gda" | "gdb" => "Game",
        "gp" => "Update",
        "ac" => "Add-on content",
        "1P" => "PS one Classic",
        "2P" => "PS2 Classic",
        "2G" => "PS2 game",
        "MN" => "PSP minis",
        "PE" | "PP" => "PSP remaster",
        _ => "",
    });
    r.add("Version", first(&["APP_VER", "DISC_VERSION", "VERSION"]));
    let os = first(&["PSP_SYSTEM_VER", "PS3_SYSTEM_VER", "PSP2_DISP_VER"]);
    r.add("Requires System", os.trim_start_matches('0').to_string());
    if let Ok(v) = get("PARENTAL_LEVEL").parse::<u32>()
        && v > 0
    {
        r.add("Parental Level", v.to_string());
    }
    if let (Ok(a), Ok(b)) = (get("DISC_NUMBER").parse::<u32>(), get("DISC_TOTAL").parse::<u32>())
        && b > 1
    {
        r.add("Disc #", format!("{a} of {b}"));
    }
    if let Ok(v) = get("RESOLUTION").parse::<u32>() {
        r.add("Resolution", bits(v, &["480p", "576p", "720p", "1080p"]));
    }
    if let Ok(v) = get("SOUND_FORMAT").parse::<u32>() {
        let s = [(1, "LPCM 2.0"), (4, "LPCM 5.1"), (16, "LPCM 7.1"), (0x100, "Dolby Digital"), (0x200, "DTS")];
        r.add("Sound", s.iter().filter(|(b, _)| v & b != 0).map(|(_, n)| *n).collect::<Vec<_>>().join(", "));
    }
    r.add("Content ID", get("CONTENT_ID"));
    true
}

/// "SLUS…", "BLES…", "NPUB…": where it was sold
pub(super) fn sony_region(id: &str) -> &'static str {
    let b = id.as_bytes();
    if b.len() < 4 {
        return "";
    }
    // (NP: the store's, the third letter; else the third too)
    match b[2] {
        b'U' => "USA",
        b'E' => "Europe",
        b'J' | b'P' => "Japan",
        b'K' => "South Korea",
        b'H' | b'A' => "Asia",
        b'C' if b[..2] == *b"SC" || b[..2] == *b"SL" => "Japan",
        b'I' => "International",
        _ => "",
    }
}

fn sfo_system(r: &mut RomInfo) {
    let id = r.get("Game ID").unwrap_or_default().to_string();
    r.system = match id.get(..2) {
        Some("UL" | "UC") => "PlayStation Portable",
        Some("PC") => "PlayStation Vita",
        Some("CU" | "PL") => "PlayStation 4",
        Some("BL" | "BC" | "MR") => "PlayStation 3",
        Some("SL" | "SC") => "PlayStation",
        _ if r.rows.iter().any(|(k, v)| k == "Type" && v.contains("PS3")) => "PlayStation 3",
        _ => "PlayStation",
    }
    .into();
}

pub fn sfo_file(s: &mut dyn Source) -> Option<RomInfo> {
    let b = upto(s, 0, 65536);
    let mut r = RomInfo::new("PlayStation");
    if !sfo_rows(&mut r, &b) {
        return None;
    }
    sfo_system(&mut r);
    Some(r)
}

/// EBOOT.PBP: a PSP program or a PS one Classic
pub fn pbp(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 40)?;
    if &h[..4] != b"\0PBP" {
        return None;
    }
    let (a, b) = (le32(&h, 8), le32(&h, 12));
    let mut r = RomInfo::new("PlayStation Portable");
    let d = take(s, u64::from(a), b.saturating_sub(a).min(65536) as usize)?;
    sfo_rows(&mut r, &d).then_some(r)
}

/// A Vita package: a zip with its SFO in it
pub fn vpk(path: &Path) -> Option<RomInfo> {
    use std::io::Read;
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()?;
    let mut b = Vec::new();
    z.by_name("sce_sys/param.sfo").ok()?.take(65536).read_to_end(&mut b).ok()?;
    let mut r = RomInfo::new("PlayStation Vita");
    sfo_rows(&mut r, &b).then_some(r)
}

/// A PS3, Vita or PS4 store package: what its header says in the open
pub fn pkg(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 0xC0)?;
    if &h[..4] == b"\x7FCNT" {
        let mut r = RomInfo::new("PlayStation 4");
        r.add("Content ID", latin(&h[0x40..0x64]));
        let id = latin(&h[0x47..0x50]);
        r.add("Game ID", id.clone());
        // its SFO, when it is not encrypted
        let (n, t) = (be32(&h, 0x10).min(1024), u64::from(be32(&h, 0x18)));
        for e in upto(s, t, n as usize * 32).as_chunks::<32>().0 {
            if be32(e, 0) == 0x1000 {
                let b = upto(s, u64::from(be32(e, 0x10)), be32(e, 0x14).min(65536) as usize);
                let mut f = RomInfo::new("PlayStation 4");
                if sfo_rows(&mut f, &b) {
                    return Some(f);
                }
            }
        }
        return Some(r);
    }
    if &h[..4] != b"\x7FPKG" {
        return None;
    }
    let cid = latin(&h[0x30..0x54]);
    let id = cid.get(7..16).unwrap_or("").to_string();
    let psp = be16(&h, 6) == 2;
    let mut r = RomInfo::new(if id.starts_with("PC") {
        "PlayStation Vita"
    } else if psp {
        "PlayStation Portable"
    } else {
        "PlayStation 3"
    });
    r.add("Game ID", id);
    r.add("Region Code", match cid.as_bytes().first() {
        Some(b'U') => "USA",
        Some(b'E') => "Europe",
        Some(b'J') => "Japan",
        Some(b'H') => "Asia",
        Some(b'K') => "South Korea",
        _ => "",
    });
    r.add("Content ID", cid);
    r.add("Signed for", if h[4] & 0x80 != 0 { "Retail" } else { "Debug" });
    let total = be32(&h, 0x18);
    let size = u64::from(total) << 32 | u64::from(be32(&h, 0x1C));
    if size > s.len() {
        r.add("State", "Incomplete: the file is smaller than the package");
    }
    Some(r)
}

/// A PSP disc's SFO, found by disc.rs
pub(super) fn psp_from_sfo(b: &[u8], of: &str) -> Option<RomInfo> {
    let mut r = RomInfo::new(of);
    sfo_rows(&mut r, b).then_some(r)
}
