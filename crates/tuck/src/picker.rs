// SPDX-License-Identifier: GPL-3.0-or-later
//! A Flamingo Files window as another app's file picker, laid out like
//! Nautilus's file chooser: the whole app, with a bar along the bottom
//! holding the format dropdown (the app's file type filters) on the left,
//! the file name in the middle when saving, and the app's options, Cancel
//! and Select (or Save) on the right. What is selected floats over the
//! view's corner ("“x.png” selected (2.9 MB)").
//! Opening a file (double-click, Enter) picks it. The answer goes back
//! through `done` once: the chosen URIs with the filter and choices, or
//! None when cancelled.

use tuck_core::i18n::t;
use tuck_core::tr;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::item::FileItem;
use crate::pane::TypeFilter;
use crate::window::Window;
use tuck_core::filefilter::FileFilter;

#[derive(Debug, Clone, PartialEq)]
pub enum Mode {
    Open { multiple: bool, directory: bool },
    Save { name: String },
    /// Save several files into a folder the user picks.
    SaveFiles { names: Vec<String> },
}

/// One of the app's file type filters, with the value it sent (the answer
/// names the chosen one by that value).
#[derive(Debug, Clone)]
pub struct Filter {
    pub filter: FileFilter,
    pub variant: glib::Variant,
}

/// An option the app asks along with the file: a check box (no options) or
/// a list to pick from.
#[derive(Debug, Clone)]
pub struct Choice {
    pub id: String,
    pub label: String,
    pub options: Vec<(String, String)>,
    pub default: String,
}

#[derive(Debug, Clone)]
pub struct Request {
    pub mode: Mode,
    pub title: String,
    pub accept_label: Option<String>,
    pub folder: Option<PathBuf>,
    pub filters: Vec<Filter>,
    pub current_filter: Option<usize>,
    pub choices: Vec<Choice>,
}

/// What was picked.
#[derive(Debug, Clone)]
pub struct Answer {
    pub uris: Vec<String>,
    /// The filter in use, as the app sent it.
    pub filter: Option<glib::Variant>,
    /// Each choice's id and value ("true"/"false" for check boxes).
    pub choices: Vec<(String, String)>,
}

type Done = Box<dyn FnOnce(Option<Answer>)>;

pub struct Picker {
    mode: Mode,
    done: RefCell<Option<Done>>,
    accept: gtk::Button,
    accept_label: String,
    name: gtk::Entry,
    filters: Vec<Filter>,
    /// The filters as the view's test, built once so the view refilters
    /// only when the choice changes
    tests: Vec<TypeFilter>,
    dropdown: gtk::DropDown,
    choices: Vec<Choice>,
    choice_actions: gio::SimpleActionGroup,
    /// The selection last seen, so only a new pick renames (saving)
    last_pick: RefCell<Option<String>>,
}

/// The view's test for one filter: the name's pattern or the file's type.
fn type_test(f: &FileFilter) -> TypeFilter {
    let f = f.clone();
    Rc::new(move |item: &FileItem| {
        let name = item.name();
        let mut ct = item.content_type();
        if ct.is_empty() {
            ct = gio::content_type_guess(Some(name.as_str()), None).0.to_string();
        }
        let mime = gio::content_type_get_mime_type(&ct).map(|m| m.to_string()).unwrap_or_else(|| ct.clone());
        f.matches(&name, &mime, |_, rule| !rule.contains('*') && gio::content_type_is_a(&ct, &gio::content_type_from_mime_type(rule).map(|c| c.to_string()).unwrap_or_else(|| rule.to_string())))
    })
}

/// The options menu: a check box per yes/no choice, a list per other.
fn choices_menu(choices: &[Choice], group: &gio::SimpleActionGroup) -> gio::Menu {
    let menu = gio::Menu::new();
    for (i, c) in choices.iter().enumerate() {
        let action = format!("c{i}");
        if c.options.is_empty() {
            group.add_action(&gio::SimpleAction::new_stateful(&action, None, &(c.default == "true").to_variant()));
            menu.append(Some(&c.label), Some(&format!("choices.{action}")));
        } else {
            let fallback = c.options.first().map(|o| o.0.clone()).unwrap_or_default();
            let start = if c.options.iter().any(|o| o.0 == c.default) { c.default.clone() } else { fallback };
            group.add_action(&gio::SimpleAction::new_stateful(&action, Some(glib::VariantTy::STRING), &start.to_variant()));
            let section = gio::Menu::new();
            for (id, label) in &c.options {
                let item = gio::MenuItem::new(Some(label), None);
                item.set_action_and_target_value(Some(&format!("choices.{action}")), Some(&id.to_variant()));
                section.append_item(&item);
            }
            menu.append_section(Some(&c.label), &section);
        }
    }
    menu
}

/// Open a picker window for `req`.
pub fn open(app: &adw::Application, folder_views: Rc<RefCell<tuck_core::settings::FolderViews>>, req: Request, done: impl FnOnce(Option<Answer>) + 'static) -> Window {
    let w = Window::new(app, folder_views);
    let start = req.folder.clone().filter(|p| p.is_dir()).unwrap_or_else(tuck_core::paths::home);
    w.open_tab(gio::File::for_path(start), true);

    let (verb, default_title) = match &req.mode {
        Mode::Open { directory: true, multiple: true } => ("_Select", t("Select Folders")),
        Mode::Open { directory: true, .. } => ("_Select", t("Select a Folder")),
        Mode::Open { multiple: true, .. } => ("_Select", t("Select Files")),
        Mode::Open { .. } => ("_Select", t("Select a File")),
        Mode::Save { .. } => ("_Save", t("Save File")),
        Mode::SaveFiles { .. } => ("_Save", t("Save Files")),
    };
    let accept_label = req.accept_label.clone().filter(|l| !l.is_empty()).unwrap_or_else(|| verb.to_string());
    let pill = |label: &str, suggested: bool| {
        let b = gtk::Button::builder().label(label).use_underline(true).valign(gtk::Align::Center).css_classes(["pill"]).build();
        if suggested {
            b.add_css_class("suggested-action");
        }
        b
    };
    let accept = pill(&accept_label, true);
    let cancel = pill("_Cancel", false);
    let name = gtk::Entry::builder().valign(gtk::Align::Center).max_width_chars(30).width_chars(24).activates_default(true).tooltip_text(t("File Name")).build();
    name.update_property(&[gtk::accessible::Property::Label(t("File Name"))]);

    // Format dropdown: the app's filters, by name
    let names: Vec<&str> = req.filters.iter().map(|f| f.filter.name.as_str()).collect();
    let dropdown = gtk::DropDown::from_strings(&names);
    dropdown.set_valign(gtk::Align::Center);
    dropdown.set_tooltip_text(Some(t("Visible Files Filter")));
    dropdown.add_css_class("flat-dropdown");
    dropdown.set_visible(!req.filters.is_empty());
    if let Some(i) = req.current_filter {
        dropdown.set_selected(i as u32);
    }

    // The app's choices
    let choice_actions = gio::SimpleActionGroup::new();
    let options = gtk::MenuButton::builder()
        .icon_name("emblem-system-symbolic")
        .tooltip_text(t("Show Options"))
        .valign(gtk::Align::Center)
        .menu_model(&choices_menu(&req.choices, &choice_actions))
        .visible(!req.choices.is_empty())
        .build();
    options.update_property(&[gtk::accessible::Property::Label(t("Show Options"))]);

    let start_box = gtk::Box::builder().css_classes(["toolbar"]).build();
    start_box.append(&dropdown);
    let end_box = gtk::Box::builder().css_classes(["toolbar"]).build();
    end_box.append(&options);
    end_box.append(&cancel);
    end_box.append(&accept);
    let bar = gtk::CenterBox::builder().css_classes(["picker-bar"]).build();
    bar.set_start_widget(Some(&start_box));
    bar.set_end_widget(Some(&end_box));
    if let Mode::Save { name: n } = &req.mode {
        name.set_text(n);
        bar.set_center_widget(Some(&name));
    }
    bar.insert_action_group("choices", Some(&choice_actions));

    let tests = req.filters.iter().map(|f| type_test(&f.filter)).collect();
    let picker = Rc::new(Picker {
        mode: req.mode.clone(),
        done: RefCell::new(Some(Box::new(done))),
        accept: accept.clone(),
        accept_label,
        name: name.clone(),
        filters: req.filters.clone(),
        tests,
        dropdown: dropdown.clone(),
        choices: req.choices.clone(),
        choice_actions,
        last_pick: RefCell::default(),
    });
    let title = if req.title.is_empty() { default_title.to_string() } else { req.title.clone() };
    w.set_picker(picker.clone(), bar.upcast_ref(), &title);
    let gw = w.gtk_window();
    gw.set_title(Some(&title));
    gw.set_default_widget(Some(&accept));

    let weak = w.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(w) = Window::from_weak(&weak) {
            w.gtk_window().close();
        }
    });
    // Escape cancels, once nothing inside wanted it (search, rename, menus)
    let keys = gtk::EventControllerKey::new();
    let weak = w.downgrade();
    keys.connect_key_pressed(move |_, key, _, mods| {
        if key == gtk::gdk::Key::Escape && mods.is_empty() && let Some(w) = Window::from_weak(&weak) {
            w.gtk_window().close();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    gw.add_controller(keys);
    let (weak, pk) = (w.downgrade(), picker.clone());
    accept.connect_clicked(move |_| {
        if let Some(w) = Window::from_weak(&weak) {
            pk.accept(&w);
        }
    });
    for watch in [name.upcast_ref::<glib::Object>(), dropdown.upcast_ref()] {
        let (weak, pk) = (w.downgrade(), picker.clone());
        let resync = move || {
            if let Some(w) = Window::from_weak(&weak) {
                pk.sync(&w);
            }
        };
        if let Some(e) = watch.downcast_ref::<gtk::Entry>() {
            e.connect_changed(move |_| resync());
        } else if let Some(d) = watch.downcast_ref::<gtk::DropDown>() {
            d.connect_selected_notify(move |_| resync());
        }
    }
    picker.sync(&w);
    w.present();
    if matches!(req.mode, Mode::Save { .. }) {
        // Ready to type, with the name selected up to its extension.
        let stem = tuck_core::names::split_ext(&name.text()).0.chars().count() as i32;
        name.grab_focus();
        name.select_region(0, stem);
    }
    w
}

/// Nautilus's floating bar text for a selection.
fn selection_text(sel: &[FileItem]) -> Option<String> {
    let size: u64 = sel.iter().filter(|i| !i.is_dir()).map(|i| i.meta().size).sum();
    let files = sel.iter().any(|i| !i.is_dir());
    let text = match sel {
        [] => return None,
        [one] if one.is_dir() => tr!("“{}” selected", one.name()),
        [one] => tr!("“{}” selected ({})", one.name(), glib::format_size(size)),
        more if files => tr!("{} items selected ({})", more.len(), glib::format_size(size)),
        more => tr!("{} folders selected", more.len()),
    };
    Some(text)
}

fn uri(p: &std::path::Path) -> String {
    gio::File::for_path(p).uri().to_string()
}

/// An address as other apps can be handed it. xdg-desktop-portal passes on
/// `file://` only and drops the rest without a word, so an app that was given
/// `smb://nas/media/a.png` heard that nothing was picked. GVfs shows such a
/// file as a local one too, and that is what goes out. (GIO turns even that
/// path back into the `smb://` address, hence not `File::for_path(p).uri()`.)
fn for_apps(uri: String) -> String {
    if uri.starts_with("file://") {
        return uri;
    }
    let local = gio::File::for_uri(&uri).path().and_then(|p| glib::filename_to_uri(p, None).ok());
    local.map_or(uri, Into::into)
}

impl Picker {
    fn selection(&self, w: &Window) -> Vec<FileItem> {
        w.active_pane().map(|p| p.selected_items()).unwrap_or_default()
    }

    fn folder(&self, w: &Window) -> Option<PathBuf> {
        w.active_pane().and_then(|p| p.path())
    }

    /// The filter the dropdown shows.
    fn current(&self) -> Option<usize> {
        let i = self.dropdown.selected() as usize;
        (i < self.filters.len()).then_some(i)
    }

    /// Follow the selection, the name and the filter: the view's filter,
    /// the floating selection, and whether (and as what) the button works.
    pub fn sync(&self, w: &Window) {
        let sel = self.selection(w);
        if let Some(p) = w.active_pane() {
            p.set_type_filter(self.current().map(|i| self.tests[i].clone()));
        }
        w.set_picker_status(selection_text(&sel).as_deref());
        // Saving: picking a file takes its name (to replace it), as Nautilus
        let pick = match sel.as_slice() {
            [one] if !one.is_dir() => Some(one.name()),
            _ => None,
        };
        if *self.last_pick.borrow() != pick {
            self.last_pick.replace(pick.clone());
            if let (Mode::Save { .. }, Some(n)) = (&self.mode, pick) {
                self.name.set_text(&n);
            }
        }
        // Saving over a file: the button says so, in red (as Nautilus)
        let replaces = matches!(self.mode, Mode::Save { .. })
            && self.folder(w).is_some_and(|d| {
                let n = self.name.text();
                let n = n.trim();
                !n.is_empty() && d.join(n).is_file()
            });
        self.accept.set_label(if replaces { "_Replace" } else { &self.accept_label });
        if replaces {
            self.accept.remove_css_class("suggested-action");
            self.accept.add_css_class("destructive-action");
        } else {
            self.accept.remove_css_class("destructive-action");
            self.accept.add_css_class("suggested-action");
        }
        let ok = match &self.mode {
            Mode::Open { directory: true, .. } => self.folder(w).is_some() || sel.iter().any(|i| i.is_dir()),
            Mode::Open { .. } => !sel.is_empty(),
            Mode::Save { .. } => tuck_core::names::validate(self.name.text().trim()).is_ok() && self.folder(w).is_some(),
            Mode::SaveFiles { .. } => self.folder(w).is_some(),
        };
        self.accept.set_sensitive(ok);
    }

    /// The window was closed without picking.
    pub fn cancel(&self) {
        if let Some(d) = self.done.borrow_mut().take() {
            d(None);
        }
    }

    fn finish(&self, w: &Window, uris: Vec<String>) {
        if let Some(d) = self.done.borrow_mut().take() {
            let choices = self
                .choices
                .iter()
                .enumerate()
                .filter_map(|(i, c)| {
                    let state = self.choice_actions.action_state(&format!("c{i}"))?;
                    let value = state.get::<bool>().map(|b| b.to_string()).or_else(|| state.get::<String>())?;
                    Some((c.id.clone(), value))
                })
                .collect();
            let filter = self.current().map(|i| self.filters[i].variant.clone());
            let uris = uris.into_iter().map(for_apps).collect();
            d(Some(Answer { uris, filter, choices }));
        }
        w.gtk_window().close();
    }

    /// Double-click or Enter on files.
    pub fn activated(&self, w: &Window, files: Vec<FileItem>) {
        match &self.mode {
            Mode::Open { directory: false, multiple } => {
                let mut uris: Vec<String> = files.iter().map(|f| f.target().uri().to_string()).collect();
                if !multiple {
                    uris.truncate(1);
                }
                if !uris.is_empty() {
                    self.finish(w, uris);
                }
            }
            // Saving: a file's name becomes the new name (to replace it).
            Mode::Save { .. } => {
                if let Some(f) = files.first() {
                    self.name.set_text(&f.name());
                    self.name.grab_focus();
                }
            }
            _ => {}
        }
    }

    fn accept(&self, w: &Window) {
        let sel = self.selection(w);
        match &self.mode {
            Mode::Open { directory: false, multiple } => {
                // Only folders selected: go into the first, like double-click.
                if sel.iter().all(|i| i.is_dir()) {
                    if let (Some(d), Some(p)) = (sel.first(), w.active_pane()) {
                        p.navigate(d.target());
                    }
                    return;
                }
                let mut uris: Vec<String> = sel.iter().filter(|i| !i.is_dir()).map(|i| i.target().uri().to_string()).collect();
                if !multiple {
                    uris.truncate(1);
                }
                self.finish(w, uris);
            }
            Mode::Open { directory: true, multiple } => {
                let mut uris: Vec<String> = sel.iter().filter(|i| i.is_dir()).map(|i| i.target().uri().to_string()).collect();
                if uris.is_empty()
                    && let Some(p) = w.active_pane()
                {
                    uris.push(p.location().uri().to_string());
                }
                if !multiple {
                    uris.truncate(1);
                }
                self.finish(w, uris);
            }
            Mode::Save { .. } => {
                let Some(dir) = self.folder(w) else { return };
                let name = self.name.text().trim().to_string();
                let target = dir.join(&name);
                if target.is_dir() {
                    // Typed a folder's name: open it.
                    if let Some(p) = w.active_pane() {
                        p.navigate(gio::File::for_path(&target));
                    }
                    return;
                }
                self.confirm_then(w, vec![target]);
            }
            Mode::SaveFiles { names } => {
                let dir = match sel.as_slice() {
                    [one] if one.is_dir() => one.path(),
                    _ => self.folder(w),
                };
                let Some(dir) = dir else { return };
                self.confirm_then(w, names.iter().map(|n| dir.join(n)).collect());
            }
        }
    }

    /// Ask before replacing files that exist, then answer.
    fn confirm_then(&self, w: &Window, targets: Vec<PathBuf>) {
        let existing: Vec<String> = targets.iter().filter(|t| t.exists()).filter_map(|t| t.file_name()).map(|n| n.to_string_lossy().into_owned()).collect();
        let uris: Vec<String> = targets.iter().map(|t| uri(t)).collect();
        if existing.is_empty() {
            self.finish(w, uris);
            return;
        }
        let (heading, body) = match existing.as_slice() {
            // Nautilus's wording
            [one] => {
                let folder = targets.first().and_then(|t| t.parent()).and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into());
                (t("Replace When Saving?").to_string(), tr!("“{}” already exists in “{}”. Saving will replace or overwrite its contents.", one, folder))
            }
            more => (tr!("Replace {} Files?", more.len()), tr!("These already exist: {}.", more.join(", "))),
        };
        let weak = w.downgrade();
        let picker = w.picker();
        glib::MainContext::default().spawn_local(async move {
            let (Some(w), Some(pk)) = (Window::from_weak(&weak), picker) else { return };
            if crate::dialogs::confirm(&w.gtk_window().upcast(), &heading, &body, "_Replace").await {
                pk.finish(&w, uris);
            }
        });
    }
}
