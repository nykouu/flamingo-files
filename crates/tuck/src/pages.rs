// SPDX-License-Identifier: GPL-3.0-or-later
//! Quick Look's page views: a PDF's or a comic's pages, all of them, drawn
//! as they scroll into view and let go once far from it (so a long document
//! costs a few pages' memory, not all of them), with "Page 3 of 120" over
//! them; and an e-book's text, set as headings, paragraphs and pictures.

use tuck_core::i18n::t;
use tuck_core::tr;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;

use adw::prelude::*;
use gtk::{gdk, glib};
use tuck_core::reader::{self, Block, BookText, Style};

/// Pages drawn on either side of those in view
const AHEAD: usize = 2;
/// Pages kept drawn on either side of those in view before they are let go
const KEEP: usize = 6;

/// Pixels drawn, one page
pub enum Raster {
    /// Cairo's (premultiplied BGRA)
    Pdf(crate::pdf::Page),
    /// Straight RGBA
    Rgba { width: i32, height: i32, data: Vec<u8> },
}

impl Raster {
    fn texture(self) -> gdk::Texture {
        match self {
            Raster::Pdf(p) => p.texture(),
            Raster::Rgba { width, height, data } => {
                let bytes = glib::Bytes::from_owned(data);
                gdk::MemoryTexture::new(width, height, gdk::MemoryFormat::R8g8b8a8, &bytes, width as usize * 4).upcast()
            }
        }
    }
}

/// Where pages come from. Used on one worker thread only (Poppler's
/// documents stay on the thread that opened them).
pub trait Source {
    fn count(&self) -> usize;
    /// Each page's width over its height
    fn shapes(&mut self) -> Vec<f64>;
    /// Page `i`, `width` pixels wide
    fn draw(&mut self, i: usize, width: u32) -> Option<Raster>;
}

pub type Opener = Box<dyn FnOnce() -> Option<Box<dyn Source>> + Send>;

// ------------------------------------------------------------- sources

struct PdfSource(poppler::Document);

impl Source for PdfSource {
    fn count(&self) -> usize {
        self.0.n_pages().max(0) as usize
    }

    fn shapes(&mut self) -> Vec<f64> {
        (0..self.count())
            .map(|i| self.0.page(i as i32).map(|p| p.size()).filter(|(w, h)| *w > 0.0 && *h > 0.0).map(|(w, h)| w / h).unwrap_or(1.0 / 1.414))
            .collect()
    }

    fn draw(&mut self, i: usize, width: u32) -> Option<Raster> {
        crate::pdf::render_page(&self.0.page(i as i32)?, width).map(Raster::Pdf)
    }
}

pub fn pdf(path: PathBuf) -> Opener {
    Box::new(move || {
        let doc = poppler::Document::from_file(&tuck_core::thumbs::uri_for(&path), None).ok()?;
        Some(Box::new(PdfSource(doc)) as Box<dyn Source>)
    })
}

struct ComicSource(reader::comic::Comic);

impl Source for ComicSource {
    fn count(&self) -> usize {
        self.0.len()
    }

    fn shapes(&mut self) -> Vec<f64> {
        // (the first page's shape for all: reading each page's size would
        // mean reading the whole comic; a page of another shape takes its
        // own once drawn)
        let shape = self
            .0
            .page(0)
            .and_then(|b| image::ImageReader::new(std::io::Cursor::new(b)).with_guessed_format().ok()?.into_dimensions().ok())
            .filter(|(w, h)| *w > 0 && *h > 0)
            .map(|(w, h)| w as f64 / h as f64)
            .unwrap_or(2.0 / 3.0);
        vec![shape; self.count()]
    }

    fn draw(&mut self, i: usize, width: u32) -> Option<Raster> {
        let img = image::load_from_memory(&self.0.page(i)?).ok()?;
        let img = if img.width() > width { img.resize(width, u32::MAX, image::imageops::FilterType::Triangle) } else { img };
        let rgba = img.to_rgba8();
        Some(Raster::Rgba { width: rgba.width() as i32, height: rgba.height() as i32, data: rgba.into_raw() })
    }
}

pub fn comic(path: PathBuf) -> Opener {
    Box::new(move || reader::comic::Comic::open(&path).filter(|c| !c.is_empty()).map(|c| Box::new(ComicSource(c)) as Box<dyn Source>))
}

// ---------------------------------------------------------------- view

enum Msg {
    Start(Vec<f64>),
    Page(usize, u32, Raster),
    Failed,
}

struct View {
    scroll: gtk::ScrolledWindow,
    pics: Vec<gtk::Picture>,
    /// Each page's shape: as guessed, then as drawn
    shapes: RefCell<Vec<f64>>,
    /// The width each page is drawn at (0: not drawn)
    drawn: RefCell<Vec<u32>>,
    /// What has been asked of the worker, not yet back
    asked: RefCell<Vec<u32>>,
    tx: mpsc::Sender<Vec<(usize, u32)>>,
    counter: gtk::Label,
    shown: Cell<usize>,
    /// The width the pages' heights were set for
    laid: Cell<i32>,
    /// The scroll position and length last seen, and how many frames are
    /// still to look again (a scroll is laid out a frame later)
    seen: Cell<(f64, f64)>,
    pending: Cell<u8>,
}

/// An empty page of page `i`'s shape, until it is drawn
fn blank(shape: f64) -> gdk::Paintable {
    gdk::Paintable::new_empty(1000, (1000.0 / shape.max(0.05)).round() as i32)
}

/// The room the pages' column leaves on its sides
const SIDES: i32 = 36;

impl View {
    /// Each page as tall as its shape asks at the view's width (an empty
    /// picture asks for no height of its own)
    fn lay_out(&self) {
        let width = (self.scroll.width() - SIDES).max(1);
        if self.laid.replace(width) == width {
            return;
        }
        for (p, s) in self.pics.iter().zip(self.shapes.borrow().iter()) {
            p.set_size_request(-1, (width as f64 / s.max(0.05)).round() as i32);
        }
    }

    fn set_shape(&self, i: usize, shape: f64) {
        self.shapes.borrow_mut()[i] = shape;
        let width = self.laid.get().max(1);
        self.pics[i].set_size_request(-1, (width as f64 / shape.max(0.05)).round() as i32);
    }

    /// The pages in view now, first to last
    fn in_view(&self) -> Option<(usize, usize)> {
        let h = self.scroll.height() as f32;
        let mut first = None;
        let mut last = None;
        for (i, p) in self.pics.iter().enumerate() {
            let Some(b) = p.compute_bounds(&self.scroll) else { continue };
            if b.y() + b.height() < 0.0 {
                continue;
            }
            if b.y() > h {
                break;
            }
            first.get_or_insert(i);
            last = Some(i);
        }
        Some((first?, last?))
    }

    fn update(&self) {
        let Some((first, last)) = self.in_view() else { return };
        // (the page in the middle of the view, for the counter)
        let mid = (first + last) / 2;
        if self.shown.get() != mid || self.counter.label().is_empty() {
            self.shown.set(mid);
            self.counter.set_label(&tr!("Page {} of {}", mid + 1, self.pics.len()));
        }
        let scale = self.scroll.scale_factor().max(1) as u32;
        let width = ((self.scroll.width().max(200) as u32 * scale).div_ceil(256) * 256).clamp(256, 2560);
        let mut drawn = self.drawn.borrow_mut();
        let mut asked = self.asked.borrow_mut();
        // (far pages let go)
        for i in 0..self.pics.len() {
            if (i + KEEP < first || i > last + KEEP) && drawn[i] > 0 {
                self.pics[i].set_paintable(Some(&blank(self.shapes.borrow()[i])));
                drawn[i] = 0;
            }
        }
        // (near ones asked for, those in view first)
        let from = first.saturating_sub(AHEAD);
        let to = (last + AHEAD).min(self.pics.len() - 1);
        let mut want: Vec<usize> = (from..=to).filter(|&i| drawn[i] < width * 3 / 4 && asked[i] < width * 3 / 4).collect();
        want.sort_by_key(|&i| if i < first { first - i + last - first } else if i > last { i - last + last - first } else { 0 });
        if want.is_empty() {
            return;
        }
        for &i in &want {
            asked[i] = width;
        }
        let _ = self.tx.send(want.into_iter().map(|i| (i, width)).collect());
    }
}

/// The worker: opens the source, says each page's shape, then draws what it
/// is asked, newest asks first
fn work(open: Opener, rx: mpsc::Receiver<Vec<(usize, u32)>>, out: async_channel::Sender<Msg>) {
    let Some(mut src) = open() else {
        let _ = out.send_blocking(Msg::Failed);
        return;
    };
    if src.count() == 0 || out.send_blocking(Msg::Start(src.shapes())).is_err() {
        return;
    }
    let mut queue: Vec<(usize, u32)> = Vec::new();
    // (newer asks go first; older ones after, as the view still counts on
    // them)
    let add = |queue: &mut Vec<(usize, u32)>, new: Vec<(usize, u32)>| {
        queue.retain(|(i, _)| !new.iter().any(|(j, _)| j == i));
        queue.splice(0..0, new);
    };
    loop {
        if queue.is_empty() {
            match rx.recv() {
                Ok(m) => add(&mut queue, m),
                Err(_) => return,
            }
        }
        while let Ok(m) = rx.try_recv() {
            add(&mut queue, m);
        }
        if queue.is_empty() {
            continue;
        }
        let (i, width) = queue.remove(0);
        match src.draw(i, width) {
            Some(r) => {
                if out.send_blocking(Msg::Page(i, width, r)).is_err() {
                    return;
                }
            }
            None => continue,
        }
    }
}

/// Show `open`'s pages: `ready` gets the view once the pages are known,
/// `failed` runs if there are none; `alive` says whether this preview is
/// still the one wanted
pub fn view(open: Opener, label: &'static str, ready: impl FnOnce(gtk::Widget) + 'static, failed: impl FnOnce() + 'static, alive: impl Fn() -> bool + 'static) {
    let (tx, rx) = mpsc::channel::<Vec<(usize, u32)>>();
    let (out, inbox) = async_channel::unbounded::<Msg>();
    std::thread::spawn(move || work(open, rx, out));
    glib::MainContext::default().spawn_local(async move {
        let mut ready = Some(ready);
        let mut failed = Some(failed);
        let mut view: Option<Rc<View>> = None;
        while let Ok(msg) = inbox.recv().await {
            if !alive() {
                return;
            }
            match msg {
                Msg::Failed => {
                    if let Some(f) = failed.take() {
                        f();
                    }
                    return;
                }
                Msg::Start(shapes) => {
                    let col = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(18).margin_top(18).margin_bottom(18).margin_start(18).margin_end(18).build();
                    let pics: Vec<gtk::Picture> = shapes
                        .iter()
                        .enumerate()
                        .map(|(i, s)| {
                            let p = gtk::Picture::for_paintable(&blank(*s));
                            p.set_can_shrink(true);
                            p.set_content_fit(gtk::ContentFit::Contain);
                            p.add_css_class("pdf-page");
                            p.update_property(&[gtk::accessible::Property::Label(&tr!("{} {} of {}", label, i + 1, shapes.len()))]);
                            col.append(&p);
                            p
                        })
                        .collect();
                    let scroll = gtk::ScrolledWindow::builder().child(&col).hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).build();
                    let counter = gtk::Label::builder().halign(gtk::Align::Center).valign(gtk::Align::End).css_classes(["osd", "page-counter", "numeric"]).can_target(false).build();
                    let overlay = gtk::Overlay::builder().child(&scroll).build();
                    overlay.add_overlay(&counter);
                    let n = pics.len();
                    let v = Rc::new(View {
                        scroll: scroll.clone(),
                        pics,
                        shapes: RefCell::new(shapes),
                        drawn: RefCell::new(vec![0; n]),
                        asked: RefCell::new(vec![0; n]),
                        tx: tx.clone(),
                        counter,
                        shown: Cell::new(usize::MAX),
                        laid: Cell::new(0),
                        seen: Cell::new((-1.0, -1.0)),
                        pending: Cell::new(2),
                    });
                    // (once a frame: the heights follow the view's width, and
                    // what is in view is looked at again once it has moved,
                    // after it is laid out)
                    let w = Rc::downgrade(&v);
                    scroll.add_tick_callback(move |s, _| {
                        let Some(v) = w.upgrade() else { return glib::ControlFlow::Break };
                        if s.width() - SIDES != v.laid.get() {
                            v.lay_out();
                            v.pending.set(2);
                        }
                        let adj = s.vadjustment();
                        let now = (adj.value(), adj.upper());
                        if v.seen.replace(now) != now {
                            v.pending.set(2);
                        }
                        if v.pending.get() > 0 {
                            v.pending.set(v.pending.get() - 1);
                            v.update();
                        }
                        glib::ControlFlow::Continue
                    });
                    if let Some(f) = ready.take() {
                        f(overlay.upcast());
                    }
                    view = Some(v);
                }
                Msg::Page(i, width, raster) => {
                    let Some(v) = &view else { continue };
                    if v.asked.borrow()[i] == width {
                        v.asked.borrow_mut()[i] = 0;
                    }
                    // (a page let go while it was being drawn stays so)
                    let near = v.in_view().is_none_or(|(f, l)| i + KEEP >= f && i <= l + KEEP);
                    if near {
                        let tex = raster.texture();
                        let shape = tex.width() as f64 / tex.height().max(1) as f64;
                        if (shape - v.shapes.borrow()[i]).abs() > 0.01 {
                            v.set_shape(i, shape);
                        }
                        v.pics[i].set_paintable(Some(&tex));
                        v.drawn.borrow_mut()[i] = width;
                    }
                }
            }
        }
    });
}

// ---------------------------------------------------------------- books

/// Why a book's text could not be shown, in words
pub fn why(w: reader::Why) -> &'static str {
    match w {
        reader::Why::Protected => t("This book is locked to a store’s reader (DRM), so its text can’t be shown."),
        reader::Why::Unreadable => t("This book’s text can’t be read."),
    }
}

/// A book's text, set to read: headings, paragraphs, quotes, list items,
/// pictures, centred lines and rules
pub fn book_view(book: BookText) -> gtk::Widget {
    let buf = gtk::TextBuffer::new(None);
    let table = buf.tag_table();
    let tag = |name: &str, f: &dyn Fn(&gtk::TextTag)| {
        let t = gtk::TextTag::new(Some(name));
        f(&t);
        table.add(&t);
    };
    for (lvl, scale) in [(1, 1.75), (2, 1.45), (3, 1.25), (4, 1.1), (5, 1.0), (6, 0.95)] {
        tag(&format!("h{lvl}"), &|t| {
            t.set_scale(scale);
            t.set_weight(800);
            t.set_pixels_above_lines(if lvl <= 2 { 24 } else { 12 });
            t.set_pixels_below_lines(10);
            t.set_justification(if lvl <= 2 { gtk::Justification::Center } else { gtk::Justification::Left });
        });
    }
    tag("para", &|t| {
        t.set_pixels_below_lines(10);
        t.set_scale(1.1);
    });
    tag("bold", &|t| t.set_weight(700));
    tag("italic", &|t| t.set_style(gtk::pango::Style::Italic));
    tag("mono", &|t| t.set_family(Some("monospace")));
    tag("quote", &|t| {
        t.set_left_margin(48);
        t.set_right_margin(24);
        t.set_style(gtk::pango::Style::Italic);
    });
    tag("item", &|t| {
        t.set_left_margin(48);
        t.set_indent(-16);
    });
    tag("center", &|t| t.set_justification(gtk::Justification::Center));
    tag("pre", &|t| {
        t.set_family(Some("monospace"));
        t.set_wrap_mode(gtk::WrapMode::None);
    });
    tag("rule", &|t| {
        t.set_foreground_rgba(Some(&gdk::RGBA::new(0.5, 0.5, 0.5, 0.6)));
        t.set_justification(gtk::Justification::Center);
        t.set_pixels_above_lines(8);
        t.set_pixels_below_lines(16);
    });
    tag("picture", &|t| {
        t.set_justification(gtk::Justification::Center);
        t.set_pixels_above_lines(8);
        t.set_pixels_below_lines(16);
    });
    for b in &book.blocks {
        match b {
            Block::Text { style, spans } => {
                let base: &[&str] = match style {
                    Style::Heading(l) => &[["h1", "h2", "h3", "h4", "h5", "h6"][(*l).clamp(1, 6) as usize - 1]],
                    Style::Quote => &["para", "quote"],
                    Style::Item => &["para", "item"],
                    Style::Center => &["para", "center"],
                    Style::Pre => &["para", "pre"],
                    Style::Body => &["para"],
                };
                for s in spans {
                    let mut tags: Vec<&str> = base.to_vec();
                    if s.bold {
                        tags.push("bold");
                    }
                    if s.italic {
                        tags.push("italic");
                    }
                    if s.mono {
                        tags.push("mono");
                    }
                    let mut end = buf.end_iter();
                    buf.insert_with_tags_by_name(&mut end, &s.text, &tags);
                }
                let mut end = buf.end_iter();
                buf.insert_with_tags_by_name(&mut end, "\n", base);
            }
            Block::Picture { width, height, rgba } => {
                let bytes = glib::Bytes::from(rgba.as_slice());
                let tex = gdk::MemoryTexture::new(*width as i32, *height as i32, gdk::MemoryFormat::R8g8b8a8, &bytes, *width as usize * 4);
                let mut end = buf.end_iter();
                let start = end.offset();
                buf.insert_paintable(&mut end, &tex);
                buf.insert(&mut end, "\n");
                buf.apply_tag_by_name("picture", &buf.iter_at_offset(start), &buf.end_iter());
            }
            Block::Rule => {
                let mut end = buf.end_iter();
                buf.insert_with_tags_by_name(&mut end, "⁂\n", &["rule"]);
            }
        }
    }
    if book.cut {
        let mut end = buf.end_iter();
        buf.insert_with_tags_by_name(&mut end, t("\nThe preview shows the start of the book. Open it to read the rest.\n"), &["rule"]);
    }
    let view = gtk::TextView::builder()
        .buffer(&buf)
        .editable(false)
        .cursor_visible(false)
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(32)
        .bottom_margin(32)
        .left_margin(24)
        .right_margin(24)
        .css_classes(["ql-book"])
        .build();
    view.update_property(&[gtk::accessible::Property::Label(t("Book preview"))]);
    // (a line no longer than a book's, however wide the window)
    let clamp = adw::Clamp::builder().maximum_size(760).tightening_threshold(600).child(&view).build();
    gtk::ScrolledWindow::builder().child(&clamp).hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).build().upcast()
}

/// A book's or a comic's cover, for the Information panel's preview
pub fn cover(path: &Path) -> Option<gdk::Texture> {
    let bytes = tuck_core::details::cover(path)?;
    gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).ok()
}
