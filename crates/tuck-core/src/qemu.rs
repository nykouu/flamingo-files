// SPDX-License-Identifier: GPL-3.0-or-later
//! QEMU disk images (.qcow2, .qcow): opened, they start in QEMU, the image as
//! the machine's disk, as GNOME Boxes and virt-manager start one without
//! asking first. What is worked out here is the command; starting it is the
//! window's (crates/tuck/src/ops_ui.rs).

use std::path::{Path, PathBuf};

/// The kind shared-mime-info gives them (glob *.qcow2, *.qcow, magic «QFI\xfb»)
pub const MIME: &str = "application/x-qemu-disk";

/// The image's format, read from its header: «QFI\xfb», then the version
/// (big-endian): 1 is qcow, 2 and 3 are qcow2. None: not a QEMU image.
pub fn format_of_head(head: &[u8]) -> Option<&'static str> {
    if head.len() < 8 || &head[..4] != b"QFI\xfb" {
        return None;
    }
    match u32::from_be_bytes([head[4], head[5], head[6], head[7]]) {
        1 => Some("qcow"),
        2 | 3 => Some("qcow2"),
        _ => None,
    }
}

/// The image's format, if `p` is one (its header, whatever its name)
pub fn format_of(p: &Path) -> Option<&'static str> {
    use std::io::Read;
    let mut head = [0u8; 8];
    std::fs::File::open(p).ok()?.read_exact(&mut head).ok()?;
    format_of_head(&head)
}

/// What the machine is given: its memory and processors, from this computer's
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Machine {
    /// MiB
    pub memory: u64,
    pub cpus: usize,
    /// KVM can be used (/dev/kvm opens for writing)
    pub kvm: bool,
}

impl Machine {
    /// Half the memory, from 1 to 4 GiB; half the processors, from 1 to 4
    pub fn here() -> Machine {
        let total = std::fs::read_to_string("/proc/meminfo").ok().and_then(|m| mem_total_mib(&m)).unwrap_or(4096);
        let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        let kvm = std::fs::OpenOptions::new().read(true).write(true).open("/dev/kvm").is_ok();
        Machine { memory: (total / 2).clamp(1024, 4096), cpus: (cpus / 2).clamp(1, 4), kvm }
    }
}

fn mem_total_mib(meminfo: &str) -> Option<u64> {
    let line = meminfo.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb / 1024)
}

/// QEMU's program for this computer's architecture
pub fn program() -> String {
    format!("qemu-system-{}", std::env::consts::ARCH)
}

/// Where QEMU's program is, if it is installed
pub fn find_program() -> Option<PathBuf> {
    let name = program();
    std::env::var_os("PATH")?.to_str()?.split(':').map(|d| Path::new(d).join(&name)).find(|p| p.is_file())
}

/// The arguments after the program: the image as the disk (in the bus every
/// system has a driver for, so Windows images start too), a USB tablet so the
/// pointer is not caught in the window, user networking, and the file's name
/// as the window's title.
pub fn args(image: &Path, format: &str, m: Machine, arch: &str) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    // (a comma in a value is written twice: QEMU's own way of quoting it)
    let name = image.file_name().map(|n| n.to_string_lossy().replace(',', ",,")).unwrap_or_default();
    a.extend(["-name".into(), name]);
    match arch {
        "x86_64" => a.extend(["-machine".into(), "q35".into()]),
        "aarch64" => a.extend(["-machine".into(), "virt".into()]),
        _ => {}
    }
    if m.kvm {
        a.extend(["-accel".into(), "kvm".into(), "-cpu".into(), "host".into()]);
    } else {
        a.extend(["-accel".into(), "tcg".into()]);
        if arch == "aarch64" {
            a.extend(["-cpu".into(), "max".into()]);
        }
    }
    a.extend(["-m".into(), format!("{}M", m.memory), "-smp".into(), m.cpus.to_string()]);
    let file = image.to_string_lossy().replace(',', ",,");
    let iface = if arch == "aarch64" { ",if=virtio" } else { "" };
    a.extend(["-drive".into(), format!("file={file},format={format}{iface}")]);
    a.extend(["-device".into(), "qemu-xhci".into(), "-device".into(), "usb-tablet".into()]);
    a.extend(["-nic".into(), "user".into()]);
    if arch == "aarch64" {
        a.extend(["-device".into(), "virtio-gpu-pci".into()]);
        if let Some(fw) = aarch64_firmware() {
            a.extend(["-bios".into(), fw.to_string_lossy().into_owned()]);
        }
    }
    a
}

/// An ARM machine starts from UEFI: the firmware where the systems put it
fn aarch64_firmware() -> Option<PathBuf> {
    ["/usr/share/edk2/aarch64/QEMU_EFI.fd", "/usr/share/AAVMF/AAVMF_CODE.fd", "/usr/share/qemu-efi-aarch64/QEMU_EFI.fd", "/usr/share/qemu/edk2-aarch64-code.fd"]
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header() {
        assert_eq!(format_of_head(b"QFI\xfb\0\0\0\x03rest"), Some("qcow2"));
        assert_eq!(format_of_head(b"QFI\xfb\0\0\0\x02"), Some("qcow2"));
        assert_eq!(format_of_head(b"QFI\xfb\0\0\0\x01"), Some("qcow"));
        assert_eq!(format_of_head(b"QFI\xfb\0\0\0\x09"), None);
        assert_eq!(format_of_head(b"PK\x03\x04abcd"), None);
        assert_eq!(format_of_head(b"QFI"), None);
    }

    #[test]
    fn command() {
        let m = Machine { memory: 4096, cpus: 4, kvm: true };
        let a = args(Path::new("/vm/my,disk.qcow2"), "qcow2", m, "x86_64");
        let s = a.join(" ");
        assert!(s.contains("-accel kvm -cpu host"));
        assert!(s.contains("-machine q35"));
        assert!(s.contains("-m 4096M -smp 4"));
        assert!(a.contains(&"file=/vm/my,,disk.qcow2,format=qcow2".to_string()));
        assert!(s.contains("-name my,,disk.qcow2"));
        let a = args(Path::new("/vm/a.qcow2"), "qcow2", Machine { kvm: false, ..m }, "x86_64");
        assert!(a.join(" ").contains("-accel tcg"));
        assert!(!a.join(" ").contains("host"));
    }

    #[test]
    fn memory() {
        assert_eq!(mem_total_mib("MemTotal:       32768000 kB\nMemFree: 1 kB\n"), Some(32000));
        assert_eq!(mem_total_mib("nothing"), None);
    }
}
