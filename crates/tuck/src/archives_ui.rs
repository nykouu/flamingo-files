// SPDX-License-Identifier: GPL-3.0-or-later
//! Archives opened like folders (Preferences › General › Extract Opened
//! Archives, off). The archive is unpacked into a working folder in the
//! cache, named after it, which the window shows under the archive's own
//! path. Files are copied out of it like any folder's; what is added,
//! renamed or removed in it is written back into the archive once the
//! folder has stayed the same for a moment, and again when the window
//! closes. Kinds that can't be written (RAR, single compressed files)
//! open read-only: a change there is kept only in the working folder.

use tuck_core::i18n::t;
use tuck_core::tr;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::{gio, glib};
use tuck_core::archive::{ArchiveError, CompressFormat, Limits, folder};
use tuck_core::ops::{Fixed, OpError, Resolution};

use crate::window::Window;

struct Opened {
    archive: PathBuf,
    /// The working folder (its name is the archive's)
    root: PathBuf,
    writer: Option<CompressFormat>,
    password: Option<String>,
    /// The working folder as last saved (or unpacked)
    saved: Cell<u64>,
    /// A change seen on the last look: saved when the next look finds the
    /// same, so a copy still running isn't saved halfway
    seen: Cell<u64>,
    saving: Cell<bool>,
    warned: Cell<bool>,
}

thread_local! {
    static OPENED: RefCell<Vec<Rc<Opened>>> = const { RefCell::new(Vec::new()) };
    static WATCHING: Cell<bool> = const { Cell::new(false) };
}

fn work_dir() -> PathBuf {
    tuck_core::paths::cache_dir().join("archives")
}

/// The working folder for `archive`: one per archive path.
fn root_for(archive: &Path) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    archive.hash(&mut h);
    let name = archive.file_name().map(|n| n.to_os_string()).unwrap_or_else(|| t("Archive").into());
    work_dir().join(format!("{:016x}", h.finish())).join(name)
}

fn opened_at(p: &Path) -> Option<(Rc<Opened>, PathBuf)> {
    OPENED.with(|o| {
        o.borrow().iter().find_map(|a| p.strip_prefix(&a.root).ok().map(|rel| (a.clone(), rel.to_path_buf())))
    })
}

/// A working folder's path as shown: inside the archive's own path.
pub fn shown_path(p: &Path) -> Option<PathBuf> {
    opened_at(p).map(|(a, rel)| if rel.as_os_str().is_empty() { a.archive.clone() } else { a.archive.join(rel) })
}

/// A path shown inside an open archive, as the working folder's.
pub fn working_path(p: &Path) -> Option<PathBuf> {
    OPENED.with(|o| {
        o.borrow().iter().find_map(|a| p.strip_prefix(&a.archive).ok().map(|rel| a.root.join(rel)))
    })
}

/// Going up from an archive's top: the folder the archive is in.
pub fn parent_of(p: &Path) -> Option<PathBuf> {
    opened_at(p).filter(|(_, rel)| rel.as_os_str().is_empty()).and_then(|(a, _)| a.archive.parent().map(Path::to_path_buf))
}

/// Open `archive` as a folder in the window's current tab.
pub fn open(w: &Window, archive: PathBuf, password: Option<String>) {
    let go = |w: &Window, root: &Path| {
        if let Some(p) = w.active_pane() {
            p.navigate(gio::File::for_path(root));
        }
    };
    // Already open, and not changed since: straight there
    let open_now = OPENED.with(|o| o.borrow().iter().find(|a| a.archive == archive).cloned());
    if let Some(a) = open_now
        && a.root.is_dir()
    {
        go(w, &a.root);
        return;
    }
    let root = root_for(&archive);
    let name = archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let weak = w.downgrade();
    let (a, r, pw) = (archive.clone(), root.clone(), password.clone());
    w.jobs().run(
        &w.parent_widget(),
        &tr!("Opening “{}”", name),
        move |obs, cancel| folder::unpack(&a, &r, pw.as_deref(), Limits::default(), obs, cancel),
        move |result| {
            let Some(w) = Window::from_weak(&weak) else { return };
            match result {
                Ok((format, _)) => {
                    let stamp = folder::snapshot(&root);
                    let opened = Rc::new(Opened {
                        archive: archive.clone(),
                        root: root.clone(),
                        writer: folder::writer_for(format),
                        password,
                        saved: Cell::new(stamp),
                        seen: Cell::new(stamp),
                        saving: Cell::new(false),
                        warned: Cell::new(false),
                    });
                    OPENED.with(|o| {
                        let mut o = o.borrow_mut();
                        o.retain(|x| x.archive != archive);
                        o.push(opened);
                    });
                    watch();
                    go(&w, &root);
                }
                Err(e @ (ArchiveError::NeedPassword | ArchiveError::WrongPassword)) => {
                    let wrong = e == ArchiveError::WrongPassword;
                    let weak = w.downgrade();
                    glib::MainContext::default().spawn_local(async move {
                        let Some(w) = Window::from_weak(&weak) else { return };
                        if let Some(pw) = crate::dialogs::ask_password(&w.parent_widget(), &name, wrong).await {
                            open(&w, archive, Some(pw));
                        }
                    });
                }
                Err(ArchiveError::Cancelled) => {}
                Err(e) => {
                    let err = OpError { path: archive.clone(), message: e.message(&name), hint: e.hint() };
                    crate::dialogs::show_errors(&w.parent_widget(), t("Couldn't Open"), &[err]);
                }
            }
        },
    );
}

/// Every two seconds, while archives are open: save the ones changed.
fn watch() {
    if WATCHING.with(|w| w.replace(true)) {
        return;
    }
    glib::timeout_add_seconds_local(2, || {
        let all: Vec<Rc<Opened>> = OPENED.with(|o| o.borrow().clone());
        for a in all {
            if a.saving.get() || !a.root.is_dir() {
                continue;
            }
            let now = folder::snapshot(&a.root);
            if now == a.saved.get() {
                continue;
            }
            if now != a.seen.replace(now) {
                continue; // still changing
            }
            save(&a, now);
        }
        glib::ControlFlow::Continue
    });
}

fn save(a: &Rc<Opened>, stamp: u64) {
    let name = a.archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let Some(w) = Window::any() else { return };
    let Some(format) = a.writer else {
        if !a.warned.replace(true) {
            w.toast(&tr!("Changes can't be saved into “{}”: this kind of archive opens read-only. Extract it to change it.", name));
        }
        a.saved.set(stamp);
        return;
    };
    a.saving.set(true);
    let (root, archive, pw) = (a.root.clone(), a.archive.clone(), a.password.clone());
    let a = a.clone();
    w.jobs().run(
        &w.parent_widget(),
        &tr!("Saving “{}”", name),
        move |obs, cancel| folder::repack(&root, &archive, format, pw.as_deref(), obs, cancel),
        move |result| {
            a.saving.set(false);
            match result {
                Ok(()) => a.saved.set(stamp),
                Err(ArchiveError::Cancelled) => {}
                Err(e) => {
                    // (tried again at the next change, not in a loop)
                    a.saved.set(stamp);
                    if let Some(w) = Window::any() {
                        let err = OpError { path: a.archive.clone(), message: e.message(&name), hint: e.hint() };
                        crate::dialogs::show_errors(&w.parent_widget(), t("Couldn't Save the Archive"), &[err]);
                    }
                }
            }
        },
    );
}

/// Save what is still unsaved, now (a window closing).
pub fn save_now() {
    let all: Vec<Rc<Opened>> = OPENED.with(|o| o.borrow().clone());
    for a in all {
        let Some(format) = a.writer else { continue };
        if a.saving.get() || !a.root.is_dir() {
            continue;
        }
        let now = folder::snapshot(&a.root);
        if now != a.saved.get()
            && folder::repack(&a.root, &a.archive, format, a.password.as_deref(), &mut Fixed(Resolution::Skip), &Default::default()).is_ok()
        {
            a.saved.set(now);
        }
    }
}

/// Working folders left from earlier runs (older than a day), removed in
/// the background.
pub fn clean_old() {
    std::thread::spawn(|| {
        let Ok(rd) = std::fs::read_dir(work_dir()) else { return };
        let day = std::time::Duration::from_secs(24 * 3600);
        for e in rd.flatten() {
            let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d > day);
            if old {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    });
}
