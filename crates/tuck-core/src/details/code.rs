// SPDX-License-Identifier: GPL-3.0-or-later
//! A source file's details: its language, how many lines it has (and of
//! those, how many are blank and how many are comments), its encoding, its
//! line endings, how it is indented, and the program its first line runs
//! (`#!`). Counted from the text itself, by the language's own comment
//! marks (block comments as whole lines: close enough for a count).

use crate::i18n::t;
use crate::tr;
use std::path::Path;

use super::{Section, count};

/// A file this big is not read for counting
const MOST: u64 = 16 << 20;

/// The language a file is written in, by its name (and its comment marks:
/// a line's, a block's)
/// A language's name, its line comment marks, and its block comment's
/// opening and closing marks
type Language = (&'static str, &'static [&'static str], Option<(&'static str, &'static str)>);

fn language(p: &Path) -> Option<Language> {
    const C: Option<(&str, &str)> = Some(("/*", "*/"));
    const SLASH: &[&str] = &["//"];
    const HASH: &[&str] = &["#"];
    const DASH: &[&str] = &["--"];
    const NONE: &[&str] = &[];
    let name = p.file_name()?.to_string_lossy().to_lowercase();
    // (files known by their whole name)
    let by_name = match name.as_str() {
        "makefile" | "gnumakefile" => Some(("Makefile", HASH, None)),
        "dockerfile" | "containerfile" => Some(("Dockerfile", HASH, None)),
        "cmakelists.txt" => Some(("CMake", HASH, None)),
        "pkgbuild" => Some(("PKGBUILD (Bash)", HASH, None)),
        "meson.build" => Some(("Meson", HASH, None)),
        "justfile" => Some(("Just", HASH, None)),
        _ => None,
    };
    if by_name.is_some() {
        return by_name;
    }
    let ext = super::ext_of(p);
    Some(match ext.as_str() {
        "rs" => ("Rust", SLASH, C),
        "c" => ("C", SLASH, C),
        "h" => ("C header", SLASH, C),
        "cc" | "cpp" | "cxx" | "c++" => ("C++", SLASH, C),
        "hh" | "hpp" | "hxx" => ("C++ header", SLASH, C),
        "cs" => ("C#", SLASH, C),
        "java" => ("Java", SLASH, C),
        "kt" | "kts" => ("Kotlin", SLASH, C),
        "scala" => ("Scala", SLASH, C),
        "go" => ("Go", SLASH, C),
        "swift" => ("Swift", SLASH, C),
        "m" => ("Objective-C", SLASH, C),
        "mm" => ("Objective-C++", SLASH, C),
        "js" | "mjs" | "cjs" => ("JavaScript", SLASH, C),
        "jsx" => ("JavaScript (JSX)", SLASH, C),
        "ts" | "mts" | "cts" => ("TypeScript", SLASH, C),
        "tsx" => ("TypeScript (TSX)", SLASH, C),
        "dart" => ("Dart", SLASH, C),
        "zig" => ("Zig", SLASH, None),
        "v" => ("V", SLASH, C),
        "d" => ("D", SLASH, C),
        "php" => ("PHP", &["//", "#"], C),
        "css" => ("CSS", NONE, C),
        "scss" => ("SCSS", SLASH, C),
        "sass" => ("Sass", SLASH, C),
        "less" => ("Less", SLASH, C),
        "glsl" | "vert" | "frag" | "comp" => ("GLSL", SLASH, C),
        "hlsl" => ("HLSL", SLASH, C),
        "wgsl" => ("WGSL", SLASH, C),
        "vala" => ("Vala", SLASH, C),
        "gd" => ("GDScript", HASH, None),
        "py" | "pyw" | "pyi" => ("Python", HASH, None),
        "rb" => ("Ruby", HASH, None),
        "pl" | "pm" => ("Perl", HASH, None),
        "sh" | "bash" => ("Shell (Bash)", HASH, None),
        "zsh" => ("Shell (Zsh)", HASH, None),
        "fish" => ("Shell (fish)", HASH, None),
        "ps1" | "psm1" => ("PowerShell", HASH, Some(("<#", "#>"))),
        "bat" | "cmd" => ("Batch", &["rem ", "::"], None),
        "r" => ("R", HASH, None),
        "jl" => ("Julia", HASH, None),
        "nim" => ("Nim", HASH, None),
        "cr" => ("Crystal", HASH, None),
        "ex" | "exs" => ("Elixir", HASH, None),
        "erl" | "hrl" => ("Erlang", &["%"], None),
        "nix" => ("Nix", HASH, C),
        "toml" => ("TOML", HASH, None),
        "yaml" | "yml" => ("YAML", HASH, None),
        "ini" | "cfg" | "conf" => ("Configuration", &["#", ";"], None),
        "json" => ("JSON", NONE, None),
        "jsonc" | "json5" => ("JSON with comments", SLASH, C),
        "xml" | "xsd" | "xsl" | "ui" | "plist" => ("XML", NONE, Some(("<!--", "-->"))),
        "html" | "htm" | "xhtml" => ("HTML", NONE, Some(("<!--", "-->"))),
        "vue" => ("Vue", SLASH, Some(("<!--", "-->"))),
        "svelte" => ("Svelte", SLASH, Some(("<!--", "-->"))),
        "md" | "markdown" => ("Markdown", NONE, Some(("<!--", "-->"))),
        "sql" => ("SQL", DASH, C),
        "lua" | "luau" => ("Lua", DASH, Some(("--[[", "]]"))),
        "hs" => ("Haskell", DASH, Some(("{-", "-}"))),
        "elm" => ("Elm", DASH, Some(("{-", "-}"))),
        "ml" | "mli" => ("OCaml", NONE, Some(("(*", "*)"))),
        "fs" | "fsx" => ("F#", SLASH, Some(("(*", "*)"))),
        "clj" | "cljs" | "edn" => ("Clojure", &[";"], None),
        "lisp" | "el" | "scm" | "rkt" => ("Lisp", &[";"], None),
        "asm" | "s" => ("Assembly", &[";", "#"], None),
        "f90" | "f95" | "f03" => ("Fortran", &["!"], None),
        "pas" | "pp" => ("Pascal", SLASH, Some(("{", "}"))),
        "tex" | "sty" | "cls" => ("TeX", &["%"], None),
        "cmake" => ("CMake", HASH, None),
        "gradle" => ("Gradle", SLASH, C),
        "tf" | "hcl" => ("HCL", &["#", "//"], C),
        "proto" => ("Protocol Buffers", SLASH, C),
        "graphql" | "gql" => ("GraphQL", HASH, None),
        "blp" => ("Blueprint", SLASH, C),
        "plm" => ("pleamar", SLASH, C),
        "qml" => ("QML", SLASH, C),
        "diff" | "patch" => ("Diff", NONE, None),
        _ => return None,
    })
}

/// A kind `read` has a section for (by name)
pub(crate) fn is_code(p: &Path) -> bool {
    language(p).is_some()
}

pub fn read(p: &Path) -> Option<Section> {
    let (lang, line_marks, block) = language(p)?;
    if std::fs::metadata(p).ok()?.len() > MOST {
        return None;
    }
    let bytes = std::fs::read(p).ok()?;
    // (not text after all)
    if bytes.iter().take(8192).any(|&b| b == 0) {
        return None;
    }
    let (text, encoding) = match bytes.strip_prefix(b"\xef\xbb\xbf") {
        Some(rest) => (String::from_utf8_lossy(rest).into_owned(), t("UTF-8 with byte order mark")),
        None => match std::str::from_utf8(&bytes) {
            Ok(s) => (s.to_string(), if bytes.is_ascii() { "ASCII" } else { "UTF-8" }),
            Err(_) => (encoding_rs::WINDOWS_1252.decode(&bytes).0.into_owned(), t("Not UTF-8 (Latin-1 or Windows-1252)")),
        },
    };
    let mut s = Section::new(t("Code"));
    s.row(t("Language"), lang);
    let (mut lines, mut blank, mut comments) = (0usize, 0usize, 0usize);
    let mut tabs = 0usize;
    let mut widths = std::collections::BTreeMap::<usize, usize>::new();
    let mut in_block = false;
    for line in text.lines() {
        lines += 1;
        let tl = line.trim();
        if tl.is_empty() {
            blank += 1;
            continue;
        }
        let lower = tl.to_lowercase();
        let comment = if in_block {
            if let Some((_, close)) = block
                && tl.contains(close)
            {
                in_block = false;
            }
            true
        } else if let Some((open, close)) = block.filter(|(o, _)| tl.starts_with(o)) {
            in_block = !tl[open.len()..].contains(close);
            true
        } else {
            line_marks.iter().any(|m| lower.starts_with(m))
        };
        if comment {
            comments += 1;
            continue;
        }
        // (how it is indented: by the lines that are)
        if line.starts_with('\t') {
            tabs += 1;
        } else if line.starts_with(' ') {
            let w = line.len() - line.trim_start_matches(' ').len();
            // (a lone space is alignment, not indentation)
            if w >= 2 {
                *widths.entry(w).or_default() += 1;
            }
        }
    }
    s.row(t("Lines"), lines.to_string());
    if lines > 0 {
        let code = lines - blank - comments;
        s.row(t("Code lines"), code.to_string());
        if comments > 0 {
            s.row(t("Comment lines"), comments.to_string());
        }
        s.row(t("Blank lines"), blank.to_string());
    }
    s.row(t("Encoding"), encoding);
    let crlf = bytes.windows(2).filter(|w| w == b"\r\n").count();
    let lf = bytes.iter().filter(|&&b| b == b'\n').count();
    if lf > 0 {
        s.row(
            t("Line endings"),
            if crlf == lf {
                t("Windows (CRLF)")
            } else if crlf == 0 {
                t("Unix (LF)")
            } else {
                t("Mixed (LF and CRLF)")
            },
        );
    }
    // (the step: the smallest indent a tenth of the indented lines have;
    // a few tabs among spaces, or spaces among tabs, are said too)
    let total: usize = widths.values().sum();
    let step = widths.iter().find(|(_, c)| **c * 10 >= total.max(1)).map(|(w, _)| *w);
    let indent = match step {
        _ if tabs > 0 && tabs >= total => Some(if total * 10 > tabs { tr!("Tabs, and {}", count(step.unwrap_or(4), t("space"), t("spaces"))) } else { t("Tabs").to_string() }),
        Some(w) => {
            let sp = count(w, t("space"), t("spaces"));
            Some(if tabs * 10 > total { tr!("{}, and tabs", sp) } else { sp })
        }
        None => None,
    };
    if let Some(indent) = indent {
        s.row(t("Indentation"), indent);
    }
    if let Some(first) = text.lines().next()
        && let Some(sb) = first.strip_prefix("#!")
    {
        // ("/usr/bin/env python3" says python3)
        let mut words = sb.split_whitespace();
        let prog = words.next().unwrap_or("");
        let prog = if prog.ends_with("/env") { words.find(|w| !w.starts_with('-')).unwrap_or(prog) } else { prog };
        s.row(t("Runs with"), prog.rsplit('/').next().unwrap_or(prog));
    }
    s.some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_a_script() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("tool.py");
        std::fs::write(&p, "#!/usr/bin/env python3\n# a tool\n\ndef main():\n    if True:\n        return 1\n").unwrap();
        let s = read(&p).unwrap();
        let get = |k: &str| s.rows.iter().find(|(l, _)| *l == k).map(|(_, v)| v.clone());
        assert_eq!(get("Language").as_deref(), Some("Python"));
        assert_eq!(get("Lines").as_deref(), Some("6"));
        assert_eq!(get("Comment lines").as_deref(), Some("2"));
        assert_eq!(get("Blank lines").as_deref(), Some("1"));
        assert_eq!(get("Code lines").as_deref(), Some("3"));
        assert_eq!(get("Indentation").as_deref(), Some("4 spaces"));
        assert_eq!(get("Runs with").as_deref(), Some("python3"));
        assert_eq!(get("Line endings").as_deref(), Some("Unix (LF)"));
        assert_eq!(get("Encoding").as_deref(), Some("ASCII"));
    }

    #[test]
    fn block_comments_and_crlf() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.rs");
        std::fs::write(&p, "/* one\r\n two */\r\nfn main() {\r\n\tlet é = 1;\r\n}\r\n").unwrap();
        let s = read(&p).unwrap();
        let get = |k: &str| s.rows.iter().find(|(l, _)| *l == k).map(|(_, v)| v.clone());
        assert_eq!(get("Comment lines").as_deref(), Some("2"));
        assert_eq!(get("Code lines").as_deref(), Some("3"));
        assert_eq!(get("Line endings").as_deref(), Some("Windows (CRLF)"));
        assert_eq!(get("Indentation").as_deref(), Some("Tabs"));
        assert_eq!(get("Encoding").as_deref(), Some("UTF-8"));
        assert!(read(&d.path().join("missing.rs")).is_none());
    }
}
