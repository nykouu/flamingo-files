// SPDX-License-Identifier: GPL-3.0-or-later
//! PDF rendering with Poppler. Safe to call from worker threads: each call
//! opens its own document.

use tuck_core::n_;
use tuck_core::i18n::t;
use tuck_core::tr;
use std::path::Path;

use gtk::cairo;

/// One rendered page: premultiplied BGRA (Cairo ARGB32) pixels.
pub struct Page {
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub data: Vec<u8>,
}

/// A PDF's details for the Info panel's Document section: title, author,
/// subject, pages, page size, dates, what made it, and what it holds or
/// keeps back (a password, printing or copying turned off, attachments,
/// signatures, forms' scripts). None when it can't be read at all.
pub fn info(path: &Path) -> Option<Vec<(&'static str, String)>> {
    let uri = tuck_core::thumbs::uri_for(path);
    let doc = match poppler::Document::from_file(&uri, None) {
        Ok(d) => d,
        Err(e) if e.matches(poppler::Error::Encrypted) => return Some(vec![(t("Protection"), t("Needs a password to open").into())]),
        Err(_) => return None,
    };
    let mut rows: Vec<(&'static str, String)> = Vec::new();
    let text = |s: Option<gtk::glib::GString>| s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    for (label, value) in [(t("Title"), text(doc.title())), (t("Author"), text(doc.author())), (t("Subject"), text(doc.subject())), (t("Keywords"), text(doc.keywords()))] {
        if let Some(v) = value {
            rows.push((label, v));
        }
    }
    let pages = doc.n_pages();
    rows.push((t("Pages"), pages.to_string()));
    if let Some(page) = doc.page(0) {
        let (w, h) = page.size();
        if let Some(s) = page_size(w, h) {
            rows.push((t("Page Size"), s));
        }
    }
    let date = |d: Option<gtk::glib::DateTime>| d.map(|d| tuck_core::format::date_full(d.to_unix()));
    if let Some(d) = date(doc.creation_datetime()) {
        rows.push((t("Created"), d));
    }
    if let Some(d) = date(doc.mod_datetime()) {
        rows.push((t("Modified"), d));
    }
    // (the app it was written in, and what turned that into a PDF)
    match (text(doc.creator()), text(doc.producer())) {
        (Some(c), Some(p)) if c != p => {
            rows.push((t("Made With"), c));
            rows.push((t("PDF Producer"), p));
        }
        (Some(one), _) | (None, Some(one)) => rows.push((t("Made With"), one)),
        (None, None) => {}
    }
    if let Some(v) = text(doc.pdf_version_string()) {
        rows.push((t("Version"), v.trim_start_matches("PDF-").to_string()));
    }
    let perms = doc.permissions();
    let mut kept: Vec<&str> = Vec::new();
    if !perms.contains(poppler::Permissions::OK_TO_PRINT) {
        kept.push(t("printing"));
    }
    if !perms.contains(poppler::Permissions::OK_TO_COPY) {
        kept.push(t("copying"));
    }
    if !perms.contains(poppler::Permissions::OK_TO_MODIFY) {
        kept.push(t("changes"));
    }
    if !kept.is_empty() {
        rows.push((t("Protection"), tr!("No {}", join_and(&kept))));
    }
    let n = doc.n_attachments();
    if n > 0 {
        rows.push((t("Attachments"), n.to_string()));
    }
    let s = doc.n_signatures();
    if s > 0 {
        rows.push((t("Signatures"), s.to_string()));
    }
    if doc.has_javascript() {
        rows.push((t("Scripts"), t("Has JavaScript").into()));
    }
    Some(rows)
}

/// "printing", "printing and copying", "printing, copying and changes"
fn join_and(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => tr!("{} and {}", rest.join(", "), last),
    }
}

/// A page's size, in points (1/72 in): its paper's name where it is one,
/// then the size in the paper's own units ("A4, 210 × 297 mm", "Letter,
/// 8.5 × 11 in"), else in millimetres
fn page_size(w: f64, h: f64) -> Option<String> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let (mm_w, mm_h) = (w / 72.0 * 25.4, h / 72.0 * 25.4);
    let (short, long) = if mm_w <= mm_h { (mm_w, mm_h) } else { (mm_h, mm_w) };
    let landscape = mm_w > mm_h;
    const PAPERS: &[(&str, f64, f64, bool)] = &[
        ("A3", 297.0, 420.0, false),
        ("A4", 210.0, 297.0, false),
        ("A5", 148.0, 210.0, false),
        ("A6", 105.0, 148.0, false),
        ("B5", 176.0, 250.0, false),
        (n_!("Letter"), 215.9, 279.4, true),
        (n_!("Legal"), 215.9, 355.6, true),
        (n_!("Tabloid"), 279.4, 431.8, true),
        (n_!("Executive"), 184.15, 266.7, true),
    ];
    let side = |a: f64, b: f64, inches: bool| {
        if inches {
            let f = |v: f64| {
                let s = format!("{:.2}", v / 25.4);
                s.trim_end_matches('0').trim_end_matches('.').to_string()
            };
            tr!("{} × {} in", f(a), f(b))
        } else {
            tr!("{} × {} mm", a.round() as i64, b.round() as i64)
        }
    };
    let (w_out, h_out) = (mm_w, mm_h);
    for (name, pw, ph, inches) in PAPERS {
        if (short - pw).abs() < 2.0 && (long - ph).abs() < 2.0 {
            let turned = if landscape { t(", landscape") } else { "" };
            return Some(tr!("{}{}, {}", t(name), turned, side(w_out, h_out, *inches)));
        }
    }
    Some(side(w_out, h_out, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_sizes() {
        assert_eq!(page_size(595.276, 841.89).unwrap(), "A4, 210 × 297 mm");
        assert_eq!(page_size(612.0, 792.0).unwrap(), "Letter, 8.5 × 11 in");
        assert_eq!(page_size(842.0, 595.0).unwrap(), "A4, landscape, 297 × 210 mm");
        assert_eq!(page_size(1920.0, 1080.0).unwrap(), "677 × 381 mm");
        assert_eq!(join_and(&["printing", "copying", "changes"]), "printing, copying and changes");
    }
}

/// Render page `index` so its longer side is `max_px`.
pub fn render(path: &Path, index: i32, max_px: u32) -> Option<Page> {
    let uri = tuck_core::thumbs::uri_for(path);
    let doc = poppler::Document::from_file(&uri, None).ok()?;
    let page = doc.page(index)?;
    let (w, h) = page.size();
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    draw(&page, max_px as f64 / w.max(h))
}

/// Render `page` `width` pixels wide
pub fn render_page(page: &poppler::Page, width: u32) -> Option<Page> {
    let (w, h) = page.size();
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    draw(page, width as f64 / w)
}

fn draw(page: &poppler::Page, scale: f64) -> Option<Page> {
    let (w, h) = page.size();
    let (pw, ph) = ((w * scale).ceil() as i32, (h * scale).ceil() as i32);
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, pw, ph).ok()?;
    {
        let cr = cairo::Context::new(&surface).ok()?;
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.paint().ok()?;
        cr.scale(scale, scale);
        page.render(&cr);
    }
    surface.flush();
    let stride = surface.stride();
    let data = surface.data().ok()?.to_vec();
    Some(Page { width: pw, height: ph, stride, data })
}

/// Page 1 as straight RGBA pixels (for the thumbnail cache).
pub fn first_page_rgba(path: &Path, max_px: u32) -> Option<(u32, u32, Vec<u8>)> {
    let p = render(path, 0, max_px)?;
    let mut out = Vec::with_capacity((p.width * p.height * 4) as usize);
    for row in 0..p.height {
        let line = &p.data[(row * p.stride) as usize..][..(p.width * 4) as usize];
        for px in line.as_chunks::<4>().0 {
            // Cairo ARGB32 in memory (little endian): B, G, R, A, premultiplied.
            let a = px[3] as u32;
            let un = |c: u8| (c as u32 * 255 + a / 2).checked_div(a).map_or(0, |v| v.min(255) as u8);
            out.extend_from_slice(&[un(px[2]), un(px[1]), un(px[0]), px[3]]);
        }
    }
    Some((p.width as u32, p.height as u32, out))
}

impl Page {
    pub fn texture(self) -> gtk::gdk::Texture {
        let bytes = gtk::glib::Bytes::from_owned(self.data);
        let format = if cfg!(target_endian = "little") {
            gtk::gdk::MemoryFormat::B8g8r8a8Premultiplied
        } else {
            gtk::gdk::MemoryFormat::A8r8g8b8Premultiplied
        };
        gtk::gdk::MemoryTexture::new(self.width, self.height, format, &bytes, self.stride as usize).upcast()
    }
}

use gtk::prelude::Cast;
