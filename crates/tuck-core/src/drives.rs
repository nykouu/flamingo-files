// SPDX-License-Identifier: GPL-3.0-or-later
//! Partitions worth showing as drives: real disks mounted outside the
//! system's own folders, such as a separate /home or a /data disk. GIO's
//! volume monitor hides partitions mounted from /etc/fstab, so this reads
//! the mount table directly.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Partition {
    pub device: String,
    pub mount: PathBuf,
}

/// System areas that aren't the user's storage.
const SYSTEM: &[&str] = &["/boot", "/efi", "/snap", "/var", "/usr", "/opt", "/tmp", "/proc", "/sys", "/dev", "/run", "/recovery"];

/// `/proc/mounts` escapes spaces and a few other bytes as `\NNN` (octal).
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)) {
            out.push((b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + (b[i + 3] - b'0'));
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parse a mount table (`/proc/self/mounts`) into the user's partitions,
/// excluding `/` (shown as Computer) and anything on the same disk as `/`.
pub fn user_partitions(table: &str) -> Vec<Partition> {
    let mut root_dev = None;
    let mut out: Vec<Partition> = Vec::new();
    for line in table.lines() {
        let mut f = line.split_whitespace();
        let (Some(dev), Some(mnt)) = (f.next(), f.next()) else { continue };
        let mount = PathBuf::from(unescape(mnt));
        if !dev.starts_with("/dev/") || dev.starts_with("/dev/loop") {
            continue;
        }
        if mount == Path::new("/") {
            root_dev = Some(dev.to_string());
            continue;
        }
        // /run/media holds removable disks, which GIO already shows.
        if SYSTEM.iter().any(|s| mount.starts_with(s)) {
            continue;
        }
        if out.iter().any(|p| p.device == dev) {
            continue;
        }
        out.push(Partition { device: dev.to_string(), mount });
    }
    out.retain(|p| Some(&p.device) != root_dev.as_ref());
    out
}

/// Disks mounted for the user in /run/media or /media (USB sticks, other
/// drives mounted from the sidebar), which GIO shows in the sidebar: read
/// here too, so a path on one is known before GIO has said them
pub fn removable_mounts(table: &str) -> Vec<Partition> {
    let mut out: Vec<Partition> = Vec::new();
    for line in table.lines() {
        let mut f = line.split_whitespace();
        let (Some(dev), Some(mnt)) = (f.next(), f.next()) else { continue };
        let mount = PathBuf::from(unescape(mnt));
        if dev.starts_with("/dev/") && (mount.starts_with("/run/media") || mount.starts_with("/media")) && !out.iter().any(|p| p.mount == mount) {
            out.push(Partition { device: dev.to_string(), mount });
        }
    }
    out
}

/// The user's partitions on this machine.
pub fn list() -> Vec<Partition> {
    std::fs::read_to_string("/proc/self/mounts").map(|t| user_partitions(&t)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_removable_mounts() {
        let t = "/dev/nvme0n1p2 / btrfs rw 0 0\n/dev/sda1 /run/media/u/e62d8abe-aa23 ext4 rw 0 0\ntmpfs /run/user/1000 tmpfs rw 0 0\n/dev/sdc1 /media/Stick\\040One vfat rw 0 0\n";
        let m = removable_mounts(t);
        assert_eq!(m.iter().map(|p| p.mount.to_string_lossy().into_owned()).collect::<Vec<_>>(), ["/run/media/u/e62d8abe-aa23", "/media/Stick One"]);
    }

    #[test]
    fn finds_a_separate_home_and_data_disk() {
        let table = "\
/dev/nvme0n1p2 / ext4 rw 0 0
/dev/nvme0n1p1 /boot/efi vfat rw 0 0
/dev/loop0 /snap/core24/2124 squashfs ro 0 0
tmpfs /tmp tmpfs rw 0 0
/dev/nvme0n1p3 /home ext4 rw 0 0
/dev/sdb1 /mnt/My\\040Data ext4 rw 0 0
/dev/sdc1 /run/media/u/USB vfat rw 0 0
/dev/sdb1 /srv/again ext4 rw 0 0
";
        let p = user_partitions(table);
        assert_eq!(
            p,
            vec![
                Partition { device: "/dev/nvme0n1p3".into(), mount: "/home".into() },
                Partition { device: "/dev/sdb1".into(), mount: "/mnt/My Data".into() },
            ]
        );
    }

    #[test]
    fn btrfs_subvolumes_on_the_system_disk_are_not_separate_drives() {
        let table = "/dev/nvme0n1p2 / btrfs rw,subvol=/@ 0 0\n/dev/nvme0n1p2 /home btrfs rw,subvol=/@home 0 0\n";
        assert!(user_partitions(table).is_empty());
    }
}

/// A device's file-system label, as udev names it in /dev/disk/by-label (what
/// Rename… sets through UDisks), or None when it has none
pub fn label(device: &str) -> Option<String> {
    let want = std::fs::canonicalize(device).ok()?;
    std::fs::read_dir("/dev/disk/by-label").ok()?.flatten().find_map(|e| {
        (std::fs::canonicalize(e.path()).ok()? == want).then(|| unescape_label(&e.file_name().to_string_lossy()))
    })
    .filter(|l| !l.trim().is_empty())
}

/// udev writes a label's spaces and the like as \xHH
fn unescape_label(s: &str) -> String {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1] == b'x'
            && let Ok(v) = u8::from_str_radix(&s[i + 2..i + 4], 16)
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

#[cfg(test)]
mod label_tests {
    #[test]
    fn labels_lose_udevs_escapes() {
        assert_eq!(super::unescape_label(r"My\x20Disk"), "My Disk");
        assert_eq!(super::unescape_label("Games"), "Games");
    }
}

/// What a drive is: its model and kind, from the kernel's sysfs
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hardware {
    /// "Samsung SSD 990 PRO 2TB"
    pub model: Option<String>,
    /// "Solid State Drive", "Hard Disk Drive", "USB Drive"…
    pub kind: Option<&'static str>,
}

/// The model and kind of the disk `device` ("/dev/sda1", a partition, or a
/// mapper device over one) is on
pub fn hardware(device: &str) -> Option<Hardware> {
    let name = std::fs::canonicalize(device).ok()?.file_name()?.to_string_lossy().into_owned();
    hardware_in(Path::new("/sys/class/block"), &name, 0)
}

fn hardware_in(class: &Path, name: &str, depth: u8) -> Option<Hardware> {
    let mut node = std::fs::canonicalize(class.join(name)).ok()?;
    // (a partition: its disk is the folder above it)
    if node.join("partition").exists() {
        node = node.parent()?.to_path_buf();
    }
    // (an encrypted or LVM device: the disk under it)
    if depth < 4
        && let Some(under) = std::fs::read_dir(node.join("slaves")).ok().and_then(|mut d| d.next()).and_then(|e| e.ok())
    {
        return hardware_in(class, &under.file_name().to_string_lossy(), depth + 1);
    }
    let read = |p: &str| std::fs::read_to_string(node.join(p)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let disk = node.file_name()?.to_string_lossy().into_owned();
    let vendor = read("device/vendor").filter(|v| !matches!(v.as_str(), "ATA" | "NVMe" | "Generic"));
    let model = read("device/model").map(|m| match vendor {
        Some(v) if !m.to_lowercase().starts_with(&v.to_lowercase()) => format!("{v} {m}"),
        _ => m,
    });
    let path = node.to_string_lossy().into_owned();
    let usb = path.contains("/usb");
    let rotational = read("queue/rotational").as_deref() == Some("1");
    let kind = if disk.starts_with("nvme") {
        Some("NVMe Solid State Drive")
    } else if disk.starts_with("mmcblk") {
        Some("Memory Card")
    } else if disk.starts_with("loop") {
        Some("Disk Image")
    } else if usb && read("removable").as_deref() == Some("1") {
        // (USB sticks often say they spin: not worth believing)
        Some("USB Drive")
    } else if rotational {
        Some(if usb { "External Hard Disk Drive" } else { "Hard Disk Drive" })
    } else if read("queue/rotational").is_some() {
        Some(if usb { "External Solid State Drive" } else { "Solid State Drive" })
    } else {
        None
    };
    Some(Hardware { model, kind })
}

#[cfg(test)]
mod hardware_tests {
    use super::*;

    #[test]
    fn reads_the_disk_under_a_partition() {
        let d = tempfile::tempdir().unwrap();
        let disk = d.path().join("devices/pci/nvme0n1");
        std::fs::create_dir_all(disk.join("nvme0n1p2")).unwrap();
        std::fs::write(disk.join("nvme0n1p2/partition"), "2").unwrap();
        std::fs::create_dir_all(disk.join("device")).unwrap();
        std::fs::create_dir_all(disk.join("queue")).unwrap();
        std::fs::write(disk.join("device/model"), "Samsung SSD 990 PRO 4TB\n").unwrap();
        std::fs::write(disk.join("queue/rotational"), "0\n").unwrap();
        let sda = d.path().join("devices/ata/sda");
        std::fs::create_dir_all(sda.join("sda1")).unwrap();
        std::fs::write(sda.join("sda1/partition"), "1").unwrap();
        std::fs::create_dir_all(sda.join("device")).unwrap();
        std::fs::create_dir_all(sda.join("queue")).unwrap();
        std::fs::write(sda.join("device/vendor"), "ATA     \n").unwrap();
        std::fs::write(sda.join("device/model"), "WDC WD40EFRX-68N\n").unwrap();
        std::fs::write(sda.join("queue/rotational"), "1\n").unwrap();
        let class = d.path().join("class");
        std::fs::create_dir_all(&class).unwrap();
        std::os::unix::fs::symlink(disk.join("nvme0n1p2"), class.join("nvme0n1p2")).unwrap();
        std::os::unix::fs::symlink(sda.join("sda1"), class.join("sda1")).unwrap();
        let n = hardware_in(&class, "nvme0n1p2", 0).unwrap();
        assert_eq!((n.model.as_deref(), n.kind), (Some("Samsung SSD 990 PRO 4TB"), Some("NVMe Solid State Drive")));
        let h = hardware_in(&class, "sda1", 0).unwrap();
        assert_eq!((h.model.as_deref(), h.kind), (Some("WDC WD40EFRX-68N"), Some("Hard Disk Drive")));
    }
}
