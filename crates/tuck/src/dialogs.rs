// SPDX-License-Identifier: GPL-3.0-or-later
//! Dialogs for file operations: conflicts, rename, batch rename, new folder,
//! confirm delete, and error reports. All text is plain language.

use tuck_core::i18n::t;
use tuck_core::tr;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use tuck_core::names::{self, BatchRule};
use tuck_core::ops::{ConflictInfo, OpError, Resolution};
use tuck_core::format;

fn describe_item(path: &Path) -> String {
    match std::fs::symlink_metadata(path) {
        Ok(m) => {
            let when = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| format::date_relative(d.as_secs() as i64, chrono::Local::now()))
                .unwrap_or_default();
            if m.is_dir() {
                tr!("Folder · modified {}", when)
            } else {
                tr!("{} · modified {}", format::size(m.len()), when)
            }
        }
        Err(_) => t("Unavailable").into(),
    }
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Ask what to do when `info.dest` already exists.
pub async fn ask_conflict(parent: &gtk::Widget, info: &ConflictInfo) -> (Resolution, bool) {
    let both_dirs = info.source_is_dir && info.dest_is_dir;
    let name = name_of(&info.dest);
    let folder = info.dest.parent().map(name_of).unwrap_or_default();
    let heading = if both_dirs { tr!("Merge Folder “{}”?", name) } else { tr!("Replace “{}”?", name) };
    let body = if both_dirs {
        tr!("A folder with this name already exists in “{}”. Merging puts the contents of both into one folder; you'll be asked about any files with the same name.", folder)
    } else {
        tr!("An item with this name already exists in “{}”.", folder)
    };
    let dialog = adw::AlertDialog::new(Some(&heading), Some(&body));

    let grid = gtk::Grid::builder().row_spacing(6).column_spacing(12).build();
    for (row, (label, path)) in [(t("Existing"), &info.dest), (t("Incoming"), &info.source)].into_iter().enumerate() {
        let k = gtk::Label::builder().label(label).xalign(0.0).css_classes(["dim-label"]).build();
        let v = gtk::Label::builder().label(describe_item(path)).xalign(0.0).wrap(true).build();
        grid.attach(&k, 0, row as i32, 1, 1);
        grid.attach(&v, 1, row as i32, 1, 1);
    }
    let all = gtk::CheckButton::with_mnemonic(t("_Apply to all remaining conflicts"));
    let extra = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).build();
    extra.append(&grid);
    extra.append(&all);
    dialog.set_extra_child(Some(&extra));

    dialog.add_responses(&[("cancel", "_Cancel"), ("skip", "_Skip"), ("keep", t("_Keep Both"))]);
    if both_dirs {
        dialog.add_response("replace", "_Merge");
        dialog.set_response_appearance("replace", adw::ResponseAppearance::Suggested);
    } else {
        dialog.add_response("replace", "_Replace");
        dialog.set_response_appearance("replace", adw::ResponseAppearance::Destructive);
    }
    dialog.set_default_response(Some("keep"));
    dialog.set_close_response("cancel");
    let resp = dialog.choose_future(Some(parent)).await;
    let r = match resp.as_str() {
        "skip" => Resolution::Skip,
        "keep" => Resolution::KeepBoth,
        "replace" if both_dirs => Resolution::Merge,
        "replace" => Resolution::Replace,
        _ => Resolution::Cancel,
    };
    (r, all.is_active())
}

/// Show errors from an operation. `title` like "Some Items Couldn't Be Copied".
pub fn show_errors(parent: &gtk::Widget, title: &str, errors: &[OpError]) {
    if errors.is_empty() {
        return;
    }
    let body = if errors.len() == 1 {
        format!("{}\n\n{}", errors[0].message, errors[0].hint)
    } else {
        let mut s = String::new();
        for e in errors.iter().take(6) {
            s.push_str(&tr!("• {}\n", e.message));
        }
        if errors.len() > 6 {
            s.push_str(&tr!("…and {} more.\n", errors.len() - 6));
        }
        s.push('\n');
        s.push_str(&errors[0].hint);
        s
    };
    let d = adw::AlertDialog::new(Some(title), Some(&body));
    d.add_response("ok", "_OK");
    d.present(Some(parent));
}

pub async fn confirm_delete(parent: &gtk::Widget, names: &[String]) -> bool {
    let heading = match names {
        [one] => tr!("Permanently Delete “{}”?", one),
        many => tr!("Permanently Delete {} Items?", many.len()),
    };
    let d = adw::AlertDialog::new(
        Some(&heading),
        Some(t("This can't be undone. The items won't go to the Trash.")),
    );
    d.add_responses(&[("cancel", "_Cancel"), ("delete", t("_Delete Permanently"))]);
    d.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    d.choose_future(Some(parent)).await == "delete"
}

pub async fn confirm(parent: &gtk::Widget, heading: &str, body: &str, action: &str) -> bool {
    let d = adw::AlertDialog::new(Some(heading), Some(body));
    d.add_responses(&[("cancel", "_Cancel"), ("ok", action)]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Destructive);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    d.choose_future(Some(parent)).await == "ok"
}

/// Focus `entry` once its dialog is shown, with its first `len` characters
/// selected (a name without its extension). Selected before, as it was, the
/// dialog's own focus came after and selected the whole name: the text box
/// selects all of itself as it takes the focus. So the part is selected
/// after that, the first time it has the focus.
fn select_when_focused(entry: &gtk::Entry, len: i32) {
    let done = Rc::new(std::cell::Cell::new(false));
    let focus = gtk::EventControllerFocus::new();
    let e = entry.clone();
    focus.connect_enter(move |_| {
        if done.replace(true) {
            return;
        }
        let e = e.clone();
        glib::idle_add_local_once(move || e.select_region(0, len));
    });
    entry.add_controller(focus);
    entry.connect_map(|e| {
        let e = e.clone();
        glib::idle_add_local_once(move || {
            e.grab_focus();
        });
    });
}

/// Ask for a name. `select_stem` selects the part before the extension.
/// `validate` returns an error to show, or None.
pub async fn ask_name(
    parent: &gtk::Widget,
    heading: &str,
    action: &str,
    initial: &str,
    is_dir: bool,
    allow_unchanged: bool,
    validate: impl Fn(&str) -> Option<String> + 'static,
) -> Option<String> {
    let d = adw::AlertDialog::new(Some(heading), None);
    let entry = gtk::Entry::builder().text(initial).activates_default(true).build();
    entry.update_property(&[gtk::accessible::Property::Label(t("Name"))]);
    let note = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["caption"]).build();
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
    b.append(&entry);
    b.append(&note);
    d.set_extra_child(Some(&b));
    d.add_responses(&[("cancel", "_Cancel"), ("ok", action)]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");

    let original = initial.to_string();
    let validate = Rc::new(validate);
    let check = {
        let d = d.clone();
        let note = note.clone();
        let validate = validate.clone();
        let original = original.clone();
        move |text: &str| {
            let err = names::validate(text).err().or_else(|| validate(text));
            match &err {
                Some(e) => {
                    note.set_label(e);
                    note.add_css_class("error");
                }
                None => {
                    note.remove_css_class("error");
                    note.set_label(&names::warnings(&original, text, is_dir).join(" "));
                }
            }
            d.set_response_enabled("ok", err.is_none() && (allow_unchanged || text != original));
        }
    };
    check(initial);
    entry.connect_changed(move |e| check(&e.text()));

    // Select the name without its extension, like Finder and Dolphin.
    let stem_len = if is_dir { initial.chars().count() } else { names::split_ext(initial).0.chars().count() };
    select_when_focused(&entry, stem_len as i32);

    let resp = d.choose_future(Some(parent)).await;
    (resp == "ok").then(|| entry.text().to_string())
}

/// Batch rename: pattern with # counters, or find and replace, with a live
/// preview. Returns the new names, in order.
pub async fn ask_batch_rename(parent: &gtk::Widget, current: Vec<String>) -> Option<Vec<String>> {
    let d = adw::AlertDialog::new(Some(&format!("Rename {} Items", current.len())), None);
    let mode = gtk::DropDown::from_strings(&[t("Rename using a pattern"), t("Find and replace")]);
    mode.update_property(&[gtk::accessible::Property::Label(t("Rename method"))]);
    let a = gtk::Entry::builder().text(t("Item ###")).activates_default(true).build();
    let b = gtk::Entry::builder().placeholder_text(t("Replace with")).activates_default(true).visible(false).build();
    let keep_ext = gtk::CheckButton::with_mnemonic(t("_Keep file extensions"));
    keep_ext.set_active(true);
    let case = gtk::CheckButton::with_mnemonic(t("Match _case"));
    case.set_visible(false);
    let help = gtk::Label::builder()
        .label(t("Each # becomes a digit of the counter: ### gives 001, 002, 003…"))
        .xalign(0.0)
        .wrap(true)
        .css_classes(["caption"])
        .build();
    let preview = gtk::Label::builder().xalign(0.0).wrap(true).selectable(true).css_classes(["caption", "monospace"]).build();
    let col = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
    for w in [mode.upcast_ref::<gtk::Widget>(), a.upcast_ref(), b.upcast_ref(), help.upcast_ref(), keep_ext.upcast_ref(), case.upcast_ref(), preview.upcast_ref()] {
        col.append(w);
    }
    d.set_extra_child(Some(&col));
    d.add_responses(&[("cancel", "_Cancel"), ("ok", "_Rename")]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");

    let result: Rc<RefCell<Option<Vec<String>>>> = Rc::new(RefCell::new(None));
    let update = {
        let (d, mode, a, b, keep_ext, case, help, preview, result, current) =
            (d.clone(), mode.clone(), a.clone(), b.clone(), keep_ext.clone(), case.clone(), help.clone(), preview.clone(), result.clone(), current.clone());
        move || {
            let pattern = mode.selected() == 0;
            b.set_visible(!pattern);
            keep_ext.set_visible(pattern);
            help.set_visible(pattern);
            case.set_visible(!pattern);
            a.set_placeholder_text(Some(if pattern { t("Pattern") } else { t("Find") }));
            let rule = if pattern {
                BatchRule::Pattern { pattern: a.text().to_string(), start: 1, keep_ext: keep_ext.is_active() }
            } else {
                BatchRule::Replace { find: a.text().to_string(), replace: b.text().to_string(), case_sensitive: case.is_active() }
            };
            match names::batch_rename(&current, &rule) {
                Ok(new) => {
                    let lines: Vec<String> = current
                        .iter()
                        .zip(&new)
                        .take(5)
                        .map(|(o, n)| tr!("{}  →  {}", o, n))
                        .collect();
                    let more = if new.len() > 5 { tr!("\n…and {} more", new.len() - 5) } else { String::new() };
                    preview.remove_css_class("error");
                    preview.set_label(&format!("{}{more}", lines.join("\n")));
                    let changed = new != current;
                    d.set_response_enabled("ok", changed);
                    *result.borrow_mut() = Some(new);
                }
                Err(e) => {
                    preview.add_css_class("error");
                    preview.set_label(&e);
                    d.set_response_enabled("ok", false);
                    *result.borrow_mut() = None;
                }
            }
        }
    };
    update();
    let u = Rc::new(update);
    for e in [&a, &b] {
        let u = u.clone();
        e.connect_changed(move |_| u());
    }
    {
        let u = u.clone();
        mode.connect_selected_notify(move |_| u());
    }
    for c in [&keep_ext, &case] {
        let u = u.clone();
        c.connect_toggled(move |_| u());
    }
    let resp = d.choose_future(Some(parent)).await;
    if resp == "ok" { result.borrow_mut().take() } else { None }
}

/// Ask for an archive's password. `wrong` shows that the last one failed.
pub async fn ask_password(parent: &gtk::Widget, archive: &str, wrong: bool) -> Option<String> {
    let body = if wrong {
        tr!("That password didn't work for “{}”. Try again.", archive)
    } else {
        tr!("“{}” is protected. Enter its password to extract it.", archive)
    };
    let d = adw::AlertDialog::new(Some("Password Required"), Some(&body));
    let entry = gtk::PasswordEntry::builder().show_peek_icon(true).activates_default(true).build();
    entry.update_property(&[gtk::accessible::Property::Label(t("Password"))]);
    if wrong {
        entry.add_css_class("error");
    }
    d.set_extra_child(Some(&entry));
    d.add_responses(&[("cancel", "_Cancel"), ("ok", "_Extract")]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    d.set_response_enabled("ok", false);
    let dd = d.clone();
    entry.connect_changed(move |e| dd.set_response_enabled("ok", !e.text().is_empty()));
    let e = entry.clone();
    glib::idle_add_local_once(move || {
        e.grab_focus();
    });
    (d.choose_future(Some(parent)).await == "ok").then(|| entry.text().to_string())
}

pub struct CompressChoice {
    pub name: String,
    pub format: tuck_core::archive::CompressFormat,
    pub password: Option<String>,
    pub level: tuck_core::archive::Level,
    /// The items in a folder named after the archive, inside it
    pub in_folder: bool,
    /// The originals to the Trash once the archive is made
    pub trash_originals: bool,
}

/// Name, format and optional password for a new archive.
pub async fn ask_compress(parent: &gtk::Widget, base: &str, dir: std::path::PathBuf) -> Option<CompressChoice> {
    use tuck_core::archive::CompressFormat;
    let d = adw::AlertDialog::new(Some("Add to Archive"), None);
    let name = gtk::Entry::builder().text(format!("{base}.zip")).activates_default(true).build();
    name.update_property(&[gtk::accessible::Property::Label(t("Archive name"))]);
    let labels: Vec<&str> = CompressFormat::ALL.iter().map(|f| f.label()).collect();
    let fmt = gtk::DropDown::from_strings(&labels);
    fmt.update_property(&[gtk::accessible::Property::Label(t("Format"))]);
    let level_labels: Vec<&str> = tuck_core::archive::Level::ALL.iter().map(|l| l.label()).collect();
    let level = gtk::DropDown::from_strings(&level_labels);
    level.set_selected(tuck_core::archive::Level::ALL.iter().position(|l| *l == tuck_core::archive::Level::default()).unwrap_or(0) as u32);
    level.update_property(&[gtk::accessible::Property::Label(t("Compression"))]);
    let level_row = gtk::Box::builder().spacing(12).build();
    level_row.append(&gtk::Label::builder().label(t("Compression")).xalign(0.0).hexpand(true).build());
    level_row.append(&level);
    let in_folder = gtk::CheckButton::builder().label(t("Put the items in a folder inside the archive")).build();
    let trash = gtk::CheckButton::builder().label(t("Move the originals to the Trash afterwards")).build();
    let pw = gtk::PasswordEntry::builder().show_peek_icon(true).placeholder_text(t("Password (optional)")).build();
    pw.update_property(&[gtk::accessible::Property::Label(t("Password, optional"))]);
    let note = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["caption"]).build();
    let col = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
    for w in [name.upcast_ref::<gtk::Widget>(), fmt.upcast_ref(), level_row.upcast_ref(), pw.upcast_ref(), in_folder.upcast_ref(), trash.upcast_ref(), note.upcast_ref()] {
        col.append(w);
    }
    d.set_extra_child(Some(&col));
    d.add_responses(&[("cancel", "_Cancel"), ("ok", "_Create")]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");

    let validate = {
        let (d, name, note, dir) = (d.clone(), name.clone(), note.clone(), dir.clone());
        move || {
            let n = name.text().to_string();
            let err = names::validate(&n).err();
            let exists = dir.join(&n).exists();
            match (&err, exists) {
                (Some(e), _) => {
                    note.add_css_class("error");
                    note.set_label(e);
                }
                (None, true) => {
                    note.remove_css_class("error");
                    note.set_label(t("An item with this name exists; the new archive will get a number."));
                }
                (None, false) => {
                    note.remove_css_class("error");
                    note.set_label("");
                }
            }
            d.set_response_enabled("ok", err.is_none());
        }
    };
    validate();
    let v = Rc::new(validate);
    {
        let v = v.clone();
        name.connect_changed(move |_| v());
    }
    {
        // Switching format swaps the extension and shows the password field
        // only where encryption is supported.
        let (name, pw) = (name.clone(), pw.clone());
        fmt.connect_selected_notify(move |f| {
            let new = CompressFormat::ALL[f.selected() as usize];
            let text = name.text().to_string();
            let stem = CompressFormat::ALL
                .iter()
                .find_map(|c| text.strip_suffix(c.extension()))
                .unwrap_or(&text)
                .to_string();
            name.set_text(&format!("{stem}{}", new.extension()));
            pw.set_visible(new.supports_password());
        });
    }
    select_when_focused(&name, base.chars().count() as i32);
    if d.choose_future(Some(parent)).await != "ok" {
        return None;
    }
    let format = CompressFormat::ALL[fmt.selected() as usize];
    let password = Some(pw.text().to_string()).filter(|p| !p.is_empty() && format.supports_password());
    let level = tuck_core::archive::Level::ALL[level.selected() as usize];
    Some(CompressChoice { name: name.text().to_string(), format, password, level, in_folder: in_folder.is_active(), trash_originals: trash.is_active() })
}
