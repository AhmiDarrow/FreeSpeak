//! The Radio theme (docs/design/themes.md, "Radio"; docs/design/themes/radio.jpg): rooms
//! are stations.
//!
//! - A tuning dial across the top carries every room. Dragging the needle, the wheel or the
//!   arrow keys move it from station to station; resting on one for half a second goes there
//!   (a voice room is joined, a text room opened), so turning past stations does not hop
//!   rooms. Pressing a station's key under the dial goes there at once.
//! - The people in your voice room are VU meters with their avatar on top, reading their live
//!   level; dragging, the wheel or the arrow keys on one sets how loud they are for you.
//! - Messages print on receipt tape with their times, newest at the bottom.
//! - Preset keys down the left are your spaces and friends (switching space).
//! - The console: Mic and Deafen as toggle switches, how the microphone turns on, a big round
//!   push-to-talk button, sharing, an encryption lamp, and FreeSpeak's own trust strip on the
//!   display.
//!
//! It takes the person's skin, except the paper of the tape. Narrow windows (a phone) get the
//! radio stood on end (`narrow: true`): dial, presets and meters in rows, the tape, then the
//! console.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use freespeak_core::voice::VoiceMode;
use remedy_ui::a11y::{Action, Role, Semantics};
use remedy_ui::core::{Color, CornerRadii, Insets, Point, Rect, Vec2};
use remedy_ui::input::{Key, PointerPhase};
use remedy_ui::layout::{Align, Justify, Length};
use remedy_ui::paint::{Brush, Item, Path, Stroke, StrokeCap};
use remedy_ui::reactive::{untrack, Effect, Memo, Signal};
use remedy_ui::stage::{big_button, big_toggle, BigButtonOptions, ButtonLook};
use remedy_ui::style::{ensure_contrast, StylePatch, Theme};
use remedy_ui::view::TextPaint;
use remedy_ui::viz::{smooth, Clock, Moved, Ticker};
use remedy_ui::widgets as w;
use remedy_ui::{show, El, PaintCx, Ui, Window};

use crate::fs::Fs;
use crate::lang::t;
use crate::stage::{self, Now, Person, Place, Room};
use crate::tf;
use crate::themes::common;
use crate::themes::studio::kit;
use crate::themes::ThemeInfo;
use crate::views::chat::Line;

const ID: &str = "radio";

pub fn info() -> ThemeInfo {
    ThemeInfo {
        id: ID,
        name: "Radio",
        blurb: "Nodes are stations on a tuning dial; people are VU meters; messages print on receipt tape.",
        accepts_skins: true,
        tune,
        narrow: true,
        stage,
    }
}

/// Rounded, moulded corners.
fn tune(t: &mut Theme) {
    t.radii.medium = t.radii.medium.max(10.0);
    t.radii.large = t.radii.large.max(16.0);
}

/// How long the needle must rest on a station before the radio goes there.
pub const REST: Duration = Duration::from_millis(500);

/// The radio's colours under the skin.
#[derive(Clone, Copy)]
struct Set {
    body: Color,
    face: Color,
    glass: Color,
    edge: Color,
    glow: Color,
    red: Color,
    text: Color,
}

fn set(t: &Theme) -> Set {
    let c = &t.colors;
    let d = t.derive();
    let dark = d.dark;
    Set {
        body: c.bg.mix_oklab(if dark { Color::BLACK } else { Color::WHITE }, if dark { 0.25 } else { 0.2 }),
        face: c.panel,
        glass: c.bg.mix_oklab(Color::BLACK, if dark { 0.55 } else { 0.75 }),
        edge: d.line,
        glow: c.ok.mix_oklab(c.accent, 0.15),
        red: c.danger,
        text: d.text,
    }
}

/// Receipt paper and ink: fixed, as paper is.
const PAPER: Color = Color { r: 0.937, g: 0.925, b: 0.894, a: 1.0 };
const INK: Color = Color { r: 0.13, g: 0.13, b: 0.15, a: 1.0 };

/// A station's frequency on the band, for `i` of `n` stations.
pub fn frequency(i: usize, n: usize) -> String {
    let f = 88.0 + (i as f32 + 0.5) / n.max(1) as f32 * 20.0;
    format!("{f:.1}")
}

fn stage(ui: &Ui, fs: &Fs, win: &Window) -> El {
    let (width, height) = (fs.width, fs.height);
    // The wide set needs height as well: in a short window (a phone on its side, a small
    // laptop) its dial and console leave the open invite below the window, so it takes the
    // phone's set, whose body scrolls.
    let wide = Memo::new(move || width.get() >= 720.0 && height.get() >= 640.0);
    // The phone's set keeps its dial and console in place only where they leave the tape room
    // to be read; in a shorter window the whole set is one page that scrolls.
    let set = Memo::new(move || (wide.get(), height.get() < PINNED));
    let holder = ui.el("radio_holder").column().grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0));
    let (u, f, wn) = (ui.clone(), fs.clone(), win.clone());
    
    kit::rebuild(holder, set, move |h, (wide, short)| {
        let _ = h.clone().child(radio(&u, &f, &wn, *wide, *short && !*wide));
    })
}

/// The least window height where the phone's set keeps its dial and console in place: they
/// and the Home switch take about 640 of it.
const PINNED: f32 = 780.0;

fn radio(ui: &Ui, fs: &Fs, win: &Window, wide: bool, short: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let people = stage::people(fs);
    let now = stage::now(fs);
    let rooms = stage::rooms(fs);
    let gap = unit * if wide { 3.0 } else { 2.0 };
    let top = w::row(ui)
        .fill_width()
        .gap(gap)
        .align(Align::Start)
        .layout(|l| l.shrink = 0.0);
    let top = if wide { top.child(brand(ui)) } else { top };
    let top = top.child(dial(ui, fs, rooms, now).grow(1.0));
    let body: El = if wide {
        let meters = w::column(ui).grow(1.0).gap(gap)
            .layout(|l| { l.min_width = Length::Px(0.0); l.min_height = Length::Px(0.0); })
            .child(stage::share_stage(ui, fs, win))
            .child(meters(ui, fs, people, now, true));
        let content = w::row(ui).grow(1.0).gap(gap).align(Align::Stretch)
            .layout(|l| l.min_width = Length::Px(0.0))
            .child(meters).child(tape(ui, fs).width(380.0).layout(|l| l.shrink = 0.0));
        let row = w::row(ui).fill_width().grow(1.0).gap(gap).align(Align::Stretch)
            .layout(|l| l.min_height = Length::Px(0.0))
            .child(presets(ui, fs, true)).child(content);
        crate::views::Sidebar::Navigation.layout(fs, row)
    } else {
        w::column(ui)
            .fill_width()
            .gap(gap)
            .child(presets(ui, fs, false))
            .child(stage::share_stage(ui, fs, win))
            .child(meters(ui, fs, people, now, false))
            .child(tape(ui, fs).height(360.0))
    };
    let console = console(ui, fs, now, wide);
    let page = |el: El| w::scroll(ui).fill_width().grow(1.0).layout(|l| l.min_height = Length::Px(0.0)).child(el);
    let parts = if short {
        vec![page(w::column(ui).fill_width().gap(gap).child(top).child(body).child(console))]
    } else if wide {
        vec![top, body, console]
    } else {
        // On a phone what does not fit scrolls, so the tape never runs on under the console.
        vec![top, page(body), console]
    };
    let room = fs.room_height;
    w::column(ui)
        .grow(1.0)
        .fill_width()
        .gap(gap)
        .padding(Insets::all(if wide { unit * 4.0 } else { unit * 2.0 }))
        .layout(|l| l.min_height = Length::Px(0.0))
        .paint(|cx| {
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            if kit::slot(cx, ID, "cabinet", r) {
                return;
            }
            kit::once(cx, "radio-cabinet", 0, |cx| cabinet(cx, r));
        })
        .on_resize(move |s| {
            if (room.get_untracked().unwrap_or(0.0) - s.height).abs() > 0.5 {
                room.set(s.height);
            }
        })
        .semantics(Semantics::new(Role::Group).label(t("Radio").to_owned()))
        .children(parts)
}

/// The radio's body: a moulded case with a soft top light, fine speckle and a speaker
/// grille behind the meters.
fn cabinet(cx: &mut PaintCx<'_>, r: Rect) {
    let k = set(cx.theme);
    cx.list.fill_rect(r, kit::vgrad(r, k.body.mix_oklab(Color::WHITE, 0.04), k.body.mix_oklab(Color::BLACK, 0.1)));
    let inner = r.deflate(Insets::all(6.0));
    let rad = CornerRadii::all(cx.theme.radii.large);
    cx.list.border(inner, rad, 1.0, k.edge.with_alpha(0.6));
    cx.list.fill_rect(Rect::new(inner.min.x + 12.0, inner.min.y + 1.0, inner.max.x - 12.0, inner.min.y + 2.0), Brush::Solid(Color::WHITE.with_alpha(0.06)));
    // Speaker grille: a field of perforations, fading toward the edges.
    let (gx0, gy0, gx1, gy1) = (r.width() * 0.18, r.height() * 0.3, r.width() * 0.68, r.height() * 0.8);
    let c = Point::new((gx0 + gx1) / 2.0, (gy0 + gy1) / 2.0);
    let mut y = gy0;
    let mut row = 0;
    while y < gy1 {
        let mut x = gx0 + if row % 2 == 0 { 0.0 } else { 5.0 };
        while x < gx1 {
            let dx = (x - c.x) / ((gx1 - gx0) / 2.0);
            let dy = (y - c.y) / ((gy1 - gy0) / 2.0);
            let fade = (1.0 - (dx * dx + dy * dy)).clamp(0.0, 1.0);
            if fade > 0.0 {
                kit::circle(cx, Point::new(x, y), 1.4, Brush::Solid(Color::BLACK.with_alpha(0.28 * fade)));
            }
            x += 10.0;
        }
        y += 9.0;
        row += 1;
    }
    // Speckle.
    for i in 0..((r.width() * r.height() / 400.0) as u32).min(6000) {
        let x = kit::noise(i * 3 + 1) * r.width();
        let y = kit::noise(i * 3 + 2) * r.height();
        let a = kit::noise(i * 3 + 3) * 0.05;
        cx.list.fill_rect(Rect::new(x, y, x + 1.0, y + 1.0), Brush::Solid(Color::WHITE.with_alpha(a)));
    }
}

fn brand(ui: &Ui) -> El {
    let k = set(&ui.theme());
    let fg = ensure_contrast(k.glow, k.body, 4.5);
    w::column(ui)
        .width(150.0)
        .gap(4.0)
        .layout(|l| l.shrink = 0.0)
        .child(w::text(ui, "FreeSpeak").style(StylePatch::new().foreground(fg).weight(700.0).text_size(ui.theme().type_scale.title + 2.0)))
}

// ----- The tuning dial -----

struct Needle {
    shown: Cell<f32>,
    dragging: Cell<bool>,
    /// The rest timer counting down to going to the station.
    timer: Cell<Option<u64>>,
}

fn dial(ui: &Ui, fs: &Fs, rooms: Memo<Vec<Room>>, now: Memo<Option<Now>>) -> El {
    let keys = Memo::new(move || rooms.with(|v| v.iter().map(|r| (r.id, r.name.clone())).collect::<Vec<_>>()));
    let holder = ui.el("radio_dial_holder").column().layout(|l| {
        l.basis = Length::Px(0.0);
        l.min_width = Length::Px(0.0);
    });
    let (u, f) = (ui.clone(), fs.clone());
    kit::rebuild(holder, keys, move |h, keys| {
        let ids: Vec<u32> = keys.iter().map(|(id, _)| *id).collect();
        let _ = h.clone().child(band(&u, &f, rooms, now, ids));
    })
}

/// The station a needle position `t` (0 to 1) is nearest, of `n`.
pub fn nearest(t: f32, n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    ((t * n as f32 - 0.5).round().max(0.0) as usize).min(n - 1)
}

/// Where station `i` of `n` sits on the dial, 0 to 1.
pub fn spot(i: usize, n: usize) -> f32 {
    (i as f32 + 0.5) / n.max(1) as f32
}

/// The dial and the station keys under it, scrolling sideways together when the stations
/// need more room than the window has.
fn band(ui: &Ui, fs: &Fs, rooms: Memo<Vec<Room>>, now: Memo<Option<Now>>, ids: Vec<u32>) -> El {
    let unit = ui.theme().spacing.unit;
    let n = ids.len();
    let ids = Rc::new(ids);
    // Where the radio is: your voice room, else the open text room.
    let here = {
        let ids = ids.clone();
        Memo::new(move || {
            let (v, tx) = now.with(|n| n.as_ref().map_or((None, 0), |n| (n.voice_room, n.text_room)));
            let at = v.and_then(|v| ids.iter().position(|i| *i == v));
            at.or_else(|| ids.iter().position(|i| *i == tx)).unwrap_or(0)
        })
    };
    let selected = Signal::new(here.get_untracked().unwrap_or(0));
    let needle = Rc::new(Needle { shown: Cell::new(spot(selected.get_untracked().unwrap_or(0), n)), dragging: Cell::new(false), timer: Cell::new(None) });
    // Going somewhere else (from anywhere) moves the needle there, unless the person is tuning.
    {
        let nd = needle.clone();
        let _ = Effect::new(move || {
            let h = here.get();
            if nd.timer.get().is_none() && !nd.dragging.get() {
                selected.set_if_changed(h);
            }
        });
    }
    let go = {
        let (f, ids) = (fs.clone(), ids.clone());
        Rc::new(move |i: usize| {
            let Some(id) = ids.get(i).copied() else { return };
            if let Some(r) = untrack(|| rooms.with(|v| v.iter().find(|r| r.id == id).cloned())) {
                if !(r.here && r.voice) {
                    stage::enter(&f, &r);
                }
            }
        })
    };
    let el = ui.el("radio_dial").fill_width().height(124.0).focusable(true);
    let tune_to = {
        let (nd, go, ui2) = (needle.clone(), go.clone(), ui.clone());
        Rc::new(move |i: usize| {
            if n == 0 {
                return;
            }
            let i = i.min(n - 1);
            selected.set_if_changed(i);
            if let Some(old) = nd.timer.take() {
                ui2.cancel_timer(old);
            }
            let (nd2, go2) = (nd.clone(), go.clone());
            let id = ui2.after(REST, move || {
                nd2.timer.set(None);
                if selected.get_untracked().ok() == Some(i) {
                    go2(i);
                }
            });
            nd.timer.set(Some(id));
        })
    };
    let (nd, sel_paint) = (needle.clone(), selected);
    let el = el.paint(move |cx| paint_dial(cx, n, nd.shown.get(), sel_paint.get_untracked().unwrap_or(0)));
    let nd = needle.clone();
    let ticker_el = el.clone();
    let ticker = Ticker::new(&ticker_el, Clock::system(), move |dt| {
        if nd.dragging.get() {
            return Moved::default();
        }
        let target = spot(selected.get_untracked().unwrap_or(0), n);
        let shown = nd.shown.get();
        let next = smooth(shown, target, dt, Duration::from_millis(80), Duration::from_millis(80));
        nd.shown.set(next);
        Moved { changed: next != shown, pending: (next - target).abs() > 1e-4 }
    });
    let (nd, me, tk) = (needle.clone(), el.clone(), ticker.clone());
    let local = move |p: Point| -> Option<f32> {
        let b = me.bounds()?;
        let pad = 28.0;
        Some(((p.x - b.min.x - pad) / (b.width() - pad * 2.0).max(1.0)).clamp(0.0, 1.0))
    };
    let (t1, t2, t3, t4) = (tune_to.clone(), tune_to.clone(), tune_to.clone(), tune_to.clone());
    let me = el.clone();
    let el = el
        .on_pointer(move |e| match e.phase {
            PointerPhase::Down => {
                me.focus();
                if let Some(t) = local(e.position) {
                    nd.dragging.set(true);
                    nd.shown.set(t);
                    me.repaint();
                }
                true
            }
            PointerPhase::Move if nd.dragging.get() => {
                if let Some(t) = local(e.position) {
                    nd.shown.set(t);
                    me.repaint();
                }
                true
            }
            PointerPhase::Up | PointerPhase::Cancel if nd.dragging.replace(false) => {
                t1(nearest(nd.shown.get(), n));
                tk.kick();
                true
            }
            _ => false,
        })
        .on_wheel(move |e| {
            let d = if e.delta.y != 0.0 { -e.delta.y } else { e.delta.x };
            if d == 0.0 || n == 0 {
                return false;
            }
            let cur = selected.get_untracked().unwrap_or(0);
            t2(if d > 0.0 { cur + 1 } else { cur.saturating_sub(1) });
            true
        })
        .on_key(move |e| {
            if !e.pressed || n == 0 {
                return false;
            }
            let cur = selected.get_untracked().unwrap_or(0);
            let next = match e.key {
                Key::ArrowRight | Key::ArrowUp => cur + 1,
                Key::ArrowLeft | Key::ArrowDown => cur.saturating_sub(1),
                Key::Home => 0,
                Key::End => n - 1,
                _ => return false,
            };
            t3(next);
            true
        })
        .on_accessibility_action(move |a| {
            let cur = selected.get_untracked().unwrap_or(0);
            match a {
                Action::Increment => t4(cur + 1),
                Action::Decrement => t4(cur.saturating_sub(1)),
                _ => return false,
            }
            true
        });
    let (me, tk, ids2) = (el.clone(), ticker, ids.clone());
    let el = el.bind(move || {
        let i = selected.get();
        let name = ids2.get(i).and_then(|id| rooms.with(|v| v.iter().find(|r| r.id == *id).map(|r| r.name.clone()))).unwrap_or_default();
        let _ = me.clone().semantics(
            Semantics::new(Role::Slider)
                .label(t("Tuning dial").to_owned())
                .numeric(i as f64, 0.0, n.saturating_sub(1) as f64)
                .value(tf!("{}, {}", name, frequency(i, n)))
                .action(Action::Increment)
                .action(Action::Decrement),
        );
        me.repaint();
        if untrack(|| me.ui().reduced_motion()) {
            needle.shown.set(spot(i, n));
        } else {
            tk.kick();
        }
    });
    w::tooltip(&el, t("Turn to a station: drag the needle, scroll, or use the arrow keys. Resting on a station for half a second goes there."));

    // The station keys: equal widths, so each sits under its mark on the dial.
    let mut keys = w::row(ui).fill_width().gap(unit).align(Align::Stretch);
    for (i, id) in ids.iter().enumerate() {
        keys = keys.child(station_key(ui, fs, rooms, *id, i, n, selected, go.clone()));
    }
    let content = w::column(ui)
        .fill_width()
        .gap(unit)
        .layout(move |l| l.min_width = Length::Px(n as f32 * 104.0 + 56.0))
        .padding(Insets::symmetric(0.0, 0.0))
        .child(el)
        .child(keys.padding(Insets::symmetric(0.0, 22.0)));
    ui.el("radio_band")
        .scroll()
        .scroll_x()
        .column()
        .fill_width()
        .layout(|l| l.max_height = Length::Auto)
        .semantics(Semantics::new(Role::Group).label(t("Stations").to_owned()))
        .child(content)
}

fn paint_dial(cx: &mut PaintCx<'_>, n: usize, shown: f32, sel: usize) {
    let k = set(cx.theme);
    let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
    let pad = 28.0;
    let small = cx.theme.type_scale.small;
    // The glass window and its scale are static for a size and a station count.
    kit::once(cx, "radio-dial", n as u64, |cx| {
        if kit::nine(cx, ID, "dial_glass", 24, 22.0, r) {
            return;
        }
        let rad = CornerRadii::all(r.height() * 0.32);
        cx.list.fill_rounded(r, rad, kit::vgrad(r, k.glass.mix_oklab(k.face, 0.25), k.glass));
        cx.list.border(r, rad, 2.0, k.edge);
        // Inner bevel and a glass reflection across the top.
        cx.list.border(r.deflate(Insets::all(4.0)), CornerRadii::all(r.height() * 0.28), 1.0, Color::BLACK.with_alpha(0.5));
        let refl = Rect::new(r.min.x + 30.0, r.min.y + 8.0, r.max.x - 30.0, r.min.y + r.height() * 0.3);
        cx.list.fill_rounded(refl, CornerRadii::all(refl.height() / 2.0), kit::vgrad(refl, Color::WHITE.with_alpha(0.09), Color::WHITE.with_alpha(0.0)));
        // The scale: fine ticks, every fifth taller, on a gentle arc.
        let base = r.height() * 0.58;
        let arc = |x: f32| {
            let u = (x - r.width() / 2.0) / (r.width() / 2.0);
            base - (1.0 - u * u) * 10.0
        };
        let ticks = ((r.width() - pad * 2.0) / 9.0) as i32;
        for i in 0..=ticks {
            let x = pad + i as f32 * (r.width() - pad * 2.0) / ticks.max(1) as f32;
            let y = arc(x);
            let len = if i % 5 == 0 { 16.0 } else { 9.0 };
            cx.list.fill_rect(Rect::new(x - 0.75, y - len, x + 0.75, y), Brush::Solid(k.text.with_alpha(if i % 5 == 0 { 0.75 } else { 0.4 })));
        }
        // Each station: a bright mark and its frequency.
        for i in 0..n {
            let x = pad + spot(i, n) * (r.width() - pad * 2.0);
            let y = arc(x);
            cx.list.fill_rect(Rect::new(x - 1.25, y - 24.0, x + 1.25, y + 2.0), Brush::Solid(k.text.with_alpha(0.95)));
            let _ = cx.text(&frequency(i, n), Point::new(x, y + 8.0), Vec2::new(0.5, 0.0), TextPaint { size: small, weight: 600.0, color: k.text.with_alpha(0.7), mono: true });
        }
        // The band's end: a red lamp, as on the concept's dial.
        let end = Rect::new(r.max.x - 22.0, r.min.y + r.height() * 0.3, r.max.x - 8.0, r.min.y + r.height() * 0.62);
        cx.list.fill_rounded(end, CornerRadii::all(5.0), kit::vgrad(end, k.red.mix_oklab(Color::WHITE, 0.2), k.red.mix_oklab(Color::BLACK, 0.3)));
    });
    // The selected station's mark glows.
    if n > 0 {
        let x = pad + spot(sel, n) * (r.width() - pad * 2.0);
        kit::glow(cx, Rect::new(x - 2.0, r.height() * 0.3, x + 2.0, r.height() * 0.6), 2.0, k.glow.with_alpha(0.6), 10.0);
    }
    // The needle: a glowing line from below the glass up past the scale.
    let x = pad + shown.clamp(0.0, 1.0) * (r.width() - pad * 2.0);
    let top = Point::new(x + 6.0, r.min.y + 10.0);
    let bottom = Point::new(x - 6.0, r.max.y - 12.0);
    let mut p = Path::new();
    p.move_to(bottom);
    p.line_to(top);
    for (w, a) in [(10.0, 0.12), (6.0, 0.25), (3.0, 1.0)] {
        let mut s = Stroke::new(w);
        s.cap = StrokeCap::Round;
        cx.list.push(Item::StrokePath { path: p.clone(), stroke: s, brush: Brush::Solid(k.glow.with_alpha(a)) });
    }
    kit::circle(cx, bottom, 5.0, kit::radial(Point::new(bottom.x - 1.5, bottom.y - 1.5), 6.0, k.glow.mix_oklab(Color::WHITE, 0.5), k.glow));
}

#[allow(clippy::too_many_arguments)]
fn station_key(ui: &Ui, fs: &Fs, rooms: Memo<Vec<Room>>, id: u32, i: usize, n: usize, selected: Signal<usize>, go: Rc<dyn Fn(usize)>) -> El {
    let unit = ui.theme().spacing.unit;
    let room = Memo::new(move || rooms.with(|v| v.iter().find(|r| r.id == id).cloned()));
    let th = ui.theme();
    let k = set(&th);
    let fg = ensure_contrast(k.text, k.body, 7.0);
    let lit_bg = th.colors.card.mix_oklab(k.glow, 0.3);
    let lit_fg = ensure_contrast(k.text, lit_bg, 7.0);
    let name = room.get_untracked().ok().flatten().map(|r| r.name).unwrap_or_default();
    let detail = Memo::new(move || {
        room.with(|r| match r {
            Some(r) if r.voice && !r.people.is_empty() => tf!("{} · {}", frequency(i, n), tf!("{} listening", r.people.len())),
            Some(r) if !r.voice && r.unread > 0 => tf!("{} · {}", frequency(i, n), tf!("{} new", r.unread)),
            _ => frequency(i, n),
        })
    });
    let count = Memo::new(move || {
        room.with(|r| match r {
            Some(r) if r.voice && !r.people.is_empty() => tf!("{} listening", r.people.len()),
            Some(r) if !r.voice && r.unread > 0 => tf!("{} new", r.unread),
            _ => String::new(),
        })
    });
    let here = Memo::new(move || room.with(|r| r.as_ref().is_some_and(|r| r.here)));
    let el = ui
        .el("radio_station")
        .column()
        .grow(1.0)
        .layout(|l| {
            l.basis = Length::Px(0.0);
            l.min_width = Length::Px(0.0);
        })
        .align(Align::Center)
        .gap(1.0)
        .padding(Insets::symmetric(unit, unit))
        .child(w::text(ui, name.clone()).truncate().style(StylePatch::new().weight(700.0)))
        .child(w::text(ui, frequency(i, n)).truncate().style(StylePatch::new().text_size(th.type_scale.small).mono(true)))
        // Who is listening, or what's new, on a line of its own so a narrow dial keeps it whole.
        .child(w::text(ui, move || count.get()).truncate().style(StylePatch::new().text_size(th.type_scale.small)));
    let me = el.clone();
    let el = el.bind(move || {
        let on = here.get();
        let sel = selected.get() == i;
        let _ = me.clone().style(
            StylePatch::new()
                .background(if on { lit_bg } else { Color::TRANSPARENT })
                .foreground(if on { lit_fg } else { fg })
                .radius(8.0)
                .border(if sel { k.glow } else { Color::TRANSPARENT })
                .border_width(if sel { 2.0 } else { 0.0 }),
        );
    });
    let n2 = name.clone();
    let el = kit::press(
        el,
        move || {
            let base = tf!("{}, {}", n2, detail.get());
            if here.get() { tf!("{}, on now", base) } else { base }
        },
        || None,
        move || {
            selected.set_if_changed(i);
            go(i);
        },
    );
    w::tooltip(&el, room.get_untracked().ok().flatten().map_or_else(String::new, |r| if r.voice { t("A voice station: press to listen in and talk").to_owned() } else { t("A text station: press to read it").to_owned() }));
    stage::node_context(fs, el, id)
}

// ----- Presets: spaces and friends -----

fn initials(name: &str) -> String {
    crate::views::initials(name)
}

fn presets(ui: &Ui, fs: &Fs, column: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let places = stage::places(fs);
    let list = if column { ui.el("radio_presets").column() } else { ui.el("radio_presets").row() }.gap(unit * 2.0).padding(Insets::all(unit));
    let (u, f) = (ui.clone(), fs.clone());
    let list = kit::rebuild(list, places, move |h, places: &Vec<Place>| {
        for p in places {
            let _ = h.clone().child(preset(&u, &f, p));
        }
    });
    let scroller = ui.el("radio_preset_scroll").scroll();
    let scroller = if column { scroller.width(84.0).layout(|l| l.shrink = 0.0) } else { scroller.scroll_x().fill_width().layout(|l| l.max_height = Length::Auto) };
    scroller.semantics(Semantics::new(Role::Group).label(t("Presets").to_owned())).child(list)
}

fn preset(ui: &Ui, fs: &Fs, p: &Place) -> El {
    let th = ui.theme();
    let k = set(&th);
    let here = p.here;
    let bg = if here { th.colors.card.mix_oklab(k.glow, 0.4) } else { th.colors.card.mix_oklab(k.body, 0.4) };
    let fg = ensure_contrast(k.text, bg, 7.0);
    let el = ui
        .el("radio_preset")
        .row()
        .width(64.0)
        .height(48.0)
        .layout(|l| l.shrink = 0.0)
        .justify(Justify::Center)
        .align(Align::Center)
        .style(StylePatch::new().background(bg).foreground(fg).radius(14.0).border(if here { k.glow } else { k.edge }).border_width(if here { 2.0 } else { 1.0 }))
        .paint(move |cx| {
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            if here {
                kit::glow(cx, r, 14.0, k.glow.with_alpha(0.45), 14.0);
            }
            cx.list.fill_rounded(Rect::new(4.0, 2.0, cx.size.width - 4.0, cx.size.height * 0.45), CornerRadii::all(10.0), Brush::Solid(Color::WHITE.with_alpha(0.06)));
        })
        .child(w::text(ui, initials(&p.name)).style(StylePatch::new().weight(700.0).text_size(th.type_scale.body + 2.0).foreground(fg)));
    let (f, place) = (fs.clone(), p.clone());
    let name = if p.friend { tf!("{}, friend", p.name) } else { p.name.clone() };
    let name = if here { tf!("{}, on now", name) } else { name };
    let el = kit::press(el, move || name.clone(), move || Some(here), move || stage::go_to(&f, &place));
    w::tooltip(&el, p.name.clone());
    el
}

// ----- The VU meters -----

fn meters(ui: &Ui, fs: &Fs, people: Memo<Vec<Person>>, now: Memo<Option<Now>>, wide: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let leaves = kit::room_leaves(people, now);
    // On a tall window the meters stand tall, as in the picture, rather than sitting small in
    // the middle of the cabinet. Steps of 20, so a resize doesn't rebuild them every pixel.
    let room = fs.room_height;
    let tall = Memo::new(move || if wide { ((room.get() - 600.0).clamp(METER, METER_MAX) / 20.0).floor() * 20.0 } else { METER_NARROW });
    let keys = Memo::new(move || (leaves.get(), tall.get()));
    // Faces on one line: a name that wraps to two lines hangs below, not pushing its face up.
    let row = ui.el("radio_meters").row().gap(unit * if wide { 6.0 } else { 3.0 }).padding(Insets::all(unit * 3.0)).align(Align::Start);
    let (u, f) = (ui.clone(), fs.clone());
    let row = kit::rebuild(row, keys, move |h, (leaves, tall)| {
        if leaves.is_empty() {
            let _ = h.clone().child(
                w::column(&u)
                    .gap(unit * 2.0)
                    .padding(Insets::all(unit * 4.0))
                    .child(w::heading(&u, 3, t("Nothing on the air")))
                    .child(w::text(&u, t("Tune to a voice station to listen in and talk.")).variant("muted")),
            );
            return;
        }
        for leaf in leaves {
            let _ = h.clone().child(vu(&u, &f, people, *leaf, wide, *tall));
        }
    });
    let scroller = ui.el("radio_meter_scroll").scroll().scroll_x().row().fill_width().justify(Justify::Center).layout(|l| l.max_height = Length::Auto);
    let scroller = if wide { scroller.grow(1.0).layout(|l| l.min_height = Length::Px(0.0)).align(Align::Center) } else { scroller.layout(|l| l.shrink = 0.0) };
    scroller.semantics(Semantics::new(Role::Group).label(t("On the air").to_owned())).child(row)
}

/// A meter's height: the least on a desk window, the most on a tall one, and on a phone.
const METER: f32 = 180.0;
const METER_MAX: f32 = 400.0;
const METER_NARROW: f32 = 110.0;

fn vu(ui: &Ui, fs: &Fs, people: Memo<Vec<Person>>, leaf: u32, wide: bool, tall: f32) -> El {
    let unit = ui.theme().spacing.unit;
    let one = kit::one(people, leaf);
    let Some(first) = one.get_untracked().ok().flatten() else { return w::spacer(ui) };
    let name = kit::who(&first);
    let side = if wide { 72.0 } else { 52.0 };
    let pic = stage::avatar(ui, fs, &first.fp, &name, side - 8.0);
    let face = ui
        .el("radio_vu_face")
        .row()
        .width(side)
        .height(side)
        .justify(Justify::Center)
        .align(Align::Center)
        .paint(move |cx| {
            let k = set(cx.theme);
            let Some(p) = one.get() else { return };
            let c = Point::new(cx.size.width / 2.0, cx.size.height / 2.0);
            let r = cx.size.width / 2.0;
            if p.speaking {
                kit::glow(cx, Rect::new(c.x - r, c.y - r, c.x + r, c.y + r), r, k.glow.with_alpha(0.5), 16.0);
            }
            kit::circle(cx, c, r, Brush::Solid(k.glass));
            let mut s = Stroke::new(if p.speaking { 3.0 } else { 1.5 });
            s.cap = StrokeCap::Round;
            cx.list.push(Item::StrokePath { path: Path::circle(c, r - 1.5), stroke: s, brush: Brush::Solid(if p.speaking { k.glow } else { k.edge }) });
        })
        .child(pic.style(StylePatch::new().radius(side)));
    let vu_name = tf!("{} level", name);
    let bar = ui
        .el("radio_vu_bar")
        .width(if wide { 40.0 } else { 30.0 })
        .height(tall)
        .layout(|l| l.shrink = 0.0)
        .paint(move |cx| {
            let k = set(cx.theme);
            let Some(p) = one.get() else { return };
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            cx.list.fill_rounded(r, CornerRadii::all(6.0), Brush::Solid(k.glass));
            cx.list.border(r, CornerRadii::all(6.0), 1.0, k.edge);
            let off = k.glass.mix_oklab(k.face, 0.4);
            let colors = if p.muted_for_me || p.muted { [k.edge, k.edge, k.edge] } else { [k.glow, k.glow, cx.theme.colors.warn] };
            // Lamps keep about their size as the meter grows: more of them, not fatter ones.
            let lamps = ((cx.size.height - 10.0) / 10.5).floor().clamp(11.0, 22.0) as usize;
            kit::leds(cx, r.deflate(Insets::all(5.0)), lamps, p.level, colors, off, true, 3.0);
            if p.muted_for_me || p.muted {
                // A slash across the meter: silenced (for you, or their own mic).
                let mut l = Path::new();
                l.move_to(Point::new(4.0, cx.size.height - 8.0));
                l.line_to(Point::new(cx.size.width - 4.0, 8.0));
                let mut s = Stroke::new(2.5);
                s.cap = StrokeCap::Round;
                cx.list.push(Item::StrokePath { path: l, stroke: s, brush: Brush::Solid(k.red) });
            }
        })
        .semantics(move || Semantics::new(Role::Progress).label(vu_name.clone()).numeric(f64::from(one.with(|p| p.as_ref().map_or(0.0, |p| p.level))), 0.0, 1.0));
    let label = w::text(ui, name.clone())
        .style(StylePatch::new().weight(600.0).text_size(if wide { ui.theme().type_scale.body } else { ui.theme().type_scale.small }))
        .width(side + 24.0)
        .layout(|l| l.max_height = Length::Px(44.0))
        .clip();
    let col = ui
        .el("radio_vu")
        .column()
        .gap(unit * 2.0)
        .align(Align::Center)
        .layout(|l| l.shrink = 0.0)
        // Taller meters stand further apart, keeping the picture's proportions.
        .padding(Insets::symmetric(unit, unit * (1.0 + 2.0 * ((tall - METER) / (METER_MAX - METER)).max(0.0))))
        .child(face)
        .child(bar)
        .child(label);
    if first.you {
        return col.semantics(Semantics::new(Role::Group).label(name));
    }
    let col = kit::volume(col, fs, leaf, tf!("Volume for {}", name), one);
    w::tooltip(&col, move || one.with(|p| p.as_ref().map(|p| {
        let s = kit::state_words(p);
        let v = tf!("volume {}%", (p.volume * 100.0).round() as u32);
        if s.is_empty() { v } else { format!("{s}, {v}") }
    }).unwrap_or_default()));
    col
}

// ----- The receipt tape -----

fn tape(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let lines = stage::lines(fs);
    let keys = Memo::new(move || lines.with(|l| kit::msgs(l)));
    let roll = ui.el("radio_tape_roll").column().fill_width().gap(0.0);
    let (u, f) = (ui.clone(), fs.clone());
    let roll = kit::rebuild(roll, keys, move |h, msgs: &Vec<Msg>| {
        let more = stage::history_more(&f);
        let f2 = f.clone();
        let older = show(&u, move || more.get(), {
            let u = u.clone();
            move || {
                let f3 = f2.clone();
                w::button(&u, t("Print older messages"), move || stage::older(&f3)).variant("quiet").style(StylePatch::new().foreground(INK))
            }
        })
        .el();
        let _ = h.clone().child(older);
        let start = msgs.len().saturating_sub(120);
        let mut last = None;
        for m in &msgs[start..] {
            let slip = slip(&u, &f, m);
            last = Some(slip.clone());
            let _ = h.clone().child(slip);
        }
        if let Some(last) = last {
            // The tape rolls to its end; on a phone the page around it stays where it is.
            let _ = u.after(Duration::from_millis(30), move || {
                let mut at = last.parent();
                while let Some(p) = at {
                    if p.info().is_some_and(|i| i.clips) {
                        p.scroll_to(remedy_ui::core::Vec2::new(0.0, 1.0e7));
                        break;
                    }
                    at = p.parent();
                }
            });
        }
    });
    let scroll = w::scroll(ui).fill_width().child(roll);
    w::column(ui)
        .gap(unit * 2.0)
        .layout(|l| l.min_height = Length::Px(0.0))
        .child(
            ui.el("radio_tape")
                .column()
                .fill_width()
                .grow(1.0)
                .layout(|l| l.min_height = Length::Px(140.0))
                .padding(Insets { top: 14.0, bottom: 14.0, start: unit * 4.0, end: unit * 4.0 })
                .style(StylePatch::new().background(PAPER).foreground(INK))
                .paint(|cx| {
                    let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
                    if kit::slot(cx, ID, "tape", r) {
                        return;
                    }
                    kit::once(cx, "radio-tape", 0, |cx| {
                        // Paper fibres and torn edges, top and bottom.
                        for i in 0..((r.width() * r.height() / 90.0) as u32).min(9000) {
                            let x = kit::noise(i * 5 + 11) * r.width();
                            let y = kit::noise(i * 5 + 12) * r.height();
                            let a = kit::noise(i * 5 + 13) * 0.06;
                            cx.list.fill_rect(Rect::new(x, y, x + 1.5, y + 0.6), Brush::Solid(INK.with_alpha(a)));
                        }
                        let bg = set(cx.theme).body;
                        for (y0, down) in [(0.0, true), (r.height(), false)] {
                            let mut p = Path::new();
                            p.move_to(Point::new(0.0, y0));
                            let mut x = 0.0;
                            let mut i = 0u32;
                            while x < r.width() {
                                let d = 3.0 + kit::noise(i + if down { 7 } else { 91 }) * 5.0;
                                p.line_to(Point::new(x + 4.0, if down { y0 + d } else { y0 - d }));
                                p.line_to(Point::new(x + 8.0, y0));
                                x += 8.0;
                                i += 1;
                            }
                            p.close();
                            cx.list.push(Item::FillPath { path: p, brush: Brush::Solid(bg), even_odd: false });
                        }
                        // The curl of the roll's shadow down the end side.
                        cx.list.fill_rect(Rect::new(r.max.x - 10.0, 0.0, r.max.x, r.max.y), kit::hgrad(Rect::new(r.max.x - 10.0, 0.0, r.max.x, r.max.y), INK.with_alpha(0.0), INK.with_alpha(0.12)));
                    });
                })
                .semantics(Semantics::new(Role::Group).label(t("Receipt tape").to_owned()))
                .child(scroll),
        )
        .child(stage::composer(ui, fs))
}

use kit::Msg;

fn slip(ui: &Ui, fs: &Fs, m: &Msg) -> El {
    let unit = ui.theme().spacing.unit;
    let th = ui.theme();
    let ink = INK;
    let faint = ensure_contrast(INK.mix_oklab(PAPER, 0.35), PAPER, 4.5);
    let said = kit::plain(&m.line);
    let time = kit::hms(m.at);
    let mut col = ui
        .el("radio_slip")
        .column()
        .fill_width()
        .gap(2.0)
        .padding(Insets::symmetric(unit * 2.0, 0.0))
        .style(StylePatch::new().foreground(ink))
        .paint(|cx| {
            // A perforation under each slip.
            let y = cx.size.height - 0.5;
            let mut x = 0.0;
            while x < cx.size.width {
                cx.list.fill_rect(Rect::new(x, y, x + 4.0, y + 1.0), Brush::Solid(INK.with_alpha(0.25)));
                x += 7.0;
            }
        })
        .child(w::text(ui, time.clone()).style(StylePatch::new().mono(true).weight(700.0).foreground(faint).text_size(th.type_scale.small + 1.0)));
    let text = match &m.line {
        Line::System { .. } => said.clone(),
        _ if m.name.is_empty() => said.clone(),
        _ => format!("{}: {}", m.name, said),
    };
    col = col.child(w::text(ui, text.clone()).selectable(true).style(StylePatch::new().mono(true).foreground(ink)));
    if let Line::Text(l) = &m.line {
        crate::views::chat::attach_local_message_actions(fs, &col, l);
        if !l.reactions.is_empty() {
            let own = fs.with(|m| crate::views::session::with_session(m, |s| s.own_fp.clone()));
            let mut row = w::wrap(ui).gap(unit).padding(Insets { top: unit, bottom: 0.0, start: 0.0, end: 0.0 });
            for chip in &l.reactions {
                row = row.child(stamp(ui, fs, l.id, chip, &own));
            }
            col = col.child(row);
        }
    }
    col.semantics(Semantics::new(Role::ListItem).label(format!("{time}, {text}")))
}

/// A reaction stamped on the tape: an inked ring with the picture and count.
fn stamp(ui: &Ui, fs: &Fs, id: freespeak_core::bots::MessageId, chip: &crate::emoji::Chip, own: &str) -> El {
    let unit = ui.theme().spacing.unit;
    let mine = chip.who.iter().any(|f| f == own);
    let bg = if mine { PAPER.mix_oklab(INK, 0.1) } else { PAPER };
    let mut el = ui
        .el("radio_stamp")
        .row()
        .gap(unit)
        .align(Align::Center)
        .height(28.0)
        .padding(Insets::symmetric(0.0, unit * 2.0))
        .style(StylePatch::new().background(bg).foreground(INK).radius(14.0).border(INK.with_alpha(if mine { 0.9 } else { 0.45 })).border_width(if mine { 2.0 } else { 1.0 }));
    match kit::emoji(fs, &chip.emoji, 18.0) {
        Some(img) => el = el.child(w::image(ui, img, String::new()).width(18.0).height(18.0).semantics(Semantics::new(Role::Image).hidden(true))),
        None => el = el.child(w::text(ui, chip.emoji.chars().take(8).collect::<String>()).style(StylePatch::new().foreground(INK))),
    }
    let n = chip.who.len();
    el = el.child(w::text(ui, n.to_string()).style(StylePatch::new().foreground(INK).weight(700.0).mono(true)));
    let name = tf!("{} {}", kit::emoji_name(&chip.emoji), n);
    let (f, e) = (fs.clone(), chip.emoji.clone());
    let el = kit::press(el, move || name.clone(), move || Some(mine), move || stage::react(&f, id, &e));
    w::tooltip(&el, kit::emoji_name(&chip.emoji));
    el
}

// ----- The console -----

fn console(ui: &Ui, fs: &Fs, now: Memo<Option<Now>>, wide: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let th = ui.theme();
    // Mic and Deafen: switches that follow the session and flip it when the person flips them.
    let mic_on = Signal::new(now.get_untracked().ok().flatten().is_some_and(|n| !n.muted));
    let _ = Effect::new(move || {
        let on = now.with(|n| n.as_ref().is_some_and(|n| !n.muted));
        mic_on.set_if_changed(on);
    });
    let f1 = fs.clone();
    let _ = Effect::new(move || {
        let want = mic_on.get();
        if untrack(|| now.with(|n| n.as_ref().map(|n| !n.muted))) == Some(!want) {
            stage::toggle_mic(&f1);
        }
    });
    let mic = big_toggle(ui, move || kit::mic_name(&now.get()), mic_on, BigButtonOptions::default().look(ButtonLook::Switch).size(26.0).variant("ok"));
    w::tooltip(&mic, crate::stage::mic_tip(fs));
    let deaf = Signal::new(now.get_untracked().ok().flatten().is_some_and(|n| n.deafened));
    let _ = Effect::new(move || {
        let on = now.with(|n| n.as_ref().is_some_and(|n| n.deafened));
        deaf.set_if_changed(on);
    });
    let f2 = fs.clone();
    let _ = Effect::new(move || {
        let want = deaf.get();
        if untrack(|| now.with(|n| n.as_ref().map(|n| n.deafened))) == Some(!want) {
            stage::toggle_deafen(&f2);
        }
    });
    let deafen = big_toggle(ui, t("Deafen"), deaf, BigButtonOptions::default().look(ButtonLook::Switch).size(26.0).variant("danger"));
    w::tooltip(&deafen, t("Stop hearing everyone. Your microphone is not changed."));
    let toggles = w::column(ui).gap(unit * 2.0).child(mic).child(deafen);

    // How the microphone turns on: three band keys.
    let mut modes = w::row(ui).gap(unit).semantics(Semantics::new(Role::Group).label(t("Talk by").to_owned()));
    for m in kit::MODES {
        let th = th.clone();
        let bg_on = th.colors.card.mix_oklab(th.colors.accent, 0.45);
        let bg_off = th.colors.card;
        let fg_on = ensure_contrast(th.colors.text, bg_on, 4.5);
        let fg_off = ensure_contrast(th.colors.text, bg_off, 4.5);
        let key = ui.el("radio_mode").row().height(32.0).padding(Insets::symmetric(0.0, unit * 2.5)).align(Align::Center).child(w::text(ui, kit::mode_short(m)).style(StylePatch::new().weight(700.0).text_size(th.type_scale.small + 1.0)));
        let me = key.clone();
        let key = key.bind(move || {
            let on = now.with(|n| n.as_ref().is_some_and(|n| n.mode == m));
            let _ = me.clone().style(StylePatch::new().background(if on { bg_on } else { bg_off }).foreground(if on { fg_on } else { fg_off }).radius(8.0).border(if on { th.colors.accent } else { th.derive().line }).border_width(1.0));
        });
        let f = fs.clone();
        let key = kit::press(key, move || kit::mode_name(m), move || Some(now.with(|n| n.as_ref().is_some_and(|n| n.mode == m))), move || stage::set_mode(&f, m));
        modes = modes.child(key);
    }

    // The big round push-to-talk, in that mode; otherwise an on-air lamp in its place.
    let held = Signal::new(false);
    let f3 = fs.clone();
    let _ = Effect::new(move || {
        let down = held.get();
        untrack(|| stage::ptt(&f3, down));
    });
    let size = if wide { 96.0 } else { 76.0 };
    let u = ui.clone();
    let ptt = show(ui, move || now.with(|n| n.as_ref().is_some_and(|n| n.mode == VoiceMode::Ptt)), move || {
        big_button(&u, t("Hold to talk"), || {}, BigButtonOptions::default().look(ButtonLook::Round).size(size).variant("ok").held(held))
    })
    .el();

    // The scrambler lamp: lit while the session is end-to-end encrypted (always, in a
    // session), with a padlock in it and SCRAMBLED under it.
    let lamp = ui
        .el("radio_lock_lamp")
        .width(44.0)
        .height(44.0)
        .layout(|l| l.shrink = 0.0)
        .semantics(Semantics::new(Role::Image).hidden(true))
        .paint(|cx| {
            let k = set(cx.theme);
            let c = Point::new(cx.size.width / 2.0, cx.size.height / 2.0 - 2.0);
            let g = cx.theme.colors.danger;
            kit::glow(cx, Rect::new(c.x - 12.0, c.y - 12.0, c.x + 12.0, c.y + 12.0), 12.0, g.with_alpha(0.6), 18.0);
            kit::circle(cx, c, 14.0, Brush::Solid(k.glass));
            kit::circle(cx, c, 11.0, kit::radial(Point::new(c.x - 3.0, c.y - 3.0), 13.0, g.mix_oklab(Color::WHITE, 0.6), g));
            // Padlock in the lamp.
            let body = Rect::new(c.x - 5.0, c.y - 1.0, c.x + 5.0, c.y + 6.0);
            cx.list.fill_rounded(body, CornerRadii::all(1.5), Brush::Solid(k.glass.with_alpha(0.85)));
            let mut sh = Path::new();
            sh.move_to(Point::new(c.x - 3.5, c.y - 1.0));
            sh.line_to(Point::new(c.x - 3.5, c.y - 4.0));
            sh.quad_to(Point::new(c.x, c.y - 9.0), Point::new(c.x + 3.5, c.y - 4.0));
            sh.line_to(Point::new(c.x + 3.5, c.y - 1.0));
            cx.list.push(Item::StrokePath { path: sh, stroke: Stroke::new(1.6), brush: Brush::Solid(k.glass.with_alpha(0.85)) });
        });
    let scrambled_fg = ensure_contrast(th.colors.danger, th.colors.panel, 4.5);
    let lamp = w::column(ui)
        .gap(2.0)
        .align(Align::Center)
        .layout(|l| l.shrink = 0.0)
        .child(lamp)
        .child(w::text(ui, t("SCRAMBLED")).nowrap().style(StylePatch::new().foreground(scrambled_fg).weight(700.0).text_size(th.type_scale.small).mono(true)));
    w::tooltip(&lamp, t("End-to-end encrypted"));

    // The display: the safety number on a lit LCD, with FreeSpeak's mark. Pressing it opens
    // the full number and the host's fingerprint.
    let show_safety = Signal::new(false);
    let number = stage::safety_short(fs);
    let lcd = th.colors.ok.mix_oklab(th.colors.bg, 0.25);
    let lcd_fg = ensure_contrast(th.colors.bg.mix_oklab(Color::BLACK, 0.6), lcd, 7.0);
    let words = w::column(ui)
        .grow(1.0)
        .layout(|l| l.min_width = Length::Px(0.0))
        .child(w::text(ui, t("Safety number")).nowrap().truncate().style(StylePatch::new().foreground(lcd_fg).mono(true).text_size(if wide { th.type_scale.body + 2.0 } else { th.type_scale.small })))
        .child(w::text(ui, number.clone()).nowrap().truncate().style(StylePatch::new().foreground(lcd_fg).mono(true).weight(700.0).text_size(if wide { th.type_scale.title } else { th.type_scale.body })));
    let mark = match crate::icon::picture(48) {
        Some(img) => w::pixel_image(ui, img, String::new()).width(44.0).height(44.0).layout(|l| l.shrink = 0.0).semantics(Semantics::new(Role::Image).hidden(true)),
        None => w::spacer(ui),
    };
    let display = ui
        .el("radio_display")
        .row()
        .grow(1.0)
        .gap(unit * 2.0)
        .layout(|l| l.min_width = Length::Px(0.0))
        .padding(Insets::symmetric(unit * 1.5, unit * 2.5))
        .align(Align::Center)
        .style(StylePatch::new().background(lcd).radius(6.0).border(th.colors.bg).border_width(3.0))
        .paint(|cx| {
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            kit::glow(cx, r, 6.0, cx.theme.colors.ok.with_alpha(0.25), 12.0);
        })
        .child(words)
        .child(mark);
    let display = kit::press(display, move || tf!("End-to-end encrypted. Safety number {}", number.clone()), move || Some(show_safety.get()), move || show_safety.update(|o| *o = !*o));
    w::tooltip(&display, t("Press to see the full number and the host's fingerprint. Compare them with the others outside FreeSpeak."));
    // Theme, Invite and the full safety number when the display is pressed.
    let buttons = w::row(ui).gap(unit).align(Align::Center).layout(|l| l.shrink = 0.0).child(common::settings_button(ui, fs)).child(common::leave_button(ui, fs));
    let strip = stage::trust_strip_bare(ui, fs, show_safety).grow(1.0);
    let tools = if wide {
        w::row(ui).fill_width().gap(unit).align(Align::Center).child(buttons).child(strip)
    } else {
        w::column(ui).fill_width().gap(unit).child(buttons).child(strip)
    };
    let inner = if wide {
        w::row(ui)
            .fill_width()
            .gap(unit * 5.0)
            .align(Align::Center)
            .child(toggles)
            .child(w::column(ui).gap(unit * 2.0).child(modes).child(stage::share_controls(ui, fs)))
            .child(ptt)
            .child(lamp)
            .child(display)
    } else {
        w::column(ui)
            .fill_width()
            .gap(unit * 2.0)
            .child(w::row(ui).fill_width().gap(unit * 3.0).align(Align::Center).child(toggles).child(w::spacer(ui).grow(1.0)).child(ptt))
            .child(modes)
            .child(stage::share_controls(ui, fs))
            .child(w::row(ui).fill_width().gap(unit * 2.0).align(Align::Center).child(lamp).child(display))
    };
    ui.el("radio_console")
        .column()
        .fill_width()
        .gap(unit * 2.0)
        .layout(|l| l.shrink = 0.0)
        .padding(Insets::all(unit * 3.0))
        .style(StylePatch::new().background(th.colors.panel).radius(th.radii.large))
        .paint(|cx| {
            let k = set(cx.theme);
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            if kit::nine(cx, ID, "console", 24, 20.0, r) {
                return;
            }
            let rad = CornerRadii::all(cx.theme.radii.large);
            kit::once(cx, "radio-console", 0, |cx| {
                cx.list.fill_rounded(r, rad, kit::vgrad(r, k.face.mix_oklab(Color::WHITE, 0.05), k.face.mix_oklab(Color::BLACK, 0.12)));
                cx.list.border(r, rad, 1.0, k.edge);
                cx.list.fill_rect(Rect::new(16.0, 1.0, r.max.x - 16.0, 2.0), Brush::Solid(Color::WHITE.with_alpha(0.07)));
            });
        })
        .semantics(Semantics::new(Role::Group).label(t("Console").to_owned()))
        .child(inner)
        .child(tools)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stations_sit_evenly_and_the_needle_finds_the_nearest() {
        assert_eq!(nearest(spot(0, 4), 4), 0);
        assert_eq!(nearest(spot(3, 4), 4), 3);
        assert_eq!(nearest(0.0, 4), 0);
        assert_eq!(nearest(1.0, 4), 3);
        assert_eq!(nearest(0.5, 0), 0);
        assert_eq!(frequency(0, 1), "98.0");
    }
}
