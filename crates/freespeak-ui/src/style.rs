//! FreeSpeak's look on top of the Remedy widget sheet: the rail and its tiles, the bands,
//! captions, room rows, presence dots, the ring's seats, chat lines, reactions and the
//! hover toolbar, all from the skin's tokens (its `rail`, `speaking` and `raised` colors
//! included), so every skin styles them.

use remedy_ui::core::Color;
use remedy_ui::style::{ensure_contrast, BorderEdge, BorderSide, States, StylePatch, StyleSheet, Theme};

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

const STRONG_CONTRAST: &str = "freespeak-strong-contrast";
const LIGHTWEIGHT: &str = "freespeak-lightweight";

/// Apply after theme tuning so these device preferences also cover hub themes.
pub fn apply_preferences(t: &mut Theme, settings: &freespeak_core::settings::Settings) {
    let c = &mut t.colors;
    if settings.lightweight_graphics {
        c.custom.insert(LIGHTWEIGHT.into(), Color::WHITE);
    }
    if settings.stronger_contrast {
        c.custom.insert(STRONG_CONTRAST.into(), Color::WHITE);
        for text in [&mut c.text, &mut c.muted] {
            *text = ensure_contrast(text.with_alpha(1.0), c.bg, 7.0);
        }
        c.panel = mix(c.bg, c.text, 0.035);
        c.card = mix(c.bg, c.text, 0.07);
        c.text = ensure_contrast(c.text, c.card, 7.0);
        c.muted = ensure_contrast(c.muted, c.card, 7.0);
        for color in [&mut c.accent, &mut c.ok, &mut c.warn, &mut c.danger] {
            *color = ensure_contrast(color.with_alpha(1.0), c.card, 4.5);
        }
        c.on_accent = ensure_contrast(c.on_accent.with_alpha(1.0), c.accent, 7.0);
        c.line = Some(ensure_contrast(c.text.with_alpha(1.0), c.card, 3.0));
        c.custom.insert("rail".into(), c.bg);
        c.custom.insert("raised".into(), c.card);
        c.custom.insert("speaking".into(), c.ok);
    }
}

/// The Remedy sheet for `t`, with FreeSpeak's own rules.
pub fn sheet(t: &Theme) -> StyleSheet {
    let mut s = remedy_ui::themes::sheet(t);
    // RemedyUI 2.0 cards have no padding of their own; FreeSpeak's cards keep the 16 px
    // (four spacing units) inset they always had, custom themes' `card { }` included. A card
    // that sets its own padding still wins.
    s.rule("card", None, States::NONE, StylePatch::new().padding(remedy_ui::core::Insets::all(t.spacing.unit * 4.0)));
    let c = &t.colors;
    let d = t.derive();
    let rail = custom(t, "rail", mix(c.bg, Color::BLACK, 0.25));
    let raised = custom(t, "raised", c.card);
    let speaking = custom(t, "speaking", c.accent);
    let contrast = c.custom.contains_key(STRONG_CONTRAST);
    let effects = !contrast && !c.custom.contains_key(LIGHTWEIGHT);
    let focus = if contrast { c.text } else { ensure_contrast(d.focus, c.card, 3.0) };
    for kind in ["button", "icon_button", "rail_tile", "room_row", "tab", "segment", "link", "row", "nav_item", "disclosure_head", "board_item"] {
        s.rule(kind, None, States::FOCUS_VISIBLE, StylePatch::new().outline(focus)
            .outline_width(if contrast { 3.0 } else { 2.0 }));
    }
    s.rule("row", Some("widget-action"), States::HOVER, StylePatch::new().background(d.hover));
    s.rule("row", Some("widget-action"), States::PRESSED, StylePatch::new().background(d.selected));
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
    s.rule("icon_button", Some("needs-you"), States::NONE, StylePatch::new().foreground(ensure_contrast(c.warn, c.card, AA)).border(c.warn));
    s.rule("label", Some("danger"), States::NONE, StylePatch::new().foreground(c.danger).text_size(small));
    s.rule("label", Some("bot-text"), States::NONE, StylePatch::new().foreground(c.text));
    let panel = mix(c.bg, c.card, 0.62);
    s.rule("column", Some("sidebar"), States::NONE, StylePatch::new().background(panel));
    s.rule("row", Some("conversation-header"), States::NONE, StylePatch::new().background(panel));
    s.rule("column", Some("voice-dock"), States::NONE, StylePatch::new().background(panel));
    // Room rows: the room you are in on the card color; speaking people lit.
    s.rule("room_row", None, States::NONE, StylePatch::new().radius(r));
    s.rule("room_row", None, States::HOVER, StylePatch::new().background(d.hover));
    s.rule("room_row", None, States::SELECTED, StylePatch::new().background(mix(c.card, c.accent, 0.14)).border(mix(d.line, c.accent, 0.4)).border_width(1.0));
    s.rule("column", Some("voice-here"), States::NONE, StylePatch::new().background(c.card).radius(r));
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
    let quote = mix(c.panel, c.accent, 0.07).with_alpha(1.0);
    let quote_ratio = if contrast { 7.0 } else { AA };
    s.rule("column", Some("quote"), States::NONE, StylePatch::new().background(quote).radius(r)
        .border_side(BorderEdge::Start, BorderSide::new(3.0, ensure_contrast(c.accent, quote, 3.0))));
    s.rule("label", Some("quote-author"), States::NONE, StylePatch::new().text_size(small).weight(700.0)
        .foreground(ensure_contrast(c.text, quote, quote_ratio)));
    s.rule("label", Some("quote-excerpt"), States::NONE, StylePatch::new().text_size(small)
        .foreground(ensure_contrast(c.muted, quote, quote_ratio)));
    let count_ratio = if contrast { 7.0 } else { AA };
    for (state, surface) in [(States::NONE, raised), (States::HOVER, d.hover), (States::SELECTED, d.selected)] {
        let surface = surface.over(c.card);
        let mut reaction = StylePatch::new().background(surface).radius(r)
            .foreground(ensure_contrast(c.text, surface, count_ratio));
        if state == States::SELECTED {
            reaction = reaction.border(c.accent).border_width(1.0);
        }
        s.rule("row", Some("reaction"), state, reaction);
    }
    s.rule("label", Some("reaction-count"), States::NONE, StylePatch::new().text_size(small));
    s.rule("row", Some("chip"), States::NONE, StylePatch::new().background(raised).radius(r));
    s.rule("row", Some("chip"), States::HOVER, StylePatch::new().background(d.hover));
    s.rule("row", Some("icon-button"), States::NONE, StylePatch::new().background(raised).border(d.line).border_width(1.0).radius(r));
    s.rule("row", Some("icon-button"), States::HOVER, StylePatch::new().background(d.hover));
    s.rule("column", Some("stage"), States::NONE, StylePatch::new().background(rail));
    s.rule("share_tile", None, States::NONE, StylePatch::new().background(c.card).border(d.line).border_width(1.0).radius(t.radii.medium));
    s.rule("share_tile", None, States::HOVER, StylePatch::new().background(d.hover));
    s.rule("share_tile", None, States::SELECTED, StylePatch::new().background(mix(c.card, c.accent, 0.14)).border(ensure_contrast(c.accent, c.card, 3.0)).border_width(2.0));
    s.rule("share_tile", None, States::FOCUS_VISIBLE, StylePatch::new().outline(d.focus).outline_width(2.0));
    s.rule("row", Some("share-picture"), States::NONE, StylePatch::new().background(rail).radius(t.radii.small));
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
    s.rule("button", None, States::CHECKED, StylePatch::new().background(mix(c.bg, c.accent, 0.35)));
    let active_primary = mix(c.accent, c.card, 0.20);
    s.rule("button", Some("primary"), States::CHECKED, StylePatch::new()
        .background(active_primary).foreground(ensure_contrast(d.on_accent, active_primary, AA)));

    // Hover and tooltips in the skin's own colours: a warm wash of its accent rather than the
    // sheet's neutral tint, which reads as a grey box over a theme's wood, paper or glass.
    let wash = c.accent.with_alpha(0.18);
    for w in ["button", "icon_button"] {
        s.rule(w, Some("quiet"), States::NONE, StylePatch::new().border(d.line).border_width(1.0));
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
            .shadow(if effects { remedy_ui::style::Shadow::new(0.0, 3.0, 10.0, Color::BLACK.with_alpha(0.35)) } else { remedy_ui::style::Shadow::NONE }),
    );
    // Translucent lighting preserves the base color (including selection and
    // danger states). Each skin supplies its own accent, surface and edge.
    use remedy_ui::style::{Gradient, GradientStop, Shadow};
    let wash = |angle, from: Color, to: Color| {
        effects.then(|| Gradient::linear(angle, [GradientStop::new(from), GradientStop::new(to)]))
    };
    let shadow = |y, blur, alpha| {
        if effects { Shadow::new(0.0, y, blur, Color::BLACK.with_alpha(alpha)) } else { Shadow::NONE }
    };
    let sheen = wash(155.0, Color::WHITE.with_alpha(0.09), Color::BLACK.with_alpha(0.05));
    let lifted = shadow(3.0, 9.0, 0.22);
    let edge = mix(d.line, c.text, 0.13);
    s.rule("row", Some("workspace"), States::NONE, StylePatch::new().background(c.bg)
        .background_layers(wash(145.0, c.accent.with_alpha(0.075), Color::TRANSPARENT)));
    s.rule("column", Some("rail"), States::NONE, StylePatch::new().background_layers(wash(175.0, c.accent.with_alpha(0.14), Color::BLACK.with_alpha(0.24))));
    s.rule("column", Some("sidebar"), States::NONE, StylePatch::new().background_layers(wash(165.0, c.accent.with_alpha(0.085), Color::TRANSPARENT)));
    s.rule("row", Some("conversation-header"), States::NONE, StylePatch::new().background_layers(wash(105.0, c.accent.with_alpha(0.19), Color::TRANSPARENT)));
    s.rule("column", Some("voice-dock"), States::NONE, StylePatch::new()
        .background_layers(sheen.clone()).shadow(shadow(-2.0, 10.0, 0.22)));
    for (kind, variant) in [("card", None), ("column", Some("composer")), ("row", Some("toolbar"))] {
        s.rule(kind, variant, States::NONE, StylePatch::new().background(c.card)
            .background_layers(wash(160.0, c.accent.with_alpha(0.055), Color::TRANSPARENT))
            .border(edge).border_width(1.0).radius(t.radii.medium.max(8.0)).shadow(lifted));
    }
    s.rule("column", Some("composer"), States::FOCUS_WITHIN, StylePatch::new().border(focus));
    // Something drawn that is pressed: the drawing is the button, lit a little under the pointer.
    s.rule("button", Some("bare"), States::NONE, crate::themes::common::bare());
    for (state, k) in [(States::HOVER, 0.07), (States::PRESSED, 0.12)] {
        s.rule("button", Some("bare"), state, crate::themes::common::bare().background(c.text.with_alpha(k)));
    }
    // A file on a theme's paper: solid card and ink that reads on it. tune() makes ordinary
    // cards see-through so the backdrop shows; a file card must stay opaque (Radio's tape
    // and Notebook's page are light).
    let file_bg = c.card.with_alpha(1.0);
    s.rule("card", Some("file"), States::NONE, StylePatch::new()
        .background(file_bg)
        .background_layers([])
        .foreground(ensure_contrast(c.text, file_bg, AA)));
    // The theme and the colors in use, among their tiles.
    s.rule("card", None, States::SELECTED, StylePatch::new().border(c.accent).border_width(3.0));
    for kind in ["menu", "popover", "dialog"] {
        s.rule(kind, None, States::NONE, StylePatch::new().background_layers(sheen.clone())
            .border(edge).border_width(1.0).radius(t.radii.medium.max(8.0))
            .shadow(shadow(7.0, 22.0, 0.32)));
    }
    // Keep menu labels on a known surface, including over painted hub scenes.
    // The leading edge follows the reading direction when a submenu is open.
    let menu = mix(c.panel, c.card, 0.45).with_alpha(1.0);
    let menu_ratio = if contrast { 7.0 } else { AA };
    s.rule("menu", None, States::NONE, StylePatch::new().background(menu).background_layers([])
        .foreground(ensure_contrast(c.text, menu, menu_ratio)));
    for (variant, ink, tint) in [(None, c.text, c.accent), (Some("danger"), c.danger, c.danger)] {
        s.rule("menu_item", variant, States::NONE, StylePatch::new()
            .foreground(ensure_contrast(ink, menu, menu_ratio)));
        for (state, amount) in [(States::SELECTED, 0.08), (States::FOCUS, 0.18), (States::FOCUS_VISIBLE, 0.18)] {
            let surface = mix(menu, tint, amount);
            let marker = ensure_contrast(tint, surface, 3.0);
            let mut row = StylePatch::new().background(surface)
                .foreground(ensure_contrast(ink, surface, menu_ratio))
                .border_side(BorderEdge::Start, BorderSide::new(2.0, marker));
            if state == States::FOCUS_VISIBLE {
                row = row.outline(marker).outline_width(if contrast { 2.0 } else { 1.0 });
            }
            s.rule("menu_item", variant, state, row);
        }
    }
    let keycap = mix(menu, c.muted, 0.09);
    s.rule("menu_shortcut", None, States::NONE, StylePatch::new().background(keycap)
        .foreground(ensure_contrast(c.muted, keycap, menu_ratio)).mono(true)
        .border(edge).border_width(1.0).radius(r)
        .padding(remedy_ui::core::Insets::symmetric(t.spacing.unit * 0.25, t.spacing.unit)));
    for kind in ["button", "icon_button", "rail_tile"] {
        s.rule(kind, None, States::NONE, StylePatch::new().background_layers(sheen.clone())
            .radius(t.radii.small.max(6.0)));
        s.rule(kind, None, States::HOVER, StylePatch::new().background_layers(wash(145.0, c.accent.with_alpha(0.16), Color::TRANSPARENT)).shadow(lifted));
        s.rule(kind, None, States::PRESSED, StylePatch::new().background_layers(wash(180.0, Color::BLACK.with_alpha(0.14), Color::TRANSPARENT)).shadow(Shadow::NONE));
        s.rule(kind, None, States::DISABLED, StylePatch::new().background_layers([]).shadow(Shadow::NONE));
    }
    for (kind, variant, tint) in [
        ("button", "voice-control", c.accent),
        ("icon_button", "voice-control", c.accent),
        ("icon_button", "voice-alert", c.danger),
    ] {
        let surface = mix(c.panel, c.card, 0.6);
        let active = mix(surface, tint, 0.18);
        s.rule(kind, Some(variant), States::NONE, StylePatch::new()
            .background(surface).border(edge).border_width(1.0)
            .foreground(ensure_contrast(c.text, surface, menu_ratio)));
        s.rule(kind, Some(variant), States::CHECKED, StylePatch::new()
            .background(active).border(ensure_contrast(tint, active, 3.0))
            .foreground(ensure_contrast(c.text, active, menu_ratio)));
    }
    // Keep hover and selection legible even on a theme's painted workspace.
    let accent_surface = mix(c.card, c.accent, if contrast { 0.08 } else { 0.16 });
    let active_text = ensure_contrast(c.text, accent_surface, AA);
    for kind in ["tab", "segment", "nav_item", "board_item"] {
        s.rule(kind, None, States::NONE, StylePatch::new().radius(t.radii.medium)
            .border(Color::TRANSPARENT).border_width(1.0));
        s.rule(kind, None, States::SELECTED, StylePatch::new().background(accent_surface)
            .foreground(active_text).border(mix(edge, c.accent, 0.6)));
    }
    let field = mix(c.bg, c.panel, 0.6);
    for kind in ["text_input", "secret_input", "text_area", "search"] {
        s.rule(kind, None, States::NONE, StylePatch::new().background(field).border(edge)
            .radius(t.radii.medium).background_layers(wash(180.0, Color::BLACK.with_alpha(0.11), Color::TRANSPARENT)));
        s.rule(kind, None, States::FOCUS, StylePatch::new().border(focus));
    }
    s.rule("text_input", Some("bare"), States::NONE, StylePatch::new().background_layers([]));
    for (kind, variant) in [("wrap", Some("home-toolbar")), ("wrap", Some("settings-toolbar")), ("board_area", None)] {
        s.rule(kind, variant, States::NONE, StylePatch::new().background(c.card)
            .border(edge).border_width(1.0).radius(t.radii.large.max(8.0))
            .background_layers(wash(120.0, c.accent.with_alpha(0.095), Color::TRANSPARENT)));
    }
    s.rule("section", Some("settings-panel"), States::NONE, StylePatch::new()
        .background(mix(c.bg, c.card, 0.38)).border(edge).border_width(1.0).radius(t.radii.medium)
        .padding(remedy_ui::core::Insets::all(t.spacing.unit * 2.0)));
    s.rule("disclosure_head", None, States::NONE, StylePatch::new().radius(t.radii.small)
        .padding(remedy_ui::core::Insets::symmetric(t.spacing.unit, t.spacing.unit)));
    s.rule("disclosure_head", None, States::HOVER, StylePatch::new().background(d.hover));
    s.rule("disclosure_head", None, States::SELECTED, StylePatch::new().background(accent_surface)
        .foreground(active_text).border(c.accent.with_alpha(0.55)));

    s.rule("row", Some("search"), States::NONE, StylePatch::new().background(field)
        .border(edge).border_width(1.0).radius(t.radii.medium)
        .padding(remedy_ui::core::Insets::symmetric(t.spacing.unit * 1.5, t.spacing.unit * 2.0)));
    s.rule("row", Some("search"), States::FOCUS_WITHIN, StylePatch::new().border(focus));
    s.rule("rail_tile", None, States::SELECTED, StylePatch::new()
        .background_layers(wash(155.0, Color::WHITE.with_alpha(0.12), Color::TRANSPARENT)));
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
            .shadow(shadow(8.0, 28.0, 0.5)),
    );
    if effects && c.custom.contains_key(GLASS) {
        glass(&mut s, t);
    }
    s
}

/// A theme that sets this custom colour (Clean) is drawn as frosted glass.
pub(crate) const GLASS: &str = "freespeak-glass";

/// Black glass: polished slabs over pure black. No haze behind them; the depth is in each
/// slab's own light: a bright rim along its top edge, a short reflection under it, and a deep
/// shadow. Off under Lightweight graphics and Stronger contrast, which keep solid surfaces.
fn glass(s: &mut StyleSheet, t: &Theme) {
    use remedy_ui::style::{Gradient, GradientStop, Shadow};
    let c = &t.colors;
    let white = |alpha: f32| Color::WHITE.with_alpha(alpha);
    s.rule("row", Some("workspace"), States::NONE, StylePatch::new().background(c.bg).background_layers([]));
    // The reflection ends well inside the slab, so no wide fade shows bands on black.
    let shine = Gradient::linear(180.0, [GradientStop::new(white(0.10)), GradientStop::new(white(0.025)).at(0.16), GradientStop::new(Color::TRANSPARENT).at(0.5)]);
    let rim = BorderSide::new(1.0, white(0.5));
    let slab = |radius: f32, lift: f32| StylePatch::new().background(Color::rgb8(9, 9, 10)).background_layers([shine.clone()])
        .border(white(0.17)).border_width(1.0).border_side(BorderEdge::Top, rim).radius(radius)
        .shadow(Shadow::new(0.0, lift, lift * 2.5, Color::BLACK.with_alpha(0.9)));
    for (kind, variant) in [("column", Some("rail")), ("column", Some("sidebar")), ("row", Some("conversation-header")),
        ("column", Some("voice-dock")), ("column", Some("stage")), ("column", Some("composer")),
        ("card", None), ("row", Some("toolbar")), ("section", Some("settings-panel")), ("wrap", Some("home-toolbar")),
        ("wrap", Some("settings-toolbar")), ("board_area", None)] {
        s.rule(kind, variant, States::NONE, slab(t.radii.large, 8.0));
    }
    // Blur only where a pane floats over moving content: each blurred element costs a GPU
    // layer and a pass while a game runs.
    for kind in ["popover", "dialog"] {
        s.rule(kind, None, States::NONE, slab(t.radii.large, 18.0).background(Color::rgb8(12, 12, 13).with_alpha(0.86)).backdrop_blur(24.0));
    }
    s.rule("menu", None, States::NONE, StylePatch::new().border(white(0.16)).border_side(BorderEdge::Top, rim).radius(t.radii.medium));
    s.rule("seat", None, States::NONE, slab(t.radii.medium, 6.0));
    for kind in ["button", "icon_button", "rail_tile"] {
        s.rule(kind, None, States::NONE, StylePatch::new().background(white(0.06)).background_layers([shine.clone()])
            .border(white(0.13)).border_width(1.0).border_side(BorderEdge::Top, BorderSide::new(1.0, white(0.28))));
        s.rule(kind, None, States::HOVER, StylePatch::new().background(white(0.14)).border(white(0.45)));
        // Quiet controls are bare glyphs until pointed at.
        s.rule(kind, Some("quiet"), States::NONE, StylePatch::new().background(Color::TRANSPARENT).background_layers([])
            .border(Color::TRANSPARENT).border_side(BorderEdge::Top, BorderSide::new(1.0, Color::TRANSPARENT)));
    }
    // The ring floats on the black itself.
    s.rule("ring", Some("ring"), States::NONE, StylePatch::new().background(Color::TRANSPARENT));
    // Status chips keep their colour only in their words: no filled pills.
    for v in ["ok", "warn"] {
        s.rule("chip", Some(v), States::NONE, StylePatch::new().background(Color::TRANSPARENT));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freespeak_core::settings::Settings;
    use remedy_ui::style::{Shadow, StyleKey};

    #[test]
    fn shared_controls_read_on_every_theme_and_skin() {
        let base = StylePatch::default();
        for id in freespeak_core::skins::builtin_ids() {
            let skin = freespeak_core::skins::builtin(id).unwrap();
            for theme in crate::themes::all() {
                let mut palette = crate::skin::theme(&skin).0;
                (theme.tune)(&mut palette);
                for high in [false, true] {
                    if high { apply_preferences(&mut palette, &Settings { stronger_contrast: true, ..Settings::default() }); }
                    let mut sheet = sheet(&palette);
                    let mut get = |widget, variant, states| sheet.resolve(&StyleKey { widget, variant, states }, &base, &base);
                    let key = get("menu_shortcut", "", States::NONE);
                    let ratio = if high { 7.0 } else { AA };
                    let readable = |fg: Color, bg: Color| fg.over(bg).contrast(bg) + 0.001 >= ratio;
                    for (widget, variant) in [("button", "voice-control"), ("icon_button", "voice-control"), ("icon_button", "voice-alert")] {
                        for state in [States::NONE, States::CHECKED] {
                            let control = get(widget, variant, state);
                            assert!(readable(control.foreground, control.background), "{id}/{} {variant} {state:?}", theme.id);
                        }
                    }
                    let quote = get("column", "quote", States::NONE);
                    for label in ["quote-author", "quote-excerpt"] {
                        assert!(readable(get("label", label, States::NONE).foreground, quote.background), "{id}/{} {label}", theme.id);
                    }
                    assert!(key.mono && readable(key.foreground, key.background), "{id}/{} shortcut", theme.id);
                    for variant in ["", "danger"] {
                        for state in [States::NONE, States::SELECTED, States::FOCUS, States::FOCUS_VISIBLE] {
                            let row = get("menu_item", variant, state);
                            let bg = if state == States::NONE { get("menu", "", state).background } else { row.background };
                            assert!(readable(row.foreground, bg), "{id}/{} {variant} {state:?}", theme.id);
                            if state == States::FOCUS_VISIBLE { assert!(row.outline_width >= 1.0); }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn accessibility_and_lightweight_styles_cover_every_built_in_theme() {
        let skin = freespeak_core::skins::dark_skin();
        let options = Settings { stronger_contrast: true, ..Settings::default() };
        let low_effects = Settings { lightweight_graphics: true, ..Settings::default() };
        for info in crate::themes::all() {
            let mut theme = crate::skin::theme(&skin).0;
            (info.tune)(&mut theme);
            let mut clear = theme.clone();
            apply_preferences(&mut clear, &options);
            for surface in [clear.colors.bg, clear.colors.panel, clear.colors.card] {
                assert!(clear.colors.text.contrast(surface) >= 4.5, "{} body text", info.id);
                assert!(clear.colors.muted.contrast(surface) >= 4.5, "{} secondary text", info.id);
            }

            let base = StylePatch::default();
            let card = StyleKey { widget: "card", variant: "", states: States::NONE };
            assert!(!sheet(&theme).resolve(&card, &base, &base).background_layers.is_empty());
            apply_preferences(&mut theme, &low_effects);
            let resolved = sheet(&theme).resolve(&card, &base, &base);
            assert!(resolved.background_layers.is_empty(), "{}", info.id);
            assert_eq!(resolved.shadow, Shadow::NONE, "{}", info.id);
        }
    }
}
