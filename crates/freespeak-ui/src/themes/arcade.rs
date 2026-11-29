//! The Arcade theme (docs/design/themes.md, "Arcade"; docs/design/themes/arcade.jpg): a
//! space is a cabinet.
//!
//! - The marquee carries the space's name in lit letters, FreeSpeak's mark, and FreeSpeak's
//!   own trust strip in a bezel.
//! - The ROOMS menu lists every room with its count; the arrow keys move through it like a game
//!   menu (Home and End to the ends) and Enter or a press goes in.
//! - The people in your voice room are players on the stage, each with a level bar over their
//!   head that is their live voice level; the selected player wears the cursor.
//! - The side screen shows the talk, newest at the bottom, with the message box under it.
//! - Big cabinet buttons: Mic, Deafen, hold-to-talk, and the talk mode; sharing beside them.
//! - The joystick: left and right pick the player, up and down set their volume for you (drag
//!   the stick, or focus it and use the arrow keys).
//!
//! It keeps its own palette (pixel art; `accepts_skins: false`), checked against the skin
//! balancing rules by its tests. Narrow windows (a phone) get the cabinet stood upright
//! (`narrow: true`): marquee, stage, rooms, screen and the control deck in one scrolling column.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use freespeak_core::voice::VoiceMode;
use remedy_ui::a11y::{Action, Role, Semantics};
use remedy_ui::core::{Color, CornerRadii, Insets, Point, Rect, Vec2};
use remedy_ui::input::{Key, PointerPhase};
use remedy_ui::layout::{Align, Justify, Length};
use remedy_ui::paint::{Brush, Item, Path, Stroke, StrokeCap};
use remedy_ui::reactive::{untrack, Effect, Memo, Signal};
use remedy_ui::stage::{big_button, display_text, BigButtonOptions, ButtonLook, DisplayOptions, Marquee};
use remedy_ui::style::{ensure_contrast, StylePatch, Theme};
use remedy_ui::viz::{Clock, Moved, Ticker};
use remedy_ui::widgets as w;
use remedy_ui::{show, El, PaintCx, Ui, Window};

use crate::fs::Fs;
use crate::lang::t;
use crate::stage::{self, Now, Person, Room};
use crate::tf;
use crate::themes::common;
use crate::themes::studio::kit;
use crate::themes::ThemeInfo;
use crate::views::chat::Line;
use crate::views::voice::MAX_VOLUME;

const ID: &str = "arcade";

pub fn info() -> ThemeInfo {
    ThemeInfo {
        id: ID,
        name: "Arcade",
        blurb: "A cabinet: the NODES menu, players on a stage with level bars, big buttons and a joystick for volume.",
        accepts_skins: false,
        tune,
        narrow: true,
        stage,
    }
}

/// The cabinet's palette: midnight purple, neon edges, red and violet buttons, the yellow of
/// the ROOMS heading. Its tests hold it to the skin balancing rules.
pub mod palette {
    use remedy_ui::core::Color;

    pub const BG: Color = Color { r: 0.051, g: 0.039, b: 0.122, a: 1.0 };
    pub const PANEL: Color = Color { r: 0.086, g: 0.063, b: 0.204, a: 1.0 };
    pub const CARD: Color = Color { r: 0.129, g: 0.102, b: 0.282, a: 1.0 };
    pub const TEXT: Color = Color { r: 0.957, g: 0.941, b: 1.0, a: 1.0 };
    pub const MUTED: Color = Color { r: 0.741, g: 0.702, b: 0.918, a: 1.0 };
    pub const VIOLET: Color = Color { r: 0.698, g: 0.502, b: 1.0, a: 1.0 };
    pub const RED: Color = Color { r: 1.0, g: 0.286, b: 0.380, a: 1.0 };
    pub const YELLOW: Color = Color { r: 1.0, g: 0.827, b: 0.278, a: 1.0 };
    pub const GREEN: Color = Color { r: 0.255, g: 0.898, b: 0.553, a: 1.0 };
    pub const LINE: Color = Color { r: 0.31, g: 0.243, b: 0.588, a: 1.0 };
    pub const NEON: Color = Color { r: 0.647, g: 0.333, b: 1.0, a: 1.0 };
}

fn tune(t: &mut Theme) {
    use palette::*;
    let c = &mut t.colors;
    c.bg = BG;
    c.panel = PANEL;
    c.card = CARD;
    c.text = TEXT;
    c.muted = MUTED;
    c.accent = VIOLET;
    c.on_accent = BG;
    c.danger = RED;
    c.warn = YELLOW;
    c.ok = GREEN;
    c.line = Some(LINE);
    c.custom.insert("speaking".into(), GREEN);
    c.custom.insert("rail".into(), BG);
    c.custom.insert("raised".into(), CARD);
    t.radii.small = 2.0;
    t.radii.medium = 4.0;
    t.radii.large = 8.0;
}

fn stage(ui: &Ui, fs: &Fs, win: &Window) -> El {
    let width = fs.width;
    let wide = Memo::new(move || width.get() >= 720.0);
    let holder = ui.el("arcade_holder").column().grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0));
    let (u, f, wn) = (ui.clone(), fs.clone(), win.clone());
    kit::rebuild(holder, wide, move |h, wide| {
        let _ = h.clone().child(cabinet(&u, &f, &wn, *wide));
    })
}

fn cabinet(ui: &Ui, fs: &Fs, win: &Window, wide: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let people = stage::people(fs);
    let now = stage::now(fs);
    let rooms = stage::rooms(fs);
    let leaves = kit::room_leaves(people, now);
    // The player the joystick drives: kept while they stay in the room, else the first other.
    let selected: Signal<Option<u32>> = Signal::new(None);
    let _ = Effect::new(move || {
        let ls = leaves.get();
        let cur = untrack(|| selected.get());
        let others: Vec<u32> = people.with(|v| ls.iter().copied().filter(|l| v.iter().any(|p| p.leaf == *l && !p.you)).collect());
        if cur.is_none_or(|c| !others.contains(&c)) {
            selected.set(others.first().copied());
        }
    });
    let room = fs.room_height;
    let gap = unit * 3.0;
    let root = w::column(ui)
        .grow(1.0)
        .fill_width()
        .gap(gap)
        .padding(Insets::all(if wide { unit * 4.0 } else { unit * 2.0 }))
        .layout(|l| l.min_height = Length::Px(0.0))
        .paint(|cx| {
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            if !kit::slot(cx, ID, "cabinet", r) {
                kit::once(cx, "arcade-cabinet", 0, |cx| cabinet_art(cx, r));
            }
        })
        .on_resize(move |s| {
            if (room.get_untracked().unwrap_or(0.0) - s.height).abs() > 0.5 {
                room.set(s.height);
            }
        })
        .semantics(Semantics::new(Role::Group).label(t("Arcade cabinet").to_owned()));
    if wide {
        root.child(marquee(ui, fs, now, true))
            .child(
                w::row(ui)
                    .fill_width()
                    .grow(1.0)
                    .gap(gap)
                    .align(Align::Stretch)
                    .layout(|l| l.min_height = Length::Px(0.0))
                    .child(menu(ui, fs, rooms).width(240.0).layout(|l| l.shrink = 0.0))
                    .child(
                        w::column(ui)
                            .grow(1.0)
                            .gap(gap)
                            .layout(|l| {
                                l.min_width = Length::Px(0.0);
                                l.min_height = Length::Px(0.0);
                            })
                            .child(stage::share_stage(ui, fs, win))
                            .child(players(ui, fs, people, leaves, selected, true).grow(1.0)),
                    )
                    .child(screen(ui, fs).width(360.0).layout(|l| l.shrink = 0.0)),
            )
            .child(deck(ui, fs, people, now, selected, true))
    } else {
        let col = w::column(ui)
            .fill_width()
            .gap(gap)
            .child(marquee(ui, fs, now, false))
            .child(stage::share_stage(ui, fs, win))
            .child(players(ui, fs, people, leaves, selected, false).height(300.0))
            .child(menu(ui, fs, rooms))
            .child(screen(ui, fs).height(420.0))
            .child(deck(ui, fs, people, now, selected, false));
        root.child(w::scroll(ui).fill_width().child(col))
    }
}

/// The cabinet's sides and frame: deep purple with neon edges and bolts.
fn cabinet_art(cx: &mut PaintCx<'_>, r: Rect) {
    use palette::*;
    cx.list.fill_rect(r, kit::vgrad(r, BG.mix_oklab(NEON, 0.06), BG));
    // A neon trim just inside the edge, glowing.
    let trim = r.deflate(Insets::all(5.0));
    kit::glow(cx, trim, 10.0, NEON.with_alpha(0.25), 14.0);
    cx.list.fill_rect(r.deflate(Insets::all(7.0)), Brush::Solid(BG));
    cx.list.border(trim, CornerRadii::all(10.0), 2.0, NEON.with_alpha(0.75));
    // Diagonal side art: faint stripes.
    let mut x = -r.height();
    let mut i = 0;
    while x < r.width() {
        let mut p = Path::new();
        p.move_to(Point::new(x, r.max.y));
        p.line_to(Point::new(x + r.height(), r.min.y));
        let a = if i % 3 == 0 { 0.05 } else { 0.02 };
        cx.list.push(Item::StrokePath { path: p, stroke: Stroke::new(14.0), brush: Brush::Solid(NEON.with_alpha(a)) });
        x += 46.0;
        i += 1;
    }
}

/// A screen bezel: dark glass in a raised frame with corner bolts, lit at its edge.
fn bezel(cx: &mut PaintCx<'_>, r: Rect, edge: Color, seed: u64) {
    use palette::*;
    kit::once(cx, "arcade-bezel", seed, |cx| {
        let rad = CornerRadii::all(8.0);
        cx.list.fill_rounded(r, rad, kit::vgrad(r, PANEL.mix_oklab(Color::WHITE, 0.04), PANEL));
        cx.list.border(r, rad, 2.0, edge.with_alpha(0.85));
        cx.list.border(r.deflate(Insets::all(4.0)), CornerRadii::all(6.0), 1.0, Color::BLACK.with_alpha(0.6));
        for (x, y) in [(r.min.x + 9.0, r.min.y + 9.0), (r.max.x - 9.0, r.min.y + 9.0), (r.min.x + 9.0, r.max.y - 9.0), (r.max.x - 9.0, r.max.y - 9.0)] {
            kit::screw(cx, Point::new(x, y), 3.0, LINE.mix_oklab(Color::WHITE, 0.2));
        }
    });
}

// ----- The marquee -----

fn marquee(ui: &Ui, fs: &Fs, now: Memo<Option<Now>>, wide: bool) -> El {
    use palette::*;
    let unit = ui.theme().spacing.unit;
    let logo = match crate::icon::picture(64) {
        Some(img) => w::pixel_image(ui, img, String::new()).width(64.0).height(64.0).layout(|l| l.shrink = 0.0).semantics(Semantics::new(Role::Image).hidden(true)),
        None => w::spacer(ui).width(0.0),
    };
    let title = display_text(ui, move || now.with(|n| n.as_ref().map(|n| n.title.clone()).unwrap_or_default()), DisplayOptions::default().marquee(Marquee::Overflow))
        .grow(1.0)
        .style(StylePatch::new().background(Color::TRANSPARENT).foreground(RED).text_size(if wide { 44.0 } else { 30.0 }).weight(800.0).mono(true))
        .paint(|cx| {
            // The lit letters' halo behind the board.
            let r = Rect::new(cx.size.width * 0.05, cx.size.height * 0.25, cx.size.width * 0.9, cx.size.height * 0.75);
            kit::glow(cx, r, 20.0, RED.with_alpha(0.22), 28.0);
        });
    let strip = ui
        .el("arcade_trust_bezel")
        .row()
        .padding(Insets::symmetric(unit * 2.0, unit * 3.0))
        .align(Align::Center)
        .style(StylePatch::new().background(BG).radius(8.0))
        .paint(|cx| {
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            kit::glow(cx, r, 8.0, GREEN.with_alpha(0.15), 12.0);
            cx.list.border(r, CornerRadii::all(8.0), 1.5, GREEN.with_alpha(0.7));
        })
        .child(stage::trust_strip(ui, fs));
    let head = w::row(ui).fill_width().gap(unit * 3.0).align(Align::Center).child(logo).child(title);
    let body = if wide {
        head.child(strip.layout(|l| l.max_width = Length::Percent(0.5)))
    } else {
        return panel_box(ui, "arcade-marquee", NEON).column().gap(unit * 2.0).child(head).child(strip.fill_width());
    };
    panel_box(ui, "arcade-marquee", NEON).child(body)
}

/// A framed panel of the cabinet, holding its content.
fn panel_box(ui: &Ui, seed: &'static str, edge: Color) -> El {
    let unit = ui.theme().spacing.unit;
    let s = kit::noise(seed.len() as u32 * 977) as u64;
    ui.el("arcade_panel")
        .row()
        .fill_width()
        .padding(Insets::symmetric(unit * 3.0, unit * 4.0))
        .layout(|l| l.shrink = 0.0)
        .style(StylePatch::new().background(palette::PANEL).radius(8.0))
        .paint(move |cx| {
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            if !kit::nine(cx, ID, "panel_frame", 16, 14.0, r) {
                bezel(cx, r, edge, s ^ seed.len() as u64);
            }
        })
}

// ----- The ROOMS menu -----

fn menu(ui: &Ui, fs: &Fs, rooms: Memo<Vec<Room>>) -> El {
    use palette::*;
    let unit = ui.theme().spacing.unit;
    let keys = Memo::new(move || rooms.with(|v| v.iter().map(|r| r.id).collect::<Vec<_>>()));
    let items: Rc<RefCell<Vec<El>>> = Rc::default();
    let list = ui.el("arcade_menu_items").column().fill_width().gap(2.0);
    let (u, f, it) = (ui.clone(), fs.clone(), items.clone());
    let list = kit::rebuild(list, keys, move |h, ids| {
        it.borrow_mut().clear();
        for id in ids {
            let el = menu_item(&u, &f, rooms, *id);
            it.borrow_mut().push(el.clone());
            let _ = h.clone().child(el);
        }
    });
    // Up and Down walk the menu like a game's; Home and End jump to its ends.
    let it = items.clone();
    let list = list.on_key(move |e| {
        if !e.pressed {
            return false;
        }
        let items = it.borrow();
        let n = items.len();
        if n == 0 {
            return false;
        }
        let at = items.iter().position(El::is_focused).unwrap_or(0);
        let next = match e.key {
            Key::ArrowDown => (at + 1) % n,
            Key::ArrowUp => (at + n - 1) % n,
            Key::Home => 0,
            Key::End => n - 1,
            _ => return false,
        };
        items[next].focus();
        items[next].scroll_into_view();
        true
    });
    let heading = w::text(ui, t("NODES")).style(StylePatch::new().foreground(YELLOW).text_size(28.0).weight(800.0).mono(true));
    ui.el("arcade_menu")
        .column()
        .gap(unit * 2.0)
        .padding(Insets::all(unit * 4.0))
        .layout(|l| l.min_height = Length::Px(0.0))
        .style(StylePatch::new().background(PANEL).radius(8.0))
        .paint(|cx| {
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            if !kit::nine(cx, ID, "menu_frame", 16, 14.0, r) {
                bezel(cx, r, NEON, 11);
            }
        })
        .semantics(Semantics::new(Role::Group).label(t("Nodes").to_owned()))
        .child(heading)
        .child(ui.el("arcade_rule").fill_width().height(2.0).style(StylePatch::new().background(LINE)))
        .child(w::scroll(ui).fill_width().child(list))
}

fn menu_item(ui: &Ui, fs: &Fs, rooms: Memo<Vec<Room>>, id: u32) -> El {
    use palette::*;
    let unit = ui.theme().spacing.unit;
    let room = Memo::new(move || rooms.with(|v| v.iter().find(|r| r.id == id).cloned()));
    let Some(first) = room.get_untracked().ok().flatten() else { return w::spacer(ui) };
    let voice = first.voice;
    let count = w::text(ui, move || {
        room.with(|r| match r {
            Some(r) if r.voice && !r.people.is_empty() => r.people.len().to_string(),
            Some(r) if !r.voice && r.unread > 0 => tf!("{} new", r.unread),
            _ => String::new(),
        })
    })
    .style(StylePatch::new().weight(700.0).mono(true));
    let name = w::text(ui, first.name.clone()).truncate().grow(1.0).style(StylePatch::new().text_size(ui.theme().type_scale.body + 2.0));
    let el = ui
        .el("arcade_menu_item")
        .row()
        .fill_width()
        .height(40.0)
        .gap(unit * 2.0)
        .align(Align::Center)
        .padding(Insets { top: 0.0, bottom: 0.0, start: unit * 6.0, end: unit * 2.0 })
        .paint(move |cx| {
            let Some(r) = room.get() else { return };
            let focus = cx.states.contains(remedy_ui::style::States::FOCUS) || cx.states.contains(remedy_ui::style::States::HOVER);
            let rect = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            if r.here {
                cx.list.fill_rounded(rect, CornerRadii::all(3.0), Brush::Solid(CARD));
                cx.list.border(rect, CornerRadii::all(3.0), 1.0, NEON.with_alpha(0.7));
            }
            // The cursor: a pixel arrow, on the item the keyboard or pointer is on, and on
            // the room you are in.
            if focus || r.here {
                let c = if focus { YELLOW } else { NEON };
                let y = cx.size.height / 2.0;
                for (i, wdt) in [(0, 2.0), (1, 4.0), (2, 6.0), (3, 4.0), (4, 2.0)] {
                    let yy = y - 5.0 + i as f32 * 2.0;
                    cx.list.fill_rect(Rect::new(8.0, yy, 8.0 + wdt, yy + 2.0), Brush::Solid(c));
                }
            }
            // The kind: a little speaker for voice, a speech balloon for text.
            let x = cx.size.width - 16.0;
            let y = 8.0;
            let ic = if r.voice { GREEN } else { MUTED };
            if r.voice {
                cx.list.fill_rect(Rect::new(x, y + 2.0, x + 3.0, y + 6.0), Brush::Solid(ic.with_alpha(0.7)));
                let mut p = Path::new();
                p.move_to(Point::new(x + 3.0, y + 2.0));
                p.line_to(Point::new(x + 7.0, y - 1.0));
                p.line_to(Point::new(x + 7.0, y + 9.0));
                p.line_to(Point::new(x + 3.0, y + 6.0));
                p.close();
                cx.list.push(Item::FillPath { path: p, brush: Brush::Solid(ic.with_alpha(0.7)), even_odd: false });
            } else {
                cx.list.fill_rect(Rect::new(x - 1.0, y - 1.0, x + 9.0, y + 6.0), Brush::Solid(ic.with_alpha(0.6)));
                cx.list.fill_rect(Rect::new(x + 1.0, y + 6.0, x + 3.0, y + 8.0), Brush::Solid(ic.with_alpha(0.6)));
            }
        })
        .child(name)
        .child(count);
    let f = fs.clone();
    let el = kit::press(
        el,
        move || {
            room.with(|r| match r {
                Some(r) if r.voice => {
                    let s = tf!("{}, voice, {} players", r.name, r.people.len());
                    if r.here { tf!("{}, you are here", s) } else { s }
                }
                Some(r) if r.unread > 0 => tf!("{}, text, {} new", r.name, r.unread),
                Some(r) => tf!("{}, text", r.name),
                None => String::new(),
            })
        },
        || None,
        move || {
            if let Some(r) = room.get_untracked().ok().flatten() {
                stage::enter(&f, &r);
            }
        },
    );
    w::tooltip(&el, if voice { t("Press Enter to join this node") } else { t("Press Enter to read this node") });
    el
}

// ----- The stage: players -----

fn players(ui: &Ui, fs: &Fs, people: Memo<Vec<Person>>, leaves: Memo<Vec<u32>>, selected: Signal<Option<u32>>, wide: bool) -> El {
    use palette::*;
    let unit = ui.theme().spacing.unit;
    let row = w::wrap(ui).fill_width().gap(unit * 6.0).justify(Justify::Center).align(Align::End).padding(Insets { top: unit * 10.0, bottom: unit * 6.0, start: unit * 4.0, end: unit * 4.0 });
    let (u, f) = (ui.clone(), fs.clone());
    // The players grow as big as the stage lets them all stand in view at once.
    let room: Signal<remedy_ui::core::Size> = Signal::new(remedy_ui::core::Size::new(0.0, 0.0));
    let cast = Memo::new(move || {
        let l = leaves.get();
        let k = fit_players(l.len(), room.get(), wide, unit);
        (l, (k * 100.0).round() as u32)
    });
    let row = kit::rebuild(row, cast, move |h, (leaves, k)| {
        if leaves.is_empty() {
            let _ = h.clone().child(
                w::column(&u)
                    .gap(unit * 2.0)
                    .align(Align::Center)
                    .padding(Insets::all(unit * 6.0))
                    .child(w::text(&u, t("INSERT COIN")).style(StylePatch::new().foreground(YELLOW).text_size(28.0).weight(800.0).mono(true)))
                    .child(w::text(&u, t("Pick a voice node from the NODES menu to join the game.")).style(StylePatch::new().foreground(TEXT))),
            );
            return;
        }
        let k = *k as f32 / 100.0;
        for leaf in leaves {
            let _ = h.clone().child(player(&u, &f, people, *leaf, selected, k));
        }
    });
    ui.el("arcade_stage")
        .column()
        .fill_width()
        .layout(|l| l.min_height = Length::Px(200.0))
        .style(StylePatch::new().background(BG).radius(8.0))
        .paint(|cx| {
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            if !kit::slot(cx, ID, "stage", r) {
                kit::once(cx, "arcade-stage", 0, |cx| stage_art(cx, r));
            }
        })
        .semantics(Semantics::new(Role::Group).label(t("Players").to_owned()))
        .on_resize(move |z| room.set_if_changed(z))
        .child(w::scroll(ui).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0)).child(row))
}

/// How big `n` players stand on a stage of `room`: a few stand big, as in the picture, a
/// crowd smaller, and never so big that a row falls below the stage's edge (then the stage
/// scrolls, at the smallest size).
fn fit_players(n: usize, room: remedy_ui::core::Size, wide: bool, unit: f32) -> f32 {
    let most = if !wide { 1.0 } else if n <= 4 { 1.5 } else if n <= 8 { 1.2 } else { 1.0 };
    // A narrow window's stage is as tall as its players (the page scrolls), so it has no
    // edge to fit inside.
    if !wide || n == 0 || room.width <= 0.0 || room.height <= 0.0 {
        return most;
    }
    let (gap, pad_x, pad_y) = (unit * 6.0, unit * 8.0, unit * 16.0);
    let fits = |k: f32| {
        // A player: the level bar, the figure and two lines of name, with their gaps.
        let pw = (96.0 * k).max(120.0 * k.min(1.2)) + unit * 2.0;
        let ph = 16.0 * k.sqrt() + 96.0 * k + 48.0 + unit * 6.0;
        let cols = (((room.width - pad_x + gap) / (pw + gap)).floor() as usize).max(1);
        let rows = n.div_ceil(cols);
        pad_y + rows as f32 * ph + (rows - 1) as f32 * gap <= room.height
    };
    let mut k = most;
    while k > 0.6 && !fits(k) {
        k -= 0.05;
    }
    k.max(0.6)
}

/// The stage's backdrop: a night sky of stars over a city's edge, and a checkered floor in
/// perspective, framed.
fn stage_art(cx: &mut PaintCx<'_>, r: Rect) {
    use palette::*;
    let rad = CornerRadii::all(8.0);
    cx.list.push_clip(r, rad);
    let horizon = r.height() * 0.58;
    let sky = Rect::new(0.0, 0.0, r.width(), horizon);
    cx.list.fill_rect(sky, kit::vgrad(sky, Color::rgb8(8, 6, 26), Color::rgb8(38, 22, 82)));
    // Stars: seeded, a few large with a cross glint.
    for i in 0..((r.width() * horizon / 900.0) as u32).min(900) {
        let x = kit::noise(i * 7 + 1) * r.width();
        let y = kit::noise(i * 7 + 2) * horizon * 0.9;
        let b = kit::noise(i * 7 + 3);
        let s = if b > 0.96 { 2.0 } else { 1.0 };
        cx.list.fill_rect(Rect::new(x.floor(), y.floor(), x.floor() + s, y.floor() + s), Brush::Solid(Color::WHITE.with_alpha(0.35 + b * 0.6)));
        if b > 0.985 {
            cx.list.fill_rect(Rect::new(x - 3.0, y + 0.5, x + 5.0, y + 1.5), Brush::Solid(Color::WHITE.with_alpha(0.5)));
            cx.list.fill_rect(Rect::new(x + 0.5, y - 3.0, x + 1.5, y + 5.0), Brush::Solid(Color::WHITE.with_alpha(0.5)));
        }
    }
    // The city's edge: blocky towers in silhouette with a few lit windows.
    let mut x = 0.0;
    let mut i = 0u32;
    while x < r.width() {
        let wdt = 24.0 + kit::noise(i * 13 + 5) * 46.0;
        let h = 18.0 + kit::noise(i * 13 + 6) * horizon * 0.35;
        let b = Rect::new(x, horizon - h, x + wdt, horizon);
        cx.list.fill_rect(b, Brush::Solid(Color::rgb8(24, 14, 58)));
        let mut wy = b.min.y + 6.0;
        while wy < horizon - 6.0 {
            let mut wx = b.min.x + 5.0;
            while wx < b.max.x - 5.0 {
                if kit::noise((wx as u32) * 31 + (wy as u32) * 17 + i) > 0.86 {
                    cx.list.fill_rect(Rect::new(wx, wy, wx + 3.0, wy + 3.0), Brush::Solid(YELLOW.with_alpha(0.45)));
                }
                wx += 7.0;
            }
            wy += 8.0;
        }
        x += wdt + 2.0;
        i += 1;
    }
    // The horizon's glow.
    let band = Rect::new(0.0, horizon - 24.0, r.width(), horizon + 6.0);
    cx.list.fill_rect(band, kit::vgrad(band, NEON.with_alpha(0.0), NEON.with_alpha(0.35)));
    // The floor: checkers in perspective toward a vanishing point above the stage.
    let floor = Rect::new(0.0, horizon, r.width(), r.height());
    cx.list.fill_rect(floor, kit::vgrad(floor, Color::rgb8(44, 26, 96), Color::rgb8(70, 40, 140)));
    let vp = Point::new(r.width() / 2.0, horizon - r.height() * 0.6);
    let rows: i32 = 9;
    let cols: i32 = 16;
    let depth = |k: f32| horizon + (r.height() - horizon) * k * k;
    for row in 0..rows {
        let y0 = depth(row as f32 / rows as f32);
        let y1 = depth((row + 1) as f32 / rows as f32);
        for col in -cols..cols {
            if (row + col).rem_euclid(2) == 0 {
                continue;
            }
            let at = |y: f32, c: f32| {
                let base = r.width() / 2.0 + c * (r.width() / 10.0);
                let k = (y - vp.y) / (r.height() - vp.y);
                vp.x + (base - vp.x) * k
            };
            let mut p = Path::new();
            p.move_to(Point::new(at(y0, col as f32), y0));
            p.line_to(Point::new(at(y0, col as f32 + 1.0), y0));
            p.line_to(Point::new(at(y1, col as f32 + 1.0), y1));
            p.line_to(Point::new(at(y1, col as f32), y1));
            p.close();
            cx.list.push(Item::FillPath { path: p, brush: Brush::Solid(Color::rgb8(98, 62, 186).with_alpha(0.55)), even_odd: false });
        }
    }
    cx.list.pop_clip();
    cx.list.border(r, rad, 2.0, NEON.with_alpha(0.8));
}

fn player(ui: &Ui, fs: &Fs, people: Memo<Vec<Person>>, leaf: u32, selected: Signal<Option<u32>>, k: f32) -> El {
    use palette::*;
    let unit = ui.theme().spacing.unit;
    let one = kit::one(people, leaf);
    let Some(first) = one.get_untracked().ok().flatten() else { return w::spacer(ui) };
    let name = kit::who(&first);
    // The level bar: a health bar of their live voice.
    let bar_name = tf!("{} level", name);
    let bar = ui
        .el("arcade_level_bar")
        .width(96.0 * k)
        .height(16.0 * k.sqrt())
        .layout(|l| l.shrink = 0.0)
        .paint(move |cx| {
            let Some(p) = one.get() else { return };
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            cx.list.fill_rect(r, Brush::Solid(Color::WHITE.with_alpha(0.9)));
            let inner = r.deflate(Insets::all(2.0));
            cx.list.fill_rect(inner, Brush::Solid(BG));
            let inner = inner.deflate(Insets::all(1.0));
            let lit = if p.muted_for_me || p.muted { [LINE, LINE, LINE] } else { [RED, YELLOW, GREEN] };
            // Pixel segments filling from the left: red, then yellow, then green.
            let n = 12;
            let seg = inner.width() / n as f32;
            let on = (p.level.clamp(0.0, 1.0) * n as f32).round() as usize;
            for i in 0..n {
                let c = if i < 3 { lit[0] } else if i < 6 { lit[1] } else { lit[2] };
                let cell = Rect::new(inner.min.x + i as f32 * seg + 0.5, inner.min.y, inner.min.x + (i + 1) as f32 * seg - 0.5, inner.max.y);
                cx.list.fill_rect(cell, Brush::Solid(if i < on { c } else { c.with_alpha(0.16) }));
                if i < on {
                    cx.list.fill_rect(Rect::new(cell.min.x, cell.min.y, cell.max.x, cell.min.y + 2.0), Brush::Solid(Color::WHITE.with_alpha(0.35)));
                }
            }
        })
        .semantics(move || Semantics::new(Role::Progress).label(bar_name.clone()).numeric(f64::from(one.with(|p| p.as_ref().map_or(0.0, |p| p.level))), 0.0, 1.0));
    let pic = stage::avatar(ui, fs, &first.fp, &name, (72.0 * k).round());
    let figure = ui
        .el("arcade_figure")
        .row()
        .width(96.0 * k)
        .height(96.0 * k)
        .justify(Justify::Center)
        .align(Align::Center)
        .paint(move |cx| {
            let Some(p) = one.get() else { return };
            let sel = selected.get() == Some(leaf);
            let w = cx.size.width;
            let h = cx.size.height;
            // Shadow on the floor.
            cx.list.push(Item::FillPath { path: ellipse(Point::new(w / 2.0, h - 4.0), w * 0.36, 6.0), brush: Brush::Solid(Color::BLACK.with_alpha(0.45)), even_odd: false });
            if p.speaking {
                kit::glow(cx, Rect::new(12.0, 12.0, w - 12.0, h - 12.0), 6.0, GREEN.with_alpha(0.55), 18.0);
            }
            // A pixel frame round the portrait.
            let f = Rect::new(10.0, 10.0, w - 10.0, h - 10.0);
            cx.list.fill_rect(f, Brush::Solid(if p.speaking { GREEN } else { LINE }));
            cx.list.fill_rect(f.deflate(Insets::all(3.0)), Brush::Solid(BG));
            // The cursor: corner brackets round the selected player.
            if sel {
                let c = YELLOW;
                let l = 14.0;
                let t = 3.0;
                for (x, y, dx, dy) in [(0.0, 0.0, 1.0, 1.0), (w, 0.0, -1.0, 1.0), (0.0, h, 1.0, -1.0), (w, h, -1.0, -1.0)] {
                    let x0 = if dx > 0.0 { x } else { x - l };
                    let y0 = if dy > 0.0 { y } else { y - t };
                    cx.list.fill_rect(Rect::new(x0, y0, x0 + l, y0 + t), Brush::Solid(c));
                    let x1 = if dx > 0.0 { x } else { x - t };
                    let y1 = if dy > 0.0 { y } else { y - l };
                    cx.list.fill_rect(Rect::new(x1, y1, x1 + t, y1 + l), Brush::Solid(c));
                }
            }
            if p.muted_for_me || p.muted {
                // A crossed-out speaker badge: silenced.
                let b = Rect::new(w - 26.0, 4.0, w - 4.0, 26.0);
                cx.list.fill_rect(b, Brush::Solid(RED));
                let mut x = Path::new();
                x.move_to(Point::new(b.min.x + 6.0, b.min.y + 6.0));
                x.line_to(Point::new(b.max.x - 6.0, b.max.y - 6.0));
                x.move_to(Point::new(b.max.x - 6.0, b.min.y + 6.0));
                x.line_to(Point::new(b.min.x + 6.0, b.max.y - 6.0));
                let mut s = Stroke::new(2.5);
                s.cap = StrokeCap::Square;
                cx.list.push(Item::StrokePath { path: x, stroke: s, brush: Brush::Solid(TEXT) });
            }
        })
        .child(pic);
    let label = w::text(ui, name.clone())
        .width(120.0 * k.min(1.2))
        .style(StylePatch::new().foreground(TEXT).weight(700.0).text_size(ui.theme().type_scale.body + 1.0))
        .layout(|l| l.max_height = Length::Px(48.0))
        .clip();
    let col = ui.el("arcade_player").column().gap(unit * 2.0).align(Align::Center).layout(|l| l.shrink = 0.0).padding(Insets::all(unit)).child(bar).child(figure).child(label);
    if first.you {
        return col.semantics(Semantics::new(Role::Group).label(name));
    }
    let col = kit::volume(col, fs, leaf, tf!("Volume for {}", name), one).on_focus_change(move |on| {
        if on {
            selected.set_if_changed(Some(leaf));
        }
    });
    w::tooltip(&col, move || one.with(|p| p.as_ref().map(|p| {
        let s = kit::state_words(p);
        let v = tf!("volume {}%", (p.volume * 100.0).round() as u32);
        if s.is_empty() { v } else { format!("{s}, {v}") }
    }).unwrap_or_default()));
    col
}

fn ellipse(c: Point, rx: f32, ry: f32) -> Path {
    const K: f32 = 0.552_284_8;
    let (kx, ky) = (rx * K, ry * K);
    let mut p = Path::new();
    p.move_to(Point::new(c.x + rx, c.y));
    p.cubic_to(Point::new(c.x + rx, c.y + ky), Point::new(c.x + kx, c.y + ry), Point::new(c.x, c.y + ry));
    p.cubic_to(Point::new(c.x - kx, c.y + ry), Point::new(c.x - rx, c.y + ky), Point::new(c.x - rx, c.y));
    p.cubic_to(Point::new(c.x - rx, c.y - ky), Point::new(c.x - kx, c.y - ry), Point::new(c.x, c.y - ry));
    p.cubic_to(Point::new(c.x + kx, c.y - ry), Point::new(c.x + rx, c.y - ky), Point::new(c.x + rx, c.y));
    p.close();
    p
}

// ----- The side screen -----

fn screen(ui: &Ui, fs: &Fs) -> El {
    use palette::*;
    let unit = ui.theme().spacing.unit;
    let lines = stage::lines(fs);
    let msgs = Memo::new(move || lines.with(|l| kit::msgs(l)));
    let list = ui.el("arcade_talk").column().fill_width().gap(unit * 3.0).padding(Insets::all(unit * 2.0));
    // The screen's own scroller, kept at the newest line. (Scrolling the newest line into
    // view would also move the phone's whole cabinet down to it.)
    let scroller: Rc<RefCell<Option<El>>> = Rc::default();
    let (u, f, sc) = (ui.clone(), fs.clone(), scroller.clone());
    let list = kit::rebuild(list, msgs, move |h, msgs: &Vec<kit::Msg>| {
        let more = stage::history_more(&f);
        let f2 = f.clone();
        let u2 = u.clone();
        let _ = h.clone().child(show(&u, move || more.get(), move || {
            let f3 = f2.clone();
            w::button(&u2, t("Older messages"), move || stage::older(&f3)).variant("quiet")
        }).el());
        let start = msgs.len().saturating_sub(120);
        for m in &msgs[start..] {
            let _ = h.clone().child(talk_line(&u, &f, m));
        }
        if let Some(sc) = sc.borrow().clone() {
            let _ = u.after(Duration::from_millis(30), move || sc.scroll_to_exact(Vec2::new(0.0, 1.0e7)));
        }
    });
    let talk = w::scroll(ui).fill_width().child(list);
    *scroller.borrow_mut() = Some(talk.clone());
    let first = talk.clone();
    let _ = ui.after(Duration::from_millis(30), move || first.scroll_to_exact(Vec2::new(0.0, 1.0e7)));
    ui.el("arcade_screen")
        .column()
        .gap(unit * 2.0)
        .padding(Insets::all(unit * 3.0))
        .layout(|l| l.min_height = Length::Px(0.0))
        .style(StylePatch::new().background(Color::rgb8(10, 9, 30)).radius(8.0))
        .paint(|cx| {
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            if kit::nine(cx, ID, "screen_frame", 16, 14.0, r) {
                return;
            }
            kit::once(cx, "arcade-screen", 0, |cx| {
                let rad = CornerRadii::all(8.0);
                cx.list.fill_rounded(r, rad, kit::radial(Point::new(r.width() / 2.0, r.height() * 0.4), r.height(), Color::rgb8(22, 18, 56), Color::rgb8(8, 7, 24)));
                // Scanlines.
                let mut y = 0.0;
                while y < r.height() {
                    cx.list.fill_rect(Rect::new(0.0, y, r.width(), y + 1.0), Brush::Solid(Color::BLACK.with_alpha(0.18)));
                    y += 3.0;
                }
                cx.list.border(r, rad, 2.0, NEON.with_alpha(0.8));
                cx.list.border(r.deflate(Insets::all(4.0)), CornerRadii::all(6.0), 1.0, Color::BLACK.with_alpha(0.6));
            });
        })
        .semantics(Semantics::new(Role::Group).label(t("Side screen").to_owned()))
        .child(talk)
        .child(stage::composer(ui, fs))
}

fn talk_line(ui: &Ui, fs: &Fs, m: &kit::Msg) -> El {
    use palette::*;
    let unit = ui.theme().spacing.unit;
    let body = match &m.line {
        Line::Text(l) => stage::message(ui, fs, l),
        other => w::text(ui, kit::plain(other)).style(StylePatch::new().foreground(MUTED)),
    };
    if m.name.is_empty() {
        return body;
    }
    let hue = kit::hue_of(&m.fp, 0.85, 0.72);
    let who = w::row(ui)
        .gap(unit * 2.0)
        .align(Align::Center)
        .child(w::text(ui, m.name.clone()).style(StylePatch::new().foreground(ensure_contrast(hue, Color::rgb8(10, 9, 30), 4.5)).weight(700.0).mono(true)))
        .child(w::text(ui, crate::model::format_clock(m.at)).style(StylePatch::new().foreground(MUTED).text_size(ui.theme().type_scale.small)));
    w::column(ui).fill_width().gap(unit).child(who).child(body)
}

// ----- The control deck: big buttons and the joystick -----

fn deck(ui: &Ui, fs: &Fs, people: Memo<Vec<Person>>, now: Memo<Option<Now>>, selected: Signal<Option<u32>>, wide: bool) -> El {
    use palette::*;
    let unit = ui.theme().spacing.unit;
    let size = if wide { 72.0 } else { 60.0 };
    let caption = |text: String| w::text(ui, text).style(StylePatch::new().foreground(TEXT).weight(700.0));
    let f1 = fs.clone();
    let mic = big_button(
        ui,
        move || kit::mic_name(&now.get()),
        move || stage::toggle_mic(&f1),
        BigButtonOptions::default().look(ButtonLook::Round).size(size).variant("danger").hide_label(true).lit(move || now.with(|n| n.as_ref().is_some_and(|n| !n.muted))),
    );
    w::tooltip(&mic, crate::stage::mic_tip(fs));
    let f2 = fs.clone();
    let deafen = big_button(
        ui,
        t("Deafen"),
        move || stage::toggle_deafen(&f2),
        BigButtonOptions::default().look(ButtonLook::Round).size(size).variant("accent").hide_label(true).lit(move || now.with(|n| n.as_ref().is_some_and(|n| n.deafened))),
    );
    w::tooltip(&deafen, t("Stop hearing everyone. Your microphone is not changed."));
    let held = Signal::new(false);
    let f3 = fs.clone();
    let _ = Effect::new(move || {
        let down = held.get();
        untrack(|| stage::ptt(&f3, down));
    });
    let u = ui.clone();
    let ptt_slot = show(ui, move || now.with(|n| n.as_ref().is_some_and(|n| n.mode == VoiceMode::Ptt)), move || {
        let ptt = big_button(&u, t("Hold to talk"), || {}, BigButtonOptions::default().look(ButtonLook::Round).size(size).variant("danger").hide_label(true).held(held));
        w::column(&u).gap(unit).align(Align::Center).child(ptt).child(w::text(&u, "PTT").style(StylePatch::new().foreground(TEXT).weight(700.0)))
    })
    .el();
    let labelled = |b: El, text: El| w::column(ui).gap(unit).align(Align::Center).child(b).child(text);
    let mic_caption = w::text(ui, move || kit::mic_name(&now.get())).style(StylePatch::new().foreground(TEXT).weight(700.0));
    // The talk mode: three coin-slot keys.
    let mut modes = w::column(ui).gap(unit).semantics(Semantics::new(Role::Group).label(t("Talk by").to_owned()));
    for m in kit::MODES {
        let key = ui.el("arcade_mode").row().height(28.0).width(96.0).justify(Justify::Center).align(Align::Center).child(w::text(ui, kit::mode_short(m)).style(StylePatch::new().weight(700.0).mono(true)));
        let me = key.clone();
        let key = key.bind(move || {
            let on = now.with(|n| n.as_ref().is_some_and(|n| n.mode == m));
            let bg = if on { YELLOW } else { CARD };
            let _ = me.clone().style(StylePatch::new().background(bg).foreground(if on { BG } else { TEXT }).radius(3.0).border(if on { YELLOW } else { LINE }).border_width(1.0));
        });
        let f = fs.clone();
        let key = kit::press(key, move || kit::mode_name(m), move || Some(now.with(|n| n.as_ref().is_some_and(|n| n.mode == m))), move || stage::set_mode(&f, m));
        modes = modes.child(key);
    }
    let buttons = w::wrap(ui)
        .gap(unit * if wide { 8.0 } else { 4.0 })
        .align(Align::Center)
        .justify(Justify::Center)
        .grow(1.0)
        .child(labelled(mic, mic_caption))
        .child(labelled(deafen, caption(t("Deafen").to_owned())))
        .child(ptt_slot)
        .child(modes)
        .child(stage::share_controls(ui, fs));
    // The theme switch is in the marquee's strip; only settings and leaving are here.
    let tools = w::wrap(ui).gap(unit).child(common::settings_button(ui, fs)).child(common::leave_button(ui, fs));
    let left = panel_box(ui, "arcade-deck", NEON)
        .column()
        .gap(unit * 2.0)
        .grow(1.0)
        .layout(|l| {
            // Beside the joystick's panel: what the row leaves, not the whole row.
            l.width = Length::Auto;
            l.min_width = Length::Px(0.0);
        })
        .child(buttons)
        .child(tools);
    let stick = panel_box(ui, "arcade-stick", NEON).column().align(Align::Center).gap(unit).width(if wide { 220.0 } else { 180.0 }).child(joystick(ui, fs, people, selected));
    w::row(ui).fill_width().gap(unit * 3.0).align(Align::Stretch).layout(|l| l.shrink = 0.0).child(left).child(stick)
}

/// Which way the stick is pushed (x right, y down), -1 to 1.
struct Stick {
    tilt: Cell<Vec2>,
    held: Cell<bool>,
    /// A sideways push already picked a player; the stick must come back first.
    picked: Cell<bool>,
}

/// The players the joystick moves between, in stage order (you are left out).
fn others(people: Memo<Vec<Person>>) -> Vec<u32> {
    untrack(|| {
        people.with(|v| {
            let Some(room) = v.iter().find(|p| p.you).and_then(|p| p.room) else { return Vec::new() };
            v.iter().filter(|p| p.room == Some(room) && !p.you).map(|p| p.leaf).collect()
        })
    })
}

/// The next player after `cur` going `dir` (+1 right, -1 left), wrapping round.
pub fn step_player(list: &[u32], cur: Option<u32>, dir: i32) -> Option<u32> {
    if list.is_empty() {
        return None;
    }
    let n = list.len() as i32;
    let at = cur.and_then(|c| list.iter().position(|l| *l == c)).map_or(if dir > 0 { -1 } else { 0 }, |i| i as i32);
    Some(list[(at + dir).rem_euclid(n) as usize])
}

fn joystick(ui: &Ui, fs: &Fs, people: Memo<Vec<Person>>, selected: Signal<Option<u32>>) -> El {
    use palette::*;
    let unit = ui.theme().spacing.unit;
    let stick = Rc::new(Stick { tilt: Cell::new(Vec2::ZERO), held: Cell::new(false), picked: Cell::new(false) });
    let target = Memo::new(move || {
        let sel = selected.get();
        people.with(|v| sel.and_then(|l| v.iter().find(|p| p.leaf == l).cloned()))
    });
    let set_vol = {
        let f = fs.clone();
        Rc::new(move |delta: f32| {
            if let Some(p) = untrack(|| target.get()) {
                stage::set_volume(&f, p.leaf, (p.volume + delta).clamp(0.0, MAX_VOLUME));
            }
        })
    };
    let pick = Rc::new(move |dir: i32| {
        let list = others(people);
        selected.set_if_changed(step_player(&list, untrack(|| selected.get()), dir));
    });
    let size = 140.0;
    let el = ui.el("arcade_joystick").width(size).height(size).focusable(true);
    let st = stick.clone();
    let el = el.paint(move |cx| paint_stick(cx, st.tilt.get()));
    // While held up or down, the volume keeps moving with the push.
    let (st, sv) = (stick.clone(), set_vol.clone());
    let ticker = Ticker::new(&el, Clock::system(), move |dt| {
        if !st.held.get() {
            return Moved::default();
        }
        let dy = st.tilt.get().y;
        if dy.abs() > 0.3 {
            sv(-dy * 0.8 * dt.as_secs_f32());
        }
        Moved { changed: false, pending: true }
    });
    let (st, me, pk, tk) = (stick.clone(), el.clone(), pick.clone(), ticker);
    let el = el.on_pointer(move |e| {
        let Some(b) = me.bounds() else { return false };
        let c = b.center();
        let tilt = |p: Point| Vec2::new(((p.x - c.x) / 40.0).clamp(-1.0, 1.0), ((p.y - c.y) / 40.0).clamp(-1.0, 1.0));
        match e.phase {
            PointerPhase::Down => {
                me.focus();
                st.held.set(true);
                st.picked.set(false);
                st.tilt.set(tilt(e.position));
                me.repaint();
                tk.kick();
                true
            }
            PointerPhase::Move if st.held.get() => {
                let v = tilt(e.position);
                st.tilt.set(v);
                if v.x.abs() > 0.6 && !st.picked.get() && v.x.abs() > v.y.abs() {
                    st.picked.set(true);
                    pk(if v.x > 0.0 { 1 } else { -1 });
                } else if v.x.abs() < 0.3 {
                    st.picked.set(false);
                }
                me.repaint();
                true
            }
            PointerPhase::Up | PointerPhase::Cancel if st.held.replace(false) => {
                st.tilt.set(Vec2::ZERO);
                me.repaint();
                true
            }
            _ => false,
        }
    });
    // Keys: a short push of the stick each press.
    let (st, me, pk, sv) = (stick.clone(), el.clone(), pick.clone(), set_vol.clone());
    let nudge = Rc::new(move |v: Vec2| {
        st.tilt.set(v);
        me.repaint();
        let (st2, me2) = (st.clone(), me.clone());
        let _ = me.ui().after(Duration::from_millis(140), move || {
            if !st2.held.get() {
                st2.tilt.set(Vec2::ZERO);
                me2.repaint();
            }
        });
    });
    let n2 = nudge.clone();
    let el = el.on_key(move |e| {
        if !e.pressed {
            return false;
        }
        match e.key {
            Key::ArrowLeft => {
                pk(-1);
                n2(Vec2::new(-1.0, 0.0));
            }
            Key::ArrowRight => {
                pk(1);
                n2(Vec2::new(1.0, 0.0));
            }
            Key::ArrowUp => {
                sv(0.05);
                n2(Vec2::new(0.0, -1.0));
            }
            Key::ArrowDown => {
                sv(-0.05);
                n2(Vec2::new(0.0, 1.0));
            }
            _ => return false,
        }
        true
    });
    let (sv1, sv2) = (set_vol.clone(), set_vol);
    let el = el
        .on_accessibility_action(move |a| match a {
            Action::Increment => {
                sv1(0.05);
                true
            }
            Action::Decrement => {
                sv2(-0.05);
                true
            }
            _ => false,
        })
        .semantics(move || {
            let p = target.get();
            let (who, v) = p.as_ref().map_or((t("nobody").to_owned(), 0.0), |p| (p.name.clone(), p.volume));
            Semantics::new(Role::Slider)
                .label(tf!("Joystick: volume for {}", who))
                .description(t("Left and right pick a player; up and down set their volume for you.").to_owned())
                .numeric(f64::from(v), 0.0, f64::from(MAX_VOLUME))
                .value(format!("{}%", (v * 100.0).round() as u32))
                .action(Action::Increment)
                .action(Action::Decrement)
        });
    w::tooltip(&el, t("Left and right pick a player; up and down set their volume for you."));
    // A Memo: the target changes with every voice level, the words far less often.
    let readout = Memo::new(move || {
        target.with(|p| match p {
            Some(p) => tf!("{} {}%", p.name, (p.volume * 100.0).round() as u32),
            None => t("No player").to_owned(),
        })
    });
    let readout = w::text(ui, move || readout.get())
    .truncate()
    .style(StylePatch::new().foreground(YELLOW).weight(700.0).mono(true));
    w::column(ui)
        .gap(unit)
        .align(Align::Center)
        .fill_width()
        .child(el)
        .child(w::text(ui, t("Volume")).style(StylePatch::new().foreground(TEXT).weight(700.0)))
        .child(readout)
}

fn paint_stick(cx: &mut PaintCx<'_>, tilt: Vec2) {
    use palette::*;
    let w = cx.size.width;
    let h = cx.size.height;
    let base = Point::new(w / 2.0, h * 0.68);
    // The base: a neon ring on the panel, then a dark dome.
    kit::once(cx, "arcade-stick-base", 0, |cx| {
        let ring = ellipse(base, w * 0.42, h * 0.16);
        cx.list.push(Item::StrokePath { path: ring.clone(), stroke: Stroke::new(8.0), brush: Brush::Solid(NEON.with_alpha(0.25)) });
        cx.list.push(Item::StrokePath { path: ring, stroke: Stroke::new(3.0), brush: Brush::Solid(NEON) });
        cx.list.push(Item::FillPath { path: ellipse(base, w * 0.32, h * 0.11), brush: kit::radial(Point::new(base.x - 8.0, base.y - 6.0), w * 0.35, Color::rgb8(60, 52, 90), Color::rgb8(14, 12, 28)), even_odd: false });
    });
    // The shaft and the ball, leaning with the push.
    let top = Point::new(base.x + tilt.x * 22.0, h * 0.26 + tilt.y * 12.0);
    let mut shaft = Path::new();
    shaft.move_to(base);
    shaft.line_to(top);
    let mut s = Stroke::new(9.0);
    s.cap = StrokeCap::Round;
    cx.list.push(Item::StrokePath { path: shaft.clone(), stroke: s, brush: Brush::Solid(Color::rgb8(30, 28, 44)) });
    let mut s2 = Stroke::new(3.0);
    s2.cap = StrokeCap::Round;
    cx.list.push(Item::StrokePath { path: shaft, stroke: s2, brush: Brush::Solid(Color::rgb8(90, 86, 120)) });
    let r = w * 0.17;
    cx.list.push(Item::FillPath { path: ellipse(Point::new(top.x + 4.0, top.y + r * 0.9), r * 0.9, r * 0.3), brush: Brush::Solid(Color::BLACK.with_alpha(0.35)), even_odd: false });
    kit::circle(cx, top, r, kit::radial(Point::new(top.x - r * 0.35, top.y - r * 0.4), r * 1.5, RED.mix_oklab(Color::WHITE, 0.45), RED.mix_oklab(Color::BLACK, 0.45)));
    kit::circle(cx, Point::new(top.x - r * 0.35, top.y - r * 0.4), r * 0.28, Brush::Solid(Color::WHITE.with_alpha(0.75)));
    if cx.states.contains(remedy_ui::style::States::FOCUS) {
        kit::glow(cx, Rect::new(top.x - r, top.y - r, top.x + r, top.y + r), r, YELLOW.with_alpha(0.35), 14.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_joystick_walks_round_the_players() {
        let l = [3, 5, 9];
        assert_eq!(step_player(&l, None, 1), Some(3));
        assert_eq!(step_player(&l, Some(3), 1), Some(5));
        assert_eq!(step_player(&l, Some(9), 1), Some(3), "wraps right");
        assert_eq!(step_player(&l, Some(3), -1), Some(9), "wraps left");
        assert_eq!(step_player(&[], Some(3), 1), None);
    }
}
