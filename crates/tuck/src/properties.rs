// SPDX-License-Identifier: GPL-3.0-or-later
//! Properties: what an item is, how big it is (folders are measured in the
//! background), where it lives, how much space is left on its drive, and who
//! may read or change it.

use tuck_core::i18n::t;
use tuck_core::tr;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;

use adw::prelude::*;
use gtk::{gio, glib};
use tuck_core::ops::{self, Cancel};
use tuck_core::perms::{self, Access, Who};
use tuck_core::{format, paths};

use crate::item::FileItem;

pub fn show(parent: &gtk::Widget, items: &[FileItem]) {
    if items.is_empty() {
        return;
    }
    let dialog = adw::PreferencesDialog::builder()
        .title(if items.len() == 1 { t("Properties").to_string() } else { tr!("Properties of {} Items", items.len()) })
        .search_enabled(false)
        .content_width(440)
        .build();
    let page = adw::PreferencesPage::new();
    dialog.add(&page);

    // Header: icon, name, kind.
    let head = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).margin_bottom(6).build();
    let icon = gtk::Image::builder().gicon(&items[0].icon()).pixel_size(96).build();
    let title = if items.len() == 1 { items[0].name() } else { tr!("{} items", items.len()) };
    let name = gtk::Label::builder().label(&title).wrap(true).justify(gtk::Justification::Center).css_classes(["title-2"]).build();
    let kind_text = if items.len() == 1 {
        let k = items[0].meta().type_name.clone();
        if k.is_empty() { t("Unknown kind").into() } else { k }
    } else {
        let dirs = items.iter().filter(|i| i.is_dir()).count();
        tr!("{} folders, {} files", dirs, items.len() - dirs)
    };
    let kind = gtk::Label::builder().label(&kind_text).css_classes(["dim-label"]).build();
    head.append(&icon);
    head.append(&name);
    head.append(&kind);
    let head_group = adw::PreferencesGroup::new();
    head_group.add(&head);
    page.add(&head_group);

    let general = adw::PreferencesGroup::builder().title(t("General")).build();
    page.add(&general);

    let paths: Vec<PathBuf> = items.iter().filter_map(|i| i.path()).collect();
    let size_row = row(&general, t("Size"), t("Calculating…"));
    measure_into(&size_row, paths.clone(), items.iter().any(|i| i.is_dir()));

    if let [item] = items {
        if let Some(parent_dir) = item.file().parent() {
            let loc = crate::address::text(&parent_dir);
            let r = row(&general, t("Location"), &loc);
            let open = gtk::Button::builder()
                .icon_name("tuck-open-folder-symbolic")
                .tooltip_text(t("Open Containing Folder"))
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build();
            open.update_property(&[gtk::accessible::Property::Label(t("Open Containing Folder"))]);
            let f = parent_dir.clone();
            let d = dialog.clone();
            open.connect_clicked(move |b| {
                let launcher = gtk::FileLauncher::new(Some(&f));
                launcher.launch(b.root().and_downcast_ref::<gtk::Window>(), gio::Cancellable::NONE, |_| {});
                d.close();
            });
            r.add_suffix(&open);
        }
        if let Some(t) = item.link_target() {
            row(&general, tuck_core::i18n::t("Link Target"), &t);
        }
        if let Some((orig, deleted)) = item.trash_info() {
            row(&general, t("Original Location"), &paths::display(&orig, &paths::home()));
            if let Some(d) = deleted {
                row(&general, t("Deleted"), &d.replace('T', " "));
            }
        }
        if let Some(p) = item.path()
            && let Ok(m) = std::fs::symlink_metadata(&p) {
                row(&general, t("Modified"), &format::date_full(m.mtime()));
                row(&general, t("Accessed"), &format::date_full(m.atime()));
                if let Some(c) = item.created() {
                    row(&general, t("Created"), &format::date_full(c));
                }
            }
    }

    // Hidden in Flamingo Files only: not renamed, other apps still show it
    // (Show Hidden Files shows it here too, faded)
    if !paths.is_empty() && paths.len() == items.len() {
        let dotted = items.iter().all(|i| i.name().starts_with('.'));
        let settings = !dotted && items.iter().all(|i| tuck_core::entry::is_folder_settings(&i.name()));
        let fsck = !dotted && items.iter().all(|i| tuck_core::entry::is_lost_found(&i.name()));
        let mine = paths.iter().all(|p| tuck_core::hiddenset::contains(p));
        let hidden = adw::SwitchRow::builder()
            .title(t("Hidden"))
            .subtitle(if dotted {
                t("Its name starts with a dot, which hides it everywhere")
            } else if settings {
                t("Windows keeps a folder’s settings in it, so it is always hidden")
            } else if fsck {
                t("Where a disk check puts what it recovers, so it is always hidden")
            } else {
                t("Hide it in Flamingo Files, without renaming it. Other apps still show it")
            })
            .active(dotted || settings || fsck || mine)
            .sensitive(!dotted && !settings && !fsck)
            .build();
        let paths = paths.clone();
        hidden.connect_active_notify(move |r| {
            let on = r.is_active();
            for p in &paths {
                if let Err(e) = tuck_core::hiddenset::set_hidden(p, on) {
                    eprintln!("hidden: {}: {e}", p.display());
                }
            }
            crate::window::Window::reload_all();
        });
        general.add(&hidden);
    }

    // Case-insensitive names (ext4 or F2FS made with casefold: the folder's
    // own flag, chattr +F; set or cleared only while it is empty)
    if let ([item], [path]) = (items, paths.as_slice())
        && item.is_dir()
        && tuck_core::casefold::can_casefold(path)
    {
        let on = tuck_core::casefold::is_casefolded(path);
        let empty = std::fs::read_dir(path).map(|mut d| d.next().is_none()).unwrap_or(false);
        let cf = adw::SwitchRow::builder()
            .title("Case-Insensitive")
            .subtitle(if empty {
                t("Names in it match whatever their case, as on Windows")
            } else {
                t("Names in it match whatever their case. Only an empty folder can change this")
            })
            .active(on)
            .sensitive(empty)
            .build();
        let (path, dlg) = (path.clone(), dialog.clone());
        let undoing = std::rc::Rc::new(std::cell::Cell::new(false));
        cf.connect_active_notify(move |r| {
            if undoing.get() {
                return;
            }
            if let Err(e) = tuck_core::casefold::set_casefold(&path, r.is_active()) {
                dlg.add_toast(adw::Toast::new(&e.to_string()));
                undoing.set(true);
                r.set_active(!r.is_active());
                undoing.set(false);
            }
        });
        general.add(&cf);
    }

    // Drive.
    if let Some(first) = paths.first() {
        let probe = if first.is_dir() { first.clone() } else { first.parent().map(PathBuf::from).unwrap_or_else(|| first.clone()) };
        let drive = adw::PreferencesGroup::builder().title(t("Drive")).build();
        let r = row(&drive, t("Free Space"), "…");
        page.add(&drive);
        free_space_into(&r, gio::File::for_path(&probe), None);
    }

    // Customization: a folder's symbol, drawn over its icon in every view
    // and shown alone in the sidebar's bookmarks (one local folder)
    if let ([item], [path]) = (items, paths.as_slice())
        && item.is_dir()
    {
        page.add(&customization_group(&dialog, path.clone(), &icon, item));
    }

    // Permissions: single local item only.
    if let ([item], [path]) = (items, paths.as_slice())
        && let Ok(m) = std::fs::symlink_metadata(path)
            && !m.file_type().is_symlink() {
                page.add(&permissions_group(&dialog, path.clone(), &m, item.is_dir()));
            }

    dialog.present(Some(parent));
}

/// Fills a "Free Space" row: how much is free of how much (and the file
/// system, or with `fs_row` there instead), with a bar of how full it is
fn free_space_into(r: &adw::ActionRow, f: gio::File, fs_row: Option<adw::ActionRow>) {
    let r = r.clone();
    glib::MainContext::default().spawn_local(async move {
        let Ok(info) = f.query_filesystem_info_future("filesystem::size,filesystem::free,filesystem::type", glib::Priority::LOW).await else {
            r.set_subtitle(t("Unknown"));
            return;
        };
        let size = info.attribute_uint64("filesystem::size");
        let free = info.attribute_uint64("filesystem::free");
        let fs = info.attribute_string("filesystem::type").map(|s| s.to_string()).unwrap_or_default();
        let inline = if fs.is_empty() || fs_row.is_some() { String::new() } else { tr!(" · {}", fs) };
        if let Some(fr) = &fs_row {
            fr.set_subtitle(if fs.is_empty() { t("Unknown") } else { &fs });
        }
        r.set_subtitle(&tr!("{} free of {}{}", format::size(free), format::size(size), inline));
        let bar = gtk::LevelBar::builder().value(if size > 0 { (size - free) as f64 / size as f64 } else { 0.0 }).width_request(90).valign(gtk::Align::Center).css_classes(["storage-bar"]).build();
        bar.remove_offset_value(Some(gtk::LEVEL_BAR_OFFSET_LOW));
        bar.remove_offset_value(Some(gtk::LEVEL_BAR_OFFSET_HIGH));
        bar.remove_offset_value(Some(gtk::LEVEL_BAR_OFFSET_FULL));
        r.add_suffix(&bar);
    });
}

/// What a drive's Properties shows (from the sidebar's row)
pub struct DriveProps {
    pub name: String,
    /// Its own icon's name, shown when no look was chosen
    pub own_icon: String,
    /// What its look is kept by (tuck_core::driveicons)
    pub key: Option<String>,
    /// "/dev/…"
    pub device: Option<String>,
    /// Where it is, when it is mounted
    pub root: Option<gio::File>,
}

/// A drive's icon: the look chosen for it (a symbol or a picture), else
/// `own`
pub fn drive_gicon(look: Option<&str>, own: &str) -> gio::Icon {
    match look {
        Some(l) if tuck_core::driveicons::is_image(l) && std::path::Path::new(l).is_file() => {
            gio::FileIcon::new(&gio::File::for_path(l)).upcast()
        }
        Some(l) if !tuck_core::driveicons::is_image(l) => gio::ThemedIcon::new(l).upcast(),
        _ => gio::ThemedIcon::new(own).upcast(),
    }
}

/// A drive's Properties: what and where it is, how full, and its look
/// (Customization), as a folder's has. `changed` runs when the look does.
pub fn show_drive(parent: &gtk::Widget, d: DriveProps, changed: impl Fn() + 'static) {
    let dialog = adw::PreferencesDialog::builder().title("Properties").search_enabled(false).content_width(440).build();
    let page = adw::PreferencesPage::new();
    dialog.add(&page);
    let look = || d.key.as_ref().and_then(|k| tuck_core::driveicons::load().get(k).cloned());

    let head = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).margin_bottom(6).build();
    let icon = gtk::Image::builder().gicon(&drive_gicon(look().as_deref(), &d.own_icon)).pixel_size(96).build();
    let local = d.root.as_ref().and_then(|r| r.path());
    let kind = match (&d.root, &local) {
        (None, _) => t("Drive, not mounted"),
        (Some(_), None) => t("Network share"),
        (Some(_), Some(_)) if d.device.is_some() => t("Drive"),
        _ => t("Mounted folder"),
    };
    head.append(&icon);
    head.append(&gtk::Label::builder().label(&d.name).wrap(true).justify(gtk::Justification::Center).css_classes(["title-2"]).build());
    head.append(&gtk::Label::builder().label(kind).css_classes(["dim-label"]).build());
    let head_group = adw::PreferencesGroup::new();
    head_group.add(&head);
    page.add(&head_group);

    let general = adw::PreferencesGroup::builder().title(t("General")).build();
    page.add(&general);
    if let Some(root) = &d.root {
        let (title, value) = match &local {
            Some(p) => (t("Mounted At"), p.display().to_string()),
            None => (t("Address"), crate::address::text(root)),
        };
        let r = row(&general, title, &value);
        let open = gtk::Button::builder()
            .icon_name("tuck-open-folder-symbolic")
            .tooltip_text(t("Open"))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        open.update_property(&[gtk::accessible::Property::Label(t("Open"))]);
        let (f, dlg) = (root.clone(), dialog.clone());
        open.connect_clicked(move |b| {
            let launcher = gtk::FileLauncher::new(Some(&f));
            launcher.launch(b.root().and_downcast_ref::<gtk::Window>(), gio::Cancellable::NONE, |_| {});
            dlg.close();
        });
        r.add_suffix(&open);
    }
    // (what the disk is: its model, and solid state or spinning, from sysfs)
    if let Some(hw) = d.device.as_deref().and_then(tuck_core::drives::hardware) {
        if let Some(m) = &hw.model {
            row(&general, t("Model"), m);
        }
        if let Some(k) = hw.kind {
            row(&general, t("Type"), k);
        }
    }
    if let Some(dev) = &d.device {
        row(&general, t("Device"), dev);
    }
    if let Some(uuid) = d.key.as_deref().and_then(|k| k.strip_prefix("uuid:")) {
        row(&general, "UUID", uuid);
    }
    match &d.root {
        Some(root) => {
            let fs = row(&general, t("File System"), "…");
            let space = adw::PreferencesGroup::builder().title(t("Space")).build();
            page.add(&space);
            let free = row(&space, t("Free Space"), "…");
            free_space_into(&free, root.clone(), Some(fs));
        }
        None => {
            row(&general, t("Status"), t("Not mounted"));
        }
    }

    if let Some(key) = d.key.clone() {
        page.add(&drive_customization(&dialog, key, &icon, d.own_icon.clone(), std::rc::Rc::new(changed)));
    }
    dialog.present(Some(parent));
}

/// A drive's Customization: a Symbol or an Image in place of its icon, in
/// the sidebar; choosing one replaces the other
fn drive_customization(dialog: &adw::PreferencesDialog, key: String, head: &gtk::Image, own: String, changed: std::rc::Rc<dyn Fn()>) -> adw::PreferencesGroup {
    let g = adw::PreferencesGroup::builder()
        .title(t("Customization"))
        .description(t("Shown for this drive in the sidebar"))
        .build();
    let (sym_row, sym_prev, sym_clear) = look_row(t("Symbol"), t("An icon in place of the drive's own"));
    let (img_row, img_prev, img_clear) = look_row(t("Image"), t("A picture in place of the drive's icon"));
    img_prev.set_pixel_size(24);
    let show = {
        let (key, head, own) = (key.clone(), head.clone(), own.clone());
        let (sym_prev, sym_clear, img_prev, img_clear) = (sym_prev.clone(), sym_clear.clone(), img_prev.clone(), img_clear.clone());
        move || {
            let look = tuck_core::driveicons::load().get(&key).cloned();
            let image = look.as_deref().is_some_and(tuck_core::driveicons::is_image);
            let sym = look.as_deref().filter(|_| !image);
            sym_prev.set_icon_name(sym);
            sym_prev.set_visible(sym.is_some());
            sym_clear.set_visible(sym.is_some());
            match look.as_deref().filter(|_| image) {
                Some(p) => img_prev.set_from_gicon(&gio::FileIcon::new(&gio::File::for_path(p))),
                None => img_prev.clear(),
            }
            img_prev.set_visible(image);
            img_clear.set_visible(image);
            head.set_from_gicon(&drive_gicon(look.as_deref(), &own));
        }
    };
    show();
    let done = {
        let (d, show, changed) = (dialog.clone(), show.clone(), changed.clone());
        move |r: std::io::Result<()>| {
            if let Err(e) = r {
                d.add_toast(adw::Toast::new(&tr!("Couldn't change the drive's look: {}", e)));
            }
            show();
            changed();
        }
    };
    {
        let (d, key, done) = (dialog.clone(), key.clone(), done.clone());
        sym_row.connect_activated(move |_| {
            let (key, done) = (key.clone(), done.clone());
            crate::foldericons_ui::choose(&d, move |name| done(tuck_core::driveicons::set(&key, Some(&name))));
        });
    }
    {
        let (d, key, done) = (dialog.clone(), key.clone(), done.clone());
        img_row.connect_activated(move |_| {
            let filter = gtk::FileFilter::new();
            filter.set_name(Some(t("Images")));
            filter.add_pixbuf_formats();
            filter.add_mime_type("image/svg+xml");
            let filters = gio::ListStore::new::<gtk::FileFilter>();
            filters.append(&filter);
            let chooser = gtk::FileDialog::builder().title("Choose an Image").modal(true).filters(&filters).default_filter(&filter).build();
            let window = d.root().and_downcast::<gtk::Window>();
            let (key, done) = (key.clone(), done.clone());
            chooser.open(window.as_ref(), gio::Cancellable::NONE, move |res| {
                let Some(pic) = res.ok().and_then(|f| f.path()) else { return };
                done(tuck_core::driveicons::set_image(&key, &pic).map(|_| ()));
            });
        });
    }
    for clear in [&sym_clear, &img_clear] {
        let (key, done) = (key.clone(), done.clone());
        clear.connect_clicked(move |_| done(tuck_core::driveicons::set(&key, None)));
    }
    g.add(&sym_row);
    g.add(&img_row);
    g
}

/// A Customization row: its preview and its Remove button
fn look_row(title: &str, subtitle: &str) -> (adw::ActionRow, gtk::Image, gtk::Button) {
    let r = adw::ActionRow::builder().title(title).subtitle(subtitle).activatable(true).build();
    let preview = gtk::Image::builder().pixel_size(16).valign(gtk::Align::Center).build();
    let clear = gtk::Button::builder()
        .icon_name("edit-clear-symbolic")
        .tooltip_text(tr!("Remove {}", title))
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    clear.update_property(&[gtk::accessible::Property::Label(&tr!("Remove {}", title))]);
    r.add_suffix(&preview);
    r.add_suffix(&clear);
    r.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    (r, preview, clear)
}

fn row(group: &adw::PreferencesGroup, title: &str, value: &str) -> adw::ActionRow {
    let r = adw::ActionRow::builder().title(title).subtitle(value).subtitle_selectable(true).css_classes(["property"]).build();
    group.add(&r);
    r
}

/// Fill `row` with the total size, measuring folders on a worker thread.
fn measure_into(row: &adw::ActionRow, paths: Vec<PathBuf>, has_dirs: bool) {
    let (tx, rx) = async_channel::bounded::<(u64, u64)>(1);
    let cancel = Cancel::new();
    let c = cancel.clone();
    std::thread::spawn(move || {
        let mut bytes = 0;
        let mut items = 0;
        for p in &paths {
            let (b, n) = ops::measure(p, &c);
            bytes += b;
            items += n;
        }
        let _ = tx.send_blocking((bytes, items));
    });
    let row = row.clone();
    // Stop measuring if the dialog goes away.
    row.connect_destroy(move |_| cancel.cancel());
    glib::MainContext::default().spawn_local(async move {
        if let Ok((bytes, items)) = rx.recv().await {
            let mut text = tr!("{} ({} bytes)", format::size(bytes), group_digits(bytes));
            if has_dirs {
                text.push_str(&format!(" · {}", format::item_count(items)));
            }
            row.set_subtitle(&text);
        }
    });
}

fn permissions_group(dialog: &adw::PreferencesDialog, path: PathBuf, m: &std::fs::Metadata, is_dir: bool) -> adw::PreferencesGroup {
    let mode = m.permissions().mode();
    let owner = perms::user_name(m.uid()).unwrap_or_else(|| m.uid().to_string());
    let group_name = perms::group_name(m.gid()).unwrap_or_else(|| m.gid().to_string());
    let me = perms::current_uid();
    let can_change = me == 0 || me == m.uid();

    let g = adw::PreferencesGroup::builder()
        .title(t("Permissions"))
        .description(if can_change {
            tr!("{} ({})", perms::mode_string(mode), format!("{:o}", mode & 0o7777))
        } else {
            tr!("{} ({}) — only {} can change these.", perms::mode_string(mode), format!("{:o}", mode & 0o7777), owner)
        })
        .build();
    let state = std::rc::Rc::new(std::cell::Cell::new(mode));

    let apply = {
        let path = path.clone();
        let dialog = dialog.clone();
        let state = state.clone();
        let g = g.clone();
        move |new_mode: u32| -> bool {
            match std::fs::set_permissions(&path, std::fs::Permissions::from_mode(new_mode)) {
                Ok(()) => {
                    state.set(new_mode);
                    g.set_description(Some(&tr!("{} ({})", perms::mode_string(new_mode), format!("{:o}", new_mode & 0o7777))));
                    true
                }
                Err(e) => {
                    let err = ops::OpError::io(&e, &path, t("change the permissions of"));
                    dialog.add_toast(adw::Toast::new(&format!("{} {}", err.message, err.hint)));
                    false
                }
            }
        }
    };
    let apply = std::rc::Rc::new(apply);

    for (who, title) in [(Who::Owner, tr!("Owner · {}", owner)), (Who::Group, tr!("Group · {}", group_name)), (Who::Others, t("Everyone Else").to_string())] {
        let current = perms::access(mode, who);
        let labels: Vec<&str> = Access::CHOICES.iter().map(|a| a.label(is_dir)).collect();
        let list = gtk::StringList::new(&labels);
        let combo = adw::ComboRow::builder().title(&title).model(&list).sensitive(can_change).build();
        match Access::CHOICES.iter().position(|a| *a == current) {
            Some(i) => combo.set_selected(i as u32),
            None => {
                // Unusual bits (write-only): show them, don't silently change.
                list.append(current.label(is_dir));
                combo.set_selected(3);
            }
        }
        let apply = apply.clone();
        let state = state.clone();
        combo.connect_selected_notify(move |c| {
            let Some(a) = Access::CHOICES.get(c.selected() as usize) else { return };
            let new = perms::with_access(state.get(), who, *a, is_dir);
            if new != state.get() && !apply(new) {
                // Put the selector back to what is really on disk.
                let back = perms::access(state.get(), who);
                if let Some(i) = Access::CHOICES.iter().position(|x| *x == back) {
                    c.set_selected(i as u32);
                }
            }
        });
        g.add(&combo);
    }

    if !is_dir {
        let exec = adw::SwitchRow::builder()
            .title(t("Allow Running as a Program"))
            .subtitle(t("Needed for scripts and AppImages"))
            .active(perms::is_executable(mode))
            .sensitive(can_change)
            .build();
        let apply = apply.clone();
        let state = state.clone();
        exec.connect_active_notify(move |s| {
            let new = perms::with_executable(state.get(), s.is_active());
            if new != state.get() && !apply(new) {
                s.set_active(perms::is_executable(state.get()));
            }
        });
        g.add(&exec);
    }
    g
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

/// Properties › Customization: a Symbol (one of the icon theme's
/// symbolic icons, drawn on the folder) or an Image (a picture in place of
/// the folder icon); choosing one replaces the other
fn customization_group(dialog: &adw::PreferencesDialog, path: PathBuf, head: &gtk::Image, item: &FileItem) -> adw::PreferencesGroup {
    let g = adw::PreferencesGroup::builder()
        .title(t("Customization"))
        .description(t("Also shown in the sidebar when the folder is bookmarked"))
        .build();
    let suffixes = |r: &adw::ActionRow, what: &str| {
        let preview = gtk::Image::builder().pixel_size(16).valign(gtk::Align::Center).build();
        let clear = gtk::Button::builder()
            .icon_name("edit-clear-symbolic")
            .tooltip_text(tr!("Remove {}", what))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        clear.update_property(&[gtk::accessible::Property::Label(&tr!("Remove {}", what))]);
        r.add_suffix(&preview);
        r.add_suffix(&clear);
        r.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        (preview, clear)
    };
    let sym_row = adw::ActionRow::builder().title(t("Symbol")).subtitle(t("An icon drawn on the folder")).activatable(true).build();
    let img_row = adw::ActionRow::builder().title(t("Image")).subtitle(t("A picture in place of the folder icon")).activatable(true).build();
    let (sym_prev, sym_clear) = suffixes(&sym_row, t("Symbol"));
    let (img_prev, img_clear) = suffixes(&img_row, t("Image"));
    img_prev.set_pixel_size(24);

    // (the header's own icon: the folder with its symbol on it)
    let head_sym = crate::foldericons_ui::symbol_image(96);
    if let Some(parent) = head.parent().and_downcast::<gtk::Box>() {
        let overlay = gtk::Overlay::builder().halign(gtk::Align::Center).build();
        parent.insert_child_after(&overlay, Some(head));
        parent.remove(head);
        overlay.set_child(Some(head));
        overlay.add_overlay(&head_sym);
    }

    // Shows what the folder carries now, in both rows and the header
    let show = {
        let (path, item, head, head_sym) = (path.clone(), item.clone(), head.clone(), head_sym.clone());
        let (sym_prev, sym_clear, img_prev, img_clear) = (sym_prev.clone(), sym_clear.clone(), img_prev.clone(), img_clear.clone());
        move || {
            let sym = crate::foldericons_ui::get(&path);
            sym_prev.set_icon_name(sym.as_deref());
            sym_prev.set_visible(sym.is_some());
            sym_clear.set_visible(sym.is_some());
            let img = crate::foldericons_ui::image(&path);
            match &img {
                Some(p) => img_prev.set_from_gicon(&gio::FileIcon::new(&gio::File::for_path(p))),
                None => img_prev.clear(),
            }
            img_prev.set_visible(img.is_some());
            img_clear.set_visible(img.is_some());
            head.set_from_gicon(&item.icon());
            crate::foldericons_ui::bind_symbol(&head_sym, &item, 96);
        }
    };
    show();
    let report = {
        let d = dialog.clone();
        move |r: std::io::Result<()>| {
            if let Err(e) = r {
                d.add_toast(adw::Toast::new(&tr!("Couldn't change the folder's look: {}", e)));
            }
        }
    };

    {
        let (d, path, show, report) = (dialog.clone(), path.clone(), show.clone(), report.clone());
        sym_row.connect_activated(move |_| {
            let (path, show, report) = (path.clone(), show.clone(), report.clone());
            crate::foldericons_ui::choose(&d, move |name| {
                report(crate::foldericons_ui::set(&path, Some(&name)));
                show();
            });
        });
    }
    {
        let (d, path, show, report) = (dialog.clone(), path.clone(), show.clone(), report.clone());
        img_row.connect_activated(move |_| {
            let filter = gtk::FileFilter::new();
            filter.set_name(Some(t("Images")));
            filter.add_pixbuf_formats();
            filter.add_mime_type("image/svg+xml");
            let filters = gio::ListStore::new::<gtk::FileFilter>();
            filters.append(&filter);
            let chooser = gtk::FileDialog::builder().title("Choose an Image").modal(true).filters(&filters).default_filter(&filter).build();
            let window = d.root().and_downcast::<gtk::Window>();
            let (path, show, report) = (path.clone(), show.clone(), report.clone());
            chooser.open(window.as_ref(), gio::Cancellable::NONE, move |res| {
                let Some(pic) = res.ok().and_then(|f| f.path()) else { return };
                report(crate::foldericons_ui::set_image(&path, &pic));
                show();
            });
        });
    }
    for clear in [&sym_clear, &img_clear] {
        let (path, show, report) = (path.clone(), show.clone(), report.clone());
        clear.connect_clicked(move |_| {
            report(crate::foldericons_ui::set(&path, None));
            show();
        });
    }
    g.add(&sym_row);
    g.add(&img_row);
    g
}
