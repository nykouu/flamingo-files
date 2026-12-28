// SPDX-License-Identifier: GPL-3.0-or-later
//! Information panel: large icon, name and key facts about the selection, or
//! about the current folder when nothing is selected.

use tuck_core::i18n::t;
use tuck_core::tr;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use tuck_core::{format, git, meta, rom, vgm};

use crate::item::{ATTRS, FileItem};

/// What reads a section's rows from a file (label, value)
type ReadRows = fn(&Path) -> Option<Vec<(&'static str, String)>>;

/// The preview's height range (dragged), in pixels.
const PREVIEW_MIN: i32 = 120;
const PREVIEW_MAX: i32 = 800;

pub struct Inner {
    /// The panel, over the album's blurred cover when it shows one
    outer: gtk::Overlay,
    root: gtk::ScrolledWindow,
    /// A folder of an album: its cover, tracks and backdrop (album_ui)
    album: Rc<crate::album_ui::AlbumView>,
    image: gtk::Image,
    /// The icon with a folder's symbol over it (Properties › Customization)
    icon_box: gtk::Overlay,
    symbol: gtk::Image,
    name: gtk::Label,
    kind: gtk::Label,
    grid: gtk::Grid,
    /// What a game's file says about itself (`tuck_core::rom`)
    rom_box: gtk::Box,
    rom_task: RefCell<Option<glib::JoinHandle<()>>>,
    media_box: gtk::Box,
    media_task: RefCell<Option<glib::JoinHandle<()>>>,
    vgm_box: gtk::Box,
    vgm_task: RefCell<Option<glib::JoinHandle<()>>>,
    audio_box: gtk::Box,
    audio_task: RefCell<Option<glib::JoinHandle<()>>>,
    /// A music file's tags, to change (for several at once too: musictags_ui)
    tags_box: gtk::Box,
    tags_task: RefCell<Option<glib::JoinHandle<()>>>,
    doc_box: gtk::Box,
    doc_task: RefCell<Option<glib::JoinHandle<()>>>,
    /// A torrent's, a layered picture's, subtitles', an office file's or
    /// a book's own details (`tuck_core::details`)
    details_box: gtk::Box,
    details_task: RefCell<Option<glib::JoinHandle<()>>>,
    /// Rating, tags and comment of the shown file.
    meta_box: gtk::Box,
    git_task: RefCell<Option<glib::JoinHandle<()>>>,
    task: RefCell<Option<glib::JoinHandle<()>>>,
    /// Quick Look's preview, in place of the icon for the kinds it draws
    /// (see `quicklook::panel_preview`): the slot, the file it shows, its
    /// media to pause, and a count so a late preview of another file is
    /// dropped
    preview: adw::Bin,
    /// Holds the preview to the chosen height; the bar under it sets that
    clamp: adw::Clamp,
    handle: gtk::Box,
    preview_h: std::cell::Cell<i32>,
    previewing: RefCell<Option<PathBuf>>,
    media: RefCell<Option<gtk::MediaStream>>,
    preview_gen: std::cell::Cell<u64>,
    /// Who this panel is to the folder-size worker
    size_owner: u64,
}

#[derive(Clone)]
pub struct InfoPanel(Rc<Inner>);

impl InfoPanel {
    pub fn new() -> Self {
        let image = gtk::Image::builder().pixel_size(128).css_classes(["info-icon"]).build();
        let name = gtk::Label::builder()
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .justify(gtk::Justification::Center)
            .selectable(true)
            .css_classes(["info-name"])
            .build();
        // (an album's artist can be long: wrapped, not widening the panel)
        let kind = gtk::Label::builder()
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .justify(gtk::Justification::Center)
            .css_classes(["info-kind"])
            .build();
        let heading = gtk::Label::builder().label(t("Information")).xalign(0.0).css_classes(["info-heading"]).build();
        let grid = gtk::Grid::builder().row_spacing(10).column_spacing(16).css_classes(["info-grid"]).build();
        let b = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .css_classes(["info-panel"])
            .build();
        let preview = adw::Bin::builder().visible(false).css_classes(["info-preview"]).build();
        // (a picture asks for its full size: no taller than the height
        // chosen by dragging the bar under it)
        let clamp = adw::Clamp::builder().orientation(gtk::Orientation::Vertical).build();
        preview.set_child(Some(&clamp));
        let handle = gtk::Box::builder().visible(false).css_classes(["info-preview-handle"]).tooltip_text(t("Drag to resize the preview")).build();
        handle.append(&gtk::Box::builder().halign(gtk::Align::Center).valign(gtk::Align::Center).hexpand(true).css_classes(["grip"]).build());
        handle.set_cursor_from_name(Some("row-resize"));
        let icon_box = crate::foldericons_ui::icon_overlay(&image, 128);
        let symbol = icon_box.last_child().and_downcast::<gtk::Image>().expect("symbol");
        icon_box.set_halign(gtk::Align::Center);
        let album = crate::album_ui::AlbumView::new(&name, &kind, &icon_box);
        b.append(&icon_box);
        b.append(&album.cover);
        b.append(&preview);
        b.append(&handle);
        b.append(&name);
        b.append(&kind);
        b.append(&album.list);
        b.append(&gtk::Separator::builder().margin_top(16).margin_bottom(12).build());
        b.append(&heading);
        b.append(&grid);
        let rom_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).visible(false).build();
        b.append(&rom_box);
        let media_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).visible(false).build();
        b.append(&media_box);
        let vgm_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).visible(false).build();
        b.append(&vgm_box);
        let audio_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).visible(false).build();
        b.append(&audio_box);
        let tags_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).visible(false).build();
        b.append(&tags_box);
        let doc_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).visible(false).build();
        b.append(&doc_box);
        let details_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).visible(false).build();
        b.append(&details_box);
        let meta_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).css_classes(["info-meta"]).build();
        b.append(&meta_box);
        // (its content at its natural height, scrolled when taller than the
        // panel: at the least height, a preview that can shrink, a video's
        // or a picture's, was squeezed to nothing as soon as the rows under
        // it filled the panel)
        let viewport = gtk::Viewport::builder().child(&b).vscroll_policy(gtk::ScrollablePolicy::Natural).build();
        let root = gtk::ScrolledWindow::builder()
            .child(&viewport)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .width_request(260)
            .build();
        root.update_property(&[gtk::accessible::Property::Label(t("Information"))]);
        // (the backdrop under the panel, sized by the panel)
        let outer = gtk::Overlay::builder().child(&album.backdrop).build();
        outer.add_overlay(&root);
        outer.set_measure_overlay(&root, true);
        outer.set_clip_overlay(&root, true);
        let panel = InfoPanel(Rc::new(Inner {
            outer,
            root,
            album,
            image,
            icon_box,
            symbol,
            name,
            kind,
            grid,
            rom_box,
            rom_task: RefCell::new(None),
            media_box,
            media_task: RefCell::new(None),
            vgm_box,
            vgm_task: RefCell::new(None),
            audio_box,
            audio_task: RefCell::new(None),
            tags_box,
            tags_task: RefCell::new(None),
            doc_box,
            doc_task: RefCell::new(None),
            details_box,
            details_task: RefCell::new(None),
            meta_box,
            git_task: RefCell::new(None),
            task: RefCell::new(None),
            preview,
            clamp,
            handle,
            preview_h: std::cell::Cell::new(crate::theme_ui::settings().info_preview_height.round() as i32),
            previewing: RefCell::new(None),
            media: RefCell::new(None),
            preview_gen: std::cell::Cell::new(0),
            size_owner: crate::foldersize::new_owner(),
        }));
        panel.set_preview_height(panel.0.preview_h.get());
        panel.wire_handle();
        panel
    }

    pub fn widget(&self) -> gtk::Widget {
        self.0.outer.clone().upcast()
    }

    fn clear_rows(&self) {
        while let Some(c) = self.0.grid.first_child() {
            self.0.grid.remove(&c);
        }
    }

    fn row(&self, key: &str, value: &str) {
        self.row_label(key, value);
    }

    /// A row, giving back its value's label (to fill in later)
    fn row_label(&self, key: &str, value: &str) -> gtk::Label {
        Self::grid_row(&self.0.grid, key, value)
    }

    fn grid_row(grid: &gtk::Grid, key: &str, value: &str) -> gtk::Label {
        let r = {
            let mut n = 0;
            let mut c = grid.first_child();
            while let Some(w) = c {
                n += 1;
                c = w.next_sibling();
            }
            n / 2
        };
        let k = gtk::Label::builder().label(key).xalign(0.0).yalign(0.0).css_classes(["info-key"]).build();
        let v = gtk::Label::builder()
            .label(value)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .selectable(true)
            .hexpand(true)
            .css_classes(["info-value"])
            .build();
        grid.attach(&k, 0, r, 1, 1);
        grid.attach(&v, 1, r, 1, 1);
        v
    }

    /// Show the selection, or the folder itself when nothing is selected.
    pub fn show(&self, selection: &[FileItem], folder: &gio::File) {
        if let Some(t) = self.0.task.borrow_mut().take() {
            t.abort();
        }
        if let Some(t) = self.0.git_task.borrow_mut().take() {
            t.abort();
        }
        if let Some(t) = self.0.rom_task.borrow_mut().take() {
            t.abort();
        }
        if let Some(t) = self.0.media_task.borrow_mut().take() {
            t.abort();
        }
        if let Some(t) = self.0.vgm_task.borrow_mut().take() {
            t.abort();
        }
        for t in [&self.0.audio_task, &self.0.doc_task] {
            if let Some(t) = t.borrow_mut().take() {
                t.abort();
            }
        }
        self.clear_rows();
        while let Some(c) = self.0.meta_box.first_child() {
            self.0.meta_box.remove(&c);
        }
        match selection {
            [] => self.show_folder(folder),
            [one] => self.show_item(one),
            many => self.show_many(many),
        }
        self.show_preview(match selection {
            [one] => Some(one),
            _ => None,
        });
        let single = match selection {
            [] => folder.path(),
            [one] => one.file().path(),
            _ => None,
        };
        self.show_rom(match selection {
            [one] if !one.is_dir() => one.path(),
            _ => None,
        });
        self.show_media(match selection {
            [one] if !one.is_dir() => one.path(),
            _ => None,
        });
        self.show_vgm(match selection {
            [one] if !one.is_dir() => one.path(),
            _ => None,
        });
        let one = match selection {
            [one] if !one.is_dir() => one.path(),
            _ => None,
        };
        // (a sound file's tags and format; a PDF's properties)
        Self::show_section(&self.0.audio_box, &self.0.audio_task, one.clone().filter(|p| tuck_core::media::is_audio(p)), t("Audio"), tuck_core::media::audio_info_beside_tags);
        // (the tags of the music file, or of the music files selected)
        let music: Vec<PathBuf> = selection.iter().filter(|i| !i.is_dir()).filter_map(|i| i.path()).filter(|p| tuck_core::media::is_audio(p)).collect();
        let all_music = !music.is_empty() && music.len() == selection.len();
        crate::musictags_ui::show(&self.0.tags_box, &self.0.tags_task, if all_music { music } else { Vec::new() });
        Self::show_details(&self.0.details_box, &self.0.details_task, one.clone().filter(|p| tuck_core::details::is_candidate(p)));
        Self::show_section(&self.0.doc_box, &self.0.doc_task, one.filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))), t("Document"), crate::pdf::info);
        // (a folder of an album: the album, to play; after the folder's own
        // name and icon, which it takes the place of)
        let album_dir = match selection {
            [] => folder.path(),
            [one] if one.is_dir() => one.path(),
            _ => None,
        };
        self.0.album.show(album_dir, folder.path().as_deref());
        if let Some(p) = single {
            self.show_meta(p.clone());
            self.show_git(p);
        }
    }

    /// The preview's height (models and videos take all of it, pictures
    /// as much as their shape needs).
    fn set_preview_height(&self, h: i32) {
        let h = h.clamp(PREVIEW_MIN, PREVIEW_MAX);
        self.0.preview_h.set(h);
        self.0.clamp.set_maximum_size(h);
        self.0.clamp.set_tightening_threshold(h);
        if let Some(c) = self.0.clamp.child().filter(|c| c.has_css_class("panel-fill")) {
            c.set_height_request(h);
        }
    }

    /// Dragging the bar under the preview resizes it; the height is kept.
    /// (The bar moves as the preview grows, so the pointer is measured
    /// against the panel, which stays put; against the bar, each step
    /// undid the last and the preview shook.)
    fn wire_handle(&self) {
        let drag = gtk::GestureDrag::new();
        let start: Rc<std::cell::Cell<(i32, f64)>> = Rc::new(std::cell::Cell::new((0, 0.0)));
        let in_panel = |i: &Inner, x: f64, y: f64| -> Option<f64> {
            i.handle.compute_point(&i.root, &gtk::graphene::Point::new(x as f32, y as f32)).map(|p| f64::from(p.y()))
        };
        let weak = Rc::downgrade(&self.0);
        let s = start.clone();
        drag.connect_drag_begin(move |_, x, y| {
            if let Some(i) = weak.upgrade() {
                s.set((i.preview_h.get(), in_panel(&i, x, y).unwrap_or(0.0)));
            }
        });
        let weak = Rc::downgrade(&self.0);
        drag.connect_drag_update(move |g, dx, dy| {
            let (Some(i), Some((sx, sy))) = (weak.upgrade(), g.start_point()) else { return };
            let Some(now) = in_panel(&i, sx + dx, sy + dy) else { return };
            let (h, y0) = start.get();
            InfoPanel(i).set_preview_height(h + (now - y0).round() as i32);
        });
        let weak = Rc::downgrade(&self.0);
        drag.connect_drag_end(move |_, _, _| {
            if let Some(i) = weak.upgrade() {
                let h = f64::from(i.preview_h.get());
                crate::theme_ui::update_quiet(move |s| s.info_preview_height = h);
            }
        });
        self.0.handle.add_controller(drag);
    }

    /// The file's preview in place of the icon, where Quick Look draws one
    /// (kept as it is while the same file stays shown).
    fn show_preview(&self, item: Option<&FileItem>) {
        let path = item.and_then(|i| i.path());
        // (the same file again, shown or still loading: left alone; the
        // panel is refreshed often, and a restart would never finish)
        if path.is_some() && *self.0.previewing.borrow() == path {
            if self.0.clamp.child().is_some() {
                self.0.icon_box.set_visible(false);
            }
            return;
        }
        // the last one goes (and stops playing)
        if let Some(m) = self.0.media.borrow_mut().take() {
            m.pause();
        }
        self.0.clamp.set_child(None::<&gtk::Widget>);
        self.0.preview.set_visible(false);
        self.0.handle.set_visible(false);
        self.0.icon_box.set_visible(true);
        *self.0.previewing.borrow_mut() = path.clone();
        let n = self.0.preview_gen.get() + 1;
        self.0.preview_gen.set(n);
        let Some(item) = item.cloned() else { return };
        // (a moment's wait first: going through files with the arrow keys
        // starts no heavy load for each one passed)
        let weak = Rc::downgrade(&self.0);
        glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || {
            let Some(inner) = weak.upgrade() else { return };
            if inner.preview_gen.get() == n {
                InfoPanel(inner).load_preview(&item, n);
            }
        });
    }

    fn load_preview(&self, item: &FileItem, n: u64) {
        let weak = Rc::downgrade(&self.0);
        crate::quicklook::panel_preview(item, move |w, media| {
            let Some(inner) = weak.upgrade() else { return };
            if inner.preview_gen.get() != n {
                if let Some(m) = media {
                    m.pause();
                }
                return;
            }
            inner.icon_box.set_visible(false);
            inner.clamp.set_child(Some(&w));
            inner.preview.set_visible(true);
            inner.handle.set_visible(true);
            let panel = InfoPanel(inner);
            panel.set_preview_height(panel.0.preview_h.get());
            let inner = panel.0;
            *inner.media.borrow_mut() = media;
        });
    }

    // --------------------------------------------------------- a game

    /// A ROM's or a disc image's title, ID, publisher, region… under the
    /// file's own facts, when it is one.
    fn show_rom(&self, path: Option<PathBuf>) {
        let b = &self.0.rom_box;
        let path = path.filter(|p| rom::is_candidate_named(p));
        if path.is_none() || b.widget_name() != path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default() {
            // (the same file again keeps what is there until it is read:
            // the panel is refreshed often, and it would blink)
            while let Some(c) = b.first_child() {
                b.remove(&c);
            }
            b.set_visible(false);
        }
        let Some(path) = path else { return };
        b.set_widget_name(&path.to_string_lossy());
        let weak = Rc::downgrade(&self.0);
        let task = glib::MainContext::default().spawn_local(async move {
            let Ok(Some(info)) = gio::spawn_blocking(move || rom::read(&path)).await else { return };
            let Some(inner) = weak.upgrade() else { return };
            let b = &inner.rom_box;
            while let Some(c) = b.first_child() {
                b.remove(&c);
            }
            b.append(&gtk::Label::builder().label(t("Game")).xalign(0.0).css_classes(["info-heading"]).margin_top(14).build());
            let grid = gtk::Grid::builder().row_spacing(10).column_spacing(16).css_classes(["info-grid"]).build();
            Self::grid_row(&grid, t("System"), &info.system);
            for (k, v) in &info.rows {
                Self::grid_row(&grid, k, v);
            }
            b.append(&grid);
            b.set_visible(true);
        });
        *self.0.rom_task.borrow_mut() = Some(task);
    }

    /// A section of rows `read` finds in the file, under `title`, read away
    /// from the window (`task` keeps the work so it can be stopped)
    fn show_section(
        b: &gtk::Box,
        task: &RefCell<Option<glib::JoinHandle<()>>>,
        path: Option<PathBuf>,
        title: &'static str,
        read: ReadRows,
    ) {
        let key = path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        if path.is_none() || b.widget_name() != key {
            // (the same file again keeps what is there until it is read)
            while let Some(c) = b.first_child() {
                b.remove(&c);
            }
            b.set_visible(false);
        }
        let Some(path) = path else { return };
        b.set_widget_name(&key);
        let b = b.clone();
        let t = glib::MainContext::default().spawn_local(async move {
            let Ok(Some(rows)) = gio::spawn_blocking(move || read(&path)).await else { return };
            if rows.is_empty() {
                return;
            }
            while let Some(c) = b.first_child() {
                b.remove(&c);
            }
            b.append(&gtk::Label::builder().label(title).xalign(0.0).css_classes(["info-heading"]).margin_top(14).build());
            let grid = gtk::Grid::builder().row_spacing(10).column_spacing(16).css_classes(["info-grid"]).build();
            for (k, v) in &rows {
                Self::grid_row(&grid, k, v);
            }
            b.append(&grid);
            b.set_visible(true);
        });
        *task.borrow_mut() = Some(t);
    }

    /// What `tuck_core::details` reads in a torrent, a layered picture,
    /// subtitles, an office file or a book, under its own title; a row with
    /// a link (a torrent's magnet) is drawn as one
    fn show_details(b: &gtk::Box, task: &RefCell<Option<glib::JoinHandle<()>>>, path: Option<PathBuf>) {
        let key = path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        if path.is_none() || b.widget_name() != key {
            while let Some(c) = b.first_child() {
                b.remove(&c);
            }
            b.set_visible(false);
        }
        let Some(path) = path else { return };
        b.set_widget_name(&key);
        let b = b.clone();
        let t = glib::MainContext::default().spawn_local(async move {
            let Ok(Some(s)) = gio::spawn_blocking(move || tuck_core::details::read(&path)).await else { return };
            if s.rows.is_empty() {
                return;
            }
            while let Some(c) = b.first_child() {
                b.remove(&c);
            }
            b.append(&gtk::Label::builder().label(s.title).xalign(0.0).css_classes(["info-heading"]).margin_top(14).build());
            let grid = gtk::Grid::builder().row_spacing(10).column_spacing(16).css_classes(["info-grid"]).build();
            for (k, v) in &s.rows {
                let label = Self::grid_row(&grid, k, v);
                if let Some((_, url)) = s.links.iter().find(|(name, _)| name == k) {
                    label.set_markup(&format!("<a href=\"{}\">{}</a>", glib::markup_escape_text(url), glib::markup_escape_text(v)));
                }
            }
            b.append(&grid);
            b.set_visible(true);
        });
        *task.borrow_mut() = Some(t);
    }

    /// Video game music (PSF, SPC, NDS, GBA…): its tags, and what VGMTrans
    /// finds in it (tuck_core::vgm: its sound driver, sequences,
    /// instruments, samples, songs), under "Music".
    fn show_vgm(&self, path: Option<PathBuf>) {
        let b = &self.0.vgm_box;
        let path = path.filter(|p| vgm::is_candidate(p));
        if path.is_none() || b.widget_name() != path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default() {
            // (the same file again keeps what is there until it is read)
            while let Some(c) = b.first_child() {
                b.remove(&c);
            }
            b.set_visible(false);
        }
        let Some(path) = path else { return };
        b.set_widget_name(&path.to_string_lossy());
        let weak = Rc::downgrade(&self.0);
        let task = glib::MainContext::default().spawn_local(async move {
            let Ok(Some(info)) = gio::spawn_blocking(move || vgm::info(&path)).await else { return };
            let Some(inner) = weak.upgrade() else { return };
            let b = &inner.vgm_box;
            while let Some(c) = b.first_child() {
                b.remove(&c);
            }
            b.append(&gtk::Label::builder().label(t("Music")).xalign(0.0).css_classes(["info-heading"]).margin_top(14).build());
            let grid = gtk::Grid::builder().row_spacing(10).column_spacing(16).css_classes(["info-grid"]).build();
            for (k, v) in &info.rows {
                Self::grid_row(&grid, k, v);
            }
            b.append(&grid);
            b.set_visible(true);
        });
        *self.0.vgm_task.borrow_mut() = Some(task);
    }

    /// A picture's resolution; a video's (or an animated GIF's), its frame
    /// rate and codecs (tuck_core::media::media_info: ffprobe, read away
    /// from the window), under "Picture" or "Video".
    fn show_media(&self, path: Option<PathBuf>) {
        let b = &self.0.media_box;
        let key = path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        if path.is_none() || b.widget_name() != key {
            // (the same file again keeps what is there until it is read)
            while let Some(c) = b.first_child() {
                b.remove(&c);
            }
            b.set_visible(false);
        }
        let Some(path) = path else { return };
        b.set_widget_name(&key);
        let weak = Rc::downgrade(&self.0);
        let task = glib::MainContext::default().spawn_local(async move {
            let Ok(Some(info)) = gio::spawn_blocking(move || tuck_core::media::media_info(&path)).await else { return };
            let Some(inner) = weak.upgrade() else { return };
            let b = &inner.media_box;
            while let Some(c) = b.first_child() {
                b.remove(&c);
            }
            let title = if info.moving { t("Video") } else { t("Picture") };
            b.append(&gtk::Label::builder().label(title).xalign(0.0).css_classes(["info-heading"]).margin_top(14).build());
            let grid = gtk::Grid::builder().row_spacing(10).column_spacing(16).css_classes(["info-grid"]).build();
            for (k, v) in &info.rows {
                let label = Self::grid_row(&grid, k, v);
                // (where a photo was taken: a link to the map there)
                if *k == "Location"
                    && let Some(at) = info.location
                {
                    let url = tuck_core::photo::map_link(at);
                    label.set_markup(&format!("<a href=\"{}\" title=\"Show on a Map\">{}</a>", glib::markup_escape_text(&url), glib::markup_escape_text(v)));
                }
            }
            b.append(&grid);
            b.set_visible(true);
        });
        *self.0.media_task.borrow_mut() = Some(task);
    }

    // ------------------------------------------- tags, rating, comment

    fn heading(&self, text: &str) {
        let l = gtk::Label::builder().label(text).xalign(0.0).css_classes(["info-heading"]).margin_top(14).build();
        self.0.meta_box.append(&l);
    }

    fn show_meta(&self, path: PathBuf) {
        let m = match meta::read(&path) {
            Ok(m) => m,
            Err(e) if e.raw_os_error() == Some(libc::ENOTSUP) => {
                self.heading(t("Tags"));
                let l = gtk::Label::builder()
                    .label(t("This drive can't store tags, ratings or comments."))
                    .xalign(0.0)
                    .wrap(true)
                    .css_classes(["info-key"])
                    .build();
                self.0.meta_box.append(&l);
                return;
            }
            Err(_) => return,
        };
        let path = Rc::new(path);
        let error = gtk::Label::builder().xalign(0.0).wrap(true).visible(false).css_classes(["error"]).build();
        let report = {
            let error = error.clone();
            move |r: std::io::Result<()>| match r {
                Ok(()) => error.set_visible(false),
                Err(e) => {
                    error.set_label(&tr!("Couldn't save: {}", e));
                    error.set_visible(true);
                }
            }
        };

        // Rating: five stars, each worth 2 (Baloo counts half stars); for
        // videos only (Flamingo Files rates videos; the stars are hidden for
        // everything else)
        let is_video = gio::content_type_guess(Some(path.as_path()), None).0.starts_with("video/");
        self.heading(t("Rating"));
        if let Some(h) = self.0.meta_box.last_child() {
            h.set_visible(is_video);
        }
        let stars = gtk::Box::builder().spacing(2).css_classes(["rating"]).build();
        stars.update_property(&[gtk::accessible::Property::Label(t("Rating"))]);
        let rating = Rc::new(std::cell::Cell::new(m.rating));
        let buttons: Rc<RefCell<Vec<gtk::Button>>> = Rc::default();
        let paint = {
            let buttons = buttons.clone();
            move |r: u8| {
                for (i, b) in buttons.borrow().iter().enumerate() {
                    let on = (i as u8 + 1) * 2 <= r || (i as u8) * 2 + 1 == r;
                    b.set_icon_name(if on { "tuck-star-filled-symbolic" } else { "tuck-star-symbolic" });
                    if on { b.add_css_class("on") } else { b.remove_css_class("on") }
                }
            }
        };
        for n in 1..=5u8 {
            let b = gtk::Button::builder().css_classes(["flat", "star"]).tooltip_text(tr!("{} of 5", n)).build();
            b.update_property(&[gtk::accessible::Property::Label(&tr!("Rate {} of 5", n))]);
            let (path, rating, paint, report) = (path.clone(), rating.clone(), paint.clone(), report.clone());
            b.connect_clicked(move |_| {
                // Clicking the current rating clears it.
                let r = if rating.get() == n * 2 { 0 } else { n * 2 };
                rating.set(r);
                paint(r);
                report(meta::write_rating(&path, r));
            });
            stars.append(&b);
            buttons.borrow_mut().push(b);
        }
        paint(m.rating);
        stars.set_visible(is_video);
        self.0.meta_box.append(&stars);

        // Tags: chips with a remove button, and an entry to add more.
        self.heading(t("Tags"));
        let chips = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .column_spacing(6)
            .row_spacing(6)
            .max_children_per_line(8)
            .css_classes(["tag-chips"])
            .build();
        let tags = Rc::new(RefCell::new(m.tags.clone()));
        type Fill = Rc<RefCell<Option<Rc<dyn Fn()>>>>;
        let fill: Fill = Rc::default();
        {
            let (chips, tags, path, report, fill2) = (chips.clone(), tags.clone(), path.clone(), report.clone(), fill.clone());
            *fill.borrow_mut() = Some(Rc::new(move || {
                chips.remove_all();
                for t in tags.borrow().iter() {
                    let chip = gtk::Box::builder().spacing(2).css_classes(["tag-chip"]).build();
                    chip.append(&gtk::Label::new(Some(t)));
                    let x = gtk::Button::builder().icon_name("tuck-close-symbolic").css_classes(["flat", "circular"]).tooltip_text(tuck_core::i18n::t("Remove tag")).build();
                    x.update_property(&[gtk::accessible::Property::Label(&tr!("Remove tag {}", t))]);
                    let (t, tags, path, report, fill) = (t.clone(), tags.clone(), path.clone(), report.clone(), fill2.clone());
                    x.connect_clicked(move |_| {
                        tags.borrow_mut().retain(|x| *x != t);
                        report(meta::write_tags(&path, &tags.borrow()));
                        crate::search_ui::tags_changed(&path);
                        let f = fill.borrow().clone();
                        if let Some(f) = f {
                            glib::idle_add_local_once(move || f());
                        }
                    });
                    chip.append(&x);
                    chips.append(&chip);
                }
                chips.set_visible(!tags.borrow().is_empty());
            }));
        }
        let refill = fill.borrow().clone().expect("fill");
        refill();
        self.0.meta_box.append(&chips);
        let add = gtk::Entry::builder().placeholder_text(t("Add tags, separated by commas")).build();
        add.update_property(&[gtk::accessible::Property::Label(t("Add tags"))]);
        {
            let (tags, path, report) = (tags.clone(), path.clone(), report.clone());
            add.connect_activate(move |e| {
                let new = meta::parse_tags(&e.text());
                if new.is_empty() {
                    return;
                }
                tags.borrow_mut().extend(new);
                let merged = meta::parse_tags(&tags.borrow().join(","));
                *tags.borrow_mut() = merged;
                report(meta::write_tags(&path, &tags.borrow()));
                crate::search_ui::tags_changed(&path);
                e.set_text("");
                refill();
            });
        }
        self.0.meta_box.append(&add);

        // Comment: saved on Enter or when focus leaves.
        self.heading(t("Comment"));
        let comment = gtk::Entry::builder().placeholder_text(t("Add a comment")).text(&m.comment).build();
        comment.update_property(&[gtk::accessible::Property::Label(t("Comment"))]);
        let saved = Rc::new(RefCell::new(m.comment.clone()));
        let save = {
            let (path, saved, report) = (path.clone(), saved.clone(), report.clone());
            move |e: &gtk::Entry| {
                let t = e.text().trim().to_string();
                if *saved.borrow() != t {
                    report(meta::write_comment(&path, &t));
                    *saved.borrow_mut() = t;
                }
            }
        };
        let s2 = save.clone();
        comment.connect_activate(move |e| s2(e));
        let focus = gtk::EventControllerFocus::new();
        let c2 = comment.clone();
        focus.connect_leave(move |_| save(&c2));
        comment.add_controller(focus);
        self.0.meta_box.append(&comment);
        self.0.meta_box.append(&error);
    }

    /// "Git: Modified · main", when the file is in a work tree.
    fn show_git(&self, path: PathBuf) {
        let weak = Rc::downgrade(&self.0);
        let task = glib::MainContext::default().spawn_local(async move {
            let dir = if path.is_dir() { path.clone() } else { path.parent().map(Path::to_path_buf).unwrap_or_default() };
            let Ok(Some(st)) = gio::spawn_blocking(move || git::status(&dir)).await else { return };
            let Some(inner) = weak.upgrade() else { return };
            let state = st.state_of(&path);
            let text = if st.branch.is_empty() { state.label().to_string() } else { format!("{} · {}", state.label(), st.branch) };
            InfoPanel(inner).row(t("Git"), &text);
        });
        *self.0.git_task.borrow_mut() = Some(task);
    }

    fn show_item(&self, item: &FileItem) {
        let meta = item.meta().clone();
        self.0.image.set_from_gicon(&item.icon());
        crate::thumbs_ui::reset(&self.0.image);
        crate::thumbs_ui::apply(&self.0.image, item, 256);
        crate::foldericons_ui::bind_symbol(&self.0.symbol, item, 128);
        self.0.name.set_label(&item.display_name());
        self.0.kind.set_label(if meta.type_name.is_empty() { t("Unknown") } else { &meta.type_name });
        crate::foldersize::drop_owner(self.0.size_owner);
        if item.is_dir() {
            self.row(t("Contains"), t("Counting…"));
            self.count_children(item.target());
            // (Preferences › General › Folder Sizes)
            if let Some(path) = item.path().filter(|p| crate::foldersize::wanted(p)) {
                let label = self.row_label(t("Size"), t("Calculating…"));
                let weak = label.downgrade();
                let known = crate::foldersize::ask(self.0.size_owner, &path, move |b| {
                    if let Some(l) = weak.upgrade() {
                        l.set_label(&tr!("{} ({} bytes)", format::size(b), group_digits(b)));
                    }
                });
                if let Some(b) = known {
                    label.set_label(&tr!("{} ({} bytes)", format::size(b), group_digits(b)));
                }
            }
        } else {
            self.row(t("Size"), &tr!("{} ({} bytes)", format::size(meta.size), group_digits(meta.size)));
        }
        self.row(t("Modified"), &format::date_full(meta.modified));
        if let Some(c) = item.created() {
            self.row(t("Created"), &format::date_full(c));
        }
        if let Some(t) = item.link_target() {
            self.row(tuck_core::i18n::t("Link to"), &t);
        }
        if let Some(parent) = item.file().parent() {
            self.row(t("Where"), &crate::breadcrumb::place_text(&parent));
        }
    }

    fn show_many(&self, items: &[FileItem]) {
        self.0.image.set_from_gicon(&items[0].icon());
        self.0.symbol.set_visible(false);
        self.0.name.set_label(&tr!("{} items selected", items.len()));
        let dirs = items.iter().filter(|i| i.is_dir()).count();
        let files = items.len() - dirs;
        self.0.kind.set_label(&match (dirs, files) {
            (0, f) => tr!("{} files", f),
            (d, 0) => tr!("{} folders", d),
            (d, f) => tr!("{} folders, {} files", d, f),
        });
        let bytes: u64 = items.iter().filter(|i| !i.is_dir()).map(|i| i.meta().size).sum();
        let size = match (dirs, files) {
            (_, 0) => t("Folders: see Properties (Alt+Enter)").to_string(),
            (0, _) => format::size(bytes),
            _ => tr!("{} in files, plus folders", format::size(bytes)),
        };
        self.row(t("Size"), &size);
    }

    fn show_folder(&self, folder: &gio::File) {
        // (a folder with a look of its own: its picture, or its symbol)
        let own_image = folder.path().as_deref().and_then(crate::foldericons_ui::image);
        match &own_image {
            Some(p) => self.0.image.set_from_gicon(&gio::FileIcon::new(&gio::File::for_path(p))),
            None => {
                let special = folder.path().filter(|p| crate::foldericons_ui::get(p).is_none());
                self.0.image.set_from_gicon(&crate::theme_ui::file_icon("folder", true, special.as_deref()))
            }
        }
        let sym = folder.path().as_deref().and_then(crate::foldericons_ui::get);
        let plain = own_image.is_some() || sym.is_some();
        if let Some(n) = &sym {
            self.0.symbol.set_pixel_size(crate::foldericons_ui::symbol_px(n, 128));
        }
        self.0.symbol.set_icon_name(sym.as_deref());
        self.0.symbol.set_visible(sym.is_some());
        self.0.name.set_label(&crate::pane::folder_title(folder));
        self.0.kind.set_label(t("Folder"));
        let weak = Rc::downgrade(&self.0);
        let folder = folder.clone();
        let task = glib::MainContext::default().spawn_local(async move {
            let info = folder
                .query_info_future(ATTRS, gio::FileQueryInfoFlags::NONE, glib::Priority::LOW)
                .await;
            let Some(inner) = weak.upgrade() else { return };
            let panel = InfoPanel(inner);
            if let Ok(info) = info {
                if let Some(icon) = info.icon().filter(|_| !plain) {
                    panel.0.image.set_from_gicon(&icon);
                }
                if let Some(m) = info.modification_date_time() {
                    panel.row(t("Modified"), &format::date_full(m.to_unix()));
                }
            }
            // (a drive's own folder is a place, as a server is: no Where)
            if let Some(parent) = folder.parent()
                && !folder.path().is_some_and(|p| crate::breadcrumb::drive_named(&p).is_some())
            {
                panel.row(t("Where"), &crate::breadcrumb::place_text(&parent));
            }
        });
        *self.0.task.borrow_mut() = Some(task);
    }

    fn count_children(&self, dir: gio::File) {
        let weak = Rc::downgrade(&self.0);
        let task = glib::MainContext::default().spawn_local(async move {
            let mut count = 0u64;
            if let Ok(en) = dir
                .enumerate_children_future("standard::name", gio::FileQueryInfoFlags::NONE, glib::Priority::LOW)
                .await
            {
                while let Ok(batch) = en.next_files_future(1000, glib::Priority::LOW).await {
                    if batch.is_empty() {
                        break;
                    }
                    count += batch.len() as u64;
                }
            }
            let Some(inner) = weak.upgrade() else { return };
            // Replace the "Counting…" value in place (row 0, column 1).
            if let Some(v) = inner.grid.child_at(1, 0).and_downcast::<gtk::Label>() {
                v.set_label(&format::item_count(count));
            }
        });
        *self.0.task.borrow_mut() = Some(task);
    }
}

fn group_digits(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
