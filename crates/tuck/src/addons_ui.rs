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
use tuck_core::media::{self, AudioFormat, AudioOptions, ImageFormat, ImageOptions, VideoFormat, VideoOptions, VideoQuality};

use crate::theme_ui;
use crate::window::Window;

pub fn enabled(id: &str) -> bool {
    addons::enabled(&theme_ui::settings(), id)
}

/// Menu entries the selection gets from addons: (label, action). Folders
/// offer Convert Images for every image inside.
pub fn menu_items(paths: &[PathBuf], has_dir: bool) -> Vec<(&'static str, &'static str)> {
    let mut out = Vec::new();
    if enabled(addons::IMAGE_CONVERTER) && (has_dir || paths.iter().any(|p| media::is_image(p))) {
        out.push(("Convert Ima_ges…", "win.convert-images"));
    }
    // Videos only when picked: folders of them are rare, and the menu is long.
    if enabled(addons::VIDEO_COMPRESSOR) && paths.iter().any(|p| media::is_video(p)) {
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

const SIDES: &[(&str, Option<u32>)] = &[("Original size", None), ("At most 3840 px", Some(3840)), ("At most 1920 px", Some(1920)), ("At most 1280 px", Some(1280))];

fn convert_images(w: &Window) {
    let Some(paths) = w.selected_paths() else { return };
    let Some(prog) = program(w, addons::IMAGE_CONVERTER) else { return };
    let formats: Vec<&str> = ImageFormat::ALL.iter().map(|f| f.label()).collect();
    let fmt = combo("Format", &formats, 0);
    let quality = adw::SpinRow::with_range(10.0, 100.0, 5.0);
    quality.set_title("Quality");
    quality.set_subtitle("Lower makes smaller files");
    quality.set_value(70.0);
    let size = combo("Size", &SIDES.iter().map(|s| s.0).collect::<Vec<_>>(), 0);
    {
        let q = quality.clone();
        fmt.connect_selected_notify(move |f| q.set_visible(ImageFormat::ALL[f.selected() as usize].lossy()));
    }
    let what = if paths.iter().any(|p| p.is_dir()) { "Every image in the selected folders is included. " } else { "" };
    let d = adw::AlertDialog::new(Some("Convert Images"), Some(&format!("{what}New files are saved next to the originals, which stay as they are.")));
    d.set_extra_child(Some(&boxed(&[fmt.upcast_ref(), quality.upcast_ref(), size.upcast_ref()])));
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
        let weak = w.downgrade();
        w.jobs().run(
            &w.parent_widget(),
            &format!("Converting to {}", o.format.label()),
            move |obs, cancel| {
                let files = media::collect(&paths, media::is_image);
                media::convert_images(prog, &files, &o, obs, cancel)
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
    let what = if paths.iter().any(|p| p.is_dir()) { "Every audio file in the selected folders is included. " } else { "" };
    let d = adw::AlertDialog::new(Some("Convert Audio"), Some(&format!("{what}New files are saved next to the originals, which stay as they are. Tags and cover art are kept.")));
    d.set_extra_child(Some(&boxed(&[fmt.upcast_ref(), rate.upcast_ref()])));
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
        let weak = w.downgrade();
        w.jobs().run(
            &w.parent_widget(),
            &format!("Converting to {}", o.format.label()),
            move |obs, cancel| {
                let files = media::collect(&paths, media::is_audio);
                media::convert_audio(&files, &o, obs, cancel)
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
    let fmt = combo("Format", &VideoFormat::ALL.iter().map(|f| f.label()).collect::<Vec<_>>(), 0);
    let quality = combo("Quality", &VideoQuality::ALL.iter().map(|q| q.label()).collect::<Vec<_>>(), 1);
    quality.set_subtitle("Smaller files lose detail");
    let size = combo("Size", &HEIGHTS.iter().map(|s| s.0).collect::<Vec<_>>(), 0);
    {
        // (a GIF has no quality steps; its size is 480p unless one is chosen)
        let q = quality.clone();
        fmt.connect_selected_notify(move |f| q.set_visible(VideoFormat::ALL[f.selected() as usize] != VideoFormat::Gif));
    }
    let d = adw::AlertDialog::new(
        Some("Convert Video"),
        Some("New files are saved next to the originals, which stay as they are. Long videos take a while; you can keep working."),
    );
    d.set_extra_child(Some(&boxed(&[fmt.upcast_ref(), quality.upcast_ref(), size.upcast_ref()])));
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
        let o = VideoOptions {
            format: VideoFormat::ALL[fmt.selected() as usize],
            quality: VideoQuality::ALL[quality.selected() as usize],
            max_height: HEIGHTS[size.selected() as usize].1,
        };
        let weak = w.downgrade();
        w.jobs().run(
            &w.parent_widget(),
            &format!("Converting to {}", o.format.label()),
            move |obs, cancel| {
                let files: Vec<PathBuf> = paths.into_iter().filter(|p| media::is_video(p)).collect();
                media::convert_videos(&files, &o, obs, cancel)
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
        w.toast(&format!("{verb} {what}{change}"));
        w.select_results(&out.made);
    } else if out.cancelled {
        w.toast("Cancelled. Unfinished files were removed.");
    } else if out.errors.is_empty() {
        w.toast(&format!("No {noun}s found in the selection."));
    }
    crate::dialogs::show_errors(&w.parent_widget(), &format!("Some {noun}s couldn't be {}", verb.to_lowercase()), &out.errors);
}
