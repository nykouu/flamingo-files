// SPDX-License-Identifier: GPL-3.0-or-later
//! Video game music (PSF and its kin, SPC, NDS SDAT, GBA, PS2…): what the
//! Info panel shows under "Music". The tags are read here (the PSF family's
//! `[TAG]` block, SPC's ID666); what the music is made of (its sound
//! driver, sequences, instruments, samples) comes from VGMTrans, through
//! `flamingo-vgminfo` (vgminfo/), when it is installed.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Extensions VGMTrans reads (its loaders and scanners): the PSF family,
/// SPC and its archives, NDS sound data, PS2 sound files and the ROMs that
/// hold them
pub const EXTS: &[&str] = &[
    "psf", "minipsf", "psflib", "psf2", "minipsf2", "psf2lib", "ssf", "minissf", "ssflib", "gsf", "minigsf", "gsflib", "2sf",
    "mini2sf", "2sflib", "spc", "sp2", "rsn", "sdat", "sq", "hd", "bd", "tsq", "tvb", "nds", "gba",
];

/// A ROM bigger than this is not scanned (it would take seconds)
const MAX_SCAN: u64 = 128 << 20;
/// How long VGMTrans may take on one file
const TIMEOUT: Duration = Duration::from_secs(8);

fn ext_of(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// A file the Music section is for (VGMTrans's formats, and NSF and GBS,
/// whose tags are read here)
pub fn is_candidate(p: &Path) -> bool {
    let e = ext_of(p);
    EXTS.contains(&e.as_str()) || matches!(e.as_str(), "nsf" | "gbs")
}

/// Extensions of the formats GStreamer's game music decoder (gst-plugins-bad's
/// gme, Game Music Emu) plays: NES, Game Boy, Mega Drive, PC Engine, MSX,
/// Atari and ZX Spectrum music, and SPC (one of EXTS)
const GME_EXTS: &[&str] = &["nsf", "nsfe", "gbs", "vgm", "gym", "hes", "kss", "sap", "ay"];

/// What a music file is, from its first bytes
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Sniff {
    /// Its content type (GStreamer's names where shared-mime-info has none)
    content_type: &'static str,
    label: &'static str,
    /// GStreamer plays it (with gst-plugins-bad's gme)
    gstreamer: bool,
}

fn sniff(p: &Path) -> Option<Sniff> {
    let ext = ext_of(p);
    if !EXTS.contains(&ext.as_str()) && !GME_EXTS.contains(&ext.as_str()) {
        return None;
    }
    let mut head = [0u8; 27];
    let n = std::fs::File::open(p).ok()?.read(&mut head).ok()?;
    let head = &head[..n];
    let s = |content_type, label, gstreamer| Some(Sniff { content_type, label, gstreamer });
    if head.starts_with(b"SNES-SPC700 Sound File Data") {
        return s("audio/x-spc", "SNES music (SPC)", true);
    }
    if head.starts_with(b"SDAT") {
        return Some(Sniff { content_type: "", label: "Nintendo DS sound data", gstreamer: false });
    }
    if head.len() >= 4 && &head[..3] == b"PSF" {
        // (the PSF family: its fourth byte names the console)
        let label = match head[3] {
            0x01 => "PlayStation music (PSF)",
            0x02 => "PlayStation 2 music (PSF2)",
            0x11 => "Sega Saturn music (SSF)",
            0x12 => "Dreamcast music (DSF)",
            0x21 => "Nintendo 64 music (USF)",
            0x22 => "Game Boy Advance music (GSF)",
            0x23 => "SNES music (SNSF)",
            0x24 => "Nintendo DS music (2SF)",
            0x25 => "Nintendo DS music (NCSF)",
            0x41 => "Capcom QSound music (QSF)",
            _ => "Video game music (PSF)",
        };
        // (shared-mime-info's own types; a library holds no song of its own)
        let ct = if ext.starts_with("mini") { "audio/x-minipsf" } else if ext.ends_with("lib") { "audio/x-psflib" } else { "audio/x-psf" };
        return s(ct, label, false);
    }
    let magic: &[(&[u8], &str, &str)] = &[
        (b"NESM\x1a", "audio/x-nsf", "NES music (NSF)"),
        (b"NSFE", "audio/x-nsf", "NES music (NSFe)"),
        (b"GBS", "audio/x-gbs", "Game Boy music (GBS)"),
        (b"Vgm ", "audio/x-vgm", "Video game music (VGM)"),
        (b"GYMX", "audio/x-gym", "Mega Drive music (GYM)"),
        (b"HESM", "audio/x-hes", "PC Engine music (HES)"),
        (b"KSCC", "audio/x-kss", "MSX music (KSS)"),
        (b"KSSX", "audio/x-kss", "MSX music (KSS)"),
        (b"SAP\r\n", "audio/x-sap", "Atari music (SAP)"),
        (b"ZXAYEMUL", "audio/x-ay", "ZX Spectrum music (AY)"),
    ];
    magic.iter().find(|m| head.starts_with(m.0)).and_then(|m| s(m.1, m.2, true))
}

/// What kind of music file it is, from its first bytes: the system's guess
/// by name calls a .psf a console font and a .spc a certificate
/// Its content type ("" where the system has none) and its name, from its
/// first bytes (both of [`content_type`] and [`kind`] with one read)
pub fn sniffed(p: &Path) -> Option<(&'static str, &'static str)> {
    sniff(p).map(|s| (s.content_type, s.label))
}

pub fn kind(p: &Path) -> Option<&'static str> {
    sniff(p).map(|s| s.label)
}

/// Its content type, from its first bytes, where the name's guess is wrong
/// (a music icon, music players to open it with)
pub fn content_type(p: &Path) -> Option<&'static str> {
    sniff(p).map(|s| s.content_type).filter(|c| !c.is_empty())
}

/// A name for the content types `content_type` gives that the system has
/// none for (where there is no file to read)
pub fn type_label(content_type: &str) -> Option<&'static str> {
    Some(match content_type {
        "audio/x-spc" => "SNES music (SPC)",
        "audio/x-nsf" => "NES music (NSF)",
        "audio/x-gbs" => "Game Boy music (GBS)",
        "audio/x-vgm" => "Video game music (VGM)",
        "audio/x-gym" => "Mega Drive music (GYM)",
        "audio/x-hes" => "PC Engine music (HES)",
        "audio/x-kss" => "MSX music (KSS)",
        "audio/x-sap" => "Atari music (SAP)",
        "audio/x-ay" => "ZX Spectrum music (AY)",
        _ => return None,
    })
}

/// Video game music GStreamer plays itself (its gme decoder): Some(true);
/// other video game music, Some(false); None for any other file
pub fn playable(p: &Path) -> Option<bool> {
    sniff(p).map(|s| s.gstreamer)
}

/// A MIDI file (standard MIDI, or RIFF's RMID), from its name and first bytes
pub fn is_midi(p: &Path) -> bool {
    if !matches!(ext_of(p).as_str(), "mid" | "midi" | "rmi" | "kar") {
        return false;
    }
    let mut head = [0u8; 12];
    let n = std::fs::File::open(p).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    head[..n].starts_with(b"MThd") || (n == 12 && &head[..4] == b"RIFF" && &head[8..12] == b"RMID")
}

/// The PSF family's consoles `flamingo-vgmplay` plays (vgminfo/vgmplay.cpp):
/// the Game Boy Advance's GSF
const RENDERED: &[u8] = &[0x22];

/// Music `render` can play into a WAV: MIDI (Flamingo Files' own
/// `--render-midi`), and video game music `flamingo-vgmplay` plays, when it
/// is installed (a song of its own, not a library of other songs' parts)
pub fn renders(p: &Path) -> bool {
    if is_midi(p) {
        return true;
    }
    if ext_of(p).ends_with("lib") {
        return false;
    }
    let mut head = [0u8; 4];
    let read = std::fs::File::open(p).and_then(|mut f| f.read_exact(&mut head)).is_ok();
    read && &head[..3] == b"PSF" && RENDERED.contains(&head[3]) && player().is_some()
}

/// How many played songs the cache keeps
const CACHE_SONGS: usize = 16;
/// How long playing one song may take
const RENDER_TIMEOUT: Duration = Duration::from_secs(90);

/// `p` played into a WAV, in the cache (`~/.cache/flamingo-files/music`):
/// made once per file and change, the oldest dropped past CACHE_SONGS.
/// Slow (seconds): away from the window.
pub fn render(p: &Path) -> Option<PathBuf> {
    render_in(p, &crate::paths::cache_dir().join("music"))
}

fn render_in(p: &Path, dir: &Path) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let meta = std::fs::metadata(p).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    p.hash(&mut h);
    meta.len().hash(&mut h);
    meta.modified().ok().hash(&mut h);
    std::fs::create_dir_all(dir).ok()?;
    let out = dir.join(format!("{:016x}.wav", h.finish()));
    if out.is_file() {
        return Some(out);
    }
    // (MIDI: this program again, `--render-midi`; else the player)
    let mut cmd = if is_midi(p) {
        let mut c = Command::new(std::env::current_exe().ok()?);
        c.arg("--render-midi");
        c
    } else {
        Command::new(player()?)
    };
    let mut child = cmd.arg(p).arg(&out).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()?;
    let start = Instant::now();
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if start.elapsed() < RENDER_TIMEOUT => std::thread::sleep(Duration::from_millis(30)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    prune(dir);
    (ok && out.is_file()).then_some(out)
}

/// The cache's songs past the newest CACHE_SONGS go, and any unfinished one
fn prune(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut songs: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for e in rd.flatten() {
        let path = e.path();
        let when = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
        if path.extension().is_some_and(|x| x == "part") {
            // (one being written now is young: left alone)
            if when.elapsed().is_ok_and(|d| d > RENDER_TIMEOUT) {
                let _ = std::fs::remove_file(&path);
            }
        } else if path.extension().is_some_and(|x| x == "wav") {
            songs.push((when, path));
        }
    }
    songs.sort_by_key(|s| std::cmp::Reverse(s.0));
    for (_, old) in songs.into_iter().skip(CACHE_SONGS) {
        let _ = std::fs::remove_file(old);
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct VgmInfo {
    pub rows: Vec<(&'static str, String)>,
}

/// The Music section's rows for `p`, or None when there is nothing to say.
pub fn info(p: &Path) -> Option<VgmInfo> {
    if !is_candidate(p) {
        return None;
    }
    let ext = ext_of(p);
    let mut tag = match ext.as_str() {
        "spc" => spc_tag(p),
        "nsf" | "gbs" => nes_gb_tag(p),
        e if e.contains("sf") => psf_tag(p),
        _ => Tag::default(),
    };
    // (VGMTrans reads none of NSF and GBS)
    let found = (EXTS.contains(&ext.as_str()) && std::fs::metadata(p).is_ok_and(|m| m.len() <= MAX_SCAN))
        .then(|| helper().and_then(|h| scan(&h, p)))
        .flatten();
    if let Some(f) = &found {
        tag.fill_from(&f.tag);
    }
    let mut rows = tag.rows();
    if let Some(f) = found {
        rows.extend(f.rows());
    }
    // (a ROM with no music found says nothing: its Game section does)
    if rows.is_empty() { None } else { Some(VgmInfo { rows }) }
}

// ------------------------------------------------------------------ tags

#[derive(Debug, Default, Clone, PartialEq)]
struct Tag {
    /// How many songs the file holds (NSF, GBS)
    songs: u8,
    title: String,
    game: String,
    artist: String,
    year: String,
    genre: String,
    copyright: String,
    ripper: String,
    comment: String,
    seconds: Option<f64>,
}

impl Tag {
    fn fill_from(&mut self, o: &Tag) {
        for (mine, theirs) in [(&mut self.title, &o.title), (&mut self.game, &o.game), (&mut self.artist, &o.artist), (&mut self.comment, &o.comment)] {
            if mine.is_empty() {
                mine.clone_from(theirs);
            }
        }
        if self.seconds.is_none() {
            self.seconds = o.seconds;
        }
    }

    fn rows(&self) -> Vec<(&'static str, String)> {
        let mut r = Vec::new();
        for (k, v) in [("Title", &self.title), ("Game", &self.game), ("Artist", &self.artist), ("Year", &self.year), ("Genre", &self.genre)] {
            if !v.is_empty() {
                r.push((k, v.clone()));
            }
        }
        if let Some(s) = self.seconds.filter(|s| *s > 0.0) {
            r.push(("Length", length(s)));
        }
        if self.songs > 1 {
            r.push(("Songs", format!("{}", self.songs)));
        }
        for (k, v) in [("Copyright", &self.copyright), ("Ripped By", &self.ripper), ("Comment", &self.comment)] {
            if !v.is_empty() {
                r.push((k, v.clone()));
            }
        }
        r
    }
}

/// "2:30", "1:02:05"
fn length(s: f64) -> String {
    let t = s.round() as u64;
    if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) }
}

/// Text from a file: UTF-8 when it is, else Latin-1 (older rips); trimmed
fn text(b: &[u8]) -> String {
    let b = &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())];
    match std::str::from_utf8(b) {
        Ok(s) => s.trim().to_string(),
        Err(_) => b.iter().map(|&c| c as char).collect::<String>().trim().to_string(),
    }
}

/// "2:30.5", "150", "1:02:05" → seconds
fn parse_length(s: &str) -> Option<f64> {
    let s = s.trim().replace(',', ".");
    if s.is_empty() {
        return None;
    }
    let mut secs = 0.0;
    for part in s.split(':') {
        secs = secs * 60.0 + part.trim().parse::<f64>().ok()?;
    }
    Some(secs)
}

/// The PSF family's tags: "[TAG]" then `key=value` lines after the program
/// (psf_format.txt). A key given twice continues the value on a new line.
fn psf_tag(p: &Path) -> Tag {
    let Ok(mut f) = std::fs::File::open(p) else { return Tag::default() };
    let mut head = [0u8; 16];
    if f.read_exact(&mut head).is_err() || &head[..3] != b"PSF" {
        return Tag::default();
    }
    let reserved = u32::from_le_bytes(head[4..8].try_into().unwrap()) as u64;
    let program = u32::from_le_bytes(head[8..12].try_into().unwrap()) as u64;
    let mut rest = Vec::new();
    // (the tag is at most 50000 bytes)
    let skip = reserved + program;
    if std::io::copy(&mut (&mut f).take(skip), &mut std::io::sink()).ok() != Some(skip) || f.take(50_000 + 5).read_to_end(&mut rest).is_err() {
        return Tag::default();
    }
    let Some(body) = rest.strip_prefix(b"[TAG]") else { return Tag::default() };
    parse_psf_tags(body)
}

fn parse_psf_tags(body: &[u8]) -> Tag {
    let mut t = Tag::default();
    let mut last: Option<String> = None;
    for line in body.split(|&c| c == b'\n') {
        let Some(eq) = line.iter().position(|&c| c == b'=') else { continue };
        let key = text(&line[..eq]).to_lowercase();
        let value = text(&line[eq + 1..]);
        let field = match key.as_str() {
            "title" => &mut t.title,
            "game" => &mut t.game,
            "artist" => &mut t.artist,
            "year" => &mut t.year,
            "genre" => &mut t.genre,
            "copyright" => &mut t.copyright,
            // (each console's own word for who ripped it)
            "psfby" | "2sfby" | "gsfby" | "ssfby" | "dsfby" | "usfby" | "snsfby" => &mut t.ripper,
            "comment" => &mut t.comment,
            "length" => {
                t.seconds = parse_length(&value);
                continue;
            }
            _ => continue,
        };
        if last.as_deref() == Some(key.as_str()) && !field.is_empty() {
            field.push('\n');
            field.push_str(&value);
        } else {
            *field = value;
        }
        last = Some(key);
    }
    t
}

/// NSF's and GBS's title, artist and copyright (32 bytes each), and how
/// many songs they hold
fn nes_gb_tag(p: &Path) -> Tag {
    let Ok(mut f) = std::fs::File::open(p) else { return Tag::default() };
    let mut h = [0u8; 0x70];
    if f.read_exact(&mut h).is_err() {
        return Tag::default();
    }
    let (songs, at) = if h.starts_with(b"NESM\x1a") {
        (h[6], 0x0E)
    } else if h.starts_with(b"GBS") {
        (h[4], 0x10)
    } else {
        return Tag::default();
    };
    Tag {
        title: text(&h[at..at + 32]),
        artist: text(&h[at + 32..at + 64]),
        copyright: text(&h[at + 64..at + 96]),
        songs,
        ..Tag::default()
    }
}

/// SPC's ID666 tag, text or binary (the two layouts differ after the date).
fn spc_tag(p: &Path) -> Tag {
    let Ok(mut f) = std::fs::File::open(p) else { return Tag::default() };
    let mut h = vec![0u8; 0x100];
    if f.read_exact(&mut h).is_err() || !h.starts_with(b"SNES-SPC700 Sound File Data") || h[0x23] != 0x1a {
        return Tag::default();
    }
    let mut t = Tag {
        title: text(&h[0x2E..0x4E]),
        game: text(&h[0x4E..0x6E]),
        ripper: text(&h[0x6E..0x7E]),
        comment: text(&h[0x7E..0x9E]),
        ..Tag::default()
    };
    // (text layout: digits or nothing where the binary one has a date's bytes)
    let digits = |b: &[u8]| b.iter().all(|&c| c == 0 || c.is_ascii_digit() || c == b'/' || c == b'-');
    let textual = digits(&h[0x9E..0xA9]) && digits(&h[0xA9..0xB1]) && h[0xA9..0xB1].iter().any(|&c| c != 0);
    if textual {
        t.seconds = text(&h[0xA9..0xAC]).parse::<f64>().ok();
        t.artist = text(&h[0xB1..0xD1]);
    } else {
        let s = u32::from_le_bytes([h[0xA9], h[0xAA], h[0xAB], 0]);
        t.seconds = (s > 0).then_some(s as f64);
        t.artist = text(&h[0xB0..0xD0]);
    }
    // (its date is the dump's, not the game's year: left out)
    t
}

// ------------------------------------------------------------- VGMTrans

/// What VGMTrans found
#[derive(Debug, Default, PartialEq)]
struct Found {
    tag: Tag,
    formats: Vec<String>,
    sequences: usize,
    tracks: usize,
    instrument_sets: usize,
    instruments: usize,
    samples: usize,
    collections: Vec<String>,
}

impl Found {
    fn rows(&self) -> Vec<(&'static str, String)> {
        let mut r = Vec::new();
        if !self.formats.is_empty() {
            r.push(("Sound Driver", self.formats.join(", ")));
        }
        let count = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        if self.sequences > 0 {
            let mut s = count(self.sequences, "sequence", "sequences");
            if self.tracks > 0 {
                s += &format!(" ({})", count(self.tracks, "track", "tracks"));
            }
            r.push(("Sequences", s));
        }
        if self.instrument_sets > 0 {
            let mut s = count(self.instruments, "instrument", "instruments");
            if self.instrument_sets > 1 {
                s += &format!(" in {} sets", self.instrument_sets);
            }
            r.push(("Instruments", s));
        }
        if self.samples > 0 {
            r.push(("Samples", count(self.samples, "sample", "samples")));
        }
        if !self.collections.is_empty() {
            // (a ROM can hold hundreds: the first few, and how many more)
            let mut names: Vec<String> = self.collections.iter().take(4).cloned().collect();
            if self.collections.len() > 4 {
                names.push(format!("and {} more", self.collections.len() - 4));
            }
            r.push(("Songs", names.join("\n")));
        }
        r
    }
}

/// VGMTrans's names for the formats it reads, as people know them
fn format_label(name: &str) -> String {
    let known = match name {
        "NinSnes" => "Nintendo SNES (N-SPC)",
        "AkaoSnes" => "Square SNES (AKAO)",
        "SuzukiSnes" => "Square SNES (Suzuki)",
        "ItikitiSnes" => "Square SNES (Itikiti)",
        "CapcomSnes" => "Capcom SNES",
        "KonamiSnes" => "Konami SNES",
        "NamcoSnes" => "Namco SNES",
        "RareSnes" => "Rare SNES",
        "HudsonSnes" => "Hudson SNES",
        "ChunSnes" => "Chunsoft SNES",
        "CompileSnes" => "Compile SNES",
        "FalcomSnes" => "Falcom SNES",
        "GraphResSnes" => "Graphic Research SNES",
        "HeartBeatSnes" => "HeartBeat SNES",
        "MoriSnes" => "Mori SNES",
        "NeverlandSnes" => "Neverland SNES",
        "PandoraBoxSnes" => "Pandora Box SNES",
        "PrismSnes" => "Prism SNES",
        "SoftCreatSnes" => "Software Creations SNES",
        "AsciiShuichiSnes" => "ASCII (Shuichi) SNES",
        "PS1" => "PlayStation SEQ/VAB",
        "Akao" => "Square PlayStation (AKAO)",
        "FFT" => "Final Fantasy Tactics (SMDS)",
        "HeartBeatPS1" => "HeartBeat PlayStation",
        "KonamiPS1" => "Konami PlayStation (KDT1)",
        "TamSoftPS1" => "TamSoft PlayStation",
        "TriAcePS1" => "tri-Ace PlayStation",
        "HOSA" => "PlayStation (HOSA)",
        "SonyPS2" => "PlayStation 2",
        "SquarePS2" => "Square PlayStation 2",
        "MP2k" => "Game Boy Advance (MP2k)",
        "NDS" => "Nintendo DS (SDAT)",
        "SegSat" => "Sega Saturn",
        "CPS1" => "Capcom CPS-1",
        "CPS2" => "Capcom CPS-2",
        "CPS3" => "Capcom CPS-3",
        "KonamiArcade" => "Konami Arcade",
        "KonamiTMNT2" => "Konami Arcade (TMNT2)",
        "Org" => "Cave Story (Organya)",
        _ => "",
    };
    if known.is_empty() { name.to_string() } else { known.to_string() }
}

fn parse_found(json: &str) -> Option<Found> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let files = v.get("files")?.as_array()?;
    let s = |o: &serde_json::Value, k: &str| o.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
    let n = |o: &serde_json::Value, k: &str| o.get(k).and_then(|x| x.as_u64()).unwrap_or(0) as usize;
    let mut f = Found::default();
    if let Some(t) = v.get("tag") {
        f.tag = Tag {
            title: s(t, "title"),
            game: s(t, "game"),
            artist: s(t, "artist"),
            comment: s(t, "comment"),
            seconds: t.get("length").and_then(|x| x.as_f64()),
            ..Tag::default()
        };
    }
    for file in files {
        let label = format_label(&s(file, "format"));
        if !label.is_empty() && !f.formats.contains(&label) {
            f.formats.push(label);
        }
        match s(file, "kind").as_str() {
            "sequence" => {
                f.sequences += 1;
                f.tracks += n(file, "tracks");
            }
            "instruments" => {
                f.instrument_sets += 1;
                f.instruments += n(file, "instruments");
            }
            "samples" => f.samples += n(file, "samples"),
            _ => {}
        }
    }
    f.collections = v.get("collections").and_then(|c| c.as_array()).map(|c| c.iter().filter_map(|x| x.as_str()).map(str::to_string).collect()).unwrap_or_default();
    Some(f)
}

/// `flamingo-vgminfo`: FLAMINGO_VGMINFO, beside this program, in the
/// package's libexec folder (system, Flatpak, ~/.local), then PATH
pub fn helper() -> Option<PathBuf> {
    find_program("flamingo-vgminfo", "FLAMINGO_VGMINFO")
}

/// `flamingo-vgmplay`, found as `helper` is (FLAMINGO_VGMPLAY)
pub fn player() -> Option<PathBuf> {
    find_program("flamingo-vgmplay", "FLAMINGO_VGMPLAY")
}

fn find_program(name: &str, env: &str) -> Option<PathBuf> {
    let mut cands: Vec<PathBuf> = Vec::new();
    if let Some(p) = std::env::var_os(env) {
        cands.push(p.into());
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        cands.push(dir.join(name));
        cands.push(dir.join("../libexec/flamingo-files").join(name));
        cands.push(dir.join("../lib/flamingo-files").join(name));
    }
    for d in ["/usr/libexec/flamingo-files", "/usr/lib/flamingo-files", "/app/libexec/flamingo-files", "/usr/local/libexec/flamingo-files"] {
        cands.push(Path::new(d).join(name));
    }
    if let Some(h) = std::env::var_os("HOME") {
        cands.push(Path::new(&h).join(".local/libexec/flamingo-files").join(name));
    }
    if let Some(path) = std::env::var_os("PATH") {
        cands.extend(std::env::split_paths(&path).map(|d| d.join(name)));
    }
    cands.into_iter().find(|p| p.is_file())
}

/// Run the helper on `p`, at most TIMEOUT
fn scan(helper: &Path, p: &Path) -> Option<Found> {
    let mut child = Command::new(helper).arg(p).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        s
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < TIMEOUT => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    parse_found(&reader.join().ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn psf_tags() {
        let t = parse_psf_tags(b"title=Prelude\ngame=Test Game\nartist=Someone\nyear=1999\ncomment=line one\ncomment=line two\nlength=2:30.4\n2sfby=Ripper\nfade=10\n");
        assert_eq!(t.title, "Prelude");
        assert_eq!(t.comment, "line one\nline two");
        assert_eq!(t.ripper, "Ripper");
        assert_eq!(t.seconds, Some(150.4));
        assert_eq!(t.rows().iter().map(|r| r.0).collect::<Vec<_>>(), ["Title", "Game", "Artist", "Year", "Length", "Ripped By", "Comment"]);
        assert_eq!(length(150.4), "2:30");
        assert_eq!(length(3725.0), "1:02:05");
        // Latin-1 from an old rip
        assert_eq!(parse_psf_tags(b"artist=Bj\xf6rk\n").artist, "Bj\u{f6}rk");
    }

    #[test]
    fn spc_and_psf_files() {
        let d = tempfile::tempdir().unwrap();
        let mut b = vec![0u8; 0x10200];
        b[..33].copy_from_slice(b"SNES-SPC700 Sound File Data v0.30");
        b[0x21] = 0x1a;
        b[0x22] = 0x1a;
        b[0x23] = 0x1a;
        let put = |b: &mut Vec<u8>, o: usize, s: &str| b[o..o + s.len()].copy_from_slice(s.as_bytes());
        put(&mut b, 0x2E, "Terra's Theme");
        put(&mut b, 0x4E, "Final Fantasy VI");
        put(&mut b, 0x6E, "Dumper");
        put(&mut b, 0x9E, "12/22/2026");
        put(&mut b, 0xA9, "180");
        put(&mut b, 0xAC, "10000");
        put(&mut b, 0xB1, "Nobuo Uematsu");
        let spc = d.path().join("a.spc");
        std::fs::write(&spc, &b).unwrap();
        let t = spc_tag(&spc);
        assert_eq!((t.title.as_str(), t.game.as_str(), t.artist.as_str(), t.ripper.as_str(), t.seconds), ("Terra's Theme", "Final Fantasy VI", "Nobuo Uematsu", "Dumper", Some(180.0)));
        // Binary layout: the length as bytes, the artist a byte earlier.
        let mut bin = b.clone();
        bin[0x9E..0xD1].fill(0);
        bin[0xA9] = 200;
        put(&mut bin, 0xB0, "Someone");
        std::fs::write(&spc, &bin).unwrap();
        let t = spc_tag(&spc);
        assert_eq!((t.seconds, t.artist.as_str()), (Some(200.0), "Someone"));

        let psf = d.path().join("b.minipsf");
        let mut p = b"PSF\x01".to_vec();
        p.extend(0u32.to_le_bytes());
        p.extend(4u32.to_le_bytes());
        p.extend(0u32.to_le_bytes());
        p.extend(b"abcd[TAG]title=Song\n_lib=x.psflib\n");
        std::fs::write(&psf, &p).unwrap();
        assert_eq!(psf_tag(&psf).title, "Song");
        assert_eq!(kind(&psf), Some("PlayStation music (PSF)"));
        assert_eq!((content_type(&psf), playable(&psf)), (Some("audio/x-minipsf"), Some(false)));
        assert_eq!((content_type(&spc), playable(&spc)), (Some("audio/x-spc"), Some(true)));
        // NSF: GStreamer plays it; its tags and songs.
        let nsf = d.path().join("c.nsf");
        let mut n = vec![0u8; 0x80];
        n[..5].copy_from_slice(b"NESM\x1a");
        n[6] = 12;
        n[0x0E..0x0E + 11].copy_from_slice(b"Mega Man 2\0");
        n[0x2E..0x2E + 13].copy_from_slice(b"Takashi Tateishi"[..13].as_ref());
        std::fs::write(&nsf, &n).unwrap();
        assert_eq!((kind(&nsf), content_type(&nsf), playable(&nsf)), (Some("NES music (NSF)"), Some("audio/x-nsf"), Some(true)));
        let rows = info(&nsf).unwrap().rows;
        assert_eq!(rows, vec![("Title", "Mega Man 2".into()), ("Artist", "Takashi Tatei".into()), ("Songs", "12".into())]);
        assert_eq!(playable(Path::new("/nonexistent.mp3")), None);
        assert_eq!(type_label("audio/x-gbs"), Some("Game Boy music (GBS)"));
        assert_eq!(kind(&spc), Some("SNES music (SPC)"));
        // A console font named .psf is not one.
        std::fs::write(d.path().join("f.psf"), [0x36, 0x04, 0, 8]).unwrap();
        assert_eq!(kind(&d.path().join("f.psf")), None);
        assert!(is_candidate(&psf) && !is_candidate(Path::new("a.mp3")));
    }

    #[test]
    fn what_the_player_plays() {
        let d = tempfile::tempdir().unwrap();
        let gsf = d.path().join("a.minigsf");
        std::fs::write(&gsf, b"PSF\x22\0\0\0\0\0\0\0\0\0\0\0\0").unwrap();
        let lib = d.path().join("a.gsflib");
        std::fs::write(&lib, b"PSF\x22\0\0\0\0\0\0\0\0\0\0\0\0").unwrap();
        let psf = d.path().join("a.psf");
        std::fs::write(&psf, b"PSF\x01\0\0\0\0\0\0\0\0\0\0\0\0").unwrap();
        // (with a player of its own: a script standing in)
        let player = d.path().join("player");
        std::fs::write(&player, "#!/bin/sh\nprintf RIFF > \"$2\"\n").unwrap();
        std::fs::set_permissions(&player, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        unsafe { std::env::set_var("FLAMINGO_VGMPLAY", &player) };
        assert!(renders(&gsf) && !renders(&lib) && !renders(&psf));
        let mid = d.path().join("a.mid");
        std::fs::write(&mid, b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0").unwrap();
        assert!(is_midi(&mid) && renders(&mid));
        std::fs::write(&mid, b"not a midi").unwrap();
        assert!(!is_midi(&mid));
        let cache = d.path().join("cache");
        let wav = render_in(&gsf, &cache).unwrap();
        assert_eq!(std::fs::read(&wav).unwrap(), b"RIFF");
        // (the same file again: the cache's copy)
        assert_eq!(render_in(&gsf, &cache), Some(wav));
        unsafe { std::env::remove_var("FLAMINGO_VGMPLAY") };
    }

    #[test]
    fn what_vgmtrans_found() {
        let f = parse_found(r#"{"collections":["Overworld","Battle","Boss","Town","Cave"],"files":[
            {"format":"NinSnes","kind":"sequence","name":"Seq","tracks":8},
            {"format":"NinSnes","kind":"instruments","name":"Set","instruments":12},
            {"format":"NinSnes","kind":"samples","name":"Samps","samples":20},
            {"format":"PS1","kind":"sequence","name":"PS1 Seq","tracks":0}],
            "tag":{"title":"T","length":150.0}}"#).unwrap();
        let rows = f.rows();
        assert_eq!(rows[0], ("Sound Driver", "Nintendo SNES (N-SPC), PlayStation SEQ/VAB".into()));
        assert_eq!(rows[1], ("Sequences", "2 sequences (8 tracks)".into()));
        assert_eq!(rows[2], ("Instruments", "12 instruments".into()));
        assert_eq!(rows[3], ("Samples", "20 samples".into()));
        assert_eq!(rows[4], ("Songs", "Overworld\nBattle\nBoss\nTown\nand 1 more".into()));
        assert_eq!(f.tag.seconds, Some(150.0));
        let empty = parse_found(r#"{"collections":[],"files":[]}"#).unwrap();
        assert!(empty.rows().is_empty());
        assert!(parse_found("{}").is_none());
    }
}
