// SPDX-License-Identifier: GPL-3.0-or-later
//! Fonts: the preview laid out as Windows' Font Viewer lays it out (the
//! font's name, version and outlines; the alphabet and digits; a sample at
//! sizes from 12 to 72 points), shown when a font is opened, in the info
//! panel and in Quick Look; and installing fonts (Install, Install All).
//!
//! The font is drawn without installing it: it is added to the app's own
//! Pango font map, with Pango 1.56's pango_font_map_add_font_file where
//! the system has it, else through fontconfig (FcConfigAppFontAddFile and
//! pango_fc_font_map_config_changed). Both are looked up while running, so
//! the app still starts on a Pango older than 1.56.

use tuck_core::i18n::t;
use tuck_core::tr;
use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::{CString, c_char, c_int, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use adw::prelude::*;
use gtk::glib::translate::ToGlibPtr;
use gtk::{glib, pango};
use tuck_core::fonts::{self, Face};

use crate::window::Window;

const ALPHABET: [&str; 3] = ["abcdefghijklmnopqrstuvwxyz", "ABCDEFGHIJKLMNOPQRSTUVWXYZ", "1234567890.:,;’\"(!?)+-*/="];
const SAMPLE: &str = "The quick brown fox jumps over the lazy dog. 1234567890";
/// Points, as Windows' Font Viewer shows them
const SIZES: [i32; 7] = [12, 18, 24, 36, 48, 60, 72];
/// The info panel is narrow: the smaller ones
const SIZES_COMPACT: [i32; 4] = [12, 18, 24, 36];

thread_local! {
    static ADDED: RefCell<HashSet<PathBuf>> = RefCell::new(HashSet::new());
}

fn sym(name: &str) -> *mut c_void {
    let Ok(n) = CString::new(name) else { return std::ptr::null_mut() };
    // SAFETY: a lookup by name in what the process has loaded
    unsafe { libc::dlsym(libc::RTLD_DEFAULT, n.as_ptr()) }
}

/// Adds the font file to the font map the window's text is drawn with, so
/// its family can be named. False when neither way worked.
fn register(path: &Path, map: &pango::FontMap) -> bool {
    if ADDED.with(|a| a.borrow().contains(path)) {
        return true;
    }
    let Ok(file) = CString::new(path.as_os_str().as_bytes()) else { return false };
    let map_ptr: *mut pango::ffi::PangoFontMap = map.to_glib_none().0;
    let mut ok = false;
    let add = sym("pango_font_map_add_font_file");
    if !add.is_null() {
        type AddFontFile = unsafe extern "C" fn(*mut pango::ffi::PangoFontMap, *const c_char, *mut *mut glib::ffi::GError) -> glib::ffi::gboolean;
        // SAFETY: Pango 1.56's signature; the error, if any, is freed here
        unsafe {
            let f = std::mem::transmute::<*mut c_void, AddFontFile>(add);
            let mut err: *mut glib::ffi::GError = std::ptr::null_mut();
            ok = f(map_ptr, file.as_ptr(), &mut err) != 0;
            if !err.is_null() {
                glib::ffi::g_error_free(err);
            }
        }
    }
    if !ok && glib::Type::from_name("PangoFcFontMap").is_some_and(|t| map.type_().is_a(t)) {
        let (get_cfg, cur, app_add, changed) = (
            sym("pango_fc_font_map_get_config"),
            sym("FcConfigGetCurrent"),
            sym("FcConfigAppFontAddFile"),
            sym("pango_fc_font_map_config_changed"),
        );
        if !app_add.is_null() && !changed.is_null() && !cur.is_null() {
            type GetCfg = unsafe extern "C" fn(*mut pango::ffi::PangoFontMap) -> *mut c_void;
            type Cur = unsafe extern "C" fn() -> *mut c_void;
            type AppAdd = unsafe extern "C" fn(*mut c_void, *const c_char) -> c_int;
            type Changed = unsafe extern "C" fn(*mut pango::ffi::PangoFontMap);
            // SAFETY: fontconfig's and PangoFT2's signatures, on a PangoFcFontMap
            unsafe {
                let mut cfg = if get_cfg.is_null() { std::ptr::null_mut() } else { std::mem::transmute::<*mut c_void, GetCfg>(get_cfg)(map_ptr) };
                if cfg.is_null() {
                    cfg = std::mem::transmute::<*mut c_void, Cur>(cur)();
                }
                if !cfg.is_null() && std::mem::transmute::<*mut c_void, AppAdd>(app_add)(cfg, file.as_ptr()) != 0 {
                    std::mem::transmute::<*mut c_void, Changed>(changed)(map_ptr);
                    ok = true;
                }
            }
        }
    }
    if ok {
        ADDED.with(|a| a.borrow_mut().insert(path.to_path_buf()));
    } else {
        eprintln!("font preview: couldn't add {}", path.display());
    }
    ok
}

/// The Pango description of one face at a size
fn description(face: &Face, points: i32) -> pango::FontDescription {
    let mut d = pango::FontDescription::new();
    d.set_family(&face.family);
    let w = face.weight.round() as i32;
    let weights = [
        (100, pango::Weight::Thin),
        (200, pango::Weight::Ultralight),
        (300, pango::Weight::Light),
        (350, pango::Weight::Semilight),
        (380, pango::Weight::Book),
        (400, pango::Weight::Normal),
        (500, pango::Weight::Medium),
        (600, pango::Weight::Semibold),
        (700, pango::Weight::Bold),
        (800, pango::Weight::Ultrabold),
        (900, pango::Weight::Heavy),
        (1000, pango::Weight::Ultraheavy),
    ];
    d.set_weight(weights.iter().min_by_key(|(v, _)| (v - w).abs()).map(|x| x.1).unwrap_or(pango::Weight::Normal));
    let stretches = [
        (0.5, pango::Stretch::UltraCondensed),
        (0.625, pango::Stretch::ExtraCondensed),
        (0.75, pango::Stretch::Condensed),
        (0.875, pango::Stretch::SemiCondensed),
        (1.0, pango::Stretch::Normal),
        (1.125, pango::Stretch::SemiExpanded),
        (1.25, pango::Stretch::Expanded),
        (1.5, pango::Stretch::ExtraExpanded),
        (2.0, pango::Stretch::UltraExpanded),
    ];
    let s = stretches.iter().min_by(|a, b| (a.0 - face.stretch).abs().total_cmp(&(b.0 - face.stretch).abs())).map(|x| x.1);
    d.set_stretch(s.unwrap_or(pango::Stretch::Normal));
    d.set_style(if face.italic { pango::Style::Italic } else { pango::Style::Normal });
    d.set_size(points * pango::SCALE);
    d
}

/// A line of text in the face: in the full preview a long line is cut at
/// the window's edge, as in Windows (with "…", and nothing to scroll
/// sideways); in the narrow panel it wraps, never hyphenated
fn line(text: &str, face: &Face, points: i32, compact: bool) -> gtk::Label {
    let attrs = pango::AttrList::new();
    attrs.insert(pango::AttrFontDesc::new(&description(face, points)));
    attrs.insert(pango::AttrInt::new_insert_hyphens(false));
    let l = gtk::Label::builder().label(text).xalign(0.0).attributes(&attrs).selectable(false).build();
    if compact {
        l.set_wrap(true);
        l.set_wrap_mode(pango::WrapMode::WordChar);
    } else {
        l.set_ellipsize(pango::EllipsizeMode::End);
    }
    l
}

fn info_line(text: &str, dim: bool) -> gtk::Label {
    let l = gtk::Label::builder().label(text).xalign(0.0).wrap(true).build();
    if dim {
        l.add_css_class("dim-label");
    }
    l
}

/// The preview of one face of a font file: its name and details, then the
/// alphabet and the sample at each size
pub fn preview(path: &Path, face: &Face, compact: bool) -> gtk::Widget {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(if compact { 8 } else { 12 }).build();
    b.add_css_class("font-preview");
    let drawable = gtk::Label::new(None).pango_context().font_map().is_some_and(|m| register(path, &m));

    let head = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).build();
    let name = info_line(if face.full_name.is_empty() { &face.family } else { &face.full_name }, false);
    name.add_css_class(if compact { "heading" } else { "title-3" });
    head.append(&name);
    if !face.version.is_empty() {
        head.append(&info_line(&face.version, true));
    }
    head.append(&info_line(&face.kind, true));
    if !drawable {
        head.append(&info_line(t("This font can’t be shown here"), true));
    }
    b.append(&head);
    if !drawable {
        return b.upcast();
    }

    b.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    let abc = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
    for t in ALPHABET {
        abc.append(&line(t, face, if compact { 12 } else { 18 }, compact));
    }
    b.append(&abc);
    b.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

    let sizes: &[i32] = if compact { &SIZES_COMPACT } else { &SIZES };
    let grid = gtk::Grid::builder().column_spacing(12).row_spacing(if compact { 6 } else { 10 }).build();
    for (i, pt) in sizes.iter().enumerate() {
        let size = gtk::Label::builder().label(pt.to_string()).xalign(1.0).valign(gtk::Align::Baseline).css_classes(["dim-label", "numeric", "caption"]).build();
        let text = line(SAMPLE, face, *pt, compact);
        text.set_valign(gtk::Align::Baseline);
        text.set_hexpand(true);
        grid.attach(&size, 0, i as i32, 1, 1);
        grid.attach(&text, 1, i as i32, 1, 1);
    }
    b.append(&grid);
    b.upcast()
}

/// The faces of a font file, read away from the window
pub async fn load_faces(path: PathBuf) -> Option<Vec<Face>> {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(fonts::faces(&path));
    });
    rx.recv().await.ok().flatten()
}

/// Whether each face is installed already, worked out away from the window
async fn installed(faces: Vec<Face>) -> bool {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(!faces.is_empty() && faces.iter().all(fonts::is_installed));
    });
    rx.recv().await.unwrap_or(false)
}

/// The preview with a face picker when the file holds several (a .ttc)
pub fn preview_with_faces(path: &Path, faces: &[Face], compact: bool) -> gtk::Widget {
    if faces.len() == 1 {
        return preview(path, &faces[0], compact);
    }
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).build();
    let names: Vec<String> = faces.iter().map(|f| if f.full_name.is_empty() { f.family.clone() } else { f.full_name.clone() }).collect();
    let pick = gtk::DropDown::from_strings(&names.iter().map(String::as_str).collect::<Vec<_>>());
    pick.set_halign(gtk::Align::Start);
    pick.set_tooltip_text(Some(t("Font in This File")));
    let holder = adw::Bin::new();
    holder.set_child(Some(&preview(path, &faces[0], compact)));
    let (p, f, h) = (path.to_path_buf(), faces.to_vec(), holder.clone());
    pick.connect_selected_notify(move |d| {
        if let Some(face) = f.get(d.selected() as usize) {
            h.set_child(Some(&preview(&p, face, compact)));
        }
    });
    b.append(&pick);
    b.append(&holder);
    b.upcast()
}

impl Window {
    /// Opening a font: its preview, with Install
    pub(crate) fn show_font(&self, path: PathBuf) {
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let Some(faces) = load_faces(path.clone()).await else {
                if let Some(w) = Window::from_weak(&weak) {
                    w.toast(&tr!("Couldn’t read {}", name_of(&path)));
                }
                return;
            };
            let Some(w) = Window::from_weak(&weak) else { return };
            let title = faces[0].family.clone();
            let install = gtk::Button::builder().label("_Install").use_underline(true).css_classes(["suggested-action"]).build();
            let header = adw::HeaderBar::new();
            header.pack_start(&install);
            let body = preview_with_faces(&path, &faces, false);
            body.set_margin_top(18);
            body.set_margin_bottom(24);
            body.set_margin_start(24);
            body.set_margin_end(24);
            let scroll = gtk::ScrolledWindow::builder()
                .child(&body)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .propagate_natural_height(true)
                .build();
            let view = adw::ToolbarView::new();
            view.add_top_bar(&header);
            view.set_content(Some(&scroll));
            let dialog = adw::Dialog::builder().title(&title).content_width(760).content_height(640).child(&view).build();

            // (already there: the button says so, and does nothing)
            let b = install.clone();
            let f = faces.clone();
            glib::MainContext::default().spawn_local(async move {
                if installed(f).await {
                    b.set_label(t("Installed"));
                    b.set_sensitive(false);
                }
            });
            let p = path.clone();
            let ww = w.downgrade();
            install.connect_clicked(move |b| {
                let Some(w) = Window::from_weak(&ww) else { return };
                b.set_sensitive(false);
                let b = b.clone();
                w.install_fonts_then(vec![p.clone()], move |ok| {
                    if ok {
                        b.set_label(t("Installed"));
                    } else {
                        b.set_sensitive(true);
                    }
                });
            });
            dialog.present(Some(&w.gtk_window()));
        });
    }

    /// Install, Install All: copies the fonts into the user's fonts folder
    pub(crate) fn install_fonts(&self, paths: Vec<PathBuf>) {
        self.install_fonts_then(paths, |_| {});
    }

    fn install_fonts_then(&self, paths: Vec<PathBuf>, done: impl FnOnce(bool) + 'static) {
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let (tx, rx) = async_channel::bounded(1);
            let files = paths.clone();
            std::thread::spawn(move || {
                let _ = tx.send_blocking(fonts::install(&files));
            });
            let Ok(r) = rx.recv().await else { return };
            let ok = r.failed.is_empty();
            if let Some(w) = Window::from_weak(&weak) {
                w.toast(&installed_message(&paths, &r));
            }
            done(ok);
        });
    }
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn installed_message(paths: &[PathBuf], r: &fonts::Installed) -> String {
    if let [(name, why)] = r.failed.as_slice()
        && r.done == 0
    {
        return tr!("Couldn’t install {}: {}", name, why);
    }
    if !r.failed.is_empty() {
        return tr!("Installed {} of {} fonts. {} couldn’t be installed", r.done + r.already, paths.len(), r.failed.len());
    }
    match (paths, r.done) {
        ([one], 1) => tr!("Installed {}", fonts::faces(one).and_then(|f| f.into_iter().next()).map(|f| f.family).unwrap_or_else(|| name_of(one))),
        (_, 0) if paths.len() == 1 => t("This font is already installed").into(),
        (_, 0) => t("These fonts are already installed").into(),
        _ => tr!("Installed {} fonts", r.done + r.already),
    }
}
