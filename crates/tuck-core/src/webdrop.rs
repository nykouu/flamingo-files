// SPDX-License-Identifier: GPL-3.0-or-later
//! What a web browser drops: a picture or a link dragged out of a page comes
//! as its address (http, https, or the picture itself in a data: address),
//! not as a file. Each is saved into the folder it was dropped on, named
//! as the site names it (its Content-Disposition, else the end of its
//! address), with the extension its type has when the name has none.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine;

use crate::ops::{Cancel, Observer, Progress};

/// Whether an address is one of a web page's (what a browser drops)
pub fn is_web(uri: &str) -> bool {
    let lower = uri.get(..8).unwrap_or(uri).to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("data:")
}

/// Save what `uri` points to into `dir`, under a name no other item there
/// has. The file is made first, then filled; taken away again if that fails
/// or is cancelled.
pub fn fetch(uri: &str, dir: &Path, obs: &mut dyn Observer, cancel: &Cancel) -> Result<PathBuf, String> {
    if uri.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("data:")) {
        let (mime, bytes) = decode_data(uri).ok_or("The dropped picture couldn't be read.")?;
        let name = with_extension("Dropped Image", &mime);
        let path = make(dir, &name)?;
        return std::fs::write(&path, bytes).map(|_| path.clone()).map_err(|e| {
            let _ = std::fs::remove_file(&path);
            e.to_string()
        });
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .user_agent(format!("Mozilla/5.0 (X11; Linux x86_64) Flamingo-Files/{}", crate::update::CURRENT))
        .build()
        .into();
    let mut resp = agent.get(uri).call().map_err(|e| match e {
        ureq::Error::StatusCode(c) => format!("The site answered {c} for {}", short(uri)),
        e => format!("{} couldn't be downloaded: {e}", short(uri)),
    })?;
    let mime = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let disposition = resp.headers().get("content-disposition").and_then(|v| v.to_str().ok()).map(String::from);
    let total = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let name = file_name(uri, disposition.as_deref(), &mime);
    let path = make(dir, &name)?;
    let result = (|| {
        let mut out = std::fs::File::create(&path).map_err(|e| e.to_string())?;
        let mut body = resp.body_mut().as_reader();
        let mut buf = vec![0u8; 256 * 1024];
        let mut done = 0u64;
        loop {
            if cancel.is_cancelled() {
                return Err("Cancelled".to_string());
            }
            let n = body.read(&mut buf).map_err(|e| format!("{} couldn't be downloaded: {e}", short(uri)))?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            done += n as u64;
            obs.progress(&Progress { files_done: 0, files_total: 1, bytes_done: done, bytes_total: total.max(done), current: name.clone() });
        }
        Ok(())
    })();
    match result {
        Ok(()) => Ok(path),
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            Err(e)
        }
    }
}

fn make(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let name = crate::names::unique_name(dir, name, &|_| false);
    crate::ops::create_file(dir, &name, None).map_err(|e| e.to_string())
}

fn short(uri: &str) -> String {
    let s: String = uri.chars().take(80).collect();
    if s.len() < uri.len() { format!("{s}…") } else { s }
}

/// The name to save it as: the site's own (Content-Disposition), else the
/// last part of its address, else "Download"; with the extension its type
/// has when it has none
pub fn file_name(uri: &str, disposition: Option<&str>, mime: &str) -> String {
    let from_header = disposition.and_then(disposition_name);
    let from_uri = || {
        let path = uri.split(['?', '#']).next().unwrap_or("");
        let path = path.split_once("://").map(|(_, r)| r).unwrap_or(path);
        let last = path.split_once('/').map(|(_, p)| p).unwrap_or("").rsplit('/').next().unwrap_or("");
        let last = percent_decode(last);
        (!last.trim().is_empty()).then_some(last)
    };
    let name = from_header.or_else(from_uri).unwrap_or_else(|| "Download".to_string());
    let name = clean(&name);
    let name = if name.is_empty() { "Download".to_string() } else { name };
    if crate::names::split_ext(&name).1.is_empty() { with_extension(&name, mime) } else { name }
}

/// filename*=UTF-8''… (RFC 6266) before filename="…"
fn disposition_name(header: &str) -> Option<String> {
    let parts: Vec<&str> = header.split(';').map(str::trim).collect();
    let star = parts.iter().find_map(|p| {
        let (k, v) = p.split_once('=')?;
        if !k.trim().eq_ignore_ascii_case("filename*") {
            return None;
        }
        let v = v.trim().trim_matches('"');
        let v = v.split_once("''").map(|(_, v)| v).unwrap_or(v);
        Some(percent_decode(v))
    });
    star.or_else(|| {
        parts.iter().find_map(|p| {
            let (k, v) = p.split_once('=')?;
            k.trim().eq_ignore_ascii_case("filename").then(|| v.trim().trim_matches('"').to_string())
        })
    })
    .filter(|n| !n.trim().is_empty())
}

/// No folders, no characters a file name can't have, not too long
fn clean(name: &str) -> String {
    let name: String = name.rsplit(['/', '\\']).next().unwrap_or("").chars().filter(|c| !c.is_control()).collect();
    let name = name.trim().trim_start_matches('.').to_string();
    if name.len() <= 200 {
        return name;
    }
    let (stem, ext) = crate::names::split_ext(&name);
    let keep: String = stem.chars().take(180).collect();
    format!("{keep}{ext}")
}

/// `name` with the extension a type has ("image/jpeg": ".jpg"); unchanged
/// for a type it does not know
fn with_extension(name: &str, mime: &str) -> String {
    let mime = mime.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let ext = match mime.as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" | "image/pjpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/avif" => "avif",
        "image/svg+xml" => "svg",
        "image/bmp" => "bmp",
        "image/tiff" => "tiff",
        "image/x-icon" | "image/vnd.microsoft.icon" => "ico",
        "image/heic" => "heic",
        "image/jxl" => "jxl",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "audio/mpeg" => "mp3",
        "audio/ogg" => "ogg",
        "application/pdf" => "pdf",
        "application/zip" => "zip",
        "application/json" => "json",
        "text/html" => "html",
        "text/plain" => "txt",
        _ => return name.to_string(),
    };
    format!("{name}.{ext}")
}

/// data:[type][;base64],…
fn decode_data(uri: &str) -> Option<(String, Vec<u8>)> {
    let rest = uri.get(5..)?;
    let (head, data) = rest.split_once(',')?;
    let base64 = head.ends_with(";base64");
    let mime = head.split(';').next().unwrap_or("").to_string();
    let bytes = if base64 {
        let clean: String = data.chars().filter(|c| !c.is_whitespace()).collect();
        base64::engine::general_purpose::STANDARD.decode(percent_decode(&clean)).ok()?
    } else {
        percent_decode(data).into_bytes()
    };
    Some((mime, bytes))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(file_name("https://i.redd.it/abc123.jpeg?width=640&s=xyz", None, "image/jpeg"), "abc123.jpeg");
        assert_eq!(file_name("https://example.com/images/My%20Cat.png", None, ""), "My Cat.png");
        assert_eq!(file_name("https://pbs.twimg.com/media/GabcXYZ?format=jpg&name=large", None, "image/jpeg"), "GabcXYZ.jpg");
        assert_eq!(file_name("https://example.com/", None, "text/html"), "Download.html");
        assert_eq!(file_name("https://example.com/get?id=4", Some("attachment; filename=\"report.pdf\""), "application/pdf"), "report.pdf");
        assert_eq!(file_name("https://example.com/x", Some("inline; filename=a.txt; filename*=UTF-8''%E2%82%AC%20rates.csv"), ""), "€ rates.csv");
        assert_eq!(file_name("https://example.com/..%2F..%2Fetc%2Fpasswd", None, ""), "passwd");
        assert!(is_web("HTTPS://x.org/a") && is_web("data:image/png;base64,AA==") && !is_web("file:///home/a"));
    }

    #[test]
    fn data() {
        let (mime, bytes) = decode_data("data:image/png;base64,iVBORw0KGgo=").unwrap();
        assert_eq!(mime, "image/png");
        assert_eq!(&bytes[1..4], b"PNG");
        assert_eq!(with_extension("Dropped Image", &mime), "Dropped Image.png");
        let (_, b) = decode_data("data:text/plain,hello%20there").unwrap();
        assert_eq!(b, b"hello there");
    }

    #[test]
    fn saves_data() {
        let dir = std::env::temp_dir().join(format!("tuck-webdrop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut obs = crate::ops::Fixed(crate::ops::Resolution::Skip);
        let p = fetch("data:image/png;base64,iVBORw0KGgo=", &dir, &mut obs, &Cancel::new()).unwrap();
        assert_eq!(p.file_name().unwrap(), "Dropped Image.png");
        let p2 = fetch("data:image/png;base64,iVBORw0KGgo=", &dir, &mut obs, &Cancel::new()).unwrap();
        assert_ne!(p, p2);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
