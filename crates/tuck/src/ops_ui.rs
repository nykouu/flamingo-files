// SPDX-License-Identifier: GPL-3.0-or-later
//! File-operation actions for a window: clipboard, paste, trash, delete,
//! rename, duplicate, links, new items, terminal, open/open with, drops and
//! undo. Heavy work runs as background jobs; results are reported in plain
//! language and recorded in the undo history.

use tuck_core::i18n::t;
use tuck_core::tr;
use std::cell::RefCell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use tuck_core::names;
use tuck_core::ops::{self, Mode, OpError};
use tuck_core::paths::{UserDir, UserDirs};
use tuck_core::trash::{Trash, TrashedItem};
use tuck_core::undo::{self, Action, History};

use crate::item::FileItem;
use crate::window::Window;

thread_local! {
    static HISTORY: RefCell<History> = RefCell::new(History::default());
}

fn trash() -> Trash {
    Trash::for_user()
}

fn record(a: Action) {
    HISTORY.with(|h| h.borrow_mut().push(a));
    // Keep search results fresh after changes made here.
    crate::search_ui::nudge();
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

fn names_of(paths: &[PathBuf]) -> Vec<OsString> {
    paths.iter().filter_map(|p| p.file_name().map(|n| n.to_owned())).collect()
}

fn count(n: usize) -> String {
    if n == 1 { t("1 item").into() } else { tr!("{} items", n) }
}

impl Window {
    pub(crate) fn setup_file_actions(&self) {
        let add = |name: &str, f: fn(&Window)| {
            let a = gio::SimpleAction::new(name, None);
            let weak = self.downgrade();
            a.connect_activate(move |_, _| {
                if let Some(w) = Window::from_weak(&weak) {
                    f(&w);
                }
            });
            self.gtk_window().add_action(&a);
        };
        add("open", |w| w.op_open(false));
        add("open-with", |w| w.op_open(true));
        let a = gio::SimpleAction::new("open-with-app", Some(glib::VariantTy::STRING));
        let weak = self.downgrade();
        a.connect_activate(move |_, id| {
            let (Some(w), Some(id)) = (Window::from_weak(&weak), id.and_then(|v| v.str().map(String::from))) else { return };
            let Some(app) = gio::AppInfo::all().into_iter().find(|a| a.id().as_deref() == Some(id.as_str())) else { return };
            let files: Vec<gio::File> = w.selection().iter().filter(|i| !i.is_dir()).map(|i| i.target()).collect();
            let ctx = WidgetExt::display(&w.gtk_window()).app_launch_context();
            if let Err(e) = app.launch(&files, Some(&ctx)) {
                w.toast(&tr!("Couldn't start {}: {}", app.display_name(), e.message()));
            }
        });
        self.gtk_window().add_action(&a);
        add("open-new-tab", |w| {
            for i in w.selection() {
                if i.is_dir() {
                    w.open_tab(i.target(), false);
                }
            }
        });
        add("copy", |w| w.op_clipboard(false));
        add("cut", |w| w.op_clipboard(true));
        add("paste", |w| w.op_paste(None));
        add("paste-into", |w| {
            let target = w.selection().into_iter().find(|i| i.is_dir()).map(|i| i.target());
            w.op_paste(target);
        });
        add("trash", |w| w.op_trash());
        add("delete", |w| w.op_delete());
        add("restore", |w| w.op_restore());
        add("empty-trash", |w| w.op_empty_trash());
        add("rename", |w| w.op_rename());
        add("duplicate", |w| w.op_duplicate());
        add("link", |w| w.op_link());
        add("new-folder", |w| w.op_new_folder());
        add("copy-path", |w| w.op_copy_path());
        add("open-terminal", |w| {
            if let Some(dir) = w.active_pane().and_then(|p| p.working_path()) {
                w.op_terminal(&dir);
            }
        });
        add("mount-image", |w| {
            for p in w.selection().into_iter().filter(is_disk_image).filter_map(|i| i.path()) {
                w.mount_image(p);
            }
        });
        // An AppImage's Open: runs it as it is, without installing (made
        // runnable first, as a download is not)
        add("run-appimage", |w| {
            for i in w.selection() {
                let Some(p) = i.path().filter(|_| !i.is_dir()) else { continue };
                if let Err(e) = run_appimage(&p) {
                    w.toast(&tr!("Couldn't start {}: {}", i.name(), e));
                }
            }
        });
        // Install (one font), Install All (several)
        add("install-fonts", |w| {
            let fonts: Vec<_> = w.selection().into_iter().filter(|i| !i.is_dir()).filter_map(|i| i.path()).filter(|p| tuck_core::fonts::is_font(p)).collect();
            if !fonts.is_empty() {
                w.install_fonts(fonts);
            }
        });
        add("run", |w| {
            if let Some(p) = w.selection().into_iter().find(|i| !i.is_dir()).and_then(|i| i.path()) {
                w.run_script(&p);
            }
        });
        add("open-terminal-here", |w| {
            if let Some(dir) = w.selection().into_iter().find(|i| i.is_dir()).and_then(|i| i.path()) {
                w.op_terminal(&dir);
            }
        });
        add("open-admin", |w| {
            if let Some(p) = w.active_pane() {
                w.op_open_admin(p.working_file());
            }
        });
        add("open-admin-here", |w| {
            if let Some(i) = w.selection().into_iter().find(|i| i.is_dir()) {
                w.op_open_admin(i.target());
            }
        });
        add("properties", |w| {
            let sel = w.selection();
            if sel.is_empty() {
                w.folder_properties();
            } else {
                crate::properties::show(&w.gtk_window().upcast(), &sel);
            }
        });
        add("folder-properties", |w| w.folder_properties());
        add("undo", |w| w.op_undo());
        add("redo", |w| w.op_redo());
        add("extract", |w| {
            for i in w.selection() {
                if let (Some(p), true) = (i.path(), looks_like_archive(&i)) {
                    w.extract_archive(p, None);
                }
            }
        });
        add("compress", |w| w.op_compress());
        add("install", |w| {
            if let Some(p) = w.selection().into_iter().find_map(|i| i.path().filter(|p| tuck_core::install::is_installable(p))) {
                w.install_file(p);
            }
        });

        add("move-to", |w| w.op_transfer_to(true));
        add("copy-to", |w| w.op_transfer_to(false));
        let a = gio::SimpleAction::new("service-action", Some(glib::VariantTy::UINT32));
        let weak = self.downgrade();
        a.connect_activate(move |_, v| {
            let (Some(w), Some(i)) = (Window::from_weak(&weak), v.and_then(|v| v.get::<u32>())) else { return };
            let cwd = w.active_pane().and_then(|p| p.working_path());
            if let Err(e) = crate::services_ui::run(i, &w.selection(), cwd.as_deref()) {
                w.toast(&e);
            }
        });
        self.gtk_window().add_action(&a);
        // New file: target is a template name, or "" for an empty file.
        let a = gio::SimpleAction::new("new-file", Some(glib::VariantTy::STRING));
        let weak = self.downgrade();
        a.connect_activate(move |_, v| {
            if let (Some(w), Some(t)) = (Window::from_weak(&weak), v.and_then(|v| v.get::<String>())) {
                w.op_new_file(&t);
            }
        });
        self.gtk_window().add_action(&a);
    }

    /// Move To… / Copy To…: pick a folder, then transfer like a drop.
    fn op_transfer_to(&self, moving: bool) {
        let files: Vec<gio::File> = self.selection().iter().map(|i| i.file()).collect();
        if files.is_empty() {
            return;
        }
        let dialog = gtk::FileDialog::builder()
            .title(if moving { t("Move To") } else { t("Copy To") })
            .accept_label(if moving { t("Move Here") } else { t("Copy Here") })
            .modal(true)
            .build();
        if let Some(loc) = self.active_pane().map(|p| p.location()) {
            dialog.set_initial_folder(Some(&loc));
        }
        let weak = self.downgrade();
        dialog.select_folder(Some(&self.gtk_window()), gio::Cancellable::NONE, move |res| {
            let (Some(w), Ok(dest)) = (Window::from_weak(&weak), res) else { return };
            let action = if moving { gdk::DragAction::MOVE } else { gdk::DragAction::COPY };
            w.handle_drop(files, dest, action);
        });
    }

    pub(crate) fn selection(&self) -> Vec<FileItem> {
        self.active_pane().map(|p| p.selected_items()).unwrap_or_default()
    }

    pub(crate) fn parent_widget(&self) -> gtk::Widget {
        self.gtk_window().upcast()
    }

    /// Local paths of the selection, or a toast explaining why not.
    pub(crate) fn selected_paths(&self) -> Option<Vec<PathBuf>> {
        let sel = self.selection();
        if sel.is_empty() {
            return None;
        }
        let paths: Vec<PathBuf> = sel.iter().filter_map(|i| i.path()).collect();
        if paths.len() != sel.len() {
            self.toast(t("This action isn't available for items in this location yet."));
            return None;
        }
        Some(paths)
    }

    fn current_dir(&self) -> Option<PathBuf> {
        let p = self.active_pane()?.working_path();
        if p.is_none() {
            self.toast(t("You can't create or paste items in this location."));
        }
        p
    }

    /// Select `paths` in the active pane if they live in its folder.
    pub(crate) fn select_results(&self, paths: &[PathBuf]) {
        if let Some(pane) = self.active_pane()
            && let Some(dir) = pane.path() {
                let mine: Vec<PathBuf> = paths.iter().filter(|p| p.parent() == Some(dir.as_path())).cloned().collect();
                pane.select_names(names_of(&mine));
            }
    }

    // ------------------------------------------------------------ opening

    fn op_open(&self, choose_app: bool) {
        let sel = self.selection();
        let (dirs, files): (Vec<_>, Vec<_>) = sel.into_iter().partition(|i| i.is_dir());
        if !choose_app {
            if let (Some(d), true) = (dirs.first(), files.is_empty()) {
                if let Some(p) = self.active_pane() {
                    p.navigate(d.target());
                }
                return;
            }
            for d in dirs {
                self.open_tab(d.target(), false);
            }
        }
        self.open_files(files, choose_app);
    }

    /// Open files with their default app (or ask which app). Archives are
    /// extracted instead, like a double-click on macOS, or open like
    /// folders when extracting is turned off; scripts run.
    pub(crate) fn open_files(&self, files: Vec<FileItem>, choose_app: bool) {
        // In a file picker, opening a file picks it.
        if let Some(pk) = self.picker() {
            pk.activated(self, files);
            return;
        }
        let window = self.gtk_window();
        let mut tunnels: Vec<gio::File> = Vec::new();
        for item in files {
            if !choose_app && crate::admin_ui::is_admin(&item.target()) {
                self.admin_open(&item);
                continue;
            }
            if !choose_app && let Some(p) = item.path() {
                use tuck_core::install::{self, FileType, appimage};
                // An AppImage that's already installed runs; others install.
                if install::file_type(&p) == FileType::AppImage && appimage::is_installed(&appimage::Dirs::user(), &p) {
                    if let Err(e) = gtk::gio::SubprocessLauncher::new(gtk::gio::SubprocessFlags::NONE).spawn(&[p.as_os_str()]) {
                        self.toast(&tr!("Couldn't start {}: {}", item.name(), e.message()));
                    }
                    continue;
                }
                if install::is_installable(&p) {
                    self.install_file(p);
                    continue;
                }
            }
            // A font shows its preview, with Install (as Windows' Font
            // Viewer); Open With still hands it to an app
            if !choose_app
                && !item.is_dir()
                && let Some(p) = item.path()
                && tuck_core::fonts::is_font(&p)
            {
                self.show_font(p);
                continue;
            }
            // A disc image (.iso) is mounted, shows among the drives and
            // opens; Open With still hands it to an app (an archive manager)
            if !choose_app
                && is_disk_image(&item)
                && let Some(p) = item.path()
            {
                self.mount_image(p);
                continue;
            }
            // A QEMU disk image (.qcow2) starts in QEMU; Open With still
            // hands it to an app (GNOME Boxes, virt-manager)
            if !choose_app
                && !item.is_dir()
                && let Some(p) = item.path()
                && tuck_core::qemu::format_of(&p).is_some()
            {
                self.run_qemu(&p);
                continue;
            }
            // A WireGuard configuration is added to Flamingo Settings' VPNs
            // (all of them at once, below); Open With still edits it
            if !choose_app
                && !item.is_dir()
                && let Some(p) = item.path()
                && tuck_core::wireguard::is_config_file(&p)
                && vpn_settings().is_some()
            {
                tunnels.push(gio::File::for_path(p));
                continue;
            }
            // A launcher (.desktop) starts its program, as from the app grid;
            // Open With still edits it
            if !choose_app
                && item.is_launcher()
                && let Some(p) = item.path()
            {
                self.launch_desktop(&p);
                continue;
            }
            // A script runs (in the terminal, ready to confirm) rather than
            // opening in an editor; Open With still edits it
            if !choose_app
                && let Some(p) = item.path()
                && is_script(&p)
            {
                self.run_script(&p);
                continue;
            }
            if !choose_app && looks_like_archive(&item)
                && let Some(p) = item.path() {
                    // (Preferences › General › Extract Opened Archives)
                    if crate::theme_ui::settings().extract_opened_archives {
                        self.extract_archive(p, None);
                    } else {
                        crate::archives_ui::open(self, p, None);
                    }
                    continue;
                }
            // A file here opens with its type's default app at once: through
            // the portal (GtkFileLauncher) a file's default is not used, and
            // its Open With asks until the same app was picked three times
            // (xdg-desktop-portal's open-uri.c, should_use_default_app)
            if !choose_app
                && item.path().is_some()
                && let Some(app) = gio::AppInfo::default_for_type(&item.content_type(), false)
            {
                let ctx = gtk::prelude::WidgetExt::display(&window).app_launch_context();
                match app.launch(&[item.target()], Some(&ctx)) {
                    Ok(()) => continue,
                    Err(e) => eprintln!("open: {} with {}: {e}", item.name(), app.name()),
                }
            }
            let launcher = gtk::FileLauncher::new(Some(&item.target()));
            launcher.set_always_ask(choose_app);
            let weak = self.downgrade();
            let name = item.name();
            launcher.launch(Some(&window), gio::Cancellable::NONE, move |res| {
                if let Err(e) = res {
                    if e.matches(gtk::DialogError::Dismissed) || e.matches(gtk::DialogError::Cancelled) {
                        return;
                    }
                    if let Some(w) = Window::from_weak(&weak) {
                        w.toast(&tr!("Couldn't open “{}”. No app is set to open this kind of file — try Open With.", name));
                    }
                }
            });
        }
        if !tunnels.is_empty()
            && let Some(app) = vpn_settings()
        {
            let ctx = gtk::prelude::WidgetExt::display(&window).app_launch_context();
            if let Err(e) = app.launch(&tunnels, Some(&ctx)) {
                self.toast(&tr!("Couldn't start {}: {}", app.name(), e.message()));
            }
        }
    }

    /// Mount a disc image as a drive of its own (UDisks's loop devices, as
    /// GNOME's Disk Image Mounter does: read-only, freed again when it is
    /// unmounted or ejected from the sidebar), then open it. One already
    /// mounted just opens.
    pub(crate) fn mount_image(&self, path: PathBuf) {
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let result = mount_image_at(&path).await;
            let Some(w) = Window::from_weak(&weak) else { return };
            match result {
                Ok(at) => {
                    if let Some(pane) = w.active_pane() {
                        pane.navigate(gio::File::for_path(&at));
                    }
                }
                Err(e) => w.toast(&tr!("Couldn't mount “{}”: {}", name_of(&path), e)),
            }
        });
    }

    /// Start a launcher's program (Type=Application) or open its address
    /// (Type=Link). One that is not executable has not been trusted yet (a
    /// downloaded file, say): asked first, as Nautilus and Dolphin do, and
    /// once allowed it is marked executable, so it is not asked again.
    pub(crate) fn launch_desktop(&self, path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let groups = tuck_core::servicemenu::parse_ini(&text);
        let Some(entry) = groups.get("Desktop Entry") else {
            self.toast(t("This launcher has no [Desktop Entry] section."));
            return;
        };
        let title = entry.get("Name").cloned().unwrap_or_else(|| name_of(path));
        let kind = entry.get("Type").map(String::as_str).unwrap_or("Application");
        let what = match kind {
            "Link" => entry.get("URL").cloned().unwrap_or_default(),
            _ => entry.get("Exec").cloned().unwrap_or_default(),
        };
        if what.is_empty() || !matches!(kind, "Application" | "Link") {
            self.toast(&tr!("“{}” has nothing to start.", title));
            return;
        }
        let trusted = std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o111 != 0);
        let weak = self.downgrade();
        let path = path.to_path_buf();
        let link = kind == "Link";
        let url = what.clone();
        let file = path.clone();
        let go = move |w: &Window| {
            if link {
                gtk::UriLauncher::new(&url).launch(Some(&w.gtk_window()), gio::Cancellable::NONE, |_| {});
                return;
            }
            // (GLib's own launcher: Exec's field codes, Path, Terminal and
            // the startup notice, as the app grid starts programs)
            let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::NONE);
            if let Err(e) = launcher.spawn(&[std::ffi::OsStr::new("gio"), std::ffi::OsStr::new("launch"), file.as_os_str()]) {
                w.toast(&tr!("Couldn't start it: {}", e.message()));
            }
        };
        if trusted {
            go(self);
            return;
        }
        let dialog = adw::AlertDialog::builder()
            .heading(tr!("Launch “{}”?", title))
            .body(tr!("This launcher is not trusted yet. Only launch it if you know where it came from. It runs:\n\n{}", what))
            .default_response("cancel")
            .close_response("cancel")
            .build();
        dialog.add_responses(&[("cancel", "_Cancel"), ("launch", t("_Trust and Launch"))]);
        dialog.set_response_appearance("launch", adw::ResponseAppearance::Suggested);
        let p2 = path.clone();
        dialog.connect_response(None, move |_, r| {
            if r != "launch" {
                return;
            }
            let Some(w) = Window::from_weak(&weak) else { return };
            // (trusted from now on: executable, as `chmod +x` would make it)
            if let Ok(m) = std::fs::metadata(&p2) {
                let mut perm = m.permissions();
                perm.set_mode(perm.mode() | ((perm.mode() & 0o444) >> 2));
                if let Err(e) = std::fs::set_permissions(&p2, perm) {
                    w.toast(&tr!("Couldn't mark it trusted: {}", e));
                }
            }
            go(&w);
        });
        dialog.present(Some(&self.parent_widget()));
    }

    fn op_terminal(&self, dir: &Path) {
        if let Some(cmd) = self.terminal_command(dir) {
            self.spawn_in(dir, &cmd);
        }
    }

    /// Run a script: the default terminal opens in its folder with the
    /// command typed in (`./build.sh`, `python3 ./tool.py`), for Enter.
    pub(crate) fn run_script(&self, path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else { return };
        let executable = std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o111 != 0);
        let line = tuck_core::terminal::script_command(&name.to_string_lossy(), executable, &file_head(path));
        if let Some(cmd) = self.terminal_command(dir) {
            // (in the user's own shell, its startup files read: their
            // prompt, aliases and PATH; another shell: a bash line first)
            let shell = std::env::var("SHELL").unwrap_or_default();
            let rc = glib::user_runtime_dir().join("flamingo-files").join("prefill");
            let wrote = tuck_core::terminal::prefill_files().into_iter().all(|(name, text)| {
                let p = rc.join(name);
                p.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::write(&p, text).is_ok()
            });
            let argv = tuck_core::terminal::prefilled_in(&shell, &rc)
                .filter(|_| wrote)
                .unwrap_or_else(|| tuck_core::terminal::prefilled(&line));
            let cmd = tuck_core::terminal::with_command(cmd, &argv);
            self.spawn_with(dir, &cmd, &[
                (tuck_core::terminal::PREFILL_VAR, line.as_str()),
                ("FLAMINGO_FILES_ZDOTDIR", std::env::var("ZDOTDIR").unwrap_or_default().as_str()),
            ]);
        }
    }

    fn spawn_in(&self, dir: &Path, cmd: &tuck_core::terminal::Command) {
        self.spawn_with(dir, cmd, &[]);
    }

    fn spawn_with(&self, dir: &Path, cmd: &tuck_core::terminal::Command, env: &[(&str, &str)]) {
        let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::NONE);
        launcher.set_cwd(dir);
        // A terminal starts as one opened from the desktop would, not with
        // what this app was started with: the systemd service's marks (a
        // terminal reading INVOCATION_ID and JOURNAL_STREAM takes itself for
        // a service), our desktop file's, and a shell's own (SHLVL, the
        // prompt's session) from the shell this app was started from.
        for v in [
            "INVOCATION_ID", "JOURNAL_STREAM", "SYSTEMD_EXEC_PID", "MANAGERPID", "MANAGERPIDFDID", "MEMORY_PRESSURE_WATCH",
            "MEMORY_PRESSURE_WRITE", "GIO_LAUNCHED_DESKTOP_FILE", "GIO_LAUNCHED_DESKTOP_FILE_PID", "SHLVL", "STARSHIP_SESSION_KEY",
            "STARSHIP_SHELL", "TUCK_ACTIONS", "TUCK_DEBUG_KEYS",
        ] {
            launcher.unsetenv(v);
        }
        for (k, v) in env {
            if v.is_empty() {
                launcher.unsetenv(k);
            } else {
                launcher.setenv(k, v, true);
            }
        }
        let mut argv: Vec<&std::ffi::OsStr> = vec![cmd.program.as_ref()];
        argv.extend(cmd.args.iter().map(|a| std::ffi::OsStr::new(a.as_str())));
        if let Err(e) = launcher.spawn(&argv) {
            self.toast(&tr!("Couldn't start {}: {}", cmd.program, e.message()));
        }
    }

    /// The default terminal, opening in `dir` (a toast when there is none).
    fn terminal_command(&self, dir: &Path) -> Option<tuck_core::terminal::Command> {
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok();
        let env_term = std::env::var("TERMINAL").ok();
        // the default terminal (xdg-terminals.list, which Flamingo's
        // Settings › Apps › Default Apps › Terminal writes): each ID's program
        let apps = gio::AppInfo::all();
        let chosen: Vec<String> = tuck_core::terminal::list_files(desktop.as_deref())
            .iter()
            .filter_map(|f| std::fs::read_to_string(f).ok())
            .flat_map(|t| tuck_core::terminal::list_ids(&t))
            .filter_map(|id| apps.iter().find(|a| a.id().as_deref() == Some(id.as_str())).map(|a| a.executable().to_string_lossy().into_owned()))
            // (a Flatpak's program is `flatpak`, which can't be given the
            // folder: those fall through to the next)
            .filter(|e| !e.is_empty() && !e.ends_with("flatpak"))
            .collect();
        let cmd = tuck_core::terminal::command_for(dir, env_term.as_deref(), &chosen, desktop.as_deref(), &tuck_core::terminal::on_path);
        if cmd.is_none() {
            self.toast(t("No terminal app was found. Install one (for example GNOME Console or Konsole)."));
        }
        cmd
    }

    // ---------------------------------------------------------- clipboard

    fn op_clipboard(&self, cut: bool) {
        let sel = self.selection();
        if sel.is_empty() || self.active_pane().is_some_and(|p| p.in_trash()) {
            return;
        }
        let files: Vec<gio::File> = sel.iter().map(|i| i.target()).collect();
        let uris: Vec<String> = files.iter().map(|f| f.uri().to_string()).collect();
        let paths: Vec<String> = files.iter().map(|f| f.path().map(|p| p.display().to_string()).unwrap_or_else(|| f.uri().to_string())).collect();
        // Several formats so Nautilus, Dolphin, Thunar and editors all understand it.
        let gnome = format!("{}\n{}", if cut { "cut" } else { "copy" }, uris.join("\n"));
        let uri_list = format!("{}\r\n", uris.join("\r\n"));
        let providers = [
            gdk::ContentProvider::for_value(&gdk::FileList::from_array(&files).to_value()),
            gdk::ContentProvider::for_bytes("x-special/gnome-copied-files", &glib::Bytes::from_owned(gnome.into_bytes())),
            gdk::ContentProvider::for_bytes("text/uri-list", &glib::Bytes::from_owned(uri_list.into_bytes())),
            gdk::ContentProvider::for_bytes("application/x-kde-cutselection", &glib::Bytes::from_static(if cut { b"1" } else { b"0" })),
            gdk::ContentProvider::for_bytes("text/plain;charset=utf-8", &glib::Bytes::from_owned(paths.join("\n").into_bytes())),
        ];
        self.gtk_window().clipboard().set_content(Some(&gdk::ContentProvider::new_union(&providers))).ok();
        crate::pane::set_cut(if cut { uris.clone() } else { Vec::new() });
        let what = if cut { t("Cut") } else { t("Copied") };
        self.toast(&tr!("{} {}. Paste with Ctrl+V.", what, count(sel.len())));
    }

    fn op_paste(&self, into: Option<gio::File>) {
        let admin = into.clone().filter(crate::admin_ui::is_admin).or_else(|| if into.is_none() { self.admin_dir() } else { None });
        if let Some(dest) = admin {
            self.paste_through_gio(dest);
            return;
        }
        let dest = match into.and_then(|f| f.path()) {
            Some(d) => d,
            None => match self.current_dir() {
                Some(d) => d,
                None => return,
            },
        };
        let cb = self.gtk_window().clipboard();
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let parsed = read_clipboard_files(&cb).await;
            if std::env::var_os("TUCK_DEBUG_TIMING").is_some() {
                eprintln!("paste: formats={} local={} parsed={:?}", cb.formats().to_str(), cb.is_local(), parsed.as_ref().map(|(f, c)| (f.len(), *c)));
            }
            let Some(w) = Window::from_weak(&weak) else { return };
            let Some((files, cut)) = parsed else {
                // A picture copied in a browser or a chat, or a screenshot
                // (as Nautilus pastes them)
                match read_clipboard_image(&cb).await {
                    Some((bytes, ext)) => w.paste_image(bytes, ext, dest),
                    None => w.toast(t("There's nothing to paste. Copy or cut some files first.")),
                }
                return;
            };
            // (copied out of an administrator's folder)
            if files.iter().any(crate::admin_ui::is_admin) {
                w.paste_files(files, cut, gio::File::for_path(&dest), cb.clone());
                return;
            }
            let paths: Vec<PathBuf> = files.iter().filter_map(|f| f.path()).collect();
            if paths.len() != files.len() {
                w.toast(t("Some copied items aren't local files and can't be pasted yet."));
            }
            if paths.is_empty() {
                return;
            }
            let mode = if cut { Mode::Move } else { Mode::Copy };
            let cb2 = cb.clone();
            w.start_transfer(mode, paths, dest, move || {
                if cut {
                    // Cut items have moved; don't paste them twice.
                    cb2.set_content(None::<&gdk::ContentProvider>).ok();
                    crate::pane::set_cut(Vec::new());
                }
            });
        });
    }

    /// Paste into an administrator's folder (crate::admin_ui)
    fn paste_through_gio(&self, dest: gio::File) {
        let cb = self.gtk_window().clipboard();
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let parsed = read_clipboard_files(&cb).await;
            let Some(w) = Window::from_weak(&weak) else { return };
            match parsed {
                Some((files, cut)) if !files.is_empty() => w.paste_files(files, cut, dest, cb),
                _ => w.toast(t("There's nothing to paste. Copy or cut some files first.")),
            }
        });
    }

    fn paste_files(&self, files: Vec<gio::File>, cut: bool, dest: gio::File, cb: gdk::Clipboard) {
        self.admin_transfer(if cut { Mode::Move } else { Mode::Copy }, files, dest, move || {
            if cut {
                // Cut items have moved; don't paste them twice.
                cb.set_content(None::<&gdk::ContentProvider>).ok();
                crate::pane::set_cut(Vec::new());
            }
        });
    }

    /// Web addresses dropped from a browser, each saved into `dest` as a
    /// file (tuck_core::webdrop), in the background with the other jobs.
    pub(crate) fn download_dropped(&self, uris: Vec<String>, dest: PathBuf) {
        let weak = self.downgrade();
        let title = tr!("Saving {} to “{}”", count(uris.len()), name_of(&dest));
        self.jobs().run(
            &self.parent_widget(),
            &title,
            move |obs, cancel| {
                let (mut made, mut errors) = (Vec::new(), Vec::new());
                for u in &uris {
                    if cancel.is_cancelled() {
                        break;
                    }
                    match tuck_core::webdrop::fetch(u, &dest, obs, cancel) {
                        Ok(p) => made.push(p),
                        Err(e) if cancel.is_cancelled() => drop(e),
                        Err(e) => errors.push(e),
                    }
                }
                (made, errors)
            },
            move |(made, errors): (Vec<PathBuf>, Vec<String>)| {
                let Some(w) = Window::from_weak(&weak) else { return };
                if !made.is_empty() {
                    record(Action::Created(made.clone()));
                    if made.len() == 1 {
                        w.toast_undo(&tr!("Saved “{}”", name_of(&made[0])));
                    }
                    w.select_results(&made);
                }
                if let Some(e) = errors.first() {
                    w.toast(&if errors.len() > 1 { tr!("{} (and {} more)", e, errors.len() - 1) } else { e.clone() });
                }
            },
        );
    }

    /// A picture dropped from a browser as the picture itself (no address
    /// came with it), as a new file in `dest`.
    pub(crate) fn drop_image(&self, bytes: glib::Bytes, ext: &'static str, dest: PathBuf) {
        self.save_image(bytes, ext, dest, t("Dropped Image"), t("Saved"));
    }

    /// A copied picture, as a new file in `dest`.
    fn paste_image(&self, bytes: glib::Bytes, ext: &'static str, dest: PathBuf) {
        self.save_image(bytes, ext, dest, t("Pasted Image"), t("Pasted"));
    }

    fn save_image(&self, bytes: glib::Bytes, ext: &'static str, dest: PathBuf, base: &'static str, verb: &'static str) {
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let made = gio::spawn_blocking(move || {
                let path = ops::create_file(&dest, &names::unique_name(&dest, &format!("{base}.{ext}"), &|_| false), None).map_err(|e| e.to_string())?;
                std::fs::write(&path, &bytes).map_err(|e| {
                    let _ = std::fs::remove_file(&path);
                    e.to_string()
                })?;
                Ok::<PathBuf, String>(path)
            })
            .await;
            let Some(w) = Window::from_weak(&weak) else { return };
            match made {
                Ok(Ok(path)) => {
                    record(Action::Created(vec![path.clone()]));
                    w.toast_undo(&tr!("{} “{}”", verb, name_of(&path)));
                    w.select_results(&[path]);
                }
                Ok(Err(e)) => w.toast(&tr!("The image couldn't be saved: {}", e)),
                Err(_) => w.toast(t("The image couldn't be saved.")),
            }
        });
    }

    /// Copy or move in the background, then select the results.
    pub(crate) fn start_transfer(&self, mode: Mode, sources: Vec<PathBuf>, dest: PathBuf, on_success: impl FnOnce() + 'static) {
        let verb = if mode == Mode::Copy { t("Copying") } else { t("Moving") };
        let title = tr!("{} {} to “{}”", verb, count(sources.len()), name_of(&dest));
        let weak = self.downgrade();
        let d = dest.clone();
        // Journal the destination so a crash can't leave hidden partial files.
        let journal = ops::journal::file();
        ops::journal::add(&journal, &dest);
        let jd = dest.clone();
        // (their icons fly into the File Operations button as it shows: crate::flyin)
        self.jobs().fly_next(crate::flyin::icons_of(&sources));
        self.jobs().run(
            &self.parent_widget(),
            &title,
            move |obs, cancel| ops::transfer(mode, &sources, &d, obs, cancel),
            move |report| {
                ops::journal::remove(&ops::journal::file(), &jd);
                let created: Vec<PathBuf> = report.done.iter().map(|(_, d)| d.clone()).collect();
                // (the folders shown as they are now, whatever their monitors said)
                let moved: Vec<PathBuf> =
                    if mode == Mode::Move { report.done.iter().map(|(s, _)| s.clone()).collect() } else { Vec::new() };
                Window::sync_changed(&created, &moved);
                let Some(w) = Window::from_weak(&weak) else { return };
                if !report.done.is_empty() {
                    record(Action::Transferred { mode, pairs: report.done });
                    w.select_results(&created);
                }
                if report.errors.is_empty() && !report.cancelled {
                    on_success();
                }
                let what = if mode == Mode::Copy { t("Copied") } else { t("Moved") };
                if report.cancelled {
                    w.toast(&tr!("{} was cancelled. {} finished; nothing was left half-done.", verb, count(created.len())));
                } else if !created.is_empty() && report.errors.is_empty() {
                    w.toast_undo(&tr!("{} {} to “{}”", what, count(created.len()), name_of(&dest)));
                }
                let title = if mode == Mode::Copy { t("Some Items Couldn't Be Copied") } else { t("Some Items Couldn't Be Moved") };
                crate::dialogs::show_errors(&w.parent_widget(), title, &report.errors);
            },
        );
    }

    // -------------------------------------------------------------- trash

    fn op_trash(&self) {
        if self.active_pane().is_some_and(|p| p.in_trash()) {
            self.op_delete();
            return;
        }
        if let Some(sel) = self.admin_selection() {
            self.admin_delete(sel);
            return;
        }
        let Some(paths) = self.selected_paths() else { return };
        let weak = self.downgrade();
        let title = tr!("Moving {} to the Trash", count(paths.len()));
        self.jobs().run(
            &self.parent_widget(),
            &title,
            move |_, cancel| {
                let t = trash();
                let mut done: Vec<TrashedItem> = Vec::new();
                let mut failed: Vec<(PathBuf, OpError)> = Vec::new();
                for p in &paths {
                    if cancel.is_cancelled() {
                        break;
                    }
                    match t.trash(p) {
                        Ok(i) => done.push(i),
                        Err(e) => failed.push((p.clone(), e)),
                    }
                }
                (done, failed)
            },
            move |(done, failed)| {
                let gone: Vec<PathBuf> = done.iter().map(|i| i.original.clone()).collect();
                Window::sync_changed(&[], &gone);
                let Some(w) = Window::from_weak(&weak) else { return };
                if !done.is_empty() {
                    let n = done.len();
                    record(Action::Trashed(done));
                    w.toast_undo(&tr!("Moved {} to the Trash", count(n)));
                }
                if failed.is_empty() {
                    return;
                }
                // Some drives have no trash: offer permanent deletion instead.
                let no_trash: Vec<PathBuf> = failed.iter().filter(|(_, e)| e.hint.contains("delete it permanently")).map(|(p, _)| p.clone()).collect();
                let other: Vec<OpError> = failed.iter().filter(|(_, e)| !e.hint.contains("delete it permanently")).map(|(_, e)| e.clone()).collect();
                crate::dialogs::show_errors(&w.parent_widget(), t("Some Items Couldn't Be Moved to the Trash"), &other);
                if !no_trash.is_empty() {
                    let weak = w.downgrade();
                    glib::MainContext::default().spawn_local(async move {
                        let Some(w) = Window::from_weak(&weak) else { return };
                        let body = tr!("{} can't be moved to the trash because the drive doesn't support it. Delete permanently instead? This can't be undone.", match no_trash.as_slice() {
                                [one] => format!("“{}”", name_of(one)),
                                many => count(many.len()),
                            });
                        if crate::dialogs::confirm(&w.parent_widget(), t("Delete Permanently?"), &body, t("_Delete Permanently")).await {
                            w.run_delete(no_trash);
                        }
                    });
                }
            },
        );
    }

    fn op_delete(&self) {
        let pane = self.active_pane();
        if pane.as_ref().is_some_and(|p| p.in_trash()) {
            // In the trash: purge the selected trashed items.
            let sel = self.selection();
            let items: Vec<(PathBuf, Option<String>)> = sel.iter().filter_map(|i| i.trash_info()).collect();
            if items.is_empty() {
                return;
            }
            let names: Vec<String> = sel.iter().map(|i| i.name()).collect();
            let weak = self.downgrade();
            glib::MainContext::default().spawn_local(async move {
                let Some(w) = Window::from_weak(&weak) else { return };
                if !crate::dialogs::confirm_delete(&w.parent_widget(), &names).await {
                    return;
                }
                let weak = w.downgrade();
                w.jobs().run(
                    &w.parent_widget(),
                    t("Deleting from the Trash"),
                    move |_, _| {
                        let t = trash();
                        items
                            .iter()
                            .filter_map(|(orig, date)| t.find(orig, date.as_deref()))
                            .filter_map(|i| t.purge(&i).err())
                            .collect::<Vec<_>>()
                    },
                    move |errors| {
                        if let Some(w) = Window::from_weak(&weak) {
                            crate::dialogs::show_errors(&w.parent_widget(), t("Some Items Couldn't Be Deleted"), &errors);
                        }
                    },
                );
            });
            return;
        }
        if let Some(sel) = self.admin_selection() {
            self.admin_delete(sel);
            return;
        }
        let Some(paths) = self.selected_paths() else { return };
        let names: Vec<String> = paths.iter().map(|p| name_of(p)).collect();
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let Some(w) = Window::from_weak(&weak) else { return };
            if crate::dialogs::confirm_delete(&w.parent_widget(), &names).await {
                w.run_delete(paths);
            }
        });
    }

    fn run_delete(&self, paths: Vec<PathBuf>) {
        let weak = self.downgrade();
        let title = tr!("Deleting {}", count(paths.len()));
        self.jobs().run(
            &self.parent_widget(),
            &title,
            move |obs, cancel| ops::delete(&paths, obs, cancel),
            move |report| {
                let gone: Vec<PathBuf> = report.done.iter().map(|(p, _)| p.clone()).collect();
                Window::sync_changed(&[], &gone);
                let Some(w) = Window::from_weak(&weak) else { return };
                if !report.done.is_empty() && report.errors.is_empty() {
                    w.toast(&tr!("Deleted {} permanently", count(report.done.len())));
                }
                crate::dialogs::show_errors(&w.parent_widget(), t("Some Items Couldn't Be Deleted"), &report.errors);
            },
        );
    }

    fn op_restore(&self) {
        let infos: Vec<(PathBuf, Option<String>)> = self.selection().iter().filter_map(|i| i.trash_info()).collect();
        if infos.is_empty() {
            return;
        }
        let weak = self.downgrade();
        self.jobs().run(
            &self.parent_widget(),
            t("Restoring from the Trash"),
            move |_, _| {
                let t = trash();
                let mut restored = Vec::new();
                let mut errors = Vec::new();
                for (orig, date) in infos {
                    match t.find(&orig, date.as_deref()) {
                        Some(item) => match t.restore(&item) {
                            Ok(p) => restored.push(p),
                            Err(e) => errors.push(e),
                        },
                        None => errors.push(OpError::new(&orig, tr!("“{}” is no longer in the trash.", name_of(&orig)), tuck_core::i18n::t("It may have been restored or deleted already."))),
                    }
                }
                (restored, errors)
            },
            move |(restored, errors): (Vec<PathBuf>, Vec<OpError>)| {
                Window::sync_changed(&restored, &[]);
                let Some(w) = Window::from_weak(&weak) else { return };
                if let [one] = restored.as_slice() {
                    w.toast(&tr!("Restored “{}” to {}", name_of(one), one.parent().map(|p| tuck_core::paths::display(p, &tuck_core::paths::home())).unwrap_or_default()));
                } else if !restored.is_empty() {
                    w.toast(&tr!("Restored {}", count(restored.len())));
                }
                crate::dialogs::show_errors(&w.parent_widget(), t("Some Items Couldn't Be Restored"), &errors);
            },
        );
    }

    fn op_empty_trash(&self) {
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let Some(w) = Window::from_weak(&weak) else { return };
            let n = trash().list().len();
            if n == 0 {
                w.toast(t("The trash is already empty."));
                return;
            }
            let ok = crate::dialogs::confirm(
                &w.parent_widget(),
                t("Empty the Trash?"),
                &tr!("All {} in the trash will be deleted permanently. This can't be undone.", count(n)),
                t("_Empty Trash"),
            )
            .await;
            if !ok {
                return;
            }
            let weak = w.downgrade();
            w.jobs().run(
                &w.parent_widget(),
                t("Emptying the Trash"),
                move |_, cancel| {
                    let t = trash();
                    let mut errors = Vec::new();
                    for item in t.list() {
                        if cancel.is_cancelled() {
                            break;
                        }
                        if let Err(e) = t.purge(&item) {
                            errors.push(e);
                        }
                    }
                    errors
                },
                move |errors| {
                    if let Some(w) = Window::from_weak(&weak) {
                        if errors.is_empty() {
                            w.toast(t("The trash is empty"));
                        }
                        crate::dialogs::show_errors(&w.parent_widget(), t("Some Items Couldn't Be Deleted"), &errors);
                    }
                },
            );
        });
    }

    // ------------------------------------------------------------- rename

    fn op_rename(&self) {
        if let Some(sel) = self.admin_selection() {
            self.admin_rename(sel);
            return;
        }
        let Some(paths) = self.selected_paths() else { return };
        let sel = self.selection();
        let weak = self.downgrade();
        if paths.len() == 1 {
            let path = paths[0].clone();
            let is_dir = sel[0].is_dir();
            let current = name_of(&path);
            glib::MainContext::default().spawn_local(async move {
                let Some(w) = Window::from_weak(&weak) else { return };
                let parent = path.parent().unwrap_or(Path::new("/")).to_path_buf();
                let cur = current.clone();
                let validate = move |n: &str| {
                    let taken = n != cur && n.to_lowercase() != cur.to_lowercase() && parent.join(n).symlink_metadata().is_ok();
                    taken.then(|| tr!("An item named “{}” already exists here.", n))
                };
                let Some(new) = crate::dialogs::ask_name(&w.parent_widget(), t("Rename"), "_Rename", &current, is_dir, false, validate).await else { return };
                match ops::rename(&path, &new) {
                    Ok(to) => {
                        tuck_core::hiddenset::moved(&path, &to);
                        record(Action::Renamed(vec![(path, to.clone())]));
                        w.select_results(&[to]);
                    }
                    Err(e) => crate::dialogs::show_errors(&w.parent_widget(), t("Couldn't Rename"), &[e]),
                }
            });
        } else {
            let current: Vec<String> = paths.iter().map(|p| name_of(p)).collect();
            glib::MainContext::default().spawn_local(async move {
                let Some(w) = Window::from_weak(&weak) else { return };
                let Some(new) = crate::dialogs::ask_batch_rename(&w.parent_widget(), current).await else { return };
                let items: Vec<(PathBuf, String)> = paths.into_iter().zip(new).collect();
                match ops::rename_many(&items) {
                    Ok(done) => {
                        let finals: Vec<PathBuf> = done.iter().map(|(_, n)| n.clone()).collect();
                        record(Action::Renamed(done));
                        w.select_results(&finals);
                        w.toast_undo(&tr!("Renamed {}", count(finals.len())));
                    }
                    Err(e) => crate::dialogs::show_errors(&w.parent_widget(), t("Couldn't Rename"), &[e]),
                }
            });
        }
    }

    // ------------------------------------------------------------- create

    fn op_duplicate(&self) {
        if let Some(sel) = self.admin_selection() {
            if let Some(dir) = sel[0].file().parent() {
                self.admin_transfer(Mode::Copy, sel.iter().map(|i| i.file()).collect(), dir, || {});
            }
            return;
        }
        let Some(paths) = self.selected_paths() else { return };
        // Each item is duplicated beside itself.
        let Some(dir) = paths[0].parent().map(Path::to_path_buf) else { return };
        if paths.iter().any(|p| p.parent() != Some(dir.as_path())) {
            return;
        }
        self.start_transfer(Mode::Copy, paths, dir, || {});
    }

    fn op_link(&self) {
        if let (Some(sel), Some(dir)) = (self.admin_selection(), self.admin_dir()) {
            self.admin_link(sel.iter().map(|i| i.file()).collect(), dir);
            return;
        }
        let Some(paths) = self.selected_paths() else { return };
        let Some(dir) = self.current_dir() else { return };
        let mut made = Vec::new();
        let mut errors = Vec::new();
        for p in &paths {
            let name = names::unique_name(&dir, &tr!("Link to {}", name_of(p)), &|_| false);
            match ops::create_link(p, &dir, &name) {
                Ok(l) => made.push(l),
                Err(e) => errors.push(e),
            }
        }
        if !made.is_empty() {
            self.select_results(&made);
            record(Action::Created(made));
        }
        crate::dialogs::show_errors(&self.parent_widget(), t("Couldn't Create Link"), &errors);
    }

    fn op_new_folder(&self) {
        if let Some(dir) = self.admin_dir() {
            self.admin_create(dir, true, t("New Folder").into(), None);
            return;
        }
        let Some(dir) = self.current_dir() else { return };
        if !self.active_pane().is_some_and(|p| p.is_writable()) {
            self.toast(t("You don't have permission to create items in this folder."));
            return;
        }
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let Some(w) = Window::from_weak(&weak) else { return };
            let initial = names::unique_name(&dir, t("New Folder"), &|_| false);
            let d = dir.clone();
            let validate = move |n: &str| d.join(n).symlink_metadata().is_ok().then(|| tr!("An item named “{}” already exists here.", n));
            let Some(name) = crate::dialogs::ask_name(&w.parent_widget(), t("New Folder"), "_Create", &initial, true, true, validate).await else { return };
            match ops::create_folder(&dir, &name) {
                Ok(p) => {
                    w.select_results(std::slice::from_ref(&p));
                    record(Action::Created(vec![p]));
                }
                Err(e) => crate::dialogs::show_errors(&w.parent_widget(), t("Couldn't Create Folder"), &[e]),
            }
        });
    }

    fn op_new_file(&self, template: &str) {
        let tpl = (!template.is_empty())
            .then(|| UserDirs::load().get(UserDir::Templates).map(|t| t.join(template)))
            .flatten();
        let base = if template.is_empty() { t("New File").to_string() } else { template.to_string() };
        if let Some(dir) = self.admin_dir() {
            self.admin_create(dir, false, base, tpl);
            return;
        }
        let Some(dir) = self.current_dir() else { return };
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let Some(w) = Window::from_weak(&weak) else { return };
            let initial = names::unique_name(&dir, &base, &|_| false);
            let d = dir.clone();
            let validate = move |n: &str| d.join(n).symlink_metadata().is_ok().then(|| tr!("An item named “{}” already exists here.", n));
            let Some(name) = crate::dialogs::ask_name(&w.parent_widget(), t("New Document"), "_Create", &initial, false, true, validate).await else { return };
            match ops::create_file(&dir, &name, tpl.as_deref()) {
                Ok(p) => {
                    w.select_results(std::slice::from_ref(&p));
                    record(Action::Created(vec![p]));
                }
                Err(e) => crate::dialogs::show_errors(&w.parent_widget(), t("Couldn't Create Document"), &[e]),
            }
        });
    }

    fn op_copy_path(&self) {
        let sel = self.selection();
        let files: Vec<gio::File> = if sel.is_empty() {
            self.active_pane().map(|p| vec![p.location()]).unwrap_or_default()
        } else {
            sel.iter().map(|i| i.target()).collect()
        };
        let text: Vec<String> = files.iter().map(crate::address::full).collect();
        self.gtk_window().clipboard().set_text(&text.join("\n"));
        self.toast(if text.len() == 1 { t("Copied the path") } else { t("Copied the paths") });
    }

    fn folder_properties(&self) {
        let Some(pane) = self.active_pane() else { return };
        let loc = pane.location();
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let info = loc.query_info_future(crate::item::ATTRS, gio::FileQueryInfoFlags::NONE, glib::Priority::DEFAULT).await;
            let (Some(w), Ok(info)) = (Window::from_weak(&weak), info) else { return };
            let item = FileItem::from_info(loc, info);
            crate::properties::show(&w.gtk_window().upcast(), &[item]);
        });
    }

    // ------------------------------------------------------------ archives

    /// Extract next to the archive, asking for a password only if needed.
    pub(crate) fn extract_archive(&self, archive: PathBuf, password: Option<String>) {
        use tuck_core::archive::{self, ArchiveError, Limits};
        let name = name_of(&archive);
        let weak = self.downgrade();
        let a = archive.clone();
        let pw = password.clone();
        self.jobs().run(
            &self.parent_widget(),
            &tr!("Extracting “{}”", name),
            move |obs, cancel| archive::extract(&a, pw.as_deref(), Limits::default(), obs, cancel),
            move |result| {
                let Some(w) = Window::from_weak(&weak) else { return };
                match result {
                    Ok(done) => {
                        w.select_results(std::slice::from_ref(&done.path));
                        let mut text = tr!("Extracted “{}”", name_of(&done.path));
                        if done.skipped_links > 0 {
                            text.push_str(&tuck_core::i18n::tn(" · 1 unsafe link left out", " · {} unsafe links left out", done.skipped_links as u64));
                        }
                        record(Action::Created(vec![done.path]));
                        w.toast_undo(&text);
                    }
                    Err(e @ (ArchiveError::NeedPassword | ArchiveError::WrongPassword)) => {
                        let wrong = e == ArchiveError::WrongPassword;
                        let weak = w.downgrade();
                        glib::MainContext::default().spawn_local(async move {
                            let Some(w) = Window::from_weak(&weak) else { return };
                            if let Some(pw) = crate::dialogs::ask_password(&w.parent_widget(), &name, wrong).await {
                                w.extract_archive(archive, Some(pw));
                            }
                        });
                    }
                    Err(ArchiveError::Cancelled) => w.toast(t("Extraction cancelled. Nothing was left behind.")),
                    Err(e) => {
                        let err = OpError { path: archive.clone(), message: e.message(&name), hint: e.hint() };
                        crate::dialogs::show_errors(&w.parent_widget(), t("Couldn't Extract"), &[err]);
                    }
                }
            },
        );
    }

    fn op_compress(&self) {
        let Some(paths) = self.selected_paths() else { return };
        let Some(dir) = paths[0].parent().map(Path::to_path_buf) else { return };
        let base = match paths.as_slice() {
            [one] => {
                let n = name_of(one);
                if one.is_dir() { n } else { names::split_ext(&n).0.to_string() }
            }
            _ => t("Archive").to_string(),
        };
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let Some(w) = Window::from_weak(&weak) else { return };
            let Some(choice) = crate::dialogs::ask_compress(&w.parent_widget(), &base, dir.clone()).await else { return };
            let weak = w.downgrade();
            let title = tr!("Adding {} to an archive", count(paths.len()));
            let name = choice.name.clone();
            w.jobs().run(
                &w.parent_widget(),
                &title,
                move |obs, cancel| {
                    // (the folder inside: the archive's name without its extension)
                    let folder = choice.in_folder.then(|| {
                        let n = &choice.name;
                        n.strip_suffix(choice.format.extension()).filter(|s| !s.is_empty()).unwrap_or(n).to_string()
                    });
                    let o = tuck_core::archive::CompressOptions { password: choice.password.clone(), level: choice.level, folder };
                    let made = tuck_core::archive::compress_with(&paths, &dir, &choice.name, choice.format, &o, obs, cancel)?;
                    // (the originals to the Trash only once the archive is whole)
                    let mut trashed = Vec::new();
                    let mut failed = Vec::new();
                    if choice.trash_originals {
                        let t = trash();
                        for p in &paths {
                            match t.trash(p) {
                                Ok(i) => trashed.push(i),
                                Err(e) => failed.push(e),
                            }
                        }
                    }
                    Ok((made, trashed, failed))
                },
                move |result| {
                    let Some(w) = Window::from_weak(&weak) else { return };
                    match result {
                        Ok((p, trashed, failed)) => {
                            if !trashed.is_empty() {
                                let gone: Vec<PathBuf> = trashed.iter().map(|i| i.original.clone()).collect();
                                Window::sync_changed(&[], &gone);
                            }
                            w.select_results(std::slice::from_ref(&p));
                            // (Undo puts the originals back first, then a second
                            // Undo removes the archive)
                            let made = name_of(&p);
                            record(Action::Created(vec![p]));
                            if trashed.is_empty() {
                                w.toast_undo(&tr!("Created “{}”", made));
                            } else {
                                record(Action::Trashed(trashed));
                                w.toast_undo(&tr!("Created “{}” and moved the originals to the Trash", made));
                            }
                            if !failed.is_empty() {
                                crate::dialogs::show_errors(&w.parent_widget(), t("Some Originals Couldn't Be Moved to the Trash"), &failed);
                            }
                        }
                        Err(tuck_core::archive::ArchiveError::Cancelled) => w.toast(t("Archive cancelled. Nothing was left behind.")),
                        Err(e) => {
                            let err = OpError { path: PathBuf::from(&name), message: e.message(&name), hint: e.hint() };
                            crate::dialogs::show_errors(&w.parent_widget(), t("Couldn't Create the Archive"), &[err]);
                        }
                    }
                },
            );
        });
    }

    // --------------------------------------------------------------- drop

    pub(crate) fn handle_drop(&self, files: Vec<gio::File>, target: gio::File, action: gdk::DragAction) {
        if self.admin_drop(&files, &target, action) {
            return;
        }
        let Some(dest) = target.path() else {
            self.toast(t("Items can't be dropped here."));
            return;
        };
        // (a picture or a link dragged out of a web browser: its address,
        // saved here as a file)
        let (web, files): (Vec<gio::File>, Vec<gio::File>) =
            files.into_iter().partition(|f| f.path().is_none() && tuck_core::webdrop::is_web(&f.uri()));
        if !web.is_empty() {
            self.download_dropped(web.iter().map(|f| f.uri().to_string()).collect(), dest.clone());
            if files.is_empty() {
                return;
            }
        }
        let paths: Vec<PathBuf> = files.iter().filter_map(|f| f.path()).collect();
        if paths.len() != files.len() {
            self.toast(t("Some dropped items aren't local files and were skipped."));
        }
        if paths.is_empty() {
            return;
        }
        if action == gdk::DragAction::LINK {
            let mut made = Vec::new();
            let mut errors = Vec::new();
            for p in &paths {
                let name = names::unique_name(&dest, &name_of(p), &|_| false);
                match ops::create_link(p, &dest, &name) {
                    Ok(l) => made.push(l),
                    Err(e) => errors.push(e),
                }
            }
            if !made.is_empty() {
                self.select_results(&made);
                record(Action::Created(made));
            }
            crate::dialogs::show_errors(&self.parent_widget(), t("Couldn't Create Links"), &errors);
            return;
        }
        let mode = if action == gdk::DragAction::MOVE { Mode::Move } else { Mode::Copy };
        self.start_transfer(mode, paths, dest, || {});
    }

    // --------------------------------------------------------------- undo

    fn op_undo(&self) {
        let Some(action) = HISTORY.with(|h| h.borrow_mut().pop()) else {
            self.toast(t("There's nothing to undo."));
            return;
        };
        let label = action.label();
        let weak = self.downgrade();
        self.jobs().run(
            &self.parent_widget(),
            &tr!("Undoing {}", label),
            move |_, _| undo::reverse(&action, &trash()),
            move |result| {
                let Some(w) = Window::from_weak(&weak) else { return };
                match result {
                    Ok(r) => {
                        if let Some(inv) = r.inverse {
                            HISTORY.with(|h| h.borrow_mut().push_redo(inv));
                        }
                        w.select_results(&r.restored);
                        w.toast(&tr!("Undid {}", label));
                    }
                    Err(errors) => crate::dialogs::show_errors(&w.parent_widget(), &tr!("Couldn't Fully Undo {}", label), &errors),
                }
            },
        );
    }
}

impl Window {
    fn op_redo(&self) {
        let Some(action) = HISTORY.with(|h| h.borrow_mut().pop_redo()) else {
            self.toast(t("There's nothing to redo."));
            return;
        };
        let weak = self.downgrade();
        self.jobs().run(
            &self.parent_widget(),
            t("Redoing"),
            move |_, _| undo::reverse(&action, &trash()),
            move |result| {
                let Some(w) = Window::from_weak(&weak) else { return };
                match result {
                    Ok(r) => {
                        if let Some(inv) = r.inverse {
                            let label = inv.label();
                            HISTORY.with(|h| h.borrow_mut().push_keep_redo(inv));
                            w.toast(&tr!("Redid {}", label));
                        }
                        w.select_results(&r.restored);
                    }
                    Err(errors) => crate::dialogs::show_errors(&w.parent_widget(), t("Couldn't Fully Redo"), &errors),
                }
            },
        );
    }
}

/// Files on the clipboard and whether they were cut. Understands GNOME,
/// KDE and plain uri-list clipboards.
async fn read_clipboard_files(cb: &gdk::Clipboard) -> Option<(Vec<gio::File>, bool)> {
    let formats = cb.formats();
    if formats.contain_mime_type("x-special/gnome-copied-files")
        && let Some(text) = read_mime(cb, "x-special/gnome-copied-files").await {
            let mut lines = text.lines();
            let cut = lines.next().map(str::trim) == Some("cut");
            let files: Vec<gio::File> = lines.filter(|l| !l.trim().is_empty()).map(|l| gio::File::for_uri(l.trim())).collect();
            if !files.is_empty() {
                return Some((files, cut));
            }
        }
    let cut = if formats.contain_mime_type("application/x-kde-cutselection") {
        read_mime(cb, "application/x-kde-cutselection").await.is_some_and(|t| t.trim() == "1")
    } else {
        false
    };
    if formats.contains_type(gdk::FileList::static_type())
        && let Ok(v) = cb.read_value_future(gdk::FileList::static_type(), glib::Priority::DEFAULT).await
            && let Ok(list) = v.get::<gdk::FileList>() {
                let files = list.files();
                if !files.is_empty() {
                    return Some((files, cut));
                }
            }
    if formats.contain_mime_type("text/uri-list")
        && let Some(text) = read_mime(cb, "text/uri-list").await {
            let files: Vec<gio::File> = text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(gio::File::for_uri)
                .collect();
            if !files.is_empty() {
                return Some((files, cut));
            }
        }
    None
}

/// The pictures a drop or the clipboard can carry, by type, and their
/// extensions (PNG first: browsers offer it beside others they convert to)
pub(crate) const IMAGE_KINDS: &[(&str, &str)] =
    &[("image/png", "png"), ("image/jpeg", "jpg"), ("image/webp", "webp"), ("image/gif", "gif"), ("image/svg+xml", "svg"), ("image/avif", "avif"), ("image/tiff", "tiff"), ("image/bmp", "bmp")];

/// A picture on the clipboard and its extension, as it is there (PNG first:
/// browsers offer it beside others they convert to).
async fn read_clipboard_image(cb: &gdk::Clipboard) -> Option<(glib::Bytes, &'static str)> {
    let formats = cb.formats();
    for (mime, ext) in IMAGE_KINDS {
        if formats.contain_mime_type(mime)
            && let Some(b) = read_bytes(cb, mime).await
            && !b.is_empty()
        {
            return Some((glib::Bytes::from_owned(b), ext));
        }
    }
    None
}

async fn read_mime(cb: &gdk::Clipboard, mime: &str) -> Option<String> {
    String::from_utf8(read_bytes(cb, mime).await?).ok()
}

async fn read_bytes(cb: &gdk::Clipboard, mime: &str) -> Option<Vec<u8>> {
    let (stream, _) = cb.read_future(&[mime], glib::Priority::DEFAULT).await.ok()?;
    let mut out = Vec::new();
    loop {
        let bytes = stream.read_bytes_future(65536, glib::Priority::DEFAULT).await.ok()?;
        if bytes.is_empty() {
            break;
        }
        out.extend_from_slice(&bytes);
    }
    Some(out)
}


/// Is this item an archive that a double-click should extract? Decided by
/// content (magic bytes), so renamed archives work and .docx files don't.
/// A file's first bytes (for `#!`).
fn file_head(p: &Path) -> Vec<u8> {
    use std::io::Read;
    let mut buf = vec![0; 256];
    let n = std::fs::File::open(p).and_then(|mut f| f.read(&mut buf)).unwrap_or(0);
    buf.truncate(n);
    buf
}

impl Window {
    /// A QEMU disk image started as a machine of its own (tuck_core::qemu):
    /// what QEMU says when it does not start (no QEMU, the image in use by
    /// another one) is shown
    pub(crate) fn run_qemu(&self, p: &Path) {
        if let Err(e) = start_qemu(p, Some(self.downgrade())) {
            self.toast(&e);
        }
    }
}

/// Flamingo Settings, when it is installed and takes VPN configurations
/// (an older one's menu entry takes no files: it would open without them)
fn vpn_settings() -> Option<gio::AppInfo> {
    use tuck_core::wireguard;
    let app = gio::AppInfo::all().into_iter().find(|a| a.id().is_some_and(|id| id == wireguard::SETTINGS_ID))?;
    (app.supports_files() && app.supported_types().iter().any(|t| t == wireguard::MIME)).then_some(app)
}

/// Starts a QEMU disk image in QEMU. With a window, QEMU's last word is
/// shown there when it ends in an error.
pub(crate) fn start_qemu(p: &Path, window: Option<std::rc::Weak<crate::window::Inner>>) -> Result<(), String> {
    use tuck_core::qemu;
    let name = name_of(p);
    let format = qemu::format_of(p).ok_or_else(|| tr!("“{}” isn't a QEMU disk image", name))?;
    let Some(prog) = qemu::find_program() else {
        return Err(tr!("Couldn't start “{}”: {} isn't installed", name, qemu::program()));
    };
    let mut argv: Vec<std::ffi::OsString> = vec![prog.into_os_string()];
    argv.extend(qemu::args(p, format, qemu::Machine::here(), std::env::consts::ARCH).into_iter().map(Into::into));
    let argv: Vec<&std::ffi::OsStr> = argv.iter().map(|a| a.as_os_str()).collect();
    let launcher = gtk::gio::SubprocessLauncher::new(gtk::gio::SubprocessFlags::STDERR_PIPE);
    if let Some(dir) = p.parent() {
        launcher.set_cwd(dir);
    }
    let child = launcher.spawn(&argv).map_err(|e| tr!("Couldn't start “{}”: {}", name, e.message()))?;
    let c = child.clone();
    child.communicate_utf8_async(None, gtk::gio::Cancellable::NONE, move |res| {
        let Ok((_, err)) = res else { return };
        if c.is_successful() {
            return;
        }
        let said = err.map(|e| e.to_string()).unwrap_or_default();
        let last = said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
        eprintln!("qemu: {name}: {said}");
        if let Some(w) = window.as_ref().and_then(Window::from_weak)
            && !last.is_empty()
        {
            // (QEMU's own words end with what went wrong: «…: Failed to get "write" lock»)
            w.toast(&tr!("“{}” stopped: {}", name, last.rsplit(": ").next().unwrap_or(&last).trim()));
        }
    });
    Ok(())
}

/// Starts an AppImage where it is, made runnable first (a download is not)
pub(crate) fn run_appimage(p: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perm = std::fs::metadata(p)?.permissions();
    if perm.mode() & 0o100 == 0 {
        // (runnable by whoever may read it)
        perm.set_mode(perm.mode() | 0o100 | ((perm.mode() & 0o044) >> 2));
        std::fs::set_permissions(p, perm)?;
    }
    let launcher = gtk::gio::SubprocessLauncher::new(gtk::gio::SubprocessFlags::NONE);
    if let Some(dir) = p.parent() {
        launcher.set_cwd(dir);
    }
    launcher.spawn(&[p.as_os_str()]).map(|_| ()).map_err(|e| std::io::Error::other(e.message().to_string()))
}

/// A script to run (see `tuck_core::terminal::is_script`).
pub fn is_script(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !p.is_file() {
        return false;
    }
    let head = file_head(p);
    // (and a file with no extension that is a program or marked executable)
    let executable = std::fs::metadata(p).is_ok_and(|m| m.permissions().mode() & 0o111 != 0);
    tuck_core::terminal::is_script(&name, &head) || tuck_core::terminal::is_program(&name, &head, executable)
}

pub fn looks_like_archive(item: &FileItem) -> bool {
    use tuck_core::archive;
    let Some(p) = item.path() else { return false };
    if item.is_dir() {
        return false;
    }
    archive::is_extractable(&p, archive::detect(&p).ok().flatten())
}

/// A disc image Flamingo Files mounts when opened (ISO 9660 / UDF)
pub(crate) fn is_disk_image(item: &FileItem) -> bool {
    if item.is_dir() {
        return false;
    }
    let ct = item.content_type();
    item.name().to_ascii_lowercase().ends_with(".iso")
        || matches!(ct.as_str(), "application/x-cd-image" | "application/vnd.efi.iso" | "application/x-iso9660-image")
}

/// Runs a program and gives back what it printed, or what it said went wrong
async fn output_of(args: &[&str]) -> Result<String, String> {
    let argv: Vec<&std::ffi::OsStr> = args.iter().map(std::ffi::OsStr::new).collect();
    let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_MERGE);
    launcher.setenv("LC_ALL", "C.UTF-8", true);
    let p = launcher.spawn(&argv).map_err(|e| e.message().to_string())?;
    let (out, _) = p.communicate_utf8_future(None).await.map_err(|e| e.message().to_string())?;
    let out = out.map(|s| s.to_string()).unwrap_or_default();
    if p.is_successful() {
        Ok(out)
    } else {
        let msg = out.lines().rfind(|l| !l.trim().is_empty()).unwrap_or(t("it failed")).trim().to_string();
        // (UDisks's own words, without its D-Bus prefix)
        Err(msg.split_once("GDBus.Error:").map(|(_, r)| r.split_once(": ").map(|(_, m)| m).unwrap_or(r).to_string()).unwrap_or(msg))
    }
}

/// The loop device a file is already set up on (/sys/block/loopN/loop/backing_file)
fn loop_of(path: &std::path::Path) -> Option<String> {
    let real = std::fs::canonicalize(path).ok()?;
    std::fs::read_dir("/sys/block").ok()?.flatten().find_map(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        let back = std::fs::read_to_string(e.path().join("loop/backing_file")).ok()?;
        (name.starts_with("loop") && std::path::Path::new(back.trim()) == real).then(|| format!("/dev/{name}"))
    })
}

/// Where a device (or one of its partitions) is mounted
fn mount_point_of(dev: &str) -> Option<PathBuf> {
    let table = std::fs::read_to_string("/proc/self/mounts").ok()?;
    table.lines().find_map(|l| {
        let mut f = l.split(' ');
        let d = f.next()?;
        let at = f.next()?;
        (d == dev || d.strip_prefix(dev).is_some_and(|r| r.starts_with('p'))).then(|| PathBuf::from(at.replace("\\040", " ")))
    })
}

/// The loop device freed again once its file system is unmounted (the
/// kernel's autoclear). Set only once it is mounted: set before, the
/// device was freed as soon as UDisks closed it after probing it, and the
/// mount found nothing there ("not a mountable filesystem": 2026-12-14)
async fn autoclear(dev: &str) {
    let obj = format!("/org/freedesktop/UDisks2/block_devices/{}", dev.trim_start_matches("/dev/"));
    if let Ok(bus) = gio::bus_get_future(gio::BusType::System).await {
        let params = glib::Variant::tuple_from_iter([true.to_variant(), glib::VariantDict::new(None).end()]);
        let _ = bus
            .call_future(Some("org.freedesktop.UDisks2"), &obj, "org.freedesktop.UDisks2.Loop", "SetAutoclear",
                         Some(&params), None, gio::DBusCallFlags::NONE, 10_000)
            .await;
    }
}

async fn mount_image_at(path: &std::path::Path) -> Result<PathBuf, String> {
    let file = path.to_string_lossy().into_owned();
    let dev = match loop_of(path) {
        Some(d) => d,
        None => {
            let out = output_of(&["udisksctl", "loop-setup", "--read-only", "--file", &file]).await?;
            // "Mapped file X as /dev/loop0."
            out.split_whitespace()
                .rfind(|w| w.starts_with("/dev/loop"))
                .map(|w| w.trim_end_matches('.').to_string())
                .ok_or_else(|| tr!("UDisks said: {}", out.trim()))?
        }
    };
    if let Some(at) = mount_point_of(&dev) {
        return Ok(at);
    }
    // the image's file system, or (a disk image with partitions) the first
    // of them that mounts. A loop device just set up is not yet probed: its
    // file system unknown to UDisks, it is "not a mountable filesystem" for
    // a moment, so it is tried again for a few seconds (2026-12-14)
    let mut last = String::new();
    for _ in 0..24 {
        let name = dev.trim_start_matches("/dev/").to_string();
        let mut candidates = vec![dev.clone()];
        if let Ok(rd) = std::fs::read_dir(format!("/sys/block/{name}")) {
            let mut parts: Vec<String> = rd
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with(&format!("{name}p")))
                .map(|n| format!("/dev/{n}"))
                .collect();
            parts.sort();
            candidates.extend(parts);
        }
        for d in &candidates {
            match output_of(&["udisksctl", "mount", "--block-device", d]).await {
                Ok(out) => {
                    autoclear(&dev).await;
                    // "Mounted /dev/loop0 at /run/media/user/LABEL"
                    if let Some((_, at)) = out.trim().split_once(" at ") {
                        return Ok(PathBuf::from(at.trim().trim_end_matches('.')));
                    }
                    if let Some(at) = mount_point_of(d) {
                        return Ok(at);
                    }
                }
                Err(e) if e.contains("AlreadyMounted") || e.contains("already mounted") => {
                    if let Some(at) = mount_point_of(d) {
                        return Ok(at);
                    }
                }
                Err(e) => last = e,
            }
        }
        glib::timeout_future(std::time::Duration::from_millis(250)).await;
    }
    Err(if last.is_empty() { t("it has no file system UDisks can mount").into() } else { last })
}
