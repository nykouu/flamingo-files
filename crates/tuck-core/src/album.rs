// SPDX-License-Identifier: GPL-3.0-or-later
//! A folder of an album: when most of a folder's files are music and most
//! of those share one album tag, that album (its title, artist, year,
//! genre, cover) and its tracks in order, for the information panel to show
//! as an album you can play (read with Lofty, MIT OR Apache-2.0).

use std::path::{Path, PathBuf};
use std::time::Duration;

use lofty::config::ParseOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::PictureType;
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, Tag};

/// Folders of more music files than this are not looked at (a library,
/// not an album)
const MOST: usize = 300;

/// What sits beside an album's tracks and does not make it less of one:
/// scans and covers, cue sheets, rip logs, playlists, lyrics
const BESIDE: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "gif", "bmp", "cue", "log", "txt", "nfo", "m3u", "m3u8", "pls", "sfv", "md5", "accurip",
    "pdf", "lrc", "ini", "db",
];

/// A cover's file beside the tracks, by its name (cover.jpg, Folder.png…)
const COVER_NAMES: &[&str] = &["cover", "folder", "front", "albumart", "album", "albumartsmall"];

#[derive(Debug, Clone)]
pub struct Track {
    pub path: PathBuf,
    pub title: String,
    pub artist: Option<String>,
    pub number: Option<u32>,
    pub disc: Option<u32>,
    pub duration: Duration,
}

#[derive(Debug, Clone)]
pub struct Album {
    pub dir: PathBuf,
    pub title: String,
    /// The album artist, or the one artist of every track, or None for
    /// several
    pub artist: Option<String>,
    pub year: Option<String>,
    pub genre: Option<String>,
    pub tracks: Vec<Track>,
    /// The cover's picture (a file beside the tracks, or the first track's
    /// own), as it was stored
    pub cover: Option<Vec<u8>>,
}

impl Album {
    pub fn duration(&self) -> Duration {
        self.tracks.iter().map(|t| t.duration).sum()
    }

    /// More than one disc among the tracks
    pub fn discs(&self) -> bool {
        let mut d = self.tracks.iter().filter_map(|t| t.disc);
        match d.next() {
            Some(first) => d.any(|x| x != first),
            None => false,
        }
    }
}

struct Read {
    path: PathBuf,
    album: Option<String>,
    album_artist: Option<String>,
    artist: Option<String>,
    title: Option<String>,
    number: Option<u32>,
    disc: Option<u32>,
    year: Option<String>,
    genre: Option<String>,
    duration: Duration,
}

fn text(tag: Option<&Tag>, key: ItemKey) -> Option<String> {
    tag?.get_string(key).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

/// Several genres in one tag (`Vaporwave;Electronic`, `Rock / Pop`, `Rock, Pop` or
/// NUL-separated as ID3v2.4 keeps them) as `Vaporwave, Electronic`: one
/// unbroken word of them could not wrap, and widened the panel
fn genres(g: &str) -> Option<String> {
    let mut out: Vec<&str> = Vec::new();
    for p in g.split([';', '\0', ',', '|']).flat_map(|p| p.split(" / ")).map(str::trim).filter(|p| !p.is_empty()) {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(p)) {
            out.push(p);
        }
    }
    (!out.is_empty()).then(|| out.join(", "))
}

fn read_one(path: &Path) -> Option<Read> {
    let file = Probe::open(path).ok()?.options(ParseOptions::new().read_cover_art(false)).read().ok()?;
    let tag = file.primary_tag().or_else(|| file.first_tag());
    let year = text(tag, ItemKey::RecordingDate)
        .or_else(|| text(tag, ItemKey::Year))
        .or_else(|| text(tag, ItemKey::OriginalReleaseDate))
        .map(|d| d.chars().take(4).collect::<String>())
        .filter(|y| y.len() == 4 && y.chars().all(|c| c.is_ascii_digit()));
    Some(Read {
        path: path.to_path_buf(),
        album: text(tag, ItemKey::AlbumTitle),
        album_artist: text(tag, ItemKey::AlbumArtist),
        artist: text(tag, ItemKey::TrackArtist),
        title: text(tag, ItemKey::TrackTitle),
        number: tag.and_then(|t| t.track()),
        disc: tag.and_then(|t| t.disk()),
        year,
        genre: text(tag, ItemKey::Genre).and_then(|g| genres(&g)),
        duration: file.properties().duration(),
    })
}

/// The value most of them have (ties: the first met)
fn most<'a>(values: impl Iterator<Item = &'a str>) -> Option<(&'a str, usize)> {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for v in values {
        match counts.iter_mut().find(|(k, _)| *k == v) {
            Some(c) => c.1 += 1,
            None => counts.push((v, 1)),
        }
    }
    counts.into_iter().fold(None, |best, c| match best {
        Some(b) if b.1 >= c.1 => Some(b),
        _ => Some(c),
    })
}

/// The folder's music files and the rest, when it is mostly music (hidden
/// files, folders and what sits beside an album not counted): None
/// otherwise
fn music_files(dir: &Path) -> Option<Vec<PathBuf>> {
    let mut music = Vec::new();
    let mut other = 0usize;
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if crate::entry::is_hidden_name(&name) || e.file_type().map(|t| t.is_dir()).unwrap_or(true) {
            continue;
        }
        let p = e.path();
        if crate::media::is_audio(&p) {
            music.push(p);
            if music.len() > MOST {
                return None;
            }
        } else if !p
            .extension()
            .map(|x| x.to_string_lossy().to_ascii_lowercase())
            .is_some_and(|x| BESIDE.contains(&x.as_str()))
        {
            other += 1;
        }
    }
    (music.len() >= 2 && music.len() > other).then_some(music)
}

/// The cover: a picture file named as one beside the tracks, else the
/// front cover (or the first picture) in the first track that has one
fn cover(dir: &Path, tracks: &[Track]) -> Option<Vec<u8>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let stem = p.file_stem().map(|s| s.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            let ext = p.extension().map(|s| s.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            COVER_NAMES.contains(&stem.as_str()) && ["jpg", "jpeg", "png", "webp"].contains(&ext.as_str())
        })
        .collect();
    files.sort_by_key(|p| {
        let stem = p.file_stem().map(|s| s.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        COVER_NAMES.iter().position(|n| *n == stem).unwrap_or(usize::MAX)
    });
    if let Some(bytes) = files.first().and_then(|p| std::fs::read(p).ok()) {
        return Some(bytes);
    }
    for t in tracks.iter().take(8) {
        let Ok(file) = Probe::open(&t.path).and_then(|p| p.read()) else { continue };
        for tag in file.tags() {
            let pics = tag.pictures();
            if let Some(p) = pics.iter().find(|p| p.pic_type() == PictureType::CoverFront).or_else(|| pics.first()) {
                return Some(p.data().to_vec());
            }
        }
    }
    None
}

/// The album `dir` holds, when most of its files are music and most of
/// those (two at least) share one album tag; its tracks those of that
/// album, by disc and number (then name)
pub fn read(dir: &Path) -> Option<Album> {
    let files = music_files(dir)?;
    let read: Vec<Read> = files.iter().filter_map(|p| read_one(p)).collect();
    let (title, n) = most(read.iter().filter_map(|r| r.album.as_deref()))?;
    if n < 2 || n * 2 <= files.len() {
        return None;
    }
    let title = title.to_owned();
    let mut ours: Vec<&Read> = read.iter().filter(|r| r.album.as_deref() == Some(title.as_str())).collect();
    ours.sort_by(|a, b| {
        (a.disc.unwrap_or(1), a.number.unwrap_or(u32::MAX))
            .cmp(&(b.disc.unwrap_or(1), b.number.unwrap_or(u32::MAX)))
            .then_with(|| crate::sort::natural_cmp(&a.path.to_string_lossy(), &b.path.to_string_lossy()))
    });
    // (its artist: the album artist most give, else the one artist of all)
    let artist = most(ours.iter().filter_map(|r| r.album_artist.as_deref())).map(|(a, _)| a.to_owned()).or_else(|| {
        let mut a = ours.iter().map(|r| r.artist.as_deref());
        let first = a.next().flatten()?;
        a.all(|x| x == Some(first)).then(|| first.to_owned())
    });
    let year = most(ours.iter().filter_map(|r| r.year.as_deref())).map(|(y, _)| y.to_owned());
    let genre = most(ours.iter().filter_map(|r| r.genre.as_deref())).map(|(g, _)| g.to_owned());
    let tracks: Vec<Track> = ours
        .iter()
        .map(|r| Track {
            path: r.path.clone(),
            title: r.title.clone().unwrap_or_else(|| {
                r.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
            }),
            artist: r.artist.clone(),
            number: r.number,
            disc: r.disc,
            duration: r.duration,
        })
        .collect();
    let cover = cover(dir, &tracks);
    Some(Album { dir: dir.to_path_buf(), title, artist, year, genre, tracks, cover })
}

/// A small, blurred copy of the cover (RGBA, `size` × `size`), for a
/// background behind the album: enlarged, it stays smooth
pub fn backdrop(cover: &[u8], size: u32) -> Option<(u32, u32, Vec<u8>)> {
    let img = image::load_from_memory(cover).ok()?;
    let small = img.resize_to_fill(size, size, image::imageops::FilterType::Triangle).to_rgba8();
    let mut blurred = image::imageops::blur(&small, size as f32 / 12.0);
    // (its colours kept, its light and dark brought toward their mean, so
    // text over it reads the same all down the panel; a little more
    // colourful, as it is mostly hidden under the panel's own colour)
    let n = (size * size) as f32;
    let mean: [f32; 3] = {
        let mut m = [0.0f32; 3];
        for p in blurred.pixels() {
            for c in 0..3 {
                m[c] += p[c] as f32;
            }
        }
        m.map(|v| v / n)
    };
    let grey = (mean[0] + mean[1] + mean[2]) / 3.0;
    // (a bright cover darkened to a middle grey's light at most)
    let dim = if grey > 120.0 { 120.0 / grey } else { 1.0 };
    for p in blurred.pixels_mut() {
        for c in 0..3 {
            let v = mean[c] + (p[c] as f32 - mean[c]) * 0.45;
            let v = (grey + (v - grey) * 1.35) * dim;
            p[c] = v.clamp(0.0, 255.0) as u8;
        }
    }
    Some((size, size, blurred.into_raw()))
}

/// The cover's own colour, to tint what is drawn over it: the most
/// colourful hue it has much of (by hue, weighted by saturation), its
/// pixels' mean; a grey cover gives its mean grey
pub fn tint(cover: &[u8]) -> Option<[u8; 3]> {
    let img = image::load_from_memory(cover).ok()?.thumbnail(48, 48).to_rgb8();
    const BINS: usize = 24;
    let mut weight = [0f32; BINS];
    let mut sum = [[0f32; 3]; BINS];
    let mut all = [0f32; 3];
    for p in img.pixels() {
        let [r, g, b] = p.0.map(|c| c as f32 / 255.0);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let l = (max + min) / 2.0;
        let d = max - min;
        for (a, c) in all.iter_mut().zip([r, g, b]) {
            *a += c;
        }
        // (near black, white or grey: no hue to speak of)
        if d < 0.08 || l < 0.08 || l > 0.95 {
            continue;
        }
        let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-3);
        let h = if max == r {
            ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        } / 6.0;
        let bin = ((h * BINS as f32) as usize).min(BINS - 1);
        weight[bin] += s * s;
        for (a, c) in sum[bin].iter_mut().zip([r, g, b]) {
            *a += c * s * s;
        }
    }
    let n = (img.width() * img.height()) as f32;
    let (best, w) = weight.iter().enumerate().fold((0, 0f32), |b, (i, w)| if *w > b.1 { (i, *w) } else { b });
    // (colour enough: a twentieth of the picture, fully saturated)
    let rgb = if w > n * 0.05 { sum[best].map(|c| c / w) } else { all.map(|c| c / n) };
    Some(rgb.map(|c| (c * 255.0).round().clamp(0.0, 255.0) as u8))
}

/// The cover as RGBA, no bigger than `max` on its longer side
pub fn cover_rgba(cover: &[u8], max: u32) -> Option<(u32, u32, Vec<u8>)> {
    let img = image::load_from_memory(cover).ok()?;
    let img = if img.width() > max || img.height() > max { img.thumbnail(max, max) } else { img };
    let rgba = img.to_rgba8();
    Some((rgba.width(), rgba.height(), rgba.into_raw()))
}

/// The tracks' artists, kept only where they differ from the album's
pub fn shown_artist<'a>(album: &Album, track: &'a Track) -> Option<&'a str> {
    let a = track.artist.as_deref()?;
    (album.artist.as_deref() != Some(a)).then_some(a)
}

#[cfg(test)]
mod tests {
    #[test]
    fn genres_split() {
        assert_eq!(super::genres("Vaporwave;Electronic;vaporwave").as_deref(), Some("Vaporwave, Electronic"));
        assert_eq!(super::genres("Rock / Pop").as_deref(), Some("Rock, Pop"));
        assert_eq!(super::genres(" ; ").as_deref(), None);
    }

    use super::*;
    use std::process::Command;

    #[test]
    fn finds_the_album() {
        // (FFmpeg makes the songs: where it is missing, as on CI, nothing to test)
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let d = std::env::temp_dir().join(format!("tuck-album-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let ff = |args: &[&str]| Command::new("ffmpeg").args(["-v", "error", "-y"]).args(args).current_dir(&d).status().unwrap().success();
        assert!(ff(&["-f", "lavfi", "-i", "color=red:s=64x48", "-frames:v", "1", "cover.jpg"]));
        for (i, (name, album)) in [("b", "Record"), ("a", "Record"), ("c", "Record"), ("x", "Other")].iter().enumerate() {
            let n = (3 - i.min(3)).to_string();
            assert!(ff(&[
                "-f", "lavfi", "-i", "sine=d=1", "-metadata", &format!("title=Song {name}"), "-metadata", &format!("album={album}"),
                "-metadata", "artist=Someone", "-metadata", &format!("track={n}"), "-metadata", "date=1999-05-01", &format!("{name}.mp3"),
            ]));
        }
        std::fs::write(d.join("rip.log"), "").unwrap();
        let a = read(&d).expect("an album");
        assert_eq!(a.title, "Record");
        assert_eq!(a.artist.as_deref(), Some("Someone"));
        assert_eq!(a.year.as_deref(), Some("1999"));
        assert_eq!(a.tracks.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["Song c", "Song a", "Song b"]);
        assert!(a.tracks[0].duration.as_millis() > 500);
        assert!(a.cover.is_some());
        assert!(backdrop(a.cover.as_ref().unwrap(), 48).is_some());
        let [r, g, b] = tint(a.cover.as_ref().unwrap()).unwrap();
        assert!(r > 200 && g < 60 && b < 60, "{r} {g} {b}");
        // (not mostly music: no album)
        for i in 0..5 {
            std::fs::write(d.join(format!("doc{i}.odt")), "").unwrap();
        }
        assert!(read(&d).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }
}
