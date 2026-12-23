// SPDX-License-Identifier: GPL-3.0-or-later
//! An EPUB's text: its chapters in reading order (the spine), with the
//! pictures they show.

use std::path::Path;

use super::BookText;
use super::html::{Builder, Tag, feed};
use crate::details::ebook::{join, zip_bytes};

/// The most one chapter, or one picture, may take
const MAX_FILE: u64 = 16 << 20;

pub(super) fn read(p: &Path) -> Option<BookText> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(p).ok()?).ok()?;
    let container = crate::details::xml_text(&zip_bytes(&mut z, "META-INF/container.xml", 1 << 20)?);
    let doc = roxmltree::Document::parse(&container).ok()?;
    let opf_path = doc.descendants().find(|n| n.tag_name().name() == "rootfile")?.attribute("full-path")?.to_string();
    let opf = crate::details::xml_text(&zip_bytes(&mut z, &opf_path, 8 << 20)?);
    let doc = roxmltree::Document::parse(&opf).ok()?;
    let base = opf_path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
    // (the manifest: id → file; the spine: ids in reading order)
    let manifest: Vec<(&str, String)> = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "item")
        .filter_map(|n| Some((n.attribute("id")?, join(&base, n.attribute("href")?))))
        .collect();
    let chapters: Vec<String> = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "itemref" && n.attribute("linear") != Some("no"))
        .filter_map(|n| n.attribute("idref"))
        .filter_map(|id| manifest.iter().find(|(i, _)| *i == id).map(|(_, f)| f.clone()))
        .collect();
    let mut b = Builder::new();
    for chapter in chapters {
        if b.full() {
            break;
        }
        let Some(bytes) = zip_bytes(&mut z, &chapter, MAX_FILE) else { continue };
        let src = crate::details::xml_text(&bytes);
        let dir = chapter.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
        let mut pictures = |t: &Tag| -> Option<Vec<u8>> {
            let href = t.attr("src").or_else(|| t.attr("href"))?;
            if href.starts_with("data:") || href.contains("://") {
                return None;
            }
            zip_bytes(&mut z, &join(&dir, href), MAX_FILE)
        };
        feed(&src, &mut b, &mut pictures);
    }
    Some(b.finish())
}

#[cfg(test)]
mod tests {
    use super::super::{Block, Style};
    use super::*;
    use std::io::Write;

    #[test]
    fn chapters_in_spine_order_with_pictures() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.epub");
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(40, 20, image::Rgba([1, 2, 3, 255])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
        let files: &[(&str, &[u8])] = &[
            ("META-INF/container.xml", br#"<container><rootfiles><rootfile full-path="OPS/book.opf"/></rootfiles></container>"#),
            ("OPS/book.opf", br#"<package><manifest><item id="a" href="text/one.xhtml"/><item id="b" href="text/two%20b.xhtml"/><item id="n" href="notes.xhtml"/></manifest>
              <spine><itemref idref="b"/><itemref idref="n" linear="no"/><itemref idref="a"/></spine></package>"#),
            ("OPS/text/one.xhtml", b"<html><body><h2>Second</h2><p>The end.</p></body></html>"),
            ("OPS/text/two b.xhtml", b"<html><body><h1>First</h1><p><img src=\"../img/pic.png\"/></p><p>Hello.</p></body></html>"),
            ("OPS/notes.xhtml", b"<p>Notes</p>"),
            ("OPS/img/pic.png", &png),
        ];
        for (name, body) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(body).unwrap();
        }
        z.finish().unwrap();
        let t = read(&p).unwrap();
        let shape: Vec<String> = t
            .blocks
            .iter()
            .map(|b| match b {
                Block::Text { style, spans } => format!("{style:?}: {}", spans[0].text),
                Block::Picture { width, height, .. } => format!("picture {width}×{height}"),
                Block::Rule => "rule".into(),
            })
            .collect();
        assert_eq!(shape, ["Heading(1): First", "picture 40×20", "Body: Hello.", "Heading(2): Second", "Body: The end."]);
        assert!(!t.cut);
        let _ = Style::Body;
    }
}
