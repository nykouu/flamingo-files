// SPDX-License-Identifier: GPL-3.0-or-later
//! The formats, from headers made here (no game's bytes).

use super::source::{Bytes, Source};
use super::*;

fn of(ext: &str, b: Vec<u8>) -> Option<RomInfo> {
    read_from(&mut Bytes(b), ext)
}

fn put(b: &mut [u8], at: usize, d: &[u8]) {
    b[at..at + d.len()].copy_from_slice(d);
}

fn w16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

#[test]
fn only_games_are_opened() {
    assert!(is_candidate(Path::new("/x/Game.SFC")));
    assert!(is_candidate(Path::new("notes.md")));
    assert!(!is_candidate(Path::new("photo.jpg")));
    // a Markdown file is no Mega Drive cartridge
    assert_eq!(of("md", b"# Notes\n".repeat(200)), None);
    assert_eq!(of("bin", vec![0; 4096]), None);
}

fn snes_rom() -> Vec<u8> {
    let mut b = vec![0u8; 0x20000];
    put(&mut b, 0x7FB0, b"01ABCE");
    put(&mut b, 0x7FC0, b"TEST GAME            ");
    put(&mut b, 0x7FD5, &[0x30, 0x02, 0x07, 0x03, 0x01, 0x33, 0x01]);
    put(&mut b, 0x7FDC, &[0xFF, 0xFF, 0, 0]);
    let sum = b.iter().fold(0u16, |a, x| a.wrapping_add(u16::from(*x)));
    put(&mut b, 0x7FDC, &(!sum).to_le_bytes());
    put(&mut b, 0x7FDE, &sum.to_le_bytes());
    b
}

#[test]
fn super_nintendo() {
    let r = of("sfc", snes_rom()).unwrap();
    assert_eq!(r.system, "Super Nintendo");
    assert_eq!(r.get("Title"), Some("TEST GAME"));
    assert_eq!(r.get("Game ID"), Some("SNS-ABCE-USA"));
    assert_eq!(r.get("Publisher"), Some("Nintendo"));
    assert_eq!(r.get("ROM Mapping"), Some("LoROM + FastROM"));
    assert_eq!(r.get("Cartridge HW"), Some("ROM, RAM, Battery"));
    assert_eq!(r.get("ROM Size"), Some("128 KiB"));
    assert_eq!(r.get("RAM Size"), Some("8 KiB"));
    assert!(r.get("Checksum").unwrap().ends_with("(valid)"));
    // a copier's 512 bytes before it change nothing
    let mut c = vec![0u8; 512];
    c.extend(snes_rom());
    assert_eq!(of("smc", c), Some(r));
}

#[test]
fn nintendo_64_in_every_order() {
    let mut b = vec![0u8; 4096];
    put(&mut b, 0, &[0x80, 0x37, 0x12, 0x40, 0, 0, 0, 0x0F, 0x80, 0, 4, 0, 0, 0, 0x14, b'D']);
    put(&mut b, 0x20, b"TEST 64             ");
    put(&mut b, 0x3B, b"NTEP\x01");
    let r = of("z64", b.clone()).unwrap();
    assert_eq!((r.get("Title"), r.get("Game ID"), r.get("Region Code")), (Some("TEST 64"), Some("NTEP"), Some("Europe")));
    assert_eq!((r.get("Revision"), r.get("OS Version"), r.get("Entry Point")), (Some("01"), Some("OS2.0D"), Some("0x80000400")));
    let mut v = b.clone();
    v.as_chunks_mut::<2>().0.iter_mut().for_each(|c| c.swap(0, 1));
    assert_eq!(of("v64", v).unwrap().get("Title"), Some("TEST 64"));
    b.as_chunks_mut::<4>().0.iter_mut().for_each(|c| c.reverse());
    assert_eq!(of("n64", b).unwrap().get("Byte Order"), Some("Little-endian (.n64)"));
}

#[test]
fn nes_both_headers() {
    let mut b = vec![0u8; 16 + 32768 + 8192];
    put(&mut b, 0, b"NES\x1A\x02\x01\x43\x00");
    let r = of("nes", b.clone()).unwrap();
    assert_eq!((r.get("Format"), r.get("Mapper")), (Some("iNES"), Some("4 - TxROM (MMC3), HKROM (MMC6)")));
    assert_eq!((r.get("PRG ROM Size"), r.get("CHR ROM Size"), r.get("Features")), (Some("32 KiB"), Some("8 KiB"), Some("Battery")));
    assert_eq!(r.get("Mirroring"), Some("Mapper-controlled"));
    put(&mut b, 7, &[8, 0, 0, 0x70, 0, 1]);
    let r = of("nes", b).unwrap();
    assert_eq!((r.get("Format"), r.get("TV Mode"), r.get("Save RAM (backed up)")), (Some("NES 2.0"), Some("PAL"), Some("8 KiB")));
}

#[test]
fn game_boys() {
    let mut b = vec![0u8; 0x8000];
    put(&mut b, 0x104, &[0xCE, 0xED, 0x66, 0x66]);
    put(&mut b, 0x134, b"TEST COLOR\0BTSE\xC0\x30\x31\0\x1B\0\x03\x01\x33\x02");
    let sum = b[0x134..0x14D].iter().fold(0u8, |a, x| a.wrapping_sub(*x).wrapping_sub(1));
    b[0x14D] = sum;
    let r = of("gbc", b).unwrap();
    assert_eq!(r.system, "Game Boy Color");
    assert_eq!((r.get("Title"), r.get("Game ID"), r.get("Publisher")), (Some("TEST COLOR"), Some("BTSE01"), Some("Nintendo")));
    assert_eq!((r.get("Runs on"), r.get("Hardware"), r.get("Features")), (Some("Game Boy Color"), Some("MBC5"), Some("RAM, Battery")));
    assert_eq!((r.get("RAM Size"), r.get("Revision")), (Some("32 KiB"), Some("02")));
    assert!(r.get("Checksum").unwrap().ends_with("(valid)"));

    let mut b = vec![0u8; 0x1000];
    put(&mut b, 0, &[0x2E, 0, 0, 0xEA]);
    put(&mut b, 0xA0, b"TESTADVANCE\0ATSJ01\x96");
    let r = of("gba", b).unwrap();
    assert_eq!((r.get("Title"), r.get("Game ID"), r.get("Region Code"), r.get("Entry Point")), (Some("TESTADVANCE"), Some("ATSJ01"), Some("Japan"), Some("0x000000C0")));
}

#[test]
fn ds_names_come_from_its_banner() {
    let mut b = vec![0u8; 0x9000];
    put(&mut b, 0, b"TEST DS\0\0\0\0\0ATSE01");
    put(&mut b, 0x68, &0x8000u32.to_le_bytes());
    put(&mut b, 0x15C, &[0x56, 0xCF]);
    put(&mut b, 0x8000, &[1, 0]);
    put(&mut b, 0x8340, &w16("A Test\nNintendo"));
    let r = of("nds", b).unwrap();
    assert_eq!((r.system.as_str(), r.get("Full Title"), r.get("Region Code")), ("Nintendo DS", Some("A Test\nNintendo"), Some("USA")));
}

#[test]
fn mega_drive_and_its_regions() {
    let mut b = vec![0u8; 0x10000];
    put(&mut b, 0x100, b"SEGA MEGA DRIVE (C)T-48 1992.FEB");
    put(&mut b, 0x120, &[b' '; 0xE0]);
    put(&mut b, 0x120, b"TEST   OF THE DRIVE");
    put(&mut b, 0x150, b"TEST OF THE DRIVE");
    put(&mut b, 0x180, b"GM T-48016 -00");
    put(&mut b, 0x18E, &[0, 5]);
    put(&mut b, 0x190, b"J6");
    put(&mut b, 0x1A0, &[0, 0, 0, 0, 0, 0, 0xFF, 0xFF]);
    put(&mut b, 0x1F0, b"UE ");
    put(&mut b, 0x200, &[0, 5]);
    let r = of("md", b.clone()).unwrap();
    assert_eq!((r.system.as_str(), r.get("Title"), r.get("Serial Number")), ("Sega Mega Drive / Genesis", Some("TEST OF THE DRIVE"), Some("GM T-48016 -00")));
    assert_eq!((r.get("Publisher"), r.get("Region Code"), r.get("I/O Support")), (Some("Tengen (Time Warner Interactive)"), Some("USA, Europe"), Some("Joypad, 6-button")));
    assert_eq!(r.get("Checksum"), Some("0x0005 (valid)"));
    assert_eq!(super::cart::md_regions(b"F               "), 15);
    assert_eq!(super::cart::md_regions(b"E               "), 8);
    assert_eq!(super::cart::md_regions(b"JUE             "), 15);
    assert_eq!(super::cart::md_regions(b"4               "), 4);
}

#[test]
fn master_system_and_game_gear() {
    let mut b = vec![0u8; 0x8000];
    put(&mut b, 0x7FF0, b"TMR SEGA\0\0\x34\x12\x05\x70\x21\x4C");
    let r = of("sms", b.clone()).unwrap();
    assert_eq!((r.system.as_str(), r.get("Product Code"), r.get("Region Code"), r.get("Revision")), ("Sega Master System", Some("27005"), Some("Export"), Some("1")));
    b[0x7FFF] = 0x7C;
    assert_eq!(of("gg", b).unwrap().system, "Game Gear");
}

// ------------------------------------------------------------- discs

/// An ISO 9660 image with these files ("A/B.TXT"), one folder deep
fn iso(system: &str, label: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut b = vec![0u8; 24 * 2048];
    let record = |name: &[u8], at: u32, n: u32| {
        let len = (33 + name.len()).next_multiple_of(2);
        let mut r = vec![0u8; len];
        r[0] = len as u8;
        put(&mut r, 2, &at.to_le_bytes());
        put(&mut r, 10, &n.to_le_bytes());
        r[32] = name.len() as u8;
        put(&mut r, 33, name);
        r
    };
    let (mut root, mut sub, mut dir) = (Vec::new(), Vec::new(), None);
    for (name, d) in files {
        let at = (b.len() / 2048) as u32;
        b.extend(*d);
        b.resize(b.len().next_multiple_of(2048), 0);
        match name.split_once('/') {
            Some((f, n)) => {
                dir = Some(f);
                sub.extend(record(format!("{n};1").as_bytes(), at, d.len() as u32));
            }
            None => root.extend(record(format!("{name};1").as_bytes(), at, d.len() as u32)),
        }
    }
    if let Some(f) = dir {
        root.extend(record(f.as_bytes(), 21, 2048));
    }
    put(&mut b, 20 * 2048, &root);
    put(&mut b, 21 * 2048, &sub);
    let v = 16 * 2048;
    put(&mut b, v, b"\x01CD001\x01\0");
    put(&mut b, v + 8, &[b' '; 64]);
    put(&mut b, v + 8, system.as_bytes());
    put(&mut b, v + 40, label.as_bytes());
    put(&mut b, v + 158, &20u32.to_le_bytes());
    put(&mut b, v + 166, &2048u32.to_le_bytes());
    b
}

/// The same with each sector's sync, header and codes
fn raw_sectors(b: &[u8], mode: u8) -> Vec<u8> {
    let mut out = Vec::new();
    for s in b.chunks(2048) {
        let mut r = vec![0u8; 2352];
        put(&mut r, 1, &[255; 10]);
        r[15] = mode;
        put(&mut r, if mode == 2 { 24 } else { 16 }, s);
        out.extend(r);
    }
    out
}

fn sfo_of(kv: &[(&str, &str)]) -> Vec<u8> {
    let (mut idx, mut keys, mut data) = (Vec::new(), Vec::new(), Vec::new());
    for (k, v) in kv {
        idx.extend((keys.len() as u16).to_le_bytes());
        idx.extend([4, 2]);
        idx.extend((v.len() as u32 + 1).to_le_bytes());
        idx.extend((v.len() as u32 + 1).to_le_bytes());
        idx.extend((data.len() as u32).to_le_bytes());
        keys.extend(k.bytes().chain([0]));
        data.extend(v.bytes().chain([0]));
    }
    let k = 20 + idx.len() as u32;
    let mut b = b"\0PSF\x01\x01\0\0".to_vec();
    b.extend(k.to_le_bytes());
    b.extend((k + keys.len() as u32).to_le_bytes());
    b.extend((kv.len() as u32).to_le_bytes());
    b.extend(idx);
    b.extend(keys);
    b.extend(data);
    b
}

#[test]
fn playstations_by_their_program() {
    let one = iso("PLAYSTATION", "TEST_DISC", &[("SYSTEM.CNF", b"BOOT = cdrom:\\SLES_012.34;1\r\nTCB = 4\r\n")]);
    let r = of("iso", one.clone()).unwrap();
    assert_eq!((r.system.as_str(), r.get("Title"), r.get("Game ID"), r.get("Region Code")), ("PlayStation", Some("TEST DISC"), Some("SLES-01234"), Some("Europe")));
    let r = of("bin", raw_sectors(&one, 2)).unwrap();
    assert_eq!((r.get("Game ID"), r.get("Format")), (Some("SLES-01234"), Some("Raw sectors (2352 bytes)")));
    let two = iso("PLAYSTATION", "SLUS_20062", &[("SYSTEM.CNF", b"BOOT2 = cdrom0:\\SLUS_200.62;1\r\nVER = 1.40\r\nVMODE = NTSC\r\n")]);
    let r = of("iso", two).unwrap();
    assert_eq!((r.system.as_str(), r.get("Title"), r.get("Game ID"), r.get("Version"), r.get("TV System")), ("PlayStation 2", None, Some("SLUS-20062"), Some("1.40"), Some("NTSC")));
}

#[test]
fn psp_packed_or_not() {
    let p = sfo_of(&[("CATEGORY", "UG"), ("DISC_ID", "ULUS10041"), ("DISC_VERSION", "1.02"), ("PSP_SYSTEM_VER", "2.00"), ("TITLE", "A Test™")]);
    let b = iso("PSP GAME", "", &[("PSP_GAME/PARAM.SFO", &p), ("UMD_DATA.BIN", b"ULUS-10041|1234567890123456|0001|G")]);
    let r = of("iso", b.clone()).unwrap();
    assert_eq!((r.system.as_str(), r.get("Title"), r.get("Game ID"), r.get("Region Code")), ("PlayStation Portable", Some("A Test™"), Some("ULUS10041"), Some("USA")));
    assert_eq!((r.get("Type"), r.get("Disc ID")), (Some("UMD game"), Some("ULUS-10041")));
    // as .cso: some sectors deflated, some as they are
    use std::io::Write;
    let n = b.len() / 2048;
    let mut out = b"CISO\x18\0\0\0".to_vec();
    out.extend((b.len() as u64).to_le_bytes());
    out.extend(2048u32.to_le_bytes());
    out.extend([1, 0, 0, 0]);
    let (mut idx, mut data) = (Vec::new(), Vec::new());
    for (i, s) in b.chunks(2048).enumerate() {
        let at = (24 + (n + 1) * 4 + data.len()) as u32;
        if i % 3 == 0 {
            idx.extend((at | 1 << 31).to_le_bytes());
            data.extend(s);
        } else {
            idx.extend(at.to_le_bytes());
            let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
            z.write_all(s).unwrap();
            data.extend(z.finish().unwrap());
        }
    }
    idx.extend(((24 + (n + 1) * 4 + data.len()) as u32).to_le_bytes());
    out.extend(idx);
    out.extend(data);
    let c = of("cso", out).unwrap();
    assert_eq!((c.get("Title"), c.get("Format")), (Some("A Test™"), Some("Compressed (CSO)")));
}

fn gc() -> Vec<u8> {
    let mut b = vec![0u8; 0x8000];
    put(&mut b, 0, b"GTSE01\x01\x02");
    put(&mut b, 0x1C, &0xC233_9F3Du32.to_be_bytes());
    put(&mut b, 0x20, b"TEST CUBE");
    put(&mut b, 0x458, &1u32.to_be_bytes());
    // its files: one, the banner
    put(&mut b, 0x424, &0x2000u32.to_be_bytes());
    put(&mut b, 0x428, &40u32.to_be_bytes());
    put(&mut b, 0x2000, &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0x40, 0, 0, 0, 0x19, 0x60]);
    put(&mut b, 0x2018, b"opening.bnr\0");
    put(&mut b, 0x4000, b"BNR1");
    put(&mut b, 0x4000 + 0x1860, b"The Test Cube");
    put(&mut b, 0x4000 + 0x18E0, b"A description\nin two lines");
    b
}

#[test]
fn gamecube_however_it_is_packed() {
    let r = of("gcm", gc()).unwrap();
    assert_eq!((r.system.as_str(), r.get("Title"), r.get("Full Title"), r.get("Game ID")), ("GameCube", Some("TEST CUBE"), Some("The Test Cube"), Some("GTSE01")));
    assert_eq!((r.get("Disc #"), r.get("Revision"), r.get("Region Code"), r.get("Description")), (Some("2"), Some("02"), Some("USA"), Some("A description in two lines")));
    assert_eq!(of("iso", gc()).unwrap().get("Game ID"), Some("GTSE01"));
    // CISO: one block of 32 KB, after the map
    let mut c = vec![0u8; 0x8000];
    put(&mut c, 0, b"CISO\0\x80\0\0\x01");
    c.extend(gc());
    let k = of("ciso", c).unwrap();
    assert_eq!((k.get("Full Title"), k.get("Format")), (Some("The Test Cube"), Some("CISO")));
    // GCZ: two blocks of 16 KB, the second as it is
    use std::io::Write;
    let d = gc();
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    z.write_all(&d[..0x4000]).unwrap();
    let z = z.finish().unwrap();
    let mut g = 0xB10B_C001u32.to_le_bytes().to_vec();
    g.extend([0; 4]);
    g.extend((z.len() as u64 + 0x4000).to_le_bytes());
    g.extend(0x8000u64.to_le_bytes());
    g.extend(0x4000u32.to_le_bytes());
    g.extend(2u32.to_le_bytes());
    g.extend(0u64.to_le_bytes());
    g.extend((z.len() as u64 | 1 << 63).to_le_bytes());
    g.extend([0; 8]);
    g.extend(z);
    g.extend(&d[0x4000..]);
    assert_eq!(of("gcz", g).unwrap().get("Full Title"), Some("The Test Cube"));
}

#[test]
fn saturn_and_dreamcast() {
    let mut b = vec![b' '; 0x1000];
    put(&mut b, 0, b"SEGA SEGASATURN SEGA TP T-70    T-7001G   V1.00319950401CD-1/2  JTUE            JAM");
    put(&mut b, 0x60, b"TEST   SATURN");
    let r = of("iso", b.clone()).unwrap();
    assert_eq!((r.get("Title"), r.get("Version"), r.get("Release Date"), r.get("Disc #")), (Some("TEST SATURN"), Some("V1.003"), Some("Apr 1, 1995"), Some("1 of 2")));
    assert_eq!((r.get("Region Code"), r.get("Peripherals")), (Some("Region-Free"), Some("Control Pad, Analog Controller, Mouse")));
    let mut b = vec![b' '; 0x1000];
    put(&mut b, 0, b"SEGA SEGAKATANA SEGA ENTERPRISES1234 GD-ROM1/1  JUE     0000010 MK-51000  V1.00419991231        1ST_READ.BIN    SEGA ENTERPRISESTEST DREAM");
    let r = of("iso", b.clone()).unwrap();
    assert_eq!((r.system.as_str(), r.get("Title"), r.get("Publisher"), r.get("Region Code")), ("Dreamcast", Some("TEST DREAM"), Some("Sega"), Some("Region-Free")));
    assert_eq!((r.get("Product #"), r.get("Boot Filename")), (Some("MK-51000"), Some("1ST_READ.BIN")));
    // a GDI: the game is on its third track
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("track01.bin"), vec![0; 4704]).unwrap();
    std::fs::write(d.path().join("track 03.bin"), raw_sectors(&b, 1)).unwrap();
    let g = d.path().join("disc.gdi");
    std::fs::write(&g, "3\n1 0 4 2352 track01.bin 0\n2 450 0 2352 track02.raw 0\n3 45000 4 2352 \"track 03.bin\" 0\n").unwrap();
    let r = read(&g).unwrap();
    assert_eq!((r.get("Title"), r.get("Tracks")), (Some("TEST DREAM"), Some("3")));
    // and a CUE that names a file elsewhere reads the one beside it only
    let c = d.path().join("disc.cue");
    std::fs::write(&c, "FILE \"../../track 03.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n").unwrap();
    assert_eq!(read(&c).unwrap().get("Title"), Some("TEST DREAM"));
}

fn xbe_of(title: &str) -> Vec<u8> {
    let mut b = vec![0u8; 0x1000];
    put(&mut b, 0, b"XBEH");
    put(&mut b, 0x104, &0x10000u32.to_le_bytes());
    put(&mut b, 0x118, &0x10200u32.to_le_bytes());
    put(&mut b, 0x208, &0x4D53_0004u32.to_le_bytes());
    put(&mut b, 0x20C, &w16(title));
    put(&mut b, 0x2A0, &7u32.to_le_bytes());
    put(&mut b, 0x2A4, &2u32.to_le_bytes());
    b
}

#[test]
fn xbox_disc_and_program() {
    let r = of("xbe", xbe_of("Test Box")).unwrap();
    assert_eq!((r.get("Title"), r.get("Title ID"), r.get("Publisher")), (Some("Test Box"), Some("MS-004 (4D530004)"), Some("Microsoft Game Studios")));
    assert_eq!((r.get("Region Code"), r.get("Age Rating")), (Some("Region-Free"), Some("M (Mature)")));
    // the disc: a folder of two files, the program the second, to the right
    let mut d = vec![0u8; 0x12000];
    put(&mut d, 0x10000, b"MICROSOFT*XBOX*MEDIA");
    put(&mut d, 0x10014, &34u32.to_le_bytes());
    put(&mut d, 0x10018, &2048u32.to_le_bytes());
    put(&mut d, 0x107EC, b"MICROSOFT*XBOX*MEDIA");
    put(&mut d, 0x11000, &[0, 0, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x80, 5]);
    put(&mut d, 0x1100E, b"a.txt");
    put(&mut d, 0x11018, &[0, 0, 0, 0, 35, 0, 0, 0, 0, 0x10, 0, 0, 0x80, 11]);
    put(&mut d, 0x11026, b"default.xbe");
    put(&mut d, 0x11800, &xbe_of("On a Disc")[..0x800]);
    let r = of("iso", d).unwrap();
    assert_eq!((r.system.as_str(), r.get("Title"), r.get("Disc Format")), ("Xbox", Some("On a Disc"), Some("Extracted (XISO)")));
}

#[test]
fn chd_tracks() {
    // a CHD with nothing packed: one hunk of 8 frames each, two tracks, the
    // second with the game
    let game = iso("PLAYSTATION", "CHD_TEST", &[("SYSTEM.CNF", b"BOOT = cdrom:\\SCUS_945.67;1\r\n")]);
    let sectors = raw_sectors(&game, 2);
    let frames = sectors.len() / 2352;
    let mut data = Vec::new();
    for s in sectors.chunks(2352) {
        data.extend(s);
        data.extend([0u8; 96]);
    }
    let hunk = 8 * 2448;
    data.resize(data.len().next_multiple_of(hunk), 0);
    let hunks = data.len() / hunk;
    let text = format!("TRACK:1 TYPE:MODE2_RAW SUBTYPE:NONE FRAMES:{frames} PREGAP:0 PGTYPE:MODE1 PGSUB:RW POSTGAP:0\0");
    let mut h = b"MComprHD\0\0\0\x7C\0\0\0\x05".to_vec();
    h.extend([0u8; 16]);
    h.extend((data.len() as u64).to_be_bytes());
    let map = 124u64;
    let meta = map + hunks as u64 * 4;
    h.extend(map.to_be_bytes());
    h.extend(meta.to_be_bytes());
    h.extend((hunk as u32).to_be_bytes());
    h.extend(2448u32.to_be_bytes());
    h.extend([0u8; 60]);
    assert_eq!(h.len(), 124);
    let first = (meta as usize + 16 + text.len()).div_ceil(hunk);
    for i in 0..hunks {
        h.extend(((first + i) as u32).to_be_bytes());
    }
    h.extend(b"CHT2");
    h.extend((0x0100_0000 | text.len() as u32).to_be_bytes());
    h.extend([0u8; 8]);
    h.extend(text.as_bytes());
    h.resize(first * hunk, 0);
    h.extend(data);
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("game.chd");
    std::fs::write(&p, h).unwrap();
    let r = read(&p).unwrap();
    assert_eq!((r.system.as_str(), r.get("Game ID"), r.get("Title")), ("PlayStation", Some("SCUS-94567"), Some("CHD TEST")));
    assert_eq!(r.get("Format"), Some("CHD, version 5"));
}

/// Nothing in a broken or hostile file may stop the program
#[test]
fn broken_files_are_only_not_games() {
    let mut seed = 0x1234_5678_9ABC_DEFFu64;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut starts: Vec<Vec<u8>> = vec![snes_rom()[..0x9000].to_vec(), gc(), xbe_of("X"), iso("PLAYSTATION", "T", &[("SYSTEM.CNF", b"BOOT2 = cdrom0:\\SLUS_200.62;1")])];
    starts.push(raw_sectors(&starts[3], 2));
    starts.push(sfo_of(&[("TITLE", "T"), ("DISC_ID", "ULUS10041")]));
    for m in [&b"CISO"[..], b"WBFS", b"WUX0", b"\x01\xC0\x0B\xB1", b"RVZ\x01", b"\xAE\x0F\x38\xA2", b"XEX2", b"CON ", b"NES\x1A", b"UNIF", b"LYNX", b"\x7FPKG", b"\x7FCNT", b"\0PBP", b"\0PSF", b"\x20\x20\0\0", b"\0\0\0\x20Is", b"3DSX", b"SMDH"] {
        let mut b = vec![0u8; 0x9000];
        put(&mut b, 0, m);
        starts.push(b);
    }
    for (at, m) in [(0x100, &b"NCSD"[..]), (0x100, b"NCCH"), (0x100, b"SEGA 32X"), (0x10, b"NRO0"), (0x7FF0, b"TMR SEGA"), (0x21A4, b"NINTENDO")] {
        let mut b = vec![0u8; 0x9000];
        put(&mut b, at, m);
        starts.push(b);
    }
    for b in &starts {
        for e in EXTENSIONS {
            for n in 0..6 {
                let mut c = b.clone();
                for _ in 0..n * 40 {
                    let i = rnd() as usize % c.len().min(0x400);
                    if i > 8 {
                        c[i] = rnd() as u8;
                    }
                }
                if n % 2 == 1 {
                    c.truncate(rnd() as usize % c.len());
                }
                let _ = of(e, c);
            }
        }
    }
    assert_eq!(Bytes(vec![]).read_at(9, &mut [0; 4]), 0);
}

#[test]
fn icons_ds_3ds_gamecube_and_packages() {
    let d = tempfile::tempdir().unwrap();
    let file = |name: &str, b: &[u8]| {
        let p = d.path().join(name);
        std::fs::write(&p, b).unwrap();
        p
    };
    // DS: colour 1 red, the first pixel of the second tile
    let mut b = vec![0u8; 0x9000];
    put(&mut b, 0x68, &0x8000u32.to_le_bytes());
    put(&mut b, 0x15C, &[0x56, 0xCF]);
    put(&mut b, 0x8000, &[1, 0]);
    b[0x8020 + 32] = 0x01;
    put(&mut b, 0x8222, &0x001Fu16.to_le_bytes());
    let (w, h, px) = icon(&file("a.nds", &b), 64).unwrap();
    assert_eq!((w, h), (64, 64));
    // (made twice as large: the pixel at 8, 0 is at 16, 0 and 17, 1)
    let at = |x: u32, y: u32| &px[((y * w + x) * 4) as usize..((y * w + x) * 4 + 4) as usize];
    assert_eq!((at(16, 0), at(17, 1), at(0, 0)[3]), (&[255, 0, 0, 255][..], &[255, 0, 0, 255][..], 0));
    // 3DS homebrew: its SMDH, pure blue at the first pixel
    let mut s = vec![0u8; 0x36C0];
    put(&mut s, 0, b"SMDH");
    put(&mut s, 0x24C0, &0x001Fu16.to_le_bytes());
    let mut x = vec![0u8; 0x40];
    put(&mut x, 0, b"3DSX\x2C\0");
    put(&mut x, 0x20, &0x40u32.to_le_bytes());
    x.extend(s);
    let (w, _, px) = icon(&file("a.3dsx", &x), 48).unwrap();
    assert_eq!((w, &px[..4]), (48, &[0, 0, 255, 255][..]));
    // GameCube: the banner, opaque white at its corner
    let mut g = gc();
    put(&mut g, 0x4020, &[0xFF, 0xFF]);
    let (w, h, px) = icon(&file("a.gcm", &g), 96).unwrap();
    assert_eq!((w, h, &px[..4]), (96, 32, &[255, 255, 255, 255][..]));
    // a PSP disc's ICON0.PNG
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(144, 80, image::Rgba([1, 2, 3, 255])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let p = iso("PSP GAME", "", &[("PSP_GAME/ICON0.PNG", &png)]);
    let (w, h, px) = icon(&file("a.iso", &p), 72).unwrap();
    assert_eq!((w, h, &px[..4]), (72, 40, &[1, 2, 3, 255][..]));
    // nothing in a cartridge without one, nor a broken file
    assert_eq!(icon(&file("a.sfc", &snes_rom()), 64), None);
    assert_eq!(icon(&file("b.nds", &[0; 100]), 64), None);
}

/// A GameCube disc as Dolphin's RVZ keeps it: the tables and each group
/// compressed with Zstandard, the second group RVZ-packed (its data, then a
/// run of junk), the first 0x80 bytes in the disc struct
fn rvz_of(d: &[u8], wia: bool) -> Vec<u8> {
    let z = |b: &[u8]| zstd::encode_all(b, 3).unwrap();
    let chunk = 0x8000usize;
    let mut groups: Vec<(Vec<u8>, bool, u32)> = Vec::new();
    for (i, c) in d.chunks(chunk).enumerate() {
        if wia {
            groups.push((c.to_vec(), false, 0));
        } else if i == 1 {
            // (packed: its first 0x6000 bytes, then 0x2000 bytes of "junk")
            let mut p = Vec::new();
            p.extend(0x6000u32.to_be_bytes());
            p.extend(&c[..0x6000]);
            p.extend((0x8000_0000u32 | 0x2000).to_be_bytes());
            p.extend([0u8; 68]);
            let n = p.len() as u32;
            groups.push((z(&p), true, n));
        } else {
            groups.push((z(c), true, 0));
        }
    }
    let raw = {
        let mut r = Vec::new();
        r.extend(0x80u64.to_be_bytes());
        r.extend((d.len() as u64 - 0x80).to_be_bytes());
        r.extend(0u32.to_be_bytes());
        r.extend((groups.len() as u32).to_be_bytes());
        r
    };
    let raw_t = if wia { raw.clone() } else { z(&raw) };
    // the file: head 0x48, disc struct 0xDC, the raw data table, the groups
    // table, the groups (each at a multiple of 4)
    let raw_at = 0x48 + 0xDC;
    let mut gt = Vec::new();
    let groups_at_table = raw_at + raw_t.len();
    let gsize = if wia { 8 } else { 12 };
    // (the group table's own size depends on its compression: written after)
    let mut data = Vec::new();
    let mut entries = Vec::new();
    for (b, packed, n) in &groups {
        entries.push((data.len(), b.len(), *packed, *n));
        data.extend(b);
        while data.len() % 4 != 0 {
            data.push(0);
        }
    }
    let mut try_len = 0usize;
    let mut g_t;
    loop {
        let data_at = (groups_at_table + try_len).div_ceil(4) * 4;
        gt.clear();
        for (at, n, packed, rn) in &entries {
            gt.extend((((data_at + at) / 4) as u32).to_be_bytes());
            gt.extend((*n as u32 | if *packed { 0x8000_0000 } else { 0 }).to_be_bytes());
            if !wia {
                gt.extend(rn.to_be_bytes());
            }
        }
        assert_eq!(gt.len(), entries.len() * gsize);
        g_t = if wia { gt.clone() } else { z(&gt) };
        if g_t.len() == try_len {
            break;
        }
        try_len = g_t.len();
    }
    let data_at = (groups_at_table + g_t.len()).div_ceil(4) * 4;
    let mut f = vec![0u8; 0x48 + 0xDC];
    put(&mut f, 0, if wia { b"WIA\x01" } else { b"RVZ\x01" });
    put(&mut f, 0x0C, &0xDCu32.to_be_bytes());
    put(&mut f, 0x24, &(d.len() as u64).to_be_bytes());
    let s = 0x48;
    put(&mut f, s, &1u32.to_be_bytes());
    put(&mut f, s + 4, &(if wia { 0u32 } else { 5 }).to_be_bytes());
    put(&mut f, s + 0x0C, &(chunk as u32).to_be_bytes());
    put(&mut f, s + 0x10, &d[..0x80]);
    put(&mut f, s + 0xB4, &1u32.to_be_bytes());
    put(&mut f, s + 0xB8, &(raw_at as u64).to_be_bytes());
    put(&mut f, s + 0xC0, &(raw_t.len() as u32).to_be_bytes());
    put(&mut f, s + 0xC4, &(groups.len() as u32).to_be_bytes());
    put(&mut f, s + 0xC8, &(groups_at_table as u64).to_be_bytes());
    put(&mut f, s + 0xD0, &(g_t.len() as u32).to_be_bytes());
    f.extend(&raw_t);
    f.extend(&g_t);
    f.resize(data_at, 0);
    f.extend(&data);
    f
}

#[test]
fn gamecube_rvz_and_wia_read_through() {
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, b: &[u8]| {
        let p = dir.path().join(name);
        std::fs::write(&p, b).unwrap();
        p
    };
    // (two groups of 32 KiB: the banner moved into the second, packed one)
    let mut d = gc();
    d.resize(0x10000, 0);
    put(&mut d, 0x2010, &0x9000u32.to_be_bytes());
    let bnr = d[0x4000..0x6000].to_vec();
    put(&mut d, 0x9000, &bnr);
    put(&mut d, 0x9020, &[0xFF, 0xFF]);
    for wia in [false, true] {
        let f = rvz_of(&d, wia);
        let ext = if wia { "wia" } else { "rvz" };
        let r = of(ext, f.clone()).unwrap();
        assert_eq!((r.get("Title"), r.get("Full Title"), r.get("Format")), (Some("TEST CUBE"), Some("The Test Cube"), Some(if wia { "WIA" } else { "RVZ" })));
        let (w, h, px) = icon(&file(&format!("a.{ext}"), &f), 96).unwrap();
        assert_eq!((w, h, &px[..4]), (96, 32, &[255, 255, 255, 255][..]));
    }
    // (a Wii disc's, or a broken one: its header still names it)
    let mut f = rvz_of(&d, false);
    put(&mut f, 0x48 + 0xC4, &0x7FFF_FFFFu32.to_be_bytes());
    assert_eq!(of("rvz", f).unwrap().get("Game ID"), Some("GTSE01"));
}
