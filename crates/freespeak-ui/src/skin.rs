//! FreeSpeak skins as RemedyUI themes.
//!
//! A skin's `[colors]` become the theme's color roles; colors FreeSpeak has and RemedyUI does
//! not name (`speaking`, `accent_dim`, a skin's own extras) become named custom tokens, so
//! nothing a skin says is lost. `[sizes]` set the type scale, `[spacing]` the spacing unit,
//! control height, corner radii and hairline, and `[fonts]` the families. What only
//! FreeSpeak's own widgets use (the voice ring's sizes, `[widgets]` switches such as
//! `shadow` and `button_style`) stays with the skin, read through [`Extras`].

use std::collections::BTreeMap;

use freespeak_core::skins::{self, Skin};
use remedy_ui::core::Color;
use remedy_ui::style::Theme;

/// The color roles RemedyUI names, by the skin token that fills each.
const ROLES: &[&str] = &[
    "bg", "panel", "card", "text", "muted", "accent", "danger", "warn", "ok",
];

/// FreeSpeak's font keys as the families the fonts call themselves.
fn family(key: &str) -> String {
    // A shipped font's family as its file names it.
    if let Some(f) = crate::fonts::family_of(key) {
        return f;
    }
    match key {
        "RemedySansUI" => "Remedy Sans UI".into(),
        "RemedySans" => "Remedy Sans".into(),
        "AhmiPixel" => "AhmiPixel".into(),
        "AtkinsonHyperlegible" => "Atkinson Hyperlegible".into(),
        "JetBrainsMono" => "JetBrains Mono".into(),
        other => other.into(),
    }
}

fn color(c: &skins::Color) -> Color {
    Color::rgba8(c.r, c.g, c.b, c.a)
}

/// What a skin says that only FreeSpeak's own widgets read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extras {
    /// The voice ring's sizes (`height`, `seat`, `rounding`), each kept in its range.
    pub ring: BTreeMap<String, u16>,
    /// `[widgets]` switches (`shadow`, `button_style`, `button_fill`...).
    pub widgets: BTreeMap<String, String>,
}

/// The RemedyUI theme for `skin`, and what only FreeSpeak's widgets read.
pub fn theme(skin: &Skin) -> (Theme, Extras) {
    let mut t = Theme::dark_forest();
    t.name = skin.name.clone();
    let c = &mut t.colors;
    for (token, value) in &skin.colors {
        let v = color(value);
        match token.as_str() {
            "bg" => c.bg = v,
            "panel" => c.panel = v,
            "card" => c.card = v,
            "text" => {
                c.text = v;
                // Text on the accent is the background's color unless the skin says.
                c.on_accent = skin.colors.get("on_accent").map_or(c.on_accent, color);
            }
            "muted" => c.muted = v,
            "accent" => c.accent = v,
            "on_accent" => c.on_accent = v,
            "danger" => c.danger = v,
            "warn" => c.warn = v,
            "ok" => c.ok = v,
            "line" => c.line = Some(v),
            other => {
                c.custom.insert(other.replace('_', "-"), v);
            }
        }
    }
    // A skin's button colors name other tokens ("accent", "bg"); the text on the accent
    // follows `button_text` when it names one.
    if let Some(on) = skin
        .widgets
        .get("button_text")
        .and_then(|name| skin.colors.get(name))
    {
        c.on_accent = color(on);
    }
    // Text stays comfortably readable on every surface in every skin: body text and the
    // secondary text (labels, help, unselected options) at least 7:1 on the background,
    // panels and cards, whatever colours a skin picks.
    let surfaces = [c.bg, c.panel, c.card];
    let readable = |fg: Color| surfaces.iter().chain(surfaces.iter()).fold(fg, |f, s| remedy_ui::style::ensure_contrast(f, *s, 7.0));
    c.text = readable(c.text);
    c.muted = readable(c.muted);
    if let Some(ui) = skin.fonts.get("ui") {
        let mut families = vec![family(ui)];
        // Fallbacks for scripts the skin's font does not cover.
        for f in ["Remedy Sans UI", "Remedy Sans"] {
            if !families.iter().any(|x| x == f) {
                families.push(f.into());
            }
        }
        t.font_families = families;
    }
    if let Some(mono) = skin.fonts.get("mono") {
        t.mono_families = vec![family(mono), "JetBrains Mono".into()];
    }
    let size = |k: &str, d: f32| skin.sizes.get(k).map_or(d, |v| f32::from(*v));
    t.type_scale.small = size("small", t.type_scale.small);
    t.type_scale.body = size("body", t.type_scale.body);
    t.type_scale.title = size("title", t.type_scale.title);
    // FreeSpeak spaces everything on a 4 px grid scaled by `item` (8 by default).
    let space = |k: &str| skin.spacing.get(k).map(|v| f32::from(*v));
    if let Some(item) = space("item") {
        t.spacing.unit = (item / 2.0).max(1.0);
    }
    if let Some(y) = space("button_y") {
        // A control is a line of body text and its padding above and below.
        t.spacing.control_height = (t.type_scale.body * 1.4 + 2.0 * y).round().max(20.0);
    }
    if let Some(r) = space("rounding") {
        let r = r.min(32.0);
        t.radii.small = r;
        t.radii.medium = (r * 1.5).min(32.0);
        t.radii.large = (r * 2.0).min(32.0);
    }
    if let Some(s) = space("stroke") {
        t.stroke = s.clamp(1.0, 4.0);
    }
    let ring = ["height", "seat", "rounding"]
        .iter()
        .filter(|k| skin.ring.contains_key(**k))
        .map(|k| ((*k).to_owned(), skin.ring(k, 0)))
        .collect();
    (
        t,
        Extras {
            ring,
            widgets: skin.widgets.clone(),
        },
    )
}

/// The skin a RemedyUI theme describes (another Remedy app's theme file brought into
/// FreeSpeak): its colors, fonts, sizes and spacing, named `name`.
pub fn skin_from(theme: &Theme, name: &str) -> Skin {
    let mut skin = skins::dark_skin();
    skin.name = name.to_owned();
    skin.author = String::new();
    skin.based_on = String::new();
    let hex = |c: Color| skins::Color {
        r: (c.r * 255.0).round() as u8,
        g: (c.g * 255.0).round() as u8,
        b: (c.b * 255.0).round() as u8,
        a: (c.a * 255.0).round() as u8,
    };
    let c = &theme.colors;
    for (k, v) in [
        ("bg", c.bg),
        ("panel", c.panel),
        ("card", c.card),
        ("text", c.text),
        ("muted", c.muted),
        ("accent", c.accent),
        ("danger", c.danger),
        ("warn", c.warn),
        ("ok", c.ok),
    ] {
        skin.colors.insert(k.to_owned(), hex(v));
    }
    if let Some(line) = c.line {
        skin.colors.insert("line".into(), hex(line));
    }
    for (k, v) in &c.custom {
        skin.colors.insert(k.replace('-', "_"), hex(*v));
    }
    if let Some(f) = theme.font_families.first() {
        let key = match f.as_str() {
            "Remedy Sans UI" => "RemedySansUI".to_owned(),
            "Remedy Sans" => "RemedySans".to_owned(),
            other => other.replace(' ', ""),
        };
        skin.fonts.insert("ui".into(), key);
    }
    let px = |v: f32| v.round().clamp(0.0, f32::from(u16::MAX)) as u16;
    skin.sizes
        .insert("small".into(), px(theme.type_scale.small));
    skin.sizes.insert("body".into(), px(theme.type_scale.body));
    skin.sizes
        .insert("title".into(), px(theme.type_scale.title));
    skin.spacing
        .insert("item".into(), px(theme.spacing.unit * 2.0));
    skin.spacing
        .insert("rounding".into(), px(theme.radii.small));
    skin.spacing.insert("stroke".into(), px(theme.stroke));
    skin
}

/// Every role RemedyUI names, for checks that a skin fills them.
pub fn roles() -> &'static [&'static str] {
    ROLES
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundled() -> Vec<(String, Skin)> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skins");
        let mut out = Vec::new();
        for e in std::fs::read_dir(&dir).unwrap_or_else(|e| unreachable!("{e}")) {
            let p = e.unwrap_or_else(|e| unreachable!("{e}")).path();
            if p.extension().is_some_and(|x| x == "fskin") {
                let skin =
                    skins::load_file(&p).unwrap_or_else(|e| unreachable!("{}: {e}", p.display()));
                out.push((
                    p.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    skin,
                ));
            }
        }
        assert!(out.len() >= 10, "the bundled skins");
        out
    }

    #[test]
    fn every_bundled_skin_becomes_a_theme_that_keeps_its_colors() {
        for (file, skin) in bundled() {
            let (t, _) = theme(&skin);
            assert_eq!(t.name, skin.name, "{file}");
            for (token, value) in &skin.colors {
                let want = color(value);
                let got = match token.as_str() {
                    "bg" => Some(t.colors.bg),
                    "panel" => Some(t.colors.panel),
                    "card" => Some(t.colors.card),
                    "text" => Some(t.colors.text),
                    "muted" => Some(t.colors.muted),
                    "accent" => Some(t.colors.accent),
                    "danger" => Some(t.colors.danger),
                    "warn" => Some(t.colors.warn),
                    "ok" => Some(t.colors.ok),
                    "line" => t.colors.line,
                    "on_accent" => Some(t.colors.on_accent),
                    other => t.colors.custom.get(&other.replace('_', "-")).copied(),
                };
                if matches!(token.as_str(), "text" | "muted") {
                    // Balanced to 7:1 on every surface, and kept as is where it already reads.
                    let got = got.unwrap_or(want);
                    let surfaces = [t.colors.bg, t.colors.panel, t.colors.card];
                    for s in surfaces {
                        assert!(got.contrast(s) >= 6.95, "{file}: {token} on {s:?}");
                    }
                    if surfaces.iter().all(|s| want.contrast(*s) >= 7.0) {
                        assert_eq!(got, want, "{file}: {token}");
                    }
                    continue;
                }
                assert_eq!(got, Some(want), "{file}: {token}");
            }
            // FreeSpeak's speaking color is there for the voice ring.
            assert!(t.colors.custom.contains_key("speaking"), "{file}");
            // The theme drives RemedyUI's widgets: its style sheet builds.
            let _ = remedy_ui::themes::sheet(&t);
        }
    }

    #[test]
    fn sizes_spacing_and_fonts_follow_the_skin() {
        let skin = skins::dark_skin();
        let (t, extras) = theme(&skin);
        assert_eq!(t.type_scale.body, f32::from(skin.size("body", 0)));
        assert_eq!(t.radii.small, f32::from(skin.space("rounding", 0)));
        assert_eq!(t.stroke, f32::from(skin.space("stroke", 1)));
        assert_eq!(t.spacing.unit, f32::from(skin.space("item", 8)) / 2.0);
        assert_eq!(
            t.font_families.first().map(String::as_str),
            Some("Remedy Sans UI")
        );
        assert_eq!(extras.widgets, skin.widgets);
    }

    #[test]
    fn a_remedy_theme_comes_back_as_a_skin() {
        let remedy = remedy_ui::themes::theme(&remedy_ui::themes::PALETTES[0]);
        let skin = skin_from(&remedy, "From Remedy");
        // The skin parses back through FreeSpeak's own reader and maps to the same colors.
        let text = skins::to_text(&skin);
        let again = skins::parse(&text).unwrap_or_else(|e| unreachable!("{e}"));
        let (t, _) = theme(&again);
        assert_eq!(t.colors.bg, remedy.colors.bg);
        assert_eq!(t.colors.accent, remedy.colors.accent);
        assert_eq!(t.type_scale.body, remedy.type_scale.body.round());
    }
}
