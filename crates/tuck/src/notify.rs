// SPDX-License-Identifier: GPL-3.0-or-later
//! Desktop notifications for work that ends while the window isn't the one in
//! use (as GNOME Files tells of a long operation): sent straight to
//! org.freedesktop.Notifications with Flamingo Files' own name, icon and
//! desktop entry, so no portal or desktop has to guess whose it is. Its
//! default action (a click on it) runs `then`.

use tuck_core::i18n::t;
use std::cell::RefCell;
use std::collections::HashMap;

use adw::prelude::*;
use gtk::{gio, glib};

const NAME: &str = "Flamingo Files";

thread_local! {
    static ACTIONS: RefCell<HashMap<u32, Box<dyn FnOnce()>>> = RefCell::new(HashMap::new());
    static HEARD: RefCell<bool> = const { RefCell::new(false) };
}

fn listen(bus: &gio::DBusConnection) {
    if HEARD.with(|h| h.replace(true)) {
        return;
    }
    let invoked = |_: &gio::DBusConnection, _: &str, _: &str, _: &str, _: &str, args: &glib::Variant| {
        if let Some((id, action)) = args.get::<(u32, String)>()
            && action == "default"
            && let Some(f) = ACTIONS.with(|a| a.borrow_mut().remove(&id))
        {
            f();
        }
    };
    let closed = |_: &gio::DBusConnection, _: &str, _: &str, _: &str, _: &str, args: &glib::Variant| {
        if let Some((id, _)) = args.get::<(u32, u32)>() {
            ACTIONS.with(|a| a.borrow_mut().remove(&id));
        }
    };
    #[allow(deprecated)]
    {
        bus.signal_subscribe(
            None,
            Some("org.freedesktop.Notifications"),
            Some("ActionInvoked"),
            Some("/org/freedesktop/Notifications"),
            None,
            gio::DBusSignalFlags::NONE,
            invoked,
        );
        bus.signal_subscribe(
            None,
            Some("org.freedesktop.Notifications"),
            Some("NotificationClosed"),
            Some("/org/freedesktop/Notifications"),
            None,
            gio::DBusSignalFlags::NONE,
            closed,
        );
    }
}

/// Tell of `title` (and `body`) unless `window` is the active one.
pub fn finished(window: &impl IsA<gtk::Window>, title: &str, body: &str, then: impl FnOnce() + 'static) {
    if window.is_active() {
        return;
    }
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return };
    listen(&bus);
    let hints = glib::VariantDict::new(None);
    hints.insert_value("desktop-entry", &crate::APP_ID.to_variant());
    hints.insert_value("category", &"transfer.complete".to_variant());
    let actions: Vec<String> = vec!["default".into(), t("Open").into()];
    let args = glib::Variant::tuple_from_iter([
        NAME.to_variant(),
        0u32.to_variant(),
        crate::APP_ID.to_variant(),
        title.to_variant(),
        body.to_variant(),
        actions.to_variant(),
        hints.end(),
        (-1i32).to_variant(),
    ]);
    bus.call(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
        t("Notify"),
        Some(&args),
        Some(glib::VariantTy::new("(u)").unwrap()),
        gio::DBusCallFlags::NONE,
        5000,
        gio::Cancellable::NONE,
        move |r| {
            if let Ok(v) = r
                && let Some((id,)) = v.get::<(u32,)>()
            {
                ACTIONS.with(|a| a.borrow_mut().insert(id, Box::new(then)));
            }
        },
    );
}
