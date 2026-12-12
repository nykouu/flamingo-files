// SPDX-License-Identifier: GPL-3.0-or-later
//! File type filters as apps send them to a file picker (the portal's
//! `filters`: a name, then glob patterns and MIME types). A file shows when
//! any of the filter's rules matches it. Globs match case-insensitively, as
//! GTK's file chooser does.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rule {
    /// A shell-style pattern for the name: `*.png`, `IMG_????.jpg`, `[ab]*`.
    Glob(String),
    /// A MIME type, `image/*` or `*` allowed.
    Mime(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFilter {
    pub name: String,
    pub rules: Vec<Rule>,
}

impl FileFilter {
    /// Does a file called `name` of MIME type `mime` show? `is_a(mime,
    /// rule)` answers for subtypes (`text/x-python` is `text/plain`).
    pub fn matches(&self, name: &str, mime: &str, is_a: impl Fn(&str, &str) -> bool) -> bool {
        self.rules.iter().any(|r| match r {
            Rule::Glob(p) => glob_match(p, name),
            Rule::Mime(m) => mime_match(m, mime) || (!mime.is_empty() && is_a(mime, m)),
        })
    }
}

/// `mime` against a rule that may end in `/*` (or be `*`, `*/*`).
pub fn mime_match(rule: &str, mime: &str) -> bool {
    let rule = rule.trim().to_ascii_lowercase();
    let mime = mime.to_ascii_lowercase();
    match rule.as_str() {
        "*" | "*/*" => true,
        r => match r.strip_suffix("/*") {
            Some(major) => mime.split('/').next() == Some(major),
            None => r == mime,
        },
    }
}

/// Shell-style match of a whole name: `*`, `?`, `[abc]`, `[a-z]`, `[!x]`,
/// case-insensitive.
pub fn glob_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    // Iterative matcher with backtracking to the last `*`.
    let (mut pi, mut ni) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        let step = match p.get(pi) {
            Some('*') => {
                star = Some((pi, ni));
                pi += 1;
                continue;
            }
            Some('?') => Some(pi + 1),
            Some('[') => class(&p, pi, n[ni]),
            Some(&c) if c == n[ni] => Some(pi + 1),
            _ => None,
        };
        match step {
            Some(next) => {
                pi = next;
                ni += 1;
            }
            None => match star {
                Some((sp, sn)) => {
                    pi = sp + 1;
                    ni = sn + 1;
                    star = Some((sp, sn + 1));
                }
                None => return false,
            },
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

/// A `[...]` class at `p[at]`: where the pattern goes on if `c` is in it.
fn class(p: &[char], at: usize, c: char) -> Option<usize> {
    let mut i = at + 1;
    let negate = matches!(p.get(i), Some('!' | '^'));
    if negate {
        i += 1;
    }
    let mut found = false;
    let mut first = true;
    loop {
        let &lo = p.get(i)?;
        if lo == ']' && !first {
            break;
        }
        first = false;
        if p.get(i + 1) == Some(&'-') && p.get(i + 2).is_some_and(|&h| h != ']') {
            let hi = p[i + 2];
            found |= lo <= c && c <= hi;
            i += 3;
        } else {
            found |= lo == c;
            i += 1;
        }
    }
    (found != negate).then_some(i + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        assert!(glob_match("*.png", "aurora-over-iceland.png"));
        assert!(glob_match("*.png", "SHOT.PNG"));
        assert!(glob_match("*.PNG", "shot.png"));
        assert!(!glob_match("*.png", "shot.png.txt"));
        assert!(glob_match("IMG_????.jpg", "img_0042.jpg"));
        assert!(!glob_match("IMG_????.jpg", "img_042.jpg"));
        assert!(glob_match("*", ""));
        assert!(glob_match("*.[ch]", "main.c") && glob_match("*.[ch]", "x.h") && !glob_match("*.[ch]", "x.o"));
        assert!(glob_match("[a-c]*", "beta") && !glob_match("[!a-c]*", "beta"));
        assert!(glob_match("*a*b*", "xxaxxbxx") && !glob_match("*a*b", "xxaxxbxx"));
        assert!(glob_match("*.tar.gz", "backup.tar.gz"));
    }

    #[test]
    fn mimes_and_filters() {
        assert!(mime_match("image/*", "image/png") && !mime_match("image/*", "video/mp4"));
        assert!(mime_match("*", "application/x-anything") && mime_match("IMAGE/PNG", "image/png"));
        let images = FileFilter { name: "Images".into(), rules: vec![Rule::Mime("image/*".into()), Rule::Glob("*.xcf".into())] };
        let never = |_: &str, _: &str| false;
        assert!(images.matches("a.png", "image/png", never));
        assert!(images.matches("art.xcf", "application/octet-stream", never));
        assert!(!images.matches("notes.txt", "text/plain", never));
        // Subtypes come from the caller.
        let text = FileFilter { name: "Text".into(), rules: vec![Rule::Mime("text/plain".into())] };
        assert!(text.matches("x.py", "text/x-python", |m, r| m == "text/x-python" && r == "text/plain"));
        assert!(!FileFilter { name: "None".into(), rules: vec![] }.matches("a", "b/c", never));
    }
}
