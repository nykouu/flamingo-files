// SPDX-License-Identifier: GPL-3.0-or-later
//! Reading books for Quick Look: a comic's pages one at a time (`comic`),
//! and an e-book's text as simple blocks the UI sets itself (`text`):
//! headings, paragraphs, quotes, list items and pictures, with bold, italic
//! and code inside. Not the book's own layout: its words, in order.

pub mod comic;
mod epub;
mod fb2;
mod html;
mod mobi;

use std::path::Path;

/// How much text a preview reads before it stops (characters)
const MAX_CHARS: usize = 400_000;
/// How many pictures it keeps
const MAX_PICTURES: usize = 60;
/// A picture's longest side, at most
const PICTURE_PX: u32 = 640;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Body,
    /// 1 (biggest) to 6
    Heading(u8),
    Quote,
    Item,
    Center,
    /// Text set as is (a `pre`), in a fixed-width font
    Pre,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Text { style: Style, spans: Vec<Span> },
    /// RGBA, straight alpha
    Picture { width: u32, height: u32, rgba: Vec<u8> },
    Rule,
}

#[derive(Debug, Default)]
pub struct BookText {
    pub blocks: Vec<Block>,
    /// More was there than a preview reads
    pub cut: bool,
}

/// Why a book's text cannot be shown
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Locked to a store's reader (DRM)
    Protected,
    /// Not a book this can read
    Unreadable,
}

/// Books whose text `text` reads
pub fn is_book(p: &Path) -> bool {
    matches!(crate::details::ext_of(p).as_str(), "epub" | "mobi" | "azw" | "azw3" | "kf8" | "fb2")
}

/// Comics whose pages `comic::Comic` reads
pub fn is_comic(p: &Path) -> bool {
    matches!(crate::details::ext_of(p).as_str(), "cbz" | "cbr" | "cb7")
}

/// A book's text, from its start. Slow (it reads and decompresses the
/// book): away from the window.
pub fn text(p: &Path) -> Result<BookText, Why> {
    let book = match crate::details::ext_of(p).as_str() {
        "epub" => epub::read(p),
        "fb2" => fb2::read(p),
        "mobi" | "azw" | "azw3" | "kf8" => mobi::read(p)?,
        _ => None,
    };
    book.filter(|b| !b.blocks.is_empty()).ok_or(Why::Unreadable)
}

/// A picture from a book, made small enough to set in its text
fn picture(bytes: &[u8]) -> Option<Block> {
    let img = image::load_from_memory(bytes).ok()?;
    let (w, h) = (img.width(), img.height());
    // (a spacer or a tracking pixel)
    if w < 8 || h < 8 {
        return None;
    }
    let img = if w > PICTURE_PX || h > PICTURE_PX { img.resize(PICTURE_PX, PICTURE_PX, image::imageops::FilterType::Triangle) } else { img };
    let rgba = img.to_rgba8();
    Some(Block::Picture { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() })
}
