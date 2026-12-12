// SPDX-License-Identifier: GPL-3.0-or-later
//! Finding file servers on the local network, for the Network page, the
//! two ways Dolphin does besides GVfs's own:
//! - DNS-SD over multicast DNS: `_smb._tcp` (Samba with Avahi, macOS,
//!   most NAS systems);
//! - WS-Discovery: Windows, and Samba servers running `wsdd`/`wsdd2`,
//!   which GVfs (before its own wsdd backend) doesn't see. A server found
//!   this way is named by its metadata ("Computer"), else by reverse DNS.
//!
//! DNS-SD asks the desktop's Avahi first (`avahi-browse`), as Dolphin
//! does: Avahi already hears the network on port 5353, which firewalls
//! (ufw, firewalld) let through. Without it, a query is sent from a
//! throwaway port, whose answers a firewall may drop. WS-Discovery works
//! that way too, so a firewall can hide what only it would find.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

/// A file server found on the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    /// What to call it ("NAS"), for showing.
    pub name: String,
    /// Its address, for `smb://`.
    pub address: IpAddr,
}

impl Server {
    pub fn uri(&self) -> String {
        match self.address {
            IpAddr::V4(a) => format!("smb://{a}/"),
            IpAddr::V6(a) => format!("smb://[{a}]/"),
        }
    }
}

/// Look for servers for about `wait`; both ways at once.
pub fn discover(wait: Duration) -> Vec<Server> {
    let mdns = std::thread::spawn(move || avahi_smb(wait).unwrap_or_else(|| mdns_smb(wait).unwrap_or_default()));
    let wsd = std::thread::spawn(move || ws_discovery(wait).unwrap_or_default());
    let mut found: BTreeMap<IpAddr, String> = BTreeMap::new();
    // (DNS-SD's names first: they are the ones the server chose)
    for (ip, name) in mdns.join().unwrap_or_default().into_iter().chain(wsd.join().unwrap_or_default()) {
        found.entry(ip).or_insert(name);
    }
    let mut out: Vec<Server> = found.into_iter().map(|(address, name)| Server { name, address }).collect();
    out.sort_by_key(|s| s.name.to_lowercase());
    out
}

// ------------------------------------------------------------- DNS-SD

const SMB_SERVICE: &str = "_smb._tcp.local";

/// `_smb._tcp` as Avahi knows it: (address, name). None without
/// `avahi-browse` (or its daemon).
fn avahi_smb(wait: Duration) -> Option<Vec<(IpAddr, String)>> {
    use std::io::Read;
    let mut child = std::process::Command::new("avahi-browse")
        .args(["--resolve", "--parsable", "--terminate", "--no-db-lookup", "_smb._tcp"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    // (--terminate ends once Avahi has said what it knows; a slow
    // resolve is cut at `wait`)
    let deadline = Instant::now() + wait;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
        }
    }
    let mut text = String::new();
    child.stdout.take()?.read_to_string(&mut text).ok()?;
    let status_ok = !text.is_empty() || child.wait().is_ok_and(|s| s.success());
    status_ok.then(|| parse_avahi(&text))
}

/// `avahi-browse -p -r` lines: "=;iface;IPv4;name;type;domain;host;address;port;txt".
fn parse_avahi(text: &str) -> Vec<(IpAddr, String)> {
    let mut out: Vec<(IpAddr, String)> = Vec::new();
    for line in text.lines().filter(|l| l.starts_with("=;")) {
        let f: Vec<&str> = line.split(';').collect();
        let (Some(name), Some(Ok(ip))) = (f.get(3), f.get(7).map(|a| a.parse::<IpAddr>())) else { continue };
        // (one entry a server: IPv4 rather than IPv6, which needs a scope)
        let name = unescape_avahi(name);
        match out.iter().position(|(_, n)| *n == name) {
            Some(i) if out[i].0.is_ipv6() && ip.is_ipv4() => out[i].0 = ip,
            Some(_) => {}
            None => out.push((ip, name)),
        }
    }
    out
}

/// avahi-browse writes "\032" for a space (three decimal digits).
fn unescape_avahi(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(u8::is_ascii_digit) {
            let n: u32 = s[i + 1..i + 4].parse().unwrap_or(32);
            out.push(n.min(255) as u8);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `_smb._tcp` on multicast DNS: (address, instance name).
fn mdns_smb(wait: Duration) -> std::io::Result<Vec<(IpAddr, String)>> {
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    sock.set_multicast_ttl_v4(255)?;
    sock.send_to(&mdns_query(SMB_SERVICE), (Ipv4Addr::new(224, 0, 0, 251), 5353))?;
    let mut out = Vec::new();
    let deadline = Instant::now() + wait;
    let mut buf = [0u8; 9000];
    while let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) {
        sock.set_read_timeout(Some(left))?;
        let Ok((n, from)) = sock.recv_from(&mut buf) else { break };
        let Some(records) = parse_dns(&buf[..n]) else { continue };
        for (ip, name) in smb_instances(&records, from) {
            if !out.iter().any(|(i, _)| *i == ip) {
                out.push((ip, name));
            }
        }
    }
    Ok(out)
}

/// A one-question query for `name`'s PTR records (sent from another port
/// than 5353, so answers come straight back: RFC 6762's one-shot query).
fn mdns_query(name: &str) -> Vec<u8> {
    let mut q = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in name.split('.') {
        q.push(label.len() as u8);
        q.extend_from_slice(label.as_bytes());
    }
    q.extend_from_slice(&[0, 0, 12, 0, 1]);
    q
}

#[derive(Debug, Clone, PartialEq)]
enum Rr {
    Ptr(String, String),
    Srv(String, String),
    A(String, IpAddr),
}

/// The records of a DNS message (answers and additional ones) that matter
/// here.
fn parse_dns(m: &[u8]) -> Option<Vec<Rr>> {
    if m.len() < 12 {
        return None;
    }
    let count = |i: usize| u16::from_be_bytes([m[i], m[i + 1]]) as usize;
    let (qd, total) = (count(4), count(6) + count(8) + count(10));
    let mut at = 12;
    for _ in 0..qd {
        at = read_name(m, at)?.1 + 4;
    }
    let mut out = Vec::new();
    for _ in 0..total {
        let (name, next) = read_name(m, at)?;
        let head = m.get(next..next + 10)?;
        let ty = u16::from_be_bytes([head[0], head[1]]);
        let len = u16::from_be_bytes([head[8], head[9]]) as usize;
        let data = next + 10;
        m.get(data..data + len)?;
        match ty {
            12 => out.push(Rr::Ptr(name, read_name(m, data)?.0)),
            33 if len > 6 => out.push(Rr::Srv(name, read_name(m, data + 6)?.0)),
            1 if len == 4 => out.push(Rr::A(name, IpAddr::from([m[data], m[data + 1], m[data + 2], m[data + 3]]))),
            28 if len == 16 => {
                let b: [u8; 16] = m[data..data + 16].try_into().ok()?;
                out.push(Rr::A(name, IpAddr::from(b)));
            }
            _ => {}
        }
        at = data + len;
    }
    Some(out)
}

/// A name at `at` (following compression pointers): the name and where
/// the record goes on.
fn read_name(m: &[u8], mut at: usize) -> Option<(String, usize)> {
    let mut labels: Vec<String> = Vec::new();
    let mut end = None;
    for _ in 0..64 {
        let len = *m.get(at)? as usize;
        if len == 0 {
            return Some((labels.join("."), end.unwrap_or(at + 1)));
        }
        if len & 0xC0 == 0xC0 {
            let ptr = ((len & 0x3F) << 8) | *m.get(at + 1)? as usize;
            end.get_or_insert(at + 2);
            at = ptr;
            continue;
        }
        labels.push(String::from_utf8_lossy(m.get(at + 1..at + 1 + len)?).into_owned());
        at += 1 + len;
    }
    None
}

/// The SMB servers an answer names: each instance's name and address (its
/// SRV host's A record, else the address that answered).
fn smb_instances(records: &[Rr], from: SocketAddr) -> Vec<(IpAddr, String)> {
    let eq = |a: &str, b: &str| a.trim_end_matches('.').eq_ignore_ascii_case(b.trim_end_matches('.'));
    records
        .iter()
        .filter_map(|r| match r {
            Rr::Ptr(svc, instance) if eq(svc, SMB_SERVICE) => Some(instance.clone()),
            _ => None,
        })
        .map(|instance| {
            let host = records.iter().find_map(|r| match r {
                Rr::Srv(n, target) if eq(n, &instance) => Some(target.clone()),
                _ => None,
            });
            let ip = host
                .and_then(|h| {
                    // (an IPv4 address first: smb:// with one always works)
                    let addrs: Vec<IpAddr> = records.iter().filter_map(|r| match r {
                        Rr::A(n, ip) if eq(n, &h) => Some(*ip),
                        _ => None,
                    }).collect();
                    addrs.iter().find(|a| a.is_ipv4()).or(addrs.first()).copied()
                })
                .unwrap_or(from.ip());
            let name = instance.strip_suffix(&format!(".{SMB_SERVICE}")).unwrap_or(&instance).to_string();
            (ip, name)
        })
        .collect()
}

// -------------------------------------------------------- WS-Discovery

const WSD_PROBE: &str = r#"<?xml version="1.0" encoding="utf-8"?><soap:Envelope xmlns:soap="http://www.w3.org/2003/05/soap-envelope" xmlns:wsa="http://schemas.xmlsoap.org/ws/2004/08/addressing" xmlns:wsd="http://schemas.xmlsoap.org/ws/2005/04/discovery" xmlns:wsdp="http://schemas.xmlsoap.org/ws/2006/02/devprof"><soap:Header><wsa:To>urn:schemas-xmlsoap-org:ws:2005:04:discovery</wsa:To><wsa:Action>http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</wsa:Action><wsa:MessageID>urn:uuid:ID</wsa:MessageID></soap:Header><soap:Body><wsd:Probe><wsd:Types>wsdp:Device</wsd:Types></wsd:Probe></soap:Body></soap:Envelope>"#;

const WSD_RESOLVE: &str = r#"<?xml version="1.0" encoding="utf-8"?><soap:Envelope xmlns:soap="http://www.w3.org/2003/05/soap-envelope" xmlns:wsa="http://schemas.xmlsoap.org/ws/2004/08/addressing" xmlns:wsd="http://schemas.xmlsoap.org/ws/2005/04/discovery"><soap:Header><wsa:To>urn:schemas-xmlsoap-org:ws:2005:04:discovery</wsa:To><wsa:Action>http://schemas.xmlsoap.org/ws/2005/04/discovery/Resolve</wsa:Action><wsa:MessageID>urn:uuid:ID</wsa:MessageID></soap:Header><soap:Body><wsd:Resolve><wsa:EndpointReference><wsa:Address>ENDPOINT</wsa:Address></wsa:EndpointReference></wsd:Resolve></soap:Body></soap:Envelope>"#;

const WSD_GET: &str = r#"<?xml version="1.0" encoding="utf-8"?><soap:Envelope xmlns:soap="http://www.w3.org/2003/05/soap-envelope" xmlns:wsa="http://schemas.xmlsoap.org/ws/2004/08/addressing"><soap:Header><wsa:To>ENDPOINT</wsa:To><wsa:Action>http://schemas.xmlsoap.org/ws/2004/09/transfer/Get</wsa:Action><wsa:MessageID>urn:uuid:ID</wsa:MessageID><wsa:ReplyTo><wsa:Address>http://schemas.xmlsoap.org/ws/2004/08/addressing/role/anonymous</wsa:Address></wsa:ReplyTo></soap:Header><soap:Body/></soap:Envelope>"#;

/// A random-enough message id (WS-Discovery only needs it unique).
fn message_id() -> String {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0) ^ (u128::from(std::process::id()) << 64);
    let h = format!("{n:032x}");
    format!("{}-{}-4{}-a{}-{}", &h[0..8], &h[8..12], &h[13..16], &h[17..20], &h[20..32])
}

/// The text of the first `<…:tag>` element in `xml`.
fn element<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let mut rest = xml;
    loop {
        let i = rest.find(&format!(":{tag}>")).or_else(|| rest.find(&format!("<{tag}>")))?;
        let open_start = rest[..i].rfind('<')?;
        // (an opening tag, not the closing one)
        if rest[open_start..].starts_with("</") {
            rest = &rest[i + 1..];
            continue;
        }
        let body = &rest[i + tag.len() + 2..];
        let end = body.find("</")?;
        return Some(body[..end].trim());
    }
}

/// WS-Discovery's devices: (address, name).
fn ws_discovery(wait: Duration) -> std::io::Result<Vec<(IpAddr, String)>> {
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    sock.set_multicast_ttl_v4(4)?;
    let group = (Ipv4Addr::new(239, 255, 255, 250), 3702);
    let probe = WSD_PROBE.replace("ID", &message_id());
    sock.send_to(probe.as_bytes(), group)?;
    // endpoint → (address, XAddrs)
    let mut found: BTreeMap<String, (IpAddr, Option<String>)> = BTreeMap::new();
    let deadline = Instant::now() + wait;
    let mut buf = [0u8; 16384];
    let mut resent = false;
    while let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) {
        sock.set_read_timeout(Some(left.min(Duration::from_millis(400))))?;
        let (n, from) = match sock.recv_from(&mut buf) {
            Ok(r) => r,
            Err(_) => {
                // (UDP drops: ask once more halfway through)
                if !resent && Instant::now() + wait / 2 > deadline {
                    resent = true;
                    let _ = sock.send_to(WSD_PROBE.replace("ID", &message_id()).as_bytes(), group);
                }
                continue;
            }
        };
        let text = String::from_utf8_lossy(&buf[..n]);
        let Some(endpoint) = element(&text, "Address").map(str::to_string) else { continue };
        let xaddrs = element(&text, "XAddrs").map(|x| x.split_whitespace().next().unwrap_or(x).to_string());
        let entry = found.entry(endpoint.clone()).or_insert((from.ip(), None));
        if xaddrs.is_some() {
            entry.1 = xaddrs;
        } else if text.contains("ProbeMatch") {
            // (no address to ask for its name yet: ask the device itself)
            let resolve = WSD_RESOLVE.replace("ID", &message_id()).replace("ENDPOINT", &endpoint);
            let _ = sock.send_to(resolve.as_bytes(), (from.ip(), 3702));
        }
    }
    // Names: the device's own ("Computer"), else reverse DNS, else the address
    let named: Vec<_> = found
        .into_iter()
        .map(|(endpoint, (ip, xaddrs))| {
            std::thread::spawn(move || {
                let name = xaddrs.and_then(|x| computer_name(&x, &endpoint)).or_else(|| reverse_name(ip)).unwrap_or_else(|| ip.to_string());
                (ip, name)
            })
        })
        .collect();
    Ok(named.into_iter().filter_map(|h| h.join().ok()).collect())
}

/// The device's metadata (WS-Transfer Get): "NAS/Workgroup:WORKGROUP" →
/// "NAS", else its friendly name.
fn computer_name(xaddr: &str, endpoint: &str) -> Option<String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(2))).build().into();
    let body = WSD_GET.replace("ID", &message_id()).replace("ENDPOINT", endpoint);
    let mut resp = agent.post(xaddr).header("Content-Type", "application/soap+xml").send(body.as_str()).ok()?;
    let text = resp.body_mut().read_to_string().ok()?;
    name_from_metadata(&text)
}

fn name_from_metadata(text: &str) -> Option<String> {
    element(text, "Computer")
        .map(|c| c.split('/').next().unwrap_or(c).to_string())
        .or_else(|| element(text, "FriendlyName").map(str::to_string))
        .filter(|n| !n.is_empty())
}

/// The address's host name from DNS ("nas.lan" → "nas").
fn reverse_name(ip: IpAddr) -> Option<String> {
    let addr = SocketAddr::new(ip, 0);
    let (sa, len): (libc::sockaddr_storage, libc::socklen_t) = unsafe {
        let mut ss: libc::sockaddr_storage = std::mem::zeroed();
        let len = match addr {
            SocketAddr::V4(a) => {
                let sin = &mut *(&mut ss as *mut _ as *mut libc::sockaddr_in);
                sin.sin_family = libc::AF_INET as libc::sa_family_t;
                sin.sin_addr.s_addr = u32::from_ne_bytes(a.ip().octets());
                std::mem::size_of::<libc::sockaddr_in>()
            }
            SocketAddr::V6(a) => {
                let sin6 = &mut *(&mut ss as *mut _ as *mut libc::sockaddr_in6);
                sin6.sin6_family = libc::AF_INET6 as libc::sa_family_t;
                sin6.sin6_addr.s6_addr = a.ip().octets();
                std::mem::size_of::<libc::sockaddr_in6>()
            }
        };
        (ss, len as libc::socklen_t)
    };
    let mut host = [0 as libc::c_char; 256];
    // SAFETY: `sa` is a filled sockaddr of `len` bytes; `host` is writable.
    let rc = unsafe { libc::getnameinfo(&sa as *const _ as *const libc::sockaddr, len, host.as_mut_ptr(), host.len() as libc::socklen_t, std::ptr::null_mut(), 0, libc::NI_NAMEREQD) };
    if rc != 0 {
        return None;
    }
    // SAFETY: getnameinfo wrote a NUL-terminated string.
    let full = unsafe { std::ffi::CStr::from_ptr(host.as_ptr()) }.to_string_lossy().into_owned();
    let short = full.split('.').next().unwrap_or(&full).to_string();
    (!short.is_empty()).then_some(short)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A DNS answer as Avahi sends one: PTR, then SRV, TXT and A records,
    /// names compressed.
    fn avahi_answer() -> Vec<u8> {
        let mut m = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 2];
        // answer: _smb._tcp.local PTR NAS._smb._tcp.local
        let svc_at = m.len();
        for l in ["_smb", "_tcp", "local"] {
            m.push(l.len() as u8);
            m.extend_from_slice(l.as_bytes());
        }
        m.push(0);
        m.extend_from_slice(&[0, 12, 0, 1, 0, 0, 0, 120]);
        let rdata_at = m.len() + 2;
        m.extend_from_slice(&[0, 6, 3, b'N', b'A', b'S', 0xC0, svc_at as u8]);
        // additional: NAS._smb._tcp.local SRV 0 0 445 nas.local
        m.extend_from_slice(&[0xC0, rdata_at as u8, 0, 33, 0, 1, 0, 0, 0, 120, 0, 12, 0, 0, 0, 0, 1, 0xBD]);
        let host_at = m.len();
        m.extend_from_slice(&[3, b'n', b'a', b's', 0xC0, (svc_at + 10) as u8]);
        // additional: nas.local A 192.168.1.20
        m.extend_from_slice(&[0xC0, host_at as u8, 0, 1, 0, 1, 0, 0, 0, 120, 0, 4, 192, 168, 1, 20]);
        m
    }

    #[test]
    fn reads_an_avahi_answer() {
        let records = parse_dns(&avahi_answer()).unwrap();
        assert!(records.contains(&Rr::Ptr("_smb._tcp.local".into(), "NAS._smb._tcp.local".into())));
        assert!(records.contains(&Rr::Srv("NAS._smb._tcp.local".into(), "nas.local".into())));
        let from: SocketAddr = "192.168.1.99:5353".parse().unwrap();
        assert_eq!(smb_instances(&records, from), vec![("192.168.1.20".parse().unwrap(), "NAS".to_string())]);
        // a query names what it asks for
        let q = mdns_query(SMB_SERVICE);
        assert_eq!(read_name(&q, 12).unwrap().0, "_smb._tcp.local");
        assert!(parse_dns(&[1, 2, 3]).is_none());
    }

    #[test]
    fn reads_avahi_browse() {
        let text = "+;wlan0;IPv4;nas-server;Microsoft Windows Network;local\n\
=;wlan0;IPv6;nas-server;Microsoft Windows Network;local;nas-server.local;fe80::1;445;\n\
=;wlan0;IPv4;nas-server;Microsoft Windows Network;local;nas-server.local;192.168.1.20;445;\n\
=;eth0;IPv4;Office\\032NAS;Microsoft Windows Network;local;nas.local;192.168.1.30;445;\n";
        assert_eq!(
            parse_avahi(text),
            vec![("192.168.1.20".parse().unwrap(), "nas-server".to_string()), ("192.168.1.30".parse().unwrap(), "Office NAS".to_string())]
        );
    }

    #[test]
    fn reads_ws_discovery() {
        let probe_match = r#"<soap:Envelope><soap:Body><wsd:ProbeMatches><wsd:ProbeMatch><wsa:EndpointReference><wsa:Address>urn:uuid:1234</wsa:Address></wsa:EndpointReference><wsd:Types>wsdp:Device pub:Computer</wsd:Types><wsd:XAddrs>http://192.168.1.20:5357/1234 http://[fe80::1]:5357/1234</wsd:XAddrs></wsd:ProbeMatch></wsd:ProbeMatches></soap:Body></soap:Envelope>"#;
        assert_eq!(element(probe_match, "Address"), Some("urn:uuid:1234"));
        assert_eq!(element(probe_match, "XAddrs").map(|x| x.split_whitespace().next().unwrap()), Some("http://192.168.1.20:5357/1234"));
        let meta = "<wsx:Metadata><pub:Computer>NAS/Workgroup:WORKGROUP</pub:Computer></wsx:Metadata>";
        assert_eq!(name_from_metadata(meta).as_deref(), Some("NAS"));
        assert_eq!(name_from_metadata("<wsdp:FriendlyName>Office PC</wsdp:FriendlyName>").as_deref(), Some("Office PC"));
        assert_eq!(Server { name: "NAS".into(), address: "192.168.1.20".parse().unwrap() }.uri(), "smb://192.168.1.20/");
        assert_eq!(message_id().len(), 36);
    }
}
