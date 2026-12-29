// SPDX-License-Identifier: GPL-3.0-or-later
//! `tuck --portal`: the xdg-desktop-portal FileChooser backend, so other
//! apps' Open and Save dialogs are Flamingo Files windows; and its
//! AppChooser, their Open With dialog (crate::appchooser). Started by D-Bus on demand
//! (`org.freedesktop.impl.portal.desktop.flamingofiles.service`); picked as the file
//! chooser in Preferences › General (see `tuck_core::portal`). It quits a
//! few minutes after the last picker closes.
//!
//! The app's file type filters show in the format dropdown, and its choices
//! (check boxes and lists, e.g. "Open read-only", an encoding) in the
//! options menu; both are answered back. shortcut: the picker isn't
//! attached to the app's window (that needs the xdg-foreign handle).

use tuck_core::i18n::t;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib};

use crate::picker::{Answer, Choice, Filter, Mode, Request};
use tuck_core::filefilter::{FileFilter, Rule};

const PATH: &str = "/org/freedesktop/portal/desktop";

const FILE_CHOOSER_XML: &str = r#"<node><interface name="org.freedesktop.impl.portal.FileChooser">
  <method name="OpenFile"><arg type="o" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="a{sv}" direction="in"/><arg type="u" direction="out"/><arg type="a{sv}" direction="out"/></method>
  <method name="SaveFile"><arg type="o" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="a{sv}" direction="in"/><arg type="u" direction="out"/><arg type="a{sv}" direction="out"/></method>
  <method name="SaveFiles"><arg type="o" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="a{sv}" direction="in"/><arg type="u" direction="out"/><arg type="a{sv}" direction="out"/></method>
</interface></node>"#;

const REQUEST_XML: &str = r#"<node><interface name="org.freedesktop.impl.portal.Request"><method name="Close"/></interface></node>"#;

/// How long to stay around with no picker open.
const IDLE_SECS: u32 = 180;

thread_local! {
    static HOLD: RefCell<Option<gio::ApplicationHoldGuard>> = const { RefCell::new(None) };
    static OPEN: Cell<u32> = const { Cell::new(0) };
    static INTERFACE: RefCell<Option<gio::Settings>> = const { RefCell::new(None) };
}

/// Keep GTK and libadwaita from asking the portals anything in this
/// process. xdg-desktop-portal starts us and waits, answering nobody, until
/// our name is on the bus; GTK asked it for its version first and waited
/// for that: 25 seconds later both gave up, and the app was told there are
/// no file dialogs. (GTK's word for it, `gtk_disable_portals`, "should only
/// be used in portal implementations"; libadwaita reads the desktop's style
/// from GSettings instead.) Before GTK starts, and before any thread.
pub fn no_portals() {
    let debug = match std::env::var("GDK_DEBUG") {
        Ok(v) if !v.is_empty() => format!("{v},no-portals"),
        _ => "no-portals".to_string(),
    };
    // SAFETY: called first thing in main, with no other thread running.
    unsafe {
        std::env::set_var("GDK_DEBUG", debug);
        std::env::set_var("ADW_DISABLE_PORTAL", "1");
    }
}

/// The desktop's font and text settings, which GTK would have asked the
/// portal for (see `no_portals`). With neither it reads only its
/// settings.ini, and KDE writes a `gtk-xft-dpi` there that is meant for X11:
/// the picker's text was 1.3 times the main window's. These are the keys the
/// portal passes on, turned into GTK's settings as GTK does it
/// (gdk/wayland/gdkdisplay-wayland.c). Call after GTK starts and before
/// `theme_ui::init`, which takes the text size from here.
pub fn follow_desktop() {
    let Some(source) = gio::SettingsSchemaSource::default() else { return };
    let open = |id: &str| source.lookup(id, true).map(|_| gio::Settings::new(id));
    if let Some(ui) = open("org.gnome.desktop.interface") {
        apply_interface(&ui);
        ui.connect_changed(None, |ui, _| {
            apply_interface(ui);
            crate::theme_ui::base_dpi_changed();
        });
        // (kept for as long as the process: the signal goes with it)
        INTERFACE.with(|s| *s.borrow_mut() = Some(ui));
    }
    if let Some(sound) = open("org.gnome.desktop.sound").filter(|s| has_key(s, "input-feedback-sounds")) {
        gtk_settings().set_gtk_enable_input_feedback_sounds(sound.boolean("input-feedback-sounds"));
    }
}

fn gtk_settings() -> gtk::Settings {
    gtk::Settings::default().expect("settings")
}

/// (asking GSettings for a key its schema hasn't got ends the program)
fn has_key(s: &gio::Settings, key: &str) -> bool {
    s.settings_schema().is_some_and(|sc| sc.has_key(key))
}

fn apply_interface(ui: &gio::Settings) {
    let gs = gtk_settings();
    let word = |key: &str| has_key(ui, key).then(|| ui.string(key).to_string());
    if has_key(ui, "text-scaling-factor") {
        gs.set_gtk_xft_dpi(dpi_for(ui.double("text-scaling-factor")));
    }
    if let Some(font) = word("font-name").filter(|f| !f.is_empty()) {
        gs.set_gtk_font_name(Some(&font));
    }
    if has_key(ui, "gtk-enable-primary-paste") {
        gs.set_gtk_enable_primary_paste(ui.boolean("gtk-enable-primary-paste"));
    }
    if let Some(aa) = word("font-antialiasing") {
        gs.set_gtk_xft_antialias((aa != "none") as i32);
        let order = word("font-rgba-order").unwrap_or_else(|| "rgb".into());
        gs.set_gtk_xft_rgba(Some(if aa == "rgba" { &order } else { "none" }));
    }
    if let Some(hint) = word("font-hinting") {
        gs.set_gtk_xft_hinting((hint != "none") as i32);
        gs.set_gtk_xft_hintstyle(Some(&format!("hint{hint}")));
    }
}

/// GTK's text size (1024ths of a dot per inch) for the desktop's text scale.
fn dpi_for(scale: f64) -> i32 {
    (96.0 * 1024.0 * scale.clamp(0.5, 3.0)).round() as i32
}

/// Claim the bus name and serve requests.
pub fn start(app: &adw::Application, folder_views: Rc<RefCell<tuck_core::settings::FolderViews>>) {
    HOLD.with(|h| *h.borrow_mut() = Some(app.hold()));
    let app2 = app.clone();
    gio::bus_own_name(
        gio::BusType::Session,
        tuck_core::portal::BUS_NAME,
        gio::BusNameOwnerFlags::NONE,
        move |conn, _| register(&conn, &app2, folder_views.clone()),
        |_, _| {},
        {
            let app = app.clone();
            move |_, name| {
                eprintln!("flamingo-files --portal: couldn't own {name} (another one is running?)");
                app.quit();
            }
        },
    );
    idle_later();
}

fn register(conn: &gio::DBusConnection, app: &adw::Application, fv: Rc<RefCell<tuck_core::settings::FolderViews>>) {
    let info = gio::DBusNodeInfo::for_xml(FILE_CHOOSER_XML).expect("interface XML").lookup_interface("org.freedesktop.impl.portal.FileChooser").expect("interface");
    let app2 = app.clone();
    let app = app.clone();
    let res = conn
        .register_object(PATH, &info)
        .method_call(move |conn, _sender, _path, _iface, method, params, invocation| {
            let handle = params.child_value(0).str().unwrap_or_default().to_string();
            let title = params.child_value(3).str().unwrap_or_default().to_string();
            let options = glib::VariantDict::new(Some(&params.child_value(4)));
            let Some(req) = request(method, title, &options) else {
                invocation.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", t("Unknown method"));
                return;
            };
            serve(&conn, &app, fv.clone(), &handle, req, invocation);
        })
        .build();
    if let Err(e) = res {
        eprintln!("flamingo-files --portal: {e}");
    }

    let info = gio::DBusNodeInfo::for_xml(crate::appchooser::XML).expect("interface XML").lookup_interface("org.freedesktop.impl.portal.AppChooser").expect("interface");
    let app = app2;
    let res = conn
        .register_object(PATH, &info)
        .method_call(move |conn, _sender, _path, _iface, method, params, invocation| match method {
            "ChooseApplication" => {
                let handle = params.child_value(0).str().unwrap_or_default().to_string();
                let requester = params.child_value(1).str().unwrap_or_default().to_string();
                let choices: Vec<String> = params.child_value(3).get().unwrap_or_default();
                let options = glib::VariantDict::new(Some(&params.child_value(4)));
                choose_app(&conn, &app, &handle, &requester, choices, &options, invocation);
            }
            "UpdateChoices" => {
                let handle = params.child_value(0).str().unwrap_or_default().to_string();
                let choices: Vec<String> = params.child_value(1).get().unwrap_or_default();
                if crate::appchooser::update(&handle, choices) {
                    invocation.return_value(None);
                } else {
                    invocation.return_dbus_error("org.freedesktop.portal.Error.NotFound", t("Request not found"));
                }
            }
            _ => invocation.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", t("Unknown method")),
        })
        .build();
    if let Err(e) = res {
        eprintln!("flamingo-files --portal: {e}");
    }
}

/// One ChooseApplication call: the Open With dialog, answered 0 and the
/// chosen app's id, or 1 when it is cancelled; the app can withdraw it
#[allow(clippy::too_many_arguments)]
fn choose_app(conn: &gio::DBusConnection, app: &adw::Application, handle: &str, requester: &str, choices: Vec<String>, options: &glib::VariantDict, invocation: gio::DBusMethodInvocation) {
    OPEN.with(|n| n.set(n.get() + 1));
    let inv = Rc::new(RefCell::new(Some(invocation)));
    let request_id: Rc<Cell<Option<gio::RegistrationId>>> = Rc::default();
    let (conn2, rid) = (conn.clone(), request_id.clone());
    let window = crate::appchooser::choose(app, handle, requester, choices, options, move |chosen: Option<String>| {
        if let Some(i) = inv.borrow_mut().take() {
            let results = glib::VariantDict::new(None);
            let code: u32 = match chosen {
                Some(id) => {
                    results.insert_value("choice", &id.to_variant());
                    0
                }
                None => 1,
            };
            i.return_value(Some(&glib::Variant::tuple_from_iter([code.to_variant(), results.end()])));
        }
        if let Some(id) = rid.take() {
            let _ = conn2.unregister_object(id);
        }
        OPEN.with(|n| n.set(n.get().saturating_sub(1)));
        idle_later();
    });
    let info = gio::DBusNodeInfo::for_xml(REQUEST_XML).expect("request XML").lookup_interface("org.freedesktop.impl.portal.Request").expect("interface");
    let weak = window.downgrade();
    if let Ok(id) = conn
        .register_object(handle, &info)
        .method_call(move |_, _, _, _, _, _, invocation| {
            if let Some(w) = weak.upgrade() {
                w.close();
            }
            invocation.return_value(None);
        })
        .build()
    {
        request_id.set(Some(id));
    }
}

/// The options of one call, as a picker request.
fn request(method: &str, title: String, o: &glib::VariantDict) -> Option<Request> {
    let flag = |k: &str| o.lookup::<bool>(k).ok().flatten().unwrap_or(false);
    let text = |k: &str| o.lookup::<String>(k).ok().flatten();
    let mode = match method {
        "OpenFile" => Mode::Open { multiple: flag("multiple"), directory: flag("directory") },
        "SaveFile" => {
            // `current_file` (an existing file to save over) names it too.
            let name = text("current_name").or_else(|| path_opt(o, "current_file").and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))).unwrap_or_default();
            Mode::Save { name }
        }
        "SaveFiles" => {
            let names = o
                .lookup_value("files", Some(glib::VariantTy::BYTE_STRING_ARRAY))
                .map(|v| v.iter().map(|b| bytes_path(&b)).filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect())
                .unwrap_or_default();
            Mode::SaveFiles { names }
        }
        _ => return None,
    };
    let folder = path_opt(o, "current_folder").or_else(|| path_opt(o, "current_file").and_then(|p| p.parent().map(PathBuf::from)));
    let (filters, current_filter) = filters(o);
    Some(Request { mode, title, accept_label: text("accept_label"), folder, filters, current_filter, choices: choices(o) })
}

/// `filters` (`a(sa(us))`: a name, then rules: 0 = glob, 1 = MIME type) and
/// `current_filter`, which may be one of them or a filter of its own.
fn filters(o: &glib::VariantDict) -> (Vec<Filter>, Option<usize>) {
    let one = |v: glib::Variant| -> Option<Filter> {
        let name = v.try_child_value(0)?.str()?.to_string();
        let rules = v
            .try_child_value(1)?
            .iter()
            .filter_map(|r| {
                let pat = r.try_child_value(1)?.str()?.to_string();
                match r.try_child_value(0)?.get::<u32>()? {
                    0 => Some(Rule::Glob(pat)),
                    1 => Some(Rule::Mime(pat)),
                    _ => None,
                }
            })
            .collect();
        Some(Filter { filter: FileFilter { name, rules }, variant: v })
    };
    fn ty(t: &str) -> &glib::VariantTy {
        glib::VariantTy::new(t).expect("variant type")
    }
    let mut list: Vec<Filter> = o.lookup_value("filters", Some(ty("a(sa(us))"))).map(|v| v.iter().filter_map(one).collect()).unwrap_or_default();
    let current = o.lookup_value("current_filter", Some(ty("(sa(us))"))).and_then(one).map(|c| {
        list.iter().position(|f| f.variant == c.variant).unwrap_or_else(|| {
            list.push(c);
            list.len() - 1
        })
    });
    (list, current)
}

/// `choices` (`a(ssa(ss)s)`: id, label, options (id, label), the default).
/// No options means a check box ("true"/"false").
fn choices(o: &glib::VariantDict) -> Vec<Choice> {
    let Some(v) = o.lookup_value("choices", Some(glib::VariantTy::new("a(ssa(ss)s)").expect("variant type"))) else {
        return Vec::new();
    };
    v.iter()
        .filter_map(|c| {
            let s = |i: usize| c.try_child_value(i).and_then(|x| x.str().map(str::to_string));
            let options = c.try_child_value(2)?.iter().filter_map(|p| Some((p.try_child_value(0)?.str()?.to_string(), p.try_child_value(1)?.str()?.to_string()))).collect();
            Some(Choice { id: s(0)?, label: s(1)?, options, default: s(3).unwrap_or_default() })
        })
        .collect()
}

/// A file path sent as bytes (`ay`, NUL-terminated).
fn bytes_path(v: &glib::Variant) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    let b = v.fixed_array::<u8>().unwrap_or_default();
    let b = b.strip_suffix(&[0]).unwrap_or(b);
    PathBuf::from(std::ffi::OsStr::from_bytes(b))
}

fn path_opt(o: &glib::VariantDict, key: &str) -> Option<PathBuf> {
    o.lookup_value(key, Some(glib::VariantTy::BYTE_STRING)).map(|v| bytes_path(&v)).filter(|p| !p.as_os_str().is_empty())
}

fn serve(conn: &gio::DBusConnection, app: &adw::Application, fv: Rc<RefCell<tuck_core::settings::FolderViews>>, handle: &str, req: Request, invocation: gio::DBusMethodInvocation) {
    OPEN.with(|n| n.set(n.get() + 1));
    let invocation = Rc::new(RefCell::new(Some(invocation)));
    let request_id: Rc<Cell<Option<gio::RegistrationId>>> = Rc::default();
    let (conn2, rid) = (conn.clone(), request_id.clone());
    let inv = invocation.clone();
    let window = crate::picker::open(app, fv, req, move |answer: Option<Answer>| {
        // Reply once: 0 = picked, 1 = cancelled.
        if let Some(i) = inv.borrow_mut().take() {
            let results = glib::VariantDict::new(None);
            let code: u32 = match answer {
                Some(a) => {
                    results.insert_value("uris", &a.uris.to_variant());
                    if let Some(f) = a.filter {
                        results.insert_value("current_filter", &f);
                    }
                    if !a.choices.is_empty() {
                        results.insert_value("choices", &a.choices.to_variant());
                    }
                    0
                }
                None => 1,
            };
            i.return_value(Some(&glib::Variant::tuple_from_iter([code.to_variant(), results.end()])));
        }
        if let Some(id) = rid.take() {
            let _ = conn2.unregister_object(id);
        }
        OPEN.with(|n| n.set(n.get().saturating_sub(1)));
        idle_later();
    });
    // The app can withdraw its request: close the picker (it then answers).
    let info = gio::DBusNodeInfo::for_xml(REQUEST_XML).expect("request XML").lookup_interface("org.freedesktop.impl.portal.Request").expect("interface");
    let weak = window.gtk_window().downgrade();
    if let Ok(id) = conn
        .register_object(handle, &info)
        .method_call(move |_, _, _, _, _, _, invocation| {
            if let Some(w) = weak.upgrade() {
                w.close();
            }
            invocation.return_value(None);
        })
        .build()
    {
        request_id.set(Some(id));
    }
    if OPEN.with(|n| n.get()) == 1 {
        crate::debug::run_script(app);
    }
}

/// Quit after a while with nothing open (D-Bus starts us again on demand).
fn idle_later() {
    glib::timeout_add_seconds_local_once(IDLE_SECS, || {
        if OPEN.with(|n| n.get()) == 0 {
            HOLD.with(|h| h.borrow_mut().take());
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn text_scale_to_gtk() {
        assert_eq!(super::dpi_for(1.0), 98304);
        assert_eq!(super::dpi_for(1.25), 122880);
        assert_eq!(super::dpi_for(0.0), 49152);
    }
}

#[cfg(test)]
mod interface_tests {
    /// Every D-Bus interface this program serves reads as XML (a stray
    /// `t(` in one, from the translation sweep, kept the file chooser from
    /// starting at all)
    #[test]
    fn interfaces_parse() {
        for (xml, name) in [
            (super::FILE_CHOOSER_XML, "org.freedesktop.impl.portal.FileChooser"),
            (super::REQUEST_XML, "org.freedesktop.impl.portal.Request"),
            (crate::appchooser::XML, "org.freedesktop.impl.portal.AppChooser"),
            (crate::searchprov::XML, "org.gnome.Shell.SearchProvider2"),
            (crate::filemanager1::XML, "org.freedesktop.FileManager1"),
        ] {
            let info = gtk::gio::DBusNodeInfo::for_xml(xml).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(info.lookup_interface(name).is_some(), "{name}");
        }
    }
}
