// SPDX-License-Identifier: GPL-3.0-or-later
//! An archive opened like a folder: its contents unpacked into a working
//! folder, browsed and changed there, and written back over the archive
//! (in its own format) when they change. Formats that can't be written
//! (RAR, plain tar, tar.bz2, single compressed files) open read-only.

use crate::i18n::t;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::{ArchiveError, CompressFormat, Format, Limits, Sink, detect, read, remove_tree, stream_output_name, write};
use crate::ops::{Cancel, Observer, OpError};

/// The format changes are written back in, if this kind can be written.
pub fn writer_for(f: Format) -> Option<CompressFormat> {
    match f {
        Format::Zip => Some(CompressFormat::Zip),
        Format::TarGz => Some(CompressFormat::TarGz),
        Format::TarXz => Some(CompressFormat::TarXz),
        Format::TarZst => Some(CompressFormat::TarZst),
        Format::SevenZ => Some(CompressFormat::SevenZ),
        _ => None,
    }
}

/// Unpack all of `archive` into the folder `into` (replacing it), every
/// entry as it is stored, with extraction's safety rules. Returns the
/// archive's format and how many unsafe links were left out.
pub fn unpack(
    archive: &Path,
    into: &Path,
    password: Option<&str>,
    limits: Limits,
    obs: &mut dyn Observer,
    cancel: &Cancel,
) -> Result<(Format, usize), ArchiveError> {
    let io_err = |e: io::Error, p: &Path, what: &str| ArchiveError::Io(OpError::io(&e, p, what));
    let format = detect(archive)
        .map_err(|e| io_err(e, archive, "open"))?
        .ok_or_else(|| ArchiveError::Unsupported(t("It isn't a ZIP, 7-Zip, RAR, tar or compressed file.").into()))?;
    let parent = into.parent().ok_or_else(|| ArchiveError::Unsupported(t("No containing folder.").into()))?;
    fs::create_dir_all(parent).map_err(|e| io_err(e, parent, "create"))?;
    let size = fs::metadata(archive).map(|m| m.len()).unwrap_or(0);
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    let staging = parent.join(format!(".unpacking-{}-{n}", std::process::id()));
    fs::create_dir(&staging).map_err(|e| io_err(e, parent, t("unpack into")))?;
    let result = (|| {
        let mut sink = Sink::new(staging.clone(), size, limits, obs, cancel);
        read::extract_format(format, archive, password, &mut sink, &stream_output_name(archive))?;
        sink.finish()
    })();
    let skipped = match result {
        Ok(s) => s,
        Err(e) => {
            let _ = remove_tree(&staging);
            return Err(e);
        }
    };
    if fs::symlink_metadata(into).is_ok() {
        let _ = remove_tree(into);
    }
    fs::rename(&staging, into).map_err(|e| io_err(e, into, "create"))?;
    let _ = fs::set_permissions(into, fs::Permissions::from_mode(0o755));
    Ok((format, skipped))
}

/// Write the contents of `dir` over `archive`, in `format` (with
/// `password` where the format has one). The new archive is written beside
/// it and renamed into place, so the old one stays whole until then.
pub fn repack(
    dir: &Path,
    archive: &Path,
    format: CompressFormat,
    password: Option<&str>,
    obs: &mut dyn Observer,
    cancel: &Cancel,
) -> Result<(), ArchiveError> {
    let parent = archive.parent().ok_or_else(|| ArchiveError::Unsupported(t("No containing folder.").into()))?;
    let mut sources: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| ArchiveError::Io(OpError::io(&e, dir, "read")))?
        .flatten()
        .map(|e| e.path())
        .collect();
    sources.sort();
    let name = archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let password = password.filter(|_| format.supports_password());
    let saved = write::compress(&sources, parent, &format!(".{name}.saving"), format, password, obs, cancel)?;
    if let Ok(m) = fs::metadata(archive) {
        let _ = fs::set_permissions(&saved, m.permissions());
    }
    fs::rename(&saved, archive).map_err(|e| {
        let _ = fs::remove_file(&saved);
        ArchiveError::Io(OpError::io(&e, archive, "replace"))
    })
}

/// A fingerprint of everything in `dir` (names, kinds, sizes, times): it
/// changes when anything inside is added, removed, renamed or written.
pub fn snapshot(dir: &Path) -> u64 {
    fn walk(p: &Path, rel: &Path, h: &mut DefaultHasher) {
        let Ok(rd) = fs::read_dir(p) else { return };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let Ok(m) = e.path().symlink_metadata() else { continue };
            let r = rel.join(e.file_name());
            r.hash(h);
            (m.is_dir(), m.len(), m.mtime(), m.mtime_nsec(), m.mode()).hash(h);
            if m.is_dir() {
                walk(&e.path(), &r, h);
            }
        }
    }
    let mut h = DefaultHasher::new();
    walk(dir, Path::new(""), &mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::{Fixed, Resolution};

    #[test]
    fn open_change_and_save_back() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("src");
        fs::create_dir_all(src.join("docs")).unwrap();
        fs::write(src.join("docs/a.txt"), "alpha").unwrap();
        fs::write(src.join("b.txt"), "beta").unwrap();
        let cancel = Cancel::default();
        for f in [CompressFormat::Zip, CompressFormat::TarGz, CompressFormat::TarZst, CompressFormat::SevenZ] {
            let archive = write::compress(&[src.join("docs"), src.join("b.txt")], t.path(), &format!("x{}", f.extension()), f, None, &mut Fixed(Resolution::Skip), &cancel).unwrap();
            let work = t.path().join("work").join(archive.file_name().unwrap());
            let (format, _) = unpack(&archive, &work, None, Limits::default(), &mut Fixed(Resolution::Skip), &cancel).unwrap();
            assert_eq!(writer_for(format), Some(f));
            assert_eq!(fs::read_to_string(work.join("docs/a.txt")).unwrap(), "alpha");
            let before = snapshot(&work);
            assert_eq!(before, snapshot(&work));
            // add a file, take one away
            fs::write(work.join("docs/new.txt"), "gamma").unwrap();
            fs::remove_file(work.join("b.txt")).unwrap();
            assert_ne!(before, snapshot(&work));
            repack(&work, &archive, f, None, &mut Fixed(Resolution::Skip), &cancel).unwrap();
            // the archive now holds the change, and nothing was left beside it
            let again = t.path().join("again");
            unpack(&archive, &again, None, Limits::default(), &mut Fixed(Resolution::Skip), &cancel).unwrap();
            assert_eq!(fs::read_to_string(again.join("docs/new.txt")).unwrap(), "gamma");
            assert!(!again.join("b.txt").exists());
            assert!(fs::read_dir(t.path()).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().contains(".saving")));
            fs::remove_dir_all(t.path().join("work")).unwrap();
            fs::remove_dir_all(&again).unwrap();
            fs::remove_file(&archive).unwrap();
        }
    }

    #[test]
    fn read_only_kinds() {
        assert_eq!(writer_for(Format::Rar), None);
        assert_eq!(writer_for(Format::Gz), None);
        assert_eq!(writer_for(Format::Tar), None);
    }
}
