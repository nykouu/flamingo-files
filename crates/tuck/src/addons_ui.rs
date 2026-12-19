// SPDX-License-Identifier: GPL-3.0-or-later
//! The built-in tools (`tuck_core::addons`, once Tuck's addons): the Image
//! Converter, Video Converter and Audio Converter dialogs and jobs. The 3D
//! viewer lives in Quick Look and thumbnails. Each is there whenever the
//! program it runs is installed; there is no switch for them.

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
        out.push(("Convert Ima_ges…", "win.convert-images"));
    }
    if enabled(addons::VIDEO_COMPRESSOR) && (has_dir || paths.iter().any(|p| media::is_video(p))) {
        out.push(("Convert _Video…", "win.convert-video"));
    }
    if enabled(addons::AUDIO_CONVERTER) && (has_dir || paths.iter().any(|p| media::is_audio(p))) {
        out.push(("Convert _Audio…", "win.convert-audio"));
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
            w.toast(&format!("{} needs a program that isn't installed. {}", a.name, a.install_hint));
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
    let r = adw::SwitchRow::builder().title("Replace Originals").subtitle("The originals go to the Trash").build();
    r.set_active(last(&format!("{kind}.replace")).as_deref() == Some("on"));
    r
}

/// The dialog's text: `what` (folders), then where the new files go, then `more`.
fn body(what: &str, replace: bool, more: &str) -> String {
    let middle = if replace {
        "Each new file takes its original’s place, and the original goes to the Trash."
    } else {
        "New files are saved next to the originals, which stay as they are."
    };
    [what, middle, more].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ")
}

/// The text follows Replace Originals.
fn follow(d: &adw::AlertDialog, r: &adw::SwitchRow, what: &'static str, more: &'static str) {
    let d = d.downgrade();
    r.connect_active_notify(move |r| {
        if let Some(d) = d.upgrade() {
            d.set_body(&body(what, r.is_active(), more));
        }
    });
}

fn on_off(r: &adw::SwitchRow) -> String {
    if r.is_active() { "on" } else { "off" }.into()
}

const SIDES: &[(&str, Option<u32>)] = &[("Original size", None), ("At most 3840 px", Some(3840)), ("At most 1920 px", Some(1920)), ("At most 1280 px", Some(1280))];

fn convert_images(w: &Window) {
    let Some(paths) = w.selected_paths() else { return };
    let Some(prog) = program(w, addons::IMAGE_CONVERTER) else { return };
    let formats: Vec<&str> = ImageFormat::ALL.iter().map(|f| f.label()).collect();
    let fmt = combo("Format", &formats, 0);
    let quality = adw::SpinRow::with_range(10.0, 100.0, 5.0);
    quality.set_title("Quality");
    quality.set_subtitle("Lower makes smaller files");
    quality.set_value(last("image.quality").and_then(|q| q.parse().ok()).unwrap_or(70.0));
    let size = combo("Size", &SIDES.iter().map(|s| s.0).collect::<Vec<_>>(), 0);
    let replace = replace_row("image");
    {
        let q = quality.clone();
        fmt.connect_selected_notify(move |f| q.set_visible(ImageFormat::ALL[f.selected() as usize].lossy()));
    }
    recall(&fmt, "image.format");
    recall(&size, "image.size");
    let what = if paths.iter().any(|p| p.is_dir()) { "Every image in the selected folders is included." } else { "" };
    let d = adw::AlertDialog::new(Some("Convert Images"), Some(&body(what, replace.is_active(), "")));
    follow(&d, &replace, what, "");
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
            format: ImageFormat::ALL[fmt.selected() as usize],
            quality: quality.value() as u8,
            max_side: SIDES[size.selected() as usize].1,
        };
        let swap = replace.is_active();
        remember(&[("image.format", label_of(&fmt)), ("image.quality", (quality.value() as u32).to_string()),
                   ("image.size", label_of(&size)), ("image.replace", on_off(&replace))]);
        let weak = w.downgrade();
        w.jobs().run(
            &w.parent_widget(),
            &format!("Converting to {}", o.format.label()),
            move |obs, cancel| {
                let files = media::collect(&paths, media::is_image);
                let mut out = media::convert_images(prog, &files, &o, obs, cancel);
                if swap && !out.cancelled {
                    media::replace_originals(&mut out, &Trash::for_user());
                }
                out
            },
            move |out| finished(&weak, out, "image", "Converted"),
        );
    });
}

const BITRATES: &[u32] = &[128, 192, 256, 320];

fn convert_audio(w: &Window) {
    let Some(paths) = w.selected_paths() else { return };
    if program(w, addons::AUDIO_CONVERTER).is_none() {
        return;
    }
    let fmt = combo("Format", &AudioFormat::ALL.iter().map(|f| f.label()).collect::<Vec<_>>(), 0);
    let labels: Vec<String> = BITRATES.iter().map(|b| format!("{b} kbit/s")).collect();
    let rate = combo("Quality", &labels.iter().map(String::as_str).collect::<Vec<_>>(), 2);
    rate.set_subtitle("Higher sounds better and makes bigger files");
    {
        let r = rate.clone();
        fmt.connect_selected_notify(move |f| r.set_visible(AudioFormat::ALL[f.selected() as usize].lossy()));
    }
    let replace = replace_row("audio");
    recall(&fmt, "audio.format");
    recall(&rate, "audio.quality");
    let what = if paths.iter().any(|p| p.is_dir()) { "Every audio file in the selected folders is included." } else { "" };
    const MORE: &str = "Tags and cover art are kept.";
    let d = adw::AlertDialog::new(Some("Convert Audio"), Some(&body(what, replace.is_active(), MORE)));
    follow(&d, &replace, what, MORE);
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
        let o = AudioOptions { format: AudioFormat::ALL[fmt.selected() as usize], bitrate: BITRATES[rate.selected() as usize] };
        let swap = replace.is_active();
        remember(&[("audio.format", label_of(&fmt)), ("audio.quality", label_of(&rate)), ("audio.replace", on_off(&replace))]);
        let weak = w.downgrade();
        w.jobs().run(
            &w.parent_widget(),
            &format!("Converting to {}", o.format.label()),
            move |obs, cancel| {
                let files = media::collect(&paths, media::is_audio);
                let mut out = media::convert_audio(&files, &o, obs, cancel);
                if swap && !out.cancelled {
                    media::replace_originals(&mut out, &Trash::for_user());
                }
                out
            },
            move |out| finished(&weak, out, "audio file", "Converted"),
        );
    });
}

const HEIGHTS: &[(&str, Option<u32>)] = &[("Original size", None), ("1080p", Some(1080)), ("720p", Some(720)), ("480p", Some(480))];

fn convert_video(w: &Window) {
    let Some(paths) = w.selected_paths() else { return };
    if program(w, addons::VIDEO_COMPRESSOR).is_none() {
        return;
    }
    let container = combo("Container", &Container::ALL.iter().map(|c| c.label()).collect::<Vec<_>>(), 0);
    let video = combo("Video", &[], 0);
    let audio = combo("Audio", &[], 0);
    let quality = combo("Quality", &VideoQuality::ALL.iter().map(|q| q.label()).collect::<Vec<_>>(), 1);
    quality.set_subtitle("Smaller files lose detail");
    let size = combo("Size", &HEIGHTS.iter().map(|s| s.0).collect::<Vec<_>>(), 0);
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
            quality.set_visible(c != Container::Gif);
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
    let what = if paths.iter().any(|p| p.is_dir()) { "Every video in the selected folders is included." } else { "" };
    const MORE: &str = "Long videos take a while; you can keep working.";
    let d = adw::AlertDialog::new(Some("Convert Video"), Some(&body(what, replace.is_active(), MORE)));
    follow(&d, &replace, what, MORE);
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
            &format!("Converting to {}", o.label()),
            move |obs, cancel| {
                let files = media::collect(&paths, media::is_video);
                let mut out = media::convert_videos(&files, &o, obs, cancel);
                if swap && !out.cancelled {
                    media::replace_originals(&mut out, &Trash::for_user());
                }
                out
            },
            move |out| finished(&weak, out, "video", "Converted"),
        );
    });
}

fn finished(weak: &std::rc::Weak<crate::window::Inner>, out: media::Outcome, noun: &str, verb: &str) {
    let Some(w) = Window::from_weak(weak) else { return };
    let n = out.made.len();
    if n > 0 {
        let what = if n == 1 { format!("1 {noun}") } else { format!("{n} {noun}s") };
        let change = if out.after < out.before {
            let pct = 100 - out.after * 100 / out.before.max(1);
            format!(" · {} smaller ({pct}%)", format::size(out.before - out.after))
        } else {
            format!(" · {} larger", format::size(out.after - out.before))
        };
        let gone = if out.replaced > 0 { " · originals in the Trash" } else { "" };
        w.toast(&format!("{verb} {what}{change}{gone}"));
        w.select_results(&out.made);
    } else if out.cancelled {
        w.toast("Cancelled. Unfinished files were removed.");
    } else if out.errors.is_empty() {
        w.toast(&format!("No {noun}s found in the selection."));
    }
    crate::dialogs::show_errors(&w.parent_widget(), &format!("Some {noun}s couldn't be {}", verb.to_lowercase()), &out.errors);
}
