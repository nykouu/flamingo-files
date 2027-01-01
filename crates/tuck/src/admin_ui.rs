// SPDX-License-Identifier: GPL-3.0-or-later
//! Folders opened as the administrator: GVfs's `admin://` locations, as
//! Nautilus opens them. GVfs asks for the password (polkit's dialog, the
//! desktop's own) and its helper does the work as root; Flamingo Files
//! itself never runs as root.
//!
//! GVfs gives each program a connection of its own there, so these files
//! have no path in its FUSE folder and the core's operations, which work on
//! paths, can't reach them. The ones here go through GIO instead, whenever
//! an administrator's folder is where items come from or go to. Nothing
//! done there can be undone, and there is no trash: deleting says so first.

use crate::item::FileItem;
use crate::window::Window;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
pub use crate::admin_work::disk_path;
use crate::admin_work::{Work, error, kind, name_of, transfer, unique_in};
use std::path::PathBuf;
use tuck_core::i18n::t;
use tuck_core::ops::{Mode, OpError};
use tuck_core::tr;

const SCHEME: &str = "admin";

pub fn is_admin(f: &gio::File) -> bool {
    f.has_uri_scheme(SCHEME)
}

/// GVfs has its administrator backend here
pub fn available() -> bool {
    thread_local!(static HAS: bool = gio::Vfs::default().supported_uri_schemes().iter().any(|s| s == SCHEME));
    HAS.with(|h| *h)
}

/// `dir` as the administrator; None for what root can't be asked about: a
/// folder on a server (its FUSE path is the user's alone) or not a folder of
/// this computer at all.
pub fn as_admin(dir: &gio::File) -> Option<gio::File> {
    let p = dir.path()?;
    if !available() || tuck_core::remote::is_gvfs(&p) {
        return None;
    }
    let uri = gio::File::for_path(&p).uri();
    Some(gio::File::for_uri(&uri.replacen("file://", "admin://", 1)))
}

fn count(n: usize) -> String {
    if n == 1 { t("1 item").into() } else { tr!("{} items", n) }
}

// --------------------------------------------------------- the window's side

impl Window {
    /// Open as Admin, in a new tab
    pub(crate) fn op_open_admin(&self, dir: gio::File) {
        match as_admin(&dir) {
            Some(f) => {
                self.open_tab(f, true);
            }
            None => self.toast(t("This folder can't be opened as the administrator.")),
        }
    }

    /// The folder new items go into, when it is an administrator's
    pub(crate) fn admin_dir(&self) -> Option<gio::File> {
        self.active_pane().map(|p| p.working_file()).filter(is_admin)
    }

    /// The selection, when it is in an administrator's folder
    pub(crate) fn admin_selection(&self) -> Option<Vec<FileItem>> {
        let sel = self.selection();
        (!sel.is_empty() && sel.iter().any(|i| is_admin(&i.file()))).then_some(sel)
    }

    fn admin_changed(&self, dirs: &[gio::File], select: &[gio::File]) {
        Window::reload_showing(dirs);
        if let Some(p) = self.active_pane() {
            let here = p.location();
            let names = select.iter().filter(|f| f.parent().is_some_and(|d| d.equal(&here))).filter_map(|f| f.basename()).map(Into::into).collect();
            p.select_names(names);
        }
    }

    pub(crate) fn admin_transfer(&self, mode: Mode, sources: Vec<gio::File>, dest: gio::File, on_success: impl FnOnce() + 'static) {
        let verb = if mode == Mode::Copy { t("Copying") } else { t("Moving") };
        let title = tr!("{} {} to “{}”", verb, count(sources.len()), name_of(&dest));
        let mut dirs: Vec<gio::File> = vec![dest.clone()];
        if mode == Mode::Move {
            dirs.extend(sources.iter().filter_map(|s| s.parent()));
        }
        let weak = self.downgrade();
        let to = dest.clone();
        self.jobs().run(
            &self.parent_widget(),
            &title,
            move |obs, cancel| transfer(mode, &sources, &to, obs, cancel),
            move |r| {
                let Some(w) = Window::from_weak(&weak) else { return };
                w.admin_changed(&dirs, &r.made);
                if r.errors.is_empty() && !r.cancelled {
                    on_success();
                }
                let what = if mode == Mode::Copy { t("Copied") } else { t("Moved") };
                if r.cancelled {
                    w.toast(&tr!("{} was cancelled. {} finished; nothing was left half-done.", verb, count(r.made.len())));
                } else if !r.made.is_empty() && r.errors.is_empty() {
                    w.toast(&tr!("{} {} to “{}”", what, count(r.made.len()), name_of(&dest)));
                }
                let title = if mode == Mode::Copy { t("Some Items Couldn't Be Copied") } else { t("Some Items Couldn't Be Moved") };
                crate::dialogs::show_errors(&w.parent_widget(), title, &r.errors);
            },
        );
    }

    /// Delete, and Move to Trash, which an administrator's folder has none of
    pub(crate) fn admin_delete(&self, sel: Vec<FileItem>) {
        let files: Vec<gio::File> = sel.iter().map(|i| i.file()).collect();
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let Some(w) = Window::from_weak(&weak) else { return };
            let names: Vec<String> = sel.iter().map(|i| i.name()).collect();
            if !crate::dialogs::confirm_delete(&w.parent_widget(), &names).await {
                return;
            }
            let dirs: Vec<gio::File> = files.iter().filter_map(|f| f.parent()).collect();
            let weak = w.downgrade();
            w.jobs().run(
                &w.parent_widget(),
                &tr!("Deleting {}", count(files.len())),
                move |obs, cancel| {
                    let mut work = Work::new(obs, cancel);
                    let mut errors = Vec::new();
                    for f in &files {
                        let _ = work.measure(f);
                    }
                    let mut gone = 0;
                    for f in &files {
                        match work.delete(f) {
                            Ok(()) => gone += 1,
                            Err(e) if e.matches(gio::IOErrorEnum::Cancelled) => break,
                            Err(e) => errors.push(error(f, &e)),
                        }
                    }
                    (gone, errors)
                },
                move |(gone, errors): (usize, Vec<OpError>)| {
                    let Some(w) = Window::from_weak(&weak) else { return };
                    w.admin_changed(&dirs, &[]);
                    if gone > 0 && errors.is_empty() {
                        w.toast(&tr!("Deleted {} permanently", count(gone)));
                    }
                    crate::dialogs::show_errors(&w.parent_widget(), t("Some Items Couldn't Be Deleted"), &errors);
                },
            );
        });
    }

    pub(crate) fn admin_rename(&self, sel: Vec<FileItem>) {
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let Some(w) = Window::from_weak(&weak) else { return };
            let files: Vec<gio::File> = sel.iter().map(|i| i.file()).collect();
            let new = if let [one] = files.as_slice() {
                let (cur, dir) = (name_of(one), one.parent());
                let c2 = cur.clone();
                let validate = move |n: &str| {
                    let taken = n != c2 && dir.as_ref().is_some_and(|d| kind(&d.child(n)).is_some());
                    taken.then(|| tr!("An item named “{}” already exists here.", n))
                };
                crate::dialogs::ask_name(&w.parent_widget(), t("Rename"), "_Rename", &cur, sel[0].is_dir(), false, validate).await.map(|n| vec![n])
            } else {
                crate::dialogs::ask_batch_rename(&w.parent_widget(), files.iter().map(name_of).collect()).await
            };
            let Some(new) = new else { return };
            let dirs: Vec<gio::File> = files.iter().filter_map(|f| f.parent()).collect();
            let (made, errors) = gio::spawn_blocking(move || {
                let (mut made, mut errors) = (Vec::new(), Vec::new());
                for (f, n) in files.iter().zip(new) {
                    // (set_display_name fails on a name that is taken: nothing is replaced)
                    match f.set_display_name(&n, gio::Cancellable::NONE) {
                        Ok(g) => made.push(g),
                        Err(e) => errors.push(error(f, &e)),
                    }
                }
                (made, errors)
            })
            .await
            .unwrap_or_default();
            w.admin_changed(&dirs, &made);
            crate::dialogs::show_errors(&w.parent_widget(), t("Couldn't Rename"), &errors);
        });
    }

    /// New Folder, and New Document (`template`: the file it starts as)
    pub(crate) fn admin_create(&self, dir: gio::File, folder: bool, base: String, template: Option<PathBuf>) {
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let Some(w) = Window::from_weak(&weak) else { return };
            let d = dir.clone();
            let validate = move |n: &str| kind(&d.child(n)).is_some().then(|| tr!("An item named “{}” already exists here.", n));
            let heading = if folder { t("New Folder") } else { t("New Document") };
            let Some(name) = crate::dialogs::ask_name(&w.parent_widget(), heading, "_Create", &unique_in(&dir, &base), folder, true, validate).await else { return };
            let f = dir.child(&name);
            let made = f.clone();
            let result = gio::spawn_blocking(move || {
                if folder {
                    f.make_directory(gio::Cancellable::NONE)
                } else if let Some(tpl) = template {
                    gio::File::for_path(tpl).copy(&f, gio::FileCopyFlags::NONE, gio::Cancellable::NONE, None)
                } else {
                    f.create(gio::FileCreateFlags::NONE, gio::Cancellable::NONE).and_then(|s| s.close(gio::Cancellable::NONE))
                }
            })
            .await;
            match result {
                Ok(Ok(())) => w.admin_changed(&[dir], &[made]),
                Ok(Err(e)) => {
                    let title = if folder { t("Couldn't Create Folder") } else { t("Couldn't Create Document") };
                    crate::dialogs::show_errors(&w.parent_widget(), title, &[error(&made, &e)]);
                }
                Err(_) => {}
            }
        });
    }

    /// Links in `dir` to `files`, by their paths on the disk
    pub(crate) fn admin_link(&self, files: Vec<gio::File>, dir: gio::File) {
        let (mut made, mut errors) = (Vec::new(), Vec::new());
        for f in &files {
            let l = dir.child(unique_in(&dir, &tr!("Link to {}", name_of(f))));
            match l.make_symbolic_link(disk_path(f), gio::Cancellable::NONE) {
                Ok(()) => made.push(l),
                Err(e) => errors.push(error(f, &e)),
            }
        }
        self.admin_changed(&[dir], &made);
        crate::dialogs::show_errors(&self.parent_widget(), t("Couldn't Create Link"), &errors);
    }

    /// Dropped or sent by Move To and Copy To; false when no administrator's
    /// folder is involved
    pub(crate) fn admin_drop(&self, files: &[gio::File], dest: &gio::File, action: gdk::DragAction) -> bool {
        if !is_admin(dest) && !files.iter().any(is_admin) {
            return false;
        }
        if action == gdk::DragAction::LINK {
            self.admin_link(files.to_vec(), dest.clone());
        } else {
            let mode = if action == gdk::DragAction::MOVE { Mode::Move } else { Mode::Copy };
            self.admin_transfer(mode, files.to_vec(), dest.clone(), || {});
        }
        true
    }

    /// Open one of its files: the program is given the administrator's
    /// address, so what it saves there is saved as root. One that takes only
    /// paths can't be given it, and says so.
    pub(crate) fn admin_open(&self, item: &FileItem) {
        let Some(app) = gio::AppInfo::default_for_type(&item.content_type(), true) else {
            self.toast(&tr!("No app here can open “{}” as the administrator.", item.name()));
            return;
        };
        let ctx = WidgetExt::display(&self.gtk_window()).app_launch_context();
        if let Err(e) = app.launch_uris(&[item.target().uri().as_str()], Some(&ctx)) {
            self.toast(&tr!("Couldn't start {}: {}", app.display_name(), e.message()));
        }
    }
}
