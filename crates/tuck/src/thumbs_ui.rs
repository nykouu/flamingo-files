// SPDX-License-Identifier: GPL-3.0-or-later
//! Thumbnail service for the UI: a small worker pool that serves the newest
//! requests first (what's on screen right now), plus an in-memory texture
//! cache. All disk and decoding work happens off the UI thread.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};

use gtk::prelude::*;
use gtk::{gdk, glib};
use tuck_core::thumbs::{Outcome, Size, Thumbnails};

type Key = (PathBuf, i64, Size);
type Waiter = Box<dyn FnOnce(&gdk::Texture)>;

struct Queue {
    jobs: Mutex<VecDeque<(Key, String)>>,
    ready: Condvar,
}

struct Service {
    queue: Arc<Queue>,
    can: HashMap<String, bool>,
    checker: Thumbnails,
    cache: HashMap<Key, gdk::Texture>,
    order: VecDeque<Key>,
    waiting: HashMap<Key, Vec<Waiter>>,
    /// Gave nothing this session (an unreadable model, say): don't redo the
    /// work each time the cell is shown again. Keyed with mtime, so an
    /// edited file is tried again.
    failed: std::collections::HashSet<Key>,
}

const CACHE_LIMIT: usize = 600;
const WORKERS: usize = 4;

thread_local! {
    static SERVICE: RefCell<Option<Service>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Service) -> R) -> R {
    SERVICE.with(|s| {
        let mut s = s.borrow_mut();
        let svc = s.get_or_insert_with(start);
        f(svc)
    })
}

fn start() -> Service {
    let queue = Arc::new(Queue { jobs: Mutex::new(VecDeque::new()), ready: Condvar::new() });
    // (the picture decoded here too, not on the UI thread: a folder of a
    // thousand thumbnails was a thousand decodes there)
    let (tx, rx) = async_channel::unbounded::<(Key, Option<gdk::Texture>)>();
    for i in 0..WORKERS {
        let q = queue.clone();
        let tx = tx.clone();
        std::thread::Builder::new()
            .name(format!("tuck-thumb-{i}"))
            .spawn(move || {
                let thumbs = Thumbnails::new();
                loop {
                    let job = {
                        let mut jobs = q.jobs.lock().expect("queue");
                        loop {
                            // Newest first: the user is looking at it now.
                            if let Some(j) = jobs.pop_back() {
                                break j;
                            }
                            jobs = q.ready.wait(jobs).expect("queue");
                        }
                    };
                    let (key, mime) = job;
                    // 3D models: drawn by the model viewer first, as a
                    // system thumbnailer that claims one (a .3ds as an
                    // image) may only give back a generic picture; one
                    // already made here is kept
                    let own = if tuck_core::model3d::is_model(&key.0, &mime) {
                        let ours = |p: &PathBuf| {
                            tuck_core::thumbs::png_text(p)
                                .and_then(|t| t.get(tuck_core::i18n::t("Software")).map(|s| s.starts_with("Flamingo Files")))
                                .unwrap_or(false)
                        };
                        thumbs.lookup(&key.0, key.2).filter(ours).or_else(|| {
                            tuck_core::model3d::thumbnail(&key.0, key.2.pixels())
                                .and_then(|(w, h, px)| thumbs.store_rgba(&key.0, key.2, w, h, px).ok())
                        })
                    } else {
                        None
                    };
                    let out = match own.map_or_else(|| thumbs.get(&key.0, &mime, key.2), Outcome::Ready) {
                        Outcome::Ready(p) => Some(p),
                        // The system PDF thumbnailer is missing or broken:
                        // draw page 1 ourselves with Poppler.
                        _ if mime == "application/pdf" => crate::pdf::first_page_rgba(&key.0, key.2.pixels())
                            .and_then(|(w, h, px)| thumbs.store_rgba(&key.0, key.2, w, h, px).ok()),
                        // Photoshop: the merged picture it saves after its layers
                        _ if is_psd(&mime) => tuck_core::psd::thumbnail(&key.0, key.2.pixels())
                            .and_then(|(w, h, px)| thumbs.store_rgba(&key.0, key.2, w, h, px).ok()),
                        // VectorCraft: the picture of the artwork it saves first
                        _ if tuck_core::vectorcraft::is_vectorcraft(&key.0, &mime) => tuck_core::vectorcraft::thumbnail(&key.0, key.2.pixels())
                            .and_then(|(w, h, px)| thumbs.store_rgba(&key.0, key.2, w, h, px).ok()),
                        // Illustrator: a .ai saved PDF-compatible (Illustrator's
                        // default since CS) is a PDF, drawn by Poppler; an older,
                        // PostScript one keeps its icon
                        _ if is_ai(&mime) => crate::pdf::first_page_rgba(&key.0, key.2.pixels())
                            .and_then(|(w, h, px)| thumbs.store_rgba(&key.0, key.2, w, h, px).ok()),
                        // AppImages: their own icon (.DirIcon), read out
                        _ if is_appimage(&mime) => appimage_icon(&key.0, key.2.pixels())
                            .and_then(|(w, h, px)| thumbs.store_rgba(&key.0, key.2, w, h, px).ok()),
                        // games: the icon their menus show (a DS's, a PSP's…)
                        _ if tuck_core::rom::may_have_icon(&key.0) => tuck_core::rom::icon(&key.0, key.2.pixels())
                            .and_then(|(w, h, px)| thumbs.store_rgba(&key.0, key.2, w, h, px).ok()),
                        _ => None,
                    };
                    let texture = out.and_then(|p: PathBuf| gdk::Texture::from_filename(&p).ok());
                    if tx.send_blocking((key, texture)).is_err() {
                        return;
                    }
                }
            })
            .expect("spawn thumbnail worker");
    }
    glib::MainContext::default().spawn_local(async move {
        while let Ok((key, texture)) = rx.recv().await {
            let cbs = with(|s| {
                let cbs = s.waiting.remove(&key).unwrap_or_default();
                if texture.is_none() {
                    s.failed.insert(key.clone());
                }
                if let Some(t) = &texture {
                    s.cache.insert(key.clone(), t.clone());
                    s.order.push_back(key.clone());
                    while s.order.len() > CACHE_LIMIT {
                        if let Some(old) = s.order.pop_front() {
                            s.cache.remove(&old);
                        }
                    }
                }
                cbs
            });
            if let Some(t) = texture {
                for cb in cbs {
                    cb(&t);
                }
            }
        }
    });
    Service { queue, can: HashMap::new(), checker: Thumbnails::new(), cache: HashMap::new(), order: VecDeque::new(), waiting: HashMap::new(), failed: Default::default() }
}

/// Can this type be thumbnailed at all? (Cached per MIME type.)
/// An AppImage's own icon as RGBA, at most `px` across (a PNG or an SVG,
/// read by gdk-pixbuf)
fn appimage_icon(path: &std::path::Path, px: u32) -> Option<(u32, u32, Vec<u8>)> {
    let bytes = tuck_core::install::appimage::icon_file(path)?;
    let stream = gtk::gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(bytes));
    let pb = gtk::gdk_pixbuf::Pixbuf::from_stream_at_scale(&stream, px as i32, px as i32, true, gtk::gio::Cancellable::NONE).ok()?;
    let pb = if pb.has_alpha() { pb } else { pb.add_alpha(false, 0, 0, 0).ok()? };
    let (w, h, stride) = (pb.width() as usize, pb.height() as usize, pb.rowstride() as usize);
    let data = pb.read_pixel_bytes();
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        rgba.extend_from_slice(&data[y * stride..y * stride + w * 4]);
    }
    Some((w as u32, h as u32, rgba))
}

fn is_psd(mime: &str) -> bool {
    matches!(mime, "image/vnd.adobe.photoshop" | "image/x-psd" | "image/psd" | "application/x-photoshop" | "application/photoshop")
}

fn is_ai(mime: &str) -> bool {
    matches!(mime, "application/illustrator" | "application/vnd.adobe.illustrator" | "application/x-illustrator")
}

fn is_appimage(mime: &str) -> bool {
    matches!(mime, "application/vnd.appimage" | "application/x-appimage")
}

pub fn supported(mime: &str) -> bool {
    if mime == "application/pdf" || is_appimage(mime) || is_psd(mime) || is_ai(mime) {
        return true;
    }
    with(|s| {
        if let Some(&b) = s.can.get(mime) {
            return b;
        }
        let b = s.checker.can_thumbnail(mime);
        s.can.insert(mime.to_string(), b);
        b
    })
}

/// Ask for a thumbnail of `path` at least `px` pixels. `done` runs on the UI
/// thread if one becomes available; it may run immediately from the cache.
pub fn request(path: PathBuf, mtime: i64, mime: &str, px: u32, done: impl FnOnce(&gdk::Texture) + 'static) {
    // (by name alone: the worker opens the file, not the main thread)
    let model = tuck_core::model3d::may_be_model(&path, mime) && crate::addons_ui::enabled(tuck_core::addons::MODEL_VIEWER);
    if !model && !supported(mime) && !tuck_core::rom::may_have_icon_named(&path) {
        return;
    }
    let key = (path, mtime, Size::for_pixels(px));
    let (cached, failed) = with(|s| (s.cache.get(&key).cloned(), s.failed.contains(&key)));
    if let Some(t) = cached {
        done(&t);
        return;
    }
    if failed {
        return;
    }
    with(|s| {
        let first = !s.waiting.contains_key(&key);
        s.waiting.entry(key.clone()).or_default().push(Box::new(done));
        if first {
            s.queue.jobs.lock().expect("queue").push_back((key, mime.to_string()));
            s.queue.ready.notify_one();
        }
    });
}

/// Set a thumbnail on `image` for `item`, unless the cell has been reused
/// for another item by the time it arrives.
pub fn apply(image: &gtk::Image, item: &crate::item::FileItem, px: u32) {
    let Some(path) = item.path() else { return };
    // (a launcher shows its program's icon, not a picture of its text)
    if item.is_dir() || item.is_launcher() {
        return;
    }
    let mtime = item.meta().modified;
    let mime = item.content_type();
    let token = Rc::new(());
    // SAFETY: the key is only read back as Rc<()> here.
    unsafe { image.set_data("tuck-thumb-token", token.clone()) };
    let weak_token = Rc::downgrade(&token);
    let img = image.downgrade();
    request(path, mtime, &mime, px, move |tex| {
        let Some(img) = img.upgrade() else { return };
        // SAFETY: as above.
        let current = unsafe { img.data::<Rc<()>>("tuck-thumb-token") }.map(|p| unsafe { p.as_ref() }.clone());
        let still_ours = match (current, weak_token.upgrade()) {
            (Some(a), Some(b)) => Rc::ptr_eq(&a, &b),
            _ => false,
        };
        if still_ours {
            img.set_paintable(Some(tex));
            img.add_css_class("thumbnail");
        }
    });
}

thread_local! {
    static IN_LISTS: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Preferences › Thumbnails in Lists: thumbnails in the views that aren't
/// the grid (read once, then kept here)
pub fn in_lists() -> bool {
    IN_LISTS.with(|c| {
        c.get().unwrap_or_else(|| {
            let on = crate::theme_ui::settings().list_thumbnails;
            c.set(Some(on));
            on
        })
    })
}

pub fn set_in_lists(on: bool) {
    IN_LISTS.with(|c| c.set(Some(on)));
    crate::theme_ui::update_quiet(move |s| s.list_thumbnails = on);
    crate::window::Window::reload_all();
}

thread_local! {
    static NAME_END: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Preferences › Shorten Names at the End: a name too long for its place
/// keeps its beginning ("A long file na…"), else its beginning and its end
/// ("A long f…me.txt"); read once, then kept here
pub fn name_ellipsize() -> gtk::pango::EllipsizeMode {
    let end = NAME_END.with(|c| {
        c.get().unwrap_or_else(|| {
            let on = crate::theme_ui::settings().shorten_names_at_end;
            c.set(Some(on));
            on
        })
    });
    if end { gtk::pango::EllipsizeMode::End } else { gtk::pango::EllipsizeMode::Middle }
}

pub fn set_name_end(on: bool) {
    NAME_END.with(|c| c.set(Some(on)));
    crate::theme_ui::update_quiet(move |s| s.shorten_names_at_end = on);
    crate::window::Window::reload_all();
}

/// Forget any pending thumbnail for a recycled cell.
pub fn reset(image: &gtk::Image) {
    // SAFETY: only ever Rc<()> under this key.
    unsafe {
        image.steal_data::<Rc<()>>("tuck-thumb-token");
    }
    image.remove_css_class("thumbnail");
}
