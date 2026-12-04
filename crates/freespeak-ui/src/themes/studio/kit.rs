//! What the Studio, Radio and Arcade stages share: art slots drawn over code art, the people
//! of a room as the stage shows them, a person's volume by drag, wheel, keys and assistive
//! technology, named presses, and rebuilding a part when the set it shows changes.

use std::cell::Cell;
use std::rc::Rc;
use std::time::SystemTime;

use freespeak_core::voice::VoiceMode;
use remedy_ui::a11y::{Action, Role, Semantics};
use remedy_ui::core::{Color, CornerRadii, Point, Rect};
use remedy_ui::input::PointerPhase;
use remedy_ui::paint::{Brush, Image, Item, Path, Sampling, Stop};
use remedy_ui::reactive::{untrack, Memo};
use remedy_ui::style::States;
use remedy_ui::{El, PaintCx};

use crate::fs::Fs;
use crate::lang::t;
use crate::stage::{self, Now, Person};
use crate::themes::common;
use crate::views::chat::Line;
use crate::views::voice::MAX_VOLUME;

// ----- Art slots -----

/// Draws `img` stretched over `r` (nearest-pixel when `pixel`).
pub fn image(cx: &mut PaintCx<'_>, img: &Image, r: Rect, pixel: bool) {
    let sampling = if pixel { Sampling::Nearest } else { Sampling::Linear };
    cx.list.push(Item::Image { image: img.clone(), rect: r, radii: CornerRadii::ZERO, sampling });
}

/// Draws `theme`'s picture for `slot` over `r`, if there is one; `false` means draw the
/// code art instead.
pub fn slot(cx: &mut PaintCx<'_>, theme: &str, slot: &str, r: Rect) -> bool {
    match common::art(theme, slot) {
        Some(img) => {
            image(cx, &img, r, false);
            true
        }
        None => false,
    }
}

/// Draws `slot` as a nine-slice frame over `r`: the source cut `inset` pixels from each
/// edge, the corners drawn `edge` logical pixels square. `false` when there is no picture.
pub fn nine(cx: &mut PaintCx<'_>, theme: &str, slot: &str, inset: u32, edge: f32, r: Rect) -> bool {
    let Some(parts) = common::art_nine(theme, slot, inset) else { return false };
    let e = edge.min(r.width() / 2.0).min(r.height() / 2.0);
    let xs = [r.min.x, r.min.x + e, r.max.x - e, r.max.x];
    let ys = [r.min.y, r.min.y + e, r.max.y - e, r.max.y];
    for row in 0..3 {
        for col in 0..3 {
            let cell = Rect::new(xs[col], ys[row], xs[col + 1], ys[row + 1]);
            if cell.width() > 0.0 && cell.height() > 0.0 {
                image(cx, &parts[row * 3 + col], cell, false);
            }
        }
    }
    true
}

// ----- Drawing helpers for code art -----

pub fn vgrad(r: Rect, top: Color, bottom: Color) -> Brush {
    Brush::Linear {
        start: Point::new(r.min.x, r.min.y),
        end: Point::new(r.min.x, r.max.y),
        stops: vec![Stop { offset: 0.0, color: top }, Stop { offset: 1.0, color: bottom }],
    }
}

pub fn hgrad(r: Rect, left: Color, right: Color) -> Brush {
    Brush::Linear {
        start: Point::new(r.min.x, r.min.y),
        end: Point::new(r.max.x, r.min.y),
        stops: vec![Stop { offset: 0.0, color: left }, Stop { offset: 1.0, color: right }],
    }
}

pub fn radial(c: Point, radius: f32, inner: Color, outer: Color) -> Brush {
    Brush::Radial { center: c, radius, stops: vec![Stop { offset: 0.0, color: inner }, Stop { offset: 1.0, color: outer }] }
}

pub fn circle(cx: &mut PaintCx<'_>, c: Point, r: f32, brush: Brush) {
    cx.list.push(Item::FillPath { path: Path::circle(c, r), brush, even_odd: false });
}

/// A soft glow around `r` in `color`.
pub fn glow(cx: &mut PaintCx<'_>, r: Rect, radius: f32, color: Color, blur: f32) {
    cx.list.push(Item::Shadow { rect: r, radii: CornerRadii::all(radius), offset: remedy_ui::core::Vec2::ZERO, blur, spread: 0.0, color });
}

/// A screw head, for panels.
pub fn screw(cx: &mut PaintCx<'_>, c: Point, r: f32, metal: Color) {
    circle(cx, c, r, radial(Point::new(c.x - r * 0.3, c.y - r * 0.3), r * 1.4, metal.mix_oklab(Color::WHITE, 0.35), metal.mix_oklab(Color::BLACK, 0.45)));
    let mut p = Path::new();
    p.move_to(Point::new(c.x - r * 0.6, c.y + r * 0.2));
    p.line_to(Point::new(c.x + r * 0.6, c.y - r * 0.2));
    let s = remedy_ui::paint::Stroke::new((r * 0.25).max(1.0));
    cx.list.push(Item::StrokePath { path: p, stroke: s, brush: Brush::Solid(metal.mix_oklab(Color::BLACK, 0.6)) });
}

/// A stable colour for a person, from their key: hue from the fingerprint, at the
/// lightness and chroma given (Oklab-ish through HSL).
pub fn hue_of(fp: &str, s: f32, l: f32) -> Color {
    let h = fp.bytes().fold(2166136261u32, |h, b| (h ^ u32::from(b)).wrapping_mul(16777619));
    hsl((h % 360) as f32, s, l)
}

pub fn hsl(h: f32, s: f32, l: f32) -> Color {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h.rem_euclid(360.0)) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    Color::new(r + m, g + m, b + m, 1.0)
}

// ----- People and rooms -----

/// A person's name as read out: with "(you)" or "(bot)".
pub fn who(p: &Person) -> String {
    let mut s = p.name.clone();
    if p.you {
        s.push_str(t(" (you)"));
    }
    if p.bot {
        s.push_str(t(" (bot)"));
    }
    s
}

/// What a person is doing, for their name and tooltip: talking, microphone off, silenced
/// for you, soloed.
pub fn state_words(p: &Person) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if p.speaking {
        parts.push(t("talking"));
    }
    if p.muted {
        parts.push(t("microphone off"));
    }
    if p.muted_for_me {
        parts.push(t("silenced for you"));
    }
    if p.soloed {
        parts.push(t("soloed"));
    }
    if p.sharing {
        parts.push(t("sharing their screen"));
    }
    parts.join(", ")
}

/// The leaves of the people in your voice room, you first.
pub fn room_leaves(people: Memo<Vec<Person>>, now: Memo<Option<Now>>) -> Memo<Vec<u32>> {
    Memo::new(move || {
        let Some(room) = now.with(|n| n.as_ref().and_then(|n| n.voice_room)) else { return Vec::new() };
        people.with(|v| {
            let mut out: Vec<(bool, u32)> = v.iter().filter(|p| p.room == Some(room)).map(|p| (!p.you, p.leaf)).collect();
            out.sort_by_key(|(not_you, _)| *not_you);
            out.into_iter().map(|(_, l)| l).collect()
        })
    })
}

/// One person, kept current.
pub fn one(people: Memo<Vec<Person>>, leaf: u32) -> Memo<Option<Person>> {
    Memo::new(move || people.with(|v| v.iter().find(|p| p.leaf == leaf).cloned()))
}

/// Clears `holder` and builds it again with `build` whenever `keys` changes.
pub fn rebuild<K: Clone + PartialEq + 'static>(holder: El, keys: Memo<K>, build: impl Fn(&El, &K) + 'static) -> El {
    let h = holder.clone();
    holder.bind(move || {
        let k = keys.get();
        untrack(|| {
            h.clear();
            build(&h, &k);
        });
    })
}

/// Pixels of drag from silent to full (as Traditional's seats).
const DRAG_FOR_FULL: f32 = 120.0;

/// Makes `el` set `leaf`'s volume for you: drag up or down, the wheel, the keys of
/// [`crate::views::voice::volume_keys`] (Left and Right are left to the theme), and a slider
/// to assistive technology named `name`.
pub fn volume(el: El, fs: &Fs, leaf: u32, name: String, one: Memo<Option<Person>>) -> El {
    use crate::views::voice::{drag_snap, volume_keys, VOLUME_STEP};
    let vol = move || untrack(|| one.with(|p| p.as_ref().map_or(1.0, |p| p.volume)));
    let set = {
        let f = fs.clone();
        move |v: f32| stage::set_volume(&f, leaf, v.clamp(0.0, MAX_VOLUME))
    };
    let start: Rc<Cell<Option<(f32, f32)>>> = Rc::default();
    let (s1, s2) = (set.clone(), set);
    let me = el.clone();
    let el = el
        .on_pointer(move |e| match e.phase {
            // The main button drags; any other press is not the control's.
            PointerPhase::Down if !e.buttons.contains(remedy_ui::input::Buttons::PRIMARY) => false,
            PointerPhase::Down => {
                me.focus();
                start.set(Some((e.position.y, vol())));
                true
            }
            PointerPhase::Move => {
                let Some((y0, v0)) = start.get() else { return false };
                s1(drag_snap(v0 - (e.position.y - y0) / DRAG_FOR_FULL));
                true
            }
            _ => start.replace(None).is_some(),
        })
        .on_wheel(move |e| {
            let d = if e.delta.y != 0.0 { -e.delta.y } else { e.delta.x };
            if d == 0.0 {
                return false;
            }
            s2(((vol() + VOLUME_STEP * d.signum()) / VOLUME_STEP).round() * VOLUME_STEP);
            true
        });
    let volume = move || one.with(|p| p.as_ref().map_or(1.0, |p| p.volume));
    volume_keys(el, fs, leaf, false, move || name.clone(), volume, move || one.with(|p| p.as_ref().is_some_and(|p| p.muted_for_me)))
}

/// Makes `el` a button named by `name` that runs `f` (pointer, Enter, Space, assistive
/// technology), toggled when `checked` says so.
pub fn press(el: El, name: impl Fn() -> String + 'static, checked: impl Fn() -> Option<bool> + 'static, f: impl Fn() + 'static) -> El {
    let me = el.clone();
    el.on_click(f).semantics(move || {
        let s = Semantics::new(Role::Button).label(name()).action(Action::Click);
        match checked() {
            Some(c) => {
                me.state(States::CHECKED, c);
                s.checked(c)
            }
            None => s,
        }
    })
}

/// The microphone's name now ("Mic on" / "Mic off").
pub fn mic_name(now: &Option<Now>) -> String {
    if now.as_ref().is_some_and(|n| n.muted) { t("Mic off").to_owned() } else { t("Mic on").to_owned() }
}

/// The three ways the microphone turns on, with their short and long names.
pub const MODES: [VoiceMode; 3] = [VoiceMode::Ptt, VoiceMode::Vad, VoiceMode::Open];

pub fn mode_short(m: VoiceMode) -> &'static str {
    match m {
        VoiceMode::Ptt => "PTT",
        VoiceMode::Vad => "VAD",
        VoiceMode::Open => t("Open mic"),
    }
}

/// "Talk by push to talk", as the mode buttons are named.
pub fn mode_name(m: VoiceMode) -> String {
    let long = match m {
        VoiceMode::Ptt => t("push to talk"),
        VoiceMode::Vad => t("voice detection"),
        VoiceMode::Open => t("open microphone"),
    };
    crate::tf!("Talk by {}", long)
}

/// A reaction's picture (FreeSpeak's own emoji art) at `points`, when it is one of ours.
pub fn emoji(fs: &Fs, emoji: &str, points: f32) -> Option<Image> {
    let lib = freespeak_core::art::builtin();
    let (i, tone) = lib.resolve(emoji)?;
    fs.act_on(0, |m| m.art.glyph(i, tone, points, 2.0))
}

/// A reaction's spoken name (its shortcode, or the emoji itself).
pub fn emoji_name(emoji: &str) -> String {
    let lib = freespeak_core::art::builtin();
    lib.resolve(emoji).and_then(|(i, _)| lib.get(i)).map(freespeak_core::art::Glyph::shortcode).unwrap_or_else(|| emoji.to_owned())
}

/// Lit segments of a meter: `n` segments along `r` (bottom to top when `vertical`), lit up
/// to `level`, coloured by zone (`colors` for normal, loud, clipping), with unlit ones in
/// `off`. Each lit segment glows softly.
#[allow(clippy::too_many_arguments)]
pub fn leds(cx: &mut PaintCx<'_>, r: Rect, n: usize, level: f32, colors: [Color; 3], off: Color, vertical: bool, gap: f32) {
    let n = n.max(1);
    let len = if vertical { r.height() } else { r.width() };
    let seg = ((len - gap * (n as f32 - 1.0)) / n as f32).max(1.0);
    let lit = (level.clamp(0.0, 1.0) * n as f32).round() as usize;
    for i in 0..n {
        let a = i as f32 * (seg + gap);
        let cell = if vertical {
            Rect::new(r.min.x, r.max.y - a - seg, r.max.x, r.max.y - a)
        } else {
            Rect::new(r.min.x + a, r.min.y, r.min.x + a + seg, r.max.y)
        };
        let f = i as f32 / n as f32;
        let c = if f >= 0.85 { colors[2] } else if f >= 0.65 { colors[1] } else { colors[0] };
        let rad = CornerRadii::all((seg.min(if vertical { r.width() } else { r.height() }) * 0.25).min(2.0));
        if i < lit {
            glow(cx, cell, 2.0, c.with_alpha(0.55), 6.0);
            cx.list.fill_rounded(cell, rad, vgrad(cell, c.mix_oklab(Color::WHITE, 0.25), c));
        } else {
            cx.list.fill_rounded(cell, rad, Brush::Solid(off.mix_oklab(c, 0.12)));
        }
    }
}

/// A key for `PaintCx::cached`: the art's name and seed, and the skin colours it is drawn in.
pub fn key(name: &str, seed: u64, t: &remedy_ui::style::Theme) -> u64 {
    let c = &t.colors;
    let mut h = hash(name) ^ seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    for col in [c.bg, c.panel, c.card, c.text, c.muted, c.accent, c.ok, c.warn, c.danger] {
        for v in [col.r, col.g, col.b, col.a] {
            h = (h ^ u64::from(v.to_bits())).wrapping_mul(1_099_511_628_211);
        }
    }
    h
}

/// Draws static art once into a picture and reuses it until the skin, size or `seed` change.
pub fn once(cx: &mut PaintCx<'_>, name: &str, seed: u64, f: impl FnOnce(&mut PaintCx<'_>)) {
    let k = key(name, seed, cx.theme);
    cx.cached(k, f);
}

/// A seeded random number in 0..1 (stable art: grain, stars, brushed metal).
pub fn noise(seed: u32) -> f32 {
    let mut x = seed.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^= x >> 15;
    (x & 0x00FF_FFFF) as f32 / 16_777_216.0
}

/// Brushed metal over `r`: a base gradient and fine seeded streaks.
pub fn brushed(cx: &mut PaintCx<'_>, r: Rect, base: Color, seed: u32) {
    cx.list.fill_rect(r, vgrad(r, base.mix_oklab(Color::WHITE, 0.06), base.mix_oklab(Color::BLACK, 0.12)));
    let rows = (r.height() / 1.5) as u32;
    for i in 0..rows {
        let y = r.min.y + i as f32 * 1.5;
        let k = noise(seed ^ i.wrapping_mul(7919));
        let c = if k > 0.5 { Color::WHITE.with_alpha((k - 0.5) * 0.06) } else { Color::BLACK.with_alpha((0.5 - k) * 0.08) };
        let x0 = r.min.x + noise(seed ^ i.wrapping_mul(104_729)) * r.width() * 0.3;
        let x1 = r.max.x - noise(seed ^ i.wrapping_mul(1_299_709)) * r.width() * 0.3;
        cx.list.fill_rect(Rect::new(x0, y, x1, y + 0.75), Brush::Solid(c));
    }
}

// ----- Messages -----

/// A line of the open room, for stages that place messages themselves.
#[derive(Clone, Debug, PartialEq)]
pub struct Msg {
    pub key: u64,
    /// Seconds since the Unix epoch.
    pub secs: f64,
    pub at: SystemTime,
    pub name: String,
    pub fp: String,
    pub line: Line,
}

fn hash(s: &str) -> u64 {
    s.bytes().fold(1469598103934665603u64, |h, b| (h ^ u64::from(b)).wrapping_mul(1099511628211))
}

/// The open room's lines as placed messages, oldest first. Time only moves forward, so a line
/// never sits before the one above it.
pub fn msgs(lines: &[Line]) -> Vec<Msg> {
    let mut last = SystemTime::UNIX_EPOCH;
    let mut out = Vec::with_capacity(lines.len());
    for (i, l) in lines.iter().enumerate() {
        let (at, name, fp, key) = match l {
            Line::Text(x) => (x.head.at, x.head.name.clone(), x.head.fp.clone(), hash(&format!("t{:?}", x.id))),
            Line::File(x) => (x.head.at, x.head.name.clone(), x.head.fp.clone(), hash(&format!("f{}", x.idx))),
            Line::Transfer(x) => (x.head.at, x.head.name.clone(), x.head.fp.clone(), hash(&format!("x{:?}{}", x.id.0, x.path.is_some()))),
            Line::System { n, at, .. } => (*at, String::new(), String::new(), hash(&format!("s{n}-{i}"))),
        };
        // Time only moves forward on a track.
        let at = at.max(last);
        last = at;
        let secs = at.duration_since(SystemTime::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
        out.push(Msg { key, secs, at, name, fp, line: l.clone() });
    }
    out
}

/// What a line says, as plain words (for clips, tape and screen readers).
pub fn plain(l: &Line) -> String {
    match l {
        Line::Text(x) if x.deleted => t("This message was deleted.").to_owned(),
        Line::Text(x) => x.text.clone(),
        Line::File(x) => x.filename.clone(),
        Line::Transfer(x) => x.filename.clone(),
        Line::System { text, .. } => text.clone(),
    }
}

/// The time of day, with seconds (24-hour, as a receipt prints it).
pub fn hms(at: SystemTime) -> String {
    let unix = at.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    let local = unix + crate::model::local_utc_offset_secs();
    let s = local.rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_and_names() {
        let a = hue_of("abc", 0.6, 0.5);
        assert_eq!(a, hue_of("abc", 0.6, 0.5), "a person keeps their colour");
        let red = hsl(0.0, 1.0, 0.5);
        assert!((red.r - 1.0).abs() < 1e-4 && red.g.abs() < 1e-4);
        assert_eq!(hms(SystemTime::UNIX_EPOCH).len(), 8);
        assert!(mode_name(VoiceMode::Ptt).to_lowercase().contains("talk by"));
    }
}
