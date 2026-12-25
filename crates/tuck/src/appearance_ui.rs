// SPDX-License-Identifier: GPL-3.0-or-later
//! Preferences › Appearance: readability. Flamingo Files follows the
//! desktop's style, accent colour and icons, which Flamingo's Settings
//! choose (theme_ui), so Flamingo Files’ theme gallery, accent colours, icon styles
//! and theme files are not offered here.

use tuck_core::i18n::t;
use adw::prelude::*;
use tuck_core::settings::Density;

use crate::theme_ui;

/// Focus the first setting (Text Size), so the page opens at the top
/// rather than wherever GTK puts focus.
pub fn focus_current(page: &adw::PreferencesPage) {
    fn find(w: &gtk::Widget) -> Option<adw::SpinRow> {
        if let Some(t) = w.downcast_ref::<adw::SpinRow>() {
            return Some(t.clone());
        }
        let mut c = w.first_child();
        while let Some(ch) = c {
            if let Some(t) = find(&ch) {
                return Some(t);
            }
            c = ch.next_sibling();
        }
        None
    }
    if let Some(t) = find(page.upcast_ref()) {
        t.grab_focus();
    }
    page.scroll_to_top();
}

pub fn page(_dialog: &adw::PreferencesDialog) -> adw::PreferencesPage {
    let s = theme_ui::settings();
    let page = adw::PreferencesPage::builder().title(t("Appearance")).name("appearance").icon_name("tuck-preferences-symbolic").build();

    // ------------------------------------------------------ readability
    let access = adw::PreferencesGroup::builder().title(t("Readability")).build();
    page.add(&access);
    let text = adw::SpinRow::builder()
        .title(t("Text Size"))
        .subtitle(t("Percent of the normal size"))
        .adjustment(&gtk::Adjustment::new((s.text_scale * 100.0).round(), 80.0, 160.0, 10.0, 10.0, 0.0))
        .build();
    text.connect_value_notify(|r| {
        let v = r.value() / 100.0;
        theme_ui::update(|s| s.text_scale = v);
    });
    access.add(&text);
    let density = adw::ComboRow::builder()
        .title(t("Spacing"))
        .model(&gtk::StringList::new(&[t("Compact"), t("Comfortable"), t("Spacious")]))
        .selected(match s.density {
            Density::Compact => 0,
            Density::Comfortable => 1,
            Density::Spacious => 2,
        })
        .build();
    density.connect_selected_notify(|r| {
        let d = match r.selected() {
            0 => Density::Compact,
            2 => Density::Spacious,
            _ => Density::Comfortable,
        };
        theme_ui::update(|s| s.density = d);
    });
    access.add(&density);
    let motion = adw::SwitchRow::builder()
        .title(t("Reduce Motion"))
        .subtitle(t("Turn off animations, including animated GIF previews. Also off when your desktop asks for reduced motion"))
        .active(s.reduce_motion)
        .build();
    motion.connect_active_notify(|r| {
        let on = r.is_active();
        theme_ui::update(|s| s.reduce_motion = on);
    });
    access.add(&motion);

    page
}
