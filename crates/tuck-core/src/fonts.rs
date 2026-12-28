// SPDX-License-Identifier: GPL-3.0-or-later
//! Font files: what they are (their names, version and outlines, read with
//! skrifa), and installing them for this user, as GNOME's and KDE's font
//! viewers do: into ~/.local/share/fonts, then fontconfig's cache made again.

use crate::i18n::t;
use crate::tr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use skrifa::raw::FileRef;
use skrifa::string::StringId;
use skrifa::{MetadataProvider, Tag};

/// The font files this knows (and fontconfig takes)
pub const FONT_EXTS: &[&str] = &["ttf", "otf", "ttc", "otc"];

/// A font file, by its name (a .otf also by its first bytes: see
/// [`looks_like_font`])
pub fn is_font(p: &Path) -> bool {
    match p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase) {
        Some(e) if e == "otf" => looks_like_font(p),
        Some(e) => FONT_EXTS.contains(&e.as_str()),
        None => false,
    }
}

/// Whether the file starts as a font does (TrueType, OpenType, a
/// collection): read before a .otf is called a font, as that is also an
/// OpenDocument formula template's extension
pub fn looks_like_font(p: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 4];
    std::fs::File::open(p).and_then(|mut f| f.read_exact(&mut head)).is_ok() && matches!(&head, b"\0\x01\0\0" | b"OTTO" | b"true" | b"ttcf")
}

/// One face of a font file (a collection has several)
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Face {
    /// The family, its typographic name first ("Inter")
    pub family: String,
    /// Its style ("Bold Italic")
    pub style: String,
    /// Its full name ("Inter Bold Italic")
    pub full_name: String,
    /// "Version 4.001", as the font says it
    pub version: String,
    /// "OpenType, TrueType outlines", "OpenType, PostScript outlines",
    /// with "variable" when it has axes
    pub kind: String,
    /// 100 (thin) to 900 (black)
    pub weight: f32,
    pub italic: bool,
    /// 1 is normal, 0.5 ultra-condensed, 2 ultra-expanded
    pub stretch: f32,
}

/// The faces of a font file, or None when it is not one this can read
pub fn faces(p: &Path) -> Option<Vec<Face>> {
    let data = std::fs::read(p).ok()?;
    let file = FileRef::new(&data).ok()?;
    let mut out = Vec::new();
    for font in file.fonts().flatten() {
        let name = |ids: &[StringId]| {
            ids.iter()
                .find_map(|id| font.localized_strings(*id).english_or_first().map(|s| s.chars().collect::<String>()))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_default()
        };
        let family = name(&[StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME]);
        let style = name(&[StringId::TYPOGRAPHIC_SUBFAMILY_NAME, StringId::SUBFAMILY_NAME]);
        let mut full_name = name(&[StringId::FULL_NAME]);
        if full_name.is_empty() {
            full_name = tr!("{} {}", family, style).trim().to_string();
        }
        let has = |t: &[u8; 4]| font.table_data(Tag::new(t)).is_some();
        let outlines = if has(b"glyf") {
            t("TrueType outlines")
        } else if has(b"CFF ") || has(b"CFF2") {
            t("PostScript outlines")
        } else {
            "bitmaps"
        };
        let mut kind = tr!("OpenType, {}", outlines);
        if !font.axes().is_empty() {
            kind.push_str(t(", variable"));
        }
        let a = font.attributes();
        out.push(Face {
            family,
            style,
            full_name,
            version: name(&[StringId::VERSION_STRING]),
            kind,
            weight: a.weight.value(),
            italic: a.style != skrifa::attribute::Style::Normal,
            stretch: a.stretch.ratio(),
        });
    }
    (!out.is_empty()).then_some(out)
}

/// A font's thumbnail: "Aa" drawn in it on a white card, as GNOME's font
/// thumbnailer draws one. None when the font has no letters to draw it with
/// (a symbol font), so its type's icon stays.
pub fn thumbnail(path: &Path, px: u32) -> Option<image::RgbaImage> {
    use resvg::{tiny_skia, usvg};
    let mut db = usvg::fontdb::Database::new();
    db.load_font_data(std::fs::read(path).ok()?);
    let face = db.faces().next()?;
    let family = face.families.first()?.0.clone();
    let style = match face.style {
        usvg::fontdb::Style::Normal => "normal",
        usvg::fontdb::Style::Italic => "italic",
        usvg::fontdb::Style::Oblique => "oblique",
    };
    let esc = family.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128" viewBox="0 0 128 128"><rect x="10" y="10" width="108" height="108" rx="10" fill="#ffffff" stroke="#00000022" stroke-width="1"/><text x="64" y="86" text-anchor="middle" font-family="&quot;{esc}&quot;" font-weight="{}" font-style="{style}" font-size="58" fill="#241f31">Aa</text></svg>"##,
        face.weight.0
    );
    let opt = usvg::Options { fontdb: std::sync::Arc::new(db), ..Default::default() };
    let tree = usvg::Tree::from_str(&svg, &opt).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(px, px)?;
    let k = px as f32 / 128.0;
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pixmap.as_mut());
    let mut img = image::RgbaImage::new(px, px);
    for (o, p) in img.pixels_mut().zip(pixmap.pixels()) {
        let c = p.demultiply();
        *o = image::Rgba([c.red(), c.green(), c.blue(), c.alpha()]);
    }
    // (no ink: none of the letters were in it)
    img.pixels().any(|p| p[3] > 200 && p[0] < 100).then_some(img)
}

/// Where this user's fonts go
pub fn user_fonts_dir() -> PathBuf {
    crate::paths::data_home().join("fonts")
}

/// Whether fontconfig already has a font of this family and style
pub fn is_installed(face: &Face) -> bool {
    if face.family.is_empty() {
        return false;
    }
    let pattern = if face.style.is_empty() { face.family.clone() } else { format!("{}:style={}", face.family, face.style) };
    Command::new("fc-list")
        .args([pattern.as_str(), "family"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success() && !o.stdout.is_empty())
}

/// What installing a set of files did
#[derive(Debug, Default, PartialEq)]
pub struct Installed {
    pub done: usize,
    /// Already there (a file of the same name and contents)
    pub already: usize,
    /// (file name, why)
    pub failed: Vec<(String, String)>,
}

/// Copies the font files into the user's fonts folder (a file of the same
/// name and other contents gets a new name, never replaced), then has
/// fontconfig find them. Blocking: call it away from the window.
pub fn install(files: &[PathBuf]) -> Installed {
    install_into(files, &user_fonts_dir(), true)
}

fn install_into(files: &[PathBuf], dir: &Path, cache: bool) -> Installed {
    let mut out = Installed::default();
    if let Err(e) = std::fs::create_dir_all(dir) {
        for f in files {
            out.failed.push((file_name(f), e.to_string()));
        }
        return out;
    }
    for f in files {
        let name = file_name(f);
        if !is_font(f) || faces(f).is_none() {
            out.failed.push((name, t("not a font this can read").into()));
            continue;
        }
        let mut to = dir.join(&name);
        if to.exists() {
            if same_contents(f, &to) {
                out.already += 1;
                continue;
            }
            // (another font of this file name: kept, this one beside it)
            let (stem, ext) = match name.rsplit_once('.') {
                Some((s, e)) => (s.to_string(), format!(".{e}")),
                None => (name.clone(), String::new()),
            };
            let mut n = 2;
            while to.exists() {
                to = dir.join(tr!("{} ({}){}", stem, n, ext));
                n += 1;
            }
        }
        match std::fs::copy(f, &to) {
            Ok(_) => out.done += 1,
            Err(e) => out.failed.push((name, e.to_string())),
        }
    }
    if cache && out.done > 0 {
        let _ = Command::new("fc-cache").arg(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    out
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn same_contents(a: &Path, b: &Path) -> bool {
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) if x.len() == y.len() => std::fs::read(a).ok() == std::fs::read(b).ok(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A system font to read, if there is one (the tests pass without)
    fn some_font() -> Option<PathBuf> {
        some_fonts(1).pop()
    }

    fn some_fonts(most: usize) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for dir in ["/usr/share/fonts", "/usr/local/share/fonts"] {
            let mut todo = vec![PathBuf::from(dir)];
            while let Some(d) = todo.pop() {
                for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        todo.push(p);
                    } else if p.extension().is_some_and(|x| x == "ttf" || x == "otf") {
                        out.push(p);
                        if out.len() >= most {
                            return out;
                        }
                    }
                }
            }
        }
        out
    }

    #[test]
    fn reads_and_installs() {
        assert!(is_font(Path::new("a/Inter.TTF")) && is_font(Path::new("x.otc")) && !is_font(Path::new("x.woff2")));
        let zip = std::env::temp_dir().join(format!("tuck-otf-{}.otf", std::process::id()));
        std::fs::write(&zip, b"PK\x03\x04 an OpenDocument template").unwrap();
        assert!(!looks_like_font(&zip));
        let _ = std::fs::remove_file(&zip);
        let Some(font) = some_font() else { return };
        let f = &faces(&font).expect("a face")[0];
        assert!(looks_like_font(&font));
        // (a font with letters: drawn, some dark ink on the card; the first
        // font found can be one without Latin letters, as GFS Porson)
        assert!(some_fonts(40).iter().any(|p| thumbnail(p, 128).is_some_and(|t| t.width() == 128)));
        assert!(!f.family.is_empty() && !f.full_name.is_empty() && f.kind.starts_with("OpenType, "), "{f:?}");
        let dir = std::env::temp_dir().join(format!("tuck-fonts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let not = dir.join("not.ttf");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&not, b"not a font").unwrap();
        let to = dir.join("fonts");
        let r = install_into(&[font.clone(), font.clone(), not], &to, false);
        assert_eq!((r.done, r.already, r.failed.len()), (1, 1, 1));
        assert!(to.join(font.file_name().unwrap()).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
