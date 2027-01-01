// SPDX-License-Identifier: GPL-3.0-or-later
//! Location bar: Nautilus's path bar (nautilus-pathbar.c, its style.css
//! #NautilusPathBar): one rounded field of bold folder buttons, "/" between
//! them, the current folder's in full and the rest dimmed, then the Current
//! Folder Menu. It turns into an editable path entry (click the current
//! folder, or Ctrl+L). Tab completes folder names.

// (GtkEntryCompletion and its cell renderer, deprecated since GTK 4.10, are
// what Nautilus's location entry still uses for its completion list)
#![allow(deprecated)]

use tuck_core::i18n::t;
use tuck_core::tr;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use tuck_core::paths;

type OnNavigate = Rc<dyn Fn(gio::File)>;
type OnError = Rc<dyn Fn(String)>;

pub struct Inner {
    stack: gtk::Stack,
    crumbs: gtk::Box,
    menu: gtk::MenuButton,
    scroller: gtk::ScrolledWindow,
    entry: gtk::Entry,
    /// Nautilus's completion (nautilus-location-entry.c): the folders
    /// in the typed folder whose names start with what is typed
    #[allow(deprecated)]
    completion: gtk::EntryCompletion,
    #[allow(deprecated)]
    completions: gtk::ListStore,
    completion_cell: gtk::CellRendererText,
    /// The folder the completions were listed from, and whether hidden
    /// folders were included
    completed: RefCell<Option<(PathBuf, bool)>>,
    /// Set while the text is changed by Flamingo Files itself, not typed
    quiet: Cell<bool>,
    /// The text's length before the last change: a change that made it
    /// shorter (Backspace, Delete) gets no completion put in
    typed_len: Cell<usize>,
    current: RefCell<Option<gio::File>>,
    /// A server takes its bookmark's name: renamed there, renamed here
    bookmarks: RefCell<Option<gio::FileMonitor>>,
    on_navigate: RefCell<Option<OnNavigate>>,
    on_error: RefCell<Option<OnError>>,
}

#[derive(Clone)]
pub struct Breadcrumb(Rc<Inner>);

impl Breadcrumb {
    pub fn new() -> Self {
        let crumbs = gtk::Box::builder().css_classes(["crumbs"]).build();
        let scroller = gtk::ScrolledWindow::builder()
            .child(&crumbs)
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hexpand(true)
            .propagate_natural_width(true)
            .build();
        let entry = gtk::Entry::builder()
            .hexpand(true)
            .input_purpose(gtk::InputPurpose::Url)
            .build();
        entry.update_property(&[gtk::accessible::Property::Label(t("Location"))]);
        // (Nautilus's settings: no inline completion, the list pops up even
        // for one match, choosing one in it fills the entry)
        #[allow(deprecated)]
        let completions = gtk::ListStore::new(&[glib::Type::STRING]);
        #[allow(deprecated)]
        let completion = gtk::EntryCompletion::builder()
            .model(&completions)
            .inline_completion(false)
            .inline_selection(true)
            .popup_single_match(true)
            .build();
        let completion_cell = gtk::CellRendererText::builder().xpad(6).build();
        #[allow(deprecated)]
        {
            // (set_text_column packs a text cell of its own: without
            // clearing it, each path showed twice on its row)
            completion.set_text_column(0);
            completion.clear();
            completion.pack_start(&completion_cell, true);
            completion.add_attribute(&completion_cell, "text", 0);
            entry.set_completion(Some(&completion));
        }
        let stack = gtk::Stack::builder()
            .hexpand(true)
            .hhomogeneous(false)
            .css_classes(["location-bar"])
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(120)
            .build();
        // (the folder's own menu, as the view's background menu)
        let menu = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text(t("Current Folder Menu"))
            .css_classes(["flat"])
            .menu_model(&crate::menus::background_menu(false, true, false))
            .build();
        menu.update_property(&[gtk::accessible::Property::Label(t("Current Folder Menu"))]);
        let bar = gtk::Box::builder().hexpand(true).css_classes(["path-bar", "linked"]).build();
        bar.append(&scroller);
        bar.append(&menu);
        stack.add_named(&bar, Some("crumbs"));
        stack.add_named(&entry, Some("entry"));

        let bc = Breadcrumb(Rc::new(Inner {
            stack,
            crumbs,
            menu,
            scroller,
            entry,
            completion,
            completions,
            completion_cell,
            completed: RefCell::new(None),
            quiet: Cell::new(false),
            typed_len: Cell::new(0),
            current: RefCell::new(None),
            bookmarks: RefCell::new(None),
            on_navigate: RefCell::new(None),
            on_error: RefCell::new(None),
        }));
        bc.wire();
        bc
    }

    pub fn widget(&self) -> gtk::Widget {
        self.0.stack.clone().upcast()
    }

    pub fn connect_navigate(&self, f: impl Fn(gio::File) + 'static) {
        *self.0.on_navigate.borrow_mut() = Some(Rc::new(f));
    }

    pub fn connect_error(&self, f: impl Fn(String) + 'static) {
        *self.0.on_error.borrow_mut() = Some(Rc::new(f));
    }

    fn wire(&self) {
        if let Ok(m) = gio::File::for_path(tuck_core::bookmarks::file()).monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE) {
            let weak = Rc::downgrade(&self.0);
            m.connect_changed(move |_, _, _, ev| {
                use gio::FileMonitorEvent as E;
                if matches!(ev, E::ChangesDoneHint | E::Deleted | E::Created | E::Renamed | E::MovedIn)
                    && let Some(inner) = weak.upgrade()
                {
                    let at = inner.current.borrow().clone();
                    if let Some(at) = at.filter(|f| crate::address::uri(f).is_some()) {
                        Breadcrumb(inner).set_location(&at);
                    }
                }
            });
            *self.0.bookmarks.borrow_mut() = Some(m);
        }
        let weak = Rc::downgrade(&self.0);
        self.0.entry.connect_changed(move |_| {
            if let Some(inner) = weak.upgrade() {
                Breadcrumb(inner).update_completions();
            }
        });
        let weak = Rc::downgrade(&self.0);
        self.0.entry.connect_activate(move |e| {
            if let Some(inner) = weak.upgrade() {
                Breadcrumb(inner).submit(&e.text());
            }
        });

        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(&self.0);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(inner) = weak.upgrade() else { return glib::Propagation::Proceed };
            let bc = Breadcrumb(inner);
            match key {
                gdk::Key::Escape => {
                    bc.stop_editing();
                    glib::Propagation::Stop
                }
                gdk::Key::Tab => {
                    bc.complete();
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        self.0.entry.add_controller(keys);

        let focus = gtk::EventControllerFocus::new();
        let weak = Rc::downgrade(&self.0);
        focus.connect_leave(move |_| {
            if let Some(inner) = weak.upgrade() {
                // Leave edit mode when focus moves elsewhere.
                glib::idle_add_local_once(move || {
                    if !inner.entry.has_focus() {
                        inner.stack.set_visible_child_name("crumbs");
                    }
                });
            }
        });
        self.0.entry.add_controller(focus);
    }

    pub fn set_location(&self, file: &gio::File) {
        *self.0.current.borrow_mut() = Some(file.clone());
        let crumbs = &self.0.crumbs;
        while let Some(c) = crumbs.first_child() {
            crumbs.remove(&c);
        }
        let home = paths::home();
        // (a server by the name its bookmark has; its whole address is in the
        // entry, and in the tooltip)
        let steps = crate::address::uri(file).and_then(|u| {
            let mut steps = tuck_core::remote::breadcrumbs(&u)?;
            if let Some(name) = crate::address::server_name(&u) {
                steps[0].0 = name;
            }
            Some(steps)
        });
        // (a folder on a drive starts at the drive, by its sidebar name)
        let mut drive_icon: Option<String> = None;
        let segments: Vec<(String, gio::File)> = match file.path() {
            // a folder on another computer: its server, then its folders
            _ if steps.is_some() => steps.into_iter().flatten().map(|(label, uri)| (label, gio::File::for_uri(&uri))).collect(),
            // (an archive opened as a folder shows under its own path)
            Some(p) => {
                let drives = local_drives();
                let names: Vec<(std::path::PathBuf, String)> = drives.iter().map(|(m, n, _)| (m.clone(), n.clone())).collect();
                let (crumbs, on) = paths::breadcrumbs_on(&crate::archives_ui::shown_path(&p).unwrap_or(p), &home, &names);
                drive_icon = on.map(|i| drives[i].2.clone());
                crumbs
                .into_iter()
                .map(|c| {
                    let real = crate::archives_ui::working_path(&c.path).unwrap_or(c.path);
                    (c.label, gio::File::for_path(real))
                })
                .collect()
            }
            None => remote_segments(file),
        };
        let last = segments.len().saturating_sub(1);
        let scheme = file.uri_scheme();
        for (i, (label, target)) in segments.into_iter().enumerate() {
            let current = i == last;
            // The first is a place: Home, the computer's root (its icon
            // alone), Trash, Recent, or a server
            let icon = (i == 0).then_some(match (label.as_str(), scheme.as_deref()) {
                _ if drive_icon.is_some() => drive_icon.as_deref().unwrap_or_default(),
                ("Home", Some("file")) => "user-home-symbolic",
                ("Computer", Some("file")) => "drive-harddisk-symbolic",
                (_, Some("trash")) => "user-trash-symbolic",
                (_, Some("recent")) => "document-open-recent-symbolic",
                (_, Some("network")) => "tuck-server-symbolic",
                (_, Some("admin")) => "system-lock-screen-symbolic",
                _ => "folder-remote-symbolic",
            });
            let content = gtk::Box::builder().spacing(if icon.is_some() { 6 } else { 2 }).build();
            let dim = |w: &gtk::Widget| {
                if !current {
                    w.add_css_class("dim-label");
                }
            };
            if let Some(name) = icon {
                let img = gtk::Image::from_icon_name(name);
                dim(img.upcast_ref());
                content.append(&img);
            }
            if !(i == 0 && label == "Computer" && scheme.as_deref() == Some("file") && drive_icon.is_none()) {
                // (Home and Computer said in the user's language)
                let l = gtk::Label::builder().label(if i == 0 { tuck_core::i18n::t(&label) } else { label.as_str() }).single_line_mode(true).build();
                let attrs = gtk::pango::AttrList::new();
                attrs.insert(gtk::pango::AttrInt::new_weight(gtk::pango::Weight::Bold));
                l.set_attributes(Some(&attrs));
                if current {
                    l.set_halign(gtk::Align::Start);
                }
                dim(l.upcast_ref());
                content.append(&l);
            }
            let btn = gtk::Button::builder()
                .child(&content)
                .focus_on_click(false)
                .css_classes(["path-button"])
                .tooltip_text(crate::address::text(&target))
                .build();
            btn.update_property(&[gtk::accessible::Property::Label(if i == 0 { tuck_core::i18n::t(&label) } else { label.as_str() })]);
            if i > 0 {
                let sep = gtk::Label::builder().label("/").css_classes(["dim-label"]).build();
                sep.set_accessible_role(gtk::AccessibleRole::Presentation);
                crumbs.append(&sep);
            }
            let weak = Rc::downgrade(&self.0);
            if current {
                // The current folder takes the rest of the bar; pressing it
                // edits the path.
                btn.add_css_class("current-dir");
                btn.set_hexpand(true);
                btn.update_state(&[gtk::accessible::State::Selected(Some(true))]);
                btn.connect_clicked(move |_| {
                    if let Some(inner) = weak.upgrade() {
                        Breadcrumb(inner).edit();
                    }
                });
            } else {
                btn.connect_clicked(move |_| {
                    if let Some(inner) = weak.upgrade() {
                        let cb = inner.on_navigate.borrow().clone();
                        if let Some(cb) = cb {
                            cb(target.clone());
                        }
                    }
                });
            }
            crumbs.append(&btn);
        }
        // (the folder menu: a Trash or read-only folder has fewer entries)
        let in_trash = scheme.as_deref() == Some("trash");
        let writable = crate::admin_ui::is_admin(file) || file.path().is_some_and(|p| std::fs::metadata(&p).is_ok_and(|m| !m.permissions().readonly()));
        let can_admin = crate::admin_ui::as_admin(file).is_some();
        self.0.menu.set_menu_model(Some(&crate::menus::background_menu(in_trash, writable, can_admin)));
        // Keep the current folder visible on long paths.
        let adj = self.0.scroller.hadjustment();
        glib::idle_add_local_once(move || {
            adj.set_value(adj.upper());
            // A shorter path that fits leaves upper == page_size, so nothing
            // would tell the header the path now has room to spare.
            adj.emit_by_name::<()>("changed", &[]);
        });
        self.0.stack.set_visible_child_name("crumbs");
    }

    pub fn edit(&self) {
        let text = self
            .0
            .current
            .borrow()
            .as_ref()
            .map(crate::address::text)
            .unwrap_or_default();
        self.0.quiet.set(true);
        self.0.entry.set_text(&text);
        self.0.quiet.set(false);
        self.0.typed_len.set(text.chars().count());
        self.0.stack.set_visible_child_name("entry");
        self.0.entry.grab_focus();
        self.0.entry.set_position(-1);
    }

    fn stop_editing(&self) {
        self.0.stack.set_visible_child_name("crumbs");
    }

    /// The folder shown, as typed paths read it (inside an archive opened
    /// as a folder: under the archive's path)
    fn cwd(&self) -> std::path::PathBuf {
        let p = self.0.current.borrow().as_ref().and_then(|f| f.path()).unwrap_or_else(paths::home);
        crate::archives_ui::shown_path(&p).unwrap_or(p)
    }

    fn submit(&self, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            self.stop_editing();
            return;
        }
        let file = if text.contains("://") && !text.starts_with("file://") {
            gio::File::for_uri(&tuck_core::remote::typed(text))
        } else {
            let p = paths::expand_input(text, &self.cwd(), &paths::home());
            gio::File::for_path(crate::archives_ui::working_path(&p).unwrap_or(p))
        };
        let is_local = file.path().is_some();
        if is_local {
            let ty = file.query_file_type(gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE);
            if ty != gio::FileType::Directory {
                let msg = if ty == gio::FileType::Unknown {
                    tr!("“{}” doesn't exist. Check the spelling and try again.", text)
                } else {
                    tr!("“{}” is a file, not a folder.", text)
                };
                let cb = self.0.on_error.borrow().clone();
                if let Some(cb) = cb {
                    cb(msg);
                }
                return;
            }
        }
        self.stop_editing();
        let cb = self.0.on_navigate.borrow().clone();
        if let Some(cb) = cb {
            cb(file);
        }
    }

    /// The folder a typed path or address names ("" the one shown), to read
    /// its names from. None for an address whose server is not connected.
    fn typed_folder(&self, typed: &str) -> Option<std::path::PathBuf> {
        if typed.contains("://") {
            return gio::File::for_uri(&tuck_core::remote::typed(typed)).path();
        }
        let dir = if typed.is_empty() { self.cwd() } else { paths::expand_input(typed, &self.cwd(), &paths::home()) };
        Some(crate::archives_ui::working_path(&dir).unwrap_or(dir))
    }

    /// As Nautilus's location entry: list the folders of the folder being
    /// typed (hidden ones only once a "." is typed), show those that match,
    /// and put their common start into the entry, selected
    #[allow(deprecated)]
    fn update_completions(&self) {
        // (only while the path is being edited: the entry's own focus is
        // on its text inside it, so has_focus() can't tell)
        if self.0.quiet.get() || self.0.stack.visible_child_name().as_deref() != Some("entry") {
            return;
        }
        let typed = self.0.entry.text().to_string();
        let grew = typed.chars().count() > self.0.typed_len.replace(typed.chars().count());
        let (typed_dir, prefix) = match typed.rfind('/') {
            Some(i) => (&typed[..=i], &typed[i + 1..]),
            None => ("", typed.as_str()),
        };
        let remote = typed.contains("://");
        let Some(dir) = self.typed_folder(typed_dir) else {
            self.0.completions.clear();
            *self.0.completed.borrow_mut() = None;
            return;
        };
        let hidden = prefix.starts_with('.');
        let key = (dir.clone(), hidden);
        if self.0.completed.borrow().as_ref() != Some(&key) {
            self.0.completions.clear();
            let mut names: Vec<String> = std::fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| hidden || !n.starts_with('.'))
                .collect();
            names.sort_by_key(|n| n.to_lowercase());
            for n in names {
                let n = if remote { tuck_core::remote::readable_name(&n) } else { n };
                self.0.completions.set(&self.0.completions.append(), &[(0, &format!("{typed_dir}{n}/"))]);
            }
            *self.0.completed.borrow_mut() = Some(key);
        }
        // (the typed folder's part dimmed in the list, as Nautilus's)
        let attrs = gtk::pango::AttrList::new();
        let mut dim = gtk::pango::AttrInt::new_foreground_alpha(u16::MAX / 2);
        dim.set_start_index(0);
        dim.set_end_index(typed_dir.len() as u32);
        attrs.insert(dim);
        self.0.completion_cell.set_property("attributes", &attrs);
        self.0.completion.complete();
        // Typing at the end: the matches' common start goes in, selected,
        // so typing on replaces it (as Nautilus, only after text was added:
        // deleting must be able to take the completion away)
        if grew && !prefix.is_empty() && self.0.entry.position() == typed.chars().count() as i32 {
            let inner = self.0.clone();
            glib::idle_add_local_once(move || {
                inner.quiet.set(true);
                inner.completion.insert_prefix();
                inner.quiet.set(false);
            });
        }
    }

    fn complete(&self) {
        let typed = self.0.entry.text().to_string();
        let expanded = if typed.contains("://") {
            // (the folder it is in, when its server is connected)
            let (dir, name) = typed.split_at(typed.rfind('/').map_or(0, |i| i + 1));
            match self.typed_folder(dir) {
                Some(d) => d.join(name),
                None => return self.0.entry.error_bell(),
            }
        } else {
            paths::expand_input(&typed, &self.cwd(), &paths::home())
        };
        // expand_input normalizes away a trailing slash; keep the intent.
        let expanded = crate::archives_ui::working_path(&expanded).unwrap_or(expanded);
        let expanded = if typed.ends_with('/') { expanded.join("") } else { expanded };
        if let Some(done) = paths::complete(&typed, Path::new(&expanded), false) {
            self.0.entry.set_text(&done);
            self.0.entry.set_position(-1);
        } else {
            self.0.entry.error_bell();
        }
    }
}

/// Segments for non-local locations: one crumb per URI path component.
/// The drive mounted at `path` exactly, by its sidebar name
pub(crate) fn drive_named(path: &Path) -> Option<String> {
    local_drives().into_iter().find(|(m, _, _)| m == path).map(|(_, n, _)| n)
}

/// Where a folder is, as the bar shows it: "Beta/Photos" for one on a
/// drive (not under Home), else its usual address
pub(crate) fn place_text(file: &gio::File) -> String {
    if let Some(p) = file.path() {
        let drives: Vec<(PathBuf, String)> = local_drives().into_iter().map(|(m, n, _)| (m, n)).collect();
        if let (crumbs, Some(_)) = paths::breadcrumbs_on(&p, &paths::home(), &drives) {
            return crumbs.iter().map(|c| c.label.as_str()).collect::<Vec<_>>().join("/");
        }
    }
    crate::address::label(file)
}

/// The drives a local folder can be on, as the sidebar names them: the
/// user's other partitions (their label, else Home Disk or their folder's
/// name) and the mounts (a USB stick, a disk mounted in /run/media), each
/// with its icon (a symbol chosen in its Properties, else its own)
fn local_drives() -> Vec<(std::path::PathBuf, String, String)> {
    let chosen = tuck_core::driveicons::load();
    let look = |key: Option<String>, own: String| {
        key.and_then(|k| chosen.get(&k).cloned()).filter(|l| !tuck_core::driveicons::is_image(l)).unwrap_or(own)
    };
    let home = paths::home();
    let mut out: Vec<(std::path::PathBuf, String, String)> = Vec::new();
    // the system drive, by its label: Alpha / etc (only when it has one)
    let root = std::path::Path::new("/");
    if let Some(dev) = crate::sidebar::device_of_mount(root)
        && let Some(name) = tuck_core::drives::label(&dev)
    {
        let key = tuck_core::driveicons::key(None, Some(&dev), Some(root), None);
        out.push((root.to_path_buf(), name, look(key, "drive-harddisk-symbolic".into())));
    }
    // (disks in /run/media, from the mount table: known before GIO says them)
    let table = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    let mounted = tuck_core::drives::removable_mounts(&table);
    for p in tuck_core::drives::list() {
        let name = tuck_core::drives::label(&p.device).unwrap_or_else(|| {
            if home.starts_with(&p.mount) {
                t("Home Disk").to_string()
            } else {
                p.mount.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.mount.display().to_string())
            }
        });
        let key = tuck_core::driveicons::key(None, Some(&p.device), Some(&p.mount), None);
        out.push((p.mount.clone(), name, look(key, "drive-harddisk-symbolic".into())));
    }
    for m in gio::VolumeMonitor::get().mounts() {
        let Some(p) = m.root().path().filter(|p| !p.to_string_lossy().contains("/gvfs/")) else { continue };
        if m.is_shadowed() || p == std::path::Path::new("/") || out.iter().any(|(q, _, _)| *q == p) {
            continue;
        }
        let own = m
            .symbolic_icon()
            .downcast_ref::<gio::ThemedIcon>()
            .and_then(|t| t.names().first().map(|s| s.to_string()))
            .unwrap_or_else(|| "drive-removable-media-symbolic".into());
        let uuid = m.volume().and_then(|v| v.identifier("uuid")).map(|u| u.to_string());
        let device = m.volume().and_then(|v| v.identifier("unix-device")).map(|d| d.to_string());
        let key = tuck_core::driveicons::key(uuid.as_deref(), device.as_deref(), Some(&p), None);
        out.push((p, m.name().to_string(), look(key, own)));
    }
    for p in mounted {
        if out.iter().any(|(q, _, _)| *q == p.mount) {
            continue;
        }
        let name = tuck_core::drives::label(&p.device)
            .unwrap_or_else(|| p.mount.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        let key = tuck_core::driveicons::key(None, Some(&p.device), Some(&p.mount), None);
        out.push((p.mount, name, look(key, "drive-removable-media-symbolic".into())));
    }
    out
}

fn remote_segments(file: &gio::File) -> Vec<(String, gio::File)> {
    let mut chain = Vec::new();
    let mut cur = Some(file.clone());
    while let Some(f) = cur {
        let label = if f.parent().is_none() {
            let uri = f.uri().to_string();
            match f.uri_scheme().as_deref() {
                Some("trash") => t("Trash").to_string(),
                Some("recent") => t("Recent").to_string(),
                Some("network") => t("Network").to_string(),
                Some("admin") => t("Administrator").to_string(),
                _ => uri.trim_end_matches('/').to_string(),
            }
        } else {
            f.basename().map(|b| b.to_string_lossy().into_owned()).unwrap_or_default()
        };
        cur = f.parent();
        chain.push((label, f));
    }
    chain.reverse();
    chain
}
