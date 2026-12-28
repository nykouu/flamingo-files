// SPDX-License-Identifier: GPL-3.0-or-later
//! What the Info panel says about kinds of file it has no other section
//! for: torrents, layered images, subtitles, office documents, e-books,
//! archives, source code and installers.
//! Each reader looks at the file's own bytes (no program is run), and
//! gives one titled section of rows.

mod archive;
mod code;
pub(crate) mod ebook;
mod installer;
mod layers;
mod office;
mod subtitles;
mod torrent;

use crate::n_;
use crate::i18n::t;
use crate::tr;
use std::path::Path;

/// One section of the Info panel
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Section {
    pub title: &'static str,
    pub rows: Vec<(&'static str, String)>,
    /// Rows whose value is also a link: their label and the address
    pub links: Vec<(&'static str, String)>,
}

impl Section {
    fn new(title: &'static str) -> Self {
        Section { title, ..Default::default() }
    }

    fn row(&mut self, label: &'static str, value: impl Into<String>) {
        let v = value.into();
        let v = v.trim();
        if !v.is_empty() {
            self.rows.push((label, v.to_string()));
        }
    }

    fn some(self) -> Option<Self> {
        (!self.rows.is_empty()).then_some(self)
    }
}

pub(crate) fn ext_of(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// The section for `p`, when it is one of these kinds
pub fn read(p: &Path) -> Option<Section> {
    match ext_of(p).as_str() {
        "torrent" => torrent::read(p),
        "psd" | "psb" | "kra" | "xcf" | "ora" => layers::read(p),
        "srt" | "vtt" | "webvtt" | "ass" | "ssa" | "sub" => subtitles::read(p),
        "docx" | "docm" | "dotx" | "xlsx" | "xlsm" | "xltx" | "pptx" | "pptm" | "potx" | "odt" | "ott" | "ods" | "ots" | "odp"
        | "otp" | "odg" => office::read(p),
        "epub" | "mobi" | "azw" | "azw3" | "kf8" | "cbz" | "cbr" | "cb7" | "fb2" => ebook::read(p),
        // (an Arch package is a tar.zst: an installer before an archive)
        _ if installer::is_installer(p) => installer::read(p),
        e if archive::is_archive_ext(e) => archive::read(p),
        _ if code::is_code(p) => code::read(p),
        _ => None,
    }
}

/// A kind `read` has a section for (cheap: by name)
pub fn is_candidate(p: &Path) -> bool {
    matches!(
        ext_of(p).as_str(),
        "torrent" | "psd" | "psb" | "kra" | "xcf" | "ora" | "srt" | "vtt" | "webvtt" | "ass" | "ssa" | "sub" | "docx" | "docm"
            | "dotx" | "xlsx" | "xlsm" | "xltx" | "pptx" | "pptm" | "potx" | "odt" | "ott" | "ods" | "ots" | "odp" | "otp" | "odg"
            | "epub" | "mobi" | "azw" | "azw3" | "kf8" | "cbz" | "cbr" | "cb7" | "fb2"
    ) || installer::is_installer(p)
        || archive::is_archive_ext(&ext_of(p))
        || code::is_code(p)
}

/// The cover of an e-book or comic (its own picture, or a comic's first
/// page), as image bytes: for the thumbnail and the preview
pub fn cover(p: &Path) -> Option<Vec<u8>> {
    ebook::cover(p)
}

/// An XML file's text as UTF-8, for roxmltree (which reads nothing else):
/// decoded by its byte-order mark or its declaration's encoding (FB2s are
/// often Windows-1251), the declaration then left out
pub(crate) fn xml_text(b: &[u8]) -> String {
    let text = if let Some((enc, mark)) = encoding_rs::Encoding::for_bom(b) {
        enc.decode_without_bom_handling(&b[mark..]).0
    } else {
        let head = String::from_utf8_lossy(&b[..b.len().min(200)]).into_owned();
        let label = head.split("encoding=").nth(1).and_then(|r| r.trim_start_matches(['"', '\'']).split(['"', '\'']).next()).map(str::to_string);
        let enc = label.and_then(|l| encoding_rs::Encoding::for_label(l.as_bytes())).unwrap_or(encoding_rs::UTF_8);
        enc.decode(b).0
    };
    let text = text.trim_start_matches('\u{feff}');
    match text.strip_prefix("<?xml") {
        Some(rest) => rest.split_once("?>").map(|(_, r)| r.to_string()).unwrap_or_default(),
        None => text.to_string(),
    }
}

/// A language by its ISO 639-1 or -2 code (subtitles' names, video
/// tracks' tags), the common ones
pub fn language_name(code: &str) -> Option<&'static str> {
    let base = code.split(['-', '_']).next()?.to_lowercase();
    Some(match base.as_str() {
        "en" | "eng" => t("English"),
        "es" | "spa" => t("Spanish"),
        "fr" | "fre" | "fra" => t("French"),
        "de" | "ger" | "deu" => t("German"),
        "it" | "ita" => t("Italian"),
        "pt" | "por" => t("Portuguese"),
        "nl" | "dut" | "nld" => t("Dutch"),
        "ru" | "rus" => t("Russian"),
        "pl" | "pol" => t("Polish"),
        "sv" | "swe" => t("Swedish"),
        "no" | "nor" | "nb" | "nob" => t("Norwegian"),
        "da" | "dan" => t("Danish"),
        "fi" | "fin" => t("Finnish"),
        "cs" | "cze" | "ces" => t("Czech"),
        "hu" | "hun" => t("Hungarian"),
        "el" | "gre" | "ell" => t("Greek"),
        "tr" | "tur" => t("Turkish"),
        "ar" | "ara" => t("Arabic"),
        "he" | "heb" => t("Hebrew"),
        "hi" | "hin" => t("Hindi"),
        "ja" | "jpn" => t("Japanese"),
        "ko" | "kor" => t("Korean"),
        "zh" | "chi" | "zho" => t("Chinese"),
        "uk" | "ukr" => t("Ukrainian"),
        "ro" | "rum" | "ron" => t("Romanian"),
        "vi" | "vie" => t("Vietnamese"),
        "th" | "tha" => t("Thai"),
        "id" | "ind" => t("Indonesian"),
        _ => return None,
    })
}

/// A language tag ("en", "pt-BR", "fre") by its name, "Portuguese (BR)";
/// a tag it does not know, as it is
pub fn language(tag: &str) -> String {
    let tag = tag.trim();
    match language_name(tag) {
        Some(name) => match tag.split(['-', '_']).nth(1).filter(|r| !r.is_empty()) {
            Some(region) => tr!("{} ({})", name, region.to_uppercase()),
            None => name.to_string(),
        },
        None => tag.to_string(),
    }
}

/// A count with its noun: "1 page", "12 pages"
fn count(n: usize, one: &str, many: &str) -> String {
    tr!("{} {}", n, if n == 1 { one } else { many })
}

/// "2024-05-01T12:34:56Z" and its kin (ISO 8601, as office files and
/// e-books keep dates) as the panel writes dates; a bare date as a date
fn iso_date(s: &str) -> Option<String> {
    let s = s.trim();
    if let Ok(d) = chrono::DateTime::parse_from_rfc3339(s) {
        let local = d.with_timezone(&chrono::Local);
        return Some(local.format(&crate::format::local_format(n_!("%A, %B %-d, %Y at %H:%M"), &local)).to_string());
    }
    if let Ok(d) = chrono::NaiveDateTime::parse_from_str(s.trim_end_matches('Z'), "%Y-%m-%dT%H:%M:%S%.f") {
        return Some(d.format(&crate::format::local_format(n_!("%A, %B %-d, %Y at %H:%M"), &d)).to_string());
    }
    if let Ok(d) = chrono::NaiveDate::parse_from_str(s.get(..10).unwrap_or(s), "%Y-%m-%d") {
        return Some(d.format(&crate::format::local_format(n_!("%B %-d, %Y"), &d)).to_string());
    }
    // (a year alone)
    (s.len() == 4 && s.chars().all(|c| c.is_ascii_digit())).then(|| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_in_other_encodings() {
        let cp1251 = b"<?xml version=\"1.0\" encoding=\"windows-1251\"?><a>\xcf\xf0\xe8</a>";
        assert_eq!(xml_text(cp1251), "<a>\u{41f}\u{440}\u{438}</a>");
        assert_eq!(xml_text(b"<a/>"), "<a/>");
    }

    #[test]
    fn dates_and_counts() {
        assert_eq!(count(1, "page", "pages"), "1 page");
        assert_eq!(count(3, "page", "pages"), "3 pages");
        assert_eq!(iso_date("2024-05-01").unwrap(), "May 1, 2024");
        assert_eq!(iso_date("1999").unwrap(), "1999");
        assert!(iso_date("2024-05-01T12:34:56").unwrap().starts_with("Wednesday, May 1, 2024"));
        assert!(iso_date("2024-05-01T12:34:56Z").is_some());
        assert!(iso_date("someday").is_none());
    }
}
