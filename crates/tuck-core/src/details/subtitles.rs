// SPDX-License-Identifier: GPL-3.0-or-later
//! Subtitles' details: SRT, WebVTT, ASS/SSA and MicroDVD (SUB): how many
//! lines and how long they run, their language and text encoding, and an
//! ASS file's title and styles.

use crate::i18n::t;
use std::path::Path;

use super::{Section, count, language_name};

pub(super) fn read(p: &Path) -> Option<Section> {
    let meta = std::fs::metadata(p).ok()?;
    // (subtitles are text, rarely past a few megabytes)
    if meta.len() > 32 << 20 {
        return None;
    }
    let bytes = std::fs::read(p).ok()?;
    let (text, encoding) = decode(&bytes);
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = super::ext_of(p);
    let mut s = Section::new(t("Subtitles"));
    let (format, cues, end, lang, extra) = match ext.as_str() {
        "srt" => {
            let (n, end) = timed(&text, srt_time);
            (t("SubRip (SRT)"), n, end, None, Vec::new())
        }
        "vtt" | "webvtt" => {
            if !text.trim_start_matches('\u{feff}').starts_with("WEBVTT") {
                return None;
            }
            let (n, end) = timed(&text, vtt_time);
            // (its header may say its language)
            let lang = text.lines().take(20).find_map(|l| l.strip_prefix("Language:").map(|v| v.trim().to_string()));
            ("WebVTT", n, end, lang, Vec::new())
        }
        "ass" | "ssa" => {
            let mut n = 0;
            let mut end = 0.0f64;
            let mut styles = 0;
            let mut title = None;
            for l in text.lines() {
                if let Some(rest) = l.strip_prefix("Dialogue:") {
                    n += 1;
                    // (Layer, Start, End, …)
                    if let Some(t) = rest.split(',').nth(2).and_then(ass_time) {
                        end = end.max(t);
                    }
                } else if l.starts_with("Style:") {
                    styles += 1;
                } else if let Some(t) = l.strip_prefix("Title:") {
                    title = Some(t.trim().to_string()).filter(|t| !t.is_empty() && t != "<untitled>");
                }
            }
            let mut extra = Vec::new();
            if let Some(t) = title {
                extra.push((crate::i18n::t("Title"), t));
            }
            if styles > 0 {
                extra.push((t("Styles"), styles.to_string()));
            }
            (if ext == "ssa" { t("SubStation Alpha (SSA)") } else { t("Advanced SubStation Alpha (ASS)") }, n, end, None, extra)
        }
        "sub" => {
            // (MicroDVD: "{start}{end}text", in frames; VobSub's .sub is
            // binary and not this)
            let n = text.lines().filter(|l| l.starts_with('{') && l[1..].starts_with(|c: char| c.is_ascii_digit())).count();
            if n == 0 {
                return None;
            }
            (t("MicroDVD (SUB)"), n, 0.0, None, Vec::new())
        }
        _ => return None,
    };
    s.row(t("Format"), format);
    if cues > 0 {
        s.row(t("Lines"), count(cues, "line", "lines"));
    }
    if end > 0.0 {
        s.row(t("Runs To"), clock(end));
    }
    if let Some(l) = lang.map(|l| super::language(&l)).or_else(|| language_in_name(&name)) {
        s.row(t("Language"), l);
    }
    for (k, v) in extra {
        s.row(k, v);
    }
    s.row(t("Encoding"), encoding);
    s.some()
}

/// The text, and what it was written in: UTF-8 (or UTF-16, with its mark),
/// else Windows-1252, older subtitles' usual
fn decode(b: &[u8]) -> (String, &'static str) {
    if let Some((enc, _)) = encoding_rs::Encoding::for_bom(b) {
        let (t, _, _) = enc.decode(b);
        return (t.into_owned(), if enc == encoding_rs::UTF_8 { "UTF-8" } else if enc == encoding_rs::UTF_16LE { "UTF-16 LE" } else { "UTF-16 BE" });
    }
    match std::str::from_utf8(b) {
        Ok(t) => (t.to_string(), "UTF-8"),
        Err(_) => (encoding_rs::WINDOWS_1252.decode(b).0.into_owned(), t("Windows-1252 (or another older encoding)")),
    }
}

/// How many timed lines, and when the last ends: "a --> b" lines
fn timed(text: &str, time: fn(&str) -> Option<f64>) -> (usize, f64) {
    let mut n = 0;
    let mut end = 0.0f64;
    for l in text.lines() {
        if let Some((_, b)) = l.split_once("-->") {
            n += 1;
            // (WebVTT: settings after the time)
            if let Some(t) = b.split_whitespace().next().and_then(time) {
                end = end.max(t);
            }
        }
    }
    (n, end)
}

/// "00:01:02,500" → 62.5
fn srt_time(t: &str) -> Option<f64> {
    hms(&t.trim().replace(',', "."))
}

/// "01:02.500" or "00:01:02.500"
fn vtt_time(t: &str) -> Option<f64> {
    hms(t.trim())
}

/// "0:01:02.50"
fn ass_time(t: &str) -> Option<f64> {
    hms(t.trim())
}

fn hms(t: &str) -> Option<f64> {
    let mut secs = 0.0;
    let mut parts = 0;
    for part in t.split(':') {
        secs = secs * 60.0 + part.parse::<f64>().ok()?;
        parts += 1;
    }
    (parts >= 2).then_some(secs)
}

/// "1:02:05", "4:30"
fn clock(s: f64) -> String {
    let t = s.round() as u64;
    if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) }
}

/// "Movie.en.srt", "Movie.pt-BR.forced.srt": the language its name gives
fn language_in_name(name: &str) -> Option<String> {
    let parts: Vec<&str> = name.split('.').collect();
    if parts.len() < 3 {
        return None;
    }
    // (the part before the extension, or before "forced"/"sdh"/"cc")
    let mut i = parts.len() - 2;
    let mut tags = Vec::new();
    while i > 0 && matches!(parts[i].to_lowercase().as_str(), "forced" | "sdh" | "cc" | "hi" | "default") {
        tags.push(match parts[i].to_lowercase().as_str() {
            "forced" => "forced",
            "default" => "default",
            _ => t("for the deaf and hard of hearing"),
        });
        i -= 1;
    }
    let code = parts[i];
    language_name(code)?;
    let mut v = super::language(code);
    if !tags.is_empty() {
        tags.reverse();
        v += &format!(", {}", tags.join(", "));
    }
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(s: &Section) -> Vec<(&str, &str)> {
        s.rows.iter().map(|(k, v)| (*k, v.as_str())).collect()
    }

    #[test]
    fn srt_vtt_and_ass() {
        let d = tempfile::tempdir().unwrap();
        let srt = d.path().join("Movie.pt-BR.forced.srt");
        std::fs::write(&srt, "1\n00:00:01,000 --> 00:00:02,500\nOi\n\n2\n01:02:03,000 --> 01:02:05,400\nTchau\n").unwrap();
        assert_eq!(rows(&read(&srt).unwrap()), [("Format", "SubRip (SRT)"), ("Lines", "2 lines"), ("Runs To", "1:02:05"),
                                                ("Language", "Portuguese (BR), forced"), ("Encoding", "UTF-8")]);
        let vtt = d.path().join("a.vtt");
        std::fs::write(&vtt, "WEBVTT\nLanguage: fr\n\n00:01.000 --> 00:04.000 align:start\nBonjour\n").unwrap();
        assert_eq!(rows(&read(&vtt).unwrap()), [("Format", "WebVTT"), ("Lines", "1 line"), ("Runs To", "0:04"), ("Language", "French"), ("Encoding", "UTF-8")]);
        let ass = d.path().join("show.ass");
        std::fs::write(&ass, "[Script Info]\nTitle: Episode 1\n[V4+ Styles]\nStyle: Default,Arial\nStyle: Sign,Arial\n[Events]\nDialogue: 0,0:00:01.00,0:00:03.50,Default,,0,0,0,,Hi\nDialogue: 0,0:20:00.00,0:21:30.00,Default,,0,0,0,,Bye\n").unwrap();
        assert_eq!(rows(&read(&ass).unwrap()), [("Format", "Advanced SubStation Alpha (ASS)"), ("Lines", "2 lines"), ("Runs To", "21:30"),
                                                ("Title", "Episode 1"), ("Styles", "2"), ("Encoding", "UTF-8")]);
    }

    #[test]
    fn older_text_and_names() {
        let d = tempfile::tempdir().unwrap();
        let srt = d.path().join("a.srt");
        std::fs::write(&srt, b"1\n00:00:01,000 --> 00:00:02,000\nCaf\xe9\n").unwrap();
        assert!(read(&srt).unwrap().rows.iter().any(|r| r.0 == "Encoding" && r.1.starts_with("Windows-1252")));
        assert_eq!(language_in_name("Show.S01E01.eng.sdh.srt").unwrap(), "English, for the deaf and hard of hearing");
        assert_eq!(language_in_name("Show.srt"), None);
        assert_eq!(language_in_name("Show.S01E01.srt"), None);
        let vob = d.path().join("a.sub");
        std::fs::write(&vob, b"\x00\x00\x01\xba binary").unwrap();
        assert!(read(&vob).is_none());
    }
}
