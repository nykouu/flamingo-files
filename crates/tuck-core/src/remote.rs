// SPDX-License-Identifier: GPL-3.0-or-later
//! Addresses of folders on other computers, as people write them:
//! `smb://nas/media/My Films`, `nfs://nas/export`. GVfs also shows such a
//! folder as a local one, `/run/user/1000/gvfs/smb-share:server=nas,share=media`,
//! for programs that only read local files; that path is never shown.

use std::path::{Component, Path};

/// `path` inside GVfs's folder ("gvfs" in the runtime folder, or ~/.gvfs
/// without one): the mount's name ("smb-share:server=nas,share=media"),
/// which is what tells it from a folder of one's own called gvfs, and what
/// is below it
fn gvfs_parts(path: &Path) -> Option<(String, Vec<String>)> {
    let mut parts = path.components().filter_map(|c| match c {
        Component::Normal(s) => Some(s.to_str()),
        _ => None,
    });
    parts.by_ref().find(|p| matches!(p, Some("gvfs" | ".gvfs")))?;
    let mount = parts.next()??.to_string();
    mount.split_once(':').filter(|(kind, rest)| !kind.is_empty() && rest.contains('='))?;
    Some((mount, parts.map(|p| p.map(str::to_string)).collect::<Option<_>>()?))
}

/// Is this GVfs's local stand-in for a folder somewhere else?
pub fn is_gvfs(path: &Path) -> bool {
    gvfs_parts(path).is_some()
}

/// The address of the folder GVfs shows at `path` (gvfs's
/// `g_mount_spec_to_string` is what names it). None for a path that is not
/// GVfs's, and for what has no address to type (a phone, a camera).
pub fn uri_of_gvfs(path: &Path) -> Option<String> {
    let (mount, below) = gvfs_parts(path)?;
    let (kind, list) = mount.split_once(':')?;
    let value = |key: &str| {
        list.split(',').find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| decode(v, "")))
    };
    let (scheme, host, first) = match kind {
        "smb-share" => ("smb", value("server")?, value("share")),
        "smb-server" => ("smb", value("server")?, None),
        "afp-volume" => ("afp", value("host")?, value("volume")),
        "dav" if value("ssl").as_deref() == Some("true") => ("davs", value("host")?, None),
        "dav" | "nfs" | "sftp" | "ftp" | "ftps" | "ftpis" => (kind, value("host")?, None),
        _ => return None,
    };
    let mut uri = format!("{scheme}://");
    if let Some(user) = value("user") {
        uri += &encode(&user, "");
        uri.push('@');
    }
    uri += &host;
    if let Some(port) = value("port") {
        uri += &format!(":{port}");
    }
    let prefix = value("prefix").unwrap_or_default();
    for part in prefix.split('/').filter(|p| !p.is_empty()).map(str::to_string).chain(first).chain(below) {
        uri.push('/');
        uri += &encode(&part, "");
    }
    if uri.matches('/').count() == 2 {
        uri.push('/');
    }
    Some(uri)
}

/// Scheme and server ("smb://nas") and the rest ("/media/a%20b")
fn split(uri: &str) -> Option<(&str, &str)> {
    let host = uri.find("://")? + 3;
    let end = uri[host..].find('/').map_or(uri.len(), |i| host + i);
    Some(uri.split_at(end))
}

/// Its server's host: "nas" of "smb://ann@nas:445/media"
pub fn host(uri: &str) -> Option<&str> {
    let (server, _) = split(uri)?;
    let at = server.split_once("://")?.1;
    let at = at.rsplit_once('@').map_or(at, |(_, h)| h);
    // (a port, but not the colons of an IPv6 address)
    let h = match at.rsplit_once(':') {
        Some((h, port)) if !h.is_empty() && !port.contains(']') && port.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => at,
    };
    (!h.is_empty()).then_some(h)
}

/// An address to read: "smb://nas/My%20Films" is "smb://nas/My Films".
/// What would change its meaning stays written as it is (%25, %23, %3F).
pub fn readable(uri: &str) -> String {
    match split(uri) {
        Some((server, path)) => {
            let path = if path.len() > 1 { path.trim_end_matches('/') } else { path };
            format!("{server}{}", decode(path, "%#?/"))
        }
        None => uri.to_string(),
    }
}

/// A file's name as `readable` writes it
pub fn readable_name(name: &str) -> String {
    name.replace('%', "%25").replace('#', "%23").replace('?', "%3F")
}

/// The address someone typed, or `readable` made, for GIO
pub fn typed(text: &str) -> String {
    match split(text) {
        Some((server, path)) => format!("{server}{}", encode(path, "/%")),
        None => text.to_string(),
    }
}

/// The steps to a folder on a server: its name and its address for each,
/// the server first, by its host alone ("nas"). None for an address without
/// a server ("trash:///").
pub fn breadcrumbs(uri: &str) -> Option<Vec<(String, String)>> {
    let (server, path) = split(uri)?;
    if server.ends_with("://") {
        return None;
    }
    let mut at = format!("{server}/");
    let mut steps = vec![(host(uri).unwrap_or(server).to_string(), at.clone())];
    for part in path.split('/').filter(|p| !p.is_empty()) {
        if !at.ends_with('/') {
            at.push('/');
        }
        at += part;
        steps.push((decode(part, ""), at.clone()));
    }
    Some(steps)
}

fn hex(b: &[u8]) -> Option<u8> {
    let d = |c: u8| (c as char).to_digit(16);
    Some((d(*b.first()?)? * 16 + d(*b.get(1)?)?) as u8)
}

/// Percent-decoded, but for the characters in `keep` and control
/// characters; unchanged when the result would not be text.
fn decode(s: &str, keep: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i] == b'%').then(|| hex(&b[i + 1..])).flatten() {
            Some(c) if !c.is_ascii_control() && !keep.as_bytes().contains(&c) => {
                out.push(c);
                i += 3;
            }
            _ => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// Percent-encoded, but for the characters in `keep`; with "%" among them,
/// one that already starts an escape is left.
fn encode(s: &str, keep: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(b.len());
    for (i, &c) in b.iter().enumerate() {
        let plain = c.is_ascii_alphanumeric()
            || b"-._~!$&'()*+,;=:@".contains(&c)
            || (c == b'%' && keep.contains('%') && hex(&b[i + 1..]).is_some())
            || (c != b'%' && keep.as_bytes().contains(&c));
        if plain {
            out.push(c as char);
        } else {
            out += &format!("%{c:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uri(p: &str) -> Option<String> {
        uri_of_gvfs(Path::new(p))
    }

    #[test]
    fn gvfs_paths_to_addresses() {
        assert_eq!(uri("/run/user/1000/gvfs/smb-share:server=192.168.1.5,share=media").unwrap(), "smb://192.168.1.5/media");
        assert_eq!(uri("/run/user/1000/gvfs/smb-share:server=nas,share=media,user=ann/a b/é").unwrap(), "smb://ann@nas/media/a%20b/%C3%A9");
        assert_eq!(uri("/run/user/1000/gvfs/smb-server:server=nas").unwrap(), "smb://nas/");
        assert_eq!(uri("/run/user/1000/gvfs/nfs:host=nas,prefix=%2Fexport%2Fhome/x").unwrap(), "nfs://nas/export/home/x");
        assert_eq!(uri("/run/user/1000/gvfs/sftp:host=pc,port=2222,user=ann/etc").unwrap(), "sftp://ann@pc:2222/etc");
        assert_eq!(uri("/run/user/1000/gvfs/dav:host=h.org,ssl=true,prefix=%2Fdav/d").unwrap(), "davs://h.org/dav/d");
        assert_eq!(uri("/home/u/.gvfs/ftp:host=h/pub").unwrap(), "ftp://h/pub");
        assert_eq!(uri("/run/user/1000/gvfs/mtp:host=Phone/DCIM"), None);
        assert_eq!(uri("/run/user/1000/gvfs"), None);
        assert_eq!(uri("/mnt/nas/gvfs/x"), None);
        assert_eq!(uri("/tmp/run/gvfs/smb-share:server=nas,share=m").unwrap(), "smb://nas/m");
        assert!(is_gvfs(Path::new("/run/user/1000/gvfs/mtp:host=Phone")) && !is_gvfs(Path::new("/run/user/1000/doc/x")));
    }

    #[test]
    fn readable_and_back() {
        for (u, r) in [
            ("smb://nas/My%20Films/%C3%A9t%C3%A9", "smb://nas/My Films/été"),
            ("nfs://nas/100%25/a%23b%3F", "nfs://nas/100%25/a%23b%3F"),
            ("smb://nas/", "smb://nas/"),
            ("trash:///", "trash:///"),
            ("smb://nas/bad%FF", "smb://nas/bad%FF"),
        ] {
            assert_eq!(readable(u), r);
            assert_eq!(typed(r), u);
        }
        assert_eq!(readable("smb://nas/media/"), "smb://nas/media");
        assert_eq!(typed("smb://nas/100% a"), "smb://nas/100%25%20a");
        assert_eq!(typed("smb://nas"), "smb://nas");
        assert_eq!(typed(&format!("smb://nas/{}", readable_name("50% a#1"))), "smb://nas/50%25%20a%231");
    }

    #[test]
    fn steps() {
        let b = breadcrumbs("smb://nas/media/a%20b/").unwrap();
        let s: Vec<(&str, &str)> = b.iter().map(|(l, u)| (l.as_str(), u.as_str())).collect();
        assert_eq!(s, [("nas", "smb://nas/"), ("media", "smb://nas/media"), ("a b", "smb://nas/media/a%20b")]);
        assert_eq!(breadcrumbs("trash:///x"), None);
        for (uri, h) in [("smb://ann@nas:445/media", "nas"), ("sftp://[2001:db8::1]/x", "[2001:db8::1]"), ("sftp://[::1]:22/", "[::1]"), ("nfs://10.0.0.2", "10.0.0.2")] {
            assert_eq!(host(uri), Some(h));
        }
        assert_eq!(host("trash:///x"), None);
    }
}
