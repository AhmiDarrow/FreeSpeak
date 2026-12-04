//! The Campfire theme (docs/design/themes.md, docs/design/themes/campfire.jpg): a space is
//! a camp seen from above, at night.
//!
//! - Each voice room is a fire in a clearing with people sitting round it (facing the fire:
//!   those beyond it face you, those before it show their backs). Pressing a fire walks
//!   your figure there along the ground, then joins the room (at once under reduced motion).
//! - Text rooms are signboards round the top of the camp; a board with unread messages has
//!   a red-sealed notice pinned to it and its count on its plate, the open one a lit lamp.
//! - The AFK room is the pond; its people sit on the shore.
//! - People not in voice stand at the trailhead by the tents.
//! - Messages hang on a scroll on the right; the bar along the bottom holds the controls.
//! - The camp grows with the rooms: more fires make more clearings, more text rooms more
//!   rows of boards. Crowded fires seat ten and show "+N" (everyone is named to screen
//!   readers).
//! - Ambient motion (flames, sparks, fireflies, the pond's shimmer, light breathing) stops
//!   under reduced motion; states are shapes as well as colours.
//!
//! Art is drawn in code ([`kit`]), static parts once into cached pictures; every piece is
//! also an art slot (`assets/themes/campfire/ASSETS.md`) a person can replace locally.

pub mod kit;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use remedy_ui::core::{Point, Rect, Size};
use remedy_ui::layout::Length;
use remedy_ui::reactive::{untrack, Memo, Signal};
use remedy_ui::stage::{scene, Anchor, Layer, SceneOptions};
use remedy_ui::style::Theme;
use remedy_ui::{El, PaintCx, Ui, Window};

use crate::fs::Fs;
use crate::lang::t;
use crate::stage::{self, Now, Person, Room};
use crate::themes::ThemeInfo;

use kit::{col, dark, fr, light, mix, rnd, Canvas, Deco, Doing, Fixing, Pose, Seat};

pub const ID: &str = "campfire";

pub fn info() -> ThemeInfo {
    ThemeInfo {
        id: ID,
        name: "Campfire",
        blurb: "A camp seen from above: each fire is a voice node, people sit around it, messages hang on a scroll.",
        accepts_skins: false,
        tune,
        narrow: true,
        stage,
    }
}

/// The camp's palette: night greens, firelight and parchment.
pub const PALETTE: [(&str, kit::Rgb); 11] = [
    ("bg", 0x0e1913),
    ("panel", 0x16241b),
    ("card", 0x2c2117),
    ("text", 0xf5ecd8),
    ("muted", 0xd3c4a2),
    ("accent", 0xe8892c),
    ("on_accent", 0x1a0e05),
    ("danger", 0xf0675a),
    ("warn", 0xf2b84b),
    ("ok", 0x8fd174),
    ("line", 0x5a4430),
];

pub fn apply_palette(t: &mut Theme, pal: &[(&str, kit::Rgb)], speaking: kit::Rgb) {
    for (k, v) in pal {
        let c = col(*v);
        match *k {
            "bg" => t.colors.bg = c,
            "panel" => t.colors.panel = c,
            "card" => t.colors.card = c,
            "text" => t.colors.text = c,
            "muted" => t.colors.muted = c,
            "accent" => t.colors.accent = c,
            "on_accent" => t.colors.on_accent = c,
            "danger" => t.colors.danger = c,
            "warn" => t.colors.warn = c,
            "ok" => t.colors.ok = c,
            "line" => t.colors.line = Some(c),
            _ => {}
        }
    }
    t.colors.custom.insert("speaking".into(), col(speaking));
    t.colors.custom.insert("raised".into(), t.colors.card);
    t.colors.custom.insert("rail".into(), t.colors.panel);
    t.radii.small = 2.0;
    t.radii.medium = 3.0;
    t.radii.large = 4.0;
}

fn tune(t: &mut Theme) {
    apply_palette(t, &PALETTE, 0xffd25a);
}

pub const DECO: Deco = Deco {
    bar: 0x3a2a1c,
    bar_dark: 0x1c120b,
    bar_light: 0x6e5034,
    button: 0x5a3d24,
    button_lit: 0xffc04a,
    ink: 0xf6ead2,
    paper: 0x4b3723,
    paper_edge: 0x7d5c37,
    fixing: Fixing::Rods,
};

fn stage(ui: &Ui, fs: &Fs, win: &Window) -> El {
    #[allow(clippy::type_complexity)]
    let build: Rc<dyn Fn(&Ui, &Fs, bool) -> (El, Option<El>, El)> = Rc::new(|ui, fs, wide| {
        let now = stage::now(fs);
        let art = camp_stage(ui, fs);
        let scroll = kit::panel(ui, DECO, kit::notes(ui, fs, DECO, now, false)).paint(scroll_rods);
        let _ = wide;
        (art, None, scroll)
    });
    kit::shell(ui, fs, win, kit::Shell { deco: DECO, bg: 0x0e1913, build })
}

/// The scroll's wooden rods across the top and bottom of the message panel.
fn scroll_rods(cx: &mut PaintCx<'_>) {
    let (w, h) = (cx.size.width, cx.size.height);
    for y in [0.0, h - 10.0] {
        kit::fill(cx, 0.0, y, w, 10.0, col(0x5a3a1e));
        kit::fill(cx, 0.0, y, w, 2.0, col(0x8a6036));
        kit::fill(cx, 0.0, y + 8.0, w, 2.0, col(0x2a180c));
        for x in [0.0, w - 8.0] {
            kit::fill(cx, x, y - 2.0, 8.0, 14.0, col(0x3a2412));
            kit::fill(cx, x + 2.0, y, 4.0, 10.0, col(0xc89a4a));
        }
    }
}

// ----- The camp's layout -----

/// Where everything of the camp goes, in design pixels, for the rooms there are.
#[derive(Clone, Debug, PartialEq)]
pub struct Camp {
    pub w: f32,
    pub h: f32,
    /// Voice rooms as fires: room id and the fire's centre.
    pub fires: Vec<(u32, Point)>,
    /// Text rooms as signboards: room id and the board's top left.
    pub signs: Vec<(u32, Point)>,
    /// How far apart boards stand (a few boards spread out, so their names fit).
    pub sign_gap: f32,
    /// The AFK room's pond.
    pub pond: Option<(u32, Rect)>,
    /// Where people not in voice stand.
    pub trail: Rect,
    pub tents: Vec<Point>,
}

pub const CELL: (f32, f32) = (152.0, 132.0);
const FIRE_HIT_BOTTOM: f32 = 56.0;
const POND_LABEL_RISE: f32 = 22.0;
pub const SIGN: (f32, f32) = (64.0, 60.0);
/// Seats round a fire.
pub const SEATS: usize = 10;
/// People shown at the trailhead.
pub const TRAIL: usize = 12;
/// People shown on the pond's shore.
pub const SHORE: usize = 8;

/// The camp for `rooms` (only their ids, kinds and names matter).
pub fn camp(rooms: &[Room]) -> Camp {
    let afk = rooms.iter().find(|r| kit::is_afk(r)).map(|r| r.id);
    let fires: Vec<u32> = rooms.iter().filter(|r| r.voice && Some(r.id) != afk).map(|r| r.id).collect();
    let texts: Vec<u32> = rooms.iter().filter(|r| !r.voice).map(|r| r.id).collect();
    let n = fires.len().max(1);
    let cols = ((n as f32 * 1.5).sqrt().ceil() as usize).clamp(1, 5).min(n);
    let rows = n.div_ceil(cols);
    // Tight enough that a usual window draws the camp at twice its size or more.
    let w = (cols as f32 * CELL.0 + 60.0).max(400.0);
    let per_row = (((w - 40.0) / SIGN.0).floor() as usize).max(1);
    let sign_rows = texts.len().div_ceil(per_row);
    let band = 14.0 + sign_rows as f32 * SIGN.1;
    let gap = ((w - 40.0) / texts.len().clamp(1, per_row) as f32).clamp(SIGN.0, SIGN.0 * 2.0);
    let mut signs = Vec::new();
    for (i, id) in texts.iter().enumerate() {
        let (r, c) = (i / per_row, i % per_row);
        let in_row = (texts.len() - r * per_row).min(per_row);
        let x0 = (w - in_row as f32 * gap) / 2.0;
        signs.push((*id, Point::new((x0 + c as f32 * gap + (gap - SIGN.0) / 2.0 + 14.0).round(), (10.0 + r as f32 * SIGN.1).round())));
    }
    let y0 = band + 8.0;
    let mut out = Vec::new();
    for (i, id) in fires.iter().enumerate() {
        let (r, c) = (i / cols, i % cols);
        let in_row = (fires.len() - r * cols).min(cols);
        let x0 = (w - in_row as f32 * CELL.0) / 2.0;
        out.push((*id, Point::new((x0 + c as f32 * CELL.0 + CELL.0 / 2.0).round(), (y0 + r as f32 * CELL.1 + 74.0).round())));
    }
    // Leave room between the last fire and the clickable pond name above its shore.
    let by = y0 + rows as f32 * CELL.1 + 16.0;
    let h = by + 104.0;
    let pond = afk.map(|id| (id, Rect::new(34.0, by + 12.0, 34.0 + 150.0, by + 12.0 + 66.0)));
    let trail = Rect::new(w - 214.0, by + 30.0, w - 14.0, by + 96.0);
    let tents = vec![Point::new(w - 214.0, by + 16.0), Point::new(w - 70.0, by + 20.0)];
    Camp { w, h, fires: out, signs, sign_gap: gap, pond, trail, tents }
}

/// Where seat `i` of a fire at `c` is: feet position and whether they face you.
pub fn seat_at(c: Point, i: usize, taken: usize) -> (Point, bool) {
    let n = taken.clamp(5, SEATS) as f32;
    let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::TAU / n + 0.3;
    let (x, y) = (c.x + a.cos() * 48.0, c.y + a.sin() * 34.0 + 4.0);
    (Point::new(x.round(), y.round()), y < c.y + 2.0)
}

/// Where person `i` at the trailhead stands.
pub fn trail_at(r: Rect, i: usize) -> Point {
    let row = i / 6;
    let c = i % 6;
    Point::new((r.min.x + 22.0 + c as f32 * 34.0 + row as f32 * 14.0).round(), (r.min.y + 30.0 + row as f32 * 30.0).round())
}

/// Where person `i` on the pond's shore sits.
pub fn shore_at(r: Rect, i: usize) -> Point {
    let a = std::f32::consts::PI * (0.15 + 0.7 * (i as f32 / (SHORE as f32 - 1.0)));
    let (cx, cy, rx, ry) = (r.center().x, r.center().y, r.width() / 2.0 + 6.0, r.height() / 2.0 + 6.0);
    Point::new((cx - a.cos() * rx).round(), (cy + a.sin() * ry + 2.0).round())
}

/// A walk of your figure from one place to a fire, then joining its room.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Walk {
    from: Point,
    to: Point,
    t: f32,
}

fn camp_stage(ui: &Ui, fs: &Fs) -> El {
    kit::rebuilt(ui, fs, camp_scene)
}

fn camp_scene(ui: &Ui, fs: &Fs, rooms_now: &[Room]) -> (El, Rc<Cell<bool>>) {
    let rooms = stage::rooms(fs);
    let people = stage::people(fs);
    let now = stage::now(fs);
    let camp = Rc::new(camp(rooms_now));
    let (tick, alive) = kit::ticker(ui, Duration::from_millis(110), true);
    let walk: Signal<Option<Walk>> = Signal::new(None);
    let hovers: Vec<(u32, Signal<bool>)> = rooms_now.iter().map(|r| (r.id, Signal::new(false))).collect();
    let hover_of = {
        let h = hovers.clone();
        move |id: u32| h.iter().find(|(i, _)| *i == id).map(|(_, s)| *s)
    };

    let back = {
        let camp = camp.clone();
        move |cx: &mut PaintCx<'_>| {
            let img = kit::slot(ID, "ground", &format!("{:?}", camp_key(&camp)), || ground(&camp));
            kit::put(cx, &img, -MARGIN, -MARGIN, 1.0);
        }
    };
    let live = {
        let camp = camp.clone();
        let hovers = hovers.clone();
        move |cx: &mut PaintCx<'_>| draw_live(cx, &camp, &rooms.get(), &people.get(), now.get().as_ref(), walk.get(), kit::phase(cx, tick), &hovers)
    };
    let mut sc = scene(ui, t("The camp"), Size::new(camp.w, camp.h), SceneOptions::default().pixel_perfect(true)).layer(Layer::paint(back)).layer(Layer::paint(live));

    // Signboards: text rooms.
    for (id, at) in camp.signs.iter().copied() {
        let hover = hover_of(id).unwrap_or(Signal::new(false));
        let name = Memo::new(move || rooms.get().into_iter().find(|r| r.id == id));
        let label = move || name.get().map(|r| if r.unread > 0 { format!("{}  {}", r.name, r.unread) } else { r.name }).unwrap_or_default();
        // Boards stand close together: a name longer than its board ends in "…" (screen
        // readers still hear it whole) rather than running under the next board's.
        let plate = kit::plate(ui, label, 0x241810, 0xf6ead2).truncate().layout(|l| {
            l.shrink = 1.0;
            l.max_width = Length::Percent(1.0);
        });
        let f = fs.clone();
        let spot = kit::hotspot(ui, move || name.get().map(|r| kit::room_words(&r)).unwrap_or_default(), plate, hover, move || stage::open_text(&f, id))
            .justify(remedy_ui::layout::Justify::End);
        let gap = camp.sign_gap;
        sc = sc.place_at(Anchor::rect(at.x + 18.0 - (gap - 8.0) / 2.0, at.y, gap - 8.0, SIGN.1 - 2.0), stage::node_context(fs, spot, id));
    }
    // Fires: voice rooms, with their seats told to screen readers.
    for (id, c) in camp.fires.iter().copied() {
        sc = place_room(ui, fs, sc, id, Rect::new(c.x - 74.0, c.y - 74.0, c.x + 74.0, c.y + FIRE_HIT_BOTTOM), hover_of(id), walk, camp.clone());
        for i in 0..SEATS {
            let words = move || {
                let rs = rooms.get();
                let Some(r) = rs.iter().find(|r| r.id == id) else { return String::new() };
                let n = now.get();
                kit::seat_words(&kit::seat(&kit::people_in(r, &people.get()), SEATS, i), n.as_ref())
            };
            let (p, _) = seat_at(c, i, SEATS);
            sc = sc.place_at(Anchor::rect(p.x - 5.0, p.y - 14.0, 10.0, 14.0), kit::said(ui, words));
        }
    }
    if let Some((id, r)) = camp.pond {
        sc = place_room(ui, fs, sc, id, Rect::new(r.min.x - 8.0, r.min.y - POND_LABEL_RISE, r.max.x + 8.0, r.max.y + 8.0), hover_of(id), walk, camp.clone());
        for i in 0..SHORE {
            let words = move || {
                let rs = rooms.get();
                let Some(r) = rs.iter().find(|r| r.id == id) else { return String::new() };
                kit::seat_words(&kit::seat(&kit::people_in(r, &people.get()), SHORE, i), now.get().as_ref())
            };
            let p = shore_at(r, i);
            sc = sc.place_at(Anchor::rect(p.x - 5.0, p.y - 14.0, 10.0, 14.0), kit::said(ui, words));
        }
    }
    // The trailhead: people not in voice.
    let trail = camp.trail;
    for i in 0..TRAIL {
        let words = move || {
            let idle: Vec<Person> = idle_people(&people.get());
            kit::seat_words(&kit::seat(&idle, TRAIL, i), now.get().as_ref())
        };
        let p = trail_at(trail, i);
        sc = sc.place_at(Anchor::rect(p.x - 5.0, p.y - 14.0, 10.0, 14.0), kit::said(ui, words));
    }
    let el: El = sc.into();
    (el.layout(|l| l.min_height = Length::Px(0.0)), alive)
}

/// A voice room's hotspot: its name plate; pressing walks you there and joins.
#[allow(clippy::too_many_arguments)]
fn place_room(ui: &Ui, fs: &Fs, sc: remedy_ui::stage::Scene, id: u32, r: Rect, hover: Option<Signal<bool>>, walk: Signal<Option<Walk>>, camp: Rc<Camp>) -> remedy_ui::stage::Scene {
    let rooms = stage::rooms(fs);
    let people = stage::people(fs);
    let room = Memo::new(move || rooms.get().into_iter().find(|r| r.id == id));
    let label = move || room.get().map(|r| r.name).unwrap_or_default();
    let plate = kit::plate(ui, label, 0x241810, 0xf6ead2);
    let f = fs.clone();
    let u = ui.clone();
    let press = move || {
        if room.get_untracked().ok().flatten().is_some_and(|r| r.here) || walk.get_untracked().ok().flatten().is_some() {
            return;
        }
        let to = target_of(&camp, id);
        let from = untrack(|| where_you_are(&camp, &rooms.get(), &people.get()));
        match (from, to) {
            (Some(from), Some(to)) if !u.reduced_motion() => start_walk(&u, &f, walk, from, to, id),
            _ => stage::join_voice(&f, id),
        }
    };
    let spot = kit::hotspot(ui, move || room.get().map(|r| kit::room_words(&r)).unwrap_or_default(), plate, hover.unwrap_or(Signal::new(false)), press);
    sc.place_at(Anchor::rect(r.min.x, r.min.y, r.width(), r.height()), stage::node_context(fs, spot, id))
}

/// Where your figure walks to for room `id`: the first seat of its fire, or the shore.
fn target_of(camp: &Camp, id: u32) -> Option<Point> {
    if let Some((_, c)) = camp.fires.iter().find(|(i, _)| *i == id) {
        return Some(seat_at(*c, 0, SEATS).0);
    }
    camp.pond.filter(|(i, _)| *i == id).map(|(_, r)| shore_at(r, 0))
}

fn where_you_are(camp: &Camp, rooms: &[Room], people: &[Person]) -> Option<Point> {
    let you = people.iter().find(|p| p.you)?;
    match you.room.and_then(|id| rooms.iter().find(|r| r.id == id)) {
        Some(r) => target_of(camp, r.id),
        None => Some(trail_at(camp.trail, 0)),
    }
}

fn start_walk(ui: &Ui, fs: &Fs, walk: Signal<Option<Walk>>, from: Point, to: Point, id: u32) {
    let dist = ((to.x - from.x).powi(2) + (to.y - from.y).powi(2)).sqrt();
    let steps = (dist / 9.0).clamp(6.0, 24.0);
    walk.set(Some(Walk { from, to, t: 0.0 }));
    // The figure follows the clock (a step every 40 ms), but never jumps more than two
    // steps at once, so a slow machine still shows the walk instead of a jump.
    fn step(ui: Ui, fs: Fs, walk: Signal<Option<Walk>>, last: std::time::Instant, steps: f32, id: u32) {
        let u = ui.clone();
        ui.after(Duration::from_millis(40), move || {
            let Some(mut w) = walk.get_untracked().ok().flatten() else { return };
            let gone = last.elapsed().as_secs_f32() / 0.04;
            w.t += gone.clamp(1.0, 2.0) / steps;
            if w.t >= 1.0 {
                walk.set(None);
                // The press that started the walk joins, now that the figure is there.
                stage::join_voice(&fs, id);
            } else {
                walk.set(Some(w));
                step(u.clone(), fs, walk, std::time::Instant::now(), steps, id);
            }
        });
    }
    step(ui.clone(), fs.clone(), walk, std::time::Instant::now(), steps, id);
}

fn idle_people(people: &[Person]) -> Vec<Person> {
    let mut v: Vec<Person> = people.iter().filter(|p| p.room.is_none()).cloned().collect();
    v.sort_by(|a, b| b.you.cmp(&a.you).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    v
}

// ----- The art -----

/// How far the ground is drawn past the design on every side, so letterboxing shows forest.
const MARGIN: f32 = 200.0;

fn camp_key(c: &Camp) -> (i32, i32, usize, usize, bool) {
    (c.w as i32, c.h as i32, c.fires.len(), c.signs.len(), c.pond.is_some())
}

const GRASS: [kit::Rgb; 4] = [0x14291c, 0x1b3523, 0x24452b, 0x3a6436];
const DIRT: [kit::Rgb; 4] = [0x2c2018, 0x3c2c1f, 0x4d3a28, 0x66503a];

/// The ground of the whole camp, drawn once: grass, clearings, paths, fire pits, the pond,
/// boards, tents and the forest round it.
fn ground(camp: &Camp) -> Canvas {
    let m = MARGIN as i32;
    let (w, h) = (camp.w as i32 + 2 * m, camp.h as i32 + 2 * m);
    let seed = 0xca3f;
    let mut c = Canvas::new(w, h);
    kit::grass(&mut c, 0, 0, w, h, seed, GRASS);
    let o = |p: Point| (p.x as i32 + m, p.y as i32 + m);

    // Paths: from every fire to the trailhead, and to the pond.
    let trail = o(camp.trail.center());
    let path = |c: &mut Canvas, a: (i32, i32), b: (i32, i32), s: u64| {
        let n = ((b.0 - a.0).abs().max((b.1 - a.1).abs()) / 2).max(1);
        for i in 0..=n {
            let k = i as f32 / n as f32;
            let wob = ((k * 9.0 + s as f32).sin() * 5.0) as i32;
            let (x, y) = (a.0 + ((b.0 - a.0) as f32 * k) as i32 + wob, a.1 + ((b.1 - a.1) as f32 * k) as i32);
            c.haze(x, y, 7, 5, DIRT[1], 0.4);
            if i % 3 == 0 {
                c.set(x - 2 + (rnd(s, i as u64) % 5) as i32, y, DIRT[2]);
            }
        }
    };
    for (i, (_, f)) in camp.fires.iter().enumerate() {
        path(&mut c, o(*f), trail, i as u64 + 3);
    }
    if let Some((_, r)) = camp.pond {
        path(&mut c, o(r.center()), trail, 99);
    }
    // Clearings with a ring of stones, ash and logs round each fire.
    for (i, (_, f)) in camp.fires.iter().enumerate() {
        let (x, y) = o(*f);
        clearing(&mut c, x, y, 70, 52, seed + i as u64);
        // Log benches round the ring.
        for k in 0..5 {
            let a = 0.9 + k as f32 * std::f32::consts::TAU / 5.0;
            let (bx, by) = (x + (a.cos() * 58.0) as i32, y + (a.sin() * 42.0) as i32 + 4);
            log(&mut c, bx - 8, by - 2, 16, seed + k);
        }
        pit(&mut c, x, y);
    }
    // Pond.
    if let Some((_, r)) = camp.pond {
        let (x, y) = o(r.center());
        pond(&mut c, x, y, (r.width() / 2.0) as i32, (r.height() / 2.0) as i32, seed);
    }
    // Signboards.
    for (_, p) in &camp.signs {
        let (x, y) = o(*p);
        board(&mut c, x, y);
    }
    // Tents, a firewood pile, barrels.
    for (i, p) in camp.tents.iter().enumerate() {
        let (x, y) = o(*p);
        c.blit(&tent(i as u64), x - 26, y - 20);
    }
    let (tx, ty) = o(Point::new(camp.trail.min.x, camp.trail.min.y));
    c.blit(&woodpile(), tx + 76, ty - 26);
    c.blit(&barrel(), tx - 18, ty + 30);
    // The forest round the camp: dense in the margin, a few trees inside the edges.
    let inside = |x: i32, y: i32| x > m - 6 && y > m - 10 && x < w - m + 6 && y < h - m + 4;
    let mut trees: Vec<(i32, i32, i32, u64)> = Vec::new();
    let mut k = 0u64;
    let step = 15;
    for gy in (-10..h + 30).step_by(step) {
        for gx in (-10..w + 10).step_by(step) {
            k += 1;
            let (x, y) = (gx + (fr(seed, k) * 12.0) as i32 - 6, gy + (fr(seed, k + 50_000) * 12.0) as i32 - 6);
            let edge = !inside(x, y);
            let near = !inside(x - 30, y) || !inside(x + 30, y) || !inside(x, y + 30) || !inside(x, y - 24);
            let keep = if edge { true } else { near && rnd(seed, k + 9).is_multiple_of(3) };
            if keep && !rnd(seed, k + 11).is_multiple_of(5) {
                trees.push((x, y, 26 + (rnd(seed, k) % 18) as i32, k));
            }
        }
    }
    // Bushes and rocks along the clearing's edges.
    for i in 0..30u64 {
        let (x, y) = ((fr(seed, i + 700) * w as f32) as i32, (fr(seed, i + 800) * h as f32) as i32);
        if inside(x, y) && !near_anything(camp, x - m, y - m) {
            if i % 3 == 0 {
                c.blit(&kit::rock(8 + (i % 5) as i32, 6, i), x, y);
            } else {
                c.blit(&kit::bush(5 + (i % 4) as i32, i, [0x10261a, 0x1c3a26, 0x2c5634, 0x4a7a3e]), x, y);
            }
        }
    }
    kit::flowers(&mut c, m, m, w - 2 * m, h - 2 * m, seed + 5, 60);
    trees.sort_by_key(|t| t.1);
    for (x, y, th, s) in trees {
        let p = kit::pine(th, s);
        // Shadow cast down-right on the ground, then the tree.
        for yy in 0..4 {
            for xx in 0..p.w {
                c.tint(x - p.w / 2 + xx + 3, y + yy, 0x050a08, 0.45);
            }
        }
        c.blit(&p, x - p.w / 2, y - p.h + 2);
    }
    c
}

fn near_anything(camp: &Camp, x: i32, y: i32) -> bool {
    let p = Point::new(x as f32, y as f32);
    let d = |a: Point| ((a.x - p.x).powi(2) + (a.y - p.y).powi(2)).sqrt();
    camp.fires.iter().any(|(_, f)| d(*f) < 90.0)
        || camp.signs.iter().any(|(_, s)| d(Point::new(s.x + 20.0, s.y + 20.0)) < 40.0)
        || camp.pond.is_some_and(|(_, r)| d(r.center()) < 100.0)
        || camp.trail.min.x - 30.0 < p.x && p.y > camp.trail.min.y - 40.0
}

fn clearing(c: &mut Canvas, x: i32, y: i32, rx: i32, ry: i32, seed: u64) {
    for yy in -ry - 4..=ry + 4 {
        for xx in -rx - 4..=rx + 4 {
            let d = (xx as f32 / rx as f32).powi(2) + (yy as f32 / ry as f32).powi(2);
            let grain = fr(seed, ((yy + 99) * 300 + xx + 99) as u64) - 0.5;
            // Trodden pale in the middle, darker outwards, and worn into the grass at its edge:
            // one slope with a little grain, so no shade ends in a line.
            let worn = ((1.0 - d - grain * 0.12) / 0.45).clamp(0.0, 1.0);
            let k = (d / 0.9 + grain * 0.1).clamp(0.0, 1.0);
            let tone = if k < 0.5 { mix(DIRT[2], DIRT[1], k * 2.0) } else { mix(DIRT[1], DIRT[0], k * 2.0 - 1.0) };
            c.tint(x + xx, y + yy, tone, worn * worn * (3.0 - 2.0 * worn));
        }
    }
    for i in 0..60u64 {
        let (px, py) = (x + (fr(seed, i) * 2.0 * rx as f32) as i32 - rx, y + (fr(seed, i + 70) * 2.0 * ry as f32) as i32 - ry);
        let d = ((px - x) as f32 / rx as f32).powi(2) + ((py - y) as f32 / ry as f32).powi(2);
        if d < 0.6 {
            c.set(px, py, if i % 2 == 0 { DIRT[3] } else { DIRT[0] });
        }
    }
}

/// A fire pit: a ring of stones round ash and charred logs.
fn pit(c: &mut Canvas, x: i32, y: i32) {
    c.ellipse(x, y + 2, 15, 10, 0x2a201a);
    c.ellipse(x, y + 2, 11, 7, 0x3e3430);
    c.ellipse(x, y + 2, 7, 4, 0x56483e);
    for k in 0..14 {
        let a = k as f32 * std::f32::consts::TAU / 14.0;
        let (sx, sy) = (x + (a.cos() * 16.0) as i32, y + 2 + (a.sin() * 11.0) as i32);
        c.ellipse(sx, sy, 2, 2, 0x6a6e7c);
        c.set(sx - 1, sy - 1, 0x9a9eac);
        c.set(sx + 1, sy + 1, 0x3c3e4a);
    }
    // Charred logs crossing.
    c.line(x - 8, y + 5, x + 7, y - 1, 0x2a1810);
    c.line(x - 8, y + 4, x + 7, y - 2, 0x4a2c18);
    c.line(x - 7, y - 1, x + 8, y + 5, 0x2a1810);
    c.line(x - 7, y - 2, x + 8, y + 4, 0x5a3820);
}

fn log(c: &mut Canvas, x: i32, y: i32, len: i32, seed: u64) {
    c.rect(x, y, len, 5, 0x5a3a20);
    c.hline(x, y, len, 0x7a5430);
    c.hline(x, y + 4, len, 0x2e1c10);
    for i in 0..len / 4 {
        c.set(x + 2 + i * 4 + (rnd(seed, i as u64) % 2) as i32, y + 2, 0x45301a);
    }
    c.ellipse(x + len, y + 2, 2, 2, 0x9a7448);
    c.set(x + len, y + 2, 0x5a3a20);
    c.vline(x - 1, y + 1, 3, 0x2e1c10);
}

fn pond(c: &mut Canvas, x: i32, y: i32, rx: i32, ry: i32, seed: u64) {
    c.ellipse(x, y, rx + 4, ry + 4, 0x3a3226);
    c.ellipse(x, y, rx, ry, 0x10284a);
    c.haze(x - 8, y - 5, rx - 10, ry - 7, 0x2a5c9c, 0.75);
    // Shore stones.
    for k in 0..28 {
        let a = k as f32 * std::f32::consts::TAU / 28.0 + fr(seed, k) * 0.1;
        let (sx, sy) = (x + (a.cos() * (rx + 3) as f32) as i32, y + (a.sin() * (ry + 3) as f32) as i32);
        let s = 1 + (rnd(seed, k + 3) % 3) as i32;
        c.ellipse(sx, sy, s + 1, s, 0x6a6e7c);
        c.set(sx - 1, sy - 1, 0x9ca0ae);
        c.set(sx + 1, sy + s - 1, 0x3c3e4a);
    }
    // Reeds and lily pads.
    for k in 0..7u64 {
        let rxp = x + rx - 8 + (k as i32 % 3) * 3;
        let ryp = y - ry + 6 + k as i32 * 2;
        c.vline(rxp, ryp - 6, 6, 0x3a6a3a);
        c.rect(rxp, ryp - 8, 1, 2, 0x6a4a2a);
    }
    for k in 0..4u64 {
        let (lx, ly) = (x - rx / 2 + (fr(seed, k + 40) * rx as f32) as i32, y + (fr(seed, k + 50) * ry as f32 * 0.8) as i32);
        c.ellipse(lx, ly, 3, 2, 0x2e6a3a);
        c.set(lx + 1, ly - 1, 0x10284a);
        if k == 1 {
            c.set(lx, ly - 1, 0xe8a0c8);
        }
    }
}

/// A signboard: two posts and a board of planks with scribbled notices.
fn board(c: &mut Canvas, x: i32, y: i32) {
    c.rect(x + 3, y + 10, 3, 24, 0x4a2e18);
    c.rect(x + 30, y + 10, 3, 24, 0x4a2e18);
    c.vline(x + 3, y + 10, 24, 0x6a4424);
    c.rect(x, y + 4, 36, 20, 0x2a180c);
    c.rect(x + 1, y + 5, 34, 18, 0x8a5c32);
    for r in 0..3 {
        c.hline(x + 1, y + 5 + r * 6, 34, 0xa6743e);
        c.hline(x + 1, y + 10 + r * 6, 34, 0x6a4424);
    }
    // Paper notices.
    c.rect(x + 5, y + 8, 10, 12, 0xd8c8a0);
    c.rect(x + 18, y + 7, 12, 9, 0xe6d8b4);
    for l in 0..3 {
        c.hline(x + 6, y + 10 + l * 3, 7, 0x6a5a48);
    }
    c.hline(x + 19, y + 9, 9, 0x6a5a48);
    c.hline(x + 19, y + 12, 7, 0x6a5a48);
    c.set(x + 10, y + 8, 0x8a2a20);
    c.set(x + 24, y + 7, 0x8a2a20);
    // Shadow on the ground.
    c.hline(x + 2, y + 34, 34, 0x0c1a10);
}

fn tent(seed: u64) -> Canvas {
    let (w, h) = (52, 38);
    let mut c = Canvas::new(w, h);
    let canvas = if seed.is_multiple_of(2) { [0x5a3418, 0x8a5428, 0xb07a3c, 0xd09a54] } else { [0x2e3e30, 0x48604a, 0x6a8a62, 0x8aaa7a] };
    for y in 0..h - 4 {
        let half = (y as f32 * 0.78) as i32 + 2;
        for x in -half..=half {
            let tone = if x < -half / 2 { canvas[2] } else if x < half * 2 / 3 { canvas[1] } else { canvas[0] };
            c.set(w / 2 + x, y + 2, tone);
        }
        c.set(w / 2 - half, y + 2, canvas[3]);
        c.set(w / 2, y + 2, canvas[0]);
    }
    // The opening.
    for y in 0..14 {
        let half = y / 2;
        for x in -half..=half {
            c.set(w / 2 + x, h - 16 + y, if x == half { 0x2a1408 } else { 0x120a06 });
        }
    }
    c.vline(w / 2, 0, 4, 0x3a2414);
    // Ropes and pegs.
    c.line(w / 2 - 22, h - 3, 1, h - 1, 0x9a8a6a);
    c.line(w / 2 + 22, h - 3, w - 2, h - 1, 0x9a8a6a);
    let mut c = c.pad(1);
    c.outline(0x140a06, 0x1a0e08);
    c
}

fn woodpile() -> Canvas {
    let mut c = Canvas::new(26, 14);
    for (r, n) in [(0, 2), (1, 3), (2, 4)] {
        for i in 0..n {
            let x = 13 - n * 3 + i * 6;
            let y = 2 + r * 4;
            c.ellipse(x + 2, y + 2, 3, 2, 0x5a3a20);
            c.ellipse(x + 2, y + 2, 2, 1, 0xb0864e);
            c.set(x + 2, y + 2, 0x8a6036);
        }
    }
    let mut c = c.pad(1);
    c.outline(0x140a06, 0x1a0e08);
    c
}

fn barrel() -> Canvas {
    let mut c = Canvas::new(12, 14);
    c.rect(1, 2, 10, 11, 0x6a4424);
    c.rect(1, 2, 3, 11, 0x8a5c32);
    c.rect(8, 2, 3, 11, 0x4a2e18);
    c.ellipse(6, 2, 5, 2, 0x7a5030);
    c.ellipse(6, 2, 3, 1, 0x3a2414);
    for y in [4, 10] {
        c.hline(1, y, 10, 0x2e2a28);
    }
    let mut c = c.pad(1);
    c.outline(0x140a06, 0x1a0e08);
    c
}

/// Flames: frame `f` of 8, 26 by 34, flickering tongues in a warm ramp.
pub fn flames(f: u32, big: bool) -> Canvas {
    let (w, h) = (26, 34);
    let mut c = Canvas::new(w, h);
    let ramp = [0x8a2a18, 0xd8481e, 0xf28a24, 0xffc23a, 0xffe88a, 0xfff8d8];
    let scale = if big { 1.0 } else { 0.72 };
    for x in 0..w {
        let dx = (x - w / 2) as f32 / 10.0;
        if dx.abs() > 1.0 {
            continue;
        }
        let base = (1.0 - dx * dx).powf(0.7);
        let n = fr(77, u64::from(f) * 40 + x as u64);
        let tongue = if (x + f as i32) % 4 == 0 { 0.25 } else { 0.0 };
        let fh = ((base * (0.62 + 0.3 * n) + tongue * base) * (h as f32 - 4.0) * scale) as i32;
        for y in 0..fh {
            let k = y as f32 / fh.max(1) as f32;
            let inner = (1.0 - dx.abs() * 1.3).max(0.0) * (1.0 - k);
            let idx = (inner * 5.5).round() as usize;
            let sway = ((y as f32 * 0.25 + f as f32 * 0.8).sin() * k * 2.0) as i32;
            let t = if k > 0.85 { 0 } else { idx.clamp(1, 5) };
            c.set(x + sway, h - 2 - y, ramp[t]);
        }
    }
    // Sparks.
    for i in 0..3u64 {
        let sx = 6 + (rnd(u64::from(f), i) % 14) as i32;
        let sy = 2 + (rnd(u64::from(f), i + 5) % 10) as i32;
        c.set(sx, sy, if i == 0 { 0xffe88a } else { 0xf28a24 });
    }
    c
}

/// Everything that changes: lights, flames, people, marks and the walk.
#[allow(clippy::too_many_arguments)]
fn draw_live(cx: &mut PaintCx<'_>, camp: &Camp, rooms: &[Room], people: &[Person], now: Option<&Now>, walk: Option<Walk>, ph: u64, hovers: &[(u32, Signal<bool>)]) {
    let breathe = (ph as f32 * 0.35).sin() * 0.06;
    let hovered = |id: u32| hovers.iter().find(|(i, _)| *i == id).is_some_and(|(_, s)| s.get());
    // Night: deepen the edges, then light the camp.
    kit::vignette(cx, camp.w, camp.h, 0x02060a, 0.55);
    // The light below everything with feet, gathered into one blend.
    let mut pools: Vec<kit::Glow> = Vec::new();
    let mut lamp = |at: Point, rx: f32, ry: f32, c: kit::Rgb, a: f32| pools.push(kit::Glow { at, rx, ry, c, a });
    for (_, s) in &camp.signs {
        lamp(Point::new(s.x + 38.0, s.y + 8.0), 22.0, 18.0, 0xffb04a, 0.18);
    }
    for p in &camp.tents {
        lamp(Point::new(p.x, p.y + 6.0), 30.0, 22.0, 0xffa040, 0.12);
    }
    // Sorted drawing: everything with feet, back to front.
    #[allow(clippy::type_complexity)]
    let mut sprites: Vec<(f32, Box<dyn Fn(&mut PaintCx<'_>)>)> = Vec::new();
    let you_walking = walk.is_some();
    for (id, c) in camp.fires.iter().copied() {
        let Some(r) = rooms.iter().find(|r| r.id == id) else { continue };
        let lit = !r.people.is_empty();
        let big = r.here || hovered(id);
        let a = if lit { 0.62 } else { 0.32 } + breathe;
        lamp(Point::new(c.x, c.y), if lit { 96.0 } else { 70.0 }, if lit { 74.0 } else { 54.0 }, 0xff8a2a, a);
        lamp(Point::new(c.x, c.y - 4.0), 30.0, 26.0, 0xffd27a, 0.45 + breathe);
        if hovered(id) {
            lamp(Point::new(c.x, c.y), 70.0, 54.0, 0xfff0c0, 0.18);
        }
        let fl = kit::slot_frame(ID, "flames", 8, (ph + u64::from(id) * 3) as u32, &format!("{}", lit || big), |f| flames(f, lit || big));
        sprites.push((c.y + 3.0, Box::new(move |cx| kit::put(cx, &fl, c.x - 13.0, c.y - 30.0, 1.0))));
        let here = kit::people_in(r, people);
        for i in 0..SEATS {
            let (p, front) = seat_at(c, i, here.len());
            match kit::seat(&here, SEATS, i) {
                Seat::Empty => {}
                Seat::One(person) => {
                    if person.you && you_walking {
                        continue;
                    }
                    let lk = kit::look(&person.fp, person.bot);
                    let d = Doing::of(&person, now);
                    sprites.push((p.y, Box::new(move |cx| kit::person(cx, lk, if front { Pose::Sit } else { Pose::SitBack }, d, p.x, p.y, 1.0, ph))));
                }
                Seat::More(rest) => {
                    let n = rest.len();
                    sprites.push((p.y, Box::new(move |cx| kit::more_token(cx, n, p.x, p.y, 1.0))));
                }
            }
        }
    }
    if let Some((id, r)) = camp.pond {
        // Moonlight on the water: a slow shimmer of light pixels.
        lamp(Point::new(r.center().x - 10.0, r.center().y - 4.0), 50.0, 22.0, 0x5a8ad8, 0.22);
        if hovered(id) {
            lamp(r.center(), 70.0, 34.0, 0xb0d0ff, 0.18);
        }
        let mut shimmer = Vec::new();
        for i in 0..18u64 {
            let x = (r.min.x + 14.0 + fr(5, i) * (r.width() - 28.0)).round();
            let y = (r.min.y + 10.0 + fr(6, i) * (r.height() - 20.0)).round();
            let on = (ph / 3 + i) % 5;
            if on < 2 {
                let len = 2.0 + (rnd(7, i) % 4) as f32;
                shimmer.push((x + on as f32, y, len, if i % 3 == 0 { 0xc8e0ff } else { 0x6a9ae0 }));
            }
        }
        sprites.push((f32::MIN, Box::new(move |cx| {
            for (x, y, len, c) in shimmer.iter().copied() {
                kit::fill(cx, x, y, len, 1.0, col(c));
            }
        })));
        if let Some(room) = rooms.iter().find(|x| x.id == id) {
            let here = kit::people_in(room, people);
            for i in 0..SHORE {
                let p = shore_at(r, i);
                match kit::seat(&here, SHORE, i) {
                    Seat::One(person) if !(person.you && you_walking) => {
                        let lk = kit::look(&person.fp, person.bot);
                        let d = Doing::of(&person, now);
                        sprites.push((p.y, Box::new(move |cx| kit::person(cx, lk, Pose::Sit, d, p.x, p.y, 1.0, ph))));
                    }
                    Seat::More(rest) => {
                        let n = rest.len();
                        sprites.push((p.y, Box::new(move |cx| kit::more_token(cx, n, p.x, p.y, 1.0))));
                    }
                    _ => {}
                }
            }
        }
    }
    let idle = idle_people(people);
    for i in 0..TRAIL {
        let p = trail_at(camp.trail, i);
        match kit::seat(&idle, TRAIL, i) {
            Seat::One(person) if !(person.you && you_walking) => {
                let lk = kit::look(&person.fp, person.bot);
                let d = Doing::of(&person, now);
                sprites.push((p.y, Box::new(move |cx| kit::person(cx, lk, Pose::Stand, d, p.x, p.y, 1.0, ph))));
            }
            Seat::More(rest) => {
                let n = rest.len();
                sprites.push((p.y, Box::new(move |cx| kit::more_token(cx, n, p.x, p.y, 1.0))));
            }
            _ => {}
        }
    }
    if let (Some(wk), Some(you)) = (walk, people.iter().find(|p| p.you)) {
        let p = Point::new((wk.from.x + (wk.to.x - wk.from.x) * wk.t).round(), (wk.from.y + (wk.to.y - wk.from.y) * wk.t).round());
        let lk = kit::look(&you.fp, you.bot);
        let d = Doing::of(you, now);
        let frame = (wk.t * 8.0) as u8;
        sprites.push((p.y, Box::new(move |cx| kit::person(cx, lk, Pose::Walk(frame), d, p.x, p.y, 1.0, ph))));
    }
    kit::glows(cx, &pools);
    sprites.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, draw) in &sprites {
        draw(cx);
    }
    // Boards: an unread notice (a red-sealed paper with "!") or the lamp of the open room.
    for (id, s) in camp.signs.iter().copied() {
        let Some(r) = rooms.iter().find(|r| r.id == id) else { continue };
        if r.unread > 0 {
            let img = kit::slot(ID, "notice", "", notice);
            kit::put(cx, &img, s.x + 24.0, s.y - 2.0, 1.0);
        }
        if r.here {
            let img = kit::slot(ID, "lamp", "", || kit::lantern(true));
            kit::glow(cx, Point::new(s.x + 2.0, s.y + 6.0), 26.0, 22.0, 0xffc060, 0.5 + breathe);
            kit::put(cx, &img, s.x - 2.0, s.y, 1.0);
        }
        if hovered(id) {
            kit::glow(cx, Point::new(s.x + 18.0, s.y + 14.0), 30.0, 24.0, 0xfff0c0, 0.25);
        }
    }
    // Fireflies over the grass, and a few sparks rising from lit fires.
    kit::fireflies(cx, Rect::new(0.0, 0.0, camp.w, camp.h), 31, 16, ph, 0xb8ff7a);
    if !cx.reduced_motion {
        for (id, c) in camp.fires.iter().copied() {
            if !rooms.iter().any(|r| r.id == id && !r.people.is_empty()) {
                continue;
            }
            for i in 0..4u64 {
                let life = (ph + i * 5 + u64::from(id)) % 20;
                let x = c.x - 6.0 + (rnd(u64::from(id), i + ph / 20) % 12) as f32 + (life as f32 * 0.6).sin() * 2.0;
                let y = c.y - 28.0 - life as f32 * 2.2;
                kit::fill(cx, x.round(), y.round(), 1.0, 1.0, col(if life < 10 { 0xffd27a } else { 0xc8501e }));
            }
        }
    }
    let _ = (light(0, 0.0), mix(0, 0, 0.0), dark(0, 0.0));
}

/// A paper notice with a red wax seal and "!": unread messages on a board.
fn notice() -> Canvas {
    let mut c = Canvas::rows(
        &[('p', 0xf2e6c4), ('P', 0xc8b48a), ('r', 0xd83a2e), ('R', 0x8a1a14), ('k', 0x2a1a10), ('w', 0xffffff)],
        &["kkkkkkkkk", "kpprrrppk", "kprwwRppk", "kprrwRpPk", "kpprRppPk", "kpprwRpPk", "kppprppPk", "kPPPPPPPk", "kkkkkkkkk"],
    );
    c.outline(0x140a06, 0x140a06);
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(id: u32, name: &str, voice: bool) -> Room {
        Room { id, name: name.into(), voice, private: false, here: false, unread: 0, people: Vec::new(), max: 0 }
    }

    #[test]
    fn the_camp_grows_with_the_rooms_and_nothing_overlaps() {
        let small = camp(&[room(1, "General", true), room(2, "Lounge", false), room(3, "AFK", true)]);
        assert_eq!(small.fires.len(), 1);
        let (_, pond) = small.pond.expect("the AFK node is the pond");
        let fire = small.fires[0].1;
        assert!(fire.y + FIRE_HIT_BOTTOM < pond.min.y - POND_LABEL_RISE, "fire and pond hitboxes are separate");
        let rooms: Vec<Room> = (0..20).map(|i| room(i, &format!("Node {i}"), i % 2 == 0)).collect();
        let big = camp(&rooms);
        assert_eq!(big.fires.len(), 10);
        assert_eq!(big.signs.len(), 10);
        assert!(big.w * big.h > small.w * small.h * 2.0, "more nodes, a bigger camp");
        for (i, (_, a)) in big.fires.iter().enumerate() {
            for (_, b) in &big.fires[i + 1..] {
                assert!((a.x - b.x).abs() >= CELL.0 - 1.0 || (a.y - b.y).abs() >= CELL.1 - 1.0, "fires apart");
            }
            assert!(a.x > 60.0 && a.x < big.w - 60.0 && a.y < big.trail.min.y, "inside the camp");
        }
        for (i, (_, a)) in big.signs.iter().enumerate() {
            for (_, b) in &big.signs[i + 1..] {
                assert!((a.x - b.x).abs() >= SIGN.0 - 1.0 || (a.y - b.y).abs() >= SIGN.1 - 1.0, "boards apart");
            }
            assert!(a.y + SIGN.1 <= big.fires[0].1.y - 60.0, "boards above the fires");
        }
    }

    #[test]
    fn seats_ring_the_fire_and_face_it() {
        let c = Point::new(100.0, 100.0);
        let seats: Vec<(Point, bool)> = (0..SEATS).map(|i| seat_at(c, i, SEATS)).collect();
        assert!(seats.iter().any(|s| s.1) && seats.iter().any(|s| !s.1), "some face you, some show their backs");
        for (i, a) in seats.iter().enumerate() {
            for b in &seats[i + 1..] {
                assert!((a.0.x - b.0.x).abs() + (a.0.y - b.0.y).abs() >= 9.0, "seats apart: {a:?} {b:?}");
            }
        }
    }

    #[test]
    fn palette_reads() {
        let mut theme = Theme::dark_forest();
        tune(&mut theme);
        let c = &theme.colors;
        for (bg, what) in [(c.bg, "bg"), (c.panel, "panel"), (c.card, "card"), (col(DECO.button), "plank"), (col(DECO.paper), "scroll")] {
            assert!(c.text.contrast(bg) >= 7.0, "text on {what}: {}", c.text.contrast(bg));
            assert!(c.muted.contrast(bg) >= 4.5, "muted on {what}: {}", c.muted.contrast(bg));
        }
        assert!(c.on_accent.contrast(c.accent) >= 4.5);
        for m in [c.danger, c.warn, c.ok] {
            assert!(m.contrast(c.bg) >= 3.0);
        }
        assert!(col(0xf6ead2).contrast(col(0x241810)) >= 7.0, "name plates");
    }
}
