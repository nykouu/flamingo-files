// SPDX-License-Identifier: GPL-3.0-or-later
//! Copying, moving and deleting through GIO, for an administrator's folder
//! (crate::admin_ui): no windows here. Runs on a job's thread.

use gtk::prelude::*;
use gtk::{gio, glib};
use std::path::{Path, PathBuf};
use tuck_core::i18n::t;
use tuck_core::ops::{Cancel, ConflictInfo, Mode, Observer, OpError, Progress, Resolution};
use tuck_core::names;

/// The path an administrator's file has on the disk (its own for others)
pub fn disk_path(f: &gio::File) -> PathBuf {
    f.path()
        .or_else(|| gio::File::for_uri(&f.uri().replacen("admin://", "file://", 1)).path())
        .unwrap_or_else(|| PathBuf::from(f.uri().as_str()))
}

pub fn name_of(f: &gio::File) -> String {
    f.basename().map(|b| b.to_string_lossy().into_owned()).unwrap_or_else(|| f.uri().to_string())
}

const NOFOLLOW: gio::FileQueryInfoFlags = gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS;

pub fn kind(f: &gio::File) -> Option<gio::FileType> {
    match f.query_file_type(NOFOLLOW, gio::Cancellable::NONE) {
        gio::FileType::Unknown => None,
        k => Some(k),
    }
}

fn is_dir(f: &gio::File) -> bool {
    kind(f) == Some(gio::FileType::Directory)
}

pub fn unique_in(dir: &gio::File, name: &str) -> String {
    // (`unique_name` looks in a folder on the disk, which this user may not
    // be able to read: asked of GVfs instead)
    names::unique_name(Path::new("/dev/null"), name, &|n| kind(&dir.child(n)).is_some())
}

pub fn error(f: &gio::File, e: &glib::Error) -> OpError {
    OpError::new(&disk_path(f), format!("“{}”: {}", name_of(f), e.message()), "")
}

pub struct Work<'a> {
    obs: &'a mut dyn Observer,
    cancel: &'a Cancel,
    stop: gio::Cancellable,
    at: Progress,
    /// What was answered for all the conflicts left
    always: Option<Resolution>,
}

/// How an item ended
enum Done {
    At(gio::File),
    Skipped,
}

impl<'a> Work<'a> {
    pub fn new(obs: &'a mut dyn Observer, cancel: &'a Cancel) -> Self {
        Work { obs, cancel, stop: gio::Cancellable::new(), at: Progress::default(), always: None }
    }

    fn check(&self) -> Result<(), glib::Error> {
        if self.cancel.is_cancelled() {
            self.stop.cancel();
        }
        self.stop.set_error_if_cancelled()
    }

    /// Bytes and files under `f`, for the progress bar
    pub fn measure(&mut self, f: &gio::File) -> Result<(), glib::Error> {
        self.check()?;
        let info = f.query_info("standard::type,standard::size", NOFOLLOW, Some(&self.stop))?;
        self.at.files_total += 1;
        if info.file_type() == gio::FileType::Directory {
            for c in self.children(f)? {
                self.measure(&c)?;
            }
        } else {
            self.at.bytes_total += info.size().max(0) as u64;
        }
        Ok(())
    }

    fn children(&self, dir: &gio::File) -> Result<Vec<gio::File>, glib::Error> {
        let list = dir.enumerate_children("standard::name", NOFOLLOW, Some(&self.stop))?;
        let mut out = Vec::new();
        while let Some(i) = list.next_file(Some(&self.stop))? {
            out.push(dir.child(i.name()));
        }
        Ok(out)
    }

    fn step(&mut self, f: &gio::File) {
        self.at.files_done += 1;
        self.at.current = name_of(f);
        self.obs.progress(&self.at);
    }

    pub fn delete(&mut self, f: &gio::File) -> Result<(), glib::Error> {
        self.check()?;
        // (never through a link: the link goes, not what it points to)
        if is_dir(f) {
            for c in self.children(f)? {
                self.delete(&c)?;
            }
        }
        f.delete(Some(&self.stop))?;
        self.step(f);
        Ok(())
    }

    /// One item into `dir` under `name`, asking when that is taken
    fn place(&mut self, mode: Mode, src: &gio::File, dir: &gio::File, name: &str) -> Result<Done, glib::Error> {
        self.check()?;
        let src_dir = is_dir(src);
        let mut to = dir.child(name);
        let here = disk_path(src);
        if src_dir && disk_path(dir).starts_with(&here) {
            return Err(glib::Error::new(gio::IOErrorEnum::WouldRecurse, t("A folder can't be put inside itself.")));
        }
        let mut replace = false;
        if disk_path(&to) == here {
            if mode == Mode::Move {
                return Ok(Done::Skipped);
            }
            to = dir.child(unique_in(dir, name));
        } else if let Some(k) = kind(&to) {
            let to_dir = k == gio::FileType::Directory;
            let answer = match self.always {
                Some(a) => a,
                None => {
                    let c = ConflictInfo { source: here, dest: disk_path(&to), source_is_dir: src_dir, dest_is_dir: to_dir };
                    let (a, all) = self.obs.conflict(&c);
                    if all {
                        self.always = Some(a);
                    }
                    a
                }
            };
            match answer {
                Resolution::Skip => return Ok(Done::Skipped),
                Resolution::Cancel => {
                    self.cancel.cancel();
                    self.check()?;
                    return Ok(Done::Skipped);
                }
                Resolution::KeepBoth => to = dir.child(unique_in(dir, name)),
                Resolution::Replace | Resolution::Merge if src_dir && to_dir => {
                    for c in self.children(src)? {
                        let n = name_of_raw(&c);
                        self.place_raw(mode, &c, &to, &n)?;
                    }
                    // (what was skipped stays, and so does its folder)
                    if mode == Mode::Move && self.children(src)?.is_empty() {
                        src.delete(Some(&self.stop))?;
                    }
                    self.step(src);
                    return Ok(Done::At(to));
                }
                Resolution::Replace | Resolution::Merge => {
                    if src_dir || to_dir {
                        self.delete(&to)?;
                    } else {
                        replace = true;
                    }
                }
            }
        }
        if mode == Mode::Move {
            let flags = gio::FileCopyFlags::NOFOLLOW_SYMLINKS
                | gio::FileCopyFlags::NO_FALLBACK_FOR_MOVE
                | if replace { gio::FileCopyFlags::OVERWRITE } else { gio::FileCopyFlags::NONE };
            match src.move_(&to, flags, Some(&self.stop), None) {
                Ok(()) => {
                    self.step(src);
                    return Ok(Done::At(to));
                }
                // (from one side to the other, or from disk to disk: copied,
                // then deleted once the whole copy is there)
                Err(e)
                    if e.matches(gio::IOErrorEnum::NotSupported)
                        || e.matches(gio::IOErrorEnum::WouldRecurse)
                        || e.matches(gio::IOErrorEnum::NotMountableFile) => {}
                Err(e) => return Err(e),
            }
        }
        if let Err(e) = self.copy(src, &to, replace) {
            // (nothing half-done left behind; a file replaced is written
            // beside the old one by GIO and only then takes its place)
            if !replace {
                let _ = remove_all(&to);
            }
            return Err(e);
        }
        if mode == Mode::Move {
            self.delete(src)?;
        }
        Ok(Done::At(to))
    }

    fn place_raw(&mut self, mode: Mode, src: &gio::File, dir: &gio::File, name: &Path) -> Result<Done, glib::Error> {
        match name.to_str() {
            Some(n) => self.place(mode, src, dir, n),
            None => Err(glib::Error::new(gio::IOErrorEnum::InvalidFilename, t("Its name can't be read."))),
        }
    }

    fn copy(&mut self, src: &gio::File, to: &gio::File, replace: bool) -> Result<(), glib::Error> {
        self.check()?;
        if is_dir(src) {
            to.make_directory(Some(&self.stop))?;
            for c in self.children(src)? {
                self.copy(&c, &to.child(name_of_raw(&c)), false)?;
            }
            // (its permissions last: a folder nobody may write to is filled first)
            let _ = src.copy_attributes(to, gio::FileCopyFlags::NOFOLLOW_SYMLINKS, Some(&self.stop));
        } else {
            let flags = gio::FileCopyFlags::NOFOLLOW_SYMLINKS | if replace { gio::FileCopyFlags::OVERWRITE } else { gio::FileCopyFlags::NONE };
            let before = self.at.bytes_done;
            self.at.current = name_of(src);
            let (obs, at, cancel, stop) = (&mut *self.obs, &mut self.at, self.cancel, &self.stop);
            let mut tell = |now: i64, _: i64| {
                at.bytes_done = before + now.max(0) as u64;
                obs.progress(at);
                if cancel.is_cancelled() {
                    stop.cancel();
                }
            };
            src.copy(to, flags, Some(&self.stop), Some(&mut tell))?;
        }
        self.step(src);
        Ok(())
    }
}

fn name_of_raw(f: &gio::File) -> PathBuf {
    f.basename().unwrap_or_default()
}

fn remove_all(f: &gio::File) -> Result<(), glib::Error> {
    if is_dir(f) {
        let list = f.enumerate_children("standard::name", NOFOLLOW, gio::Cancellable::NONE)?;
        while let Some(i) = list.next_file(gio::Cancellable::NONE)? {
            remove_all(&f.child(i.name()))?;
        }
    }
    f.delete(gio::Cancellable::NONE)
}

pub struct Outcome {
    pub made: Vec<gio::File>,
    pub errors: Vec<OpError>,
    pub cancelled: bool,
}

pub fn transfer(mode: Mode, sources: &[gio::File], dest: &gio::File, obs: &mut dyn Observer, cancel: &Cancel) -> Outcome {
    let mut w = Work::new(obs, cancel);
    let mut out = Outcome { made: Vec::new(), errors: Vec::new(), cancelled: false };
    for s in sources {
        // (only for the bar: what can't be read says so below)
        let _ = w.measure(s);
    }
    for s in sources {
        match w.place_raw(mode, s, dest, &name_of_raw(s)) {
            Ok(Done::At(f)) => out.made.push(f),
            Ok(Done::Skipped) => {}
            Err(e) if e.matches(gio::IOErrorEnum::Cancelled) => break,
            Err(e) => out.errors.push(error(s, &e)),
        }
    }
    out.cancelled = cancel.is_cancelled();
    out
}
