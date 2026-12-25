// SPDX-License-Identifier: GPL-3.0-or-later
//! Layered images' details: Photoshop (PSD, PSB), Krita (KRA), GIMP (XCF)
//! and OpenRaster (ORA): their size, colour mode, bit depth and layers.

use crate::i18n::t;
use crate::tr;
use std::io::Read;
use std::path::Path;

use super::{Section, count};

pub(super) fn read(p: &Path) -> Option<Section> {
    match super::ext_of(p).as_str() {
        "psd" | "psb" => psd(p),
        "xcf" => xcf(p),
        "kra" => kra(p),
        "ora" => ora(p),
        _ => None,
    }
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn size_row(s: &mut Section, w: u64, h: u64) {
    s.row(t("Size"), tr!("{} × {}", w, h));
}

// ------------------------------------------------------------------ PSD

/// PSD's header (26 bytes), then its colour mode data, its resources, and
/// its layer and mask data, whose layer count says how many layers
fn psd(p: &Path) -> Option<Section> {
    let mut f = std::fs::File::open(p).ok()?;
    let mut h = [0u8; 26];
    f.read_exact(&mut h).ok()?;
    if &h[..4] != b"8BPS" {
        return None;
    }
    let big = be16(&h, 4)? == 2;
    let channels = be16(&h, 12)?;
    let (height, width) = (be32(&h, 14)?, be32(&h, 18)?);
    let depth = be16(&h, 22)?;
    let mode = match be16(&h, 24)? {
        0 => t("Bitmap"),
        1 => t("Grayscale"),
        2 => t("Indexed"),
        3 => "RGB",
        4 => "CMYK",
        7 => t("Multichannel"),
        8 => t("Duotone"),
        9 => t("Lab"),
        _ => "",
    };
    let mut s = Section::new(t("Image"));
    s.row(t("Format"), if big { t("Photoshop Large Document (PSB)") } else { t("Photoshop (PSD)") });
    size_row(&mut s, width.into(), height.into());
    s.row(t("Color Mode"), format!("{mode}{}", if mode.is_empty() { String::new() } else { tr!(", {}-bit", depth) }));
    s.row(t("Channels"), channels.to_string());
    // (the two sections before the layers: skipped by their lengths)
    let skip = |f: &mut std::fs::File| -> Option<()> {
        let mut n = [0u8; 4];
        f.read_exact(&mut n).ok()?;
        std::io::copy(&mut f.take(u32::from_be_bytes(n) as u64), &mut std::io::sink()).ok()?;
        Some(())
    };
    skip(&mut f)?;
    skip(&mut f)?;
    // Layer and mask information: its length (8 bytes in a PSB), the layer
    // info's length, then the count (negative: the first alpha channel is
    // the merged image's transparency)
    let mut head = [0u8; 18];
    let want = if big { 18 } else { 10 };
    if f.read_exact(&mut head[..want]).is_ok() {
        let at = if big { 16 } else { 8 };
        if let Some(n) = be16(&head, at) {
            let layers = (n as i16).unsigned_abs() as usize;
            if layers > 0 {
                s.row(t("Layers"), count(layers, "layer", "layers"));
            }
        }
    }
    s.some()
}

// ------------------------------------------------------------------ XCF

/// XCF: "gimp xcf " and a version, the size, its base type (and from
/// version 4 its precision), properties, then one offset per layer
fn xcf(p: &Path) -> Option<Section> {
    let mut f = std::fs::File::open(p).ok()?;
    let mut h = vec![0u8; 30];
    f.read_exact(&mut h[..26]).ok()?;
    if !h.starts_with(b"gimp xcf ") {
        return None;
    }
    let version = match &h[9..13] {
        b"file" => 0,
        v if v[0] == b'v' => std::str::from_utf8(&v[1..]).ok()?.parse::<u32>().ok()?,
        _ => return None,
    };
    let (width, height, base) = (be32(&h, 14)?, be32(&h, 18)?, be32(&h, 22)?);
    let mut s = Section::new(t("Image"));
    s.row(t("Format"), format!("GIMP (XCF{})", if version > 0 { tr!(", version {}", version) } else { String::new() }));
    size_row(&mut s, width.into(), height.into());
    let mode = match base {
        0 => "RGB",
        1 => t("Grayscale"),
        2 => t("Indexed"),
        _ => "",
    };
    // (precision, version 4 on: how deep each channel is)
    let mut depth = String::new();
    if version >= 4 {
        f.read_exact(&mut h[26..30]).ok()?;
        depth = match be32(&h, 26)? {
            100 | 150 => t(", 8-bit"),
            200 | 250 => t(", 16-bit"),
            300 | 350 => t(", 32-bit"),
            500 | 550 => t(", 16-bit float"),
            600 | 650 => t(", 32-bit float"),
            700 | 750 => t(", 64-bit float"),
            _ => "",
        }
        .into();
    }
    if !mode.is_empty() {
        s.row(t("Color Mode"), format!("{mode}{depth}"));
    }
    // Properties: (type, length, data) until type 0; then the layers'
    // offsets (8 bytes from version 11), ending in 0
    let mut rest = Vec::new();
    f.take(4 << 20).read_to_end(&mut rest).ok()?;
    let mut at = 0usize;
    loop {
        let kind = be32(&rest, at)?;
        let len = be32(&rest, at + 4)? as usize;
        at += 8;
        if kind == 0 {
            break;
        }
        at = at.checked_add(len)?;
        if at > rest.len() {
            return s.some();
        }
    }
    let wide = version >= 11;
    let mut layers = 0usize;
    loop {
        let off = if wide { u64::from(be32(&rest, at)?) << 32 | u64::from(be32(&rest, at + 4)?) } else { u64::from(be32(&rest, at)?) };
        at += if wide { 8 } else { 4 };
        if off == 0 || layers > 100_000 {
            break;
        }
        layers += 1;
    }
    if layers > 0 {
        s.row(t("Layers"), count(layers, "layer", "layers"));
    }
    s.some()
}

// ---------------------------------------------------- Krita, OpenRaster

fn zip_text(p: &Path, name: &str) -> Option<String> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(p).ok()?).ok()?;
    let mut e = z.by_name(name).ok()?;
    let mut s = String::new();
    (&mut e).take(8 << 20).read_to_string(&mut s).ok()?;
    Some(s)
}

/// Krita: maindoc.xml's IMAGE (its size, colour space, resolution) and its
/// layers, groups counted with what they hold
fn kra(p: &Path) -> Option<Section> {
    let xml = zip_text(p, "maindoc.xml")?;
    let doc = roxmltree::Document::parse(&xml).ok()?;
    let image = doc.descendants().find(|n| n.has_tag_name("IMAGE"))?;
    let mut s = Section::new(t("Image"));
    s.row(t("Format"), t("Krita"));
    let num = |k: &str| image.attribute(k).and_then(|v| v.parse::<f64>().ok());
    if let (Some(w), Some(h)) = (num("width"), num("height")) {
        size_row(&mut s, w as u64, h as u64);
    }
    if let Some(cs) = image.attribute("colorspacename") {
        s.row(t("Color Mode"), krita_colorspace(cs));
    }
    if let Some(r) = num("x-res").filter(|r| *r > 0.0) {
        s.row(t("Resolution"), tr!("{} ppi", r.round() as u64));
    }
    let layers = image.descendants().filter(|n| n.has_tag_name("layer") && n.attribute("nodetype") != Some("grouplayer")).count();
    let groups = image.descendants().filter(|n| n.has_tag_name("layer") && n.attribute("nodetype") == Some("grouplayer")).count();
    if layers > 0 {
        let mut v = count(layers, "layer", "layers");
        if groups > 0 {
            v += &tr!(" in {}", count(groups, "group", "groups"));
        }
        s.row(t("Layers"), v);
    }
    s.some()
}

/// "RGBA" → "RGB, 8-bit"; "RGBAF32" → "RGB, 32-bit float"
fn krita_colorspace(cs: &str) -> String {
    let (base, depth) = match cs {
        c if c.starts_with("RGBA") => ("RGB", &c[4..]),
        c if c.starts_with("GRAYA") => (t("Grayscale"), &c[5..]),
        c if c.starts_with("CMYKA") => ("CMYK", &c[5..]),
        c if c.starts_with("LABA") => (t("Lab"), &c[4..]),
        c if c.starts_with("XYZA") => ("XYZ", &c[4..]),
        c => return c.to_string(),
    };
    let depth = match depth {
        "" => "8-bit",
        "16" => "16-bit",
        "F16" => t("16-bit float"),
        "F32" => t("32-bit float"),
        d => d,
    };
    tr!("{}, {}", base, depth)
}

/// OpenRaster: stack.xml's image (its size) and its layers
fn ora(p: &Path) -> Option<Section> {
    let xml = zip_text(p, "stack.xml")?;
    let doc = roxmltree::Document::parse(&xml).ok()?;
    let image = doc.descendants().find(|n| n.has_tag_name("image"))?;
    let mut s = Section::new(t("Image"));
    s.row(t("Format"), "OpenRaster");
    let num = |k: &str| image.attribute(k).and_then(|v| v.parse::<u64>().ok());
    if let (Some(w), Some(h)) = (num("w"), num("h")) {
        size_row(&mut s, w, h);
    }
    let layers = image.descendants().filter(|n| n.has_tag_name("layer")).count();
    let groups = image.descendants().filter(|n| n.has_tag_name("stack")).count().saturating_sub(1);
    if layers > 0 {
        let mut v = count(layers, "layer", "layers");
        if groups > 0 {
            v += &tr!(" in {}", count(groups, "group", "groups"));
        }
        s.row(t("Layers"), v);
    }
    s.some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn rows(s: &Section) -> Vec<(&str, &str)> {
        s.rows.iter().map(|(k, v)| (*k, v.as_str())).collect()
    }

    #[test]
    fn a_psd() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.psd");
        let mut b = b"8BPS\0\x01\0\0\0\0\0\0".to_vec();
        b.extend(4u16.to_be_bytes()); // channels
        b.extend(600u32.to_be_bytes()); // height
        b.extend(800u32.to_be_bytes()); // width
        b.extend(16u16.to_be_bytes()); // depth
        b.extend(3u16.to_be_bytes()); // RGB
        b.extend(0u32.to_be_bytes()); // colour mode data
        b.extend(4u32.to_be_bytes()); // resources
        b.extend(b"xxxx");
        b.extend(100u32.to_be_bytes()); // layer and mask info
        b.extend(90u32.to_be_bytes()); // layer info
        b.extend((-3i16).to_be_bytes()); // 3 layers
        std::fs::write(&p, &b).unwrap();
        assert_eq!(rows(&read(&p).unwrap()), [("Format", "Photoshop (PSD)"), ("Size", "800 × 600"), ("Color Mode", "RGB, 16-bit"),
                                              ("Channels", "4"), ("Layers", "3 layers")]);
    }

    #[test]
    fn an_xcf() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.xcf");
        let mut b = b"gimp xcf v011\0".to_vec();
        b.extend(1920u32.to_be_bytes());
        b.extend(1080u32.to_be_bytes());
        b.extend(0u32.to_be_bytes()); // RGB
        b.extend(150u32.to_be_bytes()); // 8-bit
        b.extend(17u32.to_be_bytes()); // a property
        b.extend(1u32.to_be_bytes());
        b.push(0);
        b.extend([0u8; 8]); // end of properties
        for off in [1000u64, 2000, 0] {
            b.extend(off.to_be_bytes());
        }
        std::fs::write(&p, &b).unwrap();
        assert_eq!(rows(&read(&p).unwrap()), [("Format", "GIMP (XCF, version 11)"), ("Size", "1920 × 1080"), ("Color Mode", "RGB, 8-bit"),
                                              ("Layers", "2 layers")]);
    }

    #[test]
    fn krita_and_openraster() {
        let d = tempfile::tempdir().unwrap();
        let kra = d.path().join("a.kra");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&kra).unwrap());
        z.start_file("maindoc.xml", zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(br#"<DOC><IMAGE width="2000" height="1000" colorspacename="RGBAF32" x-res="300"><layers>
            <layer name="a" nodetype="paintlayer"/><layer name="g" nodetype="grouplayer"><layers><layer name="b" nodetype="paintlayer"/></layers></layer>
            </layers></IMAGE></DOC>"#).unwrap();
        z.finish().unwrap();
        assert_eq!(rows(&read(&kra).unwrap()), [("Format", "Krita"), ("Size", "2000 × 1000"), ("Color Mode", "RGB, 32-bit float"),
                                                ("Resolution", "300 ppi"), ("Layers", "2 layers in 1 group")]);
        let ora = d.path().join("a.ora");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&ora).unwrap());
        z.start_file("stack.xml", zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(br#"<image w="640" h="480"><stack><layer src="a.png"/><stack><layer src="b.png"/></stack></stack></image>"#).unwrap();
        z.finish().unwrap();
        assert_eq!(rows(&read(&ora).unwrap()), [("Format", "OpenRaster"), ("Size", "640 × 480"), ("Layers", "2 layers in 1 group")]);
    }
}
