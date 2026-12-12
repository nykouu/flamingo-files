// SPDX-License-Identifier: GPL-3.0-or-later
//! The text preview's colours (a GtkSourceView style scheme) in the style
//! Flamingo has applied: its background and text colours, its accent for
//! selections, and its palette's red, green, yellow… for the syntax. Read
//! from Flamingo's `theme.json` (`~/.config/flamingo/`); with GNOME's own
//! style, or without Flamingo, there is none and Adwaita's scheme is used.

use serde_json::Value;

/// The scheme's id, as the scheme manager knows it.
pub const ID: &str = "flamingo-text";

/// Flamingo's current style file.
pub fn theme_file() -> std::path::PathBuf {
    crate::paths::config_home().join("flamingo").join("theme.json")
}

/// The scheme for the style described by `theme_json`, or None for GNOME's
/// own (or an unreadable file).
pub fn from_theme(theme_json: &str) -> Option<String> {
    let t: Value = serde_json::from_str(theme_json).ok()?;
    let id = t.get("id")?.as_str()?;
    if matches!(id, "default" | "light" | "dark" | "none" | "") {
        return None;
    }
    let roles = t.get("roles")?;
    let role = |k: &str| roles.get(k).and_then(Value::as_str).and_then(rgb);
    let bg = role("view-bg-color").or_else(|| role("window-bg-color"))?;
    let fg = role("view-fg-color").or_else(|| role("window-fg-color"))?;
    let dark = t.get("dark").and_then(Value::as_bool).unwrap_or_else(|| luma(bg) < 0.5);
    let accent = role("accent").or_else(|| role("accent-bg-color")).unwrap_or(if dark { [0x78, 0xae, 0xed] } else { [0x35, 0x84, 0xe4] });
    // The palette by its names ("Red", "Peach"…), else the roles libadwaita
    // knows (red-1…), else the accent
    let names: Vec<String> = t.get("accent_names").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_lowercase)).collect()).unwrap_or_default();
    let colors: Vec<[u8; 3]> = t.get("accents").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().and_then(rgb)).collect()).unwrap_or_default();
    let named = |aliases: &[&str], role_key: &str| -> [u8; 3] {
        aliases
            .iter()
            .find_map(|a| names.iter().position(|n| n == a).and_then(|i| colors.get(i).copied()))
            .or_else(|| role(role_key))
            .unwrap_or(accent)
    };
    let red = named(&["red", "maroon"], "red-1");
    let green = named(&["green"], "green-1");
    let yellow = named(&["yellow"], "yellow-1");
    let blue = named(&["blue", "sapphire", "sky"], "blue-1");
    let purple = named(&["purple", "mauve", "violet", "magenta", "pink"], "purple-1");
    let orange = named(&["orange", "peach"], "orange-1");
    let aqua = named(&["aqua", "teal", "cyan"], "blue-2");

    let c = |v: [u8; 3]| format!("#{:02x}{:02x}{:02x}", v[0], v[1], v[2]);
    let dim = mix(fg, bg, 0.45);
    let styles: Vec<(&str, String)> = vec![
        ("text", format!(r#"foreground="{}" background="{}""#, c(fg), c(bg))),
        ("selection", format!(r#"foreground="{}" background="{}""#, c(fg), c(mix(accent, bg, 0.35)))),
        ("selection-unfocused", format!(r#"foreground="{}" background="{}""#, c(fg), c(mix(accent, bg, 0.22)))),
        ("cursor", format!(r#"foreground="{}""#, c(fg))),
        ("current-line", format!(r#"background="{}""#, c(mix(fg, bg, 0.06)))),
        ("line-numbers", format!(r#"foreground="{}" background="{}""#, c(dim), c(bg))),
        ("current-line-number", format!(r#"foreground="{}" background="{}""#, c(fg), c(mix(fg, bg, 0.06)))),
        ("bracket-match", format!(r#"background="{}" bold="true""#, c(mix(accent, bg, 0.3)))),
        ("search-match", format!(r#"background="{}""#, c(mix(yellow, bg, 0.35)))),
        ("draw-spaces", format!(r#"foreground="{}""#, c(mix(fg, bg, 0.25)))),
        ("right-margin", format!(r#"foreground="{}" background="{}""#, c(mix(fg, bg, 0.1)), c(mix(fg, bg, 0.03)))),
        ("def:comment", format!(r#"foreground="{}" italic="true""#, c(dim))),
        ("def:shebang", format!(r#"foreground="{}" bold="true""#, c(dim))),
        ("def:doc-comment-element", format!(r#"foreground="{}" bold="true""#, c(dim))),
        ("def:keyword", format!(r#"foreground="{}" bold="true""#, c(red))),
        ("def:statement", format!(r#"foreground="{}""#, c(red))),
        ("def:type", format!(r#"foreground="{}""#, c(yellow))),
        ("def:string", format!(r#"foreground="{}""#, c(green))),
        ("def:special-char", format!(r#"foreground="{}""#, c(aqua))),
        ("def:number", format!(r#"foreground="{}""#, c(purple))),
        ("def:constant", format!(r#"foreground="{}""#, c(purple))),
        ("def:boolean", format!(r#"foreground="{}""#, c(purple))),
        ("def:special-constant", format!(r#"foreground="{}""#, c(purple))),
        ("def:function", format!(r#"foreground="{}""#, c(blue))),
        ("def:builtin", format!(r#"foreground="{}""#, c(orange))),
        ("def:preprocessor", format!(r#"foreground="{}""#, c(aqua))),
        ("def:identifier", format!(r#"foreground="{}""#, c(fg))),
        ("def:net-address", format!(r#"foreground="{}" underline="single""#, c(blue))),
        ("def:error", format!(r#"foreground="{}" underline="error""#, c(red))),
        ("def:warning", format!(r#"foreground="{}""#, c(orange))),
        ("def:note", format!(r#"foreground="{}" bold="true""#, c(yellow))),
        ("def:heading", format!(r#"foreground="{}" bold="true""#, c(blue))),
        ("def:link-text", format!(r#"foreground="{}""#, c(blue))),
        ("def:emphasis", r#"italic="true""#.to_string()),
        ("def:strong-emphasis", r#"bold="true""#.to_string()),
        ("diff:added-line", format!(r#"foreground="{}""#, c(green))),
        ("diff:removed-line", format!(r#"foreground="{}""#, c(red))),
        ("diff:changed-line", format!(r#"foreground="{}""#, c(yellow))),
        ("diff:location", format!(r#"foreground="{}""#, c(purple))),
    ];
    let mut x = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- Flamingo Files: the text preview in Flamingo's style ({}) -->\n<style-scheme id=\"{ID}\" name=\"Flamingo\" version=\"1.0\" parent-scheme=\"{}\">\n",
        escape(t.get("name").and_then(Value::as_str).unwrap_or(id)),
        if dark { "Adwaita-dark" } else { "Adwaita" },
    );
    for (name, attrs) in styles {
        x.push_str(&format!("  <style name=\"{name}\" {attrs}/>\n"));
    }
    x.push_str("</style-scheme>\n");
    Some(x)
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace("--", "- -")
}

fn rgb(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().strip_prefix('#')?;
    let h = if h.len() == 3 { h.chars().flat_map(|c| [c, c]).collect::<String>() } else { h.get(..6)?.to_string() };
    let v = u32::from_str_radix(&h, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// `a` over `b`, `t` of the way (0: b, 1: a).
fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let m = |x: u8, y: u8| (f32::from(x) * t + f32::from(y) * (1.0 - t)).round() as u8;
    [m(a[0], b[0]), m(a[1], b[1]), m(a[2], b[2])]
}

fn luma(c: [u8; 3]) -> f32 {
    (0.2126 * f32::from(c[0]) + 0.7152 * f32::from(c[1]) + 0.0722 * f32::from(c[2])) / 255.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRUVBOX: &str = r##"{"id": "dark-gruvbox-soft", "name": "Gruvbox Soft", "dark": true,
      "roles": {"window-bg-color": "#32302f", "window-fg-color": "#d5c4a1", "view-bg-color": "#32302f", "red-1": "#fb4934", "accent": "#b8bb26"},
      "accents": ["#fb4934", "#b8bb26", "#fabd2f", "#83a598", "#d3869b", "#8ec07c", "#fe8019", "#a89984"],
      "accent_names": ["Red", "Green", "Yellow", "Blue", "Purple", "Aqua", "Orange", "Gray"]}"##;

    #[test]
    fn a_palette_theme() {
        let x = from_theme(GRUVBOX).unwrap();
        assert!(x.contains(r##"<style name="text" foreground="#d5c4a1" background="#32302f"/>"##), "{x}");
        assert!(x.contains(r##"<style name="def:keyword" foreground="#fb4934" bold="true"/>"##));
        assert!(x.contains(r##"<style name="def:string" foreground="#b8bb26"/>"##));
        assert!(x.contains(r##"<style name="def:function" foreground="#83a598"/>"##));
        assert!(x.contains(r#"parent-scheme="Adwaita-dark""#));
        assert!(x.contains("(Gruvbox Soft)"));
    }

    #[test]
    fn gnome_style_has_none() {
        assert!(from_theme(r#"{"id": "default"}"#).is_none());
        assert!(from_theme("not json").is_none());
        // a theme without names: libadwaita's roles, then the accent
        let x = from_theme(r##"{"id": "x", "dark": false, "roles": {"window-bg-color": "#ffffff", "window-fg-color": "#000000", "accent": "#3584e4", "green-1": "#33d17a"}}"##).unwrap();
        assert!(x.contains(r##"def:string" foreground="#33d17a""##));
        assert!(x.contains(r##"def:keyword" foreground="#3584e4""##));
        assert!(x.contains(r#"parent-scheme="Adwaita""#));
        assert_eq!(mix([255, 255, 255], [0, 0, 0], 0.5), [128, 128, 128]);
        assert_eq!(rgb("#abc"), Some([0xaa, 0xbb, 0xcc]));
    }
}
