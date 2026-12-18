// SPDX-License-Identifier: GPL-3.0-or-later
//! Type-ahead selection: typing a few letters jumps to the next matching name.

/// Index of the first name, searching from `start` and wrapping, that starts
/// with `prefix` (case-insensitive). Falls back to a substring match.
pub fn find<S: AsRef<str>>(names: &[S], prefix: &str, start: usize) -> Option<usize> {
    if names.is_empty() || prefix.is_empty() {
        return None;
    }
    let needle = prefix.to_lowercase();
    let n = names.len();
    let start = start.min(n - 1);
    let order = (0..n).map(|i| (start + i) % n);
    let lowered: Vec<String> = names.iter().map(|s| s.as_ref().to_lowercase()).collect();
    order
        .clone()
        .find(|&i| lowered[i].starts_with(&needle))
        .or_else(|| order.into_iter().find(|&i| lowered[i].contains(&needle)))
}

/// What typing `query` picks, with `selected` the item selected now: one
/// letter goes to the next name starting with it (through folders and
/// files alike, wrapping); more letters narrow from the current item. The
/// same letter pressed again quickly ("dd") cycles like a single one does,
/// unless a name really starts with "dd".
pub fn select<S: AsRef<str>>(names: &[S], query: &str, selected: Option<usize>) -> Option<usize> {
    let mut chars = query.chars();
    let first = chars.next()?;
    let repeated = query.chars().count() > 1 && chars.all(|c| c == first);
    let next = selected.map_or(0, |s| s + 1);
    if repeated {
        let q = query.to_lowercase();
        if !names.iter().any(|n| n.as_ref().to_lowercase().starts_with(&q)) {
            return find(names, &first.to_string(), next);
        }
    }
    if query.chars().count() == 1 {
        return find(names, query, next);
    }
    find(names, query, selected.unwrap_or(0))
}

/// Accumulates keystrokes and resets after a pause, like Dolphin.
#[derive(Debug, Default)]
pub struct Buffer {
    text: String,
    last_ms: u64,
}

impl Buffer {
    pub const TIMEOUT_MS: u64 = 1000;

    /// Feed one character typed at time `now_ms`; returns the current query.
    pub fn push(&mut self, c: char, now_ms: u64) -> &str {
        if now_ms.saturating_sub(self.last_ms) > Self::TIMEOUT_MS {
            self.text.clear();
        }
        self.last_ms = now_ms;
        self.text.push(c);
        &self.text
    }

    pub fn clear(&mut self) {
        self.text.clear();
    }

    /// Is the user in the middle of typing a name? Then Space is part of
    /// the name, not "Quick Look".
    pub fn active(&self, now_ms: u64) -> bool {
        !self.text.is_empty() && now_ms.saturating_sub(self.last_ms) <= Self::TIMEOUT_MS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_prefix_from_start_and_wraps() {
        let names = ["Apple", "banana", "Berry", "cherry"];
        assert_eq!(find(&names, "b", 0), Some(1));
        assert_eq!(find(&names, "b", 2), Some(2));
        assert_eq!(find(&names, "a", 2), Some(0));
        assert_eq!(find(&names, "ERR", 0), Some(2), "substring fallback");
        assert_eq!(find(&names, "zz", 0), None);
        assert_eq!(find::<&str>(&[], "a", 0), None);
    }

    #[test]
    fn letters_go_through_folders_and_files() {
        // (folders first, then files)
        let names = ["Desktop", "Documents", "Music", "debug.log", "draft.txt", "notes.md"];
        assert_eq!(select(&names, "d", None), Some(0));
        assert_eq!(select(&names, "d", Some(1)), Some(3), "from the last folder on to a file");
        assert_eq!(select(&names, "d", Some(4)), Some(0), "and round to the folders");
        // (the same letter quickly: still the next one, not stuck)
        assert_eq!(select(&names, "dd", Some(1)), Some(3));
        assert_eq!(select(&names, "ddd", Some(3)), Some(4));
        // (letters that make a name: narrowing from where it is)
        assert_eq!(select(&names, "dr", Some(0)), Some(4));
        assert_eq!(select(&names, "do", Some(1)), Some(1));
        assert_eq!(select(&["Addams", "add.txt", "b"], "dd", Some(2)), Some(0), "a name with the letters itself");
    }

    #[test]
    fn buffer_resets_after_timeout() {
        let mut b = Buffer::default();
        b.push('a', 10_000);
        assert_eq!(b.push('b', 10_500), "ab");
        assert_eq!(b.push('c', 12_000), "c");
        assert!(b.active(12_500));
        assert!(!b.active(13_500));
        assert!(!Buffer::default().active(0));
    }
}
