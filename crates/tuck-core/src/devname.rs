// SPDX-License-Identifier: GPL-3.0-or-later
//! A connected phone's or camera's name, cleaned. GVfs names an MTP device
//! by its USB serial, "Nothing_TUNA-QRD_SN:1A402455_0001815CL000216" (the
//! maker, the model the phone reports, its serial), and its volume by the
//! model and the serial, "TUNA QRD SN:1A402455": these keep the maker and
//! the model and drop the serials and the words that only describe the
//! connection ("QRD", "MTP"…): "Nothing TUNA". A model some phones report
//! by a code name is shown by its own name where it is known ("Nothing
//! Phone (3)").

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
        assert_eq!(from_serial("OnePlus_ONEPLUS_A6003_8e1f2a3b").as_deref(), Some("OnePlus A6003"));
        assert_eq!(from_uri("gphoto2://[usb:006,009]/"), None);
        assert_eq!(from_uri("smb://nas/media"), None);
        assert_eq!(volume("Canon EOS 80D", Some("gphoto2://[usb:006,009]/")), "Canon EOS 80D");
        assert_eq!(volume("Pixel 8", None), "Pixel 8");
    }
}
