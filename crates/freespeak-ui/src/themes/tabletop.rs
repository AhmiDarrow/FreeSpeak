//! The Tabletop theme (docs/design/themes.md, docs/design/themes/tabletop.jpg): a space is
//! a desk under a lamp.
//!
//! - Rooms are card decks down the left; a deck is as thick as its room is busy (people in a
//!   voice room, unread in a text room). Pressing one deals you in: a voice deck joins, a
//!   text deck opens.
//! - The people in your voice room are name tiles on the table round your own. A tile
//!   glows and shows sound bars while that person talks; how far it is from yours is how
//!   loud they are for you: drag it closer or further (or use the arrow keys).
//! - Messages are notes on the right, newest on top: paper notes, pictures as polaroids,
//!   stickers stuck on. The composer is "write a note".
//! - FreeSpeak's trust strip (encryption, safety number, invite) lies on an envelope under a
//!   wax seal; the seal is only a picture.
//!
//! Its own palette (walnut, brass, lamplight). Narrow windows get a phone desk: the decks in
//! a row, the table, the envelope and the notes, one under the other.

use std::cell::Cell;
use std::rc::Rc;

use remedy_ui::a11y::{Action, Role, Semantics};
use remedy_ui::core::{Color, CornerRadii, Insets, Point, Rect, Size, Vec2};
use remedy_ui::input::PointerPhase;
use remedy_ui::layout::{Align, Justify, Length, Position};
use remedy_ui::paint::{Brush, Path, Stop};
use remedy_ui::reactive::{Memo, Signal};
use remedy_ui::style::{States, StylePatch, Theme};
use remedy_ui::view::TextPaint;
use remedy_ui::widgets as w;
use remedy_ui::{show, El, PaintCx, Ui, Window};

use crate::fs::Fs;
use crate::lang::t;
use crate::stage::{self, Person, Room};
use crate::themes::metro::kit;
use crate::themes::{common, ThemeInfo};
use crate::tf;
use crate::views::ins;
use crate::views::voice::MAX_VOLUME;

const THEME: &str = "tabletop";

pub fn info() -> ThemeInfo {
    ThemeInfo {
        id: "tabletop",
        name: "Tabletop",
        blurb: "Nodes are card decks on a desk; people are name tiles you move closer or further; messages are notes.",
        accepts_skins: false,
        tune,
        narrow: true,
        stage: stage_el,
    }
}

fn rgb(hex: u32) -> Color {
    Color::rgba8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 255)
}

/// The desk's colours.
pub mod wood {
    use super::rgb;
    use remedy_ui::core::Color;
    pub fn desk() -> Color {
        rgb(0x2a1a10)
    }
    pub fn grain() -> Color {
        rgb(0x3b2516)
    }
    pub fn lamp() -> Color {
        rgb(0xffd79a)
    }
    pub fn brass() -> Color {
        rgb(0xc8913a)
    }
    pub fn felt() -> Color {
        rgb(0x16212d)
    }
    pub fn teal() -> Color {
        rgb(0x22695e)
    }
    pub fn paper() -> Color {
        rgb(0xf3ecdc)
    }
    pub fn ink() -> Color {
        rgb(0x2a2118)
    }
    pub fn plate() -> Color {
        rgb(0xeee6d4)
    }
    pub fn notes() -> [Color; 4] {
        [rgb(0xf3ecdc), rgb(0xf6e7a1), rgb(0xd9e8f2), rgb(0xf2d6d2)]
    }
}

/// Walnut and brass under a warm lamp; notes in the hand-printed face.
fn tune(t: &mut Theme) {
    let c = &mut t.colors;
    c.bg = wood::desk();
    c.panel = wood::felt();
    c.card = rgb(0x35241a);
    c.text = rgb(0xf4ead8);
    c.muted = rgb(0xd8c8ae);
    c.accent = wood::teal();
    c.on_accent = rgb(0xf7f2e8);
    c.danger = rgb(0xe8735f);
    c.warn = rgb(0xe8b85a);
    c.ok = rgb(0x7fcf86);
    c.line = Some(rgb(0x5c4430));
    c.custom.insert("speaking".into(), wood::lamp());
    c.custom.insert("rail".into(), rgb(0x21150d));
    c.custom.insert("raised".into(), rgb(0x402c1f));
    let hand = crate::fonts::family_of("AhmiPrint").unwrap_or_else(|| "AhmiPrint".into());
    t.mono_families = vec![hand, "Remedy Sans UI".into()];
    t.radii.small = t.radii.small.max(5.0);
    t.radii.medium = t.radii.medium.max(8.0);
}

fn stage_el(ui: &Ui, fs: &Fs, win: &Window) -> El {
    let width = fs.width;
    let wide = Memo::new(move || width.get() >= 960.0);
    let holder = w::column(ui).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0));
    let (u, f, wn) = (ui.clone(), fs.clone(), win.clone());
    kit::rebuild(holder, wide, move |wide| vec![desk_el(&u, &f, &wn, *wide)])
}

fn desk_el(ui: &Ui, fs: &Fs, win: &Window, wide: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let full = Signal::new(false);
    let head = header(ui, fs, full, wide);
    let (u1, f1) = (ui.clone(), fs.clone());
    let chat = show(ui, move || full.get(), move || {
        w::column(&u1)
            .grow(1.0)
            .fill_width()
            .layout(|l| l.min_height = Length::Px(0.0))
            .child(stage::trust_strip(&u1, &f1))
            .child(stage::chat(&u1, &f1).grow(1.0))
    })
    .el()
    .grow(1.0)
    .fill_width()
    .layout(|l| l.min_height = Length::Px(0.0));
    let (u2, f2) = (ui.clone(), fs.clone());
    let body = show(ui, move || !full.get(), move || {
        if wide {
            let nodes = crate::views::Sidebar::Nodes;
            let side = w::column(&u2).width(196.0)
                .layout(|l| { l.shrink = 0.0; l.min_height = Length::Px(0.0); })
                .child(w::row(&u2).justify(Justify::End).child(nodes.move_button(&u2, &f2)))
                .child(decks(&u2, &f2, false).grow(1.0));
            let content = w::row(&u2).grow(1.0).align(Align::Stretch).gap(unit * 4.0)
                .layout(|l| l.min_width = Length::Px(0.0))
                .child(w::column(&u2).grow(1.0).gap(unit * 2.0).layout(|l| l.min_width = Length::Px(0.0)).child(table(&u2, &f2, false).grow(1.0)).child(envelope(&u2, &f2)))
                .child(notes(&u2, &f2).width(340.0).layout(|l| l.shrink = 0.0));
            let row = w::row(&u2).grow(1.0).fill_width().align(Align::Stretch).gap(unit * 4.0)
                .padding(ins(0.0, unit * 4.0, unit * 2.0, unit * 4.0))
                .layout(|l| l.min_height = Length::Px(0.0))
                .child(side).child(content);
            nodes.layout(&f2, row)
        } else {
            w::scroll(&u2).grow(1.0).fill_width().child(
                w::column(&u2)
                    .fill_width()
                    .gap(unit * 3.0)
                    .padding(ins(0.0, unit * 3.0, unit * 3.0, unit * 3.0))
                    .child(decks(&u2, &f2, true))
                    .child(table(&u2, &f2, true).height(340.0))
                    .child(envelope(&u2, &f2))
                    .child(notes(&u2, &f2)),
            )
        }
    })
    .el()
    .grow(1.0)
    .fill_width()
    .layout(|l| l.min_height = Length::Px(0.0));
    w::column(ui)
        .grow(1.0)
        .fill_width()
        .layout(|l| l.min_height = Length::Px(0.0))
        .style(StylePatch::new().background(wood::desk()))
        .paint(desk_art)
        .child(head)
        .child(stage::share_stage(ui, fs, win))
        .child(chat)
        .child(body)
        .child(bar(ui, fs, full, wide))
}

/// The walnut desk: planks with their grain and knots, the lamp's pool of light falling off
/// to dark corners, and the brass lamp itself at the top. Drawn once per size.
fn desk_art(cx: &mut PaintCx<'_>) {
    let size = cx.size;
    let key = 0x6465_736b_0000 ^ ((size.width as u64) << 16) ^ ((size.height as u64) << 36);
    cx.cached(key, |cx| {
        let full = Rect::new(0.0, 0.0, size.width, size.height);
        if kit::draw_slot(cx, THEME, "desk", full) {
            lamp(cx, size);
            return;
        }
        cx.list.fill_rect(full, Brush::Solid(wood::desk()));
        // Planks across the desk, each a little different in tone, with grain lines that
        // wander and the odd knot.
        let plank = 92.0;
        let mut y = -20.0;
        let mut i = 0u32;
        while y < size.height {
            let tone = wood::grain().mix_oklab(wood::desk(), 0.5 + kit::jitter(40, i) * 0.35);
            let r = Rect::new(0.0, y, size.width, y + plank);
            cx.list.fill_rect(r, kit::vgrad(r, tone.mix_oklab(Color::WHITE, 0.03), tone.mix_oklab(Color::BLACK, 0.08)));
            for g in 0..14 {
                let gy = y + 4.0 + g as f32 * (plank - 8.0) / 14.0 + kit::jitter(i * 31 + g, 1) * 2.0;
                let mut p = Path::new();
                let amp = 1.5 + kit::jitter(i * 31 + g, 2).abs() * 3.0;
                let ph = kit::jitter(i * 31 + g, 3) * 6.0;
                let steps = (size.width / 40.0).ceil() as u32;
                for s in 0..=steps {
                    let x = s as f32 * 40.0;
                    let yy = gy + (x / 260.0 + ph).sin() * amp + (x / 77.0 + ph * 2.0).sin() * amp * 0.3;
                    if s == 0 { p.move_to(Point::new(x, yy)) } else { p.line_to(Point::new(x, yy)) };
                }
                let dark = kit::jitter(i * 31 + g, 4) > -0.2;
                kit::ink(cx, p, 0.8 + kit::jitter(i * 31 + g, 5).abs(), if dark { Color::BLACK.with_alpha(0.13) } else { wood::lamp().with_alpha(0.045) });
            }
            if kit::jitter(i, 9) > 0.3 {
                let k = Point::new((kit::jitter(i, 10) * 0.5 + 0.5) * size.width, y + plank * 0.5);
                for (j, rr) in [9.0f32, 6.0, 3.0].iter().enumerate() {
                    kit::ink(cx, kit::hand_circle(k, rr * 1.8, *rr, i + j as u32, 0.6), 1.0, Color::BLACK.with_alpha(0.18));
                }
            }
            cx.list.fill_rect(Rect::new(0.0, y + plank - 1.5, size.width, y + plank), Brush::Solid(Color::BLACK.with_alpha(0.35)));
            y += plank;
            i += 1;
        }
        // Lamplight: a warm pool under the lamp, falling off to the corners.
        let c = Point::new(size.width * 0.5, 30.0);
        let reach = size.width.max(size.height) * 0.75;
        cx.list.fill_rect(full, Brush::Radial { center: c, radius: reach, stops: vec![Stop { offset: 0.0, color: wood::lamp().with_alpha(0.30) }, Stop { offset: 0.35, color: wood::lamp().with_alpha(0.10) }, Stop { offset: 1.0, color: Color::BLACK.with_alpha(0.0) }] });
        cx.list.fill_rect(full, Brush::Radial { center: Point::new(size.width * 0.5, size.height * 0.45), radius: reach * 1.05, stops: vec![Stop { offset: 0.55, color: Color::BLACK.with_alpha(0.0) }, Stop { offset: 1.0, color: Color::BLACK.with_alpha(0.55) }] });
        lamp(cx, size);
    });
}

/// The brass desk lamp hanging into the top of the view.
fn lamp(cx: &mut PaintCx<'_>, size: Size) {
    // A phone's header has the space's name across the top: only the lamp's light falls
    // there, not the lamp.
    if size.width < 720.0 {
        return;
    }
    let c = Point::new(size.width * 0.5, -6.0);
    if kit::draw_slot(cx, THEME, "lamp", Rect::new(c.x - 90.0, -40.0, c.x + 90.0, 70.0)) {
        return;
    }
    let shade = Rect::new(c.x - 78.0, c.y - 30.0, c.x + 78.0, c.y + 52.0);
    kit::shadow(cx, shade, 40.0, Vec2::new(0.0, 6.0), 14.0, Color::BLACK.with_alpha(0.5));
    cx.list.fill_rounded(shade, CornerRadii::all(40.0), kit::vgrad(shade, rgb(0x5a3b1c), rgb(0x2a1a0c)));
    // The rim, brass, catching the light.
    let rim = Rect::new(c.x - 80.0, c.y + 40.0, c.x + 80.0, c.y + 54.0);
    cx.list.fill_rounded(rim, CornerRadii::all(7.0), Brush::Linear { start: Point::new(rim.min.x, 0.0), end: Point::new(rim.max.x, 0.0), stops: vec![Stop { offset: 0.0, color: rgb(0x7a5420) }, Stop { offset: 0.45, color: rgb(0xf0c879) }, Stop { offset: 1.0, color: rgb(0x6d4a1c) }] });
    // The glowing bulb under the rim.
    let bulb = Point::new(c.x, c.y + 54.0);
    cx.list.fill_rect(Rect::new(bulb.x - 120.0, bulb.y - 30.0, bulb.x + 120.0, bulb.y + 60.0), kit::glow(bulb, 110.0, wood::lamp().with_alpha(0.55)));
    let glass = Rect::new(bulb.x - 60.0, bulb.y - 4.0, bulb.x + 60.0, bulb.y + 10.0);
    cx.list.fill_rounded(glass, CornerRadii::all(7.0), kit::vgrad(glass, rgb(0xfff6e0), wood::lamp()));
}

/// The space's name in a brass plate's letters, with Theme, Settings and Leave.
fn header(ui: &Ui, fs: &Fs, full: Signal<bool>, wide: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let now = stage::now(fs);
    let title = w::text(ui, move || now.with(|n| n.as_ref().map(|n| n.title.clone()).unwrap_or_default()))
        .nowrap()
        .truncate()
        .semantics(Semantics::new(Role::Heading(1)))
        .style(StylePatch::new().text_size(28.0).weight(700.0).foreground(rgb(0xf6ecd9)));
    let sub = w::text(ui, move || now.with(|n| n.as_ref().map(|n| n.sub.clone()).unwrap_or_default())).nowrap().truncate().variant("small");
    let words = w::column(ui).gap(0.0).grow(1.0).layout(|l| l.min_width = Length::Px(0.0)).child(title).child(sub);
    let toggle = w::button(ui, move || if full.get() { t("Back to the desk").to_owned() } else { t("All messages").to_owned() }, move || full.update(|v| *v = !*v)).variant("quiet");
    w::tooltip(&toggle, t("The full chat: replies, edits, files and reactions"));
    // The trust strip supplies the theme switch and Invite in both views.
    if !wide {
        // A phone: the buttons go under the name, wrapping as they need.
        let buttons = w::wrap(ui).gap(unit).align(Align::Center).fill_width().child(toggle).child(common::settings_button(ui, fs)).child(common::leave_button(ui, fs));
        return w::column(ui).fill_width().gap(unit).padding(ins(unit * 3.0, unit * 3.0, unit * 2.0, unit * 3.0)).child(words.fill_width()).child(buttons);
    }
    w::row(ui)
        .fill_width()
        .align(Align::Center)
        .gap(unit * 2.0)
        .padding(ins(unit * 3.0, unit * 4.0, unit * 3.0, unit * 5.0))
        .child(words)
        .child(toggle)
        .child(common::settings_button(ui, fs))
        .child(common::leave_button(ui, fs))
}

// ----- Decks -----

/// Cards in a deck for a room this busy: one, and one more per person or unread message,
/// up to nine.
pub fn thickness(r: &Room) -> usize {
    let busy = if r.voice { r.people.len() } else { r.unread as usize };
    (1 + busy).min(9)
}

#[derive(Clone, Debug, PartialEq)]
struct DeckKey(Vec<(u32, String, bool, bool, usize, u32, usize)>, i32);

/// A deck's height on the desk: its full size, or less so that every deck shows without
/// scrolling; a desk too short even for small decks scrolls.
pub fn deck_height(decks: usize, room: f32, gap: f32) -> f32 {
    const FULL: f32 = 112.0;
    const SMALLEST: f32 = 64.0;
    if decks == 0 || room <= 0.0 {
        return FULL;
    }
    ((room - gap * decks.saturating_sub(1) as f32) / decks as f32).floor().clamp(SMALLEST, FULL)
}

fn decks(ui: &Ui, fs: &Fs, phone: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let rooms = stage::rooms(fs);
    // The column's height, so the decks can be sized to fit it.
    let tall = Signal::new(0.0_f32);
    let key = Memo::new(move || DeckKey(rooms.with(|rs| rs.iter().map(|r| (r.id, r.name.clone(), r.voice, r.here, r.people.len(), r.unread, thickness(r))).collect()), tall.get() as i32));
    let list = if phone { w::row(ui).gap(unit * 3.0).padding(ins(unit, 0.0, unit * 2.0, 0.0)) } else { w::column(ui).gap(unit * 3.0).padding(ins(unit, unit * 2.0, unit * 2.0, 0.0)) };
    let (u, f) = (ui.clone(), fs.clone());
    let list = kit::rebuild(list, key, move |k| {
        let ht = if phone { 92.0 } else { deck_height(k.0.len(), k.1 as f32 - unit * 3.0, unit * 3.0) };
        k.0.iter().enumerate().map(|(i, r)| deck(&u, &f, i, r, phone, ht)).collect()
    });
    let group = Semantics::new(Role::Group).label(t("Nodes").to_owned());
    if phone {
        w::scroll(ui).fill_width().scroll_x().child(list).semantics(group).layout(|l| l.shrink = 0.0)
    } else {
        w::scroll(ui).width(196.0).layout(|l| l.shrink = 0.0).child(list).semantics(group).on_resize(move |s| {
            if tall.is_alive() {
                tall.set(s.height);
            }
        })
    }
}

/// The back of a card for a room: navy for voice, charcoal for text, then the next tones.
fn back_color(voice: bool, i: usize) -> Color {
    let voice_backs = [rgb(0x1e2f63), rgb(0x2b2350), rgb(0x173f45)];
    let text_backs = [rgb(0x26292d), rgb(0x3a2a1f), rgb(0x2e3324)];
    if voice { voice_backs[i % 3] } else { text_backs[i % 3] }
}

fn deck(ui: &Ui, fs: &Fs, i: usize, r: &(u32, String, bool, bool, usize, u32, usize), phone: bool, ht: f32) -> El {
    let (id, name, voice, here, count, unread, cards) = (r.0, r.1.clone(), r.2, r.3, r.4, r.5, r.6);
    let back = back_color(voice, i);
    let label = match (voice, here) {
        (true, true) => tf!("{}, voice, {} in it, dealt in", name, count),
        (true, false) if count > 0 => tf!("{}, voice, {} in it", name, count),
        (true, false) => tf!("{}, voice", name),
        (false, _) if unread > 0 => tf!("{}, {} unread", name, unread),
        (false, true) => tf!("{}, open", name),
        _ => name.clone(),
    };
    let wd = if phone { 112.0 } else { 164.0 };
    let words = w::text(ui, name.clone())
        .truncate()
        .style(StylePatch::new().foreground(rgb(0xf4eee2)).weight(700.0).text_size(if phone { 14.0 } else { 17.0 }).background(back))
        .layout(|l| l.max_width = Length::Px(wd - 34.0));
    let f = fs.clone();
    let el = ui.el("button")
        .column()
        .align(Align::Center)
        .justify(remedy_ui::layout::Justify::Center)
        .width(wd)
        .height(ht)
        .layout(|l| l.shrink = 0.0)
        .style(StylePatch::new().padding(ins(0.0, 14.0, 10.0, 6.0)))
        .child(words)
        .on_click(move || {
            if voice {
                stage::join_voice(&f, id);
            } else {
                stage::open_text(&f, id);
            }
        })
        .semantics(Semantics::new(Role::Button).label(label).checked(here).action(Action::Click))
        .paint(move |cx| deck_art(cx, back, cards, here, voice, count, unread, id));
    stage::node_context(fs, el, id)
}

/// A deck: as many card edges under the top card as the room is busy, the top card's back
/// with its border and pattern, lifted and lit when you are dealt in.
#[allow(clippy::too_many_arguments)]
fn deck_art(cx: &mut PaintCx<'_>, back: Color, cards: usize, here: bool, voice: bool, count: usize, unread: u32, id: u32) {
    let (wd, ht) = (cx.size.width, cx.size.height);
    let hot = cx.states.contains(States::HOVER) || cx.states.contains(States::PRESSED);
    let lift = if here { 4.0 } else if hot { 2.0 } else { 0.0 };
    let top = Rect::new(6.0, 4.0 - lift, wd - 14.0, ht - 10.0 - lift);
    let edge = 2.0;
    // The stack under the top card, card by card toward the bottom right.
    for k in (1..cards).rev() {
        let o = k as f32 * edge;
        let r = Rect::new(top.min.x + o, top.min.y + o, top.max.x + o, top.max.y + o);
        if k == cards - 1 {
            kit::shadow(cx, r, 7.0, Vec2::new(3.0, 5.0 + lift), 10.0 + lift * 2.0, Color::BLACK.with_alpha(0.55));
        }
        cx.list.fill_rounded(r, CornerRadii::all(7.0), Brush::Solid(rgb(0xe9e1cf).mix_oklab(Color::BLACK, 0.05 * (k % 2) as f32)));
        cx.list.border(r, CornerRadii::all(7.0), 0.8, Color::BLACK.with_alpha(0.25));
    }
    if cards == 1 {
        kit::shadow(cx, top, 7.0, Vec2::new(2.0, 4.0 + lift), 8.0 + lift * 2.0, Color::BLACK.with_alpha(0.5));
    }
    if here {
        // Dealt in: the next card slides out from under the top one.
        let dealt = Rect::new(top.min.x + 18.0, top.min.y + 8.0, top.max.x + 10.0, top.max.y + 6.0);
        cx.list.fill_rounded(dealt, CornerRadii::all(7.0), Brush::Solid(wood::plate()));
        cx.list.border(dealt, CornerRadii::all(7.0), 1.0, Color::BLACK.with_alpha(0.3));
        kit::fill(cx, Path::circle(Point::new((top.min.x + top.max.x) / 2.0, (top.min.y + top.max.y) / 2.0), (wd + ht) * 0.45), kit::glow(Point::new((top.min.x + top.max.x) / 2.0, (top.min.y + top.max.y) / 2.0), (wd + ht) * 0.45, wood::lamp().with_alpha(0.22)));
    }
    if !kit::draw_slot(cx, THEME, if voice { "card_voice" } else { "card_text" }, top) {
        // The white border of a playing card's back, the coloured field and its pattern.
        cx.list.fill_rounded(top, CornerRadii::all(7.0), Brush::Solid(rgb(0xf1ead9)));
        let field = Rect::new(top.min.x + 5.0, top.min.y + 5.0, top.max.x - 5.0, top.max.y - 5.0);
        cx.list.fill_rounded(field, CornerRadii::all(4.0), kit::vgrad(field, back.mix_oklab(Color::WHITE, 0.1), back.mix_oklab(Color::BLACK, 0.18)));
        cx.list.push_clip(field, CornerRadii::all(4.0));
        let pat = back.mix_oklab(Color::WHITE, 0.14);
        let step = 9.0;
        let mut x = field.min.x - field.height();
        while x < field.max.x {
            let mut a = Path::new();
            a.move_to(Point::new(x, field.max.y));
            a.line_to(Point::new(x + field.height(), field.min.y));
            kit::ink(cx, a.clone(), 0.8, pat);
            let mut b = Path::new();
            b.move_to(Point::new(x, field.min.y));
            b.line_to(Point::new(x + field.height(), field.max.y));
            kit::ink(cx, b, 0.8, pat);
            x += step;
        }
        cx.list.pop_clip();
        let inner = Rect::new(field.min.x + 3.0, field.min.y + 3.0, field.max.x - 3.0, field.max.y - 3.0);
        cx.list.border(inner, CornerRadii::all(3.0), 1.0, pat.mix_oklab(Color::WHITE, 0.2));
    }
    if here || hot {
        cx.list.border(Rect::new(top.min.x - 1.5, top.min.y - 1.5, top.max.x + 1.5, top.max.y + 1.5), CornerRadii::all(8.5), if here { 2.5 } else { 1.5 }, wood::brass().mix_oklab(Color::WHITE, 0.2));
    }
    // A brass token with the count: round for people, square for unread.
    let n = if voice { count as u32 } else { unread };
    if n > 0 {
        let c = Point::new(top.max.x - 2.0, top.min.y + 2.0);
        let r = Rect::new(c.x - 11.0, c.y - 11.0, c.x + 11.0, c.y + 11.0);
        let radii = CornerRadii::all(if voice { 11.0 } else { 4.0 });
        kit::shadow(cx, r, 11.0, Vec2::new(1.0, 2.0), 3.0, Color::BLACK.with_alpha(0.5));
        cx.list.fill_rounded(r, radii, Brush::Radial { center: Point::new(c.x - 4.0, c.y - 4.0), radius: 18.0, stops: vec![Stop { offset: 0.0, color: rgb(0xf6d58e) }, Stop { offset: 1.0, color: rgb(0x9a6a24) }] });
        let p = TextPaint { size: 11.0, weight: 700.0, color: rgb(0x2a1a08), mono: false };
        cx.text(&n.min(99).to_string(), c, Vec2::new(0.5, 0.5), p);
    }
    let _ = id;
}

// ----- The table -----

/// The nearest and furthest a tile sits from yours, as fractions of the table's reach.
const NEAR: f32 = 0.30;
const FAR: f32 = 1.0;
/// A crowded table's tile: the picture over its name plate, this wide.
const PLATE_SMALL: f32 = 92.0;
/// Most tiles on the table; past it the last says how many more.
pub const MAX_TILES: usize = 16;

/// The nearest ring on a crowded table: the tiles keep further out, where there is room
/// for them all side by side.
const NEAR_CROWDED: f32 = 0.55;
/// More people than this and the table is crowded: small tiles, names under the pictures.
const CROWD: usize = 8;

/// How far from yours a tile at `volume` sits, as a fraction of the reach.
pub fn distance_for(volume: f32) -> f32 {
    distance_in(volume, NEAR)
}

/// The volume for a tile `d` (a fraction of the reach) from yours.
pub fn volume_for(d: f32) -> f32 {
    volume_in(d, NEAR)
}

fn distance_in(volume: f32, near: f32) -> f32 {
    FAR - (volume / MAX_VOLUME).clamp(0.0, 1.0) * (FAR - near)
}

fn volume_in(d: f32, near: f32) -> f32 {
    ((FAR - d) / (FAR - near)).clamp(0.0, 1.0) * MAX_VOLUME
}

/// Where the `i`th of `slots` tiles sits round yours. Up to four sit on the diagonals, as
/// in the picture (one above and below the other), so the name plates beside them never
/// run into yours; more go evenly round, starting at the top.
fn slot_angle(i: usize, slots: usize) -> f32 {
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, TAU};
    match (slots, i) {
        (1, _) => FRAC_PI_4,
        (2, 0) => -FRAC_PI_4,
        (2, _) => 3.0 * FRAC_PI_4,
        (3, i) => [-FRAC_PI_4, FRAC_PI_4, 3.0 * FRAC_PI_4][i.min(2)],
        (4, i) => [-3.0 * FRAC_PI_4, -FRAC_PI_4, FRAC_PI_4, 3.0 * FRAC_PI_4][i.min(3)],
        _ => TAU * (i as f32 + 0.5) / slots as f32 - FRAC_PI_2,
    }
}

/// Whether `others` tiles at full size would run their name plates into each other on a
/// table of `size`: from three, two sit at the same height (the lower diagonals), and the
/// left one's plate reaches toward the right one. Then the table seats them small, the
/// names under the pictures, as for a crowd.
fn cramped(size: Size, others: usize) -> bool {
    if others < 3 || size.width <= 0.0 {
        return false;
    }
    let apart = 2.0 * reach(size, false).width * distance_in(1.0, NEAR) * std::f32::consts::FRAC_1_SQRT_2;
    apart < 52.0 + 178.0 + 8.0
}

/// How many tiles fit round the table side by side, more included: the ring at the
/// default volume, in tile widths.
fn seats(size: Size) -> usize {
    let r = reach(size, true);
    let d = distance_in(1.0, NEAR_CROWDED);
    let (a, b) = (r.width * d, r.height * d);
    let around = std::f32::consts::TAU * ((a * a + b * b) / 2.0).sqrt();
    ((around / 96.0) as usize).clamp(4, MAX_TILES)
}

#[derive(Clone, Debug, PartialEq)]
struct TableKey {
    people: Vec<(u32, String, String, bool)>,
    size: (i32, i32),
}

/// The table's reach: how far from the middle the furthest tile's picture sits, leaving
/// room for its name plate (beside it, or under it on a crowded table).
fn reach(size: Size, crowded: bool) -> Size {
    if crowded {
        Size::new((size.width / 2.0 - 50.0).max(60.0), (size.height / 2.0 - 40.0).max(50.0))
    } else {
        Size::new((size.width / 2.0 - 110.0).max(70.0), (size.height / 2.0 - 34.0).max(60.0))
    }
}

/// The table: you in the middle, the others round you at the distance their volume sets.
fn table(ui: &Ui, fs: &Fs, phone: bool) -> El {
    let (people, now) = (stage::people(fs), stage::now(fs));
    let size = Signal::new(Size::new(0.0, 0.0));
    let crowded = Memo::new(move || {
        let room = now.with(|n| n.as_ref().and_then(|n| n.voice_room));
        let others = people.with(|ps| kit::in_my_room(ps, room).iter().filter(|p| !p.you).count());
        phone || others > CROWD || cramped(size.get(), others)
    });
    let felt = w::canvas(ui, move |cx| {
        let s = cx.size;
        let c = Point::new(s.width / 2.0, s.height / 2.0);
        let crowd = crowded.get();
        let r = reach(s, crowd);
        let near = if crowd { NEAR_CROWDED } else { NEAR };
        // Faint chalk rings: closer is louder.
        for (k, f) in [near, distance_in(1.0, near), FAR].iter().enumerate() {
            let ring = kit::hand_circle(c, r.width * f, r.height * f, 50 + k as u32, 1.0);
            kit::dashed(cx, ring, 1.0, vec![3.0, 6.0], wood::lamp().with_alpha(0.12));
        }
        let in_voice = now.with(|n| n.as_ref().is_some_and(|n| n.voice_room.is_some()));
        let p = TextPaint { size: 13.0, weight: 400.0, color: rgb(0xe9dcc4), mono: true };
        if in_voice {
            cx.text(t("closer is louder"), Point::new(c.x, s.height - 12.0), Vec2::new(0.5, 1.0), p);
        } else {
            cx.text(t("Press a deck to be dealt into a voice node"), c, Vec2::new(0.5, 0.5), p);
        }
    })
    .fill_width()
    .grow(1.0)
    .on_resize(move |s| {
        if size.is_alive() {
            size.set(s);
        }
    })
    .semantics(Semantics::new(Role::Image).label(t("The table").to_owned()));
    let key = Memo::new(move || {
        let room = now.with(|n| n.as_ref().and_then(|n| n.voice_room));
        let s = size.get();
        TableKey { people: people.with(|ps| kit::in_my_room(ps, room).iter().map(|p| (p.leaf, kit::name_of(p), p.fp.clone(), p.you)).collect()), size: (s.width as i32, s.height as i32) }
    });
    let tiles = ui.el("tiles").layout(|l| {
        l.position = Position::Absolute;
        l.inset = Insets::ZERO;
    });
    let (u, f) = (ui.clone(), fs.clone());
    let tiles = kit::rebuild(tiles, key, move |k| {
        let size = Size::new(k.size.0 as f32, k.size.1 as f32);
        if size.width <= 0.0 || k.people.is_empty() {
            return Vec::new();
        }
        let others: Vec<_> = k.people.iter().filter(|p| !p.3).collect();
        let n = others.len();
        let small = phone || n > CROWD || cramped(size, n);
        let room = if small { seats(size) } else { MAX_TILES };
        let shown = if n > room { room - 1 } else { n };
        let slots = (shown + usize::from(n > shown)).max(1);
        let mut out = Vec::new();
        for p in k.people.iter().filter(|p| p.3) {
            out.push(tile(&u, &f, people, p.0, &p.1, &p.2, true, 0.0, size, small));
        }
        for (i, p) in others.iter().take(shown).enumerate() {
            out.push(tile(&u, &f, people, p.0, &p.1, &p.2, false, slot_angle(i, slots), size, small));
        }
        if n > shown {
            let angle = slot_angle(shown, slots);
            let r = reach(size, small);
            let c = Point::new(size.width / 2.0 + r.width * angle.cos(), size.height / 2.0 + r.height * angle.sin());
            let more = tf!("{} more", n - shown);
            let el = w::text(&u, format!("+{}", n - shown))
                .style(StylePatch::new().background(wood::plate()).foreground(wood::ink()).weight(700.0).radius(5.0).padding(ins(4.0, 8.0, 4.0, 8.0)))
                .semantics(Semantics::new(Role::Image).label(more));
            out.push(w::place_at(el, Point::new(c.x - 18.0, c.y - 12.0)));
        }
        out
    });
    ui.el("table").fill_width().layout(|l| l.min_height = Length::Px(0.0)).child(felt).child(tiles)
}

/// One person's tile: their picture on a raised tile and their name on a cream plate. It
/// sits at `angle` round yours, as far out as their volume for you says; dragging it moves
/// it and sets the volume from the new distance.
#[allow(clippy::too_many_arguments)]
fn tile(ui: &Ui, fs: &Fs, people: Memo<Vec<Person>>, leaf: u32, name: &str, fp: &str, you: bool, angle: f32, area: Size, small: bool) -> El {
    let one = kit::person(people, leaf);
    let side = if small { 38.0 } else { 52.0 };
    let pic = stage::avatar(ui, fs, fp, name, side - 10.0).style(StylePatch::new().radius(5.0));
    let face = ui
        .el("tile_face")
        .width(side)
        .height(side)
        .row()
        .align(Align::Center)
        .justify(remedy_ui::layout::Justify::Center)
        .layout(|l| l.shrink = 0.0)
        .child(pic)
        .paint(move |cx| {
            let p = one.get();
            let (speaking, level) = p.as_ref().map_or((false, 0.0), |p| (p.speaking, p.level));
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            if speaking {
                let c = Point::new(cx.size.width / 2.0, cx.size.height / 2.0);
                let g = side * (0.95 + level * 0.35);
                kit::fill(cx, Path::circle(c, g), kit::glow(c, g, wood::lamp().with_alpha(0.65)));
            }
            if !kit::draw_nine(cx, THEME, if speaking { "tile_lit" } else { "tile" }, 12, 8.0, r) {
                kit::shadow(cx, r, 7.0, Vec2::new(2.0, 4.0), 6.0, Color::BLACK.with_alpha(0.55));
                cx.list.fill_rounded(r, CornerRadii::all(7.0), kit::vgrad(r, rgb(0x4a3a2c), rgb(0x241910)));
                cx.list.border(r, CornerRadii::all(7.0), if speaking { 2.5 } else { 1.0 }, if speaking { wood::lamp() } else { Color::BLACK.with_alpha(0.6) });
                cx.list.fill_rect(Rect::new(4.0, 1.5, cx.size.width - 4.0, 2.5), Brush::Solid(Color::WHITE.with_alpha(0.12)));
            }
        });
    let note = Memo::new(move || {
        one.with(|p| match p {
            Some(p) if p.muted => t("mic off").to_owned(),
            Some(p) if p.muted_for_me => t("muted for you").to_owned(),
            Some(p) if !p.you && (p.volume - 1.0).abs() > 0.005 => format!("{}%", (p.volume * 100.0).round()),
            _ => String::new(),
        })
    });
    let name_el = w::text(ui, name.to_owned()).nowrap().truncate().style(StylePatch::new().foreground(wood::ink()).weight(700.0).text_size(if small { 11.0 } else { 14.0 })).layout(move |l| l.max_width = Length::Px(if small { PLATE_SMALL - 12.0 } else { 150.0 }));
    let note_el = show(ui, move || note.with(|n| !n.is_empty()), {
        let u = ui.clone();
        move || w::text(&u, move || note.get()).nowrap().style(StylePatch::new().foreground(rgb(0x7a2a1a)).text_size(11.0))
    })
    .el();
    // The plate: cream with a bevel, and sound bars while they talk (shape, not only light),
    // in room kept clear at its end so they never sit on the name.
    let plate = w::column(ui)
        .gap(0.0)
        .align(Align::Center)
        .padding(if small { ins(2.0, 6.0, 2.0, 6.0) } else { ins(4.0, 22.0, 4.0, 10.0) })
        .style(StylePatch::new().background(wood::plate()).radius(4.0))
        .child(name_el)
        .child(note_el)
        .paint(move |cx| {
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            kit::shadow(cx, r, 4.0, Vec2::new(1.0, 3.0), 5.0, Color::BLACK.with_alpha(0.5));
            cx.list.fill_rounded(r, CornerRadii::all(4.0), kit::vgrad(r, rgb(0xf7f1e4), rgb(0xe2d7c1)));
            cx.list.border(r, CornerRadii::all(4.0), 1.0, rgb(0xb7a789));
            if one.with(|p| p.as_ref().is_some_and(|p| p.speaking)) {
                let lv = one.with(|p| p.as_ref().map_or(0.0, |p| p.level));
                for i in 0..3 {
                    let h = 3.0 + (lv * 9.0) * (1.0 - i as f32 * 0.25);
                    let x = cx.size.width - 7.0 - i as f32 * 4.0;
                    cx.list.fill_rect(Rect::new(x, cx.size.height / 2.0 - h / 2.0, x + 2.0, cx.size.height / 2.0 + h / 2.0), Brush::Solid(wood::teal()));
                }
            }
        });
    // Beside the picture, as in the picture; under it on a crowded table, where the ring
    // has no room for plates side by side.
    let el = if small {
        ui.el("tile").column().align(Align::Center).gap(3.0).width(PLATE_SMALL).child(face).child(plate.layout(|l| l.max_width = Length::Px(PLATE_SMALL)))
    } else {
        ui.el("tile").row().align(Align::Center).gap(6.0).child(face).child(plate)
    };
    let e2 = el.clone();
    let mut el = el.bind(move || e2.state(States::CHECKED, one.with(|p| p.as_ref().is_some_and(|p| p.speaking))));
    let c = Point::new(area.width / 2.0, area.height / 2.0);
    let r = reach(area, small);
    let near = if small { NEAR_CROWDED } else { NEAR };
    // Where the tile's picture centres: a point at `angle`, as far as its volume says, or
    // where the pointer left it while being dragged.
    let dragged: Signal<Option<Point>> = Signal::new(None);
    let at = Memo::new(move || {
        if you {
            return c;
        }
        if let Some(p) = dragged.get() {
            return p;
        }
        let d = distance_in(one.with(|p| p.as_ref().map_or(1.0, |p| p.volume)), near);
        Point::new(c.x + r.width * d * angle.cos(), c.y + r.height * d * angle.sin())
    });
    let e3 = el.clone();
    el = el.bind(move || {
        let p = at.get();
        // The whole tile stays on the table, its plate included.
        let (w, h, left) = if small { (PLATE_SMALL, side + 24.0, PLATE_SMALL / 2.0) } else { (side + 178.0, side, side / 2.0) };
        let start = (p.x - left).min(area.width - w - 4.0).max(4.0);
        let top = (p.y - side / 2.0).min(area.height - h - 4.0).max(4.0);
        let _ = e3.clone().layout(move |l| {
            l.position = Position::Absolute;
            l.inset = Insets { top, start, end: remedy_ui::layout::AUTO, bottom: remedy_ui::layout::AUTO };
        });
    });
    if you {
        return el.semantics(Semantics::new(Role::Image).label(name.to_owned()));
    }
    let volume = move || one.with(|p| p.as_ref().map_or(1.0, |p| p.volume));
    let f = fs.clone();
    let start: Rc<Cell<Option<(Point, Point)>>> = Rc::default();
    let e4 = el.clone();
    let el = el.on_pointer(move |e| {
        match e.phase {
            PointerPhase::Down if !e.buttons.contains(remedy_ui::input::Buttons::PRIMARY) => return false,
            PointerPhase::Down => start.set(Some((e.position, at.get_untracked().unwrap_or(c)))),
            PointerPhase::Move => {
                let Some((p0, a0)) = start.get() else { return false };
                let mut dx = e.position.x - p0.x;
                if e4.is_rtl() {
                    dx = -dx;
                }
                let p = Point::new((a0.x + dx).clamp(0.0, area.width), (a0.y + e.position.y - p0.y).clamp(0.0, area.height));
                dragged.set(Some(p));
                let d = (((p.x - c.x) / r.width).powi(2) + ((p.y - c.y) / r.height).powi(2)).sqrt();
                stage::set_volume(&f, leaf, crate::views::voice::drag_snap(volume_in(d, near)));
            }
            _ => {
                start.set(None);
                dragged.set(None);
            }
        }
        true
    });
    w::tooltip(&el, t("Drag closer to hear them louder, further for quieter (or use the arrow keys)"));
    kit::volume_slider(el.focusable(true).style(StylePatch::new().radius(6.0)), fs, leaf, name.to_owned(), volume, move || one.with(|p| p.as_ref().is_some_and(|p| p.muted_for_me)))
}

// ----- The envelope -----

/// The wax seal on the desk, as in the picture, with FreeSpeak's trust strip beside it
/// (what it says is FreeSpeak's; the seal is only a picture of it).
fn envelope(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let seal = w::canvas(ui, crate::themes::notebook::wax_seal).width(84.0).height(84.0).layout(|l| l.shrink = 0.0).semantics(Semantics::new(Role::Image).label(t("Wax seal").to_owned()));
    let words = w::text(ui, t("sealed end to end")).nowrap().style(StylePatch::new().foreground(wood::lamp()).text_size(15.0)).semantics(Semantics::new(Role::Group).hidden(true));
    w::row(ui)
        .fill_width()
        .align(Align::Center)
        .gap(unit * 3.0)
        .padding(ins(unit, unit * 2.0, unit, 0.0))
        .child(seal)
        .child(w::column(ui).grow(1.0).gap(unit).layout(|l| l.min_width = Length::Px(0.0)).child(words).child(stage::trust_strip(ui, fs)))
}

// ----- Notes -----

/// What a file's name says it is: a picture, shown as a polaroid.
pub fn is_picture(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp"].iter().any(|e| n.ends_with(e))
}

/// The messages as notes on the right of the desk, newest on top.
fn notes(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let lines = stage::lines(fs);
    let list = w::column(ui).fill_width().gap(unit * 4.0).padding(ins(unit * 2.0, unit * 2.0, unit * 4.0, unit * 2.0));
    let (u, f) = (ui.clone(), fs.clone());
    let list = kit::rebuild(list, lines, move |ls| {
        let mut out: Vec<El> = ls.iter().rev().filter_map(|l| note(&u, &f, l)).take(30).collect();
        if out.is_empty() {
            out.push(w::text(&u, t("No notes on the desk yet.")).variant("small"));
        }
        out
    });
    w::scroll(ui).grow(1.0).fill_width().child(list).semantics(Semantics::new(Role::Group).label(t("Notes").to_owned()))
}

fn note(ui: &Ui, fs: &Fs, l: &crate::views::chat::Line) -> Option<El> {
    use crate::views::chat::Line;
    let unit = ui.theme().spacing.unit;
    let (who, words, at) = kit::line_words(l)?;
    let seed = kit::seed_of(&format!("{who}{words}"));
    let picture = matches!(l, Line::File(f) if is_picture(&f.filename)) || matches!(l, Line::Transfer(x) if is_picture(&x.filename));
    let sticker = matches!(l, Line::Text(x) if x.sticker.is_some());
    let paper = if picture { rgb(0xfbfaf6) } else { wood::notes()[(seed % 4) as usize] };
    let head = w::row(ui)
        .fill_width()
        .gap(unit * 2.0)
        .child(w::text(ui, who).nowrap().truncate().grow(1.0).layout(|l| l.min_width = Length::Px(0.0)).style(StylePatch::new().weight(700.0).foreground(wood::ink())))
        .child(w::text(ui, kit::hhmm(at)).nowrap().style(StylePatch::new().foreground(rgb(0x5a4632)).text_size(12.0)));
    let body = match l {
        Line::Text(x) => stage::message(ui, fs, x),
        _ => w::text(ui, words).style(StylePatch::new().foreground(wood::ink())),
    };
    let mut col = w::column(ui).fill_width().gap(unit * 1.5);
    if picture {
        // A polaroid: the dark square of the photo above the name written on the frame.
        let photo = w::canvas(ui, move |cx| {
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            cx.list.fill_rect(r, kit::vgrad(r, rgb(0x3b3430), rgb(0x1c1816)));
            let c = Point::new(cx.size.width * 0.5, cx.size.height * 0.55);
            kit::fill(cx, Path::circle(c, cx.size.height * 0.22), kit::glow(c, cx.size.height * 0.4, wood::lamp().with_alpha(0.35)));
            let mut hill = Path::new();
            hill.move_to(Point::new(0.0, r.max.y));
            hill.quad_to(Point::new(r.max.x * 0.3, r.max.y * 0.55), Point::new(r.max.x * 0.6, r.max.y * 0.8));
            hill.quad_to(Point::new(r.max.x * 0.8, r.max.y * 0.65), Point::new(r.max.x, r.max.y * 0.75));
            hill.line_to(Point::new(r.max.x, r.max.y));
            hill.close();
            kit::fill(cx, hill, Brush::Solid(rgb(0x2c3b2c)));
        })
        .fill_width()
        .height(150.0);
        col = col.child(photo).child(body).child(head);
    } else {
        col = col.child(head).child(body);
    }
    let pad = if picture { ins(10.0, 10.0, 22.0, 10.0) } else { ins(unit * 5.0, unit * 4.0, unit * 4.0, unit * 4.0) };
    let el = col
        .padding(pad)
        .style(if sticker { StylePatch::new().foreground(wood::ink()).mono(true) } else { StylePatch::new().background(paper).foreground(wood::ink()).mono(true) })
        .semantics(Semantics::new(Role::Group).label(tf!("Note from {}", kit::line_words(l).map(|w| w.0).unwrap_or_default())))
        .paint(move |cx| note_art(cx, paper, seed, picture, sticker));
    // Notes are pinned a little off straight: alternate ones sit in from either side.
    Some(el.layout(move |l| if seed.is_multiple_of(2) { l.margin.start = 10.0 } else { l.margin.end = 10.0 }))
}

/// A note's paper: its curled shadow, a strip of tape (or a pin), and faint lines.
fn note_art(cx: &mut PaintCx<'_>, paper: Color, seed: u32, picture: bool, sticker: bool) {
    let (wd, ht) = (cx.size.width, cx.size.height);
    let r = Rect::new(0.0, 0.0, wd, ht);
    if sticker {
        return;
    }
    let slot = if picture { "polaroid" } else { "note" };
    if !kit::draw_nine(cx, THEME, slot, 16, 12.0, r) {
        // The curl: the bottom corners lift, so the shadow is deeper under them.
        kit::shadow(cx, Rect::new(6.0, ht * 0.5, wd - 6.0, ht), 4.0, Vec2::new(0.0, 6.0), 10.0, Color::BLACK.with_alpha(0.55));
        kit::shadow(cx, r, 2.0, Vec2::new(1.0, 2.0), 3.0, Color::BLACK.with_alpha(0.35));
        cx.list.fill_rect(r, kit::vgrad(r, paper.mix_oklab(Color::WHITE, 0.25), paper.mix_oklab(Color::BLACK, 0.04)));
        if !picture {
            let mut y = 44.0;
            while y < ht - 10.0 {
                cx.list.fill_rect(Rect::new(10.0, y, wd - 10.0, y + 1.0), Brush::Solid(rgb(0x7f9fc4).with_alpha(0.18)));
                y += 22.0;
            }
        }
    }
    // Washi tape across the top, a little crooked, with torn ends.
    let tx = wd * 0.5 + kit::jitter(seed, 1) * wd * 0.2;
    let tilt = kit::jitter(seed, 2) * 0.12;
    kit::rotate_about(cx, Point::new(tx, 0.0), tilt);
    let tape = Rect::new(tx - 34.0, -8.0, tx + 34.0, 12.0);
    let hue = [rgb(0xd9c48a), rgb(0xa9c7b8), rgb(0xd7a7a0), rgb(0xb7b0d8)][(seed % 4) as usize];
    let mut tp = Path::new();
    tp.move_to(tape.min);
    let teeth = 6;
    for i in 0..=teeth {
        let x = tape.min.x + (tape.width()) * i as f32 / teeth as f32;
        tp.line_to(Point::new(x, tape.min.y + if i % 2 == 0 { 0.0 } else { 1.8 }));
    }
    for i in 0..=teeth {
        let x = tape.max.x - (tape.width()) * i as f32 / teeth as f32;
        tp.line_to(Point::new(x, tape.max.y - if i % 2 == 0 { 0.0 } else { 1.8 }));
    }
    tp.close();
    kit::fill(cx, tp, Brush::Solid(hue.with_alpha(0.78)));
    cx.list.fill_rect(Rect::new(tape.min.x, tape.min.y + 3.0, tape.max.x, tape.min.y + 5.0), Brush::Solid(Color::WHITE.with_alpha(0.25)));
    cx.list.push(remedy_ui::paint::Item::PopTransform);
}

// ----- The desk bar -----

/// The bar along the bottom: the controls as teal desk buttons, and "write a note".
fn bar(ui: &Ui, fs: &Fs, full: Signal<bool>, wide: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let deco = |b: El| {
        b.style(StylePatch::new().background(wood::teal()).foreground(rgb(0xf7f2e8)).radius(6.0)).paint(|cx| {
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            let on = cx.states.contains(States::CHECKED);
            if kit::draw_nine(cx, THEME, if on { "button_on" } else { "button" }, 10, 8.0, r) {
                return;
            }
            cx.list.fill_rounded(r, CornerRadii::all(6.0), kit::vgrad(r, wood::teal().mix_oklab(Color::WHITE, 0.12), wood::teal().mix_oklab(Color::BLACK, 0.18)));
            cx.list.fill_rect(Rect::new(4.0, 1.0, r.max.x - 4.0, 2.0), Brush::Solid(Color::WHITE.with_alpha(0.2)));
            if cx.states.contains(States::HOVER) {
                cx.list.fill_rounded(r, CornerRadii::all(6.0), Brush::Solid(Color::WHITE.with_alpha(0.08)));
            }
            if cx.states.contains(States::PRESSED) {
                cx.list.fill_rounded(r, CornerRadii::all(6.0), Brush::Solid(Color::BLACK.with_alpha(0.15)));
            }
            // A lamp in the corner: lit (filled) while on, a dark ring while off.
            let c = Point::new(r.max.x - 7.0, 7.0);
            if on {
                kit::fill(cx, Path::circle(c, 6.0), kit::glow(c, 6.0, wood::lamp().with_alpha(0.8)));
                kit::fill(cx, Path::circle(c, 2.5), Brush::Solid(wood::lamp()));
            } else {
                kit::ink(cx, Path::circle(c, 2.5), 1.0, Color::BLACK.with_alpha(0.5));
            }
        })
    };
    let mut controls = w::wrap(ui).gap(unit * 2.0).align(Align::Center);
    for c in kit::voice_controls(ui, fs, &deco) {
        controls = controls.child(c);
    }
    let (u, f) = (ui.clone(), fs.clone());
    let compose = show(ui, move || !full.get(), move || {
        w::row(&u)
            .fill_width()
            .gap(unit * 2.0)
            .align(Align::Center)
            .child(w::text(&u, t("Write a note")).nowrap().style(StylePatch::new().foreground(rgb(0xe9dcc4)).mono(true)))
            .child(stage::composer(&u, &f).grow(1.0))
    })
    .el()
    .grow(1.0)
    .layout(|l| l.min_width = Length::Px(260.0));
    let inner = if wide {
        w::row(ui).fill_width().gap(unit * 4.0).align(Align::Center).child(controls.layout(|l| l.shrink = 1.0)).child(compose)
    } else {
        w::column(ui).fill_width().gap(unit * 2.0).child(controls).child(compose.fill_width())
    };
    w::column(ui)
        .fill_width()
        .padding(ins(unit * 3.0, unit * 4.0, unit * 3.0, unit * 4.0))
        .style(StylePatch::new().background(wood::felt()))
        .semantics(Semantics::new(Role::Toolbar).label(t("Desk").to_owned()))
        .paint(|cx| {
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            if kit::draw_nine(cx, THEME, "bar", 16, 12.0, r) {
                return;
            }
            cx.list.fill_rect(r, kit::vgrad(r, wood::felt().mix_oklab(Color::WHITE, 0.05), wood::felt().mix_oklab(Color::BLACK, 0.2)));
            cx.list.fill_rect(Rect::new(0.0, 0.0, r.max.x, 2.0), Brush::Solid(wood::brass().with_alpha(0.6)));
        })
        .child(inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_and_volume_go_both_ways() {
        for v in [0.0, 0.5, 1.0, 1.5, MAX_VOLUME] {
            assert!((volume_for(distance_for(v)) - v).abs() < 1e-4, "{v}");
        }
        assert!(distance_for(MAX_VOLUME) < distance_for(1.0), "louder is closer");
        assert_eq!(volume_for(5.0), 0.0);
        assert_eq!(volume_for(0.0), MAX_VOLUME);
    }

    #[test]
    fn decks_thicken_with_activity() {
        let r = |voice: bool, people: usize, unread: u32| Room { id: 1, name: "x".into(), voice, private: false, here: false, unread, people: (0..people as u32).collect(), max: 0 };
        assert_eq!(thickness(&r(true, 0, 0)), 1);
        assert_eq!(thickness(&r(true, 3, 0)), 4);
        assert_eq!(thickness(&r(false, 0, 2)), 3);
        assert_eq!(thickness(&r(true, 40, 0)), 9, "capped");
        assert!(is_picture("cat.JPG") && !is_picture("notes.txt"));
    }

    #[test]
    fn the_palette_reads() {
        let mut th = Theme::dark_forest();
        tune(&mut th);
        let c = &th.colors;
        for bg in [c.bg, c.panel, c.card] {
            assert!(c.text.contrast(bg) >= 7.0, "text on {bg:?}");
            assert!(c.muted.contrast(bg) >= 4.5, "muted on {bg:?}");
        }
        for n in wood::notes() {
            assert!(wood::ink().contrast(n) >= 7.0);
        }
        assert!(rgb(0xf7f2e8).contrast(wood::teal()) >= 4.5, "the desk buttons' words");
        assert!(wood::ink().contrast(wood::plate()) >= 7.0);
        assert!(c.on_accent.contrast(c.accent) >= 4.5);
    }
}
