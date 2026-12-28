// SPDX-License-Identifier: GPL-3.0-or-later
//! VectorCraft documents (.vectorcraft, .drawcraft, .vctemplate): JSON that
//! opens with the picture VectorCraft saves of the artwork, a base64 PNG at
//! `"preview": { "mime": "image/png", "data": "…" }`, before the document
//! itself (and the binary parts after it). That picture is their thumbnail
//! and preview here, as it is in Windows' Explorer with VectorCraft's own
//! thumbnail handler.

use base64::Engine;
use std::io::Read;
use std::path::Path;

/// What VectorCraft's files are called (by name: the system's MIME type
/// for them is only there when VectorCraft is installed)
pub fn is_vectorcraft(path: &Path, mime: &str) -> bool {
    mime == "application/x-vectorcraft"
        || path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "vectorcraft" | "drawcraft" | "vctemplate"))
}

/// The most of a file read looking for the preview (it comes first, and
/// VectorCraft's are 1024 px PNGs, well under this)
const HEAD_MAX: u64 = 32 * 1024 * 1024;

/// The preview's PNG, if the file has one
pub fn preview_png(path: &Path) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    std::fs::File::open(path).ok()?.take(HEAD_MAX).read_to_end(&mut head).ok()?;
    preview_in(&head)
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    hay.get(from..)?.windows(needle.len()).position(|w| w == needle).map(|i| i + from)
}

fn preview_in(head: &[u8]) -> Option<Vec<u8>> {
    // (a VectorCraft document, not any JSON with a "preview")
    let start = find(head, b"\"format\"", 0).filter(|&i| i < 4096)?;
    find(head, b"\"vectorcraft\"", start).filter(|&i| i < start + 64)?;
    let p = find(head, b"\"preview\"", 0)?;
    let d = find(head, b"\"data\"", p).filter(|&i| i < p + 4096)?;
    let open = find(head, b"\"", d + 6)? + 1;
    let close = find(head, b"\"", open)?;
    let b64: Vec<u8> = head[open..close].iter().copied().filter(|c| !c.is_ascii_whitespace()).collect();
    let png = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    png.starts_with(b"\x89PNG\r\n\x1a\n").then_some(png)
}

/// The preview as RGBA, at most `px` across
pub fn thumbnail(path: &Path, px: u32) -> Option<(u32, u32, Vec<u8>)> {
    let img = image::load_from_memory_with_format(&preview_png(path)?, image::ImageFormat::Png).ok()?;
    let img = if img.width() > px || img.height() > px { img.thumbnail(px, px) } else { img };
    let rgba = img.to_rgba8();
    Some((rgba.width(), rgba.height(), rgba.into_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_preview() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(3, 2, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
        let mut file = format!("{{\n  \"format\": \"vectorcraft\",\n  \"version\": 5,\n  \"preview\": {{\n    \"mime\": \"image/png\",\n    \"data\": \"{b64}\"\n  }},\n  \"doc\": {{}}\n}}").into_bytes();
        file.extend_from_slice(b"\x89\x00binary after");
        assert_eq!(preview_in(&file).as_deref(), Some(png.as_slice()));
        assert_eq!(preview_in(b"{\"format\": \"other\", \"preview\": {\"data\": \"AAAA\"}}"), None);
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.vectorcraft");
        std::fs::write(&p, &file).unwrap();
        assert!(is_vectorcraft(&p, "application/octet-stream"));
        let (w, h, px) = thumbnail(&p, 256).unwrap();
        assert_eq!((w, h, px.len()), (3, 2, 24));
    }
}
