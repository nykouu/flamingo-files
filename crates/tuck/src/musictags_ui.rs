// SPDX-License-Identifier: GPL-3.0-or-later
//! The information panel's music tags: every field the file's tags hold
//! (and the common ones it lacks, to fill in), each changed by clicking it;
//! for several music files at once, what they share, and a change goes to
//! all of them (tuck_core::musictags).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use tuck_core::i18n::t;
use tuck_core::musictags::{self, Key};
use tuck_core::tr;

/// Several files are read at most this many at once (a folder of an album or two)
const MOST: usize = 2000;

/// A field's value across the files shown: the same in all (Some, "" when
/// none have it), or not (None)
type Shared = Option<String>;

/// Fill `b` with the tags of `paths` (one file or many), read away from the
/// window; empty `paths`, or files that are not all music, hide it
pub fn show(b: &gtk::Box, task: &RefCell<Option<glib::JoinHandle<()>>>, paths: Vec<PathBuf>) {
    if let Some(t) = task.borrow_mut().take() {
        t.abort();
    }
    let key = paths.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("\n");
    if paths.is_empty() || b.widget_name() != key {
        while let Some(c) = b.first_child() {
            b.remove(&c);
        }
        b.set_visible(false);
    }
    if paths.is_empty() || paths.len() > MOST {
        return;
    }
    b.set_widget_name(&key);
    let b = b.clone();
    let t = glib::MainContext::default().spawn_local(async move {
        let files = paths.clone();
        let Ok(Some(fields)) = gtk::gio::spawn_blocking(move || read_all(&files)).await else { return };
        fill(&b, Rc::new(paths), fields);
    });
    *task.borrow_mut() = Some(t);
}

/// What the files share, field by field: COMMON's fields first, then the
/// others any of them has. None when one of them can't be read or changed.
fn read_all(paths: &[PathBuf]) -> Option<Vec<(Key, Shared)>> {
    let mut each = Vec::with_capacity(paths.len());
    for p in paths {
        if !musictags::editable(p) {
            return None;
        }
        each.push(musictags::read(p)?);
    }
    let mut keys: Vec<Key> = musictags::COMMON.to_vec();
    for tags in &each {
        for (k, _) in tags {
            if !keys.contains(k) {
                keys.push(*k);
            }
        }
    }
    Some(
        keys.into_iter()
            .map(|k| {
                let mut values = each.iter().map(|tags| tags.iter().find(|(x, _)| *x == k).map_or("", |(_, v)| v.as_str()));
                let first = values.next().unwrap_or("").to_string();
                let same = values.all(|v| v == first);
                (k, same.then_some(first))
            })
            .collect(),
    )
}

fn fill(b: &gtk::Box, paths: Rc<Vec<PathBuf>>, fields: Vec<(Key, Shared)>) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
    let title = if paths.len() == 1 { t("Music Tags").to_string() } else { tr!("Music Tags of {} Files", paths.len()) };
    b.append(&gtk::Label::builder().label(title).xalign(0.0).css_classes(["info-heading"]).margin_top(14).build());
    let grid = gtk::Grid::builder().row_spacing(4).column_spacing(16).css_classes(["info-grid"]).build();
    for (r, (key, value)) in fields.into_iter().enumerate() {
        // (long names, "MusicBrainz Release Group ID", wrap instead of
        // pushing every value aside)
        let k = gtk::Label::builder()
            .label(musictags::label(key))
            .xalign(0.0)
            .yalign(0.5)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .max_width_chars(11)
            .css_classes(["info-key"])
            .build();
        grid.attach(&k, 0, r as i32, 1, 1);
        grid.attach(&field(b, &paths, key, value), 1, r as i32, 1, 1);
    }
    b.append(&grid);
    b.set_visible(true);
}

/// A field's value: shown as text, an entry when clicked (Enter or leaving
/// it saves, Escape keeps it as it was)
fn field(section: &gtk::Box, paths: &Rc<Vec<PathBuf>>, key: Key, value: Shared) -> gtk::Widget {
    let shown = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .hexpand(true)
        .lines(6)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["info-value", "tag-field"])
        .build();
    // (lyrics and other text of several lines are shown, not changed here:
    // an entry holds one line)
    let fixed = matches!(key, Key::Lyrics | Key::UnsyncLyrics) || value.as_deref().is_some_and(|v| v.contains('\n'));
    if fixed {
        shown.remove_css_class("tag-field");
        shown.set_selectable(true);
    } else {
        shown.set_tooltip_text(Some(t("Click to change")));
    }
    let set_shown = {
        let shown = shown.clone();
        move |v: &Shared| {
            match v.as_deref() {
                Some("") => {
                    shown.set_label(t("Add…"));
                    shown.add_css_class("dim-label");
                }
                Some(v) => {
                    shown.set_label(v);
                    shown.remove_css_class("dim-label");
                }
                None => {
                    shown.set_label(t("Mixed values"));
                    shown.add_css_class("dim-label");
                }
            }
        }
    };
    set_shown(&value);
    let entry = gtk::Entry::builder().hexpand(true).css_classes(["tag-entry"]).build();
    if value.is_none() {
        entry.set_placeholder_text(Some(t("Mixed values")));
    }
    let stack = gtk::Stack::builder().hhomogeneous(false).vhomogeneous(false).interpolate_size(true).build();
    stack.add_named(&shown, Some("shown"));
    stack.add_named(&entry, Some("edit"));
    stack.update_property(&[gtk::accessible::Property::Label(&musictags::label(key))]);
    let current = Rc::new(RefCell::new(value));
    let editing = Rc::new(std::cell::Cell::new(false));

    let start = {
        let (stack, entry, current, editing) = (stack.clone(), entry.clone(), current.clone(), editing.clone());
        move || {
            editing.set(true);
            entry.set_text(current.borrow().as_deref().unwrap_or(""));
            stack.set_visible_child_name("edit");
            entry.grab_focus();
        }
    };
    if !fixed {
        let click = gtk::GestureClick::new();
        click.connect_released(move |_, _, _, _| start());
        shown.add_controller(click);
        shown.set_cursor_from_name(Some("text"));
    }

    // done: saved (true) or left as it was
    let finish: Rc<dyn Fn(bool)> = {
        let (stack, entry, current, editing) = (stack.clone(), entry.clone(), current.clone(), editing.clone());
        let section = section.downgrade();
        let paths = paths.clone();
        Rc::new(move |save: bool| {
            if !editing.replace(false) {
                return;
            }
            stack.set_visible_child_name("shown");
            let new = entry.text().trim().to_string();
            let unchanged = current.borrow().as_deref() == Some(new.as_str()) || (current.borrow().is_none() && new.is_empty());
            if !save || unchanged {
                return;
            }
            *current.borrow_mut() = Some(new.clone());
            set_shown(&Some(new.clone()));
            let files = paths.as_ref().clone();
            let section = section.clone();
            let paths = paths.clone();
            glib::MainContext::default().spawn_local(async move {
                let failed = gtk::gio::spawn_blocking(move || musictags::write(&files, key, &new)).await.unwrap_or_default();
                let Some(b) = section.upgrade() else { return };
                if let Some((p, why)) = failed.first() {
                    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let text = if failed.len() == 1 { tr!("Couldn't save the tags of “{}”: {}", name, why) } else { tr!("Couldn't save the tags of {} files: {}", failed.len(), why) };
                    if let Some(w) = b.root().and_downcast::<gtk::Window>().and_then(|w| crate::window::Window::find(&w)) {
                        w.toast(&text);
                    }
                    // (what the files hold now)
                    let files = paths.as_ref().clone();
                    if let Ok(Some(fields)) = gtk::gio::spawn_blocking(move || read_all(&files)).await {
                        fill(&b, paths, fields);
                    }
                }
            });
        })
    };
    {
        let finish = finish.clone();
        entry.connect_activate(move |_| finish(true));
    }
    let keys = gtk::EventControllerKey::new();
    {
        let finish = finish.clone();
        keys.connect_key_pressed(move |_, k, _, _| {
            if k == gtk::gdk::Key::Escape {
                finish(false);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    entry.add_controller(keys);
    let focus = gtk::EventControllerFocus::new();
    focus.connect_leave(move |_| finish(true));
    entry.add_controller(focus);
    stack.upcast()
}
