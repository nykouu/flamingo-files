// SPDX-License-Identifier: GPL-3.0-or-later
//! Folder symbols (tuck_core::foldericons): a symbolic icon drawn over a
//! folder's icon in every view, the folder's own icon in the sidebar's
//! bookmarks, and the chooser that sets it (Properties › Customization).

use tuck_core::i18n::t;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

use adw::prelude::*;
use gtk::{gio, glib};
use tuck_core::foldericons::Look;

thread_local! {
    static LOOKS: RefCell<Option<BTreeMap<String, Look>>> = const { RefCell::new(None) };
}

/// A folder's look (a symbol, or a picture), if it has one
pub fn look(path: &Path) -> Option<Look> {
    LOOKS.with(|c| {
        let mut c = c.borrow_mut();
        c.get_or_insert_with(tuck_core::foldericons::load).get(path.to_string_lossy().as_ref()).cloned()
    })
}

/// The symbol a folder carries, if it has one
pub fn get(path: &Path) -> Option<String> {
    match look(path) {
        Some(Look::Symbol(s)) => Some(s),
        _ => None,
    }
}

/// [`image`] at once, the album's cover read now if it was not before
/// (`--thumbnail`, a process of its own: no background reader to wait for)
pub fn image_now(path: &Path) -> Option<std::path::PathBuf> {
    match look(path) {
        Some(Look::Image(p)) if p.is_file() => Some(p),
        Some(Look::Symbol(_)) => None,
        _ => ico(path).or_else(|| {
            if !local(path) {
                return None;
            }
            tuck_core::foldericons::album_icon_known(path).unwrap_or_else(|| tuck_core::foldericons::album_icon_make(path))
        }),
    }
}

/// The picture shown in place of a folder's icon, if it has one (and it
/// is still there): the one chosen in Properties, or else a picture named
/// folder or cover inside it (folder.ico, cover.jpg…), or else the art of the
/// album it holds (a symbol chosen in Properties wins over both)
pub fn image(path: &Path) -> Option<std::path::PathBuf> {
    match look(path) {
        Some(Look::Image(p)) if p.is_file() => Some(p),
        Some(Look::Symbol(_)) => None,
        _ => ico(path).or_else(|| album(path)),
    }
}

thread_local! {
    static ICOS: RefCell<std::collections::HashMap<(std::path::PathBuf, std::time::SystemTime), Option<std::path::PathBuf>>> =
        RefCell::new(std::collections::HashMap::new());
}

thread_local! {
    static LOCAL: RefCell<std::collections::HashMap<std::path::PathBuf, bool>> = RefCell::new(std::collections::HashMap::new());
}

/// Is `path` on a local disk? (asked once for each folder it is in)
fn local(path: &Path) -> bool {
    let dir = path.parent().unwrap_or(path).to_path_buf();
    LOCAL.with(|c| *c.borrow_mut().entry(dir).or_insert_with(|| tuck_core::dirsize::place(path) == tuck_core::dirsize::Place::Local))
}

type Stamp = Option<std::time::SystemTime>;
type Seen<T> = RefCell<std::collections::HashMap<std::path::PathBuf, (Stamp, T)>>;

thread_local! {
    /// What each folder showed, by when it last changed: its picture named
    /// folder (found with a few looks, so not again for every redraw)
    static PICTURES: Seen<Option<(std::path::PathBuf, std::time::SystemTime)>> =
        RefCell::new(std::collections::HashMap::new());
}

fn changed_at(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// A picture named folder inside the folder, as a PNG (made once for each
/// version)
fn ico(path: &Path) -> Option<std::path::PathBuf> {
    // (not on network shares: a look for it in every folder shown would
    // cost a round trip each)
    if !local(path) {
        return None;
    }
    let at = changed_at(path);
    let found = PICTURES.with(|c| c.borrow().get(path).filter(|(t, _)| *t == at).map(|(_, f)| f.clone()));
    let found = found.unwrap_or_else(|| {
        let f = tuck_core::foldericons::folder_picture(path);
        PICTURES.with(|c| c.borrow_mut().insert(path.to_path_buf(), (at, f.clone())));
        f
    });
    let (file, changed) = found?;
    let key = (file.clone(), changed);
    if let Some(v) = ICOS.with(|c| c.borrow().get(&key).cloned()) {
        return v;
    }
    let png = tuck_core::foldericons::picture_png(&file, changed);
    ICOS.with(|c| c.borrow_mut().insert(key, png.clone()));
    png
}

thread_local! {
    /// Album folders' covers, by when the folder last changed: known, or
    /// being read (None)
    static ALBUMS: Seen<Option<Option<std::path::PathBuf>>> =
        RefCell::new(std::collections::HashMap::new());
    static ALBUM_QUEUE: RefCell<Option<std::sync::mpsc::Sender<std::path::PathBuf>>> = const { RefCell::new(None) };
    static ALBUM_REFRESH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The cover of the album a folder holds, when it holds one: known at once
/// when it was read before, else read in the background (the icons are
/// drawn again once it is)
fn album(path: &Path) -> Option<std::path::PathBuf> {
    if !local(path) {
        return None;
    }
    let at = changed_at(path);
    if let Some(v) = ALBUMS.with(|c| c.borrow().get(path).filter(|(t, _)| *t == at).map(|(_, v)| v.clone())) {
        return v.flatten();
    }
    if let Some(known) = tuck_core::foldericons::album_icon_known(path) {
        ALBUMS.with(|c| c.borrow_mut().insert(path.to_path_buf(), (at, Some(known.clone()))));
        return known;
    }
    ALBUMS.with(|c| c.borrow_mut().insert(path.to_path_buf(), (at, None)));
    ALBUM_QUEUE.with(|q| {
        let mut q = q.borrow_mut();
        let tx = q.get_or_insert_with(|| {
            // (one reader, one folder after another: a folder of a few
            // hundred albums is read once, then remembered)
            let (tx, rx) = std::sync::mpsc::channel::<std::path::PathBuf>();
            std::thread::Builder::new()
                .name("album-icons".into())
                .spawn(move || {
                    for dir in rx {
                        let png = tuck_core::foldericons::album_icon_make(&dir);
                        glib::MainContext::default().invoke(move || album_read(dir, png));
                    }
                })
                .ok();
            tx
        });
        let _ = tx.send(path.to_path_buf());
    });
    None
}

fn album_read(dir: std::path::PathBuf, png: Option<std::path::PathBuf>) {
    let at = changed_at(&dir);
    let found = png.is_some();
    ALBUMS.with(|c| c.borrow_mut().insert(dir, (at, Some(png))));
    // (the icons drawn again once for a batch of albums read)
    if found && !ALBUM_REFRESH.replace(true) {
        glib::timeout_add_local_once(std::time::Duration::from_millis(500), || {
            ALBUM_REFRESH.set(false);
            crate::window::Window::refresh_all_icons();
        });
    }
}

/// The icon a bookmark shows for `path`: its symbol, or its picture
pub fn sidebar_icon(path: &Path) -> Option<gio::Icon> {
    let Some(look) = look(path) else {
        return ico(path).or_else(|| album(path)).map(|p| gio::FileIcon::new(&gio::File::for_path(p)).upcast());
    };
    match look {
        Look::Symbol(s) => Some(gio::ThemedIcon::new(&s).upcast()),
        Look::Image(p) if p.is_file() => Some(gio::FileIcon::new(&gio::File::for_path(p)).upcast()),
        Look::Image(_) => None,
    }
}

fn changed() {
    LOOKS.with(|c| *c.borrow_mut() = Some(tuck_core::foldericons::load()));
    crate::window::Window::refresh_all_icons();
}

/// Sets (None: takes off) a folder's symbol, and shows it everywhere
pub fn set(path: &Path, icon: Option<&str>) -> std::io::Result<()> {
    tuck_core::foldericons::set_symbol(path, icon)?;
    changed();
    Ok(())
}

/// Puts a picture in place of a folder's icon, and shows it everywhere
pub fn set_image(path: &Path, picture: &Path) -> std::io::Result<()> {
    tuck_core::foldericons::set_image(path, picture)?;
    changed();
    Ok(())
}

/// A view's icon with room for a folder's symbol over it
pub fn icon_overlay(image: &gtk::Image, size: i32) -> gtk::Overlay {
    let overlay = gtk::Overlay::builder().child(image).build();
    overlay.add_overlay(&symbol_image(size));
    overlay
}

/// The symbol drawn over a folder icon: where and how big the folder's own
/// emblems are (Music's note, Pictures' photo; tuck_core::icons), in their
/// colour (`restyle`)
pub fn symbol_image(size: i32) -> gtk::Image {
    use tuck_core::icons::{FOLDER_EMBLEM_CENTRE, FOLDER_EMBLEM_SIZE};
    let s = size as f64 / 128.0;
    // (an Adwaita symbolic draws about 14 of its 16 units)
    let px = (FOLDER_EMBLEM_SIZE * s * 16.0 / 14.0).round() as i32;
    // (centred, then moved down to the emblem's centre: a top margin moves
    // the centre by half of it)
    let down = ((FOLDER_EMBLEM_CENTRE.1 - 64.0) * s * 2.0).round() as i32;
    gtk::Image::builder()
        .pixel_size(px.max(8))
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .margin_top(down.max(0))
        .css_classes(["folder-symbol"])
        .can_target(false)
        .visible(false)
        .build()
}

thread_local! {
    static STYLE: gtk::CssProvider = {
        let p = gtk::CssProvider::new();
        if let Some(d) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&d, &p, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
        }
        p
    };
}

/// Draws folder symbols in the colour of the folder icons' own emblems
/// (Flamingo Files' folder icons, made from the accent); with the desktop's
/// icons, whose folders' colour is not known, a darker shade of whatever
/// is under it
pub fn restyle(accent: Option<tuck_core::theme::Rgb>) {
    // (the desktop's icons: the colour its own folders' emblems are drawn
    // in, read from its Templates folder)
    if accent.is_none()
        && let Some(c) = system_emblem()
    {
        let css = format!("image.folder-symbol {{ color: {}; -gtk-icon-shadow: none; }}", c.hex());
        STYLE.with(|p| p.load_from_string(&css));
        return;
    }
    let css = match accent {
        Some(a) => {
            let (c, alpha) = tuck_core::icons::folder_emblem(a);
            format!("image.folder-symbol {{ color: {}; opacity: {}; -gtk-icon-shadow: none; }}", c.hex(), alpha)
        }
        None => "image.folder-symbol { color: alpha(black, 0.45); -gtk-icon-shadow: none; }".to_string(),
    };
    STYLE.with(|p| p.load_from_string(&css));
}

/// How big a symbol is drawn on a folder icon of `size`: as big as the
/// folder's own emblems, which are Tabler's icons at 38 of the folder's 128
/// units (an icon of another set, which draws about 14 of its 16 units, a
/// little bigger, to look as big)
pub fn symbol_px(name: &str, size: i32) -> i32 {
    let s = size as f64 / 128.0;
    let px = if name.starts_with("tabler-") { 38.0 * s } else { tuck_core::icons::FOLDER_EMBLEM_SIZE * s * 16.0 / 14.0 };
    (px.round() as i32).max(8)
}

/// The symbol for `item`: shown on a folder that has one (and is drawn
/// big enough for it to read)
pub fn bind_symbol(symbol: &gtk::Image, item: &crate::item::FileItem, size: i32) {
    let icon = if item.is_dir() && size >= 32 { item.path().and_then(|p| get(&p)) } else { None };
    match icon {
        Some(name) => {
            symbol.set_pixel_size(symbol_px(&name, size));
            symbol.set_icon_name(Some(&name));
            symbol.set_visible(true);
        }
        None => symbol.set_visible(false),
    }
}

/// Tabler's icons, packed in the program
const TABLER_PACK: &[u8] = include_bytes!("../../../data/icons/tabler-all.zst");

/// Writes Tabler's icons out for the icon theme the first time (in the
/// background), then shows any folder symbols that waited for them
pub fn tabler_start() {
    if tuck_core::foldericons::tabler_ready() {
        return;
    }
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(tuck_core::foldericons::tabler_unpack(TABLER_PACK).is_ok());
    });
    glib::MainContext::default().spawn_local(async move {
        if rx.recv().await == Ok(true)
            && let Some(d) = gtk::gdk::Display::default()
        {
            gtk::IconTheme::for_display(&d).add_search_path(tuck_core::foldericons::tabler_dir());
            crate::window::Window::refresh_all_icons();
        }
    });
}

/// The folder Tabler's icons are in, for the icon theme's search path,
/// once they are written out
pub fn tabler_search_dir() -> Option<std::path::PathBuf> {
    tuck_core::foldericons::tabler_ready().then(tuck_core::foldericons::tabler_dir)
}

/// The chooser: Tabler's icons, searched by name, tags and category;
/// `done` gets the icon name of the one picked
pub fn choose(parent: &impl IsA<gtk::Widget>, done: impl Fn(String) + 'static) {
    let was_ready = tuck_core::foldericons::tabler_ready();
    let icons = match tuck_core::foldericons::tabler_unpack(TABLER_PACK) {
        Ok(i) => i,
        Err(_) => return,
    };
    if !was_ready && let Some(d) = gtk::gdk::Display::default() {
        gtk::IconTheme::for_display(&d).add_search_path(tuck_core::foldericons::tabler_dir());
    }
    // (each entry: the icon name, then what is searched)
    let model = gtk::StringList::new(&[]);
    let mut words = Vec::with_capacity(icons.len());
    for i in &icons {
        model.append(&i.icon_name());
        words.push(format!("{} {} {}", i.name.replace('-', " "), i.category, i.tags).to_lowercase());
    }
    let words = std::rc::Rc::new(words);
    let query = std::rc::Rc::new(RefCell::new(String::new()));
    let filter = {
        let (words, query) = (words.clone(), query.clone());
        gtk::CustomFilter::new(move |o| {
            let q = query.borrow();
            if q.is_empty() {
                return true;
            }
            let Some(s) = o.downcast_ref::<gtk::StringObject>() else { return false };
            let w = WORDS_AT.with(|m| m.borrow().get(s.string().as_str()).copied()).and_then(|k| words.get(k));
            w.is_some_and(|w| q.split_whitespace().all(|t| w.contains(t)))
        })
    };
    WORDS_AT.with(|m| {
        let mut m = m.borrow_mut();
        m.clear();
        for (k, i) in icons.iter().enumerate() {
            m.insert(i.icon_name(), k);
        }
    });
    let search = gtk::SearchEntry::builder().placeholder_text(t("Search icons")).hexpand(true).build();
    {
        let (filter, query) = (filter.clone(), query.clone());
        search.connect_search_changed(move |s| {
            *query.borrow_mut() = s.text().to_lowercase().replace('-', " ");
            filter.changed(gtk::FilterChange::Different);
        });
    }
    let filtered = gtk::FilterListModel::new(Some(model), Some(filter));
    let sel = gtk::SingleSelection::builder().model(&filtered).autoselect(false).can_unselect(true).build();
    let f = gtk::SignalListItemFactory::new();
    f.connect_setup(|_, obj| {
        let li = obj.downcast_ref::<gtk::ListItem>().expect("ListItem");
        let img = gtk::Image::builder().pixel_size(24).margin_top(8).margin_bottom(8).margin_start(8).margin_end(8).build();
        li.set_child(Some(&img));
    });
    f.connect_bind(|_, obj| {
        let li = obj.downcast_ref::<gtk::ListItem>().expect("ListItem");
        let Some(s) = li.item().and_downcast::<gtk::StringObject>() else { return };
        let Some(img) = li.child().and_downcast::<gtk::Image>() else { return };
        let name = s.string();
        img.set_icon_name(Some(&name));
        let label = name.trim_start_matches("tabler-").trim_end_matches("-symbolic").replace('-', " ");
        img.set_tooltip_text(Some(&label));
        img.update_property(&[gtk::accessible::Property::Label(&label)]);
    });
    let grid = gtk::GridView::builder().model(&sel).factory(&f).max_columns(10).min_columns(4).single_click_activate(true).build();
    let scroll = gtk::ScrolledWindow::builder().child(&grid).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
    let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_start(12).margin_end(12).margin_bottom(12).build();
    body.append(&search);
    body.append(&scroll);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&body));
    let dialog = adw::Dialog::builder().title("Choose a Symbol").content_width(460).content_height(520).child(&view).build();
    let d2 = dialog.clone();
    grid.connect_activate(move |g, pos| {
        let Some(s) = g.model().and_then(|m| m.item(pos)).and_downcast::<gtk::StringObject>() else { return };
        done(s.string().to_string());
        d2.close();
    });
    dialog.present(Some(parent.as_ref()));
    search.grab_focus();
}

thread_local! {
    /// The chooser's icons' places in its search words, by icon name
    static WORDS_AT: RefCell<std::collections::HashMap<String, usize>> = RefCell::new(std::collections::HashMap::new());
}

/// The colour of the emblems on the icon theme's folders: what differs
/// between its Templates folder and its plain one, the most common colour
/// there (None when the theme has no such pair, or draws them as pictures)
fn system_emblem() -> Option<tuck_core::theme::Rgb> {
    let display = gtk::gdk::Display::default()?;
    let theme = gtk::IconTheme::for_display(&display);
    let px = 64;
    let load = |name: &str| -> Option<gtk::gdk_pixbuf::Pixbuf> {
        let icon = theme.lookup_icon(name, &[], px, 1, gtk::TextDirection::Ltr, gtk::IconLookupFlags::empty());
        let file = icon.file()?.path()?;
        // (a theme without it gives its "missing" icon, or a plain folder)
        if !file.file_stem().is_some_and(|n| n.to_string_lossy().starts_with(name)) {
            return None;
        }
        gtk::gdk_pixbuf::Pixbuf::from_file_at_size(file, px, px).ok()
    };
    let (a, b) = (load("folder-templates")?, load("folder")?);
    if a.width() != b.width() || a.height() != b.height() || !a.has_alpha() || !b.has_alpha() {
        return None;
    }
    let (pa, pb) = (a.read_pixel_bytes(), b.read_pixel_bytes());
    let stride = a.rowstride() as usize;
    let mut counts: std::collections::HashMap<[u8; 3], u32> = std::collections::HashMap::new();
    for y in 0..a.height() as usize {
        for x in 0..a.width() as usize {
            let i = y * stride + x * 4;
            let (ca, cb) = (&pa[i..i + 4], &pb[i..i + 4]);
            // (an opaque pixel of the emblem, not one of its soft edges)
            let diff = ca.iter().zip(cb).take(3).map(|(p, q)| (*p as i32 - *q as i32).abs()).sum::<i32>();
            if ca[3] == 255 && diff > 40 {
                *counts.entry([ca[0], ca[1], ca[2]]).or_default() += 1;
            }
        }
    }
    let (c, n) = counts.into_iter().max_by_key(|(_, n)| *n)?;
    (n >= 4).then(|| tuck_core::theme::Rgb { r: c[0] as f64 / 255.0, g: c[1] as f64 / 255.0, b: c[2] as f64 / 255.0 })
}
