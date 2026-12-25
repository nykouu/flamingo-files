// SPDX-License-Identifier: GPL-3.0-or-later
//! The text preview's colours: Flamingo's style when one is applied (see
//! `tuck_core::textscheme`), written as a style scheme into the cache and
//! read back through GtkSourceView's scheme manager; else Adwaita's.

use tuck_core::i18n::t;
use std::cell::Cell;

thread_local! {
    static SEARCHING: Cell<bool> = const { Cell::new(false) };
}

/// The scheme for a text preview, as of now (a style changed since is
/// picked up by the next preview).
pub fn scheme() -> Option<sourceview5::StyleScheme> {
    let manager = sourceview5::StyleSchemeManager::default();
    let xml = std::fs::read_to_string(tuck_core::textscheme::theme_file()).ok().and_then(|t| tuck_core::textscheme::from_theme(&t));
    if let Some(xml) = xml {
        let dir = tuck_core::paths::cache_dir().join("styles");
        let file = dir.join(format!("{}.xml", tuck_core::textscheme::ID));
        let changed = std::fs::read_to_string(&file).ok().as_deref() != Some(xml.as_str());
        if changed {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(&file, &xml);
        }
        if !SEARCHING.with(|s| s.replace(true)) {
            manager.append_search_path(&dir.to_string_lossy());
        } else if changed {
            manager.force_rescan();
        }
        if let Some(s) = manager.scheme(tuck_core::textscheme::ID) {
            return Some(s);
        }
    }
    let dark = adw::StyleManager::default().is_dark();
    manager.scheme(if dark { "Adwaita-dark" } else { t("Adwaita") })
}
