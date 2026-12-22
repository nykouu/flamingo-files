// SPDX-License-Identifier: GPL-3.0-or-later
//! A connected phone's or camera's name, cleaned. GVfs names an MTP device
//! by its USB serial, "Nothing_TUNA-QRD_SN:1A402455_0001815CL000216" (the
//! maker, the model the phone reports, its serial), and its volume by the
//! model and the serial, "TUNA QRD SN:1A402455": these keep the maker and
//! the model and drop the serials and the words that only describe the
//! connection ("QRD", "MTP"…). A model is then shown by the name it is
//! sold under where Google Play's list of devices knows it, by its model
//! ("SM-S918B": "Samsung Galaxy S23 Ultra") or its code name ("shiba":
//! "Google Pixel 8"): data/supported-devices.tsv.gz, refreshed by
//! dev/supported-devices.py. A code name the list does not have is looked
//! up in CODE_NAMES ("TUNA": "Nothing Phone (3)").

use std::collections::HashMap;
use std::sync::OnceLock;

/// Code names phones report over USB in place of their model's name, by
/// maker (lower case) and code name (upper case): each one seen on a real
/// phone (Nothing's Phone (3) says "TUNA-QRD", 2026-12-22).
const CODE_NAMES: &[(&str, &str, &str)] = &[("nothing", "TUNA", "Phone (3)")];

/// Words that say how it is connected or built, never which phone it is
const NOISE: &[&str] = &["QRD", "MTP", "PTP", "ADB", "USB", "DEVICE", "COMPOSITE"];

/// The name of a device whose address is `uri` (mtp://, gphoto2://,
/// afc://), from the host GVfs gives it; None for anything else, or a host
/// that names nothing (gphoto2's "[usb:006,009]").
pub fn from_uri(uri: &str) -> Option<String> {
    let (scheme, rest) = uri.split_once("://")?;
    if !matches!(scheme, "mtp" | "gphoto2" | "afc") {
        return None;
    }
    let host = rest.split('/').next().unwrap_or("");
    let host = percent_decode(host);
    from_serial(&host)
}

/// From a USB serial as udev writes it: maker_model_serial
pub fn from_serial(serial: &str) -> Option<String> {
    if serial.is_empty() || serial.starts_with('[') {
        return None;
    }
    let parts: Vec<&str> = serial.split('_').filter(|p| !p.is_empty()).collect();
    let (maker, model) = match parts.len() {
        0 => return None,
        1 => ("", parts[0].to_string()),
        2 => (parts[0], parts[1].to_string()),
        // (the last part is the serial number)
        n => (parts[0], parts[1..n - 1].join(" ")),
    };
    let name = clean(maker, &model);
    (!name.is_empty()).then_some(name)
}

/// A volume's name ("TUNA QRD SN:1A402455") cleaned, with its maker in
/// front when the address says it ("Nothing TUNA")
pub fn volume(name: &str, uri: Option<&str>) -> String {
    let maker = uri
        .and_then(|u| u.split_once("://"))
        .filter(|(s, _)| matches!(*s, "mtp" | "gphoto2" | "afc"))
        .map(|(_, rest)| percent_decode(rest.split('/').next().unwrap_or("")))
        .and_then(|h| h.split('_').next().filter(|m| !m.starts_with('[')).map(String::from))
        .unwrap_or_default();
    let cleaned = clean(&maker, name);
    if cleaned.is_empty() { name.to_string() } else { cleaned }
}

/// The maker and the model, without serials or connection words, the model
/// by its own name where its code name is known
pub fn clean(maker: &str, model: &str) -> String {
    let maker = maker.replace('_', " ").trim().to_string();
    // (the model as written, its hyphens kept: "SM-S918B", "Pixel 8")
    let raw: Vec<&str> = model
        .split(|c: char| c == '_' || c.is_whitespace())
        .filter(|w| !w.is_empty() && !is_serial(w) && !NOISE.contains(&w.to_uppercase().as_str()))
        .filter(|w| !w.eq_ignore_ascii_case(&maker))
        .collect();
    // (some list a model with its maker: "ONEPLUS A6003")
    let raw = raw.join(" ");
    if let Some(name) = sold_as(&maker, &raw).or_else(|| sold_as(&maker, &format!("{maker} {raw}"))) {
        return name;
    }
    let words: Vec<String> = model
        .split(|c: char| c == '_' || c == '-' || c.is_whitespace())
        .filter(|w| !w.is_empty())
        .filter(|w| !is_serial(w) && !NOISE.contains(&w.to_uppercase().as_str()))
        // (the maker said again: "Nothing Nothing Phone")
        .filter(|w| !w.eq_ignore_ascii_case(&maker))
        .map(String::from)
        .collect();
    let mut model = words.join(" ");
    let lower = maker.to_lowercase();
    if let Some((_, _, own)) = CODE_NAMES.iter().find(|(m, code, _)| *m == lower && code.eq_ignore_ascii_case(&model)) {
        model = own.to_string();
    }
    match (maker.is_empty(), model.is_empty()) {
        (true, _) => model,
        (false, true) => maker,
        (false, false) => format!("{maker} {model}"),
    }
}

/// The name a model or code name is sold under, with its maker, from
/// Google Play's list; only a row of the same maker when the maker is known
fn sold_as(maker: &str, model: &str) -> Option<String> {
    if model.is_empty() {
        return None;
    }
    let rows = devices().get(&model.to_lowercase())?;
    let maker = maker.to_lowercase();
    let (brand, name) = rows.iter().find(|(b, _)| {
        let b = b.to_lowercase();
        maker.is_empty() || b == maker || b.contains(&maker) || (!b.is_empty() && maker.contains(&b))
    })?;
    if brand.is_empty() || name.to_lowercase().starts_with(&brand.to_lowercase()) {
        Some(name.clone())
    } else {
        Some(format!("{brand} {name}"))
    }
}

/// Google Play's devices, by model and by code name (lower case): their
/// makers and the names they are sold under. Read once.
fn devices() -> &'static HashMap<String, Vec<(String, String)>> {
    static DEVICES: OnceLock<HashMap<String, Vec<(String, String)>>> = OnceLock::new();
    DEVICES.get_or_init(|| {
        use std::io::Read;
        let mut text = String::new();
        let data: &[u8] = include_bytes!("../data/supported-devices.tsv.gz");
        if flate2::read::GzDecoder::new(data).read_to_string(&mut text).is_err() {
            return HashMap::new();
        }
        let mut map: HashMap<String, Vec<(String, String)>> = HashMap::new();
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let mut f = line.split('\t');
            let (Some(brand), Some(name), Some(device), Some(model)) = (f.next(), f.next(), f.next(), f.next()) else { continue };
            for key in [model, device] {
                if key.is_empty() {
                    continue;
                }
                let e = map.entry(key.to_lowercase()).or_default();
                let row = (brand.to_string(), name.to_string());
                if !e.contains(&row) {
                    e.push(row);
                }
            }
        }
        map
    })
}

/// "SN:1A402455", "S/N…", or a word that looks like a serial number: long,
/// with digits, and no vowel-like run a model's name has ("0001815CL000216")
fn is_serial(w: &str) -> bool {
    let u = w.to_uppercase();
    if u.starts_with("SN:") || u.starts_with("S/N") || u.starts_with("SERIAL") {
        return true;
    }
    let digits = w.chars().filter(|c| c.is_ascii_digit()).count();
    w.len() >= 8 && w.chars().all(|c| c.is_ascii_alphanumeric()) && digits * 2 >= w.len()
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
    fn nothing_phone() {
        assert_eq!(from_uri("mtp://Nothing_TUNA-QRD_SN%3A1A402455_0001815CL000216/").as_deref(), Some("Nothing Phone (3)"));
        assert_eq!(from_uri("mtp://Nothing_TUNA-QRD_SN%3A1A402455_0001815CL000216/Internal shared storage").as_deref(), Some("Nothing Phone (3)"));
        assert_eq!(volume("TUNA QRD SN:1A402455", Some("mtp://Nothing_TUNA-QRD_SN%3A1A402455_0001815CL000216/")), "Nothing Phone (3)");
    }

    #[test]
    fn others() {
        assert_eq!(from_serial("Google_Pixel_8_3A281FDH2001QG").as_deref(), Some("Google Pixel 8"));
        assert_eq!(from_serial("SAMSUNG_SAMSUNG_Android_R58N12ABCDE").as_deref(), Some("SAMSUNG Android"));
        assert_eq!(from_serial("Nothing_A024_0001815CL000216").as_deref(), Some("Nothing Phone (3)"));
        assert_eq!(from_serial("Nothing_Metroid_0001815CL000216").as_deref(), Some("Nothing Phone (3)"));
        assert_eq!(from_serial("Google_shiba_3A281FDH2001QG").as_deref(), Some("Google Pixel 8"));
        assert_eq!(from_serial("SAMSUNG_SM-S918B_R58N12ABCDE").as_deref(), Some("Samsung Galaxy S23 Ultra"));
        assert_eq!(from_serial("OnePlus_ONEPLUS_A6003_8e1f2a3b").as_deref(), Some("OnePlus 6"));
        // (not in the list: the maker and the model as reported)
        assert_eq!(from_serial("Acme_Widget_X1_0123456789AB").as_deref(), Some("Acme Widget X1"));
        assert_eq!(from_uri("gphoto2://[usb:006,009]/"), None);
        assert_eq!(from_uri("smb://nas/media"), None);
        assert_eq!(volume("Canon EOS 80D", Some("gphoto2://[usb:006,009]/")), "Canon EOS 80D");
        assert_eq!(volume("Pixel 8", None), "Google Pixel 8");
    }
}
