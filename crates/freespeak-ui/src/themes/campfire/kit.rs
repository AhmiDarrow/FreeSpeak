//! The pixel-art kit Campfire, Treehouse and Harbor share: a small pixel canvas that
//! static art is drawn into once and kept as an image, seeded noise so procedural detail
//! is stable, people figures made from their key's fingerprint (so a person looks the same
//! in all three themes), state marks drawn as shapes (speaking, muted, deafened, you),
//! warm light pools, a ticker for ambient motion that stops under reduced motion, and the
//! parts of the screen the three themes lay out alike (the bars, the message panel, the
//! people popover, hotspots over the art).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use freespeak_core::voice::VoiceMode;
use remedy_ui::a11y::{Action, Role, Semantics};
use remedy_ui::core::{Color, CornerRadii, Insets, Point, Rect};
use remedy_ui::layout::{Align, Justify, Length};
use remedy_ui::paint::{Blend, Brush, Image, Item, Sampling, Stop};
use remedy_ui::reactive::{untrack, Effect, Memo, Signal};
use remedy_ui::style::{States, Style};
use remedy_ui::widgets as w;
use remedy_ui::{show, El, PaintCx, Ui, Window};

use crate::fs::Fs;
use crate::lang::t;
use crate::stage::{self, Now, Person, Room};
use crate::tf;
use crate::themes::common;

// ----- Colour -----

/// A colour written `0xRRGGBB`.
pub type Rgb = u32;

pub fn col(v: Rgb) -> Color {
    Color::rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

fn parts(v: Rgb) -> (f32, f32, f32) {
    (((v >> 16) & 255) as f32, ((v >> 8) & 255) as f32, (v & 255) as f32)
}

fn pack(r: f32, g: f32, b: f32) -> Rgb {
    let q = |v: f32| v.round().clamp(0.0, 255.0) as u32;
    (q(r) << 16) | (q(g) << 8) | q(b)
}

/// `a` mixed toward `b` by `k`.
pub fn mix(a: Rgb, b: Rgb, k: f32) -> Rgb {
    let ((ar, ag, ab), (br, bg, bb)) = (parts(a), parts(b));
    pack(ar + (br - ar) * k, ag + (bg - ag) * k, ab + (bb - ab) * k)
}

/// A darker tone of `v`, shifted toward blue-purple as shadows are in pixel art.
pub fn dark(v: Rgb, k: f32) -> Rgb {
    mix(mix(v, 0x1a1030, k * 0.35), 0x000000, k * 0.65)
}

/// A lighter tone of `v`, shifted toward warm yellow.
pub fn light(v: Rgb, k: f32) -> Rgb {
    mix(mix(v, 0xfff0b0, k * 0.5), 0xffffff, k * 0.2)
}

// ----- Seeded noise -----

/// A stable hash of text (FNV-1a).
pub fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// The `i`th number of the sequence `seed` (splitmix64).
pub fn rnd(seed: u64, i: u64) -> u64 {
    let mut z = seed.wrapping_add(i.wrapping_mul(0x9e37_79b9_7f4a_7c15)).wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// 0 to 1 from `rnd`.
pub fn fr(seed: u64, i: u64) -> f32 {
    (rnd(seed, i) >> 40) as f32 / (1u64 << 24) as f32
}

// ----- The pixel canvas -----

/// Pixels to draw static art into once: `0` is clear, otherwise `0xRRGGBBAA`.
#[derive(Clone)]
pub struct Canvas {
    pub w: i32,
    pub h: i32,
    px: Vec<u32>,
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Canvas {
        Canvas { w: w.max(1), h: h.max(1), px: vec![0; (w.max(1) * h.max(1)) as usize] }
    }

    fn at(&self, x: i32, y: i32) -> Option<usize> {
        (x >= 0 && y >= 0 && x < self.w && y < self.h).then(|| (y * self.w + x) as usize)
    }

    /// The colour at a pixel, if it is not clear.
    pub fn get(&self, x: i32, y: i32) -> Option<Rgb> {
        self.at(x, y).map(|i| self.px[i]).filter(|p| p & 255 > 0).map(|p| p >> 8)
    }

    pub fn set(&mut self, x: i32, y: i32, c: Rgb) {
        if let Some(i) = self.at(x, y) {
            self.px[i] = (c << 8) | 255;
        }
    }

    /// Mixes `c` over a pixel that is already drawn (light and shade on art).
    pub fn tint(&mut self, x: i32, y: i32, c: Rgb, k: f32) {
        if let Some(old) = self.get(x, y) {
            self.set(x, y, mix(old, c, k));
        }
    }

    pub fn clear(&mut self, x: i32, y: i32) {
        if let Some(i) = self.at(x, y) {
            self.px[i] = 0;
        }
    }

    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.set(xx, yy, c);
            }
        }
    }

    /// A rectangle in a checker of `a` and `b` (dithering between two tones).
    pub fn dither(&mut self, x: i32, y: i32, w: i32, h: i32, a: Rgb, b: Rgb) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.set(xx, yy, if (xx + yy) % 2 == 0 { a } else { b });
            }
        }
    }

    /// A vertical gradient through `ramp`, dithered where tones meet.
    pub fn gradient(&mut self, x: i32, y: i32, w: i32, h: i32, ramp: &[Rgb]) {
        if ramp.is_empty() || h <= 0 {
            return;
        }
        let n = ramp.len() as f32;
        for yy in 0..h {
            let f = yy as f32 / h as f32 * (n - 1.0);
            let (i, k) = (f.floor() as usize, f.fract());
            let (a, b) = (ramp[i.min(ramp.len() - 1)], ramp[(i + 1).min(ramp.len() - 1)]);
            for xx in 0..w {
                // Ordered (Bayer 2x2) dithering across the step.
                let th = [0.2, 0.6, 0.8, 0.4][((xx & 1) + 2 * (yy & 1)) as usize];
                self.set(x + xx, y + yy, if k > th { b } else { a });
            }
        }
    }

    pub fn hline(&mut self, x: i32, y: i32, w: i32, c: Rgb) {
        self.rect(x, y, w, 1, c);
    }

    pub fn vline(&mut self, x: i32, y: i32, h: i32, c: Rgb) {
        self.rect(x, y, 1, h, c);
    }

    pub fn ellipse(&mut self, cx: i32, cy: i32, rx: i32, ry: i32, c: Rgb) {
        let (rx, ry) = (rx.max(1) as f32, ry.max(1) as f32);
        for y in -(ry as i32)..=(ry as i32) {
            for x in -(rx as i32)..=(rx as i32) {
                let (fx, fy) = (x as f32 / (rx + 0.5), y as f32 / (ry + 0.5));
                if fx * fx + fy * fy <= 1.0 {
                    self.set(cx + x, cy + y, c);
                }
            }
        }
    }

    pub fn disc(&mut self, cx: i32, cy: i32, r: i32, c: Rgb) {
        self.ellipse(cx, cy, r, r, c);
    }

    pub fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: Rgb) {
        let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
        let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
        let (mut x, mut y, mut err) = (x0, y0, dx + dy);
        loop {
            self.set(x, y, c);
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    /// Draws `other` with its top left at `x`, `y`.
    pub fn blit(&mut self, other: &Canvas, x: i32, y: i32) {
        for yy in 0..other.h {
            for xx in 0..other.w {
                if let Some(c) = other.get(xx, yy) {
                    self.set(x + xx, y + yy, c);
                }
            }
        }
    }

    /// A one-pixel outline round everything drawn, in `c`: drawn on every side but the
    /// top, where the light comes from, which gets `top` (selective outlining).
    pub fn outline(&mut self, c: Rgb, top: Rgb) {
        let src = self.clone();
        for y in 0..self.h {
            for x in 0..self.w {
                if src.get(x, y).is_some() {
                    continue;
                }
                let below = src.get(x, y + 1).is_some();
                let side = src.get(x - 1, y).is_some() || src.get(x + 1, y).is_some() || src.get(x, y - 1).is_some();
                if side {
                    self.set(x, y, c);
                } else if below {
                    self.set(x, y, top);
                }
            }
        }
    }

    /// The canvas grown by `n` clear pixels on every side (room for an outline).
    pub fn pad(&self, n: i32) -> Canvas {
        let mut out = Canvas::new(self.w + 2 * n, self.h + 2 * n);
        out.blit(self, n, n);
        out
    }

    /// The canvas as a premultiplied image.
    pub fn image(&self) -> Image {
        let mut bytes = Vec::with_capacity(self.px.len() * 4);
        for p in &self.px {
            let a = p & 255;
            if a == 0 {
                bytes.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                let k = a as f32 / 255.0;
                let ch = |s: u32| (((p >> s) & 255) as f32 * k).round() as u8;
                bytes.extend_from_slice(&[ch(24), ch(16), ch(8), a as u8]);
            }
        }
        Image::new(self.w as u32, self.h as u32, Arc::from(bytes))
    }

    /// Pixel art written as rows of characters, each named in `pal` (others are clear).
    pub fn rows(pal: &[(char, Rgb)], rows: &[&str]) -> Canvas {
        let w = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0) as i32;
        let mut c = Canvas::new(w, rows.len() as i32);
        for (y, row) in rows.iter().enumerate() {
            for (x, ch) in row.chars().enumerate() {
                if let Some((_, v)) = pal.iter().find(|(k, _)| *k == ch) {
                    c.set(x as i32, y as i32, *v);
                }
            }
        }
        c
    }
}

// ----- Cached art -----

thread_local! {
    static CACHE: RefCell<HashMap<String, Image>> = RefCell::new(HashMap::new());
}

/// The image kept under `key`, made by `make` the first time.
pub fn cached(key: &str, make: impl FnOnce() -> Image) -> Image {
    if let Some(i) = CACHE.with(|c| c.borrow().get(key).cloned()) {
        return i;
    }
    let img = make();
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 4096 {
            c.clear();
        }
        c.insert(key.to_owned(), img.clone());
    });
    img
}

/// A named art slot of `theme`: the picture people put in `assets/themes/<theme>/<slot>.png`
/// (or their data folder's `themes/<theme>/`) when there is one, else FreeSpeak's own art,
/// drawn once by `make`. `variant` tells drawn variants apart (sizes, room counts).
pub fn slot(theme: &str, name: &str, variant: &str, make: impl FnOnce() -> Canvas) -> Image {
    common::art(theme, name).unwrap_or_else(|| cached(&format!("{theme}/{name}/{variant}"), || make().image()))
}

/// Frame `frame` of an animated slot: a horizontal strip of `frames` in the slot's picture
/// when there is one, else FreeSpeak's own frame drawn by `make`.
pub fn slot_frame(theme: &str, name: &str, frames: u32, frame: u32, variant: &str, make: impl FnOnce(u32) -> Canvas) -> Image {
    let f = frame % frames.max(1);
    if let Some(strip) = common::art_strip(theme, name, frames) {
        if let Some(img) = strip.get(f as usize) {
            return img.clone();
        }
    }
    cached(&format!("{theme}/{name}/{variant}/{f}"), || make(f).image())
}

// ----- Drawing on a stage layer (design units) -----

/// Draws `img` with its top left at `x`, `y`, `k` design units per art pixel.
pub fn put(cx: &mut PaintCx<'_>, img: &Image, x: f32, y: f32, k: f32) {
    let r = Rect::new(x, y, x + img.width as f32 * k, y + img.height as f32 * k);
    cx.list.push(Item::Image { image: img.clone(), rect: r, radii: CornerRadii::ZERO, sampling: Sampling::Nearest });
}

/// Draws `img` stretched over `r`.
pub fn put_in(cx: &mut PaintCx<'_>, img: &Image, r: Rect) {
    cx.list.push(Item::Image { image: img.clone(), rect: r, radii: CornerRadii::ZERO, sampling: Sampling::Nearest });
}

pub fn fill(cx: &mut PaintCx<'_>, x: f32, y: f32, w: f32, h: f32, c: Color) {
    cx.list.fill_rect(Rect::new(x, y, x + w, y + h), Brush::Solid(c));
}

/// A soft pool of light round `at`, screened over what is below so it lights the art.
pub fn glow(cx: &mut PaintCx<'_>, at: Point, rx: f32, ry: f32, c: Rgb, a: f32) {
    glows(cx, &[Glow { at, rx, ry, c, a }]);
}

/// One pool of light for [`glows`].
#[derive(Clone, Copy, Debug)]
pub struct Glow {
    pub at: Point,
    pub rx: f32,
    pub ry: f32,
    pub c: Rgb,
    pub a: f32,
}

/// Several pools of light screened over what is below in one blend (each blend is a pass
/// over the whole picture, so a camp's pools share one).
pub fn glows(cx: &mut PaintCx<'_>, all: &[Glow]) {
    if all.is_empty() {
        return;
    }
    cx.list.push(Item::PushLayer { opacity: 1.0, blend: Blend::Screen });
    for g in all {
        let (at, rx, ry, c, a) = (g.at, g.rx, g.ry, col(g.c), g.a);
        cx.list.push(Item::PushTransform(remedy_ui::paint::Affine::scale(1.0, ry / rx.max(0.01)).then(remedy_ui::paint::Affine::translate(remedy_ui::core::Vec2::new(0.0, at.y - at.y * ry / rx.max(0.01))))));
        cx.list.fill_rect(
            Rect::new(at.x - rx, at.y - rx, at.x + rx, at.y + rx),
            Brush::Radial {
                center: at,
                radius: rx,
                stops: vec![
                    Stop { offset: 0.0, color: c.with_alpha(a) },
                    Stop { offset: 0.35, color: c.with_alpha(a * 0.55) },
                    Stop { offset: 0.7, color: c.with_alpha(a * 0.15) },
                    Stop { offset: 1.0, color: c.with_alpha(0.0) },
                ],
            },
        );
        cx.list.push(Item::PopTransform);
    }
    cx.list.push(Item::PopLayer);
}

/// The night laid over a scene: darker away from the light (a vignette).
pub fn vignette(cx: &mut PaintCx<'_>, w: f32, h: f32, c: Rgb, a: f32) {
    let c = col(c);
    let r = (w * w + h * h).sqrt() * 0.62;
    cx.list.fill_rect(
        Rect::new(-w, -h, w * 2.0, h * 2.0),
        Brush::Radial {
            center: Point::new(w / 2.0, h / 2.0),
            radius: r,
            stops: vec![Stop { offset: 0.55, color: c.with_alpha(0.0) }, Stop { offset: 1.0, color: c.with_alpha(a) }],
        },
    );
}

// ----- Ambient time -----

/// A count that goes up every `every` while the stage is shown, the window is seen and
/// (for `ambient` motion) Settings → Appearance → Animated backgrounds lets it move: still
/// when that is Still or motion is reduced, and no faster than its rate (slower in Light, in
/// the background and on battery). It stops for good once `alive` is false.
pub fn ticker(ui: &Ui, every: Duration, ambient: bool) -> (Signal<u64>, Rc<Cell<bool>>) {
    let alive = Rc::new(Cell::new(true));
    (ticker_on(ui, every, ambient, alive.clone()), alive)
}

/// [`ticker`] stopped by a switch shared with others.
pub fn ticker_on(ui: &Ui, every: Duration, ambient: bool, alive: Rc<Cell<bool>>) -> Signal<u64> {
    let tick = Signal::new(0u64);
    fn arm(ui: Ui, tick: Signal<u64>, alive: Rc<Cell<bool>>, every: Duration, ambient: bool) {
        let u = ui.clone();
        // The engine's ambient rate is the setting: none while backgrounds hold still (then
        // this only looks again twice a second, and nothing is drawn).
        let rate = if ambient { ui.ambient().map(|r| r.interval) } else { Some(every) };
        let wait = rate.map_or(Duration::from_millis(500), |r| r.max(every));
        ui.after(wait, move || {
            if !alive.get() {
                return;
            }
            let still = ambient && (u.reduced_motion() || u.ambient().is_none());
            if !u.is_occluded() && !still {
                tick.update(|t| *t += 1);
            }
            arm(u.clone(), tick, alive, every, ambient);
        });
    }
    arm(ui.clone(), tick, alive, every, ambient);
    tick
}

/// The ambient phase for a painter: the tick, or 0 (and no repaint) under reduced motion.
pub fn phase(cx: &PaintCx<'_>, tick: Signal<u64>) -> u64 {
    if cx.reduced_motion {
        0
    } else {
        tick.get()
    }
}

// ----- People -----

/// How a person looks, from their key's fingerprint: the same in every pixel theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Look {
    pub skin: Rgb,
    pub hair: Rgb,
    pub style: u8,
    pub shirt: Rgb,
    pub pants: Rgb,
    pub cap: Rgb,
    pub bot: bool,
}

const SKINS: [Rgb; 6] = [0xf7d7b5, 0xebb98f, 0xd39a6a, 0xae7448, 0x8a5634, 0x60391f];
const HAIRS: [Rgb; 9] = [0x2a1c16, 0x4e3221, 0x7b4a26, 0xd9a54b, 0xb84a2a, 0x8d96a3, 0x3c5aa8, 0x7d4aa8, 0x1d1d26];
const SHIRTS: [Rgb; 12] = [0xc94a3f, 0x3f78c9, 0x4f9e4a, 0xe09b33, 0x8e55b0, 0x2a9d8f, 0xd8668e, 0xd9d2c0, 0x8a6a4a, 0x4a58b8, 0x6c8f2f, 0xa83a62];
const PANTS: [Rgb; 5] = [0x2d3b5a, 0x4a3828, 0x35353d, 0x55623a, 0x5a3048];

/// The look of the person with fingerprint `fp`.
pub fn look(fp: &str, bot: bool) -> Look {
    let h = hash(fp);
    let pick = |i: u64, n: usize| (rnd(h, i) % n as u64) as usize;
    Look {
        skin: SKINS[pick(1, SKINS.len())],
        hair: HAIRS[pick(2, HAIRS.len())],
        style: pick(3, 5) as u8,
        shirt: SHIRTS[pick(4, SHIRTS.len())],
        pants: PANTS[pick(5, PANTS.len())],
        cap: SHIRTS[pick(6, SHIRTS.len())],
        bot,
    }
}

/// A figure's pose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pose {
    Stand,
    /// Walking; the frame picks the stride.
    Walk(u8),
    /// Sitting, facing you.
    Sit,
    /// Sitting with their back to you.
    SitBack,
}

fn head_rows(style: u8, back: bool, bot: bool) -> [&'static str; 5] {
    if bot {
        return if back {
            ["...a...", ".ggggg.", ".gGGGg.", ".gGGGg.", ".GGGGG."]
        } else {
            ["...a...", ".ggggg.", ".gkgkg.", ".gGGGg.", ".GgggG."]
        };
    }
    match (style, back) {
        (1, false) => ["..hhh..", ".hhhhH.", "hhsssHh", "hsesesH", "hsssSSH"],
        (1, true) => ["..hhh..", ".hhhhH.", "hhhhhHh", "hhhhhHH", "hhhhHHH"],
        (2, false) => [".h.h.h.", "hhhhhhH", ".hsssH.", ".seseS.", ".sssSS."],
        (2, true) => [".h.h.h.", "hhhhhhH", ".hhhhH.", ".hhhhH.", ".hhhHH."],
        (3, false) => ["..ccc..", ".ccccC.", "ccccccC", ".seseS.", ".sssSS."],
        (3, true) => ["..ccc..", ".ccccC.", ".ccccC.", ".hhhhH.", ".hhhHH."],
        (4, false) => ["..hh...", ".hhhhH.", ".hsssH.", ".seseS.", ".sssSS."],
        (4, true) => ["..hh...", ".hhhhH.", ".hhhhH.", ".hhhhH.", ".hhhHH."],
        (_, false) => ["..hhh..", ".hhhhH.", ".hsssH.", ".seseS.", ".sssSS."],
        (_, true) => ["..hhh..", ".hhhhH.", ".hhhhH.", ".hhhhH.", ".hhhHH."],
    }
}

/// A figure, 9 by 13 or 14 pixels with its outline, feet at the bottom middle.
pub fn figure(look: Look, pose: Pose, mouth_open: bool) -> Image {
    let key = format!("fig/{look:?}/{pose:?}/{mouth_open}");
    cached(&key, || {
        let back = pose == Pose::SitBack;
        let mut rows: Vec<&str> = head_rows(look.style, back, look.bot).to_vec();
        let long = look.style == 1 && !look.bot;
        rows.push(match (look.bot, back, mouth_open, long) {
            (true, true, _, _) => "..ggg..",
            (true, false, true, _) => "..gmg..",
            (true, false, false, _) => "..gGg..",
            (false, true, _, true) => "hhsSshh",
            (false, true, _, false) => "..sSs..",
            (false, false, true, true) => "h.sms.h",
            (false, false, false, true) => "h.sSs.h",
            (false, false, true, false) => "..sms..",
            (false, false, false, false) => "..sSs..",
        });
        rows.push(if long { "httttTh" } else { ".ttttT." });
        rows.push("tttttTT");
        match pose {
            Pose::Stand => rows.extend([if back { ".ttttT." } else { "s.ttT.S" }, ".pp.pP.", ".pp.pP.", ".bb.bb."]),
            Pose::Walk(f) => {
                rows.push("s.ttT.S");
                if f % 2 == 0 {
                    rows.extend([".pp.pP.", "pp...pP", "bb...bb"]);
                } else {
                    rows.extend(["..ppP..", "..pPp..", "..bbb.."]);
                }
            }
            Pose::Sit => rows.extend(["s.ttT.S", "ppppppP", ".bb.bb."]),
            Pose::SitBack => rows.extend([".ttttT.", "ppppppP"]),
        }
        let pal = [
            ('h', look.hair),
            ('H', dark(look.hair, 0.35)),
            ('s', look.skin),
            ('S', dark(look.skin, 0.22)),
            ('e', 0x1b1424),
            ('m', 0x6a1c22),
            ('t', look.shirt),
            ('T', dark(look.shirt, 0.3)),
            ('p', look.pants),
            ('P', dark(look.pants, 0.3)),
            ('b', 0x24170f),
            ('c', look.cap),
            ('C', dark(look.cap, 0.3)),
            ('a', 0xff5a4e),
            ('g', 0xb9c6cf),
            ('G', 0x7d8c98),
            ('k', 0x6ff5ff),
        ];
        let mut c = Canvas::rows(&pal, &rows).pad(1);
        c.outline(0x170f0b, 0x2a1c14);
        c.image()
    })
}

/// A person's face alone, for name tags and message cards.
pub fn face(look: Look) -> Image {
    cached(&format!("face/{look:?}"), || {
        let mut rows: Vec<&str> = head_rows(look.style, false, look.bot).to_vec();
        rows.push(if look.bot { "..gGg.." } else { "..sSs.." });
        let pal = [
            ('h', look.hair),
            ('H', dark(look.hair, 0.35)),
            ('s', look.skin),
            ('S', dark(look.skin, 0.22)),
            ('e', 0x1b1424),
            ('c', look.cap),
            ('C', dark(look.cap, 0.3)),
            ('a', 0xff5a4e),
            ('g', 0xb9c6cf),
            ('G', 0x7d8c98),
            ('k', 0x6ff5ff),
        ];
        let mut c = Canvas::rows(&pal, &rows).pad(1);
        c.outline(0x170f0b, 0x2a1c14);
        c.image()
    })
}

/// A small mark over a head: what a person's state is, as a shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mark {
    /// Microphone off (yours) or silenced for you.
    Muted,
    /// Deafened (yours).
    Deaf,
    /// Sharing their screen.
    Sharing,
    /// You.
    You,
}

pub fn mark(m: Mark) -> Image {
    cached(&format!("mark/{m:?}"), || {
        let mut c = Canvas::new(9, 9);
        match m {
            Mark::Muted | Mark::Deaf => {
                c.ellipse(4, 4, 4, 4, 0x3a0d12);
                if m == Mark::Muted {
                    c.rect(3, 1, 3, 4, 0xf4ece0);
                    c.set(2, 4, 0xf4ece0);
                    c.set(6, 4, 0xf4ece0);
                    c.rect(3, 5, 3, 1, 0xf4ece0);
                    c.set(4, 6, 0xf4ece0);
                    c.rect(3, 7, 3, 1, 0xf4ece0);
                } else {
                    c.hline(3, 1, 3, 0xf4ece0);
                    c.set(2, 2, 0xf4ece0);
                    c.set(6, 2, 0xf4ece0);
                    c.vline(1, 3, 2, 0xf4ece0);
                    c.vline(7, 3, 2, 0xf4ece0);
                    c.rect(1, 5, 2, 2, 0xf4ece0);
                    c.rect(6, 5, 2, 2, 0xf4ece0);
                }
                c.line(1, 1, 7, 7, 0xff4b4b);
                c.line(2, 1, 7, 6, 0xff4b4b);
            }
            Mark::Sharing => {
                c.rect(0, 1, 9, 6, 0x0f1c2c);
                c.rect(1, 2, 7, 4, 0x58b8ff);
                c.rect(2, 3, 3, 1, 0xd8f0ff);
                c.rect(3, 7, 3, 1, 0x0f1c2c);
            }
            Mark::You => {
                c = Canvas::rows(&[('y', 0xffd34a), ('Y', 0xc98a1c), ('k', 0x2a1808)], &["kkkkkkk", "kyyyyYk", ".kyyYk.", "..kYk..", "...k..."]);
            }
        }
        c.image()
    })
}

/// What a figure is doing now, for drawing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Doing {
    pub speaking: bool,
    pub muted: bool,
    pub deaf: bool,
    pub sharing: bool,
    pub you: bool,
}

impl Doing {
    pub fn of(p: &Person, now: Option<&Now>) -> Doing {
        Doing {
            speaking: p.speaking,
            muted: (p.you && p.muted) || p.muted_for_me,
            deaf: p.you && now.is_some_and(|n| n.deafened),
            sharing: p.sharing,
            you: p.you,
        }
    }
}

/// Draws a person with their feet at `x`, `y` (design units), `k` units per art pixel, with
/// the marks for what they are doing: rings of sound while they talk, a crossed microphone
/// or headphones, a screen while sharing, and an arrow over you.
#[allow(clippy::too_many_arguments)]
pub fn person(cx: &mut PaintCx<'_>, look: Look, pose: Pose, doing: Doing, x: f32, y: f32, k: f32, phase: u64) {
    let mouth = doing.speaking && (phase.is_multiple_of(2) || cx.reduced_motion);
    let img = figure(look, pose, mouth);
    let (w, h) = (img.width as f32 * k, img.height as f32 * k);
    let left = (x - w / 2.0).round();
    let top = (y - h).round();
    if doing.speaking {
        // A lit ring on the ground under whoever talks.
        glow(cx, Point::new(x, y - k), w * 0.9, w * 0.35, 0xfff1a8, 0.55);
    }
    put(cx, &img, left, top, k);
    if doing.speaking {
        // Sound: arcs to the side of the head, growing as they talk.
        let big = !phase.is_multiple_of(3) || cx.reduced_motion;
        let c = col(0xfff3b0);
        let (ax, ay) = (left + w, top + 2.0 * k);
        fill(cx, ax, ay + k, k, 3.0 * k, c);
        if big {
            fill(cx, ax + 2.0 * k, ay, k, 5.0 * k, c);
        }
    }
    let mut marks = Vec::new();
    if doing.you {
        marks.push(Mark::You);
    }
    if doing.muted {
        marks.push(Mark::Muted);
    }
    if doing.deaf {
        marks.push(Mark::Deaf);
    }
    if doing.sharing {
        marks.push(Mark::Sharing);
    }
    let n = marks.len() as f32;
    for (i, m) in marks.into_iter().enumerate() {
        let img = mark(m);
        let mw = img.width as f32 * k;
        let mx = (x - (n * (mw + k)) / 2.0 + i as f32 * (mw + k)).round();
        put(cx, &img, mx, top - img.height as f32 * k - k, k);
    }
}

/// A "+N" token for the people a crowded place cannot show.
pub fn more_token(cx: &mut PaintCx<'_>, n: usize, x: f32, y: f32, k: f32) {
    let img = cached("more-token", || {
        let mut c = Canvas::new(11, 11);
        c.disc(5, 5, 5, 0x2a1f18);
        c.disc(5, 5, 4, 0x4a3a2c);
        c.rect(2, 5, 7, 1, 0xf3e6cc);
        c.rect(5, 2, 1, 7, 0xf3e6cc);
        c.image()
    });
    put(cx, &img, (x - 5.5 * k).round(), (y - 11.0 * k).round(), k);
    let _ = n;
}

// ----- Common scenery sprites -----

/// A pine tree `h` pixels tall, lit from the upper left.
pub fn pine(h: i32, seed: u64) -> Canvas {
    let w = (h as f32 * 0.62) as i32 | 1;
    let mut c = Canvas::new(w + 2, h + 2);
    let mid = (w + 2) / 2;
    let trunk = (h / 7).max(2);
    c.rect(mid - 1, h - trunk, 3, trunk, 0x3b2516);
    c.vline(mid - 1, h - trunk, trunk, 0x5a3a22);
    let tiers = 4.max(h / 9);
    let (dk, md, lt, hi) = (0x0e2a20, 0x17402c, 0x24603a, 0x3f8448);
    for t in 0..tiers {
        let ty = 1 + t * (h - trunk) / (tiers + 1);
        let tw = 3 + (t + 1) * (w - 2) / tiers / 2 * 2 / 2;
        let th = (h - trunk) / tiers + 4;
        for y in 0..th {
            let half = (tw as f32 * (y as f32 + 1.0) / th as f32) as i32 + 1;
            for x in -half..=half {
                let edge = x == -half || x == half || y == th - 1;
                let jag = rnd(seed, (t * 97 + y * 13 + x) as u64).is_multiple_of(5) && edge;
                if jag {
                    continue;
                }
                let tone = if x < -half / 3 && y < th - 2 {
                    if x < -half * 2 / 3 && y < th / 2 { hi } else { lt }
                } else if x > half / 2 || y >= th - 2 {
                    dk
                } else {
                    md
                };
                c.set(mid + x, ty + y, tone);
            }
        }
    }
    c.set(mid, 0, 0x3f8448);
    let mut c = c.pad(1);
    c.outline(0x07140f, 0x0a1a12);
    c
}

/// A round bush.
pub fn bush(r: i32, seed: u64, ramp: [Rgb; 4]) -> Canvas {
    let mut c = Canvas::new(r * 2 + 4, r * 2 + 2);
    for i in 0..5 {
        let (dx, dy) = ((fr(seed, i) * r as f32) as i32 - r / 2, (fr(seed, i + 9) * r as f32 * 0.4) as i32);
        c.disc(r + 2 + dx, r + 1 + dy, (r * 2 / 3).max(2), ramp[1]);
    }
    for y in 0..c.h {
        for x in 0..c.w {
            if c.get(x, y).is_some() {
                let up = c.get(x, y - 2).is_none();
                let down = c.get(x, y + 2).is_none();
                if up && x < c.w * 2 / 3 {
                    c.set(x, y, ramp[2]);
                } else if down || x > c.w * 3 / 4 {
                    c.set(x, y, ramp[0]);
                }
            }
        }
    }
    for i in 0..(r * 2) as u64 {
        let (x, y) = ((fr(seed, 40 + i) * c.w as f32) as i32, (fr(seed, 80 + i) * c.h as f32 * 0.6) as i32);
        if c.get(x, y).is_some() && c.get(x, y - 1).is_none() {
            c.set(x, y, ramp[3]);
        }
    }
    let mut c = c.pad(1);
    c.outline(0x07140f, 0x0b1c14);
    c
}

/// A rock or a boulder.
pub fn rock(w: i32, h: i32, seed: u64) -> Canvas {
    let mut c = Canvas::new(w, h);
    c.ellipse(w / 2, h / 2 + 1, w / 2 - 1, h / 2 - 1, 0x5d6170);
    for y in 0..h {
        for x in 0..w {
            if c.get(x, y).is_some() {
                if c.get(x - 1, y - 1).is_none() || c.get(x, y - 1).is_none() {
                    c.set(x, y, 0x8a8e9c);
                } else if c.get(x + 1, y + 1).is_none() || c.get(x, y + 1).is_none() {
                    c.set(x, y, 0x3b3e4c);
                } else if rnd(seed, (x * 31 + y) as u64).is_multiple_of(9) {
                    c.set(x, y, 0x6f7383);
                }
            }
        }
    }
    let mut c = c.pad(1);
    c.outline(0x15151d, 0x1d1d28);
    c
}

/// Grass texture over `c`'s area `x, y, w, h`: clusters of blades in four greens.
pub fn grass(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, seed: u64, ramp: [Rgb; 4]) {
    c.rect(x, y, w, h, ramp[1]);
    // Large soft patches of the darker and lighter green.
    for i in 0..((w * h) / 380).max(1) as u64 {
        let (px, py) = (x + (fr(seed, i) * w as f32) as i32, y + (fr(seed, i + 7000) * h as f32) as i32);
        let r = 4 + (rnd(seed, i + 3) % 9) as i32;
        let tone = if i % 3 == 0 { ramp[2] } else { ramp[0] };
        for yy in -r / 2..=r / 2 {
            for xx in -r..=r {
                if (xx * xx / 2 + yy * yy * 2 <= r * r / 2 && (xx + yy).rem_euclid(2) == 0 || xx * xx + yy * yy * 4 < r * r / 3)
                    && c.get(px + xx, py + yy) == Some(ramp[1]) {
                        c.set(px + xx, py + yy, tone);
                    }
            }
        }
    }
    // Tufts: small clusters of blades.
    for i in 0..((w * h) / 40).max(1) as u64 {
        let (px, py) = (x + (fr(seed, i + 100) * w as f32) as i32, y + (fr(seed, i + 9000) * h as f32) as i32);
        let base = c.get(px, py).unwrap_or(ramp[1]);
        let tip = if base == ramp[0] { ramp[1] } else { ramp[2] };
        c.set(px, py, tip);
        c.set(px - 1, py + 1, tip);
        c.set(px + 1, py + 1, tip);
        if rnd(seed, i + 55).is_multiple_of(3) {
            c.set(px, py - 1, ramp[3]);
        }
        c.set(px, py + 1, dark(base, 0.25));
    }
}

/// Flowers scattered in grass.
pub fn flowers(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, seed: u64, n: u64) {
    let tones = [0xf2e6a0, 0xe8a0c8, 0xa8c8f0, 0xf0f0f0];
    for i in 0..n {
        let (px, py) = (x + (fr(seed, i) * w as f32) as i32, y + (fr(seed, i + 50) * h as f32) as i32);
        let t = tones[(rnd(seed, i + 9) % 4) as usize];
        c.set(px, py, t);
        c.set(px, py + 1, 0x24603a);
    }
}

/// Stars over a night sky: tiny, a few with crosses; `phase` twinkles some.
pub fn stars(cx: &mut PaintCx<'_>, area: Rect, seed: u64, n: u64, phase: u64) {
    for i in 0..n {
        let x = (area.min.x + fr(seed, i) * area.width()).round();
        let y = (area.min.y + fr(seed, i + 900) * area.height()).round();
        let tw = (rnd(seed, i + 77) + phase / 3).is_multiple_of(7);
        let bright = rnd(seed, i + 5).is_multiple_of(6);
        let c = if tw { col(0x6070a0) } else if bright { col(0xfff8e0) } else { col(0xb8c4e8) };
        fill(cx, x, y, 1.0, 1.0, c);
        if bright && !tw {
            let c2 = col(0x8090c0);
            fill(cx, x - 1.0, y, 1.0, 1.0, c2);
            fill(cx, x + 1.0, y, 1.0, 1.0, c2);
            fill(cx, x, y - 1.0, 1.0, 1.0, c2);
            fill(cx, x, y + 1.0, 1.0, 1.0, c2);
        }
    }
}

/// Fireflies drifting over `area`, each with a small glow; still under reduced motion.
pub fn fireflies(cx: &mut PaintCx<'_>, area: Rect, seed: u64, n: u64, phase: u64, c: Rgb) {
    let t = phase as f32 * 0.12;
    for i in 0..n {
        let (bx, by) = (area.min.x + fr(seed, i) * area.width(), area.min.y + fr(seed, i + 300) * area.height());
        let (sx, sy) = (fr(seed, i + 600) * std::f32::consts::TAU, fr(seed, i + 900) * std::f32::consts::TAU);
        let x = (bx + (t * 0.7 + sx).sin() * 9.0).round();
        let y = (by + (t * 0.9 + sy).cos() * 6.0).round();
        let on = ((t * 1.3 + sx * 3.0).sin() + 1.0) / 2.0;
        if on < 0.15 && !cx.reduced_motion {
            continue;
        }
        glow(cx, Point::new(x + 0.5, y + 0.5), 7.0, 7.0, c, 0.45 * on.max(0.4));
        fill(cx, x, y, 1.0, 1.0, col(light(c, 0.6)));
    }
}

/// A hanging lantern, 7 by 11: lit or dark.
pub fn lantern(lit: bool) -> Canvas {
    let (g, gd) = if lit { (0xffd36a, 0xf29a2e) } else { (0x3a3640, 0x2a2630) };
    let mut c = Canvas::rows(
        &[('k', 0x2a1a10), ('m', 0x5a4030), ('g', g), ('G', gd), ('w', if lit { 0xfff6d0 } else { 0x4a4650 })],
        &["...k...", "..kmk..", ".kmmmk.", ".kgwGk.", ".kgwGk.", ".kggGk.", ".kgGGk.", ".kmmmk.", "..kmk..", "...k..."],
    );
    c.set(3, 10, 0x2a1a10);
    c
}

// ----- Hotspots and labels over the art -----

/// Something you press on the art (a fire, a house, a boat): a button with no fill of its
/// own, so the art shows, the focus ring from the theme, `visible` inside it at the top,
/// and `hover` set while the pointer is over it (the art lights it).
pub fn hotspot(ui: &Ui, name: impl remedy_ui::view::IntoProp<String>, visible: El, hover: Signal<bool>, on_press: impl Fn() + 'static) -> El {
    let name = name.into_prop();
    ui.el("button")
        .variant("quiet")
        .column()
        .align(Align::Center)
        .justify(Justify::Start)
        .style(Style::new().background(Color::TRANSPARENT).border(Color::TRANSPARENT).padding(0.0))
        .child(visible)
        .on_click(on_press)
        .on_hover(move |on| hover.set_if_changed(on))
        .semantics(name.map(|l| Semantics::new(Role::Button).label(l).action(Action::Click)))
}

/// A name plate: light words on a dark plate so they read over any art.
pub fn plate(ui: &Ui, text: impl remedy_ui::view::IntoProp<String>, bg: Rgb, fg: Rgb) -> El {
    let unit = ui.theme().spacing.unit;
    w::text(ui, text)
        .nowrap()
        .style(Style::new().background(col(bg)).foreground(col(fg)).radius(3.0).padding(Insets::symmetric(unit * 0.5, unit * 2.0)).weight(700.0))
        .layout(|l| l.shrink = 0.0)
}

/// A screen-reader-only picture: what is drawn there in words (a person at a fire).
pub fn said(ui: &Ui, label: impl Fn() -> String + 'static) -> El {
    ui.el("figure").semantics(move || {
        let l = label();
        if l.is_empty() {
            Semantics::new(Role::Image).hidden(true)
        } else {
            Semantics::new(Role::Image).label(l)
        }
    })
}

/// How a person is told to a screen reader: their name and what they are doing.
pub fn person_words(p: &Person, now: Option<&Now>) -> String {
    let mut s = if p.you { tf!("{} (you)", p.name) } else { p.name.clone() };
    let d = Doing::of(p, now);
    if d.speaking {
        s = tf!("{}, speaking", s);
    }
    if p.you && p.muted {
        s = tf!("{}, microphone off", s);
    } else if p.muted_for_me {
        s = tf!("{}, muted for you", s);
    }
    if d.deaf {
        s = tf!("{}, deafened", s);
    }
    if p.sharing {
        s = tf!("{}, sharing", s);
    }
    if p.bot {
        s = tf!("{} (bot)", s);
    }
    s
}

/// How a room is told to a screen reader.
pub fn room_words(r: &Room) -> String {
    let mut s = if r.voice { tf!("{}, voice node", r.name) } else { tf!("{}, text node", r.name) };
    if r.voice {
        s = match r.people.len() {
            0 => tf!("{}, empty", s),
            1 => tf!("{}, 1 person", s),
            n => tf!("{}, {} people", s, n),
        };
    } else if r.unread > 0 {
        s = tf!("{}, {} unread", s, r.unread);
    }
    if r.here {
        s = if r.voice { tf!("{}, you are here", s) } else { tf!("{}, open", s) };
    }
    if r.private {
        s = tf!("{}, private", s);
    }
    s
}

/// The people in `room`, in a stable order (you first, then by name).
pub fn people_in(room: &Room, people: &[Person]) -> Vec<Person> {
    let mut out: Vec<Person> = room.people.iter().filter_map(|l| people.iter().find(|p| p.leaf == *l).cloned()).collect();
    out.sort_by(|a, b| b.you.cmp(&a.you).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())).then(a.leaf.cmp(&b.leaf)));
    out
}

/// A room counts as the AFK room by its name.
pub fn is_afk(r: &Room) -> bool {
    let n = r.name.to_lowercase();
    r.voice && (n.contains("afk") || n.contains("away"))
}

/// Who `seat` of a place with `max` seats shows: a person, or the "+N" seat with the rest.
#[derive(Clone, Debug, PartialEq)]
pub enum Seat {
    Empty,
    One(Person),
    More(Vec<Person>),
}

pub fn seat(people: &[Person], max: usize, i: usize) -> Seat {
    if people.len() <= max {
        return people.get(i).cloned().map_or(Seat::Empty, Seat::One);
    }
    if i + 1 < max {
        Seat::One(people[i].clone())
    } else if i + 1 == max {
        Seat::More(people[max - 1..].to_vec())
    } else {
        Seat::Empty
    }
}

/// A seat told to a screen reader.
pub fn seat_words(s: &Seat, now: Option<&Now>) -> String {
    match s {
        Seat::Empty => String::new(),
        Seat::One(p) => person_words(p, now),
        Seat::More(rest) => {
            let names: Vec<String> = rest.iter().map(|p| person_words(p, now)).collect();
            tf!("{} more: {}", rest.len(), names.join("; "))
        }
    }
}


/// A stage rebuilt when the rooms come, go or are renamed (their ids, names and kinds),
/// and not otherwise: `build` makes it for the rooms and hands back its ticker's switch,
/// turned off when it is replaced or removed.
#[allow(clippy::type_complexity)]
pub fn rebuilt(ui: &Ui, fs: &Fs, build: fn(&Ui, &Fs, &[Room]) -> (El, Rc<Cell<bool>>)) -> El {
    let rooms = stage::rooms(fs);
    let shape = Memo::new(move || rooms.get().iter().map(|r| (r.id, r.name.clone(), r.voice)).collect::<Vec<_>>());
    let holder = w::column(ui).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0));
    let h2 = holder.clone();
    let (u, f) = (ui.clone(), fs.clone());
    let alive: Rc<Cell<Option<Rc<Cell<bool>>>>> = Rc::new(Cell::new(None));
    let alive2 = alive.clone();
    holder
        .bind(move || {
            let _ = shape.get();
            untrack(|| {
                if let Some(a) = alive.take() {
                    a.set(false);
                }
                h2.clear();
                let (el, a) = build(&u, &f, &rooms.get());
                alive.set(Some(a));
                let _ = h2.clone().child(el.grow(1.0).layout(|l| l.min_height = Length::Px(0.0)));
            });
        })
        .on_removed(move || {
            if let Some(a) = alive2.take() {
                a.set(false);
            }
        })
}

// ----- The screen around the art -----

/// A theme's colours for the screen around the art.
#[derive(Clone, Copy)]
pub struct Deco {
    /// The bars' wood or deck.
    pub bar: Rgb,
    pub bar_dark: Rgb,
    pub bar_light: Rgb,
    /// Buttons' faces.
    pub button: Rgb,
    pub button_lit: Rgb,
    pub ink: Rgb,
    /// Paper of the message cards.
    pub paper: Rgb,
    pub paper_edge: Rgb,
    /// How cards are fixed: nails, pins or none.
    pub fixing: Fixing,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Fixing {
    Nails,
    Pins,
    Rods,
}

/// Paints planks across an element: grain, seams and a lit top edge.
pub fn planks(cx: &mut PaintCx<'_>, base: Rgb, dk: Rgb, lt: Rgb, plank: f32, seed: u64) {
    let (w, h) = (cx.size.width, cx.size.height);
    let px = 2.0;
    let rows = (h / plank).ceil() as i32;
    for r in 0..rows {
        let y = r as f32 * plank;
        let tone = if r % 2 == 0 { base } else { mix(base, dk, 0.18) };
        fill(cx, 0.0, y, w, plank, col(tone));
        fill(cx, 0.0, y, w, px, col(mix(tone, lt, 0.5)));
        fill(cx, 0.0, y + plank - px, w, px, col(dk));
        // Grain: short streaks, and a seam where boards meet.
        let n = (w / 18.0) as u64;
        for i in 0..n {
            let gx = (fr(seed, i + r as u64 * 131) * w / px).floor() * px;
            let gy = y + px * (2.0 + (fr(seed, i + 999 + r as u64 * 17) * ((plank / px) - 4.0).max(1.0)).floor());
            let len = px * (3.0 + (rnd(seed, i + 7) % 8) as f32);
            fill(cx, gx, gy, len, px, col(mix(tone, dk, 0.45)));
        }
        let seam = ((fr(seed, 5000 + r as u64) * 0.6 + 0.2) * w / px).floor() * px;
        fill(cx, seam, y, px, plank, col(dk));
        fill(cx, seam + px, y, px, plank, col(mix(tone, lt, 0.3)));
    }
}

/// A plank (or deck-board) button: a solid face for contrast, painted grain, nails, and a
/// lamp lit while it is on. Hover lifts it, a press sinks it.
pub fn plank_button(el: El, d: Deco, seed: u64) -> El {
    el.style(Style::new().background(col(d.button)).foreground(col(d.ink)).border(col(d.bar_dark)).border_width(2.0).radius(2.0))
        .paint(move |cx| {
            let (w, h) = (cx.size.width, cx.size.height);
            let pressed = cx.states.contains(States::PRESSED);
            let hover = cx.states.contains(States::HOVER);
            let on = cx.states.contains(States::CHECKED);
            let face = if pressed { dark(d.button, 0.2) } else if hover { light(d.button, 0.12) } else { d.button };
            fill(cx, 2.0, 2.0, w - 4.0, h - 4.0, col(face));
            fill(cx, 2.0, 2.0, w - 4.0, 2.0, col(light(face, 0.25)));
            fill(cx, 2.0, h - 4.0, w - 4.0, 2.0, col(dark(face, 0.3)));
            for i in 0..(w / 14.0) as u64 {
                let gx = 4.0 + (fr(seed, i) * (w - 16.0) / 2.0).floor() * 2.0;
                let gy = 6.0 + (fr(seed, i + 50) * (h - 12.0).max(1.0) / 2.0).floor() * 2.0;
                fill(cx, gx, gy, 6.0 + (rnd(seed, i) % 3) as f32 * 2.0, 2.0, col(mix(face, d.bar_dark, 0.3)));
            }
            for x in [4.0, w - 6.0] {
                fill(cx, x, h / 2.0 - 1.0, 2.0, 2.0, col(0x2a221c));
                fill(cx, x, h / 2.0 - 1.0, 1.0, 1.0, col(0x9a8c80));
            }
            if on {
                glow(cx, Point::new(10.0, h / 2.0), 10.0, 10.0, d.button_lit, 0.6);
                fill(cx, 8.0, h / 2.0 - 2.0, 4.0, 4.0, col(d.button_lit));
            }
        })
        .layout(|l| {
            l.min_height = Length::Px(34.0);
        })
}

/// Mic, Deafen, how the microphone turns on, hold to talk, sharing and the people in your
/// room's volumes: the controls bar, each button dressed by `deco`.
pub fn controls(ui: &Ui, fs: &Fs, d: Deco, now: Memo<Option<Now>>, people: Memo<Vec<Person>>) -> El {
    let unit = ui.theme().spacing.unit;
    let f = fs.clone();
    let muted = move || now.get().is_some_and(|n| n.muted);
    let mic = w::button(ui, move || if muted() { t("Mic off").to_owned() } else { t("Mic on").to_owned() }, move || stage::toggle_mic(&f));
    let m2 = mic.clone();
    let mic = plank_button(mic, d, 11).bind(move || m2.state(States::CHECKED, !muted()));
    w::tooltip(&mic, crate::stage::mic_tip(fs));
    let f = fs.clone();
    let deaf = move || now.get().is_some_and(|n| n.deafened);
    let deafen = w::button(ui, t("Deafen"), move || stage::toggle_deafen(&f)).semantics(move || Semantics::new(Role::Button).label(t("Deafen").to_owned()).checked(deaf()).action(Action::Click));
    let d2 = deafen.clone();
    let deafen = plank_button(deafen, d, 12).bind(move || d2.state(States::CHECKED, deaf()));
    w::tooltip(&deafen, t("Stop hearing everyone. Your microphone is not changed."));

    let modes = [VoiceMode::Ptt, VoiceMode::Vad, VoiceMode::Open];
    let idx = Signal::new(1usize);
    let _ = Effect::new(move || {
        let m = now.get().map_or(VoiceMode::Vad, |n| n.mode);
        idx.set_if_changed(modes.iter().position(|x| *x == m).unwrap_or(1));
    });
    let f = fs.clone();
    let _ = Effect::new(move || {
        let mode = modes[idx.get().min(2)];
        untrack(|| {
            if now.get().is_some_and(|n| n.mode != mode) {
                stage::set_mode(&f, mode);
            }
        });
    });
    let seg = w::segmented(ui, t("Talk by"), &["PTT", "VAD", t("Open mic")], idx);
    let (u, f) = (ui.clone(), fs.clone());
    // Held by the pointer, Space or Enter; a screen reader's click talks until the next.
    let hold = show(ui, move || now.get().is_some_and(|n| n.mode == VoiceMode::Ptt), move || {
        crate::themes::terrarium::kit::hold(plank_button(w::button(&u, t("Hold to talk"), || {}), d, 13), &f, Signal::new(false))
    })
    .el();
    // Wraps onto a second row in a narrow window rather than running off it.
    w::wrap(ui)
        .fill_width()
        .gap(unit * 2.0)
        .align(Align::Center)
        .justify(Justify::Center)
        .child(mic)
        .child(deafen)
        .child(seg)
        .child(hold)
        .child(stage::share_controls(ui, fs))
        .child(people_button(ui, fs, d, now, people))
}

/// "Volumes": the people in your voice room, each with how loud they are for you and Mute
/// for me, in a popover.
pub fn people_button(ui: &Ui, fs: &Fs, d: Deco, now: Memo<Option<Now>>, people: Memo<Vec<Person>>) -> El {
    let open = Signal::new(false);
    let b = plank_button(w::button(ui, t("Volumes"), move || open.update(|o| *o = !*o)), d, 14);
    w::tooltip(&b, t("How loud each person in your voice node is for you"));
    let (u, f, anchor) = (ui.clone(), fs.clone(), b.clone());
    let current: Rc<RefCell<Option<El>>> = Rc::default();
    let holder = ui.el("volumes_popover").bind(move || {
        let on = open.get();
        if let Some(old) = current.borrow_mut().take() {
            old.remove();
        }
        if on {
            let content = untrack(|| volumes(&u, &f, now, people));
            let pop = w::popover(&u, &anchor, content).on_removed(move || {
                if open.get_untracked().unwrap_or(false) {
                    open.set(false);
                }
            });
            *current.borrow_mut() = Some(pop);
        }
    });
    w::row(ui).child(b).child(holder)
}

fn volumes(ui: &Ui, fs: &Fs, now: Memo<Option<Now>>, people: Memo<Vec<Person>>) -> El {
    let unit = ui.theme().spacing.unit;
    // Who is in your room, kept current; not their volume or Mute for me, which each row
    // follows itself (rebuilding on them would drop a drag, or the focus on Mute for me).
    let shown = Memo::new(move || {
        let room = now.with(|n| n.as_ref().and_then(|n| n.voice_room));
        people.with(|v| v.iter().filter(|p| room.is_some() && p.room == room && !p.you).take(40).map(|p| (p.leaf, p.name.clone(), p.fp.clone(), p.bot)).collect::<Vec<_>>())
    });
    let col_el = w::column(ui).gap(unit * 3.0).padding(Insets::all(unit * 3.0)).width(320.0);
    let (h, u, fs) = (col_el.clone(), ui.clone(), fs.clone());
    let col_el = col_el.bind(move || {
        let list = shown.get();
        untrack(|| {
            h.clear();
            if list.is_empty() {
                let _ = h.clone().child(w::text(&u, t("Nobody else is in your voice node.")).variant("small"));
            }
            for (leaf, name, fp, bot) in list {
                let one = Memo::new(move || people.with(|v| v.iter().find(|p| p.leaf == leaf).map(|p| (p.volume, p.muted_for_me))));
                let row = crate::views::voice::volume_row(&u, &fs, leaf, tf!("Volume for {}", name), move || one.with(|p| p.map_or(1.0, |p| p.0)), move || one.with(|p| p.is_some_and(|p| p.1)));
                let _ = h.clone().child(
                    w::column(&u)
                        .gap(unit)
                        .child(w::row(&u).gap(unit * 2.0).align(Align::Center).child(w::pixel_image(&u, face(look(&fp, bot)), String::new()).width(18.0).height(20.0)).child(w::text(&u, name.clone()).truncate().grow(1.0)))
                        .child(row),
                );
            }
        });
    });
    w::scroll(ui).layout(|l| l.max_height = Length::Px(420.0)).child(col_el)
}

/// The bar along the top: the space's name, FreeSpeak's own trust strip, then Theme,
/// Settings and Leave.
pub fn top_bar(ui: &Ui, fs: &Fs, now: Memo<Option<Now>>, wide: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let title = w::column(ui)
        .gap(0.0)
        .child(w::heading(ui, 2, move || now.get().map(|n| n.title).unwrap_or_default()).truncate())
        .child(w::text(ui, move || now.get().map(|n| n.sub).unwrap_or_default()).variant("small").truncate())
        .layout(|l| {
            l.min_width = Length::Px(0.0);
            l.shrink = 1.0;
        });
    // The trust strip carries the theme switch already.
    let buttons = w::row(ui).gap(unit).align(Align::Center).child(common::settings_button(ui, fs)).child(common::leave_button(ui, fs));
    let strip = stage::trust_strip(ui, fs).layout(|l| l.min_width = Length::Px(0.0));
    if wide {
        // The space's name keeps room to be read; the strip wraps onto a second line first.
        w::row(ui).fill_width().gap(unit * 3.0).align(Align::Center).padding(Insets::symmetric(unit * 2.0, unit * 3.0)).child(title.grow(1.0).layout(|l| l.min_width = Length::Px(180.0))).child(strip.layout(|l| l.shrink = 1.0)).child(buttons)
    } else {
        w::column(ui)
            .fill_width()
            .gap(unit)
            .padding(Insets::symmetric(unit * 1.5, unit * 2.0))
            .child(w::row(ui).fill_width().gap(unit * 2.0).align(Align::Center).child(title.grow(1.0)).child(buttons))
            .child(strip)
    }
}

/// The open text room's messages as cards of `d.paper` (newest first when `newest_first`),
/// each with FreeSpeak's own message body (emoji, links, reactions) and the person's face,
/// older messages on request, and the message box under them.
pub fn notes(ui: &Ui, fs: &Fs, d: Deco, now: Memo<Option<Now>>, newest_first: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let lines = stage::lines(fs);
    let more = stage::history_more(fs);
    let list = w::column(ui).fill_width().gap(unit * 3.0).padding(Insets::all(unit * 2.0));
    let (u, f, l2) = (ui.clone(), fs.clone(), list.clone());
    let list = list.bind(move || {
        let all = lines.get();
        let more = more.get();
        untrack(|| {
            l2.clear();
            let mut cards: Vec<El> = Vec::new();
            for (i, line) in all.iter().rev().take(60).enumerate() {
                cards.push(card(&u, &f, d, line, i as u64));
            }
            if !newest_first {
                cards.reverse();
            }
            if cards.is_empty() {
                cards.push(w::text(&u, t("Nothing here yet. Say hello!")).variant("small"));
            }
            let f2 = f.clone();
            let older = more.then(|| w::button(&u, t("Older messages"), move || stage::older(&f2)).variant("quiet"));
            if newest_first {
                for c in cards {
                    let _ = l2.clone().child(c);
                }
                if let Some(o) = older {
                    let _ = l2.clone().child(o);
                }
            } else {
                if let Some(o) = older {
                    let _ = l2.clone().child(o);
                }
                for c in cards {
                    let _ = l2.clone().child(c);
                }
            }
        });
    });
    let scroll = w::scroll(ui).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0)).child(list);
    let sc = scroll.clone();
    // Newest at the bottom: keep the view there as messages come.
    let scroll = if newest_first {
        scroll
    } else {
        scroll.bind(move || {
            lines.get();
            sc.scroll_to(remedy_ui::core::Vec2::new(0.0, 1.0e7));
        })
    };
    let title = w::heading(ui, 3, move || now.get().map(|n| n.text_room_name).unwrap_or_default()).truncate();
    w::column(ui)
        .fill_width()
        .grow(1.0)
        .gap(unit * 2.0)
        .layout(|l| l.min_height = Length::Px(0.0))
        .child(title)
        .child(scroll)
        .child(stage::composer(ui, fs))
        .semantics(Semantics::new(Role::Group).label(t("Messages").to_owned()))
}

fn card(ui: &Ui, fs: &Fs, d: Deco, line: &crate::views::chat::Line, seed: u64) -> El {
    use crate::views::chat::Line;
    let unit = ui.theme().spacing.unit;
    let head = |name: &str, fp: &str| {
        let lk = look(fp, false);
        w::row(ui).gap(unit * 1.5).align(Align::Center).child(w::pixel_image(ui, face(lk), String::new()).width(18.0).height(20.0)).child(w::text(ui, name.to_owned()).style(Style::new().weight(700.0)).truncate())
    };
    let body = match line {
        Line::Text(l) => {
            // Every card names its writer, grouped or not: cards stand apart.
            w::column(ui).gap(unit).child(head(&l.head.name, &l.head.fp)).child(stage::message(ui, fs, l))
        }
        Line::File(f) => w::column(ui).gap(unit).child(head(&f.head.name, &f.head.fp)).child(w::text(ui, tf!("File: {}", f.filename))),
        Line::Transfer(x) => w::column(ui).gap(unit).child(head(&x.head.name, &x.head.fp)).child(w::text(ui, tf!("File: {}", x.filename))),
        Line::System { text, .. } => w::column(ui).child(w::text(ui, text.clone()).variant("small")),
    };
    let pad = if d.fixing == Fixing::Rods { Insets::symmetric(unit * 2.0, unit * 3.0) } else { Insets::symmetric(unit * 3.0, unit * 4.0) };
    let tilt = (rnd(seed, 3) % 3) as f32 - 1.0;
    body.fill_width()
        .padding(pad)
        .style(Style::new().background(col(d.paper)).border(col(d.paper_edge)).border_width(2.0).radius(2.0))
        .paint(move |cx| {
            let (w, h) = (cx.size.width, cx.size.height);
            // Wood grain or paper fibres, faint.
            for i in 0..(w * h / 900.0) as u64 {
                let x = (fr(seed, i) * w / 2.0).floor() * 2.0;
                let y = (fr(seed, i + 400) * h / 2.0).floor() * 2.0;
                fill(cx, x, y, 6.0 + (rnd(seed, i) % 4) as f32 * 2.0, 2.0, col(mix(d.paper, d.paper_edge, 0.35)));
            }
            match d.fixing {
                Fixing::Nails => {
                    for (x, y) in [(6.0, 6.0), (w - 8.0, 6.0 + tilt), (6.0, h - 8.0), (w - 8.0, h - 8.0 - tilt)] {
                        fill(cx, x, y, 3.0, 3.0, col(0x26201c));
                        fill(cx, x, y, 1.0, 1.0, col(0xb8aca0));
                    }
                }
                Fixing::Pins => {
                    fill(cx, w / 2.0 - 3.0, 3.0, 6.0, 6.0, col(0xd8443a));
                    fill(cx, w / 2.0 - 2.0, 4.0, 2.0, 2.0, col(0xffb0a0));
                }
                Fixing::Rods => {
                    fill(cx, 0.0, 0.0, w, 2.0, col(mix(d.paper, 0x000000, 0.3)));
                }
            }
        })
}

/// The screen: the top bar, the share stage, the art with the panels beside it (or under
/// it on a phone), and the controls bar; rebuilt only when the window turns wide or narrow.
pub struct Shell {
    pub deco: Deco,
    pub bg: Rgb,
    /// Builds the art, optional node sidebar, and chat.
    #[allow(clippy::type_complexity)]
    pub build: Rc<dyn Fn(&Ui, &Fs, bool) -> (El, Option<El>, El)>,
}

pub fn shell(ui: &Ui, fs: &Fs, win: &Window, s: Shell) -> El {
    let width = fs.width;
    let wide = Memo::new(move || width.get() >= 720.0);
    let body = w::column(ui).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0));
    let holder = body.clone();
    let (u, f, win) = (ui.clone(), fs.clone(), win.clone());
    let now = stage::now(fs);
    let people = stage::people(fs);
    let d = s.deco;
    let bg = s.bg;
    body.style(Style::new().background(col(bg))).bind(move || {
        let wide = wide.get();
        untrack(|| {
            holder.clear();
            let unit = u.theme().spacing.unit;
            let (art, nodes, chat) = (s.build)(&u, &f, wide);
            let top = top_bar(&u, &f, now, wide).style(Style::new().background(col(d.bar))).paint(move |cx| planks(cx, d.bar, d.bar_dark, d.bar_light, 16.0, 7));
            let bar = w::wrap(&u)
                .fill_width()
                .gap(unit * 2.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .padding(Insets::symmetric(unit * 2.0, unit * 3.0))
                .style(Style::new().background(col(d.bar)))
                .paint(move |cx| planks(cx, d.bar, d.bar_dark, d.bar_light, 14.0, 9))
                .child(controls(&u, &f, d, now, people));
            let share = stage::share_stage(&u, &f, &win);
            let mid = if wide {
                let content = w::row(&u).grow(1.0).align(Align::Stretch)
                    .layout(|l| { l.min_height = Length::Px(0.0); l.min_width = Length::Px(0.0); })
                    .child(art.grow(1.0).layout(|l| l.min_width = Length::Px(0.0)))
                    .child(chat.width(360.0).layout(|l| l.shrink = 0.0));
                if let Some(nodes) = nodes {
                    let docks = crate::views::Sidebar::Nodes;
                    let side = nodes.width(230.0).layout(|l| l.shrink = 0.0);
                    let row = w::row(&u).grow(1.0).fill_width().align(Align::Stretch)
                        .layout(|l| l.min_height = Length::Px(0.0)).child(side).child(content);
                    docks.layout(&f, row)
                } else {
                    content.fill_width()
                }
            } else {
                // A phone scrolls the scene, the side list and the messages as one page, so
                // none of them is squeezed to nothing; the messages keep a readable height.
                let mut c = w::column(&u).fill_width();
                c = c.child(art.height(300.0).fill_width().layout(|l| l.shrink = 0.0));
                if let Some(nodes) = nodes {
                    c = c.child(nodes.fill_width().layout(|l| l.shrink = 0.0));
                }
                let c = c.child(chat.height(460.0).fill_width().layout(|l| l.shrink = 0.0));
                w::scroll(&u).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0)).child(c)
            };
            let _ = holder.clone().child(top).child(share).child(mid).child(bar);
        });
    })
}

/// Keep the placement control inside the themed sidebar.
pub fn node_sidebar(ui: &Ui, fs: &Fs, deco: Deco, body: El, wide: bool) -> El {
    let body = if wide {
        w::column(ui).gap(ui.theme().spacing.unit).layout(|l| l.min_height = Length::Px(0.0))
            .child(w::row(ui).justify(Justify::End).child(crate::views::Sidebar::Nodes.move_button(ui, fs)))
            .child(body.grow(1.0))
    } else {
        body
    };
    panel(ui, deco, body)
}

/// A side panel of the shell: dark wood (or deck) with padding.
pub fn panel(ui: &Ui, d: Deco, inner: El) -> El {
    let unit = ui.theme().spacing.unit;
    w::column(ui)
        .padding(Insets::all(unit * 3.0))
        .gap(unit * 2.0)
        .layout(|l| l.min_height = Length::Px(0.0))
        .style(Style::new().background(col(dark(d.bar, 0.35))))
        .paint(move |cx| {
            let (w, h) = (cx.size.width, cx.size.height);
            fill(cx, 0.0, 0.0, 3.0, h, col(d.bar_dark));
            fill(cx, w - 3.0, 0.0, 3.0, h, col(d.bar_dark));
        })
        .child(inner.grow(1.0).fill_width())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_person_looks_the_same_every_time_and_people_differ() {
        assert_eq!(look("abc", false), look("abc", false));
        let looks: std::collections::HashSet<Look> = (0..40).map(|i| look(&format!("fp{i}"), false)).collect();
        assert!(looks.len() > 30, "forty people, nearly all different: {}", looks.len());
        let img = figure(look("abc", false), Pose::Sit, true);
        assert_eq!((img.width, img.height), (9, 13));
        let img = figure(look("abc", false), Pose::Stand, false);
        assert_eq!((img.width, img.height), (9, 14));
    }

    #[test]
    fn seats_overflow_into_a_more_seat() {
        let p = |i: u32| Person {
            leaf: i,
            fp: format!("{i}"),
            name: format!("P{i}"),
            room: Some(1),
            speaking: false,
            you: false,
            muted: false,
            bot: false,
            sharing: false,
            volume: 1.0,
            muted_for_me: false,
            soloed: false,
            heard: 1.0,
            level: 0.0,
        };
        let many: Vec<Person> = (0..40).map(p).collect();
        assert!(matches!(seat(&many, 10, 8), Seat::One(_)));
        match seat(&many, 10, 9) {
            Seat::More(rest) => assert_eq!(rest.len(), 31),
            _ => panic!("the last seat holds the rest"),
        }
        assert!(matches!(seat(&many[..3], 10, 5), Seat::Empty));
        let words = seat_words(&seat(&many, 10, 9), None);
        assert!(words.starts_with("31 more") && words.contains("P39"));
    }

    #[test]
    fn canvas_gradient_dithers_and_outlines() {
        let mut c = Canvas::new(4, 8);
        c.gradient(0, 0, 4, 8, &[0x000000, 0xffffff]);
        assert_eq!(c.get(0, 0), Some(0x000000));
        assert_eq!(c.get(0, 7), Some(0xffffff));
        let mut c = Canvas::new(5, 5);
        c.set(2, 2, 0xff0000);
        c.outline(0x111111, 0x222222);
        assert_eq!(c.get(1, 2), Some(0x111111));
        assert_eq!(c.get(2, 3), Some(0x111111));
        // The light comes from above: the top edge gets the top color.
        assert_eq!(c.get(2, 1), Some(0x222222));
    }
}
