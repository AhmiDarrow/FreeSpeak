//! The Harbor theme (docs/design/themes.md, docs/design/themes/harbor.jpg): a voice room
//! is a boat, the space is the harbour at night.
//!
//! - The boat you are on fills the water: the people aboard stand on deck with their names
//!   over them, and the room's name and clock over the boat. It rocks on the swell.
//! - The lighthouse's beam swings to whoever is talking (and sweeps the sea while nobody
//!   is); held still under reduced motion.
//! - The sidebar, under the lighthouse (the space), lists the voice rooms as boats (the
//!   AFK room is the rowboat; pressing one boards it), the text rooms, and the people not
//!   in voice, who wait on the dock. In the AFK room you sit in the rowboat on the water.
//! - Messages are notes pinned to the notice board on the right, with their reactions.
//! - Ambient motion (swell, shimmer, the beam's sweep, the lamp) stops under reduced motion.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use remedy_ui::core::{Insets, Point, Rect, Size};
use remedy_ui::layout::{Align, Justify, Length};
use remedy_ui::paint::{Blend, Brush, Item, Path, Stop};
use remedy_ui::reactive::{untrack, Memo};
use remedy_ui::stage::{scene, Anchor, Layer, Place as Hang, SceneOptions};
use remedy_ui::style::{States, Style, Theme};
use remedy_ui::widgets as w;
use remedy_ui::{show, El, PaintCx, Ui, Window};

use crate::fs::Fs;
use crate::lang::t;
use crate::stage::{self, Now, Person, Room};
use crate::tf;
use crate::themes::campfire::kit::{self, col, dark, fr, light, mix, rnd, Canvas, Deco, Doing, Fixing, Pose, Seat};
use crate::themes::ThemeInfo;

pub const ID: &str = "harbor";

pub fn info() -> ThemeInfo {
    ThemeInfo {
        id: ID,
        name: "Harbor",
        blurb: "A harbour at night: voice nodes are boats, the lighthouse beam finds whoever talks, messages are pinned to the notice board.",
        accepts_skins: false,
        tune,
        narrow: true,
        stage,
    }
}

pub const PALETTE: [(&str, kit::Rgb); 11] = [
    ("bg", 0x0a1424),
    ("panel", 0x0f1c30),
    ("card", 0x2a2218),
    ("text", 0xeef3f7),
    ("muted", 0xc2cdd8),
    ("accent", 0x5fe0b8),
    ("on_accent", 0x062018),
    ("danger", 0xf26e5e),
    ("warn", 0xf2c14e),
    ("ok", 0x6fdc8c),
    ("line", 0x3e4e60),
];

fn tune(t: &mut Theme) {
    crate::themes::campfire::apply_palette(t, &PALETTE, 0x9affdc);
}

pub const DECO: Deco = Deco {
    bar: 0x2e2418,
    bar_dark: 0x140e08,
    bar_light: 0x6a5434,
    button: 0x4a3a28,
    button_lit: 0x5fe0b8,
    ink: 0xf2f4f6,
    paper: 0x3a3226,
    paper_edge: 0x6a5a44,
    fixing: Fixing::Pins,
};

fn stage(ui: &Ui, fs: &Fs, win: &Window) -> El {
    #[allow(clippy::type_complexity)]
    let build: Rc<dyn Fn(&Ui, &Fs, bool) -> (El, Option<El>, El)> = Rc::new(|ui, fs, wide| {
        let now = stage::now(fs);
        let art = kit::rebuilt(ui, fs, harbour_scene);
        let nodes = kit::node_sidebar(ui, fs, DECO, shore(ui, fs, wide), wide);
        let board = kit::panel(ui, DECO, kit::notes(ui, fs, DECO, now, false));
        (art, Some(nodes), board)
    });
    kit::shell(ui, fs, win, kit::Shell { deco: DECO, bg: 0x0a1424, build })
}

/// The sidebar: the lighthouse header, the voice rooms as boats, the text rooms and the
/// people on the dock.
fn shore(ui: &Ui, fs: &Fs, wide: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let rooms = stage::rooms(fs);
    let people = stage::people(fs);
    let now = stage::now(fs);
    let lighthouse = kit::slot(ID, "lighthouse_icon", "", || lighthouse(true).pad(0));
    let header = w::row(ui)
        .gap(unit * 2.0)
        .align(Align::Center)
        .child({
            // Half the size on a phone, where the list has little room.
            let k = if wide { 2.0 } else { 1.0 };
            w::pixel_image(ui, lighthouse.clone(), String::new()).width(lighthouse.width as f32 * k).height(lighthouse.height as f32 * k)
        })
        .child(w::column(ui).gap(0.0).child(w::text(ui, move || now.get().map(|n| n.title).unwrap_or_default()).style(Style::new().weight(700.0)).truncate()).child(w::text(ui, move || now.get().map(|n| n.sub).unwrap_or_default()).variant("small").truncate()));
    // The boats: every voice room, the one you are on marked; pressing one boards it.
    let boats = w::column(ui).gap(unit);
    let (u, f, b2) = (ui.clone(), fs.clone(), boats.clone());
    let boats = boats.bind(move || {
        let rs = rooms.get();
        untrack(|| {
            b2.clear();
            for (i, r) in rs.iter().filter(|r| r.voice).enumerate() {
                let (action, id, afk) = (f.clone(), r.id, kit::is_afk(r));
                let icon = if afk { kit::slot(ID, "rowboat", "", rowboat) } else { kit::slot(ID, "boat_small", &format!("{}", i % 3), || boat(false, i as u64)) };
                let (iw, ih) = (32.0, 32.0 * icon.height as f32 / icon.width.max(1) as f32);
                let mut row = w::row(&u)
                    .gap(unit * 2.0)
                    .align(Align::Center)
                    .fill_width()
                    .child(w::pixel_image(&u, icon, String::new()).width(iw).height(ih).layout(|l| l.shrink = 0.0))
                    .child(w::text(&u, r.name.clone()).truncate().grow(1.0));
                if !r.people.is_empty() {
                    row = row.child(w::text(&u, r.people.len().to_string()).variant("small"));
                }
                let words = if afk { tf!("{} (rowboat)", kit::room_words(r)) } else { tf!("{} (board)", kit::room_words(r)) };
                let b = u.el("button").variant("quiet").fill_width().child(row).on_click(move || stage::join_voice(&action, id)).semantics(
                    remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Button).label(words).action(remedy_ui::a11y::Action::Click).checked(r.here),
                );
                b.state(States::CHECKED, r.here);
                let _ = b2.clone().child(stage::node_context(&f, b.focusable(true), id));
            }
        });
    });
    let list = w::column(ui).gap(unit);
    let (u, f, l2) = (ui.clone(), fs.clone(), list.clone());
    let list = list.bind(move || {
        let rs = rooms.get();
        untrack(|| {
            l2.clear();
            for r in rs.iter().filter(|r| !r.voice) {
                let (action, id) = (f.clone(), r.id);
                let mut row = w::row(&u).gap(unit * 2.0).align(Align::Center).fill_width();
                row = row.child(w::text(&u, if r.private { tf!("{} (private)", r.name) } else { r.name.clone() }).truncate().grow(1.0));
                if r.unread > 0 {
                    row = row.child(w::badge(&u, r.unread.to_string()));
                }
                let b = u.el("button").variant("quiet").fill_width().child(row).on_click(move || stage::open_text(&action, id)).semantics(
                    remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Button).label(kit::room_words(r)).action(remedy_ui::a11y::Action::Click).checked(r.here),
                );
                b.state(States::CHECKED, r.here);
                let _ = l2.clone().child(stage::node_context(&f, b.focusable(true), id));
            }
        });
    });
    let dock = w::column(ui).gap(unit);
    let (u, d2) = (ui.clone(), dock.clone());
    // A Memo of what the dock shows: `people` changes with every voice level, the dock far
    // less often, and each change rebuilds it.
    let idle = Memo::new(move || {
        let n = now.get();
        people.with(|ps| ps.iter().filter(|p| p.room.is_none()).take(60).map(|p| (p.fp.clone(), p.bot, kit::person_words(p, n.as_ref()))).collect::<Vec<_>>())
    });
    let dock = dock.bind(move || {
        let idle = idle.get();
        untrack(|| {
            d2.clear();
            if idle.is_empty() {
                let _ = d2.clone().child(w::text(&u, t("Nobody on the dock.")).variant("small"));
            }
            for (fp, bot, words) in idle {
                let row = w::row(&u)
                    .gap(unit * 2.0)
                    .align(Align::Center)
                    .child(w::pixel_image(&u, kit::face(kit::look(&fp, bot)), String::new()).width(18.0).height(16.0))
                    .child(w::text(&u, words.clone()).truncate().grow(1.0))
                    .semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::ListItem).label(words));
                let _ = d2.clone().child(row);
            }
        });
    });
    let body = w::column(ui)
        .gap(unit * 2.0)
        .fill_width()
        .child(header)
        .child(w::text(ui, t("Voice")).variant("small"))
        .child(boats)
        .child(w::text(ui, t("Text")).variant("small"))
        .child(list)
        .child(w::text(ui, t("On the dock")).variant("small"))
        .child(dock);
    if wide {
        w::scroll(ui).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0)).child(body)
    } else {
        w::scroll(ui).fill_width().layout(|l| l.max_height = Length::Px(220.0)).child(body)
    }
}

// ----- The harbour's layout -----

/// Where everything in the harbour goes, in design pixels. The harbour is small, so a usual
/// window draws it at twice its size: the boat you are on fills the water.
#[derive(Clone, Debug, PartialEq)]
pub struct Harbour {
    pub w: f32,
    pub h: f32,
    /// The waterline.
    pub sea: f32,
    pub lamp: Point,
    /// Your boat's middle at the waterline.
    pub boat: Point,
}

/// People shown on your boat's deck.
pub const DECK: usize = 6;
/// People shown in the rowboat.
pub const ABOARD: usize = 3;

pub fn harbour() -> Harbour {
    let sea = 150.0;
    Harbour { w: 312.0, h: 290.0, sea, lamp: Point::new(30.0, 82.0), boat: Point::new(200.0, sea + 70.0) }
}

/// Where deck slot `i` of your boat is (feet).
pub fn deck_at(boat: Point, i: usize) -> Point {
    Point::new((boat.x - 96.0 + slot_of(i) as f32 * 34.0 + 12.0).round(), boat.y - 18.0)
}

/// Which place along the deck the `i`th person stands at (the middle fills first).
fn slot_of(i: usize) -> usize {
    [3, 2, 4, 1, 5, 0][i.min(5)]
}

fn harbour_scene(ui: &Ui, fs: &Fs, rooms_now: &[Room]) -> (El, Rc<Cell<bool>>) {
    let rooms = stage::rooms(fs);
    let people = stage::people(fs);
    let now = stage::now(fs);
    let hb = Rc::new(harbour());
    let _ = rooms_now;
    let (tick, alive) = kit::ticker(ui, Duration::from_millis(100), true);
    let clock_tick = kit::ticker_on(ui, Duration::from_secs(1), false, alive.clone());
    let beam = Rc::new(Cell::new(None::<f32>));
    // The boat you are on (any voice room but the rowboat).
    let aboard = Memo::new(move || {
        let n = now.get()?;
        let id = n.voice_room?;
        rooms.get().into_iter().find(|r| r.id == id && !kit::is_afk(r))
    });

    let back = {
        let hb = hb.clone();
        move |cx: &mut PaintCx<'_>| {
            let ph = kit::phase(cx, tick);
            let img = kit::slot(ID, "harbour", &format!("{}x{}", hb.w, hb.h), || backdrop(&hb));
            kit::put(cx, &img, -MARGIN, -MARGIN, 1.0);
            kit::stars(cx, Rect::new(-MARGIN, -MARGIN, hb.w + MARGIN, hb.sea - 40.0), 71, 160, ph);
        }
    };
    let afk = Memo::new(move || {
        let n = now.get()?;
        let id = n.voice_room?;
        rooms.get().into_iter().find(|r| r.id == id && kit::is_afk(r))
    });
    let live = {
        let hb = hb.clone();
        move |cx: &mut PaintCx<'_>| draw_live(cx, &hb, &people.get(), now.get().as_ref(), aboard.get(), afk.get(), kit::phase(cx, tick), &beam)
    };
    let mut sc = scene(ui, t("The harbour"), Size::new(hb.w, hb.h), SceneOptions::default().pixel_perfect(false)).layer(Layer::paint(back)).layer(Layer::paint(live));

    // Your boat's name and clock.
    let u = ui.clone();
    let title = show(ui, move || aboard.get().is_some(), move || {
        let unit = u.theme().spacing.unit;
        w::column(&u)
            .align(Align::Center)
            .gap(0.0)
            .child(kit::plate(&u, move || aboard.get().map(|r| r.name).unwrap_or_default(), 0x0c1626, 0xeef3f7))
            .child(
                w::text(&u, move || {
                    clock_tick.get();
                    now.get().and_then(|n| n.since).map(stage::clock).unwrap_or_default()
                })
                .style(Style::new().mono(true).background(col(0x0c1626)).foreground(col(0xeef3f7)).padding(Insets::symmetric(unit * 0.25, unit * 2.0)).radius(3.0)),
            )
    })
    .el();
    let b = hb.boat;
    // Hung above the names at its own size, so a smaller harbour doesn't push it onto them.
    sc = sc.place_at(Anchor::point(b.x, b.y - 104.0).place(Hang::Center, Hang::End), title);
    // Names over the people on deck.
    for i in 0..DECK {
        let who = Memo::new(move || {
            let r = aboard.get()?;
            Some(kit::seat(&kit::people_in(&r, &people.get()), DECK, i))
        });
        let words = move || match who.get() {
            Some(s) => kit::seat_words(&s, now.get().as_ref()),
            None => String::new(),
        };
        // A Memo: `who` changes with every voice level, the name far less often.
        let short = Memo::new(move || match who.get() {
            Some(Seat::One(p)) => p.name,
            Some(Seat::More(rest)) => tf!("+{}", rest.len()),
            _ => String::new(),
        });
        let short = move || short.get();
        let u = ui.clone();
        let tag = show(ui, move || who.get().is_some_and(|s| !matches!(s, Seat::Empty)), move || {
            // Small, as in the picture: names stay over their people and off the cabin.
            let unit = u.theme().spacing.unit;
            w::text(&u, short)
                .nowrap()
                .style(
                    Style::new()
                        .background(col(0x0c1626).with_alpha(0.88))
                        .foreground(col(0xeef3f7))
                        .radius(3.0)
                        .padding(Insets::symmetric(unit * 0.25, unit * 1.25))
                        .weight(700.0)
                        .text_size(u.theme().type_scale.small),
                )
                .truncate()
                .layout(|l| {
                    l.shrink = 1.0;
                    l.max_width = Length::Percent(1.0);
                })
                .semantics(move || remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Label).label(words()))
        })
        .el()
        .layout(|l| {
            l.shrink = 1.0;
            l.max_width = Length::Percent(1.0);
        });
        // Neighbours' names on two rows, so long names don't cover each other. The gap is in
        // screen pixels, so the two rows stay one name apart however large the harbour is drawn.
        let lift = if slot_of(i).is_multiple_of(2) { 0.0 } else { 20.0 };
        // A name wider than its place ends in "…" rather than covering the next one.
        let tag = w::row(ui)
            .fill_width()
            .justify(Justify::Center)
            .align(Align::Center)
            .style(Style::new().padding(Insets { bottom: lift, ..Insets::default() }))
            .child(tag);
        let p = deck_at(hb.boat, i);
        // Each name sits just over its person's head, as in the picture.
        let foot = p.y - 33.0;
        sc = sc.place_at(Anchor { rect: Rect::new(p.x - 34.0, foot, p.x + 34.0, foot), x: Hang::Fill, y: Hang::End }, tag);
    }
    // The rowboat's people, told to screen readers while you are in it.
    for i in 0..ABOARD {
        let words = move || match afk.get() {
            Some(r) => kit::seat_words(&kit::seat(&kit::people_in(&r, &people.get()), ABOARD, i), now.get().as_ref()),
            None => String::new(),
        };
        sc = sc.place_at(Anchor::rect(b.x - 30.0 + i as f32 * 24.0, b.y - 34.0, 12.0, 28.0), kit::said(ui, words));
    }
    let el: El = sc.into();
    (el, alive)
}

// ----- The art -----

const MARGIN: f32 = 220.0;

/// A lighthouse, red and white bands, a lit lamp room, about 30 by 70.
fn lighthouse(lit: bool) -> Canvas {
    let (w, h) = (30, 72);
    let mut c = Canvas::new(w, h);
    // Tower: tapering, banded, lit from the left.
    for y in 18..h {
        let k = (y - 18) as f32 / (h - 18) as f32;
        let half = (7.0 + k * 6.0) as i32;
        let band = ((y - 18) / 9) % 2 == 0;
        for x in -half..=half {
            let rel = (x + half) as f32 / (2 * half) as f32;
            let base = if band { [0xf0ece4, 0xd8d0c4, 0xa8a094] } else { [0xd8443a, 0xb02c26, 0x7a1c1a] };
            let tone = if rel < 0.3 { base[0] } else if rel < 0.75 { base[1] } else { base[2] };
            c.set(w / 2 + x, y, tone);
        }
    }
    // Gallery and lamp room.
    c.rect(w / 2 - 10, 16, 21, 3, 0x2a2a34);
    c.hline(w / 2 - 10, 16, 21, 0x5a5a6a);
    for x in (w / 2 - 9..w / 2 + 10).step_by(3) {
        c.vline(x, 12, 4, 0x3a3a44);
    }
    let glass = if lit { [0xfff6c0, 0xffd24a] } else { [0x4a5468, 0x2a3040] };
    c.rect(w / 2 - 5, 6, 11, 10, glass[1]);
    c.rect(w / 2 - 3, 7, 5, 8, glass[0]);
    c.vline(w / 2 - 5, 6, 10, 0x2a2a34);
    c.vline(w / 2 + 5, 6, 10, 0x2a2a34);
    // Cap.
    for y in 0..6 {
        c.hline(w / 2 - y - 1, y + 1, 2 * y + 3, if y < 2 { 0x7a2420 } else { 0xa83a30 });
    }
    c.set(w / 2, 0, 0x2a2a34);
    // Door and a window.
    c.rect(w / 2 - 2, h - 9, 5, 9, 0x2a1810);
    c.rect(w / 2 - 1, 36, 3, 4, 0x1a2030);
    let mut c = c.pad(1);
    c.outline(0x0a0a10, 0x0e0e16);
    c
}

/// The harbour, drawn once: sky, far hills and town lights, the sea, and the lighthouse on
/// its rocks.
fn backdrop(hb: &Harbour) -> Canvas {
    let m = MARGIN as i32;
    let (w, h) = (hb.w as i32 + 2 * m, hb.h as i32 + 2 * m);
    let mut c = Canvas::new(w, h);
    let sea = m + hb.sea as i32;
    c.gradient(0, 0, w, sea, &[0x050a18, 0x0a1430, 0x12204a, 0x1c3060, 0x24386a]);
    // Moon.
    let (mx, my) = (m + 170, m + 34);
    for r in [20i32, 14] {
        for y in -r..=r {
            for x in -r..=r {
                if x * x + y * y <= r * r && (x + y).rem_euclid(2) == 0 {
                    c.set(mx + x, my + y, if r == 20 { 0x1a2c5a } else { 0x24386a });
                }
            }
        }
    }
    c.disc(mx, my, 8, 0xf2eed8);
    c.disc(mx - 3, my - 1, 7, 0x1a2c5a);
    // Clouds.
    for i in 0..7u64 {
        let (x, y) = ((fr(81, i) * w as f32) as i32, m + 10 + (fr(82, i) * (hb.sea - 70.0)) as i32);
        let len = 30 + (rnd(83, i) % 70) as i32;
        c.rect(x, y, len, 3, 0x1e3058);
        c.rect(x + 8, y - 3, len - 20, 3, 0x26406c);
        c.rect(x + 14, y - 5, len / 3, 2, 0x2e4a7a);
        c.dither(x - 4, y + 3, len + 8, 1, 0x1e3058, 0x16264a);
    }
    // Far hills with a town's lights.
    for x in 0..w {
        let hh = 18.0 + (x as f32 * 0.013).sin() * 10.0 + (x as f32 * 0.041).sin() * 4.0;
        for y in (sea - hh as i32)..sea {
            c.set(x, y, if y < sea - hh as i32 + 2 { 0x1a2440 } else { 0x0e162a });
        }
    }
    for i in 0..40u64 {
        let x = (fr(84, i) * w as f32) as i32;
        let y = sea - 3 - (rnd(85, i) % 10) as i32;
        if c.get(x, y) == Some(0x0e162a) {
            c.set(x, y, if i % 3 == 0 { 0xffd27a } else { 0xf2a84a });
        }
    }
    // Sea: dark bands with wave strokes, lighter far off.
    c.gradient(0, sea, w, h - sea, &[0x1a3058, 0x13244a, 0x0e1c3a, 0x0a1530, 0x081026]);
    for i in 0..((w * (h - sea)) / 90) as u64 {
        let x = (fr(86, i) * w as f32) as i32;
        let y = sea + 2 + (fr(87, i) * (h - sea) as f32).powf(1.3) as i32;
        let len = 3 + (rnd(88, i) % 6) as i32 + (y - sea) / 30;
        c.hline(x, y, len, if i % 4 == 0 { 0x2a4a7a } else { 0x1c3460 });
        c.hline(x + 1, y + 1, len - 2, 0x0a1430);
    }
    // Rocks under the lighthouse and the lighthouse.
    let (lx, ly) = (m + hb.lamp.x as i32, m + hb.lamp.y as i32);
    for i in 0..9u64 {
        let rx = lx - 46 + (i as i32) * 11 + (rnd(89, i) % 5) as i32;
        let r = kit::rock(18 + (rnd(90, i) % 10) as i32, 14 + (rnd(91, i) % 8) as i32, i + 40);
        c.blit(&r, rx, sea - 18 + (rnd(92, i) % 10) as i32);
    }
    let lh = lighthouse(true);
    c.blit(&lh, lx - lh.w / 2, ly - 10);
    c
}

/// A boat: hull, a cabin with windows, a mast. `big` is the boat you are on.
fn boat(big: bool, seed: u64) -> Canvas {
    let (w, h) = if big { (210, 92) } else { (84, 40) };
    let mut c = Canvas::new(w, h);
    let hull = if seed.is_multiple_of(3) { [0x1e2a44, 0x2c3c5e, 0x40547a] } else if seed % 3 == 1 { [0x3a1c1c, 0x5a2a28, 0x7a3a34] } else { [0x1e3a34, 0x2a5248, 0x3e6e60] };
    let hull_h = if big { 30 } else { 13 };
    let top = h - hull_h - 2;
    for y in 0..hull_h {
        let k = y as f32 / hull_h as f32;
        let inset = (k * k * hull_h as f32 * 0.9) as i32;
        let bow = ((1.0 - k) * if big { 14.0 } else { 6.0 }) as i32;
        for x in inset..w - inset + bow - if big { 14 } else { 6 } {
            let tone = if y < 2 { 0xd8d0c0 } else if y < 4 { hull[2] } else if y > hull_h - 4 { 0x7a2a22 } else { hull[1] };
            c.set(x, top + y, tone);
        }
    }
    c.hline(0, top, w - if big { 2 } else { 1 }, 0xf0ece0);
    // Portholes.
    for x in (if big { 20 } else { 10 }..w - 20).step_by(if big { 22 } else { 14 }) {
        c.disc(x, top + hull_h / 2, if big { 2 } else { 1 }, 0x0e1424);
        c.set(x - 1, top + hull_h / 2 - 1, 0x8aa0c0);
    }
    // Cabin.
    let (cx0, cw, ch) = if big { (w / 2 - 34, 64, 34) } else { (w / 2 - 14, 26, 14) };
    c.rect(cx0, top - ch, cw, ch, 0xe8e2d4);
    c.rect(cx0, top - ch, 3, ch, 0xfaf6ec);
    c.rect(cx0 + cw - 4, top - ch, 4, ch, 0xb8b0a0);
    c.rect(cx0 - 3, top - ch - 3, cw + 6, 3, 0x3a3a48);
    let win = if big { 8 } else { 4 };
    for k in 0..(cw / (win + 4)) {
        c.rect(cx0 + 4 + k * (win + 4), top - ch + 5, win, win, 0x1a2234);
    }
    if big {
        // Wheelhouse on top, a funnel and a mast.
        c.rect(cx0 + 14, top - ch - 18, 34, 15, 0xd8d2c4);
        c.rect(cx0 + 18, top - ch - 14, 10, 6, 0x1a2234);
        c.rect(cx0 + 32, top - ch - 14, 10, 6, 0x1a2234);
        c.rect(cx0 + 12, top - ch - 21, 38, 3, 0x3a3a48);
        c.rect(cx0 + cw - 2, top - ch - 30, 10, 26, 0x8a2a24);
        c.rect(cx0 + cw - 2, top - ch - 30, 10, 3, 0x2a2a34);
        c.rect(cx0 + cw, top - ch - 28, 2, 22, 0xb83a30);
        c.vline(cx0 + 30, 0, top - ch - 21, 0x4a4a58);
        c.hline(cx0 + 22, 8, 17, 0x4a4a58);
        c.rect(cx0 + 29, 0, 3, 3, 0xff5a4e);
        // Railing along the deck.
        for x in (6..w - 20).step_by(6) {
            c.vline(x, top - 8, 8, 0x8a8a98);
        }
        c.hline(6, top - 8, w - 26, 0xb8b8c4);
    } else {
        c.vline(w / 2 + 2, 0, top - ch - 3, 0x4a4a58);
        c.rect(w / 2 + 1, 0, 3, 2, 0xffd27a);
    }
    let mut c = c.pad(1);
    c.outline(0x05070e, 0x0a0e18);
    c
}

fn rowboat() -> Canvas {
    let mut c = Canvas::new(46, 14);
    for y in 0..10 {
        let inset = y * y / 6;
        for x in inset..46 - inset {
            c.set(x, 4 + y, if y < 2 { 0xb08a54 } else if y < 7 { 0x8a6438 } else { 0x5a3e22 });
        }
    }
    c.hline(0, 4, 46, 0xd0a86a);
    c.rect(8, 5, 30, 2, 0x4a3218);
    c.line(4, 2, 16, 11, 0xc8a070);
    c.line(42, 2, 30, 11, 0xc8a070);
    let mut c = c.pad(1);
    c.outline(0x05070e, 0x0a0e18);
    c
}

#[allow(clippy::too_many_arguments)]
fn draw_live(cx: &mut PaintCx<'_>, hb: &Harbour, people: &[Person], now: Option<&Now>, aboard: Option<Room>, afk: Option<Room>, ph: u64, beam: &Cell<Option<f32>>) {
    let still = cx.reduced_motion;
    let bob = |seed: u64| if still { 0.0 } else { (((ph as f32 + seed as f32 * 7.0) * 0.18).sin() * 1.2).round() };
    // Shimmer on the water: light strokes drifting, brighter under the lamp and the moon.
    for i in 0..90u64 {
        let y = (hb.sea + 4.0 + fr(101, i).powf(1.2) * (hb.h - hb.sea)).round();
        let drift = if cx.reduced_motion { 0.0 } else { ((ph + i * 3) % 40) as f32 * 0.5 };
        let x = ((fr(102, i) * (hb.w + 80.0) - 40.0 + drift) % (hb.w + 80.0)).round();
        let on = cx.reduced_motion || (ph / 2 + i) % 6 < 4;
        if on {
            let near = (x - 170.0).abs() < 30.0 || (x - hb.lamp.x).abs() < 24.0;
            kit::fill(cx, x, y, 2.0 + (rnd(103, i) % 4) as f32, 1.0, col(if near { 0xc8dcff } else { 0x3a5a8a }));
        }
    }
    // Moon's path on the water.
    for k in 0..10 {
        let y = hb.sea + 6.0 + k as f32 * 7.0;
        let wob = if cx.reduced_motion { 0.0 } else { ((ph as f32 * 0.3 + k as f32).sin() * 3.0).round() };
        kit::fill(cx, 166.0 + wob, y, 8.0 - k as f32 * 0.5, 1.0, col(0xb8c8e8));
    }
    // The lamp.
    let pulse = if cx.reduced_motion { 0.0 } else { (ph as f32 * 0.4).sin() * 0.06 };
    kit::glow(cx, hb.lamp, 36.0, 36.0, 0xfff2b0, 0.65 + pulse);
    // Your boat, with its people on deck at twice the size.
    let mut target = None;
    if let Some(r) = &aboard {
        let b = Point::new(hb.boat.x, hb.boat.y + bob(7));
        kit::glow(cx, Point::new(b.x, b.y - 30.0), 150.0, 70.0, 0xffc870, 0.16);
        let img = kit::slot(ID, "boat_big", "", || boat(true, 0));
        let deck = kit::people_in(r, people);
        // People behind the railing first, then the hull over their feet.
        let mut drawn = Vec::new();
        for i in 0..DECK {
            let p = deck_at(b, i);
            match kit::seat(&deck, DECK, i) {
                Seat::One(q) => {
                    if q.speaking && target.is_none() {
                        target = Some(Point::new(p.x, p.y - 40.0));
                    }
                    drawn.push((p, Some(q)));
                }
                Seat::More(rest) => {
                    if rest.iter().any(|q| q.speaking) && target.is_none() {
                        target = Some(Point::new(p.x, p.y - 30.0));
                    }
                    drawn.push((p, None));
                }
                Seat::Empty => {}
            }
        }
        kit::put(cx, &img, b.x - 106.0, b.y - 92.0, 1.0);
        for (p, q) in drawn {
            match q {
                Some(q) => {
                    let (lk, d) = (kit::look(&q.fp, q.bot), Doing::of(&q, now));
                    kit::person(cx, lk, Pose::Stand, d, p.x, p.y, 2.0, ph);
                }
                None => kit::more_token(cx, deck.len().saturating_sub(DECK - 1), p.x, p.y, 2.0),
            }
        }
        // Reflection of the hull and its lights.
        for k in 0..6 {
            let wob = if cx.reduced_motion { 0.0 } else { ((ph as f32 * 0.35 + k as f32).sin() * 2.0).round() };
            kit::fill(cx, b.x - 90.0 + wob, b.y + 4.0 + k as f32 * 4.0, 180.0 - k as f32 * 22.0, 1.0, col(if k % 2 == 0 { 0x2a4a7a } else { 0x5a4a3a }));
        }
    } else if let Some(r) = &afk {
        // The AFK room: you sit in the rowboat on the open water.
        let b = Point::new(hb.boat.x, hb.boat.y + bob(99));
        let inside = kit::people_in(r, people);
        for k in 0..ABOARD {
            let fx = b.x - 24.0 + k as f32 * 24.0;
            match kit::seat(&inside, ABOARD, k) {
                Seat::One(p) => {
                    let (lk, d) = (kit::look(&p.fp, p.bot), Doing::of(&p, now));
                    kit::person(cx, lk, Pose::Sit, d, fx, b.y - 8.0, 2.0, ph);
                }
                Seat::More(rest) => kit::more_token(cx, rest.len(), fx, b.y - 8.0, 2.0),
                Seat::Empty => {}
            }
        }
        let img = kit::slot(ID, "rowboat", "", rowboat);
        kit::put_in(cx, &img, Rect::new(b.x - 48.0, b.y - 24.0, b.x + 48.0, b.y + 8.0));
        kit::fill(cx, b.x - 40.0, b.y + 10.0, 80.0, 1.0, col(0x2a4a7a));
    } else {
        // No boat: a buoy where your boat would be.
        let b = Point::new(hb.boat.x, hb.boat.y + bob(7));
        kit::fill(cx, b.x - 4.0, b.y - 10.0, 9.0, 10.0, col(0xd8443a));
        kit::fill(cx, b.x - 4.0, b.y - 6.0, 9.0, 2.0, col(0xf0ece4));
        kit::fill(cx, b.x, b.y - 16.0, 1.0, 6.0, col(0x2a2a34));
    }
    // The beam: to whoever talks; sweeping the sea while nobody does.
    let want = match target {
        Some(p) => (p.y - hb.lamp.y).atan2(p.x - hb.lamp.x),
        None if cx.reduced_motion => 0.32,
        None => 0.3 + (ph as f32 * 0.04).sin() * 0.28,
    };
    let a = match beam.get() {
        Some(prev) if !cx.reduced_motion => prev + (want - prev) * 0.35,
        _ => want,
    };
    beam.set(Some(a));
    let len = match target {
        Some(p) => ((p.x - hb.lamp.x).powi(2) + (p.y - hb.lamp.y).powi(2)).sqrt() + 30.0,
        None => 420.0,
    };
    let spread = 0.12;
    let (l, e1, e2) = (hb.lamp, Point::new(hb.lamp.x + (a - spread).cos() * len, hb.lamp.y + (a - spread).sin() * len), Point::new(hb.lamp.x + (a + spread).cos() * len, hb.lamp.y + (a + spread).sin() * len));
    let mut path = Path::new();
    path.move_to(Point::new(l.x, l.y - 3.0)).line_to(e1).line_to(e2).line_to(Point::new(l.x, l.y + 3.0)).close();
    let end = Point::new(hb.lamp.x + a.cos() * len, hb.lamp.y + a.sin() * len);
    cx.list.push(Item::PushLayer { opacity: 1.0, blend: Blend::Screen });
    cx.list.push(Item::FillPath {
        path,
        brush: Brush::Linear { start: l, end, stops: vec![Stop { offset: 0.0, color: col(0x9affdc).with_alpha(0.5) }, Stop { offset: 1.0, color: col(0x9affdc).with_alpha(0.06) }] },
        even_odd: false,
    });
    cx.list.push(Item::PopLayer);
    if let Some(p) = target {
        kit::glow(cx, Point::new(p.x, p.y + 20.0), 34.0, 40.0, 0xc8fff0, 0.35);
    }
    let _ = (dark(0, 0.0), light(0, 0.0), mix(0, 0, 0.0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn your_boat_fills_the_water_and_its_deck_places_stand_apart() {
        let hb = harbour();
        // Small enough for a usual window (about 630 by 680 between the sides) at twice the size.
        assert!(hb.w * 2.0 <= 630.0 && hb.h * 2.0 <= 680.0, "{} by {}", hb.w, hb.h);
        assert!(hb.boat.x - 106.0 >= hb.lamp.x + 10.0 && hb.boat.x + 106.0 <= hb.w + 2.0, "the boat in the harbour, clear of the lighthouse");
        let deck: Vec<Point> = (0..DECK).map(|i| deck_at(hb.boat, i)).collect();
        for (i, a) in deck.iter().enumerate() {
            for b in &deck[i + 1..] {
                assert!((a.x - b.x).abs() >= 30.0, "deck places apart");
            }
        }
    }

    #[test]
    fn palette_reads() {
        let mut theme = Theme::dark_forest();
        tune(&mut theme);
        let c = &theme.colors;
        for (bg, what) in [(c.bg, "bg"), (c.panel, "panel"), (c.card, "card"), (col(DECO.button), "deck"), (col(DECO.paper), "note")] {
            assert!(c.text.contrast(bg) >= 7.0, "text on {what}: {}", c.text.contrast(bg));
            assert!(c.muted.contrast(bg) >= 4.5, "muted on {what}: {}", c.muted.contrast(bg));
        }
        assert!(c.on_accent.contrast(c.accent) >= 4.5);
    }
}
