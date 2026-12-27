//! A music file's tags, read and changed (the information panel shows them
//! and lets each be edited, for one file or many at once), with Lofty
//! (MIT OR Apache-2.0).
//!
//! Editing keeps what the tag holds beyond what is edited: the format's own
//! tag (ID3v2, Vorbis comments, MP4's ilst, APE) is split into the fields
//! every format shares and the rest (its other frames, pictures, chapters),
//! the field is changed, and the two are put back together
//! (lofty's SplitTag / MergeTag), so nothing else is lost.

use std::fs::{File, OpenOptions};
use std::path::Path;

use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::{AudioFile, FileType, TaggedFileExt};
use lofty::tag::{ItemKey, ItemValue, MergeTag, SplitTag, Tag};

use crate::i18n::t;
use crate::n_;

/// A field of a music file's tags
pub type Key = ItemKey;

/// The fields shown even when a file does not have them (so they can be
/// filled in), in this order; the others a file has come after them
pub const COMMON: &[Key] = &[
    ItemKey::TrackTitle,
    ItemKey::TrackArtist,
    ItemKey::AlbumTitle,
    ItemKey::AlbumArtist,
    ItemKey::TrackNumber,
    ItemKey::TrackTotal,
    ItemKey::DiscNumber,
    ItemKey::DiscTotal,
    ItemKey::RecordingDate,
    ItemKey::Genre,
    ItemKey::Composer,
    ItemKey::Comment,
];

/// A field's name, in the user's language
pub fn label(key: Key) -> String {
    let named = match key {
        ItemKey::TrackTitle => n_!("Title"),
        ItemKey::TrackArtist => n_!("Artist"),
        ItemKey::TrackArtists => n_!("Artists"),
        ItemKey::AlbumTitle => n_!("Album"),
        ItemKey::AlbumArtist => n_!("Album Artist"),
        ItemKey::AlbumArtists => n_!("Album Artists"),
        ItemKey::TrackNumber => n_!("Track"),
        ItemKey::TrackTotal => n_!("Tracks"),
        ItemKey::DiscNumber => n_!("Disc"),
        ItemKey::DiscTotal => n_!("Discs"),
        ItemKey::RecordingDate => n_!("Date"),
        ItemKey::Year => n_!("Year"),
        ItemKey::ReleaseDate => n_!("Release Date"),
        ItemKey::OriginalReleaseDate => n_!("Original Release Date"),
        ItemKey::Genre => n_!("Genre"),
        ItemKey::Composer => n_!("Composer"),
        ItemKey::Conductor => n_!("Conductor"),
        ItemKey::Lyricist => n_!("Lyricist"),
        ItemKey::Arranger => n_!("Arranger"),
        ItemKey::Writer => n_!("Writer"),
        ItemKey::Producer => n_!("Producer"),
        ItemKey::Engineer => n_!("Engineer"),
        ItemKey::Performer => n_!("Performer"),
        ItemKey::Remixer => n_!("Remixer"),
        ItemKey::Publisher => n_!("Publisher"),
        ItemKey::Label => n_!("Label"),
        ItemKey::Comment => n_!("Comment"),
        ItemKey::Description => n_!("Description"),
        ItemKey::Lyrics | ItemKey::UnsyncLyrics => n_!("Lyrics"),
        ItemKey::Bpm | ItemKey::IntegerBpm => "BPM",
        ItemKey::InitialKey => n_!("Key"),
        ItemKey::Mood => n_!("Mood"),
        ItemKey::Language => n_!("Language"),
        ItemKey::CopyrightMessage => n_!("Copyright"),
        ItemKey::License => n_!("License"),
        ItemKey::Isrc => "ISRC",
        ItemKey::Barcode => n_!("Barcode"),
        ItemKey::CatalogNumber => n_!("Catalog No."),
        ItemKey::EncodedBy => n_!("Encoded By"),
        ItemKey::EncoderSoftware => n_!("Encoder"),
        ItemKey::EncoderSettings => n_!("Encoder Settings"),
        ItemKey::FlagCompilation => n_!("Compilation"),
        ItemKey::ContentGroup => n_!("Grouping"),
        ItemKey::Work => n_!("Work"),
        ItemKey::Movement => n_!("Movement"),
        ItemKey::TrackSubtitle => n_!("Subtitle"),
        ItemKey::SetSubtitle => n_!("Disc Subtitle"),
        ItemKey::OriginalArtist => n_!("Original Artist"),
        ItemKey::OriginalAlbumTitle => n_!("Original Album"),
        ItemKey::TrackTitleSortOrder => n_!("Title (Sort)"),
        ItemKey::TrackArtistSortOrder => n_!("Artist (Sort)"),
        ItemKey::AlbumTitleSortOrder => n_!("Album (Sort)"),
        ItemKey::AlbumArtistSortOrder => n_!("Album Artist (Sort)"),
        ItemKey::ComposerSortOrder => n_!("Composer (Sort)"),
        ItemKey::ReplayGainTrackGain => "ReplayGain Track Gain",
        ItemKey::ReplayGainTrackPeak => "ReplayGain Track Peak",
        ItemKey::ReplayGainAlbumGain => "ReplayGain Album Gain",
        ItemKey::ReplayGainAlbumPeak => "ReplayGain Album Peak",
        ItemKey::ReleaseCountry => n_!("Release Country"),
        _ => "",
    };
    if !named.is_empty() {
        return t(named).to_string();
    }
    // (the rest by their names: "MusicBrainzTrackId" as "MusicBrainz Track ID")
    let raw = format!("{key:?}");
    let mut out = String::new();
    for (i, c) in raw.chars().enumerate() {
        if i > 0 && c.is_uppercase() && !raw[..raw.char_indices().nth(i).map_or(0, |(b, _)| b)].ends_with(|p: char| p.is_uppercase()) {
            out.push(' ');
        }
        out.push(c);
    }
    let out = out.replace("Music Brainz", "MusicBrainz").replace("Acoust Id", "AcoustID");
    match out.strip_suffix(" Id") {
        Some(s) => format!("{s} ID"),
        None => out,
    }
}

/// Can this file's tags be changed here?
pub fn editable(path: &Path) -> bool {
    file_type(path).is_some_and(|t| {
        matches!(
            t,
            FileType::Mpeg | FileType::Flac | FileType::Opus | FileType::Vorbis | FileType::Speex | FileType::Mp4 | FileType::Ape | FileType::WavPack | FileType::Mpc
        )
    })
}

fn file_type(path: &Path) -> Option<FileType> {
    lofty::probe::Probe::open(path).ok()?.guess_file_type().ok()?.file_type()
}

/// A file's tags: the text fields it has, in COMMON's order then the rest
/// (several values of a field joined with "; "). None when it is not a
/// music file Lofty reads.
pub fn read(path: &Path) -> Option<Vec<(Key, String)>> {
    let tagged = lofty::read_from_path(path).ok()?;
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag());
    let mut out: Vec<(Key, String)> = Vec::new();
    if let Some(tag) = tag {
        for item in tag.items() {
            let v = match item.value() {
                ItemValue::Text(s) | ItemValue::Locator(s) => s.trim().to_string(),
                _ => continue,
            };
            if v.is_empty() {
                continue;
            }
            match out.iter_mut().find(|(k, _)| *k == item.key()) {
                // (the same value twice, as TRACKTOTAL and TOTALTRACKS, once)
                Some((_, old)) if old.split("; ").any(|o| o == v) => {}
                Some((_, old)) => {
                    old.push_str("; ");
                    old.push_str(&v);
                }
                None => out.push((item.key(), v)),
            }
        }
    }
    let rank = |k: &Key| COMMON.iter().position(|c| c == k).unwrap_or(COMMON.len());
    out.sort_by_key(|(k, _)| rank(k));
    Some(out)
}

/// Set `key` to `value` in each file (an empty value removes it). The
/// files whose tags couldn't be written, with why.
pub fn write(paths: &[std::path::PathBuf], key: Key, value: &str) -> Vec<(std::path::PathBuf, String)> {
    paths
        .iter()
        .filter_map(|p| write_one(p, key, value).err().map(|e| (p.clone(), e)))
        .collect()
}

fn edit<T>(tag: T, key: Key, value: &str) -> Result<T, String>
where
    T: SplitTag,
    T::Remainder: MergeTag<Merged = T>,
{
    let (rest, mut generic): (T::Remainder, Tag) = tag.split_tag();
    generic.remove_key(key);
    // (several values, written as they were shown: "a; b")
    for v in value.split("; ").map(str::trim).filter(|v| !v.is_empty()) {
        if !generic.push(lofty::tag::TagItem::new(key, ItemValue::Text(v.to_string()))) {
            return Err(t("This kind of file can't hold that field.").to_string());
        }
    }
    Ok(rest.merge_tag(generic))
}

fn write_one(path: &Path, key: Key, value: &str) -> Result<(), String> {
    let kind = file_type(path).ok_or_else(|| t("This file's tags can't be read.").to_string())?;
    let mut f: File = OpenOptions::new().read(true).write(true).open(path).map_err(|e| e.to_string())?;
    let opts = ParseOptions::new();
    fn err(e: impl std::fmt::Display) -> String {
        e.to_string()
    }
    macro_rules! with {
        ($ty:ty, $take:ident, $set:ident) => {{
            let mut file = <$ty>::read_from(&mut f, opts).map_err(err)?;
            let tag = file.$take().unwrap_or_default();
            file.$set(edit(tag, key, value)?);
            use std::io::Seek;
            f.rewind().map_err(|e| e.to_string())?;
            file.save_to(&mut f, WriteOptions::default()).map_err(err)?;
        }};
    }
    macro_rules! with_always {
        ($ty:ty, $take:ident, $set:ident) => {{
            let mut file = <$ty>::read_from(&mut f, opts).map_err(err)?;
            let tag = file.$take();
            file.$set(edit(tag, key, value)?);
            use std::io::Seek;
            f.rewind().map_err(|e| e.to_string())?;
            file.save_to(&mut f, WriteOptions::default()).map_err(err)?;
        }};
    }
    match kind {
        FileType::Mpeg => with!(lofty::mpeg::MpegFile, remove_id3v2, set_id3v2),
        FileType::Flac => with!(lofty::flac::FlacFile, remove_vorbis_comments, set_vorbis_comments),
        FileType::Opus => with_always!(lofty::ogg::OpusFile, remove_vorbis_comments, set_vorbis_comments),
        FileType::Vorbis => with_always!(lofty::ogg::VorbisFile, remove_vorbis_comments, set_vorbis_comments),
        FileType::Speex => with_always!(lofty::ogg::SpeexFile, remove_vorbis_comments, set_vorbis_comments),
        FileType::Mp4 => with!(lofty::mp4::Mp4File, remove_ilst, set_ilst),
        FileType::Ape => with!(lofty::ape::ApeFile, remove_ape, set_ape),
        FileType::WavPack => with!(lofty::wavpack::WavPackFile, remove_ape, set_ape),
        FileType::Mpc => with!(lofty::musepack::MpcFile, remove_ape, set_ape),
        _ => return Err(t("This kind of file's tags can't be changed here.").to_string()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(label(ItemKey::TrackTitle), "Title");
        assert_eq!(label(ItemKey::MusicBrainzTrackId), "MusicBrainz Track ID");
        assert_eq!(label(ItemKey::AcoustId), "AcoustID");
    }

    /// (needs FFmpeg: an MP3 and an Opus file, a field changed, the rest kept)
    #[test]
    fn writes_and_keeps_the_rest() {
        use std::process::Command;
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let d = std::env::temp_dir().join(format!("ff-musictags-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        let ff = |args: &[&str]| Command::new("ffmpeg").args(["-v", "error", "-y"]).args(args).current_dir(&d).status().unwrap().success();
        assert!(ff(&["-f", "lavfi", "-i", "color=red:s=64x48", "-frames:v", "1", "c.jpg"]));
        for ext in ["mp3", "opus", "flac", "m4a"] {
            let p = d.join(format!("a.{ext}"));
            let plain = format!("plain.{ext}");
            assert!(ff(&["-f", "lavfi", "-i", "sine=d=2:sample_rate=48000", "-metadata", "title=Old", "-metadata", "artist=Someone", "-metadata", "album=Record", &plain]), "{ext}");
            // (a cover too, where FFmpeg puts one)
            let covered = ext != "opus" && ff(&["-i", &plain, "-i", "c.jpg", "-map", "0", "-map", "1", "-c", "copy", "-disposition:v", "attached_pic", &format!("a.{ext}")]);
            if !covered {
                std::fs::copy(d.join(&plain), &p).unwrap();
            }
            assert!(editable(&p), "{ext}");
            assert!(write(std::slice::from_ref(&p), ItemKey::TrackTitle, "New ✓").is_empty(), "{ext}");
            assert!(write(std::slice::from_ref(&p), ItemKey::Genre, "Ambient").is_empty(), "{ext}");
            assert!(write(std::slice::from_ref(&p), ItemKey::AlbumTitle, "").is_empty(), "{ext}");
            let tags = read(&p).unwrap();
            let get = |k: Key| tags.iter().find(|(x, _)| *x == k).map(|(_, v)| v.clone());
            assert_eq!(get(ItemKey::TrackTitle).as_deref(), Some("New ✓"), "{ext}");
            assert_eq!(get(ItemKey::TrackArtist).as_deref(), Some("Someone"), "{ext}");
            assert_eq!(get(ItemKey::Genre).as_deref(), Some("Ambient"), "{ext}");
            assert_eq!(get(ItemKey::AlbumTitle), None, "{ext}");
            // (its cover kept)
            if covered {
                let v = Command::new("ffprobe").args(["-v", "error", "-select_streams", "v", "-show_entries", "stream=width", "-of", "csv=p=0"]).arg(&p).output().unwrap();
                assert_eq!(String::from_utf8_lossy(&v.stdout).trim(), "64", "{ext}");
            }
            // (and it still plays)
            let ok = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&p).args(["-f", "null", "-"]).status().unwrap().success();
            assert!(ok, "{ext}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
