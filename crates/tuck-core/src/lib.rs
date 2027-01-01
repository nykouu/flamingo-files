// SPDX-License-Identifier: GPL-3.0-or-later
//! UI-free core of Flamingo Files, the file manager.
//!
//! Nothing in this crate depends on GTK. The application crate feeds it plain
//! data and gets plain data back, which keeps all of this unit-testable.

pub mod addons;
pub mod album;
pub mod archive;
pub mod blend;
pub mod filefilter;
pub mod i18n;
pub mod filemanager;
pub mod netdiscover;
pub mod textscheme;
pub mod bookmarks;
pub mod casefold;
pub mod cleaner;
pub mod details;
pub mod reader;
pub mod devname;
pub mod webdrop;
pub mod dirsize;
pub mod foldericons;
pub mod hiddenset;
pub mod driveicons;
pub mod drives;
pub mod entry;
pub mod format;
pub mod git;
pub mod icons;
pub mod install;
pub mod group;
pub mod listing;
pub mod fonts;
pub mod media;
pub mod meta;
pub mod model3d;
pub mod musictags;
pub mod names;
pub mod ops;
pub mod paths;
pub mod perms;
pub mod photo;
pub mod psd;
pub mod qemu;
pub mod vectorcraft;
pub mod wireguard;
pub mod portal;
pub mod preview;
pub mod remote;
pub mod rom;
pub mod search;
pub mod servicemenu;
pub mod settings;
pub mod sort;
pub mod terminal;
pub mod theme;
pub mod thumbs;
pub mod trash;
pub mod typeahead;
pub mod undo;
pub mod update;
pub mod vgm;

pub use entry::{EntryKind, EntryMeta};
