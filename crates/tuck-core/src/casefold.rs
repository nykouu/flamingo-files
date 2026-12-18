//! Case-insensitive folders and formatting choices.
//!
//! Linux's ext4 and F2FS can treat a folder's names without regard to case
//! ("Photo.JPG" and "photo.jpg" the same name) when the file system was made
//! with the casefold feature: each folder then has a flag of its own
//! (`chattr +F`, FS_CASEFOLD_FL), set or cleared only while it is empty, by
//! its owner. This reads and sets that flag (FS_IOC_GETFLAGS /
//! FS_IOC_SETFLAGS), says which file systems can have it, and gives the
//! mkfs arguments that make a file system with the feature (for UDisks's
//! Block.Format `mkfs-args`).

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// ext4's (and ext2/3's) and F2FS's magic numbers (statfs f_type)
const EXT4_SUPER_MAGIC: i64 = 0xEF53;
const F2FS_SUPER_MAGIC: i64 = 0xF2F5_2010;
/// FS_CASEFOLD_FL (linux/fs.h)
const FS_CASEFOLD_FL: libc::c_int = 0x4000_0000;
/// _IOR('f', 1, long) and _IOW('f', 2, long), as the kernel numbers them on
/// 64-bit machines (the value passed is an int all the same)
#[cfg(target_pointer_width = "64")]
const FS_IOC_GETFLAGS: libc::c_ulong = 0x8008_6601;
#[cfg(target_pointer_width = "64")]
const FS_IOC_SETFLAGS: libc::c_ulong = 0x4008_6602;
#[cfg(target_pointer_width = "32")]
const FS_IOC_GETFLAGS: libc::c_ulong = 0x8004_6601;
#[cfg(target_pointer_width = "32")]
const FS_IOC_SETFLAGS: libc::c_ulong = 0x4004_6602;

/// A file system that can have case-insensitive folders, when it was made so
pub fn can_casefold(path: &Path) -> bool {
    let Ok(c) = CString::new(path.as_os_str().as_bytes()) else { return false };
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return false;
    }
    let t = st.f_type as i64;
    t == EXT4_SUPER_MAGIC || t == F2FS_SUPER_MAGIC
}

fn open_dir(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(path)
}

/// The folder's own flag: its names case-insensitive
pub fn is_casefolded(path: &Path) -> bool {
    use std::os::fd::AsRawFd;
    let Ok(f) = open_dir(path) else { return false };
    let mut flags: libc::c_int = 0;
    let r = unsafe { libc::ioctl(f.as_raw_fd(), FS_IOC_GETFLAGS as _, &mut flags) };
    r == 0 && flags & FS_CASEFOLD_FL != 0
}

/// Why the flag could not be changed, in a person's words
#[derive(Debug, PartialEq)]
pub enum CasefoldError {
    /// Something is in it: the kernel changes it only while it is empty
    NotEmpty,
    /// Not its owner
    NotOwner,
    /// The file system was made without the feature (or is not one that has it)
    Unsupported,
    Other(String),
}

impl std::fmt::Display for CasefoldError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CasefoldError::NotEmpty => write!(f, "Only an empty folder can change this"),
            CasefoldError::NotOwner => write!(f, "Only the folder's owner can change this"),
            CasefoldError::Unsupported => write!(f, "This drive was formatted without case-insensitive folders"),
            CasefoldError::Other(e) => write!(f, "{e}"),
        }
    }
}

/// Sets or clears the folder's flag
pub fn set_casefold(path: &Path, on: bool) -> Result<(), CasefoldError> {
    use std::os::fd::AsRawFd;
    let f = open_dir(path).map_err(|e| CasefoldError::Other(e.to_string()))?;
    let mut flags: libc::c_int = 0;
    if unsafe { libc::ioctl(f.as_raw_fd(), FS_IOC_GETFLAGS as _, &mut flags) } != 0 {
        return Err(errno_error());
    }
    let want = if on { flags | FS_CASEFOLD_FL } else { flags & !FS_CASEFOLD_FL };
    if want == flags {
        return Ok(());
    }
    if unsafe { libc::ioctl(f.as_raw_fd(), FS_IOC_SETFLAGS as _, &want) } != 0 {
        return Err(errno_error());
    }
    Ok(())
}

fn errno_error() -> CasefoldError {
    let e = std::io::Error::last_os_error();
    match e.raw_os_error() {
        Some(libc::ENOTEMPTY) => CasefoldError::NotEmpty,
        Some(libc::EPERM) | Some(libc::EACCES) => CasefoldError::NotOwner,
        Some(libc::EOPNOTSUPP) | Some(libc::ENOTTY) | Some(libc::EINVAL) => CasefoldError::Unsupported,
        _ => CasefoldError::Other(e.to_string()),
    }
}

/// A file system Format can make: UDisks's name for it, the name shown,
/// and whether it can have case-insensitive folders
pub struct FsChoice {
    pub udisks: &'static str,
    pub label: &'static str,
    pub casefold: bool,
    /// The longest name (label) it keeps
    pub label_max: usize,
}

/// In the order Format lists them (GNOME Disks's, with Linux's own first)
pub const FS_CHOICES: &[FsChoice] = &[
    FsChoice { udisks: "ext4", label: "Ext4 (Linux)", casefold: true, label_max: 16 },
    FsChoice { udisks: "btrfs", label: "Btrfs (Linux)", casefold: false, label_max: 255 },
    FsChoice { udisks: "f2fs", label: "F2FS (Linux, flash drives)", casefold: true, label_max: 512 },
    FsChoice { udisks: "xfs", label: "XFS (Linux)", casefold: false, label_max: 12 },
    FsChoice { udisks: "exfat", label: "exFAT (all systems)", casefold: false, label_max: 15 },
    FsChoice { udisks: "ntfs", label: "NTFS (Windows)", casefold: false, label_max: 128 },
    FsChoice { udisks: "vfat", label: "FAT32 (all systems, small files)", casefold: false, label_max: 11 },
];

/// mkfs's extra arguments for case-insensitive folders (UDisks's `mkfs-args`)
pub fn casefold_args(udisks: &str) -> Vec<&'static str> {
    match udisks {
        "ext4" => vec!["-O", "casefold", "-E", "encoding=utf8"],
        "f2fs" => vec!["-O", "extra_attr,inode_checksum,sb_checksum,casefold", "-C", "utf8"],
        _ => vec![],
    }
}

/// The places a running system lives on: a drive mounted at one of them is
/// never offered for formatting
pub const SYSTEM_MOUNTS: &[&str] = &["/", "/boot", "/boot/efi", "/efi", "/home", "/usr", "/var", "/opt", "/srv", "/nix", "/gnu"];

/// The device is mounted where the system lives (/proc/self/mounts' lines,
/// given), or is in use as swap
pub fn is_system_device(device: &str, mounts: &str, swaps: &str) -> bool {
    let canon = |d: &str| std::fs::canonicalize(d).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| d.to_string());
    let dev = canon(device);
    let unescape = |s: &str| s.replace("\\040", " ").replace("\\011", "\t").replace("\\134", "\\");
    mounts.lines().any(|l| {
        let mut f = l.split_whitespace();
        let (Some(src), Some(at)) = (f.next(), f.next()) else { return false };
        src.starts_with('/') && canon(src) == dev && SYSTEM_MOUNTS.contains(&unescape(at).as_str())
    }) || swaps.lines().skip(1).any(|l| l.split_whitespace().next().is_some_and(|s| canon(s) == dev))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_devices() {
        let mounts = "/dev/sda2 / btrfs rw 0 0\n/dev/sda1 /boot/efi vfat rw 0 0\n/dev/sdb1 /run/media/me/Stick exfat rw 0 0\n/dev/sdc1 /mnt/My\\040Drive ext4 rw 0 0\n";
        let swaps = "Filename\tType\tSize\tUsed\tPriority\n/dev/sdd2 partition 8388604 0 -2\n";
        assert!(is_system_device("/dev/sda2", mounts, swaps));
        assert!(is_system_device("/dev/sda1", mounts, swaps));
        assert!(!is_system_device("/dev/sdb1", mounts, swaps));
        assert!(!is_system_device("/dev/sdc1", mounts, swaps));
        assert!(is_system_device("/dev/sdd2", mounts, swaps));
        assert!(!is_system_device("/dev/sde1", mounts, swaps));
    }

    #[test]
    fn choices_and_args() {
        assert!(FS_CHOICES.iter().filter(|c| c.casefold).all(|c| !casefold_args(c.udisks).is_empty()));
        assert!(FS_CHOICES.iter().filter(|c| !c.casefold).all(|c| casefold_args(c.udisks).is_empty()));
        assert_eq!(casefold_args("ext4"), vec!["-O", "casefold", "-E", "encoding=utf8"]);
    }

    #[test]
    fn flag_on_this_machine() {
        // (whatever the file system here: reading never fails loudly, and a
        // folder that is not empty is never changed)
        let d = std::env::temp_dir().join(format!("tuck-casefold-{}", std::process::id()));
        std::fs::create_dir_all(d.join("x")).unwrap();
        let before = is_casefolded(&d);
        let r = set_casefold(&d, !before);
        assert!(r.is_err(), "a folder with something in it was changed");
        assert_eq!(is_casefolded(&d), before, "a folder with something in it changed");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
