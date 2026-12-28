// SPDX-License-Identifier: GPL-3.0-or-later
//! What plays in the panels: the volume button the album view and the
//! video and sound previews share (a speaker whose vertical slider opens
//! while the pointer is on it), and the previews' own controls (play, the
//! time gone and left around a scrubbable bar, the volume), in place of
//! GtkMediaControls.

use tuck_core::i18n::t;
use gtk::prelude::*;
use gtk::glib;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

fn volume_icon(v: f64) -> &'static str {
    match v {
        v if v <= 0.0 => "audio-volume-muted-symbolic",
        v if v < 0.34 => "audio-volume-low-symbolic",
        v if v < 0.67 => "audio-volume-medium-symbolic",
        _ => "audio-volume-high-symbolic",
    }
}

/// The volume: a speaker that opens a vertical slider while the pointer
/// is over it (or the slider), closed a moment after it leaves both; a
/// click opens it too, and scrolling over the speaker turns it up or down.
/// `get` and `set` are the volume as the slider shows it, 0 to 1.
pub fn volume_button(get: impl Fn() -> f64 + 'static, set: impl Fn(f64) + 'static) -> gtk::Widget {
    let v0 = get();
    let button = gtk::MenuButton::builder()
        .icon_name(volume_icon(v0))
        .valign(gtk::Align::Center)
        .css_classes(["circular", "flat", "media-volume"])
        .build();
    let scale = gtk::Scale::with_range(gtk::Orientation::Vertical, 0.0, 1.0, 0.05);
    scale.set_inverted(true);
    scale.set_draw_value(false);
    scale.set_value(v0);
    scale.set_size_request(-1, 120);
    scale.add_css_class("media-volume-scale");
    let pct = gtk::Label::builder().label(format!("{:.0} %", v0 * 100.0)).css_classes(["caption", "numeric"]).build();
    let col = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
    col.append(&scale);
    col.append(&pct);
    let pop = gtk::Popover::builder().child(&col).position(gtk::PositionType::Top).autohide(false).build();
    pop.add_css_class("media-volume-pop");
    button.set_popover(Some(&pop));
    // (no tooltip: the slider opens where it would be)
    button.update_property(&[gtk::accessible::Property::Label(t("Volume"))]);
    {
        let button = button.clone();
        scale.connect_value_changed(move |s| {
            set(s.value());
            button.set_icon_name(volume_icon(s.value()));
            pct.set_label(&format!("{:.0} %", s.value() * 100.0));
        });
    }
    // (open while the pointer is over the speaker or the slider; closed
    // 300 ms after it has left both)
    let over = Rc::new(Cell::new(0u8));
    let close_later = {
        let over = over.clone();
        let pop = pop.clone();
        move || {
            let over = over.clone();
            let pop = pop.clone();
            glib::timeout_add_local_once(Duration::from_millis(300), move || {
                if over.get() == 0 {
                    pop.popdown();
                }
            });
        }
    };
    for (w, bit) in [(button.clone().upcast::<gtk::Widget>(), 1u8), (pop.clone().upcast::<gtk::Widget>(), 2u8)] {
        let m = gtk::EventControllerMotion::new();
        let (o, p) = (over.clone(), pop.clone());
        m.connect_enter(move |_, _, _| {
            o.set(o.get() | bit);
            p.popup();
        });
        let (o, close) = (over.clone(), close_later.clone());
        m.connect_leave(move |_| {
            o.set(o.get() & !bit);
            close();
        });
        w.add_controller(m);
    }
    let sc = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    {
        let scale = scale.clone();
        sc.connect_scroll(move |_, _, dy| {
            scale.set_value(scale.value() - dy * 0.05);
            glib::Propagation::Stop
        });
    }
    button.add_controller(sc);
    button.upcast()
}

/// "3:07", "1:02:03"
fn clock(us: i64) -> String {
    let t = (us.max(0) / 1_000_000) as u64;
    if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) }
}

/// A preview's controls: play and pause, the time gone, a bar to scrub,
/// the time left, and the volume (a muted stream, as a video preview
/// starts, at 0: turning it up unmutes it). `osd`: drawn over a video, as
/// a rounded dark bar.
pub fn controls(stream: &gtk::MediaStream, osd: bool) -> gtk::Widget {
    let bar = gtk::Box::builder().spacing(6).css_classes(["media-controls"]).build();
    if osd {
        bar.add_css_class("osd");
        bar.add_css_class("media-controls-osd");
    }
    let play = gtk::Button::builder()
        .icon_name("media-playback-start-symbolic")
        .valign(gtk::Align::Center)
        .css_classes(["circular", "flat", "media-play"])
        .build();
    play.update_property(&[gtk::accessible::Property::Label(t("Play"))]);
    let gone = gtk::Label::builder().label("0:00").css_classes(["caption", "numeric", "media-time"]).build();
    let left = gtk::Label::builder().label("0:00").css_classes(["caption", "numeric", "media-time"]).build();
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.001);
    scale.set_hexpand(true);
    scale.set_draw_value(false);
    scale.set_valign(gtk::Align::Center);
    scale.add_css_class("media-scrub");
    bar.append(&play);
    bar.append(&gone);
    bar.append(&scale);
    bar.append(&left);
    {
        let (get, set) = (stream.clone(), stream.clone());
        bar.append(&volume_button(
            move || if get.is_muted() { 0.0 } else { get.volume().sqrt() },
            move |v| {
                set.set_muted(v <= 0.0);
                if v > 0.0 {
                    set.set_volume(v.powi(2));
                }
            },
        ));
    }
    // (what the stream says, shown; not while the bar is being dragged, and
    // for a moment after, as the seek catches up)
    let dragged: Rc<Cell<Option<std::time::Instant>>> = Rc::default();
    let show = {
        let (gone, left, scale, play, dragged) = (gone.clone(), left.clone(), scale.clone(), play.clone(), dragged.clone());
        move |s: &gtk::MediaStream| {
            let (d, ts) = (s.duration(), s.timestamp());
            play.set_icon_name(if s.is_playing() { "media-playback-pause-symbolic" } else { "media-playback-start-symbolic" });
            play.update_property(&[gtk::accessible::Property::Label(if s.is_playing() { t("Pause") } else { t("Play") })]);
            scale.set_sensitive(d > 0 && s.is_seekable());
            if dragged.get().is_some_and(|t| t.elapsed() < Duration::from_millis(400)) {
                return;
            }
            gone.set_label(&clock(ts));
            left.set_label(&format!("−{}", clock(d - ts)));
            if d > 0 {
                scale.set_value(ts as f64 / d as f64);
            }
        }
    };
    show(stream);
    for prop in ["timestamp", "duration", "playing", "seekable", "ended"] {
        let show = show.clone();
        stream.connect_notify_local(Some(prop), move |s, _| show(s));
    }
    {
        let stream = stream.clone();
        play.connect_clicked(move |_| {
            if stream.is_playing() {
                stream.pause();
            } else {
                // (a sound that ended starts over)
                if stream.is_ended() {
                    stream.seek(0);
                }
                stream.play();
            }
        });
    }
    {
        let (stream, gone, left) = (stream.clone(), gone.clone(), left.clone());
        scale.connect_change_value(move |_, _, v| {
            let d = stream.duration();
            if d > 0 && stream.is_seekable() {
                let at = (v.clamp(0.0, 1.0) * d as f64) as i64;
                dragged.set(Some(std::time::Instant::now()));
                stream.seek(at);
                gone.set_label(&clock(at));
                left.set_label(&format!("−{}", clock(d - at)));
            }
            glib::Propagation::Proceed
        });
    }
    bar.upcast()
}

/// Whether a volume slider of `w`'s is open (the controls stay while it is)
fn volume_open(w: &gtk::Widget) -> bool {
    if w.downcast_ref::<gtk::MenuButton>().is_some_and(|b| b.is_active()) {
        return true;
    }
    let mut c = w.first_child();
    while let Some(ch) = c {
        if volume_open(&ch) {
            return true;
        }
        c = ch.next_sibling();
    }
    false
}

/// A video with these controls over its foot, drawn as a picture (as big
/// as its shape allows in the room it is given). The controls show while
/// the pointer is on the video; with `autohide` they also go a few seconds
/// after the pointer last moved, as a player's do, and come back when it
/// moves again.
pub fn video(stream: &gtk::MediaStream, autohide: bool, css: &[&str]) -> gtk::Widget {
    let pic = gtk::Picture::builder()
        .paintable(stream)
        .can_shrink(true)
        .content_fit(gtk::ContentFit::Contain)
        // (a player fills its room; the info panel's is as tall as its shape)
        .hexpand(autohide)
        .vexpand(autohide)
        .build();
    for c in css {
        pic.add_css_class(c);
    }
    let controls = controls(stream, true);
    controls.set_margin_start(8);
    controls.set_margin_end(8);
    controls.set_margin_bottom(8);
    if autohide {
        // (a player's width, not the screen's)
        controls.set_halign(gtk::Align::Center);
        controls.set_width_request(560);
    }
    let reveal = gtk::Revealer::builder()
        .transition_type(gtk::RevealerTransitionType::Crossfade)
        .valign(gtk::Align::End)
        .child(&controls)
        .build();
    let frame = gtk::Overlay::builder().child(&pic).build();
    frame.add_overlay(&reveal);
    let motion = gtk::EventControllerMotion::new();
    let moved = Rc::new(Cell::new(0u32));
    let show = {
        let (r, moved, controls) = (reveal.clone(), moved.clone(), controls.clone());
        move || {
            r.set_reveal_child(true);
            if !autohide {
                return;
            }
            let n = moved.get().wrapping_add(1);
            moved.set(n);
            let (r, moved, controls) = (r.clone(), moved.clone(), controls.clone());
            glib::timeout_add_local(Duration::from_millis(2500), move || {
                if moved.get() != n {
                    return glib::ControlFlow::Break;
                }
                // (not under the pointer, nor with the volume open)
                if controls.state_flags().contains(gtk::StateFlags::PRELIGHT) || volume_open(&controls) {
                    return glib::ControlFlow::Continue;
                }
                r.set_reveal_child(false);
                glib::ControlFlow::Break
            });
        }
    };
    let s = Rc::new(show);
    let s2 = s.clone();
    motion.connect_enter(move |_, _, _| s2());
    let last = Rc::new(Cell::new((f64::NAN, f64::NAN)));
    motion.connect_motion(move |_, x, y| {
        // (a move, not the same place said again)
        if last.replace((x, y)) != (x, y) {
            s();
        }
    });
    let (r, controls2) = (reveal.clone(), controls.clone());
    motion.connect_leave(move |_| {
        if !volume_open(&controls2) {
            r.set_reveal_child(false);
        }
    });
    frame.add_controller(motion);
    frame.upcast()
}
