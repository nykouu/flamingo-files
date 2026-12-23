// SPDX-License-Identifier: GPL-3.0-or-later
//! A forgiving reader of a book's HTML (EPUB's XHTML, a Kindle book's
//! markup), and the builder that turns tags and words into blocks. It
//! keeps the words and the shape of the text, and lets the rest go: no
//! styles, scripts, tables' layout or links.

use super::{Block, BookText, MAX_CHARS, MAX_PICTURES, Span, Style};

/// An opening tag: its name in lower case (without an `xhtml:` prefix), and
/// its attributes
pub(crate) struct Tag {
    pub name: String,
    pub attrs: Vec<(String, String)>,
}

impl Tag {
    pub fn new(name: &str) -> Tag {
        Tag { name: name.to_string(), attrs: Vec::new() }
    }

    /// An attribute by its name, or by its name after a prefix
    /// (`xlink:href`, `l:href` for "href")
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key || k.rsplit_once(':').is_some_and(|(_, local)| local == key))
            .map(|(_, v)| v.as_str())
    }
}

/// Reads one picture a tag names, as its file's bytes
pub(crate) type Pictures<'a> = &'a mut dyn FnMut(&Tag) -> Option<Vec<u8>>;

pub(crate) struct Builder {
    out: BookText,
    spans: Vec<Span>,
    /// The style the paragraph being written started in
    para: Style,
    /// What sets the style now: (tag, style), innermost last
    styles: Vec<(String, Style)>,
    bold: u32,
    italic: u32,
    mono: u32,
    skip: u32,
    chars: usize,
    pictures: usize,
}

const SKIPPED: &[&str] = &["head", "script", "style", "title", "noscript", "template", "object", "math"];
const VOID: &[&str] = &["br", "hr", "img", "image", "meta", "link", "input", "col", "area", "source", "wbr", "basefont", "mbp:pagebreak"];
const BLOCKS: &[&str] = &[
    "p", "div", "section", "article", "aside", "header", "footer", "main", "nav", "li", "ul", "ol", "dl", "dt", "dd", "blockquote", "h1",
    "h2", "h3", "h4", "h5", "h6", "pre", "center", "table", "tr", "td", "th", "caption", "figure", "figcaption", "address", "body", "html",
    "hgroup",
];

impl Builder {
    pub fn new() -> Builder {
        Builder {
            out: BookText::default(),
            spans: Vec::new(),
            para: Style::Body,
            styles: Vec::new(),
            bold: 0,
            italic: 0,
            mono: 0,
            skip: 0,
            chars: 0,
            pictures: 0,
        }
    }

    /// Read as much as a preview reads
    pub fn full(&self) -> bool {
        self.out.cut
    }

    pub fn finish(mut self) -> BookText {
        self.flush();
        // (no rule at the start or end, nor two together)
        let mut blocks: Vec<Block> = Vec::with_capacity(self.out.blocks.len());
        for b in self.out.blocks.drain(..) {
            if b == Block::Rule && blocks.last().is_none_or(|l| *l == Block::Rule) {
                continue;
            }
            blocks.push(b);
        }
        while blocks.last() == Some(&Block::Rule) {
            blocks.pop();
        }
        self.out.blocks = blocks;
        self.out
    }

    fn style(&self) -> Style {
        self.styles.last().map(|s| s.1).unwrap_or(Style::Body)
    }

    /// End the paragraph being written
    fn flush(&mut self) {
        if let Some(last) = self.spans.last_mut() {
            let t = last.text.trim_end().len();
            last.text.truncate(t);
        }
        self.spans.retain(|s| !s.text.is_empty());
        if !self.spans.is_empty() {
            let spans = std::mem::take(&mut self.spans);
            self.out.blocks.push(Block::Text { style: self.para, spans });
        }
    }

    pub fn text(&mut self, t: &str) {
        if self.skip > 0 || self.out.cut || t.is_empty() {
            return;
        }
        let pre = self.style() == Style::Pre;
        let starting = self.spans.iter().all(|s| s.text.is_empty());
        let mut add = String::with_capacity(t.len());
        if pre {
            add.push_str(t);
        } else {
            // (spaces and line ends as one space, none at a paragraph's start)
            let mut space = starting || self.spans.last().is_some_and(|s| s.text.ends_with([' ', '\n']));
            for c in t.chars() {
                if c.is_whitespace() && c != '\u{a0}' {
                    if !space {
                        add.push(' ');
                        space = true;
                    }
                } else {
                    add.push(c);
                    space = false;
                }
            }
            if add.is_empty() {
                return;
            }
        }
        if starting {
            self.para = self.style();
        }
        self.chars += add.chars().count();
        let (bold, italic, mono) = (self.bold > 0, self.italic > 0, self.mono > 0 || pre);
        match self.spans.last_mut() {
            Some(s) if s.bold == bold && s.italic == italic && s.mono == mono => s.text.push_str(&add),
            _ => self.spans.push(Span { text: add, bold, italic, mono }),
        }
        if self.chars > MAX_CHARS {
            self.flush();
            self.out.cut = true;
        }
    }

    /// A line break inside a paragraph
    fn line(&mut self) {
        if let Some(s) = self.spans.last_mut()
            && !s.text.is_empty()
        {
            let t = s.text.trim_end_matches(' ').len();
            s.text.truncate(t);
            s.text.push('\n');
        }
    }

    pub fn open(&mut self, tag: &Tag, pictures: Pictures) {
        let name = tag.name.as_str();
        if self.out.cut {
            return;
        }
        if SKIPPED.contains(&name) {
            self.skip += 1;
            return;
        }
        if self.skip > 0 {
            return;
        }
        match name {
            "b" | "strong" => self.bold += 1,
            "i" | "em" | "cite" | "dfn" | "var" => self.italic += 1,
            "code" | "tt" | "kbd" | "samp" => self.mono += 1,
            "br" => self.line(),
            "hr" => {
                self.flush();
                self.out.blocks.push(Block::Rule);
            }
            "mbp:pagebreak" => self.flush(),
            "img" | "image" => {
                if self.pictures < MAX_PICTURES
                    && let Some(block) = pictures(tag).and_then(|b| super::picture(&b))
                {
                    self.flush();
                    self.out.blocks.push(block);
                    self.pictures += 1;
                }
            }
            _ if BLOCKS.contains(&name) => {
                let style = match name {
                    h if h.len() == 2 && h.starts_with('h') && h.as_bytes()[1].is_ascii_digit() => Some(Style::Heading(h.as_bytes()[1] - b'0')),
                    "blockquote" => Some(Style::Quote),
                    "li" | "dd" => Some(Style::Item),
                    "center" => Some(Style::Center),
                    "pre" => Some(Style::Pre),
                    _ => None,
                };
                // (a paragraph inside a heading, as FictionBook titles have:
                // a line of the heading)
                if matches!(self.style(), Style::Heading(_)) && name == "p" {
                    self.line();
                } else {
                    self.flush();
                }
                if let Some(s) = style {
                    self.styles.push((name.to_string(), s));
                }
                if name == "li" {
                    self.text("• ");
                }
            }
            _ => {}
        }
    }

    pub fn close(&mut self, name: &str) {
        if SKIPPED.contains(&name) {
            self.skip = self.skip.saturating_sub(1);
            return;
        }
        if self.skip > 0 || self.out.cut {
            return;
        }
        match name {
            "b" | "strong" => self.bold = self.bold.saturating_sub(1),
            "i" | "em" | "cite" | "dfn" | "var" => self.italic = self.italic.saturating_sub(1),
            "code" | "tt" | "kbd" | "samp" => self.mono = self.mono.saturating_sub(1),
            _ if BLOCKS.contains(&name) => {
                if !(matches!(self.style(), Style::Heading(_)) && name == "p") {
                    self.flush();
                }
                if let Some(i) = self.styles.iter().rposition(|(t, _)| t == name) {
                    self.styles.truncate(i);
                }
            }
            _ => {}
        }
    }
}

/// Feed `src`'s tags and words to `b`
pub(crate) fn feed(src: &str, b: &mut Builder, pictures: Pictures) {
    let bytes = src.as_bytes();
    let mut i = 0;
    let mut text_start = 0;
    while i < bytes.len() && !b.full() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        b.text(&decode(&src[text_start..i]));
        let rest = &src[i..];
        // (comments, declarations, CDATA)
        if rest.starts_with("<!--") {
            i += rest.find("-->").map(|e| e + 3).unwrap_or(rest.len());
            text_start = i;
            continue;
        }
        if let Some(cdata) = rest.strip_prefix("<![CDATA[") {
            let end = cdata.find("]]>").unwrap_or(cdata.len());
            b.text(&cdata[..end]);
            i += 9 + end + 3.min(cdata.len() - end);
            text_start = i;
            continue;
        }
        // (the tag's end: its '>' outside quotes)
        let mut j = i + 1;
        let mut quote: Option<u8> = None;
        while j < bytes.len() {
            match (quote, bytes[j]) {
                (None, b'"' | b'\'') => quote = Some(bytes[j]),
                (Some(q), c) if c == q => quote = None,
                (None, b'>') => break,
                _ => {}
            }
            j += 1;
        }
        let inner = &src[i + 1..j.min(bytes.len())];
        i = (j + 1).min(bytes.len());
        text_start = i;
        if inner.starts_with(['!', '?']) {
            continue;
        }
        if let Some(name) = inner.strip_prefix('/') {
            b.close(&tag_name(name));
            continue;
        }
        let self_closing = inner.ends_with('/');
        let tag = parse_tag(inner.trim_end_matches('/'));
        if tag.name.is_empty() || !tag.name.starts_with(|c: char| c.is_ascii_alphabetic()) {
            // (a '<' that opens no tag: text)
            b.text(&decode(&format!("<{inner}")));
            continue;
        }
        // (a script's or a style's text can hold '<': jump to its end)
        if matches!(tag.name.as_str(), "script" | "style") && !self_closing {
            let close = format!("</{}", tag.name);
            let lower = src[i..].to_ascii_lowercase();
            let end = lower.find(&close).map(|e| i + e).unwrap_or(src.len());
            i = src[end..].find('>').map(|e| end + e + 1).unwrap_or(src.len());
            text_start = i;
            continue;
        }
        b.open(&tag, pictures);
        // (a void tag closes nothing; `<div/>` closes itself)
        if self_closing && !VOID.contains(&tag.name.as_str()) {
            b.close(&tag.name);
        }
    }
    if text_start < src.len() && !b.full() {
        b.text(&decode(&src[text_start..]));
    }
}

fn tag_name(s: &str) -> String {
    let name: String = s.trim().chars().take_while(|c| !c.is_whitespace() && *c != '/' && *c != '>').collect::<String>().to_ascii_lowercase();
    match name.split_once(':') {
        Some(("xhtml" | "html" | "h", local)) => local.to_string(),
        _ => name,
    }
}

fn parse_tag(s: &str) -> Tag {
    let name = tag_name(s);
    let mut attrs = Vec::new();
    let rest = s.trim_start();
    let mut rest = &rest[rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len())..];
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let key_end = rest.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(rest.len());
        let key = rest[..key_end].to_ascii_lowercase();
        rest = rest[key_end..].trim_start();
        let mut value = String::new();
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            if let Some(q) = after.chars().next().filter(|c| *c == '"' || *c == '\'') {
                let body = &after[1..];
                let end = body.find(q).unwrap_or(body.len());
                value = decode(&body[..end]);
                rest = &body[(end + 1).min(body.len())..];
            } else {
                let end = after.find(char::is_whitespace).unwrap_or(after.len());
                value = decode(&after[..end]);
                rest = &after[end..];
            }
        }
        if !key.is_empty() {
            attrs.push((key, value));
        }
    }
    Tag { name, attrs }
}

/// Text with its character references (`&amp;`, `&#8217;`, `&eacute;`…)
/// turned into the characters
pub(crate) fn decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest[1..].find(|c: char| c == ';' || c.is_whitespace() || c == '&').map(|e| e + 1);
        let found = end.filter(|e| rest.as_bytes()[*e] == b';').and_then(|e| entity(&rest[1..e]).map(|c| (c, e)));
        match found {
            Some((c, e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<char> {
    if let Some(num) = name.strip_prefix('#') {
        let n = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse().ok()?,
        };
        return char::from_u32(n).filter(|c| *c != '\0');
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "shy" => '\u{ad}',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "sbquo" => '‚',
        "bdquo" => '„',
        "laquo" => '«',
        "raquo" => '»',
        "lsaquo" => '‹',
        "rsaquo" => '›',
        "bull" => '•',
        "middot" => '·',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "deg" => '°',
        "times" => '×',
        "divide" => '÷',
        "sect" => '§',
        "para" => '¶',
        "dagger" => '†',
        "Dagger" => '‡',
        "prime" => '′',
        "Prime" => '″',
        "iexcl" => '¡',
        "iquest" => '¿',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "cent" => '¢',
        "frac12" => '½',
        "frac14" => '¼',
        "frac34" => '¾',
        "eacute" => 'é',
        "egrave" => 'è',
        "ecirc" => 'ê',
        "euml" => 'ë',
        "aacute" => 'á',
        "agrave" => 'à',
        "acirc" => 'â',
        "auml" => 'ä',
        "atilde" => 'ã',
        "aring" => 'å',
        "aelig" => 'æ',
        "ccedil" => 'ç',
        "iacute" => 'í',
        "igrave" => 'ì',
        "icirc" => 'î',
        "iuml" => 'ï',
        "ntilde" => 'ñ',
        "oacute" => 'ó',
        "ograve" => 'ò',
        "ocirc" => 'ô',
        "ouml" => 'ö',
        "otilde" => 'õ',
        "oslash" => 'ø',
        "oelig" => 'œ',
        "szlig" => 'ß',
        "uacute" => 'ú',
        "ugrave" => 'ù',
        "ucirc" => 'û',
        "uuml" => 'ü',
        "yacute" => 'ý',
        "yuml" => 'ÿ',
        "Eacute" => 'É',
        "Egrave" => 'È',
        "Aacute" => 'Á',
        "Agrave" => 'À',
        "Auml" => 'Ä',
        "Ccedil" => 'Ç',
        "Ntilde" => 'Ñ',
        "Oacute" => 'Ó',
        "Ouml" => 'Ö',
        "Uacute" => 'Ú',
        "Uuml" => 'Ü',
        "thinsp" => '\u{2009}',
        "ensp" => '\u{2002}',
        "emsp" => '\u{2003}',
        "zwnj" => '\u{200c}',
        "zwj" => '\u{200d}',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(src: &str) -> Vec<Block> {
        let mut b = Builder::new();
        feed(src, &mut b, &mut |t: &Tag| t.attr("src").map(|s| s.as_bytes().to_vec()));
        b.finish().blocks
    }

    fn text(style: Style, parts: &[(&str, bool, bool)]) -> Block {
        Block::Text { style, spans: parts.iter().map(|(t, b, i)| Span { text: t.to_string(), bold: *b, italic: *i, mono: false }).collect() }
    }

    #[test]
    fn paragraphs_headings_and_styles() {
        let blocks = read(
            "<?xml version='1.0'?><!DOCTYPE html><html><head><title>Skip me</title><style>p{a<b}</style></head><body>\n\
             <h1 class=\"x\">Chapter&nbsp;One</h1>\n<p>It was   a <i>dark</i> and\n<b>stormy</b> night&#8230;</p>\
             <!-- a comment <p>no</p> --><p>Line one<br/>line two</p><hr/><blockquote><p>Said &ldquo;so&rdquo;.</p></blockquote>\
             <ul><li>One</li><li>Two</li></ul><p>1 &lt; 2 &amp; 3 > 2, a & b</p><script>if (a<b) {}</script></body></html>",
        );
        assert_eq!(blocks, [
            text(Style::Heading(1), &[("Chapter\u{a0}One", false, false)]),
            text(Style::Body, &[("It was a ", false, false), ("dark", false, true), (" and ", false, false), ("stormy", true, false), (" night…", false, false)]),
            text(Style::Body, &[("Line one\nline two", false, false)]),
            Block::Rule,
            text(Style::Quote, &[("Said “so”.", false, false)]),
            text(Style::Item, &[("• One", false, false)]),
            text(Style::Item, &[("• Two", false, false)]),
            text(Style::Body, &[("1 < 2 & 3 > 2, a & b", false, false)]),
        ]);
    }

    #[test]
    fn unclosed_tags_and_kindle_markup() {
        // (a Kindle book's MOBI markup: not XML)
        let blocks = read("<p width=0>First<p>Second <font size=+1>big</font><mbp:pagebreak><p align=center>Third");
        assert_eq!(blocks, [
            text(Style::Body, &[("First", false, false)]),
            text(Style::Body, &[("Second big", false, false)]),
            text(Style::Body, &[("Third", false, false)]),
        ]);
        assert_eq!(decode("&bogus; &#x41;&#66;&amp"), "&bogus; AB&amp");
    }

    #[test]
    fn stops_at_the_most_it_reads() {
        let long = "<p>word word word word word word word word word</p>".repeat(MAX_CHARS / 40);
        let mut b = Builder::new();
        feed(&long, &mut b, &mut |_| None);
        let t = b.finish();
        assert!(t.cut);
        let chars: usize = t.blocks.iter().map(|b| match b { Block::Text { spans, .. } => spans.iter().map(|s| s.text.len()).sum(), _ => 0 }).sum();
        assert!(chars <= MAX_CHARS + 100);
    }
}
