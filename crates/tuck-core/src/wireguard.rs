// SPDX-License-Identifier: GPL-3.0-or-later
//! WireGuard configurations (wg-quick's .conf): opened, they are added to
//! Flamingo Settings' VPNs. ".conf" is the name of any program's settings,
//! so what is in the file decides, and strictly: one [Interface] with a
//! private key that is one (32 bytes in base64), at least one [Peer] whose
//! public key is one, and no section or key WireGuard does not have
//! (systemd-networkd's, NetworkManager's and other programs' files have
//! sections of their own).

use std::path::Path;

/// The type Flamingo Settings opens (Flamingo's tools/desktop-entries.py
/// declares it: shared-mime-info has none for these files)
pub const MIME: &str = "application/x-wireguard-config";

/// Flamingo Settings' menu entry
pub const SETTINGS_ID: &str = "org.flamingo.Settings.desktop";

/// A configuration is a few KB; one with hundreds of peers, some tens
const LIMIT: u64 = 256 * 1024;

/// [Interface]'s keys: wg-quick(8)'s and wg(8)'s, and AmneziaWG's
const INTERFACE: &[&str] = &[
    "privatekey", "listenport", "fwmark", "address", "dns", "mtu", "table", "preup", "postup", "predown", "postdown", "saveconfig",
];
const PEER: &[&str] = &["publickey", "presharedkey", "allowedips", "endpoint", "persistentkeepalive", "advancedsecurity"];
const AMNEZIA: &[&str] = &["jc", "jmin", "jmax", "s1", "s2", "s3", "s4", "h1", "h2", "h3", "h4", "i1", "i2", "i3", "i4", "i5"];

/// A key as `wg genkey` writes one: 32 bytes in base64, so 43 characters
/// and "=", the last of them one of the sixteen that leave no bits over
fn is_key(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() == 44
        && b[43] == b'='
        && b[..43].iter().all(|c| c.is_ascii_alphanumeric() || *c == b'+' || *c == b'/')
        && b"AEIMQUYcgkosw048".contains(&b[42])
}

/// Is `text` a WireGuard configuration?
pub fn is_config(text: &str) -> bool {
    #[derive(PartialEq)]
    enum In {
        Nothing,
        Interface,
        Peer,
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let (mut at, mut interfaces, mut private, mut peers, mut public) = (In::Nothing, 0, false, 0, 0);
    for line in text.lines() {
        // (a comment runs to the line's end, as wg reads it)
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            at = if line.eq_ignore_ascii_case("[Interface]") {
                interfaces += 1;
                In::Interface
            } else if line.eq_ignore_ascii_case("[Peer]") {
                peers += 1;
                In::Peer
            } else {
                return false;
            };
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { return false };
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
        let key = key.as_str();
        match at {
            In::Nothing => return false,
            In::Interface if INTERFACE.contains(&key) || AMNEZIA.contains(&key) => {
                if key == "privatekey" {
                    if !is_key(value) {
                        return false;
                    }
                    private = true;
                }
            }
            In::Peer if PEER.contains(&key) => {
                if key == "publickey" {
                    if !is_key(value) {
                        return false;
                    }
                    public += 1;
                }
            }
            _ => return false,
        }
    }
    interfaces == 1 && private && peers > 0 && public == peers
}

/// Is `p` a WireGuard configuration (a *.conf, by what is in it)?
pub fn is_config_file(p: &Path) -> bool {
    use std::io::Read;
    if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("conf")) {
        return false;
    }
    // (a file only: opening a pipe would wait for who writes to it)
    let Ok(m) = std::fs::metadata(p) else { return false };
    if !m.is_file() || m.len() == 0 || m.len() > LIMIT {
        return false;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(p).and_then(|f| f.take(LIMIT).read_to_end(&mut bytes)).is_ok()
        && std::str::from_utf8(&bytes).is_ok_and(is_config)
}

#[cfg(test)]
mod tests {
    use super::*;

    // (made up: no one's keys)
    const PRIV: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
    const PUB: &str = "ICEiIyQlJicoKSorLC0uLzAxMjM0NTY3ODk6Ozw9Pj8=";

    fn full() -> String {
        format!(
            "# made by a provider\n[Interface]\n# Bouncing = 1\nPrivateKey = {PRIV}\nAddress = 10.2.0.2/32, fd00::2/128\nDNS = 10.2.0.1\nPostUp = iptables -A FORWARD -i %i -j ACCEPT\n\n[Peer]\n# US-TX#1\nPublicKey = {PUB}\nAllowedIPs = 0.0.0.0/0, ::/0\nEndpoint = 192.0.2.1:51820 # home\nPersistentKeepalive = 25\n"
        )
    }

    #[test]
    fn a_configuration_is_one() {
        assert!(is_config(&full()));
        assert!(is_config(&full().replace('\n', "\r\n")));
        assert!(is_config(&format!("\u{feff}{}", full())));
        assert!(is_config(&full().replace(" = ", "=").to_string()));
        assert!(is_config(&format!("[interface]\nprivatekey={PRIV}\njc=4\nh1=12\n[peer]\npublickey={PUB}\n[Peer]\nPublicKey={PRIV}\n")));
    }

    #[test]
    fn others_are_not() {
        let peer = format!("[Peer]\nPublicKey = {PUB}\n");
        for not in [
            String::new(),
            "[Interface]\n".into(),
            // no peer, no private key, two interfaces
            format!("[Interface]\nPrivateKey = {PRIV}\n"),
            format!("[Interface]\nAddress = 10.0.0.1/24\n{peer}"),
            format!("[Interface]\nPrivateKey = {PRIV}\n[Interface]\nMTU = 1420\n{peer}"),
            // keys that are not: a template's, too short, bits left over
            format!("[Interface]\nPrivateKey = <your private key>\n{peer}"),
            format!("[Interface]\nPrivateKey = {}\n{peer}", &PRIV[1..]),
            format!("[Interface]\nPrivateKey = {}9=\n{peer}", &PRIV[..42]),
            format!("[Interface]\nPrivateKey = {PRIV}\n[Peer]\nPublicKey = SERVER_KEY\n"),
            format!("[Interface]\nPrivateKey = {PRIV}\n[Peer]\nAllowedIPs = 0.0.0.0/0\n"),
            // a server's own settings with such a section in them
            format!("{}\n[Logging]\nlevel = debug\n", full()),
            format!("name = vpn\n{}", full()),
            format!("[Interface]\nPrivateKey = {PRIV}\nTheme = dark\n{peer}"),
            // systemd-networkd, NetworkManager, others
            format!("[NetDev]\nName=wg0\nKind=wireguard\n[WireGuard]\nPrivateKey={PRIV}\n[WireGuardPeer]\nPublicKey={PUB}\n"),
            format!("[connection]\nid=wg0\ntype=wireguard\n[wireguard]\nprivate-key={PRIV}\n"),
            "[Match]\nName=en*\n[Network]\nDHCP=yes\n".into(),
            "[Interface]\nTheme = dark\nScale = 2\n".into(),
            "client\ndev tun\nremote vpn.example.org 1194\n".into(),
            "server {\n  listen 80;\n}\n".into(),
            "user nginx;\nfont_family Mono\n".into(),
        ] {
            assert!(!is_config(&not), "{not}");
        }
    }

    #[test]
    fn a_file_by_its_name_and_what_is_in_it() {
        let d = std::env::temp_dir().join(format!("tuck-wg-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for (name, text, is) in [("wg0.conf", full(), true), ("Home.CONF", full(), true), ("wg0.conf.bak", full(), false), ("a.conf", "a=b\n".into(), false), ("big.conf", full() + &"#\n".repeat(200_000), false)] {
            let p = d.join(name);
            std::fs::write(&p, text).unwrap();
            assert_eq!(is_config_file(&p), is, "{name}");
        }
        std::fs::create_dir_all(d.join("dir.conf")).unwrap();
        assert!(!is_config_file(&d.join("dir.conf")));
        let _ = std::fs::remove_dir_all(&d);
    }
}
