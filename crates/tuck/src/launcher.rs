// SPDX-License-Identifier: GPL-3.0-or-later
//! The running jobs' progress on the app's launcher icon (a dock's or a
//! taskbar's: Flamingo draws it in place of the running indicator, KDE's task
//! manager over the icon): com.canonical.Unity.LauncherEntry's Update signal,
//! `progress` 0 to 1 and `progress-visible`. Every window's jobs count
//! together: the mean of their fractions, said at most every 150 ms and when
//! it has moved by half a percent; hidden again when the last one ends.

use tuck_core::i18n::t;
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use gtk::gio;
use gtk::glib;
use adw::prelude::*;

const URI: &str = concat!("application://", "io.github.nykouu.FlamingoFiles", ".desktop");
const PATH: &str = "/io/github/nykouu/FlamingoFiles/LauncherEntry";
const EVERY: Duration = Duration::from_millis(150);

#[derive(Default)]
struct State {
    next: u64,
    jobs: HashMap<u64, f64>,
    said: Option<f64>,        // what was said last (None: hidden)
    at: Option<Instant>,
    later: Option<glib::SourceId>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// A job the icon counts from now on, at 0; give its id to [`set`] and [`end`].
pub fn begin() -> u64 {
    let id = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.next += 1;
        let id = s.next;
        s.jobs.insert(id, 0.0);
        id
    });
    say(false);
    id
}

pub fn set(id: u64, fraction: f64) {
    let known = STATE.with(|s| match s.borrow_mut().jobs.get_mut(&id) {
        Some(f) => {
            *f = fraction.clamp(0.0, 1.0);
            true
        }
        None => false,
    });
    if known {
        say(false);
    }
}

pub fn end(id: u64) {
    if STATE.with(|s| s.borrow_mut().jobs.remove(&id).is_some()) {
        say(true);
    }
}

/// Tell the launcher what there is now: at once when `now` (or when it
/// shows or hides), else no sooner than EVERY after the last time.
fn say(now: bool) {
    let (want, said, at) = STATE.with(|s| {
        let s = s.borrow();
        let want = (!s.jobs.is_empty()).then(|| s.jobs.values().sum::<f64>() / s.jobs.len() as f64);
        (want, s.said, s.at)
    });
    let shows = want.is_some() != said.is_some();
    match (want, said) {
        (Some(w), Some(o)) if (w - o).abs() < 0.005 && !now => return,
        (None, None) => return,
        _ => {}
    }
    if !now && !shows && at.is_some_and(|t| t.elapsed() < EVERY) {
        // (said soon: once more when the time is up, with what there is then)
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            if s.later.is_none() {
                let wait = EVERY.saturating_sub(at.map(|t| t.elapsed()).unwrap_or_default());
                s.later = Some(glib::timeout_add_local_once(wait, || {
                    STATE.with(|s| s.borrow_mut().later = None);
                    say(true);
                }));
            }
        });
        return;
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.said = want;
        s.at = Some(Instant::now());
    });
    send(want);
}

fn send(progress: Option<f64>) {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return };
    let props = glib::VariantDict::new(None);
    props.insert_value("progress", &progress.unwrap_or(0.0).to_variant());
    props.insert_value("progress-visible", &progress.is_some().to_variant());
    let args = glib::Variant::tuple_from_iter([URI.to_variant(), props.end()]);
    let _ = bus.emit_signal(None, PATH, "com.canonical.Unity.LauncherEntry", t("Update"), Some(&args));
}
