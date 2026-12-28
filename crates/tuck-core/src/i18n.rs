// SPDX-License-Identifier: GPL-3.0-or-later
//! Translations. The texts are written in English in the code and looked up
//! here in the user's language: `t("Copy")`, `tr!("Copied {} items", n)`
//! for a text with values in it, `tn("{} item", "{} items", n)` for one
//! that changes with a number. The catalogues are po/LANG.po, built into
//! the program (nothing to install, the same on every distribution);
//! po/flamingo-files.pot lists every text (tools/i18n.py writes it).
//!
//! A translated text may put its values in another order with `{0}`,
//! `{1}`… in place of `{}`.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;

/// The languages there are catalogues for, and the catalogues
static CATALOGS: &[(&str, &str)] = &[
    ("de", include_str!("../../../po/de.po")),
    ("es", include_str!("../../../po/es.po")),
    ("fr", include_str!("../../../po/fr.po")),
    ("pt_BR", include_str!("../../../po/pt_BR.po")),
];

struct Catalog {
    lang: &'static str,
    texts: HashMap<&'static str, &'static str>,
    plurals: HashMap<&'static str, (&'static str, &'static str)>,
}

/// The user's language among the catalogues: LANGUAGE (a list), then
/// LC_ALL, LC_MESSAGES and LANG, as gettext reads them ("pt" finds pt_BR)
pub fn language() -> Option<&'static str> {
    let mut wanted: Vec<String> = Vec::new();
    let lc = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty()));
    // (LANGUAGE counts only when the locale is not C, as in gettext)
    if lc.as_deref().is_some_and(|l| l != "C" && l != "POSIX")
        && let Ok(list) = std::env::var("LANGUAGE")
    {
        wanted.extend(list.split(':').filter(|s| !s.is_empty()).map(str::to_string));
    }
    wanted.extend(lc);
    for w in wanted {
        let w = w.split(['.', '@']).next().unwrap_or("");
        if w.starts_with("en") {
            return None;
        }
        if let Some((l, _)) = CATALOGS.iter().find(|(l, _)| *l == w) {
            return Some(l);
        }
        let base = w.split('_').next().unwrap_or("");
        if let Some((l, _)) = CATALOGS.iter().find(|(l, _)| l.split('_').next() == Some(base)) {
            return Some(l);
        }
    }
    None
}

fn catalog() -> Option<&'static Catalog> {
    static CAT: OnceLock<Option<Catalog>> = OnceLock::new();
    CAT.get_or_init(|| {
        let lang = language()?;
        let po = CATALOGS.iter().find(|(l, _)| *l == lang)?.1;
        Some(parse(lang, po))
    })
    .as_ref()
}

/// `s` in the user's language (as it is, if there is no translation)
pub fn t(s: &str) -> &str {
    catalog().and_then(|c| c.texts.get(s).copied()).filter(|x| !x.is_empty()).unwrap_or(s)
}

/// `one` or `many`, by `n`, in the user's language, with `n` put in its `{}`
pub fn tn(one: &str, many: &str, n: u64) -> String {
    let chosen = match catalog().and_then(|c| c.plurals.get(one).map(|p| (c.lang, *p))) {
        Some((lang, (a, b))) if !a.is_empty() => {
            // (French: 0 and 1 are singular; the others here: only 1)
            let singular = if lang == "fr" { n <= 1 } else { n == 1 };
            if singular { a } else { b }
        }
        _ => {
            if n == 1 {
                one
            } else {
                many
            }
        }
    };
    format_with(chosen, &[&n])
}

/// A template's `{}` (or `{0}`, `{1}`…) filled with `args`, in order
pub fn format_with(template: &str, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut next = 0;
    let mut rest = template;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if let Some(t) = tail.strip_prefix("{{") {
            out.push('{');
            rest = t;
        } else if let Some(t) = tail.strip_prefix("}}") {
            out.push('}');
            rest = t;
        } else if let Some(end) = tail.strip_prefix('{').and_then(|t| t.find('}')) {
            let inside = &tail[1..1 + end];
            let k = if inside.is_empty() {
                next += 1;
                next - 1
            } else {
                inside.parse::<usize>().unwrap_or(usize::MAX)
            };
            match args.get(k) {
                Some(a) => out.push_str(&a.to_string()),
                None => out.push_str(&tail[..end + 2]),
            }
            rest = &tail[end + 2..];
        } else {
            out.push_str(&tail[..1]);
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// `tr!("Copied {} to “{}”", n, name)`: the text translated, then filled
#[macro_export]
macro_rules! tr {
    ($s:literal $(,)?) => { $crate::i18n::t($s).to_string() };
    ($s:literal, $($a:expr),+ $(,)?) => { $crate::i18n::format_with($crate::i18n::t($s), &[$(&$a as &dyn ::std::fmt::Display),+]) };
}

/// A text to be translated where it is shown, not here (a table of them):
/// it is the text itself, marked for tools/i18n.py
#[macro_export]
macro_rules! n_ {
    ($s:literal) => {
        $s
    };
}

// ------------------------------------------------------------------ po

fn unquote(s: &str) -> String {
    let s = s.trim();
    let s = s.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(s);
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(o) => {
                    out.push('\\');
                    out.push(o);
                }
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn parse(lang: &'static str, po: &str) -> Catalog {
    #[derive(Default)]
    struct Entry {
        id: String,
        plural: Option<String>,
        strs: Vec<String>,
        fuzzy: bool,
    }
    let mut cat = Catalog { lang, texts: HashMap::new(), plurals: HashMap::new() };
    let mut cur = Entry::default();
    // which string the next continuation line belongs to
    enum At {
        None,
        Id,
        Plural,
        Str(usize),
    }
    let mut at = At::None;
    let flush = |e: &mut Entry, cat: &mut Catalog| {
        if !e.id.is_empty() && !e.fuzzy {
            match &e.plural {
                Some(_) => {
                    let a = e.strs.first().cloned().unwrap_or_default();
                    let b = e.strs.get(1).cloned().unwrap_or_default();
                    if !a.is_empty() {
                        cat.plurals.insert(leak(std::mem::take(&mut e.id)), (leak(a), leak(b)));
                    }
                }
                None => {
                    if let Some(s) = e.strs.first().filter(|s| !s.is_empty()) {
                        cat.texts.insert(leak(std::mem::take(&mut e.id)), leak(s.clone()));
                    }
                }
            }
        }
        *e = Entry::default();
    };
    for line in po.lines() {
        let l = line.trim();
        if l.is_empty() {
            flush(&mut cur, &mut cat);
            at = At::None;
        } else if let Some(flags) = l.strip_prefix("#,") {
            cur.fuzzy |= flags.contains("fuzzy");
        } else if l.starts_with('#') {
        } else if let Some(r) = l.strip_prefix("msgctxt ") {
            let _ = r;
            at = At::None;
        } else if let Some(r) = l.strip_prefix("msgid_plural ") {
            cur.plural = Some(unquote(r));
            at = At::Plural;
        } else if let Some(r) = l.strip_prefix("msgid ") {
            if !cur.id.is_empty() || !cur.strs.is_empty() {
                flush(&mut cur, &mut cat);
            }
            cur.id = unquote(r);
            at = At::Id;
        } else if let Some(r) = l.strip_prefix("msgstr[") {
            let (k, rest) = r.split_once(']').unwrap_or(("0", r));
            let k: usize = k.parse().unwrap_or(0);
            while cur.strs.len() <= k {
                cur.strs.push(String::new());
            }
            cur.strs[k] = unquote(rest);
            at = At::Str(k);
        } else if let Some(r) = l.strip_prefix("msgstr ") {
            cur.strs = vec![unquote(r)];
            at = At::Str(0);
        } else if l.starts_with('"') {
            let more = unquote(l);
            match at {
                At::Id => cur.id.push_str(&more),
                At::Plural => {
                    if let Some(p) = cur.plural.as_mut() {
                        p.push_str(&more)
                    }
                }
                At::Str(k) => cur.strs[k].push_str(&more),
                At::None => {}
            }
        }
    }
    flush(&mut cur, &mut cat);
    cat
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_in_order_and_by_number() {
        assert_eq!(format_with("Copied {} to “{}”", &[&3, &"Music"]), "Copied 3 to “Music”");
        assert_eq!(format_with("„{1}“: {0} kopiert", &[&3, &"Music"]), "„Music“: 3 kopiert");
        assert_eq!(format_with("{{literal}} {}", &[&1]), "{literal} 1");
    }

    #[test]
    fn reads_po() {
        let po = "msgid \"\"\nmsgstr \"\"\n\"Language: de\\n\"\n\nmsgid \"Copy\"\nmsgstr \"Kopieren\"\n\n#, fuzzy\nmsgid \"Cut\"\nmsgstr \"Schneiden\"\n\nmsgid \"{} item\"\nmsgid_plural \"{} items\"\nmsgstr[0] \"{} Objekt\"\nmsgstr[1] \"{} Objekte\"\n";
        let c = parse("de", po);
        assert_eq!(c.texts.get("Copy"), Some(&"Kopieren"));
        assert!(!c.texts.contains_key("Cut"));
        assert_eq!(c.plurals.get("{} item"), Some(&("{} Objekt", "{} Objekte")));
    }

    #[test]
    fn every_catalogue_reads() {
        for (lang, po) in CATALOGS {
            let c = parse(lang, po);
            for (id, s) in &c.texts {
                // (the same number of values in a translation as in its text)
                let count = |x: &str| x.matches("{}").count() + (0..9).filter(|k| x.contains(&format!("{{{k}}}"))).count();
                assert_eq!(count(id), count(s), "{lang}: {id:?} → {s:?}");
            }
        }
    }
}
