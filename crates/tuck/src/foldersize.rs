// SPDX-License-Identifier: GPL-3.0-or-later
//! Folder sizes, measured one at a time on a worker thread (Preferences ›
//! General › Folder Sizes). A view asks for a folder with `ask`; the answer
//! comes back on the main thread, and is kept for a minute. A pane that
//! moves on drops what it asked for (`drop_owner`), so a deep folder left
//! behind is not measured for nothing.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use gtk::glib;
use tuck_core::dirsize::{self, Place};
use tuck_core::ops::Cancel;

/// How long a measured size is used before it is measured again
const KEEP: Duration = Duration::from_secs(60);

type Callback = Box<dyn Fn(u64)>;
/// The folders still to measure, and the one being measured (with its cancel)
type Queue = (VecDeque<PathBuf>, Option<(PathBuf, Cancel)>);

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
}

struct State {
    shared: Arc<Shared>,
    /// Who waits for each folder: (owner, callback)
    waiting: HashMap<PathBuf, Vec<(u64, Callback)>>,
    known: HashMap<PathBuf, (u64, Instant)>,
    /// What each folder is on (network, local…), by folder
    places: HashMap<PathBuf, Place>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    /// (folder sizes on, on network shares too)
    static ENABLED: Cell<Option<(bool, bool)>> = const { Cell::new(None) };
    static NEXT_OWNER: Cell<u64> = const { Cell::new(1) };
}

/// A new owner id, one per view that asks
pub fn new_owner() -> u64 {
    NEXT_OWNER.with(|n| {
        let v = n.get();
        n.set(v + 1);
        v
    })
}

fn enabled() -> (bool, bool) {
    ENABLED.with(|e| {
        e.get().unwrap_or_else(|| {
            let s = crate::theme_ui::settings();
            let v = (s.folder_sizes, s.network_folder_sizes);
            e.set(Some(v));
            v
        })
    })
}

/// Preferences changed the settings: read them again
pub fn settings_changed() {
    ENABLED.with(|e| e.set(None));
    with_state(|s| s.known.clear());
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|st| {
        let mut st = st.borrow_mut();
        let s = st.get_or_insert_with(start);
        f(s)
    })
}

fn start() -> State {
    let shared = Arc::new(Shared::default());
    let (tx, rx) = async_channel::unbounded::<(PathBuf, Option<u64>)>();
    let sh = shared.clone();
    std::thread::Builder::new()
        .name("folder-sizes".into())
        .spawn(move || loop {
            let (path, cancel) = {
                let mut q = sh.queue.lock().unwrap();
                loop {
                    if let Some(p) = q.0.pop_front() {
                        let c = Cancel::new();
                        q.1 = Some((p.clone(), c.clone()));
                        break (p, c);
                    }
                    q = sh.wake.wait(q).unwrap();
                }
            };
            let size = dirsize::measure(&path, &cancel);
            sh.queue.lock().unwrap().1 = None;
            if tx.send_blocking((path, size)).is_err() {
                return;
            }
        })
        .expect("folder-sizes thread");
    glib::MainContext::default().spawn_local(async move {
        while let Ok((path, size)) = rx.recv().await {
            let waiting = with_state(|s| {
                if let Some(b) = size {
                    s.known.insert(path.clone(), (b, Instant::now()));
                }
                s.waiting.remove(&path).unwrap_or_default()
            });
            if let Some(b) = size {
                for (_, cb) in waiting {
                    cb(b);
                }
            }
        }
    });
    State { shared, waiting: HashMap::new(), known: HashMap::new(), places: HashMap::new() }
}

/// Should `path` be measured? (the settings, and what it is on)
pub fn wanted(path: &Path) -> bool {
    let (on, network) = enabled();
    if !on {
        return false;
    }
    let place = with_state(|s| {
        let dir = path.parent().unwrap_or(path).to_path_buf();
        *s.places.entry(dir).or_insert_with(|| dirsize::place(path))
    });
    match place {
        Place::Local => true,
        Place::Network => network,
        Place::Virtual => false,
    }
}

/// The size of `path` if it is known already; else measures it and calls
/// `done` with it (on the main thread). None also when it is not wanted.
pub fn ask(owner: u64, path: &Path, done: impl Fn(u64) + 'static) -> Option<u64> {
    if !wanted(path) {
        return None;
    }
    with_state(|s| {
        if let Some((b, at)) = s.known.get(path)
            && at.elapsed() < KEEP
        {
            return Some(*b);
        }
        let first = !s.waiting.contains_key(path);
        s.waiting.entry(path.to_path_buf()).or_default().push((owner, Box::new(done)));
        if first {
            let mut q = s.shared.queue.lock().unwrap();
            q.0.push_back(path.to_path_buf());
            s.shared.wake.notify_one();
        }
        None
    })
}

/// `owner` no longer needs what it asked for (its pane left the folder)
pub fn drop_owner(owner: u64) {
    with_state(|s| {
        let mut gone = Vec::new();
        s.waiting.retain(|p, list| {
            list.retain(|(o, _)| *o != owner);
            if list.is_empty() {
                gone.push(p.clone());
            }
            !list.is_empty()
        });
        if gone.is_empty() {
            return;
        }
        let mut q = s.shared.queue.lock().unwrap();
        q.0.retain(|p| !gone.contains(p));
        if let Some((p, c)) = &q.1
            && gone.contains(p)
        {
            c.cancel();
        }
    });
}

/// Measured sizes are measured again (the view was reloaded)
pub fn forget(path: &Path) {
    with_state(|s| s.known.retain(|p, _| !p.starts_with(path) && !path.starts_with(p)));
}
