// SPDX-License-Identifier: GPL-3.0-or-later
//! Preferences: General, Appearance (see `appearance_ui`) and Keyboard.
//! Every change applies at once.

use tuck_core::i18n::t;
use tuck_core::tr;
use adw::prelude::*;
use gtk::{gdk, gio};

use crate::theme_ui;

pub fn show(parent: Option<&gtk::Window>) {
    show_page(parent, None);
}

/// General: how files behave when opened.
fn general_page() -> adw::PreferencesPage {
    let s = theme_ui::settings();
    let page = adw::PreferencesPage::builder().title(t("General")).name("general").icon_name("emblem-system-symbolic").build();
    let opening = adw::PreferencesGroup::builder().title(t("Opening Files")).build();
    page.add(&opening);
    // (each folder opens as it was last shown; off, one view for all)
    let views = adw::PreferencesGroup::builder().title(t("Views")).build();
    page.add(&views);
    if let Some(w) = crate::window::Window::any() {
        let fv = w.folder_views();
        let remember = adw::SwitchRow::builder()
            .title(t("Remember View Per Folder"))
            .subtitle(t("Each folder opens in the view it was last shown in. When off, every folder shares one view"))
            .active(fv.borrow().per_folder)
            .build();
        remember.connect_active_notify(move |r| {
            let on = r.is_active();
            {
                let mut v = fv.borrow_mut();
                v.per_folder = on;
                let _ = tuck_core::settings::save_json(&crate::views_file(), &*v);
            }
            crate::window::Window::reload_all();
        });
        views.add(&remember);
        // (folders with no view of their own; Last Used: the one chosen last)
        const MODES: [Option<tuck_core::settings::ViewMode>; 5] = {
            use tuck_core::settings::ViewMode::*;
            [None, Some(Icons), Some(Compact), Some(Details), Some(Columns)]
        };
        let fv = w.folder_views();
        let now = fv.borrow().fixed;
        let default = adw::ComboRow::builder()
            .title(t("Default View"))
            .subtitle(t("How folders open when they have no view of their own"))
            .model(&gtk::StringList::new(&[t("Last Used"), t("Icons"), t("Compact"), t("Details"), t("Columns")]))
            .selected(MODES.iter().position(|m| *m == now).unwrap_or(0) as u32)
            .build();
        default.connect_selected_notify(move |r| {
            {
                let mut v = fv.borrow_mut();
                v.fixed = MODES.get(r.selected() as usize).copied().flatten();
                let _ = tuck_core::settings::save_json(&crate::views_file(), &*v);
            }
            crate::window::Window::reload_all();
        });
        views.add(&default);
    }
    let extract = adw::SwitchRow::builder()
        .title(t("Extract Opened Archives"))
        .subtitle(t("Opening an archive unpacks it beside itself. When off, archives open like folders: copy files out of them, or add files to them"))
        .active(s.extract_opened_archives)
        .build();
    extract.connect_active_notify(|r| {
        let on = r.is_active();
        theme_ui::update_quiet(move |s| s.extract_opened_archives = on);
    });
    opening.add(&extract);
    let thumbs = adw::SwitchRow::builder()
        .title(t("Thumbnails in Lists"))
        .subtitle(t("Show previews of pictures, videos and documents in the List, Compact and Columns views, not only in the grid"))
        .active(s.list_thumbnails)
        .build();
    thumbs.connect_active_notify(|r| crate::thumbs_ui::set_in_lists(r.is_active()));
    views.add(&thumbs);
    let name_end = adw::SwitchRow::builder()
        .title(t("Shorten Names at the End"))
        .subtitle(t("A name too long to fit shows only its beginning. When off, it shows its beginning and its end"))
        .active(s.shorten_names_at_end)
        .build();
    name_end.connect_active_notify(|r| crate::thumbs_ui::set_name_end(r.is_active()));
    views.add(&name_end);
    let start = adw::PreferencesGroup::builder().title(t("Starting")).build();
    page.add(&start);
    let restore = adw::SwitchRow::builder()
        .title(t("Restore Directory on Launch"))
        .subtitle(t("Open the folders that were open when Flamingo Files last closed. When off, it opens in your Home folder"))
        .active(s.restore_directory)
        .build();
    restore.connect_active_notify(|r| {
        let on = r.is_active();
        theme_ui::update_quiet(move |s| s.restore_directory = on);
    });
    start.add(&restore);
    let shares = adw::SwitchRow::builder()
        .title(t("Show Mounted Network Drives"))
        .subtitle(t("List connected network shares with the drives. When off, they stay mounted, and bookmarks to them stay in the sidebar"))
        .active(s.show_network_mounts)
        .build();
    shares.connect_active_notify(|r| {
        let on = r.is_active();
        theme_ui::update_quiet(move |s| s.show_network_mounts = on);
        crate::window::Window::rebuild_sidebars();
    });
    views.add(&shares);
    let sizes = adw::PreferencesGroup::builder().title(t("Folder Sizes")).build();
    page.add(&sizes);
    let measure = adw::SwitchRow::builder()
        .title(t("Calculate Folder Sizes"))
        .subtitle(t("Show how much each folder holds in the list view and the information panel"))
        .active(s.folder_sizes)
        .build();
    let network = adw::SwitchRow::builder()
        .title(t("Include Network Shares"))
        .subtitle(t("Calculate the sizes of folders on network shares too. This can be slow and adds network traffic"))
        .active(s.network_folder_sizes)
        .sensitive(s.folder_sizes)
        .build();
    let n2 = network.clone();
    measure.connect_active_notify(move |r| {
        let on = r.is_active();
        n2.set_sensitive(on);
        theme_ui::update_quiet(move |s| s.folder_sizes = on);
        crate::foldersize::settings_changed();
        crate::window::Window::reload_all();
    });
    network.connect_active_notify(|r| {
        let on = r.is_active();
        theme_ui::update_quiet(move |s| s.network_folder_sizes = on);
        crate::foldersize::settings_changed();
        crate::window::Window::reload_all();
    });
    sizes.add(&measure);
    sizes.add(&network);
    let converting = adw::PreferencesGroup::builder().title(t("Performance")).build();
    page.add(&converting);
    let hw = adw::SwitchRow::builder()
        .title(t("Hardware Acceleration"))
        .subtitle(t("Use the graphics card to convert videos, play video previews and draw 3D previews, where it can. Converted videos come out somewhat larger at the same quality"))
        .active(s.hardware_acceleration)
        .build();
    hw.connect_active_notify(|r| {
        let on = r.is_active();
        theme_ui::update_quiet(move |s| s.hardware_acceleration = on);
        crate::hwaccel::apply(on);
    });
    converting.add(&hw);
    // (what Flamingo Files opens for other apps: was on the Updates page,
    // taken out, 2026-12-14)
    page.add(&crate::defaults_ui::default_fm_group());
    page
}

/// Open Preferences on a given page ("general", "appearance", "keyboard"…).
pub fn show_page(parent: Option<&gtk::Window>, page_name: Option<&str>) {
    let dialog = adw::PreferencesDialog::builder().title("Preferences").search_enabled(false).content_width(820).content_height(720).build();
    dialog.add(&general_page());
    let page = crate::appearance_ui::page(&dialog);
    dialog.add(&page);

    dialog.add(&keyboard_page());
    if let Some(n) = page_name {
        dialog.set_visible_page_name(n);
    }
    dialog.present(parent);
    // (Appearance: start at the top, on the current theme)
    if page_name == Some("appearance") {
        crate::appearance_ui::focus_current(&page);
    }
}

/// The key combination as GTK writes it, so equal keys compare equal.
fn normal(accel: &str) -> Option<String> {
    gtk::accelerator_parse(accel).map(|(k, m)| gtk::accelerator_name(k.to_lower(), m).to_string())
}

fn all_actions() -> impl Iterator<Item = &'static (&'static str, &'static [&'static str], &'static str, &'static str)> {
    crate::SHORTCUTS.iter().chain(crate::VIEW_SHORTCUTS)
}

/// Which other action already uses `accel`?
fn conflict(accel: &str, except: &str) -> Option<(&'static str, &'static str)> {
    all_actions()
        .filter(|(a, ..)| *a != except)
        .find(|(a, ..)| crate::accels_for(a).iter().filter_map(|k| normal(k)).any(|k| k == accel))
        .map(|(a, _, _, label)| (*a, *label))
}

fn set_keys(action: &str, keys: Vec<String>) {
    let action = action.to_string();
    theme_ui::update_quiet(move |s| {
        s.shortcuts.insert(action, keys);
    });
    if let Some(app) = gio::Application::default().and_downcast::<gtk::Application>() {
        crate::apply_shortcuts(&app);
    }
}

/// Keyboard: every shortcut, editable. Click a row and press new keys.
fn keyboard_page() -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder().title(t("Keyboard")).name("keyboard").icon_name("tuck-compact-symbolic").build();
    let reset_all = adw::PreferencesGroup::builder()
        .description(t("Click a shortcut, then press the new keys. Backspace removes a shortcut; Escape cancels."))
        .build();
    let reset_btn = gtk::Button::builder().label(t("Reset All")).valign(gtk::Align::Center).css_classes(["flat"]).build();
    reset_all.set_header_suffix(Some(&reset_btn));
    page.add(&reset_all);
    let mut groups: Vec<(&str, adw::PreferencesGroup)> = Vec::new();
    let mut refreshers: Vec<std::rc::Rc<dyn Fn()>> = Vec::new();
    for (action, _, section, label) in all_actions() {
        let group = match groups.iter().find(|(s, _)| s == section) {
            Some((_, g)) => g.clone(),
            None => {
                let g = adw::PreferencesGroup::builder().title(t(section)).build();
                page.add(&g);
                groups.push((section, g.clone()));
                g
            }
        };
        let row = adw::ActionRow::builder().title(t(label)).activatable(true).build();
        let keys = gtk::ShortcutLabel::builder().disabled_text(t("None")).valign(gtk::Align::Center).build();
        let reset = gtk::Button::builder().icon_name("tuck-back-symbolic").tooltip_text(t("Reset to default")).css_classes(["flat", "circular"]).valign(gtk::Align::Center).build();
        reset.update_property(&[gtk::accessible::Property::Label(&tr!("Reset {} shortcut", label))]);
        row.add_suffix(&keys);
        row.add_suffix(&reset);
        let refresh: std::rc::Rc<dyn Fn()> = {
            let (keys, reset, action) = (keys.clone(), reset.clone(), *action);
            std::rc::Rc::new(move || {
                keys.set_accelerator(&crate::accels_for(action).join(" "));
                reset.set_visible(theme_ui::settings().shortcuts.contains_key(action));
            })
        };
        refresh();
        refreshers.push(refresh.clone());
        let (a, r) = (*action, refresh.clone());
        reset.connect_clicked(move |_| {
            theme_ui::update_quiet(|s| {
                s.shortcuts.remove(a);
            });
            if let Some(app) = gio::Application::default().and_downcast::<gtk::Application>() {
                crate::apply_shortcuts(&app);
            }
            r();
        });
        let (a, l) = (*action, *label);
        row.connect_activated(move |row| capture(row, a, l));
        group.add(&row);
    }
    // A reassignment changes another row too, so every change refreshes all.
    let shared: Refreshers = std::rc::Rc::new(std::cell::RefCell::new(refreshers));
    REFRESH.with(|r| *r.borrow_mut() = Some(shared.clone()));
    reset_btn.connect_clicked(move |_| {
        theme_ui::update_quiet(|s| s.shortcuts.clear());
        if let Some(app) = gio::Application::default().and_downcast::<gtk::Application>() {
            crate::apply_shortcuts(&app);
        }
        for f in shared.borrow().iter() {
            f();
        }
    });
    page
}

type Refreshers = std::rc::Rc<std::cell::RefCell<Vec<std::rc::Rc<dyn Fn()>>>>;

thread_local! {
    static REFRESH: std::cell::RefCell<Option<Refreshers>> = const { std::cell::RefCell::new(None) };
}

fn refresh_all() {
    if let Some(list) = REFRESH.with(|r| r.borrow().clone()) {
        for f in list.borrow().iter() {
            f();
        }
    }
}

/// Wait for a key combination for `action`.
fn capture(row: &adw::ActionRow, action: &'static str, label: &'static str) {
    let shown = gtk::ShortcutLabel::builder().accelerator(crate::accels_for(action).join(" ")).disabled_text(t("None")).halign(gtk::Align::Center).build();
    let warning = gtk::Label::builder().wrap(true).justify(gtk::Justification::Center).css_classes(["warning"]).visible(false).build();
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).build();
    b.append(&shown);
    b.append(&warning);
    let dialog = adw::AlertDialog::builder()
        .heading(tr!("Shortcut for “{}”", label))
        .body(t("Press the new keys. Backspace removes the shortcut."))
        .extra_child(&b)
        .close_response("cancel")
        .build();
    dialog.add_responses(&[("cancel", t("Cancel"))]);
    let pending: std::rc::Rc<std::cell::RefCell<Option<String>>> = std::rc::Rc::default();
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let d2 = dialog.clone();
    keys.connect_key_pressed(move |_, key, _, state| {
        let mods = state & gtk::accelerator_get_default_mod_mask();
        if matches!(key, gdk::Key::Shift_L | gdk::Key::Shift_R | gdk::Key::Control_L | gdk::Key::Control_R | gdk::Key::Alt_L | gdk::Key::Alt_R | gdk::Key::Super_L | gdk::Key::Super_R | gdk::Key::Meta_L | gdk::Key::Meta_R | gdk::Key::ISO_Level3_Shift) {
            return gtk::glib::Propagation::Stop;
        }
        if mods.is_empty() && key == gdk::Key::Escape {
            d2.close();
            return gtk::glib::Propagation::Stop;
        }
        if mods.is_empty() && key == gdk::Key::BackSpace {
            set_keys(action, Vec::new());
            refresh_all();
            d2.close();
            return gtk::glib::Propagation::Stop;
        }
        let accel = gtk::accelerator_name(key.to_lower(), mods).to_string();
        shown.set_accelerator(&accel);
        if let Some((_, other_label)) = conflict(&accel, action)
            && pending.borrow().as_deref() != Some(accel.as_str())
        {
            warning.set_label(&tr!("Already used by “{}”. Press it again to move it here.", t(other_label)));
            warning.set_visible(true);
            *pending.borrow_mut() = Some(accel);
            return gtk::glib::Propagation::Stop;
        }
        if let Some((other, _)) = conflict(&accel, action) {
            let left: Vec<String> = crate::accels_for(other).into_iter().filter(|k| normal(k).as_deref() != Some(accel.as_str())).collect();
            set_keys(other, left);
        }
        set_keys(action, vec![accel]);
        refresh_all();
        d2.close();
        gtk::glib::Propagation::Stop
    });
    dialog.add_controller(keys);
    dialog.present(Some(row));
}
