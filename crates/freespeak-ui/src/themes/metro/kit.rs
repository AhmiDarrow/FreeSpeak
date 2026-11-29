//! What Metro, Notebook and Tabletop share: art slots loaded from pictures when a theme's
//! art folder has them (code-drawn art otherwise), hand-drawn shapes, the voice controls
//! every stage carries, a person's volume from the keyboard and assistive technology, and
//! the words of a chat line.
//!
//! Art slots come from [`crate::themes::common::art`]; each theme's `ASSETS.md` in
//! `assets/themes/<id>/` lists its slots. A missing slot is drawn in code.


use std::time::SystemTime;

use freespeak_core::voice::VoiceMode;
use remedy_ui::a11y::{Action, Role, Semantics};
use remedy_ui::core::{Color, CornerRadii, Point, Rect, Vec2};
use remedy_ui::paint::{Brush, Image, Item, Path, Sampling, Stop, Stroke, StrokeCap, StrokeJoin};
use remedy_ui::reactive::{Effect, Memo, Signal};
use remedy_ui::style::States;
use remedy_ui::widgets as w;
use remedy_ui::{show, El, PaintCx, Ui};

use crate::fs::Fs;
use crate::lang::t;
use crate::stage;

// ----- Art slots (themes::common loads them; cut pieces are kept here) -----

/// The picture for `slot` of `theme`, when its art folder has one.
pub fn art(theme: &str, slot: &str) -> Option<Image> {
    crate::themes::common::art(theme, slot)
}

/// Frame `i` of a strip slot of `frames` cells side by side.
pub fn art_frame(theme: &str, slot: &str, frames: u32, i: u32) -> Option<Image> {
    let all = crate::themes::common::art_strip(theme, slot, frames)?;
    all.get(i as usize % all.len().max(1)).cloned()
}

/// Draws `img` into `r`.
pub fn draw(cx: &mut PaintCx<'_>, img: &Image, r: Rect, pixel: bool) {
    let sampling = if pixel { Sampling::Nearest } else { Sampling::Linear };
    cx.list.push(Item::Image { image: img.clone(), rect: r, radii: CornerRadii::all(0.0), sampling });
}

/// Draws a nine-slice slot over `r` (corners `edge` logical pixels); false when the slot
/// has no picture, so the caller draws its own.
pub fn draw_nine(cx: &mut PaintCx<'_>, theme: &str, slot: &str, inset: u32, edge: f32, r: Rect) -> bool {
    let Some(parts) = crate::themes::common::art_nine(theme, slot, inset) else { return false };
    let edge = edge.min(r.width() / 2.0).min(r.height() / 2.0).max(0.0);
    let xs = [r.min.x, r.min.x + edge, r.max.x - edge, r.max.x];
    let ys = [r.min.y, r.min.y + edge, r.max.y - edge, r.max.y];
    for (k, img) in parts.iter().enumerate() {
        let (i, j) = (k % 3, k / 3);
        let cell = Rect::new(xs[i], ys[j], xs[i + 1], ys[j + 1]);
        if cell.width() > 0.0 && cell.height() > 0.0 {
            draw(cx, img, cell, false);
        }
    }
    true
}

/// Draws slot `slot` over `r` when it exists; true when it did.
pub fn draw_slot(cx: &mut PaintCx<'_>, theme: &str, slot: &str, r: Rect) -> bool {
    match art(theme, slot) {
        Some(img) => {
            draw(cx, &img, r, false);
            true
        }
        None => false,
    }
}

// ----- Shapes -----

/// A steady pseudo-random number in -1 to 1 for `seed` and `i` (hand-drawn wobble that
/// stays the same from frame to frame).
pub fn jitter(seed: u32, i: u32) -> f32 {
    let mut x = seed.wrapping_mul(0x9E37_79B9) ^ i.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x % 20_001) as f32 / 10_000.0 - 1.0
}

/// A seed from a name.
pub fn seed_of(s: &str) -> u32 {
    s.bytes().fold(2_166_136_261u32, |h, b| (h ^ u32::from(b)).wrapping_mul(16_777_619))
}

/// A box drawn by hand: corners a little off and sides that bow, the pen running on past
/// the start.
pub fn hand_rect(r: Rect, seed: u32, amp: f32) -> Path {
    let j = |i: u32| jitter(seed, i) * amp;
    let c = [
        Point::new(r.min.x + j(1), r.min.y + j(2)),
        Point::new(r.max.x + j(3), r.min.y + j(4)),
        Point::new(r.max.x + j(5), r.max.y + j(6)),
        Point::new(r.min.x + j(7), r.max.y + j(8)),
    ];
    let mut p = Path::new();
    p.move_to(Point::new(c[0].x - amp, c[0].y + j(9) * 0.5));
    for k in 0..4 {
        let (a, b) = (c[k], c[(k + 1) % 4]);
        let mid = a.lerp(b, 0.5);
        let bow = Vec2::new(j(10 + k as u32), j(20 + k as u32));
        p.quad_to(Point::new(mid.x + bow.x, mid.y + bow.y), b);
    }
    let end = c[0].lerp(c[1], 0.12);
    p.line_to(Point::new(end.x, end.y + j(30) * 0.6));
    p
}

/// A circle drawn by hand: its radius wanders and the line overshoots where it started.
pub fn hand_circle(c: Point, rx: f32, ry: f32, seed: u32, amp: f32) -> Path {
    let n = 56;
    let turn = 1.06;
    let ph = jitter(seed, 1) * 3.0;
    let mut p = Path::new();
    for i in 0..=n {
        let f = i as f32 / n as f32;
        let a = f * std::f32::consts::TAU * turn + ph;
        let wob = (a * 2.0 + jitter(seed, 2) * 3.0).sin() * amp + (a * 3.0 + jitter(seed, 3)).sin() * amp * 0.5;
        let k = 1.0 + (f - 0.5) * 0.03;
        let pt = Point::new(c.x + (rx + wob) * k * a.cos(), c.y + (ry + wob) * k * a.sin());
        if i == 0 {
            p.move_to(pt);
        } else {
            p.line_to(pt);
        }
    }
    p
}

/// A blob: a circle whose edge bulges and runs in steady places (`amp` of its radius), as
/// wax or a drop of ink does.
pub fn blob(c: Point, r: f32, seed: u32, amp: f32) -> Path {
    let n = 72;
    let (p1, p2, p3) = (jitter(seed, 1) * 3.0, jitter(seed, 2) * 3.0, jitter(seed, 3) * 3.0);
    let mut p = Path::new();
    for i in 0..n {
        let a = std::f32::consts::TAU * i as f32 / n as f32;
        let k = 1.0 + amp * (0.55 * (a * 3.0 + p1).sin() + 0.3 * (a * 5.0 + p2).sin() + 0.15 * (a * 9.0 + p3).sin());
        let pt = Point::new(c.x + r * k * a.cos(), c.y + r * k * a.sin());
        if i == 0 {
            p.move_to(pt);
        } else {
            p.line_to(pt);
        }
    }
    p.close();
    p
}

/// A round-capped stroke of `path`.
pub fn ink(cx: &mut PaintCx<'_>, path: Path, width: f32, color: Color) {
    let mut s = Stroke::new(width);
    s.cap = StrokeCap::Round;
    s.join = StrokeJoin::Round;
    cx.list.push(Item::StrokePath { path, stroke: s, brush: Brush::Solid(color) });
}

/// A dashed round-capped stroke.
pub fn dashed(cx: &mut PaintCx<'_>, path: Path, width: f32, dashes: Vec<f32>, color: Color) {
    let mut s = Stroke::new(width);
    s.cap = StrokeCap::Round;
    s.dashes = dashes;
    cx.list.push(Item::StrokePath { path, stroke: s, brush: Brush::Solid(color) });
}

/// A filled path.
pub fn fill(cx: &mut PaintCx<'_>, path: Path, brush: Brush) {
    cx.list.push(Item::FillPath { path, brush, even_odd: false });
}

/// A soft shadow under a rounded box.
pub fn shadow(cx: &mut PaintCx<'_>, r: Rect, radius: f32, offset: Vec2, blur: f32, color: Color) {
    cx.list.push(Item::Shadow { rect: r, radii: CornerRadii::all(radius), offset, blur, spread: 0.0, color });
}

/// A vertical gradient over `r`.
pub fn vgrad(r: Rect, top: Color, bottom: Color) -> Brush {
    Brush::Linear { start: Point::new(r.min.x, r.min.y), end: Point::new(r.min.x, r.max.y), stops: vec![Stop { offset: 0.0, color: top }, Stop { offset: 1.0, color: bottom }] }
}

/// A radial glow around `c`.
pub fn glow(c: Point, radius: f32, inner: Color) -> Brush {
    Brush::Radial { center: c, radius, stops: vec![Stop { offset: 0.0, color: inner }, Stop { offset: 1.0, color: inner.with_alpha(0.0) }] }
}

/// Draws again while motion is allowed, at the rate Settings → Appearance → Animated
/// backgrounds gives (never, when that is Still or motion is reduced).
pub fn keep_moving(cx: &mut PaintCx<'_>) {
    let _ = cx.ambient_at(crate::themes::MOVING_FPS);
}

/// Seconds on the frame clock, or 0 under reduced motion (still art).
pub fn secs(cx: &PaintCx<'_>) -> f32 {
    if cx.reduced_motion { 0.0 } else { cx.time.as_secs_f32() }
}

/// A rotation of `angle` radians about `c`, pushed (pop with `PopTransform`).
pub fn rotate_about(cx: &mut PaintCx<'_>, c: Point, angle: f32) {
    use remedy_ui::paint::Affine;
    let a = Affine::translate(Vec2::new(-c.x, -c.y)).then(Affine::rotate(angle)).then(Affine::translate(Vec2::new(c.x, c.y)));
    cx.list.push(Item::PushTransform(a));
}

// ----- Words -----

/// The local time of day of `at`, as hours and minutes.
pub fn hhmm(at: SystemTime) -> String {
    let unix = at.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs() as i64 + crate::model::local_utc_offset_secs();
    let s = unix.rem_euclid(86_400);
    format!("{:02}:{:02}", s / 3600, s / 60 % 60)
}

/// A person's name as the ring says it: " (you)" and " (bot)" added.
pub fn name_of(p: &stage::Person) -> String {
    let mut s = p.name.clone();
    if p.you {
        s.push_str(t(" (you)"));
    }
    if p.bot {
        s.push_str(t(" (bot)"));
    }
    s
}

/// What a chat line says, short, for boards and screen readers.
pub fn line_words(l: &crate::views::chat::Line) -> Option<(String, String, SystemTime)> {
    use crate::views::chat::Line;
    match l {
        Line::Text(x) if x.deleted => Some((x.head.name.clone(), t("This message was deleted.").to_owned(), x.head.at)),
        Line::Text(x) => Some((x.head.name.clone(), crate::views::rich::plain(&x.text), x.head.at)),
        Line::File(f) => Some((f.head.name.clone(), f.filename.clone(), f.head.at)),
        Line::Transfer(x) => Some((x.head.name.clone(), x.filename.clone(), x.head.at)),
        Line::System { .. } => None,
    }
}

// ----- Controls -----

/// The voice controls every stage carries, each dressed by `deco`: the microphone ("Mic on"
/// or "Mic off", lit while live), Deafen (lit while on), how the microphone turns on ("Talk
/// by"), hold to talk while that is the way, and FreeSpeak's sharing buttons.
pub fn voice_controls(ui: &Ui, fs: &Fs, deco: &dyn Fn(El) -> El) -> Vec<El> {
    let now = stage::now(fs);
    let muted = Memo::new(move || now.with(|n| n.as_ref().is_some_and(|n| n.muted)));
    let deaf = Memo::new(move || now.with(|n| n.as_ref().is_some_and(|n| n.deafened)));
    let mode = Memo::new(move || now.with(|n| n.as_ref().map_or(VoiceMode::Vad, |n| n.mode)));
    let f = fs.clone();
    let mic = w::button(ui, move || if muted.get() { t("Mic off").to_owned() } else { t("Mic on").to_owned() }, move || stage::toggle_mic(&f));
    let m2 = mic.clone();
    let mic = mic.bind(move || m2.state(States::CHECKED, !muted.get()));
    w::tooltip(&mic, crate::stage::mic_tip(fs));
    let f = fs.clone();
    let deafen = w::button(ui, t("Deafen"), move || stage::toggle_deafen(&f));
    let d2 = deafen.clone();
    let deafen = deafen
        .bind(move || d2.state(States::CHECKED, deaf.get()))
        .semantics(move || Semantics::new(Role::Button).label(t("Deafen").to_owned()).checked(deaf.get()).action(Action::Click));
    w::tooltip(&deafen, t("Stop hearing everyone. Your microphone is not changed."));
    let modes = [VoiceMode::Ptt, VoiceMode::Vad, VoiceMode::Open];
    let idx = Signal::new(modes.iter().position(|x| *x == mode.get_untracked().unwrap_or(VoiceMode::Vad)).unwrap_or(1));
    let _ = Effect::new(move || {
        let i = modes.iter().position(|x| *x == mode.get()).unwrap_or(1);
        remedy_ui::reactive::untrack(|| if idx.get() != i { idx.set(i) });
    });
    let f = fs.clone();
    let _ = Effect::new(move || {
        let want = modes[idx.get().min(2)];
        remedy_ui::reactive::untrack(|| {
            if mode.get() != want {
                stage::set_mode(&f, want);
            }
        });
    });
    let seg = w::segmented(ui, t("Talk by"), &["PTT", "VAD", t("Open mic")], idx);
    let (u, f) = (ui.clone(), fs.clone());
    // Held by the pointer, Space or Enter; a screen reader's click talks until the next.
    let hold = show(ui, move || mode.get() == VoiceMode::Ptt, move || crate::themes::terrarium::kit::hold(w::button(&u, t("Hold to talk"), || {}), &f, Signal::new(false))).el();
    vec![deco(mic), deco(deafen), seg, hold, stage::share_controls(ui, fs)]
}

/// Makes `el` set how loud `leaf` is for you from the keyboard and assistive technology (a
/// slider named `label`), with Mute for me on Enter: the same as the ring's seats.
pub fn volume_slider(el: El, fs: &Fs, leaf: u32, label: String, volume: impl Fn() -> f32 + Clone + 'static, muted: impl Fn() -> bool + 'static) -> El {
    crate::views::voice::volume_keys(el, fs, leaf, true, move || label.clone(), volume, muted)
}

/// One person, kept current by leaf.
pub fn person(people: Memo<Vec<stage::Person>>, leaf: u32) -> Memo<Option<stage::Person>> {
    Memo::new(move || people.with(|v| v.iter().find(|p| p.leaf == leaf).cloned()))
}

/// The people in your voice room, you first.
pub fn in_my_room(people: &[stage::Person], room: Option<u32>) -> Vec<stage::Person> {
    let Some(room) = room else { return Vec::new() };
    let mut v: Vec<stage::Person> = people.iter().filter(|p| p.room == Some(room)).cloned().collect();
    v.sort_by_key(|p| !p.you);
    v
}

/// Rebuilds `holder`'s children from `make` whenever `key` changes.
pub fn rebuild<K: Clone + PartialEq + 'static>(holder: El, key: Memo<K>, make: impl Fn(&K) -> Vec<El> + 'static) -> El {
    let h = holder.clone();
    holder.bind(move || {
        let k = key.get();
        remedy_ui::reactive::untrack(|| {
            h.clear();
            for el in make(&k) {
                let _ = h.clone().child(el);
            }
        });
    })
}

/// Colours for a theme's own palette checks: the ratio of `a` on `b`.
pub fn ratio(a: Color, b: Color) -> f32 {
    a.contrast(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jitter_is_steady_and_in_range() {
        for i in 0..500 {
            let v = jitter(7, i);
            assert!((-1.0..=1.0).contains(&v));
            assert_eq!(v, jitter(7, i));
        }
        assert_ne!(seed_of("General"), seed_of("Lounge"));
    }

    #[test]
    fn missing_art_is_drawn_in_code() {
        assert!(art("no-such-theme", "nothing").is_none());
        assert!(art_frame("no-such-theme", "nothing", 4, 1).is_none());
    }
}
