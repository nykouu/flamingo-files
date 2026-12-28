// SPDX-License-Identifier: GPL-3.0-or-later
//! The information panel of a folder of an album (tuck_core::album): its
//! cover in place of the folder's icon, the album's title and artist, its
//! tracks to play from the panel, and the cover, blurred, behind it all.
//!
//! What plays goes on while the panel shows the album, or the album's
//! folder is the one open (a track selected in it); it stops once both
//! have gone elsewhere.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, glib};
use tuck_core::album::{self, Album};
use tuck_core::i18n::{t, tn};
use tuck_core::tr;

mod mpris;

/// The cover's size in the panel
const COVER: i32 = 220;

/// What is read away from the window: the album, its cover and its
/// backdrop, as RGBA
struct Loaded {
    album: Album,
    cover: Option<(u32, u32, Vec<u8>)>,
    backdrop: Option<(u32, u32, Vec<u8>)>,
    tint: Option<[u8; 3]>,
}

/// RGB (0–1) to hue (0–1), saturation, lightness
fn hsl([r, g, b]: [f32; 3]) -> (f32, f32, f32) {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < 1e-4 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-4);
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } / 6.0;
    (h, s, l)
}

fn rgb(h: f32, s: f32, l: f32) -> [f32; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h * 6.0).rem_euclid(2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h * 6.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r + m, g + m, b + m]
}

fn css([r, g, b]: [f32; 3]) -> String {
    format!("rgb({},{},{})", (r * 255.0).round(), (g * 255.0).round(), (b * 255.0).round())
}

/// The panel's colours from the cover's: its accent (the play button, what
/// plays, the progress) at a lightness that stands out on the panel, the
/// text a little of its hue
fn tint_css(class: &str, tint: [u8; 3], dark: bool) -> String {
    let (h, s, _) = hsl(tint.map(|c| c as f32 / 255.0));
    let grey = s < 0.12;
    let s = if grey { 0.0 } else { s.clamp(0.45, 0.85) };
    let accent = rgb(h, s, if dark { 0.74 } else { 0.36 });
    let on_accent = if dark { "rgba(0,0,0,0.85)" } else { "white" };
    let text = rgb(h, if grey { 0.0 } else { 0.35 }, if dark { 0.93 } else { 0.14 });
    let (accent, text) = (css(accent), css(text));
    format!(
        ".{class} {{ color: {text}; }}
.{class} .info-name, .{class} .info-kind {{ color: {text}; }}
.{class} button.album-play {{ background-color: {accent}; color: {on_accent}; }}
.{class} button.album-play:hover {{ background-image: image(alpha(currentColor, 0.1)); }}
.{class} button.album-track.playing .album-track-title,
.{class} button.album-track.playing .album-track-num image {{ color: {accent}; }}
.{class} scale.album-scrub highlight {{ background-color: {accent}; }}
.{class} scale.album-scrub slider {{ background-color: {accent}; }}
.{class} scale.album-volume-scale highlight {{ background-color: {accent}; }}
.{class} .album-disc {{ color: {accent}; }}"
    )
}

fn texture((w, h, rgba): (u32, u32, Vec<u8>)) -> gdk::Texture {
    gdk::MemoryTexture::new(w as i32, h as i32, gdk::MemoryFormat::R8g8b8a8, &glib::Bytes::from_owned(rgba), w as usize * 4).upcast()
}

/// "3:07", "1:02:03"
fn clock(d: Duration) -> String {
    let t = d.as_secs();
    if t >= 3600 {
        format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
    } else {
        format!("{}:{:02}", t / 60, t % 60)
    }
}

/// "42 min", "1 h 12 min"
fn length(d: Duration) -> String {
    let m = (d.as_secs() + 30) / 60;
    if m >= 60 { tr!("{} h {} min", m / 60, m % 60) } else { tr!("{} min", m) }
}

/// A track's row: its number (or what it is doing), title, artist, length
struct Row {
    /// The button and, under it, the progress
    outer: gtk::Box,
    button: gtk::Button,
    num: gtk::Stack,
    icon: gtk::Image,
    /// Where the playing track is, to drag: shown under it alone
    progress: gtk::Revealer,
    scale: gtk::Scale,
    elapsed: gtk::Label,
    left: gtk::Label,
}

/// What plays: the album, the track and its stream
#[derive(Default)]
struct Player {
    album: RefCell<Option<Rc<Album>>>,
    index: Cell<Option<usize>>,
    stream: RefCell<Option<gtk::MediaFile>>,
    /// The shown rows and play button, to mark what plays
    rows: RefCell<Vec<Row>>,
    play: RefCell<Option<gtk::Button>>,
    /// The album the shown rows are of
    rows_dir: RefCell<Option<PathBuf>>,
    /// When the progress was last dragged (what the stream says is not
    /// shown for a moment after, as its seek catches up)
    dragged: Cell<Option<std::time::Instant>>,
    /// A position asked for before the stream could seek (just started)
    pending: Cell<Option<i64>>,
    /// The desktop's media controls, while something plays (or is paused)
    mpris: RefCell<Option<mpris::Mpris>>,
    /// How loud, 0 to 1 (its square is the stream's: the slider moves as
    /// the ear hears), None at first: full
    volume: Cell<Option<f64>>,
}

pub struct AlbumView {
    /// The blurred cover, under the whole panel
    pub backdrop: gtk::Picture,
    /// The cover, in place of the folder's icon
    pub cover: gtk::Picture,
    /// The play button and the tracks
    pub list: gtk::Box,
    name: gtk::Label,
    kind: gtk::Label,
    icon: gtk::Widget,
    /// The folder shown or being read, and its album when it is one
    dir: RefCell<Option<PathBuf>>,
    album: RefCell<Option<Rc<Album>>>,
    task: RefCell<Option<glib::JoinHandle<()>>>,
    player: Rc<Player>,
    /// The cover's colours on the panel (`tint_css`), for the album shown
    tint: Cell<Option<[u8; 3]>>,
    provider: gtk::CssProvider,
    /// This panel's own class, which the colours are for (each window's
    /// panel shows its own album)
    class: String,
}

impl AlbumView {
    pub fn new(name: &gtk::Label, kind: &gtk::Label, icon: &impl IsA<gtk::Widget>) -> Rc<Self> {
        let backdrop = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Cover)
            .can_shrink(true)
            .visible(false)
            .css_classes(["album-backdrop"])
            .build();
        backdrop.set_can_target(false);
        let cover = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Cover)
            .can_shrink(true)
            .halign(gtk::Align::Center)
            .visible(false)
            .css_classes(["album-cover"])
            .build();
        cover.set_size_request(COVER, COVER);
        cover.set_overflow(gtk::Overflow::Hidden);
        let list = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .margin_top(12)
            .visible(false)
            .css_classes(["album-list"])
            .build();
        let provider = gtk::CssProvider::new();
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
        }
        let view = Rc::new(AlbumView {
            backdrop,
            cover,
            list,
            name: name.clone(),
            kind: kind.clone(),
            icon: icon.clone().upcast(),
            dir: RefCell::new(None),
            album: RefCell::new(None),
            task: RefCell::new(None),
            player: Rc::new(Player::default()),
            tint: Cell::new(None),
            provider,
            class: {
                static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                format!("album-tint-{}", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
            },
        });
        // (dark or light: the colours again, for it)
        let weak = Rc::downgrade(&view);
        adw::StyleManager::default().connect_dark_notify(move |_| {
            if let Some(v) = weak.upgrade() {
                v.apply_tint();
            }
        });
        view
    }

    fn apply_tint(&self) {
        let css = self.tint.get().map(|t| tint_css(&self.class, t, adw::StyleManager::default().is_dark())).unwrap_or_default();
        self.provider.load_from_string(&css);
    }

    /// Shows the album `dir` holds, if it holds one (`dir` None: no folder
    /// shown); `open` is the folder open in the pane, where playing goes on
    pub fn show(self: &Rc<Self>, dir: Option<PathBuf>, open: Option<&Path>) {
        // (what plays stops once its album is neither shown nor open)
        let playing = self.player.album.borrow().as_ref().map(|a| a.dir.clone());
        if let Some(p) = playing
            && dir.as_deref() != Some(p.as_path())
            && open != Some(p.as_path())
        {
            self.player.stop();
        }
        if *self.dir.borrow() == dir {
            // (the panel is refreshed often: the album shown again as it was)
            if self.album.borrow().is_some() {
                self.apply();
            }
            return;
        }
        if let Some(t) = self.task.borrow_mut().take() {
            t.abort();
        }
        *self.dir.borrow_mut() = dir.clone();
        *self.album.borrow_mut() = None;
        self.hide();
        let Some(dir) = dir else { return };
        let weak = Rc::downgrade(self);
        let task = glib::MainContext::default().spawn_local(async move {
            let loaded = gtk::gio::spawn_blocking(move || {
                let album = album::read(&dir)?;
                let cover = album.cover.as_deref().and_then(|c| album::cover_rgba(c, COVER as u32 * 2));
                let backdrop = album.cover.as_deref().and_then(|c| album::backdrop(c, 64));
                let tint = album.cover.as_deref().and_then(album::tint);
                Some(Loaded { album, cover, backdrop, tint })
            })
            .await;
            let Some(view) = weak.upgrade() else { return };
            let Ok(Some(loaded)) = loaded else { return };
            view.cover.set_paintable(loaded.cover.map(texture).as_ref());
            view.backdrop.set_paintable(loaded.backdrop.map(texture).as_ref());
            view.tint.set(loaded.tint);
            view.apply_tint();
            let album = Rc::new(loaded.album);
            *view.album.borrow_mut() = Some(album.clone());
            view.fill(&album);
            view.apply();
        });
        *self.task.borrow_mut() = Some(task);
    }

    fn hide(&self) {
        self.cover.set_visible(false);
        self.backdrop.set_visible(false);
        self.list.set_visible(false);
        while let Some(c) = self.list.first_child() {
            self.list.remove(&c);
        }
        self.player.rows.borrow_mut().clear();
        *self.player.play.borrow_mut() = None;
        *self.player.rows_dir.borrow_mut() = None;
        if let Some(p) = self.list.parent() {
            p.remove_css_class("over-album");
            p.remove_css_class(&self.class);
        }
    }

    /// The album over the panel's own icon, name and kind
    fn apply(&self) {
        let Some(album) = self.album.borrow().clone() else { return };
        self.icon.set_visible(false);
        self.cover.set_visible(self.cover.paintable().is_some());
        self.backdrop.set_visible(self.backdrop.paintable().is_some());
        self.list.set_visible(true);
        // (the panel's own background let through: the backdrop is under it)
        if let Some(p) = self.list.parent()
            && self.backdrop.is_visible()
        {
            p.add_css_class("over-album");
            p.add_css_class(&self.class);
        }
        self.name.set_label(&album.title);
        let artist = album.artist.clone().unwrap_or_else(|| t("Various Artists").to_string());
        let mut kind = vec![t("Album").to_string(), artist];
        if let Some(y) = &album.year {
            kind.push(y.clone());
        }
        self.kind.set_label(&kind.join(" · "));
    }

    /// The volume, at the row's end: a speaker that opens a vertical
    /// slider while the pointer is over it (or the slider), closed a
    /// moment after it leaves both; a click opens it too, scrolling over the
    /// speaker turns it up or down
    fn volume_button(player: &Rc<Player>) -> gtk::Widget {
        let icon = |v: f64| match v {
            v if v <= 0.0 => "audio-volume-muted-symbolic",
            v if v < 0.34 => "audio-volume-low-symbolic",
            v if v < 0.67 => "audio-volume-medium-symbolic",
            _ => "audio-volume-high-symbolic",
        };
        let button = gtk::MenuButton::builder()
            .icon_name(icon(player.volume()))
            .valign(gtk::Align::Center)
            .css_classes(["circular", "flat", "album-volume"])
            .build();
        let scale = gtk::Scale::with_range(gtk::Orientation::Vertical, 0.0, 1.0, 0.05);
        scale.set_inverted(true);
        scale.set_draw_value(false);
        scale.set_value(player.volume());
        scale.set_size_request(-1, 120);
        scale.add_css_class("album-volume-scale");
        let pct = gtk::Label::builder().label(format!("{:.0} %", player.volume() * 100.0)).css_classes(["caption", "numeric"]).build();
        let col = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
        col.append(&scale);
        col.append(&pct);
        let pop = gtk::Popover::builder().child(&col).position(gtk::PositionType::Top).autohide(false).build();
        pop.add_css_class("album-volume-pop");
        button.set_popover(Some(&pop));
        // (no tooltip: the slider opens where it would be)
        button.update_property(&[gtk::accessible::Property::Label(t("Volume"))]);
        {
            let player = player.clone();
            let button = button.clone();
            scale.connect_value_changed(move |s| {
                player.set_volume(s.value());
                button.set_icon_name(icon(s.value()));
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
                glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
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

    /// The play button, the album's length and its tracks
    fn fill(self: &Rc<Self>, album: &Rc<Album>) {
        while let Some(c) = self.list.first_child() {
            self.list.remove(&c);
        }
        let head = gtk::Box::builder().spacing(12).margin_bottom(14).build();
        let play = gtk::Button::builder()
            .icon_name("media-playback-start-symbolic")
            .tooltip_text(t("Play"))
            .valign(gtk::Align::Center)
            .css_classes(["circular", "suggested-action", "album-play"])
            .build();
        let n = album.tracks.len() as u64;
        let mut about = vec![tn("{} song", "{} songs", n), length(album.duration())];
        // (the first three genres: a long list of them pushed the songs down)
        if let Some(g) = &album.genre {
            about.push(g.split(", ").take(3).collect::<Vec<_>>().join(", "));
        }
        let about = gtk::Label::builder()
            .label(about.join(", "))
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .css_classes(["album-dim", "caption"])
            .build();
        head.append(&play);
        head.append(&about);
        head.append(&Self::volume_button(&self.player));
        self.list.append(&head);

        let player = self.player.clone();
        {
            let album = album.clone();
            let player = player.clone();
            play.connect_clicked(move |_| player.toggle_album(&album));
        }

        let mut rows = Vec::new();
        let discs = album.discs();
        let mut last_disc = None;
        for (i, track) in album.tracks.iter().enumerate() {
            if discs && track.disc != last_disc {
                last_disc = track.disc;
                let d = gtk::Label::builder()
                    .label(tr!("Disc {}", track.disc.unwrap_or(1)))
                    .xalign(0.0)
                    .margin_top(if i == 0 { 4 } else { 12 })
                    .margin_bottom(2)
                    .css_classes(["heading", "album-disc"])
                    .build();
                self.list.append(&d);
            }
            let row = Self::row(album, i);
            let player = player.clone();
            let album = album.clone();
            row.button.connect_clicked(move |_| player.toggle(&album, i));
            let player = self.player.clone();
            row.scale.connect_change_value(move |_, _, v| {
                player.seek(v);
                glib::Propagation::Proceed
            });
            self.list.append(&row.outer);
            rows.push(row);
        }
        *player.rows.borrow_mut() = rows;
        *player.play.borrow_mut() = Some(play);
        *player.rows_dir.borrow_mut() = Some(album.dir.clone());
        player.mark();
    }

    fn row(album: &Album, i: usize) -> Row {
        let track = &album.tracks[i];
        let line = gtk::Box::builder().spacing(10).build();
        let num = gtk::Stack::builder().hhomogeneous(true).vhomogeneous(true).css_classes(["album-track-num"]).build();
        let number = gtk::Label::builder()
            .label(track.number.map(|n| n.to_string()).unwrap_or_else(|| (i + 1).to_string()))
            .css_classes(["album-dim", "numeric"])
            .build();
        let icon = gtk::Image::from_icon_name("media-playback-start-symbolic");
        num.add_named(&number, Some("number"));
        num.add_named(&icon, Some("icon"));
        num.set_visible_child_name("number");
        let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).valign(gtk::Align::Center).build();
        words.append(
            &gtk::Label::builder()
                .label(&track.title)
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .css_classes(["album-track-title"])
                .build(),
        );
        if let Some(a) = album::shown_artist(album, track) {
            words.append(
                &gtk::Label::builder()
                    .label(a)
                    .xalign(0.0)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .css_classes(["album-dim", "caption"])
                    .build(),
            );
        }
        let time = gtk::Label::builder().label(clock(track.duration)).css_classes(["album-dim", "numeric", "caption"]).build();
        line.append(&num);
        line.append(&words);
        line.append(&time);
        let button = gtk::Button::builder()
            .child(&line)
            .tooltip_text(t("Play"))
            .css_classes(["flat", "album-track"])
            .build();
        button.update_property(&[gtk::accessible::Property::Label(&track.title)]);
        // (the progress: where it is, how long is left; dragged to go there)
        let secs = track.duration.as_secs_f64().max(1.0);
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, secs, 1.0);
        scale.set_draw_value(false);
        scale.set_hexpand(true);
        scale.add_css_class("album-scrub");
        scale.update_property(&[gtk::accessible::Property::Label(&tr!("Position in “{}”", track.title))]);
        let elapsed = gtk::Label::builder().label("0:00").width_chars(5).xalign(0.0).css_classes(["numeric", "caption", "album-time"]).build();
        let left = gtk::Label::builder().label(format!("-{}", clock(track.duration))).width_chars(6).xalign(1.0).css_classes(["numeric", "caption", "album-time"]).build();
        let bar = gtk::Box::builder().spacing(6).margin_start(8).margin_end(8).margin_bottom(4).build();
        bar.append(&elapsed);
        bar.append(&scale);
        bar.append(&left);
        let progress = gtk::Revealer::builder()
            .child(&bar)
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .transition_duration(200)
            .reveal_child(false)
            .build();
        let outer = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
        outer.append(&button);
        outer.append(&progress);
        Row { outer, button, num, icon, progress, scale, elapsed, left }
    }
}

impl Player {
    fn playing(&self) -> bool {
        self.stream.borrow().as_ref().is_some_and(|s| s.is_playing())
    }

    /// The album's play button: plays it from its start, or pauses and
    /// goes on with what it was playing
    fn toggle_album(self: &Rc<Self>, album: &Rc<Album>) {
        let same = self.album.borrow().as_ref().is_some_and(|a| a.dir == album.dir);
        match self.index.get() {
            Some(i) if same => self.toggle(album, i),
            _ => self.start(album, 0),
        }
    }

    /// A track's row: plays it, or pauses it (and goes on) when it is the
    /// one playing
    fn toggle(self: &Rc<Self>, album: &Rc<Album>, i: usize) {
        let same = self.album.borrow().as_ref().is_some_and(|a| a.dir == album.dir) && self.index.get() == Some(i);
        let stream = if same { self.stream.borrow().clone() } else { None };
        if let Some(s) = stream {
            if s.is_playing() { s.pause() } else { s.play() }
            self.mark();
            return;
        }
        self.start(album, i);
    }

    fn start(self: &Rc<Self>, album: &Rc<Album>, i: usize) {
        // (taken out first: pausing tells `mark`, which reads it)
        let old = self.stream.borrow_mut().take();
        if let Some(s) = old {
            s.pause();
        }
        let Some(track) = album.tracks.get(i) else {
            self.stop();
            return;
        };
        *self.album.borrow_mut() = Some(album.clone());
        self.index.set(Some(i));
        self.pending.set(None);
        let stream = gtk::MediaFile::for_filename(&track.path);
        let weak = Rc::downgrade(self);
        stream.connect_ended_notify(move |s| {
            if !s.is_ended() {
                return;
            }
            let Some(player) = weak.upgrade() else { return };
            let album = player.album.borrow().clone();
            let next = player.index.get().map(|i| i + 1);
            match (album, next) {
                (Some(a), Some(n)) if n < a.tracks.len() => player.start(&a, n),
                _ => player.stop(),
            }
        });
        let weak = Rc::downgrade(self);
        stream.connect_playing_notify(move |_| {
            if let Some(player) = weak.upgrade() {
                player.mark();
            }
        });
        let weak = Rc::downgrade(self);
        stream.connect_seekable_notify(move |s| {
            if let Some(player) = weak.upgrade()
                && s.is_seekable()
                && let Some(us) = player.pending.take()
            {
                s.seek(us);
            }
        });
        let weak = Rc::downgrade(self);
        stream.connect_timestamp_notify(move |_| {
            if let Some(player) = weak.upgrade() {
                player.show_progress();
            }
        });
        let weak = Rc::downgrade(self);
        stream.connect_error_notify(move |s| {
            if let (Some(e), Some(player)) = (s.error(), weak.upgrade()) {
                eprintln!("album: {e}");
                player.mark();
            }
        });
        stream.set_volume(self.volume().powi(2));
        stream.play();
        *self.stream.borrow_mut() = Some(stream);
        if self.mpris.borrow().is_none() {
            let m = mpris::Mpris::new(self);
            *self.mpris.borrow_mut() = Some(m);
        }
        self.mark();
    }

    /// How loud it plays (the slider's 0 to 1)
    fn volume(&self) -> f64 {
        self.volume.get().unwrap_or(1.0)
    }

    fn set_volume(&self, v: f64) {
        let v = v.clamp(0.0, 1.0);
        self.volume.set(Some(v));
        if let Some(s) = self.stream.borrow().as_ref() {
            s.set_volume(v.powi(2));
        }
    }

    /// The track `by` after (or before) the one playing; the first when
    /// none is
    fn step(self: &Rc<Self>, by: i32) {
        let Some(album) = self.album.borrow().clone() else { return };
        let i = self.index.get().map(|i| i as i64 + by as i64).unwrap_or(0);
        if i >= 0 && (i as usize) < album.tracks.len() {
            self.start(&album, i as usize);
        }
    }

    /// Goes to `secs` into the playing track
    fn seek(&self, secs: f64) {
        self.dragged.set(Some(std::time::Instant::now()));
        let stream = self.stream.borrow().clone();
        let us = (secs.max(0.0) * 1_000_000.0) as i64;
        match stream {
            Some(s) if s.is_seekable() => s.seek(us),
            // (it seeks once it is ready)
            Some(_) => self.pending.set(Some(us)),
            None => {}
        }
        if let Some(m) = self.mpris.borrow().as_ref() {
            m.seeked(us);
        }
        self.show_at(secs, None);
    }

    /// The playing row's progress, from where the stream is
    fn show_progress(&self) {
        if self.dragged.get().is_some_and(|d| d.elapsed() < Duration::from_millis(400)) {
            return;
        }
        let stream = self.stream.borrow().clone();
        let Some(s) = stream else { return };
        let total = (s.duration() > 0).then(|| s.duration() as f64 / 1_000_000.0);
        self.show_at(s.timestamp() as f64 / 1_000_000.0, total);
    }

    fn show_at(&self, secs: f64, total: Option<f64>) {
        let Some(i) = self.index.get() else { return };
        let rows = self.rows.borrow();
        let Some(row) = rows.get(i) else { return };
        if self.album.borrow().as_ref().map(|a| &a.dir) != self.rows_dir.borrow().as_ref() {
            return;
        }
        let adj = row.scale.adjustment();
        if let Some(t) = total.filter(|t| (t - adj.upper()).abs() > 0.5) {
            adj.set_upper(t);
        }
        let total = adj.upper();
        row.scale.set_value(secs.clamp(0.0, total));
        row.elapsed.set_label(&clock(Duration::from_secs_f64(secs.clamp(0.0, total))));
        row.left.set_label(&format!("-{}", clock(Duration::from_secs_f64((total - secs).max(0.0)))));
    }

    fn stop(&self) {
        // (taken out first: pausing tells `mark`, which reads it)
        let old = self.stream.borrow_mut().take();
        if let Some(s) = old {
            s.pause();
        }
        self.index.set(None);
        *self.album.borrow_mut() = None;
        self.mark();
        // (nothing to control any more: the name given up)
        let m = self.mpris.borrow_mut().take();
        if let Some(m) = m {
            m.close();
        }
    }

    /// The rows shown: the one playing (or paused) marked, the play
    /// button's icon as what it would do
    fn mark(&self) {
        if let Some(m) = self.mpris.borrow().as_ref() {
            m.changed(self);
        }
        let index = self.index.get();
        // (only when the rows shown are of the album playing)
        let ours = self.album.borrow().as_ref().map(|a| &a.dir) == self.rows_dir.borrow().as_ref();
        let playing = ours && self.playing();
        for (i, row) in self.rows.borrow().iter().enumerate() {
            let current = ours && index == Some(i);
            if current {
                row.button.add_css_class("playing");
                row.icon.set_icon_name(Some(if playing { "media-playback-pause-symbolic" } else { "media-playback-start-symbolic" }));
                row.num.set_visible_child_name("icon");
                row.button.set_tooltip_text(Some(if playing { t("Pause") } else { t("Play") }));
                row.progress.set_reveal_child(true);
            } else {
                row.progress.set_reveal_child(false);
                row.button.remove_css_class("playing");
                row.num.set_visible_child_name("number");
                row.button.set_tooltip_text(Some(t("Play")));
            }
        }
        if let Some(b) = self.play.borrow().as_ref() {
            b.set_icon_name(if playing { "media-playback-pause-symbolic" } else { "media-playback-start-symbolic" });
            b.set_tooltip_text(Some(if playing { t("Pause") } else { t("Play") }));
        }
    }
}
