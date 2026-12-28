// SPDX-License-Identifier: GPL-3.0-or-later
//! A folder's own look (Properties › Customization): a symbolic icon drawn
//! over its folder icon, or a picture in place of the folder icon. Either
//! is also what its bookmark shows in the sidebar. Kept by path in Flamingo
//! Files' folder-icons.json; a chosen picture is copied into
//! folder-images/, so moving or deleting the original does not lose it.
//! A picture named folder inside a folder (folder.ico as Windows uses,
//! folder.jpg as music players do, any image format) is its picture too,
//! unless a symbol or a picture was chosen; else an album's folder shows
//! its cover (the music's own embedded art, album.rs).

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What a folder carries: one or the other
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Look {
    /// A symbolic icon name, drawn over the folder icon
    Symbol(String),
    /// A picture (its copy in folder-images/) in place of the folder icon
    Image(PathBuf),
}

fn file() -> PathBuf {
    crate::paths::config_dir().join("folder-icons.json")
}

fn images_dir() -> PathBuf {
    crate::paths::config_dir().join("folder-images")
}

/// Every folder's look, by path
pub fn load() -> BTreeMap<String, Look> {
    std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save(all: &BTreeMap<String, Look>) -> std::io::Result<()> {
    let f = file();
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    let text = serde_json::to_string_pretty(all).map_err(std::io::Error::other)?;
    let tmp = f.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, f)
}

/// The picture copied for `folder`, if it had one (removed when replaced)
fn drop_image(look: Option<&Look>) {
    if let Some(Look::Image(p)) = look
        && p.starts_with(images_dir())
    {
        let _ = std::fs::remove_file(p);
    }
}

/// Sets a folder's symbol (None: takes its look off)
pub fn set_symbol(folder: &Path, icon: Option<&str>) -> std::io::Result<()> {
    let mut all = load();
    let key = folder.to_string_lossy().into_owned();
    drop_image(all.get(&key));
    match icon {
        Some(i) if !i.is_empty() => {
            all.insert(key, Look::Symbol(i.to_string()));
        }
        _ => {
            all.remove(&key);
        }
    }
    save(&all)
}

/// Sets a picture in place of a folder's icon: `picture` is copied, and the
/// copy is what is kept
pub fn set_image(folder: &Path, picture: &Path) -> std::io::Result<PathBuf> {
    let mut all = load();
    let key = folder.to_string_lossy().into_owned();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut h);
    std::time::SystemTime::now().hash(&mut h);
    let ext = picture.extension().and_then(|e| e.to_str()).unwrap_or("png").to_ascii_lowercase();
    std::fs::create_dir_all(images_dir())?;
    let copy = images_dir().join(format!("{:016x}.{ext}", h.finish()));
    std::fs::copy(picture, &copy)?;
    drop_image(all.get(&key));
    all.insert(key, Look::Image(copy.clone()));
    save(&all)?;
    Ok(copy)
}

/// What a folder's own picture can be: the formats Flamingo Files reads
/// (folder.ico first, Windows' own)
const PICTURE_EXTS: &[&str] = &["ico", "jpg", "jpeg", "png", "webp", "gif", "bmp", "tif", "tiff", "jpe"];

/// A picture named folder inside `folder`, or else one named cover (an
/// album's art beside its songs), in any of the usual spellings (folder,
/// Folder, FOLDER; the extension in small or capital letters), if there is
/// one, and when it last changed
pub fn folder_picture(folder: &Path) -> Option<(PathBuf, std::time::SystemTime)> {
    for stems in [["folder", "Folder", "FOLDER"], ["cover", "Cover", "COVER"]] {
        for ext in PICTURE_EXTS {
            for stem in stems {
                for e in [ext.to_string(), ext.to_ascii_uppercase()] {
                    let p = folder.join(format!("{stem}.{e}"));
                    if let Ok(m) = std::fs::metadata(&p)
                        && m.is_file()
                    {
                        return Some((p.clone(), m.modified().ok()?));
                    }
                }
            }
        }
    }
    None
}

/// The biggest a folder's picture is kept (the largest folder icons are
/// drawn at 256 px, twice that on a doubled screen)
const PICTURE_MAX: u32 = 512;

fn cached_png(dir: &str, img: image::DynamicImage, out: &Path) -> Option<PathBuf> {
    let img = if img.width() > PICTURE_MAX || img.height() > PICTURE_MAX { img.thumbnail(PICTURE_MAX, PICTURE_MAX) } else { img };
    std::fs::create_dir_all(crate::paths::cache_dir().join(dir)).ok()?;
    let tmp = out.with_extension(format!("png.tmp{}", std::process::id()));
    img.save_with_format(&tmp, image::ImageFormat::Png).ok()?;
    std::fs::rename(&tmp, out).ok()?;
    Some(out.to_path_buf())
}

/// A folder's picture as a PNG (an .ico's largest picture; a big photo made
/// smaller) in Flamingo Files' cache, made once for each version of the file
pub fn picture_png(picture: &Path, changed: std::time::SystemTime) -> Option<PathBuf> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    picture.hash(&mut h);
    changed.hash(&mut h);
    let out = crate::paths::cache_dir().join("folder-pictures").join(format!("{:016x}.png", h.finish()));
    if out.is_file() {
        return Some(out);
    }
    let img = image::ImageReader::open(picture).ok()?.with_guessed_format().ok()?.decode().ok()?;
    cached_png("folder-pictures", img, &out)
}

fn album_key(folder: &Path) -> Option<PathBuf> {
    let changed = std::fs::metadata(folder).ok()?.modified().ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    folder.hash(&mut h);
    changed.hash(&mut h);
    Some(crate::paths::cache_dir().join("album-icons").join(format!("{:016x}", h.finish())))
}

/// What is known already of an album folder's cover icon, without reading
/// the music: Some(Some(png)) its cover, Some(None) not an album (or one
/// without a cover), None not looked at yet (since the folder last changed)
pub fn album_icon_known(folder: &Path) -> Option<Option<PathBuf>> {
    let key = album_key(folder)?;
    let png = key.with_extension("png");
    if png.is_file() {
        return Some(Some(png));
    }
    key.with_extension("none").is_file().then_some(None)
}

/// Reads the folder's music: its album's cover as a PNG in the cache, or
/// None (remembered as such) when it is no album or has no cover
pub fn album_icon_make(folder: &Path) -> Option<PathBuf> {
    let key = album_key(folder)?;
    let png = key.with_extension("png");
    let made = crate::album::read(folder)
        .and_then(|a| a.cover)
        .and_then(|c| image::load_from_memory(&c).ok())
        .and_then(|img| cached_png("album-icons", img, &png));
    if made.is_none() {
        let _ = std::fs::create_dir_all(crate::paths::cache_dir().join("album-icons"));
        let _ = std::fs::write(key.with_extension("none"), b"");
    }
    made
}

/// Tabler's whole outline set, the symbols a folder can carry: packed in
/// the program (data/icons/tabler-all.zst, made by dev/pack-tabler.py) and
/// written out once into the cache as a symbolic icon theme folder
pub const TABLER_VERSION: &str = "3.58.0";

/// One of Tabler's icons, for searching: its name, category and tags
#[derive(Debug, Clone)]
pub struct TablerIcon {
    pub name: String,
    pub category: String,
    pub tags: String,
}

impl TablerIcon {
    /// The icon theme's name for it
    pub fn icon_name(&self) -> String {
        format!("tabler-{}-symbolic", self.name)
    }
}

/// Where the icons are written: an icon theme search folder
/// (hicolor/scalable/actions/tabler-NAME-symbolic.svg)
pub fn tabler_dir() -> PathBuf {
    crate::paths::cache_dir().join(format!("tabler-{TABLER_VERSION}"))
}

/// Written out already?
pub fn tabler_ready() -> bool {
    tabler_dir().join("index.tsv").is_file()
}

/// Writes the icons out (unless they are already), and gives their index
pub fn tabler_unpack(pack: &[u8]) -> std::io::Result<Vec<TablerIcon>> {
    let dir = tabler_dir();
    if !tabler_ready() {
        let text = zstd::decode_all(pack)?;
        let text = String::from_utf8_lossy(&text);
        let tmp = dir.with_extension(format!("tmp{}", std::process::id()));
        let actions = tmp.join("hicolor").join("scalable").join("actions");
        std::fs::create_dir_all(&actions)?;
        let mut index = String::new();
        for line in text.lines() {
            let mut f = line.splitn(4, '\t');
            let (Some(name), Some(cat), Some(tags), Some(svg)) = (f.next(), f.next(), f.next(), f.next()) else { continue };
            std::fs::write(actions.join(format!("tabler-{name}-symbolic.svg")), svg)?;
            index.push_str(&format!("{name}\t{cat}\t{tags}\n"));
        }
        std::fs::write(tmp.join("index.tsv"), index)?;
        // (a half-written one, from a run that stopped, is replaced)
        if dir.exists() {
            let _ = std::fs::remove_dir_all(&dir);
        }
        std::fs::rename(&tmp, &dir)?;
    }
    let index = std::fs::read_to_string(dir.join("index.tsv"))?;
    Ok(index
        .lines()
        .filter_map(|l| {
            let mut f = l.splitn(3, '\t');
            Some(TablerIcon { name: f.next()?.to_string(), category: f.next()?.to_string(), tags: f.next()?.to_string() })
        })
        .collect())
}

#[cfg(test)]
mod picture_tests {
    use super::folder_picture;

    #[test]
    fn folder_before_cover() {
        let d = std::env::temp_dir().join(format!("tuck-fp-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("Cover.jpg"), b"x").unwrap();
        assert_eq!(folder_picture(&d).unwrap().0, d.join("Cover.jpg"));
        std::fs::write(d.join("folder.png"), b"x").unwrap();
        assert_eq!(folder_picture(&d).unwrap().0, d.join("folder.png"));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
