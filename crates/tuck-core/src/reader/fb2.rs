// SPDX-License-Identifier: GPL-3.0-or-later
//! A FictionBook's (FB2) text: its first body, its sections' titles as
//! headings, its poems and epigraphs as quotes, its pictures from the book's
//! own binaries.

use std::path::Path;

use super::BookText;
use super::html::{Builder, Tag};

pub(super) fn read(p: &Path) -> Option<BookText> {
    if std::fs::metadata(p).ok()?.len() > 64 << 20 {
        return None;
    }
    let text = crate::details::xml_text(&std::fs::read(p).ok()?);
    let opts = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let doc = roxmltree::Document::parse_with_options(&text, opts).ok()?;
    let body = doc.descendants().find(|n| n.tag_name().name() == "body")?;
    let mut pictures = |t: &Tag| -> Option<Vec<u8>> {
        use base64::Engine;
        let id = t.attr("href")?.strip_prefix('#')?;
        let bin = doc.descendants().find(|n| n.tag_name().name() == "binary" && n.attribute("id") == Some(id))?;
        let clean: String = bin.text()?.chars().filter(|c| !c.is_whitespace()).collect();
        base64::engine::general_purpose::STANDARD.decode(clean).ok()
    };
    let mut b = Builder::new();
    walk(body, 0, &mut b, &mut pictures);
    Some(b.finish())
}

/// FictionBook's names as HTML's; None for what is passed over
fn html_name(name: &str, depth: usize) -> Option<&'static str> {
    Some(match name {
        "section" | "stanza" | "body" => "div",
        "title" => match depth {
            0 => "h1",
            1 => "h2",
            _ => "h3",
        },
        "subtitle" => "h4",
        "p" | "v" | "text-author" => "p",
        "poem" | "epigraph" | "cite" => "blockquote",
        "emphasis" => "i",
        "strong" => "b",
        "code" => "code",
        "empty-line" => "br",
        "image" => "img",
        "table" => "table",
        "tr" => "tr",
        "td" | "th" => "td",
        _ => return None,
    })
}

fn walk(node: roxmltree::Node, depth: usize, b: &mut Builder, pictures: super::html::Pictures) {
    for child in node.children() {
        if b.full() {
            return;
        }
        if child.is_text() {
            b.text(child.text().unwrap_or(""));
            continue;
        }
        if !child.is_element() {
            continue;
        }
        let local = child.tag_name().name();
        let deeper = depth + usize::from(local == "section");
        match html_name(local, deeper) {
            Some(name) => {
                let mut tag = Tag::new(name);
                tag.attrs = child.attributes().map(|a| (a.name().to_string(), a.value().to_string())).collect();
                b.open(&tag, pictures);
                walk(child, deeper, b, pictures);
                if !matches!(name, "br" | "img") {
                    b.close(name);
                }
            }
            // (a link, a style: their words)
            None => walk(child, deeper, b, pictures),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Block;
    use super::*;

    #[test]
    fn sections_titles_poems() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.fb2");
        std::fs::write(
            &p,
            r#"<?xml version="1.0" encoding="utf-8"?><FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
            <description><title-info><book-title>Skip</book-title></title-info></description>
            <body><title><p>The Book</p></title>
              <section><title><p>Part One</p><p>Beginnings</p></title><p>Some <emphasis>words</emphasis>.</p>
                <poem><stanza><v>A line</v><v>Another</v></stanza></poem><empty-line/><p>After.</p></section>
            </body><body name="notes"><p>Note</p></body></FictionBook>"#,
        )
        .unwrap();
        let t = read(&p).unwrap();
        let shape: Vec<String> = t
            .blocks
            .iter()
            .map(|b| match b {
                Block::Text { style, spans } => format!("{style:?}: {}", spans.iter().map(|s| s.text.as_str()).collect::<String>()),
                _ => "other".into(),
            })
            .collect();
        assert_eq!(shape, ["Heading(1): The Book", "Heading(2): Part One\nBeginnings", "Body: Some words.", "Quote: A line", "Quote: Another", "Body: After."]);
    }
}
