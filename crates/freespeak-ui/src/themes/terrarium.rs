//! The Terrarium theme (docs/design/themes.md, docs/design/themes/terrarium.jpg): spaces
//! are jars on a shelf; the jar in front is the space you are in, its rooms growing inside
//! as labelled plants (text rooms) and mushrooms (voice rooms); people are small creatures
//! by their room's mushroom, sending sound waves while they talk; the newest message
//! floats in a water drop; little jars along the bottom are the controls, each lit when on.
//!
//! Its own palette (no skins). Narrow windows get Traditional's screen in this palette: the
//! jar needs the width of a desk window to hold its rooms readably.

pub(crate) mod kit;

use std::f32::consts::{PI, TAU};

use freespeak_core::voice::VoiceMode;
use remedy_ui::core::{Color, Insets, Point, Rect, Size, Vec2};
use remedy_ui::layout::{Align, Justify, Length};
use remedy_ui::paint::{Item, Path};
use remedy_ui::reactive::{Memo, Signal};
use remedy_ui::stage::{scene, sprite, Anchor, Fit, Ink, Layer, PixelArt, PixelScale, SceneOptions, SpriteOptions};
use remedy_ui::style::{ensure_contrast, StylePatch, Theme};
use remedy_ui::view::TextPaint;
use remedy_ui::widgets as w;
use remedy_ui::{show, El, PaintCx, Ui, Window};

use crate::fs::Fs;
use crate::lang::t;
use crate::stage::{self, Person, Place, Room};
use crate::themes::common;
use crate::themes::ThemeInfo;
use crate::tf;
use kit::{art, hash, mix, noise, pen, tex};
use crate::themes::MOVING_FPS;

const ID: &str = "terrarium";

pub fn info() -> ThemeInfo {
    ThemeInfo {
        id: ID,
        name: "Terrarium",
        blurb: "Hubs are jars on a shelf; nodes grow inside; people are little creatures that ripple when they talk.",
        accepts_skins: false,
        tune,
        narrow: false,
        stage,
    }
}

// ----- Palette -----

fn c(hex: &str) -> Color {
    Color::from_hex(hex).unwrap_or(Color::BLACK)
}

/// Deep moss, dark wood, firefly green.
mod ink {
    use super::c;
    use remedy_ui::core::Color;
    pub fn bg() -> Color {
        c("#0c1411")
    }
    pub fn panel() -> Color {
        c("#121d18")
    }
    pub fn card() -> Color {
        c("#1a2822")
    }
    pub fn text() -> Color {
        c("#eaf4ec")
    }
    pub fn muted() -> Color {
        c("#b3c9ba")
    }
    pub fn glow() -> Color {
        c("#5fe39a")
    }
    pub fn tag() -> Color {
        c("#2c1d12")
    }
    pub fn glass() -> Color {
        c("#cdeee0")
    }
}

fn tune(t: &mut Theme) {
    let k = &mut t.colors;
    k.bg = ink::bg();
    k.panel = ink::panel();
    k.card = ink::card();
    k.accent = c("#4fd48a");
    k.on_accent = c("#06110b");
    k.danger = c("#ff8a78");
    k.warn = c("#f4c95d");
    k.ok = c("#6ee59a");
    k.line = Some(c("#2f4238"));
    k.custom.insert("speaking".into(), ink::glow());
    k.custom.insert("rail".into(), c("#0a110e"));
    // Balanced as skins are (docs/skins.md): text and secondary text 7:1 on every surface,
    // marks 3:1.
    let surfaces = [k.bg, k.panel, k.card, ink::tag()];
    let fold = |fg: Color, r: f32| surfaces.iter().fold(fg, |f, s| ensure_contrast(f, *s, r));
    k.text = fold(ink::text(), 7.0);
    k.muted = fold(ink::muted(), 7.0);
    k.accent = fold(k.accent, 4.5);
    for m in [&mut k.danger, &mut k.warn, &mut k.ok] {
        *m = surfaces.iter().fold(*m, |f, s| ensure_contrast(f, *s, 3.0));
    }
    t.radii.small = 8.0;
    t.radii.medium = 12.0;
    t.radii.large = 18.0;
}

// ----- The stage -----

fn stage(ui: &Ui, fs: &Fs, win: &Window) -> El {
    let unit = ui.theme().spacing.unit;
    // The lid's label says the jar is sealed and opens the safety numbers, as the strip's
    // chips do elsewhere.
    let show_safety = Signal::new(false);
    let centre = w::column(ui)
        .grow(1.0)
        .fill_width()
        .layout(|l| {
            l.min_width = Length::Px(0.0);
            l.min_height = Length::Px(0.0);
        })
        .child(stage::share_stage(ui, fs, win))
        .child(jar(ui, fs, show_safety).grow(1.0));
    let middle = w::row(ui)
        .grow(1.0)
        .fill_width()
        .align(Align::Stretch)
        .layout(|l| l.min_height = Length::Px(0.0))
        .child(shelf(ui, fs))
        .child(centre)
        .child(controls_column(ui, fs))
        .child(drop_panel(ui, fs));
    w::column(ui)
        .grow(1.0)
        .fill_width()
        .layout(|l| l.min_height = Length::Px(0.0))
        .style(StylePatch::new().background(ink::bg()))
        .child(stage::trust_strip_bare(ui, fs, show_safety))
        .child(middle)
        .child(control_shelf(ui, fs).padding(Insets::symmetric(unit, unit * 2.0)))
}

/// Keeps nothing but a zero-width spot in the row (the controls live on the bottom shelf).
fn controls_column(ui: &Ui, _fs: &Fs) -> El {
    ui.el("terrarium_gap").width(0.0)
}

// ----- The shelf of spaces and friends -----

fn shelf(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let places = stage::places(fs);
    let now = stage::now(fs);
    let title = w::heading(ui, 2, move || now.with(|n| n.as_ref().map(|n| n.title.clone()).unwrap_or_default()));
    let sign = ui
        .el("terrarium_sign")
        .padding(Insets::symmetric(unit * 2.0, unit * 3.0))
        .style(StylePatch::new().background(ink::tag()).radius(8.0))
        .child(title);
    let (u, f) = (ui.clone(), fs.clone());
    let key = Memo::new(move || places.get());
    let planks = kit::rebuild(w::column(ui).fill_width(), key, move |ps: &Vec<Place>| {
        let mut col = w::column(&u).fill_width().gap(0.0);
        for pair in ps.chunks(2) {
            let mut row = w::row(&u).fill_width().justify(Justify::Center).gap(unit * 2.0).padding(Insets::symmetric(unit * 2.0, unit));
            for p in pair {
                row = row.child(place_jar(&u, &f, p));
            }
            // The plank they stand on.
            let plank = w::canvas(&u, |cx| draw_plank(cx, Rect::from_origin_size(Point::ZERO, cx.size))).fill_width().height(14.0);
            col = col.child(row).child(plank);
        }
        if ps.is_empty() {
            col = col.child(w::text(&u, t("No other hubs yet")).variant("muted"));
        }
        col
    });
    let caption = w::text(ui, t("Hubs and friends")).variant("caption");
    w::column(ui)
        .width(212.0)
        .layout(|l| l.shrink = 0.0)
        .gap(unit * 2.0)
        .padding(Insets::all(unit * 2.0))
        .style(StylePatch::new().background(c("#0f1915")))
        .paint(|cx| {
            // The cupboard's back: dark boards.
            let r = Rect::from_origin_size(Point::ZERO, cx.size);
            let img = boards();
            art::draw(cx, &img, r, false);
            pen::rect(cx, Rect::new(r.max.x - 3.0, 0.0, r.max.x, r.max.y), 0.0, remedy_ui::paint::Brush::Solid(c("#2a1b10")));
        })
        .child(sign)
        .child(caption)
        .child(w::scroll(ui).child(planks))
}

fn boards() -> remedy_ui::paint::Image {
    tex::make("terrarium-boards", 120, 360, |x, y| {
        let plank = (x * 3.0).floor();
        let g = tex::fbm(7 + plank as u32, x * 6.0, y * 40.0, 4);
        let seam = ((x * 3.0).fract() < 0.03) as u8 as f32;
        let base = mix(c("#16100b"), c("#2a1c12"), g * 0.9);
        let v = 1.0 - 0.35 * ((x - 0.5).abs() * 1.4);
        let col = mix(base, c("#0b0805"), seam * 0.8);
        Color::new(col.r * v, col.g * v, col.b * v, 1.0)
    })
}

fn draw_plank(cx: &mut PaintCx<'_>, r: Rect) {
    if art::nine(cx, ID, "shelf-plank", 8, r) {
        return;
    }
    let img = tex::make("terrarium-plank", 240, 16, |x, y| {
        let g = tex::fbm(3, x * 30.0, y * 2.0, 4);
        let base = mix(c("#5a3a24"), c("#8a5c3a"), g);
        let top = if y < 0.2 { 0.25 } else { 0.0 };
        let bottom = if y > 0.75 { 0.45 } else { 0.0 };
        mix(mix(base, c("#c08a5c"), top), c("#21140b"), bottom)
    });
    art::draw(cx, &img, r, false);
}

fn place_jar(ui: &Ui, fs: &Fs, p: &Place) -> El {
    let unit = ui.theme().spacing.unit;
    let seed = hash(&p.name);
    let (here, friend) = (p.here, p.friend);
    let initials: String = p.name.split_whitespace().filter_map(|w| w.chars().next()).take(2).collect::<String>().to_uppercase();
    let pic = w::canvas(ui, move |cx| {
        let r = Rect::from_origin_size(Point::ZERO, cx.size);
        let slot = if friend { "shelf-jar-friend" } else { "shelf-jar" };
        if !art::slot(cx, ID, slot, r) {
            cx.cached(seed ^ u64::from(here) << 1 ^ u64::from(friend) << 2 ^ 0x7e11, |cx| {
                small_jar(cx, r, seed, if here { 1.0 } else { 0.0 }, if friend { Content::Heart } else { Content::Garden(seed) })
            });
        }
        // The label stuck on the glass.
        let lr = Rect::new(r.min.x + r.width() * 0.24, r.min.y + r.height() * 0.5, r.max.x - r.width() * 0.24, r.min.y + r.height() * 0.68);
        pen::rect(cx, lr, 3.0, remedy_ui::paint::Brush::Solid(c("#efe3c4").with_alpha(0.92)));
        cx.text(&initials, lr.center(), Vec2::new(0.5, 0.5), TextPaint { size: 13.0, weight: 800.0, color: c("#2a1a0e"), mono: false });
    })
    .width(74.0)
    .height(88.0);
    let mut name = p.name.clone();
    if friend {
        name = tf!("{} (friend)", name);
    }
    let label = if here { tf!("{}, you are here", name) } else { name.clone() };
    let caption = w::text(ui, kit::short(&p.name, 14)).variant("small").nowrap();
    let body = w::column(ui).align(Align::Center).gap(unit * 0.5).child(pic).child(caption);
    let (f, p2) = (fs.clone(), p.clone());
    let el = kit::press(body.width(88.0), move || label.clone(), move || stage::go_to(&f, &p2));
    w::tooltip(&el, name);
    el
}

#[derive(Clone, Copy)]
enum Content {
    /// A little garden of moss and sprouts, varied by the seed.
    Garden(u64),
    /// A friend: a heart-leaved sprout.
    Heart,
    /// A control's own picture.
    Icon(Icon),
}

#[derive(Clone, Copy, PartialEq)]
enum Icon {
    Mic,
    Deafen,
    Ptt,
    Vad,
    Open,
    Hold,
    Share,
}

/// A small jar of `r` with a lid, glass, moss and `what` inside; `lit` from 0 to 1 lights it
/// from inside.
fn small_jar(cx: &mut PaintCx<'_>, r: Rect, seed: u64, lit: f32, what: Content) {
    let s = r.width() / 74.0;
    let lid = Rect::new(r.min.x + 12.0 * s, r.min.y + 2.0 * s, r.max.x - 12.0 * s, r.min.y + 13.0 * s);
    let body = Rect::new(r.min.x + 4.0 * s, r.min.y + 13.0 * s, r.max.x - 4.0 * s, r.max.y - 2.0 * s);
    // Shadow on the plank.
    pen::fill(cx, pen::ellipse(Point::new(r.center().x, r.max.y - 1.0), body.width() * 0.52, 4.0 * s), pen::radial(Point::new(r.center().x, r.max.y - 1.0), body.width() * 0.52, &[(0.0, Color::BLACK.with_alpha(0.55)), (1.0, Color::BLACK.with_alpha(0.0))]));
    let shape = jar_path(body, s);
    // The inside: dark green air, then the light when lit.
    pen::fill(cx, shape.clone(), pen::linear(body.min, Point::new(body.min.x, body.max.y), &[(0.0, c("#20372d").with_alpha(0.55)), (1.0, c("#0c1712").with_alpha(0.85))]));
    if lit > 0.0 {
        pen::glow(cx, Point::new(body.center().x, body.center().y + 6.0 * s), body.width() * 0.75, ink::glow().with_alpha(0.55 * lit));
    }
    cx.list.push_clip(Rect::new(body.min.x + 2.0, body.min.y, body.max.x - 2.0, body.max.y - 2.0), remedy_ui::core::CornerRadii::all(10.0 * s));
    // Soil and moss.
    let soil_top = body.max.y - body.height() * 0.3;
    pen::rect(cx, Rect::new(body.min.x, soil_top, body.max.x, body.max.y), 0.0, pen::linear(Point::new(0.0, soil_top), Point::new(0.0, body.max.y), &[(0.0, c("#4a3222")), (1.0, c("#21140b"))]));
    let mut moss = Vec::new();
    for i in 0..=10 {
        let x = body.min.x + body.width() * i as f32 / 10.0;
        moss.push(Point::new(x, soil_top - 2.0 * s - noise(seed, i) * 4.0 * s));
    }
    moss.push(Point::new(body.max.x, soil_top + 5.0 * s));
    moss.push(Point::new(body.min.x, soil_top + 5.0 * s));
    pen::fill(cx, pen::poly(&moss, true), pen::linear(Point::new(0.0, soil_top - 6.0 * s), Point::new(0.0, soil_top + 5.0 * s), &[(0.0, c("#6fbf5a")), (1.0, c("#2f6b33"))]));
    for i in 0..5 {
        let x = body.min.x + 6.0 * s + noise(seed, 40 + i) * (body.width() - 12.0 * s);
        pen::circle(cx, Point::new(x, soil_top + 6.0 * s + noise(seed, 50 + i) * 6.0 * s), 1.6 * s, c("#7b6a58"));
    }
    let base = Point::new(body.center().x, soil_top - 2.0 * s);
    match what {
        Content::Garden(seed) => mini_garden(cx, base, s, seed),
        Content::Heart => {
            pen::stroke(cx, pen::smooth(&[base, Point::new(base.x - 2.0 * s, base.y - 12.0 * s), Point::new(base.x, base.y - 20.0 * s)], false), 2.0 * s, c("#4c9a45"));
            heart(cx, Point::new(base.x - 7.0 * s, base.y - 22.0 * s), 6.5 * s, c("#e9667a"));
            heart(cx, Point::new(base.x + 6.0 * s, base.y - 18.0 * s), 5.0 * s, c("#f08a9a"));
        }
        Content::Icon(i) => icon(cx, i, base, s, lit),
    }
    cx.list.pop_clip();
    glass(cx, body, s, lit);
    // The lid.
    pen::rect(cx, lid, 3.0 * s, pen::linear(lid.min, Point::new(lid.min.x, lid.max.y), &[(0.0, c("#58625c")), (0.5, c("#2b3330")), (1.0, c("#1a1f1d"))]));
    for k in 1..4 {
        let y = lid.min.y + lid.height() * k as f32 / 4.0;
        pen::stroke(cx, pen::poly(&[Point::new(lid.min.x + 2.0, y), Point::new(lid.max.x - 2.0, y)], false), 0.8, Color::BLACK.with_alpha(0.35));
    }
    pen::stroke(cx, pen::poly(&[Point::new(lid.min.x + 3.0, lid.min.y + 1.5), Point::new(lid.max.x - 3.0, lid.min.y + 1.5)], false), 1.0, Color::WHITE.with_alpha(0.35));
    if lit > 0.0 {
        pen::rect(cx, Rect::new(lid.min.x + 4.0, lid.max.y - 2.0, lid.max.x - 4.0, lid.max.y), 1.0, remedy_ui::paint::Brush::Solid(ink::glow().with_alpha(0.8 * lit)));
    }
}

/// A jar's glass outline: shoulders up to the neck.
fn jar_path(b: Rect, s: f32) -> Path {
    let sh = 8.0 * s;
    let rad = 10.0 * s;
    let neck = b.width() * 0.16;
    let mut p = Path::new();
    p.move_to(Point::new(b.min.x + neck, b.min.y));
    p.cubic_to(Point::new(b.min.x + 2.0 * s, b.min.y), Point::new(b.min.x, b.min.y + sh * 0.4), Point::new(b.min.x, b.min.y + sh));
    p.line_to(Point::new(b.min.x, b.max.y - rad));
    p.cubic_to(Point::new(b.min.x, b.max.y), Point::new(b.min.x + rad * 0.3, b.max.y), Point::new(b.min.x + rad, b.max.y));
    p.line_to(Point::new(b.max.x - rad, b.max.y));
    p.cubic_to(Point::new(b.max.x - rad * 0.3, b.max.y), Point::new(b.max.x, b.max.y), Point::new(b.max.x, b.max.y - rad));
    p.line_to(Point::new(b.max.x, b.min.y + sh));
    p.cubic_to(Point::new(b.max.x, b.min.y + sh * 0.4), Point::new(b.max.x - 2.0 * s, b.min.y), Point::new(b.max.x - neck, b.min.y));
    p.close();
    p
}

/// Reflections and rim light over a jar's body.
fn glass(cx: &mut PaintCx<'_>, b: Rect, s: f32, lit: f32) {
    let shape = jar_path(b, s);
    pen::stroke(cx, shape, 1.6 * s, ink::glass().with_alpha(0.42 + 0.2 * lit));
    // A tall reflection on the left, a thin one on the right, a glint at the shoulder.
    let l = Rect::new(b.min.x + b.width() * 0.1, b.min.y + b.height() * 0.14, b.min.x + b.width() * 0.2, b.max.y - b.height() * 0.12);
    pen::rect(cx, l, l.width() / 2.0, pen::linear(l.min, Point::new(l.max.x, l.min.y), &[(0.0, Color::WHITE.with_alpha(0.32)), (1.0, Color::WHITE.with_alpha(0.04))]));
    let r = Rect::new(b.max.x - b.width() * 0.12, b.min.y + b.height() * 0.2, b.max.x - b.width() * 0.08, b.min.y + b.height() * 0.62);
    pen::rect(cx, r, r.width() / 2.0, remedy_ui::paint::Brush::Solid(Color::WHITE.with_alpha(0.16)));
    pen::circle(cx, Point::new(b.min.x + b.width() * 0.22, b.min.y + b.height() * 0.08), 1.6 * s, Color::WHITE.with_alpha(0.7));
}

fn heart(cx: &mut PaintCx<'_>, at: Point, r: f32, col: Color) {
    let mut p = Path::new();
    p.move_to(Point::new(at.x, at.y + r * 0.9));
    p.cubic_to(Point::new(at.x - r * 1.4, at.y), Point::new(at.x - r * 0.8, at.y - r * 1.1), Point::new(at.x, at.y - r * 0.35));
    p.cubic_to(Point::new(at.x + r * 0.8, at.y - r * 1.1), Point::new(at.x + r * 1.4, at.y), Point::new(at.x, at.y + r * 0.9));
    p.close();
    pen::fill(cx, p, pen::radial(Point::new(at.x - r * 0.3, at.y - r * 0.3), r * 1.6, &[(0.0, mix(col, Color::WHITE, 0.35)), (1.0, col)]));
}

fn mini_garden(cx: &mut PaintCx<'_>, base: Point, s: f32, seed: u64) {
    match seed % 3 {
        0 => {
            // A pair of toadstools.
            mushroom(cx, Point::new(base.x - 6.0 * s, base.y), 0.42 * s, cap_colour(seed), 0.0, seed);
            mushroom(cx, Point::new(base.x + 9.0 * s, base.y + 1.0), 0.28 * s, cap_colour(seed + 1), 0.0, seed + 3);
        }
        1 => {
            // A sprout of round leaves.
            sprout(cx, base, 0.5 * s, seed, 0.0);
        }
        _ => {
            // Purple moss balls.
            for (dx, r) in [(-8.0, 7.0), (5.0, 9.0), (13.0, 5.0)] {
                let at = Point::new(base.x + dx * s, base.y - r * s * 0.6);
                pen::fill(cx, Path::circle(at, r * s), pen::radial(Point::new(at.x - r * s * 0.3, at.y - r * s * 0.4), r * s * 1.4, &[(0.0, c("#b98ae8")), (1.0, c("#5c3a8c"))]));
                for k in 0..6 {
                    let a = noise(seed, k + (dx as u64)) * TAU;
                    pen::circle(cx, kit::on_circle(at, r * s * 0.6, a), 0.9 * s, c("#d8bff5").with_alpha(0.7));
                }
            }
        }
    }
}

fn cap_colour(seed: u64) -> Color {
    [c("#d0532f"), c("#e08a2e"), c("#a35bd6"), c("#d2a032"), c("#c43d4f")][(seed % 5) as usize]
}

/// A mushroom standing on `base`, `k` times its full size (a cap 100 wide); `glow` lights
/// the gills from below.
fn mushroom(cx: &mut PaintCx<'_>, base: Point, k: f32, cap: Color, glow: f32, seed: u64) {
    let cap_w = 100.0 * k;
    let stem_h = 70.0 * k;
    let stem_w = 24.0 * k;
    let cap_y = base.y - stem_h;
    // Stem: tapered, curved a little, creamy with a shaded side.
    let lean = (noise(seed, 1) - 0.5) * 10.0 * k;
    let mut st = Path::new();
    st.move_to(Point::new(base.x - stem_w * 0.62, base.y));
    st.cubic_to(Point::new(base.x - stem_w * 0.5, base.y - stem_h * 0.5), Point::new(base.x - stem_w * 0.42 + lean, cap_y + stem_h * 0.2), Point::new(base.x - stem_w * 0.36 + lean, cap_y));
    st.line_to(Point::new(base.x + stem_w * 0.36 + lean, cap_y));
    st.cubic_to(Point::new(base.x + stem_w * 0.42 + lean, cap_y + stem_h * 0.2), Point::new(base.x + stem_w * 0.5, base.y - stem_h * 0.5), Point::new(base.x + stem_w * 0.62, base.y));
    st.close();
    pen::fill(cx, st, pen::linear(Point::new(base.x - stem_w * 0.6, 0.0), Point::new(base.x + stem_w * 0.6, 0.0), &[(0.0, c("#fbf1dc")), (0.55, c("#e9d6b4")), (1.0, c("#a88e6a"))]));
    // A ring on the stem.
    pen::fill(cx, pen::ellipse(Point::new(base.x + lean * 0.6, cap_y + stem_h * 0.32), stem_w * 0.58, 3.5 * k.max(0.3)), pen::linear(Point::new(0.0, cap_y + stem_h * 0.28), Point::new(0.0, cap_y + stem_h * 0.38), &[(0.0, c("#f6ead2")), (1.0, c("#b49a76"))]));
    // Gills: the cap's dark underside with fine lines out from the stem.
    let gc = Point::new(base.x + lean, cap_y + 2.0 * k);
    pen::fill(cx, pen::ellipse(gc, cap_w * 0.47, 9.0 * k), pen::radial(gc, cap_w * 0.47, &[(0.0, mix(c("#5b3a26"), ink::glow(), glow * 0.6)), (1.0, c("#2a1a10"))]));
    for i in 0..18 {
        let a = PI * i as f32 / 17.0;
        let p1 = Point::new(gc.x + a.cos() * stem_w * 0.4, gc.y + a.sin() * 2.0 * k);
        let p2 = Point::new(gc.x + a.cos() * cap_w * 0.45, gc.y + a.sin() * 8.0 * k);
        pen::stroke(cx, pen::poly(&[p1, p2], false), (0.7 * k * 2.0).max(0.4), c("#7b5a40").with_alpha(0.7));
    }
    if glow > 0.0 {
        pen::glow(cx, Point::new(gc.x, gc.y + 6.0 * k), cap_w * 0.6, ink::glow().with_alpha(0.45 * glow));
    }
    // Cap: a dome with light from the top left, a dark rim, white spots.
    let top = Point::new(gc.x, cap_y - 46.0 * k);
    let mut cp = Path::new();
    cp.move_to(Point::new(gc.x - cap_w * 0.5, gc.y + 1.0 * k));
    cp.cubic_to(Point::new(gc.x - cap_w * 0.56, cap_y - 24.0 * k), Point::new(gc.x - cap_w * 0.3, top.y), top);
    cp.cubic_to(Point::new(gc.x + cap_w * 0.3, top.y), Point::new(gc.x + cap_w * 0.56, cap_y - 24.0 * k), Point::new(gc.x + cap_w * 0.5, gc.y + 1.0 * k));
    cp.cubic_to(Point::new(gc.x + cap_w * 0.3, gc.y - 6.0 * k), Point::new(gc.x - cap_w * 0.3, gc.y - 6.0 * k), Point::new(gc.x - cap_w * 0.5, gc.y + 1.0 * k));
    cp.close();
    let light = Point::new(gc.x - cap_w * 0.18, top.y + 12.0 * k);
    pen::fill(cx, cp.clone(), pen::radial(light, cap_w * 0.8, &[(0.0, mix(cap, Color::WHITE, 0.32)), (0.45, cap), (1.0, mix(cap, Color::BLACK, 0.55))]));
    pen::stroke(cx, cp, (1.2 * k * 2.0).max(0.6), mix(cap, Color::BLACK, 0.6).with_alpha(0.6));
    let spots = [(-0.22, -0.55, 7.0), (0.12, -0.72, 5.5), (0.3, -0.42, 6.5), (-0.36, -0.25, 4.5), (0.02, -0.35, 4.0), (0.4, -0.18, 3.5)];
    for (i, (dx, dy, r)) in spots.iter().enumerate() {
        if noise(seed, 20 + i as u64) < 0.18 {
            continue;
        }
        let at = Point::new(gc.x + dx * cap_w, gc.y + dy * 60.0 * k);
        let rr = r * k;
        pen::fill(cx, pen::ellipse(at, rr * 1.15, rr * 0.8), pen::radial(Point::new(at.x - rr * 0.3, at.y - rr * 0.3), rr * 1.4, &[(0.0, c("#fffaf0")), (1.0, c("#e6d8c2"))]));
    }
    // Rim highlight on the top left.
    let mut hl = Path::new();
    hl.move_to(Point::new(gc.x - cap_w * 0.38, cap_y - 16.0 * k));
    hl.cubic_to(Point::new(gc.x - cap_w * 0.34, top.y + 6.0 * k), Point::new(gc.x - cap_w * 0.14, top.y + 2.0 * k), Point::new(gc.x - cap_w * 0.02, top.y + 3.0 * k));
    pen::stroke(cx, hl, (2.4 * k * 2.0).max(0.8), Color::WHITE.with_alpha(0.28));
}

/// A leafy sprout (text rooms): a curved stem with paired round leaves and veins.
fn sprout(cx: &mut PaintCx<'_>, base: Point, k: f32, seed: u64, bloom: f32) {
    let h = 110.0 * k;
    let sway = (noise(seed, 3) - 0.5) * 16.0 * k;
    let tip = Point::new(base.x + sway, base.y - h);
    let stem = [base, Point::new(base.x - sway * 0.3, base.y - h * 0.4), Point::new(base.x + sway * 0.6, base.y - h * 0.75), tip];
    pen::stroke(cx, pen::smooth(&stem, false), (4.0 * k).max(1.0), c("#3f8a3a"));
    let pairs = 3 + (seed % 2) as usize;
    for i in 0..pairs {
        let f = 0.25 + 0.7 * i as f32 / pairs as f32;
        let at = Point::new(base.x + sway * f * 0.8, base.y - h * f);
        let len = (46.0 - 8.0 * i as f32) * k;
        for side in [-1.0f32, 1.0] {
            let lift = 0.5 + 0.1 * i as f32;
            let tipp = Point::new(at.x + side * len, at.y - len * lift);
            let lf = pen::leaf(at, tipp, len * 0.55);
            pen::fill(cx, lf, pen::linear(at, tipp, &[(0.0, c("#2f7a34")), (0.6, c("#5cbf4f")), (1.0, c("#8be06a"))]));
            pen::stroke(cx, pen::poly(&[at, Point::new(at.x + (tipp.x - at.x) * 0.85, at.y + (tipp.y - at.y) * 0.85)], false), (1.0 * k).max(0.4), c("#c4f2a0").with_alpha(0.55));
        }
    }
    // Top leaves.
    pen::fill(cx, pen::leaf(tip, Point::new(tip.x - 20.0 * k, tip.y - 26.0 * k), 16.0 * k), pen::linear(tip, Point::new(tip.x, tip.y - 26.0 * k), &[(0.0, c("#3e9a40")), (1.0, c("#a5ec7a"))]));
    pen::fill(cx, pen::leaf(tip, Point::new(tip.x + 22.0 * k, tip.y - 22.0 * k), 15.0 * k), pen::linear(tip, Point::new(tip.x, tip.y - 22.0 * k), &[(0.0, c("#3e9a40")), (1.0, c("#9ae670"))]));
    if bloom > 0.0 {
        flower(cx, Point::new(tip.x, tip.y - 8.0 * k), 13.0 * k, bloom, seed);
    }
}

/// A fern: fronds of small leaflets arching out.
fn fern(cx: &mut PaintCx<'_>, base: Point, k: f32, seed: u64, bloom: f32) {
    let fronds = [(-0.95, 0.85), (-0.5, 1.0), (0.0, 1.1), (0.5, 1.0), (0.95, 0.85)];
    for (i, (dir, len)) in fronds.iter().enumerate() {
        let l = 105.0 * k * len;
        let end = Point::new(base.x + dir * l * 0.75, base.y - l * (1.0 - dir.abs() * 0.45));
        let mid = Point::new(base.x + dir * l * 0.2, base.y - l * 0.8);
        let spine = [base, mid, end];
        pen::stroke(cx, pen::smooth(&spine, false), (2.2 * k).max(0.6), c("#2f6f30"));
        let n = 9;
        for j in 1..n {
            let f = j as f32 / n as f32;
            let p = bez(base, mid, end, f);
            let q = bez(base, mid, end, (f + 0.02).min(1.0));
            let (dx, dy) = (q.x - p.x, q.y - p.y);
            let d = (dx * dx + dy * dy).sqrt().max(0.001);
            let (nx, ny) = (-dy / d, dx / d);
            let ll = 15.0 * k * (1.0 - f * 0.7);
            for side in [-1.0f32, 1.0] {
                let tip = Point::new(p.x + nx * ll * side + dx / d * ll * 0.5, p.y + ny * ll * side + dy / d * ll * 0.5);
                let shade = 0.3 + 0.5 * noise(seed, (i * 40 + j * 2) as u64);
                pen::solid(cx, pen::leaf(p, tip, ll * 0.5), mix(c("#3f9a3c"), c("#9be37a"), shade));
            }
        }
    }
    if bloom > 0.0 {
        flower(cx, Point::new(base.x + 4.0 * k, base.y - 96.0 * k), 12.0 * k, bloom, seed);
    }
}

fn bez(a: Point, b: Point, c: Point, t: f32) -> Point {
    let u = 1.0 - t;
    Point::new(u * u * a.x + 2.0 * u * t * b.x + t * t * c.x, u * u * a.y + 2.0 * u * t * b.y + t * t * c.y)
}

/// A glowing flower (unread messages): petals round a bright heart.
fn flower(cx: &mut PaintCx<'_>, at: Point, r: f32, bloom: f32, seed: u64) {
    pen::glow(cx, at, r * 3.0, c("#ffd36e").with_alpha(0.45 * bloom));
    let petal = [c("#ff9fc4"), c("#ffd36e"), c("#c9a2ff")][(seed % 3) as usize];
    for i in 0..6 {
        let a = TAU * i as f32 / 6.0 + 0.3;
        let tip = kit::on_circle(at, r * 1.25, a);
        pen::fill(cx, pen::leaf(at, tip, r * 0.9), pen::linear(at, tip, &[(0.0, mix(petal, Color::WHITE, 0.5)), (1.0, petal)]));
    }
    pen::fill(cx, Path::circle(at, r * 0.38), pen::radial(at, r * 0.4, &[(0.0, c("#fff6c8")), (1.0, c("#e7a43a"))]));
}

/// A succulent rosette.
fn rosette(cx: &mut PaintCx<'_>, base: Point, k: f32, seed: u64, bloom: f32) {
    let centre = Point::new(base.x, base.y - 26.0 * k);
    for ring in (0..3).rev() {
        let n = 7 + ring * 2;
        let len = (24.0 + ring as f32 * 14.0) * k;
        for i in 0..n {
            let a = -PI * (0.05 + 0.9 * i as f32 / (n - 1) as f32) + (noise(seed, (ring * 20 + i) as u64) - 0.5) * 0.15;
            let tip = Point::new(centre.x + a.cos() * len, centre.y + a.sin() * len * 0.9);
            let shade = ring as f32 / 3.0;
            pen::fill(cx, pen::leaf(centre, tip, len * 0.42), pen::linear(centre, tip, &[(0.0, mix(c("#5e9f7a"), c("#2d5e48"), shade)), (1.0, mix(c("#b4e3c5"), c("#7fb79a"), shade))]));
        }
    }
    if bloom > 0.0 {
        flower(cx, Point::new(centre.x, centre.y - 34.0 * k), 11.0 * k, bloom, seed);
    }
}

/// A control jar's own picture.
fn icon(cx: &mut PaintCx<'_>, i: Icon, base: Point, s: f32, lit: f32) {
    let on = lit > 0.0;
    match i {
        Icon::Mic => {
            // Fireflies over a microphone-shaped sprout.
            let head = Rect::new(base.x - 6.0 * s, base.y - 30.0 * s, base.x + 6.0 * s, base.y - 12.0 * s);
            pen::rect(cx, head, 6.0 * s, pen::linear(head.min, Point::new(head.max.x, head.min.y), &[(0.0, c("#c7f1d4")), (1.0, c("#5aa275"))]));
            for k in 0..3 {
                let y = head.min.y + 4.0 * s + k as f32 * 4.0 * s;
                pen::stroke(cx, pen::poly(&[Point::new(head.min.x + 2.0 * s, y), Point::new(head.max.x - 2.0 * s, y)], false), 0.8 * s, c("#2f5c41"));
            }
            let mut cup = Path::new();
            cup.move_to(Point::new(base.x - 9.0 * s, base.y - 20.0 * s));
            cup.cubic_to(Point::new(base.x - 9.0 * s, base.y - 8.0 * s), Point::new(base.x + 9.0 * s, base.y - 8.0 * s), Point::new(base.x + 9.0 * s, base.y - 20.0 * s));
            pen::stroke(cx, cup, 1.6 * s, c("#8fd3a5"));
            pen::stroke(cx, pen::poly(&[Point::new(base.x, base.y - 10.0 * s), Point::new(base.x, base.y)], false), 1.6 * s, c("#8fd3a5"));
            if !on {
                pen::stroke(cx, pen::poly(&[Point::new(base.x - 12.0 * s, base.y - 32.0 * s), Point::new(base.x + 12.0 * s, base.y - 4.0 * s)], false), 2.2 * s, c("#ff8a78"));
            }
        }
        Icon::Deafen => {
            // A snail curled in its shell: not listening.
            let at = Point::new(base.x + 2.0 * s, base.y - 12.0 * s);
            pen::fill(cx, Path::circle(at, 10.0 * s), pen::radial(Point::new(at.x - 3.0 * s, at.y - 3.0 * s), 12.0 * s, &[(0.0, c("#f0c27a")), (1.0, c("#8a5a2a"))]));
            let mut sp = Vec::new();
            for k in 0..30 {
                let f = k as f32 / 29.0;
                sp.push(kit::on_circle(at, 9.0 * s * (1.0 - f * 0.9), f * TAU * 1.6));
            }
            pen::stroke(cx, pen::smooth(&sp, false), 1.2 * s, c("#5a3a18"));
            pen::fill(cx, pen::ellipse(Point::new(base.x - 6.0 * s, base.y - 2.0 * s), 12.0 * s, 3.5 * s), pen::linear(Point::new(0.0, base.y - 5.0 * s), Point::new(0.0, base.y), &[(0.0, c("#c9d6a8")), (1.0, c("#7d8a5c"))]));
        }
        Icon::Ptt => mushroom(cx, base, 0.24 * s, c("#e08a2e"), lit, 11),
        Icon::Vad => {
            sprout(cx, base, 0.26 * s, 4, 0.0);
            for k in 1..3 {
                let r = 6.0 * s * k as f32;
                let mut a = Path::new();
                a.move_to(kit::on_circle(Point::new(base.x + 6.0 * s, base.y - 22.0 * s), r, -0.6));
                a.quad_to(kit::on_circle(Point::new(base.x + 6.0 * s, base.y - 22.0 * s), r * 1.1, 0.0), kit::on_circle(Point::new(base.x + 6.0 * s, base.y - 22.0 * s), r, 0.6));
                pen::stroke(cx, a, 1.2 * s, ink::glow().with_alpha(0.8));
            }
        }
        Icon::Open => flower(cx, Point::new(base.x, base.y - 18.0 * s), 9.0 * s, if on { 1.0 } else { 0.4 }, 0),
        Icon::Hold => mushroom(cx, base, 0.32 * s, c("#c43d4f"), lit, 5),
        Icon::Share => {
            // A little screen with a leaf on it.
            let r = Rect::new(base.x - 14.0 * s, base.y - 28.0 * s, base.x + 14.0 * s, base.y - 8.0 * s);
            pen::rect(cx, r, 3.0 * s, pen::linear(r.min, r.max, &[(0.0, c("#9fe3c0")), (1.0, c("#2f7a5a"))]));
            pen::stroke(cx, pen::poly(&[Point::new(base.x, base.y - 8.0 * s), Point::new(base.x, base.y)], false), 2.0 * s, c("#6b4a30"));
        }
    }
    if on {
        fireflies(cx, base, s);
    }
}

/// Fireflies over a lit jar (still: they sit where the seed puts them).
fn fireflies(cx: &mut PaintCx<'_>, base: Point, s: f32) {
    for k in 0..4u64 {
        let a = k as f32 * 1.7;
        let p = Point::new(base.x + (a.sin() * 14.0 + (k as f32 - 1.5) * 4.0) * s, base.y - (24.0 + (a * 1.3).cos() * 8.0 + k as f32 * 3.0) * s);
        pen::glow(cx, p, 4.0 * s, c("#d9ff8a").with_alpha(0.9));
    }
}

// ----- The jar in front: the space you are in -----

/// The jar's design size.
const DESIGN: Size = Size { width: 1000.0, height: 640.0 };
const BODY: Rect = Rect { min: Point { x: 170.0, y: 150.0 }, max: Point { x: 830.0, y: 612.0 } };
const SOIL: f32 = 498.0;
/// The plate on the lid that says the jar is sealed.
const PLATE: Rect = Rect { min: Point { x: 336.0, y: 64.0 }, max: Point { x: 664.0, y: 110.0 } };

/// What the jar shows, compared as a whole: it is built again when this changes.
#[derive(Clone, Debug, PartialEq)]
struct Shape {
    rooms: Vec<(u32, String, bool, bool, u32, Vec<u32>)>,
    idle: Vec<u32>,
}

fn jar(ui: &Ui, fs: &Fs, show_safety: Signal<bool>) -> El {
    let rooms = stage::rooms(fs);
    let people = stage::people(fs);
    let key = Memo::new(move || {
        let rs = rooms.get();
        let ps = people.get();
        Shape {
            rooms: rs.iter().map(|r| (r.id, r.name.clone(), r.voice, r.here, r.unread.min(99), r.people.clone())).collect(),
            idle: ps.iter().filter(|p| p.room.is_none()).map(|p| p.leaf).collect(),
        }
    });
    let (u, f) = (ui.clone(), fs.clone());
    let holder = w::column(ui).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0));
    let holder = holder.paint(|cx| {
        // The wall fills what the jar's stage leaves on either side.
        let r = Rect::from_origin_size(Point::ZERO, cx.size);
        art::draw(cx, &wall(), r, false);
    });
    kit::rebuild(holder, key, move |shape| jar_scene(&u, &f, shape, rooms, people, show_safety))
}

fn wall() -> remedy_ui::paint::Image {
    tex::make("terrarium-wall", 400, 256, |x, y| {
        let g = tex::fbm(11, x * 5.0, y * 3.0, 5);
        let grain = tex::fbm(12, x * 60.0, y * 4.0, 3);
        let base = mix(c("#0b1210"), c("#1a2620"), g * 0.8 + grain * 0.2);
        // Light from behind the jar.
        let d = ((x - 0.5) * 1.6).hypot((y - 0.45) * 1.2);
        let light = (1.0 - d).max(0.0).powf(2.0);
        mix(base, c("#2b4a3a"), light * 0.55)
    })
}

fn jar_scene(ui: &Ui, fs: &Fs, shape: &Shape, rooms: Memo<Vec<Room>>, people: Memo<Vec<Person>>, show_safety: Signal<bool>) -> El {
    let mut sc = scene(ui, t("The hub's jar"), DESIGN, SceneOptions::default().fit(Fit::Contain)).layer(Layer::paint(back_art));
    // Where each room grows: one row at the front for a few, otherwise back and front in
    // turn along the jar, so neighbours stand at different depths and their tags never meet.
    let n = shape.rooms.len();
    let shown = if n > 10 { 9 } else { n };
    let spots = room_spots(shown);
    let mut seats = Vec::new();
    // The back row first, so the front row stands in front of it.
    let mut order: Vec<usize> = (0..shown).collect();
    order.sort_by_key(|i| spots[*i].1 as i32);
    for i in order {
        let r = &shape.rooms[i];
        let (x, base, k) = spots[i];
        let (wd, ht) = (124.0 * k, 168.0 * k);
        let room = remedy_ui::reactive::untrack(|| rooms.with(|v| v.iter().find(|x| x.id == r.0).cloned()));
        let Some(room) = room else { continue };
        sc = sc.place_at(Anchor::rect(x - wd / 2.0, base - ht, wd, ht), room_plant(ui, fs, &room, rooms));
        if room.voice {
            seats.push((x, base, k, r.5.clone()));
        }
    }
    // People in a row at their room's mushroom, over every plant so each can be reached,
    // in no more than the room's own lane so neighbouring rooms' people never pile up.
    let lane = if n <= 3 { 576.0 / n.max(1) as f32 } else { 2.0 * 576.0 / n as f32 } * 0.92;
    for (x, base, k, occ) in seats {
        let max = 4;
        let m = occ.len().min(max);
        let seated = if occ.len() > max { max - 1 } else { max };
        let cw = (lane / m.max(1) as f32).min(60.0 * k);
        let ch = cw * 55.0 / 60.0;
        let xs: Vec<f32> = (0..m).map(|j| x + (j as f32 - (m as f32 - 1.0) / 2.0) * cw).collect();
        // The row stays inside the glass: by a wall it moves in, all together.
        let (lo, hi) = (BODY.min.x + 34.0 + cw / 2.0, BODY.max.x - 34.0 - cw / 2.0);
        let (min, max_x) = xs.iter().fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
        let shift = if min < lo { lo - min } else if max_x > hi { hi - max_x } else { 0.0 };
        for (j, leaf) in occ.iter().take(seated).enumerate() {
            let cxp = xs[j] + shift;
            // Every other one's name sits a line higher, so side-by-side talkers' names never touch.
            sc = sc.place_at(Anchor::rect(cxp - cw / 2.0, base - ch + 4.0 * k, cw, ch), creature(ui, fs, people, *leaf, j % 2 == 1));
        }
        if occ.len() > max {
            let more = occ.len() - (max - 1);
            sc = sc.place_at(Anchor::point(xs[max - 1] + shift, base - ch * 0.4), pebble(ui, fs, people, occ[max - 1..].to_vec(), more));
        }
    }
    sc = sc.place_at(Anchor::rect(PLATE.min.x, PLATE.min.y, PLATE.width(), PLATE.height()), lid_plate(ui, fs, show_safety));
    sc = sc.place_at(Anchor::rect(18.0, 540.0, 140.0, 66.0), mic_sign(ui, fs));
    if n > shown {
        let rest: Vec<u32> = shape.rooms[shown..].iter().map(|r| r.0).collect();
        let (x, base, _) = spots_last(shown);
        sc = sc.place_at(Anchor::point(x, base - 60.0), more_rooms(ui, fs, rooms, rest));
    }
    // People not in voice rest on the shelf beside the jar.
    let idle = &shape.idle;
    for (j, leaf) in idle.iter().take(if idle.len() > 4 { 3 } else { 4 }).enumerate() {
        let x = 880.0 + (j % 2) as f32 * 56.0;
        let y = 610.0 - (j / 2) as f32 * 0.0 - 0.0;
        let row = (j / 2) as f32;
        sc = sc.place_at(Anchor::rect(x - 26.0 + row * 28.0, y - 48.0 - row * 0.0, 52.0, 48.0), creature(ui, fs, people, *leaf, j % 2 == 1));
    }
    if idle.len() > 4 {
        sc = sc.place_at(Anchor::point(960.0, 520.0), pebble(ui, fs, people, idle[3..].to_vec(), idle.len() - 3));
    }
    let sc = sc.layer(Layer::paint(front_art).front());
    let el: El = sc.into();
    let el = el.grow(1.0).fill_width();
    // Spores drifting in the jar (a separate layer so the rest stays still).
    let spores = w::canvas(ui, spores).pass_through().isolate_paint();
    w::stack(ui, [el, spores]).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0))
}

/// `(x, base, scale)` for `n` rooms: up to three side by side at the front, more in turn
/// at the back and the front, as big as their spacing allows.
fn room_spots(n: usize) -> Vec<(f32, f32, f32)> {
    let (x0, x1) = (212.0, 788.0);
    if n <= 3 {
        return (0..n).map(|i| (x0 + (x1 - x0) * (i as f32 + 0.5) / n as f32, 590.0, 1.5)).collect();
    }
    let gap = (x1 - x0) / n as f32;
    // Two apart is the same row: a plant is 124 wide at scale 1.
    let k = (gap * 2.0 * 0.95 / 124.0).min(1.5);
    (0..n)
        .map(|i| {
            let x = x0 + gap * (i as f32 + 0.5);
            if i % 2 == 1 {
                (x, SOIL + 6.0, k * 0.9)
            } else {
                (x, 590.0, k)
            }
        })
        .collect()
}

fn spots_last(_shown: usize) -> (f32, f32, f32) {
    (790.0, 600.0, 1.0)
}

fn back_art(cx: &mut PaintCx<'_>) {
    cx.cached(hash("terrarium-back"), back_art_once);
}

fn back_art_once(cx: &mut PaintCx<'_>) {
    let full = Rect::from_origin_size(Point::ZERO, DESIGN);
    if !art::slot(cx, ID, "background", full) {
        art::draw(cx, &wall(), full, false);
    }
    // The shelf the jar stands on.
    draw_plank(cx, Rect::new(0.0, 606.0, 1000.0, 640.0));
    pen::rect(cx, Rect::new(0.0, 606.0, 1000.0, 608.0), 0.0, remedy_ui::paint::Brush::Solid(c("#d39a68").with_alpha(0.5)));
    // The jar's shadow and the green light it throws.
    let foot = Point::new(500.0, 612.0);
    pen::fill(cx, pen::ellipse(foot, 360.0, 18.0), pen::radial(foot, 360.0, &[(0.0, Color::BLACK.with_alpha(0.6)), (1.0, Color::BLACK.with_alpha(0.0))]));
    pen::glow(cx, Point::new(500.0, 380.0), 470.0, c("#3fbf7a").with_alpha(0.12));
    if art::slot(cx, ID, "jar-back", Rect::new(BODY.min.x, 40.0, BODY.max.x, BODY.max.y)) {
        return;
    }
    // Inside the glass: damp green air, darker low down.
    let shape = big_jar_path();
    pen::fill(cx, shape, pen::linear(Point::new(0.0, BODY.min.y), Point::new(0.0, BODY.max.y), &[(0.0, c("#24443a").with_alpha(0.55)), (0.7, c("#132820").with_alpha(0.8)), (1.0, c("#0b1813").with_alpha(0.9))]));
    pen::glow(cx, Point::new(500.0, 470.0), 330.0, c("#5fe39a").with_alpha(0.16));
    // The back wall of glass: a faint curved highlight.
    let mut back = Path::new();
    back.move_to(Point::new(BODY.min.x + 40.0, 470.0));
    back.cubic_to(Point::new(300.0, 445.0), Point::new(700.0, 445.0), Point::new(BODY.max.x - 40.0, 470.0));
    pen::stroke(cx, back, 2.0, ink::glass().with_alpha(0.1));
    // Soil, in layers, inside the glass.
    cx.list.push_clip(Rect::new(BODY.min.x + 3.0, SOIL - 40.0, BODY.max.x - 3.0, BODY.max.y - 3.0), remedy_ui::core::CornerRadii { top_start: 0.0, top_end: 0.0, bottom_start: 70.0, bottom_end: 70.0 });
    let soil = tex::make("terrarium-soil", 330, 64, |x, y| {
        let band = (y * 5.0 + tex::fbm(21, x * 6.0, y * 2.0, 3) * 1.6).floor();
        let g = tex::fbm(22, x * 40.0, y * 12.0, 3);
        let base = match band as i32 {
            0 => mix(c("#3a2a1c"), c("#5a432c"), g),
            1 => mix(c("#5b4a36"), c("#8a7658"), g),
            2 => mix(c("#2b1d12"), c("#47311f"), g),
            3 => mix(c("#6a6458"), c("#8f8a7c"), g),
            _ => mix(c("#1e140c"), c("#33241a"), g),
        };
        let pebble = tex::grain(23, x, y, 120) > 0.93;
        let base = if pebble { mix(base, c("#b8ad98"), 0.6) } else { base };
        mix(base, Color::BLACK, y * 0.35)
    });
    art::draw(cx, &soil, Rect::new(BODY.min.x, SOIL, BODY.max.x, BODY.max.y), false);
    // The moss carpet over the soil, with tufts and blades of grass.
    let mut top = Vec::new();
    for i in 0..=40 {
        let x = BODY.min.x + (BODY.max.x - BODY.min.x) * i as f32 / 40.0;
        let y = SOIL - 6.0 - tex::fbm(31, i as f32 * 0.3, 0.0, 3) * 18.0;
        top.push(Point::new(x, y));
    }
    let mut carpet = top.clone();
    carpet.push(Point::new(BODY.max.x, SOIL + 16.0));
    carpet.push(Point::new(BODY.min.x, SOIL + 16.0));
    pen::fill(cx, pen::smooth(&carpet, true), pen::linear(Point::new(0.0, SOIL - 26.0), Point::new(0.0, SOIL + 16.0), &[(0.0, c("#7ccf62")), (0.4, c("#3f8f3e")), (1.0, c("#1f4a24"))]));
    for i in 0..90u64 {
        let x = BODY.min.x + 10.0 + noise(41, i) * (BODY.max.x - BODY.min.x - 20.0);
        let y = SOIL - 4.0 + noise(42, i) * 16.0;
        let r = 2.0 + noise(43, i) * 5.0;
        let col = mix(c("#2f7a34"), c("#a6e57e"), noise(44, i));
        pen::fill(cx, Path::circle(Point::new(x, y), r), pen::radial(Point::new(x - r * 0.3, y - r * 0.4), r * 1.3, &[(0.0, mix(col, Color::WHITE, 0.25)), (1.0, mix(col, Color::BLACK, 0.3))]));
    }
    for i in 0..70u64 {
        let x = BODY.min.x + 10.0 + noise(51, i) * (BODY.max.x - BODY.min.x - 20.0);
        let y = SOIL + noise(52, i) * 10.0;
        let h = 10.0 + noise(53, i) * 22.0;
        let lean = (noise(54, i) - 0.5) * 14.0;
        pen::stroke(cx, pen::smooth(&[Point::new(x, y), Point::new(x + lean * 0.3, y - h * 0.6), Point::new(x + lean, y - h)], false), 1.4, mix(c("#3e8f3a"), c("#b6ec86"), noise(55, i)));
    }
    // Pebbles and a little stone at the front.
    for i in 0..9u64 {
        let x = BODY.min.x + 30.0 + noise(61, i) * (BODY.max.x - BODY.min.x - 60.0);
        let y = SOIL + 30.0 + noise(62, i) * 60.0;
        let r = 4.0 + noise(63, i) * 7.0;
        pen::fill(cx, pen::ellipse(Point::new(x, y), r * 1.3, r), pen::radial(Point::new(x - r * 0.4, y - r * 0.4), r * 1.6, &[(0.0, c("#c9c1b0")), (1.0, c("#5d574d"))]));
    }
    cx.list.pop_clip();
    // Background mushrooms and ferns behind the rooms, for depth.
    mushroom(cx, Point::new(BODY.min.x + 40.0, SOIL - 2.0), 0.3, c("#c9813a"), 0.0, 17);
    mushroom(cx, Point::new(BODY.max.x - 46.0, SOIL - 4.0), 0.22, c("#b44a3a"), 0.0, 23);
    fern(cx, Point::new(BODY.min.x + 70.0, SOIL), 0.5, 7, 0.0);
    fern(cx, Point::new(BODY.max.x - 80.0, SOIL - 2.0), 0.55, 9, 0.0);
    // The lid: dark metal with ridges, and the space's name on its plate.
    lid(cx);
}

fn big_jar_path() -> Path {
    let b = BODY;
    let neck_l = 300.0;
    let neck_r = 700.0;
    let mut p = Path::new();
    p.move_to(Point::new(neck_l, 112.0));
    p.line_to(Point::new(neck_l, 128.0));
    p.cubic_to(Point::new(220.0, 132.0), Point::new(b.min.x, 160.0), Point::new(b.min.x, 230.0));
    p.line_to(Point::new(b.min.x, b.max.y - 80.0));
    p.cubic_to(Point::new(b.min.x, b.max.y - 10.0), Point::new(b.min.x + 30.0, b.max.y), Point::new(b.min.x + 90.0, b.max.y));
    p.line_to(Point::new(b.max.x - 90.0, b.max.y));
    p.cubic_to(Point::new(b.max.x - 30.0, b.max.y), Point::new(b.max.x, b.max.y - 10.0), Point::new(b.max.x, b.max.y - 80.0));
    p.line_to(Point::new(b.max.x, 230.0));
    p.cubic_to(Point::new(b.max.x, 160.0), Point::new(780.0, 132.0), Point::new(neck_r, 128.0));
    p.line_to(Point::new(neck_r, 112.0));
    p.close();
    p
}

fn lid(cx: &mut PaintCx<'_>) {
    if art::slot(cx, ID, "lid", Rect::new(280.0, 46.0, 720.0, 122.0)) {
        return;
    }
    let r = Rect::new(282.0, 58.0, 718.0, 118.0);
    pen::fill(cx, pen::ellipse(Point::new(500.0, 118.0), 222.0, 10.0), remedy_ui::paint::Brush::Solid(Color::BLACK.with_alpha(0.5)));
    pen::rect(cx, r, 14.0, pen::linear(r.min, Point::new(r.min.x, r.max.y), &[(0.0, c("#6b7872")), (0.18, c("#3b4743")), (0.6, c("#1e2725")), (1.0, c("#121816"))]));
    for k in 0..7 {
        let y = r.min.y + 14.0 + k as f32 * 6.5;
        pen::stroke(cx, pen::poly(&[Point::new(r.min.x + 10.0, y), Point::new(r.max.x - 10.0, y)], false), 1.2, Color::BLACK.with_alpha(0.4));
        pen::stroke(cx, pen::poly(&[Point::new(r.min.x + 10.0, y + 1.2), Point::new(r.max.x - 10.0, y + 1.2)], false), 0.8, Color::WHITE.with_alpha(0.07));
    }
    pen::stroke(cx, pen::poly(&[Point::new(r.min.x + 16.0, r.min.y + 3.0), Point::new(r.max.x - 16.0, r.min.y + 3.0)], false), 2.0, Color::WHITE.with_alpha(0.4));
    // The rim's green light from inside.
    pen::rect(cx, Rect::new(r.min.x + 20.0, r.max.y - 4.0, r.max.x - 20.0, r.max.y + 2.0), 3.0, pen::linear(Point::new(r.min.x, 0.0), Point::new(r.max.x, 0.0), &[(0.0, ink::glow().with_alpha(0.0)), (0.5, ink::glow().with_alpha(0.85)), (1.0, ink::glow().with_alpha(0.0))]));
    // The plate the encryption label sits on (the label itself is `lid_plate`).
    let plate = PLATE;
    pen::rect(cx, plate, 5.0, pen::linear(plate.min, Point::new(plate.min.x, plate.max.y), &[(0.0, c("#232a28")), (1.0, c("#0f1312"))]));
    pen::stroke(cx, pen::rounded(plate, 5.0), 1.2, c("#8a9690").with_alpha(0.6));
    for (x, y) in [(plate.min.x + 6.0, plate.min.y + 6.0), (plate.max.x - 6.0, plate.min.y + 6.0), (plate.min.x + 6.0, plate.max.y - 6.0), (plate.max.x - 6.0, plate.max.y - 6.0)] {
        pen::circle(cx, Point::new(x, y), 1.8, c("#9aa59f"));
    }
    // A padlock hanging off the lid's edge: the jar is sealed.
    padlock(cx, Point::new(712.0, 128.0));
}

fn padlock(cx: &mut PaintCx<'_>, at: Point) {
    let mut sh = Path::new();
    sh.move_to(Point::new(at.x - 12.0, at.y));
    sh.cubic_to(Point::new(at.x - 12.0, at.y - 26.0), Point::new(at.x + 12.0, at.y - 26.0), Point::new(at.x + 12.0, at.y));
    pen::stroke(cx, sh.clone(), 6.0, c("#3b3f3d"));
    pen::stroke(cx, sh, 2.5, c("#9aa29e"));
    let body = Rect::new(at.x - 19.0, at.y - 2.0, at.x + 19.0, at.y + 32.0);
    pen::rect(cx, body, 6.0, pen::linear(body.min, Point::new(body.max.x, body.max.y), &[(0.0, c("#8f9a94")), (0.5, c("#55605b")), (1.0, c("#2a302d"))]));
    pen::stroke(cx, pen::rounded(body, 6.0), 1.2, Color::WHITE.with_alpha(0.25));
    pen::circle(cx, Point::new(at.x, at.y + 11.0), 4.0, c("#141816"));
    pen::rect(cx, Rect::new(at.x - 1.6, at.y + 12.0, at.x + 1.6, at.y + 22.0), 1.0, remedy_ui::paint::Brush::Solid(c("#141816")));
}

/// The lid's label: the jar is end-to-end encrypted, with its safety number; pressing it
/// opens the full numbers to compare, as the strip's chips do in other themes.
fn lid_plate(ui: &Ui, fs: &Fs, show_safety: Signal<bool>) -> El {
    let number = stage::safety_short(fs);
    let enc = w::text(ui, t("End-to-end encrypted")).variant("small").nowrap().truncate().style(StylePatch::new().foreground(ink::glow()));
    let num = w::text(ui, tf!("Safety number {}", number.clone())).variant("small").nowrap().truncate().style(StylePatch::new().foreground(ink::text()));
    // A small jar's plate holds one line: the number, which is what is compared (the padlock
    // beside it and the plate's name say it is encrypted).
    let roomy = Signal::new(true);
    let enc = crate::settings::hide_when(enc, move || !roomy.get());
    let body = w::column(ui).fill_width().grow(1.0).align(Align::Center).justify(Justify::Center).child(enc).child(num);
    let body = body.on_resize(move |s| roomy.set(s.height >= 34.0));
    let el = kit::switch(body, move || tf!("End-to-end encrypted. Safety number {}", number.clone()), move || show_safety.get(), move || show_safety.update(|o| *o = !*o));
    w::tooltip(&el, t("Press to see the full number and the host's fingerprint. Compare them with the others outside FreeSpeak."));
    el
}

/// A wooden sign on the shelf beside the jar: whether your microphone is on.
fn mic_sign(ui: &Ui, fs: &Fs) -> El {
    let mic = kit::mic(fs);
    let words = w::text(ui, move || if mic.get().muted { t("Mic off").to_owned() } else { t("Mic on").to_owned() }).variant("strong").nowrap();
    ui.el("terrarium_mic_sign")
        .column()
        .grow(1.0)
        .align(Align::Center)
        .justify(Justify::Center)
        .style(move || {
            let on = !mic.get().muted;
            StylePatch::new().background(c("#4a3020")).radius(8.0).border(if on { ink::glow() } else { c("#8a6040") }).border_width(2.0)
        })
        .child(words)
}

fn front_art(cx: &mut PaintCx<'_>) {
    cx.cached(hash("terrarium-front"), front_art_once);
}

fn front_art_once(cx: &mut PaintCx<'_>) {
    if art::slot(cx, ID, "jar-front", Rect::new(BODY.min.x, 40.0, BODY.max.x, BODY.max.y)) {
        return;
    }
    let shape = big_jar_path();
    // Rim light and the glass's edge.
    pen::stroke(cx, shape.clone(), 4.0, ink::glass().with_alpha(0.16));
    pen::stroke(cx, shape, 1.5, ink::glass().with_alpha(0.55));
    // Reflections: a tall soft band on the left, a sharp streak beside it, one on the right,
    // a glint on each shoulder, and the curve of the bottom.
    let band = Rect::new(BODY.min.x + 26.0, 236.0, BODY.min.x + 74.0, 560.0);
    pen::rect(cx, band, 24.0, pen::linear(band.min, Point::new(band.max.x, band.min.y), &[(0.0, Color::WHITE.with_alpha(0.0)), (0.35, Color::WHITE.with_alpha(0.16)), (1.0, Color::WHITE.with_alpha(0.0))]));
    let streak = Rect::new(BODY.min.x + 84.0, 250.0, BODY.min.x + 92.0, 470.0);
    pen::rect(cx, streak, 4.0, pen::linear(streak.min, Point::new(streak.min.x, streak.max.y), &[(0.0, Color::WHITE.with_alpha(0.35)), (1.0, Color::WHITE.with_alpha(0.0))]));
    let right = Rect::new(BODY.max.x - 54.0, 250.0, BODY.max.x - 36.0, 520.0);
    pen::rect(cx, right, 9.0, pen::linear(right.min, Point::new(right.max.x, right.min.y), &[(0.0, Color::WHITE.with_alpha(0.0)), (0.6, Color::WHITE.with_alpha(0.14)), (1.0, Color::WHITE.with_alpha(0.03))]));
    let mut shoulder = Path::new();
    shoulder.move_to(Point::new(232.0, 168.0));
    shoulder.cubic_to(Point::new(252.0, 150.0), Point::new(282.0, 140.0), Point::new(318.0, 136.0));
    pen::stroke(cx, shoulder, 5.0, Color::WHITE.with_alpha(0.32));
    let mut sr = Path::new();
    sr.move_to(Point::new(700.0, 138.0));
    sr.cubic_to(Point::new(730.0, 142.0), Point::new(756.0, 150.0), Point::new(776.0, 166.0));
    pen::stroke(cx, sr, 3.0, Color::WHITE.with_alpha(0.18));
    let mut bottom = Path::new();
    bottom.move_to(Point::new(BODY.min.x + 70.0, BODY.max.y - 8.0));
    bottom.cubic_to(Point::new(380.0, BODY.max.y - 2.0), Point::new(620.0, BODY.max.y - 2.0), Point::new(BODY.max.x - 70.0, BODY.max.y - 8.0));
    pen::stroke(cx, bottom, 2.5, Color::WHITE.with_alpha(0.22));
    // Droplets of condensation near the top.
    for i in 0..26u64 {
        let x = BODY.min.x + 30.0 + noise(71, i) * (BODY.max.x - BODY.min.x - 60.0);
        let y = 170.0 + noise(72, i) * 90.0;
        let r = 1.2 + noise(73, i) * 2.6;
        pen::fill(cx, Path::circle(Point::new(x, y), r), pen::radial(Point::new(x - r * 0.3, y - r * 0.4), r, &[(0.0, Color::WHITE.with_alpha(0.55)), (1.0, Color::WHITE.with_alpha(0.06))]));
    }
}

/// Spores and fireflies drifting in the jar, in the jar's own coordinates.
fn spores(cx: &mut PaintCx<'_>) {
    let _ = cx.ambient_at(MOVING_FPS);
    let tr = remedy_ui::stage::StageTransform::fit(DESIGN, cx.size, Fit::Contain, false);
    cx.list.push(Item::PushTransform(tr.affine()));
    let t = kit::time(cx);
    for i in 0..22u64 {
        let x0 = BODY.min.x + 40.0 + noise(81, i) * (BODY.max.x - BODY.min.x - 80.0);
        let y0 = 200.0 + noise(82, i) * 260.0;
        let sp = 0.15 + noise(83, i) * 0.3;
        let x = x0 + (t * sp + i as f32).sin() * 18.0;
        let y = y0 + (t * sp * 0.7 + i as f32 * 1.3).cos() * 14.0;
        let pulse = 0.5 + 0.5 * (t * (1.0 + noise(84, i)) + i as f32).sin();
        let col = if i % 3 == 0 { c("#e6ff9a") } else { c("#b9f5d0") };
        pen::glow(cx, Point::new(x, y), 3.0 + 4.0 * pulse * (i % 3 == 0) as u8 as f32, col.with_alpha(0.35 + 0.4 * pulse));
        pen::circle(cx, Point::new(x, y), 1.1, col.with_alpha(0.9));
    }
    cx.list.push(Item::PopTransform);
}

/// One room as a plant (text) or a mushroom (voice), with its tag; pressing goes in.
fn room_plant(ui: &Ui, fs: &Fs, first: &Room, rooms: Memo<Vec<Room>>) -> El {
    let id = first.id;
    let one = Memo::new(move || rooms.with(|v| v.iter().find(|r| r.id == id).cloned()));
    let seed = hash(&first.name);
    let voice = first.voice;
    let pic = w::canvas(ui, move |cx| {
        let Some(r) = one.get() else { return };
        let k = cx.size.width / 124.0;
        let base = Point::new(cx.size.width / 2.0, cx.size.height - 4.0 * k);
        let slot = if voice { "room-mushroom" } else { "room-plant" };
        if r.here {
            pen::glow(cx, Point::new(base.x, base.y - 50.0 * k), 90.0 * k, ink::glow().with_alpha(0.32));
        }
        let key = seed ^ (u64::from(r.here) << 1 | u64::from(r.unread > 0) << 2 | u64::from(!r.people.is_empty()) << 3 | u64::from(r.private) << 4) ^ 0x51a7;
        if !art::slot(cx, ID, slot, Rect::from_origin_size(Point::ZERO, cx.size)) {
            cx.cached(key, |cx| plant(cx, &r, base, k, seed, voice));
        }
    })
    .grow(1.0)
    .fill_width();
    room_tag_and_press(ui, fs, id, one, voice, pic)
}

fn plant(cx: &mut PaintCx<'_>, r: &Room, base: Point, k: f32, seed: u64, voice: bool) {
    {
        {
            let bloom = if r.unread > 0 { 1.0 } else { 0.0 };
            if voice {
                let lit = if r.here { 1.0 } else if !r.people.is_empty() { 0.6 } else { 0.0 };
                mushroom(cx, base, 0.96 * k, cap_colour(seed), lit, seed);
            } else {
                match seed % 3 {
                    0 => sprout(cx, base, 0.95 * k, seed, bloom),
                    1 => fern(cx, base, 0.95 * k, seed, bloom),
                    _ => rosette(cx, base, 1.1 * k, seed, bloom),
                }
            }
        }
        if r.private {
            // A tiny padlock at the foot: a private room.
            let at = Point::new(base.x + 40.0 * k, base.y - 12.0 * k);
            pen::rect(cx, Rect::new(at.x - 5.0 * k, at.y - 2.0 * k, at.x + 5.0 * k, at.y + 6.0 * k), 2.0 * k, remedy_ui::paint::Brush::Solid(c("#c9c3b4")));
            let mut s = Path::new();
            s.move_to(Point::new(at.x - 3.5 * k, at.y - 2.0 * k));
            s.cubic_to(Point::new(at.x - 3.5 * k, at.y - 9.0 * k), Point::new(at.x + 3.5 * k, at.y - 9.0 * k), Point::new(at.x + 3.5 * k, at.y - 2.0 * k));
            pen::stroke(cx, s, 1.5 * k, c("#c9c3b4"));
        }
    }
}

fn room_tag_and_press(ui: &Ui, fs: &Fs, id: u32, one: Memo<Option<Room>>, voice: bool, pic: El) -> El {
    // The tag: the room's name on a little wooden stake, with what is going on there.
    let unit = ui.theme().spacing.unit;
    let mark = move || {
        one.with(|r| match r {
            Some(r) if r.voice && !r.people.is_empty() => format!("{} {}", r.name, people_mark(r.people.len())),
            Some(r) if r.unread > 0 => format!("{} ✿{}", r.name, r.unread.min(99)),
            Some(r) => r.name.clone(),
            None => String::new(),
        })
    };
    let name = w::text(ui, mark).variant("small").nowrap();
    let tag = ui
        .el("terrarium_tag")
        .row()
        .padding(Insets::symmetric(unit * 0.5, unit * 2.0))
        .style(move || {
            let here = one.with(|r| r.as_ref().is_some_and(|r| r.here));
            StylePatch::new().background(ink::tag()).radius(6.0).border(if here { ink::glow() } else { c("#6b4a30") }).border_width(if here { 2.0 } else { 1.0 })
        })
        .child(name);
    let body = w::column(ui).align(Align::Center).gap(unit * 0.5).child(tag).child(pic);
    let f = fs.clone();
    let label = move || {
        one.with(|r| {
            let Some(r) = r else { return String::new() };
            let mut s = if r.voice { tf!("{}, voice node", r.name) } else { tf!("{}, text node", r.name) };
            if r.voice && !r.people.is_empty() {
                s = tf!("{}, {} people", s, r.people.len());
            }
            if r.unread > 0 {
                s = tf!("{}, {} unread", s, r.unread);
            }
            if r.private {
                s = tf!("{}, private", s);
            }
            if r.here {
                s = tf!("{}, you are here", s);
            }
            s
        })
    };
    let el = kit::press(body, label, move || {
        if let Some(r) = remedy_ui::reactive::untrack(|| one.get()) {
            stage::enter(&f, &r);
        }
    });
    let tip = if voice { t("Press to join this voice node") } else { t("Press to open this node") };
    w::tooltip(&el, tip);
    stage::node_context(fs, el, id)
}

fn people_mark(n: usize) -> String {
    format!("· {n}")
}

/// A small creature: one person in the space. Others are sliders of how loud they are for
/// you; sound waves ripple from them while they talk. With `lift`, its name tag sits a line
/// higher than its neighbours'.
fn creature(ui: &Ui, fs: &Fs, people: Memo<Vec<Person>>, leaf: u32, lift: bool) -> El {
    let one = kit::person(people, leaf);
    let first = remedy_ui::reactive::untrack(|| one.get());
    let fp = first.as_ref().map(|p| p.fp.clone()).unwrap_or_default();
    let seed = hash(&fp);
    let state = Memo::new(move || {
        one.with(|p| match p {
            Some(p) if p.speaking || p.level > 0.05 => "speaking".to_owned(),
            Some(p) if p.muted || p.muted_for_me => "muted".to_owned(),
            Some(p) if p.room.is_none() => "resting".to_owned(),
            _ => "idle".to_owned(),
        })
    });
    let source: remedy_ui::stage::SpriteSource = match common::art_sheet(ID, &format!("creature-{}", seed % 6), 16, 14) {
        Some(sheet) => sheet.state("idle", [0, 1], 1.5).state("speaking", [2, 3], 7.0).state("muted", [4], 0.0).state("resting", [5], 0.0).into(),
        None => creature_art(seed).into(),
    };
    let body = sprite(ui, String::new(), source, move || state.get(), SpriteOptions::default().scale(PixelScale::Fit)).grow(1.0).fill_width();
    let wrap = ui
        .el("terrarium_creature")
        .column()
        .align(Align::Stretch)
        .child(body)
        .paint(move |cx| {
            let Some(p) = one.get() else { return };
            let s = cx.size.height / 44.0;
            let c0 = Point::new(cx.size.width / 2.0, cx.size.height * 0.55);
            // A soft shadow under it.
            pen::fill(cx, pen::ellipse(Point::new(c0.x, cx.size.height - 2.0 * s), 14.0 * s, 3.0 * s), remedy_ui::paint::Brush::Solid(Color::BLACK.with_alpha(0.45)));
            let talking = p.speaking || p.level > 0.05;
            if talking {
                let t = kit::time(cx);
                let level = p.level.max(if p.speaking { 0.45 } else { 0.0 });
                for k in 0..3 {
                    let ph = (t * 1.6 + k as f32 / 3.0).fract();
                    let r = (16.0 + ph * 20.0) * s;
                    let a = (1.0 - ph) * (0.35 + 0.65 * level);
                    for side in [0.0, PI] {
                        let mut arc = Path::new();
                        arc.move_to(kit::on_circle(c0, r, side - 0.6));
                        arc.quad_to(kit::on_circle(c0, r * 1.18, side), kit::on_circle(c0, r, side + 0.6));
                        pen::stroke(cx, arc, 2.2 * s, ink::glow().with_alpha(a));
                    }
                }
                let _ = cx.ambient_at(MOVING_FPS);
            }
            if p.muted || p.muted_for_me {
                // A crossed-out speaker by its head.
                let at = Point::new(c0.x + 15.0 * s, c0.y - 15.0 * s);
                pen::circle(cx, at, 6.5 * s, c("#2b1712"));
                pen::stroke(cx, pen::poly(&[Point::new(at.x - 3.5 * s, at.y - 3.5 * s), Point::new(at.x + 3.5 * s, at.y + 3.5 * s)], false), 1.6 * s, c("#ff8a78"));
                pen::stroke(cx, pen::poly(&[Point::new(at.x + 3.5 * s, at.y - 3.5 * s), Point::new(at.x - 3.5 * s, at.y + 3.5 * s)], false), 1.6 * s, c("#ff8a78"));
            }
            if p.you {
                // A leaf hat: this one is you.
                let at = Point::new(c0.x, c0.y - 17.0 * s);
                pen::solid(cx, pen::leaf(at, Point::new(at.x + 9.0 * s, at.y - 7.0 * s), 6.0 * s), c("#8be06a"));
            }
            if talking || p.you {
                let name = kit::short(&p.name, 16);
                let size = cx.measure_text(&name, TextPaint { size: 11.0, weight: 650.0, color: Color::WHITE, mono: false });
                let at = Point::new(c0.x, -2.0 * s - if lift { size.height + 5.0 } else { 0.0 });
                pen::rect(cx, Rect::new(at.x - size.width / 2.0 - 5.0, at.y - size.height - 2.0, at.x + size.width / 2.0 + 5.0, at.y + 1.0), 6.0, remedy_ui::paint::Brush::Solid(c("#0c1411").with_alpha(0.82)));
                cx.text(&name, at, Vec2::new(0.5, 1.0), TextPaint { size: 11.0, weight: 650.0, color: if talking { ink::glow() } else { ink::text() }, mono: false });
            }
        });
    // Creatures are drawn 44 high.
    kit::seat(wrap, fs, one, 44.0)
}

/// A creature in pixel art: a round little body in the person's own colour, two eyes, feet;
/// it blinks, opens its mouth while talking, keeps it shut when muted, sleeps when resting.
fn creature_art(seed: u64) -> PixelArt {
    let hue = (seed % 360) as f32 / 360.0;
    let body = kit::hsl(hue, 0.55, 0.55);
    let pal = [
        ('#', Ink::Color(kit::hsl(hue, 0.5, 0.18))),
        ('b', Ink::Color(body)),
        ('h', Ink::Color(kit::hsl(hue, 0.6, 0.72))),
        ('s', Ink::Color(kit::hsl(hue, 0.5, 0.42))),
        ('w', Ink::Color(c("#ffffff"))),
        ('k', Ink::Color(c("#141414"))),
        ('m', Ink::Color(c("#5a1a22"))),
        ('t', Ink::Color(c("#ff7f8f"))),
        ('c', Ink::Color(c("#ff9fb0"))),
        ('f', Ink::Color(kit::hsl(hue, 0.45, 0.32))),
        ('z', Ink::Color(c("#cfe8ff"))),
    ];
    let top = ["....######......", "..##hhhhbb##....", ".#hhbbbbbbbb#...", ".#hbbbbbbbbbb#..", "#hbbbbbbbbbbbs#."];
    let open_eyes = "#bbwkbbbbwkbbs#.";
    let shut_eyes = "#bbkkbbbbkkbbs#.";
    let under = "#bcbbbbbbbbcbs#.";
    let mouth_closed = "#bbbbbmmbbbbbs#.";
    let mouth_open1 = "#bbbbmttmbbbbs#.";
    let mouth_open2 = "#bbbbmmmmbbbbs#.";
    let low = [".#bbbbbbbbbbs#..", ".#sbbbbbbbbss#..", "..##ssssss##....", "...#f#..#f#....."];
    let frame = |eyes: &'static str, mouth: &'static str, mouth2: &'static str| -> Vec<&'static str> {
        let mut v: Vec<&'static str> = top.to_vec();
        v.push(eyes);
        v.push(under);
        v.push(mouth);
        v.push(mouth2);
        v.extend(low);
        v
    };
    let plain = "#bbbbbbbbbbbbs#.";
    let idle_a = frame(open_eyes, mouth_closed, plain);
    let idle_b = frame(shut_eyes, mouth_closed, plain);
    let talk_a = frame(open_eyes, mouth_open1, "#bbbbmmmmbbbbs#.");
    let talk_b = frame(open_eyes, mouth_open2, plain);
    let muted = frame(open_eyes, "#bbbbmmmmbbbbs#.", plain);
    let mut rest = frame(shut_eyes, mouth_closed, plain);
    rest[0] = "....######..zz..";
    PixelArt::new(pal)
        .animation("idle", &[&idle_a, &idle_a, &idle_a, &idle_b], 3.0)
        .animation("speaking", &[&talk_a, &talk_b], 7.0)
        .state("muted", &muted)
        .state("resting", &rest)
}

/// "+N": more people than fit by a mushroom, named for screen readers.
fn pebble(ui: &Ui, _fs: &Fs, people: Memo<Vec<Person>>, leaves: Vec<u32>, more: usize) -> El {
    let names = Memo::new(move || people.with(|v| leaves.iter().filter_map(|l| v.iter().find(|p| p.leaf == *l)).map(|p| p.name.clone()).collect::<Vec<_>>().join(", ")));
    let text = w::text(ui, format!("+{more}")).variant("small");
    let el = ui
        .el("terrarium_pebble")
        .row()
        .padding(Insets::symmetric(2.0, 8.0))
        .style(StylePatch::new().background(c("#3a3a36")).radius(12.0).border(c("#8a8a80")).border_width(1.0))
        .child(text)
        .semantics(move || remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Group).label(tf!("{} more: {}", more, names.get())));
    w::tooltip(&el, move || names.get());
    el
}

/// More rooms than the jar holds: a seed packet that lists the rest.
fn more_rooms(ui: &Ui, fs: &Fs, rooms: Memo<Vec<Room>>, rest: Vec<u32>) -> El {
    let open = Signal::new(false);
    let n = rest.len();
    let packet = kit::press(
        w::text(ui, tf!("+{} nodes", n)).variant("small").padding(Insets::symmetric(4.0, 10.0)).style(StylePatch::new().background(c("#5a3d22")).radius(6.0)),
        move || tf!("{} more nodes", n),
        move || open.update(|o| *o = !*o),
    );
    let (u, f) = (ui.clone(), fs.clone());
    let list = show(ui, move || open.get(), move || {
        let mut col = w::column(&u).gap(4.0).padding(Insets::all(8.0)).style(StylePatch::new().background(ink::card()).radius(10.0));
        for id in &rest {
            let id = *id;
            let r = remedy_ui::reactive::untrack(|| rooms.with(|v| v.iter().find(|r| r.id == id).cloned()));
            if let Some(r) = r {
                let f2 = f.clone();
                let name = if r.voice { tf!("{} (voice)", r.name) } else { r.name.clone() };
                let row = w::button(&u, name, move || stage::enter(&f2, &r)).variant("quiet");
                col = col.child(stage::node_context(&f, row, id));
            }
        }
        w::scroll(&u).height(220.0).child(col)
    })
    .el();
    w::column(ui).align(Align::Center).gap(4.0).child(list).child(packet)
}

// ----- The water drop: the newest message -----

fn drop_panel(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let said = kit::said(fs);
    let newest = Memo::new(move || said.with(|v| v.iter().rev().find(|s| !s.name.is_empty()).cloned()));
    let (u, f) = (ui.clone(), fs.clone());
    let inner = kit::rebuild(w::column(ui).fill_width(), Memo::new(move || newest.get()), move |s| match s {
        Some(s) => w::column(&u)
            .fill_width()
            .layout(|l| l.min_height = Length::Px(196.0))
            .align(Align::Center)
            .justify(Justify::Center)
            .gap(unit)
            .child(w::text(&u, s.name.clone()).variant("strong"))
            .child(kit::body(&u, &f, s))
            .child(w::text(&u, s.clock()).variant("small")),
        None => w::column(&u).child(w::text(&u, t("No messages yet. Say hello below.")).variant("muted")),
    });
    // The drop's content scrolls inside it when the message is long.
    let content = w::scroll(ui).width(214.0).height(196.0).child(inner);
    let drop = ui
        .el("terrarium_drop")
        .width(300.0)
        .height(300.0)
        .layout(|l| l.shrink = 0.0)
        .column()
        .align(Align::Center)
        .justify(Justify::Center)
        .paint(|cx| {
            let _ = cx.ambient_at(6);
            let r = Rect::from_origin_size(Point::ZERO, cx.size);
            if !art::slot(cx, ID, "water-drop", r) {
                water_drop(cx, r);
            }
        })
        .style(StylePatch::new().background(c("#132a2e").with_alpha(0.0)))
        .child(content);
    let drop = drop
        .isolate_paint()
        .semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Group).label(t("The newest message")));
    // Earlier messages, newest first, small.
    let (u2, f2) = (ui.clone(), fs.clone());
    let shown = Signal::new(40usize);
    let earlier_key = Memo::new(move || {
        let n = shown.get();
        said.with(|v| v.iter().rev().filter(|s| !s.name.is_empty()).skip(1).take(n).cloned().collect::<Vec<_>>())
    });
    let earlier = kit::rebuild(w::column(ui).fill_width(), earlier_key, move |list| {
        let mut col = w::column(&u2).fill_width().gap(unit * 2.0);
        for s in list {
            col = col.child(
                w::column(&u2)
                    .fill_width()
                    .gap(unit * 0.5)
                    .padding(Insets::all(unit * 2.0))
                    .style(StylePatch::new().background(ink::card()).radius(12.0))
                    .child(w::row(&u2).gap(unit * 2.0).child(w::text(&u2, s.name.clone()).variant("strong")).child(w::text(&u2, s.clock()).variant("small")))
                    .child(kit::body(&u2, &f2, s)),
            );
        }
        col
    });
    let now_title = stage::now(fs);
    let title = w::text(ui, move || now_title.with(|n| n.as_ref().map(|n| tf!("# {}", n.text_room_name)).unwrap_or_default())).variant("strong");
    w::column(ui)
        .width(340.0)
        .layout(|l| {
            l.shrink = 0.0;
            l.min_height = Length::Px(0.0);
        })
        .gap(unit * 2.0)
        .padding(Insets::all(unit * 3.0))
        .style(StylePatch::new().background(ink::panel()))
        .align(Align::Center)
        .child(title)
        .child(drop)
        .child(w::text(ui, t("Earlier")).variant("caption"))
        .child(w::scroll(ui).fill_width().child(w::column(ui).fill_width().gap(unit * 2.0).child(earlier).child(kit::older(ui, fs, said, shown))))
        .child(stage::composer(ui, fs).fill_width())
}

fn water_drop(cx: &mut PaintCx<'_>, r: Rect) {
    let cpt = r.center();
    let rad = r.width().min(r.height()) / 2.0 - 6.0;
    let t = kit::time(cx);
    // The drop: clear water over the panel, darker at the rim, bright below (refraction).
    pen::glow(cx, Point::new(cpt.x, cpt.y + rad * 0.9), rad * 0.8, Color::BLACK.with_alpha(0.5));
    pen::fill(cx, Path::circle(cpt, rad), pen::radial(Point::new(cpt.x - rad * 0.2, cpt.y - rad * 0.25), rad * 1.25, &[(0.0, c("#3f6f7f")), (0.55, c("#2a5363")), (0.85, c("#1d4352")), (1.0, c("#8fd0e6"))]));
    pen::fill(cx, Path::circle(Point::new(cpt.x, cpt.y + rad * 0.35), rad * 0.62), pen::radial(Point::new(cpt.x, cpt.y + rad * 0.55), rad * 0.62, &[(0.0, c("#9fe8ff").with_alpha(0.28)), (1.0, c("#9fe8ff").with_alpha(0.0))]));
    pen::stroke(cx, Path::circle(cpt, rad), 2.0, c("#d9f6ff").with_alpha(0.55));
    pen::stroke(cx, Path::circle(cpt, rad - 4.0), 1.0, c("#d9f6ff").with_alpha(0.15));
    // A big highlight at the top left, a small sharp one, and beads on the surface.
    let mut hl = Path::new();
    hl.move_to(kit::on_circle(cpt, rad * 0.82, PI * 1.08));
    hl.cubic_to(kit::on_circle(cpt, rad * 0.9, PI * 1.25), kit::on_circle(cpt, rad * 0.9, PI * 1.38), kit::on_circle(cpt, rad * 0.82, PI * 1.52));
    pen::stroke(cx, hl, 9.0, Color::WHITE.with_alpha(0.32));
    pen::circle(cx, kit::on_circle(cpt, rad * 0.62, PI * 1.32), 5.0, Color::WHITE.with_alpha(0.75));
    for i in 0..16u64 {
        let a = noise(91, i) * TAU;
        let d = rad * (0.62 + noise(92, i) * 0.3);
        let at = kit::on_circle(cpt, d, a);
        let br = 2.0 + noise(93, i) * 6.0;
        let wob = (t * 0.6 + i as f32).sin() * 0.6;
        let at = Point::new(at.x, at.y + wob);
        pen::fill(cx, Path::circle(at, br), pen::radial(Point::new(at.x - br * 0.35, at.y - br * 0.35), br * 1.2, &[(0.0, Color::WHITE.with_alpha(0.7)), (0.5, c("#bfeeff").with_alpha(0.25)), (1.0, c("#bfeeff").with_alpha(0.05))]));
        pen::stroke(cx, Path::circle(at, br), 0.8, c("#e8fbff").with_alpha(0.35));
    }
}

// ----- The controls: little jars along the bottom -----

fn control_shelf(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let mic = kit::mic(fs);
    let f1 = fs.clone();
    let mic_jar = kit::switch(
        control_jar(ui, Icon::Mic, move || !mic.get().muted, move || if mic.get().muted { t("Mic off").to_owned() } else { t("Mic on").to_owned() }),
        move || if mic.get().muted { t("Mic off").to_owned() } else { t("Mic on").to_owned() },
        move || !mic.get().muted,
        move || stage::toggle_mic(&f1),
    );
    w::tooltip(&mic_jar, crate::stage::mic_tip(fs));
    let f2 = fs.clone();
    let deaf = kit::switch(control_jar(ui, Icon::Deafen, move || mic.get().deafened, || t("Deafen").to_owned()), || t("Deafen").to_owned(), move || mic.get().deafened, move || stage::toggle_deafen(&f2));
    w::tooltip(&deaf, t("Stop hearing everyone. Your microphone is not changed."));
    let mut modes = w::row(ui).gap(unit * 2.0);
    for (mode, icon, name) in [(VoiceMode::Ptt, Icon::Ptt, "PTT"), (VoiceMode::Vad, Icon::Vad, "VAD"), (VoiceMode::Open, Icon::Open, t("Open mic"))] {
        let f = fs.clone();
        let jar = control_jar(ui, icon, move || mic.get().mode == mode, move || name.to_owned());
        modes = modes.child(kit::radio(jar, name.to_owned(), move || mic.get().mode == mode, move || stage::set_mode(&f, mode)));
    }
    let modes = modes.semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Group).label(t("Talk by")));
    let held = Signal::new(false);
    let (u, f3) = (ui.clone(), fs.clone());
    let hold = show(ui, move || mic.get().mode == VoiceMode::Ptt, move || {
        kit::hold(control_jar(&u, Icon::Hold, move || held.get(), || t("Hold to talk").to_owned()), &f3, held)
    })
    .el();
    let share = w::row(ui)
        .gap(unit)
        .align(Align::Center)
        .padding(Insets::symmetric(unit, unit * 2.0))
        .style(StylePatch::new().background(ink::tag()).radius(10.0))
        .child(w::canvas(ui, |cx| small_jar(cx, Rect::from_origin_size(Point::ZERO, cx.size), 1, 0.0, Content::Icon(Icon::Share))).width(40.0).height(48.0))
        .child(stage::share_controls(ui, fs));
    let more = w::column(ui).gap(unit).child(common::settings_button(ui, fs)).child(common::leave_button(ui, fs));
    let row = w::wrap(ui)
        .fill_width()
        .gap(unit * 3.0)
        .align(Align::End)
        .justify(Justify::Center)
        .child(mic_jar)
        .child(deaf)
        .child(modes)
        .child(hold)
        .child(share)
        .child(more);
    ui.el("terrarium_controls")
        .fill_width()
        .paint(|cx| {
            let r = Rect::from_origin_size(Point::ZERO, cx.size);
            art::draw(cx, &boards(), r, false);
            draw_plank(cx, Rect::new(0.0, r.max.y - 14.0, r.max.x, r.max.y));
        })
        .child(row.padding(Insets { top: unit * 2.0, bottom: unit * 4.0, start: unit * 2.0, end: unit * 2.0 }))
}

/// A little control jar with its label under it, lit (glowing, fireflies) while `lit()`.
fn control_jar(ui: &Ui, icon_kind: Icon, lit: impl Fn() -> bool + 'static, label: impl Fn() -> String + 'static) -> El {
    let lit = std::rc::Rc::new(lit);
    let l2 = lit.clone();
    let pic = w::canvas(ui, move |cx| {
        let on = l2();
        let r = Rect::from_origin_size(Point::ZERO, cx.size);
        let slot = format!("control-{}-{}", icon_name(icon_kind), if on { "on" } else { "off" });
        if !art::slot(cx, ID, &slot, r) {
            cx.cached(hash(&slot), |cx| small_jar(cx, r, 3, if on { 1.0 } else { 0.0 }, Content::Icon(icon_kind)));
        }
    })
    .width(58.0)
    .height(68.0);
    let unit = ui.theme().spacing.unit;
    let words = w::text(ui, label).variant("small").nowrap();
    let tag = ui
        .el("terrarium_tag")
        .padding(Insets::symmetric(2.0, unit * 2.0))
        .style(move || StylePatch::new().background(ink::tag()).radius(5.0).border(if lit() { ink::glow() } else { c("#6b4a30") }).border_width(1.0))
        .child(words);
    w::column(ui).align(Align::Center).gap(unit).child(pic).child(tag)
}

fn icon_name(i: Icon) -> &'static str {
    match i {
        Icon::Mic => "mic",
        Icon::Deafen => "deafen",
        Icon::Ptt => "ptt",
        Icon::Vad => "vad",
        Icon::Open => "open-mic",
        Icon::Hold => "hold",
        Icon::Share => "share",
    }
}
