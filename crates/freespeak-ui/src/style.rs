//! FreeSpeak's look on top of the Remedy widget sheet: the rail and its tiles, the bands,
//! captions, room rows, presence dots, the ring's seats, chat lines, reactions and the
//! hover toolbar, all from the skin's tokens (its `rail`, `speaking` and `raised` colors
//! included), so every skin styles them.

use remedy_ui::core::Color;
use remedy_ui::style::{ensure_contrast, States, StylePatch, StyleSheet, Theme};

/// Small text needs 4.5:1 against what is behind it (WCAG AA), in every skin.
const AA: f32 = 4.5;

/// A skin color FreeSpeak names that RemedyUI's roles do not, or `fallback`.
fn custom(t: &Theme, name: &str, fallback: Color) -> Color {
    t.colors.custom.get(name).copied().unwrap_or(fallback)
}

/// `a` mixed toward `b` by `k` (0 to 1).
fn mix(a: Color, b: Color, k: f32) -> Color {
    Color { r: a.r + (b.r - a.r) * k, g: a.g + (b.g - a.g) * k, b: a.b + (b.b - a.b) * k, a: a.a + (b.a - a.a) * k }
}

/// The Remedy sheet for `t`, with FreeSpeak's own rules.
pub fn sheet(t: &Theme) -> StyleSheet {
    let mut s = remedy_ui::themes::sheet(t);
    let c = &t.colors;
    let d = t.derive();
    let rail = custom(t, "rail", mix(c.bg, Color::BLACK, 0.25));
    let raised = custom(t, "raised", c.card);
    let speaking = custom(t, "speaking", c.accent);
    let r = t.radii.small;
    let small = t.type_scale.small;
    s.rule("column", Some("rail"), States::NONE, StylePatch::new().background(rail));
    // The letters on a tile in the text colour, held at 4.5:1 against the tile in each state
    // (a skin's own text, hover or accent colors can fall under it).
    let on_card = ensure_contrast(c.text, c.card, AA);
    s.rule("rail_tile", Some("square"), States::NONE, StylePatch::new().background(c.card).border(d.line).border_width(1.0).radius(r).foreground(on_card));
    s.rule("rail_tile", Some("round"), States::NONE, StylePatch::new().background(c.card).border(d.line).border_width(1.0).radius(22.0).foreground(on_card));
    for v in ["square", "round"] {
        s.rule("rail_tile", Some(v), States::HOVER, StylePatch::new().background(d.hover).foreground(ensure_contrast(c.text, d.hover, AA)));
        s.rule("rail_tile", Some(v), States::SELECTED, StylePatch::new().background(c.accent).foreground(d.on_accent).border_width(0.0));
    }
    s.rule("label", Some("rail-letters"), States::NONE, StylePatch::new().weight(700.0));
    s.rule("badge", Some("rail-badge"), States::NONE, StylePatch::new().background(c.accent).foreground(d.on_accent).text_size(small * 0.85));
    s.rule("row", Some("band"), States::NONE, StylePatch::new().background(mix(c.bg, c.accent, 0.1)));
    s.rule("row", Some("band-danger"), States::NONE, StylePatch::new().background(mix(c.bg, c.danger, 0.1)));
    s.rule("lamp", Some("danger"), States::NONE, StylePatch::new().foreground(c.danger));
    s.rule("lamp", Some("accent"), States::NONE, StylePatch::new().foreground(c.accent));
    s.rule("label", Some("caption"), States::NONE, StylePatch::new().foreground(c.muted).text_size(small * 0.9).weight(700.0));
    s.rule("label", Some("small"), States::NONE, StylePatch::new().foreground(c.muted).text_size(small));
    s.rule("label", Some("ok"), States::NONE, StylePatch::new().foreground(c.ok).text_size(small));
    s.rule("label", Some("warn"), States::NONE, StylePatch::new().foreground(c.warn).text_size(small));
    s.rule("label", Some("danger"), States::NONE, StylePatch::new().foreground(c.danger).text_size(small));
    s.rule("label", Some("bot-text"), States::NONE, StylePatch::new().foreground(c.text));
    // Room rows: the room you are in on the card color; speaking people lit.
    s.rule("room_row", None, States::NONE, StylePatch::new().radius(r));
    s.rule("room_row", None, States::HOVER, StylePatch::new().background(d.hover));
    s.rule("room_row", None, States::SELECTED, StylePatch::new().background(c.card));
    s.rule("column", Some("voice-here"), States::NONE, StylePatch::new().background(c.card).radius(r));
    s.rule("room_dot", Some("here"), States::NONE, StylePatch::new().background(c.accent).radius(4.0));
    s.rule("room_dot", Some("occupied"), States::NONE, StylePatch::new().background(c.muted).radius(4.0));
    s.rule("room_dot", Some("empty"), States::NONE, StylePatch::new().border(c.muted).border_width(1.0).radius(4.0));
    s.rule("presence", Some("online"), States::NONE, StylePatch::new().background(c.ok).radius(4.0));
    s.rule("presence", Some("offline"), States::NONE, StylePatch::new().background(c.muted).radius(4.0));
    s.rule("label", None, States::CHECKED, StylePatch::new().foreground(c.text));
    s.rule("image", Some("avatar"), States::NONE, StylePatch::new().radius(t.radii.medium));
    s.rule("image", Some("avatar-online"), States::NONE, StylePatch::new().radius(t.radii.medium).border(c.ok).border_width(2.0));
    s.rule("image", Some("avatar"), States::CHECKED, StylePatch::new().border(speaking).border_width(2.0));
    // The ring.
    s.rule("ring", Some("ring"), States::NONE, StylePatch::new().background(rail));
    s.rule("seat", None, States::NONE, StylePatch::new().background(c.card).border(d.line).border_width(1.0).radius(t.radii.medium));
    s.rule("seat", None, States::CHECKED, StylePatch::new().border(speaking).border_width(3.0));
    s.rule("seat", None, States::DISABLED, StylePatch::new().border(c.danger).opacity(0.6));
    s.rule("seat", None, States::FOCUS_VISIBLE, StylePatch::new().outline(d.focus).outline_width(2.0));
    s.rule("seat_sharing", None, States::NONE, StylePatch::new().background(c.accent).border(rail).border_width(2.0).radius(3.0));
    s.rule("label", Some("seat-more"), States::NONE, StylePatch::new().background(raised).foreground(c.muted).radius(t.radii.medium));
    // Chat.
    s.rule("column", Some("message"), States::HOVER, StylePatch::new().background(mix(c.bg, c.text, 0.03)));
    // A message reached by keyboard: lit as on hover, with the focus ring.
    s.rule("column", Some("message"), States::FOCUS_WITHIN, StylePatch::new().background(mix(c.bg, c.text, 0.03)));
    s.rule("column", Some("message"), States::FOCUS_VISIBLE, StylePatch::new().outline(d.focus).outline_width(2.0));
    s.rule("row", Some("toolbar"), States::NONE, StylePatch::new().background(raised).border(d.line).border_width(1.0).radius(r));
    s.rule("row", Some("quote"), States::NONE, StylePatch::new().border(d.line).border_width(0.0));
    s.rule("row", Some("reaction"), States::NONE, StylePatch::new().background(raised).radius(r));
    s.rule("row", Some("reaction"), States::HOVER, StylePatch::new().background(d.hover));
    s.rule("row", Some("reaction"), States::SELECTED, StylePatch::new().background(d.selected).border(c.accent).border_width(1.0));
    s.rule("row", Some("chip"), States::NONE, StylePatch::new().background(raised).radius(r));
    s.rule("row", Some("chip"), States::HOVER, StylePatch::new().background(d.hover));
    s.rule("row", Some("icon-button"), States::NONE, StylePatch::new().background(raised).border(d.line).border_width(1.0).radius(r));
    s.rule("row", Some("icon-button"), States::HOVER, StylePatch::new().background(d.hover));
    s.rule("column", Some("stage"), States::NONE, StylePatch::new().background(rail));
    s.rule("column", Some("share-side"), States::NONE, StylePatch::new().background(rail));
    // The first run's step bars: the steps done lit.
    s.rule("step_bar", None, States::NONE, StylePatch::new().background(raised).radius(2.0));
    s.rule("step_bar", None, States::CHECKED, StylePatch::new().background(c.accent));
    // State chips in the strip: encrypted and reconnected in the ok colour, reconnecting in the
    // warning colour; their words held at 4.5:1 against the chip (card, or the selected tint).
    for (v, col) in [("ok", c.ok), ("warn", c.warn)] {
        s.rule("chip", Some(v), States::NONE, StylePatch::new().border(col).foreground(ensure_contrast(col, c.card, AA)));
        s.rule("chip", Some(v), States::SELECTED, StylePatch::new().border(col).foreground(ensure_contrast(col, d.selected, AA)));
    }
    // The emoji picker's skin tones: the chosen one ringed in the accent.
    s.rule("tone", None, States::NONE, StylePatch::new().radius(12.0).border_width(2.0));
    s.rule("tone", None, States::SELECTED, StylePatch::new().border(c.accent));
    s.rule("button", Some("alarm"), States::NONE, StylePatch::new().background(c.card).border(d.line).border_width(1.0));
    s.rule("button", Some("alarm"), States::CHECKED, StylePatch::new().background(mix(c.bg, c.danger, 0.3)).foreground(c.text));
    s.rule("button", None, States::CHECKED, StylePatch::new().background(mix(c.bg, c.accent, 0.35)));
    // Hover and tooltips in the skin's own colours: a warm wash of its accent rather than the
    // sheet's neutral tint, which reads as a grey box over a theme's wood, paper or glass.
    let wash = c.accent.with_alpha(0.18);
    for w in ["button", "icon_button"] {
        s.rule(w, None, States::HOVER, StylePatch::new().background(mix(c.card, c.accent, 0.16)).border(c.accent.with_alpha(0.7)));
        s.rule(w, Some("quiet"), States::HOVER, StylePatch::new().background(wash).border(c.accent.with_alpha(0.45)).foreground(ensure_contrast(c.text, mix(c.bg, c.accent, 0.18), AA)));
    }
    s.rule("tab", None, States::HOVER, StylePatch::new().background(wash));
    s.rule("segment", None, States::HOVER, StylePatch::new().background(wash));
    let tip_bg = mix(c.card, c.bg, 0.25).with_alpha(1.0);
    s.rule(
        "tooltip",
        None,
        States::NONE,
        StylePatch::new()
            .background(tip_bg)
            .foreground(ensure_contrast(c.text, tip_bg, AA))
            .border(c.accent.with_alpha(0.75))
            .border_width(1.0)
            .radius(t.radii.medium.max(4.0))
            .shadow(remedy_ui::style::Shadow::new(0.0, 3.0, 10.0, Color::BLACK.with_alpha(0.35))),
    );
    // The safety numbers on a first join: on the skin's own card, edged in its accent.
    let intro_bg = mix(c.card, c.bg, 0.15).with_alpha(1.0);
    s.rule(
        "dialog",
        Some("safety"),
        States::NONE,
        StylePatch::new()
            .background(intro_bg)
            .foreground(ensure_contrast(c.text, intro_bg, AA))
            .border(c.accent.with_alpha(0.8))
            .border_width(2.0)
            .radius(t.radii.medium.max(6.0))
            .shadow(remedy_ui::style::Shadow::new(0.0, 8.0, 28.0, Color::BLACK.with_alpha(0.5))),
    );
    s
}
