// SPDX-License-Identifier: GPL-3.0-or-later
//! The built-in tools (`tuck_core::addons`, once Tuck's addons): the Image
//! Converter, Video Converter and Audio Converter dialogs and jobs. The 3D
//! viewer lives in Quick Look and thumbnails. Each is there whenever the
//! program it runs is installed; there is no switch for them.

use tuck_core::i18n::{t, tn};
use tuck_core::tr;
use std::path::PathBuf;

use adw::prelude::*;
use gtk::{gio, glib};
use tuck_core::addons;
use tuck_core::format;
use tuck_core::trash::Trash;
use tuck_core::media::{self, AudioCodec, AudioFormat, AudioOptions, Container, ImageFormat, ImageOptions, VideoCodec, VideoOptions, VideoQuality};

use crate::theme_ui;
use crate::window::Window;

pub fn enabled(id: &str) -> bool {
    addons::enabled(&theme_ui::settings(), id)
}

/// Menu entries the selection gets from addons: (label, action). Folders
/// offer each converter for every file of its kind inside.
pub fn menu_items(paths: &[PathBuf], has_dir: bool) -> Vec<(&'static str, &'static str)> {
    let mut out = Vec::new();
    if enabled(addons::IMAGE_CONVERTER) && (has_dir || paths.iter().any(|p| media::is_image(p))) {
        out.push((t("Convert Ima_ges…"), "win.convert-images"));
    }
    if enabled(addons::VIDEO_COMPRESSOR) && (has_dir || paths.iter().any(|p| media::is_video(p))) {
        out.push((t("Convert _Video…"), "win.convert-video"));
    }
    if enabled(addons::AUDIO_CONVERTER) && (has_dir || paths.iter().any(|p| media::is_audio(p))) {
        out.push((t("Convert _Audio…"), "win.convert-audio"));
    }
    out
}

pub fn setup_actions(w: &Window) {
    for (name, f) in [("convert-images", convert_images as fn(&Window)), ("convert-video", convert_video), ("convert-audio", convert_audio)] {
        let a = gio::SimpleAction::new(name, None);
        let weak = w.downgrade();
        a.connect_activate(move |_, _| {
            if let Some(w) = Window::from_weak(&weak) {
                f(&w);
            }
        });
        w.gtk_window().add_action(&a);
    }
}

/// The program an addon runs, or a toast saying what to install.
fn program(w: &Window, id: &str) -> Option<&'static str> {
    let a = addons::find(id)?;
    match addons::programs(a) {
        Some(p) => Some(p.first().copied().unwrap_or_default()),
        None => {
            w.toast(&tr!("{} needs a program that isn't installed. {}", t(a.name), t(a.install_hint)));
            None
        }
    }
}

fn combo(title: &str, items: &[&str], selected: u32) -> adw::ComboRow {
    adw::ComboRow::builder().title(title).model(&gtk::StringList::new(items)).selected(selected).build()
}

fn boxed(rows: &[&gtk::Widget]) -> gtk::ListBox {
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    for r in rows {
        list.append(*r);
    }
    list
}

// ---- the dialogs' last choices (AppSettings.convert) and Replace Originals

fn last(key: &str) -> Option<String> {
    theme_ui::settings().convert.get(key).cloned()
}

fn label_of(row: &adw::ComboRow) -> String {
    row.selected_item().and_downcast::<gtk::StringObject>().map(|s| s.string().to_string()).unwrap_or_default()
}

/// Select what was chosen last time, if the row still offers it.
fn recall(row: &adw::ComboRow, key: &str) {
    let Some(want) = last(key) else { return };
    let Some(model) = row.model() else { return };
    for i in 0..model.n_items() {
        if model.item(i).and_downcast::<gtk::StringObject>().is_some_and(|s| s.string() == want) {
            row.set_selected(i);
            return;
        }
    }
}

fn remember(pairs: &[(&str, String)]) {
    let pairs: Vec<(String, String)> = pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    theme_ui::update_quiet(move |s| s.convert.extend(pairs));
}

fn replace_row(kind: &str) -> adw::SwitchRow {
    let r = adw::SwitchRow::builder().title(t("Replace Originals")).build();
    r.set_active(last(&format!("{kind}.replace")).as_deref() == Some("on"));
    r
}

fn on_off(r: &adw::SwitchRow) -> String {
    if r.is_active() { "on" } else { "off" }.into()
}

const SIDES: &[(&str, Option<u32>)] = &[("Original size", None), ("At most 3840 px", Some(3840)), ("At most 1920 px", Some(1920)), ("At most 1280 px", Some(1280))];

fn convert_images(w: &Window) {
    let Some(paths) = w.selected_paths() else { return };
    let Some(prog) = program(w, addons::IMAGE_CONVERTER) else { return };
    // (FFmpeg alone writes no HEIC or ICO)
    let offered: Vec<ImageFormat> = ImageFormat::ALL.into_iter().filter(|f| prog != "ffmpeg" || f.ffmpeg()).collect();
    let formats: Vec<&str> = offered.iter().map(|f| f.label()).collect();
    let fmt = combo(t("Format"), &formats, 0);
    // (the video's steps: High quality, Balanced, Smallest file, Same as Original)
    let quality = combo(t("Quality"), &VideoQuality::ALL.iter().map(|q| q.label()).collect::<Vec<_>>(), 1);
    let size = combo(t("Size"), &SIDES.iter().map(|s| s.0).collect::<Vec<_>>(), 0);
    let replace = replace_row("image");
    {
        let q = quality.clone();
        let offered = offered.clone();
        fmt.connect_selected_notify(move |f| q.set_visible(offered[f.selected() as usize].lossy()));
    }
    recall(&fmt, "image.format");
    quality.set_visible(offered[fmt.selected() as usize].lossy());
    recall(&quality, "image.quality");
    recall(&size, "image.size");
    let d = adw::AlertDialog::new(Some("Convert Images"), None);
    d.set_extra_child(Some(&boxed(&[fmt.upcast_ref(), quality.upcast_ref(), size.upcast_ref(), replace.upcast_ref()])));
    d.add_responses(&[("cancel", "_Cancel"), ("ok", "_Convert")]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    let weak = w.downgrade();
    glib::MainContext::default().spawn_local(async move {
        let Some(w) = Window::from_weak(&weak) else { return };
        if d.choose_future(Some(&w.parent_widget())).await != "ok" {
            return;
        }
        let o = ImageOptions {
            format: offered[fmt.selected() as usize],
            quality: VideoQuality::ALL[quality.selected() as usize].image_quality(),
            max_side: SIDES[size.selected() as usize].1,
        };
        let swap = replace.is_active();
        remember(&[("image.format", label_of(&fmt)), ("image.quality", label_of(&quality)),
                   ("image.size", label_of(&size)), ("image.replace", on_off(&replace))]);
        let weak = w.downgrade();
        w.jobs().run(
            &w.parent_widget(),
            &tr!("Converting to {}", o.format.label()),
            move |obs, cancel| {
                let files = media::collect(&paths, media::is_image);
                let mut out = media::convert_images(prog, &files, &o, obs, cancel);
                if swap && !out.cancelled {
                    media::replace_originals(&mut out, &Trash::for_user());
                }
                out
            },
            move |out| finished(&weak, out, Noun::Image),
        );
    });
}

const BITRATES: &[u32] = &[128, 192, 256, 320];

fn convert_audio(w: &Window) {
    let Some(paths) = w.selected_paths() else { return };
    if program(w, addons::AUDIO_CONVERTER).is_none() {
        return;
    }
    let fmt = combo(t("Format"), &AudioFormat::ALL.iter().map(|f| f.label()).collect::<Vec<_>>(), 0);
    let mut labels: Vec<String> = BITRATES.iter().map(|b| tr!("{} kbit/s", b)).collect();
    labels.push(VideoQuality::Same.label().into());
    let rate = combo(t("Quality"), &labels.iter().map(String::as_str).collect::<Vec<_>>(), 2);
    {
        let r = rate.clone();
        fmt.connect_selected_notify(move |f| r.set_visible(AudioFormat::ALL[f.selected() as usize].lossy()));
    }
    let replace = replace_row("audio");
    recall(&fmt, "audio.format");
    recall(&rate, "audio.quality");
    let d = adw::AlertDialog::new(Some("Convert Audio"), None);
    d.set_extra_child(Some(&boxed(&[fmt.upcast_ref(), rate.upcast_ref(), replace.upcast_ref()])));
    d.add_responses(&[("cancel", "_Cancel"), ("ok", "_Convert")]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    let weak = w.downgrade();
    glib::MainContext::default().spawn_local(async move {
        let Some(w) = Window::from_weak(&weak) else { return };
        if d.choose_future(Some(&w.parent_widget())).await != "ok" {
            return;
        }
        let o = AudioOptions { format: AudioFormat::ALL[fmt.selected() as usize], bitrate: BITRATES.get(rate.selected() as usize).copied().unwrap_or(0) };
        let swap = replace.is_active();
        remember(&[("audio.format", label_of(&fmt)), ("audio.quality", label_of(&rate)), ("audio.replace", on_off(&replace))]);
        let weak = w.downgrade();
        w.jobs().run(
            &w.parent_widget(),
            &tr!("Converting to {}", o.format.label()),
            move |obs, cancel| {
                let files = media::collect(&paths, media::is_audio);
                let mut out = media::convert_audio(&files, &o, obs, cancel);
                if swap && !out.cancelled {
                    media::replace_originals(&mut out, &Trash::for_user());
                }
                out
            },
            move |out| finished(&weak, out, Noun::Audio),
        );
    });
}

const HEIGHTS: &[(&str, Option<u32>)] = &[("Original size", None), ("1080p", Some(1080)), ("720p", Some(720)), ("480p", Some(480))];

fn convert_video(w: &Window) {
    let Some(paths) = w.selected_paths() else { return };
    if program(w, addons::VIDEO_COMPRESSOR).is_none() {
        return;
    }
    let container = combo(t("Container"), &Container::ALL.iter().map(|c| c.label()).collect::<Vec<_>>(), 0);
    let video = combo(t("Video"), &[], 0);
    let audio = combo(t("Audio"), &[], 0);
    let quality = combo(t("Quality"), &VideoQuality::ALL.iter().map(|q| q.label()).collect::<Vec<_>>(), 1);
    let size = combo(t("Resolution"), &HEIGHTS.iter().map(|s| s.0).collect::<Vec<_>>(), 0);
    // (each container's own codecs; a codec chosen before stays when the new
    // one has it. A GIF has no codecs or quality steps, and is 480p unless a
    // size is chosen)
    let fill = {
        let (video, audio, quality) = (video.clone(), audio.clone(), quality.clone());
        move |c: Container| {
            let keep = |row: &adw::ComboRow, labels: &[&str]| {
                let was = row.selected_item().and_downcast::<gtk::StringObject>().map(|s| s.string().to_string());
                row.set_model(Some(&gtk::StringList::new(labels)));
                row.set_selected(was.and_then(|w| labels.iter().position(|l| *l == w)).unwrap_or(0) as u32);
                row.set_visible(!labels.is_empty());
            };
            keep(&video, &c.video().iter().map(|v| v.label()).collect::<Vec<_>>());
            keep(&audio, &c.audio().iter().map(|a| a.label()).collect::<Vec<_>>());
            // (a WebP animation has a quality, a GIF's and a PNG's none)
            quality.set_visible(!matches!(c, Container::Gif | Container::Apng));
        }
    };
    recall(&container, "video.container");
    fill(Container::ALL[container.selected() as usize]);
    recall(&video, "video.video");
    recall(&audio, "video.audio");
    recall(&quality, "video.quality");
    recall(&size, "video.size");
    container.connect_selected_notify(move |c| fill(Container::ALL[c.selected() as usize]));
    let replace = replace_row("video");
    let d = adw::AlertDialog::new(Some("Convert Video"), None);
    d.set_extra_child(Some(&boxed(&[container.upcast_ref(), video.upcast_ref(), audio.upcast_ref(), quality.upcast_ref(), size.upcast_ref(),
                                    replace.upcast_ref()])));
    d.add_responses(&[("cancel", "_Cancel"), ("ok", "_Convert")]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    let weak = w.downgrade();
    glib::MainContext::default().spawn_local(async move {
        let Some(w) = Window::from_weak(&weak) else { return };
        if d.choose_future(Some(&w.parent_widget())).await != "ok" {
            return;
        }
        let c = Container::ALL[container.selected() as usize];
        let o = VideoOptions {
            container: c,
            video: c.video().get(video.selected() as usize).copied().unwrap_or(VideoCodec::H264),
            audio: c.audio().get(audio.selected() as usize).copied().unwrap_or(AudioCodec::Aac),
            quality: VideoQuality::ALL[quality.selected() as usize],
            max_height: HEIGHTS[size.selected() as usize].1,
            hardware: theme_ui::settings().hardware_acceleration,
        };
        let swap = replace.is_active();
        // (the codecs as chosen for this container: another's keep theirs
        // when it offers the same)
        remember(&[("video.container", label_of(&container)), ("video.video", label_of(&video)), ("video.audio", label_of(&audio)),
                   ("video.quality", label_of(&quality)), ("video.size", label_of(&size)), ("video.replace", on_off(&replace))]);
        let weak = w.downgrade();
        w.jobs().run(
            &w.parent_widget(),
            &tr!("Converting to {}", o.label()),
            move |obs, cancel| {
                let files = media::collect(&paths, media::is_video);
                let mut out = media::convert_videos(&files, &o, obs, cancel);
                if swap && !out.cancelled {
                    media::replace_originals(&mut out, &Trash::for_user());
                }
                out
            },
            move |out| finished(&weak, out, Noun::Video),
        );
    });
}

/// What a conversion made, for its messages (each sentence whole, so every
/// language can word it)
#[derive(Clone, Copy)]
enum Noun {
    Image,
    Video,
    Audio,
}

impl Noun {
    fn converted(self, n: usize) -> String {
        let n = n as u64;
        match self {
            Noun::Image => tn("Converted 1 image", "Converted {} images", n),
            Noun::Video => tn("Converted 1 video", "Converted {} videos", n),
            Noun::Audio => tn("Converted 1 audio file", "Converted {} audio files", n),
        }
    }
    fn none_found(self) -> &'static str {
        match self {
            Noun::Image => t("No images found in the selection."),
            Noun::Video => t("No videos found in the selection."),
            Noun::Audio => t("No audio files found in the selection."),
        }
    }
    fn none_converted(self) -> &'static str {
        match self {
            Noun::Image => t("No images could be converted"),
            Noun::Video => t("No videos could be converted"),
            Noun::Audio => t("No audio files could be converted"),
        }
    }
    fn some_failed(self) -> &'static str {
        match self {
            Noun::Image => t("Some images couldn't be converted"),
            Noun::Video => t("Some videos couldn't be converted"),
            Noun::Audio => t("Some audio files couldn't be converted"),
        }
    }
}

fn finished(weak: &std::rc::Weak<crate::window::Inner>, out: media::Outcome, noun: Noun) {
    let Some(w) = Window::from_weak(weak) else { return };
    let n = out.made.len();
    if n > 0 {
        let change = if out.after < out.before {
            let pct = 100 - out.after * 100 / out.before.max(1);
            tr!(" · {} smaller ({}%)", format::size(out.before - out.after), pct)
        } else {
            tr!(" · {} larger", format::size(out.after - out.before))
        };
        let gone = if out.replaced > 0 { t(" · originals in the Trash") } else { "" };
        let text = format!("{}{}{}", noun.converted(n), change, gone);
        w.toast(&text);
        w.select_results(&out.made);
        // (and a notification, when the window was left for something else)
        let title = if out.errors.is_empty() { t("Conversion Finished") } else { t("Conversion Finished With Errors") };
        let back = weak.clone();
        let made = out.made.clone();
        crate::notify::finished(&w.gtk_window(), title, &text, move || {
            if let Some(w) = Window::from_weak(&back) {
                w.present();
                w.select_results(&made);
            }
        });
    } else if out.cancelled {
        w.toast(t("Cancelled. Unfinished files were removed."));
    } else if out.errors.is_empty() {
        w.toast(noun.none_found());
    } else {
        let back = weak.clone();
        crate::notify::finished(&w.gtk_window(), t("Conversion Failed"), noun.none_converted(), move || {
            if let Some(w) = Window::from_weak(&back) {
                w.present();
            }
        });
    }
    crate::dialogs::show_errors(&w.parent_widget(), noun.some_failed(), &out.errors);
}
