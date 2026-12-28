// SPDX-License-Identifier: GPL-3.0-or-later
//! Quick Look: Space previews the selected item; Space or Esc closes it;
//! arrow keys move through the folder while it stays open.
//!
//! The window is built once and reused, and shows the item's icon at once;
//! anything heavy (decoding, rendering, reading) happens on a worker thread
//! and is dropped if the user has already moved on.

use tuck_core::i18n::t;
use tuck_core::tr;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use tuck_core::preview::{self, Block, Kind, Span};
use tuck_core::format;
use sourceview5::prelude::*;

use crate::item::FileItem;

type Navigate = Rc<dyn Fn(i32) -> Option<FileItem>>;
type OpenFn = Rc<dyn Fn(FileItem, bool)>;
type ExtractFn = Rc<dyn Fn(PathBuf)>;
/// (width, height, RGBA pixels, delay in ms)
type GifFrame = (gdk::Texture, u32);

pub struct Inner {
    win: adw::Window,
    title: adw::WindowTitle,
    content: adw::Bin,
    open_btn: gtk::Button,
    open_with_btn: gtk::Button,
    extract_btn: gtk::Button,
    install_btn: gtk::Button,
    current: RefCell<Option<FileItem>>,
    generation: Cell<u64>,
    anim: RefCell<Option<glib::SourceId>>,
    media: RefCell<Option<gtk::MediaStream>>,
    navigate: RefCell<Option<Navigate>>,
    on_open: RefCell<Option<OpenFn>>,
    on_extract: RefCell<Option<ExtractFn>>,
    on_install: RefCell<Option<ExtractFn>>,
    on_hidden: RefCell<Option<Rc<dyn Fn()>>>,
}

#[derive(Clone)]
pub struct QuickLook(Rc<Inner>);

/// Run `work` on a worker thread and hand its result to `done` on the UI
/// thread, unless the preview moved on in the meantime.
fn background<T: Send + 'static>(ql: &QuickLook, work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(&QuickLook, T) + 'static) {
    let gen_ = ql.0.generation.get();
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(work());
    });
    let weak = Rc::downgrade(&ql.0);
    glib::MainContext::default().spawn_local(async move {
        let Ok(v) = rx.recv().await else { return };
        let Some(inner) = weak.upgrade() else { return };
        let ql = QuickLook(inner);
        if ql.0.generation.get() == gen_ {
            done(&ql, v);
        }
    });
}

impl QuickLook {
    pub fn new(parent: &impl IsA<gtk::Window>) -> Self {
        let title = adw::WindowTitle::new(t("Quick Look"), "");
        let open_btn = gtk::Button::builder().label(t("Open")).css_classes(["suggested-action"]).build();
        let open_with_btn = gtk::Button::builder().icon_name("tuck-more-symbolic").tooltip_text(t("Open With…")).build();
        open_with_btn.update_property(&[gtk::accessible::Property::Label(t("Open With…"))]);
        let extract_btn = gtk::Button::builder().label(t("Extract")).visible(false).build();
        let install_btn = gtk::Button::builder().label(t("Install…")).visible(false).css_classes(["suggested-action"]).build();
        let open_box = gtk::Box::builder().css_classes(["linked"]).build();
        open_box.append(&open_btn);
        open_box.append(&open_with_btn);
        let header = adw::HeaderBar::builder().title_widget(&title).build();
        header.pack_start(&open_box);
        header.pack_end(&extract_btn);
        header.pack_end(&install_btn);
        let content = adw::Bin::builder().vexpand(true).hexpand(true).css_classes(["quicklook-content"]).build();
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&header);
        tv.set_content(Some(&content));
        let win = adw::Window::builder()
            .transient_for(parent)
            .default_width(960)
            .default_height(680)
            .width_request(360)
            .height_request(300)
            .hide_on_close(true)
            .title(t("Quick Look"))
            .content(&tv)
            .build();
        // Add, don't replace: the window's default `background` class is
        // what paints it (without it the area behind the header shows the
        // desktop).
        win.add_css_class("quicklook");

        let ql = QuickLook(Rc::new(Inner {
            win,
            title,
            content,
            open_btn,
            open_with_btn,
            extract_btn,
            install_btn,
            current: RefCell::new(None),
            generation: Cell::new(0),
            anim: RefCell::new(None),
            media: RefCell::new(None),
            navigate: RefCell::new(None),
            on_open: RefCell::new(None),
            on_extract: RefCell::new(None),
            on_install: RefCell::new(None),
            on_hidden: RefCell::new(None),
        }));
        ql.wire();
        ql
    }

    pub fn connect(&self, navigate: impl Fn(i32) -> Option<FileItem> + 'static, open: impl Fn(FileItem, bool) + 'static, extract: impl Fn(PathBuf) + 'static, hidden: impl Fn() + 'static) {
        *self.0.navigate.borrow_mut() = Some(Rc::new(navigate));
        *self.0.on_open.borrow_mut() = Some(Rc::new(open));
        *self.0.on_extract.borrow_mut() = Some(Rc::new(extract));
        *self.0.on_hidden.borrow_mut() = Some(Rc::new(hidden));
    }

    pub fn set_install(&self, f: impl Fn(PathBuf) + 'static) {
        *self.0.on_install.borrow_mut() = Some(Rc::new(f));
    }

    pub fn window(&self) -> adw::Window {
        self.0.win.clone()
    }

    pub fn is_visible(&self) -> bool {
        self.0.win.is_visible()
    }

    pub fn current(&self) -> Option<FileItem> {
        self.0.current.borrow().clone()
    }

    fn wire(&self) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&self.0);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(inner) = weak.upgrade() else { return glib::Propagation::Proceed };
            let ql = QuickLook(inner);
            let mods = state & gtk::accelerator_get_default_mod_mask();
            if !mods.is_empty() {
                return glib::Propagation::Proceed;
            }
            match key {
                gdk::Key::space | gdk::Key::Escape => ql.hide(),
                gdk::Key::Left | gdk::Key::Up => ql.step(-1),
                gdk::Key::Right | gdk::Key::Down => ql.step(1),
                gdk::Key::Return | gdk::Key::KP_Enter => ql.open(false),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.0.win.add_controller(keys);

        let weak = Rc::downgrade(&self.0);
        self.0.open_btn.connect_clicked(move |_| {
            if let Some(i) = weak.upgrade() {
                QuickLook(i).open(false);
            }
        });
        let weak = Rc::downgrade(&self.0);
        self.0.open_with_btn.connect_clicked(move |_| {
            if let Some(i) = weak.upgrade() {
                QuickLook(i).open(true);
            }
        });
        let weak = Rc::downgrade(&self.0);
        self.0.extract_btn.connect_clicked(move |_| {
            let Some(i) = weak.upgrade() else { return };
            let ql = QuickLook(i);
            let path = ql.current().and_then(|c| c.path());
            let cb = ql.0.on_extract.borrow().clone();
            if let (Some(p), Some(cb)) = (path, cb) {
                ql.hide();
                cb(p);
            }
        });
        let weak = Rc::downgrade(&self.0);
        self.0.install_btn.connect_clicked(move |_| {
            let Some(i) = weak.upgrade() else { return };
            let ql = QuickLook(i);
            let path = ql.current().and_then(|c| c.path());
            let cb = ql.0.on_install.borrow().clone();
            if let (Some(p), Some(cb)) = (path, cb) {
                ql.hide();
                cb(p);
            }
        });
        let weak = Rc::downgrade(&self.0);
        self.0.win.connect_hide(move |_| {
            if let Some(i) = weak.upgrade() {
                let ql = QuickLook(i);
                ql.stop();
                let cb = ql.0.on_hidden.borrow().clone();
                if let Some(cb) = cb {
                    cb();
                }
            }
        });
    }

    fn open(&self, choose: bool) {
        let item = self.current();
        let cb = self.0.on_open.borrow().clone();
        if let (Some(item), Some(cb)) = (item, cb) {
            self.hide();
            cb(item, choose);
        }
    }

    pub(crate) fn step(&self, delta: i32) {
        let nav = self.0.navigate.borrow().clone();
        if let Some(item) = nav.and_then(|n| n(delta)) {
            self.show(&item);
        }
    }

    pub fn hide(&self) {
        self.0.win.set_visible(false);
    }

    /// Stop animations and playback, forget pending loads.
    fn stop(&self) {
        self.0.generation.set(self.0.generation.get() + 1);
        if let Some(id) = self.0.anim.borrow_mut().take() {
            id.remove();
        }
        if let Some(m) = self.0.media.borrow_mut().take() {
            m.pause();
        }
    }

    pub fn toggle(&self, item: Option<FileItem>) {
        if self.is_visible() {
            self.hide();
        } else if let Some(i) = item {
            self.show(&i);
        }
    }

    pub fn show(&self, item: &FileItem) {
        let same = self.current().as_ref() == Some(item) && self.is_visible();
        if same {
            return;
        }
        self.stop();
        *self.0.current.borrow_mut() = Some(item.clone());
        let meta = item.meta().clone();
        let path = item.path();
        let kind = match &path {
            Some(p) => preview::classify(p, &item.content_type(), item.is_dir()),
            None if item.is_dir() => Kind::Folder,
            None => Kind::Unsupported,
        };

        // Header: name, kind and size; buttons that make sense here.
        let subtitle = if item.is_dir() {
            meta.type_name.clone()
        } else {
            format!("{} · {}", if meta.type_name.is_empty() { t("File") } else { &meta.type_name }, format::size(meta.size))
        };
        self.0.title.set_title(&meta.name);
        self.0.title.set_subtitle(&subtitle);
        self.0.win.set_title(Some(&tr!("{} — Quick Look", meta.name)));
        let app = (!item.is_dir())
            .then(|| gio::AppInfo::default_for_type(&item.content_type(), false))
            .flatten()
            .map(|a| a.display_name().to_string());
        // (a font opens in Files' own preview)
        self.0.open_btn.set_label(&match app.filter(|_| kind != Kind::Font) {
            Some(a) => tr!("Open with {}", a),
            None => t("Open").into(),
        });
        self.0.open_with_btn.set_visible(!item.is_dir());
        self.0.extract_btn.set_visible(kind == Kind::Archive);
        let installable = (kind == Kind::Package && path.as_ref().is_some_and(|p| tuck_core::install::is_installable(p))) || kind == Kind::Font;
        self.0.install_btn.set_label(if kind == Kind::Font { t("Install") } else { t("Install…") });
        self.0.install_btn.set_visible(installable);

        // Show something immediately; replace it when the real preview is ready.
        self.0.content.set_child(Some(&placeholder(item, false)));
        if !self.is_visible() {
            self.0.win.present();
        }

        let Some(path) = path else { return };
        match kind {
            Kind::Image | Kind::Svg => self.image(path),
            Kind::Gif => self.gif(path),
            Kind::Video => self.media(item, true),
            Kind::Audio => self.media(item, false),
            Kind::Rendered => self.rendered(item, path),
            Kind::Pdf => self.pdf(path, item),
            Kind::Comic => self.pages(crate::pages::comic(path), t("Page"), item),
            Kind::Book => self.book(path, item),
            Kind::Text => self.text(path, item),
            Kind::Markdown => self.markdown(path),
            Kind::Archive => self.archive(path),
            Kind::Folder => self.folder(path, item),
            Kind::Font => self.font(path),
            Kind::Model if crate::addons_ui::enabled(tuck_core::addons::MODEL_VIEWER) => self.model(path),
            // With the viewer off, text formats (OBJ, glTF) still show as text.
            Kind::Model if preview::looks_like_text(&path) => self.text(path, item),
            Kind::Model | Kind::Package | Kind::Unsupported => self.0.content.set_child(Some(&placeholder(item, true))),
        }
    }

    // ------------------------------------------------------------ fonts

    fn font(&self, path: PathBuf) {
        let p = path.clone();
        background(
            self,
            move || tuck_core::fonts::faces(&p),
            move |ql, faces| {
                let Some(faces) = faces else { return };
                let body = crate::font_ui::preview_with_faces(&path, &faces, false);
                body.set_margin_top(18);
                body.set_margin_bottom(24);
                body.set_margin_start(24);
                body.set_margin_end(24);
                let scroll = gtk::ScrolledWindow::builder().child(&body).hscrollbar_policy(gtk::PolicyType::Never).build();
                ql.0.content.set_child(Some(&scroll));
            },
        );
    }

    // ------------------------------------------------------------ 3D

    fn model(&self, path: PathBuf) {
        use tuck_core::model3d;
        background(
            self,
            move || model3d::load(&path).map(model3d::Prepared::new),
            |ql, res| match res {
                Ok(p) => ql.0.content.set_child(Some(&model_view(p, false))),
                Err(e) => {
                    if let Some(i) = ql.current() {
                        let page = placeholder(&i, true);
                        if let Some(b) = page.downcast_ref::<gtk::Box>() {
                            b.append(&note(&e));
                        }
                        ql.0.content.set_child(Some(&page));
                    }
                }
            },
        );
    }

    // ------------------------------------------------------------ images

    fn image(&self, path: PathBuf) {
        background(
            self,
            // GDK's image loaders are thread-safe, so even a 50-megapixel
            // photo decodes here, not on the UI thread.
            move || image_texture(&path),
            |ql, texture| match texture {
                Some(t) => ql.0.content.set_child(Some(&picture(&t))),
                None => {
                    if let Some(i) = ql.current() {
                        let page = placeholder(&i, true);
                        if let Some(b) = page.downcast_ref::<gtk::Box>() {
                            b.append(&note(t("This image couldn't be decoded. It may be damaged, or in a format this system can't read.")));
                        }
                        ql.0.content.set_child(Some(&page));
                    }
                }
            },
        );
    }

    fn gif(&self, path: PathBuf) {
        background(
            self,
            move || gif_frames(&path),
            |ql, frames| {
                let Some(textures) = frames.filter(|f| !f.is_empty()) else { return };
                let pic = picture(&textures[0].0);
                ql.0.content.set_child(Some(&pic));
                // Respect "reduce motion": show the first frame only.
                let animations = gtk::Settings::default().is_none_or(|s| s.is_gtk_enable_animations());
                if textures.len() > 1 && animations
                    && let Ok(p) = pic.downcast::<gtk::Picture>() {
                        animate(ql, p, Rc::new(textures), 0);
                    }
            },
        );
    }

    // ------------------------------------------------------- video/audio

    fn media(&self, item: &FileItem, video: bool) {
        self.media_of(item, &item.target(), video);
    }

    /// Music played into a WAV away from the window first (video game music
    /// GStreamer can't play, MIDI: tuck_core::vgm::render, a few seconds the
    /// first time), then like any sound
    fn rendered(&self, item: &FileItem, path: PathBuf) {
        let page = placeholder(item, true);
        if let Some(b) = page.downcast_ref::<gtk::Box>() {
            b.append(&adw::Spinner::builder().width_request(32).height_request(32).margin_top(12).build());
        }
        self.0.content.set_child(Some(&page));
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(tuck_core::vgm::render(&path));
        });
        let weak = Rc::downgrade(&self.0);
        let gen_ = self.0.generation.get();
        let it = item.clone();
        glib::MainContext::default().spawn_local(async move {
            let Ok(wav) = rx.recv().await else { return };
            let Some(inner) = weak.upgrade() else { return };
            let ql = QuickLook(inner);
            if ql.0.generation.get() != gen_ {
                return;
            }
            match wav {
                Some(wav) => ql.media_of(&it, &gio::File::for_path(wav), false),
                None => {
                    let page = placeholder(&it, true);
                    if let Some(b) = page.downcast_ref::<gtk::Box>() {
                        let midi = it.path().is_some_and(|p| tuck_core::vgm::is_midi(&p));
                        b.append(&note(if midi {
                            t("This can't be played here. MIDI needs a SoundFont: installing one (soundfont-fluid, or fluid-soundfont-gm) and GStreamer's “bad” plugins usually fixes it.")
                        } else {
                            t("This music couldn't be played.")
                        }));
                    }
                    ql.0.content.set_child(Some(&page));
                }
            }
        });
    }

    /// `file` played, shown as `item` (its name and icon)
    fn media_of(&self, item: &FileItem, file: &gio::File, video: bool) {
        let media = gtk::MediaFile::for_file(file);
        media.set_loop(false);
        let stream: gtk::MediaStream = media.clone().upcast();
        sound_sync(&stream);
        let child: gtk::Widget = if video {
            let v = gtk::Video::builder().media_stream(&stream).autoplay(true).vexpand(true).hexpand(true).build();
            // autoplay only applies to files GtkVideo opens itself.
            stream.play();
            v.upcast()
        } else {
            let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(18).valign(gtk::Align::Center).halign(gtk::Align::Center).width_request(420).build();
            b.append(&music_picture(item, 160, 280));
            b.append(&gtk::Label::builder().label(item.name()).css_classes(["title-2"]).wrap(true).build());
            b.append(&crate::media_ui::controls(&stream, false));
            stream.play();
            b.upcast()
        };
        // Explain playback failures (usually missing GStreamer plugins).
        let weak = Rc::downgrade(&self.0);
        let gen_ = self.0.generation.get();
        let it = item.clone();
        stream.connect_error_notify(move |s| {
            let Some(inner) = weak.upgrade() else { return };
            let ql = QuickLook(inner);
            if ql.0.generation.get() != gen_ || s.error().is_none() {
                return;
            }
            let page = placeholder(&it, true);
            if let Some(b) = page.downcast_ref::<gtk::Box>() {
                // (video game music: GStreamer's game music decoder, in gst-plugins-bad)
                let game = it.path().is_some_and(|p| tuck_core::vgm::playable(&p) == Some(true));
                // (MIDI: GStreamer's synthesizer has no SoundFont to play it with)
                let midi = matches!(it.content_type().as_str(), "audio/midi" | "audio/x-midi");
                b.append(&note(if midi {
                    t("This can't be played here. MIDI needs a SoundFont: installing one (soundfont-fluid, or fluid-soundfont-gm) and GStreamer's “bad” plugins usually fixes it.")
                } else if game {
                    t("This can't be played here. Installing GStreamer's “bad” plugins (gst-plugins-bad, or gstreamer1.0-plugins-bad), which play SNES, NES and other game music, usually fixes it.")
                } else {
                    t("This can't be played here. Installing the GStreamer plugins for this format (for example gstreamer1.0-libav) usually fixes it.")
                }));
            }
            ql.0.content.set_child(Some(&page));
        });
        *self.0.media.borrow_mut() = Some(stream);
        self.0.content.set_child(Some(&child));
    }

    // --------------------------------------------------------------- pdf

    fn pdf(&self, path: PathBuf, item: &FileItem) {
        self.pages(crate::pages::pdf(path), t("Page"), item);
    }

    /// A PDF's or a comic's pages, all of them, drawn as they come into
    /// view (crate::pages)
    fn pages(&self, open: crate::pages::Opener, label: &'static str, item: &FileItem) {
        let gen_ = self.0.generation.get();
        let (w1, w2, w3) = (Rc::downgrade(&self.0), Rc::downgrade(&self.0), Rc::downgrade(&self.0));
        let it = item.clone();
        crate::pages::view(
            open,
            label,
            move |widget| {
                if let Some(inner) = w1.upgrade() {
                    inner.content.set_child(Some(&widget));
                }
            },
            move || {
                if let Some(inner) = w2.upgrade() {
                    inner.content.set_child(Some(&placeholder(&it, true)));
                }
            },
            move || w3.upgrade().is_some_and(|inner| inner.generation.get() == gen_),
        );
    }

    // -------------------------------------------------------------- book

    /// An e-book's text from its start (tuck_core::reader::text)
    fn book(&self, path: PathBuf, item: &FileItem) {
        let it = item.clone();
        background(self, move || tuck_core::reader::text(&path), move |ql, res| match res {
            Ok(book) => ql.0.content.set_child(Some(&crate::pages::book_view(book))),
            Err(why) => {
                let page = placeholder(&it, true);
                if let Some(b) = page.downcast_ref::<gtk::Box>() {
                    b.append(&note(crate::pages::why(why)));
                }
                ql.0.content.set_child(Some(&page));
            }
        });
    }

    // -------------------------------------------------------------- text

    fn text(&self, path: PathBuf, item: &FileItem) {
        const MAX: usize = 1024 * 1024;
        let name = item.name();
        let ct = item.content_type();
        background(
            self,
            move || preview::read_text(&path, MAX).ok(),
            move |ql, res| {
                let Some((text, cut)) = res else { return };
                let view = text_view(&text, &name, &ct, false);
                let scroll = gtk::ScrolledWindow::builder().child(&view).vexpand(true).build();
                let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
                b.append(&scroll);
                if cut {
                    b.append(&note(t("Showing the first 1 MB. Open the file to see all of it.")));
                }
                ql.0.content.set_child(Some(&b));
            },
        );
    }

    fn markdown(&self, path: PathBuf) {
        background(
            self,
            move || preview::read_text(&path, 2 * 1024 * 1024).ok().map(|(t, _)| preview::markdown(&t)),
            |ql, blocks| {
                let Some(blocks) = blocks else { return };
                let view = render_markdown(&blocks);
                let scroll = gtk::ScrolledWindow::builder().child(&view).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
                ql.0.content.set_child(Some(&scroll));
            },
        );
    }

    // ----------------------------------------------------------- archive

    fn archive(&self, path: PathBuf) {
        background(
            self,
            move || tuck_core::archive::list(&path, 2000, Duration::from_secs(3)),
            |ql, res| {
                let page = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_top(18).margin_start(24).margin_end(24).margin_bottom(18).build();
                match res {
                    Ok(l) => {
                        let mut summary = tr!("{} · {}{} · {} when extracted", l.format.map(|f| f.label()).unwrap_or("Archive"), format::item_count(l.entries.len() as u64), if l.truncated { "+" } else { "" }, format::size(l.total));
                        if l.encrypted {
                            summary.push_str(t(" · password-protected"));
                        }
                        page.append(&gtk::Label::builder().label(summary).xalign(0.0).wrap(true).css_classes(["heading"]).build());
                        if l.entries.is_empty() && l.encrypted {
                            page.append(&note(t("The file names are encrypted too. Extract it with the password to see the contents.")));
                        }
                        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
                        list.update_property(&[gtk::accessible::Property::Label(t("Archive contents"))]);
                        for e in l.entries.iter().take(1000) {
                            let icon = if e.is_dir { "tuck-folder-symbolic" } else { "tuck-file-symbolic" };
                            let row = adw::ActionRow::builder().title(glib::markup_escape_text(&e.name)).build();
                            row.add_prefix(&gtk::Image::from_icon_name(icon));
                            if !e.is_dir && e.size > 0 {
                                row.add_suffix(&gtk::Label::builder().label(format::size(e.size)).css_classes(["dim-label", "numeric"]).build());
                            }
                            list.append(&row);
                        }
                        page.append(&list);
                        if l.truncated || l.entries.len() > 1000 {
                            page.append(&note(t("Only part of the contents is listed.")));
                        }
                    }
                    Err(e) => {
                        page.append(&note(&format!("{} {}", e.message(t("This archive")), e.hint())));
                    }
                }
                let scroll = gtk::ScrolledWindow::builder().child(&page).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
                ql.0.content.set_child(Some(&scroll));
            },
        );
    }

    // ------------------------------------------------------------ folder

    fn folder(&self, path: PathBuf, item: &FileItem) {
        let it = item.clone();
        background(
            self,
            move || {
                let mut names: Vec<(String, bool)> = std::fs::read_dir(&path)
                    .map(|rd| rd.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.path().is_dir())).collect())
                    .unwrap_or_default();
                names.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| tuck_core::sort::natural_cmp(&a.0, &b.0)));
                let (bytes, _) = tuck_core::ops::measure(&path, &tuck_core::ops::Cancel::new());
                (names, bytes)
            },
            move |ql, (names, bytes)| {
                let page = placeholder(&it, false);
                if let Some(b) = page.downcast_ref::<gtk::Box>() {
                    b.append(&gtk::Label::builder().label(format!("{} · {}", format::item_count(names.len() as u64), format::size(bytes))).css_classes(["dim-label"]).build());
                    let flow = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).max_children_per_line(6).column_spacing(12).row_spacing(12).margin_top(12).build();
                    for (n, is_dir) in names.iter().take(24) {
                        let cell = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).width_request(96).build();
                        let icon = crate::theme_ui::file_icon(n, *is_dir, None);
                        cell.append(&gtk::Image::builder().gicon(&icon).pixel_size(48).build());
                        cell.append(&gtk::Label::builder().label(n).ellipsize(gtk::pango::EllipsizeMode::Middle).max_width_chars(12).css_classes(["caption"]).build());
                        flow.append(&cell);
                    }
                    b.append(&flow);
                    if names.len() > 24 {
                        b.append(&note(&tr!("…and {} more", names.len() - 24)));
                    }
                }
                let scroll = gtk::ScrolledWindow::builder().child(&page).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
                ql.0.content.set_child(Some(&scroll));
            },
        );
    }
}

/// A GIF's frames as pictures, with their delays in ms (made on the worker
/// thread that decodes them: hundreds of frames were a pause on the UI's).
fn gif_frames(path: &std::path::Path) -> Option<Vec<GifFrame>> {
    use image::AnimationDecoder;
    let f = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    let dec = image::codecs::gif::GifDecoder::new(f).ok()?;
    let mut frames = Vec::new();
    let mut bytes = 0usize;
    for fr in dec.into_frames() {
        let fr = fr.ok()?;
        let (n, d) = fr.delay().numer_denom_ms();
        let delay = n.checked_div(d).map_or(100, |v| v.max(20));
        let buf = fr.into_buffer();
        bytes += buf.len();
        let (w, h) = (buf.width(), buf.height());
        let t: gdk::Texture = gdk::MemoryTexture::new(w as i32, h as i32, gdk::MemoryFormat::R8g8b8a8, &glib::Bytes::from_owned(buf.into_raw()), (w * 4) as usize).upcast();
        frames.push((t, delay));
        // Huge animations: show what fits in memory.
        if frames.len() >= 500 || bytes > 300 * 1024 * 1024 {
            break;
        }
    }
    Some(frames)
}

fn animate(ql: &QuickLook, pic: gtk::Picture, frames: Rc<Vec<(gdk::Texture, u32)>>, i: usize) {
    let delay = frames[i].1;
    let weak = Rc::downgrade(&ql.0);
    let id = glib::timeout_add_local_once(Duration::from_millis(delay as u64), move || {
        let Some(inner) = weak.upgrade() else { return };
        let ql = QuickLook(inner);
        ql.0.anim.borrow_mut().take();
        let next = (i + 1) % frames.len();
        pic.set_paintable(Some(&frames[next].0));
        animate(&ql, pic, frames, next);
    });
    *ql.0.anim.borrow_mut() = Some(id);
}

/// A model you can turn by dragging (double-click resets the view). Each
/// frame is drawn on a worker thread; while dragging, smaller and without
/// smoothing so it keeps up, then once more in full when you let go. Left
/// alone, it turns slowly by itself.
fn model_view(model: tuck_core::model3d::Prepared, compact: bool) -> gtk::Widget {
    use std::cell::Cell;
    use std::sync::Arc;
    use tuck_core::model3d::View;
    /// How finely a frame is drawn: quick while dragging, full size while
    /// spinning, full size with smooth edges when still
    #[derive(Clone, Copy, PartialEq, PartialOrd)]
    enum Detail {
        Quick,
        Spin,
        Fine,
    }
    /// A slow turn, about 18 s a revolution, that waits this long after the
    /// last drag or double-click
    const SPIN: f32 = 0.35;
    const RESUME_US: i64 = 3_000_000;
    /// …and first goes back to the isometric view it opened with (its tilt,
    /// and the nearest turn that looks the same), easing out over this long
    const RETURN_US: i64 = 600_000;
    struct State {
        view: Cell<View>,
        start: Cell<View>,
        busy: Cell<bool>,
        again: Cell<Option<Detail>>,
        dragging: Cell<bool>,
        /// Frame-clock time of the last touch (0: never touched)
        touched: Cell<i64>,
        /// When the spin (re)started and the turn it started from (time 0:
        /// not spinning): each frame's turn comes from the clock, so the
        /// speed stays even whatever a frame takes
        spin_from: Cell<(i64, f32)>,
        /// A spin frame's size: smaller while frames take too long
        spin_px: Cell<u32>,
        /// The way back to the isometric view after a touch: when it began,
        /// from where and to where (time 0: not going back)
        back: Cell<(i64, View, View)>,
        /// Gone back since the last touch
        back_done: Cell<bool>,
    }
    let tris = model.triangles();
    let model = Arc::new(model);
    let pic = gtk::Picture::builder().can_shrink(true).content_fit(gtk::ContentFit::Contain).hexpand(true).vexpand(true).css_classes(["ql-model"]).build();
    pic.set_cursor_from_name(Some("grab"));
    pic.update_property(&[gtk::accessible::Property::Label(t("3D model preview. Drag to turn it."))]);
    let st = Rc::new(State {
        view: Cell::new(View::default()),
        start: Cell::new(View::default()),
        busy: Cell::new(false),
        again: Cell::new(None),
        dragging: Cell::new(false),
        touched: Cell::new(0),
        spin_from: Cell::new((0, 0.0)),
        spin_px: Cell::new(720),
        back: Cell::new((0, View::default(), View::default())),
        back_done: Cell::new(true),
    });
    fn draw(pic: &gtk::Picture, model: &Arc<tuck_core::model3d::Prepared>, st: &Rc<State>, detail: Detail) {
        // (Hardware Acceleration: every frame in full on the graphics card,
        // at once; the processor's way below where it can't)
        if !st.busy.get() {
            let px = 720 * pic.scale_factor().max(1) as u32;
            if let Some(rgba) = crate::hwaccel::render(model, st.view.get(), px) {
                let tex = gdk::MemoryTexture::new(px as i32, px as i32, gdk::MemoryFormat::R8g8b8a8Premultiplied, &glib::Bytes::from_owned(rgba), px as usize * 4);
                pic.set_paintable(Some(&tex));
                return;
            }
        }
        if st.busy.get() {
            // Remember the newest request; the finest one wins.
            let want = st.again.get().map_or(detail, |d| if d > detail { d } else { detail });
            st.again.set(Some(want));
            return;
        }
        st.busy.set(true);
        let (m, view) = (model.clone(), st.view.get());
        let size = match detail {
            Detail::Quick => 420,
            Detail::Spin => st.spin_px.get(),
            Detail::Fine => 720,
        };
        let px = size * pic.scale_factor().max(1) as u32;
        let aa = if detail == Detail::Fine { 2 } else { 1 };
        let (tx, rx) = async_channel::bounded(1);
        let started = std::time::Instant::now();
        std::thread::spawn(move || {
            let _ = tx.send_blocking(m.render(view, px, px, aa));
        });
        let (pic, model, st) = (pic.downgrade(), model.clone(), st.clone());
        glib::MainContext::default().spawn_local(async move {
            let Ok(rgba) = rx.recv().await else { return };
            st.busy.set(false);
            // (a spin frame slower than two screen frames: the next smaller,
            // one well inside one: larger again)
            if detail == Detail::Spin {
                let ms = started.elapsed().as_millis();
                let s = st.spin_px.get();
                st.spin_px.set(if ms > 30 { (s * 6 / 7).max(320) } else if ms < 12 { (s * 8 / 7).min(720) } else { s });
            }
            let Some(pic) = pic.upgrade() else { return };
            let tex = gdk::MemoryTexture::new(px as i32, px as i32, gdk::MemoryFormat::R8g8b8a8, &glib::Bytes::from_owned(rgba), px as usize * 4);
            pic.set_paintable(Some(&tex));
            if let Some(d) = st.again.take() {
                draw(&pic, &model, &st, d);
            }
        });
    }
    draw(&pic, &model, &st, Detail::Fine);
    // The spin: a step each frame while shown, unless held, touched in the
    // last few seconds, or motion is reduced (a frame still being drawn
    // makes the next step wait, so a heavy model turns in larger steps)
    {
        let (st, m) = (st.clone(), model.clone());
        pic.add_tick_callback(move |p, clock| {
            let now = clock.frame_time();
            let animations = gtk::Settings::default().is_none_or(|s| s.is_gtk_enable_animations());
            let resting = st.touched.get() != 0 && now - st.touched.get() < RESUME_US;
            if st.dragging.get() || resting || !animations {
                if st.spin_from.get().0 != 0 {
                    st.spin_from.set((0, 0.0));
                    // the still frame, smooth again
                    if !st.dragging.get() {
                        draw(p, &m, &st, Detail::Fine);
                    }
                }
                return glib::ControlFlow::Continue;
            }
            if st.busy.get() {
                return glib::ControlFlow::Continue;
            }
            // (after a touch: back to the isometric view first, then the spin)
            if !st.back_done.get() {
                let (t0, from, to) = st.back.get();
                if t0 == 0 {
                    let iso = View::default();
                    let turn = std::f32::consts::TAU;
                    let yaw = iso.yaw + ((from.yaw - iso.yaw) / turn).round() * turn;
                    st.back.set((now, from, View { yaw, pitch: iso.pitch }));
                    return glib::ControlFlow::Continue;
                }
                let t = ((now - t0) as f32 / RETURN_US as f32).clamp(0.0, 1.0);
                let e = 1.0 - (1.0 - t).powi(3);
                st.view.set(View { yaw: from.yaw + (to.yaw - from.yaw) * e, pitch: from.pitch + (to.pitch - from.pitch) * e });
                if t >= 1.0 {
                    st.back_done.set(true);
                    st.back.set((0, to, to));
                }
                draw(p, &m, &st, Detail::Spin);
                return glib::ControlFlow::Continue;
            }
            let v = st.view.get();
            if st.spin_from.get().0 == 0 {
                st.spin_from.set((now, v.yaw));
            }
            let (t0, yaw0) = st.spin_from.get();
            st.view.set(View { yaw: yaw0 + SPIN * (now - t0) as f32 / 1e6, ..v });
            draw(p, &m, &st, Detail::Spin);
            glib::ControlFlow::Continue
        });
    }
    let touch = |st: &State, p: &gtk::Picture| {
        st.touched.set(p.frame_clock().map_or(glib::monotonic_time(), |c| c.frame_time()).max(1));
        // (it goes back to the isometric view once the pause is over)
        st.back.set((0, st.view.get(), st.view.get()));
        st.back_done.set(false);
    };
    let drag = gtk::GestureDrag::new();
    {
        let st = st.clone();
        let p = pic.clone();
        drag.connect_drag_begin(move |_, _, _| {
            st.dragging.set(true);
            st.start.set(st.view.get());
            p.set_cursor_from_name(Some("grabbing"));
        });
    }
    {
        let (st, p, m) = (st.clone(), pic.clone(), model.clone());
        drag.connect_drag_update(move |_, dx, dy| {
            let s = st.start.get();
            st.view.set(View { yaw: s.yaw + dx as f32 * 0.01, pitch: (s.pitch + dy as f32 * 0.01).clamp(-1.55, 1.55) });
            draw(&p, &m, &st, Detail::Quick);
        });
    }
    {
        let (st, p, m) = (st.clone(), pic.clone(), model.clone());
        drag.connect_drag_end(move |_, _, _| {
            st.dragging.set(false);
            touch(&st, &p);
            p.set_cursor_from_name(Some("grab"));
            draw(&p, &m, &st, Detail::Fine);
        });
    }
    pic.add_controller(drag);
    let click = gtk::GestureClick::new();
    {
        let (st, p, m) = (st.clone(), pic.clone(), model.clone());
        click.connect_pressed(move |_, n, _, _| {
            if n == 2 {
                st.view.set(View::default());
                touch(&st, &p);
                draw(&p, &m, &st, Detail::Fine);
            }
        });
    }
    pic.add_controller(click);
    if compact {
        return pic.upcast();
    }
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).margin_top(12).margin_bottom(12).margin_start(12).margin_end(12).build();
    b.append(&pic);
    let tris = if tris == 1 { t("1 triangle").to_string() } else { tr!("{} triangles", tris) };
    b.append(&note(&tr!("Drag to turn · double-click to reset · {}", tris)));
    b.upcast()
}

/// A read-only view of `text`, highlighted as its kind, in Flamingo's
/// style (`textstyle`). `compact`: the information panel's (no line
/// numbers, smaller margins).
fn text_view(text: &str, name: &str, content_type: &str, compact: bool) -> sourceview5::View {
    let buffer = sourceview5::Buffer::new(None);
    buffer.set_text(text);
    // (highlighting a big file, or one long line, as minified code has,
    // holds the window up: those show plain)
    let light = text.len() <= 512 * 1024 && text.lines().all(|l| l.len() <= 4000);
    let lm = sourceview5::LanguageManager::default();
    if light && let Some(lang) = lm.guess_language(Some(name), Some(content_type)) {
        buffer.set_language(Some(&lang));
        buffer.set_highlight_syntax(true);
    }
    if let Some(s) = crate::textstyle::scheme() {
        buffer.set_style_scheme(Some(&s));
    }
    let view = sourceview5::View::with_buffer(&buffer);
    view.set_editable(false);
    view.set_cursor_visible(false);
    view.set_monospace(true);
    view.set_show_line_numbers(!compact);
    let m = if compact { 8 } else { 12 };
    view.set_top_margin(m);
    view.set_bottom_margin(m);
    view.set_left_margin(8);
    view.set_right_margin(if compact { 8 } else { 0 });
    if compact {
        view.add_css_class("info-text");
    }
    view.upcast_ref::<gtk::Widget>().update_property(&[gtk::accessible::Property::Label(&tr!("Contents of {}", name))]);
    view
}

// ------------------------------------------------- the information panel

/// What the information panel shows in place of the icon: Quick Look's
/// preview, sized for the panel, for the kinds it draws as a picture
/// (images, GIFs, PDFs' first page, 3D models, video, audio, and the
/// start of a text file). False for
/// other kinds, which keep their icon. `ready` gets the preview once it is
/// loaded (with the media stream to pause when it goes), on the UI thread.
pub fn panel_preview(item: &FileItem, ready: impl FnOnce(gtk::Widget, Option<gtk::MediaStream>) + 'static) -> bool {
    let Some(path) = item.path().filter(|_| !item.is_dir()) else { return false };
    let kind = preview::classify(&path, &item.content_type(), false);
    let later = |work: Box<dyn FnOnce() -> Option<PanelLoad> + Send>, ready: Box<dyn FnOnce(gtk::Widget, Option<gtk::MediaStream>)>| {
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(work());
        });
        glib::MainContext::default().spawn_local(async move {
            if let Ok(Some(load)) = rx.recv().await {
                ready(load.widget(), None);
            }
        });
    };
    match kind {
        Kind::Image | Kind::Svg => later(Box::new(move || image_texture(&path).map(PanelLoad::Texture)), Box::new(ready)),
        Kind::Pdf => later(
            Box::new(move || crate::pdf::render(&path, 0, 600).map(|p| PanelLoad::Page(p.texture()))),
            Box::new(ready),
        ),
        Kind::Gif => later(Box::new(move || gif_frames(&path).filter(|f| !f.is_empty()).map(PanelLoad::Frames)), Box::new(ready)),
        // (a book's or a comic's cover)
        Kind::Book | Kind::Comic => later(Box::new(move || crate::pages::cover(&path).map(PanelLoad::Page)), Box::new(ready)),
        Kind::Font => later(Box::new(move || tuck_core::fonts::faces(&path).map(|f| PanelLoad::Font(path, f))), Box::new(ready)),
        Kind::Model if crate::addons_ui::enabled(tuck_core::addons::MODEL_VIEWER) => later(
            Box::new(move || tuck_core::model3d::load(&path).ok().map(|m| PanelLoad::Model(tuck_core::model3d::Prepared::new(m)))),
            Box::new(ready),
        ),
        Kind::Video => {
            // (a moving picture: muted and looping; its controls unmute it)
            let media = gtk::MediaFile::for_file(&item.target());
            media.set_loop(true);
            media.set_muted(true);
            let stream: gtk::MediaStream = media.upcast();
            sound_sync(&stream);
            // (as tall as its shape needs at the panel's width, as a
            // picture is, up to the preview's height: no black bars over and
            // under it. It took the preview's whole height before, and was
            // letterboxed: 2026-12-13)
            // Drawn as a picture is (a media stream is a paintable), so it
            // is sized as one: the panel's whole width, as tall as its
            // shape needs (it was a GtkVideo in a frame of its shape, which
            // asked for less and left it small: 2026-12-14), with the
            // controls over its foot while the pointer is on it
            let pic = gtk::Picture::builder()
                .paintable(&stream)
                .can_shrink(true)
                .content_fit(gtk::ContentFit::Contain)
                .css_classes(["info-video"])
                .build();
            let controls = crate::media_ui::controls(&stream, true);
            controls.set_margin_start(8);
            controls.set_margin_end(8);
            controls.set_margin_bottom(8);
            let reveal = gtk::Revealer::builder()
                .transition_type(gtk::RevealerTransitionType::Crossfade)
                .valign(gtk::Align::End)
                .child(&controls)
                .build();
            let frame = gtk::Overlay::builder().child(&pic).build();
            frame.add_overlay(&reveal);
            let motion = gtk::EventControllerMotion::new();
            let r = reveal.clone();
            motion.connect_enter(move |_, _, _| r.set_reveal_child(true));
            let r = reveal.clone();
            motion.connect_leave(move |_| r.set_reveal_child(false));
            frame.add_controller(motion);
            if gtk::Settings::default().is_none_or(|s| s.is_gtk_enable_animations()) {
                stream.play();
            }
            ready(frame.upcast(), Some(stream));
        }
        Kind::Text | Kind::Markdown => {
            let (name, ct) = (item.name(), item.content_type());
            let (tx, rx) = async_channel::bounded(1);
            std::thread::spawn(move || {
                let _ = tx.send_blocking(preview::read_text(&path, 64 * 1024).ok());
            });
            glib::MainContext::default().spawn_local(async move {
                if let Ok(Some((text, _))) = rx.recv().await {
                    let view = text_view(&text, &name, &ct, true);
                    // ("panel-fill": the preview's whole height, scrolled)
                    let scroll = gtk::ScrolledWindow::builder().child(&view).hscrollbar_policy(gtk::PolicyType::Automatic).css_classes(["panel-fill", "info-text-frame"]).build();
                    ready(scroll.upcast(), None);
                }
            });
        }
        Kind::Audio => {
            // (plays only when asked)
            let stream: gtk::MediaStream = gtk::MediaFile::for_file(&item.target()).upcast();
            sound_sync(&stream);
            let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).build();
            let pic = music_picture(item, 128, 200);
            pic.add_css_class("info-icon");
            b.append(&pic);
            b.append(&crate::media_ui::controls(&stream, false));
            ready(b.upcast(), Some(stream));
        }
        Kind::Rendered => {
            // (played into a WAV first, away from the window: the icon until then)
            let (tx, rx) = async_channel::bounded(1);
            std::thread::spawn(move || {
                let _ = tx.send_blocking(tuck_core::vgm::render(&path));
            });
            let icon = item.icon();
            glib::MainContext::default().spawn_local(async move {
                let Ok(Some(wav)) = rx.recv().await else { return };
                let stream: gtk::MediaStream = gtk::MediaFile::for_file(&gio::File::for_path(wav)).upcast();
                sound_sync(&stream);
                let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).build();
                b.append(&gtk::Image::builder().gicon(&icon).pixel_size(128).css_classes(["info-icon"]).build());
                b.append(&crate::media_ui::controls(&stream, false));
                ready(b.upcast(), Some(stream));
            });
        }
        _ => return false,
    }
    true
}


/// Tell the sound server the stream's volume and mute once it plays. The
/// sound server (PipeWire's stream restore) gives a new stream the volume
/// and mute this app's last one had: after a muted video preview, the next
/// sound started muted, while GTK, thinking it was not, sent nothing until
/// the volume was moved. So both are sent again, changed and put back
/// (GTK only sends a change), as each stream is ready and starts.
fn sound_sync(stream: &gtk::MediaStream) {
    let push = |s: &gtk::MediaStream| {
        let (v, m) = (s.volume(), s.is_muted());
        s.set_muted(!m);
        s.set_muted(m);
        s.set_volume(if v > 0.5 { v - 0.01 } else { v + 0.01 });
        s.set_volume(v);
    };
    stream.connect_prepared_notify(move |s| {
        if s.is_prepared() {
            push(s);
        }
    });
    let once = Cell::new(false);
    stream.connect_playing_notify(move |s| {
        if s.is_playing() && !once.replace(true) {
            // (the sound server's stream exists by now)
            let s = s.clone();
            glib::timeout_add_local_once(Duration::from_millis(150), move || push(&s));
        }
    });
}

/// A picture as GDK reads it, or a Photoshop document's merged picture
/// (tuck_core::psd; GDK has no reader for them), up to 2048 px across
fn image_texture(path: &std::path::Path) -> Option<gdk::Texture> {
    gdk::Texture::from_filename(path).ok().or_else(|| {
        let mut head = [0u8; 6];
        use std::io::Read;
        std::fs::File::open(path).ok()?.read_exact(&mut head).ok()?;
        if !tuck_core::psd::is_psd(&head) {
            return None;
        }
        let (w, h, px) = tuck_core::psd::thumbnail(path, 2048)?;
        let bytes = glib::Bytes::from_owned(px);
        Some(gdk::MemoryTexture::new(w as i32, h as i32, gdk::MemoryFormat::R8g8b8a8, &bytes, w as usize * 4).upcast())
    })
}

enum PanelLoad {
    Texture(gdk::Texture),
    Page(gdk::Texture),
    Frames(Vec<GifFrame>),
    Model(tuck_core::model3d::Prepared),
    Font(PathBuf, Vec<tuck_core::fonts::Face>),
}

impl PanelLoad {
    fn widget(self) -> gtk::Widget {
        let pic = |t: &gdk::Texture| {
            let p = gtk::Picture::for_paintable(t);
            p.set_can_shrink(true);
            p.set_content_fit(gtk::ContentFit::Contain);
            p
        };
        match self {
            PanelLoad::Texture(t) => pic(&t).upcast(),
            PanelLoad::Page(t) => {
                let p = pic(&t);
                p.add_css_class("pdf-page");
                p.upcast()
            }
            PanelLoad::Frames(textures) => {
                let p = pic(&textures[0].0);
                if textures.len() > 1 && gtk::Settings::default().is_none_or(|s| s.is_gtk_enable_animations()) {
                    play_frames(p.downgrade(), Rc::new(textures), 0);
                }
                p.upcast()
            }
            PanelLoad::Font(path, faces) => {
                // ("panel-fill": the preview's whole height, scrolled)
                let body = crate::font_ui::preview_with_faces(&path, &faces, true);
                body.set_margin_top(6);
                body.set_margin_bottom(6);
                gtk::ScrolledWindow::builder().child(&body).hscrollbar_policy(gtk::PolicyType::Never).css_classes(["panel-fill"]).build().upcast()
            }
            PanelLoad::Model(m) => {
                let w = model_view(m, true);
                w.set_vexpand(false);
                w.add_css_class("panel-fill");
                w
            }
        }
    }
}

/// A GIF's frames, for as long as the picture lives.
fn play_frames(pic: glib::WeakRef<gtk::Picture>, frames: Rc<Vec<(gdk::Texture, u32)>>, i: usize) {
    glib::timeout_add_local_once(Duration::from_millis(frames[i].1 as u64), move || {
        let Some(p) = pic.upgrade() else { return };
        let next = (i + 1) % frames.len();
        p.set_paintable(Some(&frames[next].0));
        play_frames(pic, frames, next);
    });
}

fn picture(t: &gdk::Texture) -> gtk::Widget {
    let pic = gtk::Picture::for_paintable(t);
    pic.set_can_shrink(true);
    pic.set_content_fit(gtk::ContentFit::Contain);
    pic.set_margin_top(12);
    pic.set_margin_bottom(12);
    pic.set_margin_start(12);
    pic.set_margin_end(12);
    pic.add_css_class("ql-picture");
    pic.upcast()
}

fn note(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text).wrap(true).justify(gtk::Justification::Center).css_classes(["dim-label", "ql-note"]).margin_top(6).margin_bottom(6).build()
}

/// Large icon with the item's details: the instant placeholder, and the
/// final preview for types we can't show (with `details`).
/// A sound file's picture: its icon (`icon` px), swapped for its cover art
/// (`cover` px tall at most) once that is found, away from the window
/// (tuck_core::media::cover_art: inside the file, else its folder's)
fn music_picture(item: &FileItem, icon: i32, cover: i32) -> gtk::Widget {
    let stack = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).halign(gtk::Align::Center).build();
    stack.add_named(&gtk::Image::builder().gicon(&item.icon()).pixel_size(icon).build(), Some("icon"));
    let Some(path) = item.path() else { return stack.upcast() };
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(tuck_core::media::cover_art(&path));
    });
    let s = stack.clone();
    glib::MainContext::default().spawn_local(async move {
        let Ok(Some(art)) = rx.recv().await else { return };
        let Ok(texture) = gtk::gdk::Texture::from_filename(&art) else { return };
        // (its own shape, at most `cover` px on its longer side)
        let (w, h) = (texture.width().max(1) as f64, texture.height().max(1) as f64);
        let k = cover as f64 / w.max(h);
        let pic = gtk::Picture::builder()
            .paintable(&texture)
            .content_fit(gtk::ContentFit::Contain)
            .width_request((w * k).round() as i32)
            .height_request((h * k).round() as i32)
            .css_classes(["music-cover"])
            .build();
        s.add_named(&pic, Some("cover"));
        s.set_visible_child_name("cover");
    });
    stack.upcast()
}

fn placeholder(item: &FileItem, details: bool) -> gtk::Widget {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(10).valign(gtk::Align::Center).halign(gtk::Align::Center).margin_top(24).margin_bottom(24).margin_start(24).margin_end(24).build();
    let img = gtk::Image::builder().gicon(&item.icon()).pixel_size(192).build();
    crate::thumbs_ui::apply(&img, item, 512);
    b.append(&img);
    if details {
        let meta = item.meta().clone();
        b.append(&gtk::Label::builder().label(&meta.name).wrap(true).justify(gtk::Justification::Center).css_classes(["title-2"]).build());
        b.append(&gtk::Label::builder().label(if meta.type_name.is_empty() { t("Unknown kind").into() } else { meta.type_name.clone() }).css_classes(["dim-label"]).build());
        let grid = gtk::Grid::builder().row_spacing(6).column_spacing(16).halign(gtk::Align::Center).margin_top(12).build();
        let mut rows: Vec<(&str, String)> = Vec::new();
        if !item.is_dir() {
            rows.push((t("Size"), format::size(meta.size)));
        }
        rows.push((t("Modified"), format::date_full(meta.modified)));
        if let Some(p) = item.file().parent() {
            rows.push((t("Where"), crate::address::text(&p)));
        }
        for (r, (k, v)) in rows.into_iter().enumerate() {
            grid.attach(&gtk::Label::builder().label(k).xalign(1.0).css_classes(["dim-label"]).build(), 0, r as i32, 1, 1);
            grid.attach(&gtk::Label::builder().label(v).xalign(0.0).selectable(true).wrap(true).build(), 1, r as i32, 1, 1);
        }
        b.append(&grid);
    }
    b.upcast()
}

/// Render Markdown blocks into a read-only TextView.
fn render_markdown(blocks: &[Block]) -> gtk::TextView {
    let buf = gtk::TextBuffer::new(None);
    let table = buf.tag_table();
    let tag = |name: &str, f: &dyn Fn(&gtk::TextTag)| {
        let t = gtk::TextTag::new(Some(name));
        f(&t);
        table.add(&t);
    };
    for (lvl, scale) in [(1, 1.9), (2, 1.5), (3, 1.25), (4, 1.1), (5, 1.0), (6, 0.95)] {
        tag(&format!("h{lvl}"), &|t| {
            t.set_scale(scale);
            t.set_weight(800);
            t.set_pixels_above_lines(if lvl <= 2 { 14 } else { 8 });
            t.set_pixels_below_lines(6);
        });
    }
    tag("bold", &|t| t.set_weight(700));
    tag("italic", &|t| t.set_style(gtk::pango::Style::Italic));
    tag("strike", &|t| t.set_strikethrough(true));
    tag("code", &|t| {
        t.set_family(Some("monospace"));
        t.set_background_rgba(Some(&gdk::RGBA::new(0.5, 0.5, 0.5, 0.15)));
    });
    tag("link", &|t| {
        t.set_underline(gtk::pango::Underline::Single);
        t.set_foreground(Some("#3584e4"));
    });
    tag("para", &|t| t.set_pixels_below_lines(8));
    tag("quote", &|t| {
        t.set_left_margin(36);
        t.set_style(gtk::pango::Style::Italic);
        t.set_foreground_rgba(Some(&gdk::RGBA::new(0.5, 0.5, 0.5, 1.0)));
    });
    tag("codeblock", &|t| {
        t.set_family(Some("monospace"));
        t.set_paragraph_background_rgba(Some(&gdk::RGBA::new(0.5, 0.5, 0.5, 0.12)));
        t.set_left_margin(48);
        t.set_pixels_above_lines(2);
    });
    tag("rule", &|t| {
        t.set_foreground_rgba(Some(&gdk::RGBA::new(0.5, 0.5, 0.5, 0.6)));
        t.set_justification(gtk::Justification::Center);
    });
    tag("table", &|t| t.set_family(Some("monospace")));
    for d in 0..6 {
        tag(&format!("indent{d}"), &|t| {
            t.set_left_margin(54 + 24 * d);
            t.set_indent(-18);
        });
    }

    let put_spans = |spans: &[Span], extra: &[&str]| {
        for s in spans {
            let mut tags: Vec<&str> = extra.to_vec();
            if s.bold {
                tags.push("bold");
            }
            if s.italic {
                tags.push("italic");
            }
            if s.strike {
                tags.push("strike");
            }
            if s.code {
                tags.push("code");
            }
            if s.link.is_some() {
                tags.push("link");
            }
            let mut end = buf.end_iter();
            buf.insert_with_tags_by_name(&mut end, &s.text, &tags);
        }
    };
    let nl = |extra: &[&str]| {
        let mut end = buf.end_iter();
        buf.insert_with_tags_by_name(&mut end, "\n", extra);
    };
    for b in blocks {
        match b {
            Block::Heading(l, s) => {
                let t = format!("h{l}");
                put_spans(s, &[&t]);
                nl(&[&t]);
            }
            Block::Paragraph(s) => {
                put_spans(s, &["para"]);
                nl(&["para"]);
            }
            Block::ListItem(depth, bullet, s) => {
                let t = format!("indent{}", (*depth).min(5));
                let mut end = buf.end_iter();
                buf.insert_with_tags_by_name(&mut end, &format!("{} ", bullet), &[&t]);
                put_spans(s, &[&t]);
                nl(&[&t]);
            }
            Block::Quote(s) => {
                put_spans(s, &["quote"]);
                nl(&["quote", "para"]);
            }
            Block::Code(_, code) => {
                let mut end = buf.end_iter();
                buf.insert_with_tags_by_name(&mut end, &format!("{code}\n"), &["codeblock"]);
                nl(&["para"]);
            }
            Block::Rule => {
                let mut end = buf.end_iter();
                buf.insert_with_tags_by_name(&mut end, "────────────────────\n", &["rule"]);
            }
            Block::Table(rows) => {
                // Aligned monospace columns.
                let cells: Vec<Vec<String>> = rows.iter().map(|r| r.iter().map(|c| c.iter().map(|s| s.text.as_str()).collect()).collect()).collect();
                let cols = cells.iter().map(Vec::len).max().unwrap_or(0);
                let widths: Vec<usize> = (0..cols).map(|i| cells.iter().filter_map(|r| r.get(i)).map(|c| c.chars().count()).max().unwrap_or(0)).collect();
                for (ri, r) in cells.iter().enumerate() {
                    let line: Vec<String> = (0..cols).map(|i| format!("{:<w$}", r.get(i).map(String::as_str).unwrap_or(""), w = widths[i])).collect();
                    let mut end = buf.end_iter();
                    let tags: &[&str] = if ri == 0 { &["table", "bold"] } else { &["table"] };
                    buf.insert_with_tags_by_name(&mut end, &format!("{}\n", line.join("   ")), tags);
                }
                nl(&["para"]);
            }
        }
    }
    let view = gtk::TextView::builder()
        .buffer(&buf)
        .editable(false)
        .cursor_visible(false)
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(24)
        .bottom_margin(24)
        .left_margin(36)
        .right_margin(36)
        .css_classes(["ql-markdown"])
        .build();
    view.update_property(&[gtk::accessible::Property::Label(t("Document preview"))]);
    view
}
