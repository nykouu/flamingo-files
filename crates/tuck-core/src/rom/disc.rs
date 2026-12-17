// SPDX-License-Identifier: GPL-3.0-or-later
//! Disc images: whichever way they are kept, then whose disc it is.

use std::path::Path;

use super::console::{self, sega_areas};
use super::handheld::{psp_from_sfo, sony_region};
use super::source::{Blocks, File, Part, Raw, Source};
use super::{RomInfo, cart, date8, latin, le32, sjis, take, upto};

const SYNC: [u8; 12] = [0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0];

/// A whole image: plain, raw (2352) or a PSP's .cso
pub fn image(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 24)?;
    if &h[..4] == b"CISO" {
        let cso = Blocks::cso(s);
        return match cso {
            Some(mut b) => disc(&mut b).map(|mut r| {
                r.add("Format", "Compressed (CSO)");
                r
            }),
            None => console::gamecube(s),
        };
    }
    if h[..12] == SYNC {
        return raw(s).map(|mut r| {
            r.add("Format", "Raw sectors (2352 bytes)");
            r
        });
    }
    disc(s)
}

/// Sectors with their sync and error codes
fn raw(s: &mut dyn Source) -> Option<RomInfo> {
    let h = take(s, 0, 24)?;
    // (Mode 2 has eight more bytes before its data)
    let data = if h[15] == 2 { 24 } else { 16 };
    let sector = [2352u64, 2448].into_iter().find(|n| take(s, *n, 12).is_some_and(|b| b == SYNC)).unwrap_or(2352);
    disc(&mut Raw { of: s, sector, data })
}

/// Whose disc, by what its first sectors and its files say
fn disc(s: &mut dyn Source) -> Option<RomInfo> {
    let b = take(s, 0, 0x200)?;
    if b.starts_with(b"SEGADISCSYSTEM") || b.starts_with(b"SEGABOOTDISC") || b.starts_with(b"SEGADISC") {
        let mut r = cart::md_info(&b, None)?;
        r.system = if r.system == "Sega 32X" { "Sega CD 32X".into() } else { "Sega CD / Mega CD".into() };
        return Some(r);
    }
    if b.starts_with(b"SEGA SEGASATURN ") {
        return Some(saturn(&b));
    }
    if b.starts_with(b"SEGA SEGAKATANA ") {
        return Some(dreamcast(&b));
    }
    if let Some(r) = console::gc_disc(s) {
        return Some(r);
    }
    if let Some(r) = xbox(s) {
        return Some(r);
    }
    let iso = Iso::open(s)?;
    if let Some(r) = playstation(&iso, s) {
        return Some(r);
    }
    None
}

// ----------------------------------------------------------------- Sega

/// "CD-1/2": which disc
fn cd_number(info: &str) -> String {
    let Some((a, b)) = info.split_once('/') else { return String::new() };
    let n = |s: &str, back: bool| -> String {
        let d: Box<dyn Iterator<Item = char>> = if back { Box::new(s.chars().rev()) } else { Box::new(s.chars()) };
        let v: String = d.take_while(char::is_ascii_digit).collect();
        if back { v.chars().rev().collect() } else { v }
    };
    let (a, b) = (n(a, true), n(b, false));
    if a.is_empty() || b.is_empty() { String::new() } else { format!("{a} of {b}") }
}

/// "SEGA ENTERPRISES", or "SEGA TP T-48": whose T-48 is
fn sega_maker(b: &[u8]) -> String {
    let m = latin(b);
    match m.strip_prefix("SEGA TP T-").or_else(|| m.strip_prefix("SEGA LC-T-")) {
        Some(t) => Some(cart::sega_t_code(t.as_bytes())).filter(|n| !n.is_empty()).unwrap_or(m),
        None if m == "SEGA ENTERPRISES" => "Sega".into(),
        None => m,
    }
}

fn saturn(b: &[u8]) -> RomInfo {
    let mut r = RomInfo::new("Sega Saturn");
    r.add("Title", sjis(&b[0x60..0xD0]).split_whitespace().collect::<Vec<_>>().join(" "));
    r.add("Publisher", sega_maker(&b[0x10..0x20]));
    r.add("Product #", latin(&b[0x20..0x2A]));
    r.add("Version", latin(&b[0x2A..0x30]));
    r.add("Release Date", date8(&b[0x30..0x38]));
    let areas = &b[0x40..0x4A];
    let has = |c: u8| areas.contains(&c);
    let names: Vec<_> = [(b'J', "Japan"), (b'T', "Asia"), (b'U', "USA"), (b'E', "Europe")].iter().filter(|(c, _)| has(*c)).map(|(_, n)| *n).collect();
    r.add("Region Code", if names.len() == 4 { "Region-Free".into() } else { names.join(", ") });
    r.add("Disc #", cd_number(&latin(&b[0x38..0x40])));
    let pads = [
        (b'J', "Control Pad"),
        (b'A', "Analog Controller"),
        (b'E', "3D Controller"),
        (b'M', "Mouse"),
        (b'K', "Keyboard"),
        (b'S', "Steering Controller"),
        (b'T', "Multi-Tap"),
        (b'G', "Light Gun"),
        (b'W', "RAM Cartridge"),
        (b'R', "ROM Cartridge"),
        (b'C', "Link Cable (Japan)"),
        (b'D', "Link Cable (USA)"),
        (b'X', "NetLink"),
        (b'Q', "Pachinko"),
        (b'F', "Floppy Drive"),
        (b'P', "MPEG Card"),
    ];
    r.add("Peripherals", pads.iter().filter(|(c, _)| b[0x50..0x60].contains(c)).map(|(_, n)| *n).collect::<Vec<_>>().join(", "));
    r
}

fn dreamcast(b: &[u8]) -> RomInfo {
    let mut r = RomInfo::new("Dreamcast");
    r.add("Title", sjis(&b[0x80..0x100]).split_whitespace().collect::<Vec<_>>().join(" "));
    r.add("Publisher", sega_maker(&b[0x70..0x80]));
    r.add("Product #", latin(&b[0x40..0x4A]));
    r.add("Version", latin(&b[0x4A..0x50]));
    r.add("Release Date", date8(&b[0x50..0x58]));
    r.add("Region Code", sega_areas(&b[0x30..0x38]));
    let info = latin(&b[0x20..0x30]);
    r.add("Disc #", cd_number(&info));
    r.add("Boot Filename", latin(&b[0x60..0x70]));
    let p = u32::from_str_radix(&latin(&b[0x38..0x40]), 16).unwrap_or(0);
    let names = [(0, "Windows CE"), (4, "VGA Box"), (8, "Other Expansions"), (9, "Jump Pack"), (10, "Microphone"), (11, "Memory Card"), (25, "Light Gun"), (26, "Keyboard"), (27, "Mouse")];
    r.add("Peripherals", names.iter().filter(|(i, _)| p >> i & 1 == 1).map(|(_, n)| *n).collect::<Vec<_>>().join(", "));
    r
}

/// DiscJuggler's image: the tracks come first and where each starts is said
/// at the end, in as many ways as there were versions. The game's first
/// sector is looked for instead.
pub fn cdi(s: &mut dyn Source) -> Option<RomInfo> {
    const STEP: usize = 1 << 20;
    let key = b"SEGA SEGAKATANA ";
    let mut at = 0u64;
    while at < s.len().min(96 << 20) {
        let b = upto(s, at, STEP + key.len());
        if let Some(i) = memchr::memmem::find(&b, key) {
            let h = take(s, at + i as u64, 0x200)?;
            return Some(dreamcast(&h));
        }
        if b.len() < STEP {
            break;
        }
        at += STEP as u64;
    }
    None
}

/// A .cue or a .gdi: the track with the game in it
pub fn from_track_list(path: &Path, ext: &str) -> Option<RomInfo> {
    let text = {
        let mut f = File::open(path)?;
        if f.len() > 1 << 20 {
            return None;
        }
        String::from_utf8_lossy(&upto(&mut f, 0, 1 << 20)).into_owned()
    };
    let mut files = Vec::new();
    let mut tracks = 0;
    for l in text.lines().map(str::trim) {
        if ext == "cue" {
            if let Some(f) = l.strip_prefix("FILE ").or_else(|| l.strip_prefix("file ")) {
                let name = f.trim().strip_prefix('"').and_then(|f| f.split('"').next()).unwrap_or_else(|| f.rsplit_once(' ').map_or(f, |(n, _)| n));
                files.push(name.to_string());
            }
            tracks += usize::from(l.to_ascii_uppercase().starts_with("TRACK "));
        } else {
            // "3 45000 4 2352 track03.bin 0", the name in quotes if it has spaces
            let f: Vec<_> = l.splitn(5, ' ').collect();
            if let [n, _, kind, _, rest] = f[..]
                && n.parse::<u32>().is_ok()
            {
                tracks += 1;
                let name = rest.strip_prefix('"').and_then(|r| r.split('"').next()).unwrap_or_else(|| rest.split(' ').next().unwrap_or(rest));
                if kind == "4" {
                    files.push(name.to_string());
                }
            }
        }
    }
    let dir = path.parent()?;
    let open = |n: &String| {
        // (a name only: never somewhere else)
        let n = Path::new(n).file_name()?;
        File::open(&dir.join(n))
    };
    // (a GD-ROM's game is on its third track: the first is for computers)
    let mut r = files.iter().skip(usize::from(ext == "gdi" && files.len() > 1)).take(3).find_map(|n| image(&mut open(n)?))?;
    r.rows.retain(|(k, _)| k != "Format");
    if tracks > 1 {
        r.add("Tracks", tracks.to_string());
    }
    Some(r)
}

// ----------------------------------------------------------------- Xbox

/// A file in the root of an Xbox's own file system
fn xdvdfs(s: &mut dyn Source, base: u64, names: &[&str]) -> Option<(u64, usize)> {
    let v = take(s, base + 0x10000, 0x800)?;
    if &v[..20] != b"MICROSOFT*XBOX*MEDIA" || &v[0x7EC..0x800] != b"MICROSOFT*XBOX*MEDIA" {
        return None;
    }
    let (sector, size) = (u64::from(le32(&v, 20)), le32(&v, 24).min(1 << 20) as usize);
    let d = upto(s, base + sector * 2048, size);
    // a tree of entries: left, right, where, size, attributes, name
    let (mut todo, mut seen) = (vec![0usize], 0);
    while let Some(i) = todo.pop() {
        seen += 1;
        let Some(e) = d.get(i..i + 14).filter(|_| seen < 4096) else { continue };
        let (l, r, n) = (super::le16(e, 0), super::le16(e, 2), usize::from(e[13]));
        if l == 0xFFFF {
            continue;
        }
        if let Some(name) = d.get(i + 14..i + 14 + n)
            && let Some(k) = names.iter().position(|x| name.eq_ignore_ascii_case(x.as_bytes()))
        {
            return Some((base + u64::from(le32(e, 4)) * 2048, k));
        }
        todo.extend([l, r].iter().filter(|x| **x != 0).map(|x| usize::from(*x) * 4));
    }
    None
}

fn xbox(s: &mut dyn Source) -> Option<RomInfo> {
    // (the game's part of the disc: alone, or after the film's, which each
    // generation of discs has somewhere else)
    for (base, disc) in [(0u64, "Extracted (XISO)"), (0x1830_0000, "XGD1"), (0x0FD9_0000, "XGD2"), (0x0208_0000, "XGD3")] {
        if let Some((at, k)) = xdvdfs(s, base, &["default.xex", "default.xbe"]) {
            let mut p = Part { of: s, start: at };
            let mut r = if k == 0 { console::xex(&mut p) } else { console::xbe(&mut p) }?;
            r.add("Disc Format", disc);
            return Some(r);
        }
    }
    None
}

// ----------------------------------------------------------- PlayStation

/// A disc's ISO 9660 side
struct Iso {
    system: String,
    volume: String,
    root: (u32, u32),
}

impl Iso {
    fn open(s: &mut dyn Source) -> Option<Self> {
        let v = take(s, 16 * 2048, 2048)?;
        if &v[1..6] != b"CD001" || v[0] != 1 {
            return None;
        }
        Some(Self { system: latin(&v[8..40]), volume: latin(&v[40..72]), root: (le32(&v, 158), le32(&v, 166)) })
    }

    /// Where a file is, and its size
    fn find(&self, s: &mut dyn Source, path: &str) -> Option<(u64, u32)> {
        let mut dir = self.root;
        let parts: Vec<_> = path.split('/').collect();
        for (n, want) in parts.iter().enumerate() {
            let d = upto(s, u64::from(dir.0) * 2048, dir.1.min(1 << 20) as usize);
            let (mut i, mut hit) = (0, None);
            while i + 33 < d.len() {
                let len = usize::from(d[i]);
                if len < 34 {
                    // (records do not cross a sector)
                    i = (i / 2048 + 1) * 2048;
                    continue;
                }
                let e = &d[i..(i + len).min(d.len())];
                let name = e.get(33..33 + usize::from(e[32])).unwrap_or(&[]);
                let name = name.split(|c| *c == b';').next().unwrap_or(name);
                if name.strip_suffix(b".").unwrap_or(name).eq_ignore_ascii_case(want.as_bytes()) {
                    hit = Some((le32(e, 2), le32(e, 10)));
                    break;
                }
                i += len;
            }
            let (at, size) = hit?;
            if n + 1 == parts.len() {
                return Some((u64::from(at) * 2048, size));
            }
            dir = (at, size);
        }
        None
    }

    fn read(&self, s: &mut dyn Source, path: &str, most: u32) -> Option<Vec<u8>> {
        let (at, n) = self.find(s, path)?;
        Some(upto(s, at, n.min(most) as usize))
    }
}

fn playstation(iso: &Iso, s: &mut dyn Source) -> Option<RomInfo> {
    if let Some(b) = iso.read(s, "PSP_GAME/PARAM.SFO", 65536) {
        let mut r = psp_from_sfo(&b, "PlayStation Portable")?;
        // "ULUS-10041|…": the disc's own words
        if let Some(u) = iso.read(s, "UMD_DATA.BIN", 48) {
            let id = latin(&u);
            r.add("Disc ID", id.split('|').next().unwrap_or("").to_string());
        }
        return Some(r);
    }
    if let Some(b) = iso.read(s, "UMD_VIDEO/PARAM.SFO", 65536) {
        return psp_from_sfo(&b, "UMD Video");
    }
    if let Some(b) = iso.read(s, "PS3_GAME/PARAM.SFO", 65536) {
        return psp_from_sfo(&b, "PlayStation 3");
    }
    let cnf = iso.read(s, "SYSTEM.CNF", 2048).map(|b| latin(&b)).unwrap_or_default();
    let get = |k: &str| {
        cnf.lines().find_map(|l| {
            let (n, v) = l.split_once('=')?;
            n.trim().eq_ignore_ascii_case(k).then(|| v.trim().to_string())
        })
    };
    let (boot, two) = match (get("BOOT2"), get("BOOT")) {
        (Some(b), _) => (b, true),
        (_, Some(b)) => (b, false),
        _ if iso.find(s, "PSX.EXE").is_some() => ("PSX.EXE".to_string(), false),
        _ => return None,
    };
    let mut r = RomInfo::new(if two { "PlayStation 2" } else { "PlayStation" });
    // "cdrom0:\SLUS_200.62;1": the program is the serial number
    let file = boot.split([' ', ';']).next().unwrap_or("").rsplit(['\\', '/', ':']).next().unwrap_or("").to_string();
    r.add("Title", disc_label(&iso.volume));
    let id: String = file.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if id.len() == 9 && id[..4].chars().all(|c| c.is_ascii_alphabetic()) && id[4..].chars().all(|c| c.is_ascii_digit()) {
        let id = format!("{}-{}", id[..4].to_ascii_uppercase(), &id[4..]);
        r.add("Game ID", id.clone());
        r.add("Region Code", sony_region(&id));
    }
    r.add("Version", get("VER").unwrap_or_default());
    r.add("TV System", get("VMODE").unwrap_or_default());
    r.add("Boot Filename", file);
    if !iso.system.eq_ignore_ascii_case("PLAYSTATION") {
        r.add("System ID", iso.system.clone());
    }
    Some(r)
}

/// "FINAL_FANTASY_X", unless the label is only the serial number again
fn disc_label(v: &str) -> String {
    let t = v.replace('_', " ");
    if t.chars().filter(char::is_ascii_digit).count() >= 5 { String::new() } else { t }
}

// ------------------------------------------------------------------ CHD

/// A CHD's first data track, as 2048-byte sectors
struct Chd {
    c: chd::Chd<std::io::BufReader<std::fs::File>>,
    hunk: u64,
    unit: u64,
    /// The frames before the track, and where a sector's data starts
    first: u64,
    data: u64,
    /// Bytes a sector gives
    len: u64,
    last: Option<(u64, Vec<u8>)>,
    packed: Vec<u8>,
}

impl Source for Chd {
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> usize {
        let mut n = 0;
        // (a DVD's or a disk's are bytes, one after the other)
        let cd = self.unit == 2448;
        while n < buf.len() && at + (n as u64) < self.len {
            let p = at + n as u64;
            let (from, most) = if cd { ((self.first + p / 2048) * self.unit + self.data + p % 2048, 2048 - p % 2048) } else { (p, self.hunk - p % self.hunk) };
            let h = from / self.hunk;
            if self.last.as_ref().is_none_or(|(k, _)| *k != h) {
                let mut out = self.c.get_hunksized_buffer();
                let Ok(mut hk) = self.c.hunk(h as u32) else { break };
                if hk.read_hunk_in(&mut self.packed, &mut out).is_err() {
                    break;
                }
                self.last = Some((h, out));
            }
            let Some((_, d)) = &self.last else { break };
            let inside = (from % self.hunk) as usize;
            let k = (most as usize).min(buf.len() - n).min(d.len() - inside);
            buf[n..n + k].copy_from_slice(&d[inside..inside + k]);
            n += k;
        }
        n
    }
    fn len(&self) -> u64 {
        self.len
    }
}

/// Each data track of a CHD in turn (a GD-ROM's from its third), until `f`
/// finds what it looks for: that, its tracks, its version and its size
fn chd_tracks<R>(path: &Path, mut f: impl FnMut(&mut dyn Source) -> Option<R>) -> Option<(Option<R>, usize, u32, u64)> {
    let file = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    let mut c = chd::Chd::open(file, None).ok()?;
    let h = c.header();
    let (version, hunk, unit, total) = (h.version(), u64::from(h.hunk_size()), u64::from(h.unit_bytes()), h.logical_bytes());
    if hunk == 0 || hunk > 1 << 24 || unit == 0 {
        return None;
    }
    // its tracks, as text: "TRACK:1 TYPE:MODE1_RAW SUBTYPE:NONE FRAMES:…"
    let refs: Vec<_> = c.metadata_refs().filter_map(Result::ok).collect();
    let mut tracks = Vec::new();
    for m in refs {
        if let Ok(m) = m.read(c.inner()) {
            let t = latin(&m.value);
            if t.starts_with("TRACK:") {
                tracks.push(t);
            }
        }
    }
    let field = |t: &str, k: &str| t.split(' ').find_map(|w| w.strip_prefix(k)?.strip_prefix(':').map(str::to_string)).unwrap_or_default();
    let size = |t: &str| field(t, "FRAMES").parse::<u64>().unwrap_or(0);
    // (each padded to four frames)
    let mut starts = Vec::new();
    let mut at = 0;
    for t in &tracks {
        starts.push(at);
        at += size(t).next_multiple_of(4);
    }
    // a GD-ROM's game is on its third track
    let gd = tracks.len() >= 3 && !field(&tracks[0], "PAD").is_empty();
    let order: Vec<usize> = if tracks.is_empty() { vec![0] } else { (0..tracks.len()).filter(|i| field(&tracks[*i], "TYPE").starts_with("MODE")).collect() };
    let order = if gd && order.len() > 1 { order[1..].to_vec() } else { order };
    let packed = Vec::new();
    let mut s = Chd { c, hunk, unit, first: 0, data: 0, len: total, last: None, packed };
    let mut found = None;
    for i in order.into_iter().take(3) {
        if let Some(t) = tracks.get(i) {
            s.first = starts[i];
            s.data = match field(t, "TYPE").as_str() {
                "MODE1_RAW" => 16,
                "MODE2_RAW" => 24,
                _ => 0,
            };
            s.len = size(t) * 2048;
        }
        found = f(&mut s);
        if found.is_some() {
            break;
        }
    }
    Some((found, tracks.len(), version as u32, total))
}

pub fn chd(path: &Path) -> Option<RomInfo> {
    let (found, tracks, version, total) = chd_tracks(path, disc)?;
    let mut r = found.unwrap_or_else(|| RomInfo::new("Disc or disk image"));
    if tracks > 1 {
        r.add("Tracks", tracks.to_string());
    }
    r.add("Format", format!("CHD, version {version}"));
    r.add("Uncompressed", crate::format::size(total));
    Some(r)
}

// ----------------------------------------------------------------- icons

/// A disc's own picture: a PSP's or a PS3's ICON0.PNG, a GameCube's banner
pub fn icon(s: &mut dyn Source) -> Option<super::icon::Picture> {
    let h = take(s, 0, 24)?;
    if &h[..4] == b"CISO" {
        return match Blocks::cso(s) {
            Some(mut b) => disc_icon(&mut b),
            None => console::gamecube_icon(s),
        };
    }
    if h[..12] == SYNC {
        let data = if h[15] == 2 { 24 } else { 16 };
        let sector = [2352u64, 2448].into_iter().find(|n| take(s, *n, 12).is_some_and(|b| b == SYNC)).unwrap_or(2352);
        return disc_icon(&mut Raw { of: s, sector, data });
    }
    disc_icon(s)
}

fn disc_icon(s: &mut dyn Source) -> Option<super::icon::Picture> {
    if let Some(p) = console::gc_banner(s) {
        return Some(p);
    }
    let iso = Iso::open(s)?;
    ["PSP_GAME/ICON0.PNG", "PS3_GAME/ICON0.PNG", "UMD_VIDEO/ICON0.PNG"].iter().find_map(|f| iso.read(s, f, 4 << 20)).map(super::icon::Picture::File)
}

pub fn chd_icon(path: &Path) -> Option<super::icon::Picture> {
    chd_tracks(path, disc_icon)?.0
}
