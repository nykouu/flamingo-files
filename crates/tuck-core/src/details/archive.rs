// SPDX-License-Identifier: GPL-3.0-or-later
//! An archive's details: its kind, how many files and folders it holds,
//! how big they are unpacked and how much the archive saves, whether it
//! has a password, its comment (ZIP), and for a single compressed file the
//! name it unpacks to. Read from the archive's own listing (archive/list),
//! cut short on a very big tar, as Quick Look's listing is.

use crate::archive::{self, Format};
use crate::i18n::t;
use crate::tr;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::Duration;

use super::{Section, count};

/// The kinds by name (`.tar.gz` and its kin end in one of these)
pub(crate) fn is_archive_ext(ext: &str) -> bool {
    matches!(
        ext,
        "zip" | "jar" | "war" | "whl" | "xpi" | "nupkg" | "tar" | "tgz" | "tbz" | "tbz2" | "txz" | "tzst" | "gz" | "bz2" | "xz"
            | "zst" | "7z" | "rar"
    )
}

pub fn read(p: &Path) -> Option<Section> {
    let format = archive::detect(p).ok()??;
    let mut s = Section::new(t("Archive"));
    s.row(t("Format"), format.label());
    let on_disk = std::fs::metadata(p).ok()?.len();
    let single = matches!(format, Format::Gz | Format::Bz2 | Format::Xz | Format::Zst);
    if single {
        // (one file compressed: what it unpacks to, and how big; gzip
        // keeps the original name and its size, modulo 4 GiB)
        let (name, size) = if format == Format::Gz { gzip_facts(p) } else { (None, None) };
        s.row(t("Contains"), name.unwrap_or_else(|| p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
        if let Some(size) = size.filter(|&n| n >= on_disk && n > 0) {
            s.row(t("Unpacked size"), crate::format::size(size));
            s.row(t("Compression"), saved(on_disk, size));
        }
        return s.some();
    }
    let l = archive::list(p, 200_000, Duration::from_secs(3)).ok()?;
    let files = l.entries.iter().filter(|e| !e.is_dir).count();
    // (folders an archive names only in its files' paths count too)
    let mut dirs: std::collections::BTreeSet<String> =
        l.entries.iter().filter(|e| e.is_dir).map(|e| e.name.trim_end_matches('/').to_string()).collect();
    for e in l.entries.iter().filter(|e| !e.is_dir) {
        let mut at = e.name.trim_end_matches('/');
        while let Some((parent, _)) = at.rsplit_once('/') {
            if parent.is_empty() || !dirs.insert(parent.to_string()) {
                break;
            }
            at = parent;
        }
    }
    // (a listing cut short: what it counted, at least)
    let more = |v: String| if l.truncated { tr!("at least {}", v) } else { v };
    s.row(t("Files"), more(count(files, t("file"), t("files"))));
    if !dirs.is_empty() {
        s.row(t("Folders"), more(count(dirs.len(), t("folder"), t("folders"))));
    }
    // (everything in one folder, as most downloads are: which)
    let tops: std::collections::BTreeSet<&str> =
        l.entries.iter().map(|e| e.name.trim_start_matches("./").split('/').next().unwrap_or("")).filter(|n| !n.is_empty()).collect();
    if tops.len() == 1 && !dirs.is_empty() && !l.truncated {
        let top = tops.iter().next().copied().unwrap_or_default();
        if dirs.contains(top) || dirs.contains(&format!("./{top}")) {
            s.row(t("Unpacks into"), top);
        }
    }
    // (RAR's listing has no sizes)
    if l.total > 0 && format != Format::Rar {
        s.row(t("Unpacked size"), more(crate::format::size(l.total)));
        if !l.truncated && l.total >= on_disk {
            s.row(t("Compression"), saved(on_disk, l.total));
        }
        if let Some(big) = l.entries.iter().filter(|e| !e.is_dir).max_by_key(|e| e.size).filter(|_| files > 1) {
            let name = big.name.trim_end_matches('/').rsplit('/').next().unwrap_or(&big.name);
            s.row(t("Largest file"), tr!("{} ({})", name, crate::format::size(big.size)));
        }
    }
    if l.encrypted {
        s.row(t("Password"), t("Protected by a password"));
    }
    if format == Format::Zip
        && let Some(c) = zip_comment(p)
    {
        s.row(t("Comment"), c);
    }
    s.some()
}

/// "Saves 62 %": how much smaller the archive is than what it holds
fn saved(on_disk: u64, unpacked: u64) -> String {
    let pct = 100.0 - on_disk as f64 * 100.0 / unpacked.max(1) as f64;
    if pct < 1.0 { t("Stored without compression").into() } else { tr!("Saves {} %", format!("{pct:.0}")) }
}

/// A gzip file's original name (FNAME) and unpacked size (ISIZE)
fn gzip_facts(p: &Path) -> (Option<String>, Option<u64>) {
    let Ok(mut f) = std::fs::File::open(p) else { return (None, None) };
    let mut h = [0u8; 1024];
    let n = f.read(&mut h).unwrap_or(0);
    let h = &h[..n];
    let mut name = None;
    if h.len() > 10 && h[3] & 0x08 != 0 {
        let mut at = 10;
        // (FEXTRA comes first)
        if h[3] & 0x04 != 0 && h.len() > 12 {
            at += 2 + u16::from_le_bytes([h[10], h[11]]) as usize;
        }
        if let Some(rest) = h.get(at..)
            && let Some(end) = rest.iter().position(|&b| b == 0)
        {
            // (Latin-1, as RFC 1952 says)
            name = Some(rest[..end].iter().map(|&b| b as char).collect::<String>()).filter(|s| !s.is_empty());
        }
    }
    let mut tail = [0u8; 4];
    let size = (f.seek(SeekFrom::End(-4)).is_ok() && f.read_exact(&mut tail).is_ok()).then(|| u32::from_le_bytes(tail) as u64);
    (name, size)
}

fn zip_comment(p: &Path) -> Option<String> {
    let z = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(p).ok()?)).ok()?;
    let c = String::from_utf8_lossy(z.comment()).trim().to_string();
    (!c.is_empty()).then(|| c.chars().take(500).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{CompressFormat, compress};
    use crate::ops::{Cancel, Fixed, Resolution};

    #[test]
    fn counts_and_sizes() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("Box");
        std::fs::create_dir_all(src.join("in")).unwrap();
        std::fs::write(src.join("in/a.txt"), "x".repeat(10_000)).unwrap();
        std::fs::write(src.join("b.txt"), "y".repeat(500)).unwrap();
        for f in CompressFormat::ALL {
            let a = compress(std::slice::from_ref(&src), d.path(), &format!("b{}", f.extension()), f, None, &mut Fixed(Resolution::Skip), &Cancel::new()).unwrap();
            let s = read(&a).unwrap_or_else(|| panic!("{f:?}"));
            let get = |k: &str| s.rows.iter().find(|(l, _)| *l == k).map(|(_, v)| v.clone());
            assert_eq!(get("Files").as_deref(), Some("2 files"), "{f:?} {s:?}");
            assert_eq!(get("Folders").as_deref(), Some("2 folders"), "{f:?} {s:?}");
            assert_eq!(get("Unpacks into").as_deref(), Some("Box"), "{f:?} {s:?}");
            assert!(get("Compression").is_some_and(|c| c.starts_with("Saves")), "{f:?} {s:?}");
            assert_eq!(get("Largest file").as_deref(), Some("a.txt (10.0 KB)"), "{f:?} {s:?}");
        }
    }

    #[test]
    fn a_gzip_file_alone() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("notes.txt.gz");
        let mut e = flate2::GzBuilder::new().filename("notes.txt").write(std::fs::File::create(&p).unwrap(), flate2::Compression::default());
        std::io::Write::write_all(&mut e, "z".repeat(5000).as_bytes()).unwrap();
        e.finish().unwrap();
        let s = read(&p).unwrap();
        assert!(s.rows.contains(&("Contains", "notes.txt".into())), "{s:?}");
        assert!(s.rows.contains(&("Unpacked size", "5.0 KB".into())), "{s:?}");
    }
}
