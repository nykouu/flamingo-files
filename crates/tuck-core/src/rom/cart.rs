// SPDX-License-Identifier: GPL-3.0-or-later
//! Cartridges of the consoles under the television.

use crate::n_;
use super::source::{Part, Source};
use super::{
    RomInfo, be16, be32, bits, kib, latin, le16, nintendo_publisher, nintendo_publisher_old, regions, sjis, table, take, upto,
};

// ------------------------------------------------------------------ NES

/// A mapper's name, and whether it decides on the mirroring
fn nes_mapper(n: u32) -> (String, bool) {
    let row = table(include_str!("data/nes-mappers.txt"), &format!("{n:03}")).unwrap_or("");
    let (name, own) = row.rsplit_once('|').unwrap_or((row, ""));
    (if name.is_empty() { n.to_string() } else { format!("{n} - {name}") }, own == "M")
}

/// NES 2.0's sizes: a count of units, or 2^e × (2m + 1) bytes
fn nes2_size(lo: u8, hi: u8, unit: u64) -> u64 {
    if hi == 0xF {
        1u64.checked_shl(u32::from(lo >> 2)).unwrap_or(0).saturating_mul(u64::from(lo & 3) * 2 + 1)
    } else {
        (u64::from(hi) << 8 | u64::from(lo)) * unit
    }
}

pub fn nes(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 16)?;
    if &h[..4] == b"UNIF" {
        return Some(unif(s));
    }
    if &h[..4] != b"NES\x1A" {
        return fds(s);
    }
    let mut r = RomInfo::new("Nintendo Entertainment System");
    // (a size no file has is an old header's noise, not NES 2.0)
    let size = nes2_size(h[4], h[9] & 0x0F, 16384).saturating_add(nes2_size(h[5], h[9] >> 4, 8192));
    let nes2 = h[7] & 0x0C == 0x08 && (s.len() == 16 || size.saturating_add(16) <= s.len());
    // (old dumpers signed their work over the rest of the header)
    let old = !nes2 && (h[7] & 0x0C != 0 || h[12..16].iter().any(|b| *b != 0));
    r.add("Format", if nes2 { "NES 2.0" } else if old { "Archaic iNES" } else { "iNES" });
    let mut mapper = u32::from(h[6] >> 4);
    if !old {
        mapper |= u32::from(h[7] & 0xF0);
    }
    if nes2 {
        mapper |= u32::from(h[8] & 0x0F) << 8;
    }
    let (name, own_mirroring) = nes_mapper(mapper);
    r.add("Mapper", name);
    let (prg, chr);
    if nes2 {
        if h[8] >> 4 != 0 {
            r.add("Submapper", (h[8] >> 4).to_string());
        }
        prg = nes2_size(h[4], h[9] & 0x0F, 16384);
        chr = nes2_size(h[5], h[9] >> 4, 8192);
        r.add("TV Mode", ["NTSC", "PAL", "Dual (NTSC/PAL)", "Dendy"][usize::from(h[12] & 3)]);
    } else {
        prg = if h[4] == 0 { 4 << 20 } else { u64::from(h[4]) * 16384 };
        chr = u64::from(h[5]) * 8192;
        if !old && h[9] & 1 == 1 {
            r.add("TV Mode", "PAL");
        }
    }
    r.add("PRG ROM Size", kib(prg));
    r.add("CHR ROM Size", kib(chr));
    let ram = |v: u8| if v == 0 { 0 } else { 64u64 << v };
    if nes2 {
        r.add("PRG RAM Size", kib(ram(h[10] & 0x0F)));
        r.add("Save RAM (backed up)", kib(ram(h[10] >> 4)));
        r.add("CHR RAM Size", kib(ram(h[11] & 0x0F)));
        r.add("CHR RAM (backed up)", kib(ram(h[11] >> 4)));
    } else if chr == 0 {
        r.add("CHR RAM Size", kib(8192));
    }
    r.add("Mirroring", if h[6] & 8 != 0 { "Four Screens" } else if own_mirroring { "Mapper-controlled" } else if h[6] & 1 != 0 { "Vertical" } else { "Horizontal" });
    r.add("Features", bits(u32::from(h[6] >> 1), &["Battery", "Trainer"]));
    match h[7] & 3 {
        1 if !old => r.system = "Nintendo VS. System".into(),
        2 if !old => r.system = "PlayChoice-10".into(),
        _ => {}
    }
    // the cartridge's own words, at the end of its program
    let end = 16 + if h[6] & 4 != 0 { 512 } else { 0 } + prg;
    if let Some(f) = end.checked_sub(32).and_then(|at| take(s, at, 32)) {
        let sum = f[0x12..0x1A].iter().fold(0u8, |a, b| a.wrapping_add(*b));
        let n = usize::from(f[0x17]);
        if sum == 0 && (1..=16).contains(&n) && matches!(f[0x16], 1 | 2) && f[0x15] & 0x7F <= 4 {
            let t: Vec<u8> = f[..16].iter().copied().skip_while(|b| matches!(b, 0xFF | 0)).collect();
            let name = if f[0x16] == 2 { sjis(&t) } else { latin(&t) };
            if name.chars().count() > 1 && !name.contains('\u{FFFD}') {
                r.rows.insert(0, ("Title".into(), name));
                r.add("Publisher", nintendo_publisher_old(f[0x18]));
            }
        }
    }
    Some(r)
}

fn unif(s: &mut dyn Source) -> RomInfo {
    let mut r = RomInfo::new("Nintendo Entertainment System");
    r.add("Format", "UNIF");
    // chunks: a name of four letters, a length, the data
    let mut at = 32;
    for _ in 0..64 {
        let Some(c) = take(s, at, 8) else { break };
        let n = super::le32(&c, 4);
        let text = |s: &mut dyn Source| super::utf8(&upto(s, at + 8, n.min(256) as usize));
        match &c[..4] {
            b"NAME" => _ = r.add("Title", text(s)),
            b"MAPR" => _ = r.add("Board", text(s)),
            b"TVCI" => {
                let v = upto(s, at + 8, 1).first().copied().unwrap_or(3);
                r.add("TV Mode", ["NTSC", "PAL", "Dual (NTSC/PAL)"].get(usize::from(v)).copied().unwrap_or(""));
            }
            b"BATR" => _ = r.add("Features", "Battery"),
            _ => {}
        }
        at += 8 + u64::from(n);
    }
    r
}

/// A Famicom Disk System side
fn fds(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 16)?;
    let (at, format) = if &h[..4] == b"FDS\x1A" { (16, "FDS disk image (with fwNES header)") } else { (0, "FDS disk image") };
    let d = take(s, at, 56)?;
    if &d[..15] != b"\x01*NINTENDO-HVC*" {
        return None;
    }
    let mut r = RomInfo::new("Famicom Disk System");
    r.add("Format", format);
    r.add("Game ID", format!("{}{}", ["FMC", "FSC"].get(usize::from(d[0x35])).copied().unwrap_or("FMC"), latin(&d[0x10..0x13])).replace("FMC", "FMC-").replace("FSC", "FSC-"));
    r.add("Publisher", table(include_str!("data/fds-publishers.txt"), &format!("{:02X}", d[0x0F])).map_or_else(|| format!("Unknown ({:02X})", d[0x0F]), str::to_string));
    r.add("Revision", format!("{:02}", d[0x14]));
    // (the year of the emperor's reign, in decimal digits: Showa, from 1925)
    let bcd = |b: u8| u32::from(b >> 4) * 10 + u32::from(b & 15);
    let (y, m, day) = (bcd(d[0x1F]), bcd(d[0x20]), bcd(d[0x21]));
    let year = if (58..=99).contains(&y) { y + 1925 } else { y + 1988 };
    if let Some(dt) = chrono::NaiveDate::from_ymd_opt(year as i32, m, day).filter(|_| y > 0) {
        r.add("Manufacturing Date", dt.format(&crate::format::local_format(n_!("%b %-d, %Y"), &dt)).to_string());
    }
    if &h[..4] == b"FDS\x1A" {
        r.add("Disk Sides", h[4].to_string());
    }
    Some(r)
}

// ----------------------------------------------------------------- SNES

const SNES_REGIONS: [&str; 0x15] = [
    "Japan", "North America", "Europe", "Scandinavia", "", "", "France", "Netherlands", "Spain", "Germany", "Italy", "China", "", "South Korea", "All", "Canada",
    "Brazil", "Australia", "Other", "Other", "Other",
];

/// The mapping byte: its name, whether it is HiROM's, and whether it is the
/// title's 22nd letter instead (a few games run over)
fn snes_mapping(title_end: u8, m: u8) -> Option<(&'static str, bool, bool)> {
    Some(match m {
        0x20 => ("LoROM", false, false),
        0x21 => ("HiROM", true, false),
        0x22 => ("LoROM + S-DD1", false, false),
        0x23 => ("LoROM + SA-1", false, false),
        0x25 => ("ExHiROM", true, false),
        0x30 => ("LoROM + FastROM", false, false),
        0x31 => ("HiROM + FastROM", true, false),
        0x32 => ("ExLoROM + FastROM", false, false),
        0x35 => ("ExHiROM + FastROM", true, false),
        0x3A => ("HiROM + SPC7110", true, false),
        b'A' if title_end == b'I' => ("LoROM", false, true),
        b'D' if title_end == b'N' => ("LoROM", false, true),
        b'E' if matches!(title_end, b'S' | b'N') => ("LoROM", false, true),
        b'F' if title_end == b'L' => ("LoROM", false, true),
        b'N' if title_end == b'O' => ("LoROM", false, true),
        b'P' if title_end == b'I' => ("LoROM", false, true),
        b'R' if title_end == b'E' => ("LoROM", false, true),
        b'S' if title_end == b'R' => ("LoROM", false, true),
        _ => return None,
    })
}

/// (the header, from 0x10 bytes before its title)
fn snes_header_ok(h: &[u8], hi: bool) -> bool {
    let t = &h[0x10..0x25];
    let n = t.iter().position(|c| *c == 0).unwrap_or(t.len());
    if n == 0 || t[..n].iter().any(|c| c & 0xE0 == 0) {
        return false;
    }
    let Some((_, is_hi, _)) = snes_mapping(h[0x24], h[0x25]) else { return false };
    let (kind, chip) = (h[0x26] & 0x0F, h[0x26] & 0xF0);
    if is_hi != hi || matches!(kind, 7 | 8 | 0x0B..=0x0E) || (0x60..0xE0).contains(&chip) {
        return false;
    }
    let (inv, sum) = (le16(h, 0x2C), le16(h, 0x2E));
    sum == !inv || (sum == 0 && inv == 0)
}

fn bsx_header_ok(h: &[u8], hi: bool) -> bool {
    let right = match h[0x28] {
        0x20 | 0x22 | 0x23 | 0x30 => !hi,
        0x21 | 0x31 => hi,
        _ => false,
    };
    !matches!(h[0x10], 0 | b' ') && right && matches!(h[0x2A], 0x33 | 0 | 0xFF) && matches!(super::le32(h, 2), 0 | 0x100 | 0x200)
}

pub fn snes(s: &mut dyn Source) -> Option<RomInfo> {
    // (copiers put 512 bytes of their own first)
    let skip = if s.len() % 1024 == 512 { 512 } else { 0 };
    let mut p = Part { of: s, start: skip };
    for (at, hi) in [(0x7FB0u64, false), (0xFFB0, true), (0x40_7FB0, false), (0x40_FFB0, true)] {
        let Some(h) = take(&mut p, at, 0x50) else { continue };
        if snes_header_ok(&h, hi) {
            return Some(snes_info(&h, &mut p));
        }
        if at < 0x10000 && bsx_header_ok(&h, hi) {
            return Some(bsx_info(&h));
        }
    }
    None
}

fn snes_publisher(h: &[u8]) -> String {
    if h[0x2A] == 0x33 { nintendo_publisher(&h[..2]) } else { nintendo_publisher_old(h[0x2A]) }
}

fn snes_info(h: &[u8], s: &mut dyn Source) -> RomInfo {
    let mut r = RomInfo::new("Super Nintendo");
    let new = h[0x2A] == 0x33;
    let japan = h[0x29] == 0 || (new && h[5] == b'J');
    let raw = &h[0x10..0x25];
    let raw = &raw[..raw.iter().rposition(|c| !matches!(c, 0 | b' ' | 0xFF)).map_or(0, |i| i + 1)];
    let mut title = if japan { sjis(raw) } else { latin(raw) };
    let map = snes_mapping(h[0x24], h[0x25]);
    if map.is_some_and(|(_, _, extra)| extra) {
        title.push(h[0x25] as char);
    }
    r.add("Title", title);
    let id = &h[2..6];
    if new && id[0].is_ascii_alphanumeric() && id[1].is_ascii_alphanumeric() {
        let n = if id[2].is_ascii_alphanumeric() && id[3].is_ascii_alphanumeric() { 4 } else { 2 };
        let (a, b) = match h[0x29] {
            0 => ("SHVC-", "-JPN"),
            1 => ("SNS-", "-USA"),
            2 => ("SNSP-", "-EUR"),
            3 => ("SNSP-", "-SCN"),
            6 => ("SNSP-", "-FRA"),
            7 => ("SNSP-", "-HOL"),
            8 => ("SNSP-", "-ESP"),
            9 => ("SNSP-", "-NOE"),
            10 => ("SNSP-", "-ITA"),
            11 => ("SNSN-", "-ROC"),
            13 => ("SNSN-", "-KOR"),
            15 => ("SNS-", "-CAN"),
            16 => ("SNS-", "-BRA"),
            17 => ("SNSP-", "-AUS"),
            18 => ("SNSP-", "-SCN"),
            _ => ("", ""),
        };
        r.add("Game ID", format!("{a}{}{b}", latin(&id[..n])));
    }
    r.add("Publisher", snes_publisher(h));
    r.add("Region Code", SNES_REGIONS.get(usize::from(h[0x29])).filter(|n| !n.is_empty()).map_or_else(|| format!("Unknown (0x{:02X})", h[0x29]), |n| (*n).to_string()));
    r.add("Revision", format!("{:02}", h[0x2B]));
    if let Some((m, _, _)) = map {
        r.add("ROM Mapping", m);
    }
    // what is on the board
    let chip = match h[0x26] >> 4 {
        0 => "DSP-1",
        1 => "Super FX",
        2 => "OBC-1",
        3 => "SA-1",
        4 => "S-DD1",
        5 => "S-RTC",
        0xF => match h[0x0F] {
            0 => "SPC7110",
            1 => "ST010/ST011",
            2 => "ST018",
            0x10 => "CX4",
            _ => "Custom chip",
        },
        _ => "Other chip",
    };
    let hw = match h[0x26] & 0x0F {
        0 => "ROM".to_string(),
        1 => "ROM, RAM".to_string(),
        2 => "ROM, RAM, Battery".to_string(),
        3 => format!("ROM, {chip}"),
        4 => format!("ROM, RAM, {chip}"),
        5 => format!("ROM, RAM, Battery, {chip}"),
        6 => format!("ROM, Battery, {chip}"),
        9 => format!("ROM, RAM, Battery, RTC-4513, {chip}"),
        0xA => format!("ROM, RAM, Battery, {chip}"),
        _ => String::new(),
    };
    r.add("Cartridge HW", hw);
    if h[0x27] > 0 && h[0x27] < 16 {
        r.add("ROM Size", kib(1024 << h[0x27]));
    }
    if h[0x28] > 0 && h[0x28] < 12 {
        r.add("RAM Size", kib(1024 << h[0x28]));
    }
    let want = le16(h, 0x2E);
    let check = snes_checksum(s).filter(|_| want != 0);
    r.add("Checksum", format!("0x{want:04X}{}", check.map_or("", |c| if c == want { " (valid)" } else { " (wrong)" })));
    r
}

/// The sum of every byte; a size that is no power of two repeats its last part
fn snes_checksum(s: &mut dyn Source) -> Option<u16> {
    let n = s.len() as usize;
    if !(0x20000..=8 << 20).contains(&n) || !n.is_multiple_of(1024) {
        return None;
    }
    let d = take(s, 0, n)?;
    let sum = |b: &[u8]| b.iter().fold(0u32, |a, x| a.wrapping_add(u32::from(*x)));
    let big = if n.is_power_of_two() { n } else { n.next_power_of_two() / 2 };
    let rest = n - big;
    let mut v = sum(&d[..big]);
    if rest > 0 {
        if !rest.is_power_of_two() {
            return None;
        }
        v = v.wrapping_add(sum(&d[big..]).wrapping_mul((big / rest) as u32));
    }
    Some(v as u16)
}

fn bsx_info(h: &[u8]) -> RomInfo {
    let mut r = RomInfo::new("Satellaview BS-X");
    r.add("Title", sjis(&h[0x10..0x20]));
    r.add("Publisher", snes_publisher(h));
    r.add("ROM Mapping", snes_mapping(0, h[0x28]).map_or("", |m| m.0));
    let (m, d) = (h[0x26] >> 4, h[0x27] >> 3);
    if let Some(d) = chrono::NaiveDate::from_ymd_opt(1996, u32::from(m), u32::from(d)) {
        r.add("Date", d.format(&crate::format::local_format(n_!("%b %-d"), &d)).to_string());
    }
    r.add("Program Type", match super::le32(h, 2) {
        0 => "65c816",
        0x100 => "BS-X Script",
        _ => "SA-1",
    });
    let starts = le16(h, 0x24);
    r.add("Limited Starts", if starts & 0x8000 == 0 { "Unlimited".to_string() } else { (starts & 0x7FFF).count_ones().to_string() });
    r
}

// ------------------------------------------------------------------ N64

pub fn n64(s: &mut dyn Source) -> Option<RomInfo> {
    let mut h = take(s, 0, 64)?;
    // in the order of whichever copier made it
    let order = match &h[..4] {
        [0x80, 0x37, 0x12, 0x40] => "Big-endian (.z64)",
        [0x37, 0x80, 0x40, 0x12] => {
            h.as_chunks_mut::<2>().0.iter_mut().for_each(|c| c.swap(0, 1));
            "Byteswapped (.v64)"
        }
        [0x40, 0x12, 0x37, 0x80] => {
            h.as_chunks_mut::<4>().0.iter_mut().for_each(|c| c.reverse());
            "Little-endian (.n64)"
        }
        [0x80, ..] if h[0x3B..0x3F].iter().all(u8::is_ascii_alphanumeric) => "Big-endian (.z64)",
        _ => return None,
    };
    let mut r = RomInfo::new("Nintendo 64");
    r.add("Title", sjis(&h[0x20..0x34]));
    let id = latin(&h[0x3B..0x3F]);
    r.add("Game ID", id.clone());
    r.add("Region Code", match id.chars().nth(3) {
        Some('7') => "Beta",
        Some('A') => "Japan, USA",
        Some('B') => "Brazil",
        Some('C') => "China",
        Some('D') => "Germany",
        Some('E') => "USA",
        Some('F') => "France",
        Some('G') => "Gateway 64 (NTSC)",
        Some('H') => "Netherlands",
        Some('I') => "Italy",
        Some('J') => "Japan",
        Some('K') => "South Korea",
        Some('L') => "Gateway 64 (PAL)",
        Some('N') => "Canada",
        Some('P' | 'X' | 'Y' | 'Z') => "Europe",
        Some('S') => "Spain",
        Some('U') => "Australia",
        Some('W') => "Scandinavia",
        _ => "",
    });
    r.add("Media", match id.chars().next() {
        Some('N') => "Cartridge",
        Some('C') => "Cartridge (expandable by a disk)",
        Some('D') => "64DD disk",
        Some('E') => "64DD disk (expansion)",
        Some('Z') => "Aleck64 cartridge",
        _ => "",
    });
    r.add("Revision", format!("{:02}", h[0x3F]));
    r.add("Entry Point", format!("0x{:08X}", be32(&h, 8)));
    if h[12] == 0 && h[13] == 0 && h[15].is_ascii_uppercase() {
        r.add("OS Version", format!("OS{}.{}{}", h[14] / 10, h[14] % 10, h[15] as char));
    }
    let clock = be32(&h, 4) & !0xF;
    r.add("Clock Rate", if clock == 0 { "0 (default)".to_string() } else { format!("{:.3} MHz", f64::from(clock) / 1e6) });
    r.add("CRCs", format!("0x{:08X} 0x{:08X}", be32(&h, 16), be32(&h, 20)));
    r.add("Byte Order", order);
    Some(r)
}

// ----------------------------------------------------------------- Sega

/// The letters of a Mega Drive's or a Saturn's controllers
fn md_devices(b: &[u8]) -> String {
    const NAMES: [(u8, &str); 15] = [
        (b'J', "Joypad"),
        (b'6', "6-button"),
        (b'0', "SMS Joypad"),
        (b'A', "Analog"),
        (b'4', "Team Player"),
        (b'G', "Light Gun"),
        (b'K', "Keyboard"),
        (b'R', "Serial I/O"),
        (b'P', "Printer"),
        (b'T', "Tablet"),
        (b'B', "Trackball"),
        (b'V', "Paddle"),
        (b'F', "Floppy Drive"),
        (b'C', "CD-ROM"),
        (b'L', "Activator"),
    ];
    NAMES.iter().filter(|(c, _)| b.contains(c)).map(|(_, n)| *n).collect::<Vec<_>>().join(", ")
}

/// Japan 1, Asia 2, USA 4, Europe 8
pub(super) fn md_regions(b: &[u8]) -> u32 {
    let gap = |c: Option<&u8>| c.is_none_or(|c| *c == 0 || c.is_ascii_whitespace());
    if b.len() < 3 || b.iter().any(|c| c & 0x80 != 0) {
        return 0;
    }
    let mut v = 0;
    if b[0].is_ascii_alphanumeric() && gap(b.get(1)) {
        v = match b[0].to_ascii_uppercase() {
            c @ b'0'..=b'9' => u32::from(c - b'0'),
            b'E' => 8,
            c @ b'A'..=b'F' => u32::from(c - b'A') + 10,
            b'W' => 15,
            _ => 0,
        };
    } else if matches!(b[0], b'8' | b'E') && gap(b.get(2)) {
        v = 8;
    } else if b[0] < 16 {
        v = u32::from(b[0]);
    }
    if v != 0 {
        return v;
    }
    match &b[..3].to_ascii_uppercase()[..] {
        b"EUR" => 8,
        b"USA" => 4,
        b"JPN" | b"JAP" => 3,
        _ => {
            for (i, c) in b.iter().enumerate() {
                if i >= 3 && gap(Some(c)) {
                    break;
                }
                v |= match c {
                    b'J' | b'K' => 3,
                    b'U' => 4,
                    b'E' | b'G' | b'S' => 8,
                    _ => 0,
                };
            }
            v
        }
    }
}

/// "(C)T-48 1992.FEB": whose T-48 is
fn sega_publisher(copyright: &[u8]) -> String {
    let Some(c) = copyright.strip_prefix(b"(C)") else { return String::new() };
    if c.starts_with(b"SEGA") {
        return "Sega".into();
    }
    let Some(c) = c.strip_prefix(b"T") else { return String::new() };
    sega_t_code(c.strip_prefix(b"-").unwrap_or(c))
}

/// The company of a "T-48…" code's digits
pub(super) fn sega_t_code(c: &[u8]) -> String {
    let n: u32 = c.iter().take(3).take_while(|b| b.is_ascii_digit()).fold(0, |a, b| a * 10 + u32::from(b - b'0'));
    if n == 0 { String::new() } else { table(include_str!("data/sega-publishers.txt"), &n.to_string()).map_or_else(|| format!("T-{n}"), str::to_string) }
}

pub fn mega_drive(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 0x200)?;
    if super::be16(&h, 8) == 0xAABB && !h[0x100..].starts_with(b"SEGA") {
        // a Super Magic Drive's: 512 bytes of its own, then halves of 16 KB
        // interleaved
        let b = take(s, 512, 16384)?;
        let mut d = vec![0u8; 0x200];
        for i in 0..0x100 {
            d[i * 2 + 1] = b[i];
            d[i * 2] = b[8192 + i];
        }
        return md_info(&d, None);
    }
    md_info(&h, Some(s))
}

/// The header at 0x100 (a Mega CD's disc has it in its first sector too)
pub(super) fn md_info(h: &[u8], whole: Option<&mut dyn Source>) -> Option<RomInfo> {
    let sys = latin(&h[0x100..0x110]);
    let up = sys.to_ascii_uppercase();
    // (Korea's and some of Japan's Picos are not signed by Sega)
    let pico = up.contains("PICO") || up.starts_with("IMA IK");
    if !up.trim_start().starts_with("SEGA") && !pico {
        return None;
    }
    let mut r = RomInfo::new(if up.contains("32X") {
        "Sega 32X"
    } else if pico {
        "Sega Pico"
    } else {
        "Sega Mega Drive / Genesis"
    });
    // (early ones gave the titles 32 letters, not 48)
    let early = matches!(h[0x180], 0 | b' ') && h[0x160..].starts_with(b"GM");
    let (exp, serial, n) = if early { (0x140, 0x160, 32) } else { (0x150, 0x180, 48) };
    let squeeze = |t: String| t.split_whitespace().collect::<Vec<_>>().join(" ");
    let (dom, ex) = (squeeze(sjis(&h[0x120..0x120 + n])), squeeze(sjis(&h[exp..exp + n])));
    if dom == ex || ex.is_empty() {
        r.add("Title", dom);
    } else {
        r.add("Domestic Title", dom);
        r.add("Export Title", ex);
    }
    r.add("Serial Number", latin(&h[serial..serial + 14]));
    r.add("Publisher", sega_publisher(&h[0x110..0x120]));
    r.add("Copyright", sjis(&h[0x110..0x120]));
    let mut reg = md_regions(&h[0x1F0..0x200]);
    if early && reg == 0 {
        reg = 1;
    }
    r.add("Region Code", regions(reg, &["Japan", "Asia", "USA", "Europe"]));
    r.add("I/O Support", md_devices(&h[serial + 16..serial + 32]));
    if &h[0x1B0..0x1B2] == b"RA" && !early {
        let (a, b) = (be32(h, 0x1B4), be32(h, 0x1B8));
        if b > a {
            // (on one half of the bus, every other address)
            let n = u64::from(b - a) + 1;
            let n = if h[0x1B2] & 0x10 != 0 { n.div_ceil(2) } else { n };
            r.add("Save RAM", format!("{}{}", kib(n.next_multiple_of(1024)), if h[0x1B2] & 0x40 != 0 { " (battery)" } else { "" }));
        }
    }
    r.add("Header", sys);
    let want = be16(h, serial + 14);
    let sum = whole.and_then(|s| {
        // (of everything after the header, by words)
        // (up to the end the header gives: Sonic & Knuckles has the game
        // put on top of it after that)
        let end = be32(h, if early { 0x184 } else { 0x1A4 }) as usize + 1;
        let n = if end > 0x8000 { end.min(s.len() as usize) } else { s.len() as usize };
        if !(0x8000..=8 << 20).contains(&n) || want == 0 {
            return None;
        }
        Some(take(s, 0x200, n - 0x200)?.as_chunks::<2>().0.iter().fold(0u16, |a, w| a.wrapping_add(u16::from_be_bytes([w[0], w[1]]))))
    });
    r.add("Checksum", format!("0x{want:04X}{}", sum.map_or("", |c| if c == want { " (valid)" } else { " (wrong)" })));
    Some(r)
}

/// Master System and Game Gear
pub fn sega8(s: &mut dyn Source, named_gg: bool) -> Option<RomInfo> {
    let h = [0x7FF0u64, 0x3FF0, 0x1FF0].iter().find_map(|at| take(s, *at, 16).filter(|h| &h[..8] == b"TMR SEGA"))?;
    let gg = match h[15] >> 4 {
        5..=7 => true,
        3 | 4 => false,
        _ => named_gg,
    };
    let mut r = RomInfo::new(if gg { "Game Gear" } else { "Sega Master System" });
    // a homebrew's own words
    let sdsc = take(s, 0x7FE0, 16).filter(|d| &d[..4] == b"SDSC");
    let mut rest = Vec::new();
    if let Some(d) = sdsc {
        let mut text = |p: u16| if matches!(p, 0 | 0xFFFF) { String::new() } else { latin(&upto(s, u64::from(p), 256)) };
        let (author, name, about) = (text(le16(&d, 10)), text(le16(&d, 12)), text(le16(&d, 14)));
        r.add("Title", name);
        r.add("Author", author);
        rest.push(("Version", format!("{:X}.{:02X}", d[4], d[5])));
        let bcd = |b: u8| i32::from(b >> 4) * 10 + i32::from(b & 15);
        if let Some(d) = chrono::NaiveDate::from_ymd_opt(bcd(d[9]) * 100 + bcd(d[8]), bcd(d[7]) as u32, bcd(d[6]) as u32) {
            rest.push(("Build Date", d.format(&crate::format::local_format(n_!("%b %-d, %Y"), &d)).to_string()));
        }
        rest.push(("Description", about));
    }
    let digit = |d: u8| if d < 10 { d.to_string() } else { format!("1{}", d - 10) };
    let first = if h[14] >> 4 == 0 { String::new() } else { digit(h[14] >> 4) };
    r.add("Product Code", format!("{first}{:02X}{:02X}", h[13], h[12]));
    r.add("Region Code", match h[15] >> 4 {
        3 | 5 => "Japan",
        4 | 6 => "Export",
        7 => "Worldwide",
        _ => "Unknown",
    });
    r.add("Revision", digit(h[14] & 15));
    r.add("ROM Size", match h[15] & 15 {
        0xA => "8 KiB",
        0xB => "16 KiB",
        0xC => "32 KiB",
        0xD => "48 KiB",
        0xE => "64 KiB",
        0xF => "128 KiB",
        0 => "256 KiB",
        1 => "512 KiB",
        2 => "1 MiB",
        _ => "",
    });
    r.add("Checksum", format!("0x{:04X}", le16(&h, 10)));
    for (k, v) in rest {
        r.add(k, v);
    }
    Some(r)
}

// ---------------------------------------------------------------- Atari

pub fn atari7800(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 128)?;
    if &h[1..10] != b"ATARI7800" {
        return None;
    }
    let mut r = RomInfo::new("Atari 7800");
    r.add("Title", latin(&h[0x11..0x31]));
    r.add("ROM Size", kib(u64::from(be32(&h, 0x31))));
    r.add("TV Type", if h[0x39] & 1 == 0 { "NTSC" } else { "PAL" });
    let pad = |c: u8| {
        ["None", "Joystick (7800)", "Light Gun", "Paddle", "Trakball", "Joystick (2600)", "Driving (2600)", "Keyboard (2600)", "Mouse (Atari ST)", "Mouse (Amiga)", "AtariVox / SaveKey", "SNES2Atari"]
            .get(usize::from(c))
            .copied()
            .unwrap_or("Unknown")
    };
    r.add("Controller 1", pad(h[0x37]));
    r.add("Controller 2", pad(h[0x38]));
    r.add("Save Device", bits(u32::from(h[0x3A]), &["High Score Cart", "SaveKey / AtariVox"]));
    Some(r)
}
