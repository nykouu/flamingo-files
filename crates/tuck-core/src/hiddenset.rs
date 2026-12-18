// SPDX-License-Identifier: GPL-3.0-or-later
//! Files and folders hidden in Flamingo Files alone (Properties › Hidden):
//! not renamed with a dot and not written into the folder, so every other
//! app still shows them. Kept by path in Flamingo Files' hidden.json; Show
//! Hidden Files shows them as it shows dot files. Moving or renaming one
//! with Flamingo Files keeps it hidden (`moved`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

fn file() -> PathBuf {
    crate::paths::config_dir().join("hidden.json")
}

fn set() -> &'static Mutex<HashSet<PathBuf>> {
    static SET: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    SET.get_or_init(|| {
        let list: Vec<PathBuf> = std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        Mutex::new(list.into_iter().collect())
    })
}

fn save(s: &HashSet<PathBuf>) -> std::io::Result<()> {
    let mut list: Vec<&PathBuf> = s.iter().collect();
    list.sort();
    let f = file();
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = f.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&list).unwrap_or_default())?;
    std::fs::rename(tmp, f)
}

/// Is `path` hidden in Flamingo Files? (a hash lookup: cheap per item)
pub fn contains(path: &Path) -> bool {
    let s = set().lock().unwrap_or_else(|e| e.into_inner());
    !s.is_empty() && s.contains(path)
}

/// Hide `path` in Flamingo Files, or show it again
pub fn set_hidden(path: &Path, hidden: bool) -> std::io::Result<()> {
    let mut s = set().lock().unwrap_or_else(|e| e.into_inner());
    let changed = if hidden { s.insert(path.to_path_buf()) } else { s.remove(path) };
    if changed { save(&s) } else { Ok(()) }
}

/// A file or folder moved or renamed: what was hidden at `from` (or inside
/// it) is hidden at `to`
pub fn moved(from: &Path, to: &Path) {
    let mut s = set().lock().unwrap_or_else(|e| e.into_inner());
    let hit: Vec<PathBuf> = s.iter().filter(|p| p.starts_with(from)).cloned().collect();
    if hit.is_empty() {
        return;
    }
    for p in hit {
        s.remove(&p);
        if let Ok(rest) = p.strip_prefix(from) {
            s.insert(if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) });
        }
    }
    let _ = save(&s);
}
