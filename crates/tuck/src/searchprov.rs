// SPDX-License-Identifier: GPL-3.0-or-later
//! `flamingo-files --search-provider`: files in the desktop's search (GNOME
//! Shell's org.gnome.Shell.SearchProvider2, which Flamingo's overview and
//! Start menu search ask too). Started by D-Bus when a search asks; answers
//! from the names index the app keeps (names.idx, in its cache) and leaves
//! after a while without questions. No window: a result opens in its app,
//! a folder in Flamingo Files; "more results" opens Flamingo Files' search.

use tuck_core::i18n::t;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use tuck_core::search::index::Index;
use tuck_core::search::Query;

pub const BUS_NAME: &str = "io.github.nykouu.FlamingoFiles.SearchProvider";
const PATH: &str = "/io/github/nykouu/FlamingoFiles/SearchProvider";
pub(crate) const XML: &str = r#"<node><interface name="org.gnome.Shell.SearchProvider2">
  <method name="GetInitialResultSet"><arg type="as" direction="in"/><arg type="as" direction="out"/></method>
  <method name="GetSubsearchResultSet"><arg type="as" direction="in"/><arg type="as" direction="in"/><arg type="as" direction="out"/></method>
  <method name="GetResultMetas"><arg type="as" direction="in"/><arg type="aa{sv}" direction="out"/></method>
  <method name="ActivateResult"><arg type="s" direction="in"/><arg type="as" direction="in"/><arg type="u" direction="in"/></method>
  <method name="LaunchSearch"><arg type="as" direction="in"/><arg type="u" direction="in"/></method>
</interface></node>"#;
/// The results asked for at once (the shell shows a few; more on "more")
const LIMIT: usize = 20;
/// Leave after this long without a question
const IDLE: Duration = Duration::from_secs(60);

/// The names index, read again when the app has saved a newer one
#[derive(Default)]
struct Names {
    idx: Option<Arc<Index>>,
    stamp: Option<SystemTime>,
}

impl Names {
    fn get(&mut self) -> Option<Arc<Index>> {
        let file = tuck_core::paths::cache_dir().join("names.idx");
        let stamp = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
        if self.idx.is_none() || stamp != self.stamp {
            self.idx = Index::load(&file).ok().map(Arc::new);
            self.stamp = stamp;
        }
        self.idx.clone()
    }
}

/// The ids (paths) of what matches `terms`, best first
fn find(names: &mut Names, terms: &[String]) -> Vec<String> {
    let text = terms.join(" ");
    // (two letters or more, as the shell's own providers)
    if text.trim().chars().count() < 2 {
        return Vec::new();
    }
    let Some(idx) = names.get() else { return Vec::new() };
    let q = Query::parse(&text, &tuck_core::paths::home());
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    idx.search(&q, LIMIT, now).hits.iter().map(|h| idx.path(h.id).to_string_lossy().into_owned()).collect()
}

/// A result's name, where it is, and its icon (by its kind)
fn meta(id: &str) -> glib::Variant {
    let path = Path::new(id);
    let d = glib::VariantDict::new(None);
    d.insert("id", id);
    d.insert("name", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| id.to_string()).as_str());
    let home = tuck_core::paths::home();
    if let Some(parent) = path.parent() {
        d.insert("description", tuck_core::paths::display(parent, &home).as_str());
    }
    let icon = if path.is_dir() {
        gio::ThemedIcon::new("folder").upcast::<gio::Icon>()
    } else {
        let (ct, _) = gio::content_type_guess(Some(path), None);
        gio::content_type_get_icon(&ct)
    };
    if let Some(s) = icon.to_string() {
        d.insert("gicon", s.as_str());
    }
    d.end()
}

/// A new Flamingo Files started for a search: its first window searches
/// for this (main.rs)
pub const SEARCH_VAR: &str = "FLAMINGO_FILES_SEARCH";

/// Flamingo Files searching for `text`: the running one's app.search, or a
/// new one told by `SEARCH_VAR`
fn launch_search(text: &str) {
    if let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        let args = ("search", vec![text.to_variant()], std::collections::HashMap::<String, glib::Variant>::new()).to_variant();
        let done = bus.call_sync(
            Some(crate::APP_ID),
            &format!("/{}", crate::APP_ID.replace('.', "/")),
            "org.gtk.Actions",
            t("Activate"),
            Some(&args),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            3000,
            gio::Cancellable::NONE,
        );
        if done.is_ok() {
            return;
        }
    }
    let me = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("flamingo-files"));
    if let Err(e) = std::process::Command::new(me).env(SEARCH_VAR, text).spawn() {
        eprintln!("flamingo-files --search-provider: {e}");
    }
}

/// Flamingo Files itself, with these arguments (a folder)
fn open_app(args: &[&str]) {
    let me = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("flamingo-files"));
    let mut cmd = std::process::Command::new(me);
    cmd.args(args);
    if let Err(e) = cmd.spawn() {
        eprintln!("flamingo-files --search-provider: {e}");
    }
}

fn activate(id: &str) {
    let path = Path::new(id);
    if path.is_dir() {
        open_app(&[id]);
        return;
    }
    let uri = gio::File::for_path(path).uri();
    if let Err(e) = gio::AppInfo::launch_default_for_uri(&uri, gio::AppLaunchContext::NONE) {
        eprintln!("flamingo-files --search-provider: {id}: {e}");
        // (no app for it: shown in its folder)
        if let Some(parent) = path.parent() {
            open_app(&[&parent.to_string_lossy()]);
        }
    }
}

/// Runs the provider until it has been idle for a while
pub fn run() -> glib::ExitCode {
    let main = glib::MainLoop::new(None, false);
    let names = Rc::new(RefCell::new(Names::default()));
    let last = Rc::new(Cell::new(std::time::Instant::now()));
    let info = gio::DBusNodeInfo::for_xml(XML).expect("interface XML").lookup_interface("org.gnome.Shell.SearchProvider2").expect("interface");
    {
        let (names, last) = (names.clone(), last.clone());
        let main2 = main.clone();
        gio::bus_own_name(
            gio::BusType::Session,
            BUS_NAME,
            gio::BusNameOwnerFlags::NONE,
            move |conn, _| {
                let (names, last) = (names.clone(), last.clone());
                let res = conn
                    .register_object(PATH, &info)
                    .method_call(move |_, _, _, _, method, params, inv| {
                        last.set(std::time::Instant::now());
                        let strings = |i: usize| -> Vec<String> { params.child_value(i).get().unwrap_or_default() };
                        match method {
                            "GetInitialResultSet" => inv.return_value(Some(&(find(&mut names.borrow_mut(), &strings(0)),).to_variant())),
                            "GetSubsearchResultSet" => inv.return_value(Some(&(find(&mut names.borrow_mut(), &strings(1)),).to_variant())),
                            "GetResultMetas" => {
                                let metas: Vec<glib::Variant> = strings(0).iter().map(|id| meta(id)).collect();
                                let arr = glib::Variant::array_from_iter_with_type(glib::VariantTy::VARDICT, metas);
                                inv.return_value(Some(&glib::Variant::tuple_from_iter([arr])));
                            }
                            "ActivateResult" => {
                                activate(params.child_value(0).str().unwrap_or_default());
                                inv.return_value(None);
                            }
                            "LaunchSearch" => {
                                launch_search(&strings(0).join(" "));
                                inv.return_value(None);
                            }
                            _ => inv.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", t("Unknown method")),
                        }
                    })
                    .build();
                if let Err(e) = res {
                    eprintln!("flamingo-files --search-provider: {e}");
                }
            },
            |_, _| {},
            move |_, name| {
                eprintln!("flamingo-files --search-provider: couldn't own {name}");
                main2.quit();
            },
        );
    }
    {
        let main = main.clone();
        glib::timeout_add_seconds_local(10, move || {
            if last.get().elapsed() >= IDLE {
                main.quit();
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }
    main.run();
    glib::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    #[test]
    fn short_queries_find_nothing() {
        let mut n = super::Names::default();
        assert!(super::find(&mut n, &["a".into()]).is_empty());
    }
}
