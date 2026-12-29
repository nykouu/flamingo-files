// SPDX-License-Identifier: GPL-3.0-or-later
//! org.freedesktop.FileManager1: "Show in folder" in other apps opens
//! Flamingo Files while it is the default file manager (tuck_core's
//! `filemanager` has the service file that starts it: `--service`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use tuck_core::filemanager::{self, BUS_NAME};
use tuck_core::settings::FolderViews;

const PATH: &str = "/org/freedesktop/FileManager1";
pub(crate) const XML: &str = r#"<node><interface name="org.freedesktop.FileManager1">
  <method name="ShowFolders"><arg type="as" name="URIs" direction="in"/><arg type="s" name="StartupId" direction="in"/></method>
  <method name="ShowItems"><arg type="as" name="URIs" direction="in"/><arg type="s" name="StartupId" direction="in"/></method>
  <method name="ShowItemProperties"><arg type="as" name="URIs" direction="in"/><arg type="s" name="StartupId" direction="in"/></method>
</interface></node>"#;

/// How long to stay around with no window, started by the bus.
const IDLE_SECS: u32 = 60;

thread_local! {
    static OWNED: RefCell<Option<gio::OwnerId>> = const { RefCell::new(None) };
    static STARTED_FOR: Cell<bool> = const { Cell::new(false) };
}

/// `--service`: the bus started this process. The next activation opens no
/// window, and waits a while for what is asked.
pub fn started_by_bus() {
    STARTED_FOR.set(true);
}

pub fn wait_if_started(app: &adw::Application) -> bool {
    if !STARTED_FOR.take() {
        return false;
    }
    let hold = app.hold();
    glib::timeout_add_seconds_local_once(IDLE_SECS, move || drop(hold));
    true
}

/// Answers for the name, or no longer, as Flamingo Files is the default file
/// manager or not. At start, and when that changes in Preferences.
pub fn sync(app: &adw::Application, views: &Rc<RefCell<FolderViews>>) {
    // (a scripted test run says nothing on the user's bus)
    if std::env::var_os("TUCK_ACTIONS").is_some() || std::env::var_os("TUCK_SCREENSHOT").is_some() {
        return;
    }
    let on = crate::defaults_ui::is_default_fm();
    let exe = std::env::var_os("APPIMAGE").map(Into::into).or_else(|| std::env::current_exe().ok());
    // (a Flatpak's program is not the host's to start)
    if let Some(exe) = exe.filter(|_| !std::path::Path::new("/.flatpak-info").exists())
        && let Ok(true) = filemanager::set_service(&tuck_core::paths::data_home(), &exe, on)
    {
        reload_bus();
    }
    let owned = OWNED.with(|o| o.borrow().is_some());
    if on && !owned {
        let (app, views) = (app.clone(), views.clone());
        // (Dolphin's daemon may have the name: ours then waits for it)
        let id = gio::bus_own_name(gio::BusType::Session, BUS_NAME, gio::BusNameOwnerFlags::ALLOW_REPLACEMENT, move |conn, _| register(&conn, &app, &views), |_, _| {}, |_, _| {});
        OWNED.with(|o| *o.borrow_mut() = Some(id));
    } else if !on && let Some(id) = OWNED.with(|o| o.borrow_mut().take()) {
        gio::bus_unown_name(id);
    }
}

/// The bus reads its service files again
fn reload_bus() {
    glib::MainContext::default().spawn_local(async {
        if let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await {
            let _ = bus
                .call_future(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", "org.freedesktop.DBus", "ReloadConfig", None, None, gio::DBusCallFlags::NONE, 5_000)
                .await;
        }
    });
}

fn register(conn: &gio::DBusConnection, app: &adw::Application, views: &Rc<RefCell<FolderViews>>) {
    let info = gio::DBusNodeInfo::for_xml(XML).expect("interface XML").lookup_interface(BUS_NAME).expect("interface");
    let (app, views) = (app.clone(), views.clone());
    // (registered already when the name comes a second time)
    let _ = conn
        .register_object(PATH, &info)
        .method_call(move |_, _, _, _, method, params, invocation| {
            let uris: Vec<String> = params.child_value(0).get().unwrap_or_default();
            let token = params.child_value(1).str().unwrap_or_default().to_string();
            let files: Vec<gio::File> = uris.iter().map(|u| gio::File::for_uri(u)).collect();
            show(&app, &views, method, files, &token);
            invocation.return_value(None);
        })
        .build();
}

fn show(app: &adw::Application, views: &Rc<RefCell<FolderViews>>, method: &str, files: Vec<gio::File>, token: &str) {
    let open = |tabs: Vec<(gio::File, Vec<std::ffi::OsString>)>| {
        if tabs.is_empty() {
            return None;
        }
        let w = crate::window::Window::new(app, views.clone());
        for (i, (folder, names)) in tabs.into_iter().enumerate() {
            w.open_tab_selecting(folder, names, i == 0);
        }
        let win = w.gtk_window();
        // (the click's token: the window comes to the front)
        if !token.is_empty() {
            win.set_startup_id(token);
        }
        w.present();
        Some(w)
    };
    if method == "ShowFolders" {
        open(files.into_iter().map(|f| (f, Vec::new())).collect());
        return;
    }
    let items: Vec<_> = files.iter().filter_map(|f| Some((f.parent()?, f.basename()?.into_os_string()))).collect();
    let folders: Vec<(String, std::ffi::OsString)> = items.iter().map(|(d, n)| (d.uri().to_string(), n.clone())).collect();
    let tabs = filemanager::by_folder(folders).into_iter().map(|(u, names)| (gio::File::for_uri(&u), names)).collect();
    if let Some(w) = open(tabs)
        && method == "ShowItemProperties"
    {
        // (once the folder is read and the items are selected in it)
        glib::timeout_add_local_once(std::time::Duration::from_millis(700), move || {
            gio::prelude::ActionGroupExt::activate_action(&w.gtk_window(), "properties", None);
        });
    }
}
