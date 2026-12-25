// SPDX-License-Identifier: GPL-3.0-or-later
//! A photo's EXIF data for the Info panel's Picture section: camera, lens,
//! exposure, focal length, flash, when and where it was taken (kamadak-exif:
//! JPEG, TIFF and the RAW formats built on it, HEIF, PNG, WebP).

use crate::n_;
use std::path::Path;

use exif::{In, Tag, Value};

/// The rows, in order; empty when the file has no EXIF data
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Photo {
    pub rows: Vec<(&'static str, String)>,
    /// Where it was taken: latitude and longitude, in degrees (south and
    /// west negative)
    pub location: Option<(f64, f64)>,
}

pub fn read(p: &Path) -> Photo {
    let Ok(file) = std::fs::File::open(p) else { return Photo::default() };
    let mut reader = std::io::BufReader::new(file);
    match exif::Reader::new().read_from_container(&mut reader) {
        Ok(e) => from_exif(&e),
        Err(_) => Photo::default(),
    }
}

fn ascii(e: &exif::Exif, tag: Tag) -> Option<String> {
    match &e.get_field(tag, In::PRIMARY)?.value {
        Value::Ascii(parts) => {
            let s: String = parts.iter().map(|p| String::from_utf8_lossy(p).into_owned()).collect::<Vec<_>>().join(" ");
            let s = s.trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
            (!s.is_empty()).then_some(s)
        }
        _ => None,
    }
}

/// The first number of a field, whatever its kind
fn number(e: &exif::Exif, tag: Tag) -> Option<f64> {
    let f = e.get_field(tag, In::PRIMARY)?;
    match &f.value {
        Value::Rational(v) => v.first().filter(|r| r.denom != 0).map(|r| r.to_f64()),
        Value::SRational(v) => v.first().filter(|r| r.denom != 0).map(|r| r.to_f64()),
        _ => f.value.get_uint(0).map(f64::from),
    }
}

/// Degrees from EXIF's degrees, minutes, seconds
fn degrees(e: &exif::Exif, tag: Tag, negative_ref: u8, ref_tag: Tag) -> Option<f64> {
    let Value::Rational(v) = &e.get_field(tag, In::PRIMARY)?.value else { return None };
    if v.len() < 3 || v.iter().any(|r| r.denom == 0) {
        return None;
    }
    let d = v[0].to_f64() + v[1].to_f64() / 60.0 + v[2].to_f64() / 3600.0;
    let negative = ascii(e, ref_tag).is_some_and(|r| r.as_bytes().first().map(u8::to_ascii_uppercase) == Some(negative_ref));
    Some(if negative { -d } else { d })
}

/// "1/250 s", "2 s", "0.8 s"
fn exposure(t: f64) -> String {
    if t <= 0.0 {
        return String::new();
    }
    if t < 0.5 {
        format!("1/{} s", (1.0 / t).round() as u32)
    } else if (t - t.round()).abs() < 0.05 {
        format!("{} s", t.round() as u32)
    } else {
        format!("{t:.1} s")
    }
}

/// "f/2.8", "f/8"
fn aperture(f: f64) -> String {
    let s = format!("{f:.1}");
    format!("f/{}", s.strip_suffix(".0").unwrap_or(&s))
}

fn from_exif(e: &exif::Exif) -> Photo {
    let mut rows: Vec<(&'static str, String)> = Vec::new();
    // Camera: its make, unless the model already says it ("Canon EOS R5")
    let make = ascii(e, Tag::Make);
    let model = ascii(e, Tag::Model);
    let camera = match (make, model) {
        (Some(make), Some(model)) => {
            let first = make.split_whitespace().next().unwrap_or("").to_lowercase();
            if model.to_lowercase().starts_with(&first) { model } else { format!("{make} {model}") }
        }
        (Some(only), None) | (None, Some(only)) => only,
        (None, None) => String::new(),
    };
    if !camera.is_empty() {
        rows.push(("Camera", camera));
    }
    if let Some(lens) = ascii(e, Tag::LensModel) {
        rows.push(("Lens", lens));
    }
    let mut shot: Vec<String> = Vec::new();
    if let Some(t) = number(e, Tag::ExposureTime) {
        let s = exposure(t);
        if !s.is_empty() {
            shot.push(s);
        }
    }
    if let Some(f) = number(e, Tag::FNumber).filter(|f| *f > 0.0) {
        shot.push(aperture(f));
    }
    if let Some(iso) = number(e, Tag::PhotographicSensitivity).filter(|i| *i > 0.0) {
        shot.push(format!("ISO {}", iso.round() as u32));
    }
    if !shot.is_empty() {
        rows.push(("Exposure", shot.join(" · ")));
    }
    if let Some(mm) = number(e, Tag::FocalLength).filter(|m| *m > 0.0) {
        let mut s = format!("{} mm", trim(mm));
        if let Some(eq) = number(e, Tag::FocalLengthIn35mmFilm).filter(|q| *q > 0.0 && (*q - mm).abs() >= 1.0) {
            s += &format!(" ({} mm full-frame)", eq.round() as u32);
        }
        rows.push(("Focal Length", s));
    }
    if let Some(flash) = e.get_field(Tag::Flash, In::PRIMARY).and_then(|f| f.value.get_uint(0)) {
        rows.push(("Flash", if flash & 1 == 1 { "Fired" } else { "Did not fire" }.into()));
    }
    if let Some(taken) = ascii(e, Tag::DateTimeOriginal).or_else(|| ascii(e, Tag::DateTime)).and_then(|t| taken(&t)) {
        rows.push(("Taken", taken));
    }
    let location = degrees(e, Tag::GPSLatitude, b'S', Tag::GPSLatitudeRef)
        .zip(degrees(e, Tag::GPSLongitude, b'W', Tag::GPSLongitudeRef))
        .filter(|(la, lo)| la.abs() <= 90.0 && lo.abs() <= 180.0 && (*la != 0.0 || *lo != 0.0));
    if let Some((la, lo)) = location {
        let mut s = format!("{:.5}° {}, {:.5}° {}", la.abs(), if la < 0.0 { 'S' } else { 'N' }, lo.abs(), if lo < 0.0 { 'W' } else { 'E' });
        // (above sea level unless its reference says below)
        if let Some(alt) = number(e, Tag::GPSAltitude) {
            let below = e.get_field(Tag::GPSAltitudeRef, In::PRIMARY).and_then(|f| f.value.get_uint(0)) == Some(1);
            s += &format!(", {} m", (if below { -alt } else { alt }).round() as i64);
        }
        rows.push(("Location", s));
    }
    if let Some(sw) = ascii(e, Tag::Software) {
        rows.push(("Software", sw));
    }
    Photo { rows, location }
}

/// "35", "4.5"
fn trim(v: f64) -> String {
    let s = format!("{v:.1}");
    s.strip_suffix(".0").unwrap_or(&s).to_string()
}

/// EXIF's "2024:05:01 12:34:56" (the camera's own clock, no time zone) as
/// the panel writes dates
fn taken(t: &str) -> Option<String> {
    let d = chrono::NaiveDateTime::parse_from_str(t.trim(), "%Y:%m:%d %H:%M:%S").ok()?;
    Some(d.format(&crate::format::local_format(n_!("%A, %B %-d, %Y at %H:%M"), &d)).to_string())
}

/// OpenStreetMap at that place
pub fn map_link(location: (f64, f64)) -> String {
    let (la, lo) = location;
    format!("https://www.openstreetmap.org/?mlat={la:.6}&mlon={lo:.6}#map=16/{la:.6}/{lo:.6}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_as_photographers_write_them() {
        assert_eq!(exposure(1.0 / 250.0), "1/250 s");
        assert_eq!(exposure(2.0), "2 s");
        assert_eq!(exposure(0.8), "0.8 s");
        assert_eq!(aperture(2.8), "f/2.8");
        assert_eq!(aperture(8.0), "f/8");
        assert_eq!(taken("2024:05:01 12:34:56").unwrap(), "Wednesday, May 1, 2024 at 12:34");
        assert!(taken("garbage").is_none());
        assert_eq!(map_link((41.5, -87.25)), "https://www.openstreetmap.org/?mlat=41.500000&mlon=-87.250000#map=16/41.500000/-87.250000");
    }

    #[test]
    fn a_photo() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/exif.jpg");
        let photo = read(&p);
        let rows: Vec<(&str, &str)> = photo.rows.iter().map(|(k, v)| (*k, v.as_str())).collect();
        assert_eq!(rows, [
            ("Camera", "Canon EOS R5"),
            ("Lens", "RF35mm F1.8 MACRO IS STM"),
            ("Exposure", "1/250 s · f/2.8 · ISO 200"),
            ("Focal Length", "35 mm (56 mm full-frame)"),
            ("Flash", "Did not fire"),
            ("Taken", "Wednesday, May 1, 2024 at 12:34"),
            ("Location", "41.87810° N, 87.62980° W, 181 m"),
            ("Software", "Flamingo test"),
        ]);
        let (la, lo) = photo.location.unwrap();
        assert!((la - 41.8781).abs() < 1e-4 && (lo + 87.6298).abs() < 1e-4);
    }

    #[test]
    fn a_jpeg_without_exif() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.png");
        image::RgbImage::new(4, 4).save(&p).unwrap();
        assert_eq!(read(&p), Photo::default());
    }
}
