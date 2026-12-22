// SPDX-License-Identifier: GPL-3.0-or-later
//! How a place is written wherever the window names it (the address bar,
//! Info, Properties, Copy Path…): a path on this computer, "~" for the home
//! folder; an address for one on another, "smb://nas/media", never GVfs's
//! local stand-in for it (/run/user/…/gvfs/smb-share:server=nas,share=media).

use gtk::gio;
use gtk::gio::prelude::*;
use tuck_core::{paths, remote};

/// The address of a place that is not a local folder
pub fn uri(file: &gio::File) -> Option<String> {
    let own = !file.has_uri_scheme("file");
    match file.path() {
        Some(p) if remote::is_gvfs(&p) => if own { Some(file.uri().to_string()) } else { remote::uri_of_gvfs(&p) },
        Some(_) => None,
        None => own.then(|| file.uri().to_string()),
    }
}

/// A server's name where its address is not being written out: the one its
/// bookmark was given, else its host
pub fn server_name(uri: &str) -> Option<String> {
    tuck_core::bookmarks::server_label(&tuck_core::bookmarks::load(), uri)
        // (a phone or a camera by its maker and model, not GVfs's USB serial)
        .or_else(|| tuck_core::devname::from_uri(uri))
        .or_else(|| remote::host(uri).map(String::from))
}

/// As shown: "~/Music", "smb://nas/media/My Films"
pub fn text(file: &gio::File) -> String {
    written(file, true)
}

/// As copied: the whole path, "/home/ann/Music"
pub fn full(file: &gio::File) -> String {
    written(file, false)
}

fn written(file: &gio::File, tilde: bool) -> String {
    match (uri(file), file.path()) {
        (Some(u), _) => remote::readable(&u),
        // (inside an archive opened as a folder: the archive's path)
        (None, Some(p)) if tilde => paths::display(&crate::archives_ui::shown_path(&p).unwrap_or(p), &paths::home()),
        (None, Some(p)) => p.display().to_string(),
        (None, None) => file.uri().to_string(),
    }
}
