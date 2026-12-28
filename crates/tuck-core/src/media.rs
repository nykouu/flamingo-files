// SPDX-License-Identifier: GPL-3.0-or-later
//! Media addons: convert or compress images with ImageMagick (or FFmpeg),
//! convert videos and audio with FFmpeg. Results are written next to the originals under a
//! free name; the originals are left alone unless `replace_originals` sends them to the Trash.

use crate::i18n::t;
use crate::tr;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use crate::names;
use crate::ops::{Cancel, Observer, OpError, Progress};

/// What a conversion produced.
#[derive(Debug, Default)]
pub struct Outcome {
    pub made: Vec<PathBuf>,
    /// The file each of `made` was converted from (same order).
    pub sources: Vec<PathBuf>,
    /// The originals that went to the Trash (`replace_originals`).
    pub replaced: usize,
    pub errors: Vec<OpError>,
    /// Size of the inputs and of the outputs that were made, in bytes.
    pub before: u64,
    pub after: u64,
    pub cancelled: bool,
}

// ------------------------------------------------------------------ images

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Webp,
    Avif,
    Jxl,
    Heic,
    Jpeg,
    Png,
    Tiff,
    Gif,
    Bmp,
    Ico,
}

impl ImageFormat {
    pub const ALL: [ImageFormat; 10] =
        [Self::Webp, Self::Avif, Self::Jxl, Self::Heic, Self::Jpeg, Self::Png, Self::Tiff, Self::Gif, Self::Bmp, Self::Ico];

    pub fn label(self) -> &'static str {
        match self {
            Self::Webp => "WebP",
            Self::Avif => "AVIF",
            Self::Jxl => "JPEG XL",
            Self::Heic => "HEIC",
            Self::Jpeg => "JPEG",
            Self::Png => "PNG",
            Self::Tiff => "TIFF",
            Self::Gif => "GIF",
            Self::Bmp => "BMP",
            Self::Ico => t("Icon (ICO)"),
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Self::Webp => "webp",
            Self::Avif => "avif",
            Self::Jxl => "jxl",
            Self::Heic => "heic",
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::Tiff => "tif",
            Self::Gif => "gif",
            Self::Bmp => "bmp",
            Self::Ico => "ico",
        }
    }

    pub fn lossy(self) -> bool {
        matches!(self, Self::Webp | Self::Avif | Self::Jxl | Self::Heic | Self::Jpeg)
    }

    /// ImageMagick's name for it (the prefix of the output's name)
    fn magick(self) -> &'static str {
        match self {
            Self::Jpeg => "jpeg",
            Self::Tiff => "tiff",
            f => f.ext(),
        }
    }

    /// FFmpeg can write it too (where ImageMagick is not installed): it has
    /// no HEIC or ICO encoder
    pub fn ffmpeg(self) -> bool {
        !matches!(self, Self::Heic | Self::Ico)
    }

    /// Keeps an animation (a GIF's or a WebP's frames)
    fn animates(self) -> bool {
        matches!(self, Self::Webp | Self::Gif)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageOptions {
    pub format: ImageFormat,
    /// 1–100, for lossy formats; 0: the original's own (Same as Original).
    pub quality: u8,
    /// Shrink so neither side is longer (never enlarges).
    pub max_side: Option<u32>,
}

/// Picture extensions ImageMagick reads (a file of several pictures, an
/// animation, an icon or a layered PSD, gives its first, unless the format
/// it becomes can animate). Camera RAW needs ImageMagick's LibRaw delegate,
/// SVG its librsvg one.
pub const IMAGE_EXTS: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "png", "apng", "webp", "avif", "heic", "heif", "jxl", "jp2", "j2k", "bmp", "tif", "tiff", "gif",
    "ico", "cur", "tga", "psd", "xcf", "svg", "svgz", "ppm", "pgm", "pbm", "pnm", "pam", "pcx", "qoi", "dds", "exr", "hdr", "xpm",
    "dng", "cr2", "cr3", "nef", "nrw", "arw", "srf", "sr2", "orf", "rw2", "raf", "pef", "srw", "x3f", "3fr", "kdc", "dcr", "mrw",
];

/// Formats that hold several pictures or an animation
fn many_frames(p: &Path) -> bool {
    matches!(ext_of(p).as_str(), "gif" | "apng" | "webp" | "ico" | "cur" | "tif" | "tiff" | "psd" | "xcf")
}

/// Formats that can be animated
fn animated_input(p: &Path) -> bool {
    matches!(ext_of(p).as_str(), "gif" | "apng" | "webp")
}

fn ext_of(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

pub fn is_image(p: &Path) -> bool {
    IMAGE_EXTS.contains(&ext_of(p).as_str())
}

/// The files `inputs` stand for: images as they are, and every image inside
/// folders (recursively, skipping hidden ones).
pub fn collect(inputs: &[PathBuf], want: fn(&Path) -> bool) -> Vec<PathBuf> {
    fn walk(dir: &Path, want: fn(&Path) -> bool, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = rd.flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                walk(&e.path(), want, out);
            } else if ft.is_file() && want(&e.path()) {
                out.push(e.path());
            }
        }
    }
    let mut out = Vec::new();
    for p in inputs {
        if p.is_dir() {
            walk(p, want, &mut out);
        } else if want(p) {
            out.push(p.clone());
        }
    }
    out
}

/// A free name next to `input` with extension `ext`.
pub fn output_for(input: &Path, ext: &str, taken: &dyn Fn(&str) -> bool) -> PathBuf {
    let dir = input.parent().unwrap_or(Path::new("."));
    let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    dir.join(names::unique_name(dir, &format!("{stem}.{ext}"), taken))
}

/// ImageMagick arguments (after the program name).
pub fn image_args(input: &Path, output: &Path, o: &ImageOptions) -> Vec<OsString> {
    let keep_frames = o.format.animates() && animated_input(input);
    let mut first = OsString::from(input);
    if many_frames(input) && !keep_frames {
        // (the first picture: one file out, a PSD's flattened layer)
        first.push("[0]");
    }
    let mut a: Vec<OsString> = vec![first];
    if keep_frames {
        // (each frame whole before it is resized)
        a.push("-coalesce".into());
    }
    a.push("-auto-orient".into());
    // (an icon holds 256 px at most)
    let side = if o.format == ImageFormat::Ico { Some(o.max_side.unwrap_or(256).min(256)) } else { o.max_side };
    if let Some(n) = side {
        a.extend(["-resize".into(), format!("{n}x{n}>").into()]);
    }
    // Camera data and profiles are most of a small file; drop them.
    a.push("-strip".into());
    match o.format {
        f if f.lossy() => a.extend(["-quality".into(), image_quality(input, o).to_string().into()]),
        ImageFormat::Png => a.extend(["-define".into(), "png:compression-level=9".into()]),
        // (lossless, and read everywhere)
        ImageFormat::Tiff => a.extend(["-compress".into(), "lzw".into()]),
        ImageFormat::Gif if keep_frames => a.extend(["-layers".into(), "optimize".into()]),
        _ => {}
    }
    // The prefix fixes the format whatever the name says.
    let mut out = OsString::from(format!("{}:", o.format.magick()));
    out.push(output);
    a.push(out);
    a
}

/// FFmpeg arguments for one image, where ImageMagick is not installed
/// (FFmpeg reads and writes every format offered; camera data dropped)
pub fn image_args_ffmpeg(input: &Path, output: &Path, o: &ImageOptions) -> Vec<OsString> {
    let q = image_quality(input, o) as u32;
    let mut a: Vec<OsString> = ["-hide_banner", "-nostdin", "-loglevel", "error", "-y", "-i"].map(OsString::from).to_vec();
    a.push(input.into());
    let keep_frames = o.format.animates() && animated_input(input);
    if !keep_frames {
        a.extend(["-frames:v".into(), "1".into()]);
    }
    a.extend(["-map_metadata".into(), "-1".into()]);
    // (never larger: only when a side is longer than n; a GIF's own
    // 256-colour palette after it, in the same filter)
    let mut vf: Vec<String> = Vec::new();
    if let Some(n) = o.max_side {
        vf.push(format!("scale='if(gt(iw,ih),min({n},iw),-2)':'if(gt(iw,ih),-2,min({n},ih))'"));
    }
    if o.format == ImageFormat::Gif {
        vf.push("split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse".into());
    }
    if !vf.is_empty() {
        a.extend(["-vf".into(), vf.join(",").into()]);
    }
    match o.format {
        ImageFormat::Webp => a.extend(["-c:v", "libwebp", "-quality", &q.to_string()].map(OsString::from)),
        // (AV1 still image: quality 100 → crf 0, 1 → 63)
        ImageFormat::Avif => a.extend(["-c:v", "libaom-av1", "-still-picture", "1", "-crf", &(63 - q * 63 / 100).to_string(), "-cpu-used", "6"].map(OsString::from)),
        // (JPEG's scale: 2 best to 31)
        ImageFormat::Jpeg => a.extend(["-q:v", &(2 + (100 - q) * 29 / 100).to_string()].map(OsString::from)),
        ImageFormat::Png => a.extend(["-compression_level", "9"].map(OsString::from)),
        // (libjxl's distance: 0 lossless … about 1 at 90, 9 at 10)
        ImageFormat::Jxl => a.extend(["-c:v", "libjxl", "-distance", &format!("{:.1}", 0.1 + (100 - q.min(100)) as f32 * 0.09)].map(OsString::from)),
        _ => {}
    }
    if keep_frames {
        a.extend(["-loop".into(), "0".into()]);
    }
    // (the format whatever the name says; the others as single pictures)
    a.extend(["-f".into(), match o.format {
        ImageFormat::Webp => "webp",
        ImageFormat::Avif => "avif",
        ImageFormat::Gif => "gif",
        _ => "image2",
    }
    .into()]);
    let single = match o.format {
        ImageFormat::Jpeg => Some("mjpeg"),
        ImageFormat::Png => Some("png"),
        ImageFormat::Tiff => Some("tiff"),
        ImageFormat::Bmp => Some("bmp"),
        // (its encoder chosen above)
        ImageFormat::Jxl => Some(""),
        _ => None,
    };
    if let Some(c) = single {
        if !c.is_empty() {
            a.extend(["-c:v".into(), c.into()]);
        }
        a.extend(["-update".into(), "1".into()]);
    }
    a.push(output.into());
    a
}

/// Convert `files` with ImageMagick (`program` is `magick` or `convert`),
/// or FFmpeg when that is what there is (`ffmpeg`), a few at a time.
pub fn convert_images(program: &str, files: &[PathBuf], o: &ImageOptions, obs: &mut dyn Observer, cancel: &Cancel) -> Outcome {
    let total = files.len() as u64;
    let next = AtomicUsize::new(0);
    // Reserve output names up front so parallel workers never collide.
    let mut reserved: std::collections::HashSet<PathBuf> = Default::default();
    let outputs: Vec<PathBuf> = files
        .iter()
        .map(|f| {
            let dir = f.parent().unwrap_or(Path::new("."));
            let p = output_for(f, o.format.ext(), &|n| reserved.contains(&dir.join(n)));
            reserved.insert(p.clone());
            p
        })
        .collect();
    let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(1, 4);
    let (tx, rx) = mpsc::channel::<(usize, Result<(), String>)>();
    let mut out = Outcome::default();
    std::thread::scope(|s| {
        for _ in 0..workers {
            let tx = tx.clone();
            let (next, outputs) = (&next, &outputs);
            s.spawn(move || loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= files.len() || cancel.is_cancelled() {
                    return;
                }
                let args = if program == "ffmpeg" { image_args_ffmpeg(&files[i], &outputs[i], o) } else { image_args(&files[i], &outputs[i], o) };
                let mut r = run(Command::new(program).args(args), cancel);
                // (an ImageMagick built without a format's library, AVIF's or
                // JPEG XL's: FFmpeg, where it is installed and can write it)
                if program != "ffmpeg" && o.format.ffmpeg() && r.as_ref().is_err_and(|e| e != CANCELLED) && ffmpeg_here() {
                    let _ = std::fs::remove_file(&outputs[i]);
                    let again = run(Command::new("ffmpeg").args(image_args_ffmpeg(&files[i], &outputs[i], o)), cancel);
                    if again.is_ok() {
                        r = again;
                    }
                }
                if r.is_err() {
                    let _ = std::fs::remove_file(&outputs[i]);
                }
                let _ = tx.send((i, r));
            });
        }
        drop(tx);
        for (done, (i, r)) in rx.into_iter().enumerate() {
            obs.progress(&Progress { files_done: done as u64 + 1, files_total: total, current: name(&files[i]), ..Default::default() });
            record(&mut out, &files[i], &outputs[i], r);
        }
    });
    out.cancelled = cancel.is_cancelled();
    out
}

/// FFmpeg is installed
fn ffmpeg_here() -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("ffmpeg").is_file()))
}

fn name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn record(out: &mut Outcome, input: &Path, output: &Path, r: Result<(), String>) {
    match r {
        Ok(()) => {
            out.before += std::fs::metadata(input).map(|m| m.len()).unwrap_or(0);
            out.after += std::fs::metadata(output).map(|m| m.len()).unwrap_or(0);
            out.made.push(output.to_path_buf());
            out.sources.push(input.to_path_buf());
        }
        Err(e) if e == CANCELLED => {}
        Err(e) => out.errors.push(OpError::new(input, tr!("“{}” couldn't be converted.", name(input)), e)),
    }
}

const CANCELLED: &str = "cancelled";

/// Replace Originals: each original that was converted goes to the Trash,
/// and its new file takes the original's name where it can (`a.mov` becomes
/// `a.mp4`; `a.mp4` from `a.mp4` is `a.mp4` again, not `a (2).mp4`). An
/// original that can't be trashed stays, beside its new file, and is listed.
pub fn replace_originals(out: &mut Outcome, trash: &crate::trash::Trash) {
    for i in 0..out.made.len().min(out.sources.len()) {
        let (src, made) = (out.sources[i].clone(), out.made[i].clone());
        if let Err(e) = trash.trash(&src) {
            out.errors.push(e);
            continue;
        }
        out.replaced += 1;
        let stem = src.file_stem().map(|s| s.to_os_string()).unwrap_or_default();
        let mut want = stem;
        if let Some(ext) = made.extension() {
            want.push(".");
            want.push(ext);
        }
        let target = src.with_file_name(want);
        if target != made && !target.exists() && std::fs::rename(&made, &target).is_ok() {
            out.made[i] = target;
        }
    }
}

/// Run to the end (or kill it on cancel); the error is its last stderr line.
fn run(cmd: &mut Command, cancel: &Cancel) -> Result<(), String> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let mut err = String::new();
    let stderr = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut e) = stderr {
            let _ = e.read_to_string(&mut s);
        }
        s
    });
    let status = loop {
        if cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(CANCELLED.into());
        }
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => std::thread::sleep(Duration::from_millis(30)),
            Err(e) => return Err(e.to_string()),
        }
    };
    if let Ok(s) = reader.join() {
        err = s;
    }
    if status.success() {
        Ok(())
    } else {
        Err(err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or(t("The converter failed.")).trim().to_string())
    }
}

// ------------------------------------------------------------------ videos

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoQuality {
    High,
    Balanced,
    Small,
    /// The original's own: its bitrates (a video's, a sound's), its JPEG
    /// quality (a picture's)
    Same,
}

impl VideoQuality {
    pub const ALL: [VideoQuality; 4] = [Self::High, Self::Balanced, Self::Small, Self::Same];

    pub fn label(self) -> &'static str {
        match self {
            Self::High => t("High quality"),
            Self::Balanced => t("Balanced"),
            Self::Small => t("Smallest file"),
            Self::Same => t("Same as Original"),
        }
    }

    /// x264 constant rate factor and audio bitrate (Same: High's where the
    /// original's can't be read).
    fn crf_audio(self) -> (u8, &'static str) {
        match self {
            Self::High | Self::Same => (20, "192k"),
            Self::Balanced => (24, "128k"),
            Self::Small => (30, "96k"),
        }
    }

    /// The same steps for a picture: its `ImageOptions::quality` (0: Same).
    pub fn image_quality(self) -> u8 {
        match self {
            Self::High => 90,
            Self::Balanced => 75,
            Self::Small => 55,
            Self::Same => 0,
        }
    }
}

/// A file's video and audio bitrates, bits a second (ffprobe): the first
/// video stream's (else the whole file's less its sound) and the first
/// audio stream's.
pub fn source_bitrates(p: &Path) -> (Option<u64>, Option<u64>) {
    let Ok(out) = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "stream=codec_type,bit_rate:format=bit_rate", "-of", "json"])
        .arg(p)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return (None, None);
    };
    parse_bitrates(&String::from_utf8_lossy(&out.stdout))
}

fn parse_bitrates(json: &str) -> (Option<u64>, Option<u64>) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return (None, None) };
    let rate = |x: &serde_json::Value| x.get("bit_rate").and_then(|b| b.as_str()).and_then(|b| b.parse::<u64>().ok()).filter(|&b| b > 0);
    let streams = v.get("streams").and_then(|s| s.as_array()).cloned().unwrap_or_default();
    let of = |kind: &str| streams.iter().find(|s| s.get("codec_type").and_then(|c| c.as_str()) == Some(kind));
    let audio = of("audio").and_then(rate);
    let video = of("video").and_then(rate).or_else(|| {
        of("video")?;
        let all = v.get("format").and_then(rate)?;
        Some(all.saturating_sub(audio.unwrap_or(0))).filter(|&b| b > 0)
    });
    (video, audio)
}

/// A JPEG's quality from its luminance quantization table, against the
/// IJG table quality 50 scales (libjpeg's own formula backwards).
pub fn jpeg_quality(bytes: &[u8]) -> Option<u8> {
    const STD: [u16; 64] = [
        16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29, 51, 87, 80, 62, 18, 22,
        37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
    ];
    if bytes.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut i = 2;
    while i + 4 <= bytes.len() {
        if bytes[i] != 0xFF {
            return None;
        }
        let marker = bytes[i + 1];
        let len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
        if marker == 0xDA || len < 2 {
            return None;
        }
        if marker == 0xDB {
            // (the first table, 0: luminance; 8 or 16 bits a value; the
            // order does not matter for the sums)
            let seg = bytes.get(i + 4..i + 2 + len)?;
            let (pq, tq) = (seg.first()? >> 4, seg.first()? & 15);
            if tq == 0 {
                let vals: Vec<u32> = if pq == 0 {
                    seg.get(1..65)?.iter().map(|&v| u32::from(v)).collect()
                } else {
                    seg.get(1..129)?.as_chunks::<2>().0.iter().map(|c| u32::from(u16::from_be_bytes(*c))).collect()
                };
                let sum: u32 = vals.iter().sum();
                let std: u32 = STD.iter().map(|&v| u32::from(v)).sum();
                let scale = sum as f32 * 100.0 / std as f32;
                let q = if scale <= 100.0 { (200.0 - scale) / 2.0 } else { 5000.0 / scale };
                return Some(q.round().clamp(1.0, 100.0) as u8);
            }
        }
        i += 2 + len;
    }
    None
}

/// A picture's own quality, for Same: a JPEG's from its tables; others
/// as ImageMagick estimates them, where it is installed.
fn source_quality(p: &Path) -> Option<u8> {
    if matches!(ext_of(p).as_str(), "jpg" | "jpeg")
        && let Some(q) = std::fs::read(p).ok().and_then(|b| jpeg_quality(&b))
    {
        return Some(q);
    }
    if !matches!(ext_of(p).as_str(), "jpg" | "jpeg" | "webp" | "avif" | "heic" | "heif" | "jxl") {
        return None;
    }
    for prog in [&["magick", "identify"][..], &["identify"][..]] {
        let Ok(out) = Command::new(prog[0]).args(&prog[1..]).args(["-format", "%Q"]).arg(p).stdin(Stdio::null()).stderr(Stdio::null()).output() else {
            continue;
        };
        if let Some(q) = String::from_utf8_lossy(&out.stdout).trim().parse::<u8>().ok().filter(|q| (1..=100).contains(q)) {
            return Some(q);
        }
    }
    None
}

/// `ImageOptions::quality`, Same (0) worked out for this picture (High's
/// where it can't be).
fn image_quality(input: &Path, o: &ImageOptions) -> u8 {
    if o.quality == 0 { source_quality(input).unwrap_or(90) } else { o.quality.clamp(1, 100) }
}

/// The file a video becomes
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Container {
    Mp4,
    Mkv,
    Webm,
    Mov,
    Avi,
    Ts,
    Ogv,
    Gif,
    Webp,
    Apng,
}

impl Container {
    pub const ALL: [Container; 10] =
        [Self::Mp4, Self::Mkv, Self::Webm, Self::Mov, Self::Avi, Self::Ts, Self::Ogv, Self::Gif, Self::Webp, Self::Apng];

    pub fn label(self) -> &'static str {
        match self {
            Self::Mp4 => "MP4",
            Self::Mkv => "MKV",
            Self::Webm => "WebM",
            Self::Mov => "MOV",
            Self::Avi => "AVI",
            Self::Ts => "MPEG-TS",
            Self::Ogv => t("Ogg Video"),
            Self::Gif => "GIF",
            Self::Webp => t("Animated WebP"),
            Self::Apng => t("Animated PNG"),
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
            Self::Webm => "webm",
            Self::Mov => "mov",
            Self::Avi => "avi",
            Self::Ts => "ts",
            Self::Ogv => "ogv",
            Self::Gif => "gif",
            Self::Webp => "webp",
            Self::Apng => "apng",
        }
    }

    /// An animated picture: no codecs to choose and no sound (15 frames a
    /// second, 480 px tall unless a size is chosen)
    pub fn animation(self) -> bool {
        matches!(self, Self::Gif | Self::Webp | Self::Apng)
    }

    /// The video codecs it can hold, the usual one first (none for an animation).
    pub fn video(self) -> &'static [VideoCodec] {
        use VideoCodec::*;
        match self {
            Self::Mp4 => &[H264, H265, Av1, Mpeg4],
            Self::Mkv => &[H264, H265, Vp9, Av1, Mpeg4, Theora, ProRes, Dnxhr],
            Self::Webm => &[Vp9, Av1],
            Self::Mov => &[H264, H265, ProRes, Dnxhr],
            Self::Avi => &[Mpeg4, H264],
            Self::Ts => &[H264, H265],
            Self::Ogv => &[Theora],
            Self::Gif | Self::Webp | Self::Apng => &[],
        }
    }

    /// The audio codecs it can hold, the usual one first (none for an animation).
    /// Keeping the original's sound is offered only where any codec fits
    /// (MKV): elsewhere FFmpeg would refuse many originals.
    pub fn audio(self) -> &'static [AudioCodec] {
        use AudioCodec::*;
        match self {
            Self::Mp4 => &[Aac, Opus, Mp3, Ac3, Silent],
            Self::Mkv => &[Aac, Opus, Mp3, Vorbis, Flac, Ac3, Pcm, Copy, Silent],
            Self::Webm => &[Opus, Vorbis, Silent],
            Self::Mov => &[Aac, Alac, Pcm, Silent],
            Self::Avi => &[Mp3, Ac3, Pcm, Silent],
            Self::Ts => &[Aac, Mp3, Ac3, Silent],
            Self::Ogv => &[Vorbis, Opus, Flac, Silent],
            Self::Gif | Self::Webp | Self::Apng => &[],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    H265,
    Vp9,
    Av1,
    /// MPEG-4 Part 2 (what DivX and Xvid players read)
    Mpeg4,
    Theora,
    /// Apple ProRes 422, for editing
    ProRes,
    /// Avid DNxHR, for editing (DaVinci Resolve on Linux reads it)
    Dnxhr,
}

impl VideoCodec {
    pub fn label(self) -> &'static str {
        match self {
            Self::H264 => "H.264",
            Self::H265 => "H.265 (HEVC)",
            Self::Vp9 => "VP9",
            Self::Av1 => "AV1",
            Self::Mpeg4 => t("MPEG-4 (Xvid)"),
            Self::Theora => t("Theora"),
            Self::ProRes => t("ProRes 422 (editing)"),
            Self::Dnxhr => t("DNxHR (editing)"),
        }
    }

    /// Graphics cards encode it (NVENC, VA-API)
    pub fn hardware(self) -> bool {
        matches!(self, Self::H264 | Self::H265 | Self::Vp9 | Self::Av1)
    }

    /// An editing codec: a profile in place of a quality, 4:2:2 colour, no
    /// bitrate to keep
    fn intermediate(self) -> bool {
        matches!(self, Self::ProRes | Self::Dnxhr)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCodec {
    Aac,
    Opus,
    Mp3,
    Vorbis,
    Flac,
    Alac,
    Pcm,
    Ac3,
    /// The original's sound, as it is
    Copy,
    /// No sound
    Silent,
}

impl AudioCodec {
    pub fn label(self) -> &'static str {
        match self {
            Self::Aac => "AAC",
            Self::Opus => t("Opus"),
            Self::Mp3 => "MP3",
            Self::Vorbis => t("Vorbis"),
            Self::Flac => t("FLAC (lossless)"),
            Self::Alac => t("Apple Lossless"),
            Self::Pcm => t("PCM (uncompressed)"),
            Self::Ac3 => t("Dolby Digital (AC-3)"),
            Self::Copy => t("Keep Original"),
            Self::Silent => t("No Sound"),
        }
    }

    /// FFmpeg's encoder, and whether it takes the quality's bitrate.
    fn encoder(self) -> Option<(&'static str, bool)> {
        match self {
            Self::Aac => Some(("aac", true)),
            Self::Opus => Some(("libopus", true)),
            Self::Mp3 => Some(("libmp3lame", true)),
            Self::Vorbis => Some(("libvorbis", true)),
            Self::Flac => Some(("flac", false)),
            Self::Alac => Some(("alac", false)),
            Self::Pcm => Some(("pcm_s16le", false)),
            Self::Ac3 => Some(("ac3", true)),
            Self::Copy | Self::Silent => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoOptions {
    pub container: Container,
    /// One of `container.video()` (ignored for a GIF).
    pub video: VideoCodec,
    /// One of `container.audio()` (ignored for a GIF).
    pub audio: AudioCodec,
    pub quality: VideoQuality,
    /// Scale down to this height (never up).
    pub max_height: Option<u32>,
    /// On the graphics card where one can encode `video` (Preferences ›
    /// Hardware Acceleration)
    pub hardware: bool,
}

impl VideoOptions {
    /// What the job is called: "MP4 (H.264, AAC)", "GIF".
    pub fn label(&self) -> String {
        if self.container.animation() {
            return self.container.label().into();
        }
        format!("{} ({}, {})", self.container.label(), self.video.label(), self.audio.label())
    }
}

/// What FFmpeg reads as video (a GIF too: Convert Video makes it an MP4)
pub const VIDEO_EXTS: &[&str] = &[
    "mp4", "m4v", "mov", "qt", "mkv", "webm", "avi", "divx", "wmv", "asf", "flv", "f4v", "mpg", "mpeg", "m1v", "m2v", "mpv", "vob",
    "ts", "mts", "m2ts", "tod", "mod", "3gp", "3g2", "ogv", "ogm", "mxf", "dv", "rm", "rmvb", "nut", "y4m", "gif",
];

pub fn is_video(p: &Path) -> bool {
    VIDEO_EXTS.contains(&ext_of(p).as_str())
}

/// FFmpeg arguments for `o.format` (MP4 H.264 + AAC plays everywhere)
pub fn video_args(input: &Path, output: &Path, o: &VideoOptions) -> Vec<OsString> {
    video_args_on(input, output, o, None)
}

/// The graphics card's encoder a video is made with (`hardware_encoder`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gpu {
    /// NVIDIA's NVENC
    Nvenc,
    /// VA-API (AMD, Intel), on this render node
    Vaapi(PathBuf),
}

impl Gpu {
    fn encoder(&self, v: VideoCodec) -> &'static str {
        match (self, v) {
            (Gpu::Nvenc, VideoCodec::H264) => "h264_nvenc",
            (Gpu::Nvenc, VideoCodec::H265) => "hevc_nvenc",
            (Gpu::Nvenc, VideoCodec::Av1) => "av1_nvenc",
            (Gpu::Nvenc, VideoCodec::Vp9) => "vp9_nvenc",
            (Gpu::Vaapi(_), VideoCodec::H264) => "h264_vaapi",
            (Gpu::Vaapi(_), VideoCodec::H265) => "hevc_vaapi",
            (Gpu::Vaapi(_), VideoCodec::Av1) => "av1_vaapi",
            (Gpu::Vaapi(_), VideoCodec::Vp9) => "vp9_vaapi",
            // (not asked for: hardware_encoder finds none for the others)
            (_, _) => "",
        }
    }

    /// The video's encoding arguments: the software encoder's three steps
    /// at about the same quality (NVENC's constant quality, VA-API's
    /// constant QP; its frames uploaded to the card)
    fn args(&self, v: VideoCodec, crf: i32, scale: Option<&str>, bitrate: Option<u64>) -> Vec<String> {
        let q = match v {
            VideoCodec::H264 => crf + 1,
            VideoCodec::H265 => crf + 5,
            _ => crf + 8,
        }
        .clamp(1, 51)
        .to_string();
        let enc = self.encoder(v).to_string();
        let mut a: Vec<String> = Vec::new();
        match self {
            Gpu::Nvenc => {
                if let Some(sc) = scale {
                    a.extend(["-vf".into(), sc.into()]);
                }
                a.extend(["-c:v".into(), enc, "-preset".into(), "p5".into(), "-tune".into(), "hq".into(), "-rc".into(), "vbr".into()]);
                match bitrate {
                    Some(b) => a.extend(["-b:v".into(), b.to_string()]),
                    None => a.extend(["-cq".into(), q, "-b:v".into(), "0".into()]),
                }
                a.extend(["-pix_fmt".into(), "yuv420p".into()]);
            }
            Gpu::Vaapi(_) => {
                let up = "format=nv12,hwupload";
                a.extend(["-vf".into(), scale.map(|sc| format!("{sc},{up}")).unwrap_or_else(|| up.into())]);
                a.extend(["-c:v".into(), enc]);
                match bitrate {
                    Some(b) => a.extend(["-rc_mode".into(), "VBR".into(), "-b:v".into(), b.to_string()]),
                    None => a.extend(["-rc_mode".into(), "CQP".into(), "-qp".into(), q]),
                }
            }
        }
        a
    }
}

/// The graphics card's encoder for `v`, if one works here: NVIDIA's first,
/// then each VA-API render node, each tried once with a moment of black
/// (and remembered while the app runs).
pub fn hardware_encoder(v: VideoCodec) -> Option<Gpu> {
    use std::collections::HashMap;
    if !v.hardware() {
        return None;
    }
    use std::sync::{Mutex, OnceLock};
    static FOUND: OnceLock<Mutex<HashMap<&'static str, Option<Gpu>>>> = OnceLock::new();
    let key = v.label();
    let found = FOUND.get_or_init(Default::default);
    if let Some(g) = found.lock().ok().and_then(|m| m.get(key).cloned()) {
        return g;
    }
    let mut cands = Vec::new();
    if Path::new("/dev/nvidia0").exists() || Path::new("/dev/nvidiactl").exists() {
        cands.push(Gpu::Nvenc);
    }
    if let Ok(rd) = std::fs::read_dir("/dev/dri") {
        let mut nodes: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| name(p).starts_with("renderD")).collect();
        nodes.sort();
        cands.extend(nodes.into_iter().map(Gpu::Vaapi));
    }
    let works = |g: &Gpu| {
        let mut a: Vec<String> = vec!["-hide_banner".into(), "-nostdin".into(), "-loglevel".into(), "error".into()];
        if let Gpu::Vaapi(node) = g {
            a.extend(["-vaapi_device".into(), node.to_string_lossy().into_owned()]);
        }
        a.extend(["-f", "lavfi", "-i", "color=c=black:s=256x256:r=10:d=0.5"].map(String::from));
        a.extend(g.args(v, 24, None, None));
        a.extend(["-f", "null", "-"].map(String::from));
        Command::new("ffmpeg").args(&a).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
    };
    let g = cands.into_iter().find(works);
    if let Ok(mut m) = found.lock() {
        m.insert(key, g.clone());
    }
    g
}

/// `video_args`, with the video encoded on `gpu` when given.
pub fn video_args_on(input: &Path, output: &Path, o: &VideoOptions, gpu: Option<&Gpu>) -> Vec<OsString> {
    let (crf, audio) = o.quality.crf_audio();
    // (Same as Original: its video's bitrate, and its sound's)
    let (src_v, src_a) = if o.quality == VideoQuality::Same { source_bitrates(input) } else { (None, None) };
    let same_audio = src_a.map(|b| format!("{}k", (b / 1000).clamp(64, 512)));
    let audio = same_audio.as_deref().unwrap_or(audio);
    let mut a: Vec<OsString> = ["-hide_banner", "-nostdin", "-y"].map(OsString::from).to_vec();
    let gpu = gpu.filter(|_| !o.container.animation() && o.video.hardware());
    if let Some(Gpu::Vaapi(node)) = gpu {
        a.extend(["-vaapi_device".into(), node.into()]);
    }
    a.push("-i".into());
    a.push(input.into());
    // Even width (the codecs need it), never upscale.
    let scale = o.max_height.map(|h| format!("scale=-2:'min({h},ih)'"));
    let s = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
    if o.container.animation() {
        // (an animation: 15 frames a second, no sound, 480 px tall unless a
        // size was chosen; a GIF with its own 256-colour palette, a WebP at
        // the quality's picture quality, a PNG lossless)
        let h = o.max_height.unwrap_or(480);
        let frames = format!("fps=15,scale=-2:'min({h},ih)':flags=lanczos");
        match o.container {
            Container::Webp => {
                let q = if o.quality == VideoQuality::Same { 90 } else { o.quality.image_quality() };
                a.extend(s(&["-vf", &frames, "-an", "-c:v", "libwebp", "-quality", &q.to_string(), "-loop", "0", "-f", "webp"]));
            }
            Container::Apng => a.extend(s(&["-vf", &frames, "-an", "-c:v", "apng", "-plays", "0", "-f", "apng"])),
            _ => a.extend(s(&["-vf", &format!("{frames},split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4"), "-an", "-loop", "0"])),
        }
    } else {
        // (each codec's own scale for the same three steps)
        let c = crf as i32;
        let apple = matches!(o.container, Container::Mp4 | Container::Mov);
        if let Some(g) = gpu {
            a.extend(g.args(o.video, c, scale.as_deref(), src_v).into_iter().map(OsString::from));
        } else {
            if let Some(v) = &scale {
                a.extend(s(&["-vf", v]));
            }
            // (a bitrate in place of the constant quality, for Same)
            let rate = |crf: String| -> Vec<String> {
                match src_v {
                    Some(b) => vec!["-b:v".into(), b.to_string()],
                    None => vec!["-crf".into(), crf],
                }
            };
            let enc = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<String>>();
            // (the editing codecs: a profile for each step, Same as High)
            let step = match o.quality {
                VideoQuality::High | VideoQuality::Same => 0,
                VideoQuality::Balanced => 1,
                VideoQuality::Small => 2,
            };
            let args: Vec<String> = match o.video {
                VideoCodec::ProRes => enc(&["-c:v", "prores_ks", "-profile:v", ["3", "2", "1"][step], "-vendor", "apl0", "-pix_fmt", "yuv422p10le"]),
                VideoCodec::Dnxhr => enc(&["-c:v", "dnxhd", "-profile:v", ["dnxhr_hq", "dnxhr_sq", "dnxhr_lb"][step], "-pix_fmt", "yuv422p"]),
                // (MPEG-4's scale: 2 best to 31; Theora's 0 to 10 best)
                VideoCodec::Mpeg4 => {
                    // (named Xvid in an AVI, which is what its players look for)
                    let tag = if o.container == Container::Avi { enc(&["-vtag", "xvid"]) } else { vec![] };
                    let r = match src_v {
                        Some(b) => enc(&["-b:v", &b.to_string()]),
                        None => enc(&["-q:v", ["3", "5", "8"][step]]),
                    };
                    [enc(&["-c:v", "mpeg4"]), tag, r].concat()
                }
                VideoCodec::Theora => match src_v {
                    Some(b) => enc(&["-c:v", "libtheora", "-b:v", &b.to_string()]),
                    None => enc(&["-c:v", "libtheora", "-q:v", ["8", "6", "4"][step]]),
                },
                VideoCodec::H265 => [enc(&["-c:v", "libx265", "-preset", "medium"]), rate((c + 4).to_string())].concat(),
                VideoCodec::Vp9 => {
                    let r = if src_v.is_some() { rate(String::new()) } else { vec!["-crf".into(), (c + 10).to_string(), "-b:v".into(), "0".into()] };
                    [enc(&["-c:v", "libvpx-vp9"]), r, enc(&["-row-mt", "1"])].concat()
                }
                VideoCodec::Av1 => [enc(&["-c:v", "libsvtav1", "-preset", "8"]), rate((c + 10).to_string())].concat(),
                VideoCodec::H264 => [enc(&["-c:v", "libx264", "-preset", "medium"]), rate(crf.to_string())].concat(),
            };
            a.extend(args.into_iter().map(OsString::from));
            if !o.video.intermediate() {
                a.extend(s(&["-pix_fmt", "yuv420p"]));
            }
        }
        if o.video == VideoCodec::H265 && apple {
            // (Apple's players need it to be named so)
            a.extend(s(&["-tag:v", "hvc1"]));
        }
        match o.audio {
            AudioCodec::Silent => a.push("-an".into()),
            AudioCodec::Copy => a.extend(s(&["-c:a", "copy"])),
            codec => {
                let (enc, rate) = codec.encoder().unwrap_or(("aac", true));
                a.extend(s(&["-c:a", enc]));
                if rate {
                    // (Dolby Digital wants more than the others for the same sound)
                    let ac3 = match o.quality {
                        VideoQuality::High => "384k",
                        VideoQuality::Same => same_audio.as_deref().unwrap_or("384k"),
                        VideoQuality::Balanced => "256k",
                        VideoQuality::Small => "192k",
                    };
                    a.extend(s(&["-b:a", if codec == AudioCodec::Ac3 { ac3 } else { audio }]));
                }
            }
        }
        if apple {
            a.extend(s(&["-movflags", "+faststart"]));
        }
    }
    a.extend(s(&["-progress", "pipe:1", "-nostats"]));
    a.push(output.into());
    a
}

/// Seconds from FFmpeg's "  Duration: 00:01:02.50, start: …" line.
pub fn parse_duration(line: &str) -> Option<f64> {
    let t = line.trim().strip_prefix("Duration:")?.trim();
    let t = t.split(',').next()?;
    let mut secs = 0.0;
    for part in t.split(':') {
        secs = secs * 60.0 + part.trim().parse::<f64>().ok()?;
    }
    Some(secs)
}

/// Convert `files` one after another (FFmpeg already uses every core).
pub fn convert_videos(files: &[PathBuf], o: &VideoOptions, obs: &mut dyn Observer, cancel: &Cancel) -> Outcome {
    // (on the graphics card when asked and one can; a video it fails on is
    // made again on the processor)
    let gpu = if o.hardware && !o.container.animation() { hardware_encoder(o.video) } else { None };
    match &gpu {
        Some(g) => ffmpeg_each_or(files, o.container.ext(), &|i, out| video_args_on(i, out, o, Some(g)),
                                  Some(&|i, out| video_args(i, out, o)), obs, cancel),
        None => ffmpeg_each(files, o.container.ext(), &|i, out| video_args(i, out, o), obs, cancel),
    }
}

/// Run FFmpeg on each file, writing `<name>.<ext>` beside it.
type Args<'a> = &'a dyn Fn(&Path, &Path) -> Vec<OsString>;

fn ffmpeg_each(files: &[PathBuf], ext: &str, args: Args, obs: &mut dyn Observer, cancel: &Cancel) -> Outcome {
    ffmpeg_each_or(files, ext, args, None, obs, cancel)
}

/// Each file with `args`; one that fails is tried again with `fallback`.
fn ffmpeg_each_or(files: &[PathBuf], ext: &str, args: Args, fallback: Option<Args>, obs: &mut dyn Observer, cancel: &Cancel) -> Outcome {
    let sizes: Vec<u64> = files.iter().map(|f| std::fs::metadata(f).map(|m| m.len()).unwrap_or(0)).collect();
    let total: u64 = sizes.iter().sum();
    let mut before_this = 0u64;
    let mut out = Outcome::default();
    for (i, f) in files.iter().enumerate() {
        if cancel.is_cancelled() {
            break;
        }
        let output = output_for(f, ext, &|_| false);
        let size = sizes[i];
        let mut report = |frac: f64| {
            obs.progress(&Progress {
                files_done: i as u64,
                files_total: files.len() as u64,
                bytes_done: before_this + (size as f64 * frac.clamp(0.0, 1.0)) as u64,
                bytes_total: total,
                current: name(f),
            })
        };
        report(0.0);
        let mut r = run_ffmpeg(&args(f, &output), cancel, &mut report);
        if let (Err(e), Some(fb)) = (&r, fallback)
            && e != CANCELLED
        {
            let _ = std::fs::remove_file(&output);
            report(0.0);
            r = run_ffmpeg(&fb(f, &output), cancel, &mut report);
        }
        if r.is_err() {
            let _ = std::fs::remove_file(&output);
        }
        record(&mut out, f, &output, r);
        before_this += size;
    }
    out.cancelled = cancel.is_cancelled();
    out
}

// ------------------------------------------------------------------- audio

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioFormat {
    Mp3,
    AacM4a,
    AlacM4a,
    Flac,
    Opus,
    Vorbis,
    Wav,
    Aiff,
    WavPack,
    Wma,
    Ac3,
}

impl AudioFormat {
    pub const ALL: [AudioFormat; 11] = [
        Self::Mp3, Self::AacM4a, Self::AlacM4a, Self::Flac, Self::Opus, Self::Vorbis, Self::Wav, Self::Aiff, Self::WavPack, Self::Wma, Self::Ac3,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Mp3 => "MP3",
            Self::AacM4a => "M4A (AAC)",
            Self::AlacM4a => t("M4A (Apple Lossless)"),
            Self::Flac => "FLAC",
            Self::Opus => t("Opus"),
            Self::Vorbis => t("Ogg Vorbis"),
            Self::Wav => "WAV",
            Self::Aiff => "AIFF",
            Self::WavPack => "WavPack",
            Self::Wma => "WMA",
            Self::Ac3 => t("Dolby Digital (AC-3)"),
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Self::Mp3 => "mp3",
            Self::AacM4a | Self::AlacM4a => "m4a",
            Self::Flac => "flac",
            Self::Opus => "opus",
            Self::Vorbis => "ogg",
            Self::Wav => "wav",
            Self::Aiff => "aiff",
            Self::WavPack => "wv",
            Self::Wma => "wma",
            Self::Ac3 => "ac3",
        }
    }

    /// Lossy formats take a bitrate.
    pub fn lossy(self) -> bool {
        matches!(self, Self::Mp3 | Self::AacM4a | Self::Opus | Self::Vorbis | Self::Wma | Self::Ac3)
    }

    fn codec(self) -> &'static str {
        match self {
            Self::Mp3 => "libmp3lame",
            Self::AacM4a => "aac",
            Self::AlacM4a => "alac",
            Self::Flac => "flac",
            Self::Opus => "libopus",
            Self::Vorbis => "libvorbis",
            Self::Wav => "pcm_s16le",
            Self::Aiff => "pcm_s16be",
            Self::WavPack => "wavpack",
            Self::Wma => "wmav2",
            Self::Ac3 => "ac3",
        }
    }

    /// Ogg: its cover is a tag (ogg_cover), not a picture stream
    fn ogg(self) -> bool {
        matches!(self, Self::Opus | Self::Vorbis)
    }

    /// Can hold cover art (copied from the original as a picture stream).
    fn cover(self) -> bool {
        matches!(self, Self::Mp3 | Self::AacM4a | Self::AlacM4a | Self::Flac)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioOptions {
    pub format: AudioFormat,
    /// kbit/s, for lossy formats; 0: the original's own (Same as Original).
    pub bitrate: u32,
}

pub const AUDIO_EXTS: &[&str] = &[
    "mp3", "mp2", "m4a", "m4b", "aac", "flac", "alac", "ogg", "oga", "opus", "spx", "wav", "w64", "aif", "aiff", "aifc", "caf",
    "wma", "ape", "wv", "tta", "mpc", "mka", "ac3", "eac3", "dts", "amr", "awb", "au", "snd", "voc", "dsf", "dff",
];

pub fn is_audio(p: &Path) -> bool {
    AUDIO_EXTS.contains(&ext_of(p).as_str())
}

/// FFmpeg arguments: the first audio stream, tags kept, cover art copied
/// where the format can hold it.
pub fn audio_args(input: &Path, output: &Path, o: &AudioOptions) -> Vec<OsString> {
    audio_args_with(input, output, o, None)
}

/// The same, with the tags (and an Ogg cover) from FFmpeg's metadata file
/// `meta` (ogg_cover) when there is one.
fn audio_args_with(input: &Path, output: &Path, o: &AudioOptions, meta: Option<&Path>) -> Vec<OsString> {
    let mut a: Vec<OsString> = ["-hide_banner", "-nostdin", "-y", "-i"].map(OsString::from).to_vec();
    a.push(input.into());
    if let Some(m) = meta {
        a.extend(["-f", "ffmetadata", "-i"].map(OsString::from));
        a.push(m.into());
    }
    let mut push = |s: &[&str]| a.extend(s.iter().map(OsString::from));
    push(&["-map", "0:a:0", "-map_metadata", if meta.is_some() { "1" } else { "0" }]);
    if o.format.cover() && is_audio(input) {
        // Cover art is a still "video" stream in audio files; `?` = if any.
        push(&["-map", "0:v:0?", "-c:v", "copy", "-disposition:v:0", "attached_pic"]);
    } else {
        push(&["-vn"]);
    }
    push(&["-c:a", o.format.codec()]);
    if o.format == AudioFormat::Wma {
        // (WMA holds two channels at most)
        push(&["-ac", "2"]);
    }
    if o.format.lossy() {
        let k = if o.bitrate == 0 { source_bitrates(input).1.map_or(192, |b| (b / 1000) as u32) } else { o.bitrate };
        // (each encoder's most)
        let most = match o.format {
            AudioFormat::Mp3 | AudioFormat::Wma => 320,
            AudioFormat::Opus => 510,
            AudioFormat::Vorbis => 500,
            AudioFormat::Ac3 => 640,
            _ => 512,
        };
        a.extend(["-b:a".into(), format!("{}k", k.clamp(32, most)).into()]);
    }
    a.extend(["-progress", "pipe:1", "-nostats"].map(OsString::from));
    a.push(output.into());
    a
}

/// Convert audio files one after another.
pub fn convert_audio(files: &[PathBuf], o: &AudioOptions, obs: &mut dyn Observer, cancel: &Cancel) -> Outcome {
    if !o.format.ogg() {
        return ffmpeg_each(files, o.format.ext(), &|i, out| audio_args(i, out, o), obs, cancel);
    }
    // Opus and Vorbis keep the cover as Ogg does: a tag (ogg_cover), written
    // into each file's tags for FFmpeg to read back (its own temporary folder,
    // gone when the conversion ends)
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let tmp = std::env::temp_dir().join(format!("flamingo-files-cover-{}-{stamp}", std::process::id()));
    let made = std::fs::create_dir(&tmp).is_ok();
    let n = std::sync::atomic::AtomicUsize::new(0);
    let out = ffmpeg_each(
        files,
        o.format.ext(),
        &|i, out| {
            let k = n.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let meta = if made && is_audio(i) { ogg_cover(i, &tmp.join(format!("{k}.txt"))) } else { None };
            audio_args_with(i, out, o, meta.as_deref())
        },
        obs,
        cancel,
    );
    if made {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    out
}

/// The original's tags with its cover as Ogg keeps one (Vorbis comments'
/// METADATA_BLOCK_PICTURE: a FLAC picture block, in base64), in FFmpeg's
/// metadata file at `meta`. None when it has no cover (or it can't be read).
fn ogg_cover(input: &Path, meta: &Path) -> Option<PathBuf> {
    use base64::Engine;
    // (the picture as it is in the file, not drawn again)
    let probe = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=codec_name", "-of", "csv=p=0"])
        .arg(input)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let codec = String::from_utf8_lossy(&probe.stdout).trim().to_string();
    let (mime, args): (&str, &[&str]) = match codec.as_str() {
        "" => return None,
        "mjpeg" => ("image/jpeg", &["-c:v", "copy", "-f", "image2"]),
        "png" => ("image/png", &["-c:v", "copy", "-f", "image2"]),
        _ => ("image/png", &["-c:v", "png", "-f", "image2"]),
    };
    let pic = meta.with_extension(if mime == "image/jpeg" { "jpg" } else { "png" });
    let ok = Command::new("ffmpeg")
        .args(["-hide_banner", "-nostdin", "-v", "error", "-y", "-i"])
        .arg(input)
        .args(["-map", "0:v:0", "-frames:v", "1"])
        .args(args)
        .arg(&pic)
        .stdin(Stdio::null())
        .status()
        .ok()?
        .success();
    let data = std::fs::read(&pic).ok().filter(|_| ok)?;
    let _ = std::fs::remove_file(&pic);
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(&data)).with_guessed_format().ok()?.into_dimensions().ok()?;
    // the original's tags, as FFmpeg writes them
    let ok = Command::new("ffmpeg")
        .args(["-hide_banner", "-nostdin", "-v", "error", "-y", "-i"])
        .arg(input)
        .args(["-f", "ffmetadata"])
        .arg(meta)
        .stdin(Stdio::null())
        .status()
        .ok()?
        .success();
    let mut text = std::fs::read_to_string(meta).ok().filter(|_| ok)?;
    text.retain(|c| c != '\r');
    // (only its tags, before any [CHAPTER] or [STREAM] section)
    if let Some(at) = text.find("\n[") {
        text.truncate(at + 1);
    }
    if !text.ends_with('\n') {
        text.push('\n');
    }
    // FLAC's picture block: front cover (3), its type, no description,
    // its size, 24 bits a pixel, no palette, the picture
    let mut block = Vec::with_capacity(data.len() + 64);
    for v in [3u32, mime.len() as u32] {
        block.extend_from_slice(&v.to_be_bytes());
    }
    block.extend_from_slice(mime.as_bytes());
    for v in [0u32, w, h, 24, 0, data.len() as u32] {
        block.extend_from_slice(&v.to_be_bytes());
    }
    block.extend_from_slice(&data);
    let b64 = base64::engine::general_purpose::STANDARD.encode(&block);
    // (FFmpeg's metadata file escapes = ; # \\ and line ends)
    text.push_str("METADATA_BLOCK_PICTURE=");
    text.push_str(&b64.replace('=', "\\="));
    text.push('\n');
    std::fs::write(meta, text).ok()?;
    Some(meta.to_path_buf())
}

/// Run FFmpeg, reporting the fraction done from its `-progress` output.
fn run_ffmpeg(args: &[OsString], cancel: &Cancel, report: &mut dyn FnMut(f64)) -> Result<(), String> {
    let mut child = Command::new("ffmpeg").args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let (tx, rx) = mpsc::channel::<Msg>();
    enum Msg {
        Duration(f64),
        Time(f64),
        Err(String),
    }
    let stderr = child.stderr.take().expect("piped");
    let t = tx.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            let msg = parse_duration(&line).map(Msg::Duration).unwrap_or(Msg::Err(line));
            if t.send(msg).is_err() {
                return;
            }
        }
    });
    let stdout = child.stdout.take().expect("piped");
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            // `out_time_us` (older FFmpeg: the misnamed `out_time_ms`, also µs).
            if let Some(v) = line.strip_prefix("out_time_us=").or_else(|| line.strip_prefix("out_time_ms=")).and_then(|v| v.parse::<f64>().ok())
                && tx.send(Msg::Time(v / 1e6)).is_err()
            {
                return;
            }
        }
    });
    let mut duration = 0.0;
    let mut last_err = String::new();
    loop {
        if cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(CANCELLED.into());
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Msg::Duration(d)) if duration == 0.0 => duration = d,
            Ok(Msg::Time(t)) if duration > 0.0 => report(t / duration),
            Ok(Msg::Err(l)) if !l.trim().is_empty() => last_err = l,
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if let Ok(Some(_)) = child.try_wait() {
            // Drain what's left, then stop.
            while let Ok(m) = rx.recv_timeout(Duration::from_millis(50)) {
                if let Msg::Err(l) = m
                    && !l.trim().is_empty()
                {
                    last_err = l;
                }
            }
            break;
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err(if last_err.is_empty() { crate::i18n::t("FFmpeg failed.").into() } else { last_err.trim().to_string() }) }
}

// ------------------------------------------------------------- what a file holds

/// What the info panel says of a picture or a video: rows to show, in order
/// ("Resolution", "Frame Rate", "Video Codec", "Audio Codec"), and whether
/// it moves (a video, an animated GIF or WebP: "Video" over them, else
/// "Picture").
#[derive(Debug, Default, PartialEq)]
pub struct MediaInfo {
    pub moving: bool,
    pub rows: Vec<(&'static str, String)>,
    /// A photo's place (its EXIF GPS: latitude, longitude)
    pub location: Option<(f64, f64)>,
}

/// A picture's size from its header (the image crate), else ffprobe's; a
/// video's streams from ffprobe. None for anything else, or unreadable.
pub fn media_info(p: &Path) -> Option<MediaInfo> {
    let mut info = media_info_bare(p)?;
    // (a photo: its camera, exposure, when and where, from EXIF)
    if !info.moving {
        let photo = crate::photo::read(p);
        info.rows.extend(photo.rows);
        info.location = photo.location;
    }
    Some(info)
}

fn media_info_bare(p: &Path) -> Option<MediaInfo> {
    let ext = ext_of(p);
    let still = is_image(p) || ext == "gif";
    if !still && !is_video(p) {
        return None;
    }
    if still
        && ext != "gif"
        && ext != "webp"
        && let Ok((w, h)) = image::ImageReader::open(p).and_then(|r| r.with_guessed_format()).map_err(|_| ()).and_then(|r| r.into_dimensions().map_err(|_| ()))
    {
        return Some(MediaInfo { moving: false, rows: vec![(t("Resolution"), resolution(w, h))], location: None });
    }
    // (a picture's frames are counted, to tell an animation from a still;
    // a video's never: that reads the whole file)
    let mut cmd = Command::new("ffprobe");
    cmd.args(["-v", "error"]);
    if still {
        cmd.args(["-count_packets", "-show_entries",
                  "stream=codec_type,codec_name,profile,width,height,avg_frame_rate,r_frame_rate,nb_read_packets:stream_side_data=rotation"]);
    } else {
        cmd.args(["-show_chapters", "-show_entries",
                  "stream=codec_type,codec_name,profile,width,height,avg_frame_rate,r_frame_rate,sample_rate,channels,pix_fmt,color_transfer,bits_per_raw_sample\
                   :stream_tags=language,title:stream_disposition=default,forced,attached_pic,hearing_impaired\
                   :stream_side_data=rotation,side_data_type,dv_profile:format=duration,bit_rate:format_tags=title:chapter=id"]);
    }
    let out = cmd
        .args(["-of", "json"])
        .arg(p)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    parse_media(&String::from_utf8_lossy(&out.stdout), still)
}

fn parse_media(json: &str, still: bool) -> Option<MediaInfo> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let streams = v.get("streams")?.as_array()?;
    let of = |kind: &str| streams.iter().find(|s| s.get("codec_type").and_then(|c| c.as_str()) == Some(kind));
    let video = of("video")?;
    let num = |k: &str| video.get(k).and_then(|x| x.as_u64());
    let (mut w, mut h) = (num("width")? as u32, num("height")? as u32);
    // (a phone's portrait video is stored on its side, turned on playing)
    let turned = video.get("side_data_list").and_then(|l| l.as_array()).into_iter().flatten()
        .filter_map(|d| d.get("rotation").and_then(|r| r.as_i64()))
        .any(|r| r.rem_euclid(180) == 90);
    if turned {
        std::mem::swap(&mut w, &mut h);
    }
    let mut rows = vec![(t("Resolution"), resolution(w, h))];
    // (a GIF or WebP of one frame does not move)
    let frames = video.get("nb_read_packets").and_then(|x| x.as_str()).and_then(|x| x.parse::<u64>().ok());
    let moving = !still || frames.is_some_and(|n| n > 1);
    if !moving {
        return Some(MediaInfo { moving, rows, location: None });
    }
    let rate = |k: &str| {
        let s = video.get(k)?.as_str()?;
        let (a, b) = s.split_once('/')?;
        let (a, b) = (a.parse::<f64>().ok()?, b.parse::<f64>().ok()?);
        (a > 0.0 && b > 0.0).then_some(a / b)
    };
    if let Some(fps) = rate("avg_frame_rate").or_else(|| rate("r_frame_rate")).filter(|f| *f < 1000.0) {
        rows.push((t("Frame Rate"), frame_rate(fps)));
    }
    if !still {
        let format = v.get("format");
        let text = |o: Option<&serde_json::Value>, k: &str| o.and_then(|o| o.get(k)).and_then(|x| x.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        if let Some(t) = text(format.and_then(|f| f.get("tags")), "title") {
            rows.insert(0, (crate::i18n::t("Title"), t));
        }
        let secs = text(format, "duration").and_then(|d| d.parse::<f64>().ok()).filter(|s| *s > 0.0);
        if let Some(s) = secs {
            let t = s.round() as u64;
            rows.push((crate::i18n::t("Length"), if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) }));
        }
        let name = video.get("codec_name").and_then(|c| c.as_str()).unwrap_or("");
        let profile = video.get("profile").and_then(|c| c.as_str()).filter(|p| !p.is_empty() && *p != "unknown");
        let mut codec = match profile {
            Some(p) if !matches!(name, "gif" | "webp") => format!("{} ({p})", codec_name(name)),
            _ => codec_name(name),
        };
        // (its bit depth, from the pixel format: yuv420p10le is 10-bit)
        let pix = video.get("pix_fmt").and_then(|x| x.as_str()).unwrap_or("");
        let depth = ["16", "14", "12", "10"].into_iter().find(|d| pix.contains(&format!("p{d}")) || pix.ends_with(&format!("{d}le")) || pix.ends_with(&format!("{d}be")));
        if let Some(d) = depth {
            codec += &tr!(" · {}-bit", d);
        }
        rows.push((t("Video Codec"), codec));
        // HDR: its transfer (PQ is HDR10, HLG), HDR10+'s dynamic metadata,
        // Dolby Vision's configuration record
        let side: Vec<&serde_json::Value> = video.get("side_data_list").and_then(|l| l.as_array()).map(|l| l.iter().collect()).unwrap_or_default();
        let has = |kind: &str| side.iter().any(|d| d.get("side_data_type").and_then(|t| t.as_str()).is_some_and(|t| t.contains(kind)));
        let mut hdr: Vec<String> = Vec::new();
        if let Some(dv) = side.iter().find(|d| d.get("side_data_type").and_then(|t| t.as_str()).is_some_and(|t| t.contains("DOVI"))) {
            hdr.push(match dv.get("dv_profile").and_then(|p| p.as_u64()) {
                Some(n) => tr!("Dolby Vision (profile {})", n),
                None => t("Dolby Vision").into(),
            });
        }
        match video.get("color_transfer").and_then(|c| c.as_str()) {
            Some("smpte2084") => hdr.push(if has("SMPTE2094-40") { "HDR10+".into() } else { "HDR10".into() }),
            Some("arib-std-b67") => hdr.push("HLG".into()),
            _ => {}
        }
        if !hdr.is_empty() {
            rows.push(("HDR", hdr.join(" · ")));
        }
        if let Some(b) = text(format, "bit_rate").and_then(|b| b.parse::<f64>().ok()).filter(|b| *b > 0.0) {
            rows.push((t("Bitrate"), if b >= 1e6 { tr!("{} Mbit/s", trim_num(b / 1e6, 1)) } else { tr!("{} kbit/s", (b / 1e3).round()) }));
        }
        // Its sound and subtitle tracks, with their languages
        let lang = |s: &serde_json::Value| -> Option<String> {
            let tags = s.get("tags");
            let code = text(tags, "language").filter(|l| l != "und");
            let name = code.as_deref().and_then(crate::details::language_name).map(str::to_string).or(code);
            let title = text(tags, "title");
            match (name, title) {
                (Some(n), Some(t)) if !t.eq_ignore_ascii_case(&n) => Some(tr!("{} “{}”", n, t)),
                (Some(n), _) => Some(n),
                (None, t) => t,
            }
        };
        let flag = |s: &serde_json::Value, k: &str| s.get("disposition").and_then(|d| d.get(k)).and_then(|x| x.as_u64()) == Some(1);
        let kind = |k: &str| -> Vec<&serde_json::Value> { streams.iter().filter(|s| s.get("codec_type").and_then(|c| c.as_str()) == Some(k)).collect() };
        let audio: Vec<String> = kind("audio")
            .into_iter()
            .map(|a| {
                let mut s = codec_name(a.get("codec_name").and_then(|c| c.as_str()).unwrap_or(""));
                if let Some(hz) = a.get("sample_rate").and_then(|x| x.as_str()).and_then(|x| x.parse::<f64>().ok()) {
                    s += &tr!(", {} kHz", trim_num(hz / 1000.0, 1));
                }
                if let Some(c) = channels(a.get("channels").and_then(|x| x.as_u64())) {
                    s += &tr!(", {}", c);
                }
                match lang(a) {
                    Some(l) => tr!("{} · {}", l, s),
                    None => s,
                }
            })
            .collect();
        match audio.len() {
            0 => {}
            1 => rows.push((t("Audio Codec"), audio[0].clone())),
            n => rows.push((t("Audio Tracks"), list_of(&audio, 6, n))),
        }
        let subs: Vec<String> = kind("subtitle")
            .into_iter()
            .map(|s| {
                let mut v = lang(s).unwrap_or_else(|| codec_name(s.get("codec_name").and_then(|c| c.as_str()).unwrap_or("")));
                let mut marks = Vec::new();
                if flag(s, "forced") {
                    marks.push("forced");
                }
                if flag(s, "hearing_impaired") {
                    marks.push("SDH");
                }
                if !marks.is_empty() {
                    v += &format!(" ({})", marks.join(", "));
                }
                v
            })
            .collect();
        if !subs.is_empty() {
            rows.push((t("Subtitles"), list_of(&subs, 8, subs.len())));
        }
        let chapters = v.get("chapters").and_then(|c| c.as_array()).map(|c| c.len()).unwrap_or(0);
        if chapters > 0 {
            rows.push((t("Chapters"), chapters.to_string()));
        }
    }
    Some(MediaInfo { moving, rows, location: None })
}

/// The first `most` of a list, one a line, and how many more
fn list_of(items: &[String], most: usize, n: usize) -> String {
    let mut shown: Vec<String> = items.iter().take(most).cloned().collect();
    if n > most {
        shown.push(tr!("and {} more", n - most));
    }
    shown.join("\n")
}

/// "mono", "stereo", "5.1", "4 channels"
fn channels(n: Option<u64>) -> Option<String> {
    Some(match n? {
        0 => return None,
        1 => "mono".into(),
        2 => "stereo".into(),
        6 => "5.1".into(),
        8 => "7.1".into(),
        n => tr!("{} channels", n),
    })
}

// ------------------------------------------------------------ music tags

/// The pictures a music folder's cover is kept in, any case, any of jpg,
/// jpeg, png, webp
const COVER_NAMES: &[&str] = &["cover", "folder", "front", "album", "albumart", "albumartsmall"];

/// A sound file's cover: the picture inside it (ID3's, MP4's, FLAC's;
/// written once into ~/.cache/flamingo-files/covers), else its folder's
/// cover.jpg or folder.jpg. Slow (ffmpeg): away from the window.
pub fn cover_art(p: &Path) -> Option<PathBuf> {
    if !is_audio(p) {
        return None;
    }
    cover_inside(p, &crate::paths::cache_dir().join("covers")).or_else(|| cover_beside(p))
}

fn cover_inside(p: &Path, dir: &Path) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let meta = std::fs::metadata(p).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    p.hash(&mut h);
    meta.len().hash(&mut h);
    meta.modified().ok().hash(&mut h);
    let out = dir.join(format!("{:016x}.png", h.finish()));
    // (looked for before: an empty file says there is none)
    if let Ok(m) = std::fs::metadata(&out) {
        return (m.len() > 0).then_some(out);
    }
    std::fs::create_dir_all(dir).ok()?;
    let part = dir.join(format!("{:016x}.part.png", h.finish()));
    let ok = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-y", "-i"])
        .arg(p)
        .args(["-map", "0:v:0", "-frames:v", "1", "-vf", "scale='min(512,iw)':-2", "-c:v", "png"])
        .arg(&part)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
        && std::fs::metadata(&part).is_ok_and(|m| m.len() > 0);
    if ok {
        std::fs::rename(&part, &out).ok()?;
        prune_covers(dir);
        return Some(out);
    }
    let _ = std::fs::remove_file(&part);
    let _ = std::fs::write(&out, b"");
    None
}

fn cover_beside(p: &Path) -> Option<PathBuf> {
    let dir = p.parent()?;
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|f| {
            let stem = f.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
            COVER_NAMES.contains(&stem.as_str()) && matches!(ext_of(f).as_str(), "jpg" | "jpeg" | "png" | "webp") && f.is_file()
        })
        .collect();
    // (the names in COVER_NAMES' order: cover before folder before front)
    found.sort_by_key(|f| COVER_NAMES.iter().position(|n| f.file_stem().is_some_and(|s| s.to_string_lossy().to_lowercase() == *n)));
    found.into_iter().next()
}

/// The covers' cache keeps the newest 256
fn prune_covers(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut all: Vec<(std::time::SystemTime, PathBuf)> =
        rd.flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
    if all.len() <= 256 {
        return;
    }
    all.sort_by_key(|f| std::cmp::Reverse(f.0));
    for (_, old) in all.into_iter().skip(256) {
        let _ = std::fs::remove_file(old);
    }
}

/// A sound file's tags and format for the Info panel's Audio section
/// (ffprobe): title, artist, album, track, year, genre, length, and its
/// codec, bit depth or bitrate, sample rate and channels
pub fn audio_info(p: &Path) -> Option<Vec<(&'static str, String)>> {
    if !is_audio(p) {
        return None;
    }
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries",
               "format=duration,bit_rate,format_name:format_tags:stream=codec_type,codec_name,sample_rate,channels,bits_per_raw_sample,bits_per_sample,bit_rate,sample_fmt,duration:stream_tags:stream_disposition=attached_pic",
               "-of", "json"])
        .arg(p)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    parse_audio(&String::from_utf8_lossy(&out.stdout))
}

/// The same, for the information panel beside a file's own tags
/// (crate::musictags shows them): how long it is and its format, for a file
/// whose tags are shown there; everything for the others.
pub fn audio_info_beside_tags(p: &Path) -> Option<Vec<(&'static str, String)>> {
    let rows = audio_info(p)?;
    if !crate::musictags::editable(p) {
        return Some(rows);
    }
    let keep = [t("Length"), t("Format")];
    Some(rows.into_iter().filter(|(k, _)| keep.contains(k)).collect())
}

fn parse_audio(json: &str) -> Option<Vec<(&'static str, String)>> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let streams = v.get("streams")?.as_array()?;
    let audio = streams.iter().find(|s| s.get("codec_type").and_then(|c| c.as_str()) == Some("audio"))?;
    let format = v.get("format");
    // (tags: the container's, then the stream's (Ogg and Opus keep them
    // there), any case)
    let mut tags: std::collections::HashMap<String, String> = Default::default();
    for t in [audio.get("tags"), format.and_then(|f| f.get("tags"))].into_iter().flatten() {
        if let Some(o) = t.as_object() {
            for (k, val) in o {
                if let Some(s) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    tags.entry(k.to_lowercase()).or_insert_with(|| s.to_string());
                }
            }
        }
    }
    let tag = |keys: &[&str]| keys.iter().find_map(|k| tags.get(*k).cloned());
    let mut rows: Vec<(&'static str, String)> = Vec::new();
    let artist = tag(&["artist"]);
    for (label, keys) in [(t("Title"), &["title"][..]), (t("Artist"), &["artist"]), (t("Album"), &["album"])] {
        if let Some(t) = tag(keys) {
            rows.push((label, t));
        }
    }
    if let Some(a) = tag(&["album_artist", "albumartist", "album artist"]).filter(|a| Some(a) != artist.as_ref()) {
        rows.push((t("Album Artist"), a));
    }
    // "3/12", or a separate total
    let of = |n: Option<String>, total: Option<String>| -> Option<String> {
        let n = n?;
        let (num, tot) = match n.split_once('/') {
            Some((a, b)) => (a.trim().to_string(), Some(b.trim().to_string())),
            None => (n.trim().to_string(), total),
        };
        let num = num.trim_start_matches('0');
        let num = if num.is_empty() { "0" } else { num };
        match tot.map(|t| t.trim_start_matches('0').to_string()).filter(|t| !t.is_empty() && t != "0") {
            Some(t) => Some(tr!("{} of {}", num, t)),
            None => Some(num.to_string()),
        }
    };
    if let Some(t) = of(tag(&["track", "tracknumber"]), tag(&["tracktotal", "totaltracks"])) {
        rows.push((crate::i18n::t("Track"), t));
    }
    // (a disc only where there is more than one)
    if let Some(d) = of(tag(&["disc", "discnumber"]), tag(&["disctotal", "totaldiscs"])).filter(|d| d != "1" && d != "1 of 1") {
        rows.push((t("Disc"), d));
    }
    if let Some(y) = tag(&["date", "year", "originaldate"]) {
        // (a full date stays one; a timestamp's year is enough)
        let y = if y.len() > 10 && y.as_bytes().get(4) == Some(&b'-') { y[..10].to_string() } else { y };
        rows.push((t("Year"), y));
    }
    for (label, keys) in [
        (t("Genre"), &["genre"][..]),
        (t("Composer"), &["composer"]),
        (t("Conductor"), &["conductor"]),
        (t("Lyricist"), &["lyricist"]),
        (t("Label"), &["label", "publisher", "organization"]),
        (t("Catalog No."), &["catalognumber", "catalog_number"]),
        ("ISRC", &["isrc", "tsrc"]),
        (t("Copyright"), &["copyright"]),
    ] {
        if let Some(t) = tag(keys) {
            rows.push((label, t));
        }
    }
    // Tempo and key (DJ software's, and ID3's TBPM, TKEY)
    if let Some(bpm) = tag(&["bpm", "tbpm", "tempo"]).and_then(|b| b.parse::<f64>().ok()).filter(|b| *b > 0.0) {
        rows.push(("BPM", trim_num(bpm, 1)));
    }
    if let Some(k) = tag(&["initialkey", "key", "tkey"]) {
        rows.push((t("Key"), k));
    }
    if tag(&["compilation", "tcmp", "cpil"]).is_some_and(|c| c == "1" || c.eq_ignore_ascii_case("true")) {
        rows.push((t("Compilation"), t("Yes").into()));
    }
    // (lyrics: ID3's USLT is "lyrics-eng" and its kin)
    if tags.keys().any(|k| k == "lyrics" || k == "unsyncedlyrics" || k.starts_with("lyrics-") || k == "uslt") {
        rows.push((t("Lyrics"), t("Included").into()));
    }
    // ReplayGain: how much quieter or louder it plays, track and album
    let gain = |k: &str| tag(&[k]).and_then(|g| g.trim_end_matches("dB").trim().parse::<f64>().ok());
    let rg: Vec<String> = [(t("Track"), gain("replaygain_track_gain")), (t("Album"), gain("replaygain_album_gain"))]
        .into_iter()
        .filter_map(|(what, g)| g.map(|g| tr!("{} {}{} dB", what, if g > 0.0 { "+" } else { "" }, format!("{:.1}", g)).replace('-', "−")))
        .collect();
    if !rg.is_empty() {
        rows.push(("ReplayGain", rg.join(" · ")));
    }
    // (the container's length, else the sound's own)
    let secs = [format, Some(audio)].into_iter().flatten().find_map(|o| o.get("duration").and_then(|d| d.as_str()).and_then(|d| d.parse::<f64>().ok()));
    if let Some(s) = secs.filter(|s| *s > 0.0) {
        let t = s.round() as u64;
        rows.push((crate::i18n::t("Length"), if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) }));
    }
    // Format: "FLAC · 24-bit · 96 kHz · stereo", "MP3 · 320 kbit/s · 44.1 kHz · stereo"
    let num = |o: &serde_json::Value, k: &str| -> Option<u64> { o.get(k).and_then(|x| x.as_str().and_then(|s| s.parse().ok()).or_else(|| x.as_u64())) };
    let codec = audio.get("codec_name").and_then(|c| c.as_str()).unwrap_or("");
    let mut parts = vec![codec_name(codec)];
    let lossless = matches!(codec, "flac" | "alac" | "wavpack" | "ape" | "tta" | "mlp" | "truehd") || codec.starts_with("pcm_");
    let bits = num(audio, "bits_per_raw_sample").or_else(|| num(audio, "bits_per_sample")).filter(|b| *b > 0);
    if lossless {
        if let Some(b) = bits {
            parts.push(format!("{b}-bit"));
        }
    } else if let Some(b) = num(audio, "bit_rate").or_else(|| format.and_then(|f| num(f, "bit_rate"))).filter(|b| *b > 0) {
        parts.push(tr!("{} kbit/s", (b as f64 / 1000.0).round() as u64));
    }
    if let Some(hz) = num(audio, "sample_rate").filter(|h| *h > 0) {
        parts.push(tr!("{} kHz", trim_num(hz as f64 / 1000.0, 1)));
    }
    if let Some(c) = channels(audio.get("channels").and_then(|x| x.as_u64())) {
        parts.push(c);
    }
    rows.push((t("Format"), parts.join(" · ")));
    // (what made the file, unless it is FFmpeg's own mark)
    if let Some(e) = tag(&["encoded_by", "encoder", "encoder_settings", "tool"]).filter(|e| !e.starts_with("Lavf") && !e.starts_with("Lavc")) {
        rows.push((t("Encoder"), e));
    }
    if let Some(c) = tag(&["comment", "description"]).filter(|c| c.chars().count() <= 200) {
        rows.push((t("Comment"), c));
    }
    Some(rows)
}

fn resolution(w: u32, h: u32) -> String {
    tr!("{} \u{00d7} {}", w, h)
}

/// 30, 29.97, 23.976 fps (two decimals for the NTSC rates, none when whole)
fn frame_rate(fps: f64) -> String {
    tr!("{} fps", trim_num(fps, if (fps - fps.round()).abs() < 0.005 { 0 } else if (fps * 100.0 - (fps * 100.0).round()).abs() < 0.05 { 2 } else { 3 }))
}

fn trim_num(v: f64, places: usize) -> String {
    let s = format!("{v:.places$}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

/// ffmpeg's short codec names as people know them
fn codec_name(n: &str) -> String {
    match n {
        "h264" => "H.264".into(),
        "hevc" => "HEVC (H.265)".into(),
        "av1" => "AV1".into(),
        "vp9" => "VP9".into(),
        "vp8" => "VP8".into(),
        "mpeg4" => t("MPEG-4 Part 2").into(),
        "mpeg2video" => "MPEG-2".into(),
        "mpeg1video" => "MPEG-1".into(),
        "prores" => "ProRes".into(),
        "dnxhd" => "DNxHD".into(),
        "theora" => t("Theora").into(),
        "wmv3" | "wmv2" | "wmv1" => t("Windows Media Video").into(),
        "mjpeg" => t("Motion JPEG").into(),
        "gif" => "GIF".into(),
        "webp" => "WebP".into(),
        "aac" => "AAC".into(),
        "opus" => t("Opus").into(),
        "vorbis" => t("Vorbis").into(),
        "mp3" => "MP3".into(),
        "mp2" => "MP2".into(),
        "flac" => "FLAC".into(),
        "alac" => t("Apple Lossless").into(),
        "wavpack" => "WavPack".into(),
        "ape" => t("Monkey's Audio").into(),
        "tta" => "TTA".into(),
        "musepack7" | "musepack8" => t("Musepack").into(),
        n if n.starts_with("dsd_") => "DSD".into(),
        "ac3" => t("Dolby Digital (AC-3)").into(),
        "eac3" => t("Dolby Digital Plus (E-AC-3)").into(),
        "truehd" => t("Dolby TrueHD").into(),
        "dts" => "DTS".into(),
        "wmav2" | "wmav1" | "wmapro" => t("Windows Media Audio").into(),
        n if n.starts_with("pcm_") => "PCM".into(),
        "" => t("Unknown").into(),
        n => n.to_uppercase(),
    }
}

#[cfg(test)]
mod tests {

    /// (needs FFmpeg: a FLAC with tags and a cover, to Opus and Vorbis)
    #[test]
    fn ogg_keeps_the_cover() {
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let d = std::env::temp_dir().join(format!("ff-ogg-cover-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        let src = d.join("song.flac");
        let ff = |args: &[&str]| Command::new("ffmpeg").args(["-v", "error", "-y"]).args(args).current_dir(&d).status().unwrap().success();
        assert!(ff(&["-f", "lavfi", "-i", "sine=d=3:sample_rate=48000", "a.flac"]));
        assert!(ff(&["-f", "lavfi", "-i", "color=red:s=64x48", "-frames:v", "1", "c.jpg"]));
        assert!(ff(&["-i", "a.flac", "-i", "c.jpg", "-map", "0", "-map", "1", "-c", "copy", "-disposition:v", "attached_pic", "-metadata", "title=Tést = 1", "-metadata", "artist=Someone", "song.flac"]));
        for format in [AudioFormat::Opus, AudioFormat::Vorbis] {
            let out = convert_audio(std::slice::from_ref(&src), &AudioOptions { format, bitrate: 96 }, &mut crate::ops::Fixed(crate::ops::Resolution::Replace), &Cancel::new());
            assert!(out.errors.is_empty(), "{:?}", out.errors.len());
            let made = out.made[0].clone();
            let tags = Command::new("ffprobe").args(["-v", "error", "-show_entries", "stream_tags:format_tags", "-of", "json"]).arg(&made).output().unwrap();
            let tags = String::from_utf8_lossy(&tags.stdout).to_lowercase();
            assert!(tags.contains("tést = 1"), "{tags}");
            assert!(tags.contains("someone"), "{tags}");
            // (FFmpeg shows the picture tag as a picture stream of its own)
            let pic = Command::new("ffprobe").args(["-v", "error", "-select_streams", "v", "-show_entries", "stream=width,height", "-of", "csv=p=0"]).arg(&made).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&pic.stdout).trim(), "64,48", "{format:?}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn media_rows() {
        let j = r#"{"streams":[{"codec_type":"video","codec_name":"h264","profile":"High","width":1080,"height":1920,"avg_frame_rate":"30000/1001","r_frame_rate":"30/1","nb_read_packets":"300"},
                              {"codec_type":"audio","codec_name":"aac","sample_rate":"48000","channels":2}]}"#;
        let m = parse_media(j, false).unwrap();
        assert!(m.moving);
        assert_eq!(m.rows, vec![("Resolution", "1080 \u{00d7} 1920".into()), ("Frame Rate", "29.97 fps".into()),
                                ("Video Codec", "H.264 (High)".into()), ("Audio Codec", "AAC, 48 kHz, stereo".into())]);
        // (a phone's portrait video, stored on its side)
        let j = r#"{"streams":[{"codec_type":"video","codec_name":"hevc","profile":"Main 10","width":1920,"height":1080,"avg_frame_rate":"60/1","side_data_list":[{"rotation":-90}]}]}"#;
        let m = parse_media(j, false).unwrap();
        assert_eq!(m.rows[0].1, "1080 \u{00d7} 1920");
        assert_eq!(m.rows[1].1, "60 fps");
        assert_eq!(m.rows[2].1, "HEVC (H.265) (Main 10)");
        // (an animated GIF moves; one of one frame does not)
        let j = r#"{"streams":[{"codec_type":"video","codec_name":"gif","width":480,"height":270,"avg_frame_rate":"15/1","nb_read_packets":"45"}]}"#;
        let m = parse_media(j, true).unwrap();
        assert!(m.moving);
        assert_eq!(m.rows.len(), 2);
        let j = r#"{"streams":[{"codec_type":"video","codec_name":"gif","width":48,"height":48,"avg_frame_rate":"0/0","nb_read_packets":"1"}]}"#;
        assert!(!parse_media(j, true).unwrap().moving);
        // A film: its title, length, 10-bit HDR10 with Dolby Vision, bitrate,
        // two sound tracks and subtitles in their languages, chapters
        let film = r#"{"streams":[
            {"codec_type":"video","codec_name":"hevc","profile":"Main 10","width":3840,"height":2160,"avg_frame_rate":"24000/1001","pix_fmt":"yuv420p10le",
             "color_transfer":"smpte2084","side_data_list":[{"side_data_type":"DOVI configuration record","dv_profile":8}]},
            {"codec_type":"audio","codec_name":"truehd","sample_rate":"48000","channels":8,"tags":{"language":"eng","title":"Atmos"}},
            {"codec_type":"audio","codec_name":"ac3","sample_rate":"48000","channels":6,"tags":{"language":"fre"}},
            {"codec_type":"subtitle","codec_name":"subrip","tags":{"language":"eng"},"disposition":{"forced":1,"hearing_impaired":0}},
            {"codec_type":"subtitle","codec_name":"hdmv_pgs_subtitle","tags":{"language":"spa"},"disposition":{"forced":0,"hearing_impaired":1}}],
            "chapters":[{"id":0},{"id":1},{"id":2}],
            "format":{"duration":"7384.5","bit_rate":"45200000","tags":{"title":"The Film"}}}"#;
        let m = parse_media(film, false).unwrap();
        let rows: Vec<(&str, &str)> = m.rows.iter().map(|(k, v)| (*k, v.as_str())).collect();
        assert_eq!(rows, [
            ("Title", "The Film"),
            ("Resolution", "3840 \u{00d7} 2160"),
            ("Frame Rate", "23.976 fps"),
            ("Length", "2:03:05"),
            ("Video Codec", "HEVC (H.265) (Main 10) · 10-bit"),
            ("HDR", "Dolby Vision (profile 8) · HDR10"),
            ("Bitrate", "45.2 Mbit/s"),
            ("Audio Tracks", "English “Atmos” · Dolby TrueHD, 48 kHz, 7.1\nFrench · Dolby Digital (AC-3), 48 kHz, 5.1"),
            ("Subtitles", "English (forced)\nSpanish (SDH)"),
            ("Chapters", "3"),
        ]);
        assert_eq!(frame_rate(23.976_023_976), "23.976 fps");
        assert_eq!(frame_rate(25.0), "25 fps");
    }
    use super::*;

    #[test]
    fn image_arguments() {
        let o = ImageOptions { format: ImageFormat::Jpeg, quality: 70, max_side: Some(1920) };
        let a = image_args(Path::new("/p/a b.png"), Path::new("/p/a b.jpg"), &o);
        let a: Vec<String> = a.iter().map(|s| s.to_string_lossy().into_owned()).collect();
        assert_eq!(a, ["/p/a b.png", "-auto-orient", "-resize", "1920x1920>", "-strip", "-quality", "70", "jpeg:/p/a b.jpg"]);
        let o = ImageOptions { format: ImageFormat::Png, quality: 70, max_side: None };
        let a = image_args(Path::new("/x.jpg"), Path::new("/x.png"), &o);
        assert!(a.iter().any(|s| s == "png:compression-level=9") && !a.iter().any(|s| s == "-quality"));
        let s = |v: Vec<OsString>| v.iter().map(|s| s.to_string_lossy().into_owned()).collect::<Vec<_>>();
        // A GIF's first frame as a JPEG XL; its frames kept as a WebP.
        let a = s(image_args(Path::new("/p/c.gif"), Path::new("/p/c.jxl"), &ImageOptions { format: ImageFormat::Jxl, quality: 80, max_side: None }));
        assert_eq!(a[0], "/p/c.gif[0]");
        assert_eq!(a.last().unwrap(), "jxl:/p/c.jxl");
        let a = s(image_args(Path::new("/p/c.gif"), Path::new("/p/c.webp"), &ImageOptions { format: ImageFormat::Webp, quality: 80, max_side: None }));
        assert_eq!(&a[..2], ["/p/c.gif", "-coalesce"]);
        // An icon: 256 px at most; a TIFF: LZW, no quality.
        let a = s(image_args(Path::new("/p/d.png"), Path::new("/p/d.ico"), &ImageOptions { format: ImageFormat::Ico, quality: 80, max_side: Some(1920) }));
        assert!(a.windows(2).any(|w| w == ["-resize", "256x256>"]) && a.last().unwrap() == "ico:/p/d.ico");
        let a = s(image_args(Path::new("/p/d.cr2"), Path::new("/p/d.tif"), &ImageOptions { format: ImageFormat::Tiff, quality: 80, max_side: None }));
        assert!(a.windows(2).any(|w| w == ["-compress", "lzw"]) && !a.iter().any(|x| x == "-quality") && a.last().unwrap() == "tiff:/p/d.tif");
        // FFmpeg: JPEG XL by distance, a GIF with its palette in the scale's filter.
        let f = s(image_args_ffmpeg(Path::new("/p/e.png"), Path::new("/p/e.jxl"), &ImageOptions { format: ImageFormat::Jxl, quality: 90, max_side: None }));
        assert!(f.windows(2).any(|w| w == ["-c:v", "libjxl"]) && f.windows(2).any(|w| w == ["-distance", "1.0"]) && f.windows(2).any(|w| w == ["-f", "image2"]));
        let f = s(image_args_ffmpeg(Path::new("/p/e.png"), Path::new("/p/e.gif"), &ImageOptions { format: ImageFormat::Gif, quality: 90, max_side: Some(640) }));
        assert_eq!(f.iter().filter(|x| *x == "-vf").count(), 1);
        assert!(f.iter().any(|x| x.starts_with("scale=") && x.contains("palettegen")) && f.windows(2).any(|w| w == ["-frames:v", "1"]));
        assert!(!ImageFormat::Heic.ffmpeg() && !ImageFormat::Ico.ffmpeg() && ImageFormat::Jxl.ffmpeg());
        assert!(is_image(Path::new("x.NEF")) && is_image(Path::new("x.svg")) && !is_image(Path::new("x.mp4")));
    }

    #[test]
    fn outputs_never_overwrite() {
        let d = tempfile::tempdir().unwrap();
        let photo = d.path().join("photo.jpg");
        std::fs::write(&photo, b"x").unwrap();
        assert_eq!(output_for(&photo, "webp", &|_| false), d.path().join("photo.webp"));
        // Same format: never the original.
        assert_eq!(output_for(&photo, "jpg", &|_| false), d.path().join("photo (2).jpg"));
        assert_eq!(output_for(&photo, "webp", &|n| n == "photo.webp"), d.path().join("photo (2).webp"));
    }

    #[test]
    fn collects_images_from_folders() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("sub/.hidden")).unwrap();
        for f in ["a.JPG", "b.txt", "sub/c.png", "sub/.hidden/d.png", ".e.png"] {
            std::fs::write(d.path().join(f), b"x").unwrap();
        }
        let got = collect(&[d.path().to_path_buf()], is_image);
        assert_eq!(got, [d.path().join("a.JPG"), d.path().join("sub/c.png")]);
    }

    #[test]
    fn a_jpegs_quality() {
        // (made by the image crate's encoder at these qualities)
        for q in [40u8, 60, 75, 90] {
            let img = image::RgbImage::from_fn(32, 32, |x, y| image::Rgb([(x * 8) as u8, (y * 8) as u8, 128]));
            let mut buf = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, q).encode_image(&img).unwrap();
            let got = jpeg_quality(&buf).unwrap();
            assert!(got.abs_diff(q) <= 1, "{q} read as {got}");
        }
        assert_eq!(jpeg_quality(b"not a jpeg"), None);
    }

    #[test]
    fn replacing_originals() {
        let d = tempfile::tempdir().unwrap();
        let trash = crate::trash::Trash::with_home(d.path().join("Trash"));
        let dir = d.path().join("v");
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["a.mov", "a.mp4", "b.mp4", "b (2).mp4"] {
            std::fs::write(dir.join(f), f).unwrap();
        }
        let mut out = Outcome {
            made: vec![dir.join("a.mp4"), dir.join("b (2).mp4")],
            sources: vec![dir.join("a.mov"), dir.join("b.mp4")],
            ..Default::default()
        };
        replace_originals(&mut out, &trash);
        assert_eq!(out.replaced, 2);
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        // (a.mp4 was already free of its original's name; b's takes b.mp4 back)
        assert_eq!(out.made, [dir.join("a.mp4"), dir.join("b.mp4")]);
        assert!(!dir.join("a.mov").exists() && !dir.join("b (2).mp4").exists());
        assert_eq!(std::fs::read(dir.join("b.mp4")).unwrap(), b"b (2).mp4");
    }

    #[test]
    fn video_arguments_and_duration() {
        let s2 = |v: Vec<OsString>| v.iter().map(|s| s.to_string_lossy().into_owned()).collect::<Vec<_>>();
        let o = VideoOptions { container: Container::Mp4, video: VideoCodec::H264, audio: AudioCodec::Aac, quality: VideoQuality::Balanced, max_height: Some(720), hardware: false };
        let a: Vec<String> = video_args(Path::new("/v/in.mov"), Path::new("/v/in.mp4"), &o).iter().map(|s| s.to_string_lossy().into_owned()).collect();
        assert_eq!(&a[..5], ["-hide_banner", "-nostdin", "-y", "-i", "/v/in.mov"]);
        assert!(a.windows(2).any(|w| w == ["-vf", "scale=-2:'min(720,ih)'"]));
        assert!(a.windows(2).any(|w| w == ["-crf", "24"]));
        assert_eq!(a.last().unwrap(), "/v/in.mp4");
        let w: Vec<String> = video_args(Path::new("/v/in.mov"), Path::new("/v/in.webm"), &VideoOptions { container: Container::Webm, video: VideoCodec::Vp9, audio: AudioCodec::Opus, ..o })
            .iter().map(|s| s.to_string_lossy().into_owned()).collect();
        assert!(w.windows(2).any(|x| x == ["-c:v", "libvpx-vp9"]) && w.windows(2).any(|x| x == ["-c:a", "libopus"]));
        let g: Vec<String> = video_args(Path::new("/v/in.mov"), Path::new("/v/in.gif"), &VideoOptions { container: Container::Gif, ..o })
            .iter().map(|s| s.to_string_lossy().into_owned()).collect();
        assert!(g.iter().any(|x| x == "-an") && g.iter().any(|x| x.contains("palettegen")));
        let v = |o: VideoOptions| video_args(Path::new("/v/in.mov"), Path::new("/v/out"), &o).iter().map(|s| s.to_string_lossy().into_owned()).collect::<Vec<_>>();
        let k = v(VideoOptions { container: Container::Mkv, video: VideoCodec::H265, audio: AudioCodec::Copy, ..o });
        assert!(k.windows(2).any(|x| x == ["-c:a", "copy"]) && !k.iter().any(|x| x == "hvc1" || x == "+faststart"));
        let f = v(VideoOptions { container: Container::Mkv, audio: AudioCodec::Flac, ..o });
        assert!(f.windows(2).any(|x| x == ["-c:a", "flac"]) && !f.iter().any(|x| x == "-b:a"));
        let n = v(VideoOptions { container: Container::Mov, audio: AudioCodec::Silent, ..o });
        assert!(n.iter().any(|x| x == "-an") && !n.iter().any(|x| x == "-c:a"));
        let d = v(VideoOptions { audio: AudioCodec::Ac3, ..o });
        assert!(d.windows(2).any(|x| x == ["-b:a", "256k"]));
        // (every container's choices are its own: its first are the defaults)
        for c in Container::ALL {
            assert_eq!(c.video().is_empty(), c.animation());
            assert_eq!(c.audio().is_empty(), c.animation());
        }
        assert_eq!(o.label(), "MP4 (H.264, AAC)");
        // Editing codecs: a profile, 4:2:2, no bitrate; never on the graphics card.
        let p = s2(video_args(Path::new("/v/in.mp4"), Path::new("/v/in.mov"), &VideoOptions { container: Container::Mov, video: VideoCodec::ProRes, audio: AudioCodec::Pcm, quality: VideoQuality::Same, ..o }));
        assert!(p.windows(2).any(|x| x == ["-c:v", "prores_ks"]) && p.windows(2).any(|x| x == ["-profile:v", "3"]) && p.windows(2).any(|x| x == ["-pix_fmt", "yuv422p10le"]));
        assert!(!p.iter().any(|x| x == "yuv420p" || x == "-crf" || x == "-b:v"));
        let d = s2(video_args_on(Path::new("/v/in.mp4"), Path::new("/v/in.mov"), &VideoOptions { container: Container::Mov, video: VideoCodec::Dnxhr, audio: AudioCodec::Pcm, quality: VideoQuality::Small, ..o }, Some(&Gpu::Nvenc)));
        assert!(d.windows(2).any(|x| x == ["-profile:v", "dnxhr_lb"]) && !d.iter().any(|x| x.contains("nvenc")));
        assert!(hardware_encoder(VideoCodec::ProRes).is_none());
        let x = s2(video_args(Path::new("/v/in.mkv"), Path::new("/v/in.avi"), &VideoOptions { container: Container::Avi, video: VideoCodec::Mpeg4, audio: AudioCodec::Mp3, ..o }));
        assert!(x.windows(2).any(|w| w == ["-vtag", "xvid"]) && x.windows(2).any(|w| w == ["-q:v", "5"]));
        let x = s2(video_args(Path::new("/v/in.mkv"), Path::new("/v/in.mp4"), &VideoOptions { container: Container::Mp4, video: VideoCodec::Mpeg4, ..o }));
        assert!(!x.iter().any(|w| w == "xvid"));
        let t = s2(video_args(Path::new("/v/in.mp4"), Path::new("/v/in.ogv"), &VideoOptions { container: Container::Ogv, video: VideoCodec::Theora, audio: AudioCodec::Vorbis, ..o }));
        assert!(t.windows(2).any(|w| w == ["-c:v", "libtheora"]) && t.windows(2).any(|w| w == ["-c:a", "libvorbis"]));
        // Animations: no sound; a WebP at its quality, a PNG that plays forever.
        let w = s2(video_args(Path::new("/v/in.mp4"), Path::new("/v/in.webp"), &VideoOptions { container: Container::Webp, ..o }));
        assert!(w.iter().any(|x| x == "-an") && w.windows(2).any(|x| x == ["-quality", "75"]) && w.windows(2).any(|x| x == ["-f", "webp"]));
        let a = s2(video_args(Path::new("/v/in.mp4"), Path::new("/v/in.apng"), &VideoOptions { container: Container::Apng, ..o }));
        assert!(a.windows(2).any(|x| x == ["-plays", "0"]) && !a.iter().any(|x| x.contains("palettegen")));
        assert_eq!(VideoOptions { container: Container::Webp, ..o }.label(), "Animated WebP");
        assert!(is_video(Path::new("x.vob")) && is_video(Path::new("x.gif")));
        // (on the card: NVENC's own rate control, VA-API's frames uploaded
        // after the scaling, its device named before the input)
        let n = s2(video_args_on(Path::new("/v/in.mov"), Path::new("/v/o.mp4"), &o, Some(&Gpu::Nvenc)));
        assert!(n.windows(2).any(|x| x == ["-c:v", "h264_nvenc"]) && n.windows(2).any(|x| x == ["-cq", "25"]) && !n.iter().any(|x| x == "-crf"));
        let va = s2(video_args_on(Path::new("/v/in.mov"), Path::new("/v/o.mp4"), &VideoOptions { video: VideoCodec::H265, ..o },
                                  Some(&Gpu::Vaapi("/dev/dri/renderD128".into()))));
        assert_eq!(&va[3..6], ["-vaapi_device", "/dev/dri/renderD128", "-i"]);
        assert!(va.windows(2).any(|x| x == ["-vf", "scale=-2:'min(720,ih)',format=nv12,hwupload"]) && va.windows(2).any(|x| x == ["-c:v", "hevc_vaapi"]));
        assert!(va.windows(2).any(|x| x == ["-tag:v", "hvc1"]) && !va.iter().any(|x| x == "-pix_fmt"));
        // (Same as Original: the bitrates ffprobe gives; the video's from the
        // whole file's when its stream has none, as MKV's)
        assert_eq!(parse_bitrates(r#"{"streams":[{"codec_type":"video","bit_rate":"4000000"},{"codec_type":"audio","bit_rate":"160000"}],"format":{"bit_rate":"4200000"}}"#),
                   (Some(4_000_000), Some(160_000)));
        assert_eq!(parse_bitrates(r#"{"streams":[{"codec_type":"video"},{"codec_type":"audio","bit_rate":"128000"}],"format":{"bit_rate":"2128000"}}"#),
                   (Some(2_000_000), Some(128_000)));
        assert_eq!(parse_bitrates(r#"{"streams":[{"codec_type":"audio"}],"format":{"bit_rate":"128000"}}"#), (None, None));
        assert_eq!(parse_duration("  Duration: 00:01:02.50, start: 0.000000, bitrate: 1 kb/s"), Some(62.5));
        assert_eq!(parse_duration("  Duration: N/A, bitrate: N/A"), None);
        assert_eq!(parse_duration("Stream #0:0"), None);
    }

    #[test]
    fn music_tags() {
        // FLAC: Vorbis comments in capitals, totals apart, lossless
        let flac = r#"{"streams":[{"codec_type":"audio","codec_name":"flac","sample_rate":"96000","channels":2,"bits_per_raw_sample":"24"},
            {"codec_type":"video","codec_name":"mjpeg","disposition":{"attached_pic":1}}],
            "format":{"duration":"245.6","bit_rate":"2900000","tags":{"TITLE":"Song","ARTIST":"Band","ALBUM":"Record","ALBUMARTIST":"Band",
            "TRACKNUMBER":"03","TRACKTOTAL":"12","DISCNUMBER":"1","DISCTOTAL":"1","DATE":"2019","GENRE":"Rock"}}}"#;
        let rows = parse_audio(flac).unwrap();
        let rows: Vec<(&str, &str)> = rows.iter().map(|(k, v)| (*k, v.as_str())).collect();
        assert_eq!(rows, [("Title", "Song"), ("Artist", "Band"), ("Album", "Record"), ("Track", "3 of 12"), ("Year", "2019"),
                          ("Genre", "Rock"), ("Length", "4:06"), ("Format", "FLAC · 24-bit · 96 kHz · stereo")]);
        // MP3: ID3's "4/10", a second disc, a timestamp's date, a bitrate
        let mp3 = r#"{"streams":[{"codec_type":"audio","codec_name":"mp3","sample_rate":"44100","channels":2,"bit_rate":"320000"}],
            "format":{"duration":"3725","tags":{"title":"Long","artist":"A","album_artist":"Various","track":"4/10","disc":"2/2",
            "date":"2001-07-04T00:00:00Z","comment":"ripped"}}}"#;
        let rows = parse_audio(mp3).unwrap();
        let rows: Vec<(&str, &str)> = rows.iter().map(|(k, v)| (*k, v.as_str())).collect();
        assert_eq!(rows, [("Title", "Long"), ("Artist", "A"), ("Album Artist", "Various"), ("Track", "4 of 10"), ("Disc", "2 of 2"),
                          ("Year", "2001-07-04"), ("Length", "1:02:05"), ("Format", "MP3 · 320 kbit/s · 44.1 kHz · stereo"), ("Comment", "ripped")]);
        // Opus: its tags on the stream; no tags at all is still a format
        let opus = r#"{"streams":[{"codec_type":"audio","codec_name":"opus","sample_rate":"48000","channels":1,"tags":{"title":"Voice"}}],"format":{"bit_rate":"64000"}}"#;
        assert_eq!(parse_audio(opus).unwrap(), vec![("Title", "Voice".to_string()), ("Format", "Opus · 64 kbit/s · 48 kHz · mono".to_string())]);
        assert!(parse_audio(r#"{"streams":[{"codec_type":"video"}]}"#).is_none());
        // The rest a DJ's or a collector's file has
        let dj = r#"{"streams":[{"codec_type":"audio","codec_name":"mp3","sample_rate":"44100","channels":2,"bit_rate":"320000"}],
            "format":{"tags":{"title":"T","label":"Records Ltd","TBPM":"128","initialkey":"8A","compilation":"1","lyrics-eng":"la la",
            "REPLAYGAIN_TRACK_GAIN":"-6.20 dB","replaygain_album_gain":"+1.5 dB","encoded_by":"LAME 3.100","encoder":"Lavf60.16.100","ISRC":"USRC17607839"}}}"#;
        let rows = parse_audio(dj).unwrap();
        let rows: Vec<(&str, &str)> = rows.iter().map(|(k, v)| (*k, v.as_str())).collect();
        assert_eq!(rows, [("Title", "T"), ("Label", "Records Ltd"), ("ISRC", "USRC17607839"), ("BPM", "128"), ("Key", "8A"), ("Compilation", "Yes"),
                          ("Lyrics", "Included"), ("ReplayGain", "Track −6.2 dB · Album +1.5 dB"), ("Format", "MP3 · 320 kbit/s · 44.1 kHz · stereo"),
                          ("Encoder", "LAME 3.100")]);
    }

    #[test]
    fn covers_beside_music() {
        let d = tempfile::tempdir().unwrap();
        let song = d.path().join("01 Song.flac");
        std::fs::write(&song, b"").unwrap();
        assert_eq!(cover_beside(&song), None);
        std::fs::write(d.path().join("Folder.JPG"), b"x").unwrap();
        assert_eq!(cover_beside(&song), Some(d.path().join("Folder.JPG")));
        std::fs::write(d.path().join("cover.png"), b"x").unwrap();
        assert_eq!(cover_beside(&song), Some(d.path().join("cover.png")));
        // (a song with no picture inside: looked for once, remembered)
        let cache = d.path().join("cache");
        assert_eq!(cover_inside(&song, &cache), None);
        assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 1);
    }

    #[test]
    fn audio_arguments() {
        let s = |v: Vec<OsString>| v.iter().map(|s| s.to_string_lossy().into_owned()).collect::<Vec<_>>();
        let o = AudioOptions { format: AudioFormat::Mp3, bitrate: 192 };
        let a = s(audio_args(Path::new("/m/a.flac"), Path::new("/m/a.mp3"), &o));
        assert!(a.windows(2).any(|w| w == ["-c:a", "libmp3lame"]) && a.windows(2).any(|w| w == ["-b:a", "192k"]));
        assert!(a.windows(2).any(|w| w == ["-map", "0:v:0?"]), "cover art kept");
        assert_eq!(a.last().unwrap(), "/m/a.mp3");
        // Lossless: no bitrate. Opus: no cover. A video's picture is never copied.
        let a = s(audio_args(Path::new("/m/a.m4a"), Path::new("/m/a.flac"), &AudioOptions { format: AudioFormat::Flac, bitrate: 192 }));
        assert!(!a.iter().any(|x| x == "-b:a"));
        let a = s(audio_args(Path::new("/m/a.flac"), Path::new("/m/a.opus"), &AudioOptions { format: AudioFormat::Opus, bitrate: 128 }));
        assert!(a.iter().any(|x| x == "-vn"));
        let a = s(audio_args(Path::new("/m/clip.mp4"), Path::new("/m/clip.m4a"), &AudioOptions { format: AudioFormat::AacM4a, bitrate: 256 }));
        assert!(a.iter().any(|x| x == "-vn"));
        assert!(is_audio(Path::new("x.FLAC")) && !is_audio(Path::new("x.mp4")));
        // Vorbis: a bitrate; AIFF: big-endian PCM; WMA: two channels.
        let a = s(audio_args(Path::new("/m/a.flac"), Path::new("/m/a.ogg"), &AudioOptions { format: AudioFormat::Vorbis, bitrate: 192 }));
        assert!(a.windows(2).any(|w| w == ["-c:a", "libvorbis"]) && a.windows(2).any(|w| w == ["-b:a", "192k"]) && a.iter().any(|x| x == "-vn"));
        let a = s(audio_args(Path::new("/m/a.flac"), Path::new("/m/a.aiff"), &AudioOptions { format: AudioFormat::Aiff, bitrate: 192 }));
        assert!(a.windows(2).any(|w| w == ["-c:a", "pcm_s16be"]) && !a.iter().any(|x| x == "-b:a"));
        let a = s(audio_args(Path::new("/m/a.dts"), Path::new("/m/a.wma"), &AudioOptions { format: AudioFormat::Wma, bitrate: 320 }));
        assert!(a.windows(2).any(|w| w == ["-ac", "2"]));
        let a = s(audio_args(Path::new("/m/a.wav"), Path::new("/m/a.ac3"), &AudioOptions { format: AudioFormat::Ac3, bitrate: 1000 }));
        assert!(a.windows(2).any(|w| w == ["-b:a", "640k"]));
        assert!(AudioFormat::ALL.iter().all(|f| !f.ext().is_empty()) && is_audio(Path::new("b.dsf")));
    }

    /// Real conversion with FFmpeg when it is installed (no ImageMagick).
    #[test]
    fn converts_images_with_ffmpeg() {
        if !crate::terminal::on_path("ffmpeg") {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("red.png");
        image::RgbImage::from_pixel(64, 48, image::Rgb([200, 30, 30])).save(&src).unwrap();
        for f in [ImageFormat::Jpeg, ImageFormat::Png, ImageFormat::Webp, ImageFormat::Avif] {
            let o = ImageOptions { format: f, quality: 70, max_side: Some(32) };
            let out = convert_images("ffmpeg", std::slice::from_ref(&src), &o, &mut crate::ops::Fixed(crate::ops::Resolution::Skip), &Cancel::new());
            assert!(out.errors.is_empty(), "{f:?}: {:?}", out.errors);
            if f == ImageFormat::Avif {
                // (the image crate here reads no AVIF: a file was made)
                assert!(std::fs::metadata(&out.made[0]).unwrap().len() > 0);
                continue;
            }
            let img = image::open(&out.made[0]).unwrap();
            assert_eq!((img.width(), img.height()), (32, 24), "{f:?}");
        }
    }

    /// Real conversion when ImageMagick is installed.
    #[test]
    fn converts_with_imagemagick() {
        let Some(prog) = ["magick", "convert"].into_iter().find(|p| crate::terminal::on_path(p)) else { return };
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("red.png");
        image::RgbImage::from_pixel(64, 48, image::Rgb([200, 30, 30])).save(&src).unwrap();
        let o = ImageOptions { format: ImageFormat::Webp, quality: 70, max_side: Some(32) };
        let out = convert_images(prog, &[src.clone(), src.clone()], &o, &mut crate::ops::Fixed(crate::ops::Resolution::Skip), &Cancel::new());
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert_eq!(out.made.len(), 2);
        assert!(out.made.contains(&d.path().join("red.webp")) && out.made.contains(&d.path().join("red (2).webp")));
        let img = image::open(d.path().join("red.webp")).unwrap();
        assert_eq!((img.width(), img.height()), (32, 24));
    }
}
