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

/// The cover's size in the panel
const COVER: i32 = 220;

/// What is read away from the window: the album, its cover and its
/// backdrop, as RGBA
struct Loaded {
    album: Album,
    cover: Option<(u32, u32, Vec<u8>)>,
    backdrop: Option<(u32, u32, Vec<u8>)>,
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
    button: gtk::Button,
    num: gtk::Stack,
    icon: gtk::Image,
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
        Rc::new(AlbumView {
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
        })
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
                Some(Loaded { album, cover, backdrop })
            })
            .await;
            let Some(view) = weak.upgrade() else { return };
            let Ok(Some(loaded)) = loaded else { return };
            view.cover.set_paintable(loaded.cover.map(texture).as_ref());
            view.backdrop.set_paintable(loaded.backdrop.map(texture).as_ref());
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
        }
        self.name.set_label(&album.title);
        let artist = album.artist.clone().unwrap_or_else(|| t("Various Artists").to_string());
        let mut kind = vec![t("Album").to_string(), artist];
        if let Some(y) = &album.year {
            kind.push(y.clone());
        }
        self.kind.set_label(&kind.join(" · "));
    }

    /// The play button, the album's length and its tracks
    fn fill(self: &Rc<Self>, album: &Rc<Album>) {
        while let Some(c) = self.list.first_child() {
            self.list.remove(&c);
        }
        let head = gtk::Box::builder().spacing(12).margin_bottom(8).build();
        let play = gtk::Button::builder()
            .icon_name("media-playback-start-symbolic")
            .tooltip_text(t("Play"))
            .valign(gtk::Align::Center)
            .css_classes(["circular", "suggested-action", "album-play"])
            .build();
        let n = album.tracks.len() as u64;
        let mut about = vec![tn("{} song", "{} songs", n), length(album.duration())];
        if let Some(g) = &album.genre {
            about.push(g.clone());
        }
        let about = gtk::Label::builder()
            .label(about.join(", "))
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .css_classes(["dim-label", "caption"])
            .build();
        head.append(&play);
        head.append(&about);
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
                    .margin_top(if i == 0 { 0 } else { 10 })
                    .margin_bottom(2)
                    .css_classes(["heading", "album-disc"])
                    .build();
                self.list.append(&d);
            }
            let row = Self::row(album, i);
            let player = player.clone();
            let album = album.clone();
            row.button.connect_clicked(move |_| player.toggle(&album, i));
            self.list.append(&row.button);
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
            .css_classes(["dim-label", "numeric"])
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
                    .css_classes(["dim-label", "caption"])
                    .build(),
            );
        }
        let time = gtk::Label::builder().label(clock(track.duration)).css_classes(["dim-label", "numeric", "caption"]).build();
        line.append(&num);
        line.append(&words);
        line.append(&time);
        let button = gtk::Button::builder()
            .child(&line)
            .tooltip_text(t("Play"))
            .css_classes(["flat", "album-track"])
            .build();
        button.update_property(&[gtk::accessible::Property::Label(&track.title)]);
        Row { button, num, icon }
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
        stream.connect_error_notify(move |s| {
            if let (Some(e), Some(player)) = (s.error(), weak.upgrade()) {
                eprintln!("album: {e}");
                player.mark();
            }
        });
        stream.play();
        *self.stream.borrow_mut() = Some(stream);
        self.mark();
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
    }

    /// The rows shown: the one playing (or paused) marked, the play
    /// button's icon as what it would do
    fn mark(&self) {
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
            } else {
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
