// SPDX-License-Identifier: GPL-3.0-or-later
//! Built-in tools (Tuck's addons, which Flamingo Files has no switches for).
//! Each is listed once in [`ALL`] and is offered when the program it runs
//! is installed. To add one: a new entry here, then check [`enabled`]
//! wherever the tool shows up in the UI.

use crate::n_;
use crate::settings::AppSettings;

pub struct Addon {
    /// Stable key in settings.json.
    pub id: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    /// Programs it runs; any one of each group is enough (e.g. `magick` or
    /// ImageMagick 6's `convert`).
    pub needs: &'static [&'static [&'static str]],
    /// What to install when a program is missing.
    pub install_hint: &'static str,
    pub default_on: bool,
}

pub const IMAGE_CONVERTER: &str = "image-converter";
pub const VIDEO_COMPRESSOR: &str = "video-compressor";
pub const MODEL_VIEWER: &str = "model-viewer";
pub const AUDIO_CONVERTER: &str = "audio-converter";

pub const ALL: &[Addon] = &[
    Addon {
        id: IMAGE_CONVERTER,
        name: n_!("Image Converter"),
        summary: n_!("Convert and compress images, or every image in a folder, to WebP, AVIF, JPEG XL, HEIC, JPEG, PNG, TIFF, GIF, BMP or an icon. Right-click → Convert Images…"),
        // (ImageMagick reads more formats; FFmpeg, there for video and audio, does too)
        needs: &[&["magick", "convert", "ffmpeg"]],
        install_hint: n_!("Install ImageMagick (the “imagemagick” package) or FFmpeg (“ffmpeg”)."),
        default_on: false,
    },
    Addon {
        id: VIDEO_COMPRESSOR,
        name: n_!("Video Converter"),
        summary: n_!("Convert videos to MP4, MKV, WebM, MOV, AVI, MPEG-TS, Ogg, GIF, animated WebP or animated PNG, editing codecs included, and shrink them with simple presets. Right-click → Convert Video…"),
        needs: &[&["ffmpeg"]],
        install_hint: n_!("Install FFmpeg (the “ffmpeg” package)."),
        default_on: false,
    },
    Addon {
        id: AUDIO_CONVERTER,
        name: n_!("Audio Converter"),
        summary: n_!("Convert music to MP3, M4A (AAC or Apple Lossless), FLAC, Opus, Ogg Vorbis, WAV, AIFF, WavPack, WMA or AC-3, keeping tags and cover art. Right-click → Convert Audio…"),
        needs: &[&["ffmpeg"]],
        install_hint: n_!("Install FFmpeg (the “ffmpeg” package)."),
        default_on: false,
    },
    Addon {
        id: MODEL_VIEWER,
        name: n_!("3D Model Viewer"),
        summary: n_!("Thumbnails and Quick Look for GLB, glTF, OBJ, STL, FBX and Blender models. Drag to turn the model."),
        needs: &[],
        install_hint: "",
        default_on: false,
    },
];

pub fn find(id: &str) -> Option<&'static Addon> {
    ALL.iter().find(|a| a.id == id)
}

/// Is the tool `id` there? Flamingo Files builds every one in (no switch,
/// unlike Tuck's addons): each is offered when the program it runs is
/// installed. (`settings`: kept for the callers; its switches are not read.)
pub fn enabled(_settings: &AppSettings, id: &str) -> bool {
    find(id).is_some_and(|a| programs(a).is_some())
}

/// The first program of each group that's installed; None if one group has
/// none (the addon can't run).
pub fn programs(addon: &Addon) -> Option<Vec<&'static str>> {
    addon.needs.iter().map(|group| group.iter().copied().find(|p| crate::terminal::on_path(p))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_overrides() {
        let mut s = AppSettings::default();
        // Built in: on without a switch (the 3D viewer needs no program),
        // and a switch saved by Tuck changes nothing.
        assert!(enabled(&s, MODEL_VIEWER));
        s.addons.insert(MODEL_VIEWER.into(), false);
        assert!(enabled(&s, MODEL_VIEWER));
        assert!(!enabled(&s, "no-such-addon"));
        // Ids are unique (they're settings keys).
        for (i, a) in ALL.iter().enumerate() {
            assert!(ALL[i + 1..].iter().all(|b| b.id != a.id));
        }
        assert_eq!(programs(find(MODEL_VIEWER).unwrap()), Some(vec![]));
    }
}
