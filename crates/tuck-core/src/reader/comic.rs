// SPDX-License-Identifier: GPL-3.0-or-later
//! A comic's pages (CBZ, CBR, CB7), in reading order, one at a time.
//!
//! A CBZ is read in place. RAR and 7-Zip archives are read once, from start
//! to end, into the cache (`~/.cache/flamingo-files/comics`): reading one
//! page of a solid archive means reading every page before it, so reading
//! them one by one would be slow. The pages are written there under names of
//! our own (`0000.jpg`…), never the archive's, so no name in it can reach
//! outside that folder.

use std::path::{Path, PathBuf};

use crate::details::ebook::{natural, zip_bytes, PAGE_EXTS, Zip};

/// How many comics the cache keeps
const CACHE_COMICS: usize = 3;
/// The most one page may take
const MAX_PAGE: u64 = 64 << 20;
/// The most a whole comic may take in the cache
const MAX_COMIC: u64 = 4 << 30;

pub struct Comic {
    pages: Vec<String>,
    source: Source,
}

enum Source {
    Zip(Box<Zip>),
    /// (the archive, and its pages in the cache once read)
    Archive { path: PathBuf, dir: PathBuf, read: bool },
}

fn is_page(name: &str) -> bool {
    !name.ends_with('/')
        && !name.contains("__MACOSX")
        && !name.rsplit('/').next().is_some_and(|f| f.starts_with("._"))
        && name.rsplit('.').next().is_some_and(|e| PAGE_EXTS.contains(&e.to_lowercase().as_str()))
}

fn ext_of(name: &str) -> String {
    name.rsplit('.').next().unwrap_or("jpg").to_lowercase()
}

impl Comic {
    pub fn open(p: &Path) -> Option<Comic> {
        Comic::open_in(p, &crate::paths::cache_dir().join("comics"))
    }

    fn open_in(p: &Path, cache: &Path) -> Option<Comic> {
        let ext = crate::details::ext_of(p);
        if ext == "cbz" {
            let z = zip::ZipArchive::new(std::fs::File::open(p).ok()?).ok()?;
            let mut pages: Vec<String> = z.file_names().filter_map(|n| n.ok().map(|n| n.into_owned())).filter(|n| is_page(n)).collect();
            pages.sort_by(|a, b| natural(a, b));
            return Some(Comic { pages, source: Source::Zip(Box::new(z)) });
        }
        if !matches!(ext.as_str(), "cbr" | "cb7") {
            return None;
        }
        let mut pages: Vec<String> = compress_tools::list_archive_files(std::fs::File::open(p).ok()?).ok()?.into_iter().filter(|n| is_page(n)).collect();
        pages.sort_by(|a, b| natural(a, b));
        pages.dedup();
        let dir = cache.join(key(p)?);
        let read = dir.join(".done").is_file();
        Some(Comic { pages, source: Source::Archive { path: p.to_path_buf(), dir, read } })
    }

    pub fn len(&self) -> usize {
        self.pages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    /// Page `i`'s picture, as its file's bytes
    pub fn page(&mut self, i: usize) -> Option<Vec<u8>> {
        let name = self.pages.get(i)?.clone();
        match &mut self.source {
            Source::Zip(z) => zip_bytes(z, &name, MAX_PAGE),
            Source::Archive { path, dir, read } => {
                if !*read {
                    *read = unpack(path, dir, &self.pages);
                    if !*read {
                        return None;
                    }
                }
                std::fs::read(dir.join(format!("{i:04}.{}", ext_of(&name)))).ok()
            }
        }
    }
}

/// The cache's folder for this file as it is now
fn key(p: &Path) -> Option<String> {
    use std::hash::{Hash, Hasher};
    let meta = std::fs::metadata(p).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    p.hash(&mut h);
    meta.len().hash(&mut h);
    meta.modified().ok().hash(&mut h);
    Some(format!("{:016x}", h.finish()))
}

/// Read the whole archive once, writing its pages into `dir` by their place
/// in `pages`; then mark it done and drop the oldest comics past
/// CACHE_COMICS
fn unpack(path: &Path, dir: &Path, pages: &[String]) -> bool {
    use compress_tools::{ArchiveContents, ArchiveIterator};
    let Ok(f) = std::fs::File::open(path) else { return false };
    let Ok(iter) = ArchiveIterator::from_read(f) else { return false };
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let place = |name: &str| pages.iter().position(|p| p == name);
    let mut current: Option<(usize, Vec<u8>)> = None;
    let mut total = 0u64;
    for item in iter {
        match item {
            ArchiveContents::StartOfEntry(name, _) => current = place(&name).map(|i| (i, Vec::new())),
            ArchiveContents::DataChunk(chunk) => {
                if let Some((_, buf)) = &mut current {
                    total += chunk.len() as u64;
                    if buf.len() as u64 + chunk.len() as u64 > MAX_PAGE || total > MAX_COMIC {
                        return false;
                    }
                    buf.extend_from_slice(&chunk);
                }
            }
            ArchiveContents::EndOfEntry => {
                if let Some((i, buf)) = current.take() {
                    let name = dir.join(format!("{i:04}.{}", ext_of(&pages[i])));
                    if std::fs::write(&name, buf).is_err() {
                        return false;
                    }
                }
            }
            ArchiveContents::Err(_) => return false,
        }
    }
    let _ = std::fs::write(dir.join(".done"), b"");
    if let Some(parent) = dir.parent() {
        prune(parent, dir);
    }
    true
}

/// The cache's comics past the newest CACHE_COMICS go (never `keep`)
fn prune(cache: &Path, keep: &Path) {
    let Ok(rd) = std::fs::read_dir(cache) else { return };
    let mut comics: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .map(|e| e.path())
        // (only folders named as this module names them)
        .filter(|p| p.is_dir() && p.file_name().is_some_and(|n| n.len() == 16 && n.to_string_lossy().bytes().all(|b| b.is_ascii_hexdigit())))
        .map(|p| (std::fs::metadata(&p).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), p))
        .collect();
    comics.sort_by_key(|c| std::cmp::Reverse(c.0));
    for (_, old) in comics.into_iter().skip(CACHE_COMICS) {
        if old != keep {
            let _ = std::fs::remove_dir_all(old);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_cbz_in_reading_order() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.cbz");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
        for name in ["p10.jpg", "p2.jpg", "p1.jpg", "ComicInfo.xml", "__MACOSX/._p1.jpg"] {
            z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(name.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        let mut c = Comic::open_in(&p, d.path()).unwrap();
        assert_eq!(c.len(), 3);
        assert_eq!(c.page(0).unwrap(), b"p1.jpg");
        assert_eq!(c.page(2).unwrap(), b"p10.jpg");
        assert!(c.page(3).is_none());
    }

    #[test]
    fn a_7z_read_once_into_the_cache() {
        // (a 7-Zip comic made by libarchive's own writer is not at hand:
        // a zip under the .cb7 name goes the same way, through libarchive)
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("b.cb7");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
        for name in ["../../evil/2.png", "1.png"] {
            z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(name.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        let cache = d.path().join("cache");
        let mut c = Comic::open_in(&p, &cache).unwrap();
        assert_eq!(c.len(), 2);
        assert_eq!(c.page(1).unwrap(), b"../../evil/2.png");
        assert_eq!(c.page(0).unwrap(), b"1.png");
        // (written under our own names only)
        let dir = cache.join(key(&p).unwrap());
        let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, [".done", "0000.png", "0001.png"]);
        assert!(!d.path().join("evil").exists());
        // (and found there the next time)
        let mut again = Comic::open_in(&p, &cache).unwrap();
        assert_eq!(again.page(0).unwrap(), b"1.png");
    }
}
