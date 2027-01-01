// SPDX-License-Identifier: GPL-3.0-or-later
//! Flamingo Files — a fast, friendly file manager for Linux.

mod address;
mod appchooser;
mod searchprov;
mod midirender;
mod musictags_ui;
mod addons_ui;
mod admin_ui;
mod admin_work;
mod album_ui;
mod appearance_ui;
mod archives_ui;
mod breadcrumb;
mod cleaner_ui;
mod columns_ui;
mod debug;
mod dialogs;
mod flyin;
mod jobs;
mod launcher;
mod notify;
mod menus;
mod ops_ui;
mod pages;
mod pdf;
mod picker;
mod portal;
mod properties;
mod quicklook;
mod search_ui;
mod searchbar;
mod services_ui;
mod terminal_ui;
mod textstyle;
mod theme_ui;
mod defaults_ui;
mod thumbs_ui;
mod prefs;
mod filemanager1;
mod folders_ui;
mod foldericons_ui;
mod foldersize;
mod hwaccel;
mod info;
mod font_ui;
mod install_ui;
mod item;
mod media_ui;
mod pane;
mod sidebar;
mod window;

use tuck_core::n_;
use tuck_core::i18n::t;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use tuck_core::paths;
use tuck_core::settings::{FolderViews, Session, load_json};

pub const APP_ID: &str = "io.github.nykouu.FlamingoFiles";

pub fn views_file() -> PathBuf {
    paths::config_dir().join("views.json")
}

pub fn session_file() -> PathBuf {
    paths::state_dir().join("session.json")
}

/// (action, accelerators, description) — one table drives both the key
/// bindings and the Keyboard Shortcuts window.
pub const SHORTCUTS: &[(&str, &[&str], &str, &str)] = &[
    ("win.back", &["<Alt>Left"], n_!("Navigation"), n_!("Back")),
    ("win.forward", &["<Alt>Right"], n_!("Navigation"), n_!("Forward")),
    ("win.up", &["<Alt>Up"], n_!("Navigation"), n_!("Enclosing folder")),
    ("win.home", &["<Alt>Home"], n_!("Navigation"), n_!("Home folder")),
    ("win.location", &["<Ctrl>l", "F6"], n_!("Navigation"), n_!("Edit location")),
    ("win.search", &["<Ctrl>f"], n_!("Navigation"), n_!("Search")),
    ("win.reload", &["F5", "<Ctrl>r"], n_!("Navigation"), n_!("Reload")),
    ("win.new-tab", &["<Ctrl>t"], n_!("Tabs and Panes"), n_!("New tab")),
    ("win.close-tab", &["<Ctrl>w"], n_!("Tabs and Panes"), n_!("Close tab")),
    ("win.reopen-tab", &["<Ctrl><Shift>t"], n_!("Tabs and Panes"), n_!("Reopen closed tab")),
    ("win.split", &["F3"], n_!("Tabs and Panes"), n_!("Split view")),
    ("win.switch-pane", &["<Ctrl>F3"], n_!("Tabs and Panes"), n_!("Switch to other pane")),
    ("app.new-window", &["<Ctrl>n"], n_!("Tabs and Panes"), n_!("New window")),
    ("win.view-mode::icons", &["<Ctrl>1"], n_!("View"), n_!("Icons")),
    ("win.view-mode::compact", &["<Ctrl>2"], n_!("View"), n_!("Compact")),
    ("win.view-mode::details", &["<Ctrl>3"], n_!("View"), n_!("Details")),
    ("win.view-mode::columns", &["<Ctrl>4"], n_!("View"), n_!("Columns")),
    ("win.zoom-in", &["<Ctrl>plus", "<Ctrl>equal", "<Ctrl>KP_Add"], n_!("View"), n_!("Zoom in")),
    ("win.zoom-out", &["<Ctrl>minus", "<Ctrl>KP_Subtract"], n_!("View"), n_!("Zoom out")),
    ("win.zoom-reset", &["<Ctrl>0", "<Ctrl>KP_0"], n_!("View"), n_!("Reset zoom")),
    ("win.show-hidden", &["<Ctrl>h", "<Alt>period"], n_!("View"), n_!("Show hidden files")),
    ("win.toggle-sidebar", &["F9"], n_!("View"), n_!("Show sidebar")),
    ("win.toggle-info", &["F11", "<Alt>p"], n_!("View"), n_!("Show information panel")),
    ("win.toggle-terminal", &["F4"], n_!("View"), n_!("Show terminal panel")),
    ("win.toggle-folders", &["F7"], n_!("View"), n_!("Show folders panel")),
    ("win.add-to-places", &["<Ctrl>b"], "Navigation", "Bookmark the folder"),
    ("win.filter", &["<Ctrl>i"], n_!("Selection"), n_!("Filter items")),
    ("win.selection-mode", &["<Ctrl><Shift>s"], n_!("Selection"), n_!("Selection mode")),
    ("app.shortcuts", &["<Ctrl>slash", "<Ctrl>question", "<Ctrl>F1"], n_!("General"), n_!("Keyboard shortcuts")),
    ("app.preferences", &["<Ctrl>comma"], n_!("General"), n_!("Preferences")),
    ("app.quit", &["<Ctrl>q"], n_!("General"), n_!("Quit")),
];

/// Shortcuts that work anywhere in the window but in text fields and the
/// terminal, so they never steal their keys (Delete, Ctrl+C, Ctrl+A …).
pub const VIEW_SHORTCUTS: &[(&str, &[&str], &str, &str)] = &[
    ("win.select-all", &["<Ctrl>a"], n_!("Selection"), n_!("Select all")),
    ("win.invert-selection", &["<Ctrl><Shift>a"], n_!("Selection"), n_!("Invert selection")),
    ("win.copy", &["<Ctrl>c"], n_!("Files"), n_!("Copy")),
    ("win.cut", &["<Ctrl>x"], n_!("Files"), n_!("Cut")),
    ("win.paste", &["<Ctrl>v"], n_!("Files"), n_!("Paste")),
    ("win.rename", &["F2"], n_!("Files"), n_!("Rename")),
    ("win.duplicate", &["<Ctrl>d"], n_!("Files"), n_!("Duplicate")),
    ("win.trash", &[n_!("Delete"), "KP_Delete"], n_!("Files"), n_!("Move to Trash")),
    ("win.delete", &["<Shift>Delete", "<Shift>KP_Delete"], n_!("Files"), n_!("Delete permanently")),
    ("win.new-folder", &["<Ctrl><Shift>n", "F10"], n_!("Files"), n_!("New folder")),
    ("win.properties", &["<Alt>Return", "<Alt>KP_Enter"], n_!("Files"), n_!("Properties")),
    ("win.copy-path", &["<Ctrl><Alt>c"], n_!("Files"), n_!("Copy path")),
    ("win.open-terminal", &["<Shift>F4"], n_!("Files"), n_!("Open terminal here")),
    ("win.undo", &["<Ctrl>z"], n_!("Files"), n_!("Undo")),
    ("win.redo", &["<Ctrl><Shift>z"], n_!("Files"), n_!("Redo")),
    ("win.quick-look", &["<Ctrl>y"], n_!("Files"), n_!("Quick Look (also Space)")),
];

/// `--thumbnail`: a file's thumbnail (the cached one, else made, at the
/// large size: 256 px) or a folder's picture (foldericons_ui::image_now)
fn thumbnail_cli(paths: &[String]) -> glib::ExitCode {
    use std::io::Write;
    let thumbs = tuck_core::thumbs::Thumbnails::new();
    let mut out = std::io::stdout().lock();
    for p in paths {
        let path = std::path::Path::new(p);
        let found = if path.is_dir() {
            foldericons_ui::image_now(path)
        } else if p.ends_with(".desktop") {
            None
        } else {
            let (mime, _) = gtk::gio::content_type_guess(Some(path), None);
            let mime = gtk::gio::content_type_get_mime_type(&mime).map(|m| m.to_string()).unwrap_or_default();
            thumbs_ui::make(&thumbs, path, &mime, tuck_core::thumbs::Size::Large)
        };
        let _ = writeln!(out, "{}", found.map(|f| f.to_string_lossy().into_owned()).unwrap_or_default());
        let _ = out.flush();
    }
    glib::ExitCode::SUCCESS
}

fn main() -> glib::ExitCode {
    // `--render-midi IN OUT.wav`: a MIDI file played into a WAV for Quick
    // Look, in a process of its own (midirender.rs says why)
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 4 && args[1] == "--render-midi" {
        return midirender::run(&args[2], &args[3]);
    }
    // `--thumbnail PATH…`: the picture Flamingo Files shows for each, a
    // line each (its PNG's path, or an empty line for none), for Flamingo's
    // desktop icons; no window
    if args.len() > 2 && args[1] == "--thumbnail" {
        return thumbnail_cli(&args[2..]);
    }
    // (before GTK starts and before any thread)
    hwaccel::nvidia_renderer();
    // Settings from Tuck, which Flamingo Files was forked from.
    tuck_core::paths::migrate_old_name();
    // `--search-provider`: files in the desktop's search (started by D-Bus),
    // no window
    if std::env::args().any(|a| a == "--search-provider") {
        return searchprov::run();
    }
    // `tuck --portal`: other apps' file picker (started by D-Bus).
    let portal = std::env::args().any(|a| a == "--portal");
    if portal {
        portal::no_portals();
    }
    let app = adw::Application::builder()
        .application_id(if portal { "io.github.nykouu.FlamingoFiles.Portal" } else { APP_ID })
        .flags(if portal || std::env::var_os("TUCK_ACTIONS").is_some() || std::env::var_os("TUCK_SCREENSHOT").is_some() {
            // Scripted test runs get their own instance instead of handing
            // their work to a Flamingo Files the user already has open.
            gio::ApplicationFlags::HANDLES_OPEN | gio::ApplicationFlags::NON_UNIQUE
        } else {
            gio::ApplicationFlags::HANDLES_OPEN
        })
        .build();

    let folder_views: Rc<RefCell<FolderViews>> = Rc::new(RefCell::new({
        let mut fv: FolderViews = load_json(&views_file());
        if !views_file().exists() {
            fv = FolderViews::new();
        }
        fv
    }));

    // Command line: `tuck [--new-window] [FOLDER|URI…]`, `tuck --version`.
    app.add_main_option("new-window", glib::Char::from(b'w'), glib::OptionFlags::NONE, glib::OptionArg::None, t("Open a new window"), None);
    app.add_main_option("portal", glib::Char::from(b'p'), glib::OptionFlags::HIDDEN, glib::OptionArg::None, t("Serve other apps' file dialogs (started by D-Bus)"), None);
    app.add_main_option("service", glib::Char::from(b's'), glib::OptionFlags::HIDDEN, glib::OptionArg::None, t("Answer other apps' \u{201c}Show in folder\u{201d} (started by D-Bus)"), None);
    app.add_main_option("version", glib::Char::from(b'v'), glib::OptionFlags::NONE, glib::OptionArg::None, t("Show the version and exit"), None);
    app.connect_handle_local_options(|app, opts| {
        if opts.contains("service") {
            // One already running is asked to answer; else this one does.
            if app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
                app.activate_action("file-manager", None);
                return std::ops::ControlFlow::Break(glib::ExitCode::SUCCESS);
            }
            filemanager1::started_by_bus();
        }
        if opts.contains("version") {
            println!("Flamingo Files {}", env!("CARGO_PKG_VERSION"));
            return std::ops::ControlFlow::Break(glib::ExitCode::SUCCESS);
        }
        // --new-window needs nothing else: each launch opens a window.
        std::ops::ControlFlow::Continue(())
    });
    app.connect_startup(move |app| {
        if portal {
            portal::follow_desktop();
        }
        load_css();
        theme_ui::init();
        // (GStreamer's hardware decoders lead its choice already: only taken
        // out, which loads GStreamer at start, when the setting is off)
        if !hwaccel::enabled() {
            hwaccel::apply(false);
        }
        foldericons_ui::tabler_start();
        gtk::Window::set_default_icon_name(APP_ID);
        search_ui::start();
        // Clean up after a crash or kill in the middle of a copy.
        let removed = tuck_core::ops::journal::recover(&tuck_core::ops::journal::file());
        if removed > 0 {
            eprintln!("Removed {removed} unfinished partial file(s) from an earlier session.");
        }
        // Archives opened as folders in an earlier run
        archives_ui::clean_old();
        apply_shortcuts(app);
        let quit = gio::SimpleAction::new("quit", None);
        let a = app.clone();
        quit.connect_activate(move |_, _| {
            for w in a.windows() {
                w.close();
            }
        });
        app.add_action(&quit);
        let prefs = gio::SimpleAction::new("preferences", None);
        let a = app.clone();
        prefs.connect_activate(move |_, _| prefs::show(a.active_window().as_ref()));
        app.add_action(&prefs);
        let shortcuts = gio::SimpleAction::new("shortcuts", None);
        let a = app.clone();
        shortcuts.connect_activate(move |_, _| show_shortcuts(a.active_window().as_ref()));
        app.add_action(&shortcuts);
    });

    let fv = folder_views.clone();
    let file_manager = gio::SimpleAction::new("file-manager", None);
    let a = app.clone();
    file_manager.connect_activate(move |_, _| filemanager1::sync(&a, &fv));
    app.add_action(&file_manager);
    let fv = folder_views.clone();
    app.connect_startup(move |app| {
        if !portal {
            filemanager1::sync(app, &fv);
        }
    });

    // app.search(TEXT): a window searching for it (the desktop's search's
    // "more results", searchprov.rs)
    let fv = folder_views.clone();
    let search = gio::SimpleAction::new("search", Some(glib::VariantTy::STRING));
    let a = app.clone();
    search.connect_activate(move |_, p| {
        let text = p.and_then(|v| v.get::<String>()).unwrap_or_default();
        let w = window::Window::new(&a, fv.clone());
        w.open_tab(gio::File::for_path(paths::home()), true);
        w.present();
        w.set_search_text(&text);
    });
    app.add_action(&search);

    let fv = folder_views.clone();
    let new_window = gio::SimpleAction::new("new-window", None);
    let a = app.clone();
    new_window.connect_activate(move |_, _| {
        let w = window::Window::new(&a, fv.clone());
        w.open_tab(gio::File::for_path(paths::home()), true);
        w.present();
    });
    app.add_action(&new_window);

    let fv = folder_views.clone();
    app.connect_activate(move |app| {
        if portal {
            portal::start(app, fv.clone());
            return;
        }
        if filemanager1::wait_if_started(app) {
            return;
        }
        // (started for the desktop's search's "more results": that search)
        if let Ok(text) = std::env::var(searchprov::SEARCH_VAR) {
            // SAFETY: on the main thread, before anything else reads it.
            unsafe { std::env::remove_var(searchprov::SEARCH_VAR) };
            app.activate_action("search", Some(&text.to_variant()));
            return;
        }
        let w = window::Window::new(app, fv.clone());
        let session: Session = load_json(&session_file());
        if !w.restore_session(&session, theme_ui::settings().restore_directory) {
            w.open_tab(gio::File::for_path(paths::home()), true);
        }
        w.present();
        defaults_ui::claim_appimages();
        defaults_ui::claim_zips();
        defaults_ui::claim_qemu_disks();
        debug::run_script(app);
    });

    let fv = folder_views;
    app.connect_open(move |app, files, _| {
        // An AppImage handed over to open (a browser's downloaded one, a
        // double-click elsewhere): one installed already runs; another shows
        // the install popup over its folder
        let appimages: Vec<std::path::PathBuf> = files
            .iter()
            .filter_map(|f| f.path())
            .filter(|p| tuck_core::install::file_type(p) == tuck_core::install::FileType::AppImage)
            .collect();
        // A QEMU disk image handed over (Flamingo Files as the app that opens
        // them): it starts in QEMU, with no window of ours
        // (one that does not start shows its folder, and why)
        let (mut vms, mut vm_errors): (Vec<std::path::PathBuf>, Vec<String>) = (Vec::new(), Vec::new());
        for p in files.iter().filter_map(|f| f.path()).filter(|p| !p.is_dir() && tuck_core::qemu::format_of(p).is_some()) {
            match ops_ui::start_qemu(&p, None) {
                Ok(()) => vms.push(p),
                Err(e) => vm_errors.push(e),
            }
        }
        let dirs = tuck_core::install::appimage::Dirs::user();
        let (run, install): (Vec<_>, Vec<_>) = appimages.into_iter().partition(|p| tuck_core::install::appimage::is_installed(&dirs, p));
        for p in &run {
            let _ = gio::SubprocessLauncher::new(gio::SubprocessFlags::NONE).spawn(&[p.as_os_str()]);
        }
        let others: Vec<&gio::File> = files
            .iter()
            .filter(|f| f.path().is_none_or(|p| !run.contains(&p) && !install.contains(&p) && !vms.contains(&p)))
            .collect();
        if others.is_empty() && install.is_empty() {
            return;
        }
        let w = window::Window::new(app, fv.clone());
        if others.is_empty() {
            let dir = install[0].parent().map(gio::File::for_path).unwrap_or_else(|| gio::File::for_path(tuck_core::paths::home()));
            w.open_tab(dir, true);
        }
        for (i, f) in others.iter().enumerate() {
            // Opening a file shows its folder.
            let dir = match f.query_file_type(gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE) {
                gio::FileType::Directory | gio::FileType::Mountable => (*f).clone(),
                _ => f.parent().unwrap_or_else(|| (*f).clone()),
            };
            w.open_tab(dir, i == 0);
        }
        w.present();
        for e in &vm_errors {
            w.toast(e);
        }
        // An archive handed over (Flamingo Files as the app that opens ZIP
        // files): opened as a double-click in the window opens it, as a
        // folder (or extracted, with Preferences › General › Extract Opened
        // Archives), over its own folder's tab
        for f in &others {
            let Some(p) = f.path() else { continue };
            if p.is_dir() || !tuck_core::archive::is_extractable(&p, tuck_core::archive::detect(&p).ok().flatten()) {
                continue;
            }
            if theme_ui::settings().extract_opened_archives {
                w.extract_archive(p, None);
            } else {
                archives_ui::open(&w, p, None);
            }
        }
        for p in install {
            w.install_file(p);
        }
        defaults_ui::claim_appimages();
        defaults_ui::claim_zips();
        defaults_ui::claim_qemu_disks();
        debug::run_script(app);
    });

    app.run()
}

fn load_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(include_str!("style.css"));
    gtk::style_context_add_provider_for_display(
        &gdk::Display::default().expect("display"),
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

/// The keys for `action`: the user's choice, or the default.
pub fn accels_for(action: &str) -> Vec<String> {
    if let Some(custom) = theme_ui::settings().shortcuts.get(action) {
        return custom.clone();
    }
    SHORTCUTS.iter().chain(VIEW_SHORTCUTS).find(|(a, ..)| *a == action).map(|(_, k, ..)| k.iter().map(|s| s.to_string()).collect()).unwrap_or_default()
}

/// Bind the application-wide shortcuts (view-only ones are matched by the
/// file view itself).
pub fn apply_shortcuts(app: &impl IsA<gtk::Application>) {
    for (action, ..) in SHORTCUTS {
        let keys = accels_for(action);
        let refs: Vec<&str> = keys.iter().map(String::as_str).collect();
        app.set_accels_for_action(action, &refs);
    }
}

fn show_shortcuts(parent: Option<&gtk::Window>) {
    let page = adw::PreferencesPage::new();
    let mut groups: Vec<(&str, adw::PreferencesGroup)> = Vec::new();
    for (action, _, section, label) in SHORTCUTS.iter().chain(VIEW_SHORTCUTS) {
        let accels = accels_for(action);
        let group = match groups.iter().find(|(s, _)| s == section) {
            Some((_, g)) => g.clone(),
            None => {
                let g = adw::PreferencesGroup::builder().title(t(section)).build();
                page.add(&g);
                groups.push((section, g.clone()));
                g
            }
        };
        let row = adw::ActionRow::builder().title(t(label)).build();
        let keys = gtk::ShortcutLabel::new(&accels.join(" "));
        keys.set_valign(gtk::Align::Center);
        row.add_suffix(&keys);
        group.add(&row);
    }
    // Keys handled inside the file views rather than as actions.
    let g = adw::PreferencesGroup::builder().title(t("In the File View")).build();
    for (keys, label) in [
        ("Return", t("Open")),
        ("<Ctrl>Return", t("Open folder in new tab")),
        ("BackSpace", t("Back")),
        ("<Ctrl>Tab", t("Next tab")),
    ] {
        let row = adw::ActionRow::builder().title(label).build();
        let k = gtk::ShortcutLabel::new(keys);
        k.set_valign(gtk::Align::Center);
        row.add_suffix(&k);
        g.add(&row);
    }
    let row = adw::ActionRow::builder().title(t("Type a name to jump to it")).subtitle(t("Type-ahead selection")).build();
    g.add(&row);
    page.add(&g);

    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&page));
    let dialog = adw::Dialog::builder()
        .title(t("Keyboard Shortcuts"))
        .content_width(520)
        .content_height(640)
        .child(&tv)
        .build();
    dialog.present(parent);
}
