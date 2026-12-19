// SPDX-License-Identifier: GPL-3.0-or-later
//! GameCube, Wii, Wii U and Xbox: discs and programs.

use super::handheld::gba_region;
use super::source::{Blocks, Part, Source};
use super::wia::Wia;
use super::{RomInfo, be16, be32, bits, kib, latin, le32, nintendo_publisher, regions, sjis, table, take, unix_date, upto, utf16be, utf16le, utf8};

// ------------------------------------------------------ GameCube and Wii

/// Any of the ways a GameCube or Wii disc is kept
pub fn gamecube(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 0x100)?;
    let (mut r, format) = match &h[..4] {
        b"WBFS" => (gc_disc(&mut Blocks::wbfs(s)?)?, "WBFS"),
        b"CISO" => (gc_disc(&mut Blocks::gc_ciso(s)?)?, "CISO"),
        [0x01, 0xC0, 0x0B, 0xB1] => (gc_disc(&mut Blocks::gcz(s)?)?, "GCZ"),
        b"RVZ\x01" | b"WIA\x01" => {
            // (the disc's first 128 bytes are kept as they are; a GameCube
            // disc is read through, its names from its banner as an ISO's)
            let mut r = match Wia::open(s).and_then(|mut w| gc_disc(&mut w)) {
                Some(r) => r,
                None => gc_header(&take(s, 0x58, 0x80)?)?,
            };
            r.add("Compression", match be32(&h, 0x4C) {
                0 => "None",
                1 => "Purge",
                2 => "bzip2",
                3 => "LZMA",
                4 => "LZMA2",
                5 => "Zstandard",
                _ => "Unknown",
            });
            r.add("Disc Size", kib(u64::from(be32(&h, 0x24)) << 32 | u64::from(be32(&h, 0x28))));
            (r, if h[0] == b'R' { "RVZ" } else { "WIA" })
        }
        [0xAE, 0x0F, 0x38, 0xA2] => {
            let start = u64::from(be32(&h, 8));
            (gc_disc(&mut Part { of: s, start })?, "TGC")
        }
        _ => (gc_disc(s)?, ""),
    };
    r.add("Format", format);
    Some(r)
}

fn gc_header(h: &[u8]) -> Option<RomInfo> {
    let wii = be32(h, 0x18) == 0x5D1C_9EA3;
    if !wii && be32(h, 0x1C) != 0xC233_9F3D {
        return None;
    }
    let mut r = RomInfo::new(if wii { "Wii" } else { "GameCube" });
    let japan = h[3] == b'J';
    r.add("Title", if japan { sjis(&h[0x20..0x60]) } else { latin(&h[0x20..0x60]) });
    r.add("Game ID", latin(&h[..6]));
    r.add("Publisher", nintendo_publisher(&h[4..6]));
    r.add("Disc #", (u32::from(h[6]) + 1).to_string());
    r.add("Revision", format!("{:02}", h[7]));
    Some(r)
}

fn gc_region(code: u32, letter: u8) -> &'static str {
    match code {
        0 => {
            if letter == b'W' { "Taiwan" } else { "Japan" }
        }
        1 => "USA",
        2 => "Europe",
        3 => "Region-Free",
        4 => "South Korea",
        5 => "China",
        6 => "Taiwan",
        _ => "",
    }
}

pub(super) fn gc_disc(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 0x80)?;
    let mut r = gc_header(&h)?;
    if r.system == "Wii" {
        if let Some(b) = take(s, 0x4E000, 0x20) {
            r.add("Region Code", gc_region(be32(&b, 0), h[3]));
            let age = |v: u8, who: &str| if v & 0x80 == 0 && v & 0x1F > 0 { format!("{who} {}", v & 0x1F) } else { String::new() };
            let ages: Vec<_> = [age(b[0x10], "CERO"), age(b[0x11], "ESRB"), age(b[0x13], "USK"), age(b[0x14], "PEGI")].into_iter().filter(|s| !s.is_empty()).collect();
            r.add("Age Ratings", ages.join(", "));
        }
        // its partitions: four lists of them
        if let Some(t) = take(s, 0x40000, 32) {
            let mut names = Vec::new();
            for v in 0..4 {
                let (n, at) = (be32(&t, v * 8).min(16), u64::from(be32(&t, v * 8 + 4)) << 2);
                for p in upto(s, at, n as usize * 8).as_chunks::<8>().0 {
                    names.push(match be32(p, 4) {
                        0 => "Game".to_string(),
                        1 => "Update".to_string(),
                        2 => "Channel".to_string(),
                        k if k.to_be_bytes().iter().all(u8::is_ascii_alphanumeric) => latin(&k.to_be_bytes()),
                        k => format!("{k:08X}"),
                    });
                }
            }
            r.add("Partitions", names.join(", "));
        }
        return Some(r);
    }
    if let Some(b) = take(s, 0x458, 4) {
        r.add("Region Code", gc_region(be32(&b, 0), h[3]));
    }
    // opening.bnr: the names the console's menu shows
    if let Some(b) = gc_file(s, "opening.bnr").and_then(|(at, n)| take(s, at, n.clamp(0x1960, 0x1FA0) as usize))
        && matches!(&b[..4], b"BNR1" | b"BNR2")
    {
        let c = &b[0x1820..0x1960];
        let text = |b: &[u8]| if h[3] == b'J' { sjis(b) } else { latin(b) };
        let (full, maker) = (text(&c[0x40..0x80]), text(&c[0x80..0xC0]));
        r.add("Full Title", full.replace('\n', " "));
        r.add("Company", maker);
        r.add("Description", text(&c[0xC0..0x140]).replace('\n', " "));
    }
    Some(r)
}

/// A file in the disc's root
pub(super) fn gc_file(s: &mut dyn Source, name: &str) -> Option<(u64, u64)> {
    let b = take(s, 0x424, 8)?;
    let (at, n) = (u64::from(be32(&b, 0)), be32(&b, 4) as usize);
    if at == 0 || !(24..=4 << 20).contains(&n) {
        return None;
    }
    let t = take(s, at, n)?;
    let count = be32(&t, 8) as usize;
    let names = count.checked_mul(12)?;
    let mut i = 1;
    while i < count {
        let e = t.get(i * 12..i * 12 + 12)?;
        if e[0] == 1 {
            i = (be32(e, 8) as usize).max(i + 1);
            continue;
        }
        let k = names + (be32(e, 0) & 0x00FF_FFFF) as usize;
        if t.get(k..).is_some_and(|x| x.len() > name.len() && x[..name.len()].eq_ignore_ascii_case(name.as_bytes()) && x[name.len()] == 0) {
            return Some((u64::from(be32(e, 4)), u64::from(be32(e, 8))));
        }
        i += 1;
    }
    None
}

/// A WiiWare or Virtual Console package: its ticket and contents' list
pub fn wii_wad(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 32)?;
    if be32(&h, 0) != 0x20 || !matches!(&h[4..6], b"Is" | b"ib" | b"Bk") {
        return None;
    }
    let up = |n: u32| u64::from(n).next_multiple_of(64);
    let ticket = 64 + up(be32(&h, 8)) + up(be32(&h, 12));
    let tmd = ticket + up(be32(&h, 16));
    let t = take(s, tmd, 0x1E4)?;
    let mut r = RomInfo::new("Wii Channel");
    let (hi, lo) = (be32(&t, 0x18C), &t[0x190..0x194]);
    // the channel's names, where the package keeps its banner in the open
    let data = tmd + up(be32(&h, 20)) + up(be32(&h, 24));
    if be32(&h, 28) != 0
        && let Some(b) = take(s, data, 0x640)
        && let Some(i) = b.windows(4).position(|w| w == b"IMET")
        && let Some(n) = b.get(i + 0x1C..i + 0x1C + 10 * 0x54)
    {
        let name = |k: usize| utf16be(&n[k * 0x54..k * 0x54 + 0x54]);
        r.add("Title", if name(1).is_empty() { name(0) } else { name(1) });
    }
    if lo.iter().all(u8::is_ascii_alphanumeric) {
        r.add("Game ID", latin(lo));
        r.add("Region Code", gba_region(lo[3]));
        r.add("Type", match lo[0] {
            b'C' => "Commodore 64",
            b'D' => "Demo",
            b'E' => "Neo Geo / Arcade",
            b'F' => "Virtual Console: NES",
            b'H' => "Channel",
            b'J' => "Virtual Console: Super NES",
            b'L' => "Virtual Console: Master System",
            b'M' => "Virtual Console: Mega Drive",
            b'N' => "Virtual Console: Nintendo 64",
            b'P' | b'Q' => "Virtual Console: TurboGrafx-16",
            b'W' => "WiiWare",
            b'X' => "MSX / Wii Shop demo",
            _ => "",
        });
    }
    r.add("Publisher", nintendo_publisher(&t[0x198..0x19A]));
    r.add("Title ID", format!("{hi:08X}-{:08X}", be32(lo, 0)));
    let v = be16(&t, 0x1DC);
    r.add("Version", format!("{}.{} (v{v})", v >> 8, v & 0xFF));
    let ios = be32(&t, 0x188);
    if ios > 0 {
        r.add("IOS Version", format!("IOS{ios}"));
    }
    Some(r)
}

/// A GameCube disc's banner, 96 × 32 (Wii discs keep theirs encrypted)
pub(super) fn gc_banner(s: &mut dyn Source) -> Option<super::icon::Picture> {
    let h = take(s, 0, 0x20)?;
    if be32(&h, 0x1C) != 0xC233_9F3D || be32(&h, 0x18) == 0x5D1C_9EA3 {
        return None;
    }
    let (at, _) = gc_file(s, "opening.bnr")?;
    let b = take(s, at, 0x1820)?;
    matches!(&b[..4], b"BNR1" | b"BNR2").then(|| super::icon::rgb5a3(&b[0x20..], 96, 32))
}

/// The same from any of the ways it is kept
pub(super) fn gamecube_icon(s: &mut dyn Source) -> Option<super::icon::Picture> {
    let h = take(s, 0, 0x10)?;
    match &h[..4] {
        b"WBFS" => gc_banner(&mut Blocks::wbfs(s)?),
        b"CISO" => gc_banner(&mut Blocks::gc_ciso(s)?),
        [0x01, 0xC0, 0x0B, 0xB1] => gc_banner(&mut Blocks::gcz(s)?),
        b"RVZ\x01" | b"WIA\x01" => gc_banner(&mut Wia::open(s)?),
        [0xAE, 0x0F, 0x38, 0xA2] => {
            let start = u64::from(be32(&h, 8));
            gc_banner(&mut Part { of: s, start })
        }
        _ => gc_banner(s),
    }
}

// ---------------------------------------------------------------- Wii U

pub fn wiiu(s: &mut dyn Source) -> Option<RomInfo> {
    let m = take(s, 0, 4)?;
    let h = if &m == b"WUX0" { take(&mut Blocks::wux(s)?, 0, 22)? } else { take(s, 0, 22)? };
    if &h[..4] != b"WUP-" {
        return None;
    }
    let mut r = RomInfo::new("Wii U");
    r.add("Game ID", latin(&h[..10]));
    r.add("Region Code", match &h[0x11..0x14] {
        b"USA" => "USA",
        b"EUR" => "Europe",
        b"JPN" => "Japan",
        _ => gba_region(h[9]),
    });
    r.add("Version", latin(&h[0x0B..0x0D]));
    if h[0x0E..0x11].iter().all(u8::is_ascii_digit) {
        r.add("OS Version", format!("{}.{}.{}", h[0x0E] as char, h[0x0F] as char, h[0x10] as char));
    }
    r.add("Format", if &m == b"WUX0" { "Compressed disc image (WUX)" } else { "Disc image (WUD)" });
    Some(r)
}

// ----------------------------------------------------------------- Xbox

/// "MS-074": two letters, whose the game is, and its number
fn xbox_id(id: u32) -> (String, String) {
    let b = id.to_be_bytes();
    let n = u32::from(b[2]) << 8 | u32::from(b[3]);
    if b[0].is_ascii_uppercase() && b[1].is_ascii_uppercase() {
        let code = format!("{}{}", b[0] as char, b[1] as char);
        let who = table(include_str!("data/xbox-publishers.txt"), &code).map_or_else(|| format!("Unknown ({code})"), str::to_string);
        (format!("{code}-{n:03} ({id:08X})"), who)
    } else {
        (format!("{id:08X}"), String::new())
    }
}

const XBOX_RATINGS: [&str; 7] = ["RP (Rating Pending)", "AO (Adults Only)", "M (Mature)", "T (Teen)", "E (Everyone)", "K-A (Kids to Adults)", "EC (Early Childhood)"];

/// The first Xbox's program
pub fn xbe(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 0x178)?;
    if &h[..4] != b"XBEH" {
        return None;
    }
    let c = take(s, u64::from(le32(&h, 0x118).checked_sub(le32(&h, 0x104))?), 0x1D0)?;
    let mut r = RomInfo::new("Xbox");
    r.add("Title", utf16le(&c[0x0C..0x5C]));
    let (id, who) = xbox_id(le32(&c, 8));
    r.add("Title ID", id);
    r.add("Publisher", who);
    let reg = le32(&c, 0xA0);
    let names = ["North America", "Japan", "Rest of World"];
    r.add("Region Code", if reg & 7 == 7 { "Region-Free".into() } else { bits(reg, &names) });
    r.add("Age Rating", XBOX_RATINGS.get(le32(&c, 0xA4) as usize).copied().unwrap_or(""));
    r.add("Disc #", (le32(&c, 0xA8) + 1).to_string());
    r.add("Version", format!("{}.{:02}", le32(&c, 0xAC) >> 8 & 0xFF, le32(&c, 0xAC) & 0xFF));
    r.add("Build Date", unix_date(le32(&h, 0x114)));
    r.add("Media Types", bits(le32(&c, 0x9C), &["Hard Disk", "XGD1", "DVD/CD", "CD", "DVD-5", "DVD-9", "DVD-5 RW", "DVD-9 RW"]));
    Some(r)
}

fn x360_version(v: u32) -> String {
    format!("{}.{}.{}.{}", v >> 28, v >> 24 & 15, v >> 8 & 0xFFFF, v & 0xFF)
}

/// The Xbox 360's program
pub fn xex(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 24)?;
    let one = &h[..4] == b"XEX1";
    if !one && &h[..4] != b"XEX2" {
        return None;
    }
    let mut r = RomInfo::new("Xbox 360");
    let (mut reg, mut media) = (None, 0);
    if let Some(i) = take(s, u64::from(be32(&h, 16)), 0x184) {
        let (a, b) = if one { (0x154, 0x160) } else { (0x178, 0x17C) };
        reg = Some(be32(&i, a));
        media = be32(&i, b);
    }
    let n = be32(&h, 20).min(256);
    let opts = upto(s, 24, n as usize * 8);
    let opt = |id: u32| opts.as_chunks::<8>().0.iter().find(|o| be32(&o[..], 0) == id).map(|o| u64::from(be32(&o[..], 4)));
    if let Some(p) = opt(0x183FF).and_then(|at| take(s, at, 4).map(|l| (at, be32(&l, 0)))) {
        r.add("PE Filename", utf8(&upto(s, p.0 + 4, p.1.saturating_sub(4).min(256) as usize)));
    }
    if let Some(e) = opt(0x40006).and_then(|at| take(s, at, 24)) {
        let (id, who) = xbox_id(be32(&e, 12));
        r.add("Title ID", id);
        r.add("Publisher", who);
        r.add("Media ID", format!("{:08X}", be32(&e, 0)));
        r.add("Version", x360_version(be32(&e, 4)));
        r.add("Base Version", x360_version(be32(&e, 8)));
        if e[19] > 0 {
            r.add("Disc #", format!("{} of {}", e[18], e[19]));
        }
    }
    if let Some(v) = reg {
        let mut names = Vec::new();
        if v == u32::MAX {
            names.push("Region-Free");
        } else {
            for (m, n) in [(0xFF, "NTSC-U"), (0x100, "Japan"), (0x200, "China"), (0xFC00, "NTSC-J (other)"), (0x1_0000, "Australia"), (0xFE_0000, "PAL"), (0xFF00_0000, "Other")] {
                if v & m != 0 {
                    names.push(n);
                }
            }
        }
        r.add("Region Code", names.join(", "));
    }
    if let Some(t) = opt(0x18002).and_then(|at| take(s, at, 8)) {
        r.add("Build Date", unix_date(be32(&t, 4)));
    }
    r.add("Media Types", bits(media, &["Hard Disk", "XGD1", "DVD/CD", "DVD-5", "DVD-9", "System Flash", "", "Memory Unit", "USB Storage", "Network"]));
    if let Some(f) = opt(0x3FF).and_then(|at| take(s, at, 8)) {
        r.add("Encryption", if be16(&f, 4) == 0 { "None" } else { "Normal" });
        r.add("Compression", ["None", "Basic", "Normal (LZX)", "Delta"].get(usize::from(be16(&f, 6))).copied().unwrap_or(""));
    }
    Some(r)
}

/// An Xbox 360 package (a download, a save, an installed game)
pub fn stfs(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 0x1712)?;
    let kind = match &h[..4] {
        b"CON " => "CON (signed by a console)",
        b"LIVE" => "LIVE (Xbox Live)",
        b"PIRS" => "PIRS (Microsoft)",
        _ => return None,
    };
    let mut r = RomInfo::new("Xbox 360");
    let name = utf16be(&h[0x411..0x511]);
    let title = utf16be(&h[0x1691..0x1711]);
    r.add("Name", name.clone());
    if title != name {
        r.add("Title", title);
    }
    r.add("Description", utf16be(&h[0xD11..0xE11]));
    let (id, who) = xbox_id(be32(&h, 0x360));
    r.add("Title ID", id);
    let p = utf16be(&h[0x1611..0x1691]);
    r.add("Publisher", if p.is_empty() { who } else { p });
    r.add("Content Type", match be32(&h, 0x344) {
        0x1 => "Saved Game",
        0x2 => "Marketplace Content",
        0x3 => "Publisher",
        0x1000 => "Xbox 360 Title",
        0x4000 => "Installed Game",
        0x5000 => "Xbox Original Game",
        0x7000 => "Games on Demand",
        0x9000 => "Avatar Item",
        0x1_0000 => "Profile",
        0x2_0000 => "Gamer Picture",
        0x3_0000 => "Theme",
        0x8_0000 => "Game Demo",
        0x9_0000 => "Video",
        0xB_0000 => "Installer",
        0xC_0000 => "Game Trailer",
        0xD_0000 => "Arcade Title",
        0xE_0000 => "XNA Community Game",
        _ => "",
    });
    r.add("Media ID", format!("{:08X}", be32(&h, 0x354)));
    if h[0x367] > 0 {
        r.add("Disc #", format!("{} of {}", h[0x366], h[0x367]));
    }
    r.add("File Type", kind);
    Some(r)
}

/// (a Dreamcast's areas are letters: here as the bits of `regions`)
pub(super) fn sega_areas(b: &[u8]) -> String {
    let has = |c: u8| u32::from(b.contains(&c));
    regions(has(b'J') | has(b'U') << 1 | has(b'E') << 2, &["Japan", "USA", "Europe"])
}
