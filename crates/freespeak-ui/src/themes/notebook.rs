//! The Notebook theme (docs/design/themes.md, docs/design/themes/notebook.jpg): the space
//! is a notebook.
//!
//! - Rooms are coloured sticky tabs down the page's edge; turning to a tab opens it (a voice
//!   tab joins). A tab says how many are in its room, or circles its unread count.
//! - The voice room is a hand-drawn circle with the people doodled round it, the room's name
//!   and clock in the middle; scribbles wiggle beside whoever talks. Drag a doodle up or down
//!   (or use the arrow keys) to set how loud that person is for you.
//! - Messages are lines written on the ruled page, with the time in the margin; the composer
//!   is the "write here" box; the controls are inked boxes.
//! - FreeSpeak's own trust strip (encryption, safety number, invite) is on a paper clipped to
//!   the page, pressed under a wax seal. The seal is only a picture: what the strip says is
//!   FreeSpeak's.
//!
//! Its own palette (paper, ink, tab colours) in AhmiPrint, FreeSpeak's hand-printed face.
//! Narrow windows get a phone page: the tabs across the top, then the circle, the lines and
//! the box, one under the other.

use std::cell::Cell;
use std::rc::Rc;

use remedy_ui::a11y::{Action, Role, Semantics};
use remedy_ui::core::{Color, CornerRadii, Point, Rect, Size, Vec2};
use remedy_ui::input::PointerPhase;
use remedy_ui::layout::{Align, Length, Position};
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
use crate::themes::ThemeInfo;
use crate::tf;
use crate::views::ins;

const THEME: &str = "notebook";

pub fn info() -> ThemeInfo {
    ThemeInfo {
        id: "notebook",
        name: "Notebook",
        blurb: "Nodes are tabs in a notebook; the voice node is a doodled circle; messages are written on the page.",
        accepts_skins: false,
        tune,
        narrow: true,
        stage: stage_el,
    }
}

fn rgb(hex: u32) -> Color {
    crate::themes::palette::tint(Color::rgba8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 255))
}

/// The paper, the inks and the desk.
pub mod ink {
    use super::rgb;
    use remedy_ui::core::Color;
    pub fn paper() -> Color {
        rgb(0xf4ecd6)
    }
    pub fn paper_edge() -> Color {
        rgb(0xe6d9b8)
    }
    pub fn navy() -> Color {
        rgb(0x1c2c4c)
    }
    pub fn green() -> Color {
        rgb(0x1f5a43)
    }
    pub fn purple() -> Color {
        rgb(0x52328a)
    }
    pub fn red() -> Color {
        rgb(0xa8242e)
    }
    pub fn rule() -> Color {
        rgb(0x8fb0d8)
    }
    pub fn margin() -> Color {
        rgb(0xd77a7a)
    }
    pub fn desk() -> Color {
        rgb(0x1a2236)
    }
    pub fn cover() -> Color {
        rgb(0x4b2f78)
    }
    pub fn tabs() -> [Color; 6] {
        [rgb(0xf3a3b5), rgb(0x95d8c0), rgb(0xf5d575), rgb(0xcab0ef), rgb(0xa6cbef), rgb(0xf6bb8e)]
    }
}

/// Paper and ink: the notebook's own colours, in the hand-printed face.
fn tune(t: &mut Theme) {
    let c = &mut t.colors;
    c.bg = ink::paper();
    c.panel = rgb(0xece1c3);
    c.card = rgb(0xfaf5e6);
    c.text = ink::navy();
    c.muted = rgb(0x3b4760);
    c.accent = ink::purple();
    c.on_accent = rgb(0xfbf7ec);
    c.danger = ink::red();
    c.warn = rgb(0x7f5200);
    c.ok = ink::green();
    c.line = Some(rgb(0xb4a27a));
    c.custom.insert("speaking".into(), ink::green());
    c.custom.insert("rail".into(), rgb(0xe9dcbc));
    c.custom.insert("raised".into(), rgb(0xefe5ca));
    let hand = crate::fonts::family_of("AhmiPrint").unwrap_or_else(|| "AhmiPrint".into());
    t.font_families = vec![hand.clone(), "Remedy Sans UI".into()];
    t.mono_families = vec![hand, "Remedy Sans UI".into()];
    t.radii.small = 3.0;
    t.radii.medium = 5.0;
    t.type_scale.body = t.type_scale.body.max(14.0);
    t.type_scale.title = t.type_scale.title.max(22.0);
}

fn stage_el(ui: &Ui, fs: &Fs, win: &Window) -> El {
    let width = fs.width;
    let wide = Memo::new(move || width.get() >= 960.0);
    let holder = w::column(ui).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0));
    let (u, f, wn) = (ui.clone(), fs.clone(), win.clone());
    kit::rebuild(holder, wide, move |wide| vec![book(&u, &f, &wn, *wide)])
}

/// The desk, the cover and the open page.
fn book(ui: &Ui, fs: &Fs, win: &Window, wide: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let page = page(ui, fs, win, wide);
    let nodes = crate::views::Sidebar::Nodes;
    let at_end = nodes.at_end(fs);
    let root = if wide {
        let side = w::column(ui).layout(|l| { l.shrink = 0.0; l.min_height = Length::Px(0.0); })
            .child(tabs(ui, fs, false).grow(1.0));
        let row = w::row(ui).padding(ins(unit * 4.0, unit * 4.0, unit * 4.0, unit * 4.0))
            .align(Align::Stretch).child(side).child(page);
        nodes.layout(fs, row)
    } else {
        w::column(ui).padding(ins(unit * 2.0, unit * 2.0, unit * 2.0, unit * 2.0)).child(tabs(ui, fs, true)).child(page)
    };
    root.grow(1.0)
        .fill_width()
        .layout(|l| l.min_height = Length::Px(0.0))
        .style(StylePatch::new().background(ink::desk()))
        .paint(move |cx| desk(cx, wide, at_end.get() != cx.rtl))
}

/// The desk under the book and the book's purple cover peeking round the page.
fn desk(cx: &mut PaintCx<'_>, wide: bool, tabs_on_right: bool) {
    let size = cx.size;
    let key = 0x6e6f_7465_0000 ^ u64::from(wide) ^ (u64::from(tabs_on_right) << 1) ^ ((size.width as u64) << 20) ^ ((size.height as u64) << 40);
    cx.cached(crate::themes::palette::salt() ^ key, |cx| {
        let full = Rect::new(0.0, 0.0, size.width, size.height);
        if kit::draw_slot(cx, THEME, "desk", full) {
            return;
        }
        cx.list.fill_rect(full, kit::glow(Point::new(size.width * 0.45, size.height * 0.4), size.width.max(size.height) * 0.8, rgb(0x283352)));
        // The cover, a little larger than the page, with its cloth weave.
        // Leave room beside the cover for the tabs.
        let (l, t, r) = match (wide, tabs_on_right) {
            (true, false) => (118.0, 8.0, 8.0),
            (true, true) => (8.0, 8.0, 118.0),
            _ => (4.0, 46.0, 8.0),
        };
        let cover = Rect::new(l, t, size.width - r, size.height - 6.0);
        kit::shadow(cx, cover, 14.0, Vec2::new(0.0, 8.0), 24.0, Color::BLACK.with_alpha(0.55));
        cx.list.fill_rounded(cover, CornerRadii::all(14.0), kit::vgrad(cover, ink::cover().mix_oklab(Color::WHITE, 0.08), ink::cover().mix_oklab(Color::BLACK, 0.25)));
        let mut y = cover.min.y + 3.0;
        while y < cover.max.y - 3.0 {
            cx.list.fill_rect(Rect::new(cover.min.x + 6.0, y, cover.max.x - 6.0, y + 1.0), Brush::Solid(Color::WHITE.with_alpha(0.025)));
            y += 4.0;
        }
        // The pages' edges stacked under the open page.
        for i in 0..4 {
            let k = i as f32 * 2.0;
            let r = Rect::new(cover.min.x + 10.0 + k, cover.min.y + 8.0 + k * 0.5, cover.max.x - 10.0 + k * 0.4, cover.max.y - 8.0 + k * 0.3);
            cx.list.fill_rounded(r, CornerRadii::all(6.0), Brush::Solid(ink::paper_edge().mix_oklab(Color::BLACK, 0.06 * (4 - i) as f32)));
        }
    });
}

/// The page: paper fibre, blue rules and the red margin, drawn once.
fn paper(cx: &mut PaintCx<'_>, margin_x: f32) {
    let size = cx.size;
    let rtl = cx.rtl;
    let key = 0x7061_7065_7200 ^ ((size.width as u64) << 16) ^ ((size.height as u64) << 36) ^ (margin_x as u64) ^ (u64::from(rtl) << 8);
    cx.cached(crate::themes::palette::salt() ^ key, |cx| {
        let full = Rect::new(0.0, 0.0, size.width, size.height);
        if kit::draw_nine(cx, THEME, "page", 40, 40.0, full) {
            return;
        }
        // Warm toward the edges, as paper ages.
        cx.list.fill_rounded(full, CornerRadii::all(6.0), Brush::Radial { center: Point::new(size.width * 0.5, size.height * 0.45), radius: size.width.max(size.height) * 0.75, stops: vec![Stop { offset: 0.0, color: ink::paper().mix_oklab(Color::WHITE, 0.35) }, Stop { offset: 0.7, color: ink::paper() }, Stop { offset: 1.0, color: ink::paper_edge() }] });
        // Fibres: short faint strokes in steady places.
        let n = ((size.width * size.height) / 900.0) as u32;
        for i in 0..n.min(2400) {
            let x = (kit::jitter(11, i) * 0.5 + 0.5) * size.width;
            let y = (kit::jitter(12, i) * 0.5 + 0.5) * size.height;
            let a = kit::jitter(13, i) * 3.1;
            let len = 3.0 + (kit::jitter(14, i).abs()) * 7.0;
            let mut p = Path::new();
            p.move_to(Point::new(x, y));
            p.line_to(Point::new(x + a.cos() * len, y + a.sin() * len));
            let dark = kit::jitter(15, i) > 0.0;
            kit::ink(cx, p, 0.6, if dark { Color::BLACK.with_alpha(0.035) } else { Color::WHITE.with_alpha(0.25) });
        }
        // Rules every 28 px under a heading band, and the margin's double red line.
        let mut y = 96.0;
        while y < size.height - 10.0 {
            cx.list.fill_rect(Rect::new(0.0, y, size.width, y + 1.0), Brush::Solid(ink::rule().with_alpha(0.45)));
            y += 28.0;
        }
        // Both sit on the start side, the spine's, so they cross over in a right-to-left book.
        let mx = |x: f32| if rtl { size.width - x } else { x };
        for dx in [0.0f32, 3.0] {
            let (a, b) = (mx(margin_x + dx), mx(margin_x + dx + 1.0));
            cx.list.fill_rect(Rect::new(a.min(b), 0.0, a.max(b), size.height), Brush::Solid(ink::margin().with_alpha(0.55)));
        }
        // The page's curl into the spine, and a soft edge shadow.
        let spine = Rect::new(mx(26.0).min(mx(0.0)), 0.0, mx(26.0).max(mx(0.0)), size.height);
        cx.list.fill_rect(spine, Brush::Linear { start: Point::new(mx(0.0), 0.0), end: Point::new(mx(26.0), 0.0), stops: vec![Stop { offset: 0.0, color: Color::BLACK.with_alpha(0.16) }, Stop { offset: 1.0, color: Color::BLACK.with_alpha(0.0) }] });
        cx.list.border(full, CornerRadii::all(6.0), 1.0, ink::paper_edge().mix_oklab(Color::BLACK, 0.2));
    });
}

/// The open page with everything written and drawn on it.
fn page(ui: &Ui, fs: &Fs, win: &Window, wide: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let full = Signal::new(false);
    let margin_x = if wide { 64.0 } else { 40.0 };
    let head = heading(ui, fs, wide);
    let invite = invite_paper(ui, fs, wide);
    let top = if wide {
        w::row(ui).fill_width().align(Align::Start).gap(unit * 4.0).layout(|l| l.min_height = Length::Px(112.0)).child(head.grow(1.0).layout(|l| l.min_width = Length::Px(0.0))).child(invite)
    } else {
        w::column(ui).fill_width().gap(unit * 2.0).child(head).child(invite)
    };
    let (u1, f1) = (ui.clone(), fs.clone());
    let chat = show(ui, move || full.get(), move || stage::chat(&u1, &f1).grow(1.0)).el().grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0));
    let (u2, f2) = (ui.clone(), fs.clone());
    let middle = show(ui, move || !full.get(), move || {
        if wide {
            w::row(&u2)
                .grow(1.0)
                .fill_width()
                .align(Align::Stretch)
                .gap(unit * 4.0)
                .layout(|l| l.min_height = Length::Px(0.0))
                .child(lines(&u2, &f2, true).grow(1.0).layout(|l| l.min_width = Length::Px(0.0)))
                .child(circle(&u2, &f2, false).layout(|l| {
                    // Up to 520 px, leaving the lines room to read in a smaller window.
                    l.width = Length::Percent(0.55);
                    l.max_width = Length::Px(520.0);
                    l.shrink = 0.0;
                }))
        } else {
            w::column(&u2).grow(1.0).fill_width().gap(unit * 2.0).layout(|l| l.min_height = Length::Px(0.0)).child(circle(&u2, &f2, true).height(300.0)).child(lines(&u2, &f2, false).grow(1.0))
        }
    })
    .el()
    .grow(1.0)
    .fill_width()
    // Room for the circle and its doodles: the paper above gives way (its numbers scroll)
    // rather than the ring being drawn over it and the box below.
    .layout(move |l| l.min_height = Length::Px(if wide { MIDDLE_MIN } else { 0.0 }));
    // Under a shared picture the page has less to give, and the title above keeps its place.
    let (m2, f_share, rev) = (middle.clone(), fs.clone(), fs.revs.share);
    let middle = middle.bind(move || {
        rev.get();
        let watching = f_share.with(|m| crate::views::session::with_session(m, |s| s.share.has_stage()));
        let _ = m2.clone().layout(move |l| l.min_height = Length::Px(match (wide, watching) { (true, false) => MIDDLE_MIN, (true, true) => 100.0, _ => 0.0 }));
    });
    let toggle = crate::views::icon_key(ui, w::Icon::Note, move || if full.get() { t("Back to the page") } else { t("All messages") }.to_owned(), || t("The full chat: replies, edits, files and reactions").to_owned(), move || full.update(|v| *v = !*v)).variant("quiet");
    let toggle = inked(toggle, 0);
    let (u3, f3) = (ui.clone(), fs.clone());
    let compose = show(ui, move || !full.get(), move || write_here(&u3, &f3)).el().fill_width();
    let mut ctl = w::wrap(ui).gap(unit * 2.0).align(Align::Center).fill_width();
    for (i, c) in kit::voice_controls(ui, fs, &|b| inked(b.variant("quiet"), 0)).into_iter().enumerate() {
        let _ = i;
        ctl = ctl.child(c);
    }
    ctl = ctl.child(ui.el("gap").grow(1.0)).child(toggle);
    let pad = if wide { ins(unit * 5.0, unit * 7.0, unit * 4.0, margin_x + unit * 4.0) } else { ins(unit * 3.0, unit * 3.0, unit * 3.0, margin_x + unit * 2.0) };
    let inner = w::column(ui).grow(1.0).fill_width().gap(unit * 3.0).padding(pad).layout(|l| l.min_height = Length::Px(0.0)).child(top).child(stage::share_stage(ui, fs, win)).child(chat).child(middle).child(compose).child(ctl);
    let body: El = if wide { inner } else { w::scroll(ui).grow(1.0).fill_width().child(inner.layout(|l| l.min_height = Length::Px(1100.0))) };
    w::column(ui)
        .grow(1.0)
        .fill_width()
        .layout(|l| l.min_width = Length::Px(0.0))
        .layout(|l| l.min_height = Length::Px(0.0))
        .style(StylePatch::new().background(ink::paper()).radius(6.0))
        .paint(move |cx| paper(cx, margin_x))
        .child(body)
}

/// The space's name in big purple handwriting, underlined twice by hand.
fn heading(ui: &Ui, fs: &Fs, wide: bool) -> El {
    let now = stage::now(fs);
    let size = if wide { 40.0 } else { 30.0 };
    // Two lines before it is cut: a hub's name reads whole beside the clipped paper.
    let title = w::text(ui, move || now.with(|n| n.as_ref().map(|n| n.title.clone()).unwrap_or_default()))
        .max_lines(2)
        .semantics(Semantics::new(Role::Heading(1)))
        .style(StylePatch::new().foreground(ink::purple()).text_size(size).weight(700.0));
    let sub = w::text(ui, move || now.with(|n| n.as_ref().map(|n| if n.voice_room.is_some() { tf!("in {} · writing in {}", n.voice_room_name, n.text_room_name) } else { tf!("writing in {}", n.text_room_name) }).unwrap_or_default()))
        .style(StylePatch::new().foreground(ink::green()));
    w::column(ui)
        .gap(6.0)
        .child(title.paint(|cx| {
            let wd = cx.size.width;
            let y = cx.size.height - 2.0;
            for (k, dy) in [(1u32, 0.0f32), (2, 4.0)] {
                let mut p = Path::new();
                p.move_to(Point::new(-4.0, y + dy + kit::jitter(k, 1) * 1.5));
                p.cubic_to(Point::new(wd * 0.3, y + dy - 2.0 + kit::jitter(k, 2) * 2.0), Point::new(wd * 0.7, y + dy + 2.0 + kit::jitter(k, 3) * 2.0), Point::new(wd + 8.0 * (k as f32), y + dy - 1.0));
                kit::ink(cx, p, if k == 1 { 2.6 } else { 1.6 }, ink::purple().with_alpha(0.85));
            }
        }))
        .child(sub)
}

/// Wraps a button in an inked box: a hand-drawn border that thickens on hover and fills
/// when pressed or on; a filled dot for on, a hollow one for off (shape, not colour alone).
fn inked(b: El, seed: u32) -> El {
    b.style(StylePatch::new().padding(remedy_ui::core::Insets { top: 4.0, end: 12.0, bottom: 4.0, start: 24.0 })).paint(move |cx| {
        let r = Rect::new(2.0, 2.0, cx.size.width - 2.0, cx.size.height - 2.0);
        let on = cx.states.contains(States::CHECKED);
        let hot = cx.states.contains(States::HOVER) || cx.states.contains(States::PRESSED);
        if kit::draw_nine(cx, THEME, if on { "box_on" } else { "box" }, 12, 10.0, r) {
            return;
        }
        let s = seed.wrapping_add(kit::seed_of(&format!("{:.0}", cx.size.width)));
        if on {
            kit::fill(cx, kit::hand_rect(r, s, 1.2), Brush::Solid(ink::green().with_alpha(0.12)));
        }
        kit::ink(cx, kit::hand_rect(r, s, 1.4), if hot { 2.2 } else { 1.5 }, ink::green());
        if hot {
            kit::ink(cx, kit::hand_rect(r, s + 9, 1.8), 0.8, ink::green().with_alpha(0.5));
        }
        let c = Point::new(13.0, cx.size.height / 2.0);
        let dot = kit::hand_circle(c, 4.0, 4.0, s, 0.4);
        if on {
            kit::fill(cx, Path::circle(c, 4.2), Brush::Solid(ink::green()));
        } else {
            kit::ink(cx, dot, 1.3, ink::green());
        }
    })
}

// ----- Tabs -----

#[derive(Clone, Debug, PartialEq)]
struct TabKey {
    rooms: Vec<(u32, String, bool, bool, usize, u32)>,
}

/// The rooms as sticky tabs: down the page's edge, or across its top on a phone.
fn tabs(ui: &Ui, fs: &Fs, phone: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let rooms = stage::rooms(fs);
    let key = Memo::new(move || TabKey { rooms: rooms.with(|rs| rs.iter().map(|r: &Room| (r.id, r.name.clone(), r.voice, r.here, r.people.len(), r.unread)).collect()) });
    let list = if phone { w::row(ui).gap(unit * 1.5) } else { w::column(ui).gap(unit * 2.0).padding(ins(unit * 14.0, 0.0, unit * 4.0, 0.0)) };
    let (u, f) = (ui.clone(), fs.clone());
    let list = kit::rebuild(list, key, move |k| k.rooms.iter().enumerate().map(|(i, r)| tab(&u, &f, i, r, phone)).collect());
    let group = Semantics::new(Role::Group).label(t("Nodes").to_owned());
    if phone {
        w::scroll(ui).fill_width().scroll_x().child(list).semantics(group).layout(|l| l.shrink = 0.0)
    } else {
        w::scroll(ui).width(158.0).layout(|l| {
            l.min_height = Length::Px(0.0);
            l.basis = Length::Px(0.0);
        }).child(list).semantics(group)
    }
}

fn tab(ui: &Ui, fs: &Fs, i: usize, r: &(u32, String, bool, bool, usize, u32), phone: bool) -> El {
    let (id, name, voice, here, count, unread) = (r.0, r.1.clone(), r.2, r.3, r.4, r.5);
    let color = ink::tabs()[i % 6];
    let label = match (voice, count, unread) {
        (true, n, _) if n > 0 => tf!("{}, voice, {} in it", name, n),
        (true, _, _) => tf!("{}, voice", name),
        (false, _, u) if u > 0 => tf!("{}, {} unread", name, u),
        _ => name.clone(),
    };
    let f = fs.clone();
    let words = w::text(ui, name.clone()).nowrap().truncate().style(StylePatch::new().foreground(ink::navy()).weight(if here { 700.0 } else { 400.0 }));
    let (w_, h_) = if phone { (120.0, 46.0) } else { (if here { 150.0 } else { 136.0 }, 52.0) };
    let pad = if phone { ins(6.0, 10.0, 12.0, 12.0) } else { ins(6.0, 30.0, 6.0, 16.0) };
    let el = ui
        .el("button")
        .row()
        .align(Align::Center)
        .width(w_)
        .height(h_)
        .layout(|l| l.shrink = 0.0)
        .style(StylePatch::new().background(color).padding(pad).radius(4.0))
        .child(words)
        .on_click(move || {
            if voice {
                stage::join_voice(&f, id);
            } else {
                stage::open_text(&f, id);
            }
        })
        .semantics(Semantics::new(Role::Tab).label(label).selected(here).action(Action::Click))
        .paint(move |cx| tab_art(cx, color, here, voice, count, unread, phone, id));
    let el = stage::node_context(fs, el, id);
    if phone || here {
        el
    } else {
        el.layout(|l| l.margin.start = 14.0)
    }
}

#[allow(clippy::too_many_arguments)]
fn tab_art(cx: &mut PaintCx<'_>, color: Color, here: bool, voice: bool, count: usize, unread: u32, phone: bool, id: u32) {
    let (wd, ht) = (cx.size.width, cx.size.height);
    let hot = cx.states.contains(States::HOVER) || cx.states.contains(States::PRESSED);
    let full = Rect::new(0.0, 0.0, wd, ht);
    if !kit::draw_slot(cx, THEME, "tab", full) {
        // Paper colour with a fold of shade at the page edge and the sticky end's curl.
        let shade = color.mix_oklab(Color::BLACK, 0.12);
        if phone {
            cx.list.fill_rect(Rect::new(0.0, ht - 10.0, wd, ht), Brush::Solid(shade));
        } else {
            cx.list.fill_rect(Rect::new(wd - 22.0, 0.0, wd, ht), kit::vgrad(full, shade, color.mix_oklab(Color::BLACK, 0.2)));
        }
        // The curl: a lighter corner lifting off the page with its shadow.
        let mut curl = Path::new();
        curl.move_to(Point::new(0.0, ht - 12.0));
        curl.quad_to(Point::new(3.0, ht - 3.0), Point::new(12.0, ht));
        curl.line_to(Point::new(0.0, ht));
        curl.close();
        kit::fill(cx, curl, Brush::Solid(ink::desk().with_alpha(0.35)));
        let mut lift = Path::new();
        lift.move_to(Point::new(0.0, ht - 12.0));
        lift.quad_to(Point::new(8.0, ht - 10.0), Point::new(12.0, ht));
        lift.quad_to(Point::new(4.0, ht - 4.0), Point::new(0.0, ht - 12.0));
        kit::fill(cx, lift, Brush::Solid(color.mix_oklab(Color::WHITE, 0.35)));
        // A gloss along the top.
        cx.list.fill_rect(Rect::new(0.0, 0.0, wd, 3.0), Brush::Solid(Color::WHITE.with_alpha(0.25)));
    }
    if here || hot {
        kit::ink(cx, kit::hand_rect(Rect::new(3.0, 3.0, wd - 3.0, ht - 3.0), id, 1.0), if here { 1.8 } else { 1.0 }, ink::navy().with_alpha(if here { 0.7 } else { 0.35 }));
    }
    // A doodled speaker on voice tabs (with the head count), an inked ring round unread.
    let mark_x = if phone { wd - 10.0 } else { wd - 11.0 };
    let c = Point::new(mark_x, if phone { ht * 0.42 } else { ht / 2.0 });
    if voice {
        let mut sp = Path::new();
        sp.move_to(Point::new(c.x - 5.0, c.y - 2.0));
        sp.line_to(Point::new(c.x - 2.0, c.y - 2.0));
        sp.line_to(Point::new(c.x + 2.0, c.y - 6.0));
        sp.line_to(Point::new(c.x + 2.0, c.y + 6.0));
        sp.line_to(Point::new(c.x - 2.0, c.y + 2.0));
        sp.line_to(Point::new(c.x - 5.0, c.y + 2.0));
        sp.close();
        kit::ink(cx, sp, 1.2, ink::navy());
        if count > 0 {
            let p = TextPaint { size: 11.0, weight: 700.0, color: ink::navy(), mono: false };
            cx.text(&count.to_string(), Point::new(c.x, c.y + 10.0), Vec2::new(0.5, 0.0), p);
        }
    } else if unread > 0 {
        kit::ink(cx, kit::hand_circle(c, 8.5, 8.0, id, 0.6), 1.4, ink::red());
        let p = TextPaint { size: 11.0, weight: 700.0, color: ink::red(), mono: false };
        cx.text(&unread.min(99).to_string(), c, Vec2::new(0.5, 0.5), p);
    }
}

// ----- The invite paper and the wax seal -----

/// FreeSpeak's trust strip on a paper clipped to the page, under a wax seal.
fn invite_paper(ui: &Ui, fs: &Fs, wide: bool) -> El {
    let unit = ui.theme().spacing.unit;
    // On a phone the card is too narrow for the seal and the strip side by side: the seal
    // sits on top, smaller, and the strip's chips get the card's whole width to wrap in.
    let seal_side = if wide { 78.0 } else { 56.0 };
    let seal = w::canvas(ui, wax_seal).width(seal_side).height(seal_side).layout(|l| l.shrink = 0.0).semantics(Semantics::new(Role::Image).label(t("Wax seal").to_owned()));
    let strip = w::column(ui).layout(|l| {
        l.min_width = Length::Px(0.0);
        l.min_height = Length::Px(0.0);
    }).child(ink_buttons(stage::trust_strip(ui, fs)));
    let strip = if wide { strip.grow(1.0) } else { strip.fill_width() };
    let card = if wide { w::row(ui).align(Align::Center) } else { w::column(ui).align(Align::Start) };
    let card = card
        .gap(unit * 2.0)
        .padding(ins(unit * 5.0, unit * 3.0, unit * 3.0, unit * 2.0))
        .style(StylePatch::new().background(rgb(0xfbf7ea)).radius(2.0))
        .paint(|cx| {
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            if kit::draw_nine(cx, THEME, "invite_paper", 16, 12.0, r) {
                return;
            }
            // A sheet tucked under the clip, a little askew: its shadow falls to one side.
            kit::shadow(cx, r, 2.0, Vec2::new(3.0, 5.0), 10.0, Color::BLACK.with_alpha(0.22));
            cx.list.fill_rect(r, Brush::Solid(rgb(0xfbf7ea)));
            cx.list.fill_rect(Rect::new(0.0, r.max.y - 6.0, r.max.x, r.max.y), kit::vgrad(Rect::new(0.0, r.max.y - 6.0, r.max.x, r.max.y), Color::BLACK.with_alpha(0.0), Color::BLACK.with_alpha(0.05)));
            // The paper clip over its top edge.
            let x = r.max.x - 16.0;
            if !kit::draw_slot(cx, THEME, "paperclip", Rect::new(x - 12.0, -14.0, x + 12.0, 46.0)) {
                let steel = |cx: &mut PaintCx<'_>, p: Path, wdt: f32, c: Color| kit::ink(cx, p, wdt, c);
                let mut clip = Path::new();
                clip.move_to(Point::new(x - 6.0, 28.0));
                clip.line_to(Point::new(x - 6.0, -6.0));
                clip.quad_to(Point::new(x - 6.0, -14.0), Point::new(x + 1.0, -14.0));
                clip.quad_to(Point::new(x + 9.0, -14.0), Point::new(x + 9.0, -6.0));
                clip.line_to(Point::new(x + 9.0, 38.0));
                clip.quad_to(Point::new(x + 9.0, 46.0), Point::new(x + 1.5, 46.0));
                clip.quad_to(Point::new(x - 6.0, 46.0), Point::new(x - 6.0, 38.0));
                clip.line_to(Point::new(x - 6.0, 4.0));
                steel(cx, clip.clone(), 4.0, Color::BLACK.with_alpha(0.2));
                steel(cx, clip.clone(), 2.6, rgb(0x8e959e));
                steel(cx, clip, 1.0, rgb(0xe6eaee));
            }
        })
        .child(seal)
        .child(strip);
    if wide {
        // Up to 600 px, leaving the space's name room beside it in a smaller window.
        card.layout(|l| {
            l.min_height = Length::Px(0.0);
            l.width = Length::Percent(0.6);
            l.max_width = Length::Px(600.0);
            l.min_width = Length::Px(360.0);
            l.shrink = 0.0;
        })
    } else {
        card.fill_width()
    }
}

/// Draws every button already in `el` as an inked box, so a plain one does not read as a
/// heading on the paper.
fn ink_buttons(el: El) -> El {
    let mut stack = vec![el.clone()];
    let mut k = 0;
    while let Some(e) = stack.pop() {
        if e.info().is_some_and(|i| i.widget == "button") {
            let _ = inked(e.clone(), 3 + k);
            k += 1;
        } else {
            stack.extend(e.child_elements());
        }
    }
    el
}

/// A red wax seal pressed with a padlock: a blob with drips, a raised rim and the stamp's
/// sunken face, lit from the top left.
pub fn wax_seal(cx: &mut PaintCx<'_>) {
    let s = cx.size.width.min(cx.size.height);
    let key = 0x7761_7800 ^ (s as u64);
    cx.cached(crate::themes::palette::salt() ^ key, |cx| {
        let c = Point::new(s / 2.0, s / 2.0);
        if kit::draw_slot(cx, THEME, "wax_seal", Rect::new(0.0, 0.0, s, s)) {
            return;
        }
        let r = s * 0.44;
        let wax = rgb(0xa3161f);
        // Shadow, then the blob with its uneven run-off.
        kit::fill(cx, kit::blob(Point::new(c.x + 1.5, c.y + 3.0), r, 31, 0.09), Brush::Solid(Color::BLACK.with_alpha(0.3)));
        kit::fill(cx, kit::blob(c, r, 31, 0.09), Brush::Radial { center: Point::new(c.x - r * 0.35, c.y - r * 0.4), radius: r * 1.6, stops: vec![Stop { offset: 0.0, color: wax.mix_oklab(Color::WHITE, 0.25) }, Stop { offset: 0.55, color: wax }, Stop { offset: 1.0, color: wax.mix_oklab(Color::BLACK, 0.45) }] });
        // The rim: a ring pressed up by the stamp.
        let rim = r * 0.74;
        kit::ink(cx, Path::circle(Point::new(c.x + 0.8, c.y + 1.0), rim), 3.0, wax.mix_oklab(Color::BLACK, 0.45));
        kit::ink(cx, Path::circle(Point::new(c.x - 0.6, c.y - 0.8), rim), 1.6, wax.mix_oklab(Color::WHITE, 0.35));
        kit::fill(cx, Path::circle(c, rim - 2.0), Brush::Radial { center: Point::new(c.x + rim * 0.3, c.y + rim * 0.35), radius: rim * 1.5, stops: vec![Stop { offset: 0.0, color: wax.mix_oklab(Color::WHITE, 0.08) }, Stop { offset: 1.0, color: wax.mix_oklab(Color::BLACK, 0.3) }] });
        // The padlock, sunk into the face (dark below, light on its upper edges).
        let k = rim / 22.0;
        let body = Rect::new(c.x - 9.0 * k, c.y - 2.0 * k, c.x + 9.0 * k, c.y + 12.0 * k);
        let sunk = wax.mix_oklab(Color::BLACK, 0.5);
        let lit = wax.mix_oklab(Color::WHITE, 0.4);
        let mut shackle = Path::new();
        shackle.move_to(Point::new(c.x - 6.0 * k, c.y - 2.0 * k));
        shackle.line_to(Point::new(c.x - 6.0 * k, c.y - 7.0 * k));
        shackle.cubic_to(Point::new(c.x - 6.0 * k, c.y - 15.0 * k), Point::new(c.x + 6.0 * k, c.y - 15.0 * k), Point::new(c.x + 6.0 * k, c.y - 7.0 * k));
        shackle.line_to(Point::new(c.x + 6.0 * k, c.y - 2.0 * k));
        kit::ink(cx, shackle.clone(), 3.2 * k, sunk);
        cx.list.push(remedy_ui::paint::Item::PushTransform(remedy_ui::paint::Affine::translate(Vec2::new(-0.8, -0.8))));
        kit::ink(cx, shackle, 1.2 * k, lit.with_alpha(0.7));
        cx.list.push(remedy_ui::paint::Item::PopTransform);
        cx.list.fill_rounded(body, CornerRadii::all(2.0 * k), Brush::Solid(sunk));
        cx.list.fill_rect(Rect::new(body.min.x, body.min.y, body.max.x, body.min.y + 1.2 * k), Brush::Solid(lit.with_alpha(0.6)));
        kit::fill(cx, Path::circle(Point::new(c.x, c.y + 4.0 * k), 2.0 * k), Brush::Solid(wax.mix_oklab(Color::WHITE, 0.15)));
        cx.list.fill_rect(Rect::new(c.x - 0.8 * k, c.y + 4.0 * k, c.x + 0.8 * k, c.y + 8.5 * k), Brush::Solid(wax.mix_oklab(Color::WHITE, 0.15)));
        // A highlight on the wax.
        let mut hl = Path::new();
        hl.move_to(Point::new(c.x - r * 0.6, c.y - r * 0.2));
        hl.quad_to(Point::new(c.x - r * 0.55, c.y - r * 0.62), Point::new(c.x - r * 0.15, c.y - r * 0.7));
        kit::ink(cx, hl, 2.0, Color::WHITE.with_alpha(0.35));
    });
}

// ----- The voice circle -----

/// The most doodles round the circle; past it the last says how many more.
pub const MAX_DOODLES: usize = 12;

#[derive(Clone, Debug, PartialEq)]
struct Ring {
    people: Vec<(u32, String, String, bool)>,
    size: (i32, i32),
    room: Option<u32>,
}

/// Where doodle `i` of `n` sits on a circle round `c`: the first at the top, clockwise.
pub fn spot(i: usize, n: usize, c: Point, r: f32) -> Point {
    let a = std::f32::consts::TAU * i as f32 / n.max(1) as f32 - std::f32::consts::FRAC_PI_2;
    Point::new(c.x + r * a.cos(), c.y + r * a.sin())
}

/// The least height the circle gets on a wide page.
const MIDDLE_MIN: f32 = 260.0;

/// The circle's radius: as large as the area allows, leaving a desk's names room to be
/// written beside the doodles at either side (a phone writes them under).
fn circle_radius(size: Size, phone: bool) -> f32 {
    let mut r = size.width.min(size.height) / 2.0 - if phone { 46.0 } else { 64.0 };
    if !phone {
        r = r.min(size.width / 2.0 - NAME_ROOM);
    }
    // Never so large that a doodle at the top or bottom leaves the area.
    let side = if phone { 40.0 } else { 52.0 };
    r.clamp(60.0, 190.0).min((size.height / 2.0 - side / 2.0 - 4.0).max(24.0))
}

/// How far a name beside a side doodle reaches past the circle: half the doodle, the gap
/// and a name's usual width.
const NAME_ROOM: f32 = 26.0 + 8.0 + 104.0;

/// The voice room: the circle, its name and clock, and the people doodled round it.
fn circle(ui: &Ui, fs: &Fs, phone: bool) -> El {
    let (people, now) = (stage::people(fs), stage::now(fs));
    let voice = fs.revs.voice;
    let size = Signal::new(Size::new(0.0, 0.0));
    let face = w::canvas(ui, move |cx| {
        voice.get();
        let n = now.get();
        let c = Point::new(cx.size.width / 2.0, cx.size.height / 2.0);
        let r = circle_radius(cx.size, phone);
        let seed = n.as_ref().and_then(|n| n.voice_room).unwrap_or(7);
        // The circle (drawn twice, as a pen goes round again) and the dashed one inside.
        kit::ink(cx, kit::hand_circle(c, r, r * 0.97, seed, 1.8), 2.2, ink::green());
        kit::ink(cx, kit::hand_circle(c, r + 2.0, r * 0.97 + 1.0, seed + 5, 2.4), 0.9, ink::green().with_alpha(0.55));
        let inner = r * 0.48;
        kit::dashed(cx, kit::hand_circle(c, inner, inner, seed + 2, 0.8), 1.3, vec![5.0, 5.0], ink::green().with_alpha(0.8));
        let big = TextPaint { size: if phone { 20.0 } else { 26.0 }, weight: 700.0, color: ink::green(), mono: false };
        let small = TextPaint { size: 14.0, weight: 400.0, color: ink::green(), mono: true };
        match n.as_ref().filter(|n| n.voice_room.is_some()) {
            Some(n) => {
                let name: String = n.voice_room_name.chars().take(14).collect();
                // Written small enough to keep between the doodles at either side of the circle.
                let room = (2.0 * r - if phone { 40.0 } else { 52.0 } - 8.0).max(24.0);
                let mut fit = |text: &str, p: TextPaint| TextPaint { size: (p.size * (room / cx.measure_text(text, p).width.max(1.0)).min(1.0)).max(9.0), ..p };
                let (big, clock) = (fit(&name, big), n.since.map(stage::clock));
                let small_fit = clock.as_deref().map(|c| fit(c, small));
                cx.text(&name, Point::new(c.x, c.y - 10.0), Vec2::new(0.5, 0.5), big);
                if let (Some(clock), Some(p)) = (clock, small_fit) {
                    cx.text(&clock, Point::new(c.x, c.y + 16.0), Vec2::new(0.5, 0.5), p);
                }
                cx.text("· · ·", Point::new(c.x, c.y + 34.0), Vec2::new(0.5, 0.5), small);
            }
            None => {
                cx.text(t("No voice node"), Point::new(c.x, c.y - 8.0), Vec2::new(0.5, 0.5), TextPaint { size: 18.0, ..big });
                cx.text(t("turn to a voice tab"), Point::new(c.x, c.y + 16.0), Vec2::new(0.5, 0.5), small);
            }
        }
        // Margin doodles: a star and a swirl.
        let star = Point::new(cx.size.width - 26.0, 24.0);
        let mut st = Path::new();
        for i in 0..=5 {
            let a = std::f32::consts::TAU * (i as f32 * 2.0) / 5.0 - std::f32::consts::FRAC_PI_2;
            let p = Point::new(star.x + 9.0 * a.cos(), star.y + 9.0 * a.sin());
            if i == 0 { st.move_to(p) } else { st.line_to(p) };
        }
        kit::ink(cx, st, 1.2, ink::purple().with_alpha(0.6));
        let mut sw = Path::new();
        for i in 0..40 {
            let a = i as f32 * 0.35;
            let rr = 1.0 + i as f32 * 0.3;
            let p = Point::new(22.0 + rr * a.cos(), cx.size.height - 24.0 + rr * a.sin());
            if i == 0 { sw.move_to(p) } else { sw.line_to(p) };
        }
        kit::ink(cx, sw, 1.0, ink::purple().with_alpha(0.5));
    })
    .fill_width()
    .grow(1.0)
    .on_resize(move |s| {
        if size.is_alive() {
            size.set_if_changed(s);
        }
    })
    .semantics(Semantics::new(Role::Image).label(t("The voice circle").to_owned()));
    let key = Memo::new(move || {
        let room = now.with(|n| n.as_ref().and_then(|n| n.voice_room));
        let s = size.get();
        Ring { people: people.with(|ps| kit::in_my_room(ps, room).iter().map(|p| (p.leaf, kit::name_of(p), p.fp.clone(), p.you)).collect()), size: (s.width as i32, s.height as i32), room }
    });
    // The circle is drawn in plain coordinates, so its doodles keep a left-to-right frame
    // in a right-to-left window too (a circle reads the same either way); left alone, the
    // names' start would flip to the right edge while the pictures stayed put.
    let seats = ui.el("doodles").layout(|l| {
        l.position = Position::Absolute;
        l.inset = remedy_ui::core::Insets::ZERO;
        l.direction = remedy_ui::layout::Direction::Ltr;
    });
    let (u, f) = (ui.clone(), fs.clone());
    let seats = kit::rebuild(seats, key, move |k| {
        let size = Size::new(k.size.0 as f32, k.size.1 as f32);
        if size.width <= 0.0 {
            return Vec::new();
        }
        let c = Point::new(size.width / 2.0, size.height / 2.0);
        let r = circle_radius(size, phone);
        let n = k.people.len();
        let shown = if n > MAX_DOODLES { MAX_DOODLES - 1 } else { n };
        let slots = shown + usize::from(n > shown);
        let side = if phone { 40.0 } else { 52.0 };
        let mut out = Vec::new();
        for (i, (leaf, name, fp, you)) in k.people.iter().take(shown).enumerate() {
            let at = spot(i, slots, c, r);
            // Round a crowded circle the doodles at its top and bottom are close to their
            // neighbours' names, so theirs go above or under them instead of beside.
            let over = if slots >= 7 && (at.x - c.x).abs() < side * 0.6 { Some(at.y < c.y) } else { None };
            out.push(doodle(&u, &f, people, *leaf, name, fp, *you, at, side, at.x < c.x - 1.0, over, phone, size.width));
        }
        if n > shown {
            let at = spot(shown, slots, c, r);
            let more = tf!("{} more", n - shown);
            let count = w::text(&u, format!("+{}", n - shown)).nowrap().style(StylePatch::new().foreground(ink::navy()).weight(700.0));
            // The count sits in the middle of its inked ring.
            let el = u
                .el("more")
                .width(side)
                .height(side)
                .row()
                .align(Align::Center)
                .justify(remedy_ui::layout::Justify::Center)
                .child(count)
                .semantics(Semantics::new(Role::Image).label(more))
                .paint(move |cx| kit::ink(cx, kit::hand_circle(Point::new(side / 2.0, side / 2.0), side / 2.0 - 2.0, side / 2.0 - 2.0, 99, 1.0), 1.6, ink::green()));
            out.push(w::place_at(el, Point::new(at.x - side / 2.0, at.y - side / 2.0)));
        }
        out
    });
    ui.el("circle").fill_width().grow(1.0).layout(|l| l.min_height = Length::Px(0.0)).child(face).child(seats)
}

/// One person doodled on the circle: their picture in an inked ring, their name written
/// beside it, scribbles while they talk, a crossed-out microphone when theirs is off.
#[allow(clippy::too_many_arguments)]
fn doodle(ui: &Ui, fs: &Fs, people: Memo<Vec<Person>>, leaf: u32, name: &str, fp: &str, you: bool, at: Point, side: f32, left: bool, over: Option<bool>, phone: bool, area_w: f32) -> El {
    let one = kit::person(people, leaf);
    let pic = stage::avatar(ui, fs, fp, name, side - 12.0).style(StylePatch::new().radius((side - 12.0) / 2.0));
    let seed = leaf;
    let tile = ui
        .el("seat")
        .width(side)
        .height(side)
        .row()
        .align(Align::Center)
        .justify(remedy_ui::layout::Justify::Center)
        .layout(|l| l.shrink = 0.0)
        .style(StylePatch::new().background(Color::TRANSPARENT).border_width(0.0).radius(side / 2.0))
        .child(pic)
        .paint(move |cx| {
            let p = one.get();
            let (speaking, muted, level) = p.as_ref().map_or((false, false, 0.0), |p| (p.speaking, p.muted || p.muted_for_me, p.level));
            let c = Point::new(cx.size.width / 2.0, cx.size.height / 2.0);
            let r = cx.size.width / 2.0 - 3.0;
            kit::ink(cx, kit::hand_circle(c, r, r, seed, 0.9), 1.8, ink::green());
            if speaking {
                // Scribbles on the outer side, wiggling with the voice.
                let t = kit::secs(cx);
                let out = if left { -1.0 } else { 1.0 };
                for k in 0..3 {
                    let base = -0.7 + k as f32 * 0.7;
                    let mut sc = Path::new();
                    for j in 0..7 {
                        let f = j as f32 / 6.0;
                        let rr = r + 5.0 + f * (7.0 + level * 6.0);
                        let ang = base + (t * 9.0 + j as f32 * 1.7 + k as f32).sin() * 0.12;
                        let x = c.x + out * rr * ang.cos();
                        let y = c.y + rr * ang.sin() + (j % 2) as f32 * 2.0 - 1.0;
                        if j == 0 { sc.move_to(Point::new(x, y)) } else { sc.line_to(Point::new(x, y)) };
                    }
                    kit::ink(cx, sc, 1.4, ink::navy());
                }
                kit::keep_moving(cx);
            }
            if muted {
                let m = Point::new(cx.size.width - 6.0, cx.size.height - 6.0);
                cx.list.fill_rounded(Rect::new(m.x - 3.0, m.y - 6.0, m.x + 3.0, m.y + 2.0), CornerRadii::all(3.0), Brush::Solid(ink::paper()));
                kit::ink(cx, kit::hand_rect(Rect::new(m.x - 2.5, m.y - 6.0, m.x + 2.5, m.y + 2.0), seed, 0.3), 1.2, ink::red());
                let mut x = Path::new();
                x.move_to(Point::new(m.x - 6.0, m.y + 4.0));
                x.line_to(Point::new(m.x + 6.0, m.y - 8.0));
                kit::ink(cx, x, 1.6, ink::red());
            }
        });
    let t2 = tile.clone();
    let tile = tile.bind(move || t2.state(States::CHECKED, one.with(|p| p.as_ref().is_some_and(|p| p.speaking))));
    let tile = if you {
        tile.semantics(Semantics::new(Role::Image).label(name.to_owned()))
    } else {
        let volume = move || one.with(|p| p.as_ref().map_or(1.0, |p| p.volume));
        let f = fs.clone();
        let start: Rc<Cell<Option<(f32, f32)>>> = Rc::default();
        let tile = tile.on_pointer(move |e| {
            match e.phase {
                PointerPhase::Down if !e.buttons.contains(remedy_ui::input::Buttons::PRIMARY) => return false,
                PointerPhase::Down => start.set(Some((e.position.y, volume()))),
                PointerPhase::Move => {
                    let Some((y0, v0)) = start.get() else { return false };
                    stage::set_volume(&f, leaf, crate::views::voice::dragged_volume(v0, e.position.y - y0, side));
                }
                _ => start.set(None),
            }
            true
        });
        w::tooltip(&tile, t("Drag up or down, or use the arrow keys, to set how loud they are for you"));
        kit::volume_slider(tile, fs, leaf, name.to_owned(), volume, move || one.with(|p| p.as_ref().is_some_and(|p| p.muted_for_me)))
    };
    let tile = w::place_at(tile, Point::new(at.x - side / 2.0, at.y - side / 2.0));
    // The doodle rides up and down with how loud they are for you, under the pointer while
    // dragged and where the volume puts it after.
    let lift = Memo::new(move || one.with(|p| p.as_ref().filter(|p| !p.you).map_or(0.0, |p| crate::views::voice::seat_lift(p.volume, side))));
    let t3 = tile.clone();
    let tile = tile.bind(move || {
        let y = at.y - side / 2.0 - lift.get();
        let _ = t3.clone().layout(move |l| l.inset.top = y);
    });
    // The name in handwriting beside the doodle, on its outer side; under it on a phone.
    let note = Memo::new(move || {
        one.with(|p| match p {
            Some(p) if p.muted => t("mic off").to_owned(),
            Some(p) if p.muted_for_me => t("muted for you").to_owned(),
            Some(p) if !p.you && (p.volume - 1.0).abs() > 0.005 => format!("{}%", (p.volume * 100.0).round()),
            _ => String::new(),
        })
    });
    let words = w::column(ui)
        .gap(0.0)
        .child(w::text(ui, name.to_owned()).nowrap().truncate().style(StylePatch::new().foreground(ink::navy())))
        .child(w::text(ui, move || note.get()).nowrap().style(StylePatch::new().foreground(ink::red()).text_size(12.0)));
    // Beside it on a desk, as wide as the room to that side allows; under it when there is
    // too little room there to read a name, and always under it on a phone.
    let room = if left { at.x - side / 2.0 - 8.0 } else { area_w - (at.x + side / 2.0 + 8.0) };
    let under = phone || room < 72.0 || over.is_some();
    let name_w: f32 = if phone { 90.0 } else if under { 120.0f32.min(area_w) } else { room.min(200.0) };
    let (x, align) = if under {
        (at.x - name_w / 2.0, Align::Center)
    } else if left {
        (at.x - side / 2.0 - 8.0 - name_w, Align::End)
    } else {
        (at.x + side / 2.0 + 8.0, Align::Start)
    };
    let y = match over {
        Some(true) if !phone => at.y - side / 2.0 - 22.0,
        _ if under => at.y + side / 2.0,
        _ => at.y - 12.0,
    };
    let x = x.clamp(0.0, (area_w - name_w).max(0.0));
    let words = words.width(name_w).align(align).layout(move |l| {
        l.position = Position::Absolute;
        l.inset = remedy_ui::core::Insets { top: y, start: x, end: remedy_ui::layout::AUTO, bottom: remedy_ui::layout::AUTO };
    });
    // The name goes with its doodle.
    let w3 = words.clone();
    let words = words.bind(move || {
        let top = y - lift.get();
        let _ = w3.clone().layout(move |l| l.inset.top = top);
    });
    // It covers the whole circle to place its parts, so it must not catch the pointer
    // itself: the doodles drawn after it would hide this one's seat from drags and hovers.
    ui.el("doodle")
        .layout(|l| {
            l.position = Position::Absolute;
            l.inset = remedy_ui::core::Insets::ZERO;
        })
        .pass_through()
        .child(tile)
        .child(words)
}

// ----- Lines on the page -----

/// The open room's messages as lines written on the page, newest at the bottom, each with
/// its time in the margin and the writer's name in purple.
fn lines(ui: &Ui, fs: &Fs, wide: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let lines = stage::lines(fs);
    let list = w::column(ui).fill_width().gap(unit * 3.0);
    let (u, f) = (ui.clone(), fs.clone());
    let list = kit::rebuild(list, lines, move |ls| {
        let mut out: Vec<El> = ls.iter().rev().take(40).collect::<Vec<_>>().into_iter().rev().filter_map(|l| written(&u, &f, l, wide)).collect();
        if out.is_empty() {
            out.push(w::text(&u, t("Nothing written here yet.")).style(StylePatch::new().foreground(ink::green())));
        }
        out
    });
    let scroll = w::scroll(ui).grow(1.0).fill_width().child(list.clone());
    // Newest at the bottom: the page opens there, as a notebook falls open at the last
    // written page.
    let (s2, u) = (scroll.clone(), ui.clone());
    let _ = list.on_resize(move |sz| {
        let s3 = s2.clone();
        let _ = u.after(std::time::Duration::ZERO, move || s3.scroll_to(Vec2::new(0.0, sz.height)));
    });
    scroll.semantics(Semantics::new(Role::Group).label(t("Messages").to_owned()))
}

fn written(ui: &Ui, fs: &Fs, l: &crate::views::chat::Line, wide: bool) -> Option<El> {
    let unit = ui.theme().spacing.unit;
    let (who, words, at) = kit::line_words(l)?;
    let time = w::text(ui, kit::hhmm(at)).nowrap().style(StylePatch::new().foreground(ink::red()).text_size(12.0)).width(if wide { 44.0 } else { 38.0 }).layout(|l| l.shrink = 0.0);
    let name = w::text(ui, who).nowrap().truncate().style(StylePatch::new().foreground(ink::purple()).weight(700.0));
    let body = match l {
        crate::views::chat::Line::Text(x) => stage::message(ui, fs, x),
        _ => stage::file(ui, fs, l).unwrap_or_else(|| w::text(ui, words)),
    };
    let right = w::column(ui).grow(1.0).layout(|l| l.min_width = Length::Px(0.0)).gap(unit * 0.5).child(name).child(body);
    Some(w::row(ui).fill_width().gap(unit * 2.0).align(Align::Start).child(time).child(right))
}

/// The ruled "write here" box round FreeSpeak's message box.
fn write_here(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    w::column(ui)
        .fill_width()
        .gap(unit)
        .padding(ins(unit * 2.0, unit * 3.0, unit * 2.0, unit * 3.0))
        .paint(|cx| {
            let r = Rect::new(1.0, 1.0, cx.size.width - 1.0, cx.size.height - 1.0);
            if kit::draw_nine(cx, THEME, "write_here", 16, 12.0, r) {
                return;
            }
            kit::ink(cx, kit::hand_rect(r, 77, 1.6), 1.8, ink::green());
            kit::ink(cx, kit::hand_rect(r, 78, 2.2), 0.7, ink::green().with_alpha(0.45));
        })
        .child(stage::composer(ui, fs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doodles_go_round_from_the_top() {
        let c = Point::new(100.0, 100.0);
        let p = spot(0, 4, c, 50.0);
        assert!((p.x - 100.0).abs() < 0.01 && (p.y - 50.0).abs() < 0.01);
        let q = spot(1, 4, c, 50.0);
        assert!((q.x - 150.0).abs() < 0.01);
        assert!(circle_radius(Size::new(400.0, 400.0), false) >= 60.0);
        // In a short area the circle shrinks so the top and bottom doodles stay inside it.
        let short = Size::new(800.0, 140.0);
        assert!(circle_radius(short, false) + 26.0 <= short.height / 2.0);
        assert!(circle_radius(Size::new(4000.0, 4000.0), false) <= 190.0);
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
        for tab in ink::tabs() {
            assert!(ink::navy().contrast(tab) >= 7.0, "ink on a tab");
        }
        for mark in [ink::green(), ink::red(), ink::purple()] {
            assert!(mark.contrast(ink::paper()) >= 4.5, "ink on paper");
        }
        assert!(c.on_accent.contrast(c.accent) >= 4.5);
    }
}
