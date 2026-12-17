// SPDX-License-Identifier: GPL-3.0-or-later
//! Folder sizes for the Details view and the information panel: the bytes
//! of the files under a folder, staying on its file system (a drive mounted
//! inside it is not counted, as Dolphin's folder sizes), and what kind of
//! file system a folder is on (network shares are measured only if asked).

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::ops::Cancel;

/// Bytes of the files under `path` (their length, as the Size column shows
/// a file's), not following links or leaving its file system. None if
/// cancelled.
pub fn measure(path: &Path, cancel: &Cancel) -> Option<u64> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_dir() {
        return Some(meta.len());
    }
    let dev = meta.dev();
    let mut bytes = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            if cancel.is_cancelled() {
                return None;
            }
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                if m.dev() == dev {
                    stack.push(e.path());
                }
            } else if m.is_file() {
                bytes += m.len();
            }
        }
    }
    Some(bytes)
}

/// What a folder is on, for deciding whether to measure it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Local,
    /// A network share (NFS, SMB, SSHFS, GVfs's remote folders…)
    Network,
    /// The kernel's own folders (/proc, /sys…): never measured
    Virtual,
}

const NETWORK: &[&str] = &[
    "nfs", "nfs4", "cifs", "smb3", "smbfs", "sshfs", "fuse.sshfs", "9p", "afs", "ceph", "glusterfs",
    "fuse.glusterfs", "davfs", "fuse.davfs2", "fuse.rclone", "fuse.gvfsd-fuse", "fuse.s3fs", "lustre", "ncpfs",
];
const VIRTUAL: &[&str] = &[
    "proc", "sysfs", "devtmpfs", "devpts", "cgroup", "cgroup2", "debugfs", "tracefs", "securityfs", "pstore",
    "bpf", "configfs", "fusectl", "mqueue", "hugetlbfs", "efivarfs", "binfmt_misc", "autofs", "rpc_pipefs",
    "nsfs",
];

/// Is a GVfs mount a server's? (A phone, a camera, an opened archive or an
/// audio disc is one of GVfs's too, and none of these.)
pub fn is_network_uri(uri: &str) -> bool {
    let scheme = uri.split(':').next().unwrap_or("");
    !matches!(scheme, "" | "file" | "mtp" | "gphoto2" | "afc" | "archive" | "cdda" | "burn" | "admin" | "trash" | "recent" | "computer")
}

/// (mount point, type) of each mount, from a mounts table's text
pub fn parse_mounts(table: &str) -> Vec<(PathBuf, String)> {
    table
        .lines()
        .filter_map(|l| {
            let mut f = l.split(' ');
            let _dev = f.next()?;
            let at = f.next()?;
            let ty = f.next()?;
            Some((PathBuf::from(unescape(at)), ty.to_string()))
        })
        .collect()
}

/// The mounts table writes spaces and the like in octal (\040)
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 4 <= b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 4], 8)
        {
            out.push(v);
            i += 4;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What `path` is on, given the mounts (the deepest mount point holding it)
pub fn place_in(path: &Path, mounts: &[(PathBuf, String)]) -> Place {
    // (GVfs's FUSE folder: SMB, SFTP, FTP, WebDAV… shares)
    if path.components().any(|c| c.as_os_str() == "gvfs") && path.starts_with("/run/user") {
        return Place::Network;
    }
    let ty = mounts
        .iter()
        .filter(|(at, _)| path.starts_with(at))
        .max_by_key(|(at, _)| at.components().count())
        .map(|(_, t)| t.as_str())
        .unwrap_or("");
    if NETWORK.contains(&ty) {
        Place::Network
    } else if VIRTUAL.contains(&ty) {
        Place::Virtual
    } else {
        Place::Local
    }
}

/// What `path` is on, from this system's mounts
pub fn place(path: &Path) -> Place {
    let table = fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    place_in(path, &parse_mounts(&table))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places() {
        let m = parse_mounts(
            "/dev/nvme0n1p2 / btrfs rw 0 0\nproc /proc proc rw 0 0\n//nas/share /mnt/my\\040share cifs rw 0 0\nnas:/x /mnt/nfs nfs4 rw 0 0\n",
        );
        assert_eq!(place_in(Path::new("/home/a"), &m), Place::Local);
        assert_eq!(place_in(Path::new("/proc/1"), &m), Place::Virtual);
        assert_eq!(place_in(Path::new("/mnt/my share/docs"), &m), Place::Network);
        assert_eq!(place_in(Path::new("/mnt/nfs"), &m), Place::Network);
        assert_eq!(place_in(Path::new("/run/user/1000/gvfs/smb-share:server=nas,share=x"), &m), Place::Network);
    }

    #[test]
    fn network_uris() {
        for u in ["smb://nas/share", "nfs://nas/x", "sftp://me@host/", "davs://host/dav", "google-drive://a@b/"] {
            assert!(is_network_uri(u), "{u}");
        }
        for u in ["mtp://phone/", "gphoto2://camera/", "archive://x/", "file:///mnt"] {
            assert!(!is_network_uri(u), "{u}");
        }
    }

    #[test]
    fn measures_one_file_system() {
        let d = std::env::temp_dir().join(format!("tuck-dirsize-{}", std::process::id()));
        fs::create_dir_all(d.join("a/b")).unwrap();
        fs::write(d.join("x"), b"12345").unwrap();
        fs::write(d.join("a/b/y"), b"123").unwrap();
        std::os::unix::fs::symlink("x", d.join("link")).unwrap();
        assert_eq!(measure(&d, &Cancel::new()), Some(8));
        let c = Cancel::new();
        c.cancel();
        assert_eq!(measure(&d, &c), None);
        fs::remove_dir_all(&d).unwrap();
    }
}
