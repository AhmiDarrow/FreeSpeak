//! The Treehouse theme (docs/design/themes.md, docs/design/themes/treehouse.jpg): a space
//! is one great tree at night.
//!
//! - Voice rooms are treehouses on its branches, left and right up the trunk. A house's
//!   windows light when people are inside and their faces show in the windows (and the
//!   open door); "+N" on the porch for more. Pressing a house climbs in (joins). Your house
//!   flies a flag.
//! - Text rooms are lanterns hanging from the branches: lit and flagged with "!" while they
//!   hold unread messages, dim when read. Rooms past the lantern hooks go in the mailbox at
//!   the foot of the tree (its flag up while any is unread).
//! - Every room is listed in the sidebar: voice rooms with a little tree and the faces
//!   inside, text rooms with a lantern. Pressing one climbs in or opens it.
//! - The name of whoever is talking is carved into the trunk while they talk.
//! - Messages are wooden signs nailed beside the tree, newest on top, each with its
//!   reactions; the message box sits under them.
//! - Plank buttons for Mic, Deafen, the talk mode, Share and Volumes; the trust strip is at
//!   the top.
//! - Ambient motion (fireflies, lantern light, leaves stirring, stars) stops under reduced
//!   motion.

use std::rc::Rc;
use std::time::Duration;

use remedy_ui::a11y::{Role, Semantics};
use remedy_ui::core::{Insets, Point, Rect, Size};
use remedy_ui::reactive::{untrack, Memo, Signal};
use remedy_ui::stage::{scene, Anchor, Layer, SceneOptions};
use remedy_ui::style::Theme;
use remedy_ui::widgets as w;
use remedy_ui::{show, El, PaintCx, Ui, Window};

use crate::fs::Fs;
use crate::lang::t;
use crate::stage::{self, Now, Person, Room};
use crate::tf;
use crate::themes::campfire::kit::{self, col, dark, fr, light, mix, rnd, Canvas, Deco, Doing, Fixing, Seat};
use crate::themes::ThemeInfo;

pub const ID: &str = "treehouse";

pub fn info() -> ThemeInfo {
    ThemeInfo {
        id: ID,
        name: "Treehouse",
        blurb: "A great tree: voice nodes are treehouses on its branches, text nodes are lanterns, messages are signs nailed to the trunk.",
        accepts_skins: false,
        tune,
        narrow: true,
        stage,
    }
}

pub const PALETTE: [(&str, kit::Rgb); 11] = [
    ("bg", 0x0b1424),
    ("panel", 0x111d30),
    ("card", 0x3a2818),
    ("text", 0xf7eedb),
    ("muted", 0xd6c8aa),
    ("accent", 0xf2a93b),
    ("on_accent", 0x1a0e04),
    ("danger", 0xf26e5e),
    ("warn", 0xf4c04a),
    ("ok", 0x72e2b4),
    ("line", 0x5a4632),
];

fn tune(t: &mut Theme) {
    crate::themes::campfire::apply_palette(t, &PALETTE, 0x8affd8);
}

pub const DECO: Deco = Deco {
    bar: 0x3b2716,
    bar_dark: 0x1c1108,
    bar_light: 0x7a5432,
    button: 0x5e3d20,
    button_lit: 0x8affd8,
    ink: 0xfaf1de,
    paper: 0x553820,
    paper_edge: 0x8a6038,
    fixing: Fixing::Nails,
};

fn stage(ui: &Ui, fs: &Fs, win: &Window) -> El {
    #[allow(clippy::type_complexity)]
    let build: Rc<dyn Fn(&Ui, &Fs, bool) -> (El, Option<El>, El)> = Rc::new(|ui, fs, wide| {
        let now = stage::now(fs);
        let art = kit::rebuilt(ui, fs, tree_scene);
        // On a phone the list keeps a fixed slice under the tree rather than being squeezed
        // out by the messages.
        let side = kit::panel(ui, DECO, rooms_panel(ui, fs, wide));
        let side = if wide { side } else { side.height(150.0).layout(|l| l.shrink = 0.0) };
        (art, Some(side), kit::panel(ui, DECO, kit::notes(ui, fs, DECO, now, true)))
    });
    kit::shell(ui, fs, win, kit::Shell { deco: DECO, bg: 0x0b1424, build })
}

// ----- The tree's layout -----

/// Where everything on the tree goes, in design pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Tree {
    pub w: f32,
    pub h: f32,
    /// Voice rooms: room id, the house's top left, and its side (true: left of the trunk).
    pub houses: Vec<(u32, Point, bool)>,
    /// Text rooms on lanterns: room id and where the lantern hangs (its hook).
    pub lanterns: Vec<(u32, Point)>,
    /// Text rooms in the mailbox.
    pub mail: Vec<u32>,
    pub mailbox: Point,
    /// The trunk's middle line and the ground.
    pub trunk_x: f32,
    pub ground: f32,
    /// Where the speaker's name is carved.
    pub carve: Rect,
}

pub const HOUSE: (f32, f32) = (96.0, 78.0);
/// Faces a house shows (two windows and the door).
pub const FACES: usize = 3;

pub fn tree(rooms: &[Room]) -> Tree {
    let voice: Vec<u32> = rooms.iter().filter(|r| r.voice).map(|r| r.id).collect();
    let text: Vec<u32> = rooms.iter().filter(|r| !r.voice).map(|r| r.id).collect();
    let w = 480.0;
    let levels = voice.len().div_ceil(2).max(1);
    let top = 96.0;
    let step = 112.0;
    let ground = top + levels as f32 * step + 120.0;
    let h = ground + 34.0;
    let trunk_x = w / 2.0;
    let mut houses = Vec::new();
    for (i, id) in voice.iter().enumerate() {
        let left = i % 2 == 0;
        let level = i / 2;
        let y = top + level as f32 * step + if left { 0.0 } else { 46.0 };
        let x = if left { trunk_x - 52.0 - HOUSE.0 } else { trunk_x + 52.0 };
        houses.push((*id, Point::new(x.round(), y.round()), left));
    }
    // Hooks: one at each house's outer porch end, then on the low boughs under the
    // canopy, both sides.
    let mut hooks: Vec<Point> = houses.iter().map(|(_, p, left)| Point::new(if *left { p.x - 8.0 } else { p.x + HOUSE.0 + 8.0 }, p.y + HOUSE.1 - 6.0)).collect();
    hooks.extend([Point::new(54.0, 52.0), Point::new(w - 54.0, 60.0), Point::new(110.0, 40.0), Point::new(w - 110.0, 44.0)]);
    let n = text.len().min(hooks.len());
    let lanterns = text.iter().take(n).copied().zip(hooks).collect();
    let mail = text.iter().skip(n).copied().collect();
    let carve_y = ground - 96.0;
    Tree {
        w,
        h,
        houses,
        lanterns,
        mail,
        mailbox: Point::new(trunk_x + 74.0, ground - 30.0),
        trunk_x,
        ground,
        carve: Rect::new(trunk_x - 56.0, carve_y - 8.0, trunk_x + 56.0, carve_y + 44.0),
    }
}

fn tree_scene(ui: &Ui, fs: &Fs, rooms_now: &[Room]) -> (El, Rc<std::cell::Cell<bool>>) {
    let rooms = stage::rooms(fs);
    let people = stage::people(fs);
    let now = stage::now(fs);
    let tr = Rc::new(tree(rooms_now));
    let (tick, alive) = kit::ticker(ui, Duration::from_millis(120), true);
    let hovers: Vec<(u32, Signal<bool>)> = rooms_now.iter().map(|r| (r.id, Signal::new(false))).collect();
    let mail_hover = Signal::new(false);
    let hover_of = |id: u32| hovers.iter().find(|(i, _)| *i == id).map_or(Signal::new(false), |(_, s)| *s);

    let back = {
        let tr = tr.clone();
        move |cx: &mut PaintCx<'_>| {
            let ph = kit::phase(cx, tick);
            let sky = kit::slot(ID, "sky", &format!("{}x{}", tr.w, tr.h), || sky(&tr));
            kit::put(cx, &sky, -MARGIN, -MARGIN, 1.0);
            kit::stars(cx, Rect::new(-MARGIN, -MARGIN, tr.w + MARGIN, tr.h * 0.6), 41, 140, ph);
            let img = kit::slot(ID, "tree", &format!("{}x{}x{}x{}", tr.w, tr.h, tr.houses.len(), !tr.mail.is_empty()), || great_tree(&tr));
            kit::put(cx, &img, -MARGIN, -MARGIN, 1.0);
        }
    };
    let live = {
        let tr = tr.clone();
        let hovers = hovers.clone();
        move |cx: &mut PaintCx<'_>| draw_live(cx, &tr, &rooms.get(), &people.get(), now.get().as_ref(), kit::phase(cx, tick), &hovers, mail_hover.get())
    };
    let front = {
        let tr = tr.clone();
        move |cx: &mut PaintCx<'_>| {
            let img = kit::slot(ID, "foliage", &format!("{}x{}", tr.w, tr.h), || foliage(&tr));
            kit::put(cx, &img, -MARGIN, -MARGIN, 1.0);
            kit::fireflies(cx, Rect::new(-40.0, tr.ground - 120.0, tr.w + 40.0, tr.h + 20.0), 61, 14, kit::phase(cx, tick), 0x7fffd0);
            kit::fireflies(cx, Rect::new(0.0, 0.0, tr.w, 90.0), 62, 8, kit::phase(cx, tick), 0x7fffd0);
        }
    };
    let mut sc = scene(ui, t("The tree"), Size::new(tr.w, tr.h), SceneOptions::default().pixel_perfect(true)).layer(Layer::paint(back)).layer(Layer::paint(live)).layer(Layer::paint(front).front());

    for (id, p, _) in tr.houses.iter().copied() {
        let room = Memo::new(move || rooms.get().into_iter().find(|r| r.id == id));
        let plate = kit::plate(ui, move || room.get().map(|r| r.name).unwrap_or_default(), 0x24160c, 0xf7eedb).truncate().layout(|l| l.max_width = remedy_ui::layout::Length::Px(HOUSE.0 + 8.0));
        let f = fs.clone();
        let spot = kit::hotspot(ui, move || room.get().map(|r| tf!("{} (climb in)", kit::room_words(&r))).unwrap_or_default(), plate, hover_of(id), move || stage::join_voice(&f, id));
        sc = sc.place_at(Anchor::rect(p.x - 4.0, p.y - 26.0, HOUSE.0 + 8.0, HOUSE.1 + 26.0), stage::node_context(fs, spot, id));
        for i in 0..FACES {
            let words = move || {
                let rs = rooms.get();
                let Some(r) = rs.iter().find(|r| r.id == id) else { return String::new() };
                kit::seat_words(&kit::seat(&kit::people_in(r, &people.get()), FACES, i), now.get().as_ref())
            };
            let at = window_at(p, i);
            sc = sc.place_at(Anchor::rect(at.x, at.y, 14.0, 12.0), kit::said(ui, words));
        }
    }
    // Lanterns and the mailbox are the tree's lights only: every room is pressed in the
    // list at the side, where long names and many rooms have room to read.
    let _ = mail_hover;
    // The carved name: whoever is talking (in your room first).
    let speaker = Memo::new(move || {
        let ps = people.get();
        let room = now.get().and_then(|n| n.voice_room);
        ps.iter().find(|p| p.speaking && room.is_some() && p.room == room).or_else(|| ps.iter().find(|p| p.speaking && p.room.is_some())).map(|p| p.name.clone())
    });
    let u = ui.clone();
    let carved = show(ui, move || speaker.get().is_some(), move || {
        // Big, as in the picture: up to two lines cut into the bark.
        w::text(&u, move || speaker.get().unwrap_or_default())
            .style(remedy_ui::style::Style::new().max_lines(2).background(col(0x3a2414).with_alpha(0.8)).foreground(col(0xf4dcae)).radius(3.0).padding(Insets::symmetric(2.0, 6.0)).weight(700.0).text_size(16.0).text_align(remedy_ui::style::TextAlign::Center))
            .semantics(move || Semantics::new(Role::Label).label(tf!("{} is talking", speaker.get().unwrap_or_default())))
    })
    .el();
    let c = tr.carve;
    sc = sc.place_at(Anchor::rect(c.min.x, c.min.y, c.width(), c.height()), w::row(ui).justify(remedy_ui::layout::Justify::Center).align(remedy_ui::layout::Align::Center).child(carved));
    let el: El = sc.into();
    (el, alive)
}

/// How far the trunk's foot and its roots reach either side of the trunk's middle line.
pub const ROOT_REACH: f32 = 76.0;

/// The ladder's left rail and the top it reaches, in design pixels: under the outer part of
/// the lowest house left of the trunk, so it stands on open ground clear of the trunk's foot,
/// its roots and the carving; on the ground left of the roots when there is no house.
pub fn ladder(tr: &Tree) -> (f32, f32) {
    let lowest = tr.houses.iter().filter(|(_, _, left)| *left).max_by(|a, b| a.1.y.total_cmp(&b.1.y));
    match lowest {
        Some((_, p, _)) => (p.x + 18.0, p.y + HOUSE.1 - 4.0),
        None => (tr.trunk_x - ROOT_REACH - 30.0, tr.ground - 120.0),
    }
}

/// Where face `i` of a house at `p` shows: the two windows, then the door.
pub fn window_at(p: Point, i: usize) -> Point {
    match i {
        0 => Point::new(p.x + 14.0, p.y + 34.0),
        1 => Point::new(p.x + HOUSE.0 - 28.0, p.y + 34.0),
        _ => Point::new(p.x + HOUSE.0 / 2.0 - 7.0, p.y + 40.0),
    }
}

// ----- The art -----

const MARGIN: f32 = 200.0;
const LEAF: [kit::Rgb; 5] = [0x08201a, 0x0f3324, 0x1a4a30, 0x2c683c, 0x4c8c48];
const BARK: [kit::Rgb; 5] = [0x1e120a, 0x341f12, 0x4c2f1a, 0x6a4426, 0x8a5e36];

/// The night sky with the far forest, drawn once.
fn sky(tr: &Tree) -> Canvas {
    let m = MARGIN as i32;
    let (w, h) = (tr.w as i32 + 2 * m, tr.h as i32 + 2 * m);
    let mut c = Canvas::new(w, h);
    c.gradient(0, 0, w, h, &[0x070d1c, 0x0b1630, 0x122448, 0x18305a, 0x1a3456]);
    // The moon, with a soft halo of dithered rings.
    let (mx, my) = (m + tr.w as i32 - 70, m + 30);
    for (r, tone) in [(22, 0x1c3460), (16, 0x24406c)] {
        for y in -r..=r {
            for x in -r..=r {
                if x * x + y * y <= r * r && (x + y) % 2 == 0 {
                    c.set(mx + x, my + y, tone);
                }
            }
        }
    }
    c.disc(mx, my, 9, 0xe8e4c8);
    c.disc(mx + 3, my - 2, 7, 0xf6f2dc);
    c.set(mx - 3, my + 2, 0xc8c4a8);
    c.set(mx - 2, my + 3, 0xc8c4a8);
    // Clouds: long flat dithered bands.
    for i in 0..5u64 {
        let (cx, cy) = ((fr(3, i) * w as f32) as i32, m + 20 + (fr(4, i) * tr.h * 0.35) as i32);
        let len = 40 + (rnd(5, i) % 60) as i32;
        c.dither(cx, cy, len, 2, 0x2a4470, 0x1e3660);
        c.rect(cx + 6, cy - 2, len - 16, 2, 0x26406a);
    }
    // Far forest: two rows of pine silhouettes.
    for (row, (tone, base)) in [(0x0e1c30, 90), (0x0a1626, 50)].iter().enumerate() {
        let y0 = m + tr.ground as i32 - base;
        let mut x = -10;
        let mut k = row as u64 * 1000;
        while x < w + 10 {
            k += 1;
            let th = 30 + (rnd(9, k) % 30) as i32;
            for yy in 0..th {
                let half = (yy as f32 * 0.32) as i32;
                c.hline(x - half, y0 - th + yy, half * 2 + 1, *tone);
            }
            x += 9 + (rnd(10, k) % 9) as i32;
        }
        c.rect(0, y0, w, h - y0, *tone);
    }
    c
}

/// The great tree: roots, trunk with bark, branches to every house, the houses, the
/// canopy and the ground. Drawn once per layout.
fn great_tree(tr: &Tree) -> Canvas {
    let m = MARGIN as i32;
    let (w, h) = (tr.w as i32 + 2 * m, tr.h as i32 + 2 * m);
    let mut c = Canvas::new(w, h);
    let tx = m + tr.trunk_x as i32;
    let gy = m + tr.ground as i32;
    // Ground: grass bank.
    kit::grass(&mut c, 0, gy - 6, w, h - gy + 6, 77, [0x0c1e16, 0x123022, 0x1c4430, 0x2e6a3e]);
    for x in 0..w {
        let bump = ((x as f32 * 0.05).sin() * 3.0) as i32;
        for y in gy - 10 + bump..gy - 6 {
            c.set(x, y, if y == gy - 10 + bump { 0x2e6a3e } else { 0x1c4430 });
        }
    }
    // Branches out to each house's platform (drawn before the trunk so they grow from it).
    for (_, p, left) in &tr.houses {
        let (px, py) = (m + p.x as i32, m + p.y as i32 + HOUSE.1 as i32 - 4);
        let (ax, bx) = if *left { (px + 10, tx) } else { (tx, px + HOUSE.0 as i32 - 10) };
        for x in ax..=bx {
            let k = if *left { (x - ax) as f32 / (bx - ax).max(1) as f32 } else { 1.0 - (x - ax) as f32 / (bx - ax).max(1) as f32 };
            let y = py + ((1.0 - k) * 4.0) as i32 + ((x as f32 * 0.2).sin() * 1.0) as i32;
            let thick = 5 + (k * 6.0) as i32;
            for t in 0..thick {
                c.set(x, y - t + thick / 2, if t == thick - 1 { BARK[4] } else if t < 2 { BARK[1] } else { BARK[2 + (t % 2) as usize] });
            }
        }
        // A brace under the platform.
        let bx = if *left { px + HOUSE.0 as i32 - 16 } else { px + 16 };
        c.line(bx, py + 2, if *left { tx - 26 } else { tx + 26 }, py + 34, BARK[1]);
        c.line(bx, py + 1, if *left { tx - 26 } else { tx + 26 }, py + 33, BARK[3]);
    }
    // Low boughs under the canopy, where lanterns hang.
    for (x0, y0, x1) in [(tx - 30, m + 70, m + 40), (tx + 30, m + 78, m + tr.w as i32 - 40)] {
        let n = (x1 - x0).abs();
        for i in 0..=n {
            let x = x0 + i * (x1 - x0).signum();
            let k = i as f32 / n as f32;
            let y = y0 - (k * 22.0) as i32 + ((k * 3.0).sin() * 4.0) as i32;
            let th = (7.0 * (1.0 - k) + 2.0) as i32;
            for t in 0..th {
                c.set(x, y + t, if t == 0 { BARK[4] } else if t == th - 1 { BARK[0] } else { BARK[2] });
            }
        }
    }
    // Trunk: a little wider going down, then curving out into its foot in the last stretch
    // above the ground, with vertical bark furrows lit from the left.
    let top = m + 30;
    for y in top..gy {
        let k = (y - top) as f32 / (gy - top) as f32;
        let foot = ((gy - y) as f32 / 28.0).min(1.0);
        let half = (30.0 + 8.0 * k * k + 16.0 * (1.0 - foot) * (1.0 - foot)) as i32;
        for x in -half..=half {
            let rel = (x + half) as f32 / (2 * half) as f32;
            let furrow = ((x as f32 * 0.55 + (y as f32 * 0.07).sin() * 2.0).sin() + 1.0) / 2.0;
            let mut i = if rel < 0.15 { 3 } else if rel < 0.55 { 2 } else if rel < 0.85 { 1 } else { 0 };
            if furrow > 0.82 && i > 0 {
                i -= 1;
            } else if furrow < 0.12 && i < 4 && rel < 0.5 {
                i += 1;
            }
            c.set(tx + x, y, BARK[i]);
        }
    }
    // Knots and moss.
    for i in 0..10u64 {
        let (x, y) = (tx - 22 + (fr(12, i) * 44.0) as i32, top + 40 + (fr(13, i) * (gy - top - 80) as f32) as i32);
        if i % 3 == 0 {
            c.ellipse(x, y, 3, 2, BARK[0]);
            c.set(x - 1, y - 1, BARK[3]);
        } else {
            for k in 0..6 {
                c.set(x + k - 3, y + (rnd(14, i * 9 + k as u64) % 3) as i32, if k % 2 == 0 { 0x2e6a3e } else { 0x4c8c48 });
            }
        }
    }
    // No patch is cut for the carved name: the bark runs unbroken under it, and the name
    // brings its own backing while someone talks.
    // Roots: from the foot out along the ground, thinning as they go, no further than
    // ROOT_REACH so the ladder stands clear of them.
    let reach = ROOT_REACH as i32;
    for (dir, len, drop) in [(-1, reach - 50, 2), (-1, reach - 58, 5), (1, reach - 52, 3), (1, reach - 46, 1)] {
        for i in 0..len {
            let x = tx + dir * (50 + i);
            let y = gy - 6 + drop * i / len.max(1);
            let th = (5 - i * 4 / len.max(1)).max(1);
            for t in 0..th {
                c.set(x, y + t, if t == 0 { BARK[3] } else if t == th - 1 { BARK[0] } else { BARK[2] });
            }
        }
    }
    // Houses.
    for (i, (_, p, left)) in tr.houses.iter().enumerate() {
        c.blit(&house(i as u64, *left), m + p.x as i32, m + p.y as i32);
    }
    // The ladder: from the ground up to the lowest house on the left, beside the trunk and
    // clear of the carved name in its middle, so no name ever hides part of it.
    let (lx, top_y) = ladder(tr);
    let (lx, top_y) = (m + lx as i32, m + top_y as i32);
    for y in top_y..gy - 4 {
        for (x, rail) in [(lx, 0x5a3a20), (lx + 1, 0x7a5432), (lx + 8, 0x7a5432), (lx + 9, 0x5a3a20)] {
            c.set(x, y, rail);
        }
    }
    for y in (top_y + 4..gy - 4).step_by(8) {
        c.hline(lx + 2, y, 6, 0xa07040);
        c.hline(lx + 2, y + 1, 6, 0x5a3a20);
    }
    if !tr.mail.is_empty() {
        let (mx, my) = (m + tr.mailbox.x as i32, m + tr.mailbox.y as i32);
        // The post meets the underside of the sprite and continues into the turf.
        c.rect(mx - 1, my - 5, 3, (gy - my + 8).max(4), BARK[2]);
        c.blit(&mailbox(), mx - 8, my - 12);
    }
    // Canopy: overlapping leaf masses lit from the upper left, past the top.
    canopy(&mut c, m, 21);
    c
}

/// The canopy's lower edge at canvas column `x`: a scalloped line that hangs lower at
/// the sides, as in the picture, and always covers the top of the trunk.
fn canopy_edge(x: i32, m: i32) -> i32 {
    let t = (x - m) as f32;
    let base = 58.0 + 6.0 * (t * 0.045).sin() + 4.0 * (t * 0.11 + 1.0).sin() + 3.0 * (t * 0.27 + 2.0).sin();
    m + base as i32
}

/// The canopy: one unbroken mass of leaves across the whole top and past every edge, so no
/// sky shows through at any window size, textured with overlapping leaf clumps lit from the
/// upper left and a scalloped lower edge of clumps hanging over the boughs.
fn canopy(c: &mut Canvas, m: i32, seed: u64) {
    let w = c.w;
    // The solid mass in the darker leaf tones, darkest just above its edge.
    for x in 0..w {
        let edge = canopy_edge(x, m);
        for y in 0..edge {
            c.set(x, y, if edge - y < 5 { LEAF[0] } else { LEAF[1] });
        }
    }
    // Clumps over all of it, on a jittered grid so none of the mass is left flat, then a
    // row along the edge so it reads as hanging leaves rather than a cut line.
    let mut blobs = Vec::new();
    let step = 16;
    for gy in (0..m + 70).step_by(step as usize) {
        for gx in (-step..w + step).step_by(step as usize) {
            let i = (gy as u64) * 4096 + (gx + step) as u64;
            let x = gx + (rnd(seed, i) % step as u64) as i32 - step / 2;
            let y = gy + (rnd(seed, i + 1) % step as u64) as i32 - step / 2;
            if y < canopy_edge(x.clamp(0, w - 1), m) - 8 {
                blobs.push((x, y, 11 + (rnd(seed, i + 2) % 9) as i32));
            }
        }
    }
    let mut x = -10;
    let mut k = 0u64;
    while x < w + 10 {
        let r = 9 + (rnd(seed + 1, k) % 8) as i32;
        blobs.push((x, canopy_edge(x.clamp(0, w - 1), m) - r / 2 + (rnd(seed + 2, k) % 5) as i32, r));
        x += r + (rnd(seed + 3, k) % 6) as i32;
        k += 1;
    }
    blobs.sort_by_key(|b| b.1);
    for (x, y, r) in blobs {
        for yy in -r..=r {
            for xx in -r..=r {
                let d = (xx * xx + yy * yy) as f32 / (r * r) as f32;
                let edge_jag = fr(seed, (((yy + 50) * 200 + xx + 50) as u64).wrapping_add((x * 7 + y) as u64)) * 0.25;
                if d > 0.95 - edge_jag {
                    continue;
                }
                // A dark rim where a clump overlaps the one behind it.
                if d > 0.78 - edge_jag {
                    c.set(x + xx, y + yy, LEAF[0]);
                    continue;
                }
                let lit = (-(xx as f32) - yy as f32 * 1.3) / r as f32;
                let i = if lit > 0.9 { 4 } else if lit > 0.35 { 3 } else if lit > -0.3 { 2 } else { 1 };
                // Leaf clusters: break the tone in small clumps.
                let clump = rnd(seed, ((x + xx).div_euclid(3) * 1000 + (y + yy).div_euclid(3)) as u64) % 5;
                let i = if clump == 0 && i > 1 { i - 1 } else if clump == 1 && i < 4 && lit > 0.0 { i + 1 } else { i };
                c.set(x + xx, y + yy, LEAF[i]);
            }
        }
    }
}

/// Leaves hanging in front of everything along the top, and bushes at the foot.
fn foliage(tr: &Tree) -> Canvas {
    let m = MARGIN as i32;
    let (w, h) = (tr.w as i32 + 2 * m, tr.h as i32 + 2 * m);
    let mut c = Canvas::new(w, h);
    for i in 0..14u64 {
        let x = (fr(91, i) * w as f32) as i32;
        let len = 8 + (rnd(92, i) % 18) as i32;
        let y0 = m - 6 + (rnd(93, i) % 14) as i32;
        for k in 0..len {
            let sx = x + ((k as f32 * 0.4).sin() * 2.0) as i32;
            c.set(sx, y0 + k, LEAF[2]);
            if k % 3 == 0 {
                c.set(sx - 1, y0 + k, LEAF[3]);
                c.set(sx + 1, y0 + k + 1, LEAF[1]);
            }
        }
    }
    let gy = m + tr.ground as i32;
    for i in 0..16u64 {
        let x = (fr(94, i) * w as f32) as i32;
        let b = kit::bush(7 + (i % 6) as i32, i + 300, [0x061812, 0x0c261c, 0x163a28, 0x2c5e38]);
        let inside = x > m + tr.trunk_x as i32 - 70 && x < m + tr.trunk_x as i32 + 110;
        if !inside {
            c.blit(&b, x, gy + 4 - b.h / 2);
        }
    }
    c
}

/// A treehouse: plank walls, a shingled roof, two windows and a door, on a platform with a
/// railing. Windows are drawn dark here; light and faces are drawn over them live.
fn house(seed: u64, left: bool) -> Canvas {
    let (w, h) = (HOUSE.0 as i32, HOUSE.1 as i32);
    let mut c = Canvas::new(w, h);
    let wall = [0x3e2614, 0x5c3a1e, 0x7a5028, 0x9a6a36];
    let roof = [0x2a1610, 0x4a2a1a, 0x6a3c22, 0x8a5430];
    // Walls.
    let (wx, wy, ww, wh) = (8, 26, w - 16, h - 36);
    for y in 0..wh {
        for x in 0..ww {
            let plank = y / 5;
            let tone = if y % 5 == 4 || (x + plank * 7) % 23 == 0 { wall[0] } else if x < 4 { wall[3] } else if x > ww - 6 { wall[1] } else { wall[2 - (plank % 2) as usize] };
            c.set(wx + x, wy + y, tone);
        }
    }
    // Roof: a wide triangle of shingle rows with an overhang.
    for y in 0..30 {
        let half = (y as f32 * 1.75) as i32 + 4;
        for x in -half..=half {
            let row = y / 4;
            let tone = if y % 4 == 3 { roof[0] } else if (x + row * 3).rem_euclid(6) == 0 { roof[1] } else if x < -half / 3 { roof[3] } else if x > half / 2 { roof[1] } else { roof[2] };
            c.set(w / 2 + x, y, tone);
        }
    }
    c.hline(0, 29, w, roof[0]);
    // Chimney on the trunk side.
    let chx = if left { w - 26 } else { 18 };
    c.rect(chx, 2, 8, 14, 0x5a5a66);
    c.rect(chx, 2, 2, 14, 0x7a7a88);
    c.rect(chx - 1, 0, 10, 3, 0x3a3a44);
    // Windows (dark) with frames and sills.
    for (x, y) in [(14, 34), (w - 28, 34)] {
        c.rect(x - 2, y - 2, 18, 16, 0x2a180c);
        c.rect(x, y, 14, 12, 0x141c2c);
        c.vline(x + 7, y, 12, 0x2a180c);
        c.hline(x, y + 6, 14, 0x2a180c);
        c.hline(x - 3, y + 14, 20, wall[3]);
    }
    // Door.
    let dx = w / 2 - 7;
    c.rect(dx - 2, 38, 18, h - 10 - 38 + 2, 0x2a180c);
    c.rect(dx, 40, 14, h - 10 - 40, 0x3a2412);
    c.set(dx + 11, 50, 0xd8b048);
    // Platform and railing.
    c.rect(0, h - 10, w, 5, wall[2]);
    c.hline(0, h - 10, w, wall[3]);
    c.hline(0, h - 6, w, wall[0]);
    for x in (2..w).step_by(9) {
        c.rect(x, h - 5, 2, 5, wall[1]);
    }
    let _ = seed;
    let mut c = c.pad(1);
    c.outline(0x120a06, 0x1a0e08);
    c
}

fn mailbox() -> Canvas {
    let mut c = Canvas::rows(
        &[('k', 0x1a1410), ('g', 0x6a7280), ('G', 0x4a505c), ('w', 0x9aa2b0), ('d', 0x262a32)],
        &[".kkkkkkkkkkkk.", "kwwwwwwwwwwggk", "kwgggggggggGGk", "kwgggggggggGGk", "kdgggggggggGGk", "kdddddddddddGk", "kkkkkkkkkkkkkk"],
    );
    c = c.pad(1);
    c
}

#[allow(clippy::too_many_arguments)]
fn draw_live(cx: &mut PaintCx<'_>, tr: &Tree, rooms: &[Room], people: &[Person], now: Option<&Now>, ph: u64, hovers: &[(u32, Signal<bool>)], mail_hover: bool) {
    let hovered = |id: u32| hovers.iter().find(|(i, _)| *i == id).is_some_and(|(_, s)| s.get());
    let breathe = (ph as f32 * 0.3).sin() * 0.05;
    kit::vignette(cx, tr.w, tr.h, 0x02040c, 0.5);
    // Houses: lit windows with faces, the open door, your flag, "+N" on the porch.
    for (id, p, left) in tr.houses.iter().copied() {
        let Some(r) = rooms.iter().find(|r| r.id == id) else { continue };
        let inside = kit::people_in(r, people);
        let lit = !inside.is_empty();
        let speaking = inside.iter().any(|q| q.speaking);
        if lit {
            kit::glow(cx, Point::new(p.x + HOUSE.0 / 2.0, p.y + 44.0), 70.0, 46.0, 0xffb44a, 0.3 + breathe + if speaking { 0.12 } else { 0.0 });
        }
        if hovered(id) {
            kit::glow(cx, Point::new(p.x + HOUSE.0 / 2.0, p.y + 40.0), 64.0, 50.0, 0xfff0c0, 0.2);
        }
        for i in 0..FACES {
            let at = window_at(p, i);
            let door = i == 2;
            let (ww, wh) = if door { (14.0, HOUSE.1 - 10.0 - 40.0) } else { (14.0, 12.0) };
            match kit::seat(&inside, FACES, i) {
                Seat::Empty => {
                    if lit && !door {
                        kit::fill(cx, at.x, at.y, ww, wh, col(0xffc864));
                        kit::fill(cx, at.x, at.y, ww, 2.0, col(0xffe8a8));
                        kit::fill(cx, at.x + 7.0, at.y, 1.0, wh, col(0x8a5a2a));
                        kit::fill(cx, at.x, at.y + 6.0, ww, 1.0, col(0x8a5a2a));
                    }
                }
                Seat::One(q) => {
                    kit::fill(cx, at.x, at.y, ww, wh, col(if q.speaking { 0xffe08a } else { 0xffc060 }));
                    let img = kit::face(kit::look(&q.fp, q.bot));
                    kit::put(cx, &img, at.x + 2.0, at.y + if door { 4.0 } else { 3.0 }, 1.0);
                    if door {
                        // Shoulders in the doorway.
                        let lk = kit::look(&q.fp, q.bot);
                        kit::fill(cx, at.x + 3.0, at.y + 12.0, 9.0, 6.0, col(lk.shirt));
                    }
                    let d = Doing::of(&q, now);
                    if d.speaking {
                        let big = !ph.is_multiple_of(3) || cx.reduced_motion;
                        kit::fill(cx, at.x + ww + 2.0, at.y + 2.0, 1.0, 4.0, col(0xfff3b0));
                        if big {
                            kit::fill(cx, at.x + ww + 4.0, at.y, 1.0, 8.0, col(0xfff3b0));
                        }
                    }
                    let mut marks = Vec::new();
                    if d.you {
                        marks.push(kit::Mark::You);
                    }
                    if d.muted {
                        marks.push(kit::Mark::Muted);
                    }
                    if d.deaf {
                        marks.push(kit::Mark::Deaf);
                    }
                    for (k, mk) in marks.into_iter().enumerate() {
                        kit::put(cx, &kit::mark(mk), at.x + 2.0 + k as f32 * 10.0, at.y - 12.0, 1.0);
                    }
                }
                Seat::More(rest) => {
                    kit::fill(cx, at.x, at.y, ww, wh, col(0xffc060));
                    kit::more_token(cx, rest.len(), p.x + HOUSE.0 / 2.0, p.y + HOUSE.1 + 2.0, 1.0);
                    let img = kit::face(kit::look(&rest[0].fp, rest[0].bot));
                    kit::put(cx, &img, at.x + 2.0, at.y + 4.0, 1.0);
                }
            }
        }
        if r.here {
            // Your flag on the roof's peak, flapping.
            let fx = p.x + HOUSE.0 / 2.0;
            kit::fill(cx, fx, p.y - 14.0, 1.0, 16.0, col(0x3a2414));
            let wave = if cx.reduced_motion { 0.0 } else { (ph % 2) as f32 };
            kit::fill(cx, fx + 1.0, p.y - 14.0, 9.0, 5.0 - wave, col(0xf2c060));
            kit::fill(cx, fx + 1.0, p.y - 14.0, 9.0, 1.0, col(0xffe6a0));
        }
        let _ = left;
    }
    // Lanterns: lit with "!" while unread, dim when read; swinging gently.
    for (id, hook) in tr.lanterns.iter().copied() {
        let Some(r) = rooms.iter().find(|r| r.id == id) else { continue };
        let lit = r.unread > 0 || r.here;
        let sway = if cx.reduced_motion { 0.0 } else { ((ph as f32 * 0.25 + id as f32).sin() * 1.4).round() };
        kit::fill(cx, hook.x, hook.y, 1.0, 8.0, col(0x2a1a10));
        let lx = hook.x - 4.0 + sway;
        let ly = hook.y + 8.0;
        if lit {
            let flicker = if cx.reduced_motion { 0.0 } else { fr(id.into(), ph) * 0.08 };
            kit::glow(cx, Point::new(lx + 4.0, ly + 6.0), 34.0, 34.0, 0xffb040, 0.5 + flicker);
        }
        if hovered(id) {
            kit::glow(cx, Point::new(lx + 4.0, ly + 6.0), 26.0, 26.0, 0xfff0c0, 0.25);
        }
        let img = kit::slot(ID, if lit { "lantern_lit" } else { "lantern_dark" }, "", || kit::lantern(lit));
        kit::put(cx, &img, lx, ly, 1.0);
        if r.unread > 0 {
            let tag = kit::slot(ID, "unread_tag", "", unread_tag);
            kit::put(cx, &tag, lx + 8.0, ly - 2.0, 1.0);
        }
    }
    // The mailbox's flag: up while a room in it is unread.
    if !tr.mail.is_empty() {
        let unread = tr.mail.iter().any(|id| rooms.iter().any(|r| r.id == *id && r.unread > 0));
        let (mx, my) = (tr.mailbox.x + 7.0, tr.mailbox.y - 12.0);
        if unread {
            kit::fill(cx, mx, my - 8.0, 2.0, 10.0, col(0x2a1a10));
            kit::fill(cx, mx + 2.0, my - 8.0, 5.0, 4.0, col(0xe0453a));
        } else {
            kit::fill(cx, mx - 6.0, my + 1.0, 8.0, 2.0, col(0xa03028));
        }
        if mail_hover {
            kit::glow(cx, tr.mailbox, 26.0, 22.0, 0xfff0c0, 0.25);
        }
    }
    let _ = (dark(0, 0.0), light(0, 0.0), mix(0, 0, 0.0));
}

/// A little red flag with "!": unread messages.
fn unread_tag() -> Canvas {
    Canvas::rows(&[('r', 0xe8443a), ('R', 0x9a2420), ('w', 0xffffff), ('k', 0x2a1008)], &["kkkkkk", "krwwRk", "krwwRk", "krwwRk", "krrrRk", "krwwRk", "kkkkkk"])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(id: u32, voice: bool) -> Room {
        Room { id, name: format!("R{id}"), voice, private: false, here: false, unread: 0, people: Vec::new(), max: 0 }
    }

    #[test]
    fn houses_alternate_and_the_tree_grows() {
        let small = tree(&[room(1, true), room(2, false)]);
        let rooms: Vec<Room> = (0..20).map(|i| room(i, i < 10)).collect();
        let big = tree(&rooms);
        assert_eq!(big.houses.len(), 10);
        assert!(big.h > small.h + 300.0);
        for (i, (_, a, al)) in big.houses.iter().enumerate() {
            assert!(a.x >= 0.0 && a.x + HOUSE.0 <= big.w, "on the picture");
            assert!(a.y + HOUSE.1 < big.ground, "above the ground");
            for (_, b, bl) in &big.houses[i + 1..] {
                assert!(al != bl || (a.y - b.y).abs() >= HOUSE.1 + 20.0, "houses on a side apart");
            }
        }
        assert_eq!(big.lanterns.len() + big.mail.len(), 10, "every text node is a lantern or in the mailbox");
        assert_eq!(big.lanterns.len(), 10, "ten houses give enough hooks");
        let many: Vec<Room> = (0..12).map(|i| room(i, i == 0)).collect();
        let t = tree(&many);
        assert_eq!(t.lanterns.len(), 5);
        assert_eq!(t.mail.len(), 6, "the quieter nodes go in the mailbox");
    }

    #[test]
    fn the_overflow_mailbox_only_appears_when_needed_and_sits_on_its_post() {
        let small = tree(&[room(1, true), room(2, false)]);
        let full = tree(&(0..8).map(|id| room(id, id == 0)).collect::<Vec<_>>());
        assert!(!full.mail.is_empty());
        let (x, y) = (MARGIN as i32 + full.mailbox.x as i32, MARGIN as i32 + full.mailbox.y as i32);
        assert_eq!(small.mailbox, full.mailbox);
        let art = great_tree(&small);
        assert_eq!(art.get(x, y - 5), None);
        assert_eq!(art.get(x, y - 4), None);
        let art = great_tree(&full);
        assert_eq!(art.get(x, y - 5), Some(0x1a1410));
        assert_eq!(art.get(x, y - 4), Some(BARK[2]));
    }

    #[test]
    fn the_ladder_reaches_the_lowest_house_and_no_name_covers_it() {
        for voice in [0, 1, 2, 5, 10] {
            let rooms: Vec<Room> = (0..voice).map(|i| room(i, true)).collect();
            let tr = tree(&rooms);
            let (x, top) = ladder(&tr);
            assert!(x + 10.0 < tr.carve.min.x, "{voice} houses: the ladder is clear of the carved name");
            assert!(top < tr.ground - 60.0, "{voice} houses: the ladder is tall");
            if let Some((_, p, _)) = tr.houses.iter().filter(|(_, _, l)| *l).max_by(|a, b| a.1.y.total_cmp(&b.1.y)) {
                assert_eq!(top, p.y + HOUSE.1 - 4.0, "{voice} houses: it climbs to the lowest house on the left");
                assert!(x >= p.x && x + 10.0 <= p.x + HOUSE.0, "{voice} houses: it stands under that house");
            }
            assert!(x + 10.0 < tr.trunk_x - ROOT_REACH, "{voice} houses: the ladder stands clear of the trunk's foot and roots");
        }
    }

    #[test]
    fn palette_reads() {
        let mut theme = Theme::dark_forest();
        tune(&mut theme);
        let c = &theme.colors;
        for (bg, what) in [(c.bg, "bg"), (c.panel, "panel"), (c.card, "card"), (col(DECO.button), "plank"), (col(DECO.paper), "sign")] {
            assert!(c.text.contrast(bg) >= 7.0, "text on {what}: {}", c.text.contrast(bg));
            assert!(c.muted.contrast(bg) >= 4.5, "muted on {what}: {}", c.muted.contrast(bg));
        }
        assert!(c.on_accent.contrast(c.accent) >= 4.5);
        assert!(col(0xf4dcae).contrast(col(0x3a2414)) >= 7.0, "the carving");
        assert!(col(0x1c1004).contrast(col(0xf2c060)) >= 7.0, "the open lantern's plate");
    }
}

// ----- The rooms at the side -----

/// What the room list shows, compared as a whole: it is built again when this changes
/// (not every time someone starts or stops talking).
#[derive(Clone, Debug, PartialEq)]
struct Listed {
    room: Room,
    faces: Vec<(String, bool)>,
}

/// Every room down the side, as in the picture: the voice rooms each with a little tree and
/// the faces of who is in it, then the text rooms each with a lantern, lit while unread.
/// Pressing a voice room climbs in; pressing a text room opens it.
fn rooms_panel(ui: &Ui, fs: &Fs, wide: bool) -> El {
    let rooms = stage::rooms(fs);
    let people = stage::people(fs);
    let key = Memo::new(move || {
        let ps = people.get();
        rooms.get().into_iter().map(|r| Listed { faces: kit::people_in(&r, &ps).iter().map(|p| (p.fp.clone(), p.bot)).collect(), room: r }).collect::<Vec<_>>()
    });
    let list = w::column(ui).fill_width().gap(4.0);
    let (u, f, l2) = (ui.clone(), fs.clone(), list.clone());
    let list = list.bind(move || {
        let all = key.get();
        untrack(|| {
            l2.clear();
            let mut out = l2.clone();
            for voice in [true, false] {
                let these: Vec<&Listed> = all.iter().filter(|l| l.room.voice == voice).collect();
                if these.is_empty() {
                    continue;
                }
                out = out.child(w::text(&u, if voice { t("Voice") } else { t("Text") }).variant("small").style(remedy_ui::style::Style::new().foreground(col(0xc8b08a)).weight(700.0)));
                for l in these {
                    out = out.child(room_row(&u, &f, l));
                }
            }
        });
    });
    // On a phone the whole page scrolls: a list of its own inside it was cut short.
    if !wide {
        return stage::node_list_keys(list);
    }
    w::scroll(ui).fill_width().grow(1.0).layout(|l| l.min_height = remedy_ui::layout::Length::Px(0.0)).child(stage::node_list_keys(list))
}

/// One room in the list: its picture, its name (and unread count) and the faces in it.
fn room_row(ui: &Ui, fs: &Fs, l: &Listed) -> El {
    let r = &l.room;
    let (id, voice, here, unread) = (r.id, r.voice, r.here, r.unread);
    let icon = if voice {
        kit::slot(ID, "tree_icon", "", tree_icon)
    } else {
        let lit = unread > 0 || here;
        kit::slot(ID, if lit { "lantern_lit" } else { "lantern_dark" }, "", || kit::lantern(lit))
    };
    let (iw, ih) = (icon.width as f32 * 3.0, icon.height as f32 * 3.0);
    let pic = w::canvas(ui, move |cx| {
        if !voice && (unread > 0 || here) {
            kit::glow(cx, Point::new(iw / 2.0, ih / 2.0), iw, ih * 0.7, 0xffb040, 0.35);
        }
        kit::put(cx, &icon, 0.0, 0.0, 3.0);
    })
    .width(iw)
    .height(ih)
    .layout(|l| l.shrink = 0.0);
    let name = if unread > 0 { format!("{}  {}", r.name, unread) } else { r.name.clone() };
    let mut words = w::column(ui).gap(2.0).layout(|l| l.min_width = remedy_ui::layout::Length::Px(0.0)).child(
        w::text(ui, name).nowrap().truncate().style(remedy_ui::style::Style::new().foreground(col(if here { 0xffe2a0 } else { 0xf7eedb })).weight(if here { 700.0 } else { 500.0 })),
    );
    if voice && !l.faces.is_empty() {
        let faces: Vec<_> = l.faces.iter().take(4).map(|(fp, bot)| kit::face(kit::look(fp, *bot))).collect();
        let more = l.faces.len().saturating_sub(4);
        let n = faces.len();
        let strip = w::canvas(ui, move |cx| {
            for (i, img) in faces.iter().enumerate() {
                kit::put(cx, img, i as f32 * 24.0, 0.0, 2.0);
            }
            if more > 0 {
                kit::more_token(cx, more, n as f32 * 24.0 + 12.0, 4.0, 1.0);
            }
        })
        .width(n as f32 * 24.0 + if more > 0 { 28.0 } else { 0.0 })
        .height(22.0);
        words = words.child(strip);
    }
    let row = w::row(ui).fill_width().gap(12.0).align(remedy_ui::layout::Align::Center).padding(Insets::symmetric(6.0, 8.0)).child(pic).child(words.grow(1.0));
    let row = if here { row.style(remedy_ui::style::Style::new().background(col(0x24160c).with_alpha(0.75)).radius(6.0)) } else { row };
    let f = fs.clone();
    let label = if voice { tf!("{} (climb in)", kit::room_words(r)) } else { kit::room_words(r) };
    let target = kit::hotspot(ui, label, row, Signal::new(false), move || if voice { stage::join_voice(&f, id) } else { stage::open_text(&f, id) }).fill_width().align(remedy_ui::layout::Align::Stretch);
    stage::node_context(fs, target, id)
}

/// A little tree: the voice rooms' picture in the list.
fn tree_icon() -> Canvas {
    Canvas::rows(
        &[('G', 0x1a4a30), ('g', 0x2c683c), ('l', 0x4c8c48), ('b', 0x6a4426), ('B', 0x4c2f1a), ('o', 0x1e120a)],
        &[
            "...GGGGG...",
            ".GGgggggGG.",
            "GgglggglggG",
            "GglllgglllG",
            "GgggggggggG",
            ".GGgggggGG.",
            "...GbbbG...",
            "....bBb....",
            "....bBb....",
            "....bob....",
            "...bbBbb...",
            "..bb.B.bb..",
        ],
    )
}
