// SPDX-License-Identifier: GPL-3.0-or-later
//! The xdg-desktop-portal AppChooser backend (part of `tuck --portal`): the
//! "Open With" dialog other apps get when they ask which app should open a
//! file (GTK's FileLauncher with always-ask, Firefox's, a Flatpak's), and
//! Flamingo Files' own Open With, which asks the same way. A replica of
//! xdg-desktop-portal-gnome's (`src/appchooserdialog.ui`,
//! `appchooserrow.ui`, `appchooserdialog.c`, GNOME 49): "Open With", Cancel
//! and Open in the header bar, "Choose an app to open the file “…”", the
//! first three apps (the last one chosen among them) and a row that shows
//! the rest; with none, a page sending to the app store (Flamingo Store,
//! where GNOME's sends to Software).

use tuck_core::i18n::t;
use tuck_core::tr;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

pub const XML: &str = r#"<node><interface name="org.freedesktop.impl.portal.AppChooser">
  <method name="ChooseApplication"><arg type="o" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="as" direction="in"/><arg type="a{sv}" direction="in"/><arg type="u" direction="out"/><arg type="a{sv}" direction="out"/></method>
  <method name="UpdateChoices"><arg type="o" direction="in"/><arg type="as" direction="in"/></method>
</interface></node>t("#;

/// As GNOME's INITIAL_LIST_SIZE
const FIRST: usize = 3;

/// The longest name the heading shows: its end, which says the most (the
/// extension), after ")…" (appchooserdialog.c shorten_location)
fn shorten(location: &str) -> String {
    let n = location.chars().count();
    if n <= 40 {
        return location.to_string();
    }
    format!("…{}", location.chars().skip(n - 39).collect::<String>())
}

/// An installed app by its desktop file's name (gio's DesktopAppInfo is in
/// gio-unix, which this crate does not use: found among all of them)
fn by_desktop_id(file: &str) -> Option<gio::AppInfo> {
    gio::AppInfo::all().into_iter().find(|a| a.id().as_deref() == Some(file))
}

fn app_info(id: &str) -> Option<gio::AppInfo> {
    by_desktop_id(&format!("{id}.desktop"))
}

/// One app's row: its icon (32 px), its name, and a check when it is the
/// one picked (appchooserrow.ui)
fn row(id: &str) -> Option<(gtk::ListBoxRow, gtk::Image)> {
    let info = app_info(id)?;
    let icon = gtk::Image::builder().pixel_size(32).margin_start(10).margin_end(10).margin_top(10).margin_bottom(10).build();
    match info.icon() {
        Some(i) => icon.set_from_gicon(&i),
        None => icon.set_icon_name(Some("application-x-executable")),
    }
    let name = gtk::Label::builder()
        .label(info.display_name())
        .xalign(0.0)
        .width_chars(30)
        .max_width_chars(30)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    let check = gtk::Image::builder()
        .icon_name("object-select-symbolic")
        .opacity(0.0)
        .margin_start(10)
        .margin_end(10)
        .margin_top(10)
        .margin_bottom(10)
        .build();
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    b.append(&icon);
    b.append(&name);
    b.append(&check);
    let r = gtk::ListBoxRow::builder().child(&b).build();
    r.set_widget_name(id);
    r.update_property(&[gtk::accessible::Property::Label(&info.display_name())]);
    Some((r, check))
}

/// A dialog being shown: its list and what it was asked to offer
struct Shown {
    window: adw::Window,
    list: gtk::ListBox,
    more: gtk::ListBoxRow,
    choices: RefCell<Vec<String>>,
    checks: RefCell<Vec<(gtk::ListBoxRow, gtk::Image)>>,
}

impl Shown {
    fn add(&self, id: &str) {
        if let Some((r, check)) = row(id) {
            let at = self.more.index();
            self.list.insert(&r, if self.more.is_visible() && at >= 0 { at } else { -1 });
            self.checks.borrow_mut().push((r, check));
        }
    }

    /// The rest, once asked for (the window can grow then, as GNOME's)
    fn show_more(&self) {
        if !self.more.is_visible() {
            return;
        }
        self.window.set_resizable(true);
        self.more.set_visible(false);
        let rest: Vec<String> = self.choices.borrow().iter().skip(FIRST).cloned().collect();
        for id in rest {
            self.add(&id);
        }
    }
}

thread_local! {
    static SHOWN: RefCell<Vec<(String, Rc<Shown>)>> = const { RefCell::new(Vec::new()) };
}

/// Opens the dialog for one ChooseApplication call; `done` gets the chosen
/// app's id (its desktop file's name without ".desktop"), or None
pub fn choose(
    app: &adw::Application,
    handle: &str,
    requester: &str,
    mut choices: Vec<String>,
    options: &glib::VariantDict,
    done: impl Fn(Option<String>) + 'static,
) -> adw::Window {
    let last: Option<String> = options.lookup::<String>("last_choice").ok().flatten().filter(|s| !s.is_empty());
    let modal = options.lookup::<bool>("modal").ok().flatten().unwrap_or(true);
    let content_type: Option<String> = options.lookup::<String>("content_type").ok().flatten();
    let location: Option<String> = options
        .lookup::<String>("filename")
        .ok()
        .flatten()
        .or_else(|| options.lookup::<String>("uri").ok().flatten())
        .map(|l| {
            // (a file's name, not a whole address)
            let f = gio::File::for_commandline_arg(&l);
            f.basename().map(|b| b.to_string_lossy().into_owned()).unwrap_or(l)
        });
    choices.retain(|c| app_info(c).is_some());
    // (the last one chosen among the first three, as ensure_default_in_initial_list)
    if let Some(l) = &last
        && let Some(i) = choices.iter().position(|c| c == l)
        && i >= FIRST
    {
        choices.swap(0, i);
    }

    let window = adw::Window::builder().title(t("Open With")).resizable(false).modal(modal).application(app).build();
    let cancel = gtk::Button::builder().label("_Cancel").use_underline(true).build();
    let open = gtk::Button::builder().label("_Open").use_underline(true).sensitive(false).css_classes(["suggested-action"]).build();
    let header = adw::HeaderBar::builder().show_start_title_buttons(false).show_end_title_buttons(false).build();
    header.pack_start(&cancel);
    header.pack_end(&open);

    let list = gtk::ListBox::builder().css_classes(["boxed-list"]).activate_on_single_click(false).build();
    let group = adw::PreferencesGroup::new();
    group.add(&list);
    // "Set as default": the app picked opens this kind of file from now on
    // (not in GNOME's dialog: the owner's, 2026-12-18); only with a type
    let kind = content_type.as_deref().filter(|c| !c.is_empty()).map(|c| gio::content_type_get_description(c).to_string());
    let default_check = gtk::CheckButton::builder()
        .label(match &kind {
            Some(k) => tr!("_Set as default for “{}”", k),
            None => t("_Set as default").to_string(),
        })
        .use_underline(true)
        .visible(kind.is_some())
        .build();
    let check_group = adw::PreferencesGroup::new();
    check_group.add(&default_check);
    check_group.set_visible(kind.is_some());
    let short = location.as_deref().map(shorten);
    let page = adw::PreferencesPage::builder()
        .description(match &short {
            Some(s) => tr!("Choose an app to open the file “{}”", s),
            None => t("Choose an app").to_string(),
        })
        .description_centered(true)
        .build();
    page.add(&group);
    page.add(&check_group);

    // with none: GNOME's sends to Software; Flamingo Store here
    let find = gtk::Button::builder()
        .child(&adw::ButtonContent::builder().icon_name("system-software-install-symbolic").label(t("_Find More in Store")).use_underline(true).build())
        .halign(gtk::Align::Center)
        .css_classes(["suggested-action", "pill"])
        .build();
    let empty = adw::StatusPage::builder()
        .icon_name("system-software-install-symbolic")
        .title(t("No Apps Available"))
        .description(match &short {
            Some(s) => tr!("No apps installed that can open “{}”. You can find more apps in Store", s),
            None => t("No suitable app installed. You can find more apps in Store.").to_string(),
        })
        .child(&find)
        .build();
    let stack = gtk::Stack::new();
    stack.add_named(&page, Some("list"));
    stack.add_named(&empty, Some("empty"));

    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&stack));
    window.set_content(Some(&view));

    // the row that shows the rest
    let more_img = gtk::Image::builder().icon_name("view-more-symbolic").pixel_size(16).margin_top(12).margin_bottom(12).build();
    let more = gtk::ListBoxRow::builder().child(&more_img).selectable(false).build();
    more.update_property(&[gtk::accessible::Property::Label(t("Show More Apps"))]);

    let shown = Rc::new(Shown {
        window: window.clone(),
        list: list.clone(),
        more: more.clone(),
        choices: RefCell::new(choices.clone()),
        checks: RefCell::new(Vec::new()),
    });
    for id in choices.iter().take(FIRST) {
        shown.add(id);
    }
    if choices.len() > FIRST {
        list.append(&more);
    } else {
        more.set_visible(false);
    }
    if choices.is_empty() {
        stack.set_visible_child_name("empty");
        window.set_default_widget(Some(&find));
    } else {
        stack.set_visible_child_name("list");
        window.set_default_widget(Some(&open));
        if let Some(l) = &last
            && let Some((r, _)) = shown.checks.borrow().iter().find(|(r, _)| r.widget_name() == l.as_str())
        {
            list.select_row(Some(r));
        }
    }

    // one answer only, however the dialog goes
    let done = Rc::new(done);
    let answered = Rc::new(Cell::new(false));
    let finish = {
        let (window, answered, done, handle) = (window.clone(), answered.clone(), done.clone(), handle.to_string());
        move |id: Option<String>| {
            if answered.replace(true) {
                return;
            }
            SHOWN.with(|s| s.borrow_mut().retain(|(h, _)| *h != handle));
            done(id);
            window.close();
        }
    };
    let picked = {
        let (list, check, ct, requester) = (list.clone(), default_check.clone(), content_type.clone(), requester.to_string());
        move || {
            let id = list.selected_row().map(|r| r.widget_name().to_string())?;
            if check.is_active()
                && let Some(ct) = ct.as_deref().filter(|c| !c.is_empty())
                && let Some(info) = app_info(&id)
            {
                if let Err(e) = info.set_as_default_for_type(ct) {
                    eprintln!("open with: couldn't make {id} the default for {ct}: {e}");
                }
                remember(&requester, ct, &id);
            }
            Some(id)
        }
    };

    {
        let (open, shown) = (open.clone(), shown.clone());
        list.connect_row_selected(move |_, r| {
            open.set_sensitive(r.is_some());
            for (row, check) in shown.checks.borrow().iter() {
                check.set_opacity(if Some(row) == r { 1.0 } else { 0.0 });
            }
        });
    }
    {
        let (shown, finish, picked) = (shown.clone(), finish.clone(), picked.clone());
        list.connect_row_activated(move |_, r| {
            if r == &shown.more {
                shown.show_more();
                return;
            }
            finish(picked());
        });
    }
    {
        // (a single click on the row that shows the rest is enough)
        let shown = shown.clone();
        let click = gtk::GestureClick::new();
        click.connect_pressed(move |_, n, _, y| {
            if n == 1 && shown.list.row_at_y(y as i32).as_ref() == Some(&shown.more) {
                shown.show_more();
            }
        });
        list.add_controller(click);
    }
    {
        let finish = finish.clone();
        cancel.connect_clicked(move |_| finish(None));
    }
    {
        let (finish, picked) = (finish.clone(), picked.clone());
        open.connect_clicked(move |_| finish(picked()));
    }
    {
        let finish = finish.clone();
        window.connect_close_request(move |_| {
            finish(None);
            glib::Propagation::Proceed
        });
    }
    {
        let finish = finish.clone();
        let ct = content_type.clone();
        find.connect_clicked(move |_| {
            find_in_store(ct.as_deref());
            finish(None);
        });
    }
    let esc = gtk::ShortcutController::new();
    esc.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string(t("Escape")),
        Some(gtk::CallbackAction::new(move |w, _| {
            if let Some(w) = w.downcast_ref::<gtk::Window>() {
                w.close();
            }
            glib::Propagation::Stop
        })),
    ));
    window.add_controller(esc);

    SHOWN.with(|s| s.borrow_mut().push((handle.to_string(), shown)));
    window.present();
    window
}

/// "Set as default" for the portal too: for a file (not a web address) the
/// portal does not use the type's default app, it asks again until the same
/// app was picked three times by the app asking (open-uri.c: the permission
/// store's desktop-used-apps table, per type and app: [choice, count,
/// threshold]). Written before the answer, so the portal, finding the same
/// choice, keeps the count at the threshold and stops asking.
fn remember(requester: &str, content_type: &str, choice: &str) {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return };
    let perms = vec![choice.to_string(), "3".to_string(), "3".to_string()];
    let args = ("desktop-used-apps", true, content_type, requester, perms).to_variant();
    if let Err(e) = bus.call_sync(
        Some("org.freedesktop.impl.portal.PermissionStore"),
        "/org/freedesktop/impl/portal/PermissionStore",
        "org.freedesktop.impl.portal.PermissionStore",
        "SetPermission",
        Some(&args),
        None,
        gio::DBusCallFlags::NONE,
        3000,
        gio::Cancellable::NONE,
    ) {
        eprintln!("open with: couldn't tell the portal about the default: {e}");
    }
}

/// UpdateChoices: apps installed meanwhile, added to the list
pub fn update(handle: &str, choices: Vec<String>) -> bool {
    let Some(shown) = SHOWN.with(|s| s.borrow().iter().find(|(h, _)| h == handle).map(|(_, x)| x.clone())) else {
        return false;
    };
    for id in choices {
        if shown.choices.borrow().contains(&id) || app_info(&id).is_none() {
            continue;
        }
        shown.choices.borrow_mut().push(id.clone());
        if !shown.more.is_visible() {
            shown.add(&id);
        }
    }
    true
}

/// The app store, searching for apps for that kind of file where it can
fn find_in_store(content_type: Option<&str>) {
    for id in ["org.flamingo.Store.desktop", "io.github.kolunmi.Bazaar.desktop", "org.gnome.Software.desktop", "org.kde.discover.desktop"] {
        if let Some(info) = by_desktop_id(id) {
            let ok = match (id, content_type) {
                ("org.gnome.Software.desktop", Some(ct)) => {
                    gio::AppInfo::create_from_commandline(format!("gnome-software --search={}", ct), None, gio::AppInfoCreateFlags::NONE)
                        .and_then(|a| a.launch(&[], gio::AppLaunchContext::NONE))
                        .is_ok()
                }
                _ => info.launch(&[], gio::AppLaunchContext::NONE).is_ok(),
            };
            if ok {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn short_names_keep_their_end() {
        assert_eq!(super::shorten("photo.png"), "photo.png");
        let long = "a".repeat(60) + ".tar.gz";
        let s = super::shorten(&long);
        assert!(s.starts_with('…') && s.ends_with(".tar.gz") && s.chars().count() == 40);
    }
}
