// SPDX-License-Identifier: GPL-3.0-or-later
//! `FileItem`: the GObject every list model holds.
//!
//! It is built either from the core's fast local lister (`RawEntry`) or from
//! a `gio::FileInfo` (remote and virtual locations, live updates). Everything
//! sorting needs is cached in `EntryMeta`, so sorting 100k items never touches
//! GIO or allocates. The `gio::File` and icon are created lazily.

use tuck_core::i18n::t;
use std::cell::{Cell, OnceCell, Ref, RefCell};
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use tuck_core::group::{Group, group_now};
use tuck_core::listing::RawEntry;
use tuck_core::sort::SortKey;
use tuck_core::{EntryKind, EntryMeta};

/// Attributes requested from GIO (non-local locations and live updates).
/// Only `fast-content-type`, guessed from the name, so files are never opened.
pub const ATTRS: &str = "standard::name,standard::display-name,standard::type,standard::size,\
standard::icon,standard::fast-content-type,standard::is-hidden,standard::is-backup,\
standard::is-symlink,standard::symlink-target,standard::target-uri,time::modified,time::created,\
trash::orig-path,trash::deletion-date";

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct FileItem {
        pub parent: OnceCell<gio::File>,
        pub raw_name: RefCell<OsString>,
        pub file: OnceCell<gio::File>,
        pub meta: RefCell<EntryMeta>,
        pub hidden: Cell<bool>,
        pub content_type: RefCell<String>,
        pub icon: RefCell<Option<gio::Icon>>,
        pub icon_gen: Cell<u32>,
        /// The icon GIO gave, kept as it is (places on the Network page)
        pub own_icon: RefCell<Option<gio::Icon>>,
        /// A launcher's Name= (read once)
        pub launcher_name: OnceCell<Option<String>>,
        pub is_symlink: Cell<bool>,
        pub link_target: RefCell<Option<String>>,
        pub created: Cell<Option<i64>>,
        pub target_uri: RefCell<Option<String>>,
        pub group: RefCell<Option<(SortKey, Group)>>,
        /// For items listed in trash:///.
        pub trash_orig: RefCell<Option<std::path::PathBuf>>,
        pub trash_deleted: RefCell<Option<String>>,
        /// Search relevance (higher is better).
        pub score: Cell<i32>,
        pub in_content: Cell<bool>,
        /// Git state, once the folder's status is known.
        pub git: Cell<Option<tuck_core::git::State>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FileItem {
        const NAME: &'static str = "TuckFileItem";
        type Type = super::FileItem;
    }

    impl ObjectImpl for FileItem {}
}

glib::wrapper! {
    pub struct FileItem(ObjectSubclass<imp::FileItem>);
}

impl FileItem {
    /// From the fast local lister. `parent` is the listed folder.
    pub fn from_raw(parent: &gio::File, e: RawEntry) -> Self {
        let obj: Self = glib::Object::new();
        let imp = obj.imp();
        imp.parent.set(parent.clone()).expect("set once");
        let mut meta = e.meta;
        let ct = guess_content_type(&meta.name, meta.kind == EntryKind::Directory);
        // (what the file's first bytes say: read by the lister, on its thread)
        let ct = font_or_template_sniffed(ct, &e.sniff);
        meta.type_name = describe_sniffed(&meta.name, &ct, &e.sniff);
        imp.hidden.set(meta.is_hidden() || parent.path().is_some_and(|d| tuck_core::hiddenset::contains(&d.join(&e.name))));
        imp.is_symlink.set(e.is_symlink);
        *imp.link_target.borrow_mut() = e.link_target.map(|p| p.to_string_lossy().into_owned());
        imp.created.set(e.created);
        *imp.content_type.borrow_mut() = ct;
        *imp.meta.borrow_mut() = meta;
        *imp.raw_name.borrow_mut() = e.name;
        obj
    }

    /// From GIO, for `file` itself.
    pub fn from_info(file: gio::File, info: gio::FileInfo) -> Self {
        let obj: Self = glib::Object::new();
        if let Some(p) = file.parent() {
            let _ = obj.imp().parent.set(p);
        }
        obj.imp().file.set(file).expect("set once");
        obj.set_info(&info);
        obj
    }

    /// From GIO, for a child of `parent`.
    pub fn from_child(parent: &gio::File, info: gio::FileInfo) -> Self {
        Self::from_info(parent.child(info.name()), info)
    }

    fn set_info(&self, info: &gio::FileInfo) {
        let imp = self.imp();
        let kind = match info.file_type() {
            gio::FileType::Directory | gio::FileType::Mountable => EntryKind::Directory,
            gio::FileType::Regular | gio::FileType::SymbolicLink => EntryKind::File,
            _ => EntryKind::Other,
        };
        let ct = attr(info, "standard::fast-content-type")
            .or_else(|| attr(info, "standard::content-type"))
            .unwrap_or_else(|| guess_content_type(&info.display_name(), kind == EntryKind::Directory));
        let ct = font_or_template(&info.display_name(), ct, imp.file.get().and_then(|f| f.path()).as_deref());
        let meta = EntryMeta::new(
            info.display_name().to_string(),
            kind,
            info.size().max(0) as u64,
            info.modification_date_time().map(|d| d.to_unix()).unwrap_or(0),
            describe_named(&info.display_name(), &ct, None),
        );
        imp.hidden.set(
            info.is_hidden()
                || info.is_backup()
                || meta.is_hidden()
                || imp.file.get().and_then(|f| f.path()).is_some_and(|p| tuck_core::hiddenset::contains(&p)),
        );
        imp.is_symlink.set(info.is_symlink());
        *imp.link_target.borrow_mut() = if info.is_symlink() {
            attr(info, "standard::symlink-target")
        } else {
            None
        };
        if info.has_attribute("time::created") {
            imp.created.set(Some(info.attribute_uint64("time::created") as i64));
        }
        *imp.target_uri.borrow_mut() = attr(info, "standard::target-uri").filter(|s| !s.is_empty());
        *imp.icon.borrow_mut() = info.icon();
        // (a place on the Network page shows what it is, a server or a
        // share, as GVfs or discovery says, not a folder)
        let network = imp.file.get().is_some_and(|f| f.uri_scheme().as_deref() == Some("network"));
        *imp.own_icon.borrow_mut() = if network { info.icon() } else { None };
        *imp.trash_orig.borrow_mut() = attr_bytes_path(info, "trash::orig-path");
        *imp.trash_deleted.borrow_mut() = attr(info, "trash::deletion-date");
        *imp.raw_name.borrow_mut() = info.name().into_os_string();
        *imp.content_type.borrow_mut() = ct;
        *imp.meta.borrow_mut() = meta;
        *imp.group.borrow_mut() = None;
    }

    /// Run `f` with this item's group for `key`, computing it once.
    pub fn with_group<R>(&self, key: SortKey, f: impl FnOnce(&Group) -> R) -> R {
        let imp = self.imp();
        {
            let cached = imp.group.borrow();
            if let Some((k, g)) = cached.as_ref()
                && *k == key {
                    return f(g);
                }
        }
        let g = group_now(&imp.meta.borrow(), key);
        let r = f(&g);
        *imp.group.borrow_mut() = Some((key, g));
        r
    }

    pub fn file(&self) -> gio::File {
        let imp = self.imp();
        imp.file
            .get_or_init(|| {
                let parent = imp.parent.get().expect("item has a parent or a file");
                parent.child(&*imp.raw_name.borrow())
            })
            .clone()
    }

    pub fn meta(&self) -> Ref<'_, EntryMeta> {
        self.imp().meta.borrow()
    }

    pub fn name(&self) -> String {
        self.imp().meta.borrow().name.clone()
    }

    /// A program's launcher (a .desktop file), shown with its program's
    /// icon and without its extension, and started when opened
    pub fn is_launcher(&self) -> bool {
        !self.is_dir() && self.imp().meta.borrow().name.ends_with(".desktop")
    }

    /// The name as the views show it: a launcher's without ".desktop" (the
    /// whole name comes back in Rename)
    /// (a launcher's own name, as its menu shows it: Name=, in the
    /// desktop's language; else the file's name without ".desktop")
    pub fn display_name(&self) -> String {
        let name = self.name();
        if self.is_launcher()
            && let Some(n) = self
                .imp()
                .launcher_name
                .get_or_init(|| self.path().and_then(|p| desktop_name(&p)))
                .clone()
        {
            return n;
        }
        match name.strip_suffix(".desktop") {
            Some(stem) if !self.is_dir() && !stem.is_empty() => stem.to_string(),
            _ => name,
        }
    }

    /// The on-disk name, used to match monitor events.
    pub fn raw_name(&self) -> OsString {
        self.imp().raw_name.borrow().clone()
    }

    pub fn raw_name_eq(&self, name: &std::ffi::OsStr) -> bool {
        self.imp().raw_name.borrow().as_bytes() == name.as_bytes()
    }

    pub fn is_dir(&self) -> bool {
        self.imp().meta.borrow().is_dir()
    }

    pub fn is_hidden(&self) -> bool {
        self.imp().hidden.get()
    }

    pub fn git(&self) -> Option<tuck_core::git::State> {
        self.imp().git.get()
    }

    pub fn set_git(&self, s: Option<tuck_core::git::State>) {
        self.imp().git.set(s);
    }

    pub fn is_symlink(&self) -> bool {
        self.imp().is_symlink.get()
    }

    pub fn link_target(&self) -> Option<String> {
        self.imp().link_target.borrow().clone()
    }

    pub fn created(&self) -> Option<i64> {
        self.imp().created.get()
    }

    pub fn content_type(&self) -> String {
        self.imp().content_type.borrow().clone()
    }

    /// Icon in the current icon style (recomputed after style changes).
    pub fn icon(&self) -> gio::Icon {
        let imp = self.imp();
        if let Some(i) = imp.own_icon.borrow().as_ref() {
            return i.clone();
        }
        // (a folder with a picture of its own, Properties › Customization)
        if self.is_dir()
            && let Some(img) = self.path().as_deref().and_then(crate::foldericons_ui::image)
        {
            return gio::FileIcon::new(&gio::File::for_path(img)).upcast();
        }
        let generation = crate::theme_ui::icon_generation();
        if imp.icon_gen.get() == generation
            && let Some(i) = imp.icon.borrow().as_ref() {
                return i.clone();
            }
        let name = imp.meta.borrow().name.clone();
        // (a folder with a symbol of its own: the plain folder under it,
        // not Documents' or Music's, which bring theirs)
        let path = if self.is_dir() { self.path().filter(|p| crate::foldericons_ui::get(p).is_none()) } else { None };

        // (a launcher: its program's own icon, as Nautilus and Dolphin show it)
        let icon = self
            .is_launcher()
            .then(|| self.path().and_then(|p| desktop_icon(&p)))
            .flatten()
            .or_else(|| crate::theme_ui::sniffed_icon(&name, &imp.content_type.borrow()))
            .unwrap_or_else(|| crate::theme_ui::file_icon(&name, self.is_dir(), path.as_deref()));
        *imp.icon.borrow_mut() = Some(icon.clone());
        imp.icon_gen.set(generation);
        icon
    }

    pub fn score(&self) -> i32 {
        self.imp().score.get()
    }

    /// Mark as a search result.
    pub fn set_found(&self, score: i32, in_content: bool) {
        self.imp().score.set(score);
        self.imp().in_content.set(in_content);
    }

    pub fn found_in_content(&self) -> bool {
        self.imp().in_content.get()
    }

    /// Original location and deletion date, for items in the trash.
    pub fn trash_info(&self) -> Option<(std::path::PathBuf, Option<String>)> {
        let imp = self.imp();
        let orig = imp.trash_orig.borrow().clone()?;
        Some((orig, imp.trash_deleted.borrow().clone()))
    }

    /// Local path of the item (following trash and mountable targets).
    pub fn path(&self) -> Option<std::path::PathBuf> {
        self.target().path()
    }

    /// For mountables (trash, network) the item points elsewhere.
    pub fn target(&self) -> gio::File {
        match self.imp().target_uri.borrow().as_deref() {
            Some(uri) => gio::File::for_uri(uri),
            None => self.file(),
        }
    }
}

fn attr_bytes_path(info: &gio::FileInfo, name: &str) -> Option<std::path::PathBuf> {
    if !info.has_attribute(name) {
        return None;
    }
    info.attribute_byte_string(name).map(|s| std::path::PathBuf::from(s.as_str()))
}

fn attr(info: &gio::FileInfo, name: &str) -> Option<String> {
    if info.has_attribute(name) {
        info.attribute_string(name).map(|s| s.to_string())
    } else {
        None
    }
}

thread_local! {
    static TYPE_BY_SUFFIX: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
    static DESCRIPTIONS: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// Content type from the name, cached by suffix: 100,000 files with a
/// handful of extensions cost a handful of lookups.
fn guess_content_type(name: &str, is_dir: bool) -> String {
    if is_dir {
        return "inode/directory".into();
    }
    let lower = name.to_lowercase();
    let suffix = match lower.rfind('.') {
        Some(i) if i > 0 => {
            // Keep compound suffixes like .tar.gz distinct.
            let before = &lower[..i];
            match before.rfind('.') {
                Some(j) if &before[j..] == ".tar" => Some(lower[j..].to_string()),
                _ => Some(lower[i..].to_string()),
            }
        }
        _ => None,
    };
    let guess = || gio::content_type_guess(Some(name), None::<&[u8]>).0.to_string();
    match suffix {
        Some(s) => TYPE_BY_SUFFIX.with(|m| m.borrow_mut().entry(s).or_insert_with(guess).clone()),
        None => guess(),
    }
}

/// A .otf is an OpenType font or an OpenDocument formula template, and
/// shared-mime-info's guess by name says the template (and offers
/// LibreOffice Math): its first bytes tell them apart (a template is a zip)
///
/// Video game music too: shared-mime-info calls a .psf a console font and
/// a .spc a certificate, so it gets a document's icon and no player; its
/// first bytes say what it is (an audio type: the music icon)
fn font_or_template_sniffed(ct: String, sn: &tuck_core::listing::Sniffed) -> String {
    if let Some((music, _)) = sn.music.filter(|m| !m.0.is_empty()) {
        return music.into();
    }
    if ct == "application/vnd.oasis.opendocument.formula-template" && sn.otf_font {
        return "font/otf".into();
    }
    ct
}

fn describe_sniffed(name: &str, content_type: &str, sn: &tuck_core::listing::Sniffed) -> String {
    if let Some(k) = sn.music.map(|m| m.1).or_else(|| tuck_core::vgm::type_label(content_type)) {
        return k.into();
    }
    let lower = name.to_lowercase();
    if lower.ends_with(".obj") {
        return t("Wavefront .OBJ file").into();
    }
    if lower.ends_with(".3ds") && sn.studio_3ds {
        return t("3D Studio model").into();
    }
    if sn.wireguard {
        return t("WireGuard configuration").into();
    }
    describe(content_type)
}

fn font_or_template(name: &str, ct: String, path: Option<&std::path::Path>) -> String {
    if let Some(music) = path.and_then(tuck_core::vgm::content_type) {
        return music.into();
    }
    if ct == "application/vnd.oasis.opendocument.formula-template"
        && name.to_ascii_lowercase().ends_with(".otf")
        && path.is_some_and(tuck_core::fonts::looks_like_font)
    {
        return "font/otf".into();
    }
    ct
}

/// The type's description, where the name says better than the system's
/// guess: shared-mime-info calls every .obj Windows object code, and here
/// .obj is the 3D viewer's Wavefront model. A .3ds is a 3D Studio model
/// or a Nintendo 3DS game, which its first bytes tell apart; a .psf is a
/// console font or game music, a .spc a certificate or SNES music.
fn describe_named(name: &str, content_type: &str, path: Option<&std::path::Path>) -> String {
    let lower = name.to_lowercase();
    if let Some(k) = path.and_then(tuck_core::vgm::kind).or_else(|| tuck_core::vgm::type_label(content_type)) {
        return k.into();
    }
    if lower.ends_with(".obj") {
        return t("Wavefront .OBJ file").into();
    }
    if lower.ends_with(".3ds") && path.is_some_and(tuck_core::model3d::is_3d_studio) {
        return t("3D Studio model").into();
    }
    if lower.ends_with(".conf") && path.is_some_and(tuck_core::wireguard::is_config_file) {
        return t("WireGuard configuration").into();
    }
    describe(content_type)
}

fn describe(content_type: &str) -> String {
    // (a Windows program, which shared-mime-info calls "DOS/Windows
    // executable": named as Flamingo names it everywhere)
    if matches!(content_type, "application/x-ms-dos-executable" | "application/x-msdownload" | "application/vnd.microsoft.portable-executable" | "application/x-dosexec") {
        return t("Windows application").into();
    }
    DESCRIPTIONS.with(|d| {
        d.borrow_mut()
            .entry(content_type.to_string())
            .or_insert_with(|| gio::content_type_get_description(content_type).to_string())
            .clone()
    })
}

/// A launcher's [Desktop Entry] (it is small: a bigger file is not one)
fn desktop_entry(path: &std::path::Path) -> Option<glib::KeyFile> {
    use std::io::Read;
    let mut text = String::new();
    std::fs::File::open(path).ok()?.take(64 * 1024).read_to_string(&mut text).ok()?;
    let keys = glib::KeyFile::new();
    keys.load_from_data(&text, glib::KeyFileFlags::NONE).ok()?;
    keys.has_group("Desktop Entry").then_some(keys)
}

/// A launcher's Name=, in the desktop's language where it has one
pub fn desktop_name(path: &std::path::Path) -> Option<String> {
    let keys = desktop_entry(path)?;
    let name = keys.locale_string("Desktop Entry", "Name", None).ok()?;
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// A launcher's Icon=: a file, or a name in the icon theme (an unknown name
/// falls back to a program's generic icon). (Asked for alone: GTK takes the
/// first of several names the theme in use has, before looking in hicolor,
/// where apps keep theirs, so with the generic icon beside it the app's
/// own never showed.)
pub fn desktop_icon(path: &std::path::Path) -> Option<gio::Icon> {
    let keys = desktop_entry(path)?;
    let icon = keys.string("Desktop Entry", "Icon").ok()?;
    let icon = icon.trim();
    if icon.is_empty() {
        return None;
    }
    if icon.starts_with('/') {
        let f = std::path::Path::new(icon);
        return f.exists().then(|| gio::FileIcon::new(&gio::File::for_path(f)).upcast());
    }
    let known = gtk::gdk::Display::default().is_none_or(|d| gtk::IconTheme::for_display(&d).has_icon(icon));
    Some(gio::ThemedIcon::new(if known { icon } else { "application-x-executable" }).upcast())
}
