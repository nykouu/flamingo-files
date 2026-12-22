// SPDX-License-Identifier: GPL-3.0-or-later
//! How a place is written wherever the window names it (the address bar,
//! Properties, Copy Path…): a path on this computer, "~" for the home
//! folder, and for a folder on another computer the path GVfs gives it
//! here (/run/user/…/gvfs/smb-share:server=nas,share=media), which other
//! programs can open; only one with no such path by its address
//! ("sftp://…" not connected). Where it is only named, not handed on (the
//! path's buttons, the Folders panel, Info), `label` gives the address:
//! "smb://nas/media". (Addresses everywhere, 2026-12-16, made the path one
//! other programs could not open: the owner's, 2026-12-22.)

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

/// As shown: "~/Music", "/run/user/1000/gvfs/smb-share:server=nas,share=media/My Films"
pub fn text(file: &gio::File) -> String {
    written(file, true, false)
}

/// As copied: the whole path, "/home/ann/Music"
pub fn full(file: &gio::File) -> String {
    written(file, false, false)
}

/// As named where it is not handed on: "~/Music", "smb://nas/media/My Films"
pub fn label(file: &gio::File) -> String {
    written(file, true, true)
}

fn written(file: &gio::File, tilde: bool, address: bool) -> String {
    match (uri(file), file.path()) {
        (Some(u), None) => remote::readable(&u),
        (Some(u), Some(_)) if address => remote::readable(&u),
        // (a folder on another computer: GVfs's path for it here, whole)
        (Some(_), Some(p)) => p.display().to_string(),
        // (inside an archive opened as a folder: the archive's path)
        (None, Some(p)) if tilde => paths::display(&crate::archives_ui::shown_path(&p).unwrap_or(p), &paths::home()),
        (None, Some(p)) => p.display().to_string(),
        (None, None) => file.uri().to_string(),
    }
}
