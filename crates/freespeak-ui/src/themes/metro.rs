//! The Metro theme (docs/design/themes.md, docs/design/themes/metro.jpg): rooms are
//! stations on coloured lines.
//!
//! - Four lines by kind: voice (green), text (teal), the people not in voice (purple), and
//!   "add a room" (orange, only for people who may create rooms) whose stations make one.
//! - Stations show their counts (people in a voice room, unread in a text room) and a sound
//!   mark while someone in that room talks; pressing a station goes there.
//! - A departures board on the right: the open room in split-flap letters and its latest
//!   messages, newest first, with their times; "All messages" swaps the map for the full chat.
//! - "Now boarding": who is in your voice room, each a row whose volume for you is set by
//!   dragging it sideways, the arrow keys or a screen reader's slider actions.
//! - The ticket-machine bar: Mic, Deafen, Talk by, hold to talk, Share and the message box.
//!
//! Narrow windows get Metro's own phone layout: the board, the boarding list and the lines
//! stacked in one scroll, the bar below. It takes the person's skin; the line colours are
//! the map's own and are held readable against the skin.

pub mod kit;

use std::cell::Cell;
use std::rc::Rc;

use remedy_ui::a11y::{Action, Role, Semantics};
use remedy_ui::core::{Color, CornerRadii, Point, Rect, Size, Vec2};
use remedy_ui::input::PointerPhase;
use remedy_ui::layout::{Align, Length};
use remedy_ui::paint::{Brush, Path};
use remedy_ui::reactive::{Memo, Signal};
use remedy_ui::stage::{display_text, path_layout, Board, DisplayOptions, PathOptions, Route};
use remedy_ui::style::{ensure_contrast, States, StylePatch, Theme};
use remedy_ui::view::TextPaint;
use remedy_ui::widgets as w;
use remedy_ui::{show, El, PaintCx, Ui, Window};

use crate::fs::Fs;
use crate::lang::t;
use crate::stage::{self, Person, Room};
use crate::themes::{common, ThemeInfo};
use crate::tf;
use crate::views::ins;

const THEME: &str = "metro";

pub fn info() -> ThemeInfo {
    ThemeInfo {
        id: "metro",
        name: "Metro",
        blurb: "Nodes are stations on coloured lines; who is here is a boarding list; messages are a departures board.",
        accepts_skins: true,
        tune,
        narrow: true,
        stage: stage_el,
    }
}

/// Transit signage: squarer corners than most skins.
fn tune(t: &mut Theme) {
    t.radii.small = t.radii.small.min(5.0);
    t.radii.medium = t.radii.medium.min(8.0);
}

/// The board's own colours: amber letters on a black board, whatever the skin.
const BOARD: Color = Color { r: 0.035, g: 0.04, b: 0.05, a: 1.0 };
const BOARD_EDGE: Color = Color { r: 0.16, g: 0.17, b: 0.19, a: 1.0 };
const AMBER: Color = Color { r: 1.0, g: 0.72, b: 0.22, a: 1.0 };
const AMBER_DIM: Color = Color { r: 0.80, g: 0.58, b: 0.24, a: 1.0 };
const WHITE: Color = Color { r: 0.96, g: 0.97, b: 0.96, a: 1.0 };

/// A line of the map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Voice,
    Text,
    Idle,
    Add,
}

impl Line {
    pub fn color(self) -> Color {
        let c = |r: u8, g: u8, b: u8| Color::rgba8(r, g, b, 255);
        match self {
            Line::Voice => c(0x3e, 0xcf, 0x6e),
            Line::Text => c(0x1f, 0xc3, 0xae),
            Line::Idle => c(0xa0, 0x5c, 0xf2),
            Line::Add => c(0xff, 0x8a, 0x3d),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Line::Voice => t("Voice"),
            Line::Text => t("Text"),
            Line::Idle => t("Not in voice"),
            Line::Add => t("Add a node"),
        }
    }

    fn slot(self) -> &'static str {
        match self {
            Line::Voice => "roundel_voice",
            Line::Text => "roundel_text",
            Line::Idle => "roundel_idle",
            Line::Add => "roundel_add",
        }
    }
}

/// Stations on one row of track for a map `map_w` wide.
pub fn per_row(map_w: f32, phone: bool) -> usize {
    if phone { ((map_w - 24.0) / 92.0).floor().clamp(2.0, 6.0) as usize } else { ((map_w - 210.0) / 132.0).floor().clamp(2.0, 9.0) as usize }
}

/// Where station `i` of a row of `n` sits, as a fraction of the track.
pub fn station_at(i: usize, n: usize) -> f32 {
    if n < 2 { 0.16 } else { 0.14 + 0.79 * i as f32 / (n - 1) as f32 }
}

/// Splits `items` into rows of `n`.
pub fn rows_of<T: Clone>(items: &[T], n: usize) -> Vec<Vec<T>> {
    items.chunks(n.max(1)).map(<[T]>::to_vec).collect()
}

fn stage_el(ui: &Ui, fs: &Fs, win: &Window) -> El {
    let width = fs.width;
    let wide = Memo::new(move || width.get() >= 720.0);
    let holder = w::column(ui).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0));
    let (u, f, wn) = (ui.clone(), fs.clone(), win.clone());
    kit::rebuild(holder, wide, move |wide| vec![screen(&u, &f, &wn, *wide)])
}

/// The whole stage, for a wide window or a phone.
fn screen(ui: &Ui, fs: &Fs, win: &Window, wide: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let full = Signal::new(false);
    let theme = ui.theme();
    let root = w::column(ui)
        .grow(1.0)
        .fill_width()
        .layout(|l| l.min_height = Length::Px(0.0))
        .style(StylePatch::new().background(theme.colors.bg))
        .paint(backdrop);
    let head = header(ui, fs, wide);
    let strip = w::column(ui).fill_width().padding(ins(0.0, unit * 2.0, 0.0, unit * 2.0)).child(stage::trust_strip(ui, fs));
    let share = stage::share_stage(ui, fs, win);
    let (u1, f1) = (ui.clone(), fs.clone());
    let chat = show(ui, move || full.get(), move || stage::chat(&u1, &f1).grow(1.0)).el().grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0));
    let body = if wide {
        let (u2, f2) = (ui.clone(), fs.clone());
        let map = show(ui, move || !full.get(), move || w::scroll(&u2).grow(1.0).fill_width().child(map(&u2, &f2, false))).el().grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0));
        let left = w::column(ui).grow(1.0).layout(|l| l.min_width = Length::Px(0.0)).layout(|l| l.min_height = Length::Px(0.0)).child(map).child(chat);
        let right = w::column(ui)
            .width(408.0)
            .layout(|l| l.shrink = 0.0)
            .layout(|l| l.min_height = Length::Px(0.0))
            .padding(ins(unit * 2.0, unit * 4.0, unit * 2.0, unit * 2.0))
            .gap(unit * 3.0)
            .child(board(ui, fs, full, 40).grow(1.0))
            .child(boarding(ui, fs));
        w::row(ui).grow(1.0).fill_width().align(Align::Stretch).layout(|l| l.min_height = Length::Px(0.0)).child(left).child(right)
    } else {
        let (u2, f2) = (ui.clone(), fs.clone());
        let stack = show(ui, move || !full.get(), move || {
            w::scroll(&u2).grow(1.0).fill_width().child(
                w::column(&u2)
                    .fill_width()
                    .gap(unit * 3.0)
                    .padding(ins(unit * 2.0, unit * 3.0, unit * 3.0, unit * 3.0))
                    .child(board(&u2, &f2, full, 6))
                    .child(boarding(&u2, &f2))
                    .child(map(&u2, &f2, true)),
            )
        })
        .el()
        .grow(1.0)
        .fill_width()
        .layout(|l| l.min_height = Length::Px(0.0));
        w::column(ui).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0)).child(stack).child(chat)
    };
    root.child(head).child(strip).child(share).child(body).child(bar(ui, fs, full, wide))
}

/// The map's backdrop: a faint grid of survey dots, as on a printed network map.
fn backdrop(cx: &mut PaintCx<'_>) {
    if kit::draw_slot(cx, THEME, "backdrop", Rect::new(0.0, 0.0, cx.size.width, cx.size.height)) {
        return;
    }
    let dot = cx.theme.colors.text.with_alpha(0.035);
    let step = 22.0;
    let mut y = step;
    while y < cx.size.height {
        let mut x = step;
        while x < cx.size.width {
            cx.list.fill_rect(Rect::new(x, y, x + 2.0, y + 2.0), Brush::Solid(dot));
            x += step;
        }
        y += step;
    }
}

/// The title with the network's logo, the line legend, Settings and Leave.
fn header(ui: &Ui, fs: &Fs, wide: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let now = stage::now(fs);
    let title = w::heading(ui, 2, move || now.with(|n| n.as_ref().map(|n| n.title.clone()).unwrap_or_default())).nowrap().truncate();
    let logo = w::canvas(ui, |cx| {
        let c = Point::new(cx.size.width / 2.0, cx.size.height / 2.0);
        let colors = [Line::Voice, Line::Text, Line::Idle, Line::Add];
        for (i, l) in colors.iter().enumerate() {
            let y = c.y - 9.0 + i as f32 * 6.0;
            let mut p = Path::new();
            p.move_to(Point::new(c.x - 12.0, y));
            p.line_to(Point::new(c.x + 12.0, y));
            kit::ink(cx, p, 3.0, l.color());
        }
        let mut ring = Path::circle(c, 15.0);
        ring.close();
        kit::ink(cx, ring, 3.0, cx.theme.colors.text);
    })
    .width(36.0)
    .height(36.0)
    .layout(|l| l.shrink = 0.0)
    .semantics(Semantics::new(Role::Image).label(t("Network map").to_owned()));
    let mut row = w::row(ui).fill_width().align(Align::Center).gap(unit * 3.0).padding(ins(unit * 3.0, unit * 4.0, unit * 2.0, unit * 4.0)).child(logo).child(title.layout(|l| l.shrink = 1.0));
    if wide {
        let can_add = Memo::new(move || now.with(|n| n.as_ref().is_some_and(|n| n.can_create_rooms)));
        let mut legend = w::wrap(ui).gap(unit * 4.0).align(Align::Center).grow(1.0).padding(ins(0.0, 0.0, 0.0, unit * 4.0));
        for l in [Line::Voice, Line::Text, Line::Idle, Line::Add] {
            let item = legend_item(ui, l);
            legend = legend.child(if l == Line::Add { crate::settings::hide_when(item, move || !can_add.get()) } else { item });
        }
        row = row.child(legend);
    } else {
        row = row.child(ui.el("gap").grow(1.0));
    }
    row.child(common::settings_button(ui, fs)).child(common::leave_button(ui, fs))
}

fn legend_item(ui: &Ui, l: Line) -> El {
    let unit = ui.theme().spacing.unit;
    let c = l.color();
    let swatch = w::canvas(ui, move |cx| {
        let y = cx.size.height / 2.0;
        cx.list.fill_rounded(Rect::new(0.0, y - 2.5, cx.size.width, y + 2.5), CornerRadii::all(2.5), Brush::Solid(c));
    })
    .width(26.0)
    .height(12.0)
    .layout(|l| l.shrink = 0.0);
    let bg = ui.theme().colors.bg;
    let word = w::text(ui, l.name().to_uppercase()).variant("caption").style(StylePatch::new().foreground(ensure_contrast(c, bg, 4.5)));
    w::row(ui).gap(unit * 2.0).align(Align::Center).child(swatch).child(word)
}

// ----- The map -----

/// What the map is drawn from, without what changes while people talk.
#[derive(Clone, Debug, PartialEq)]
struct MapKey {
    voice: Vec<(u32, String, bool, usize)>,
    text: Vec<(u32, String, bool, u32)>,
    idle: Vec<(u32, String, String, bool)>,
    can_add: bool,
    per_row: usize,
}

fn map(ui: &Ui, fs: &Fs, phone: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let (rooms, people, now) = (stage::rooms(fs), stage::people(fs), stage::now(fs));
    let width = fs.width;
    let key = Memo::new(move || {
        let label = |r: &Room| if r.private { tf!("{}, private", r.name) } else { r.name.clone() };
        let rs = rooms.get();
        let map_w = if phone { width.get() } else { width.get() - 408.0 };
        MapKey {
            voice: rs.iter().filter(|r| r.voice).map(|r| (r.id, label(r), r.here, r.people.len())).collect(),
            text: rs.iter().filter(|r| !r.voice).map(|r| (r.id, label(r), r.here, r.unread)).collect(),
            idle: people.with(|ps| ps.iter().filter(|p| p.room.is_none()).map(|p| (p.leaf, kit::name_of(p), p.fp.clone(), p.you)).collect()),
            can_add: now.with(|n| n.as_ref().is_some_and(|n| n.can_create_rooms)),
            per_row: per_row(map_w, phone),
        }
    });
    let holder = w::column(ui).fill_width().gap(unit * (if phone { 3.0 } else { 5.0 })).padding(if phone { ins(0.0, 0.0, 0.0, 0.0) } else { ins(unit * 4.0, unit * 4.0, unit * 6.0, unit * 6.0) });
    // On a wide window the lines share out the map's height, as in the picture, rather than
    // bunching at the top of a tall window; when they need more room than there is, it scrolls.
    let holder = if phone { holder } else { holder.grow(1.0).justify(remedy_ui::layout::Justify::SpaceAround) };
    let (u, f) = (ui.clone(), fs.clone());
    let talking = Memo::new(move || people.with(|ps| ps.iter().filter(|p| p.speaking).filter_map(|p| p.room).collect::<Vec<u32>>()));
    kit::rebuild(holder, key, move |k| {
        let n = k.per_row;
        let mut out = Vec::new();
        let voice: Vec<El> = k
            .voice
            .iter()
            .map(|(id, name, here, count)| {
                let (f2, id) = (f.clone(), *id);
                let live = Memo::new(move || talking.with(|v| v.contains(&id)));
                let label = if *count > 0 { tf!("{}, {} in it", name, count) } else { name.clone() };
                stage::node_context(&f, station(&u, Line::Voice, name, label, *here, (*count > 0).then(|| (count.to_string(), false)), Some(live), move || stage::join_voice(&f2, id)), id)
            })
            .collect();
        out.push(line(&u, Line::Voice, tf!("{} nodes", k.voice.len()), voice, n, phone));
        let text: Vec<El> = k
            .text
            .iter()
            .map(|(id, name, here, unread)| {
                let (f2, id) = (f.clone(), *id);
                let label = if *unread > 0 { tf!("{}, {} unread", name, unread) } else { name.clone() };
                stage::node_context(&f, station(&u, Line::Text, name, label, *here, (*unread > 0).then(|| (unread.min(&99).to_string(), true)), None, move || stage::open_text(&f2, id)), id)
            })
            .collect();
        out.push(line(&u, Line::Text, tf!("{} nodes", k.text.len()), text, n, phone));
        let cap = n * 3;
        let mut idle: Vec<El> = k.idle.iter().take(if k.idle.len() > cap { cap - 1 } else { cap }).map(|(_, name, fp, _)| person_stop(&u, &f, name, fp)).collect();
        if k.idle.len() > cap {
            idle.push(more_stop(&u, k.idle.len() - (cap - 1)));
        }
        out.push(line(&u, Line::Idle, tf!("{} people", k.idle.len()), idle, n, phone));
        if k.can_add {
            out.push(add_line(&u, &f, n, phone));
        }
        out
    })
}

/// One line: its roundel and name, and its stations on as many rows of track as they need.
fn line(ui: &Ui, kind: Line, sub: String, stations: Vec<El>, per_row: usize, phone: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let bg = ui.theme().colors.bg;
    let c = kind.color();
    let size = if phone { 44.0 } else { 76.0 };
    let roundel = w::canvas(ui, move |cx| roundel(cx, kind)).width(size).height(size).layout(|l| l.shrink = 0.0);
    let name = w::text(ui, kind.name().to_uppercase()).nowrap().style(StylePatch::new().foreground(ensure_contrast(c, bg, 4.5)).weight(700.0));
    let sub = w::text(ui, sub).variant("small");
    let words = w::column(ui).gap(0.0).child(name).child(sub);
    let lead = w::row(ui).gap(unit * 3.0).align(Align::Center).child(roundel).child(words);
    let count = stations.len();
    let mut tracks = w::column(ui).fill_width().gap(0.0).grow(1.0).layout(|l| l.min_width = Length::Px(0.0));
    if count == 0 {
        tracks = tracks.child(track(ui, kind, Vec::new(), per_row, true, true));
    }
    let rows = rows_of(&stations, per_row);
    let last = rows.len().saturating_sub(1);
    // A line that fits on one row runs the whole width, its stations spread along it, as on
    // the concept's map; a line of several rows keeps the stations of each row in step.
    let slots = if rows.len() == 1 { count } else { per_row };
    for (i, r) in rows.into_iter().enumerate() {
        tracks = tracks.child(track(ui, kind, r, slots, i == 0, i == last));
    }
    let group = Semantics::new(Role::Group).label(tf!("{} line", kind.name()));
    if phone {
        w::column(ui).fill_width().gap(unit).child(lead).child(tracks).semantics(group)
    } else {
        w::row(ui).fill_width().align(Align::Center).gap(unit * 2.0).child(lead.width(196.0).layout(|l| l.shrink = 0.0)).child(tracks).semantics(group)
    }
}

/// The line's roundel: its colour ring, notched like a printed sign, and its kind's mark.
fn roundel(cx: &mut PaintCx<'_>, kind: Line) {
    let s = cx.size.width.min(cx.size.height);
    let r = Rect::new(0.0, 0.0, s, s);
    if kit::draw_slot(cx, THEME, kind.slot(), r) {
        return;
    }
    let c = Point::new(s / 2.0, s / 2.0);
    let col = kind.color();
    let rad = s / 2.0 - 2.0;
    kit::fill(cx, Path::circle(c, rad + 1.0), kit::glow(c, rad * 1.4, col.with_alpha(0.25)));
    kit::fill(cx, Path::circle(c, rad), Brush::Solid(col));
    let inner = rad * 0.78;
    let dark = col.mix_oklab(Color::BLACK, 0.72);
    kit::fill(cx, Path::circle(c, inner), Brush::Radial { center: Point::new(c.x - inner * 0.3, c.y - inner * 0.35), radius: inner * 1.6, stops: vec![remedy_ui::paint::Stop { offset: 0.0, color: dark.mix_oklab(col, 0.25) }, remedy_ui::paint::Stop { offset: 1.0, color: dark }] });
    // Notches round the ring, the way the concept's pixel roundels are cut.
    for i in 0..16 {
        let a = std::f32::consts::TAU * i as f32 / 16.0;
        let (p, q) = (rad * 0.86, rad * 0.97);
        let mut n = Path::new();
        n.move_to(Point::new(c.x + p * a.cos(), c.y + p * a.sin()));
        n.line_to(Point::new(c.x + q * a.cos(), c.y + q * a.sin()));
        kit::ink(cx, n, 1.2, dark.with_alpha(0.55));
    }
    let k = inner / 20.0;
    let pt = |x: f32, y: f32| Point::new(c.x + x * k, c.y + y * k);
    match kind {
        Line::Voice => {
            // A speaker and its sound.
            let mut b = Path::new();
            b.move_to(pt(-10.0, -4.0));
            b.line_to(pt(-5.0, -4.0));
            b.line_to(pt(2.0, -10.0));
            b.line_to(pt(2.0, 10.0));
            b.line_to(pt(-5.0, 4.0));
            b.line_to(pt(-10.0, 4.0));
            b.close();
            kit::fill(cx, b, Brush::Solid(col));
            for (i, r) in [6.0f32, 11.0].iter().enumerate() {
                let mut a = Path::new();
                for j in 0..=8 {
                    let ang = -0.8 + 1.6 * j as f32 / 8.0;
                    let p = pt(3.0 + r * ang.cos(), r * ang.sin());
                    if j == 0 { a.move_to(p) } else { a.line_to(p) };
                }
                kit::ink(cx, a, 2.2 * k.max(0.6), col.with_alpha(1.0 - i as f32 * 0.3));
            }
        }
        Line::Text => {
            // A speech bubble with lines of words.
            let body = Rect::new(c.x - 11.0 * k, c.y - 8.0 * k, c.x + 11.0 * k, c.y + 6.0 * k);
            cx.list.fill_rounded(body, CornerRadii::all(4.0 * k), Brush::Solid(col));
            let mut tail = Path::new();
            tail.move_to(pt(-6.0, 5.0));
            tail.line_to(pt(-9.0, 11.0));
            tail.line_to(pt(0.0, 5.0));
            tail.close();
            kit::fill(cx, tail, Brush::Solid(col));
            for (i, wd) in [14.0f32, 9.0].iter().enumerate() {
                let y = c.y - 3.5 * k + i as f32 * 5.0 * k;
                cx.list.fill_rounded(Rect::new(c.x - 7.0 * k, y - 1.0 * k, c.x - 7.0 * k + wd * k, y + 1.0 * k), CornerRadii::all(k), Brush::Solid(dark));
            }
        }
        Line::Idle => {
            // A waiting figure.
            kit::fill(cx, Path::circle(pt(0.0, -6.0), 5.5 * k), Brush::Solid(col));
            let mut sh = Path::new();
            sh.move_to(pt(-11.0, 12.0));
            sh.cubic_to(pt(-11.0, 1.0), pt(11.0, 1.0), pt(11.0, 12.0));
            sh.close();
            kit::fill(cx, sh, Brush::Solid(col));
        }
        Line::Add => {
            let arm = |a: Rect, cx: &mut PaintCx<'_>| cx.list.fill_rounded(a, CornerRadii::all(2.0 * k), Brush::Solid(col));
            arm(Rect::new(c.x - 2.5 * k, c.y - 11.0 * k, c.x + 2.5 * k, c.y + 11.0 * k), cx);
            arm(Rect::new(c.x - 11.0 * k, c.y - 2.5 * k, c.x + 11.0 * k, c.y + 2.5 * k), cx);
        }
    }
}

/// Station geometry: the dot's centre from the station's top, and the station's height.
const DOT_Y: f32 = 24.0;
const STATION_H: f32 = 68.0;
const TRACK_H: f32 = 96.0;
/// How far in from each end of a track its stations sit: half a station, less its spare.
const TRACK_INSET: f32 = 40.0;
/// The line's height in a track: the dots sit on it.
const LINE_Y: f32 = TRACK_H / 2.0 - (STATION_H / 2.0 - DOT_Y);

/// One row of track with its stations.
fn track(ui: &Ui, kind: Line, stations: Vec<El>, per_row: usize, first: bool, last: bool) -> El {
    let n = stations.len();
    let col = kind.color();
    let empty = n == 0;
    let painter = move |cx: &mut PaintCx<'_>| {
        let wd = cx.size.width;
        // Right to left, the line leaves its roundel on the right and runs leftwards, as the
        // stations along it do.
        let rtl = cx.rtl;
        let mx = |x: f32| if rtl { wd - x } else { x };
        let pt = |x: f32, y: f32| Point::new(mx(x), y);
        let y = LINE_Y;
        let end_f = if empty { 0.5 } else { (station_at(n - 1, per_row.max(n)) + 0.05).min(0.985) };
        // Stations sit on the track inside its ends' insets, so the last one's name stays
        // inside the map; the rail runs on from its roundel to that station.
        let (x0, x1) = (0.0, TRACK_INSET + (wd - 2.0 * TRACK_INSET).max(0.0) * end_f);
        let mut p = Path::new();
        if first {
            // The line comes in from its roundel with a jog, as in the concept.
            p.move_to(pt(x0, y - 16.0));
            p.line_to(pt(x0 + wd * 0.03, y - 16.0));
            p.line_to(pt(x0 + wd * 0.06, y));
        } else {
            // A row continuing the line from the one above: it curves down into this one.
            p.move_to(pt(x0 + 10.0, 0.0));
            p.line_to(pt(x0 + 10.0, y - 14.0));
            p.quad_to(pt(x0 + 10.0, y), pt(x0 + 24.0, y));
        }
        p.line_to(pt(x1, y));
        if !last {
            // And on round to the next row.
            p.quad_to(pt(wd - 6.0, y), pt(wd - 6.0, y + 14.0));
            p.line_to(pt(wd - 6.0, TRACK_H));
        }
        let rail = if empty { col.with_alpha(0.35) } else { col };
        kit::ink(cx, p.clone(), 12.0, col.mix_oklab(Color::BLACK, 0.55).with_alpha(0.5));
        kit::ink(cx, p, 8.0, rail);
        // Sleepers under the line, like the dotted ballast on the concept's map.
        let mut x = x0 + wd * 0.06;
        let mut i = 0u32;
        while x < x1 - 6.0 {
            let o = kit::jitter(kind as u32 + 3, i) * 2.0;
            cx.list.fill_rect(Rect::new(mx(x).min(mx(x + 4.0)), y + 9.0 + o.abs(), mx(x).max(mx(x + 4.0)), y + 11.0 + o.abs()), Brush::Solid(col.with_alpha(0.28)));
            x += 17.0 + o * 2.0;
            i += 1;
        }
        if last {
            // The terminus bar.
            let mut b = Path::new();
            b.move_to(pt(x1, y - 9.0));
            b.line_to(pt(x1, y + 9.0));
            kit::ink(cx, b, 5.0, rail);
        }
    };
    let route = Route::new([Point::new(0.0, TRACK_H / 2.0), Point::new(1000.0, TRACK_H / 2.0)]);
    let mut layout = path_layout(ui, "", route, PathOptions::default().design(Size::new(1000.0, TRACK_H)));
    let slots = per_row.max(n);
    let track_width = Signal::new(f32::INFINITY);
    for (i, station) in stations.into_iter().enumerate() {
        let position = station_at(i, slots);
        let button = station.clone();
        let station = station.bind(move || {
            let width = track_width.get();
            let spacing = if slots > 1 { width * (station_at(1, slots) - station_at(0, slots)) } else { width };
            let _ = button.clone().width((spacing - 4.0).clamp(40.0, 120.0));
        });
        layout = layout.child_at(position, station);
    }
    let el: El = layout.into();
    let el = el.fill_width().height(TRACK_H).on_resize(move |size| {
        if track_width.is_alive() {
            track_width.set_if_changed(size.width);
        }
    });
    w::column(ui).fill_width().height(TRACK_H).padding(ins(0.0, TRACK_INSET, 0.0, TRACK_INSET)).child(el).paint(painter)
}

/// A station that is a room: its dot on the line, its name under it, its count in a badge
/// (a circle for people, a square for unread), a sound mark while someone in it talks.
#[allow(clippy::too_many_arguments)]
fn station(ui: &Ui, kind: Line, name: &str, label: String, here: bool, badge: Option<(String, bool)>, live: Option<Memo<bool>>, press: impl Fn() + 'static) -> El {
    let col = kind.color();
    let words = w::text(ui, name.to_owned()).nowrap().truncate().variant(if here { "strong" } else { "" }).layout(|l| l.max_width = Length::Px(116.0));
    ui.el("button")
        .variant("quiet")
        .column()
        .align(Align::Center)
        .width(120.0)
        .height(STATION_H)
        .layout(|l| l.shrink = 0.0)
        .padding(ins(0.0, 2.0, 0.0, 2.0))
        .gap(0.0)
        .child(ui.el("station_dot").height(DOT_Y * 2.0 - 4.0).width(40.0))
        .child(words)
        .on_click(press)
        .semantics(Semantics::new(Role::Button).label(label).checked(here).action(Action::Click))
        .paint(move |cx| {
            let speaking = live.is_some_and(|l| l.get());
            station_dot(cx, kind, col, here, badge.as_ref(), speaking);
        })
}

fn station_dot(cx: &mut PaintCx<'_>, kind: Line, col: Color, here: bool, badge: Option<&(String, bool)>, speaking: bool) {
    let c = Point::new(cx.size.width / 2.0, DOT_Y);
    let hot = cx.states.contains(States::HOVER) || cx.states.contains(States::PRESSED);
    let slot = if here { "station_here" } else { "station" };
    let t = kit::secs(cx);
    if here {
        let pulse = if speaking { 0.75 + 0.25 * (t * 4.0).sin() } else { 1.0 };
        kit::fill(cx, Path::circle(c, 30.0), kit::glow(c, 30.0, col.with_alpha(0.45 * pulse)));
    }
    if !kit::draw_slot(cx, THEME, slot, Rect::new(c.x - 18.0, c.y - 18.0, c.x + 18.0, c.y + 18.0)) {
        if here {
            let r = Rect::new(c.x - 16.0, c.y - 16.0, c.x + 16.0, c.y + 16.0);
            kit::shadow(cx, r, 9.0, Vec2::new(0.0, 2.0), 6.0, Color::BLACK.with_alpha(0.45));
            cx.list.fill_rounded(r, CornerRadii::all(9.0), kit::vgrad(r, col.mix_oklab(Color::WHITE, 0.18), col.mix_oklab(Color::BLACK, 0.12)));
            cx.list.border(r, CornerRadii::all(9.0), 2.0, col.mix_oklab(Color::BLACK, 0.4));
            let inner = Rect::new(c.x - 6.5, c.y - 6.5, c.x + 6.5, c.y + 6.5);
            cx.list.fill_rounded(inner, CornerRadii::all(2.5), Brush::Solid(WHITE));
        } else {
            let r = if hot { 13.0 } else { 11.5 };
            kit::fill(cx, Path::circle(Point::new(c.x, c.y + 1.5), r + 1.0), Brush::Solid(Color::BLACK.with_alpha(0.35)));
            kit::fill(cx, Path::circle(c, r), Brush::Solid(col));
            kit::fill(cx, Path::circle(c, r - 4.5), Brush::Solid(WHITE));
            let ink = col.mix_oklab(Color::BLACK, 0.5);
            cx.list.fill_rounded(Rect::new(c.x - 2.5, c.y - 2.5, c.x + 2.5, c.y + 2.5), CornerRadii::all(1.0), Brush::Solid(ink));
        }
    }
    if hot && !here {
        kit::ink(cx, Path::circle(c, 18.0), 2.0, col.with_alpha(0.6));
    }
    if speaking {
        // Sound leaving the station.
        for i in 0..2 {
            let r = 22.0 + i as f32 * 6.0;
            let a = (0.9 - i as f32 * 0.3) * (0.6 + 0.4 * (t * 5.0 - i as f32).sin());
            let mut arc = Path::new();
            for j in 0..=6 {
                let ang = -0.6 + 1.2 * j as f32 / 6.0;
                let p = Point::new(c.x + r * ang.cos(), c.y + r * ang.sin());
                if j == 0 { arc.move_to(p) } else { arc.line_to(p) };
            }
            kit::ink(cx, arc, 2.0, col.with_alpha(a));
        }
        kit::keep_moving(cx);
    }
    if let Some((n, square)) = badge {
        let bc = Point::new(c.x + 17.0, c.y - 14.0);
        let dark = col.mix_oklab(Color::BLACK, 0.62);
        let r = Rect::new(bc.x - 10.0, bc.y - 10.0, bc.x + 10.0, bc.y + 10.0);
        let radii = CornerRadii::all(if *square { 4.0 } else { 10.0 });
        cx.list.fill_rounded(r, radii, Brush::Solid(dark));
        cx.list.border(r, radii, 2.0, col);
        let p = TextPaint { size: 11.0, weight: 700.0, color: WHITE, mono: true };
        cx.text(n, bc, Vec2::new(0.5, 0.5), p);
    }
    let _ = kind;
}

/// A stop on the not-in-voice line: a person waiting, their avatar in a purple ring.
fn person_stop(ui: &Ui, fs: &Fs, name: &str, fp: &str) -> El {
    let col = Line::Idle.color();
    let pic = stage::avatar(ui, fs, fp, name, 28.0);
    let dot = w::row(ui).height(DOT_Y * 2.0 - 4.0).width(40.0).align(Align::Center).justify(remedy_ui::layout::Justify::Center).child(pic);
    let words = w::text(ui, name.to_owned()).nowrap().truncate().variant("small").layout(|l| l.max_width = Length::Px(116.0));
    ui.el("station")
        .column()
        .align(Align::Center)
        .width(120.0)
        .height(STATION_H)
        .layout(|l| l.shrink = 0.0)
        .child(dot)
        .child(words)
        .semantics(Semantics::new(Role::Image).label(name.to_owned()))
        .paint(move |cx| {
            let c = Point::new(cx.size.width / 2.0, DOT_Y - 2.0);
            kit::fill(cx, Path::circle(c, 19.0), Brush::Solid(col));
            kit::fill(cx, Path::circle(c, 16.0), Brush::Solid(cx.theme.colors.bg));
        })
}

/// The last stop when more people wait than the line shows: how many more.
fn more_stop(ui: &Ui, n: usize) -> El {
    let col = Line::Idle.color();
    let label = tf!("{} more", n);
    let words = w::text(ui, label.clone()).nowrap().variant("small");
    ui.el("station")
        .column()
        .align(Align::Center)
        .width(120.0)
        .height(STATION_H)
        .child(ui.el("station_dot").height(DOT_Y * 2.0 - 4.0).width(40.0))
        .child(words)
        .semantics(Semantics::new(Role::Image).label(label))
        .paint(move |cx| {
            let c = Point::new(cx.size.width / 2.0, DOT_Y);
            kit::fill(cx, Path::circle(c, 15.0), Brush::Solid(col));
            let p = TextPaint { size: 12.0, weight: 700.0, color: WHITE, mono: true };
            cx.text(&format!("+{n}"), c, Vec2::new(0.5, 0.5), p);
        })
}

/// The orange line: its stations make a text or a voice room, after asking its name.
fn add_line(ui: &Ui, fs: &Fs, per_row: usize, phone: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let adding: Signal<Option<bool>> = Signal::new(None);
    let stations = vec![
        station(ui, Line::Add, t("New text node"), t("New text node").to_owned(), false, None, None, move || adding.set(Some(false))),
        station(ui, Line::Add, t("New voice node"), t("New voice node").to_owned(), false, None, None, move || adding.set(Some(true))),
    ];
    let line_el = line(ui, Line::Add, t("Open a new station").to_owned(), stations, per_row, phone);
    let (u, f) = (ui.clone(), fs.clone());
    let form = show(ui, move || adding.get().is_some(), move || {
        let name = w::text_input(&u, t("Node name")).placeholder(t("Node name"));
        let (f2, fld) = (f.clone(), name.clone());
        let make = move || {
            let voice = adding.get_untracked().ok().flatten().unwrap_or(false);
            if stage::create_room(&f2, &fld.value(), voice) {
                adding.set(None);
            }
        };
        let make2 = make.clone();
        let name = name.on_submit(make2);
        let what = w::text(&u, move || if adding.get() == Some(true) { t("A new voice node:").to_owned() } else { t("A new text node:").to_owned() }).variant("small");
        w::wrap(&u)
            .gap(unit * 2.0)
            .align(Align::Center)
            .padding(ins(0.0, 0.0, 0.0, if phone { 0.0 } else { 200.0 }))
            .child(what)
            .child(name.el().width(220.0))
            .child(w::button(&u, t("Open it"), make).variant("primary"))
            .child(w::button(&u, t("Cancel"), move || adding.set(None)).variant("quiet"))
    })
    .el();
    w::column(ui).fill_width().gap(unit * 2.0).child(line_el).child(form)
}

// ----- The departures board -----

fn board_panel(ui: &Ui) -> El {
    w::column(ui)
        .fill_width()
        .style(StylePatch::new().background(BOARD).border(BOARD_EDGE).border_width(1.0).radius(10.0).foreground(AMBER))
        .paint(|cx| {
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            if kit::draw_nine(cx, THEME, "board", 24, 24.0, r) {
                return;
            }
            // Scan lines and a glass sheen over the board.
            let mut y = 2.0;
            while y < cx.size.height {
                cx.list.fill_rect(Rect::new(1.0, y, cx.size.width - 1.0, y + 1.0), Brush::Solid(Color::WHITE.with_alpha(0.012)));
                y += 3.0;
            }
            let sheen = Rect::new(1.0, 1.0, cx.size.width - 1.0, (cx.size.height * 0.35).min(120.0));
            cx.list.fill_rounded(sheen, CornerRadii::all(9.0), kit::vgrad(sheen, Color::WHITE.with_alpha(0.05), Color::WHITE.with_alpha(0.0)));
            // Bolts in the corners.
            for (x, y) in [(8.0, 8.0), (cx.size.width - 8.0, 8.0), (8.0, cx.size.height - 8.0), (cx.size.width - 8.0, cx.size.height - 8.0)] {
                kit::fill(cx, Path::circle(Point::new(x, y), 2.5), Brush::Solid(BOARD_EDGE.mix_oklab(Color::WHITE, 0.25)));
            }
        })
}

fn caption(ui: &Ui, s: &str, c: Color) -> El {
    w::text(ui, s.to_uppercase()).variant("caption").style(StylePatch::new().foreground(c))
}

/// The departures board: the open room in split-flap letters, then its latest messages,
/// newest first, each with its time; at most `max` of them.
fn board(ui: &Ui, fs: &Fs, full: Signal<bool>, max: usize) -> El {
    let unit = ui.theme().spacing.unit;
    let now = stage::now(fs);
    let room = Memo::new(move || now.with(|n| n.as_ref().map(|n| n.text_room_name.to_uppercase()).unwrap_or_default()));
    let flaps = display_text(ui, move || room.get(), DisplayOptions::default().board(Board::SplitFlap).cells(12)).fill_width();
    let toggle = w::button(ui, move || if full.get() { t("Show the map").to_owned() } else { t("All messages").to_owned() }, move || full.update(|v| *v = !*v)).variant("quiet");
    w::tooltip(&toggle, t("The full chat: replies, edits, files and reactions"));
    let head = w::row(ui).fill_width().align(Align::Center).gap(unit * 2.0).child(caption(ui, t("Departures"), AMBER)).child(ui.el("gap").grow(1.0)).child(toggle);
    let cols = w::row(ui).fill_width().gap(unit * 3.0).child(caption(ui, t("Time"), AMBER_DIM).width(48.0)).child(caption(ui, t("Message"), AMBER_DIM));
    let lines = stage::lines(fs);
    let list = w::column(ui).fill_width().gap(unit * 2.0);
    let (u, f) = (ui.clone(), fs.clone());
    let list = kit::rebuild(list, lines, move |ls| {
        let mut out: Vec<El> = ls.iter().rev().filter_map(|l| departure(&u, &f, l)).take(max).collect();
        if out.is_empty() {
            out.push(w::text(&u, t("No departures yet. Write the first message below.")).style(StylePatch::new().foreground(AMBER_DIM)));
        }
        out
    });
    let body = if max > 10 { w::scroll(ui).grow(1.0).fill_width().child(list) } else { list };
    board_panel(ui)
        .gap(unit * 2.0)
        .padding(ins(unit * 3.0, unit * 3.0, unit * 3.0, unit * 3.0))
        .layout(|l| l.min_height = Length::Px(0.0))
        .semantics(Semantics::new(Role::Group).label(t("Departures board").to_owned()))
        .child(head)
        .child(flaps)
        .child(cols)
        .child(body.layout(|l| l.min_height = Length::Px(0.0)))
}

/// One row of the board: the time, who, and what they said (FreeSpeak's own message body).
fn departure(ui: &Ui, fs: &Fs, l: &crate::views::chat::Line) -> Option<El> {
    let unit = ui.theme().spacing.unit;
    let (who, words, at) = kit::line_words(l)?;
    let time = w::text(ui, kit::hhmm(at)).nowrap().style(StylePatch::new().foreground(AMBER).mono(true).weight(700.0)).width(48.0).layout(|l| l.shrink = 0.0);
    let name = w::text(ui, who).nowrap().truncate().style(StylePatch::new().foreground(AMBER).weight(700.0));
    let body = match l {
        crate::views::chat::Line::Text(x) => stage::message(ui, fs, x),
        _ => w::text(ui, words).style(StylePatch::new().foreground(WHITE)),
    };
    let right = w::column(ui).grow(1.0).layout(|l| l.min_width = Length::Px(0.0)).gap(unit * 0.5).child(name).child(body.style(StylePatch::new().foreground(WHITE)));
    Some(w::row(ui).fill_width().gap(unit * 3.0).align(Align::Start).child(time).child(right))
}

// ----- Now boarding -----

/// Who is in your voice room: a row each, lit while they talk; drag a row sideways (or use
/// the arrow keys) to set how loud they are for you.
fn boarding(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let (people, now) = (stage::people(fs), stage::now(fs));
    let voice = fs.revs.voice;
    // Its own Memo: the text is laid out again when the clock's figures change, not on every
    // voice update.
    let clock = Memo::new(move || {
        voice.get();
        now.with(|n| n.as_ref().and_then(|n| n.since.filter(|_| n.voice_room.is_some())).map(stage::clock).unwrap_or_default())
    });
    let clock = w::text(ui, move || clock.get()).style(StylePatch::new().foreground(AMBER).mono(true));
    let room = w::text(ui, move || now.with(|n| n.as_ref().filter(|n| n.voice_room.is_some()).map(|n| n.voice_room_name.clone()).unwrap_or_else(|| t("Not in a voice node: press a station on the green line.").to_owned())))
        .style(StylePatch::new().foreground(WHITE).weight(700.0));
    let head = w::row(ui).fill_width().align(Align::Center).gap(unit * 2.0).child(caption(ui, t("Now boarding"), AMBER)).child(ui.el("gap").grow(1.0)).child(clock);
    let key = Memo::new(move || {
        let here = now.with(|n| n.as_ref().and_then(|n| n.voice_room));
        people.with(|ps| kit::in_my_room(ps, here).iter().map(|p| (p.leaf, kit::name_of(p), p.fp.clone(), p.you)).collect::<Vec<_>>())
    });
    let list = w::column(ui).fill_width().gap(unit);
    let (u, f) = (ui.clone(), fs.clone());
    let list = kit::rebuild(list, key, move |ps| {
        let shown = 12;
        let mut out: Vec<El> = ps.iter().take(if ps.len() > shown { shown - 1 } else { shown }).map(|(leaf, name, fp, you)| passenger(&u, &f, people, *leaf, name, fp, *you)).collect();
        if ps.len() > shown {
            out.push(w::text(&u, tf!("and {} more", ps.len() - (shown - 1))).style(StylePatch::new().foreground(AMBER_DIM)));
        }
        out
    });
    board_panel(ui)
        .gap(unit * 2.0)
        .padding(ins(unit * 3.0, unit * 3.0, unit * 3.0, unit * 3.0))
        .semantics(Semantics::new(Role::Group).label(t("Now boarding").to_owned()))
        .child(head)
        .child(room)
        .child(w::scroll(ui).fill_width().layout(|l| l.max_height = Length::Px(300.0)).child(list))
}

/// How far a row is dragged to go from silent to full.
const DRAG_FULL: f32 = 160.0;

fn passenger(ui: &Ui, fs: &Fs, people: Memo<Vec<Person>>, leaf: u32, name: &str, fp: &str, you: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let one = kit::person(people, leaf);
    let pic = stage::avatar(ui, fs, fp, name, 28.0);
    let words = w::text(ui, name.to_owned()).nowrap().truncate().grow(1.0).layout(|l| l.min_width = Length::Px(0.0)).style(StylePatch::new().foreground(WHITE));
    // A Memo: `one` changes with every voice level, the words far less often.
    let status = Memo::new(move || {
        one.with(|p| match p {
            Some(p) if p.muted => t("mic off").to_owned(),
            Some(p) if p.muted_for_me => t("muted for you").to_owned(),
            Some(p) if p.speaking => t("talking").to_owned(),
            Some(p) if !p.you && (p.volume - 1.0).abs() > 0.005 => format!("{}%", (p.volume * 100.0).round()),
            _ => String::new(),
        })
    });
    let status = w::text(ui, move || status.get()).nowrap().style(StylePatch::new().foreground(AMBER).mono(true));
    // A level meter: bars that rise with their voice, a lamp shape that is there only while
    // they talk (not colour alone).
    let meter = w::canvas(ui, move |cx| {
        let p = one.get();
        let (level, speaking, vol) = p.as_ref().map_or((0.0, false, 1.0), |p| (p.level, p.speaking, p.volume));
        let h = cx.size.height;
        for i in 0..5 {
            let on = level * 5.0 > i as f32 + 0.2 || (speaking && i == 0);
            let bh = 4.0 + i as f32 * 3.0;
            let x = i as f32 * 5.0;
            let c = if on { Line::Voice.color() } else { WHITE.with_alpha(0.15) };
            cx.list.fill_rect(Rect::new(x, h - bh, x + 3.0, h), Brush::Solid(c));
        }
        if !you {
            // The volume for you, as a thin gauge under the bars.
            let wv = 24.0 * (vol / crate::views::voice::MAX_VOLUME).clamp(0.0, 1.0);
            cx.list.fill_rect(Rect::new(30.0, h - 3.0, 30.0 + 24.0, h - 1.0), Brush::Solid(WHITE.with_alpha(0.15)));
            cx.list.fill_rect(Rect::new(30.0, h - 3.0, 30.0 + wv, h - 1.0), Brush::Solid(AMBER));
        }
    })
    .width(56.0)
    .height(20.0)
    .layout(|l| l.shrink = 0.0);
    let row = ui
        .el("seat")
        .row()
        .fill_width()
        .align(Align::Center)
        .gap(unit * 2.0)
        .padding(ins(unit, unit * 2.0, unit, unit * 2.0))
        .style(StylePatch::new().background(BOARD.mix_oklab(Color::WHITE, 0.06)).border(BOARD_EDGE).radius(6.0))
        .child(pic)
        .child(words)
        .child(status)
        .child(meter);
    let r2 = row.clone();
    let row = row.bind(move || r2.state(States::CHECKED, one.with(|p| p.as_ref().is_some_and(|p| p.speaking))));
    if you {
        return row.semantics(Semantics::new(Role::Image).label(name.to_owned()));
    }
    let volume = move || one.with(|p| p.as_ref().map_or(1.0, |p| p.volume));
    let f = fs.clone();
    let start: Rc<Cell<Option<(f32, f32)>>> = Rc::default();
    let rtl = Rc::new(Cell::new(false));
    let r3 = row.clone();
    let row = row.on_pointer(move |e| {
        match e.phase {
            PointerPhase::Down if !e.buttons.contains(remedy_ui::input::Buttons::PRIMARY) => return false,
            PointerPhase::Down => {
                rtl.set(r3.is_rtl());
                start.set(Some((e.position.x, volume())));
            }
            PointerPhase::Move => {
                let Some((x0, v0)) = start.get() else { return false };
                let dx = if rtl.get() { x0 - e.position.x } else { e.position.x - x0 };
                stage::set_volume(&f, leaf, crate::views::voice::drag_snap(v0 + dx / DRAG_FULL));
            }
            _ => start.set(None),
        }
        true
    });
    w::tooltip(&row, t("Drag sideways or use the arrow keys to set how loud they are for you"));
    kit::volume_slider(row, fs, leaf, name.to_owned(), volume, move || one.with(|p| p.as_ref().is_some_and(|p| p.muted_for_me)))
}

// ----- The ticket machine -----

/// The bar: the voice controls on plates, and the message box (hidden while the full chat,
/// which has its own, is shown).
fn bar(ui: &Ui, fs: &Fs, full: Signal<bool>, wide: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let theme = ui.theme();
    let mut controls = w::wrap(ui).gap(unit * 2.0).align(Align::Center);
    for c in kit::voice_controls(ui, fs, &|b| b) {
        controls = controls.child(c);
    }
    let (u, f) = (ui.clone(), fs.clone());
    let compose = show(ui, move || !full.get(), move || stage::composer(&u, &f)).el().grow(1.0).layout(|l| l.min_width = Length::Px(240.0));
    let inner = if wide {
        w::row(ui).fill_width().gap(unit * 4.0).align(Align::Center).child(controls.layout(|l| l.shrink = 1.0)).child(compose)
    } else {
        w::column(ui).fill_width().gap(unit * 2.0).child(controls).child(compose.fill_width())
    };
    w::column(ui)
        .fill_width()
        .padding(ins(unit * 3.0, unit * 4.0, unit * 3.0, unit * 4.0))
        .style(StylePatch::new().background(theme.colors.panel))
        .semantics(Semantics::new(Role::Toolbar).label(t("Ticket machine").to_owned()))
        .paint(|cx| {
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            if kit::draw_nine(cx, THEME, "machine", 16, 16.0, r) {
                return;
            }
            // The machine's brushed edge and the coloured stripe of the network along it.
            let lines = [Line::Voice, Line::Text, Line::Idle, Line::Add];
            let seg = cx.size.width / 4.0;
            for (i, l) in lines.iter().enumerate() {
                cx.list.fill_rect(Rect::new(seg * i as f32, 0.0, seg * (i + 1) as f32, 3.0), Brush::Solid(l.color()));
            }
            let sheen = Rect::new(0.0, 3.0, cx.size.width, 14.0);
            cx.list.fill_rect(sheen, kit::vgrad(sheen, Color::WHITE.with_alpha(0.06), Color::WHITE.with_alpha(0.0)));
        })
        .child(inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stations_fill_rows_and_never_leave_the_track() {
        assert_eq!(rows_of(&[1, 2, 3, 4, 5], 2), vec![vec![1, 2], vec![3, 4], vec![5]]);
        assert!(rows_of::<u8>(&[], 4).is_empty());
        for n in 1..10 {
            for i in 0..n {
                let f = station_at(i, n);
                assert!((0.0..=1.0).contains(&f));
            }
        }
        assert!(per_row(400.0, true) >= 2 && per_row(400.0, true) <= 6);
        assert!(per_row(872.0, false) >= 4);
        assert_eq!(per_row(100.0, false), 2, "a tiny map still has two a row");
    }

    #[test]
    fn line_colours_stay_marks_on_any_skin() {
        for l in [Line::Voice, Line::Text, Line::Idle, Line::Add] {
            for bg in [Color::BLACK, Color::WHITE, Color::rgba8(0x0a, 0x0e, 0x0b, 255)] {
                assert!(ensure_contrast(l.color(), bg, 4.5).contrast(bg) >= 4.49);
            }
        }
        assert!(AMBER.contrast(BOARD) >= 7.0 && WHITE.contrast(BOARD) >= 7.0 && AMBER_DIM.contrast(BOARD) >= 4.5);
    }
}
