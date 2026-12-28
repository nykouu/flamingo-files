// SPDX-License-Identifier: GPL-3.0-or-later
//! An installer's details: what it installs, which version, for which
//! processor, who made it, its licence, its homepage and how much room it
//! takes. Read from the package's own description, never by running it:
//! a Debian package's `control`, an RPM's header, an Arch package's
//! `.PKGINFO`, an AppImage's desktop entry, a Flatpak reference's keys and
//! a Windows program's version information (its PE resources).

use crate::i18n::t;
use crate::install::{self, FileType};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use super::{Section, count};

/// The kinds by name (an Arch package is `NAME.pkg.tar.zst` and its kin)
pub(crate) fn is_installer(p: &Path) -> bool {
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    is_arch_package(&name)
        || matches!(super::ext_of(p).as_str(), "deb" | "rpm" | "appimage" | "flatpakref" | "exe")
}

fn is_arch_package(name: &str) -> bool {
    name.contains(".pkg.tar")
}

pub fn read(p: &Path) -> Option<Section> {
    let name = p.file_name()?.to_string_lossy().to_lowercase();
    let mut s = Section::new(t("Installer"));
    if is_arch_package(&name) {
        arch(p, &mut s)?;
        return s.some();
    }
    match install::file_type(p) {
        FileType::Deb => deb(p, &mut s)?,
        FileType::Rpm => rpm(p, &mut s)?,
        FileType::AppImage => appimage(p, &mut s),
        FileType::FlatpakRef => flatpakref(p, &mut s)?,
        FileType::Windows if super::ext_of(p) == "exe" => windows(p, &mut s)?,
        _ => return None,
    }
    s.some()
}

/// A homepage row, with its link
fn homepage(s: &mut Section, url: &str) {
    let url = url.trim();
    if url.starts_with("http://") || url.starts_with("https://") {
        s.row(t("Homepage"), url);
        s.links.push((t("Homepage"), url.to_string()));
    }
}

fn dependencies(s: &mut Section, n: usize) {
    if n > 0 {
        s.row(t("Needs"), count(n, t("other package"), t("other packages")));
    }
}

// ------------------------------------------------------------------ Debian

/// "Key: value" lines with indented continuations (Debian's control file)
fn rfc822(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if line.starts_with([' ', '\t']) {
            if let Some(last) = out.last_mut() {
                last.1.push('\n');
                last.1.push_str(line.trim());
            }
        } else if let Some((k, v)) = line.split_once(':') {
            out.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    out
}

fn deb(p: &Path, s: &mut Section) -> Option<()> {
    let mut f = BufReader::new(File::open(p).ok()?);
    let mut magic = [0u8; 8];
    f.read_exact(&mut magic).ok()?;
    // (the ar archive's members, to control.tar.*)
    let control = loop {
        let mut h = [0u8; 60];
        f.read_exact(&mut h).ok()?;
        let name = String::from_utf8_lossy(&h[..16]).trim().trim_end_matches('/').to_string();
        let size: u64 = String::from_utf8_lossy(&h[48..58]).trim().parse().ok()?;
        if name.starts_with("control.tar") {
            let mut raw = Vec::new();
            (&mut f).take(size.min(64 << 20)).read_to_end(&mut raw).ok()?;
            break unpack_member(&name, raw)?;
        }
        f.seek(SeekFrom::Current((size + size % 2) as i64)).ok()?;
    };
    let fields = rfc822(&control);
    let get = |k: &str| fields.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str());
    s.row(t("Type"), FileType::Deb.label());
    s.row(t("Name"), get("Package").unwrap_or_default());
    s.row(t("Version"), get("Version").unwrap_or_default());
    s.row(t("Architecture"), arch_name(get("Architecture").unwrap_or_default()));
    if let Some(d) = get("Description") {
        s.row(t("Description"), d.lines().next().unwrap_or(d));
    }
    s.row(t("Maintainer"), get("Maintainer").unwrap_or_default());
    s.row(t("Section"), get("Section").unwrap_or_default());
    if let Some(k) = get("Installed-Size").and_then(|v| v.parse::<u64>().ok()) {
        s.row(t("Installed size"), crate::format::size(k * 1024));
    }
    dependencies(s, get("Depends").map(|d| d.split(',').filter(|x| !x.trim().is_empty()).count()).unwrap_or(0));
    homepage(s, get("Homepage").unwrap_or_default());
    Some(())
}

/// control.tar(.gz|.xz|.zst)'s `control` file
fn unpack_member(name: &str, raw: Vec<u8>) -> Option<String> {
    let r: Box<dyn Read> = if name.ends_with(".gz") {
        Box::new(flate2::read::GzDecoder::new(std::io::Cursor::new(raw)))
    } else if name.ends_with(".xz") {
        Box::new(liblzma::read::XzDecoder::new_multi_decoder(std::io::Cursor::new(raw)))
    } else if name.ends_with(".zst") {
        Box::new(zstd::stream::read::Decoder::new(std::io::Cursor::new(raw)).ok()?)
    } else {
        Box::new(std::io::Cursor::new(raw))
    };
    tar_file(r, &["control", "./control"])
}

/// One small file out of a tar stream, by its name
fn tar_file(r: Box<dyn Read>, names: &[&str]) -> Option<String> {
    let mut a = tar::Archive::new(r);
    for e in a.entries().ok()?.take(64) {
        let mut e = e.ok()?;
        let path = String::from_utf8_lossy(&e.path_bytes()).into_owned();
        if names.contains(&path.as_str()) {
            let mut text = String::new();
            (&mut e).take(1 << 20).read_to_string(&mut text).ok()?;
            return Some(text);
        }
    }
    None
}

// ------------------------------------------------------------------ RPM

/// An RPM header's tags and where its store is: (tag, type, offset,
/// count) and the store's bytes
struct RpmHeader {
    index: Vec<(u32, u32, u32, u32)>,
    store: Vec<u8>,
}

impl RpmHeader {
    fn read(f: &mut impl Read) -> Option<(Self, u64)> {
        let mut h = [0u8; 16];
        f.read_exact(&mut h).ok()?;
        if h[..3] != [0x8e, 0xad, 0xe8] {
            return None;
        }
        let n = u32::from_be_bytes(h[8..12].try_into().ok()?) as usize;
        let size = u32::from_be_bytes(h[12..16].try_into().ok()?) as usize;
        if n > 100_000 || size > 64 << 20 {
            return None;
        }
        let mut idx = vec![0u8; n * 16];
        f.read_exact(&mut idx).ok()?;
        let mut store = vec![0u8; size];
        f.read_exact(&mut store).ok()?;
        let be = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        let index = idx.chunks(16).map(|c| (be(&c[0..]), be(&c[4..]), be(&c[8..]), be(&c[12..]))).collect();
        Some((RpmHeader { index, store }, (16 + n * 16 + size) as u64))
    }

    fn entry(&self, tag: u32) -> Option<(u32, usize, u32)> {
        self.index.iter().find(|e| e.0 == tag).map(|e| (e.1, e.2 as usize, e.3))
    }

    fn text(&self, tag: u32) -> Option<String> {
        let (ty, at, _) = self.entry(tag)?;
        // (STRING, STRING_ARRAY, I18NSTRING: the first)
        if !matches!(ty, 6 | 8 | 9) {
            return None;
        }
        let rest = self.store.get(at..)?;
        let end = rest.iter().position(|&b| b == 0)?;
        Some(String::from_utf8_lossy(&rest[..end]).into_owned()).filter(|v| !v.is_empty())
    }

    fn int(&self, tag: u32) -> Option<u64> {
        let (ty, at, _) = self.entry(tag)?;
        let b = self.store.get(at..)?;
        match ty {
            4 => Some(u32::from_be_bytes(b.get(..4)?.try_into().ok()?) as u64),
            5 => Some(u64::from_be_bytes(b.get(..8)?.try_into().ok()?)),
            _ => None,
        }
    }

    fn count(&self, tag: u32) -> usize {
        self.entry(tag).map(|e| e.2 as usize).unwrap_or(0)
    }
}

fn rpm(p: &Path, s: &mut Section) -> Option<()> {
    let mut f = BufReader::new(File::open(p).ok()?);
    // (the lead, then the signature header, padded to 8)
    f.seek(SeekFrom::Start(96)).ok()?;
    let (_, sig) = RpmHeader::read(&mut f)?;
    let pad = (8 - sig % 8) % 8;
    f.seek(SeekFrom::Current(pad as i64)).ok()?;
    let (h, _) = RpmHeader::read(&mut f)?;
    s.row(t("Type"), FileType::Rpm.label());
    s.row(t("Name"), h.text(1000).unwrap_or_default());
    let version = match (h.text(1001), h.text(1002)) {
        (Some(v), Some(r)) => format!("{v}-{r}"),
        (Some(v), None) => v,
        _ => String::new(),
    };
    s.row(t("Version"), version);
    s.row(t("Architecture"), arch_name(&h.text(1022).unwrap_or_default()));
    s.row(t("Description"), h.text(1004).unwrap_or_default());
    s.row(t("Publisher"), h.text(1011).unwrap_or_default());
    s.row(t("Packager"), h.text(1015).unwrap_or_default());
    s.row(t("License"), h.text(1014).unwrap_or_default());
    if let Some(size) = h.int(1009) {
        s.row(t("Installed size"), crate::format::size(size));
    }
    if let Some(when) = h.int(1006) {
        s.row(t("Built"), crate::format::date_full(when as i64));
    }
    // (rpmlib's own needs are not packages)
    let needs = h.count(1049).saturating_sub(4);
    dependencies(s, needs);
    homepage(s, &h.text(1020).unwrap_or_default());
    Some(())
}

// ------------------------------------------------------------------ Arch

fn arch(p: &Path, s: &mut Section) -> Option<()> {
    let name = p.file_name()?.to_string_lossy().to_lowercase();
    let f = BufReader::new(File::open(p).ok()?);
    let r: Box<dyn Read> = if name.ends_with(".zst") {
        Box::new(zstd::stream::read::Decoder::with_buffer(f).ok()?)
    } else if name.ends_with(".xz") {
        Box::new(liblzma::read::XzDecoder::new_multi_decoder(f))
    } else if name.ends_with(".gz") {
        Box::new(flate2::read::GzDecoder::new(f))
    } else {
        Box::new(f)
    };
    let info = tar_file(r, &[".PKGINFO"])?;
    let mut keys: Vec<(&str, &str)> = Vec::new();
    for line in info.lines() {
        if let Some((k, v)) = line.split_once(" = ")
            && !k.starts_with('#')
        {
            keys.push((k.trim(), v.trim()));
        }
    }
    let get = |k: &str| keys.iter().find(|(n, _)| *n == k).map(|(_, v)| *v).unwrap_or_default();
    let all = |k: &str| keys.iter().filter(|(n, _)| *n == k).map(|(_, v)| *v).collect::<Vec<_>>();
    s.row(t("Type"), t("Arch Linux package"));
    s.row(t("Name"), get("pkgname"));
    s.row(t("Version"), get("pkgver"));
    s.row(t("Architecture"), arch_name(get("arch")));
    s.row(t("Description"), get("pkgdesc"));
    // (makepkg's own when nobody set one)
    s.row(t("Packager"), Some(get("packager")).filter(|p| *p != "Unknown Packager").unwrap_or_default());
    s.row(t("License"), all("license").join(", "));
    if let Ok(size) = get("size").parse::<u64>() {
        s.row(t("Installed size"), crate::format::size(size));
    }
    if let Ok(when) = get("builddate").parse::<i64>() {
        s.row(t("Built"), crate::format::date_full(when));
    }
    dependencies(s, all("depend").len());
    homepage(s, get("url"));
    Some(())
}

// ------------------------------------------------------------------ AppImage, Flatpak

/// "Key=value" lines of one group of a desktop-entry style file
fn ini_group(text: &str, group: &str) -> Vec<(String, String)> {
    let mut on = false;
    let mut out = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            on = l == format!("[{group}]");
        } else if on && let Some((k, v)) = l.split_once('=') {
            out.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    out
}

fn appimage(p: &Path, s: &mut Section) {
    s.row(t("Type"), FileType::AppImage.label());
    if let Some(entry) = install::appimage::desktop_entry(p) {
        let keys = ini_group(&entry, "Desktop Entry");
        let get = |k: &str| keys.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap_or_default();
        s.row(t("Name"), get("Name"));
        s.row(t("Version"), get("X-AppImage-Version"));
        s.row(t("Description"), get("Comment"));
        let cats = get("Categories");
        // (the registered ones: not an app's own X- names)
        s.row(t("Categories"), cats.split(';').filter(|c| !c.is_empty() && !c.starts_with("X-")).collect::<Vec<_>>().join(", "));
    }
    if let Some(m) = elf_machine(p) {
        s.row(t("Architecture"), m);
    }
}

fn elf_machine(p: &Path) -> Option<&'static str> {
    let mut h = [0u8; 20];
    File::open(p).ok()?.read_exact(&mut h).ok()?;
    if &h[..4] != b"\x7fELF" {
        return None;
    }
    let m = if h[5] == 1 { u16::from_le_bytes([h[18], h[19]]) } else { u16::from_be_bytes([h[18], h[19]]) };
    Some(match m {
        0x3e => "x86-64",
        0x03 => "x86 (32-bit)",
        0xb7 => "ARM64",
        0x28 => "ARM (32-bit)",
        0xf3 => "RISC-V",
        _ => return None,
    })
}

fn flatpakref(p: &Path, s: &mut Section) -> Option<()> {
    let text = std::fs::read_to_string(p).ok()?;
    let keys = ini_group(&text, "Flatpak Ref");
    let get = |k: &str| keys.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap_or_default();
    s.row(t("Type"), FileType::FlatpakRef.label());
    s.row(t("Name"), get("Title"));
    s.row(t("App ID"), get("Name"));
    s.row(t("Branch"), get("Branch"));
    s.row(t("Description"), get("Comment"));
    if get("IsRuntime").eq_ignore_ascii_case("true") {
        s.row(t("Kind"), t("Runtime"));
    }
    s.row(t("Repository"), get("Url"));
    homepage(s, &get("Homepage"));
    Some(())
}

// ------------------------------------------------------------------ Windows

fn windows(p: &Path, s: &mut Section) -> Option<()> {
    let pe = Pe::open(p)?;
    s.row(t("Type"), FileType::Windows.label());
    let (machine, kind, maker) = (pe.machine, pe.kind, pe.maker);
    let info = pe.version_strings().unwrap_or_default();
    let get = |k: &str| info.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap_or_default();
    s.row(t("Name"), get("ProductName"));
    if get("FileDescription") != get("ProductName") {
        s.row(t("Description"), get("FileDescription"));
    }
    let version = get("ProductVersion");
    s.row(t("Version"), if version.is_empty() { get("FileVersion") } else { version });
    s.row(t("Publisher"), get("CompanyName"));
    s.row(t("Copyright"), get("LegalCopyright"));
    s.row(t("Architecture"), machine);
    s.row(t("Kind"), kind);
    // (the installer that made it: Inno Setup and NSIS say so in it)
    if let Some(maker) = maker {
        s.row(t("Made with"), maker);
    }
    Some(())
}

/// A Windows program (PE file): its processor, its kind, and where its
/// sections are, to find its version information
struct Pe {
    file: File,
    machine: &'static str,
    kind: &'static str,
    resources: Option<(u32, u32)>,
    sections: Vec<(u32, u32, u32, u32)>,
    maker: Option<&'static str>,
}

impl Pe {
    fn open(p: &Path) -> Option<Pe> {
        let mut file = File::open(p).ok()?;
        let mut head = vec![0u8; 4096];
        let n = file.read(&mut head).ok()?;
        head.truncate(n);
        let le16 = |b: &[u8], o: usize| b.get(o..o + 2).map(|x| u16::from_le_bytes([x[0], x[1]]));
        let le32 = |b: &[u8], o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
        let pe = le32(&head, 0x3c)? as usize;
        if head.get(pe..pe + 4)? != b"PE\0\0" {
            return None;
        }
        let coff = pe + 4;
        let machine = match le16(&head, coff)? {
            0x14c => "x86 (32-bit)",
            0x8664 => "x86-64",
            0xaa64 => "ARM64",
            0x1c4 => "ARM (32-bit)",
            _ => "",
        };
        let nsec = le16(&head, coff + 2)? as usize;
        let opt_size = le16(&head, coff + 16)? as usize;
        let opt = coff + 20;
        let plus = le16(&head, opt)? == 0x20b;
        let subsystem = le16(&head, opt + 68)?;
        let dirs = opt + if plus { 112 } else { 96 };
        let dir = |i: usize| le32(&head, dirs + i * 8).zip(le32(&head, dirs + i * 8 + 4));
        let dotnet = dir(14).is_some_and(|(rva, _)| rva != 0);
        let kind = match (dotnet, subsystem) {
            (true, _) => t(".NET program"),
            (_, 2) => t("Windows program"),
            (_, 3) => t("Command-line program"),
            _ => "",
        };
        let resources = dir(2).filter(|(rva, size)| *rva != 0 && *size != 0);
        let mut sections = Vec::new();
        let at = opt + opt_size;
        for i in 0..nsec.min(96) {
            let o = at + i * 40;
            let (Some(vsize), Some(va), Some(rsize), Some(raw)) = (le32(&head, o + 8), le32(&head, o + 12), le32(&head, o + 16), le32(&head, o + 20)) else {
                break;
            };
            sections.push((va, vsize.max(rsize), raw, rsize));
        }
        // (the setup programs' own marks, near the start of their data)
        let mut tail = vec![0u8; 1 << 20];
        let _ = file.seek(SeekFrom::Start(0));
        let m = file.read(&mut tail).unwrap_or(0);
        tail.truncate(m);
        let has = |needle: &[u8]| memchr::memmem::find(&tail, needle).is_some();
        let maker = if has(b"Inno Setup") {
            Some("Inno Setup")
        } else if has(b"Nullsoft") || has(b"NSIS") {
            Some("NSIS")
        } else if has(b"WixBundle") || has(b"WiX") {
            Some("WiX")
        } else {
            None
        };
        Some(Pe { file, machine, kind, resources, sections, maker })
    }

    fn offset(&self, rva: u32) -> Option<u64> {
        self.sections.iter().find(|(va, size, _, _)| rva >= *va && rva < va + size).map(|(va, _, raw, _)| (rva - va + raw) as u64)
    }

    fn bytes(&mut self, rva: u32, len: u32) -> Option<Vec<u8>> {
        let off = self.offset(rva)?;
        if len > 16 << 20 {
            return None;
        }
        self.file.seek(SeekFrom::Start(off)).ok()?;
        let mut b = vec![0u8; len as usize];
        self.file.read_exact(&mut b).ok()?;
        Some(b)
    }

    /// The version information's strings (StringFileInfo: CompanyName,
    /// ProductName, FileVersion…), from its first table
    fn version_strings(mut self) -> Option<Vec<(String, String)>> {
        let (rva, size) = self.resources?;
        let rsrc = self.bytes(rva, size)?;
        let le16 = |o: usize| rsrc.get(o..o + 2).map(|x| u16::from_le_bytes([x[0], x[1]]));
        let le32 = |o: usize| rsrc.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
        // (a directory's entries: (id or name, offset))
        let entries = |at: usize| -> Vec<(u32, u32)> {
            let named = le16(at + 12).unwrap_or(0) as usize;
            let ids = le16(at + 14).unwrap_or(0) as usize;
            (0..(named + ids).min(4096)).filter_map(|i| Some((le32(at + 16 + i * 8)?, le32(at + 20 + i * 8)?))).collect()
        };
        // type 16 (RT_VERSION), then its first name and first language
        let (_, ver) = entries(0).into_iter().find(|(id, _)| *id == 16)?;
        let mut at = (ver & 0x7fff_ffff) as usize;
        for _ in 0..2 {
            let (_, next) = *entries(at).first()?;
            at = (next & 0x7fff_ffff) as usize;
            if next & 0x8000_0000 == 0 {
                break;
            }
        }
        let data_rva = le32(at)?;
        let data_size = le32(at + 4)?;
        let v = self.bytes(data_rva, data_size)?;
        let mut out = Vec::new();
        walk(&v, 0, v.len(), 0, &mut out);
        Some(out)
    }
}

/// A version block (wLength, wValueLength, wType, key, value, children)
/// and the ones after it up to `end`, its strings gathered: depth 0 is
/// VS_VERSION_INFO, 1 StringFileInfo (VarFileInfo holds no text), 2 its
/// tables, 3 the strings themselves (a key and its text)
fn walk(v: &[u8], at: usize, end: usize, depth: usize, out: &mut Vec<(String, String)>) {
    let le16 = |o: usize| v.get(o..o + 2).map(|x| u16::from_le_bytes([x[0], x[1]]) as usize);
    let end = end.min(v.len());
    let mut at = at;
    while at + 6 < end {
        let Some(len) = le16(at).filter(|&l| l >= 6) else { return };
        let block_end = (at + len).min(end);
        let vlen = le16(at + 2).unwrap_or(0);
        let text = le16(at + 4) == Some(1);
        let (key, after_key) = utf16z(v, at + 6, block_end);
        let value_at = (after_key + 3) & !3;
        let value_bytes = if text { vlen * 2 } else { vlen };
        let children = (value_at + value_bytes + 3) & !3;
        match depth {
            0 => walk(v, children, block_end, 1, out),
            1 if key == "StringFileInfo" => walk(v, children, block_end, 2, out),
            2 => walk(v, children, block_end, 3, out),
            3 => {
                let (val, _) = utf16z(v, value_at, (value_at + value_bytes).min(block_end));
                if !key.is_empty() && !val.trim().is_empty() {
                    out.push((key, val.trim().to_string()));
                }
            }
            _ => {}
        }
        if depth == 0 {
            return;
        }
        at = (block_end + 3) & !3;
    }
}

/// A NUL-ended UTF-16 string from `at` (not past `end`), and where it ends
fn utf16z(v: &[u8], at: usize, end: usize) -> (String, usize) {
    let mut units = Vec::new();
    let mut i = at;
    while i + 1 < end.min(v.len()) {
        let u = u16::from_le_bytes([v[i], v[i + 1]]);
        i += 2;
        if u == 0 {
            break;
        }
        units.push(u);
    }
    (String::from_utf16_lossy(&units), i)
}

/// A processor as packages name it ("amd64", "x86_64", "aarch64"…), as
/// the panel says it
fn arch_name(a: &str) -> String {
    match a {
        "amd64" | "x86_64" => "x86-64".into(),
        "i386" | "i486" | "i586" | "i686" => "x86 (32-bit)".into(),
        "arm64" | "aarch64" => "ARM64".into(),
        "armhf" | "armv7h" | "armv7hl" => "ARM (32-bit)".into(),
        "all" | "any" | "noarch" => t("Any").into(),
        "" => String::new(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Debian package made by hand: ar, debian-binary, control.tar.gz
    fn make_deb(path: &Path) {
        let mut ctl = tar::Builder::new(Vec::new());
        let text = b"Package: hello\nVersion: 2.10-3\nArchitecture: amd64\nMaintainer: Someone <a@b.c>\nInstalled-Size: 280\nDepends: libc6 (>= 2.34), foo\nHomepage: https://example.org/hello\nDescription: example package\n says hello\n";
        let mut h = tar::Header::new_gnu();
        h.set_size(text.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        ctl.append_data(&mut h, "./control", &text[..]).unwrap();
        let tarred = ctl.into_inner().unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut gz, &tarred).unwrap();
        let gz = gz.finish().unwrap();
        let mut out = b"!<arch>\n".to_vec();
        let member = |out: &mut Vec<u8>, name: &str, data: &[u8]| {
            out.extend(format!("{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n", name, 0, 0, 0, 100644, data.len()).as_bytes());
            out.extend(data);
            if data.len() % 2 == 1 {
                out.push(b'\n');
            }
        };
        member(&mut out, "debian-binary", b"2.0\n");
        member(&mut out, "control.tar.gz", &gz);
        std::fs::write(path, out).unwrap();
    }

    #[test]
    fn reads_a_debian_package() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("hello.deb");
        make_deb(&p);
        let s = read(&p).unwrap();
        let get = |k: &str| s.rows.iter().find(|(l, _)| *l == k).map(|(_, v)| v.clone());
        assert_eq!(get("Name").as_deref(), Some("hello"));
        assert_eq!(get("Version").as_deref(), Some("2.10-3"));
        assert_eq!(get("Architecture").as_deref(), Some("x86-64"));
        assert_eq!(get("Description").as_deref(), Some("example package"));
        assert_eq!(get("Installed size").as_deref(), Some("287 KB"));
        assert_eq!(get("Needs").as_deref(), Some("2 other packages"));
        assert_eq!(s.links[0].1, "https://example.org/hello");
    }

    #[test]
    fn reads_an_arch_package_and_a_flatpakref() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("hello-1.0-1-x86_64.pkg.tar.zst");
        let info = b"# Generated by makepkg\npkgname = hello\npkgver = 1.0-1\npkgdesc = says hello\nurl = https://example.org\nbuilddate = 1700000000\nsize = 4096\narch = x86_64\nlicense = GPL-3.0-or-later\nlicense = MIT\ndepend = glibc\n";
        let mut t = tar::Builder::new(Vec::new());
        let mut h = tar::Header::new_gnu();
        h.set_size(info.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        t.append_data(&mut h, ".PKGINFO", &info[..]).unwrap();
        std::fs::write(&p, zstd::encode_all(&t.into_inner().unwrap()[..], 3).unwrap()).unwrap();
        let s = read(&p).unwrap();
        let get = |k: &str| s.rows.iter().find(|(l, _)| *l == k).map(|(_, v)| v.clone());
        assert_eq!(get("Name").as_deref(), Some("hello"));
        assert_eq!(get("License").as_deref(), Some("GPL-3.0-or-later, MIT"));
        assert_eq!(get("Needs").as_deref(), Some("1 other package"));
        assert_eq!(get("Installed size").as_deref(), Some("4.1 KB"));

        let f = d.path().join("app.flatpakref");
        std::fs::write(&f, "[Flatpak Ref]\nName=org.example.App\nTitle=Example\nBranch=stable\nUrl=https://dl.flathub.org/repo/\n").unwrap();
        let s = read(&f).unwrap();
        assert!(s.rows.contains(&("App ID", "org.example.App".into())), "{s:?}");
        assert!(s.rows.contains(&("Name", "Example".into())), "{s:?}");
    }

    #[test]
    fn reads_windows_version_strings() {
        // (a version block as Windows keeps it, walked alone)
        fn block(key: &str, value: &[u8], text: bool, children: &[u8]) -> Vec<u8> {
            let mut b = vec![0u8; 6];
            for u in key.encode_utf16().chain([0]) {
                b.extend(u.to_le_bytes());
            }
            while !b.len().is_multiple_of(4) {
                b.push(0);
            }
            b.extend(value);
            while !b.len().is_multiple_of(4) {
                b.push(0);
            }
            b.extend(children);
            let len = b.len() as u16;
            let vlen = if text { (value.len() / 2) as u16 } else { value.len() as u16 };
            b[0..2].copy_from_slice(&len.to_le_bytes());
            b[2..4].copy_from_slice(&vlen.to_le_bytes());
            b[4..6].copy_from_slice(&(text as u16).to_le_bytes());
            b
        }
        let w = |s: &str| s.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>();
        let strings = [block("CompanyName", &w("Example Corp"), true, &[]), block("ProductName", &w("Example"), true, &[])].concat();
        let table = block("040904b0", &[], true, &strings);
        let sfi = block("StringFileInfo", &[], true, &table);
        let root = block("VS_VERSION_INFO", &[0u8; 52], false, &sfi);
        let mut out = Vec::new();
        walk(&root, 0, root.len(), 0, &mut out);
        assert_eq!(out, vec![("CompanyName".into(), "Example Corp".into()), ("ProductName".into(), "Example".into())]);
    }
}
