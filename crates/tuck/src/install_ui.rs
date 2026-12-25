// SPDX-License-Identifier: GPL-3.0-or-later
//! The install flow (Teku, built in): confirm → live progress → done or
//! error with Show Log. Double-clicking an installer, right-click › Install,
//! and Quick Look's Install button all end up here.

use tuck_core::i18n::t;
use tuck_core::tr;
use std::io::Write;
use std::path::{Path, PathBuf};

use adw::prelude::*;
use gtk::glib;
use tuck_core::install::{self, FileType, Method, Route, appimage};
use tuck_core::paths;
use tuck_core::trash::Trash;

use crate::window::Window;

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// One row of "key — value" in a dialog.
fn rows(items: &[(&str, String)]) -> gtk::Grid {
    let g = gtk::Grid::builder().row_spacing(6).column_spacing(14).build();
    for (i, (k, v)) in items.iter().enumerate() {
        g.attach(&gtk::Label::builder().label(*k).xalign(1.0).css_classes(["dim-label"]).build(), 0, i as i32, 1, 1);
        g.attach(&gtk::Label::builder().label(v).xalign(0.0).wrap(true).selectable(true).build(), 1, i as i32, 1, 1);
    }
    g
}

/// Flamingo Store, when it is installed: it installs a Windows program
/// (Install Local). A testing build of Flamingo Files asks the Store's
/// testing build first, each the other's counterpart.
fn flamingo_store() -> Option<gtk::gio::AppInfo> {
    let ids: &[&str] = if crate::APP_ID.ends_with(".Testing") {
        &["org.flamingo.Store.Testing.desktop", "org.flamingo.Store.desktop"]
    } else {
        &["org.flamingo.Store.desktop"]
    };
    let all = gtk::gio::AppInfo::all();
    ids.iter().find_map(|id| all.iter().find(|a| a.id().as_deref() == Some(*id)).cloned())
}

/// What runs a Windows program as it is: the app the system has for its
/// type (Bottles, or Wine's own loader), not this one nor Flamingo Store;
/// else Wine, when it is there
fn windows_opener(path: &Path) -> Option<gtk::gio::AppInfo> {
    let ours = |a: &gtk::gio::AppInfo| {
        a.id().is_some_and(|id| id.starts_with("io.github.nykouu.FlamingoFiles") || id.starts_with("org.flamingo.Store"))
    };
    let (guessed, _) = gtk::gio::content_type_guess(Some(path), None);
    for ct in [guessed.as_str(), "application/x-ms-dos-executable", "application/x-msdownload", "application/x-msi", "application/x-ms-shortcut"] {
        if let Some(a) = gtk::gio::AppInfo::default_for_type(ct, false).filter(|a| !ours(a)) {
            return Some(a);
        }
        if let Some(a) = gtk::gio::AppInfo::recommended_for_type(ct).into_iter().find(|a| !ours(a)) {
            return Some(a);
        }
    }
    tuck_core::terminal::on_path("wine")
        .then(|| gtk::gio::AppInfo::create_from_commandline("wine start /unix", Some("Wine"), gtk::gio::AppInfoCreateFlags::NONE).ok())
        .flatten()
}

/// Runs an AppImage (made runnable first), or says why it couldn't
fn launch(w: &Window, p: &Path, name: &str) {
    if let Err(e) = crate::ops_ui::run_appimage(p) {
        w.toast(&tr!("Couldn't start {}: {}", name, e));
    }
}

enum Msg {
    Line(String),
    /// The note to show, and where an AppImage now is (to launch it)
    Done(Result<(String, Option<PathBuf>), (String, String)>),
}

impl Window {
    /// Start the install flow for `path`.
    pub(crate) fn install_file(&self, path: PathBuf) {
        let ty = install::file_type(&path);
        // (a Windows program: Open, as the AppImage's dialog has it, and
        // Install when Flamingo Store is there, which gives it a Wine
        // container of its own and a menu entry)
        if ty == FileType::Windows {
            self.windows_file(path);
            return;
        }
        let release = install::read_os_release();
        let fam = install::family(&release);
        let os = install::os_name(&release);
        let route = install::route(&path, ty, fam, tuck_core::terminal::on_path("flatpak"));
        let parent = self.gtk_window().upcast::<gtk::Widget>();
        let name = name_of(&path);
        match route {
            Route::Refuse(headline, hint) => {
                install::history_add(&install::state_dir(), "error", ty.id(), &path);
                let d = adw::AlertDialog::new(Some(&headline), Some(&hint));
                d.set_extra_child(Some(&rows(&[(t("File"), name), (t("Detected"), ty.label().to_string()), (t("System"), os)])));
                d.add_response("ok", "_OK");
                d.present(Some(&parent));
            }
            Route::Install(method) => {
                let mut info = vec![(t("Type"), ty.label().to_string()), (t("System"), os), (t("Method"), method.label().to_string())];
                if method == Method::AppImage {
                    let dest = appimage::dest(&appimage::Dirs::user(), &path);
                    info.push((t("Destination"), paths::display(&dest, &paths::home())));
                }
                let body = if method.needs_admin() {
                    t("You'll be asked for your password to install it for everyone on this computer.")
                } else if method == Method::Flatpak {
                    t("It will be downloaded and installed by Flatpak.")
                } else {
                    t("It will be moved to your Applications folder and added to your app menu.")
                };
                let d = adw::AlertDialog::new(Some(&format!("Install “{name}”?")), Some(body));
                d.set_extra_child(Some(&rows(&info)));
                d.add_response("cancel", "_Cancel");
                // (an AppImage can also just run, where it is: Open, as opening it in the folder does)
                if method == Method::AppImage {
                    d.add_response("open", "_Open");
                }
                d.add_response("install", "_Install");
                d.set_response_appearance("install", adw::ResponseAppearance::Suggested);
                d.set_default_response(Some("install"));
                d.set_close_response("cancel");
                let weak = self.downgrade();
                glib::MainContext::default().spawn_local(async move {
                    let answer = d.choose_future(Some(&parent)).await;
                    let Some(w) = Window::from_weak(&weak) else { return };
                    match answer.as_str() {
                        "install" => w.run_install(path, ty, method),
                        "open" => launch(&w, &path, &name),
                        _ => {}
                    }
                });
            }
        }
    }

    fn windows_file(&self, path: PathBuf) {
        let name = name_of(&path);
        let parent = self.gtk_window().upcast::<gtk::Widget>();
        let store = flamingo_store();
        let opener = windows_opener(&path);
        let body = match (&opener, store.is_some()) {
            (Some(_), true) => t("A Windows application. Open runs it as it is. Install gives it a Wine container of its own and a menu entry, with Flamingo Store."),
            (Some(_), false) => t("A Windows application. Open runs it as it is."),
            (None, true) => t("A Windows application. Install gives it a Wine container of its own and a menu entry, with Flamingo Store. To open it as it is, install Bottles or Wine."),
            (None, false) => t("A Windows application. To open it, install Bottles or Wine."),
        };
        let mut info = vec![(t("Type"), FileType::Windows.label().to_string())];
        if let Some(o) = &opener {
            info.push((t("Opens With"), o.display_name().to_string()));
        }
        let d = adw::AlertDialog::new(Some(&format!("Open “{name}”?")), Some(body));
        d.set_extra_child(Some(&rows(&info)));
        d.add_response("cancel", "_Cancel");
        if opener.is_some() {
            d.add_response("open", "_Open");
        }
        if store.is_some() {
            d.add_response("install", "_Install");
        }
        let main = if store.is_some() { "install" } else if opener.is_some() { "open" } else { "cancel" };
        if main != "cancel" {
            d.set_response_appearance(main, adw::ResponseAppearance::Suggested);
        }
        d.set_default_response(Some(main));
        d.set_close_response("cancel");
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let answer = d.choose_future(Some(&parent)).await;
            let Some(w) = Window::from_weak(&weak) else { return };
            let file = gtk::gio::File::for_path(&path);
            let result = match answer.as_str() {
                "open" => opener.map(|a| a.launch(&[file], gtk::gio::AppLaunchContext::NONE)),
                "install" => store.map(|a| a.launch(&[file], gtk::gio::AppLaunchContext::NONE)),
                _ => None,
            };
            if let Some(Err(e)) = result {
                w.toast(&tr!("Couldn't open {}: {}", name, e.message()));
            }
        });
    }

    fn run_install(&self, path: PathBuf, ty: FileType, method: Method) {
        let name = name_of(&path);
        let parent = self.gtk_window().upcast::<gtk::Widget>();

        // Progress: a pulsing bar and the installer's own output, live.
        let bar = gtk::ProgressBar::builder().pulse_step(0.08).build();
        bar.update_property(&[gtk::accessible::Property::Label(t("Installing"))]);
        let status = gtk::Label::builder().label(t("Starting…")).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["dim-label"]).build();
        let buffer = gtk::TextBuffer::new(None);
        let view = gtk::TextView::builder().buffer(&buffer).editable(false).cursor_visible(false).monospace(true).wrap_mode(gtk::WrapMode::WordChar).top_margin(8).bottom_margin(8).left_margin(8).right_margin(8).build();
        view.update_property(&[gtk::accessible::Property::Label(t("Installer output"))]);
        let scroll = gtk::ScrolledWindow::builder().child(&view).min_content_height(220).vexpand(true).css_classes(["card"]).build();
        let col = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_top(12).margin_bottom(18).margin_start(18).margin_end(18).build();
        col.append(&bar);
        col.append(&status);
        col.append(&scroll);
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&adw::HeaderBar::builder().show_end_title_buttons(false).build());
        tv.set_content(Some(&col));
        // Not closable while the installer runs: stopping apt halfway is unsafe.
        let dialog = adw::Dialog::builder().title(format!("Installing {name}")).content_width(560).content_height(420).can_close(false).child(&tv).build();
        dialog.present(Some(&parent));
        let pulse = glib::timeout_add_local(std::time::Duration::from_millis(120), {
            let bar = bar.clone();
            move || {
                bar.pulse();
                glib::ControlFlow::Continue
            }
        });

        let logs = install::state_dir().join("logs");
        let _ = std::fs::create_dir_all(&logs);
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let log_path = logs.join(format!("{stamp}-{}.log", appimage::id(&path)));
        let lp = log_path.clone();
        let (tx, rx) = async_channel::unbounded::<Msg>();
        let p = path.clone();
        std::thread::spawn(move || {
            let mut log = std::fs::File::create(&lp).map(|f| Box::new(f) as Box<dyn Write>).unwrap_or_else(|_| Box::new(std::io::sink()));
            let send = |l: &str| {
                let _ = tx.send_blocking(Msg::Line(l.to_string()));
            };
            let result = if method == Method::AppImage {
                let mut lines: Vec<String> = Vec::new();
                let r = appimage::install(&appimage::Dirs::user(), &p, &Trash::for_user(), &mut |l| {
                    lines.push(l.to_string());
                    send(l);
                });
                for l in &lines {
                    let _ = writeln!(log, "{l}");
                }
                match r {
                    Ok(done) => Ok((tr!("Find {} in your app menu.", done.name), Some(done.dest))),
                    Err(e) => {
                        let _ = writeln!(log, "{} {}", e.message, e.hint);
                        Err((tr!("Install failed: {}", e.message), e.hint))
                    }
                }
            } else {
                let argv = install::command(method, &p).expect("system installs have a command");
                let _ = writeln!(log, "$ {}", argv.join(" "));
                let code = install::run(&argv, &mut log, &mut |l| send(l));
                if code == 0 { Ok((String::new(), None)) } else { Err(install::failure(method, code)) }
            };
            let _ = tx.send_blocking(Msg::Done(result));
        });

        let weak = self.downgrade();
        let state = install::state_dir();
        glib::MainContext::default().spawn_local(async move {
            let mut result = Err((t("Install failed").to_string(), t("The installer stopped unexpectedly.").to_string()));
            while let Ok(msg) = rx.recv().await {
                match msg {
                    Msg::Line(l) => {
                        let mut end = buffer.end_iter();
                        buffer.insert(&mut end, &format!("{l}\n"));
                        status.set_label(&format!("▸ {}", l.chars().take(90).collect::<String>()));
                        let mark = buffer.create_mark(None, &buffer.end_iter(), false);
                        view.scroll_mark_onscreen(&mark);
                    }
                    Msg::Done(r) => {
                        result = r;
                        break;
                    }
                }
            }
            pulse.remove();
            dialog.set_can_close(true);
            dialog.force_close();
            let _ = std::fs::copy(&log_path, state.join("last.log"));
            let Some(w) = Window::from_weak(&weak) else { return };
            let parent = w.gtk_window().upcast::<gtk::Widget>();
            match result {
                Ok((note, installed)) => {
                    install::history_add(&state, "ok", ty.id(), &path);
                    let d = adw::AlertDialog::new(Some(&format!("Installed “{name}”")), Some(if note.is_empty() { "It's ready to use from your app menu." } else { &note }));
                    d.add_response("log", t("Show _Log"));
                    // (an installed AppImage: Open starts it from where it now is)
                    if installed.is_some() {
                        d.add_response("open", "_Open");
                    }
                    d.add_response("done", "_Done");
                    d.set_response_appearance("done", adw::ResponseAppearance::Suggested);
                    d.set_default_response(Some("done"));
                    d.set_close_response("done");
                    match d.choose_future(Some(&parent)).await.as_str() {
                        "log" => show_log(&parent, &log_path),
                        "open" => {
                            if let Some(dest) = installed {
                                launch(&w, &dest, &name);
                            }
                        }
                        _ => {}
                    }
                }
                Err((headline, hint)) => {
                    install::history_add(&state, "failed", ty.id(), &path);
                    let d = adw::AlertDialog::new(Some(&headline), Some(&format!("{hint}\n\n{name}")));
                    d.add_responses(&[("log", t("Show _Log")), ("close", "_Close")]);
                    d.set_default_response(Some("close"));
                    d.set_close_response("close");
                    if d.choose_future(Some(&parent)).await == "log" {
                        show_log(&parent, &log_path);
                    }
                }
            }
        });
    }
}

/// Show an install log in a scrollable, selectable view.
pub fn show_log(parent: &gtk::Widget, path: &Path) {
    let text = std::fs::read_to_string(path).unwrap_or_else(|_| t("The log is empty.").into());
    let buffer = gtk::TextBuffer::new(None);
    buffer.set_text(&text);
    let view = gtk::TextView::builder().buffer(&buffer).editable(false).monospace(true).wrap_mode(gtk::WrapMode::WordChar).top_margin(12).bottom_margin(12).left_margin(12).right_margin(12).build();
    view.update_property(&[gtk::accessible::Property::Label(t("Install log"))]);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&gtk::ScrolledWindow::builder().child(&view).vexpand(true).build()));
    adw::Dialog::builder().title("Install Log").content_width(720).content_height(460).child(&tv).build().present(Some(parent));
}
