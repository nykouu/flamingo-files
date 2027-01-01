// SPDX-License-Identifier: GPL-3.0-or-later
//! Context menus. Common actions sit at the top level, never buried.

use tuck_core::i18n::t;
use gtk::prelude::*;
use gtk::{gio, glib};
use tuck_core::paths::{UserDir, UserDirs};

pub struct Selection {
    pub count: usize,
    pub has_archive: bool,
    pub has_installable: bool,
    /// One script is selected: Run comes first
    pub is_script: bool,
    /// AppImages only: Open runs them (Install… installs)
    pub is_appimage: bool,
    /// Disc images only: Mount comes first (it is what Open does)
    pub is_disk_image: bool,
    /// How many of the selected are fonts: Install (one) or Install All
    /// (several) comes first; the rest of the selection is left out of it
    pub fonts: usize,
    pub has_dir: bool,
    pub has_file: bool,
    pub in_trash: bool,
    /// One folder of this computer's, that GVfs can open as the administrator
    pub can_admin: bool,
    /// Dolphin service-menu actions that apply.
    pub services: Vec<crate::services_ui::Entry>,
    /// Apps for Open With: (desktop id, name), default first.
    pub apps: Vec<(String, String)>,
    /// Entries from addons: (label, action).
    pub addon_items: Vec<(&'static str, &'static str)>,
}

/// Apps that open every file in `files`' content type: (id, name).
pub fn apps_for(content_type: &str) -> Vec<(String, String)> {
    let mut apps: Vec<gio::AppInfo> = gio::AppInfo::default_for_type(content_type, false).into_iter().collect();
    for a in gio::AppInfo::recommended_for_type(content_type) {
        if !apps.iter().any(|b| b.id() == a.id()) {
            apps.push(a);
        }
    }
    apps.into_iter().filter(|a| a.should_show()).filter_map(|a| Some((a.id()?.to_string(), a.display_name().to_string()))).take(8).collect()
}

/// Menu for right-clicking one or more items.
pub fn item_menu(sel: &Selection) -> gio::Menu {
    let menu = gio::Menu::new();
    if sel.in_trash {
        let s = gio::Menu::new();
        s.append(Some("_Restore"), Some("win.restore"));
        s.append(Some(t("_Delete Permanently…")), Some("win.delete"));
        menu.append_section(None, &s);
        let s = gio::Menu::new();
        s.append(Some("P_roperties"), Some("win.properties"));
        menu.append_section(None, &s);
        return menu;
    }

    let open = gio::Menu::new();
    if sel.has_installable && sel.count == 1 {
        open.append(Some("_Install…"), Some("win.install"));
    }
    if sel.fonts > 0 {
        open.append(Some(if sel.fonts == 1 { t("_Install Font") } else { t("_Install All Fonts") }), Some("win.install-fonts"));
    }
    // (a script's Open is Run: Open With edits it)
    if sel.is_script && sel.count == 1 {
        open.append(Some("_Run"), Some("win.run"));
    } else if sel.is_appimage {
        open.append(Some("_Open"), Some("win.run-appimage"));
    } else if sel.is_disk_image {
        open.append(Some("_Mount"), Some("win.mount-image"));
    } else {
        open.append(Some("_Open"), Some("win.open"));
    }
    if sel.has_dir {
        open.append(Some(t("Open in New _Tab")), Some("win.open-new-tab"));
    }
    if sel.has_file {
        // A submenu that opens beside the menu: the usual apps, then "Other".
        let with = gio::Menu::new();
        let apps = gio::Menu::new();
        for (id, name) in &sel.apps {
            let item = gio::MenuItem::new(Some(name), None);
            item.set_action_and_target_value(Some("win.open-with-app"), Some(&glib::Variant::from(id.as_str())));
            apps.append_item(&item);
        }
        with.append_section(None, &apps);
        let other = gio::Menu::new();
        other.append(Some(t("_Other Application…")), Some("win.open-with"));
        with.append_section(None, &other);
        open.append_submenu(Some(t("Open _With")), &with);
    }
    menu.append_section(None, &open);

    let edit = gio::Menu::new();
    edit.append(Some("Cu_t"), Some("win.cut"));
    edit.append(Some("_Copy"), Some("win.copy"));
    if sel.count == 1 && sel.has_dir {
        edit.append(Some(t("_Paste Into Folder")), Some("win.paste-into"));
    }
    menu.append_section(None, &edit);

    let manage = gio::Menu::new();
    manage.append(Some("Re_name…"), Some("win.rename"));
    if sel.has_archive {
        manage.append(Some(t("E_xtract Here")), Some("win.extract"));
    }
    manage.append(Some(t("Add to Arc_hive…")), Some("win.compress"));
    for (label, action) in &sel.addon_items {
        manage.append(Some(label), Some(action));
    }
    manage.append(Some("_Duplicate"), Some("win.duplicate"));
    manage.append(Some(t("Create _Link")), Some("win.link"));
    manage.append(Some(t("_Move To…")), Some("win.move-to"));
    manage.append(Some(t("Cop_y To…")), Some("win.copy-to"));
    manage.append(Some(t("Move to T_rash")), Some("win.trash"));
    manage.append(Some(t("_Delete Permanently…")), Some("win.delete"));
    menu.append_section(None, &manage);

    let more = gio::Menu::new();
    more.append(Some(t("Copy _Path")), Some("win.copy-path"));
    if sel.count == 1 && sel.has_dir {
        more.append(Some(t("Open in T_erminal")), Some("win.open-terminal-here"));
        if sel.can_admin {
            more.append(Some(t("Open as _Admin")), Some("win.open-admin-here"));
        }
        // (Nautilus: a folder can be bookmarked from its menu)
        more.append(Some(t("Add to _Bookmarks")), Some("win.add-to-places"));
    }
    menu.append_section(None, &more);

    if !sel.services.is_empty() {
        // Service menus: grouped into their submenus, like Dolphin.
        let section = gio::Menu::new();
        let mut subs: Vec<(String, gio::Menu)> = Vec::new();
        for (sub, label, idx) in &sel.services {
            let item = gio::MenuItem::new(Some(label), None);
            item.set_action_and_target_value(Some("win.service-action"), Some(&glib::Variant::from(*idx)));
            match sub {
                Some(name) => match subs.iter().find(|(n, _)| n == name) {
                    Some((_, m)) => m.append_item(&item),
                    None => {
                        let m = gio::Menu::new();
                        m.append_item(&item);
                        subs.push((name.clone(), m));
                    }
                },
                None => section.append_item(&item),
            }
        }
        for (name, m) in subs {
            section.append_submenu(Some(&name), &m);
        }
        menu.append_section(None, &section);
    }

    let props = gio::Menu::new();
    props.append(Some("P_roperties"), Some("win.properties"));
    menu.append_section(None, &props);
    menu
}

/// Menu for right-clicking empty space in a folder.
pub fn background_menu(in_trash: bool, writable: bool, can_admin: bool) -> gio::Menu {
    let menu = gio::Menu::new();
    if in_trash {
        let s = gio::Menu::new();
        s.append(Some(t("_Empty Trash…")), Some("win.empty-trash"));
        s.append(Some(t("Select _All")), Some("win.select-all"));
        menu.append_section(None, &s);
        return menu;
    }
    if writable {
        let new = gio::Menu::new();
        new.append(Some(t("New _Folder…")), Some("win.new-folder"));
        new.append_submenu(Some(t("New _Document")), &templates_menu());
        menu.append_section(None, &new);
        let edit = gio::Menu::new();
        edit.append(Some("_Paste"), Some("win.paste"));
        edit.append(Some(t("Select _All")), Some("win.select-all"));
        menu.append_section(None, &edit);
    } else {
        let edit = gio::Menu::new();
        edit.append(Some(t("Select _All")), Some("win.select-all"));
        menu.append_section(None, &edit);
    }
    let view = gio::Menu::new();
    view.append(Some(t("Add to _Bookmarks")), Some("win.add-to-places"));
    view.append(Some(t("Open in T_erminal")), Some("win.open-terminal"));
    if can_admin {
        view.append(Some(t("Open as _Admin")), Some("win.open-admin"));
    }
    view.append(Some(t("Show _Hidden Files")), Some("win.show-hidden"));
    menu.append_section(None, &view);
    let props = gio::Menu::new();
    props.append(Some("P_roperties"), Some("win.folder-properties"));
    menu.append_section(None, &props);
    menu
}

/// "New Document": an empty file, then everything in ~/Templates.
pub fn templates_menu() -> gio::Menu {
    let m = gio::Menu::new();
    m.append(Some(t("_Empty File…")), Some("win.new-file::"));
    if let Some(dir) = UserDirs::load().get(UserDir::Templates) {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| !n.starts_with('.'))
                    .collect()
            })
            .unwrap_or_default();
        names.sort_by(|a, b| tuck_core::sort::natural_cmp(a, b));
        if !names.is_empty() {
            let s = gio::Menu::new();
            for n in names {
                let label = tuck_core::names::split_ext(&n).0.to_string();
                let item = gio::MenuItem::new(Some(&label.replace('_', "__")), None);
                item.set_action_and_target_value(Some("win.new-file"), Some(&glib_variant(&n)));
                s.append_item(&item);
            }
            m.append_section(None, &s);
        }
    }
    m
}

fn glib_variant(s: &str) -> gtk::glib::Variant {
    use gtk::prelude::ToVariant;
    s.to_variant()
}
