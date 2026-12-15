// SPDX-License-Identifier: GPL-3.0-or-later
//! A folder's own look (Properties › Customization): a symbolic icon drawn
//! over its folder icon, or a picture in place of the folder icon. Either
//! is also what its bookmark shows in the sidebar. Kept by path in Flamingo
//! Files' folder-icons.json; a chosen picture is copied into
//! folder-images/, so moving or deleting the original does not lose it.
//! A folder.ico inside a folder (as Windows uses) is its picture too,
//! unless one was chosen.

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

/// A Windows-style `folder.ico` inside `folder` (any letter case of the
/// two usual spellings), if there is one, and when it last changed
pub fn folder_ico(folder: &Path) -> Option<(PathBuf, std::time::SystemTime)> {
    ["folder.ico", "Folder.ico", "FOLDER.ICO"].iter().find_map(|n| {
        let p = folder.join(n);
        let m = std::fs::metadata(&p).ok().filter(|m| m.is_file())?;
        Some((p, m.modified().ok()?))
    })
}

/// `folder.ico` as a PNG (its largest picture) in Flamingo Files' cache,
/// made once for each version of the file
pub fn ico_png(ico: &Path, changed: std::time::SystemTime) -> Option<PathBuf> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    ico.hash(&mut h);
    changed.hash(&mut h);
    let dir = crate::paths::cache_dir().join("folder-ico");
    let out = dir.join(format!("{:016x}.png", h.finish()));
    if out.is_file() {
        return Some(out);
    }
    let img = image::ImageReader::open(ico).ok()?.with_guessed_format().ok()?.decode().ok()?;
    std::fs::create_dir_all(&dir).ok()?;
    let tmp = out.with_extension("png.tmp");
    img.save_with_format(&tmp, image::ImageFormat::Png).ok()?;
    std::fs::rename(&tmp, &out).ok()?;
    Some(out)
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
