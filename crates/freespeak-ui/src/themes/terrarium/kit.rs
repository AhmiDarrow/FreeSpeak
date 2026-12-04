//! What the Terrarium, Constellation and River stages share: art slots loaded from PNG files
//! when present (falling back to the art drawn in code), presses and holds for drawn
//! controls, the slow repaint that moves ambient art, rebuilding a part when its shape
//! changes, people as seats whose volume is dragged or keyed, the open room's messages in a
//! short form, and reactions that can be pressed.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use freespeak_core::voice::VoiceMode;
use remedy_ui::a11y::{Action, Role, Semantics};
use remedy_ui::core::{Color, CornerRadii, Point, Rect};
use remedy_ui::input::{Key, PointerPhase};
use remedy_ui::paint::{Image, Item, Sampling};
use remedy_ui::reactive::{untrack, Memo};
use remedy_ui::widgets as w;
use remedy_ui::{El, PaintCx, Ui};

use crate::fs::Fs;
use crate::lang::t;
use crate::stage::{self, Person};
use crate::views::chat::Line;

/// Drawing art slots (`themes::common::art`): each falls back to the art the theme draws in
/// code when no picture was supplied. Every slot is described in
/// `assets/themes/<id>/ASSETS.md`.
pub mod art {
    use super::*;
    use crate::themes::common;

    /// Draws `img` over `rect` (pixel art sampled by the nearest pixel).
    pub fn draw(cx: &mut PaintCx<'_>, img: &Image, rect: Rect, nearest: bool) {
        let sampling = if nearest { Sampling::Nearest } else { Sampling::Linear };
        cx.list.push(Item::Image { image: img.clone(), rect, radii: CornerRadii::ZERO, sampling });
    }

    /// Draws `slot` over `rect` when it was supplied; false when the code art should draw.
    pub fn slot(cx: &mut PaintCx<'_>, theme: &str, slot: &str, rect: Rect) -> bool {
        match common::art(theme, slot) {
            Some(img) => {
                draw(cx, &img, rect, false);
                true
            }
            None => false,
        }
    }

    /// Draws a nine-slice panel: the corners at their size (`inset` px of the picture), the
    /// edges stretched along, the middle stretched both ways.
    pub fn nine(cx: &mut PaintCx<'_>, theme: &str, slot: &str, inset: u32, rect: Rect) -> bool {
        let Some(parts) = common::art_nine(theme, slot, inset) else { return false };
        let i = (inset as f32).min(rect.width() / 2.0).min(rect.height() / 2.0).max(0.0);
        let dx = [rect.min.x, rect.min.x + i, rect.max.x - i, rect.max.x];
        let dy = [rect.min.y, rect.min.y + i, rect.max.y - i, rect.max.y];
        for (k, part) in parts.iter().enumerate() {
            let (r, c) = (k / 3, k % 3);
            let cell = Rect::new(dx[c], dy[r], dx[c + 1], dy[r + 1]);
            if cell.width() > 0.0 && cell.height() > 0.0 {
                draw(cx, part, cell, false);
            }
        }
        true
    }
}

/// A stable number from `s`: a person's colour, a constellation's shape.
pub fn hash(s: &str) -> u64 {
    // FNV-1a: stable across runs and platforms.
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// A small random-looking number in `0..1` from `seed` and `i`.
pub fn noise(seed: u64, i: u64) -> f32 {
    let mut x = seed ^ i.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    (x % 10_000) as f32 / 10_000.0
}

/// A colour from hue (0..1), saturation and lightness.
pub fn hsl(h: f32, s: f32, l: f32) -> Color {
    let a = s * l.min(1.0 - l);
    let f = |n: f32| {
        let k = (n + h * 12.0) % 12.0;
        l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    Color::new(f(0.0), f(8.0), f(4.0), 1.0)
}

/// `a` toward `b` by `t`.
pub fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color::new(a.r + (b.r - a.r) * t, a.g + (b.g - a.g) * t, a.b + (b.b - a.b) * t, a.a + (b.a - a.a) * t)
}

/// Makes `el` a button named by `label`: pressed by the pointer, Enter or Space, or a screen
/// reader's click.
pub fn press(el: El, label: impl Fn() -> String + 'static, on: impl Fn() + 'static) -> El {
    w::min_target(el).on_click(on).semantics(move || Semantics::new(Role::Button).label(label()).action(Action::Click))
}

/// A switch named by `label`, lit while `on()`; `on_press` flips it.
pub fn switch(el: El, label: impl Fn() -> String + 'static, on: impl Fn() -> bool + 'static, on_press: impl Fn() + 'static) -> El {
    let on = Rc::new(on);
    let (o1, o2) = (on.clone(), on);
    let el = w::min_target(el).on_click(on_press);
    let e2 = el.clone();
    el.bind(move || e2.state(remedy_ui::style::States::CHECKED, o1()))
        .semantics(move || Semantics::new(Role::Switch).label(label()).checked(o2()).action(Action::Click))
}

/// Hold to talk: talks while the pointer or Space is held on `el`, and a screen reader's
/// click talks until the next one.
pub fn hold(el: El, fs: &Fs, held: remedy_ui::reactive::Signal<bool>) -> El {
    let (f1, f2, f3) = (fs.clone(), fs.clone(), fs.clone());
    let set = move |f: &Fs, down: bool| {
        if untrack(|| held.get()) != down {
            held.set(down);
            stage::ptt(f, down);
        }
    };
    let e = w::min_target(el).focusable(true);
    // Lit by the talk key too, so it is seen to register.
    let (down, lit) = (stage::talk_key_down(fs), e.clone());
    let e = e.bind(move || lit.state(remedy_ui::style::States::CHECKED, down.get() || held.get()));
    e.on_pointer(move |e| match e.phase {
        PointerPhase::Down => {
            set(&f1, true);
            true
        }
        PointerPhase::Up | PointerPhase::Cancel => {
            set(&f1, false);
            true
        }
        _ => false,
    })
    .on_key(move |e| {
        if !matches!(e.key, Key::Space | Key::Enter) {
            return false;
        }
        set(&f2, e.pressed);
        true
    })
    .semantics(move || Semantics::new(Role::Button).label(t("Hold to talk")).checked(held.get()).action(Action::Click))
    .on_accessibility_action(move |a| {
        if a != Action::Click {
            return false;
        }
        let now = !untrack(|| held.get());
        set(&f3, now);
        true
    })
}

/// Seconds into the art's clock, or a still moment under reduced motion.
pub fn time(cx: &PaintCx<'_>) -> f32 {
    if cx.reduced_motion { 0.0 } else { cx.time.as_secs_f32() }
}

/// A holder that builds its content from `key` and builds it again when `key` changes.
pub fn rebuild<K: Clone + PartialEq + 'static>(holder: El, key: Memo<K>, build: impl Fn(&K) -> El + 'static) -> El {
    let h = holder.clone();
    holder.bind(move || {
        let k = key.get();
        untrack(|| {
            h.clear();
            let _ = h.clone().child(build(&k));
        });
    })
}

/// The microphone, deafen and the talk mode, kept current.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mic {
    pub muted: bool,
    pub deafened: bool,
    pub mode: VoiceMode,
    pub in_voice: bool,
}

pub fn mic(fs: &Fs) -> Memo<Mic> {
    let now = stage::now(fs);
    let settings = fs.revs.settings;
    let f = fs.clone();
    Memo::new(move || {
        settings.get();
        let mode = f.with(|m| m.settings.voice_mode);
        now.with(|n| match n {
            Some(n) => Mic { muted: n.muted, deafened: n.deafened, mode, in_voice: n.voice_room.is_some() },
            None => Mic { muted: false, deafened: false, mode, in_voice: false },
        })
    })
}

/// What a person's seat says: their name, (you), (bot), and what they are doing.
pub fn person_label(p: &Person) -> String {
    let mut s = p.name.clone();
    if p.you {
        s.push_str(t(" (you)"));
    }
    if p.bot {
        s.push_str(t(" (bot)"));
    }
    if p.speaking {
        s.push_str(", ");
        s.push_str(t("speaking"));
    }
    if p.muted {
        s.push_str(", ");
        s.push_str(t("Mic off"));
    }
    if p.muted_for_me {
        s.push_str(", ");
        s.push_str(t("silenced for you"));
    }
    if p.sharing {
        s.push_str(", ");
        s.push_str(t("sharing"));
    }
    s
}

/// The one person `leaf`, kept current.
pub fn person(people: Memo<Vec<Person>>, leaf: u32) -> Memo<Option<Person>> {
    Memo::new(move || people.with(|v| v.iter().find(|p| p.leaf == leaf).cloned()))
}

/// Makes `el` a person's seat: others are sliders of how loud they are for you (drag up or
/// down, arrow keys, or a screen reader's increment), you are a picture. `side` is how big the
/// person's picture is: the seat rides up and down by its volume in that measure, so a dragged
/// seat stays under the pointer and keeps its new place.
pub fn seat(el: El, fs: &Fs, one: Memo<Option<Person>>, side: f32) -> El {
    let me = untrack(|| one.with(|p| p.as_ref().is_some_and(|p| p.you)));
    let label = move || one.with(|p| p.as_ref().map(person_label).unwrap_or_default());
    if me {
        return el.semantics(move || Semantics::new(Role::Image).label(label()));
    }
    let leaf = untrack(|| one.with(|p| p.as_ref().map_or(0, |p| p.leaf)));
    let volume = move || one.with(|p| p.as_ref().map_or(1.0, |p| p.volume));
    let f1 = fs.clone();
    let start: Rc<Cell<Option<(f32, f32)>>> = Rc::default();
    let el = el.on_pointer(move |e| {
        match e.phase {
            // The main button drags; any other press is not the seat's.
            PointerPhase::Down if !e.buttons.contains(remedy_ui::input::Buttons::PRIMARY) => return false,
            PointerPhase::Down => start.set(Some((e.position.y, untrack(volume)))),
            PointerPhase::Move => {
                let Some((y0, v0)) = start.get() else { return false };
                stage::set_volume(&f1, leaf, crate::views::voice::dragged_volume(v0, e.position.y - y0, side));
            }
            _ => start.set(None),
        }
        true
    });
    let el = crate::views::voice::volume_keys(el, fs, leaf, true, label, volume, move || one.with(|p| p.as_ref().is_some_and(|p| p.muted_for_me)));
    w::tooltip(&el, move || crate::tf!("{}, volume {}%", label(), (volume() * 100.0).round() as u32));
    // Up by the lift and down by as much below, so what is around it does not move.
    let lift = Memo::new(move || crate::views::voice::seat_lift(volume(), side));
    let e2 = el.clone();
    el.bind(move || {
        let l = lift.get();
        let _ = e2.clone().layout(move |s| {
            s.margin.top = -l;
            s.margin.bottom = l;
        });
    })
}

/// One line of the open room in a short form.
#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub key: u64,
    pub name: String,
    pub fp: String,
    pub text: String,
    pub at: SystemTime,
    /// The line itself (FreeSpeak draws its body: [`body`]).
    pub line: Line,
    pub own: bool,
}

impl Said {
    /// Seconds since 1970, with milliseconds.
    pub fn secs(&self) -> f64 {
        self.at.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64()
    }

    /// "Name: text", for screen readers.
    pub fn spoken(&self) -> String {
        if self.name.is_empty() {
            self.text.clone()
        } else {
            format!("{}: {}", self.name, self.text)
        }
    }

    /// The time as hours and minutes, local.
    pub fn clock(&self) -> String {
        let unix = self.at.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64 + crate::model::local_utc_offset_secs();
        let m = unix.div_euclid(60);
        format!("{:02}:{:02}", m.div_euclid(60).rem_euclid(24), m.rem_euclid(60))
    }
}

/// "Older messages" under a list of the newest `shown` messages of `said`: shows more of
/// them, and asks the host for older ones while it has them.
pub fn older(ui: &Ui, fs: &Fs, said: Memo<Vec<Said>>, shown: remedy_ui::reactive::Signal<usize>) -> El {
    let more = stage::history_more(fs);
    let (u, f) = (ui.clone(), fs.clone());
    let hidden = move || said.with(|v| v.iter().filter(|s| !s.name.is_empty()).count()) > shown.get();
    remedy_ui::show(ui, move || more.get() || hidden(), move || {
        let f = f.clone();
        w::button(&u, t("Older messages"), move || {
            shown.update(|n| *n += 50);
            stage::older(&f);
        })
        .variant("quiet")
    })
    .el()
}

/// The open room's lines, short, in time order (a line without a time sits just after the
/// one before it).
pub fn said(fs: &Fs) -> Memo<Vec<Said>> {
    let lines = stage::lines(fs);
    Memo::new(move || {
        lines.with(|v| {
            let mut last = UNIX_EPOCH;
            v.iter()
                .enumerate()
                .map(|(i, l)| {
                    let mut s = said_of(l, i);
                    if s.at <= last {
                        s.at = last + Duration::from_millis(1);
                    }
                    last = s.at;
                    s
                })
                .collect()
        })
    })
}

fn said_of(l: &Line, i: usize) -> Said {
    match l {
        Line::Text(x) => Said {
            key: if x.id == [0u8; 16] { hash(&format!("t-{i}")) } else { hash(&format!("t{:?}", x.id)) },
            name: x.head.name.clone(),
            fp: x.head.fp.clone(),
            text: if x.deleted { t("This message was deleted.").to_owned() } else { x.text.clone() },
            at: x.head.at,
            line: l.clone(),
            own: x.own,
        },
        Line::File(f) => Said {
            key: hash(&format!("f{}", f.idx)),
            name: f.head.name.clone(),
            fp: f.head.fp.clone(),
            text: format!("📎 {}", f.filename),
            at: f.head.at,
            line: l.clone(),
            own: false,
        },
        Line::Transfer(x) => Said {
            key: hash(&format!("x{:?}{}", x.id.0, x.path.is_some())),
            name: x.head.name.clone(),
            fp: x.head.fp.clone(),
            text: format!("📎 {}", x.filename),
            at: x.head.at,
            line: l.clone(),
            own: x.outbound,
        },
        Line::System { n, text, at } => Said {
            key: hash(&format!("s{n}")),
            name: String::new(),
            fp: String::new(),
            text: text.clone(),
            at: *at,
            line: l.clone(),
            own: false,
        },
    }
}

/// A line's body: FreeSpeak's own for a text message (emoji, links, reactions) and a file
/// (with its controls), plain text for the rest.
pub fn body(ui: &Ui, fs: &Fs, s: &Said) -> El {
    match &s.line {
        Line::Text(l) => stage::message(ui, fs, l),
        l => stage::file(ui, fs, l).unwrap_or_else(|| w::text(ui, s.text.clone()).variant("muted")),
    }
}

/// `text` cut to `max` characters with an ellipsis.
pub fn short(text: &str, max: usize) -> String {
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= max {
        one
    } else {
        format!("{}…", one.chars().take(max.saturating_sub(1)).collect::<String>())
    }
}

/// The spaces and friends as a list of buttons that go there (a menu for stages whose
/// picture has no room for them all).
pub fn places_list(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let places = stage::places(fs);
    let (u, f) = (ui.clone(), fs.clone());
    let col = w::column(ui).gap(unit);
    let items = remedy_ui::reactive::Signal::new(Vec::new());
    let _ = remedy_ui::reactive::Effect::new(move || items.set(places.get()));
    w::for_each(&col, items, |p: &stage::Place| (p.id, p.here, p.name.clone()), move |p: &stage::Place| {
        let (f, p2) = (f.clone(), p.clone());
        let mut name = p.name.clone();
        if p.friend {
            name = crate::tf!("{} (friend)", name);
        }
        if p.here {
            name = crate::tf!("{}, you are here", name);
        }
        w::button(&u, name, move || stage::go_to(&f, &p2)).variant(if p.here { "primary" } else { "quiet" })
    })
}

/// A point on a circle.
pub fn on_circle(c: Point, r: f32, a: f32) -> Point {
    Point::new(c.x + r * a.cos(), c.y + r * a.sin())
}

/// Vector drawing for code art: fills, strokes, gradients and shapes.
pub mod pen {
    use remedy_ui::core::{Color, CornerRadii, Point, Rect};
    use remedy_ui::paint::{Brush, Item, Path, Stop, Stroke, StrokeCap, StrokeJoin};
    use remedy_ui::PaintCx;

    pub fn fill(cx: &mut PaintCx<'_>, path: Path, brush: Brush) {
        cx.list.push(Item::FillPath { path, brush, even_odd: false });
    }

    pub fn solid(cx: &mut PaintCx<'_>, path: Path, c: Color) {
        fill(cx, path, Brush::Solid(c));
    }

    pub fn stroke(cx: &mut PaintCx<'_>, path: Path, width: f32, c: Color) {
        let mut s = Stroke::new(width);
        s.cap = StrokeCap::Round;
        s.join = StrokeJoin::Round;
        cx.list.push(Item::StrokePath { path, stroke: s, brush: Brush::Solid(c) });
    }

    pub fn dashed(cx: &mut PaintCx<'_>, path: Path, width: f32, c: Color, dashes: Vec<f32>) {
        let mut s = Stroke::new(width);
        s.cap = StrokeCap::Round;
        s.join = StrokeJoin::Round;
        s.dashes = dashes;
        cx.list.push(Item::StrokePath { path, stroke: s, brush: Brush::Solid(c) });
    }

    pub fn stops(cs: &[(f32, Color)]) -> Vec<Stop> {
        cs.iter().map(|(o, c)| Stop { offset: *o, color: *c }).collect()
    }

    pub fn linear(a: Point, b: Point, cs: &[(f32, Color)]) -> Brush {
        Brush::Linear { start: a, end: b, stops: stops(cs) }
    }

    pub fn radial(c: Point, r: f32, cs: &[(f32, Color)]) -> Brush {
        Brush::Radial { center: c, radius: r.max(0.01), stops: stops(cs) }
    }

    /// A soft glow: `c` fading out over `r`.
    pub fn glow(cx: &mut PaintCx<'_>, at: Point, r: f32, c: Color) {
        fill(cx, Path::circle(at, r), Brush::Radial { center: at, radius: r, stops: crate::themes::common::falloff(c) });
    }

    pub fn rect(cx: &mut PaintCx<'_>, r: Rect, radius: f32, brush: Brush) {
        cx.list.push(Item::FillRect { rect: r, radii: CornerRadii::all(radius), brush });
    }

    pub fn circle(cx: &mut PaintCx<'_>, at: Point, r: f32, c: Color) {
        solid(cx, Path::circle(at, r), c);
    }

    /// An ellipse as a path.
    pub fn ellipse(c: Point, rx: f32, ry: f32) -> Path {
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

    /// A rounded rectangle as a path.
    pub fn rounded(r: Rect, rad: f32) -> Path {
        let rad = rad.min(r.width() / 2.0).min(r.height() / 2.0).max(0.0);
        let k = rad * 0.447_715;
        let (x0, y0, x1, y1) = (r.min.x, r.min.y, r.max.x, r.max.y);
        let mut p = Path::new();
        p.move_to(Point::new(x0 + rad, y0));
        p.line_to(Point::new(x1 - rad, y0));
        p.cubic_to(Point::new(x1 - k, y0), Point::new(x1, y0 + k), Point::new(x1, y0 + rad));
        p.line_to(Point::new(x1, y1 - rad));
        p.cubic_to(Point::new(x1, y1 - k), Point::new(x1 - k, y1), Point::new(x1 - rad, y1));
        p.line_to(Point::new(x0 + rad, y1));
        p.cubic_to(Point::new(x0 + k, y1), Point::new(x0, y1 - k), Point::new(x0, y1 - rad));
        p.line_to(Point::new(x0, y0 + rad));
        p.cubic_to(Point::new(x0, y0 + k), Point::new(x0 + k, y0), Point::new(x0 + rad, y0));
        p.close();
        p
    }

    /// A polyline through `pts`.
    pub fn poly(pts: &[Point], close: bool) -> Path {
        let mut p = Path::new();
        if let Some(first) = pts.first() {
            p.move_to(*first);
            for q in &pts[1..] {
                p.line_to(*q);
            }
            if close {
                p.close();
            }
        }
        p
    }

    /// A smooth curve through `pts` (Catmull-Rom as cubics).
    pub fn smooth(pts: &[Point], close: bool) -> Path {
        let mut p = Path::new();
        let n = pts.len();
        if n < 2 {
            return p;
        }
        let at = |i: isize| -> Point {
            if close {
                pts[i.rem_euclid(n as isize) as usize]
            } else {
                pts[i.clamp(0, n as isize - 1) as usize]
            }
        };
        p.move_to(pts[0]);
        let segs = if close { n } else { n - 1 };
        for i in 0..segs as isize {
            let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
            let c1 = Point::new(p1.x + (p2.x - p0.x) / 6.0, p1.y + (p2.y - p0.y) / 6.0);
            let c2 = Point::new(p2.x - (p3.x - p1.x) / 6.0, p2.y - (p3.y - p1.y) / 6.0);
            p.cubic_to(c1, c2, p2);
        }
        if close {
            p.close();
        }
        p
    }

    /// A leaf from `base` toward `tip`, `width` across at its widest.
    pub fn leaf(base: Point, tip: Point, width: f32) -> Path {
        let (dx, dy) = (tip.x - base.x, tip.y - base.y);
        let len = (dx * dx + dy * dy).sqrt().max(0.01);
        let (nx, ny) = (-dy / len * width / 2.0, dx / len * width / 2.0);
        let m1 = Point::new(base.x + dx * 0.35 + nx * 1.3, base.y + dy * 0.35 + ny * 1.3);
        let m2 = Point::new(base.x + dx * 0.35 - nx * 1.3, base.y + dy * 0.35 - ny * 1.3);
        let t1 = Point::new(base.x + dx * 0.8 + nx * 0.6, base.y + dy * 0.8 + ny * 0.6);
        let t2 = Point::new(base.x + dx * 0.8 - nx * 0.6, base.y + dy * 0.8 - ny * 0.6);
        let mut p = Path::new();
        p.move_to(base);
        p.cubic_to(m1, t1, tip);
        p.cubic_to(t2, m2, base);
        p.close();
        p
    }
}

/// Textures made pixel by pixel once and kept: nebulae, soil, wood grain, water. They are
/// small and drawn scaled, so the costly part runs once per size.
pub mod tex {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::Arc;

    use remedy_ui::core::Color;
    use remedy_ui::paint::Image;

    thread_local! {
        static MADE: RefCell<HashMap<String, Image>> = RefCell::new(HashMap::new());
    }

    /// The texture `key`, made by `f(x, y)` for each pixel (x and y in 0..1) the first time.
    pub fn make(key: &str, w: u32, h: u32, f: impl Fn(f32, f32) -> Color) -> Image {
        let key = &format!("{key}/{:x}", crate::themes::palette::salt());
        if let Some(img) = MADE.with(|m| m.borrow().get(key).cloned()) {
            return img;
        }
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let c = f((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
                let [r, g, b, a] = c.premultiplied();
                // Dark walls and nights hold few shades: no edges where one meets the next.
                let th = crate::themes::common::grain(x as i32, y as i32);
                let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + th) as u8;
                let a = q(a);
                px.extend_from_slice(&[q(r).min(a), q(g).min(a), q(b).min(a), a]);
            }
        }
        let img = Image::new(w, h, Arc::from(px));
        MADE.with(|m| m.borrow_mut().insert(key.to_owned(), img.clone()));
        img
    }

    fn lattice(seed: u32, x: i32, y: i32) -> f32 {
        let mut h = seed ^ (x as u32).wrapping_mul(0x27d4_eb2d) ^ (y as u32).wrapping_mul(0x1656_67b1);
        h = (h ^ (h >> 15)).wrapping_mul(0x2c1b_3c6d);
        h = (h ^ (h >> 12)).wrapping_mul(0x297a_2d39);
        h ^= h >> 15;
        (h & 0xffff) as f32 / 65535.0
    }

    /// Smooth value noise in 0..1.
    pub fn noise(seed: u32, x: f32, y: f32) -> f32 {
        let (xi, yi) = (x.floor() as i32, y.floor() as i32);
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let s = |t: f32| t * t * (3.0 - 2.0 * t);
        let (u, v) = (s(fx), s(fy));
        let a = lattice(seed, xi, yi);
        let b = lattice(seed, xi + 1, yi);
        let c = lattice(seed, xi, yi + 1);
        let d = lattice(seed, xi + 1, yi + 1);
        a + (b - a) * u + (c - a) * v + (a - b - c + d) * u * v
    }

    /// Fractal noise: `octaves` layers of [`noise`], each twice as fine and half as strong.
    pub fn fbm(seed: u32, x: f32, y: f32, octaves: u32) -> f32 {
        let (mut sum, mut amp, mut f, mut norm) = (0.0, 1.0, 1.0, 0.0);
        for o in 0..octaves {
            sum += noise(seed.wrapping_add(o * 101), x * f, y * f) * amp;
            norm += amp;
            amp *= 0.5;
            f *= 2.0;
        }
        sum / norm
    }

    /// One pixel's random number in 0..1 (sparkles, grain).
    pub fn grain(seed: u32, x: f32, y: f32, w: u32) -> f32 {
        lattice(seed, (x * w as f32) as i32, (y * w as f32) as i32)
    }
}

/// A signal that ticks once a second while `el` is in the window (for clocks), and `el`.
pub fn seconds(el: El) -> (El, remedy_ui::reactive::Signal<u64>) {
    let tick = remedy_ui::reactive::Signal::new(0u64);
    let alive = Rc::new(Cell::new(true));
    let a = alive.clone();
    let el = el.on_removed(move || a.set(false));
    // A timer once a second, not a frame callback: a clock must not keep the window drawing.
    fn arm(ui: Ui, tick: remedy_ui::reactive::Signal<u64>, alive: Rc<Cell<bool>>) {
        let u = ui.clone();
        let _ = ui.after(Duration::from_secs(1), move || {
            if alive.get() {
                tick.update(|t| *t += 1);
                arm(u.clone(), tick, alive);
            }
        });
    }
    arm(el.ui().clone(), tick, alive);
    (el, tick)
}
