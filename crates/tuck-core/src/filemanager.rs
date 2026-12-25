// SPDX-License-Identifier: GPL-3.0-or-later
//! "Show in folder" in other apps (a browser's downloads): they ask the bus
//! for org.freedesktop.FileManager1, and the bus starts whichever program's
//! service file it finds for that name. Dolphin and Nautilus both install
//! one, and being the default file manager changes nothing there; a file in
//! the user's own folder comes before the system's, so while Flamingo Files
//! is the default one is kept there.

use std::path::{Path, PathBuf};

pub const BUS_NAME: &str = "org.freedesktop.FileManager1";
/// First line of the file Flamingo Files writes: only such a one is changed.
const MARK: &str = "# Made by Flamingo Files while it is the default file manager.";

fn service_file(data_home: &Path) -> PathBuf {
    data_home.join("dbus-1/services").join(format!("{BUS_NAME}.service"))
}

/// Writes (`on`) or takes away the user's service file, starting `exe`.
/// Whether anything changed; a file of somebody else's is left alone.
pub fn set_service(data_home: &Path, exe: &Path, on: bool) -> std::io::Result<bool> {
    let file = service_file(data_home);
    let old = std::fs::read_to_string(&file).ok();
    if old.as_ref().is_some_and(|t| !t.starts_with(MARK)) {
        return Ok(false);
    }
    if !on {
        return if old.is_some() { std::fs::remove_file(&file).map(|_| true) } else { Ok(false) };
    }
    // (a path with spaces in quotes, as D-Bus's Exec takes them)
    let text = format!("{}\n[D-BUS Service]\nName={}\nExec=\"{}\" --service\n", MARK, BUS_NAME, exe.display());
    if old.as_ref() == Some(&text) {
        return Ok(false);
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&file, text).map(|_| true)
}

/// Items to show, by the folder they are in, in the order they came
pub fn by_folder<F: PartialEq, N>(items: Vec<(F, N)>) -> Vec<(F, Vec<N>)> {
    let mut out: Vec<(F, Vec<N>)> = Vec::new();
    for (folder, name) in items {
        match out.iter_mut().find(|(f, _)| *f == folder) {
            Some((_, names)) => names.push(name),
            None => out.push((folder, vec![name])),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_file_kept() {
        let d = tempfile::tempdir().unwrap();
        let f = service_file(d.path());
        assert!(!set_service(d.path(), Path::new("/usr/bin/ff"), false).unwrap());
        assert!(set_service(d.path(), Path::new("/usr/bin/ff"), true).unwrap());
        assert!(std::fs::read_to_string(&f).unwrap().contains("Name=org.freedesktop.FileManager1\nExec=\"/usr/bin/ff\" --service\n"));
        assert!(!set_service(d.path(), Path::new("/usr/bin/ff"), true).unwrap());
        assert!(set_service(d.path(), Path::new("/usr/bin/ff"), false).unwrap() && !f.exists());
        std::fs::write(&f, "[D-BUS Service]\n").unwrap();
        assert!(!set_service(d.path(), Path::new("/usr/bin/ff"), true).unwrap());
        assert!(!set_service(d.path(), Path::new("/usr/bin/ff"), false).unwrap() && f.exists());
    }

    #[test]
    fn folders() {
        assert_eq!(by_folder(vec![("a", 1), ("b", 2), ("a", 3)]), vec![("a", vec![1, 3]), ("b", vec![2])]);
    }
}
