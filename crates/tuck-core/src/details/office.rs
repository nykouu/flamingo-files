// SPDX-License-Identifier: GPL-3.0-or-later
//! Office documents' details: Word, Excel and PowerPoint (OOXML: docx,
//! xlsx, pptx) and OpenDocument (odt, ods, odp, odg): title, author, who
//! saved it last, dates, the app, and how many pages, words, sheets or
//! slides. Both kinds are zip files of XML; nothing is drawn.

use crate::i18n::t;
use crate::tr;
use std::io::Read;
use std::path::Path;

use super::{Section, iso_date};

pub(super) fn read(p: &Path) -> Option<Section> {
    let file = std::fs::File::open(p).ok()?;
    let mut z = zip::ZipArchive::new(file).ok()?;
    if z.by_name("[Content_Types].xml").is_ok() {
        ooxml(&mut z, &super::ext_of(p))
    } else {
        odf(&mut z)
    }
}

type Zip = zip::ZipArchive<std::fs::File>;

fn entry(z: &mut Zip, name: &str) -> Option<String> {
    let mut e = z.by_name(name).ok()?;
    let mut s = String::new();
    (&mut e).take(16 << 20).read_to_string(&mut s).ok()?;
    Some(s)
}

/// The text of the first element called `local` (any namespace)
fn first(doc: &roxmltree::Document, local: &str) -> Option<String> {
    doc.descendants().find(|n| n.tag_name().name() == local).and_then(|n| n.text()).map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

// ---------------------------------------------------------------- OOXML

fn ooxml(z: &mut Zip, ext: &str) -> Option<Section> {
    let mut s = Section::new(t("Document"));
    let kind = match ext.chars().next() {
        Some('d') => t("Word document"),
        Some('x') => t("Excel workbook"),
        Some('p') => t("PowerPoint presentation"),
        _ => t("Office document"),
    };
    s.row(t("Format"), kind);
    // docProps/core.xml: Dublin Core and its own
    if let Some(xml) = entry(z, "docProps/core.xml")
        && let Ok(doc) = roxmltree::Document::parse(&xml)
    {
        for (label, local) in [(t("Title"), "title"), (t("Subject"), "subject"), (t("Author"), "creator"), (t("Keywords"), "keywords")] {
            if let Some(v) = first(&doc, local) {
                s.row(label, v);
            }
        }
        if let Some(v) = first(&doc, "lastModifiedBy").filter(|v| Some(v) != first(&doc, "creator").as_ref()) {
            s.row(t("Last Saved By"), v);
        }
        for (label, local) in [(t("Created"), "created"), (t("Modified"), "modified")] {
            if let Some(v) = first(&doc, local).and_then(|d| iso_date(&d)) {
                s.row(label, v);
            }
        }
    }
    // docProps/app.xml: the app, and its counts
    if let Some(xml) = entry(z, "docProps/app.xml")
        && let Ok(doc) = roxmltree::Document::parse(&xml)
    {
        let n = |local: &str| first(&doc, local).and_then(|v| v.parse::<usize>().ok()).filter(|n| *n > 0);
        if let Some(p) = n(t("Pages")) {
            s.row(t("Pages"), p.to_string());
        }
        if let Some(w) = n(t("Words")) {
            s.row(t("Words"), w.to_string());
        }
        if let Some(sl) = n(t("Slides")) {
            s.row(t("Slides"), sl.to_string());
        }
        if let Some(app) = first(&doc, t("Application")) {
            let v = first(&doc, "AppVersion").map(|v| tr!("{} {}", app, v)).unwrap_or(app);
            s.row(t("Made With"), v);
        }
    }
    // Excel: the sheets, by name
    if kind == "Excel workbook"
        && let Some(xml) = entry(z, "xl/workbook.xml")
        && let Ok(doc) = roxmltree::Document::parse(&xml)
    {
        let names: Vec<String> = doc.descendants().filter(|n| n.tag_name().name() == "sheet").filter_map(|n| n.attribute("name").map(str::to_string)).collect();
        sheets(&mut s, &names);
    }
    // PowerPoint without app.xml's count: its slides
    if kind == "PowerPoint presentation" && !s.rows.iter().any(|r| r.0 == "Slides") {
        let n = z.file_names().filter_map(|n| n.ok().map(|n| n.into_owned())).filter(|n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml")).count();
        if n > 0 {
            s.row(t("Slides"), n.to_string());
        }
    }
    if z.by_name("vbaProject.bin").is_ok() || z.file_names().filter_map(|n| n.ok().map(|n| n.into_owned())).any(|n| n.ends_with("vbaProject.bin")) {
        s.row(t("Macros"), t("Has macros"));
    }
    s.some()
}

fn sheets(s: &mut Section, names: &[String]) {
    if names.is_empty() {
        return;
    }
    let mut shown: Vec<String> = names.iter().take(6).cloned().collect();
    if names.len() > 6 {
        shown.push(tr!("and {} more", names.len() - 6));
    }
    s.row(t("Sheets"), format!("{} ({})", names.len(), shown.join(", ")));
}

// ---------------------------------------------------------- OpenDocument

fn odf(z: &mut Zip) -> Option<Section> {
    let mime = entry(z, "mimetype")?;
    let kind = match mime.trim() {
        m if m.ends_with("text") || m.ends_with("text-template") => t("Text document"),
        m if m.ends_with("spreadsheet") || m.ends_with("spreadsheet-template") => t("Spreadsheet"),
        m if m.ends_with("presentation") || m.ends_with("presentation-template") => t("Presentation"),
        m if m.ends_with("graphics") || m.ends_with("graphics-template") => t("Drawing"),
        _ => return None,
    };
    let mut s = Section::new(t("Document"));
    s.row(t("Format"), tr!("OpenDocument {}", kind));
    if let Some(xml) = entry(z, "meta.xml")
        && let Ok(doc) = roxmltree::Document::parse(&xml)
    {
        let creator = first(&doc, "initial-creator");
        for (label, value) in [(t("Title"), first(&doc, "title")), (t("Subject"), first(&doc, "subject")), (t("Author"), creator.clone()), (t("Keywords"), first(&doc, "keyword"))] {
            if let Some(v) = value {
                s.row(label, v);
            }
        }
        if let Some(v) = first(&doc, "creator").filter(|v| Some(v) != creator.as_ref()) {
            s.row(t("Last Saved By"), v);
        }
        for (label, local) in [(t("Created"), "creation-date"), (t("Modified"), "date")] {
            if let Some(v) = first(&doc, local).and_then(|d| iso_date(&d)) {
                s.row(label, v);
            }
        }
        if let Some(stats) = doc.descendants().find(|n| n.tag_name().name() == "document-statistic") {
            let n = |k: &str| stats.attributes().find(|a| a.name() == k).and_then(|a| a.value().parse::<usize>().ok()).filter(|n| *n > 0);
            if kind != "Presentation"
                && let Some(p) = n("page-count")
            {
                s.row(t("Pages"), p.to_string());
            }
            if let Some(w) = n("word-count") {
                s.row(t("Words"), w.to_string());
            }
        }
        if let Some(g) = first(&doc, "generator") {
            // ("LibreOffice/24.2.1.2$Linux_X86_64 LibreOffice_project/…")
            let app = g.split('$').next().unwrap_or(&g).replace('/', " ");
            s.row(t("Made With"), app);
        }
    }
    // Sheets and slides: content.xml's tables and pages
    if matches!(kind, "Spreadsheet" | "Presentation")
        && let Some(xml) = entry(z, "content.xml")
        && let Ok(doc) = roxmltree::Document::parse(&xml)
    {
        if kind == "Spreadsheet" {
            let names: Vec<String> = doc
                .descendants()
                .filter(|n| n.tag_name().name() == "table" && n.parent().is_some_and(|p| p.tag_name().name() == "spreadsheet"))
                .filter_map(|n| n.attributes().find(|a| a.name() == "name").map(|a| a.value().to_string()))
                .collect();
            sheets(&mut s, &names);
        } else {
            let n = doc.descendants().filter(|n| n.tag_name().name() == "page" && n.parent().is_some_and(|p| p.tag_name().name() == "presentation")).count();
            if n > 0 {
                s.row(t("Slides"), n.to_string());
            }
        }
    }
    s.some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_of(p: &Path, files: &[(&str, &str)]) {
        let mut z = zip::ZipWriter::new(std::fs::File::create(p).unwrap());
        for (name, body) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(body.as_bytes()).unwrap();
        }
        z.finish().unwrap();
    }

    fn rows(s: &Section) -> Vec<(&str, &str)> {
        s.rows.iter().map(|(k, v)| (*k, v.as_str())).collect()
    }

    #[test]
    fn word_and_excel() {
        let d = tempfile::tempdir().unwrap();
        let docx = d.path().join("a.docx");
        zip_of(&docx, &[
            ("[Content_Types].xml", "<Types/>"),
            ("docProps/core.xml", r#"<cp:coreProperties xmlns:cp="c" xmlns:dc="d" xmlns:dcterms="t"><dc:title>Plan</dc:title><dc:creator>Rex</dc:creator><cp:lastModifiedBy>Sam</cp:lastModifiedBy><dcterms:created>2024-05-01T12:00:00Z</dcterms:created></cp:coreProperties>"#),
            ("docProps/app.xml", "<Properties><Pages>3</Pages><Words>812</Words><Application>Microsoft Office Word</Application><AppVersion>16.0000</AppVersion></Properties>"),
        ]);
        let r = read(&docx).unwrap();
        let r = rows(&r);
        assert_eq!(&r[..4], [("Format", "Word document"), ("Title", "Plan"), ("Author", "Rex"), ("Last Saved By", "Sam")]);
        assert_eq!(r[4].0, "Created");
        assert_eq!(&r[5..], [("Pages", "3"), ("Words", "812"), ("Made With", "Microsoft Office Word 16.0000")]);
        let xlsx = d.path().join("b.xlsx");
        zip_of(&xlsx, &[("[Content_Types].xml", "<Types/>"), ("xl/workbook.xml", r#"<workbook><sheets><sheet name="Budget"/><sheet name="Notes"/></sheets></workbook>"#), ("xl/vbaProject.bin", "x")]);
        assert_eq!(rows(&read(&xlsx).unwrap()), [("Format", "Excel workbook"), ("Sheets", "2 (Budget, Notes)"), ("Macros", "Has macros")]);
    }

    #[test]
    fn opendocument() {
        let d = tempfile::tempdir().unwrap();
        let ods = d.path().join("a.ods");
        zip_of(&ods, &[
            ("mimetype", "application/vnd.oasis.opendocument.spreadsheet"),
            ("meta.xml", r#"<office:document-meta xmlns:office="o" xmlns:meta="m" xmlns:dc="d"><office:meta><meta:initial-creator>Rex</meta:initial-creator><dc:title>Sums</dc:title><meta:generator>LibreOffice/24.2.1.2$Linux_X86_64 LibreOffice_project/abc</meta:generator><meta:document-statistic meta:page-count="2" meta:word-count="0"/></office:meta></office:document-meta>"#),
            ("content.xml", r#"<office:document-content xmlns:office="o" xmlns:table="t"><office:body><office:spreadsheet><table:table table:name="One"/><table:table table:name="Two"/></office:spreadsheet></office:body></office:document-content>"#),
        ]);
        assert_eq!(rows(&read(&ods).unwrap()), [("Format", "OpenDocument Spreadsheet"), ("Title", "Sums"), ("Author", "Rex"), ("Pages", "2"),
                                                ("Made With", "LibreOffice 24.2.1.2"), ("Sheets", "2 (One, Two)")]);
        std::fs::write(d.path().join("x.odt"), b"not a zip").unwrap();
        assert!(read(&d.path().join("x.odt")).is_none());
    }
}
