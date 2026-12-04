//! The River theme (docs/design/themes.md, docs/design/themes/river.jpg): talk is a river
//! through time. Messages are stones flowing from the past (left) to now (right); drag or
//! scroll the river to go back through history, which loads older messages as you reach
//! them; a ruler and the "now" mark tell the time. The live voice is a waveform on the
//! water, drawn from the speaking levels of the people in your room, which is the pier at
//! "now" with its people on it. Other rooms are branches of the river: pressing one
//! follows it.
//!
//! Its own palette (no skins). Narrow windows get Traditional's screen in this palette: a
//! river through time needs a desk window's width to show more than one stone.

use std::f32::consts::{PI, TAU};

use freespeak_core::voice::VoiceMode;
use remedy_ui::core::{Color, Insets, Point, Rect, Vec2};
use remedy_ui::layout::{Align, Justify, Length};
use remedy_ui::paint::{Brush, Item, Path, Stop};
use remedy_ui::reactive::{Memo, Signal};
use remedy_ui::stage::{timeline, NewestAt, Place as Along, TimelineOptions};
use remedy_ui::style::{ensure_contrast, StylePatch, Theme};
use remedy_ui::view::TextPaint;
use remedy_ui::widgets as w;
use remedy_ui::{show, El, PaintCx, Ui, Window};

use crate::fs::Fs;
use crate::lang::t;
use crate::stage::{self, Person, Room};
use crate::themes::terrarium::kit::{self, art, hash, mix, noise, pen, tex, Said};
use crate::themes::MOVING_FPS;
use crate::themes::ThemeInfo;
use crate::tf;
use crate::views::chat::Line;

const ID: &str = "river";

pub fn info() -> ThemeInfo {
    ThemeInfo {
        id: ID,
        name: "River",
        blurb: "Talk flows past as stones you can scroll back along; your node is the pier at now.",
        accepts_skins: false,
        tune,
        narrow: false,
        stage,
    }
}

fn c(hex: &str) -> Color {
    crate::themes::palette::tint(Color::from_hex(hex).unwrap_or(Color::BLACK))
}

/// Night, teal water, violet branches.
mod ink {
    use super::c;
    use remedy_ui::core::Color;
    pub fn bg() -> Color {
        c("#0b0e1b")
    }
    pub fn panel() -> Color {
        c("#10152a")
    }
    pub fn card() -> Color {
        c("#171e36")
    }
    pub fn water() -> Color {
        c("#1f8f98")
    }
    pub fn deep() -> Color {
        c("#0d4c5c")
    }
    pub fn foam() -> Color {
        c("#bff6f0")
    }
    pub fn glow() -> Color {
        c("#5ff0c8")
    }
    pub fn branch() -> Color {
        c("#c9a6ff")
    }
    pub fn stone() -> Color {
        c("#3b4048")
    }
}

fn tune(t: &mut Theme) {
    let k = &mut t.colors;
    k.bg = ink::bg();
    k.panel = ink::panel();
    k.card = ink::card();
    k.accent = c("#4fe0c8");
    k.on_accent = c("#04120f");
    k.danger = c("#ff8a8a");
    k.warn = c("#ffd27a");
    k.ok = c("#6ff0a8");
    k.line = Some(c("#273150"));
    k.custom.insert("speaking".into(), ink::glow());
    let surfaces = [k.bg, k.panel, k.card, ink::stone()];
    let fold = |fg: Color, r: f32| surfaces.iter().fold(fg, |f, s| ensure_contrast(f, *s, r));
    k.text = fold(c("#ecf3f7"), 7.0);
    k.muted = fold(c("#b7c4d4"), 7.0);
    k.accent = fold(k.accent, 4.5);
    for m in [&mut k.danger, &mut k.warn, &mut k.ok] {
        *m = surfaces.iter().fold(*m, |f, s| ensure_contrast(f, *s, 3.0));
    }
    t.radii.medium = 12.0;
    t.radii.large = 18.0;
}

// ----- Layout -----

/// Heights of the river's bands, in logical pixels: the ruler, the banks with branches.
const RULER: f32 = 34.0;
const BANK: f32 = 118.0;
/// The pier's width at "now".
const PIER: f32 = 280.0;
/// How far a seat on the pier rides up or down for each 100% of volume.
const LIFT: f32 = 24.0;
/// Space at the newest end of the river: the live voice's waveform flows there.
const LEAD: f32 = 300.0;

fn stage(ui: &Ui, fs: &Fs, win: &Window) -> El {
    let unit = ui.theme().spacing.unit;
    let said = kit::said(fs);
    let items: Signal<Vec<Stone>> = Signal::new(Vec::new());
    let _ = remedy_ui::reactive::Effect::new(move || {
        let v = stones(&said.get());
        items.set(v);
    });
    let f_old = fs.clone();
    let line = timeline(
        ui,
        t("Messages, oldest on the left"),
        items,
        |s: &Stone| s.t,
        |s: &Stone| s.said.key,
        {
            let (u, f) = (ui.clone(), fs.clone());
            move |s: &Stone| stone(&u, &f, &s.said)
        },
        TimelineOptions::default().scale(1.0).lead(LEAD).along(Along::End).across(Along::Center).newest_at(NewestAt::Right),
    )
    .on_near_oldest(move || stage::older(&f_old));
    // An empty river asks for the room's history when the room is opened (the timeline only
    // asks once it has a stone to scroll back from).
    let (more, f_empty) = (stage::history_more(fs), fs.clone());
    let _ = remedy_ui::reactive::Effect::new(move || {
        if more.get() && said.with(Vec::is_empty) {
            remedy_ui::reactive::untrack(|| stage::older(&f_empty));
        }
    });
    let back = line.back();
    let line_el: El = line.clone().into();
    let line_el = line_el.grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0));
    let wave = waveform(ui, fs);
    let (u, l2) = (ui.clone(), line.clone());
    let to_now = show(ui, move || back.get() > 0.5, move || {
        let l = l2.clone();
        w::button(&u, t("Back to now"), move || l.go_live()).variant("primary")
    })
    .el();
    let more = stage::history_more(fs);
    let hint = w::text(ui, move || if back.get() > 0.5 && !more.get() { t("The start of this node's history").to_owned() } else { String::new() }).variant("small");
    let water = w::stack(
        ui,
        [
            line_el,
            // The old end of the river runs off into the dark, so a stone half gone past the
            // edge fades out instead of being cut in two.
            w::canvas(ui, fade_old_end).pass_through().fill_width().grow(1.0),
            w::row(ui).pass_through().justify(Justify::End).child(wave.width(LEAD).layout(|l| l.shrink = 0.0)),
            w::row(ui).pass_through().align(Align::End).padding(Insets::all(unit * 2.0)).gap(unit * 2.0).child(to_now).child(hint),
        ],
    )
    .grow(1.0)
    .fill_width()
    .layout(|l| l.min_height = Length::Px(0.0));
    let rooms = stage::rooms(fs);
    // Clipped: the ruler's times and stones going off the old end stay out of the rail.
    let main = w::column(ui)
        .clip()
        .grow(1.0)
        .fill_width()
        .layout(|l| {
            l.min_width = Length::Px(0.0);
            l.min_height = Length::Px(0.0);
        })
        .child(ruler(ui, said, back))
        .child(branches(ui, fs, rooms, 0))
        .child(water)
        .child(branches(ui, fs, rooms, 1));
    let river = w::row(ui).grow(1.0).fill_width().align(Align::Stretch).layout(|l| l.min_height = Length::Px(0.0)).child(main).child(pier(ui, fs));
    let art_el = w::canvas(ui, |cx| {
        let key = 0x51ce_u64 ^ ((cx.size.width as u64) << 20) ^ (cx.size.height as u64);
        cx.cached(crate::themes::palette::salt() ^ key, paint_river);
    })
    .pass_through();
    let flow = w::canvas(ui, flow).pass_through().isolate_paint();
    let scene = w::stack(ui, [art_el, flow, river]).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0));
    w::column(ui)
        .grow(1.0)
        .fill_width()
        .layout(|l| l.min_height = Length::Px(0.0))
        .style(StylePatch::new().background(ink::bg()))
        .child(header(ui, fs))
        .child(stage::share_stage(ui, fs, win))
        .child(scene)
        .child(dock(ui, fs).padding(Insets { top: unit * 2.0, bottom: unit * 3.0, start: unit * 4.0, end: unit * 4.0 }))
}

/// The water darkening toward the old (left) end, over the stones there.
fn fade_old_end(cx: &mut PaintCx<'_>) {
    let reach = (cx.size.width * 0.16).clamp(80.0, 190.0);
    let rect = Rect::new(0.0, 0.0, reach, cx.size.height);
    // The night around the river: both the water and a stone's grey darken to it alike.
    let dark = ink::bg();
    cx.list.fill_rect(
        rect,
        Brush::Linear {
            start: Point::new(0.0, 0.0),
            end: Point::new(reach, 0.0),
            stops: vec![
                Stop { offset: 0.0, color: dark.with_alpha(1.0) },
                Stop { offset: 0.35, color: dark.with_alpha(0.75) },
                Stop { offset: 1.0, color: dark.with_alpha(0.0) },
            ],
        },
    );
}

/// The space's name, the open room, FreeSpeak's strip and the spaces menu.
fn header(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let now = stage::now(fs);
    let whole = |l: &mut remedy_ui::layout::LayoutStyle| l.shrink = 0.0;
    let title = w::heading(ui, 2, move || now.with(|n| n.as_ref().map(|n| n.title.clone()).unwrap_or_default())).nowrap().truncate().layout(|l| { l.shrink = 0.0; l.max_width = Length::Percent(0.3); });
    let room = w::text(ui, move || now.with(|n| n.as_ref().map(|n| tf!("# {}", n.text_room_name)).unwrap_or_default())).variant("strong").nowrap().truncate().layout(|l| {
        l.shrink = 0.0;
        l.max_width = Length::Percent(0.22);
    });
    let open = Signal::new(false);
    let spaces = kit::switch(w::text(ui, t("Hubs")).variant("small").nowrap().layout(whole).padding(Insets::symmetric(unit, unit * 3.0)).style(StylePatch::new().radius(12.0).border(ink::branch()).border_width(1.0)), || t("Hubs and friends").to_owned(), move || open.get(), move || open.update(|o| *o = !*o));
    let (u, f) = (ui.clone(), fs.clone());
    let list = show(ui, move || open.get(), move || w::scroll(&u).layout(|l| l.max_height = Length::Px(220.0)).child(kit::places_list(&u, &f))).el();
    let row = w::row(ui)
        .fill_width()
        .gap(unit * 3.0)
        .align(Align::Center)
        .padding(Insets::symmetric(unit, unit * 4.0))
        .child(title)
        .child(room)
        .child(stage::trust_strip(ui, fs).grow(1.0).layout(|l| l.min_width = Length::Px(230.0)))
        .child(spaces);
    w::column(ui).fill_width().child(row).child(list.padding(Insets::symmetric(0.0, unit * 4.0)))
}

// ----- The river's art -----

fn bands(h: f32) -> (f32, f32) {
    let top = RULER + BANK;
    (top, (h - BANK).max(top + 60.0))
}

fn paint_river(cx: &mut PaintCx<'_>) {
    let r = Rect::from_origin_size(Point::ZERO, cx.size);
    if art::slot(cx, ID, "background", r) {
        return;
    }
    let (top, bottom) = bands(r.height());
    // The sky behind the far bank, then the banks of dark earth and grass.
    pen::rect(cx, r, 0.0, pen::linear(Point::ZERO, Point::new(0.0, r.height()), &[(0.0, c("#0c1022")), (0.45, c("#121433")), (1.0, c("#0a0c18"))]));
    // Earth at the water, the night away from it: each bank fades into the sky behind.
    let earth = |near: bool| {
        tex::make(if near { "river-earth-near" } else { "river-earth-far" }, 640, 96, move |x, y| {
            let g = tex::fbm(5, x * 18.0, y * 5.0, 5);
            let base = mix(c("#141428"), c("#24243f"), g);
            let speck = tex::grain(6, x, y, 640) > 0.985;
            let away = if near { 1.0 - y } else { y };
            let k = (away * 1.5).min(1.0);
            (if speck { mix(base, c("#4a4a72"), 0.5) } else { base }).with_alpha(k * k * (3.0 - 2.0 * k))
        })
    };
    let far = Rect::new(0.0, top - 84.0, r.width(), top + 6.0);
    art::draw(cx, &earth(false), far, false);
    let near = Rect::new(0.0, bottom - 6.0, r.width(), bottom + 92.0);
    art::draw(cx, &earth(true), near, false);
    // The water: deep in the middle, lighter at the shallows, with a moving-water texture.
    let water = Rect::new(0.0, top, r.width(), bottom);
    let ripple = tex::make("river-water", 512, 96, |x, y| {
        let n = tex::fbm(31, x * 14.0, y * 3.0, 5);
        let streak = ((tex::fbm(32, x * 40.0, y * 22.0, 3) - 0.55) * 4.0).clamp(0.0, 1.0);
        let edge = (1.0 - (y - 0.5).abs() * 2.0).powf(0.6);
        let base = mix(ink::water(), ink::deep(), edge * 0.85);
        let col = mix(base, c("#3fc4c4"), (n - 0.45).max(0.0) * 1.4);
        mix(col, ink::foam(), streak * 0.18)
    });
    art::draw(cx, &ripple, water, false);
    // Caustic light: a net of soft bright lines across the water.
    let caustic = tex::make("river-caustic", 384, 72, |x, y| {
        let a = tex::fbm(41, x * 24.0, y * 8.0, 3);
        let b = tex::fbm(42, x * 24.0 + 3.0, y * 8.0 + 1.0, 3);
        let v = (1.0 - ((a - b).abs() * 9.0)).clamp(0.0, 1.0).powf(3.0);
        Color::new(0.75, 1.0, 0.95, v * 0.22)
    });
    art::draw(cx, &caustic, water, false);
    // The banks' edges: jagged earth lips with foam where the water meets them.
    for (y0, dir) in [(top, -1.0f32), (bottom, 1.0)] {
        let mut lip = Vec::new();
        let n = (r.width() / 14.0) as usize + 2;
        for i in 0..=n {
            let x = i as f32 * r.width() / n as f32;
            lip.push(Point::new(x, y0 + dir * (2.0 + noise(if dir < 0.0 { 3 } else { 4 }, i as u64) * 9.0)));
        }
        let mut shape = lip.clone();
        shape.push(Point::new(r.width(), y0 + dir * 40.0));
        shape.push(Point::new(0.0, y0 + dir * 40.0));
        let lip_at = |d: f32| Point::new(0.0, y0 + dir * d);
        pen::fill(cx, pen::poly(&shape, true), pen::linear(lip_at(0.0), lip_at(40.0), &[(0.0, c("#1a1a33")), (0.4, c("#1a1a33").with_alpha(0.8)), (1.0, c("#1a1a33").with_alpha(0.0))]));
        pen::stroke(cx, pen::poly(&lip, false), 2.0, c("#2e2e52"));
        let foam: Vec<Point> = lip.iter().map(|p| Point::new(p.x, p.y - dir * 3.5)).collect();
        pen::stroke(cx, pen::smooth(&foam, false), 3.0, ink::foam().with_alpha(0.35));
        pen::stroke(cx, pen::smooth(&foam, false), 1.0, Color::WHITE.with_alpha(0.55));
        // Reeds and grass tufts on the banks.
        for i in 0..(r.width() / 26.0) as u64 {
            let x = noise(if dir < 0.0 { 7 } else { 8 }, i) * r.width();
            let base = Point::new(x, y0 + dir * 4.0);
            let h = 8.0 + noise(9, i) * 18.0;
            for k in 0..3 {
                let lean = (k as f32 - 1.0) * 4.0 + (noise(10, i * 3 + k) - 0.5) * 6.0;
                pen::stroke(cx, pen::smooth(&[base, Point::new(base.x + lean * 0.4, base.y - h * 0.6 * if dir < 0.0 { 1.0 } else { -0.3 }), Point::new(base.x + lean, base.y - h * if dir < 0.0 { 1.0 } else { -0.3 })], false), 1.3, mix(c("#2e6a5a"), c("#5fbf9a"), noise(11, i * 3 + k)).with_alpha(0.8));
            }
        }
    }
    // Rocks along the edges.
    for i in 0..(r.width() / 90.0) as u64 {
        let x = noise(51, i) * r.width();
        let y = if i % 2 == 0 { top + 6.0 + noise(52, i) * 10.0 } else { bottom - 6.0 - noise(52, i) * 10.0 };
        let rr = 5.0 + noise(53, i) * 9.0;
        rock(cx, Point::new(x, y), rr * 1.4, rr, 0.6);
    }
}

/// A lit river rock: shadow in the water, a rounded body lit from above, a wet highlight.
fn rock(cx: &mut PaintCx<'_>, at: Point, rx: f32, ry: f32, wet: f32) {
    pen::fill(cx, pen::ellipse(Point::new(at.x + rx * 0.15, at.y + ry * 0.75), rx * 1.15, ry * 0.45), Brush::Solid(c("#05222a").with_alpha(0.55)));
    pen::fill(cx, pen::ellipse(at, rx, ry), pen::radial(Point::new(at.x - rx * 0.35, at.y - ry * 0.45), rx * 1.5, &[(0.0, c("#8a919a")), (0.45, c("#4b525b")), (1.0, c("#1f2328"))]));
    pen::fill(cx, pen::ellipse(Point::new(at.x - rx * 0.3, at.y - ry * 0.45), rx * 0.35, ry * 0.18), Brush::Solid(Color::WHITE.with_alpha(0.25 * wet)));
    pen::stroke(cx, pen::ellipse(Point::new(at.x, at.y + ry * 0.55), rx * 1.08, ry * 0.32), 1.0, ink::foam().with_alpha(0.35 * wet));
}

/// Flowing streaks and drifting leaves on the water (still under reduced motion).
fn flow(cx: &mut PaintCx<'_>) {
    let _ = cx.ambient_at(MOVING_FPS);
    let r = Rect::from_origin_size(Point::ZERO, cx.size);
    let (top, bottom) = bands(r.height());
    let t = kit::time(cx);
    let span = r.width() + 120.0;
    for i in 0..28u64 {
        let y = top + 10.0 + noise(61, i) * (bottom - top - 20.0);
        let speed = 18.0 + noise(62, i) * 30.0;
        let x = (noise(63, i) * span + t * speed) % span - 60.0;
        let len = 30.0 + noise(64, i) * 60.0;
        let a = Point::new(x, y);
        let b = Point::new(x + len, y + (t * 0.8 + i as f32).sin() * 1.5);
        cx.list.push(Item::StrokePath {
            path: pen::poly(&[a, b], false),
            stroke: remedy_ui::paint::Stroke::new(1.4),
            brush: pen::linear(a, b, &[(0.0, ink::foam().with_alpha(0.0)), (0.6, ink::foam().with_alpha(0.35)), (1.0, ink::foam().with_alpha(0.0))]),
        });
    }
    for i in 0..9u64 {
        let y = top + 16.0 + noise(71, i) * (bottom - top - 32.0);
        let x = (noise(72, i) * span + t * (10.0 + noise(73, i) * 10.0)) % span - 60.0;
        let a = t * 0.6 + i as f32;
        let tip = Point::new(x + 12.0 * a.cos(), y + 6.0 * a.sin());
        let col = if i % 3 == 0 { c("#9a6fe0") } else { c("#6fcf6a") };
        pen::fill(cx, pen::leaf(Point::new(x, y), tip, 8.0), pen::linear(Point::new(x, y), tip, &[(0.0, mix(col, Color::BLACK, 0.3)), (1.0, col)]));
        pen::stroke(cx, pen::poly(&[Point::new(x, y), tip], false), 0.7, mix(col, Color::WHITE, 0.4));
    }
}

// ----- The ruler and "now" -----

fn ruler(ui: &Ui, said: Memo<Vec<Said>>, back: Signal<f64>) -> El {
    w::canvas(ui, move |cx| {
        let b = back.get();
        let list = said.get();
        let stones = stones(&list);
        let wd = cx.size.width;
        let h = cx.size.height;
        let head = stones.last().map_or(0.0, |s| s.t);
        let x_of = |tt: f64| wd - LEAD - ((head - b - tt) as f32);
        // The rule and its minor ticks, moving with the river.
        pen::rect(cx, Rect::new(0.0, h - 1.5, wd, h - 0.5), 0.0, Brush::Solid(c("#3b4566")));
        let off = (b as f32) % 40.0;
        let mut x = wd - LEAD + off;
        while x > 0.0 {
            pen::rect(cx, Rect::new(x, h - 7.0, x + 1.0, h - 1.0), 0.0, Brush::Solid(c("#4a5578")));
            x -= 40.0;
        }
        // A tick and the time at each stone in view.
        let mut last_label = f32::MAX;
        // A time is written once, at its newest stone, not again at every stone in that minute.
        let mut last_text = String::new();
        for s in stones.iter().rev() {
            let x = x_of(s.t);
            if x < -60.0 {
                break;
            }
            if x > wd - LEAD + 20.0 {
                continue;
            }
            pen::rect(cx, Rect::new(x - 0.75, h - 14.0, x + 0.75, h - 1.0), 0.0, Brush::Solid(c("#9fb0d8")));
            let clock = s.said.clock();
            if last_label - x > 70.0 && clock != last_text {
                cx.text(&clock, Point::new(x, h - 16.0), Vec2::new(0.5, 1.0), TextPaint { size: 11.0, weight: 500.0, color: c("#c3cde8"), mono: true });
                last_label = x;
                last_text = clock;
            }
        }
        // "Now" at the newest end, over the pier.
        let nx = wd - 40.0;
        let mut tri = Path::new();
        tri.move_to(Point::new(nx, h - 2.0));
        tri.line_to(Point::new(nx - 6.0, h - 11.0));
        tri.line_to(Point::new(nx + 6.0, h - 11.0));
        tri.close();
        pen::solid(cx, tri, ink::glow());
        pen::glow(cx, Point::new(nx, h - 6.0), 12.0, ink::glow().with_alpha(0.35));
        cx.text(t("now"), Point::new(nx - 12.0, h - 14.0), Vec2::new(1.0, 1.0), TextPaint { size: 13.0, weight: 700.0, color: ink::glow(), mono: false });
    })
    .fill_width()
    .height(RULER)
    .layout(|l| l.shrink = 0.0)
}

// ----- Stones -----

/// A stone on the river: a line and its place along the water. Stones are spaced by their
/// size, with a little more for a longer wait between messages, so none overlap and a
/// quiet night does not leave a mile of empty water.
#[derive(Clone, Debug, PartialEq)]
struct Stone {
    t: f64,
    said: Said,
}

fn stones(said: &[Said]) -> Vec<Stone> {
    let mut out = Vec::with_capacity(said.len());
    let mut t = 0.0f64;
    let mut prev: Option<f64> = None;
    for s in said {
        let secs = s.secs();
        let gap = prev.map_or(0.0, |p| (secs - p).max(0.0));
        let width = if s.name.is_empty() { 190.0 } else { 270.0 };
        t += width + (gap / 600.0).min(1.0) * 120.0;
        prev = Some(secs);
        out.push(Stone { t, said: s.clone() });
    }
    out
}

fn stone(ui: &Ui, fs: &Fs, s: &Said) -> El {
    let unit = ui.theme().spacing.unit;
    let seed = s.key;
    let system = s.name.is_empty();
    let mut col = w::column(ui).width(if system { 170.0 } else { 236.0 }).gap(unit * 0.5);
    if !system {
        let head = w::row(ui)
            .gap(unit * 2.0)
            .align(Align::Center)
            .child(stage::avatar(ui, fs, &s.fp, &s.name, 22.0).style(StylePatch::new().radius(11.0)))
            .child(w::text(ui, kit::short(&s.name, 18)).variant("strong").nowrap())
            .child(w::text(ui, s.clock()).variant("small"));
        col = col.child(head);
    }
    let body = w::column(ui).fill_width().layout(|l| l.max_height = Length::Px(118.0)).clip().child(match &s.line {
        // A file's controls are too tall for a stone: pressing it opens them.
        Line::File(_) | Line::Transfer(_) => stage::file_thumb(ui, fs, &s.line, 190.0, 112.0).unwrap_or_else(|| w::text(ui, s.text.clone())),
        _ => kit::body(ui, fs, s),
    });
    col = col.child(body);
    let spoken = format!("{} {}", s.clock(), s.spoken());
    let stone = ui.el("river_stone")
        .padding(Insets { top: unit * 4.0, bottom: unit * 5.0, start: unit * 5.0, end: unit * 5.0 })
        .paint(move |cx| {
            let r = Rect::from_origin_size(Point::ZERO, cx.size);
            if !art::nine(cx, ID, if system { "pebble" } else { "stone" }, 40, r) {
                cx.cached(crate::themes::palette::salt() ^ (seed ^ ((cx.size.width as u64) << 32) ^ ((cx.size.height as u64) << 16)), |cx| draw_stone(cx, r, seed, system));
            }
        })
        .child(col)
        .semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::ListItem).label(spoken.clone()));
    stage::file_opens(fs, stone, &s.line, spoken)
}

/// A smooth river stone filling `r`: an irregular rounded outline, lit from the top left,
/// wet at the top, sitting in the water with a ring of foam.
fn draw_stone(cx: &mut PaintCx<'_>, r: Rect, seed: u64, small: bool) {
    let c0 = r.center();
    let (rx, ry) = (r.width() / 2.0 - 2.0, r.height() / 2.0 - 4.0);
    // The water's ring and shadow.
    pen::fill(cx, pen::ellipse(Point::new(c0.x + 6.0, c0.y + ry * 0.55), rx * 1.02, ry * 0.5), Brush::Solid(c("#04232b").with_alpha(0.6)));
    pen::stroke(cx, pen::ellipse(Point::new(c0.x, c0.y + ry * 0.62), rx * 1.04, ry * 0.42), 2.0, ink::foam().with_alpha(0.4));
    let n = 14;
    let pts: Vec<Point> = (0..n)
        .map(|i| {
            let a = TAU * i as f32 / n as f32;
            // A superellipse wobbled by the seed: squarish river stones.
            let (ca, sa) = (a.cos(), a.sin());
            let k = 0.94 + noise(seed, i as u64) * 0.08;
            let sx = ca.signum() * ca.abs().powf(0.7);
            let sy = sa.signum() * sa.abs().powf(0.7);
            Point::new(c0.x + sx * rx * k, c0.y + sy * ry * k)
        })
        .collect();
    let body = pen::smooth(&pts, true);
    let base = if small { c("#2f343b") } else { ink::stone() };
    pen::fill(cx, body.clone(), pen::radial(Point::new(c0.x - rx * 0.35, c0.y - ry * 0.55), rx.max(ry) * 1.6, &[(0.0, mix(base, Color::WHITE, 0.22)), (0.5, base), (1.0, mix(base, Color::BLACK, 0.55))]));
    // Speckles of mineral in the stone.
    let tex_img = tex::make("river-stone-grain", 96, 48, |x, y| {
        let g = tex::grain(81, x, y, 96);
        let n = tex::fbm(82, x * 8.0, y * 4.0, 3);
        Color::new(1.0, 1.0, 1.0, if g > 0.93 { 0.12 } else { 0.0 } + (n - 0.5).max(0.0) * 0.12)
    });
    cx.list.push_clip(Rect::new(c0.x - rx * 0.86, c0.y - ry * 0.8, c0.x + rx * 0.86, c0.y + ry * 0.8), remedy_ui::core::CornerRadii::all(ry * 0.7));
    art::draw(cx, &tex_img, r, false);
    cx.list.pop_clip();
    pen::stroke(cx, body, 1.4, Color::BLACK.with_alpha(0.45));
    // The wet sheen across the top.
    let mut sheen = Path::new();
    sheen.move_to(Point::new(c0.x - rx * 0.7, c0.y - ry * 0.55));
    sheen.cubic_to(Point::new(c0.x - rx * 0.4, c0.y - ry * 0.95), Point::new(c0.x + rx * 0.3, c0.y - ry * 0.95), Point::new(c0.x + rx * 0.55, c0.y - ry * 0.7));
    pen::stroke(cx, sheen, 3.0, Color::WHITE.with_alpha(0.16));
    pen::circle(cx, Point::new(c0.x - rx * 0.55, c0.y - ry * 0.5), 2.4, Color::WHITE.with_alpha(0.4));
    // A little moss on some stones.
    if seed.is_multiple_of(4) {
        for i in 0..6u64 {
            let a = PI * (1.1 + noise(seed, 100 + i) * 0.5);
            let p = Point::new(c0.x + a.cos() * rx * 0.88, c0.y + a.sin() * ry * 0.85);
            pen::circle(cx, p, 2.5 + noise(seed, 110 + i) * 2.5, mix(c("#3f7a3f"), c("#7fbf5a"), noise(seed, 120 + i)).with_alpha(0.85));
        }
    }
}

// ----- The live voice: a waveform on the water -----

fn waveform(ui: &Ui, fs: &Fs) -> El {
    let people = stage::people(fs);
    let now = stage::now(fs);
    let tick = Signal::new(0u64);
    let el = w::canvas(ui, move |cx| {
        tick.get();
        let room = now.with(|n| n.as_ref().and_then(|n| n.voice_room));
        let since = now.with(|n| n.as_ref().and_then(|n| n.since));
        let voices: Vec<(f32, Color)> = people.with(|v| {
            v.iter()
                .filter(|p| room.is_some() && p.room == room)
                .map(|p| (p.level.max(if p.speaking { 0.5 } else { 0.0 }), kit::hsl((hash(&p.fp) % 360) as f32 / 360.0, 0.7, 0.68)))
                .collect()
        });
        let wd = cx.size.width;
        let mid = cx.size.height / 2.0;
        let t = kit::time(cx);
        let loud: f32 = voices.iter().map(|v| v.0).sum::<f32>().min(1.6);
        // A shimmer while quiet; peaks from each talking voice.
        let mut pts_top = Vec::new();
        let mut pts_bot = Vec::new();
        let n = 90;
        for i in 0..=n {
            let f = i as f32 / n as f32;
            let x = 20.0 + f * (wd - 40.0);
            let env = (f * PI).sin().powf(0.8);
            let mut a = 1.2 + 0.8 * (f * 37.0 + t * 3.0).sin().abs();
            for (k, (lv, _)) in voices.iter().enumerate() {
                if *lv > 0.0 {
                    let fr = 23.0 + k as f32 * 7.0;
                    a += lv * 42.0 * ((f * fr - t * (6.0 + k as f32)).sin() * (f * fr * 0.37 + t * 2.0 + k as f32).cos()).abs();
                }
            }
            let a = a * env;
            pts_top.push(Point::new(x, mid - a));
            pts_bot.push(Point::new(x, mid + a));
        }
        if room.is_some() {
            let tint = voices.iter().filter(|v| v.0 > 0.0).map(|v| v.1).next().unwrap_or(ink::glow());
            let col = mix(ink::glow(), tint, 0.35);
            pen::glow(cx, Point::new(wd / 2.0, mid), wd * 0.45 * (0.4 + loud * 0.4), col.with_alpha(0.12 + 0.18 * loud.min(1.0)));
            let mut shape = pts_top.clone();
            shape.extend(pts_bot.iter().rev());
            pen::solid(cx, pen::poly(&shape, true), col.with_alpha(0.28));
            // Vertical strokes give it the look of a live meter.
            for (a, b) in pts_top.iter().zip(&pts_bot).step_by(2) {
                pen::stroke(cx, pen::poly(&[*a, *b], false), 1.6, col.with_alpha(0.9));
            }
            pen::stroke(cx, pen::poly(&[Point::new(16.0, mid), Point::new(wd - 16.0, mid)], false), 1.0, col.with_alpha(0.6));
            let clock = since.map(stage::clock).unwrap_or_default();
            cx.text(&clock, Point::new(wd / 2.0, mid - 54.0), Vec2::new(0.5, 1.0), TextPaint { size: 15.0, weight: 600.0, color: c("#d8fff4"), mono: true });
            if loud > 0.0 {
                let _ = cx.ambient_at(MOVING_FPS);
            }
        }
    })
    .semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Image).hidden(true))
    .pass_through();
    // The clock over the waveform moves on each second.
    let (el, secs) = kit::seconds(el);
    let _ = remedy_ui::reactive::Effect::new(move || tick.set(secs.get()));
    el
}

// ----- The pier at "now": your voice room -----

fn pier(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let people = stage::people(fs);
    let now = stage::now(fs);
    let key = Memo::new(move || {
        let room = now.with(|n| n.as_ref().and_then(|n| n.voice_room.map(|r| (r, n.voice_room_name.clone()))));
        let leaves: Vec<u32> = people.with(|v| v.iter().filter(|p| room.as_ref().is_some_and(|r| p.room == Some(r.0))).map(|p| p.leaf).collect());
        (room, leaves)
    });
    let (u, f) = (ui.clone(), fs.clone());
    // The deck and what is on it give way on a short river, so the people scroll on the pier
    // instead of running below the window.
    let deck = kit::rebuild(w::column(ui).fill_width().layout(|l| l.min_height = Length::Px(0.0)), key, move |(room, leaves)| {
        let sign = match room {
            Some((_, name)) => tf!("{} (voice)", name),
            None => t("Not in a voice node").to_owned(),
        };
        let sign = w::text(&u, sign).variant("strong").nowrap();
        let sign = u.el("river_sign").padding(Insets::symmetric(unit, unit * 3.0)).style(StylePatch::new().background(c("#3a2414")).radius(6.0).border(c("#8a5a34")).border_width(1.0)).child(sign);
        // Room over, under and between the rows for a seat to ride with its volume (LIFT each
        // way) without leaving the pier or covering the row beside it.
        let mut grid = w::wrap(&u).gap(unit * 2.0).justify(Justify::Center).fill_width().padding(Insets::symmetric(LIFT + 6.0, 0.0)).layout(|l| l.gap.1 = 2.0 * LIFT);
        let shown = if leaves.len() > 9 { 8 } else { leaves.len() };
        for leaf in leaves.iter().take(shown) {
            grid = grid.child(person_on_pier(&u, &f, people, *leaf));
        }
        if leaves.len() > shown {
            let rest = leaves[shown..].to_vec();
            let names = Memo::new(move || people.with(|v| rest.iter().filter_map(|l| v.iter().find(|p| p.leaf == *l)).map(|p| p.name.clone()).collect::<Vec<_>>().join(", ")));
            let n = leaves.len() - shown;
            let more = w::text(&u, format!("+{n}")).variant("strong").padding(Insets::symmetric(unit * 2.0, unit * 3.0)).style(StylePatch::new().background(c("#2a1a0e")).radius(16.0));
            let more = more.semantics(move || remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Group).label(tf!("{} more: {}", n, names.get())));
            grid = grid.child(more);
        }
        let mut col = w::column(&u).fill_width().align(Align::Center).gap(unit * 2.0).layout(|l| l.min_height = Length::Px(0.0)).child(sign);
        if room.is_none() {
            col = col.child(w::text(&u, t("Follow a branch to a voice node to step onto the pier.")).variant("small")
                .style(StylePatch::new().background(c("#2a1a0e")).radius(8.0).padding(Insets::symmetric(unit, unit * 2.0))));
        }
        col.child(w::scroll(&u).fill_width().child(grid))
    });
    let (top, _) = (RULER + BANK - 30.0, 0.0);
    w::column(ui)
        .width(PIER)
        .layout(|l| {
            l.shrink = 0.0;
            l.min_height = Length::Px(0.0);
        })
        .padding(Insets { top, bottom: BANK - 40.0, start: unit * 4.0, end: unit * 4.0 })
        .paint(|cx| {
            let r = Rect::from_origin_size(Point::ZERO, cx.size);
            let key = 0x91e7_u64 ^ ((cx.size.width as u64) << 20) ^ (cx.size.height as u64);
            if !art::slot(cx, ID, "pier", r) {
                cx.cached(crate::themes::palette::salt() ^ key, |cx| draw_pier(cx, r));
            }
        })
        .child(deck)
        .semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Group).label(t("The pier: your voice node")))
}

fn draw_pier(cx: &mut PaintCx<'_>, r: Rect) {
    let (top, bottom) = bands(r.height());
    // A raft-like dock standing in the water (the river runs on behind and below it).
    let deck = Rect::new(r.min.x + 24.0, top + 22.0, r.max.x - 20.0, (bottom - 26.0).max(top + 120.0));
    // Posts in the water, with ripples.
    for x in [deck.min.x + 10.0, deck.max.x - 14.0] {
        {
            let y = deck.max.y - 6.0;
            pen::rect(cx, Rect::new(x - 7.0, y - 10.0, x + 7.0, y + 26.0), 3.0, pen::linear(Point::new(x - 7.0, 0.0), Point::new(x + 7.0, 0.0), &[(0.0, c("#4a2f1a")), (0.5, c("#7a5232")), (1.0, c("#2e1c0f"))]));
            pen::stroke(cx, pen::ellipse(Point::new(x, y + 24.0), 14.0, 3.5), 1.4, ink::foam().with_alpha(0.5));
        }
    }
    // The deck's shadow on the water, then the planks.
    pen::rect(cx, Rect::new(deck.min.x + 10.0, deck.min.y + 14.0, deck.max.x + 10.0, deck.max.y + 14.0), 8.0, Brush::Solid(Color::BLACK.with_alpha(0.4)));
    // Planks lie along the pier, and so does their grain.
    let grain = tex::make("river-planks", 256, 384, |x, y| {
        let plank = (x * 6.0).floor();
        let bend = tex::fbm(71 + plank as u32, x * 4.0, y * 4.0, 2) * 4.0;
        let g = tex::fbm(91 + plank as u32, x * 60.0 + bend, y * 3.5, 3) * 0.75 + tex::fbm(81 + plank as u32, plank, y * 1.5, 1) * 0.25;
        let seam = ((x * 6.0).fract() < 0.06) as u8 as f32;
        let base = mix(c("#5a3a22"), c("#946640"), g);
        mix(base, c("#1e120a"), seam * 0.85)
    });
    cx.list.push_clip(deck, remedy_ui::core::CornerRadii::all(6.0));
    art::draw(cx, &grain, deck, false);
    pen::rect(cx, deck, 0.0, pen::linear(deck.min, Point::new(deck.min.x, deck.max.y), &[(0.0, Color::WHITE.with_alpha(0.08)), (1.0, Color::BLACK.with_alpha(0.35))]));
    // Nail heads in rows.
    let mut y = deck.min.y + 12.0;
    while y < deck.max.y {
        for k in 0..6 {
            let x = deck.min.x + (k as f32 + 0.5) * deck.width() / 6.0;
            pen::circle(cx, Point::new(x, y), 1.4, c("#24170d"));
        }
        y += 48.0;
    }
    cx.list.pop_clip();
    pen::stroke(cx, pen::rounded(deck, 6.0), 2.0, c("#2a1a0e"));
    pen::stroke(cx, pen::poly(&[Point::new(deck.min.x + 6.0, deck.min.y + 1.5), Point::new(deck.max.x - 6.0, deck.min.y + 1.5)], false), 1.5, c("#d29a68").with_alpha(0.5));
    // A lantern on the corner post: a warm glow.
    let lamp = Point::new(deck.min.x + 6.0, deck.min.y + 8.0);
    pen::glow(cx, lamp, 46.0, c("#ffc46b").with_alpha(0.35));
    pen::circle(cx, lamp, 4.5, c("#ffd98f"));
}

/// One person on the pier: their picture, their name; others set how loud they are for you
/// by dragging up or down or with the arrow keys.
fn person_on_pier(ui: &Ui, fs: &Fs, people: Memo<Vec<Person>>, leaf: u32) -> El {
    let one = kit::person(people, leaf);
    let first = remedy_ui::reactive::untrack(|| one.get());
    let (fp, name) = first.as_ref().map(|p| (p.fp.clone(), p.name.clone())).unwrap_or_default();
    let side = 48.0;
    let pic = stage::avatar(ui, fs, &fp, &name, side).style(StylePatch::new().radius(side / 2.0));
    let ring = ui
        .el("river_person")
        .width(side + 16.0)
        .height(side + 16.0)
        .layout(|l| l.shrink = 0.0)
        .row()
        .align(Align::Center)
        .justify(Justify::Center)
        .paint(move |cx| {
            let Some(p) = one.get() else { return };
            let c0 = Point::new(cx.size.width / 2.0, cx.size.height / 2.0);
            let r0 = side / 2.0;
            pen::fill(cx, pen::ellipse(Point::new(c0.x, c0.y + r0 + 4.0), r0 * 0.9, 4.0), Brush::Solid(Color::BLACK.with_alpha(0.45)));
            let talking = p.speaking || p.level > 0.05;
            if talking {
                let tt = kit::time(cx);
                for k in 0..2 {
                    let ph = (tt * 1.1 + k as f32 / 2.0).fract();
                    pen::stroke(cx, Path::circle(c0, r0 + 2.0 + ph * 8.0), 2.0, ink::glow().with_alpha((1.0 - ph) * (0.4 + 0.6 * p.level.max(0.4))));
                }
                let _ = cx.ambient_at(MOVING_FPS);
            }
            if p.muted || p.muted_for_me {
                let at = Point::new(c0.x + r0 * 0.75, c0.y + r0 * 0.7);
                pen::circle(cx, at, 7.5, c("#2b1010"));
                pen::stroke(cx, pen::poly(&[Point::new(at.x - 3.5, at.y - 3.5), Point::new(at.x + 3.5, at.y + 3.5)], false), 1.8, c("#ff8a8a"));
                pen::stroke(cx, pen::poly(&[Point::new(at.x + 3.5, at.y - 3.5), Point::new(at.x - 3.5, at.y + 3.5)], false), 1.8, c("#ff8a8a"));
            } else {
                pen::stroke(cx, Path::circle(c0, r0 + 1.5), if talking { 3.0 } else { 1.2 }, if talking { ink::glow() } else { c("#d9c3a5").with_alpha(0.5) });
            }
        })
        .child(pic);
    let mut label = name.clone();
    if first.as_ref().is_some_and(|p| p.you) {
        label.push_str(t(" (you)"));
    }
    let words = w::text(ui, kit::short(&label, 14)).variant("small").nowrap().padding(Insets::symmetric(1.0, 6.0)).style(StylePatch::new().background(c("#2a1a0e")).radius(6.0));
    kit::seat(w::column(ui).align(Align::Center).gap(2.0).child(ring).child(words), fs, one, LIFT)
}

// ----- Branches: the other rooms -----

/// The banks' branches: rooms split between the far bank (`side` 0) and the near one (1).
fn branches(ui: &Ui, fs: &Fs, rooms: Memo<Vec<Room>>, side: usize) -> El {
    let unit = ui.theme().spacing.unit;
    let key = Memo::new(move || rooms.get().into_iter().enumerate().filter(|(i, _)| i % 2 == side).map(|(_, r)| r).collect::<Vec<_>>());
    let (u, f) = (ui.clone(), fs.clone());
    let row = kit::rebuild(w::row(ui).fill_width(), key, move |rs| {
        let mut row = w::row(&u).gap(unit * 3.0).padding(Insets::symmetric(0.0, unit * 6.0)).align(if side == 0 { Align::End } else { Align::Start });
        for r in rs {
            row = row.child(branch(&u, &f, r, side == 0));
        }
        row
    });
    w::column(ui)
        .fill_width()
        .height(BANK)
        .layout(|l| l.shrink = 0.0)
        .justify(if side == 0 { Justify::End } else { Justify::Start })
        .child(ui.el("river_branches").scroll().scroll_x().fill_width().layout(|l| l.min_width = Length::Px(0.0)).child(row))
}

/// One room as a branch of the river: a stream curving off the bank with the room's name
/// at its end; pressing follows it (joins a voice room, opens a text room).
fn branch(ui: &Ui, fs: &Fs, r: &Room, far: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let seed = hash(&r.name);
    let (here, voice, count, unread) = (r.here, r.voice, r.people.len(), r.unread);
    let stream = w::canvas(ui, move |cx| {
        let rect = Rect::from_origin_size(Point::ZERO, cx.size);
        if art::slot(cx, ID, if far { "branch-far" } else { "branch-near" }, rect) {
            return;
        }
        let key = seed ^ u64::from(far) ^ (u64::from(here) << 1) ^ ((count as u64) << 4) ^ (u64::from(unread > 0) << 2);
        cx.cached(crate::themes::palette::salt() ^ key, |cx| draw_branch(cx, rect, seed, far, here, voice, count, unread));
    })
    .width(150.0)
    .height(58.0);
    let mut name = r.name.clone();
    if voice && count > 0 {
        name = tf!("{} · {}", name, count);
    } else if unread > 0 {
        name = tf!("{} · {} new", name, unread);
    }
    let words = w::text(ui, kit::short(&name, 20)).variant("small").nowrap();
    let words = ui.el("river_branch_name").padding(Insets::symmetric(1.0, 6.0)).style(StylePatch::new().radius(6.0).background(if here { c("#1f2a4a") } else { ink::bg() })).child(words);
    let body = if far { w::column(ui).align(Align::Center).gap(unit * 0.5).child(words).child(stream) } else { w::column(ui).align(Align::Center).gap(unit * 0.5).child(stream).child(words) };
    let mut label = if voice { tf!("{}, voice node, {} people", r.name, count) } else { tf!("{}, text node", r.name) };
    if unread > 0 {
        label = tf!("{}, {} unread", label, unread);
    }
    if here {
        label = tf!("{}, you are here", label);
    }
    let (f, r2) = (fs.clone(), r.clone());
    let el = kit::press(body, move || label.clone(), move || stage::enter(&f, &r2));
    w::tooltip(&el, if voice { t("Follow this branch: join the voice node") } else { t("Follow this branch: open the node") });
    stage::node_context(fs, el, r.id)
}

#[allow(clippy::too_many_arguments)]
fn draw_branch(cx: &mut PaintCx<'_>, r: Rect, seed: u64, far: bool, here: bool, voice: bool, count: usize, unread: u32) {
    // The stream leaves the river at the bank (bottom for the far bank, top for the near)
    // and curves away to the room's name.
    let (y_river, y_end) = if far { (r.max.y, r.min.y + 6.0) } else { (r.min.y, r.max.y - 6.0) };
    let x0 = r.min.x + 20.0 + noise(seed, 1) * 30.0;
    let x1 = r.center().x;
    let mid = Point::new((x0 + x1) / 2.0 + (noise(seed, 2) - 0.5) * 30.0, (y_river + y_end) / 2.0);
    let pts = [Point::new(x0, y_river), mid, Point::new(x1, y_end)];
    let path = pen::smooth(&pts, false);
    let water = if here { ink::glow() } else { mix(ink::water(), ink::branch(), 0.25) };
    pen::stroke(cx, path.clone(), 13.0, c("#1a1a33"));
    pen::stroke(cx, path.clone(), 9.0, mix(water, Color::BLACK, 0.35));
    pen::stroke(cx, path.clone(), 5.0, water.with_alpha(0.85));
    pen::stroke(cx, path, 1.2, ink::foam().with_alpha(0.6));
    // Little twigs and roots along it, violet like the concept's branches.
    for i in 0..3u64 {
        let f = 0.3 + 0.25 * i as f32;
        let p = Point::new(x0 + (x1 - x0) * f + (noise(seed, 10 + i) - 0.5) * 10.0, y_river + (y_end - y_river) * f);
        let dir = if i % 2 == 0 { 1.0 } else { -1.0 };
        let tip = Point::new(p.x + dir * (12.0 + noise(seed, 20 + i) * 14.0), p.y + (y_end - y_river) * 0.18);
        pen::stroke(cx, pen::smooth(&[p, Point::new((p.x + tip.x) / 2.0, p.y + (tip.y - p.y) * 0.3), tip], false), 1.6, ink::branch().with_alpha(0.65));
    }
    // The room's mark at the stream's end: a pool, with people as dots or a new-message
    // star.
    let end = Point::new(x1, y_end);
    pen::glow(cx, end, 14.0, water.with_alpha(0.4));
    pen::fill(cx, pen::ellipse(end, 9.0, 5.0), pen::radial(end, 9.0, &[(0.0, mix(water, Color::WHITE, 0.4)), (1.0, water)]));
    if voice {
        for k in 0..count.min(6) {
            let a = TAU * k as f32 / count.clamp(1, 6) as f32;
            pen::circle(cx, kit::on_circle(end, 14.0, a), 2.0, c("#ffe6b0"));
        }
    }
    if unread > 0 {
        pen::glow(cx, Point::new(end.x + 16.0, end.y), 7.0, c("#ffd36e").with_alpha(0.9));
    }
}

// ----- The dock: the composer and the controls -----

fn dock(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let mic = kit::mic(fs);
    let held = Signal::new(false);
    let (u, f3) = (ui.clone(), fs.clone());
    let hold = show(ui, move || mic.get().mode == VoiceMode::Ptt, move || {
        kit::hold(w::text(&u, t("Hold to talk")).variant("small").nowrap().padding(Insets::symmetric(unit, unit * 3.0)).style(StylePatch::new().radius(14.0)), &f3, held)
    })
    .el();
    let controls = w::wrap(ui)
        .gap(unit * 2.0)
        .align(Align::Center)
        .grow(1.0)
        .child(crate::views::voice::mic_button(ui, fs))
        .child(crate::views::voice::deafen_button(ui, fs))
        .child(crate::views::voice::talk_mode(ui, fs))
        .child(hold)
        .child(stage::share_controls(ui, fs));
    let composer = ui
        .el("river_composer")
        .column()
        .width(460.0)
        .layout(|l| l.shrink = 1.0)
        .padding(Insets::all(unit * 2.0))
        .style(StylePatch::new().radius(16.0).background(ink::card()).border(ink::glow()).border_width(1.5))
        .child(stage::composer(ui, fs).fill_width());
    w::row(ui).fill_width().gap(unit * 4.0).align(Align::End).child(controls).child(composer)
}
