// SPDX-License-Identifier: GPL-3.0-or-later
//! The pictures games carry for the menus they are chosen from: a DS's or
//! a 3DS's icon, a GameCube's banner, the PNGs of Sony's and Microsoft's
//! packages and of Switch homebrew. Shown as the file's thumbnail.

use std::io::Read;
use std::path::Path;

use super::source::{File, Source};
use super::{be32, disc, le16, le32, le64, take, upto};

/// What was found: pixels, or a PNG or JPEG as stored
pub enum Picture {
    Rgba(image::RgbaImage),
    File(Vec<u8>),
}

/// The extensions some picture may be in
const WITH_ICONS: &[&str] = &[
    "nds", "dsi", "ids", "srl", "3ds", "cci", "cia", "cxi", "app", "3dsx", "smdh", "gcm", "iso", "ciso", "gcz", "rvz", "wia", "wbfs", "tgc", "ngc", "cso", "bin", "img",
    "chd", "pbp", "vpk", "pkg", "con", "live", "pirs", "nro",
];

/// As [`may_have`] from the name alone (a .3ds may be a model: the worker
/// that reads the picture finds out), for the main thread
pub fn may_have_named(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| WITH_ICONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Whether a file of this name may hold a picture
pub fn may_have(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| WITH_ICONS.contains(&e.to_ascii_lowercase().as_str()))
        && !crate::model3d::is_3d_studio(path)
}

/// The game's picture as RGBA, about `px` across: little pixel art made
/// larger by whole steps (sharp), a large picture made smaller
pub fn icon(path: &Path, px: u32) -> Option<(u32, u32, Vec<u8>)> {
    if !may_have(path) {
        return None;
    }
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let pic = match ext.as_str() {
        "vpk" => vpk(path),
        "chd" => disc::chd_icon(path),
        _ => {
            let mut s = File::open(path)?;
            find(&mut s, &ext)
        }
    }?;
    let img = match pic {
        Picture::Rgba(i) => i,
        Picture::File(b) => image::load_from_memory(&b).ok()?.into_rgba8(),
    };
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || img.pixels().all(|p| p[3] == 0) {
        return None;
    }
    let big = w.max(h);
    let img = if big * 2 <= px && big <= 128 {
        let k = px / big;
        image::imageops::resize(&img, w * k, h * k, image::imageops::FilterType::Nearest)
    } else if big > px {
        image::DynamicImage::ImageRgba8(img).thumbnail(px, px).into_rgba8()
    } else {
        img
    };
    Some((img.width(), img.height(), img.into_raw()))
}

fn find(s: &mut dyn Source, ext: &str) -> Option<Picture> {
    let h = upto(s, 0, 0x200);
    if h.len() < 0x40 {
        return None;
    }
    match ext {
        "nds" | "dsi" | "ids" | "srl" => nds(s, &h),
        "3ds" | "cci" | "cia" | "cxi" | "app" | "3dsx" | "smdh" => {
            let at = smdh_at(s, &h)?;
            smdh(&upto(s, at, 0x36C0))
        }
        "gcm" | "ciso" | "gcz" | "rvz" | "wia" | "wbfs" | "tgc" | "ngc" => super::console::gamecube_icon(s),
        "iso" | "cso" | "bin" | "img" => disc::icon(s),
        "pbp" if &h[..4] == b"\0PBP" => {
            let (a, b) = (le32(&h, 12), le32(&h, 16));
            Some(Picture::File(take(s, u64::from(a), b.checked_sub(a).filter(|n| (1..4 << 20).contains(n))? as usize)?))
        }
        "pkg" if &h[..4] == b"\x7FCNT" => {
            // (PS4: an entry of the table, its id 0x1200)
            let (n, t) = (be32(&h, 0x10).min(1024), u64::from(be32(&h, 0x18)));
            let e = upto(s, t, n as usize * 32);
            let e = e.as_chunks::<32>().0.iter().find(|e| be32(&e[..], 0) == 0x1200)?;
            Some(Picture::File(take(s, u64::from(be32(e, 0x10)), (be32(e, 0x14) as usize).min(4 << 20))?))
        }
        "con" | "live" | "pirs" if matches!(&h[..4], b"CON " | b"LIVE" | b"PIRS") => {
            let n = take(s, 0x1712, 4).map(|b| be32(&b, 0))?;
            Some(Picture::File(take(s, 0x171A, (n as usize).min(0x4000))?))
        }
        "nro" if &h[0x10..0x14] == b"NRO0" => {
            let at = u64::from(le32(&h, 0x18));
            let a = take(s, at, 0x38).filter(|a| &a[..4] == b"ASET")?;
            Some(Picture::File(take(s, at + le64(&a, 8), (le64(&a, 0x10) as usize).min(4 << 20))?))
        }
        _ => None,
    }
}

/// A DS's 32 × 32 icon: 16 colours, in 8 × 8 tiles
fn nds(s: &mut dyn Source, h: &[u8]) -> Option<Picture> {
    let at = le32(h, 0x68);
    if at == 0 {
        return None;
    }
    let b = take(s, u64::from(at), 0x240)?;
    if !matches!(le16(&b, 0), 1..=3 | 0x103) {
        return None;
    }
    let colour = |i: usize| {
        let c = le16(&b, 0x220 + i * 2);
        let five = |v: u16| ((v & 31) * 255 / 31) as u8;
        image::Rgba([five(c), five(c >> 5), five(c >> 10), if i == 0 { 0 } else { 255 }])
    };
    let mut img = image::RgbaImage::new(32, 32);
    for (i, byte) in b[0x20..0x220].iter().enumerate() {
        let (tile, inside) = (i / 32, i % 32);
        let (x, y) = ((tile % 4) * 8 + (inside % 4) * 2, (tile / 4) * 8 + inside / 4);
        img.put_pixel(x as u32, y as u32, colour(usize::from(byte & 15)));
        img.put_pixel(x as u32 + 1, y as u32, colour(usize::from(byte >> 4)));
    }
    Some(Picture::Rgba(img))
}

/// Where a 3DS file keeps its SMDH (its names and icons), when it is in the open
fn smdh_at(s: &mut dyn Source, h: &[u8]) -> Option<u64> {
    match &h[..4] {
        b"SMDH" => return Some(0),
        b"3DSX" => return (le16(h, 4) >= 0x2C).then(|| u64::from(le32(h, 0x20))),
        _ => {}
    }
    let ncch = |s: &mut dyn Source, at: u64| -> Option<u64> {
        let n = take(s, at, 0x200).filter(|n| &n[0x100..0x104] == b"NCCH" && n[0x18F] & 4 != 0)?;
        let exefs = at + u64::from(le32(&n, 0x1A0)) * 512;
        let d = take(s, exefs, 0xA0)?;
        let f = d.as_chunks::<16>().0.iter().find(|f| f.starts_with(b"icon\0"))?;
        Some(exefs + 0x200 + u64::from(le32(&f[..], 8)))
    };
    if &h[0x100..0x104] == b"NCSD" {
        return ncch(s, u64::from(le32(h, 0x120)) * 512);
    }
    if &h[0x100..0x104] == b"NCCH" {
        return ncch(s, 0);
    }
    if le32(h, 0) == 0x2020 {
        let up = |n: u32| u64::from(n).next_multiple_of(64);
        let content = up(0x2020) + up(le32(h, 8)) + up(le32(h, 12)) + up(le32(h, 16));
        if le32(h, 0x14) != 0 {
            return Some(content + le64(h, 0x18).next_multiple_of(64) + 0x400);
        }
        return ncch(s, content);
    }
    None
}

/// A 3DS's 48 × 48 icon: RGB565 in 8 × 8 tiles, each in Z order
fn smdh(b: &[u8]) -> Option<Picture> {
    if b.len() < 0x36C0 || &b[..4] != b"SMDH" {
        return None;
    }
    let mut img = image::RgbaImage::new(48, 48);
    for i in 0..48 * 48 {
        let (tile, z) = (i / 64, i % 64);
        let x = (z & 1) | (z >> 1 & 2) | (z >> 2 & 4);
        let y = (z >> 1 & 1) | (z >> 2 & 2) | (z >> 3 & 4);
        let c = le16(b, 0x24C0 + i * 2);
        let (r, g, bl) = (c >> 11 & 31, c >> 5 & 63, c & 31);
        let px = image::Rgba([(r * 255 / 31) as u8, (g * 255 / 63) as u8, (bl * 255 / 31) as u8, 255]);
        img.put_pixel(((tile % 6) * 8 + x) as u32, ((tile / 6) * 8 + y) as u32, px);
    }
    Some(Picture::Rgba(img))
}

/// GameCube's colours (RGB5A3, big-endian, in 4 × 4 tiles)
pub(super) fn rgb5a3(b: &[u8], w: u32, h: u32) -> Picture {
    let mut img = image::RgbaImage::new(w, h);
    let tiles = w / 4;
    for i in 0..(w * h) as usize {
        let (tile, inside) = (i as u32 / 16, i as u32 % 16);
        let (x, y) = ((tile % tiles) * 4 + inside % 4, (tile / tiles) * 4 + inside / 4);
        let c = super::be16(b, i * 2);
        let px = if c & 0x8000 != 0 {
            let five = |v: u16| ((v & 31) * 255 / 31) as u8;
            image::Rgba([five(c >> 10), five(c >> 5), five(c), 255])
        } else {
            let four = |v: u16| ((v & 15) * 17) as u8;
            image::Rgba([four(c >> 8), four(c >> 4), four(c), ((c >> 12 & 7) * 255 / 7) as u8])
        };
        img.put_pixel(x, y, px);
    }
    Picture::Rgba(img)
}

/// A Vita package's icon0.png
fn vpk(path: &Path) -> Option<Picture> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()?;
    let mut b = Vec::new();
    z.by_name("sce_sys/icon0.png").ok()?.take(4 << 20).read_to_end(&mut b).ok()?;
    Some(Picture::File(b))
}
