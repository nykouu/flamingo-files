// SPDX-License-Identifier: GPL-3.0-or-later
//! Places sidebar, as Nautilus's (nautilus-sidebar.c): sections with a
//! line between them and no titles. Home, Recent, Trash and Network; the
//! bookmarks (the GTK bookmarks file, shared with Nautilus and GTK's file
//! dialogs: Desktop, Documents… are bookmarks too, so they can be removed);
//! the drives, with how full each is, and the servers connected to; then
//! the tags. Dragging a folder over it shows Nautilus's "New bookmark" row.

use tuck_core::i18n::t;
use tuck_core::tr;
use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use tuck_core::format;
use tuck_core::paths::{UserDir, UserDirs};

#[derive(Clone)]
enum Target {
    File(gio::File),
    /// An unmounted volume; activating it mounts it first.
    Volume(gio::Volume),
    /// A tag: activating it searches for files with it.
    Tag(String),
    /// "New bookmark": the drop area shown while a folder is dragged.
    NewBookmark,
}

type OnOpen = Rc<dyn Fn(gio::File)>;
/// Open elsewhere: in a new tab (false) or a new window (true)
type OnOpenIn = Rc<dyn Fn(gio::File, bool)>;
type OnMessage = Rc<dyn Fn(String)>;
type OnTag = Rc<dyn Fn(String)>;
type OnDrop = Rc<dyn Fn(Vec<gio::File>, gio::File, gtk::gdk::DragAction)>;

pub struct Inner {
    root: gtk::Box,
    list: gtk::ListBox,
    rows: RefCell<Vec<(gtk::ListBoxRow, Option<Target>)>>,
    monitor: gio::VolumeMonitor,
    stack: gtk::Stack,
    folders: crate::folders_ui::FoldersPanel,
    folders_button: gtk::ToggleButton,
    places_button: gtk::ToggleButton,
    on_open: RefCell<Option<OnOpen>>,
    on_open_in: RefCell<Option<OnOpenIn>>,
    on_message: RefCell<Option<OnMessage>>,
    on_tag: RefCell<Option<OnTag>>,
    on_drop: RefCell<Option<OnDrop>>,
    /// Rows that are user bookmarks, with their URI.
    bookmark_rows: RefCell<Vec<(gtk::ListBoxRow, String)>>,
    /// Rows that are drives, with their block device (/dev/…) and name:
    /// their menu opens them in Disks or renames them.
    drive_rows: RefCell<Vec<DriveRow>>,
    bookmarks_monitor: RefCell<Option<gio::FileMonitor>>,
    tags: RefCell<Vec<String>>,
    current: RefCell<Option<gio::File>>,
    /// Which section each row belongs to: a line goes between sections.
    sections: RefCell<Vec<(String, gtk::ListBoxRow)>>,
    /// The "New bookmark" row, shown while a folder is dragged over.
    new_bookmark: RefCell<Option<gtk::ListBoxRow>>,
    /// The bookmark being dragged to a new place, and the row marked where
    /// it would go
    dragged: RefCell<Option<String>>,
    drop_mark: RefCell<Option<gtk::ListBoxRow>>,
    building: RefCell<String>,
}

/// A drive's or a connected server's row, for its menu
#[derive(Clone)]
struct DriveRow {
    row: gtk::ListBoxRow,
    name: String,
    /// "/dev/…", when it has one
    device: Option<String>,
    /// What "Unmount" unmounts, when it can be
    mount: Option<gio::Mount>,
    /// What its own look is kept by (tuck_core::driveicons)
    key: Option<String>,
    /// Where it is, when mounted
    root: Option<gio::File>,
    /// Its own icon, under a look chosen for it
    own_icon: String,
}

#[derive(Clone)]
pub struct Sidebar(Rc<Inner>);

impl Sidebar {
    pub fn new() -> Self {
        let list = gtk::ListBox::builder()
            .css_classes(["navigation-sidebar", "places"])
            .selection_mode(gtk::SelectionMode::Single)
            .build();
        list.update_property(&[gtk::accessible::Property::Label(t("Places"))]);
        let scroller = gtk::ScrolledWindow::builder()
            .child(&list)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();

        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["tuck-sidebar"])
            .build();
        // Places, or the Folders tree (F7).
        let folders = crate::folders_ui::FoldersPanel::new();
        let stack = gtk::Stack::builder().vexpand(true).transition_type(gtk::StackTransitionType::Crossfade).transition_duration(150).build();
        stack.add_named(&scroller, Some("places"));
        stack.add_named(&folders.widget(), Some("folders"));
        root.append(&stack);
        // Bottom bar: [Places | Folders]  ⚙  🧹
        let places_button = gtk::ToggleButton::builder().label(t("Places")).active(true).build();
        let folders_button = gtk::ToggleButton::builder().label(t("Folders")).group(&places_button).tooltip_text(t("Folders (F7)")).build();
        let switcher = gtk::Box::builder().css_classes(["linked", "sidebar-switcher"]).hexpand(true).halign(gtk::Align::Start).valign(gtk::Align::Center).build();
        switcher.append(&places_button);
        switcher.append(&folders_button);
        let tools = gtk::Box::builder().spacing(4).css_classes(["sidebar-tools"]).build();
        tools.append(&switcher);
        for (icon, tip, action) in [("tuck-settings-symbolic", t("Preferences (Ctrl+,)"), "app.preferences"), ("tuck-cleaner-symbolic", t("Cleaner"), "win.cleaner")] {
            let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).action_name(action).valign(gtk::Align::Center).css_classes(["flat", "sidebar-tool"]).build();
            b.update_property(&[gtk::accessible::Property::Label(tip.split(" (").next().unwrap_or(tip))]);
            tools.append(&b);
        }
        // (Nautilus's sidebar has no bottom bar: the switcher and the
        // Preferences and Cleaner buttons are not shown. The Places/Folders
        // switch stays for F7, and both are in the main menu.)
        let _ = tools;

        let sb = Sidebar(Rc::new(Inner {
            root,
            list,
            rows: RefCell::new(Vec::new()),
            monitor: gio::VolumeMonitor::get(),
            stack,
            folders,
            folders_button: folders_button.clone(),
            places_button: places_button.clone(),
            on_open: RefCell::new(None),
            on_open_in: RefCell::new(None),
            on_message: RefCell::new(None),
            on_tag: RefCell::new(None),
            on_drop: RefCell::new(None),
            bookmark_rows: RefCell::new(Vec::new()),
            drive_rows: RefCell::new(Vec::new()),
            bookmarks_monitor: RefCell::new(None),
            tags: RefCell::new(crate::search_ui::all_tags()),
            sections: RefCell::default(),
            building: RefCell::default(),
            new_bookmark: RefCell::new(None),
            dragged: RefCell::new(None),
            drop_mark: RefCell::new(None),
            current: RefCell::new(None),
        }));
        let weak = Rc::downgrade(&sb.0);
        folders_button.connect_toggled(move |b| {
            let Some(i) = weak.upgrade() else { return };
            i.stack.set_visible_child_name(if b.is_active() { "folders" } else { "places" });
            if b.is_active() {
                let cur = i.current.borrow().clone();
                if let Some(f) = cur {
                    i.folders.reveal(&f);
                }
            }
        });
        let weak = Rc::downgrade(&sb.0);
        sb.0.folders.connect_open(move |f| {
            if let Some(i) = weak.upgrade() {
                Sidebar(i).open(f);
            }
        });
        // A line between sections (nautilus-sidebar.c list_box_header_func)
        let weak = Rc::downgrade(&sb.0);
        sb.0.list.set_header_func(move |row, before| {
            row.set_header(None::<&gtk::Widget>);
            let (Some(i), Some(before)) = (weak.upgrade(), before) else { return };
            let secs = i.sections.borrow();
            let of = |r: &gtk::ListBoxRow| secs.iter().find(|(_, x)| x == r).map(|(s, _)| s.clone());
            if of(row) != of(before) {
                row.set_header(Some(&gtk::Separator::new(gtk::Orientation::Horizontal)));
            }
        });
        sb.seed_bookmarks();
        sb.wire();
        sb.rebuild();
        sb
    }

    pub fn widget(&self) -> gtk::Widget {
        self.0.root.clone().upcast()
    }

    pub fn connect_open(&self, f: impl Fn(gio::File) + 'static) {
        *self.0.on_open.borrow_mut() = Some(Rc::new(f));
    }

    pub fn connect_open_in(&self, f: impl Fn(gio::File, bool) + 'static) {
        *self.0.on_open_in.borrow_mut() = Some(Rc::new(f));
    }

    pub fn connect_drop(&self, f: impl Fn(Vec<gio::File>, gio::File, gtk::gdk::DragAction) + 'static) {
        *self.0.on_drop.borrow_mut() = Some(Rc::new(f));
    }

    /// Add a folder to the user's places (GTK bookmarks).
    pub fn add_bookmark(&self, file: &gio::File) {
        let mut list = tuck_core::bookmarks::load();
        if tuck_core::bookmarks::add(&mut list, &file.uri()) {
            match tuck_core::bookmarks::save(&list) {
                Ok(()) => self.message(tr!("Added “{}” to Bookmarks", crate::pane::folder_title(file))),
                Err(e) => self.message(tr!("Couldn't save places: {}", e)),
            }
            self.rebuild();
        } else {
            self.message(t("That folder is already bookmarked").into());
        }
    }

    fn edit_bookmarks(&self, f: impl FnOnce(&mut Vec<tuck_core::bookmarks::Bookmark>)) {
        let mut list = tuck_core::bookmarks::load();
        f(&mut list);
        if let Err(e) = tuck_core::bookmarks::save(&list) {
            self.message(tr!("Couldn't save places: {}", e));
        }
        self.rebuild();
    }

    /// Right-click on a bookmark: Open in New Tab / Window, Rename, Remove.
    fn bookmark_menu(&self, row: &gtk::ListBoxRow, uri: String) {
        let pop = gtk::Popover::builder().has_arrow(true).build();
        let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).build();
        let in_tab = gtk::Button::builder().label(t("Open in New Tab")).css_classes(["flat"]).build();
        let in_window = gtk::Button::builder().label(t("Open in New Window")).css_classes(["flat"]).build();
        let rename = gtk::Button::builder().label(t("Rename…")).css_classes(["flat"]).build();
        let remove = gtk::Button::builder().label(t("Remove from Bookmarks")).css_classes(["flat"]).build();
        for (k, w) in [&in_tab, &in_window, &rename, &remove].into_iter().enumerate() {
            w.child().and_downcast::<gtk::Label>().inspect(|l| l.set_xalign(0.0));
            if k == 2 {
                b.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            }
            b.append(w);
        }
        pop.set_child(Some(&b));
        pop.set_parent(row);
        for (button, window) in [(&in_tab, false), (&in_window, true)] {
            let weak = Rc::downgrade(&self.0);
            let (p2, u2) = (pop.clone(), uri.clone());
            button.connect_clicked(move |_| {
                p2.popdown();
                let Some(i) = weak.upgrade() else { return };
                let cb = i.on_open_in.borrow().clone();
                if let Some(cb) = cb {
                    cb(gio::File::for_uri(&u2), window);
                }
            });
        }
        let weak = Rc::downgrade(&self.0);
        let (p2, u2) = (pop.clone(), uri.clone());
        remove.connect_clicked(move |_| {
            p2.popdown();
            if let Some(i) = weak.upgrade() {
                Sidebar(i).edit_bookmarks(|l| tuck_core::bookmarks::remove(l, &u2));
            }
        });
        let weak = Rc::downgrade(&self.0);
        let p2 = pop.clone();
        let row2 = row.clone();
        rename.connect_clicked(move |_| {
            p2.popdown();
            let Some(i) = weak.upgrade() else { return };
            let sb = Sidebar(i);
            let current = tuck_core::bookmarks::load().into_iter().find(|b| b.uri == uri).and_then(|b| b.label)
                .unwrap_or_else(|| crate::pane::folder_title(&gio::File::for_uri(&uri)));
            let entry = gtk::Entry::builder().text(&current).activates_default(true).build();
            let dialog = adw::AlertDialog::builder().heading("Rename Bookmark").extra_child(&entry).default_response("rename").close_response("cancel").build();
            dialog.add_responses(&[("cancel", t("Cancel")), ("rename", t("Rename"))]);
            dialog.set_response_appearance("rename", adw::ResponseAppearance::Suggested);
            let uri = uri.clone();
            dialog.connect_response(None, move |_, r| {
                if r == "rename" {
                    let t = entry.text().to_string();
                    sb.edit_bookmarks(|l| tuck_core::bookmarks::rename(l, &uri, &t));
                }
            });
            dialog.present(Some(&row2));
        });
        pop.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        pop.popup();
    }

    /// A drive's menu: open it in Disks (GNOME Disks, when installed),
    /// rename it (its file system's label, through UDisks, as Disks does),
    /// unmount it, format it (not one the system lives on) and its Properties (where its look is chosen). A server
    /// connected to has the last two.
    fn drive_menu(&self, drive: DriveRow) -> Option<gtk::Popover> {
        let DriveRow { row, name, device, mount, key, root, own_icon } = drive;
        if device.is_none() && mount.is_none() && key.is_none() {
            return None;
        }
        let device_opt = device.clone();
        let row = &row;
        let has_device = device.is_some();
        let device = device.unwrap_or_default();
        let pop = gtk::Popover::builder().has_arrow(true).build();
        let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).build();
        let disks = glib::find_program_in_path("gnome-disks");
        let open = gtk::Button::builder().label(t("Open in Disks")).css_classes(["flat"]).visible(has_device && disks.is_some()).build();
        let rename = gtk::Button::builder().label(t("Rename…")).css_classes(["flat"]).visible(has_device).build();
        let unmount = gtk::Button::builder().label(t("Unmount")).css_classes(["flat"]).visible(mount.is_some()).build();
        // (never a drive the running system lives on: its root, /home, swap…)
        let system = has_device && {
            let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
            tuck_core::casefold::is_system_device(&device, &read("/proc/self/mounts"), &read("/proc/swaps"))
        };
        let format = gtk::Button::builder().label(t("Format…")).css_classes(["flat"]).visible(has_device && !system).build();
        let props = gtk::Button::builder().label(t("Properties")).css_classes(["flat"]).build();
        for w in [&open, &rename, &unmount, &format, &props] {
            w.child().and_downcast::<gtk::Label>().inspect(|l| l.set_xalign(0.0));
            b.append(w);
        }
        pop.set_child(Some(&b));
        pop.set_parent(row);
        let weak = Rc::downgrade(&self.0);
        let p2 = pop.clone();
        unmount.connect_clicked(move |_| {
            p2.popdown();
            if let (Some(i), Some(m)) = (weak.upgrade(), mount.clone()) {
                Sidebar(i).unmount(m);
            }
        });
        {
            let (p2, row2, key, name, device, root, own) = (pop.clone(), row.clone(), key.clone(), name.clone(), device_opt.clone(), root.clone(), own_icon.clone());
            let weak = Rc::downgrade(&self.0);
            props.connect_clicked(move |_| {
                p2.popdown();
                let weak = weak.clone();
                let d = crate::properties::DriveProps { name: name.clone(), own_icon: own.clone(), key: key.clone(), device: device.clone(), root: root.clone() };
                crate::properties::show_drive(row2.upcast_ref(), d, move || {
                    if let Some(i) = weak.upgrade() {
                        Sidebar(i).rebuild();
                    }
                });
            });
        }
        {
            let weak = Rc::downgrade(&self.0);
            let (p2, row2, device, name) = (pop.clone(), row.clone(), device.clone(), name.clone());
            format.connect_clicked(move |_| {
                p2.popdown();
                if let Some(i) = weak.upgrade() {
                    format_drive(Sidebar(i), row2.clone(), device.clone(), name.clone());
                }
            });
        }
        let weak = Rc::downgrade(&self.0);
        let (p2, d2) = (pop.clone(), device.clone());
        open.connect_clicked(move |_| {
            p2.popdown();
            let Some(prog) = disks.clone() else { return };
            if let Err(e) = std::process::Command::new(prog).arg("--block-device").arg(&d2).spawn()
                && let Some(i) = weak.upgrade()
            {
                Sidebar(i).message(tr!("Could not open Disks: {}", e));
            }
        });
        let weak = Rc::downgrade(&self.0);
        let p2 = pop.clone();
        let row2 = row.clone();
        rename.connect_clicked(move |_| {
            p2.popdown();
            let Some(i) = weak.upgrade() else { return };
            let sb = Sidebar(i);
            let (device, name, row) = (device.clone(), name.clone(), row2.clone());
            glib::MainContext::default().spawn_local(async move {
                let object = udisks_block(&device).await;
                let label = match &object {
                    Ok(o) => udisks_label(o).await.filter(|l| !l.is_empty()).unwrap_or_else(|| name.clone()),
                    Err(_) => name.clone(),
                };
                let entry = gtk::Entry::builder().text(&label).activates_default(true).build();
                let dialog = adw::AlertDialog::builder()
                    .heading(t("Rename Drive"))
                    .body(tr!("A new name for {}", device))
                    .extra_child(&entry)
                    .default_response("rename")
                    .close_response("cancel")
                    .build();
                dialog.add_responses(&[("cancel", t("Cancel")), ("rename", t("Rename"))]);
                dialog.set_response_appearance("rename", adw::ResponseAppearance::Suggested);
                let sb2 = sb.clone();
                dialog.connect_response(None, move |_, r| {
                    if r != "rename" {
                        return;
                    }
                    let new = entry.text().trim().to_string();
                    let (sb, object) = (sb2.clone(), object.clone());
                    glib::MainContext::default().spawn_local(async move {
                        let result = match object {
                            Ok(o) => udisks_set_label(&o, &new).await,
                            Err(e) => Err(e),
                        };
                        match result {
                            Ok(()) => {
                                // (GIO's volumes take the new name a moment later)
                                let sb2 = sb.clone();
                                glib::timeout_add_local_once(std::time::Duration::from_millis(600), move || sb2.rebuild());
                            }
                            Err(e) => sb.message(tr!("Could not rename the drive: {}", e)),
                        }
                    });
                });
                dialog.present(Some(&row));
            });
        });
        pop.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        pop.popup();
        Some(pop)
    }

    /// The menu of a bookmark's, a drive's or a server's row
    fn row_menu(&self, row: &gtk::ListBoxRow) -> bool {
        let uri = self.0.bookmark_rows.borrow().iter().find(|(r, _)| r == row).map(|(_, u)| u.clone());
        if let Some(u) = uri {
            self.bookmark_menu(row, u);
            return true;
        }
        let drive = self.0.drive_rows.borrow().iter().find(|d| d.row == *row).cloned();
        drive.and_then(|d| self.drive_menu(d)).is_some()
    }

    /// For scripted test runs: press the drive called `name`, not mounted yet
    pub fn mount_drive(&self, name: &str) -> bool {
        let volume = self.0.rows.borrow().iter().find_map(|(_, t)| match t {
            Some(Target::Volume(v)) if v.name() == name => Some(v.clone()),
            _ => None,
        });
        volume.map(|v| self.mount(v)).is_some()
    }

    /// Opens the Properties of the drive called `name` (test steps)
    pub fn open_drive_props(&self, name: &str) -> bool {
        let found = self.0.drive_rows.borrow().iter().find(|d| d.name == name).cloned();
        let Some(d) = found else { return false };
        let p = crate::properties::DriveProps { name: d.name, own_icon: d.own_icon, key: d.key, device: d.device, root: d.root };
        let weak = Rc::downgrade(&self.0);
        crate::properties::show_drive(d.row.upcast_ref(), p, move || {
            if let Some(i) = weak.upgrade() {
                Sidebar(i).rebuild();
            }
        });
        true
    }

    /// Opens the menu of the drive called `name` (test steps)
    pub fn open_drive_menu(&self, name: &str) -> Option<gtk::Popover> {
        let found = self.0.drive_rows.borrow().iter().find(|d| d.name == name).cloned();
        found.and_then(|d| self.drive_menu(d))
    }

    pub fn connect_tag(&self, f: impl Fn(String) + 'static) {
        *self.0.on_tag.borrow_mut() = Some(Rc::new(f));
    }

    pub fn connect_message(&self, f: impl Fn(String) + 'static) {
        *self.0.on_message.borrow_mut() = Some(Rc::new(f));
    }

    fn message(&self, text: String) {
        let cb = self.0.on_message.borrow().clone();
        if let Some(cb) = cb {
            cb(text);
        }
    }

    fn open(&self, file: gio::File) {
        let cb = self.0.on_open.borrow().clone();
        if let Some(cb) = cb {
            cb(file);
        }
    }

    fn wire(&self) {
        let weak = Rc::downgrade(&self.0);
        self.0.list.connect_row_activated(move |_, row| {
            let Some(inner) = weak.upgrade() else { return };
            let sb = Sidebar(inner);
            let target = sb.0.rows.borrow().iter().find(|(r, _)| r == row).and_then(|(_, t)| t.clone());
            match target {
                Some(Target::File(f)) => sb.open(f),
                Some(Target::Volume(v)) => sb.mount(v),
                Some(Target::NewBookmark) => {}
                Some(Target::Tag(t)) => {
                    let cb = sb.0.on_tag.borrow().clone();
                    if let Some(cb) = cb {
                        cb(t);
                    }
                }
                None => {}
            }
        });
        let weak = Rc::downgrade(&self.0);
        let refresh = move || {
            if let Some(inner) = weak.upgrade() {
                Sidebar(inner).rebuild();
            }
        };
        let r = refresh.clone();
        self.0.monitor.connect_mount_added(move |_, _| r());
        let r = refresh.clone();
        self.0.monitor.connect_mount_removed(move |_, _| r());
        let r = refresh.clone();
        self.0.monitor.connect_volume_added(move |_, _| r());
        let r = refresh;
        self.0.monitor.connect_volume_removed(move |_, _| r());
        // Right-click a bookmark to rename or remove it, a drive to open it
        // in Disks, rename or unmount it (or the Menu key, or Shift+F10).
        let click = gtk::GestureClick::builder().button(3).build();
        let weak = Rc::downgrade(&self.0);
        click.connect_pressed(move |_, _, _, y| {
            let Some(i) = weak.upgrade() else { return };
            let Some(row) = i.list.row_at_y(y as i32) else { return };
            Sidebar(i).row_menu(&row);
        });
        self.0.list.add_controller(click);
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(&self.0);
        keys.connect_key_pressed(move |_, key, _, state| {
            let menu = key == gtk::gdk::Key::Menu || (key == gtk::gdk::Key::F10 && state.contains(gtk::gdk::ModifierType::SHIFT_MASK));
            let Some(i) = weak.upgrade().filter(|_| menu) else { return glib::Propagation::Proceed };
            let row = i.list.focus_child().and_downcast::<gtk::ListBoxRow>();
            if row.is_some_and(|r| Sidebar(i).row_menu(&r)) { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        });
        self.0.list.add_controller(keys);
        // Drop files on a place to copy/move them there; drop folders
        // elsewhere in the list to add them to Places.
        let drop = gtk::DropTarget::new(gtk::gdk::FileList::static_type(), gtk::gdk::DragAction::COPY | gtk::gdk::DragAction::MOVE);
        // Nautilus's "New bookmark" row while something is dragged over
        let show_new = |weak: std::rc::Weak<Inner>, on: bool| {
            if let Some(i) = weak.upgrade() {
                let row = i.new_bookmark.borrow().clone();
                if let Some(r) = row {
                    r.set_visible(on);
                }
            }
        };
        let weak = Rc::downgrade(&self.0);
        drop.connect_enter(move |_, _, _| {
            show_new(weak.clone(), true);
            gtk::gdk::DragAction::COPY
        });
        // (between two bookmarks, or on "New bookmark": a line where the
        // bookmark would go)
        let weak = Rc::downgrade(&self.0);
        drop.connect_motion(move |t, _, y| {
            let Some(i) = weak.upgrade() else { return gtk::gdk::DragAction::empty() };
            let sb = Sidebar(i);
            sb.clear_drop_mark();
            match sb.bookmark_gap(y) {
                Some((_, (row, after))) => {
                    if sb.0.new_bookmark.borrow().as_ref() != Some(&row) {
                        row.add_css_class(if after { "drop-after" } else { "drop-before" });
                        *sb.0.drop_mark.borrow_mut() = Some(row);
                    }
                    gtk::gdk::DragAction::COPY
                }
                None => {
                    let offered = t.current_drop().map(|d| d.actions()).unwrap_or(gtk::gdk::DragAction::COPY);
                    if offered.contains(gtk::gdk::DragAction::MOVE) && !offered.contains(gtk::gdk::DragAction::COPY) {
                        gtk::gdk::DragAction::MOVE
                    } else {
                        gtk::gdk::DragAction::COPY
                    }
                }
            }
        });
        let weak = Rc::downgrade(&self.0);
        drop.connect_leave(move |_| {
            if let Some(i) = weak.upgrade() {
                Sidebar(i.clone()).clear_drop_mark();
            }
            show_new(weak.clone(), false)
        });
        let weak = Rc::downgrade(&self.0);
        drop.connect_drop(move |t, value, _, y| {
            let Some(i) = weak.upgrade() else { return false };
            let Ok(list) = value.get::<gtk::gdk::FileList>() else { return false };
            let files = list.files();
            let gap = Sidebar(i.clone()).bookmark_gap(y).map(|(at, _)| at);
            let target = i.list.row_at_y(y as i32).and_then(|row| i.rows.borrow().iter().find(|(r, _)| *r == row).and_then(|(_, t)| t.clone()));
            if let Some(r) = i.new_bookmark.borrow().as_ref() {
                r.set_visible(false);
            }
            let sb = Sidebar(i);
            sb.clear_drop_mark();
            if let Some(at) = gap {
                return sb.add_bookmarks_at(&files, at);
            }
            match target {
                Some(Target::File(dest)) if dest.uri_scheme().as_deref() != Some("recent") => {
                    let action = t.current_drop().map(|d| d.actions()).unwrap_or(gtk::gdk::DragAction::COPY);
                    let action = if action.contains(gtk::gdk::DragAction::MOVE) && !action.contains(gtk::gdk::DragAction::COPY) { gtk::gdk::DragAction::MOVE } else { gtk::gdk::DragAction::COPY };
                    let cb = sb.0.on_drop.borrow().clone();
                    if let Some(cb) = cb {
                        cb(files, dest, action);
                    }
                    true
                }
                _ => {
                    let dirs: Vec<_> = files.into_iter().filter(|f| f.query_file_type(gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE) == gio::FileType::Directory).collect();
                    for d in &dirs {
                        sb.add_bookmark(d);
                    }
                    !dirs.is_empty()
                }
            }
        });
        self.0.list.add_controller(drop);
        // A bookmark dragged within the list moves there (its drag carries
        // only its URI, which nothing else here takes)
        let reorder = gtk::DropTarget::new(glib::Type::STRING, gtk::gdk::DragAction::MOVE);
        // (only for a bookmark's own drag: files dragged from a view offer
        // text too, and taken here they never reached the drop that
        // bookmarks them, 2026-12-14)
        let weak = Rc::downgrade(&self.0);
        reorder.connect_accept(move |_, _| weak.upgrade().is_some_and(|i| i.dragged.borrow().is_some()));
        let weak = Rc::downgrade(&self.0);
        reorder.connect_motion(move |_, _, y| {
            let Some(i) = weak.upgrade() else { return gtk::gdk::DragAction::empty() };
            let sb = Sidebar(i);
            if sb.0.dragged.borrow().is_none() {
                return gtk::gdk::DragAction::empty();
            }
            sb.mark_drop(y);
            gtk::gdk::DragAction::MOVE
        });
        let weak = Rc::downgrade(&self.0);
        reorder.connect_leave(move |_| {
            if let Some(i) = weak.upgrade() {
                Sidebar(i).clear_drop_mark();
            }
        });
        let weak = Rc::downgrade(&self.0);
        reorder.connect_drop(move |_, _, _, y| {
            let Some(i) = weak.upgrade() else { return false };
            let sb = Sidebar(i);
            sb.clear_drop_mark();
            let Some(uri) = sb.0.dragged.borrow().clone() else { return false };
            let Some(to) = sb.drop_index(y).map(|(to, _)| to) else { return false };
            let from = sb.0.bookmark_rows.borrow().iter().position(|(_, u)| *u == uri);
            let Some(from) = from else { return false };
            // (an index counted before the bookmark leaves its place)
            let to = if to > from { to - 1 } else { to };
            if to != from {
                sb.edit_bookmarks(|l| tuck_core::bookmarks::move_to(l, &uri, to));
            }
            true
        });
        self.0.list.add_controller(reorder);
        // Other apps edit the same bookmarks file.
        if let Ok(m) = gio::File::for_path(tuck_core::bookmarks::file()).monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE) {
            let weak = Rc::downgrade(&self.0);
            m.connect_changed(move |_, _, _, ev| {
                if matches!(ev, gio::FileMonitorEvent::ChangesDoneHint | gio::FileMonitorEvent::Deleted | gio::FileMonitorEvent::Created | gio::FileMonitorEvent::Renamed | gio::FileMonitorEvent::MovedIn)
                    && let Some(i) = weak.upgrade() {
                        Sidebar(i).rebuild();
                    }
            });
            *self.0.bookmarks_monitor.borrow_mut() = Some(m);
        }
        // Tags come from the search index, which refreshes in the background.
        let weak = Rc::downgrade(&self.0);
        glib::timeout_add_seconds_local(4, move || {
            let Some(inner) = weak.upgrade() else { return glib::ControlFlow::Break };
            let now = crate::search_ui::all_tags();
            if *inner.tags.borrow() != now {
                *inner.tags.borrow_mut() = now;
                Sidebar(inner).rebuild();
            }
            glib::ControlFlow::Continue
        });
    }

    /// Where a bookmark dropped at `y` goes, as an index into the
    /// bookmarks, and the row to mark with whether the line goes after it
    fn drop_index(&self, y: f64) -> Option<(usize, (gtk::ListBoxRow, bool))> {
        let rows = self.0.bookmark_rows.borrow();
        let (first, last) = (rows.first()?.0.clone(), rows.last()?.0.clone());
        let row = self.0.list.row_at_y(y as i32);
        if let Some(row) = &row
            && let Some(i) = rows.iter().position(|(r, _)| r == row)
        {
            let a = row.compute_bounds(&self.0.list)?;
            let after = y > (a.y() + a.height() / 2.0) as f64;
            return Some((if after { i + 1 } else { i }, (row.clone(), after)));
        }
        // above the bookmarks: the first place; below: the last
        if first.compute_bounds(&self.0.list).is_some_and(|a| y < a.y() as f64) || row.as_ref().is_some_and(|r| r.index() < first.index()) {
            Some((0, (first, false)))
        } else {
            Some((rows.len(), (last, true)))
        }
    }

    /// Where dragged folders would be bookmarked: the place between two
    /// bookmarks the pointer is at (a bookmark's top or bottom quarter, as
    /// Nautilus), or the "New bookmark" row (the end). Elsewhere on a
    /// bookmark, a drop goes into its folder.
    fn bookmark_gap(&self, y: f64) -> Option<(usize, (gtk::ListBoxRow, bool))> {
        let row = self.0.list.row_at_y(y as i32)?;
        if self.0.new_bookmark.borrow().as_ref() == Some(&row) {
            let n = self.0.bookmark_rows.borrow().len();
            return Some((n, (row, false)));
        }
        let i = self.0.bookmark_rows.borrow().iter().position(|(r, _)| *r == row)?;
        let a = row.compute_bounds(&self.0.list)?;
        let at = (y - a.y() as f64) / (a.height() as f64).max(1.0);
        if at < 0.25 {
            Some((i, (row, false)))
        } else if at > 0.75 {
            Some((i + 1, (row, true)))
        } else {
            None
        }
    }

    /// Bookmarks the folders among `files` at `index` among the bookmarks
    /// (those bookmarked already stay where they are)
    fn add_bookmarks_at(&self, files: &[gio::File], index: usize) -> bool {
        let dirs: Vec<_> = files
            .iter()
            .filter(|f| f.query_file_type(gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE) == gio::FileType::Directory)
            .collect();
        if dirs.is_empty() {
            return false;
        }
        let mut list = tuck_core::bookmarks::load();
        let mut at = index.min(list.len());
        let mut added = Vec::new();
        for d in &dirs {
            let uri = d.uri().to_string();
            if list.iter().any(|b| b.uri == uri) {
                continue;
            }
            list.insert(at, tuck_core::bookmarks::Bookmark { uri, label: None });
            at += 1;
            added.push(crate::pane::folder_title(d));
        }
        if added.is_empty() {
            self.message(t("That folder is already bookmarked").into());
            return true;
        }
        match tuck_core::bookmarks::save(&list) {
            Ok(()) if added.len() == 1 => self.message(tr!("Added “{}” to Bookmarks", added[0])),
            Ok(()) => self.message(tr!("Added {} folders to Bookmarks", added.len())),
            Err(e) => self.message(tr!("Couldn't save places: {}", e)),
        }
        self.rebuild();
        true
    }

    fn mark_drop(&self, y: f64) {
        let Some((_, (row, after))) = self.drop_index(y) else { return };
        self.clear_drop_mark();
        row.add_css_class(if after { "drop-after" } else { "drop-before" });
        *self.0.drop_mark.borrow_mut() = Some(row);
    }

    fn clear_drop_mark(&self) {
        if let Some(r) = self.0.drop_mark.borrow_mut().take() {
            r.remove_css_class("drop-before");
            r.remove_css_class("drop-after");
        }
    }

    /// A bookmark's row can be dragged to another place among them.
    fn bookmark_drag(&self, row: &gtk::ListBoxRow, uri: &str) {
        let src = gtk::DragSource::builder().actions(gtk::gdk::DragAction::MOVE).build();
        let weak = Rc::downgrade(&self.0);
        let uri = uri.to_string();
        src.connect_prepare(move |_, _, _| {
            let i = weak.upgrade()?;
            *i.dragged.borrow_mut() = Some(uri.clone());
            Some(gtk::gdk::ContentProvider::for_value(&uri.to_value()))
        });
        let r = row.downgrade();
        src.connect_drag_begin(move |s, _| {
            if let Some(r) = r.upgrade() {
                s.set_icon(Some(&gtk::WidgetPaintable::new(Some(&r))), 0, 0);
            }
        });
        let weak = Rc::downgrade(&self.0);
        src.connect_drag_end(move |_, _, _| {
            if let Some(i) = weak.upgrade() {
                i.dragged.borrow_mut().take();
                Sidebar(i).clear_drop_mark();
            }
        });
        row.add_controller(src);
    }

    pub fn rebuild_public(&self) {
        self.rebuild();
    }

    fn rebuild(&self) {
        let list = &self.0.list;
        while let Some(c) = list.first_child() {
            list.remove(&c);
        }
        self.0.sections.borrow_mut().clear();
        let mut rows = Vec::new();

        // Home, Recent, Trash and Network
        self.section("places");
        let dirs = UserDirs::load();
        let home = tuck_core::paths::home();
        self.place(&mut rows, t("Home"), user_dir_icon(UserDir::Home), Target::File(gio::File::for_path(&home)));
        self.place(&mut rows, t("Recent"), "tuck-recent-symbolic", Target::File(gio::File::for_uri("recent:///")));
        self.place(&mut rows, t("Trash"), "tuck-trash-symbolic", Target::File(gio::File::for_uri("trash:///")));
        self.place(&mut rows, t("Network"), "tuck-server-symbolic", Target::File(gio::File::for_uri("network:///")));

        // The bookmarks (GTK's bookmarks file, shared with other apps)
        self.section("bookmarks");
        let mut bookmark_rows = Vec::new();
        for b in tuck_core::bookmarks::load() {
            let file = gio::File::for_uri(&b.uri);
            let label = b.label.clone().or_else(|| server_name(&file)).unwrap_or_else(|| crate::pane::folder_title(&file));
            let icon = match file.path() {
                Some(p) => dirs.identify(&p).map(user_dir_icon).unwrap_or("tuck-folder-symbolic"),
                None => "tuck-drive-symbolic",
            };
            // (a folder with a look of its own, Properties › Customization:
            // its symbol, or its picture)
            let own = file.path().and_then(|p| crate::foldericons_ui::sidebar_icon(&p));
            let at = rows.len();
            self.place(&mut rows, &label, icon, Target::File(file));
            if let (Some(own), Some((row, _))) = (own, rows.get(at))
                && let Some(img) = row.child().and_then(|b| b.first_child()).and_downcast::<gtk::Image>()
            {
                img.set_from_gicon(&own);
                img.set_pixel_size(16);
            }
            if let Some((row, _)) = rows.last() {
                self.bookmark_drag(row, &b.uri);
                bookmark_rows.push((row.clone(), b.uri.clone()));
            }
        }
        *self.0.bookmark_rows.borrow_mut() = bookmark_rows;
        self.place(&mut rows, t("New bookmark"), "bookmark-new-symbolic", Target::NewBookmark);
        if let Some((row, _)) = rows.last() {
            row.set_visible(false);
            row.set_selectable(false);
            row.add_css_class("sidebar-new-bookmark-row");
            row.set_tooltip_text(Some(t("Add a new bookmark")));
            *self.0.new_bookmark.borrow_mut() = Some(row.clone());
        }

        // Drives: the system disk, the user's other partitions (a separate
        // /home, a data disk: GIO hides those), then GIO's local mounts and
        // drives that aren't mounted yet, then the servers connected to.
        self.section("drives");
        let show_network = crate::theme_ui::settings().show_network_mounts;
        let mut drive_rows: Vec<DriveRow> = Vec::new();
        #[allow(clippy::too_many_arguments)]
        let note_drive = |rows: &Vec<(gtk::ListBoxRow, Option<Target>)>, drive_rows: &mut Vec<DriveRow>, device: Option<String>, name: &str, mount: Option<gio::Mount>, key: Option<String>, root: Option<gio::File>, own: &str| {
            if let Some((row, _)) = rows.last() {
                drive_rows.push(DriveRow {
                    row: row.clone(),
                    name: name.to_string(),
                    device: device.filter(|d| d.starts_with("/dev/")),
                    mount: mount.filter(|m| m.can_unmount() || m.can_eject()),
                    key,
                    root,
                    own_icon: own.to_string(),
                });
            }
        };
        // (a look chosen for a drive, in place of its own icon)
        let chosen = tuck_core::driveicons::load();
        let icon_for = |key: &Option<String>, own: &str| -> String {
            key.as_ref().and_then(|k| chosen.get(k)).cloned().unwrap_or_else(|| own.to_string())
        };
        let root = gio::File::for_path("/");
        let device = device_of_mount(std::path::Path::new("/"));
        let key = tuck_core::driveicons::key(None, device.as_deref(), Some(std::path::Path::new("/")), None);
        // (its label once it has one: Rename… gives it one)
        let root_name = device.as_deref().and_then(tuck_core::drives::label).unwrap_or_else(|| t("Computer").into());
        self.place_drive(&mut rows, &root_name, &icon_for(&key, "tuck-drive-symbolic"), Target::File(root.clone()), Some(root.clone()), None);
        note_drive(&rows, &mut drive_rows, device, &root_name, None, key, Some(root), "tuck-drive-symbolic");
        let mut shown: Vec<std::path::PathBuf> = vec!["/".into()];
        for p in tuck_core::drives::list() {
            let name = if let Some(l) = tuck_core::drives::label(&p.device) {
                l
            } else if home.starts_with(&p.mount) {
                t("Home Disk").to_string()
            } else {
                p.mount.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.mount.display().to_string())
            };
            let f = gio::File::for_path(&p.mount);
            let key = tuck_core::driveicons::key(None, Some(&p.device), Some(&p.mount), None);
            self.place_drive(&mut rows, &name, &icon_for(&key, "tuck-drive-symbolic"), Target::File(f.clone()), Some(f.clone()), None);
            note_drive(&rows, &mut drive_rows, Some(p.device.clone()), &name, None, key, Some(f), "tuck-drive-symbolic");
            shown.push(p.mount);
        }
        let mut network: Vec<(String, String, gio::File, gio::Mount)> = Vec::new();
        for m in self.0.monitor.mounts() {
            if m.is_shadowed() {
                continue;
            }
            let root = m.root();
            let name = m.name().to_string();
            let local = root.path().filter(|p| !p.to_string_lossy().contains("/gvfs/"));
            match local {
                Some(p) if shown.contains(&p) => continue,
                // (a share mounted as a folder: fstab's NFS or SMB)
                Some(p) if !show_network && tuck_core::dirsize::place(&p) == tuck_core::dirsize::Place::Network => continue,
                Some(p) => {
                    let icon = icon_name(&m.symbolic_icon()).unwrap_or_else(|| "tuck-removable-symbolic".into());
                    let device = m.volume().and_then(|v| v.identifier("unix-device")).map(|d| d.to_string())
                        .or_else(|| device_of_mount(&p));
                    let uuid = m.volume().and_then(|v| v.identifier("uuid")).map(|u| u.to_string());
                    let key = tuck_core::driveicons::key(uuid.as_deref(), device.as_deref(), Some(&p), None);
                    self.place_drive(&mut rows, &name, &icon_for(&key, &icon), Target::File(root.clone()), Some(root.clone()), None);
                    note_drive(&rows, &mut drive_rows, device, &name, Some(m), key, Some(root), &icon);
                    shown.push(p);
                }
                None if !show_network && tuck_core::dirsize::is_network_uri(&root.uri()) => continue,
                None => {
                    let icon = icon_name(&m.symbolic_icon()).unwrap_or_else(|| "tuck-server-symbolic".into());
                    network.push((name, icon, root, m));
                }
            }
        }
        for v in self.0.monitor.volumes() {
            if v.get_mount().is_some() || !v.can_mount() {
                continue;
            }
            let icon = icon_name(&v.symbolic_icon()).unwrap_or_else(|| "tuck-drive-symbolic".into());
            let device = v.identifier("unix-device").map(|d| d.to_string());
            let uuid = v.identifier("uuid").map(|u| u.to_string());
            let key = tuck_core::driveicons::key(uuid.as_deref(), device.as_deref(), None, None);
            // (a phone not opened yet: "TUNA QRD SN:1A402455" cleaned)
            let name = tuck_core::devname::volume(&v.name(), v.activation_root().map(|r| r.uri().to_string()).as_deref());
            self.place_drive(&mut rows, &name, &icon_for(&key, &icon), Target::Volume(v.clone()), None, Some(t("Not mounted")));
            note_drive(&rows, &mut drive_rows, device, &name, None, key, None, &icon);
        }
        for (name, icon, root, m) in network {
            let name = server_name(&root).unwrap_or(name);
            let key = tuck_core::driveicons::key(None, None, None, Some(&root.uri()));
            self.place(&mut rows, &name, &icon_for(&key, &icon), Target::File(root.clone()));
            note_drive(&rows, &mut drive_rows, None, &name, Some(m), key, Some(root), &icon);
        }
        *self.0.drive_rows.borrow_mut() = drive_rows;

        let tags = self.0.tags.borrow().clone();
        if !tags.is_empty() {
            self.section("tags");
            for t in tags {
                self.place(&mut rows, &t, "tuck-tag-symbolic", Target::Tag(t.clone()));
            }
        }

        *self.0.rows.borrow_mut() = rows;
        self.0.list.invalidate_headers();
        let cur = self.0.current.borrow().clone();
        if let Some(f) = cur {
            self.set_location(&f);
        }
    }

    /// The rows after this go in a new section, with a line above it.
    fn section(&self, id: &str) {
        *self.0.building.borrow_mut() = id.to_string();
    }

    /// Desktop, Documents, Downloads, Pictures, Music and Videos become
    /// bookmarks once (those not bookmarked already, as GNOME's first login
    /// makes some), so they show in the bookmarks and can be removed.
    fn seed_bookmarks(&self) {
        if crate::theme_ui::settings().bookmarks_seeded {
            return;
        }
        let dirs = UserDirs::load();
        let mut list = tuck_core::bookmarks::load();
        let mut changed = false;
        for d in [UserDir::Desktop, UserDir::Documents, UserDir::Downloads, UserDir::Pictures, UserDir::Music, UserDir::Videos] {
            if let Some(p) = dirs.get(d).filter(|p| p.is_dir() && *p != tuck_core::paths::home()) {
                changed |= tuck_core::bookmarks::add(&mut list, &gio::File::for_path(p).uri());
            }
        }
        if !changed || tuck_core::bookmarks::save(&list).is_ok() {
            crate::theme_ui::update_quiet(|s| s.bookmarks_seeded = true);
        }
    }

    fn place(
        &self,
        rows: &mut Vec<(gtk::ListBoxRow, Option<Target>)>,
        label: &str,
        icon: &str,
        target: Target,
    ) {
        self.place_drive(rows, label, icon, target, None, None);
    }

    /// A row; with `usage`, a drive row that also shows how full it is.
    #[allow(clippy::too_many_arguments)]
    fn place_drive(
        &self,
        rows: &mut Vec<(gtk::ListBoxRow, Option<Target>)>,
        label: &str,
        icon: &str,
        target: Target,
        usage: Option<gio::File>,
        note: Option<&str>,
    ) {
        let b = gtk::Box::builder().spacing(10).build();
        // (a drive's chosen picture is a path; anything else an icon name)
        let image = if tuck_core::driveicons::is_image(icon) {
            gtk::Image::from_gicon(&crate::properties::drive_gicon(Some(icon), "tuck-drive-symbolic"))
        } else {
            gtk::Image::from_icon_name(icon)
        };
        b.append(&image);
        let name = gtk::Label::builder().label(label).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build();
        match usage {
            Some(file) => {
                let col = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(3).hexpand(true).valign(gtk::Align::Center).css_classes(["drive-row"]).build();
                col.append(&name);
                let bar = gtk::LevelBar::builder().min_value(0.0).max_value(1.0).css_classes(["storage-bar", "drive-bar"]).build();
                for o in [gtk::LEVEL_BAR_OFFSET_LOW, gtk::LEVEL_BAR_OFFSET_HIGH, gtk::LEVEL_BAR_OFFSET_FULL] {
                    bar.remove_offset_value(Some(o));
                }
                let detail = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["storage-detail"]).build();
                col.append(&bar);
                col.append(&detail);
                b.append(&col);
                fill_usage(file, bar, detail);
            }
            None => match note {
                // A small second line, e.g. "Not mounted".
                Some(n) => {
                    let col = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).hexpand(true).valign(gtk::Align::Center).css_classes(["drive-row"]).build();
                    col.append(&name);
                    col.append(&gtk::Label::builder().label(n).xalign(0.0).css_classes(["storage-detail"]).build());
                    b.append(&col);
                }
                None => b.append(&name),
            },
        }
        let row = gtk::ListBoxRow::builder().child(&b).tooltip_text(label).build();
        row.update_property(&[gtk::accessible::Property::Label(label)]);
        self.0.list.append(&row);
        let section = self.0.building.borrow().clone();
        self.0.sections.borrow_mut().push((section, row.clone()));
        rows.push((row, Some(target)));
    }

    /// Switch between Places and the Folders tree.
    pub fn toggle_folders(&self) {
        let b = &self.0.folders_button;
        if b.is_active() {
            self.0.places_button.set_active(true);
        } else {
            b.set_active(true);
        }
    }

    /// Highlight the row for `file`, if it has one.
    pub fn set_location(&self, file: &gio::File) {
        *self.0.current.borrow_mut() = Some(file.clone());
        if self.0.folders_button.is_active() {
            self.0.folders.reveal(file);
        }
        let rows = self.0.rows.borrow();
        let hit = rows.iter().find(|(_, t)| matches!(t, Some(Target::File(f)) if f.equal(file)));
        match hit {
            Some((row, _)) => self.0.list.select_row(Some(row)),
            None => self.0.list.unselect_all(),
        }
    }

    fn mount(&self, volume: gio::Volume) {
        let op = gtk::MountOperation::new(self.0.root.root().and_downcast_ref::<gtk::Window>());
        let weak = Rc::downgrade(&self.0);
        let name = tuck_core::devname::volume(&volume.name(), volume.activation_root().map(|r| r.uri().to_string()).as_deref());
        let v = volume.clone();
        v.mount(gio::MountMountFlags::NONE, Some(&op), gio::Cancellable::NONE, move |res| {
            let Some(inner) = weak.upgrade() else { return };
            let sb = Sidebar(inner);
            match res {
                Ok(()) => {
                    if let Some(root) = volume.get_mount().map(|m| m.root()) {
                        sb.open(root);
                    }
                }
                Err(e) if e.matches(gio::IOErrorEnum::FailedHandled) => {}
                Err(e) => sb.mount_failed(volume, name, e.message().to_string()),
            }
        });
    }

    /// A drive that did not mount: what is wrong, where it can be told. An
    /// NTFS one that Windows did not close (a crash, Fast Startup, errors
    /// found) is marked so, and Linux will not write to it; "wrong fs type,
    /// bad option, bad superblock" is all `mount` says. It can still be
    /// read, so that is offered.
    fn mount_failed(&self, volume: gio::Volume, name: String, message: String) {
        let sb = self.clone();
        glib::MainContext::default().spawn_local(async move {
            let plain = tr!("Couldn't mount “{}”: {}", name, message);
            let Some(device) = volume.identifier("unix-device").filter(|_| message.contains("wrong fs type")) else {
                return sb.message(plain);
            };
            let Ok(object) = udisks_block(&device).await else { return sb.message(plain) };
            if udisks_text(&object, "IdType").await.as_deref() != Some("ntfs") {
                return sb.message(plain);
            }
            let dialog = adw::AlertDialog::builder()
                .heading(tr!("Open “{}” Read-Only?", name))
                .body(t("This Windows drive can't be opened for changes. Most often Windows didn't shut down fully, or the drive needs to be checked for errors.\n\nYou can still open and copy its files. To make changes again, check the drive in Windows, then shut Windows down with Shift held."))
                .default_response("open")
                .close_response("cancel")
                .build();
            dialog.add_responses(&[("cancel", "_Cancel"), ("open", t("_Open Read-Only"))]);
            dialog.set_response_appearance("open", adw::ResponseAppearance::Suggested);
            if dialog.choose_future(Some(&sb.0.root)).await != "open" {
                return;
            }
            match udisks_mount_read_only(&object).await {
                Ok(at) => sb.open(gio::File::for_path(at)),
                Err(e) => sb.message(tr!("Couldn't open “{}”: {}", name, e)),
            }
        });
    }

    fn unmount(&self, mount: gio::Mount) {
        let op = gtk::MountOperation::new(self.0.root.root().and_downcast_ref::<gtk::Window>());
        let weak = Rc::downgrade(&self.0);
        // (a phone: by its maker and model, not GVfs's "mtp")
        let name = tuck_core::devname::from_uri(&mount.root().uri()).unwrap_or_else(|| mount.name().to_string());
        let done = move |res: Result<(), glib::Error>| {
            let Some(inner) = weak.upgrade() else { return };
            let sb = Sidebar(inner);
            match res {
                Ok(()) => sb.message(tr!("“{}” can be safely removed.", name)),
                Err(e) if e.matches(gio::IOErrorEnum::FailedHandled) => {}
                Err(e) if e.matches(gio::IOErrorEnum::Busy) => sb.message(tr!("“{}” is in use. Close any files or apps using it, then try again.", name)),
                Err(e) => sb.message(tr!("Couldn't unmount “{}”: {}", name, e.message())),
            }
        };
        if mount.can_eject() {
            mount.eject_with_operation(gio::MountUnmountFlags::NONE, Some(&op), gio::Cancellable::NONE, done);
        } else {
            mount.unmount_with_operation(gio::MountUnmountFlags::NONE, Some(&op), gio::Cancellable::NONE, done);
        }
    }
}

/// Fill a drive row's bar and "X free of Y" once the numbers are in.
fn fill_usage(file: gio::File, bar: gtk::LevelBar, detail: gtk::Label) {
    glib::MainContext::default().spawn_local(async move {
        let Ok(info) = file.query_filesystem_info_future("filesystem::size,filesystem::free", glib::Priority::LOW).await else {
            bar.set_visible(false);
            detail.set_visible(false);
            return;
        };
        let size = info.attribute_uint64("filesystem::size");
        let free = info.attribute_uint64("filesystem::free");
        if size == 0 {
            bar.set_visible(false);
            detail.set_visible(false);
            return;
        }
        let used = size.saturating_sub(free);
        let frac = used as f64 / size as f64;
        bar.set_value(frac);
        if frac > 0.9 {
            bar.add_css_class("nearly-full");
        }
        detail.set_label(&tr!("{} free of {}", format::size(free), format::size(size)));
        bar.update_property(&[gtk::accessible::Property::Label(&tr!("{}% used", format!("{:.0}", frac * 100.0)))]);
    });
}

/// The device mounted at `mount` (/dev/nvme0n1p2 for /), from the kernel's
/// mount table
pub(crate) fn device_of_mount(mount: &std::path::Path) -> Option<String> {
    let table = std::fs::read_to_string("/proc/self/mounts").ok()?;
    // (spaces and the like written in octal: \040)
    let unescape = |s: &str| {
        let mut out = String::new();
        let mut it = s.chars().peekable();
        while let Some(c) = it.next() {
            if c == '\\' {
                let code: String = it.by_ref().take(3).collect();
                match u8::from_str_radix(&code, 8) {
                    Ok(b) => out.push(b as char),
                    Err(_) => out.push_str(&code),
                }
            } else {
                out.push(c);
            }
        }
        out
    };
    table
        .lines()
        .filter_map(|l| {
            let mut f = l.split(' ');
            Some((f.next()?, f.next()?))
        })
        .filter(|(_, m)| std::path::Path::new(&unescape(m)) == mount)
        .map(|(d, _)| unescape(d))
        .next_back()
        .filter(|d| d.starts_with("/dev/"))
}

const UDISKS: &str = "org.freedesktop.UDisks2";

/// UDisks's object for a block device (Manager.ResolveDevice)
async fn udisks_block(device: &str) -> Result<String, String> {
    let bus = gio::bus_get_future(gio::BusType::System).await.map_err(|e| e.message().to_string())?;
    let spec = glib::VariantDict::new(None);
    spec.insert("path", device);
    let params = glib::Variant::tuple_from_iter([spec.end(), glib::VariantDict::new(None).end()]);
    let reply = bus
        .call_future(Some(UDISKS), "/org/freedesktop/UDisks2/Manager", "org.freedesktop.UDisks2.Manager", "ResolveDevice",
                     Some(&params), Some(glib::VariantTy::new("(ao)").unwrap()), gio::DBusCallFlags::NONE, 10_000)
        .await
        .map_err(|e| e.message().to_string())?;
    let paths = reply.child_value(0);
    if paths.n_children() == 0 {
        return Err(tr!("UDisks does not know {}", device));
    }
    paths.child_value(0).str().map(String::from).ok_or_else(|| t("UDisks gave no object").into())
}

/// Its file system's label
async fn udisks_label(object: &str) -> Option<String> {
    udisks_text(object, "IdLabel").await
}

/// One of its texts (org.freedesktop.UDisks2.Block: IdLabel, IdType…)
async fn udisks_text(object: &str, property: &str) -> Option<String> {
    let bus = gio::bus_get_future(gio::BusType::System).await.ok()?;
    let reply = bus
        .call_future(Some(UDISKS), object, "org.freedesktop.DBus.Properties", t("Get"),
                     Some(&("org.freedesktop.UDisks2.Block", property).to_variant()),
                     Some(glib::VariantTy::new("(v)").unwrap()), gio::DBusCallFlags::NONE, 10_000)
        .await
        .ok()?;
    reply.child_value(0).as_variant()?.str().map(String::from)
}

/// Mounts its file system without writing to it (Filesystem.Mount, which
/// asks for a password when it needs one): where it is mounted
async fn udisks_mount_read_only(object: &str) -> Result<String, String> {
    let bus = gio::bus_get_future(gio::BusType::System).await.map_err(|e| e.message().to_string())?;
    let options = glib::VariantDict::new(None);
    options.insert("options", "ro");
    let params = glib::Variant::tuple_from_iter([options.end()]);
    let reply = bus
        .call_future(Some(UDISKS), object, "org.freedesktop.UDisks2.Filesystem", t("Mount"), Some(&params),
                     Some(glib::VariantTy::new("(s)").unwrap()), gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION, 120_000)
        .await
        .map_err(udisks_words)?;
    reply.child_value(0).str().map(String::from).ok_or_else(|| t("UDisks gave no folder").into())
}

/// UDisks's own words, without its D-Bus prefix
fn udisks_words(e: glib::Error) -> String {
    let m = e.message().to_string();
    m.split_once(": ").filter(|(p, _)| p.starts_with("GDBus.Error")).map(|(_, r)| r.to_string()).unwrap_or(m)
}

/// Sets its file system's label (Filesystem.SetLabel: polkit asks for a
/// password when it needs one)
async fn udisks_set_label(object: &str, label: &str) -> Result<(), String> {
    let bus = gio::bus_get_future(gio::BusType::System).await.map_err(|e| e.message().to_string())?;
    let params = glib::Variant::tuple_from_iter([label.to_variant(), glib::VariantDict::new(None).end()]);
    bus.call_future(Some(UDISKS), object, "org.freedesktop.UDisks2.Filesystem", "SetLabel", Some(&params), None,
                    gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION, 120_000)
        .await
        .map(|_| ())
        .map_err(udisks_words)
}

/// UDisks can make this file system here (Manager.CanFormat: its mkfs is installed)
async fn udisks_can_format(kind: &str) -> bool {
    let Ok(bus) = gio::bus_get_future(gio::BusType::System).await else { return false };
    bus.call_future(Some(UDISKS), "/org/freedesktop/UDisks2/Manager", "org.freedesktop.UDisks2.Manager", "CanFormat",
                    Some(&(kind,).to_variant()), Some(glib::VariantTy::new("((bs))").unwrap()), gio::DBusCallFlags::NONE, 10_000)
        .await
        .ok()
        .and_then(|r| r.child_value(0).child_value(0).get::<bool>())
        .unwrap_or(false)
}

/// Its file system unmounted (Filesystem.Unmount), wherever it is mounted
async fn udisks_unmount(object: &str) -> Result<(), String> {
    let bus = gio::bus_get_future(gio::BusType::System).await.map_err(|e| e.message().to_string())?;
    let params = glib::Variant::tuple_from_iter([glib::VariantDict::new(None).end()]);
    match bus
        .call_future(Some(UDISKS), object, "org.freedesktop.UDisks2.Filesystem", t("Unmount"), Some(&params), None,
                     gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION, 120_000)
        .await
    {
        Ok(_) => Ok(()),
        // (not mounted, or no file system on it at all: nothing to do)
        Err(e) if e.message().contains("NotMounted") || e.message().contains("No such interface") => Ok(()),
        Err(e) => Err(udisks_words(e)),
    }
}

/// Makes a new, empty file system on it (Block.Format, as GNOME Disks
/// does: the partition's type updated, the new top folder the user's), with
/// mkfs's extra arguments when there are any (UDisks 2.10's `mkfs-args`)
async fn udisks_format(object: &str, kind: &str, label: &str, mkfs_args: &[&str]) -> Result<(), String> {
    let bus = gio::bus_get_future(gio::BusType::System).await.map_err(|e| e.message().to_string())?;
    let options = glib::VariantDict::new(None);
    options.insert("label", label);
    options.insert("update-partition-type", true);
    if matches!(kind, "ext4" | "btrfs" | "f2fs" | "xfs") {
        options.insert("take-ownership", true);
    }
    if !mkfs_args.is_empty() {
        options.insert("mkfs-args", mkfs_args.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    }
    let params = glib::Variant::tuple_from_iter([kind.to_variant(), options.end()]);
    bus.call_future(Some(UDISKS), object, "org.freedesktop.UDisks2.Block", t("Format"), Some(&params), None,
                    gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION, 30 * 60_000)
        .await
        .map(|_| ())
        .map_err(udisks_words)
}

/// The drive's Format…: a name, a file system (those UDisks can make here)
/// and, for ext4 and F2FS, Case-Insensitive Folders (made with casefold, so
/// a folder can be set so in its Properties); then, once confirmed, it is
/// unmounted and formatted (polkit asks for a password when it needs one)
fn format_drive(sb: Sidebar, row: gtk::ListBoxRow, device: String, name: String) {
    glib::MainContext::default().spawn_local(async move {
        let object = match udisks_block(&device).await {
            Ok(o) => o,
            Err(e) => {
                sb.message(tr!("Could not format the drive: {}", e));
                return;
            }
        };
        let mut choices = Vec::new();
        for c in tuck_core::casefold::FS_CHOICES {
            if udisks_can_format(c.udisks).await {
                choices.push(c);
            }
        }
        if choices.is_empty() {
            sb.message(t("No file system can be made here: UDisks found none of their tools").into());
            return;
        }
        let current = udisks_label(&object).await.filter(|l| !l.is_empty()).unwrap_or_else(|| name.clone());
        let list = gtk::ListBox::builder().css_classes(["boxed-list"]).selection_mode(gtk::SelectionMode::None).build();
        let label_row = adw::EntryRow::builder().title(t("Name")).text(&current).build();
        let labels: Vec<&str> = choices.iter().map(|c| c.label).collect();
        let kind_row = adw::ComboRow::builder().title(t("Type")).model(&gtk::StringList::new(&labels)).build();
        let cf_row = adw::SwitchRow::builder()
            .title(t("Case-Insensitive Folders"))
            .subtitle(t("Folders can then be set to match names whatever their case, in their Properties"))
            .build();
        list.append(&label_row);
        list.append(&kind_row);
        list.append(&cf_row);
        let choices = std::rc::Rc::new(choices);
        let show_cf = {
            let (choices, cf_row) = (choices.clone(), cf_row.clone());
            move |k: &adw::ComboRow| cf_row.set_visible(choices.get(k.selected() as usize).is_some_and(|c| c.casefold))
        };
        show_cf(&kind_row);
        kind_row.connect_selected_notify(show_cf);
        let dialog = adw::AlertDialog::builder()
            .heading(t("Format Drive"))
            .body(tr!("Everything on “{}” ({}) will be erased. This cannot be undone.", name, device))
            .extra_child(&list)
            .default_response("cancel")
            .close_response("cancel")
            .build();
        dialog.add_responses(&[("cancel", t("Cancel")), ("format", t("Format"))]);
        dialog.set_response_appearance("format", adw::ResponseAppearance::Destructive);
        dialog.connect_response(None, move |_, r| {
            if r != "format" {
                return;
            }
            let Some(choice) = choices.get(kind_row.selected() as usize) else { return };
            let max = choice.label_max;
            let label: String = label_row.text().trim().chars().take(max).collect();
            let args = if choice.casefold && cf_row.is_active() { tuck_core::casefold::casefold_args(choice.udisks) } else { vec![] };
            let (sb, object, name, kind) = (sb.clone(), object.clone(), name.clone(), choice.udisks);
            glib::MainContext::default().spawn_local(async move {
                sb.message(tr!("Formatting “{}”…", name));
                let result = match udisks_unmount(&object).await {
                    Ok(()) => udisks_format(&object, kind, &label, &args).await,
                    Err(e) => Err(tr!("it could not be unmounted ({})", e)),
                };
                match result {
                    Ok(()) => {
                        let shown = if label.is_empty() { name.clone() } else { label.clone() };
                        sb.message(tr!("“{}” is formatted.", shown));
                        let sb2 = sb.clone();
                        glib::timeout_add_local_once(std::time::Duration::from_millis(800), move || sb2.rebuild());
                    }
                    Err(e) => sb.message(tr!("Could not format “{}”: {}", name, e)),
                }
            });
        });
        dialog.present(Some(&row));
    });
}

fn user_dir_icon(d: UserDir) -> &'static str {
    match d {
        UserDir::Home => "tuck-home-symbolic",
        UserDir::Desktop => "tuck-desktop-symbolic",
        UserDir::Documents => "tuck-documents-symbolic",
        UserDir::Downloads => "tuck-downloads-symbolic",
        UserDir::Music => "tuck-music-symbolic",
        UserDir::Pictures => "tuck-pictures-symbolic",
        UserDir::Videos => "tuck-videos-symbolic",
        UserDir::Templates => "folder-templates-symbolic",
        UserDir::Public => "folder-publicshare-symbolic",
    }
}

/// A server itself ("smb://192.168.1.20/"), named by its host alone
/// ("192.168.1.20") rather than GVFS's "Windows shares on 192.168.1.20";
/// None for anything else (a share or a folder on it keeps its name).
fn server_name(file: &gio::File) -> Option<String> {
    if file.path().is_some_and(|p| !p.to_string_lossy().contains("/gvfs/")) {
        return None;
    }
    // (a phone or a camera: its maker and model, not its USB serial)
    if let Some(name) = tuck_core::devname::from_uri(&file.uri()) {
        return Some(name);
    }
    let uri = glib::Uri::parse(&file.uri(), glib::UriFlags::NONE).ok()?;
    let host = uri.host()?.to_string();
    let path = uri.path();
    (!host.is_empty() && (path.is_empty() || path == "/")).then_some(host)
}

fn icon_name(icon: &gio::Icon) -> Option<String> {
    icon.downcast_ref::<gio::ThemedIcon>()
        .and_then(|t| t.names().first().map(|s| s.to_string()))
}
