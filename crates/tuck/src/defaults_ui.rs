// SPDX-License-Identifier: GPL-3.0-or-later
//! What Flamingo Files opens for other apps: folders (the default file
//! manager), downloaded AppImages (to install them) and Open and Save
//! dialogs (the file picker portal). Its rows are in Preferences › General.
//! (Preferences › Updates, checking GitHub for a newer Flamingo Files, was
//! taken out: Flamingo's own updater keeps it up to date, 2026-12-14.)

use tuck_core::i18n::t;
use tuck_core::tr;
use adw::prelude::*;
use gtk::glib;

/// The kinds of file an AppImage is (shared-mime-info's, and older names)
pub const APPIMAGE_TYPES: &[&str] = &["application/vnd.appimage", "application/x-iso9660-appimage", "application/x-appimage"];

/// Opens downloaded AppImages (a browser's "Open", a double-click in
/// another app) with Flamingo Files, to install them: set once, when
/// nothing else opens them and Flamingo Files is installed. A choice
/// already made is left alone.
pub fn claim_appimages() {
    if std::env::var_os("TUCK_ACTIONS").is_some() {
        return;
    }
    let Some(app) = gtk::gio::AppInfo::all().into_iter().find(|a| a.id().is_some_and(|id| id == DESKTOP_ID)) else { return };
    for t in APPIMAGE_TYPES {
        if gtk::gio::AppInfo::default_for_type(t, false).is_none() {
            let _ = app.set_as_default_for_type(t);
        }
    }
}

const DESKTOP_ID: &str = "io.github.nykouu.FlamingoFiles.desktop";

/// ZIP files, by the names shared-mime-info and older programs give them
pub const ZIP_TYPES: &[&str] = &["application/zip", "application/x-zip-compressed", "application/x-zip"];

/// Opens ZIP files with Flamingo Files (as folders, or extracted): set once,
/// when nothing else opens them; "Make Default" sets it in any case.
pub fn claim_zips() {
    if std::env::var_os("TUCK_ACTIONS").is_some() {
        return;
    }
    let Some(app) = gtk::gio::AppInfo::all().into_iter().find(|a| a.id().is_some_and(|id| id == DESKTOP_ID)) else { return };
    for t in ZIP_TYPES {
        if gtk::gio::AppInfo::default_for_type(t, false).is_none() {
            let _ = app.set_as_default_for_type(t);
        }
    }
}

/// Starts QEMU disk images (.qcow2) in QEMU, as they open here: set once,
/// when nothing else opens them, QEMU is installed and Flamingo Files is.
/// A choice already made (GNOME Boxes, virt-manager) is left alone.
pub fn claim_qemu_disks() {
    if std::env::var_os("TUCK_ACTIONS").is_some() || tuck_core::qemu::find_program().is_none() {
        return;
    }
    let Some(app) = gtk::gio::AppInfo::all().into_iter().find(|a| a.id().is_some_and(|id| id == DESKTOP_ID)) else { return };
    if gtk::gio::AppInfo::default_for_type(tuck_core::qemu::MIME, false).is_none() {
        let _ = app.set_as_default_for_type(tuck_core::qemu::MIME);
    }
}

/// Is Flamingo Files the app that opens folders?
pub fn is_default_fm() -> bool {
    gtk::gio::AppInfo::default_for_type("inode/directory", false).and_then(|a| a.id()).is_some_and(|id| id == DESKTOP_ID)
}

/// "Default File Manager": make Flamingo Files open folders everywhere (the same as
/// `xdg-mime default io.github.nykouu.FlamingoFiles.desktop inode/directory`).
pub fn default_fm_group() -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title(t("Default File Manager")).build();
    let row = adw::ActionRow::builder().title(t("Open Folders and ZIP Files With Flamingo Files")).build();
    let button = gtk::Button::builder().label(t("Make Default")).valign(gtk::Align::Center).build();
    row.add_suffix(&button);
    group.add(&row);
    let installed = gtk::gio::AppInfo::all().into_iter().find(|a| a.id().is_some_and(|id| id == DESKTOP_ID));
    let sync = {
        let (row, button) = (row.clone(), button.clone());
        let installed = installed.is_some();
        move || {
            if !installed {
                row.set_subtitle(t("Install Flamingo Files first (a package, or ./install.sh) so other apps can find it"));
                button.set_sensitive(false);
            } else if is_default_fm() {
                row.set_subtitle(t("Flamingo Files opens folders from other apps, the desktop and downloads"));
                button.set_label(t("Default"));
                button.set_sensitive(false);
            } else {
                let current = gtk::gio::AppInfo::default_for_type("inode/directory", false).map(|a| a.display_name().to_string());
                row.set_subtitle(&match current {
                    Some(name) => tr!("Folders currently open in {}", glib::markup_escape_text(&name)),
                    None => t("No app is set to open folders").to_string(),
                });
                button.set_label(t("Make Default"));
                button.set_sensitive(true);
            }
        }
    };
    sync();
    button.connect_clicked(move |b| {
        let Some(app) = &installed else { return };
        let mut err = None;
        for t in ["inode/directory", "application/x-gnome-saved-search"].iter().chain(APPIMAGE_TYPES).chain(ZIP_TYPES) {
            if let Err(e) = app.set_as_default_for_type(t) {
                err.get_or_insert(e);
            }
        }
        if let Some(e) = err
            && let Some(d) = b.ancestor(adw::PreferencesDialog::static_type()).and_downcast::<adw::PreferencesDialog>()
        {
            d.add_toast(adw::Toast::new(&tr!("Couldn't change the default: {}", e.message())));
        }
        // (and "Show in folder" in other apps)
        if let Some(w) = crate::window::Window::any()
            && let Some(app) = w.gtk_window().application().and_downcast::<adw::Application>()
        {
            crate::filemanager1::sync(&app, &w.folder_views());
        }
        sync();
    });
    group.add(&picker_row());
    group
}

/// "Pick Files With Flamingo Files": other apps' Open and Save dialogs become Flamingo Files
/// windows (the portal backend, see `crate::portal`).
fn picker_row() -> adw::SwitchRow {
    use tuck_core::portal;
    let row = adw::SwitchRow::builder().title(t("Pick Files With Flamingo Files")).subtitle_lines(0).build();
    if !portal::installed() {
        row.set_subtitle(t("Open, Save and Open With dialogs in other apps can be Flamingo Files windows. Needs Flamingo Files installed from a package (.deb, .rpm, Arch), not the AppImage."));
        row.set_sensitive(false);
        return row;
    }
    row.set_subtitle(t("Open, Save and Open With dialogs in other apps become Flamingo Files windows. Apps already open pick it up once restarted."));
    row.set_active(portal::is_enabled());
    row.connect_active_notify(|r| {
        let on = r.is_active();
        if on == portal::is_enabled() {
            return;
        }
        match portal::set_enabled(on) {
            // The portal reads its config at start: restart it (the desktop
            // starts it again on the next request).
            Ok(_) => {
                let _ = gtk::gio::Subprocess::newv(&["systemctl".as_ref(), "--user".as_ref(), "try-restart".as_ref(), "xdg-desktop-portal.service".as_ref()], gtk::gio::SubprocessFlags::NONE);
            }
            Err(e) => {
                if let Some(d) = r.ancestor(adw::PreferencesDialog::static_type()).and_downcast::<adw::PreferencesDialog>() {
                    d.add_toast(adw::Toast::new(&tr!("Couldn't change the file picker: {}", e)));
                }
                r.set_active(!on);
            }
        }
    });
    row
}
