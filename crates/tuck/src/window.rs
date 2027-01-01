// SPDX-License-Identifier: GPL-3.0-or-later
//! Main window: sidebar, header (navigation, breadcrumbs, view controls),
//! tabs with optional split view, and the information panel.

use tuck_core::i18n::t;
use tuck_core::tr;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use tuck_core::settings::{FolderViews, Session, TabState, ViewMode, save_json};
use tuck_core::sort::SortKey;

use crate::breadcrumb::Breadcrumb;
use crate::info::InfoPanel;
use crate::jobs::Jobs;
use crate::item::FileItem;
use crate::pane::{Pane, PaneEvent, folder_title};
use crate::sidebar::Sidebar;

pub struct Tab {
    page: adw::TabPage,
    paned: gtk::Paned,
    left: Pane,
    right: RefCell<Option<Pane>>,
    right_active: Cell<bool>,
}

impl Tab {
    fn active(&self) -> Pane {
        if self.right_active.get()
            && let Some(r) = self.right.borrow().as_ref() {
                return r.clone();
            }
        self.left.clone()
    }

    fn state(&self) -> TabState {
        // (an administrator's folder comes back as the plain folder: opening
        // the app should not ask for a password)
        let path = |p: &Pane| {
            let loc = p.location();
            if crate::admin_ui::is_admin(&loc) { crate::admin_ui::disk_path(&loc) } else { p.path().unwrap_or_else(|| loc.uri().as_str().into()) }
        };
        TabState {
            left: path(&self.left),
            right: self.right.borrow().as_ref().map(path),
            right_active: self.right_active.get(),
        }
    }
}

pub struct Inner {
    /// The breakpoint that hides the sidebar, and the width the files'
    /// side needs beside it
    narrow: adw::Breakpoint,
    content_need: Rc<Cell<i32>>,
    window: adw::ApplicationWindow,
    toasts: adw::ToastOverlay,
    outer: adw::OverlaySplitView,
    info_split: adw::OverlaySplitView,
    tab_view: adw::TabView,
    sidebar: Sidebar,
    info: InfoPanel,
    breadcrumb: Breadcrumb,
    back: gtk::Button,
    forward: gtk::Button,
    up: gtk::Button,
    view_button: adw::SplitButton,
    split_button: gtk::ToggleButton,
    info_button: gtk::ToggleButton,
    tabs: RefCell<Vec<Rc<Tab>>>,
    closed: RefCell<Vec<TabState>>,
    folder_views: Rc<RefCell<FolderViews>>,
    syncing: Cell<bool>,
    jobs: Jobs,
    quicklook: RefCell<Option<crate::quicklook::QuickLook>>,
    terminal: crate::terminal_ui::TerminalPanel,
    select_bar: gtk::Revealer,
    select_count: gtk::Label,
    search: crate::searchbar::SearchBar,
    search_gen: Cell<u64>,
    search_cancel: RefCell<tuck_core::ops::Cancel>,
    /// Set when this window is a file picker for another app.
    picker: RefCell<Option<Rc<crate::picker::Picker>>>,
    picker_bar: gtk::Revealer,
    picker_float: gtk::Label,
    sidebar_title: adw::WindowTitle,
    /// Nautilus's network address bar, at the bottom of Network
    network_bar: gtk::Box,
    /// Shown over an administrator's folder (crate::admin_ui)
    admin_banner: adw::Banner,
    network_entry: gtk::Entry,
    network_connect: gtk::Button,
}

#[derive(Clone)]
pub struct Window(Rc<Inner>);

const SIDEBAR_MIN: f64 = 180.0;
const SIDEBAR_DEFAULT: f64 = 240.0;
const SIDEBAR_MAX: f64 = 420.0;
const INFO_MIN: f64 = 220.0;
const INFO_DEFAULT: f64 = 280.0;
const INFO_MAX: f64 = 520.0;

thread_local! {
    /// Open windows. GTK owns the widgets; this keeps our state alive until
    /// the window closes.
    static WINDOWS: RefCell<Vec<Window>> = const { RefCell::new(Vec::new()) };
}

impl Window {
    pub fn new(app: &adw::Application, folder_views: Rc<RefCell<FolderViews>>) -> Self {
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .default_width(1180)
            .default_height(760)
            .width_request(360)
            .height_request(360)
            .title(t("Files"))
            .build();

        // ---- sidebar column
        let sidebar = Sidebar::new();
        // Nautilus's sidebar header: Search on the left, "Files", the main
        // menu on the right (copies in the content's header stand in while
        // the sidebar is hidden)
        let sidebar_title = adw::WindowTitle::new(t("Files"), "");
        let sidebar_header = adw::HeaderBar::builder()
            .show_end_title_buttons(false)
            .title_widget(&sidebar_title)
            .build();
        let sidebar_tv = adw::ToolbarView::new();
        sidebar_tv.add_top_bar(&sidebar_header);
        sidebar_tv.set_content(Some(&sidebar.widget()));

        // ---- header bar
        let back = icon_button("tuck-back-symbolic", t("Back (Alt+Left)"), "win.back");
        let forward = icon_button("tuck-forward-symbolic", t("Forward (Alt+Right)"), "win.forward");
        let up = icon_button("tuck-up-symbolic", t("Enclosing Folder (Alt+Up)"), "win.up");
        // (no Enclosing Folder button, as in Nautilus: Alt+Up still goes up;
        // back and forward are the header bar's flat buttons)
        let nav = gtk::Box::builder().spacing(6).css_classes(["nav-buttons"]).build();
        nav.append(&back);
        nav.append(&forward);
        let sidebar_toggle = gtk::ToggleButton::builder()
            .icon_name("tuck-sidebar-symbolic")
            .tooltip_text(t("Show Sidebar (F9)"))
            .build();
        sidebar_toggle.update_property(&[gtk::accessible::Property::Label(t("Show Sidebar"))]);

        let breadcrumb = Breadcrumb::new();

        // Nautilus's view controls: a split button whose main part goes to
        // the next layout (icons, compact, list, columns; its icon and
        // tooltip are the layout it goes to, as Nautilus's), and whose arrow
        // opens the view options (the sort order)
        let view_button = adw::SplitButton::builder()
            .icon_name("tuck-details-symbolic")
            .tooltip_text(t("List View"))
            .dropdown_tooltip(t("View Options"))
            .action_name("win.view-toggle")
            .popover(&view_popover())
            .valign(gtk::Align::Center)
            .build();
        let split_button = gtk::ToggleButton::builder()
            .icon_name("tuck-split-symbolic")
            .tooltip_text(t("Split View (F3)"))
            .action_name("win.split")
            .build();
        split_button.update_property(&[gtk::accessible::Property::Label(t("Split View"))]);
        let info_button = gtk::ToggleButton::builder()
            .icon_name("tuck-info-symbolic")
            .tooltip_text(t("Information Panel (F11)"))
            .build();
        info_button.update_property(&[gtk::accessible::Property::Label(t("Information Panel"))]);
        let menu_button = || {
            let m = gtk::MenuButton::builder()
                .icon_name("tuck-menu-symbolic")
                .menu_model(&main_menu())
                .tooltip_text(t("Main Menu (F10)"))
                .primary(true)
                .build();
            m.update_property(&[gtk::accessible::Property::Label(t("Main Menu"))]);
            m
        };
        let menu = menu_button();
        let menu_alt = menu_button();
        sidebar_header.pack_end(&menu);

        let jobs = Jobs::new();
        let middle = gtk::Box::builder().spacing(8).hexpand(true).build();
        middle.append(&breadcrumb.widget());
        // The whole header is one row, so the path bar fills the room
        // between the buttons, flush with them, as Nautilus's (a header
        // bar's title is kept centred; here it has nothing to centre
        // against). The window's buttons at the end are part of the row.
        let row = gtk::Box::builder().spacing(6).hexpand(true).build();
        row.append(&sidebar_toggle);
        row.append(&nav);
        row.append(&middle);
        let header = adw::HeaderBar::builder().title_widget(&row).show_end_title_buttons(false).build();

        // ---- tabs + info
        let tab_view = adw::TabView::new();
        let tab_bar = adw::TabBar::builder().view(&tab_view).autohide(true).build();
        tab_bar.setup_extra_drop_target(
            gdk::DragAction::COPY | gdk::DragAction::MOVE,
            &[gdk::FileList::static_type()],
        );
        let new_tab = icon_button("tuck-new-tab-symbolic", t("New Tab (Ctrl+T)"), "win.new-tab");
        new_tab.add_css_class("flat");
        tab_bar.set_end_action_widget(Some(&new_tab));
        let info = InfoPanel::new();
        // Terminal below the files (F4), resizable.
        let terminal = crate::terminal_ui::TerminalPanel::new();
        let files_and_term = gtk::Paned::builder()
            .orientation(gtk::Orientation::Vertical)
            .start_child(&tab_view)
            .end_child(&terminal.widget())
            .resize_start_child(true)
            .resize_end_child(false)
            .shrink_end_child(false)
            .wide_handle(false)
            .build();
        // Drag the information panel's left edge to resize it, as the sidebar.
        let info_box = gtk::Overlay::builder().child(&info.widget()).build();
        let info_handle = gtk::Box::builder()
            .width_request(8)
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Fill)
            .css_classes(["sidebar-resize", "info-resize"])
            .cursor(&gdk::Cursor::from_name("col-resize", None).expect("cursor"))
            .tooltip_text(t("Drag to resize, double-click to reset"))
            .build();
        info_box.add_overlay(&info_handle);
        // A file picker's selection floats over the view's bottom-right
        // corner (Nautilus's floating bar)
        let picker_float = gtk::Label::builder()
            .halign(gtk::Align::End)
            .valign(gtk::Align::End)
            .margin_end(6)
            .margin_bottom(6)
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .visible(false)
            .can_target(false)
            .css_classes(["floating-bar"])
            .build();
        let view_overlay = gtk::Overlay::builder().child(&files_and_term).build();
        view_overlay.add_overlay(&picker_float);
        let info_split = adw::OverlaySplitView::builder()
            .sidebar_position(gtk::PackType::End)
            .sidebar(&info_box)
            .content(&view_overlay)
            .min_sidebar_width(INFO_DEFAULT)
            .max_sidebar_width(INFO_DEFAULT)
            .sidebar_width_fraction(1.0)
            .show_sidebar(true)
            .build();
        info_split.add_css_class("info-split");

        let search = crate::searchbar::SearchBar::new();
        let search_toggle = || {
            let b = gtk::ToggleButton::builder().icon_name("tuck-search-symbolic").tooltip_text(t("Search (Ctrl+F)")).build();
            b.update_property(&[gtk::accessible::Property::Label(t("Search"))]);
            search.revealer.bind_property("reveal-child", &b, "active").bidirectional().sync_create().build();
            b
        };
        let search_button = search_toggle();
        let search_alt = search_toggle();
        sidebar_header.pack_start(&search_button);
        for w in [search_alt.upcast_ref::<gtk::Widget>(), &jobs.widget(), view_button.upcast_ref(), split_button.upcast_ref(), info_button.upcast_ref(), menu_alt.upcast_ref()] {
            row.append(w);
        }
        row.append(&gtk::WindowControls::new(gtk::PackType::End));
        let content_tv = adw::ToolbarView::new();
        content_tv.add_top_bar(&header);
        content_tv.add_top_bar(&search.revealer);
        content_tv.add_top_bar(&tab_bar);
        content_tv.set_content(Some(&info_split));
        // Selection mode: actions for the picked items along the bottom.
        let select_count = gtk::Label::builder().label(t("Nothing selected")).css_classes(["heading"]).build();
        let bar = gtk::ActionBar::new();
        bar.set_center_widget(Some(&select_count));
        bar.pack_start(&gtk::Button::builder().label(t("Select All")).action_name("win.select-all").build());
        for (icon, tip, action) in [
            ("tuck-trash-symbolic", t("Move to Trash"), "win.trash"),
            ("tuck-open-folder-symbolic", t("Move To…"), "win.move-to"),
            ("tuck-documents-symbolic", t("Copy To…"), "win.copy-to"),
        ] {
            let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).action_name(action).build();
            b.update_property(&[gtk::accessible::Property::Label(tip)]);
            bar.pack_end(&b);
        }
        let done = gtk::Button::builder().label(t("Done")).css_classes(["suggested-action"]).action_name("win.selection-mode").build();
        bar.pack_end(&done);
        let select_bar = gtk::Revealer::builder().child(&bar).transition_type(gtk::RevealerTransitionType::SlideUp).build();
        content_tv.add_bottom_bar(&select_bar);
        let picker_bar = gtk::Revealer::new();
        content_tv.add_bottom_bar(&picker_bar);
        let (network_bar, network_entry, network_connect) = network_address_bar();
        content_tv.add_bottom_bar(&network_bar);
        let admin_banner = adw::Banner::new(t("Opened as the administrator. Changes here can affect the whole system."));
        content_tv.add_top_bar(&admin_banner);
        // A narrow window's bottom bar (Nautilus's): back and forward, and
        // the view's buttons, moved here from the header (`narrow` below)
        let narrow_bar = gtk::ActionBar::builder().visible(false).css_classes(["narrow-bar"]).build();
        content_tv.add_bottom_bar(&narrow_bar);

        // Drag the sidebar's right edge to resize it.
        let sidebar_box = gtk::Overlay::builder().child(&sidebar_tv).build();
        let resize_handle = gtk::Box::builder()
            .width_request(8)
            .halign(gtk::Align::End)
            .valign(gtk::Align::Fill)
            .css_classes(["sidebar-resize"])
            .cursor(&gdk::Cursor::from_name("col-resize", None).expect("cursor"))
            .tooltip_text(t("Drag to resize, double-click to reset"))
            .build();
        sidebar_box.add_overlay(&resize_handle);
        let outer = adw::OverlaySplitView::builder()
            .sidebar(&sidebar_box)
            .content(&content_tv)
            .min_sidebar_width(SIDEBAR_DEFAULT)
            .max_sidebar_width(SIDEBAR_DEFAULT)
            .sidebar_width_fraction(1.0)
            .build();
        outer
            .bind_property("show-sidebar", &sidebar_toggle, "active")
            .bidirectional()
            .sync_create()
            .build();
        // (the sidebar's button only while it is hidden, as in Nautilus: F9
        // or a narrow window)
        for w in [search_alt.upcast_ref::<gtk::Widget>(), menu_alt.upcast_ref(), sidebar_toggle.upcast_ref()] {
            outer.bind_property("show-sidebar", w, "visible").invert_boolean().sync_create().build();
        }
        info_split
            .bind_property("show-sidebar", &info_button, "active")
            .bidirectional()
            .sync_create()
            .build();

        let toasts = adw::ToastOverlay::new();
        let tab_bar_for_drop = tab_bar.clone();
        toasts.set_child(Some(&outer));
        // (over everything: a transfer's files flying into the File
        // Operations button, crate::flyin)
        let fly = crate::flyin::FlyLayer::new();
        let fly_overlay = gtk::Overlay::builder().child(&toasts).build();
        fly_overlay.add_overlay(&fly.widget());
        jobs.set_fly_layer(fly);
        window.set_content(Some(&fly_overlay));

        let medium = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            1000.0,
            adw::LengthUnit::Sp,
        ));
        medium.add_setter(&info_split, "collapsed", Some(&true.to_value()));
        medium.add_setter(&info_split, "show-sidebar", Some(&false.to_value()));
        window.add_breakpoint(medium);
        // (a window applies one breakpoint: the last added that matches, so
        // the narrower one comes last, and does the medium one's work too)
        // Narrow windows hide the sidebar, as Nautilus's (its button then
        // brings it back over the files). Where: once the sidebar and the
        // header's buttons no longer fit side by side (`update_narrow`).
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            720.0,
            adw::LengthUnit::Sp,
        ));
        narrow.add_setter(&outer, "collapsed", Some(&true.to_value()));
        narrow.add_setter(&outer, "show-sidebar", Some(&false.to_value()));
        narrow.add_setter(&info_split, "collapsed", Some(&true.to_value()));
        narrow.add_setter(&info_split, "show-sidebar", Some(&false.to_value()));
        narrow.add_setter(&narrow_bar, "visible", Some(&true.to_value()));
        // (the buttons move between the header and the bottom bar: back and
        // forward at its start, the view's at its end, as Nautilus's)
        {
            let (row, nav, sidebar_toggle, bar) = (row.clone(), nav.clone(), sidebar_toggle.clone(), narrow_bar.clone());
            let jobs_w = jobs.widget();
            let moved: Vec<gtk::Widget> = vec![view_button.clone().upcast(), split_button.clone().upcast(), info_button.clone().upcast()];
            let m2 = moved.clone();
            let (row2, nav2, bar2) = (row.clone(), nav.clone(), bar.clone());
            narrow.connect_apply(move |_| {
                row2.remove(&nav2);
                bar2.pack_start(&nav2);
                for w in m2.iter().rev() {
                    row2.remove(w);
                    bar2.pack_end(w);
                }
            });
            narrow.connect_unapply(move |_| {
                bar.remove(&nav);
                row.insert_child_after(&nav, Some(&sidebar_toggle));
                let mut after = jobs_w.clone();
                for w in &moved {
                    bar.remove(w);
                    row.insert_child_after(w, Some(&after));
                    after = w.clone();
                }
            });
        }
        window.add_breakpoint(narrow.clone());

        // The narrowest the window may get: the header's buttons all fit,
        // also those shown only while the sidebar is hidden (counted as
        // the info button's width each), so none is ever cut off. The
        // path bar keeps room for a folder's name.
        middle.set_width_request(160);
        let content_need = Rc::new(Cell::new(0));
        {
            let (header, alts, info_b, need_cell) = (header.clone(), [search_alt.clone().upcast::<gtk::Widget>(), menu_alt.clone().upcast(), sidebar_toggle.clone().upcast()], info_button.clone(), content_need.clone());
            window.connect_map(move |w| {
                let hidden = alts.iter().filter(|a| !a.is_visible()).count() as i32;
                let each = info_b.measure(gtk::Orientation::Horizontal, -1).0 + 6;
                let need = header.measure(gtk::Orientation::Horizontal, -1).0 + hidden * each;
                w.set_width_request(need.max(360));
                // (the header beside the sidebar has those buttons hidden)
                need_cell.set(need - alts.len() as i32 * each);
                if let Some(win) = WINDOWS.with(|l| l.borrow().iter().find(|x| x.0.window.upcast_ref::<gtk::Window>() == w.upcast_ref::<gtk::Window>()).cloned()) {
                    win.update_narrow();
                }
            });
        }

        let win = Window(Rc::new(Inner {
            narrow,
            content_need,
            window,
            toasts,
            outer,
            info_split,
            tab_view,
            sidebar,
            info,
            breadcrumb,
            back,
            forward,
            up,
            view_button,
            split_button,
            info_button,
            tabs: RefCell::new(Vec::new()),
            closed: RefCell::new(Vec::new()),
            folder_views,
            syncing: Cell::new(false),
            jobs,
            quicklook: RefCell::new(None),
            terminal,
            select_bar,
            select_count,
            search,
            search_gen: Cell::new(0),
            search_cancel: RefCell::new(tuck_core::ops::Cancel::new()),
            picker: RefCell::new(None),
            picker_bar,
            picker_float,
            sidebar_title,
            network_bar,
            admin_banner,
            network_entry,
            network_connect,
        }));
        // Dropping files on a tab puts them in that tab's folder.
        let weak = win.downgrade();
        tab_bar_for_drop.connect_extra_drag_drop(move |bar, page, value| {
            let Some(w) = Window::from_weak(&weak) else { return false };
            let Ok(list) = value.get::<gdk::FileList>() else { return false };
            let Some(tab) = w.0.tabs.borrow().iter().find(|t| &t.page == page).cloned() else { return false };
            let action = bar.extra_drag_preferred_action();
            let action = if action.is_empty() { gdk::DragAction::COPY } else { action };
            w.handle_drop(list.files(), tab.active().location(), action);
            true
        });
        let weak = win.downgrade();
        win.0.terminal.connect_dir_changed(move |dir| {
            // `cd` in the terminal moves the file view along.
            let Some(w) = Window::from_weak(&weak) else { return };
            if let Some(p) = w.active_pane()
                && p.location().path().as_deref() != Some(dir.as_path()) {
                    p.navigate(gio::File::for_path(dir));
                }
        });
        let weak = win.downgrade();
        win.0.search.connect_changed(move || {
            if let Some(w) = Window::from_weak(&weak) {
                w.run_search();
            }
        });
        let weak = win.downgrade();
        win.0.search.connect_stop(move || {
            if let Some(w) = Window::from_weak(&weak) {
                w.close_search();
            }
        });
        let weak = win.downgrade();
        win.0.search.revealer.connect_reveal_child_notify(move |r| {
            if let Some(w) = Window::from_weak(&weak) {
                if r.reveals_child() {
                    w.0.search.entry.grab_focus();
                } else if let Some(p) = w.active_pane() {
                    p.end_search();
                    p.focus_view();
                }
            }
        });
        win.setup_sidebar_resize(&resize_handle);
        win.setup_info_resize(&info_handle);
        win.setup_network_bar();
        win.setup_actions();
        win.setup_file_actions();
        crate::addons_ui::setup_actions(&win);
        win.wire();
        win.setup_file_keys();
        if std::env::var_os("TUCK_DEBUG_KEYS").is_some() {
            // Diagnostics: which widget has focus when a key arrives.
            let keys = gtk::EventControllerKey::new();
            keys.set_propagation_phase(gtk::PropagationPhase::Capture);
            let w2 = win.0.window.clone();
            keys.connect_key_pressed(move |_, key, _, state| {
                let mut chain = Vec::new();
                let mut cur = gtk::prelude::GtkWindowExt::focus(&w2);
                while let Some(f) = cur {
                    chain.push(format!("{}{:?}", f.type_().name(), f.css_classes().iter().map(|c| c.to_string()).collect::<Vec<_>>()));
                    if chain.len() >= 6 {
                        break;
                    }
                    cur = f.parent();
                }
                eprintln!("[keys] {:?} {:?} focus: {}", key.name(), state, if chain.is_empty() { "(none)".into() } else { chain.join(" < ") });
                glib::Propagation::Proceed
            });
            win.0.window.add_controller(keys);
        }
        WINDOWS.with(|w| w.borrow_mut().push(win.clone()));
        win.restyle();
        win
    }

    /// The file shortcuts (Ctrl+V, Ctrl+A, F2 …) with the focus outside the
    /// files: after a press in the sidebar or the path bar, and in an empty
    /// folder, which has nothing to focus. Last in line: a text field, the
    /// terminal, a menu or an open dialog keeps its keys.
    fn setup_file_keys(&self) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Bubble);
        let weak = self.downgrade();
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(w) = Window::from_weak(&weak) else { return glib::Propagation::Proceed };
            let focus = gtk::prelude::GtkWindowExt::focus(&w.0.window);
            let theirs = focus.as_ref().is_some_and(|f| {
                f.is::<gtk::Text>() || f.is::<gtk::TextView>() || f.type_().name().starts_with("Vte") || f.ancestor(gtk::Popover::static_type()).is_some()
            });
            if theirs || w.0.window.visible_dialog().is_some() {
                return glib::Propagation::Proceed;
            }
            match w.active_pane() {
                Some(p) => p.on_window_key(focus.as_ref(), key, state),
                None => glib::Propagation::Proceed,
            }
        });
        self.0.window.add_controller(keys);
    }

    /// The widest the sidebar may get: leave room for the file view (and
    /// the information panel when it's beside it).
    fn sidebar_max(&self) -> f64 {
        let w = self.0.window.width() as f64;
        if w <= 0.0 {
            return SIDEBAR_MAX;
        }
        let info = if self.0.info_split.shows_sidebar() && !self.0.info_split.is_collapsed() { self.0.info_split.max_sidebar_width() } else { 0.0 };
        (w - info - 440.0).clamp(SIDEBAR_MIN, SIDEBAR_MAX)
    }

    fn set_sidebar_width(&self, width: f64) {
        let w = width.clamp(SIDEBAR_MIN, self.sidebar_max()).round();
        self.0.outer.set_min_sidebar_width(w);
        self.0.outer.set_max_sidebar_width(w);
        self.update_narrow();
    }

    /// The sidebar hides once the window is narrower than it and the
    /// header beside it (with room to spare), at least where Nautilus's
    /// does (682 sp).
    /// (tests: the narrow layout at any width)
    pub fn force_narrow(&self) {
        self.0.narrow.set_condition(Some(&adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MaxWidth, 100000.0, adw::LengthUnit::Px)));
    }

    fn update_narrow(&self) {
        let need = self.0.content_need.get();
        if need <= 0 {
            return;
        }
        let sp = self.0.window.settings().gtk_xft_dpi().max(1) as f64 / 1024.0 / 96.0;
        let px = (self.0.outer.max_sidebar_width() + f64::from(need) + 24.0).max(682.0 * sp);
        self.0.narrow.set_condition(Some(&adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MaxWidth, px, adw::LengthUnit::Px)));
    }

    /// The widest the information panel may get: room for the file view
    /// (and the sidebar when it's beside it).
    fn info_max(&self) -> f64 {
        let w = self.0.window.width() as f64;
        if w <= 0.0 {
            return INFO_MAX;
        }
        let side = if self.0.outer.shows_sidebar() && !self.0.outer.is_collapsed() { self.0.outer.max_sidebar_width() } else { 0.0 };
        (w - side - 440.0).clamp(INFO_MIN, INFO_MAX)
    }

    fn set_info_width(&self, width: f64) {
        let w = width.clamp(INFO_MIN, self.info_max()).round();
        self.0.info_split.set_min_sidebar_width(w);
        self.0.info_split.set_max_sidebar_width(w);
    }

    /// Dragging a panel's edge: `set` gets the width when the drag began
    /// and how far the pointer has moved. The distance is measured in the
    /// window, not in the handle: the handle moves with the edge, and
    /// GestureDrag's own offsets, taken in the handle, then lag a frame
    /// behind and the edge shakes back and forth.
    fn edge_drag(&self, handle: &gtk::Box, width: fn(&Window) -> f64, set: fn(&Window, f64, f64), done: fn(&Window)) {
        let drag = gtk::GestureDrag::new();
        let start: Rc<Cell<(f64, f64)>> = Rc::new(Cell::new((0.0, 0.0)));
        let in_window = |h: &gtk::Box, w: &Window, x: f64, y: f64| -> Option<f64> {
            h.compute_point(&w.0.window, &gtk::graphene::Point::new(x as f32, y as f32)).map(|p| f64::from(p.x()))
        };
        let (weak, s, h) = (self.downgrade(), start.clone(), handle.clone());
        drag.connect_drag_begin(move |_, x, y| {
            if let Some(w) = Window::from_weak(&weak) {
                s.set((width(&w), in_window(&h, &w, x, y).unwrap_or(0.0)));
            }
        });
        let (weak, s, h) = (self.downgrade(), start, handle.clone());
        drag.connect_drag_update(move |g, dx, dy| {
            let (Some(w), Some((sx, sy))) = (Window::from_weak(&weak), g.start_point()) else { return };
            let Some(now) = in_window(&h, &w, sx + dx, sy + dy) else { return };
            let (start_width, start_x) = s.get();
            set(&w, start_width, now - start_x);
        });
        let weak = self.downgrade();
        drag.connect_drag_end(move |_, _, _| {
            if let Some(w) = Window::from_weak(&weak) {
                done(&w);
            }
        });
        handle.add_controller(drag);
    }

    fn setup_info_resize(&self, handle: &gtk::Box) {
        self.set_info_width(crate::theme_ui::settings().info_width);
        // (its edge is on the left: dragging left widens it)
        self.edge_drag(handle, |w| w.0.info_split.max_sidebar_width(), |w, start, dx| w.set_info_width(start - dx), |w| {
            let width = w.0.info_split.max_sidebar_width();
            crate::theme_ui::update_quiet(|s| s.info_width = width);
        });
        let click = gtk::GestureClick::new();
        let weak = self.downgrade();
        click.connect_pressed(move |_, n, _, _| {
            if n == 2 && let Some(w) = Window::from_weak(&weak) {
                w.set_info_width(INFO_DEFAULT);
                crate::theme_ui::update_quiet(|s| s.info_width = INFO_DEFAULT);
            }
        });
        handle.add_controller(click);
        let weak = self.downgrade();
        self.0.window.connect_default_width_notify(move |_| {
            if let Some(w) = Window::from_weak(&weak) {
                let cur = w.0.info_split.max_sidebar_width();
                if cur > w.info_max() {
                    w.set_info_width(cur);
                }
            }
        });
    }

    fn setup_sidebar_resize(&self, handle: &gtk::Box) {
        self.set_sidebar_width(crate::theme_ui::settings().sidebar_width);
        self.edge_drag(handle, |w| w.0.outer.max_sidebar_width(), |w, start, dx| w.set_sidebar_width(start + dx), |w| {
            let width = w.0.outer.max_sidebar_width();
            crate::theme_ui::update_quiet(|s| s.sidebar_width = width);
        });
        // Double-click: back to the default width.
        let click = gtk::GestureClick::new();
        let weak = self.downgrade();
        click.connect_pressed(move |_, n, _, _| {
            if n == 2 && let Some(w) = Window::from_weak(&weak) {
                w.set_sidebar_width(SIDEBAR_DEFAULT);
                crate::theme_ui::update_quiet(|s| s.sidebar_width = SIDEBAR_DEFAULT);
            }
        });
        handle.add_controller(click);
        // A smaller window can't keep a wide sidebar.
        let weak = self.downgrade();
        self.0.window.connect_default_width_notify(move |_| {
            if let Some(w) = Window::from_weak(&weak) {
                let cur = w.0.outer.max_sidebar_width();
                if cur > w.sidebar_max() {
                    w.set_sidebar_width(cur);
                }
            }
        });
    }

    pub(crate) fn downgrade(&self) -> Weak<Inner> {
        Rc::downgrade(&self.0)
    }

    pub(crate) fn from_weak(w: &Weak<Inner>) -> Option<Window> {
        w.upgrade().map(Window)
    }

    /// Re-apply theme-dependent window classes on every window.
    pub fn restyle_all() {
        WINDOWS.with(|list| {
            for w in list.borrow().iter() {
                w.restyle();
            }
        });
    }

    fn restyle(&self) {
        let win = &self.0.window;
        for c in crate::theme_ui::ALL_WINDOW_CLASSES {
            win.remove_css_class(c);
        }
        for c in crate::theme_ui::window_classes() {
            win.add_css_class(c);
        }
        self.0.terminal.apply_colors();
    }

    /// After a job of ours: the folders it changed shown as they are now in
    /// every pane that lists them, whether or not their monitor said so (a
    /// network share's never does, a FUSE one's neither, and a local one's
    /// can be late or rate-limited): `made` listed or refreshed (a copy's
    /// size as it ended), `gone` taken out if it no longer exists
    pub fn sync_changed(made: &[std::path::PathBuf], gone: &[std::path::PathBuf]) {
        let panes: Vec<Pane> = WINDOWS.with(|list| {
            let mut out = Vec::new();
            for w in list.borrow().iter() {
                for t in w.0.tabs.borrow().iter() {
                    out.push(t.left.clone());
                    if let Some(r) = t.right.borrow().as_ref() {
                        out.push(r.clone());
                    }
                }
            }
            out
        });
        for pane in panes {
            let Some(here) = pane.location().path() else { continue };
            for m in made {
                if m.parent() == Some(here.as_path()) {
                    pane.refresh_file(gtk::gio::File::for_path(m));
                }
            }
            for g in gone {
                if g.parent() == Some(here.as_path()) && std::fs::symlink_metadata(g).is_err() {
                    pane.forget_file(&gtk::gio::File::for_path(g));
                }
            }
        }
    }

    /// Every pane showing one of `dirs` lists it again (after a job in an
    /// administrator's folder, which is not watched: crate::admin_ui)
    pub fn reload_showing(dirs: &[gio::File]) {
        let panes: Vec<Pane> = WINDOWS.with(|list| {
            list.borrow()
                .iter()
                .flat_map(|w| w.0.tabs.borrow().iter().flat_map(|t| [Some(t.left.clone()), t.right.borrow().clone()]).collect::<Vec<_>>())
                .flatten()
                .collect()
        });
        for p in panes {
            if dirs.iter().any(|d| d.equal(&p.location())) {
                p.reload();
            }
        }
    }

    /// Rebuild file views so they pick up a new icon style or accent.
    /// Every pane lists its folder again (a setting that changes what the
    /// views show)
    pub fn reload_all() {
        let panes: Vec<Pane> = WINDOWS.with(|list| {
            let mut out = Vec::new();
            for w in list.borrow().iter() {
                for t in w.0.tabs.borrow().iter() {
                    out.push(t.left.clone());
                    if let Some(r) = t.right.borrow().as_ref() {
                        out.push(r.clone());
                    }
                }
            }
            out
        });
        for p in panes {
            p.reload();
        }
        WINDOWS.with(|list| list.borrow().iter().for_each(|w| w.sync_info()));
    }

    pub fn rebuild_sidebars() {
        let all: Vec<_> = WINDOWS.with(|list| list.borrow().iter().map(|w| w.0.sidebar.clone()).collect());
        all.iter().for_each(|s| s.rebuild_public());
    }

    pub fn refresh_all_icons() {
        WINDOWS.with(|list| {
            for w in list.borrow().iter() {
                for t in w.0.tabs.borrow().iter() {
                    t.left.refresh_icons();
                    if let Some(r) = t.right.borrow().as_ref() {
                        r.refresh_icons();
                    }
                }
                w.0.sidebar.rebuild_public();
                w.sync_info();
            }
        });
    }

    /// The Flamingo Files window behind a GTK window (used by test hooks).
    pub fn find(w: &gtk::Window) -> Option<Window> {
        WINDOWS.with(|list| list.borrow().iter().find(|x| x.0.window.upcast_ref::<gtk::Window>() == w).cloned())
    }

    /// Ask for a server address (sftp://, smb://, ftp://, dav://…), mount
    /// it, and open it.
    /// "Connect to Server…": Network, with its address bar to type in.
    fn connect_to_server(&self) {
        if let Some(p) = self.active_pane() {
            p.navigate(gio::File::for_uri("network:///"));
        }
        let entry = self.0.network_entry.clone();
        glib::idle_add_local_once(move || {
            entry.grab_focus();
        });
    }

    /// The address bar's behaviour (nautilus-network-address-bar.c):
    /// Connect only for an address whose protocol GIO can open; it mounts
    /// the server (asking for a password if needed), then opens it.
    fn setup_network_bar(&self) {
        let supported: Vec<String> = gio::Vfs::default().supported_uri_schemes().iter().map(|s| s.to_string()).collect();
        let button = self.0.network_connect.clone();
        self.0.network_entry.connect_changed(move |e| {
            let t = e.text();
            let ok = t.split_once("://").is_some_and(|(scheme, rest)| !rest.is_empty() && supported.iter().any(|s| s == scheme));
            button.set_sensitive(ok);
        });
        let weak = self.downgrade();
        let go = move || {
            let Some(w) = Window::from_weak(&weak) else { return };
            if !w.0.network_connect.is_sensitive() {
                return;
            }
            let text = w.0.network_entry.text().trim().to_string();
            let file = gio::File::for_uri(&tuck_core::remote::typed(&text));
            let op = gtk::MountOperation::new(Some(&w.0.window));
            w.0.network_connect.set_sensitive(false);
            w.0.network_entry.set_sensitive(false);
            let weak = w.downgrade();
            let f2 = file.clone();
            file.mount_enclosing_volume(gio::MountMountFlags::NONE, Some(&op), gio::Cancellable::NONE, move |res| {
                let Some(w) = Window::from_weak(&weak) else { return };
                w.0.network_entry.set_sensitive(true);
                w.0.network_connect.set_sensitive(true);
                match res {
                    Err(e) if !e.matches(gio::IOErrorEnum::AlreadyMounted) => {
                        if !e.matches(gio::IOErrorEnum::FailedHandled) {
                            w.toast(&tr!("Unable to access location: {}", e.message()));
                        }
                    }
                    _ => {
                        w.0.network_entry.set_text("");
                        if let Some(p) = w.active_pane() {
                            p.navigate(f2);
                        }
                    }
                }
            });
        };
        let g = go.clone();
        self.0.network_entry.connect_activate(move |_| g());
        self.0.network_connect.connect_clicked(move |_| go());
    }

    pub(crate) fn terminal(&self) -> &crate::terminal_ui::TerminalPanel {
        &self.0.terminal
    }

    pub(crate) fn gtk_window(&self) -> adw::ApplicationWindow {
        self.0.window.clone()
    }

    pub(crate) fn jobs(&self) -> Jobs {
        self.0.jobs.clone()
    }

    fn quick_look(&self) -> crate::quicklook::QuickLook {
        if let Some(q) = self.0.quicklook.borrow().clone() {
            return q;
        }
        let q = crate::quicklook::QuickLook::new(&self.0.window);
        let w1 = self.downgrade();
        let w2 = self.downgrade();
        let w3 = self.downgrade();
        let w4 = self.downgrade();
        q.connect(
            move |delta| Window::from_weak(&w1).and_then(|w| w.active_pane()).and_then(|p| p.neighbor(delta)),
            move |item, choose| {
                let Some(w) = Window::from_weak(&w2) else { return };
                if item.is_dir() {
                    if let Some(p) = w.active_pane() {
                        p.navigate(item.target());
                    }
                } else {
                    w.open_files(vec![item], choose);
                }
            },
            move |path| {
                if let Some(w) = Window::from_weak(&w3) {
                    w.extract_archive(path, None);
                }
            },
            move || {
                if let Some(w) = Window::from_weak(&w4) {
                    w.0.window.present();
                    if let Some(p) = w.active_pane() {
                        p.focus_view();
                    }
                }
            },
        );
        let w5 = self.downgrade();
        q.set_install(move |path| {
            if let Some(w) = Window::from_weak(&w5) {
                if tuck_core::fonts::is_font(&path) {
                    w.install_fonts(vec![path]);
                } else {
                    w.install_file(path);
                }
            }
        });
        *self.0.quicklook.borrow_mut() = Some(q.clone());
        q
    }

    /// Same as pressing an arrow key in Quick Look (test hooks).
    pub(crate) fn quicklook_step(&self, delta: i32) {
        if let Some(q) = self.0.quicklook.borrow().clone() {
            q.step(delta);
        }
    }

    pub(crate) fn quicklook_window(&self) -> Option<adw::Window> {
        self.0.quicklook.borrow().as_ref().filter(|q| q.is_visible()).map(|q| q.window())
    }

    // ------------------------------------------------------------ search

    /// Type into the search field (test hooks).
    pub(crate) fn set_search_text(&self, text: &str) {
        self.0.search.open();
        // "contents:" and "here:" prefixes flip the toggles (test hooks).
        let mut t = text;
        if let Some(rest) = t.strip_prefix("contents:") {
            self.0.search.set_contents(true);
            t = rest;
        }
        if let Some(rest) = t.strip_prefix("here:") {
            self.0.search.set_everywhere(false);
            t = rest;
        }
        self.0.search.entry.set_text(t);
    }

    fn close_search(&self) {
        self.0.search_cancel.borrow().cancel();
        self.0.search.close();
        self.0.search.set_results("");
    }

    /// Run the search bar's query in the active pane.
    fn run_search(&self) {
        use crate::search_ui::{self, Found, State};
        let Some(pane) = self.active_pane() else { return };
        let mut q = self.0.search.query();
        let gen_ = self.0.search_gen.get() + 1;
        self.0.search_gen.set(gen_);
        self.0.search_cancel.borrow().cancel();
        let cancel = tuck_core::ops::Cancel::new();
        *self.0.search_cancel.borrow_mut() = cancel.clone();
        if q.is_empty() {
            pane.end_search();
            self.0.search.set_status("");
            self.0.search.set_results("");
            return;
        }
        let contents = self.0.search.contents();
        let folder = if self.0.search.everywhere() { None } else { pane.path() };
        if self.0.search.everywhere() && q.location.is_none() {
            // Everywhere = the indexed home folder.
        } else if let Some(f) = &folder {
            q.location.get_or_insert(f.clone());
        }
        let (state, entries) = search_ui::state();
        let use_index = state == State::Ready && q.location.as_ref().is_none_or(|l| search_ui::covers(l));
        let live_root = q.location.clone().unwrap_or_else(tuck_core::paths::home);

        let (tx, rx) = async_channel::unbounded::<(Vec<Found>, Option<(usize, u128, bool)>)>();
        std::thread::spawn(move || {
            if use_index
                && let Some(o) = search_ui::indexed(&q, contents, 500) {
                    let _ = tx.send_blocking((o.results, Some((o.total, o.micros, true))));
                    return;
                }
            let start = std::time::Instant::now();
            let mut count = 0usize;
            let tx2 = tx.clone();
            search_ui::walk(&live_root, &q, contents, &cancel, |batch| {
                count += batch.len();
                tx2.send_blocking((batch, None)).is_ok() && count < 5000
            });
            let _ = tx.send_blocking((Vec::new(), Some((count, start.elapsed().as_micros(), false))));
        });

        let weak = self.downgrade();
        let pane_weak = pane.clone();
        glib::MainContext::default().spawn_local(async move {
            let mut first = true;
            let mut shown = 0usize;
            while let Ok((batch, done)) = rx.recv().await {
                let Some(w) = Window::from_weak(&weak) else { return };
                if w.0.search_gen.get() != gen_ {
                    return; // a newer query took over
                }
                let items: Vec<FileItem> = batch
                    .into_iter()
                    .map(|f| {
                        let item = FileItem::from_raw(&gio::File::for_path(&f.parent), f.entry);
                        item.set_found(f.score, f.in_content);
                        item
                    })
                    .collect();
                shown += items.len();
                let status = match done {
                    Some((total, micros, true)) => {
                        let more = if total > shown { tr!(" (showing best {})", shown) } else { String::new() };
                        format!("{}{}{}", tuck_core::i18n::tn("1 result", "{} results", total as u64), more, tr!(" · {} ms", format!("{:.1}", micros as f64 / 1000.0)))
                    }
                    Some((_, micros, false)) => format!("{}{}", tuck_core::i18n::tn("1 result", "{} results", shown as u64), tr!(" · searched live in {} s", format!("{:.1}", micros as f64 / 1e6))),
                    None => tr!("Searching… {} found", shown),
                };
                if first {
                    pane_weak.show_results(items, &status);
                    first = false;
                } else {
                    pane_weak.append_results(items, &status);
                }
                let bar_status = match (done.is_some(), use_index, state) {
                    (_, true, _) => tr!("· Index: {} items", entries),
                    (false, false, _) => String::new(),
                    (true, false, State::Ready) => t("· searched directly (not in the index)").into(),
                    (true, false, _) => t("· index is being built").into(),
                };
                w.0.search.set_status(&bar_status);
                if let Some(s) = pane_weak.search_summary() {
                    w.0.search.set_results(&s);
                }
            }
        });
    }

    /// A toast with an Undo button.
    pub(crate) fn toast_undo(&self, text: &str) {
        let t = adw::Toast::builder()
            .title(glib::markup_escape_text(text))
            .button_label("_Undo")
            .action_name("win.undo")
            // (time to reach Undo, no more: the owner's, 2026-12-18)
            .timeout(3)
            .build();
        self.0.toasts.add_toast(t);
    }

    pub fn present(&self) {
        self.0.window.present();
    }

    /// The views remembered for folders (shared by every window)
    pub fn folder_views(&self) -> Rc<RefCell<FolderViews>> {
        self.0.folder_views.clone()
    }

    /// Any open window (for dialogs that outlive their parent).
    pub fn any() -> Option<Window> {
        WINDOWS.with(|l| l.borrow().first().cloned())
    }

    pub fn toast(&self, text: &str) {
        // (a glance: the owner's, 2026-12-18; was 5 s)
        let t = adw::Toast::builder().title(glib::markup_escape_text(text)).timeout(2).build();
        self.0.toasts.add_toast(t);
    }

    // ---------------------------------------------------------------- tabs

    fn current_tab(&self) -> Option<Rc<Tab>> {
        let page = self.0.tab_view.selected_page()?;
        self.0.tabs.borrow().iter().find(|t| t.page == page).cloned()
    }

    pub(crate) fn picker(&self) -> Option<Rc<crate::picker::Picker>> {
        self.0.picker.borrow().clone()
    }

    /// Turn this window into a file picker with `bar` along the bottom.
    /// Its title goes where the window says "Files" (as Nautilus's chooser).
    pub(crate) fn set_picker(&self, picker: Rc<crate::picker::Picker>, bar: &gtk::Widget, title: &str) {
        *self.0.picker.borrow_mut() = Some(picker);
        self.0.picker_bar.set_child(Some(bar));
        self.0.picker_bar.set_reveal_child(true);
        self.0.sidebar_title.set_title(title);
        self.0.sidebar_title.set_tooltip_text(Some(title));
    }

    /// The picker's "“name” selected (size)" over the view; None hides it.
    pub(crate) fn set_picker_status(&self, text: Option<&str>) {
        self.0.picker_float.set_visible(text.is_some());
        self.0.picker_float.set_label(text.unwrap_or_default());
    }

    /// The places sidebar (test steps)
    pub fn sidebar(&self) -> Sidebar {
        self.0.sidebar.clone()
    }

    pub fn active_pane(&self) -> Option<Pane> {
        self.current_tab().map(|t| t.active())
    }

    fn tab_of(&self, pane: &Pane) -> Option<Rc<Tab>> {
        self.0.tabs.borrow().iter().find(|t| {
            t.left.ptr_eq(pane) || t.right.borrow().as_ref().is_some_and(|r| r.ptr_eq(pane))
        }).cloned()
    }

    fn make_pane(&self, location: gio::File) -> Pane {
        let pane = Pane::new(self.0.folder_views.clone(), location);
        let weak = self.downgrade();
        pane.connect(move |p, ev| {
            if let Some(w) = Window::from_weak(&weak) {
                w.on_pane_event(p, ev);
            }
        });
        pane
    }

    /// A tab on `location` with these names selected once it is read
    pub(crate) fn open_tab_selecting(&self, location: gio::File, names: Vec<std::ffi::OsString>, select: bool) {
        let tab = self.open_tab(location, select);
        tab.left.select_names(names);
    }

    pub fn open_tab(&self, location: gio::File, select: bool) -> Rc<Tab> {
        let left = self.make_pane(location);
        let paned = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .start_child(&left.widget())
            .resize_start_child(true)
            .shrink_start_child(false)
            .resize_end_child(true)
            .shrink_end_child(false)
            .wide_handle(true)
            .build();
        let page = self.0.tab_view.append(&paned);
        page.set_title(&left.title());
        page.set_icon(Some(&gio::ThemedIcon::new("tuck-folder-symbolic")));
        let tab = Rc::new(Tab { page: page.clone(), paned, left, right: RefCell::new(None), right_active: Cell::new(false) });
        self.0.tabs.borrow_mut().push(tab.clone());
        if select {
            self.0.tab_view.set_selected_page(&page);
            tab.left.focus_view();
        }
        self.sync();
        tab
    }

    fn restore_tab(&self, state: &TabState, select: bool) {
        let file = |p: &std::path::Path| {
            let s = p.to_string_lossy();
            if s.contains("://") { gio::File::for_uri(&s) } else { gio::File::for_path(p) }
        };
        let tab = self.open_tab(file(&state.left), select);
        if let Some(r) = &state.right {
            self.set_split(&tab, Some(file(r)));
            tab.right_active.set(state.right_active);
            self.update_active_styles(&tab);
        }
    }

    fn set_split(&self, tab: &Rc<Tab>, right: Option<gio::File>) {
        match right {
            Some(loc) => {
                if tab.right.borrow().is_some() {
                    return;
                }
                let pane = self.make_pane(loc);
                tab.paned.set_end_child(Some(&pane.widget()));
                tab.paned.add_css_class("split");
                *tab.right.borrow_mut() = Some(pane.clone());
                tab.right_active.set(true);
                // Even split once the paned has a size.
                let paned = tab.paned.clone();
                glib::idle_add_local_once(move || {
                    let w = paned.width();
                    if w > 0 {
                        paned.set_position(w / 2);
                    }
                });
                pane.focus_view();
            }
            None => {
                let right = tab.right.borrow_mut().take();
                if right.is_some() {
                    // Closing split keeps the active pane's location on the left.
                    if tab.right_active.get()
                        && let Some(r) = &right {
                            tab.left.navigate(r.location());
                        }
                    tab.paned.set_end_child(None::<&gtk::Widget>);
                    tab.paned.remove_css_class("split");
                    tab.right_active.set(false);
                    tab.left.focus_view();
                }
            }
        }
        self.update_active_styles(tab);
        self.sync();
    }

    fn update_active_styles(&self, tab: &Tab) {
        let split = tab.right.borrow().is_some();
        tab.left.set_active(!split || !tab.right_active.get());
        if let Some(r) = tab.right.borrow().as_ref() {
            r.set_active(tab.right_active.get());
        }
    }

    fn close_tab(&self, page: &adw::TabPage) {
        if self.0.tab_view.n_pages() <= 1 {
            return;
        }
        self.0.tab_view.close_page(page);
    }

    // ------------------------------------------------------------- events

    fn on_pane_event(&self, pane: &Pane, ev: PaneEvent) {
        match ev {
            PaneEvent::Focused => {
                if let Some(tab) = self.tab_of(pane) {
                    let is_right = tab.right.borrow().as_ref().is_some_and(|r| r.ptr_eq(pane));
                    if tab.right_active.get() != is_right {
                        tab.right_active.set(is_right);
                        self.update_active_styles(&tab);
                        self.sync();
                    }
                }
            }
            PaneEvent::Location => {
                if let Some(tab) = self.tab_of(pane) {
                    tab.page.set_title(&tab.active().title());
                    tab.page.set_tooltip(&crate::address::text(&tab.active().location()));
                }
                if self.is_active(pane) {
                    self.sync();
                }
            }
            PaneEvent::Selection | PaneEvent::Counts => {
                if self.is_active(pane) {
                    if let Some(s) = pane.search_summary() {
                        self.0.search.set_results(&s);
                    }
                    self.sync_info();
                    self.sync_selection_bar();
                    // Quick Look follows the selection while it's open.
                    let ql = self.0.quicklook.borrow().clone();
                    if let Some(ql) = ql.filter(|q| q.is_visible())
                        && let Some(first) = pane.selected_items().into_iter().next() {
                            ql.show(&first);
                        }
                }
            }
            PaneEvent::Settings => {
                if self.is_active(pane) {
                    self.sync_actions();
                    self.sync_selection_bar();
                    self.0.back.set_sensitive(pane.can_go_back());
                }
            }
            PaneEvent::OpenInNewTab(f) => {
                self.open_tab(f, false);
            }
            PaneEvent::Open(items) => self.open_files(items, false),
            PaneEvent::Drop { files, target, action } => self.handle_drop(files, target, action),
            PaneEvent::DropImage { bytes, ext, target } => match target.path() {
                Some(dest) => self.drop_image(bytes, ext, dest),
                None => self.toast(t("Items can't be dropped here.")),
            },
        }
    }

    fn is_active(&self, pane: &Pane) -> bool {
        self.active_pane().is_some_and(|a| a.ptr_eq(pane))
    }

    /// Bring header, sidebar, info panel and actions in line with the active pane.
    fn sync(&self) {
        let Some(pane) = self.active_pane() else { return };
        let loc = pane.location();
        self.0.breadcrumb.set_location(&loc);
        self.0.sidebar.set_location(&loc);
        self.0.network_bar.set_visible(loc.uri_scheme().as_deref() == Some("network"));
        self.0.admin_banner.set_revealed(crate::admin_ui::is_admin(&loc));
        // (Nautilus: the folder's name alone)
        self.0.window.set_title(Some(&folder_title(&loc)));
        self.0.back.set_sensitive(pane.can_go_back());
        self.0.forward.set_sensitive(pane.can_go_forward());
        self.0.up.set_sensitive(pane.can_go_up());
        self.0.search.set_results(&pane.search_summary().unwrap_or_default());
        if let Some(dir) = loc.path() {
            self.0.terminal.follow(&dir);
        }
        let split = self.current_tab().is_some_and(|t| t.right.borrow().is_some());
        if let Some(a) = self.action("split") {
            a.set_state(&split.to_variant());
        }
        self.sync_actions();
        self.sync_info();
        self.sync_selection_bar();
    }

    fn sync_selection_bar(&self) {
        let picker = self.picker();
        if let Some(pk) = picker {
            pk.sync(self);
        }
        let Some(p) = self.active_pane() else { return };
        self.0.select_bar.set_reveal_child(p.selection_mode());
        let n = p.selected_items().len();
        self.0.select_count.set_label(&match n {
            0 => t("Click items to select them").to_string(),
            1 => t("1 item selected").to_string(),
            n => tr!("{} items selected", n),
        });
    }

    fn sync_info(&self) {
        if !self.0.info_split.shows_sidebar() {
            return;
        }
        if let Some(pane) = self.active_pane() {
            self.0.info.show(&pane.selected_items(), &pane.location());
        }
    }

    fn sync_actions(&self) {
        let Some(pane) = self.active_pane() else { return };
        let v = pane.settings();
        self.0.syncing.set(true);
        let set = |name: &str, value: glib::Variant| {
            if let Some(a) = self.action(name) {
                a.set_state(&value);
            }
        };
        set("view-mode", v.mode.id().to_variant());
        set("sort", sort_target(&v.sort).to_variant());
        let (icon, tip) = match next_mode(v.mode) {
            ViewMode::Icons => ("tuck-grid-symbolic", t("Grid View")),
            ViewMode::Compact => ("tuck-compact-symbolic", t("Compact View")),
            ViewMode::Details => ("tuck-details-symbolic", t("List View")),
            ViewMode::Columns => ("tuck-columns-symbolic", t("Column View")),
        };
        self.0.view_button.set_icon_name(icon);
        self.0.view_button.set_tooltip_text(Some(tip));
        set("sort-by", v.sort.key.id().to_variant());
        set("sort-descending", v.sort.descending.to_variant());
        set("folders-first", v.sort.folders_first.to_variant());
        set("show-groups", v.grouped.to_variant());
        set("show-hidden", v.show_hidden.to_variant());
        set("show-previews", v.previews.to_variant());
        for (id, ..) in tuck_core::settings::COLUMNS {
            set(&format!("column-{id}"), v.has_column(id).to_variant());
        }
        self.0.syncing.set(false);
    }

    fn action(&self, name: &str) -> Option<gio::SimpleAction> {
        self.0.window.lookup_action(name).and_downcast::<gio::SimpleAction>()
    }

    // ------------------------------------------------------------ actions

    fn setup_actions(&self) {
        let w = &self.0.window;
        let add = |name: &str, f: Box<dyn Fn(&Window)>| {
            let a = gio::SimpleAction::new(name, None);
            let weak = self.downgrade();
            a.connect_activate(move |_, _| {
                if let Some(win) = Window::from_weak(&weak) {
                    f(&win);
                }
            });
            w.add_action(&a);
        };
        add("back", Box::new(|w| if let Some(p) = w.active_pane() { p.go_back() }));
        add("forward", Box::new(|w| if let Some(p) = w.active_pane() { p.go_forward() }));
        add("up", Box::new(|w| if let Some(p) = w.active_pane() { p.go_up() }));
        add("home", Box::new(|w| {
            if let Some(p) = w.active_pane() {
                p.navigate(gio::File::for_path(tuck_core::paths::home()))
            }
        }));
        add("reload", Box::new(|w| if let Some(p) = w.active_pane() { p.reload() }));
        add("location", Box::new(|w| w.0.breadcrumb.edit()));
        add("filter", Box::new(|w| if let Some(p) = w.active_pane() { p.toggle_filter_bar() }));
        add("zoom-in", Box::new(|w| if let Some(p) = w.active_pane() { p.zoom(1) }));
        add("zoom-out", Box::new(|w| if let Some(p) = w.active_pane() { p.zoom(-1) }));
        add("zoom-reset", Box::new(|w| {
            if let Some(p) = w.active_pane() {
                p.update_settings(|v| v.zoom_reset())
            }
        }));
        add("select-all", Box::new(|w| if let Some(p) = w.active_pane() { p.select_all() }));
        add("invert-selection", Box::new(|w| if let Some(p) = w.active_pane() { p.invert_selection() }));
        add("new-tab", Box::new(|w| {
            let loc = w.active_pane().map(|p| p.location()).unwrap_or_else(|| gio::File::for_path(tuck_core::paths::home()));
            w.open_tab(loc, true);
        }));
        add("close-tab", Box::new(|w| {
            if let Some(page) = w.0.tab_view.selected_page() {
                w.close_tab(&page);
            }
        }));
        add("reopen-tab", Box::new(|w| {
            let last = w.0.closed.borrow_mut().pop();
            if let Some(s) = last {
                w.restore_tab(&s, true);
            }
        }));
        add("toggle-sidebar", Box::new(|w| w.0.outer.set_show_sidebar(!w.0.outer.shows_sidebar())));
        add("add-to-places", Box::new(|w| {
            let Some(p) = w.active_pane() else { return };
            let dir = p.selected_items().into_iter().find(|i| i.is_dir()).map(|i| i.target()).unwrap_or_else(|| p.location());
            w.0.sidebar.add_bookmark(&dir);
        }));
        add("connect-server", Box::new(|w| w.connect_to_server()));
        add("cleaner", Box::new(|w| crate::cleaner_ui::show(&w.0.window)));
        // Details columns: one toggle per optional column.
        for (id, ..) in tuck_core::settings::COLUMNS {
            let a = gio::SimpleAction::new_stateful(&format!("column-{id}"), None, &true.to_variant());
            let weak = self.downgrade();
            a.connect_change_state(move |a, v| {
                let (Some(w), Some(on)) = (Window::from_weak(&weak), v.and_then(|v| v.get::<bool>())) else { return };
                a.set_state(&on.to_variant());
                if w.0.syncing.get() {
                    return;
                }
                if let Some(p) = w.active_pane() {
                    p.update_settings(|s| s.set_column(id, on));
                }
            });
            self.0.window.add_action(&a);
        }
        add("selection-mode", Box::new(|w| {
            if let Some(p) = w.active_pane() {
                p.set_selection_mode(!p.selection_mode());
                w.sync_selection_bar();
            }
        }));
        add("toggle-folders", Box::new(|w| {
            w.0.outer.set_show_sidebar(true);
            w.0.sidebar.toggle_folders();
        }));
        add("toggle-terminal", Box::new(|w| {
            let dir = w.active_pane().and_then(|p| p.location().path());
            let was_open = w.0.terminal.is_open();
            w.0.terminal.toggle(dir.as_deref());
            if was_open && let Some(p) = w.active_pane() {
                p.focus_view();
            }
        }));
        add("toggle-info", Box::new(|w| w.0.info_split.set_show_sidebar(!w.0.info_split.shows_sidebar())));
        add("switch-pane", Box::new(|w| {
            if let Some(tab) = w.current_tab()
                && tab.right.borrow().is_some() {
                    tab.right_active.set(!tab.right_active.get());
                    w.update_active_styles(&tab);
                    tab.active().focus_view();
                    w.sync();
                }
        }));
        add("about", Box::new(|w| w.show_about()));
        add("search", Box::new(|w| {
            if w.0.search.is_open() && w.0.search.entry.has_focus() {
                w.close_search();
            } else {
                w.0.search.open();
            }
        }));
        add("quick-look", Box::new(|w| {
            let first = w.active_pane().and_then(|p| p.selected_items().into_iter().next());
            if std::env::var_os("TUCK_DEBUG_KEYS").is_some() {
                eprintln!("[keys] quick-look: selected item = {:?}", first.as_ref().map(|i| i.name()));
            }
            if first.is_none() && !w.quick_look().is_visible() {
                w.toast(t("Select an item to preview it with Quick Look."));
                return;
            }
            w.quick_look().toggle(first);
        }));

        // Stateful actions apply to the active pane's view settings.
        let split = gio::SimpleAction::new_stateful("split", None, &false.to_variant());
        let weak = self.downgrade();
        split.connect_change_state(move |a, value| {
            let (Some(win), Some(v)) = (Window::from_weak(&weak), value.and_then(|v| v.get::<bool>())) else { return };
            a.set_state(&v.to_variant());
            if let Some(tab) = win.current_tab() {
                let loc = if v { Some(tab.active().location()) } else { None };
                win.set_split(&tab, loc);
            }
        });
        w.add_action(&split);

        self.string_action("view-mode", ViewMode::Icons.id(), |v, s| {
            if let Some(m) = ViewMode::from_id(s) {
                v.mode = m;
            }
        });
        // Nautilus's sort entries: "key:descending" (view_menu)
        self.string_action("sort", "name:false", |v, s| {
            let (k, d) = s.split_once(':').unwrap_or((s, "false"));
            if let Some(k) = SortKey::from_id(k) {
                v.sort.key = k;
                v.sort.descending = d == "true";
            }
        });
        // the split button's main part: the next layout
        add("view-toggle", Box::new(|w| {
            if let Some(p) = w.active_pane() {
                p.update_settings(|v| v.mode = next_mode(v.mode));
                w.sync_actions();
                p.focus_view();
            }
        }));
        self.string_action("sort-by", SortKey::Name.id(), |v, s| {
            if let Some(k) = SortKey::from_id(s) {
                v.sort.key = k;
            }
        });
        self.bool_action("sort-descending", |v, b| v.sort.descending = b);
        self.bool_action("folders-first", |v, b| v.sort.folders_first = b);
        self.bool_action("show-groups", |v, b| v.grouped = b);
        self.bool_action("show-hidden", |v, b| v.show_hidden = b);
        self.bool_action("show-previews", |v, b| v.previews = b);
    }

    fn string_action(&self, name: &str, initial: &str, apply: fn(&mut tuck_core::settings::ViewSettings, &str)) {
        let a = gio::SimpleAction::new_stateful(name, Some(glib::VariantTy::STRING), &initial.to_variant());
        let weak = self.downgrade();
        a.connect_change_state(move |a, value| {
            let (Some(win), Some(s)) = (Window::from_weak(&weak), value.and_then(|v| v.get::<String>())) else { return };
            a.set_state(&s.to_variant());
            if win.0.syncing.get() {
                return;
            }
            if let Some(p) = win.active_pane() {
                p.update_settings(|v| apply(v, &s));
                p.focus_view();
            }
        });
        self.0.window.add_action(&a);
    }

    fn bool_action(&self, name: &str, apply: fn(&mut tuck_core::settings::ViewSettings, bool)) {
        let a = gio::SimpleAction::new_stateful(name, None, &false.to_variant());
        let weak = self.downgrade();
        a.connect_change_state(move |a, value| {
            let (Some(win), Some(b)) = (Window::from_weak(&weak), value.and_then(|v| v.get::<bool>())) else { return };
            a.set_state(&b.to_variant());
            if win.0.syncing.get() {
                return;
            }
            if let Some(p) = win.active_pane() {
                p.update_settings(|v| apply(v, b));
            }
        });
        self.0.window.add_action(&a);
    }

    fn wire(&self) {
        let weak = self.downgrade();
        self.0.breadcrumb.connect_navigate(move |f| {
            if let Some(w) = Window::from_weak(&weak)
                && let Some(p) = w.active_pane() {
                    p.navigate(f);
                    p.focus_view();
                }
        });
        let weak = self.downgrade();
        self.0.breadcrumb.connect_error(move |m| {
            if let Some(w) = Window::from_weak(&weak) {
                w.toast(&m);
            }
        });
        let weak = self.downgrade();
        self.0.sidebar.connect_open(move |f| {
            if let Some(w) = Window::from_weak(&weak) {
                if let Some(p) = w.active_pane() {
                    p.navigate(f);
                    p.focus_view();
                }
                if w.0.outer.is_collapsed() {
                    w.0.outer.set_show_sidebar(false);
                }
            }
        });
        let weak = self.downgrade();
        self.0.sidebar.connect_open_in(move |f, window| {
            let Some(w) = Window::from_weak(&weak) else { return };
            if window {
                let Some(app) = w.gtk_window().application().and_downcast::<adw::Application>() else { return };
                let nw = Window::new(&app, w.folder_views());
                nw.open_tab(f, true);
                nw.present();
            } else {
                w.open_tab(f, false);
            }
        });
        let weak = self.downgrade();
        self.0.sidebar.connect_drop(move |files, dest, action| {
            if let Some(w) = Window::from_weak(&weak) {
                w.handle_drop(files, dest, action);
            }
        });
        let weak = self.downgrade();
        self.0.sidebar.connect_tag(move |t| {
            // Files with this tag, anywhere in the index.
            if let Some(w) = Window::from_weak(&weak) {
                w.0.search.set_everywhere(true);
                w.0.search.open();
                w.0.search.entry.set_text(&format!("tag:{t}"));
            }
        });
        let weak = self.downgrade();
        self.0.sidebar.connect_message(move |m| {
            if let Some(w) = Window::from_weak(&weak) {
                w.toast(&m);
            }
        });

        let weak = self.downgrade();
        self.0.tab_view.connect_selected_page_notify(move |_| {
            if let Some(w) = Window::from_weak(&weak) {
                w.sync();
                if let Some(p) = w.active_pane() {
                    p.focus_view();
                }
            }
        });
        let weak = self.downgrade();
        self.0.tab_view.connect_close_page(move |tv, page| {
            let Some(w) = Window::from_weak(&weak) else { return glib::Propagation::Proceed };
            if tv.n_pages() <= 1 {
                tv.close_page_finish(page, false);
                return glib::Propagation::Stop;
            }
            let mut tabs = w.0.tabs.borrow_mut();
            if let Some(i) = tabs.iter().position(|t| &t.page == page) {
                let t = tabs.remove(i);
                w.0.closed.borrow_mut().push(t.state());
            }
            drop(tabs);
            tv.close_page_finish(page, true);
            glib::Propagation::Stop
        });
        let weak = self.downgrade();
        self.0.info_split.connect_show_sidebar_notify(move |_| {
            if let Some(w) = Window::from_weak(&weak) {
                w.sync_info();
            }
        });

        // Mouse back/forward buttons.
        let click = gtk::GestureClick::builder().button(0).propagation_phase(gtk::PropagationPhase::Capture).build();
        let weak = self.downgrade();
        click.connect_pressed(move |g, _, _, _| {
            let Some(w) = Window::from_weak(&weak) else { return };
            match g.current_button() {
                8 => {
                    if let Some(p) = w.active_pane() {
                        p.go_back();
                    }
                }
                9 => {
                    if let Some(p) = w.active_pane() {
                        p.go_forward();
                    }
                }
                _ => return,
            }
            g.set_state(gtk::EventSequenceState::Claimed);
        });
        self.0.window.add_controller(click);

        let weak = self.downgrade();
        self.0.window.connect_close_request(move |win| {
            let Some(w) = Window::from_weak(&weak) else { return glib::Propagation::Proceed };
            if !w.0.jobs.is_idle() {
                // Never quit mid-operation: ask, cancel, let jobs clean up, then close.
                let weak = w.downgrade();
                let win = win.clone();
                glib::MainContext::default().spawn_local(async move {
                    let Some(w) = Window::from_weak(&weak) else { return };
                    let ok = crate::dialogs::confirm(
                        &win.clone().upcast(),
                        t("Stop File Operations?"),
                        t("Some operations are still running. Closing the window cancels them; anything half-finished is cleaned up."),
                        t("_Stop and Close"),
                    )
                    .await;
                    if ok {
                        w.0.jobs.cancel_all(move || win.close());
                    }
                });
                return glib::Propagation::Stop;
            }
            // An archive opened as a folder keeps what was changed in it
            crate::archives_ui::save_now();
            // A picker answers "cancelled" and leaves the session alone.
            let picker = w.picker();
            match picker {
                Some(pk) => pk.cancel(),
                None => w.save_session(),
            }
            WINDOWS.with(|list| list.borrow_mut().retain(|x| !Rc::ptr_eq(&x.0, &w.0)));
            glib::Propagation::Proceed
        });
        let _ = (&self.0.split_button, &self.0.info_button, gdk::Key::Escape);
    }

    // ------------------------------------------------------------ session

    /// The last window's size and panels, and with `folders` its tabs
    /// (Preferences › General › Restore Directory on Launch). False when no
    /// tab was restored.
    pub fn restore_session(&self, session: &Session, folders: bool) -> bool {
        if session.width > 0 && session.height > 0 {
            self.0.window.set_default_size(session.width, session.height);
        }
        if session.maximized {
            self.0.window.maximize();
        }
        if let Some(v) = session.sidebar_visible {
            self.0.outer.set_show_sidebar(v);
        }
        if let Some(v) = session.info_visible {
            self.0.info_split.set_show_sidebar(v);
        }
        if !folders || session.tabs.is_empty() {
            return false;
        }
        for t in &session.tabs {
            self.restore_tab(t, false);
        }
        let active = session.active.min(self.0.tabs.borrow().len().saturating_sub(1));
        let page = self.0.tabs.borrow()[active].page.clone();
        self.0.tab_view.set_selected_page(&page);
        self.sync();
        true
    }

    fn save_session(&self) {
        let tabs = self.0.tabs.borrow();
        // Keep the order the user arranged in the tab bar.
        let mut ordered: Vec<&Rc<Tab>> = tabs.iter().collect();
        ordered.sort_by_key(|t| self.0.tab_view.page_position(&t.page));
        let active = self
            .0
            .tab_view
            .selected_page()
            .map(|p| self.0.tab_view.page_position(&p).max(0) as usize)
            .unwrap_or(0);
        let (width, height) = self.0.window.default_size();
        let session = Session {
            tabs: ordered.iter().map(|t| t.state()).collect(),
            active,
            width,
            height,
            maximized: self.0.window.is_maximized(),
            sidebar_visible: Some(self.0.outer.shows_sidebar()),
            info_visible: Some(self.0.info_split.shows_sidebar()),
        };
        let _ = save_json(&crate::session_file(), &session);
    }

    fn show_about(&self) {
        let about = adw::AboutDialog::builder()
            .application_name(t("Flamingo Files"))
            .application_icon(crate::APP_ID)
            .version(env!("CARGO_PKG_VERSION"))
            .developer_name("nykouu")
            .license_type(gtk::License::Gpl30)
            .comments(t("The file manager of the Flamingo desktop."))
            .website("https://github.com/nykouu/flamingo-files")
            .build();
        about.add_credit_section(Some(t("Based on")), &[t("Tuck by anuzdhk https://github.com/anuzdhk/tuck-filemanager")]);
        about.add_credit_section(Some(t("Includes")), &[t("Teku by anuzdhk (GPL-3.0-or-later)")]);
        about.present(Some(&self.0.window));
    }
}

fn icon_button(icon: &str, tooltip: &str, action: &str) -> gtk::Button {
    let b = gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).action_name(action).build();
    b.update_property(&[gtk::accessible::Property::Label(tooltip.split(" (").next().unwrap_or(tooltip))]);
    b
}

/// Nautilus's network address bar (nautilus-network-address-bar.blp): an
/// entry, Connect, and a button with the help about server addresses.
fn network_address_bar() -> (gtk::Box, gtk::Entry, gtk::Button) {
    let entry = gtk::Entry::builder()
        .hexpand(true)
        .input_purpose(gtk::InputPurpose::Url)
        .input_hints(gtk::InputHints::NO_SPELLCHECK | gtk::InputHints::NO_EMOJI)
        .width_chars(10)
        .max_width_chars(88)
        .placeholder_text(t("Server address"))
        .build();
    entry.update_property(&[gtk::accessible::Property::Label(t("Server address"))]);
    let connect = gtk::Button::builder().label("Con_nect").use_underline(true).can_shrink(true).sensitive(false).valign(gtk::Align::Center).build();
    // the help: the address's form and the protocols GIO has
    let help = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).margin_start(12).margin_end(12).margin_top(12).margin_bottom(12).build();
    help.append(&gtk::Label::builder().label(t("Server Addresses")).hexpand(true).css_classes(["title-4"]).build());
    for t in [t("Server addresses are made up of a protocol prefix and an address. Examples:"), "smb://gnome.org, ssh://192.168.0.1, ftp://[2001:db8::1]"] {
        help.append(&gtk::Label::builder().label(t).hexpand(true).wrap(true).width_chars(40).max_width_chars(40).xalign(0.0).build());
    }
    let grid = gtk::Grid::builder().margin_top(12).hexpand(true).row_spacing(6).column_spacing(12).build();
    grid.attach(&gtk::Label::builder().label(t("Available Protocols")).hexpand(true).xalign(0.0).css_classes(["heading"]).build(), 0, 0, 1, 1);
    grid.attach(&gtk::Label::builder().label(t("Prefix")).xalign(0.0).css_classes(["heading"]).build(), 1, 0, 1, 1);
    let schemes: Vec<String> = gio::Vfs::default().supported_uri_schemes().iter().map(|s| s.to_string()).collect();
    let mut row = 1;
    for (scheme, name, prefix) in [
        ("afp", "AppleTalk", "afp://"),
        ("ftp", t("File Transfer Protocol"), t("ftp:// or ftps://")),
        ("nfs", t("Network File System"), "nfs://"),
        ("smb", t("Samba"), "smb://"),
        ("ssh", t("SSH File Transfer Protocol"), t("sftp:// or ssh://")),
        ("dav", "WebDAV", t("dav:// or davs://")),
    ] {
        if schemes.iter().any(|s| s == scheme) {
            grid.attach(&gtk::Label::builder().label(name).halign(gtk::Align::Start).build(), 0, row, 1, 1);
            grid.attach(&gtk::Label::builder().label(prefix).halign(gtk::Align::Start).build(), 1, row, 1, 1);
            row += 1;
        }
    }
    grid.set_visible(row > 1);
    help.append(&grid);
    let popover = gtk::Popover::builder().position(gtk::PositionType::Top).child(&help).build();
    let info = gtk::MenuButton::builder()
        .tooltip_text(t("Server Address Information"))
        .popover(&popover)
        .icon_name("tuck-info-symbolic")
        .css_classes(["flat", "circular"])
        .build();
    info.update_property(&[gtk::accessible::Property::Label(t("Server Address Information"))]);
    let inner = gtk::Box::builder().spacing(6).build();
    inner.append(&entry);
    inner.append(&connect);
    inner.append(&info);
    let clamp = adw::Clamp::builder().halign(gtk::Align::Start).maximum_size(600).tightening_threshold(600).child(&inner).build();
    let bar = gtk::Box::builder().hexpand(true).visible(false).css_classes(["toolbar"]).build();
    bar.append(&clamp);
    (bar, entry, connect)
}

/// The layout after `m`, in the view button's cycle
fn next_mode(m: ViewMode) -> ViewMode {
    match m {
        ViewMode::Icons => ViewMode::Compact,
        ViewMode::Compact => ViewMode::Details,
        ViewMode::Details => ViewMode::Columns,
        ViewMode::Columns => ViewMode::Icons,
    }
}

/// "key:descending", the `win.sort` state for a sort order
fn sort_target(s: &tuck_core::sort::SortOptions) -> String {
    format!("{}:{}", s.key.id(), s.descending)
}

/// Nautilus's view options (nautilus-view-controls.ui,
/// nautilus-toolbar-view-menu.ui): the sort orders
/// The view button's menu, as Nautilus's: Icon Size (zoom buttons), Sort,
/// Show Hidden Files.
fn view_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let zoom = gio::Menu::new();
    for id in ["zoom-out", "zoom-in"] {
        let item = gio::MenuItem::new(None, None);
        item.set_attribute_value("custom", Some(&id.to_variant()));
        zoom.append_item(&item);
    }
    let section = gio::MenuItem::new_section(Some(t("Icon Size")), &zoom);
    section.set_attribute_value("display-hint", Some(&"inline-buttons".to_variant()));
    menu.append_item(&section);
    let sort = gio::Menu::new();
    for (label, target) in [
        ("_A-Z", "name:false"),
        ("_Z-A", "name:true"),
        (t("Last _Modified"), "modified:true"),
        (t("_First Modified"), "modified:false"),
        ("_Size", "size:true"),
        ("_Type", "type:false"),
    ] {
        sort.append(Some(label), Some(&format!("win.sort::{target}")));
    }
    menu.append_section(Some(t("Sort")), &sort);
    let hidden = gio::Menu::new();
    hidden.append(Some(t("Show _Hidden Files")), Some("win.show-hidden"));
    menu.append_section(None, &hidden);
    menu
}

/// The view menu's popover, with its zoom buttons.
fn view_popover() -> gtk::PopoverMenu {
    let pop = gtk::PopoverMenu::from_model(Some(&view_menu()));
    for (id, icon, tip, action) in [("zoom-out", "zoom-out-symbolic", t("Zoom Out"), "win.zoom-out"), ("zoom-in", "zoom-in-symbolic", t("Zoom In"), "win.zoom-in")] {
        let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).action_name(action).css_classes(["flat"]).build();
        b.update_property(&[gtk::accessible::Property::Label(tip)]);
        pop.add_child(&b, id);
    }
    pop
}

fn main_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let s1 = gio::Menu::new();
    s1.append(Some(t("New Window")), Some("app.new-window"));
    s1.append(Some(t("New Tab")), Some("win.new-tab"));
    s1.append(Some(t("Reopen Closed Tab")), Some("win.reopen-tab"));
    menu.append_section(None, &s1);
    let s2 = gio::Menu::new();
    s2.append(Some(t("Selection Mode")), Some("win.selection-mode"));
    s2.append(Some(t("Filter Items…")), Some("win.filter"));
    s2.append(Some(t("Select All")), Some("win.select-all"));
    s2.append(Some(t("Invert Selection")), Some("win.invert-selection"));
    menu.append_section(None, &s2);
    let s3 = gio::Menu::new();
    // (zoom and hidden files are in the view menu, as Nautilus's)
    menu.append_section(None, &s3);
    let places = gio::Menu::new();
    places.append(Some(t("Add to Bookmarks")), Some("win.add-to-places"));
    places.append(Some(t("Connect to Server…")), Some("win.connect-server"));
    places.append(Some(t("Cleaner…")), Some("win.cleaner"));
    menu.append_section(None, &places);
    let panels = gio::Menu::new();
    panels.append(Some(t("Folders Panel")), Some("win.toggle-folders"));
    panels.append(Some(t("Terminal Panel")), Some("win.toggle-terminal"));
    menu.append_section(None, &panels);
    let s4 = gio::Menu::new();
    s4.append(Some("_Preferences"), Some("app.preferences"));
    s4.append(Some(t("Keyboard Shortcuts")), Some("app.shortcuts"));
    s4.append(Some(t("About Flamingo Files")), Some("win.about"));
    menu.append_section(None, &s4);
    menu
}
