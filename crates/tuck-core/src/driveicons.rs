// SPDX-License-Identifier: GPL-3.0-or-later
//! A drive's own symbol in the sidebar (its menu's Change Icon…), kept in
//! Flamingo Files' drive-icons.json. A drive is known by its file system's
//! UUID, so the symbol follows it to another port or another /dev name; a
//! drive without one by where it is mounted, a server by its address.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn file() -> PathBuf {
    crate::paths::config_dir().join("drive-icons.json")
}

/// Every drive's symbol, by key
pub fn load() -> BTreeMap<String, String> {
    load_from(&file())
}

fn load_from(f: &Path) -> BTreeMap<String, String> {
    std::fs::read_to_string(f).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Sets a drive's symbol (None: back to its own icon)
pub fn set(key: &str, icon: Option<&str>) -> std::io::Result<()> {
    set_in(&file(), key, icon)
}

fn set_in(f: &Path, key: &str, icon: Option<&str>) -> std::io::Result<()> {
    let mut all = load_from(f);
    match icon {
        Some(i) => all.insert(key.to_string(), i.to_string()),
        None => all.remove(key),
    };
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    let text = serde_json::to_string_pretty(&all).map_err(std::io::Error::other)?;
    let tmp = f.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, f)
}

/// The key of a drive: its UUID (given, or found for its /dev device in
/// /dev/disk/by-uuid), else its mount point, else its address (a server's)
pub fn key(uuid: Option<&str>, device: Option<&str>, mount: Option<&Path>, uri: Option<&str>) -> Option<String> {
    let uuid = uuid.filter(|u| !u.is_empty()).map(str::to_string).or_else(|| device.and_then(|d| uuid_of(Path::new("/dev/disk/by-uuid"), d)));
    uuid.map(|u| format!("uuid:{u}"))
        .or_else(|| mount.map(|m| format!("mount:{}", m.display())))
        .or_else(|| uri.map(|u| format!("uri:{}", u.trim_end_matches('/'))))
}

/// The UUID whose link in `dir` leads to `device`
fn uuid_of(dir: &Path, device: &str) -> Option<String> {
    let dev = std::fs::canonicalize(device).ok()?;
    std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        (std::fs::canonicalize(e.path()).ok()? == dev).then(|| e.file_name().to_string_lossy().into_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_store() {
        let d = tempfile::tempdir().unwrap();
        let by = d.path().join("by-uuid");
        std::fs::create_dir(&by).unwrap();
        let dev = d.path().join("sdb1");
        std::fs::write(&dev, "").unwrap();
        std::os::unix::fs::symlink(&dev, by.join("1234-ABCD")).unwrap();
        assert_eq!(uuid_of(&by, dev.to_str().unwrap()).as_deref(), Some("1234-ABCD"));
        assert_eq!(key(Some("AB-12"), None, None, None).as_deref(), Some("uuid:AB-12"));
        assert_eq!(key(None, None, Some(Path::new("/mnt/data")), None).as_deref(), Some("mount:/mnt/data"));
        assert_eq!(key(Some(""), None, None, Some("smb://nas/share/")).as_deref(), Some("uri:smb://nas/share"));
        assert_eq!(key(None, None, None, None), None);

        let f = d.path().join("cfg").join("drive-icons.json");
        set_in(&f, "uuid:AB-12", Some("tabler-device-gamepad-symbolic")).unwrap();
        set_in(&f, "mount:/mnt/data", Some("tabler-database-symbolic")).unwrap();
        set_in(&f, "mount:/mnt/data", None).unwrap();
        let all = load_from(&f);
        assert_eq!(all.len(), 1);
        assert_eq!(all["uuid:AB-12"], "tabler-device-gamepad-symbolic");
    }
}
