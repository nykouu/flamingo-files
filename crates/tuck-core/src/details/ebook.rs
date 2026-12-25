// SPDX-License-Identifier: GPL-3.0-or-later
//! E-books' and comics' details and covers: EPUB (its OPF package), Kindle
//! (MOBI, AZW3: the PalmDB and its EXTH records), FictionBook (FB2) and
//! comic archives (CBZ, CBR, CB7, with ComicInfo.xml): title, author,
//! series, publisher, language, date, and how many pages or sections.

use crate::i18n::t;
use crate::tr;
use std::io::Read;
use std::path::Path;

use super::{Section, count, iso_date};

pub(super) fn read(p: &Path) -> Option<Section> {
    match super::ext_of(p).as_str() {
        "epub" => epub(p).map(|b| b.section),
        "mobi" | "azw" | "azw3" | "kf8" => mobi(p).map(|b| b.section),
        "fb2" => fb2(p).map(|b| b.section),
        "cbz" | "cbr" | "cb7" => comic(p).map(|b| b.section),
        _ => None,
    }
}

/// The cover's image bytes
pub(super) fn cover(p: &Path) -> Option<Vec<u8>> {
    match super::ext_of(p).as_str() {
        "epub" => epub(p)?.cover,
        "mobi" | "azw" | "azw3" | "kf8" => mobi(p)?.cover,
        "fb2" => fb2(p)?.cover,
        "cbz" | "cbr" | "cb7" => comic(p)?.cover,
        _ => None,
    }
}

struct Book {
    section: Section,
    cover: Option<Vec<u8>>,
}

/// "Series 3", or the series alone
fn series(name: Option<String>, number: Option<String>) -> Option<String> {
    let name = name?;
    let n = number.map(|n| n.trim().trim_end_matches(".0").to_string()).filter(|n| !n.is_empty() && n != "0");
    Some(match n {
        Some(n) => tr!("{} #{}", name, n),
        None => name,
    })
}

// ----------------------------------------------------------------- EPUB

pub(crate) type Zip = zip::ZipArchive<std::fs::File>;

/// Reads one file out of a comic's archive by its name
type ReadEntry = Box<dyn Fn(&str) -> Option<Vec<u8>>>;

pub(crate) fn zip_bytes(z: &mut Zip, name: &str, max: u64) -> Option<Vec<u8>> {
    let mut e = z.by_name(name).ok()?;
    let mut b = Vec::new();
    (&mut e).take(max).read_to_end(&mut b).ok()?;
    Some(b)
}

/// A path inside the zip, relative to `base` (the OPF's folder), with
/// "../" and percent-escapes resolved
pub(crate) fn join(base: &str, href: &str) -> String {
    let href = href.split('#').next().unwrap_or(href);
    let decoded = percent_decode(href);
    let mut parts: Vec<&str> = if base.is_empty() { Vec::new() } else { base.split('/').collect() };
    for seg in decoded.split('/') {
        match seg {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn epub(p: &Path) -> Option<Book> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(p).ok()?).ok()?;
    let container = String::from_utf8(zip_bytes(&mut z, "META-INF/container.xml", 1 << 20)?).ok()?;
    let doc = roxmltree::Document::parse(&container).ok()?;
    let opf_path = doc.descendants().find(|n| n.tag_name().name() == "rootfile")?.attribute("full-path")?.to_string();
    let opf = String::from_utf8(zip_bytes(&mut z, &opf_path, 8 << 20)?).ok()?;
    let doc = roxmltree::Document::parse(&opf).ok()?;
    let base = opf_path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
    let meta = doc.descendants().find(|n| n.tag_name().name() == "metadata")?;
    let all = |local: &str| -> Vec<String> {
        meta.children().filter(|n| n.tag_name().name() == local).filter_map(|n| n.text()).map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect()
    };
    let one = |local: &str| all(local).into_iter().next();
    // (<meta name="…" content="…"/>, EPUB 2's and calibre's)
    let named = |name: &str| meta.children().find(|n| n.tag_name().name() == "meta" && n.attribute("name") == Some(name)).and_then(|n| n.attribute("content")).map(str::to_string);
    // (<meta property="…">…</meta>, EPUB 3's)
    let prop = |name: &str| meta.children().find(|n| n.tag_name().name() == "meta" && n.attribute("property") == Some(name)).and_then(|n| n.text()).map(|t| t.trim().to_string());
    let mut s = Section::new(t("Book"));
    let version = doc.root_element().attribute("version").unwrap_or("");
    s.row(t("Format"), if version.is_empty() { "EPUB".to_string() } else { tr!("EPUB {}", version) });
    if let Some(t) = one("title") {
        s.row(crate::i18n::t("Title"), t);
    }
    let authors = all("creator");
    if !authors.is_empty() {
        s.row(if authors.len() == 1 { t("Author") } else { t("Authors") }, authors.join(", "));
    }
    let collection = prop("belongs-to-collection");
    let collection_no = meta.children().find(|n| n.tag_name().name() == "meta" && n.attribute("property") == Some("group-position")).and_then(|n| n.text()).map(str::to_string);
    if let Some(v) = series(named("calibre:series").or(collection), named("calibre:series_index").or(collection_no)) {
        s.row(t("Series"), v);
    }
    for (label, local) in [(t("Publisher"), "publisher"), (t("Language"), "language")] {
        if let Some(v) = one(local) {
            s.row(label, if label == "Language" { super::language(&v) } else { v });
        }
    }
    if let Some(d) = one("date").and_then(|d| iso_date(&d).or(Some(d))) {
        s.row(t("Published"), d);
    }
    let subjects = all("subject");
    if !subjects.is_empty() {
        s.row(t("Subjects"), subjects.into_iter().take(5).collect::<Vec<_>>().join(", "));
    }
    let spine = doc.descendants().filter(|n| n.tag_name().name() == "itemref").count();
    if spine > 0 {
        s.row(t("Sections"), spine.to_string());
    }
    // The cover: EPUB 3's cover-image item, else EPUB 2's <meta name="cover">
    let items: Vec<roxmltree::Node> = doc.descendants().filter(|n| n.tag_name().name() == "item").collect();
    let cover_item = items
        .iter()
        .find(|n| n.attribute("properties").is_some_and(|p| p.split_whitespace().any(|x| x == "cover-image")))
        .or_else(|| named("cover").and_then(|id| items.iter().find(|n| n.attribute("id") == Some(id.as_str()))))
        .and_then(|n| n.attribute("href"))
        .map(|h| join(&base, h));
    let cover = cover_item.and_then(|c| zip_bytes(&mut z, &c, 16 << 20));
    Some(Book { section: s, cover })
}

// ------------------------------------------------------------ Kindle

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn mobi(p: &Path) -> Option<Book> {
    let meta = std::fs::metadata(p).ok()?;
    if meta.len() > 512 << 20 {
        return None;
    }
    let b = std::fs::read(p).ok()?;
    // PalmDB: its name, type "BOOKMOBI", the records' offsets
    if b.get(60..68)? != b"BOOKMOBI" {
        return None;
    }
    let records = u16::from_be_bytes(b.get(76..78)?.try_into().ok()?) as usize;
    let record = |i: usize| -> Option<(usize, usize)> {
        let start = be32(&b, 78 + i * 8)? as usize;
        let end = if i + 1 < records { be32(&b, 78 + (i + 1) * 8)? as usize } else { b.len() };
        (start <= end && end <= b.len()).then_some((start, end))
    };
    let (r0, _) = record(0)?;
    // Record 0: PalmDOC's 16 bytes, then the MOBI header
    let mh = r0 + 16;
    if b.get(mh..mh + 4)? != b"MOBI" {
        return None;
    }
    let header_len = be32(&b, mh + 4)? as usize;
    let utf8 = be32(&b, mh + 12)? == 65001;
    let version = be32(&b, mh + 20)?;
    let text = |raw: &[u8]| -> String {
        let s = if utf8 { String::from_utf8_lossy(raw).into_owned() } else { encoding_rs::WINDOWS_1252.decode(raw).0.into_owned() };
        s.trim_matches(char::from(0)).trim().to_string()
    };
    let name_off = be32(&b, mh + 68)? as usize;
    let name_len = be32(&b, mh + 72)? as usize;
    let full_name = b.get(r0 + name_off..r0 + name_off + name_len).map(text);
    let first_image = be32(&b, mh + 92)? as usize;
    let exth_flags = be32(&b, mh + 112).unwrap_or(0);
    // EXTH: (type, length, data) records after the MOBI header
    let mut exth: Vec<(u32, Vec<u8>)> = Vec::new();
    let eh = mh + header_len;
    if exth_flags & 0x40 != 0 && b.get(eh..eh + 4) == Some(b"EXTH") {
        let n = be32(&b, eh + 8)? as usize;
        let mut at = eh + 12;
        for _ in 0..n.min(10_000) {
            let kind = be32(&b, at)?;
            let len = be32(&b, at + 4)? as usize;
            if len < 8 {
                break;
            }
            exth.push((kind, b.get(at + 8..at + len)?.to_vec()));
            at += len;
        }
    }
    let get = |k: u32| exth.iter().find(|(t, _)| *t == k).map(|(_, v)| text(v)).filter(|v| !v.is_empty());
    let all = |k: u32| exth.iter().filter(|(t, _)| *t == k).map(|(_, v)| text(v)).filter(|v| !v.is_empty()).collect::<Vec<_>>();
    let mut s = Section::new(t("Book"));
    // (version 8 is KF8, the AZW3 a Kindle reads)
    s.row(t("Format"), if version >= 8 || super::ext_of(p) == "azw3" { t("Kindle (AZW3, KF8)") } else { t("Kindle (MOBI)") });
    if let Some(t) = get(503).or(full_name) {
        s.row(crate::i18n::t("Title"), t);
    }
    let authors = all(100);
    if !authors.is_empty() {
        s.row(if authors.len() == 1 { t("Author") } else { t("Authors") }, authors.join(", "));
    }
    for (label, k) in [(t("Publisher"), 101), (t("Language"), 524)] {
        if let Some(v) = get(k) {
            s.row(label, if label == "Language" { super::language(&v) } else { v });
        }
    }
    if let Some(d) = get(106) {
        s.row(t("Published"), iso_date(&d).unwrap_or(d));
    }
    if let Some(v) = get(104) {
        s.row("ISBN", v);
    }
    let subjects = all(105);
    if !subjects.is_empty() {
        s.row(t("Subjects"), subjects.into_iter().take(5).collect::<Vec<_>>().join(", "));
    }
    // The cover: EXTH 201, an index among the images (from first_image)
    let cover = exth
        .iter()
        .find(|(t, _)| *t == 201)
        .and_then(|(_, v)| be32(v, 0))
        .and_then(|i| record(first_image + i as usize))
        .map(|(a, z)| b[a..z].to_vec());
    Some(Book { section: s, cover })
}

// -------------------------------------------------------- FictionBook

fn fb2(p: &Path) -> Option<Book> {
    if std::fs::metadata(p).ok()?.len() > 64 << 20 {
        return None;
    }
    let raw = std::fs::read(p).ok()?;
    let text = super::xml_text(&raw);
    let doc = roxmltree::Document::parse(&text).ok()?;
    let info = doc.descendants().find(|n| n.tag_name().name() == "title-info")?;
    let child = |n: roxmltree::Node, local: &str| n.children().find(|c| c.tag_name().name() == local).and_then(|c| c.text()).map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    let mut s = Section::new(t("Book"));
    s.row(t("Format"), t("FictionBook (FB2)"));
    if let Some(t) = child(info, "book-title") {
        s.row(crate::i18n::t("Title"), t);
    }
    let authors: Vec<String> = info
        .children()
        .filter(|n| n.tag_name().name() == "author")
        .map(|a| ["first-name", "middle-name", "last-name"].iter().filter_map(|k| child(a, k)).collect::<Vec<_>>().join(" "))
        .filter(|a| !a.is_empty())
        .collect();
    if !authors.is_empty() {
        s.row(if authors.len() == 1 { t("Author") } else { t("Authors") }, authors.join(", "));
    }
    if let Some(seq) = info.children().find(|n| n.tag_name().name() == "sequence")
        && let Some(v) = series(seq.attribute("name").map(str::to_string), seq.attribute("number").map(str::to_string))
    {
        s.row(t("Series"), v);
    }
    if let Some(pub_info) = doc.descendants().find(|n| n.tag_name().name() == "publish-info")
        && let Some(v) = child(pub_info, "publisher")
    {
        s.row(t("Publisher"), v);
    }
    if let Some(v) = child(info, "lang") {
        s.row(t("Language"), super::language(&v));
    }
    if let Some(v) = child(info, "date") {
        s.row(t("Written"), v);
    }
    let genres: Vec<String> = info.children().filter(|n| n.tag_name().name() == "genre").filter_map(|n| n.text()).map(|t| t.trim().replace('_', " ")).collect();
    if !genres.is_empty() {
        s.row(t("Genres"), genres.join(", "));
    }
    // The cover: coverpage's image, a base64 <binary> of the file
    let cover = info
        .descendants()
        .find(|n| n.tag_name().name() == "coverpage")
        .and_then(|c| c.descendants().find(|n| n.tag_name().name() == "image"))
        .and_then(|img| img.attributes().find(|a| a.name() == "href").map(|a| a.value().trim_start_matches('#').to_string()))
        .and_then(|id| doc.descendants().find(|n| n.tag_name().name() == "binary" && n.attribute("id") == Some(id.as_str())))
        .and_then(|bin| bin.text())
        .and_then(|t| {
            use base64::Engine;
            let clean: String = t.chars().filter(|c| !c.is_whitespace()).collect();
            base64::engine::general_purpose::STANDARD.decode(clean).ok()
        });
    Some(Book { section: s, cover })
}

// --------------------------------------------------------------- comics

pub(crate) const PAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "bmp", "avif", "jxl"];

/// Pages in reading order: names compared with their numbers as numbers
/// ("page 2" before "page 10")
pub(crate) fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let key = |s: &str| -> Vec<(String, u64)> {
        let mut out = Vec::new();
        let mut text = String::new();
        let mut num: Option<u64> = None;
        for c in s.to_lowercase().chars() {
            if let Some(d) = c.to_digit(10) {
                num = Some(num.unwrap_or(0).saturating_mul(10).saturating_add(d as u64));
            } else {
                if let Some(n) = num.take() {
                    out.push((std::mem::take(&mut text), n));
                }
                text.push(c);
            }
        }
        out.push((text, num.unwrap_or(0)));
        out
    };
    key(a).cmp(&key(b))
}

fn comic(p: &Path) -> Option<Book> {
    let ext = super::ext_of(p);
    // Its entries' names, and a way to read one
    let (names, info, first_page): (Vec<String>, Option<String>, ReadEntry) = if ext == "cbz" {
        let mut z = zip::ZipArchive::new(std::fs::File::open(p).ok()?).ok()?;
        let names: Vec<String> = z.file_names().filter_map(|n| n.ok().map(|n| n.into_owned())).collect();
        let info_name = names.iter().find(|n| n.rsplit('/').next().is_some_and(|f| f.eq_ignore_ascii_case("ComicInfo.xml"))).cloned();
        let info = info_name.and_then(|n| zip_bytes(&mut z, &n, 4 << 20)).map(|b| String::from_utf8_lossy(&b).into_owned());
        let path = p.to_path_buf();
        let read: ReadEntry = Box::new(move |name: &str| {
            let mut z = zip::ZipArchive::new(std::fs::File::open(&path).ok()?).ok()?;
            zip_bytes(&mut z, name, 64 << 20)
        });
        (names, info, read)
    } else {
        // (RAR and 7-Zip: libarchive)
        let names = compress_tools::list_archive_files(std::fs::File::open(p).ok()?).ok()?;
        let path = p.to_path_buf();
        let one = move |name: &str| -> Option<Vec<u8>> {
            let mut out = Vec::new();
            compress_tools::uncompress_archive_file(std::fs::File::open(&path).ok()?, &mut out, name).ok()?;
            Some(out)
        };
        let info_name = names.iter().find(|n| n.rsplit('/').next().is_some_and(|f| f.eq_ignore_ascii_case("ComicInfo.xml"))).cloned();
        let info = info_name.and_then(|n| one(&n)).map(|b| String::from_utf8_lossy(&b).into_owned());
        (names, info, Box::new(one))
    };
    let mut pages: Vec<&String> = names
        .iter()
        .filter(|n| !n.ends_with('/') && !n.contains("__MACOSX") && n.rsplit('.').next().is_some_and(|e| PAGE_EXTS.contains(&e.to_lowercase().as_str())))
        .collect();
    pages.sort_by(|a, b| natural(a, b));
    let mut s = Section::new(t("Comic"));
    s.row(t("Format"), match ext.as_str() {
        "cbz" => t("Comic book (CBZ)"),
        "cbr" => t("Comic book (CBR)"),
        _ => t("Comic book (CB7)"),
    });
    if let Some(xml) = &info
        && let Ok(doc) = roxmltree::Document::parse(xml)
    {
        let get = |k: &str| doc.descendants().find(|n| n.tag_name().name() == k).and_then(|n| n.text()).map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        if let Some(t) = get(t("Title")) {
            s.row(crate::i18n::t("Title"), t);
        }
        if let Some(v) = series(get(t("Series")), get(t("Number"))) {
            s.row(t("Series"), v);
        }
        for (label, k) in [(t("Writer"), t("Writer")), (t("Artist"), t("Penciller")), (t("Publisher"), t("Publisher")), (t("Year"), t("Year")), (t("Language"), "LanguageISO")] {
            if let Some(v) = get(k) {
                s.row(label, if label == "Language" { super::language(&v) } else { v });
            }
        }
    }
    if !pages.is_empty() {
        s.row(t("Pages"), count(pages.len(), "page", "pages"));
    }
    let cover = pages.first().and_then(|n| first_page(n));
    Some(Book { section: s, cover })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn rows(s: &Section) -> Vec<(&str, &str)> {
        s.rows.iter().map(|(k, v)| (*k, v.as_str())).collect()
    }

    fn zip_of(p: &Path, files: &[(&str, &[u8])]) {
        let mut z = zip::ZipWriter::new(std::fs::File::create(p).unwrap());
        for (name, body) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(body).unwrap();
        }
        z.finish().unwrap();
    }

    #[test]
    fn an_epub_with_its_cover() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.epub");
        zip_of(&p, &[
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", br#"<container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#),
            ("OEBPS/content.opf", br#"<package version="3.0" xmlns:dc="dc"><metadata>
                <dc:title>The Book</dc:title><dc:creator>Ann</dc:creator><dc:creator>Bo</dc:creator><dc:language>en</dc:language>
                <dc:publisher>Pub</dc:publisher><dc:date>2021-03-04</dc:date><meta name="calibre:series" content="Saga"/><meta name="calibre:series_index" content="2.0"/>
                </metadata><manifest><item id="c" href="images/cover%20art.jpg" properties="cover-image"/></manifest>
                <spine><itemref idref="a"/><itemref idref="b"/></spine></package>"#),
            ("OEBPS/images/cover art.jpg", b"JPEGDATA"),
        ]);
        assert_eq!(rows(&read(&p).unwrap()), [("Format", "EPUB 3.0"), ("Title", "The Book"), ("Authors", "Ann, Bo"), ("Series", "Saga #2"),
                                              ("Publisher", "Pub"), ("Language", "English"), ("Published", "March 4, 2021"), ("Sections", "2")]);
        assert_eq!(cover(&p).unwrap(), b"JPEGDATA");
        assert_eq!(join("OEBPS/text", "../images/a.png"), "OEBPS/images/a.png");
    }

    #[test]
    fn a_comic() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.cbz");
        zip_of(&p, &[
            ("page10.jpg", b"TEN"),
            ("page2.jpg", b"TWO"),
            ("ComicInfo.xml", b"<ComicInfo><Series>Hero</Series><Number>7</Number><Writer>W</Writer><Year>1990</Year></ComicInfo>"),
            ("__MACOSX/page2.jpg", b"junk"),
        ]);
        assert_eq!(rows(&read(&p).unwrap()), [("Format", "Comic book (CBZ)"), ("Series", "Hero #7"), ("Writer", "W"), ("Year", "1990"), ("Pages", "2 pages")]);
        assert_eq!(cover(&p).unwrap(), b"TWO");
    }

    #[test]
    fn a_kindle_book() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.mobi");
        // PalmDB: 78 bytes, 3 records (text, image, image)
        let mut b = vec![0u8; 78];
        b[..4].copy_from_slice(b"Name");
        b[60..68].copy_from_slice(b"BOOKMOBI");
        b[76..78].copy_from_slice(&3u16.to_be_bytes());
        let table_end = 78 + 3 * 8 + 2;
        // record 0: PalmDOC (16) + MOBI header (232) + EXTH + full name
        let mut r0 = vec![0u8; 16];
        let mut mobi = vec![0u8; 232];
        mobi[..4].copy_from_slice(b"MOBI");
        mobi[4..8].copy_from_slice(&232u32.to_be_bytes());
        mobi[12..16].copy_from_slice(&65001u32.to_be_bytes());
        mobi[20..24].copy_from_slice(&6u32.to_be_bytes());
        mobi[92..96].copy_from_slice(&1u32.to_be_bytes()); // first image: record 1
        mobi[112..116].copy_from_slice(&0x40u32.to_be_bytes());
        let mut exth = b"EXTH".to_vec();
        let recs: Vec<(u32, Vec<u8>)> = vec![(100, b"Ann".to_vec()), (503, b"Kindle Title".to_vec()), (524, b"en".to_vec()), (201, 1u32.to_be_bytes().to_vec())];
        let body: Vec<u8> = recs.iter().flat_map(|(k, v)| [k.to_be_bytes().to_vec(), ((v.len() + 8) as u32).to_be_bytes().to_vec(), v.clone()].concat()).collect();
        exth.extend(((body.len() + 12) as u32).to_be_bytes());
        exth.extend((recs.len() as u32).to_be_bytes());
        exth.extend(body);
        let name_off = 16 + 232 + exth.len();
        mobi[68..72].copy_from_slice(&(name_off as u32).to_be_bytes());
        mobi[72..76].copy_from_slice(&4u32.to_be_bytes());
        r0.extend(mobi);
        r0.extend(exth);
        r0.extend(b"Full");
        let offs = [table_end, table_end + r0.len(), table_end + r0.len() + 5];
        for (i, o) in offs.iter().enumerate() {
            b.extend((*o as u32).to_be_bytes());
            b.extend((i as u32).to_be_bytes());
        }
        b.extend([0, 0]);
        b.extend(&r0);
        b.extend(b"IMG-1");
        b.extend(b"COVER");
        std::fs::write(&p, &b).unwrap();
        assert_eq!(rows(&read(&p).unwrap()), [("Format", "Kindle (MOBI)"), ("Title", "Kindle Title"), ("Author", "Ann"), ("Language", "English")]);
        assert_eq!(cover(&p).unwrap(), b"COVER");
        assert_eq!(natural("p2.jpg", "p10.jpg"), std::cmp::Ordering::Less);
    }
}
