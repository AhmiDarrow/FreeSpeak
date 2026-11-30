//! The Constellation theme (docs/design/themes.md, docs/design/themes/constellation.jpg):
//! a night sky. Your other rooms, spaces and friends are constellations round the edge
//! (pressing one flies there); in the middle the people in your voice room orbit the
//! conversation, sending ripples while they talk, inside a chain ring locked at the top,
//! "sealed end to end" (pressed, it opens the full safety number); the newest message is a
//! glowing bubble at the centre, and one floating composer carries emoji, GIFs, files and
//! the microphone, with the other controls under it.
//!
//! It takes the person's skin: the sky is drawn from the skin's background and accent.
//! Narrow windows get Traditional's screen in the skin: the ring needs a desk window's room.

use std::f32::consts::{PI, TAU};
use std::time::Duration;

use freespeak_core::voice::VoiceMode;
use remedy_ui::core::{Color, Insets, Point, Rect, Size, Vec2};
use remedy_ui::layout::{Align, Justify, Length, Position, AUTO};
use remedy_ui::paint::{Affine, Brush, Item, Path};
use remedy_ui::reactive::{Memo, Signal};
use remedy_ui::stage::{orbit, OrbitOptions};
use remedy_ui::style::{ensure_contrast, StylePatch, Theme};
use remedy_ui::widgets as w;
use remedy_ui::{show, El, PaintCx, Ui, Window};

use crate::fs::Fs;
use crate::lang::t;
use crate::stage::{self, Person, Place, Room};
use crate::themes::common;
use crate::themes::terrarium::kit::{self, art, hash, mix, noise, pen, tex};
use crate::themes::MOVING_FPS;
use crate::themes::ThemeInfo;
use crate::tf;

const ID: &str = "constellation";

pub fn info() -> ThemeInfo {
    ThemeInfo {
        id: ID,
        name: "Constellation",
        blurb: "Nodes and hubs are constellations; your node's people orbit the conversation.",
        accepts_skins: true,
        tune,
        narrow: false,
        stage,
    }
}

fn tune(t: &mut Theme) {
    t.radii.medium = t.radii.medium.max(12.0);
    t.radii.large = t.radii.large.max(20.0);
}

/// The sky's colours from the skin: deep from the background, a glow from the accent.
#[derive(Clone, Copy, PartialEq)]
struct Sky {
    deep: Color,
    high: Color,
    glow: Color,
    star: Color,
    dark: bool,
}

fn sky(t: &Theme) -> Sky {
    let bg = t.colors.bg;
    let dark = bg.luminance() < 0.3;
    // A light skin gets a dusk sky in its own colours; a dark one a night sky.
    let deep = if dark { mix(bg, Color::BLACK, 0.35) } else { mix(bg, t.colors.accent, 0.12) };
    let high = mix(deep, t.colors.accent, if dark { 0.22 } else { 0.25 });
    Sky { deep, high, glow: t.colors.accent, star: if dark { Color::WHITE } else { mix(t.colors.text, t.colors.accent, 0.4) }, dark }
}

fn key_of(s: &Sky) -> u64 {
    hash(&format!("{}{}{}", s.deep.to_hex(), s.high.to_hex(), s.glow.to_hex()))
}

// ----- The stage -----

fn stage(ui: &Ui, fs: &Fs, win: &Window) -> El {
    let unit = ui.theme().spacing.unit;
    let history = Signal::new(false);
    // The padlock's label on the chain opens the full safety number; the strip shows it.
    let show_safety = Signal::new(false);
    let middle = w::row(ui)
        .grow(1.0)
        .fill_width()
        .align(Align::Stretch)
        .layout(|l| l.min_height = Length::Px(0.0))
        .child(edge(ui, fs, 0))
        .child(centre(ui, fs, show_safety).grow(1.0))
        .child(edge(ui, fs, 1));
    let (u, f) = (ui.clone(), fs.clone());
    let panel = show(ui, move || history.get(), move || earlier(&u, &f)).el();
    let body = w::row(ui).grow(1.0).fill_width().align(Align::Stretch).layout(|l| l.min_height = Length::Px(0.0)).child(middle.grow(1.0)).child(panel);
    let content = w::column(ui)
        .grow(1.0)
        .fill_width()
        .layout(|l| l.min_height = Length::Px(0.0))
        .child(stage::trust_strip_bare(ui, fs, show_safety))
        .child(stage::share_stage(ui, fs, win))
        .child(body)
        .child(dock(ui, fs, history).padding(Insets { top: unit * 2.0, bottom: unit * 4.0, start: unit * 4.0, end: unit * 4.0 }));
    let sky_el = w::canvas(ui, |cx| {
        let s = sky(cx.theme);
        cx.cached(key_of(&s) ^ 0x5b1, |cx| paint_sky(cx, s));
    })
    .pass_through();
    let twinkle = w::canvas(ui, twinkles).pass_through().isolate_paint();
    w::stack(ui, [sky_el, twinkle, content]).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0))
}

fn paint_sky(cx: &mut PaintCx<'_>, s: Sky) {
    let r = Rect::from_origin_size(Point::ZERO, cx.size);
    if art::slot(cx, ID, "sky", r) {
        return;
    }
    let neb = tex::make(&format!("constellation-sky-{}", key_of(&s)), 480, 300, |x, y| {
        // Depth: a vertical fall from the deep to the high colour, nebula clouds in two
        // tints, and dust lanes.
        let base = mix(s.deep, mix(s.deep, s.high, 0.5), y);
        let n1 = tex::fbm(101, x * 3.0, y * 2.2, 6);
        let n2 = tex::fbm(202, x * 2.2 + 5.0, y * 3.0, 6);
        let lane = tex::fbm(303, x * 6.0, y * 6.0, 4);
        let cloud1 = ((n1 - 0.48) * 3.0).clamp(0.0, 1.0) * (1.0 - (x - 0.2).abs()).max(0.0);
        let cloud2 = ((n2 - 0.5) * 3.0).clamp(0.0, 1.0) * (x * 1.2 - 0.1).clamp(0.0, 1.0);
        let violet = mix(s.high, Color::new(0.45, 0.25, 0.75, 1.0), 0.55);
        let mut col = mix(base, violet, cloud1 * 0.55);
        col = mix(col, s.high, cloud2 * 0.6);
        col = mix(col, s.deep, ((lane - 0.55) * 2.5).clamp(0.0, 1.0) * 0.6);
        // Faint stars in the texture itself.
        let g = tex::grain(404, x, y, 480);
        if g > 0.985 {
            col = mix(col, s.star, (g - 0.985) * 40.0);
        }
        col
    });
    art::draw(cx, &neb, r, false);
    // Middle-distance stars: small, varied, a few tinted.
    let n = ((r.width() * r.height()) / 3500.0) as u64;
    for i in 0..n {
        let p = Point::new(noise(11, i) * r.width(), noise(12, i) * r.height());
        let size = 0.5 + noise(13, i).powf(3.0) * 1.8;
        let tint = match i % 7 {
            0 => mix(s.star, Color::new(0.6, 0.8, 1.0, 1.0), 0.6),
            1 => mix(s.star, s.glow, 0.5),
            _ => s.star,
        };
        pen::circle(cx, p, size, tint.with_alpha(0.45 + noise(14, i) * 0.5));
    }
    // Bright stars with halos and spikes.
    for i in 0..((n / 18).max(6)) {
        let p = Point::new(noise(21, i) * r.width(), noise(22, i) * r.height());
        let col = if i % 3 == 0 { mix(s.star, s.glow, 0.45) } else { s.star };
        bright_star(cx, p, 2.0 + noise(23, i) * 2.0, col, 0.8);
    }
    // A darker vignette towards the edges.
    let c0 = r.center();
    let rad = r.width().max(r.height()) * 0.75;
    pen::fill(cx, Path::circle(c0, rad), pen::radial(c0, rad, &[(0.0, Color::BLACK.with_alpha(0.0)), (0.7, Color::BLACK.with_alpha(0.0)), (1.0, Color::BLACK.with_alpha(if s.dark { 0.45 } else { 0.15 }))]));
}

/// A star with a halo and four soft spikes.
fn bright_star(cx: &mut PaintCx<'_>, p: Point, r: f32, col: Color, strength: f32) {
    pen::glow(cx, p, r * 7.0, col.with_alpha(0.35 * strength));
    for (dx, dy) in [(1.0, 0.0), (0.0, 1.0)] {
        let a = Point::new(p.x - dx * r * 6.0, p.y - dy * r * 6.0);
        let b = Point::new(p.x + dx * r * 6.0, p.y + dy * r * 6.0);
        let mut path = Path::new();
        path.move_to(a);
        path.line_to(b);
        cx.list.push(Item::StrokePath {
            path,
            stroke: remedy_ui::paint::Stroke::new(r * 0.45),
            brush: pen::linear(a, b, &[(0.0, col.with_alpha(0.0)), (0.5, col.with_alpha(0.75 * strength)), (1.0, col.with_alpha(0.0))]),
        });
    }
    pen::circle(cx, p, r, mix(col, Color::WHITE, 0.6));
}

/// A few stars that twinkle (still under reduced motion).
fn twinkles(cx: &mut PaintCx<'_>) {
    let _ = cx.ambient_at(8);
    let s = sky(cx.theme);
    let t = kit::time(cx);
    let r = Rect::from_origin_size(Point::ZERO, cx.size);
    for i in 0..26u64 {
        let p = Point::new(noise(31, i) * r.width(), noise(32, i) * r.height());
        let k = 0.5 + 0.5 * (t * (0.7 + noise(33, i) * 1.4) + i as f32 * 2.1).sin();
        pen::glow(cx, p, 3.0 + 5.0 * k, s.star.with_alpha(0.25 + 0.5 * k));
        pen::circle(cx, p, 0.9 + 0.6 * k, s.star.with_alpha(0.6 + 0.4 * k));
    }
}

// ----- Round the edge: the constellations -----

/// Something the sky's edge shows.
#[derive(Clone, Debug, PartialEq)]
enum Star {
    Room(Room),
    Place(Place),
}

/// The left (`side` 0) or right (1) edge: every other room, then every other space.
fn edge(ui: &Ui, fs: &Fs, side: usize) -> El {
    let rooms = stage::rooms(fs);
    let places = stage::places(fs);
    let key = Memo::new(move || {
        let mut all: Vec<Star> = rooms.get().into_iter().map(Star::Room).collect();
        all.extend(places.get().into_iter().filter(|p| !p.here).map(Star::Place));
        all.into_iter().enumerate().filter(|(i, _)| i % 2 == side).map(|(_, s)| s).collect::<Vec<_>>()
    });
    let (u, f) = (ui.clone(), fs.clone());
    let unit = ui.theme().spacing.unit;
    let list = kit::rebuild(w::column(ui).fill_width(), key, move |stars| {
        let mut col = w::column(&u).fill_width().gap(unit * 3.0).align(Align::Center).padding(Insets::symmetric(unit * 4.0, unit * 2.0));
        for s in stars {
            col = col.child(constellation(&u, &f, s));
        }
        col
    });
    w::scroll(ui).width(214.0).layout(|l| {
        l.shrink = 0.0;
        l.grow = 0.0;
    })
    .child(list)
}

/// One constellation: a seeded shape of stars joined by glowing lines, its name under it;
/// pressing flies there (joins a voice room, opens a text room, goes to a space).
fn constellation(ui: &Ui, fs: &Fs, s: &Star) -> El {
    let unit = ui.theme().spacing.unit;
    let (name, seed, lit, count, unread, voice, here, kind) = match s {
        Star::Room(r) => (r.name.clone(), hash(&r.name), r.here || !r.people.is_empty(), r.people.len(), r.unread, r.voice, r.here, if r.voice { 0 } else { 1 }),
        Star::Place(p) => (p.name.clone(), hash(&p.name), false, 0, 0, false, false, if p.friend { 3 } else { 2 }),
    };
    let pic = w::canvas(ui, move |cx| {
        let sk = sky(cx.theme);
        let r = Rect::from_origin_size(Point::ZERO, cx.size);
        let key = seed ^ key_of(&sk) ^ (u64::from(lit) << 1 | u64::from(here) << 2 | u64::from(unread > 0) << 3) ^ (count as u64) << 8;
        if !art::slot(cx, ID, &format!("constellation-{kind}"), r) {
            cx.cached(key, |cx| draw_constellation(cx, r, seed, sk, lit, here, count, unread, kind));
        }
    })
    .width(176.0)
    .height(96.0);
    let detail = match s {
        Star::Room(r) if r.voice && r.here => tf!("You are here · {}", r.people.len()),
        Star::Room(r) if r.voice => tf!("Voice · {} here", r.people.len()),
        Star::Room(r) if r.unread > 0 => tf!("{} unread", r.unread),
        Star::Room(r) if r.here => t("Open now").to_owned(),
        Star::Room(_) => t("Text node").to_owned(),
        Star::Place(p) if p.friend => t("Friend").to_owned(),
        Star::Place(_) => t("Hub").to_owned(),
    };
    let label = match s {
        Star::Room(r) => {
            let mut l = if r.voice { tf!("{}, voice node, {} people", r.name, r.people.len()) } else { tf!("{}, text node", r.name) };
            if r.unread > 0 {
                l = tf!("{}, {} unread", l, r.unread);
            }
            if r.here {
                l = tf!("{}, you are here", l);
            }
            l
        }
        Star::Place(p) if p.friend => tf!("{}, friend", p.name),
        Star::Place(p) => tf!("{}, hub", p.name),
    };
    let words = w::column(ui)
        .align(Align::Center)
        .gap(0.0)
        .child(w::text(ui, kit::short(&name, 22)).variant("strong").nowrap())
        .child(w::text(ui, detail).variant("small").nowrap());
    let body = w::column(ui).align(Align::Center).gap(unit).child(pic).child(words);
    let (f, s2) = (fs.clone(), s.clone());
    let el = kit::press(body.padding(Insets::all(unit)).style(StylePatch::new().radius(14.0)), move || label.clone(), move || match &s2 {
        Star::Room(r) => stage::enter(&f, r),
        Star::Place(p) => stage::go_to(&f, p),
    });
    w::tooltip(&el, if voice { t("Fly there: join this voice node") } else { t("Fly there") });
    match s {
        Star::Room(r) => stage::node_context(fs, el, r.id),
        Star::Place(_) => el,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_constellation(cx: &mut PaintCx<'_>, r: Rect, seed: u64, s: Sky, lit: bool, here: bool, count: usize, unread: u32, kind: u8) {
    let n = 4 + (seed % 3) as usize;
    let pad = 14.0;
    let pts: Vec<Point> = (0..n)
        .map(|i| {
            // Spread along the width, wandering up and down: shapes read as figures.
            let fx = (i as f32 + 0.2 + noise(seed, i as u64 * 2) * 0.6) / n as f32;
            let fy = 0.15 + noise(seed, i as u64 * 2 + 1) * 0.7;
            Point::new(r.min.x + pad + fx * (r.width() - pad * 2.0), r.min.y + pad + fy * (r.height() - pad * 2.0))
        })
        .collect();
    let line = if here { s.glow } else if lit { mix(s.star, s.glow, 0.6) } else { mix(s.star, s.deep, 0.35) };
    // Lines: a glow under a dashed hairline.
    let mut order: Vec<Point> = pts.clone();
    if kind == 3 {
        // A friend: a closed little loop.
        order.push(pts[0]);
    } else if n > 4 {
        order.push(pts[(seed as usize) % (n - 1)]);
    }
    let path = pen::poly(&order, false);
    pen::stroke(cx, path.clone(), 5.0, line.with_alpha(0.12));
    pen::dashed(cx, path, 1.2, line.with_alpha(0.75), vec![3.0, 4.0]);
    for (i, p) in pts.iter().enumerate() {
        let big = i == (seed as usize) % n;
        let col = match kind {
            0 => mix(s.star, Color::new(0.55, 0.95, 0.85, 1.0), 0.5),
            2 => mix(s.star, Color::new(0.75, 0.6, 1.0, 1.0), 0.55),
            3 => mix(s.star, Color::new(1.0, 0.75, 0.8, 1.0), 0.5),
            _ => s.star,
        };
        bright_star(cx, *p, if big { 2.6 } else { 1.4 + noise(seed, 40 + i as u64) }, col, if lit || here { 1.0 } else { 0.7 });
    }
    // A voice room with people: a ring of tiny dots round its brightest star, one per
    // person (up to twelve).
    let hub = pts[(seed as usize) % n];
    if count > 0 {
        let k = count.min(12);
        for j in 0..k {
            let a = TAU * j as f32 / k as f32 - PI / 2.0;
            pen::circle(cx, kit::on_circle(hub, 11.0, a), 1.6, s.glow);
        }
        pen::stroke(cx, Path::circle(hub, 11.0), 0.8, s.glow.with_alpha(0.5));
    }
    if unread > 0 {
        // A comet: something new has arrived.
        let a = Point::new(hub.x + 22.0, hub.y - 14.0);
        let tail = Point::new(a.x + 22.0, a.y - 10.0);
        let mut p = Path::new();
        p.move_to(a);
        p.line_to(tail);
        cx.list.push(Item::StrokePath { path: p, stroke: remedy_ui::paint::Stroke::new(2.4), brush: pen::linear(a, tail, &[(0.0, Color::new(1.0, 0.86, 0.5, 0.9)), (1.0, Color::new(1.0, 0.86, 0.5, 0.0))]) });
        pen::glow(cx, a, 6.0, Color::new(1.0, 0.9, 0.6, 0.9));
    }
}

// ----- The middle: the ring, the orbit and the bubble -----

/// Who orbits: the people in your voice room, in order.
fn centre(ui: &Ui, fs: &Fs, show_safety: Signal<bool>) -> El {
    let people = stage::people(fs);
    let now = stage::now(fs);
    let key = Memo::new(move || {
        let room = now.with(|n| n.as_ref().and_then(|n| n.voice_room));
        people.with(|v| (room, v.iter().filter(|p| room.is_some() && p.room == room).map(|p| p.leaf).collect::<Vec<_>>()))
    });
    let (u, f) = (ui.clone(), fs.clone());
    // Where the newest message fits inside the orbit, if it does: its width and how tall its
    // words may scroll. Otherwise it is shown under the orbit, clear of the planets.
    let fit: Signal<Option<(f32, f32)>> = Signal::new(None);
    let ring = kit::rebuild(w::column(ui).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0)), key, move |(room, leaves)| {
        ring_view(&u, &f, people, *room, leaves, show_safety, fit)
    });
    let (u, f) = (ui.clone(), fs.clone());
    // Under the orbit it still counts who does not fit on it, and says when nobody orbits.
    let extra = Memo::new(move || key.with(|(room, leaves)| (fit.with(Option::is_none), leaves.len().saturating_sub(32), room.is_some())));
    let under = kit::rebuild(w::column(ui).fill_width().align(Align::Center), extra, move |(shown, rest, in_voice)| {
        if *shown { bubble(&u, &f, *rest, *in_voice, None) } else { w::column(&u) }
    });
    // The voice room's name and clock above the ring.
    let tick = remedy_ui::reactive::Signal::new(0u64);
    let title = w::text(ui, move || {
        tick.get();
        now.with(|n| match n {
            Some(n) if n.voice_room.is_some() => format!("{} · {}", n.voice_room_name, n.since.map(stage::clock).unwrap_or_default()),
            _ => t("Not in a voice node: pick a constellation to fly to one").to_owned(),
        })
    })
    .variant("muted");
    let (title, secs) = kit::seconds(title);
    let _ = remedy_ui::reactive::Effect::new(move || tick.set(secs.get()));
    w::column(ui)
        .grow(1.0)
        .fill_width()
        .align(Align::Center)
        .layout(|l| {
            l.min_width = Length::Px(0.0);
            l.min_height = Length::Px(0.0);
        })
        .child(title)
        .child(ring)
        .child(under)
}

/// The newest message's bubble inside an orbit of size `z` whose innermost ring is at
/// `ring` of the way out: (its width, the most its words scroll) clear of every planet and
/// its name, or `None` when the orbit is too small to hold a readable one.
pub fn bubble_fit(z: Size, ring: f32) -> Option<(f32, f32)> {
    // Half a planet with its name across, and down.
    let (a, b) = ((z.width / 2.0 - 48.0) * ring - 75.0, (z.height / 2.0 - 48.0) * ring - 60.0);
    if a <= 0.0 || b <= 0.0 {
        return None;
    }
    // The bubble's box (its tail included) inside the ellipse the planets leave clear.
    let h = (b * 1.4).min(240.0);
    let w = (2.0 * a * (1.0 - (h / (2.0 * b)).powi(2)).sqrt()).min(320.0);
    (w >= 200.0 && h >= 100.0).then_some((w, h - 80.0))
}

#[allow(clippy::too_many_arguments)]
fn ring_view(ui: &Ui, fs: &Fs, people: Memo<Vec<Person>>, room: Option<u32>, leaves: &[u32], show_safety: Signal<bool>, fit: Signal<Option<(f32, f32)>>) -> El {
    // Up to twelve on the inner orbit and twenty on the outer; the rest are counted.
    let inner = leaves.len().min(12);
    let outer = leaves.len().saturating_sub(12).min(20);
    let rest = leaves.len().saturating_sub(32);
    let mut o = orbit(
        ui,
        t("People in your voice node"),
        OrbitOptions::default().period(Duration::from_secs(150)).rings(if outer > 0 { vec![0.66, 0.98] } else { vec![0.86] }).inset(48.0).start_angle(0.0),
    );
    for (i, leaf) in leaves.iter().take(inner + outer).enumerate() {
        let ring = if i < inner && outer > 0 { 0 } else if outer > 0 { 1 } else { 0 };
        o = o.child_on(ring, seat(ui, fs, people, *leaf, leaves.len() > 12));
    }
    let ring = if outer > 0 { 0.66 } else { 0.86 };
    let (u, f, in_voice) = (ui.clone(), fs.clone(), room.is_some());
    let inside = show(ui, move || fit.with(Option::is_some), move || bubble(&u, &f, rest, in_voice, Some(fit))).el();
    o = o.center(inside);
    let el: El = o.into();
    let el = el.grow(1.0).fill_width();
    // The rings drawn behind: the orbit's glow line, the dashed inner circle and the chain.
    let frame = w::canvas(ui, |cx| {
        let s = sky(cx.theme);
        let key = key_of(&s) ^ 0xc4a1 ^ ((cx.size.width as u64) << 16) ^ (cx.size.height as u64);
        cx.cached(key, |cx| draw_rings(cx, s));
    })
    .pass_through();
    // "Sealed end to end" beside the padlock at the top of the chain.
    let size = Signal::new(Size::ZERO);
    let seal = sealed(ui, fs, show_safety);
    let s2 = seal.clone();
    let seal = seal.bind(move || {
        let z = size.get();
        let (_, cy_r) = chain_radii(Rect::from_origin_size(Point::ZERO, z));
        let top = (z.height / 2.0 - cy_r - 12.0).max(0.0);
        let _ = s2.clone().layout(move |l| {
            l.position = Position::Absolute;
            l.inset = Insets { top, start: z.width / 2.0 + 16.0, end: AUTO, bottom: AUTO };
        });
    });
    w::stack(ui, [frame, el, seal])
        .grow(1.0)
        .fill_width()
        .layout(|l| l.min_height = Length::Px(0.0))
        .on_resize(move |z| {
            if size.is_alive() && fit.is_alive() {
                size.set_if_changed(z);
                fit.set_if_changed(bubble_fit(z, ring));
            }
        })
}

/// The orbit's ellipse radii for a ring area `r` (the orbit widget's ring at 0.86).
fn orbit_radii(r: Rect) -> (f32, f32) {
    ((r.width() / 2.0 - 48.0).max(10.0) * 0.86, (r.height() / 2.0 - 48.0).max(10.0) * 0.86)
}

/// The chain's ellipse radii, just outside the orbit.
fn chain_radii(r: Rect) -> (f32, f32) {
    let (rx, ry) = orbit_radii(r);
    ((rx + 34.0).min(r.width() / 2.0 - 8.0), (ry + 34.0).min(r.height() / 2.0 - 8.0))
}

/// The padlock's words: sealed end to end. Pressing them opens the full safety number and
/// the host's fingerprint in the strip above.
fn sealed(ui: &Ui, fs: &Fs, show_safety: Signal<bool>) -> El {
    let number = stage::safety_short(fs);
    let words = w::text(ui, t("sealed end to end")).nowrap().style(StylePatch::new().weight(600.0));
    let el = kit::switch(words, move || tf!("End-to-end encrypted. Safety number {}", number.clone()), move || show_safety.get(), move || show_safety.update(|o| *o = !*o));
    w::tooltip(&el, t("Press to see the full number and the host's fingerprint. Compare them with the others outside FreeSpeak."));
    el
}

fn draw_rings(cx: &mut PaintCx<'_>, s: Sky) {
    let r = Rect::from_origin_size(Point::ZERO, cx.size);
    if art::slot(cx, ID, "rings", r) {
        return;
    }
    let c0 = r.center();
    // The orbit: a soft glowing ellipse matching the orbit widget's ring.
    let (rx, ry) = orbit_radii(r);
    for (wd, a) in [(10.0, 0.08), (5.0, 0.16), (2.0, 0.7)] {
        pen::stroke(cx, pen::ellipse(c0, rx, ry), wd, s.glow.with_alpha(a));
    }
    // The dashed inner circle round the conversation.
    let inner = (rx.min(ry) * 0.48).max(30.0);
    pen::dashed(cx, Path::circle(c0, inner), 1.2, s.star.with_alpha(0.35), vec![6.0, 7.0]);
    // The chain: links round an ellipse just outside the orbit.
    let (cx_r, cy_r) = chain_radii(r);
    let circumference = PI * (3.0 * (cx_r + cy_r) - ((3.0 * cx_r + cy_r) * (cx_r + 3.0 * cy_r)).sqrt());
    let n = ((circumference / 15.0) as usize).max(12);
    let metal = mix(s.star, Color::new(0.65, 0.7, 0.75, 1.0), 0.6);
    for i in 0..n {
        let a = TAU * i as f32 / n as f32 - PI / 2.0;
        // Leave the top clear for the padlock.
        if (a + PI / 2.0).abs() < 0.12 {
            continue;
        }
        let p = Point::new(c0.x + cx_r * a.cos(), c0.y + cy_r * a.sin());
        let tangent = (cy_r * a.cos()).atan2(-cx_r * a.sin());
        let flat = i % 2 == 0;
        cx.list.push(Item::PushTransform(Affine::rotate(tangent).then(Affine::translate(Vec2::new(p.x, p.y)))));
        let (lx, ly) = if flat { (8.5, 4.2) } else { (8.5, 1.6) };
        let link = pen::ellipse(Point::ZERO, lx, ly);
        pen::stroke(cx, link.clone(), 2.6, Color::BLACK.with_alpha(0.45));
        pen::stroke(cx, link, 1.7, metal.with_alpha(if flat { 0.85 } else { 0.65 }));
        if flat {
            pen::stroke(cx, pen::poly(&[Point::new(-4.0, -3.4), Point::new(3.0, -3.6)], false), 0.8, Color::WHITE.with_alpha(0.6));
        }
        cx.list.push(Item::PopTransform);
    }
    // A padlock where the chain meets at the top.
    let top = Point::new(c0.x, c0.y - cy_r);
    let mut sh = Path::new();
    sh.move_to(Point::new(top.x - 7.0, top.y + 2.0));
    sh.cubic_to(Point::new(top.x - 7.0, top.y - 12.0), Point::new(top.x + 7.0, top.y - 12.0), Point::new(top.x + 7.0, top.y + 2.0));
    pen::stroke(cx, sh, 2.6, metal);
    let body = Rect::new(top.x - 10.0, top.y + 1.0, top.x + 10.0, top.y + 17.0);
    pen::rect(cx, body, 3.0, pen::linear(body.min, body.max, &[(0.0, mix(metal, Color::WHITE, 0.3)), (1.0, mix(metal, Color::BLACK, 0.45))]));
    pen::circle(cx, Point::new(top.x, top.y + 8.0), 2.4, Color::BLACK.with_alpha(0.7));
}

/// One person on the orbit: their picture, their name; ripples while they talk. Others are
/// sliders of how loud they are for you.
fn seat(ui: &Ui, fs: &Fs, people: Memo<Vec<Person>>, leaf: u32, small: bool) -> El {
    let one = kit::person(people, leaf);
    let first = remedy_ui::reactive::untrack(|| one.get());
    let (fp, name) = first.as_ref().map(|p| (p.fp.clone(), p.name.clone())).unwrap_or_default();
    let side = if small { 44.0 } else { 60.0 };
    let pic = stage::avatar(ui, fs, &fp, &name, side).style(StylePatch::new().radius(side / 2.0));
    let disc = ui
        .el("constellation_planet")
        .width(side + 36.0)
        .height(side + 36.0)
        .layout(|l| l.shrink = 0.0)
        .row()
        .align(Align::Center)
        .justify(Justify::Center)
        .paint(move |cx| {
            let Some(p) = one.get() else { return };
            let s = sky(cx.theme);
            let c0 = Point::new(cx.size.width / 2.0, cx.size.height / 2.0);
            let r0 = side / 2.0;
            pen::glow(cx, c0, r0 + 14.0, s.glow.with_alpha(0.18));
            let talking = p.speaking || p.level > 0.05;
            if talking {
                let t = kit::time(cx);
                let level = p.level.max(if p.speaking { 0.5 } else { 0.0 });
                for k in 0..3 {
                    let ph = (t * 0.9 + k as f32 / 3.0).fract();
                    let rr = r0 + 3.0 + ph * 16.0;
                    pen::stroke(cx, Path::circle(c0, rr), 2.0, s.glow.with_alpha((1.0 - ph) * (0.35 + 0.6 * level)));
                }
                let _ = cx.ambient_at(MOVING_FPS);
            }
            // The planet's rim: lit when talking, dashed when muted.
            if p.muted || p.muted_for_me {
                pen::dashed(cx, Path::circle(c0, r0 + 2.5), 2.0, Color::new(1.0, 0.5, 0.45, 0.9), vec![4.0, 4.0]);
                let at = Point::new(c0.x + r0 * 0.75, c0.y + r0 * 0.75);
                pen::circle(cx, at, 8.0, Color::new(0.2, 0.08, 0.08, 1.0));
                pen::stroke(cx, pen::poly(&[Point::new(at.x - 4.0, at.y - 4.0), Point::new(at.x + 4.0, at.y + 4.0)], false), 1.8, Color::new(1.0, 0.55, 0.5, 1.0));
                pen::stroke(cx, pen::poly(&[Point::new(at.x + 4.0, at.y - 4.0), Point::new(at.x - 4.0, at.y + 4.0)], false), 1.8, Color::new(1.0, 0.55, 0.5, 1.0));
            } else {
                pen::stroke(cx, Path::circle(c0, r0 + 2.5), if talking { 3.0 } else { 1.5 }, if talking { s.glow } else { s.star.with_alpha(0.5) });
            }
        })
        .child(pic);
    let mut label = name.clone();
    if first.as_ref().is_some_and(|p| p.you) {
        label.push_str(t(" (you)"));
    }
    let words = w::text(ui, kit::short(&label, 20)).variant("small").nowrap();
    let tag = ui.el("constellation_name").padding(Insets::symmetric(2.0, 8.0)).child(words);
    let body = w::column(ui).align(Align::Center).gap(0.0).child(disc).child(tag);
    kit::seat(body, fs, one, side)
}

/// The newest message, as a speech bubble at the centre; and "+N" when the orbit is full.
/// The bubble glows in the skin's accent, lightened, with dark words on it.
fn bubble_fill(t: &Theme) -> Color {
    mix(t.colors.accent, Color::WHITE, 0.35)
}

fn bubble_ink(t: &Theme) -> Color {
    ensure_contrast(mix(t.colors.accent, Color::BLACK, 0.85), bubble_fill(t), 7.0)
}

/// `fit`, when given, sizes it to sit inside the orbit (see [`bubble_fit`]).
fn bubble(ui: &Ui, fs: &Fs, rest: usize, in_voice: bool, fit: Option<Signal<Option<(f32, f32)>>>) -> El {
    let unit = ui.theme().spacing.unit;
    let said = kit::said(fs);
    let newest = Memo::new(move || said.with(|v| v.iter().rev().find(|s| !s.name.is_empty()).cloned()));
    let (u, f) = (ui.clone(), fs.clone());
    let ink = bubble_ink(&ui.theme());
    let inner = kit::rebuild(w::column(ui).fill_width(), Memo::new(move || newest.get()), move |s| match s {
        Some(s) => w::column(&u)
            .fill_width()
            .gap(unit)
            .child(w::row(&u).gap(unit * 2.0).child(w::text(&u, s.name.clone()).variant("strong")).child(w::text(&u, s.clock()).variant("small").style(StylePatch::new().foreground(ink))))
            .child(kit::body(&u, &f, s)),
        None => w::text(&u, t("No messages yet. Say something below.")).style(StylePatch::new().foreground(ink)),
    });
    let card = ui
        .el("constellation_bubble")
        .column()
        .width(320.0)
        .padding(Insets::all(unit * 3.0))
        .style(StylePatch::new().radius(18.0).background(bubble_fill(&ui.theme())).foreground(bubble_ink(&ui.theme())))
        .paint(|cx| {
            let r = Rect::from_origin_size(Point::ZERO, cx.size);
            let s = sky(cx.theme);
            let fill = bubble_fill(cx.theme);
            if !art::nine(cx, ID, "bubble", 24, r) {
                pen::glow(cx, Point::new(r.center().x, r.center().y), r.width() * 0.7, s.glow.with_alpha(0.16));
                let mut tail = Path::new();
                tail.move_to(Point::new(r.min.x + 28.0, r.max.y - 2.0));
                tail.line_to(Point::new(r.min.x + 14.0, r.max.y + 18.0));
                tail.line_to(Point::new(r.min.x + 48.0, r.max.y - 2.0));
                tail.close();
                pen::solid(cx, tail, fill);
                pen::fill(cx, pen::rounded(r, 18.0), pen::linear(r.min, Point::new(r.min.x, r.max.y), &[(0.0, mix(fill, Color::WHITE, 0.06)), (1.0, fill)]));
                pen::stroke(cx, pen::rounded(r, 18.0), 1.5, s.glow.with_alpha(0.7));
            }
        })
        .child(w::scroll(ui).layout(|l| l.max_height = Length::Px(180.0)).child(inner));
    let card = match fit {
        Some(fit) => {
            let c2 = card.clone();
            card.bind(move || {
                let (wd, words) = fit.get().unwrap_or((320.0, 180.0));
                let _ = c2.clone().width(wd);
                if let Some(sc) = c2.child_elements().into_iter().next() {
                    let _ = sc.layout(move |l| l.max_height = Length::Px(words.min(180.0)));
                }
            })
        }
        // Under the orbit: its usual width, narrower in a narrow window.
        None => card.layout(|l| l.max_width = Length::Percent(1.0)),
    };
    let card = card.semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Group).label(t("The newest message")));
    let mut col = w::column(ui).align(Align::Center).gap(unit * 2.0).child(card);
    if rest > 0 {
        col = col.child(w::text(ui, tf!("+{} more in the node", rest)).variant("small"));
    }
    if !in_voice {
        col = col.child(w::text(ui, t("Nobody orbits until you join a voice node")).variant("small"));
    }
    col
}

// ----- The floating dock: the composer and the controls -----

fn dock(ui: &Ui, fs: &Fs, history: Signal<bool>) -> El {
    let unit = ui.theme().spacing.unit;
    let mic = kit::mic(fs);
    let f1 = fs.clone();
    let mic_label = move || if mic.get().muted { t("Mic off").to_owned() } else { t("Mic on").to_owned() };
    let mic_btn = kit::switch(round(ui, RoundIcon::Mic, move || !mic.get().muted), mic_label, move || !mic.get().muted, move || stage::toggle_mic(&f1));
    w::tooltip(&mic_btn, crate::stage::mic_tip(fs));
    let composer = ui
        .el("constellation_dock")
        .row()
        .align(Align::Center)
        .gap(unit * 2.0)
        .padding(Insets::symmetric(unit * 2.0, unit * 3.0))
        .style(StylePatch::new().radius(24.0))
        .paint(|cx| {
            let r = Rect::from_origin_size(Point::ZERO, cx.size);
            let s = sky(cx.theme);
            if !art::nine(cx, ID, "dock", 24, r) {
                pen::fill(cx, pen::rounded(r, 24.0), Brush::Solid(mix(cx.theme.colors.panel, s.deep, 0.3).with_alpha(0.92)));
                pen::stroke(cx, pen::rounded(r, 24.0), 1.2, s.glow.with_alpha(0.45));
            }
        })
        .child(stage::composer(ui, fs).grow(1.0))
        .child(mic_btn);
    // The rest of the controls, small and round, floating beside the composer.
    let f2 = fs.clone();
    let deaf = kit::switch(round(ui, RoundIcon::Deafen, move || mic.get().deafened), || t("Deafen").to_owned(), move || mic.get().deafened, move || stage::toggle_deafen(&f2));
    w::tooltip(&deaf, t("Stop hearing everyone. Your microphone is not changed."));
    let mut modes = w::row(ui).gap(unit).align(Align::Center);
    for (mode, name) in [(VoiceMode::Ptt, "PTT"), (VoiceMode::Vad, "VAD"), (VoiceMode::Open, t("Open mic"))] {
        let f = fs.clone();
        let pill = ui
            .el("constellation_mode")
            .padding(Insets::symmetric(unit, unit * 3.0))
            .style(StylePatch::new().radius(14.0))
            .child(w::text(ui, name).variant("small").nowrap());
        let pill = pill.variant(move || if mic.get().mode == mode { "selected" } else { "" });
        modes = modes.child(kit::radio(pill, name.to_owned(), move || mic.get().mode == mode, move || stage::set_mode(&f, mode)));
    }
    let modes = modes.semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Group).label(t("Talk by")));
    let held = Signal::new(false);
    let (u, f3) = (ui.clone(), fs.clone());
    let hold = show(ui, move || mic.get().mode == VoiceMode::Ptt, move || kit::hold(round(&u, RoundIcon::Hold, move || held.get()), &f3, held)).el();
    let earlier_btn = kit::switch(w::text(ui, t("Earlier messages")).variant("small").padding(Insets::symmetric(unit, unit * 2.0)), || t("Earlier messages").to_owned(), move || history.get(), move || history.update(|h| *h = !*h));
    let tools = w::wrap(ui)
        .gap(unit * 2.0)
        .align(Align::Center)
        .justify(Justify::Center)
        .child(deaf)
        .child(modes)
        .child(hold)
        .child(stage::share_controls(ui, fs))
        .child(earlier_btn)
        .child(common::settings_button(ui, fs))
        .child(common::leave_button(ui, fs));
    // The composer first, as in the picture, and the rest of the controls under it.
    w::column(ui)
        .fill_width()
        .align(Align::Center)
        .gap(unit * 2.0)
        .child(composer.layout(|l| {
            l.width = Length::Px(680.0);
            l.max_width = Length::Percent(1.0);
        }))
        .child(tools)
}

#[derive(Clone, Copy, PartialEq)]
enum RoundIcon {
    Mic,
    Deafen,
    Hold,
}

/// A round glowing button with a drawn icon, lit while `on()`.
fn round(ui: &Ui, icon: RoundIcon, on: impl Fn() -> bool + 'static) -> El {
    let on = std::rc::Rc::new(on);
    let o2 = on.clone();
    ui.el("constellation_round")
        .width(44.0)
        .height(44.0)
        .layout(|l| l.shrink = 0.0)
        .style(StylePatch::new().radius(22.0))
        .paint(move |cx| {
            let lit = o2();
            let s = sky(cx.theme);
            let c0 = Point::new(cx.size.width / 2.0, cx.size.height / 2.0);
            let r = cx.size.width / 2.0 - 1.0;
            let off = Color::new(1.0, 0.5, 0.45, 1.0);
            if lit {
                pen::glow(cx, c0, r + 8.0, s.glow.with_alpha(0.35));
            }
            pen::fill(cx, Path::circle(c0, r), pen::radial(Point::new(c0.x - 6.0, c0.y - 8.0), r * 1.5, &[(0.0, mix(if lit { s.glow } else { cx.theme.colors.card }, Color::WHITE, 0.25)), (1.0, if lit { mix(s.glow, Color::BLACK, 0.25) } else { cx.theme.colors.card })]));
            pen::stroke(cx, Path::circle(c0, r), 1.2, if lit { mix(s.glow, Color::WHITE, 0.4) } else { s.star.with_alpha(0.35) });
            let ink = if lit { cx.theme.colors.on_accent } else { cx.theme.colors.text };
            match icon {
                RoundIcon::Mic => {
                    let head = Rect::new(c0.x - 5.0, c0.y - 12.0, c0.x + 5.0, c0.y + 3.0);
                    pen::rect(cx, head, 5.0, Brush::Solid(ink));
                    let mut cup = Path::new();
                    cup.move_to(Point::new(c0.x - 9.0, c0.y - 3.0));
                    cup.cubic_to(Point::new(c0.x - 9.0, c0.y + 9.0), Point::new(c0.x + 9.0, c0.y + 9.0), Point::new(c0.x + 9.0, c0.y - 3.0));
                    pen::stroke(cx, cup, 2.0, ink);
                    pen::stroke(cx, pen::poly(&[Point::new(c0.x, c0.y + 7.0), Point::new(c0.x, c0.y + 12.0)], false), 2.0, ink);
                    if !lit {
                        pen::stroke(cx, pen::poly(&[Point::new(c0.x - 12.0, c0.y - 12.0), Point::new(c0.x + 12.0, c0.y + 12.0)], false), 2.6, off);
                    }
                }
                RoundIcon::Deafen => {
                    let mut band = Path::new();
                    band.move_to(Point::new(c0.x - 10.0, c0.y + 4.0));
                    band.cubic_to(Point::new(c0.x - 10.0, c0.y - 14.0), Point::new(c0.x + 10.0, c0.y - 14.0), Point::new(c0.x + 10.0, c0.y + 4.0));
                    pen::stroke(cx, band, 2.2, ink);
                    pen::rect(cx, Rect::new(c0.x - 13.0, c0.y, c0.x - 7.0, c0.y + 10.0), 2.0, Brush::Solid(ink));
                    pen::rect(cx, Rect::new(c0.x + 7.0, c0.y, c0.x + 13.0, c0.y + 10.0), 2.0, Brush::Solid(ink));
                    if lit {
                        pen::stroke(cx, pen::poly(&[Point::new(c0.x - 12.0, c0.y - 12.0), Point::new(c0.x + 12.0, c0.y + 12.0)], false), 2.6, ink);
                    }
                }
                RoundIcon::Hold => {
                    pen::circle(cx, c0, 7.0, ink);
                    pen::stroke(cx, Path::circle(c0, 11.0), 1.5, ink.with_alpha(0.6));
                }
            }
        })
}

// ----- Earlier messages -----

fn earlier(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let said = kit::said(fs);
    let shown = Signal::new(60usize);
    let key = Memo::new(move || {
        let n = shown.get();
        said.with(|v| v.iter().rev().filter(|s| !s.name.is_empty()).take(n).cloned().collect::<Vec<_>>())
    });
    let (u, f) = (ui.clone(), fs.clone());
    let list = kit::rebuild(w::column(ui).fill_width(), key, move |list| {
        let mut col = w::column(&u).fill_width().gap(unit * 2.0);
        for s in list {
            col = col.child(
                w::column(&u)
                    .fill_width()
                    .gap(unit * 0.5)
                    .padding(Insets::all(unit * 2.0))
                    .style(StylePatch::new().radius(12.0))
                    .variant("card")
                    .child(w::row(&u).gap(unit * 2.0).child(w::text(&u, s.name.clone()).variant("strong")).child(w::text(&u, s.clock()).variant("small")))
                    .child(kit::body(&u, &f, s)),
            );
        }
        col
    });
    w::column(ui)
        .width(340.0)
        .layout(|l| {
            l.shrink = 0.0;
            l.min_height = Length::Px(0.0);
        })
        .gap(unit * 2.0)
        .padding(Insets::all(unit * 3.0))
        .variant("panel")
        .child(w::text(ui, t("Earlier messages")).variant("caption"))
        .child(w::scroll(ui).fill_width().child(w::column(ui).fill_width().gap(unit * 2.0).child(list).child(kit::older(ui, fs, said, shown))))
}
