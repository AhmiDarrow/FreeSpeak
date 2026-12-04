//! The Studio theme (docs/design/themes.md, "Studio"; docs/design/themes/studio.jpg): the
//! voice room is a mixing desk.
//!
//! - Every person in your voice room is a channel strip: their avatar and name, a fader that
//!   is their volume for you, a live level meter, Mute (silenced for you only) and Solo (only
//!   the soloed people are heard, for you only). Your own strip shows your level and microphone.
//! - The master section: the room's display and clock, Mic, Deafen, the talk mode on a rotary
//!   switch, hold to talk, sharing, and a master meter of the room.
//! - Rooms are rack units down the left, each with mini meters of who is in it and a lamp for
//!   occupied or unread; pressing one switches to it.
//! - Messages are clips on a timeline track across the top, placed by time with the silences
//!   between them, reactions as markers under each clip; dragging, the wheel and the arrow keys
//!   scrub back through the history, which loads older messages as it goes.
//! - FreeSpeak's own trust strip sits in the transport bar, in a lit frame; the theme never
//!   writes encryption words of its own.
//!
//! It takes the person's skin: every colour comes from the skin's roles. Narrow windows get
//! Traditional's session in this look (`narrow: false`): a desk of strips needs width, and a
//! phone's column of rooms, chat and voice bar already does what the desk does.

pub mod kit;
#[cfg(feature = "test-host")]
pub mod demo;

use std::rc::Rc;

use freespeak_core::voice::VoiceMode;
use remedy_ui::a11y::{Role, Semantics};
use remedy_ui::core::{Color, CornerRadii, Insets, Point, Rect, Vec2};
use remedy_ui::layout::{Align, Justify, Length};
use remedy_ui::paint::{Brush, Item, Path, Stroke};
use remedy_ui::reactive::{untrack, Effect, Memo, Signal};
use remedy_ui::stage::{
    big_button, display_text, fader, knob, timeline, BigButtonOptions, ButtonLook, DisplayOptions, FaderOptions, KnobOptions, Place,
    TimelineOptions,
};
use remedy_ui::style::{ensure_contrast, StylePatch, Theme};
use remedy_ui::view::TextPaint;
use remedy_ui::widgets as w;
use remedy_ui::{show, El, PaintCx, Ui, Window};

use crate::fs::Fs;
use crate::lang::t;
use crate::stage::{self, Now, Person, Room};
use crate::tf;
use crate::themes::ThemeInfo;
use crate::views::chat::Line;
use crate::views::voice::MAX_VOLUME;

use kit::Msg;

const ID: &str = "studio";

pub fn info() -> ThemeInfo {
    ThemeInfo {
        id: ID,
        name: "Studio",
        blurb: "A mixing desk: everyone in the node is a channel strip with a fader, a meter, mute and solo.",
        accepts_skins: true,
        tune,
        narrow: false,
        stage,
    }
}

/// Hardware corners: tight radii on every control, whatever the skin.
fn tune(t: &mut Theme) {
    t.radii.small = t.radii.small.min(3.0);
    t.radii.medium = t.radii.medium.min(5.0);
    t.radii.large = t.radii.large.min(8.0);
}

/// The desk's colours under the skin: the case, its panels, the lit parts.
#[derive(Clone, Copy)]
struct Desk {
    case: Color,
    panel: Color,
    edge: Color,
    led: Color,
    amber: Color,
    red: Color,
    accent: Color,
    off: Color,
    text: Color,
}

fn desk(t: &Theme) -> Desk {
    let c = &t.colors;
    let d = t.derive();
    let dark = d.dark;
    let toward = if dark { Color::BLACK } else { Color::WHITE };
    Desk {
        case: c.bg.mix_oklab(toward, if dark { 0.35 } else { 0.1 }),
        panel: c.panel,
        edge: d.line,
        led: c.ok,
        amber: c.warn,
        red: c.danger,
        accent: c.accent,
        off: c.bg.mix_oklab(Color::BLACK, if dark { 0.45 } else { 0.08 }),
        text: d.text,
    }
}

/// A panel face: raised, with a top light and a bottom shadow line, and screws in the
/// corners when `screws`.
fn panel(cx: &mut PaintCx<'_>, r: Rect, k: &Desk, screws: bool, seed: u32) {
    let rad = CornerRadii::all(cx.theme.radii.medium);
    cx.list.push(Item::Shadow { rect: r, radii: rad, offset: Vec2::new(0.0, 3.0), blur: 10.0, spread: 0.0, color: Color::BLACK.with_alpha(0.45) });
    let k = *k;
    // The face is static: drawn once per size and skin (`r` is the element's whole box).
    kit::once(cx, "studio-panel", u64::from(seed) * 2 + u64::from(screws), move |cx| {
        cx.list.push_clip(r, rad);
        kit::brushed(cx, r, k.panel, seed);
        cx.list.pop_clip();
        cx.list.border(r, rad, 1.0, k.edge);
        cx.list.fill_rect(Rect::new(r.min.x + 2.0, r.min.y + 1.0, r.max.x - 2.0, r.min.y + 2.0), Brush::Solid(Color::WHITE.with_alpha(0.07)));
        if screws {
            let s = 3.5;
            for (x, y) in [(r.min.x + 8.0, r.min.y + 8.0), (r.max.x - 8.0, r.min.y + 8.0), (r.min.x + 8.0, r.max.y - 8.0), (r.max.x - 8.0, r.max.y - 8.0)] {
                kit::screw(cx, Point::new(x, y), s, k.panel.mix_oklab(Color::WHITE, 0.25));
            }
        }
    });
}

/// A lamp: a domed light, lit with a halo, or dark glass.
fn lamp(cx: &mut PaintCx<'_>, c: Point, r: f32, color: Color, on: bool) {
    if on {
        kit::glow(cx, Rect::new(c.x - r, c.y - r, c.x + r, c.y + r), r, color.with_alpha(0.7), r * 2.5);
        kit::circle(cx, c, r, kit::radial(Point::new(c.x - r * 0.3, c.y - r * 0.3), r * 1.3, color.mix_oklab(Color::WHITE, 0.55), color));
    } else {
        kit::circle(cx, c, r, kit::radial(Point::new(c.x - r * 0.3, c.y - r * 0.3), r * 1.3, color.mix_oklab(Color::BLACK, 0.4), color.mix_oklab(Color::BLACK, 0.75)));
    }
    kit::circle(cx, Point::new(c.x - r * 0.35, c.y - r * 0.35), r * 0.3, Brush::Solid(Color::WHITE.with_alpha(if on { 0.6 } else { 0.18 })));
}

fn stage(ui: &Ui, fs: &Fs, win: &Window) -> El {
    let unit = ui.theme().spacing.unit;
    let people = stage::people(fs);
    let now = stage::now(fs);
    let rooms = stage::rooms(fs);
    // The safety number lives on the master section; the transport's row opens it in full.
    let show_safety = Signal::new(false);

    let main = w::column(ui)
        .grow(1.0)
        .fill_width()
        .gap(unit * 2.0)
        .padding(Insets::all(unit * 2.0))
        .layout(|l| {
            l.min_width = Length::Px(0.0);
            l.min_height = Length::Px(0.0);
        })
        .child(transport(ui, fs, show_safety))
        .child(track(ui, fs, now))
        .child(stage::composer(ui, fs).layout(|l| l.shrink = 0.0))
        .child(stage::share_stage(ui, fs, win))
        // In a short window, or under a shared picture, the desk scrolls to its last button.
        .child(w::scroll(ui).fill_width().grow(1.0).layout(|l| { l.min_height = Length::Px(140.0); l.basis = Length::Px(0.0); })
            .child(desk_row(ui, fs, people, now, show_safety).grow(1.0).layout(|l| l.shrink = 0.0)));
    let room = fs.room_height;
    let main = main.on_resize(move |s| {
        if (room.get_untracked().unwrap_or(0.0) - s.height).abs() > 0.5 {
            room.set(s.height);
        }
    });
    let row = w::row(ui)
        .grow(1.0)
        .fill_width()
        .align(Align::Stretch)
        .layout(|l| l.min_height = Length::Px(0.0))
        .paint(move |cx| {
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            if kit::slot(cx, ID, "background", r) {
                return;
            }
            kit::once(cx, "studio-case", 0, |cx| {
                let k = desk(cx.theme);
                cx.list.fill_rect(r, kit::vgrad(r, k.case.mix_oklab(Color::WHITE, 0.03), k.case));
                // Fine grain over the case.
                let mut i = 0u32;
                let mut y = 0.0;
                while y < cx.size.height {
                    let mut x = kit::noise(i) * 9.0;
                    while x < cx.size.width {
                        i = i.wrapping_add(1);
                        let a = kit::noise(i * 31) * 0.05;
                        cx.list.fill_rect(Rect::new(x, y, x + 1.0, y + 1.0), Brush::Solid(Color::WHITE.with_alpha(a)));
                        x += 7.0 + kit::noise(i * 17) * 9.0;
                    }
                    y += 5.0;
                }
            });
        })
        .child(rack(ui, fs, rooms, people))
        .child(main)
        .semantics(Semantics::new(Role::Group).label(t("Mixing desk").to_owned()));
    crate::views::Sidebar::Nodes.layout(fs, row)
}

// ----- The rack: rooms as rack units -----

fn rack(ui: &Ui, fs: &Fs, rooms: Memo<Vec<Room>>, people: Memo<Vec<Person>>) -> El {
    let unit = ui.theme().spacing.unit;
    let keys = Memo::new(move || rooms.with(|v| v.iter().map(|r| (r.id, r.name.clone(), r.voice)).collect::<Vec<_>>()));
    let list = ui.el("studio_rack_units").column().gap(unit * 1.5).fill_width();
    let (u, f) = (ui.clone(), fs.clone());
    let list = kit::rebuild(list, keys, move |h, keys| {
        for (id, _, _) in keys {
            let _ = h.clone().child(rack_unit(&u, &f, rooms, people, *id));
        }
    });
    let brand = w::row(ui)
        .gap(unit * 2.0)
        .align(Align::Center)
        .padding(Insets::symmetric(unit * 2.0, unit * 2.0))
        .child(match crate::icon::picture(48) {
            Some(img) => w::pixel_image(ui, img, String::new()).width(44.0).height(44.0).semantics(Semantics::new(Role::Image).hidden(true)),
            None => w::spacer(ui),
        })
        .child(w::text(ui, "FreeSpeak").style(StylePatch::new().text_size(ui.theme().type_scale.title).weight(700.0)));
    let scroll = w::scroll(ui).fill_width().child(list.padding(Insets::symmetric(unit, unit * 2.0)));
    w::column(ui)
        .width(236.0)
        .layout(|l| {
            l.shrink = 0.0;
            l.min_height = Length::Px(0.0);
        })
        .padding(Insets::symmetric(unit * 2.0, unit))
        .semantics(Semantics::new(Role::Group).label(t("Nodes").to_owned()))
        .paint(|cx| {
            let k = desk(cx.theme);
            let r = Rect::new(4.0, 6.0, cx.size.width - 4.0, cx.size.height - 6.0);
            if !kit::nine(cx, ID, "rack_frame", 24, 24.0, r) {
                // The rack's rails: dark posts with holes, either side.
                let rad = CornerRadii::all(cx.theme.radii.medium);
                cx.list.fill_rounded(r, rad, kit::vgrad(r, k.off.mix_oklab(k.case, 0.4), k.off));
                cx.list.border(r, rad, 1.0, k.edge);
                for x in [r.min.x + 5.0, r.max.x - 5.0] {
                    let mut y = r.min.y + 14.0;
                    while y < r.max.y - 10.0 {
                        cx.list.fill_rounded(Rect::new(x - 2.0, y - 3.0, x + 2.0, y + 3.0), CornerRadii::all(1.5), Brush::Solid(Color::BLACK.with_alpha(0.55)));
                        y += 22.0;
                    }
                }
            }
        })
        .child(brand)
        .child(scroll)
}

fn rack_unit(ui: &Ui, fs: &Fs, rooms: Memo<Vec<Room>>, people: Memo<Vec<Person>>, id: u32) -> El {
    let unit = ui.theme().spacing.unit;
    let room = Memo::new(move || rooms.with(|v| v.iter().find(|r| r.id == id).cloned()));
    let Some(first) = room.get_untracked().ok().flatten() else { return w::spacer(ui) };
    let voice = first.voice;
    let k = desk(&ui.theme());
    // The name window: lit display letters on dark glass, readable in every skin.
    let glass = k.off;
    let lit = ensure_contrast(if voice { k.led } else { k.accent.mix_oklab(Color::WHITE, 0.3) }, glass, 4.5);
    let name = w::text(ui, first.name.clone())
        .truncate()
        .style(StylePatch::new().foreground(lit).background(glass).radius(3.0).padding(Insets::symmetric(unit, unit * 2.0)).weight(600.0).text_size(ui.theme().type_scale.body + 1.0))
        .fill_width();
    let detail_fg = ensure_contrast(k.text, k.panel, 4.5);
    let detail = w::text(ui, move || {
        room.with(|r| match r {
            Some(r) if r.voice && r.people.is_empty() => t("empty").to_owned(),
            Some(r) if r.voice => tf!("{} in the node", r.people.len()),
            Some(r) if r.unread > 0 => tf!("{} unread", r.unread),
            Some(_) => t("text node").to_owned(),
            None => String::new(),
        })
    })
    .style(StylePatch::new().foreground(detail_fg).text_size(ui.theme().type_scale.small));
    let tall = if voice { 74.0 } else { 58.0 };
    let el = ui
        .el("studio_rack_unit")
        .column()
        .fill_width()
        .height(tall)
        .gap(unit)
        .justify(Justify::Center)
        .padding(Insets { top: unit * 1.5, bottom: unit * 1.5, start: unit * 4.5, end: unit * 7.0 })
        .style(StylePatch::new().background(k.panel).radius(ui.theme().radii.small))
        .paint(move |cx| {
            let k = desk(cx.theme);
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            let Some(room) = room.get() else { return };
            if !kit::nine(cx, ID, if room.voice { "rack_unit_voice" } else { "rack_unit_text" }, 16, 12.0, r) {
                kit::once(cx, "studio-rack-unit", u64::from(id), |cx| {
                    cx.list.push_clip(r, CornerRadii::all(cx.theme.radii.small));
                    kit::brushed(cx, r, k.panel, id.wrapping_mul(977));
                    cx.list.pop_clip();
                    // Rack ears with their screws.
                    for x in [7.0, cx.size.width - 7.0] {
                        cx.list.fill_rect(Rect::new(x - 6.0, 0.0, x + 6.0, cx.size.height), Brush::Solid(Color::BLACK.with_alpha(0.12)));
                        kit::screw(cx, Point::new(x, 11.0), 3.2, k.panel.mix_oklab(Color::WHITE, 0.3));
                        kit::screw(cx, Point::new(x, cx.size.height - 11.0), 3.2, k.panel.mix_oklab(Color::WHITE, 0.3));
                    }
                });
            }
            if room.here {
                cx.list.border(r.deflate(Insets::all(1.0)), CornerRadii::all(cx.theme.radii.small), 2.0, k.accent);
                kit::glow(cx, r, cx.theme.radii.small, k.accent.with_alpha(0.25), 10.0);
            }
            // The lamp: green while you are here, amber while others are in it, the accent
            // for unread; a ring when dark. Shape tells too: the unread lamp is a diamond.
            let lc = Point::new(cx.size.width - 20.0, 16.0);
            let (color, on) = if room.here {
                (k.led, true)
            } else if room.voice && !room.people.is_empty() {
                (k.amber, true)
            } else if room.unread > 0 {
                (k.accent, true)
            } else {
                (k.red, false)
            };
            if room.unread > 0 && !room.voice && !room.here {
                let mut p = Path::new();
                p.move_to(Point::new(lc.x, lc.y - 6.0));
                p.line_to(Point::new(lc.x + 6.0, lc.y));
                p.line_to(Point::new(lc.x, lc.y + 6.0));
                p.line_to(Point::new(lc.x - 6.0, lc.y));
                p.close();
                kit::glow(cx, Rect::new(lc.x - 5.0, lc.y - 5.0, lc.x + 5.0, lc.y + 5.0), 5.0, color.with_alpha(0.6), 10.0);
                cx.list.push(Item::FillPath { path: p, brush: Brush::Solid(color), even_odd: false });
            } else {
                lamp(cx, lc, 4.5, color, on);
            }
            // Mini meters: one bar per person in the room, lit by their live level.
            if room.voice {
                let levels: Vec<f32> = people.with(|v| room.people.iter().map(|l| v.iter().find(|p| p.leaf == *l).map_or(0.0, |p| p.level)).collect());
                let n = levels.len().clamp(1, 8);
                let top = 28.0;
                let bottom = cx.size.height - 10.0;
                let x0 = cx.size.width - 44.0;
                let bw = 3.0;
                for i in 0..n {
                    let x = x0 + i as f32 * 4.5;
                    if x > cx.size.width - 10.0 {
                        break;
                    }
                    let lv = levels.get(i).copied().unwrap_or(0.0);
                    kit::leds(cx, Rect::new(x, top, x + bw, bottom), 8, lv, [k.led, k.amber, k.red], k.off, true, 1.0);
                }
            }
        })
        .child(name)
        .child(detail);
    let f = fs.clone();
    let el = kit::press(
        el,
        move || {
            room.with(|r| match r {
                Some(r) if r.voice => {
                    let base = tf!("{}, voice node, {} in it", r.name, r.people.len());
                    if r.here { tf!("{}, you are here", base) } else { base }
                }
                Some(r) if r.unread > 0 => tf!("{}, text node, {} unread", r.name, r.unread),
                Some(r) if r.here => tf!("{}, text node, open", r.name),
                Some(r) => tf!("{}, text node", r.name),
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
    w::tooltip(&el, if voice { t("Switch to this node's desk") } else { t("Open this node's track") });
    stage::node_context(fs, el, id)
}

// ----- The transport bar: FreeSpeak's trust strip in a lit frame -----

fn transport(ui: &Ui, fs: &Fs, show_safety: Signal<bool>) -> El {
    let unit = ui.theme().spacing.unit;
    ui.el("studio_transport")
        .row()
        .fill_width()
        .align(Align::Center)
        .padding(Insets::symmetric(unit * 0.5, unit * 2.0))
        .layout(|l| l.shrink = 0.0)
        .paint(|cx| {
            let k = desk(cx.theme);
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            if !kit::nine(cx, ID, "transport_frame", 12, 10.0, r) {
                let rad = CornerRadii::all(cx.theme.radii.medium);
                cx.list.fill_rounded(r, rad, kit::vgrad(r, k.off.mix_oklab(k.panel, 0.5), k.off));
                kit::glow(cx, r, cx.theme.radii.medium, k.led.with_alpha(0.18), 12.0);
                cx.list.border(r, rad, 1.5, k.led.with_alpha(0.65));
            }
        })
        .child(counter(ui, fs))
        .child(stage::trust_strip_bare(ui, fs, show_safety).grow(1.0))
}

/// The transport's counter: the room on the desk and how long you have been in it, in the
/// desk's lit figures, as a recorder shows its position.
fn counter(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let now = stage::now(fs);
    let voice = fs.revs.voice;
    // A Memo: the text is laid out again when the figures change, not on every voice update.
    let words = Memo::new(move || {
        voice.get();
        now.with(|n| match n.as_ref().filter(|n| n.voice_room.is_some()) {
            Some(n) => format!("● {}  {}", n.voice_room_name, n.since.map(stage::clock).unwrap_or_default()),
            None => String::new(),
        })
    });
    let led = desk(&ui.theme()).led;
    w::text(ui, move || words.get())
        .nowrap()
        .truncate()
        .style(StylePatch::new().mono(true).weight(700.0).foreground(led))
        .padding(Insets::symmetric(0.0, unit * 2.0))
        .layout(|l| {
            l.shrink = 0.0;
            l.max_width = Length::Px(320.0);
        })
}

// ----- The timeline track: messages as clips -----

/// A message placed on the track: where it starts (track units, a pixel each) and how wide.
#[derive(Clone, Debug, PartialEq)]
struct Clip {
    msg: Msg,
    at: f64,
    width: f32,
}

/// Pixels of track between clips for each second of silence, and the most a silence takes.
const SILENCE_PX_PER_SEC: f64 = 1.5;
const SILENCE_MAX_PX: f64 = 180.0;
const CLIP_GAP: f64 = 14.0;

fn clip_width(m: &Msg) -> f32 {
    let n = kit::plain(&m.line).chars().count() as f32;
    (n * 6.5 + 70.0).clamp(150.0, 340.0)
}

/// Clips laid along the track: each starts after the one before, plus its silence (capped),
/// so the track reads as time without long gaps of nothing.
fn lay_out(msgs: &[Msg]) -> Vec<Clip> {
    let mut out: Vec<Clip> = Vec::with_capacity(msgs.len());
    for m in msgs {
        let width = clip_width(m);
        let at = match out.last() {
            Some(p) => {
                let silence = ((m.secs - p.msg.secs).max(0.0) * SILENCE_PX_PER_SEC).min(SILENCE_MAX_PX);
                p.at + f64::from(p.width) + CLIP_GAP + silence
            }
            None => 0.0,
        };
        out.push(Clip { msg: m.clone(), at, width });
    }
    out
}

fn track(ui: &Ui, fs: &Fs, now: Memo<Option<Now>>) -> El {
    let unit = ui.theme().spacing.unit;
    let lines = stage::lines(fs);
    let u0 = ui.clone();
    let items: Signal<Vec<Clip>> = Signal::new(Vec::new());
    let _ = Effect::new(move || {
        let laid = lines.with(|l| lay_out(&kit::msgs(l)));
        items.set(laid);
    });
    let f = fs.clone();
    let tl = timeline(
        ui,
        t("Messages"),
        items,
        |c: &Clip| c.at,
        |c: &Clip| c.msg.key,
        move |c: &Clip| clip(&u0, &f, c),
        TimelineOptions::default().scale(1.0).lead(unit * 6.0).along(Place::Start).across(Place::Start),
    );
    let f2 = fs.clone();
    let tl = tl.on_near_oldest(move || stage::older(&f2));
    let back = tl.back();
    let tl2 = tl.clone();
    let track_el: El = tl.into();
    let track_el = track_el.grow(1.0).layout(|l| l.min_height = Length::Px(118.0)).paint(|cx| {
        // The lane: dark, with bar lines and a faint grid, and the playhead at "now".
        let k = desk(cx.theme);
        let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
        if !kit::slot(cx, ID, "track_lane", r) {
            cx.list.fill_rect(r, kit::vgrad(r, k.off.mix_oklab(k.panel, 0.25), k.off));
            let mut x = 0.0;
            let mut i = 0;
            while x < cx.size.width {
                let strong = i % 4 == 0;
                cx.list.fill_rect(Rect::new(x, 0.0, x + 1.0, cx.size.height), Brush::Solid(k.edge.with_alpha(if strong { 0.55 } else { 0.22 })));
                x += 40.0;
                i += 1;
            }
            for y in [cx.size.height / 3.0, cx.size.height * 2.0 / 3.0] {
                cx.list.fill_rect(Rect::new(0.0, y, cx.size.width, y + 1.0), Brush::Solid(k.edge.with_alpha(0.2)));
            }
        }
    });
    let head = cx_head(ui, now);
    let u = ui.clone();
    let live = show(ui, move || back.get() > 0.0, move || {
        let tl3 = tl2.clone();
        w::button(&u, t("Back to now"), move || tl3.go_live()).variant("primary")
    })
    .el();
    let lane_head = w::column(ui)
        .width(112.0)
        .gap(unit)
        .padding(Insets::all(unit * 2.0))
        .layout(|l| l.shrink = 0.0)
        .style(StylePatch::new().background(desk(&ui.theme()).panel))
        .child(head)
        .child(live);
    ui.el("studio_track")
        .row()
        .fill_width()
        .height(164.0)
        .layout(|l| l.shrink = 1.0)
        .layout(|l| l.min_height = Length::Px(120.0))
        .clip()
        .style(StylePatch::new().radius(ui.theme().radii.medium).border(desk(&ui.theme()).edge).border_width(1.0))
        .child(lane_head)
        .child(track_el)
}

/// The lane's head: the open text room's name, as a track name.
fn cx_head(ui: &Ui, now: Memo<Option<Now>>) -> El {
    let k = desk(&ui.theme());
    w::column(ui)
        .gap(2.0)
        .child(w::text(ui, t("TRACK")).style(StylePatch::new().foreground(ensure_contrast(k.text.with_alpha(1.0), k.panel, 4.5)).text_size(ui.theme().type_scale.small).weight(700.0)))
        .child(
            w::text(ui, move || now.with(|n| n.as_ref().map(|n| n.text_room_name.clone()).unwrap_or_default()))
                .truncate()
                .style(StylePatch::new().weight(700.0)),
        )
}

fn clip(ui: &Ui, fs: &Fs, c: &Clip) -> El {
    let unit = ui.theme().spacing.unit;
    let th = ui.theme();
    let k = desk(&th);
    let hue = if c.msg.fp.is_empty() { k.edge } else { kit::hue_of(&c.msg.fp, 0.55, 0.5) };
    let body_bg = th.colors.card.mix_oklab(hue, 0.32);
    let fg = ensure_contrast(th.colors.text, body_bg, 4.5);
    let mut said = kit::plain(&c.msg.line);
    if said.chars().count() > 160 {
        said = said.chars().take(157).collect::<String>() + "...";
    }
    let time = crate::model::format_clock(c.msg.at);
    let head_text = if c.msg.name.is_empty() { time.clone() } else { format!("{}  {}", c.msg.name, time) };
    let block = ui
        .el("studio_clip")
        .column()
        .width(c.width)
        .gap(2.0)
        .padding(Insets::symmetric(unit * 1.5, unit * 2.5))
        .style(StylePatch::new().background(body_bg).radius(th.radii.small).foreground(fg))
        .paint(move |cx| {
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            let rad = CornerRadii::all(cx.theme.radii.small);
            kit::glow(cx, r, cx.theme.radii.small, hue.with_alpha(0.35), 10.0);
            // The clip's colour band down its start, as a DAW colours its regions.
            cx.list.push_clip(r, rad);
            cx.list.fill_rect(Rect::new(0.0, 0.0, 4.0, cx.size.height), Brush::Solid(hue));
            // A faint waveform along the bottom, from the words' lengths.
            let base = cx.size.height - 6.0;
            let mut x = 8.0;
            let mut i = 0u32;
            while x < cx.size.width - 6.0 {
                let h = 2.0 + kit::noise(i.wrapping_add(cx.size.width as u32)) * 6.0;
                cx.list.fill_rect(Rect::new(x, base - h, x + 1.5, base), Brush::Solid(hue.with_alpha(0.35)));
                x += 3.0;
                i += 1;
            }
            cx.list.pop_clip();
            cx.list.border(r, rad, 1.0, hue.mix_oklab(Color::WHITE, 0.2));
        })
        .child(w::text(ui, head_text).truncate().style(StylePatch::new().foreground(fg).text_size(th.type_scale.small).weight(700.0)))
        .child(stage::file_thumb(ui, fs, &c.msg.line, c.width - unit * 5.0, 40.0)
            .unwrap_or_else(|| w::text(ui, said.clone()).style(StylePatch::new().foreground(fg)).layout(|l| l.max_height = Length::Px(40.0)).clip()));
    let spoken = if c.msg.name.is_empty() { said.clone() } else { format!("{}, {}: {}", c.msg.name, time, said) };
    let block = block.semantics(Semantics::new(Role::ListItem).label(spoken.clone()));
    let block = stage::file_opens(fs, block, &c.msg.line, spoken);
    w::tooltip(&block, said);
    let mut col = w::column(ui).gap(0.0).align(Align::Start).child(block);
    if let Line::Text(l) = &c.msg.line {
        crate::views::chat::attach_local_message_actions(fs, &col, l);
        if !l.reactions.is_empty() {
            // Markers: a stem down from the clip to each reaction on the lane below.
            let mut markers = w::row(ui).gap(unit).padding(Insets { top: 0.0, bottom: 0.0, start: unit * 2.0, end: 0.0 });
            let own = fs.with(|m| crate::views::session::with_session(m, |s| s.own_fp.clone()));
            for chip in &l.reactions {
                markers = markers.child(marker(ui, fs, l.id, chip, &own, hue));
            }
            col = col
                .child(ui.el("studio_stem").width(2.0).height(10.0).style(StylePatch::new().background(hue)).layout(move |l| l.margin.start = unit * 4.0))
                .child(markers);
        }
    }
    col
}

/// A reaction as a marker pin on the lane: its picture and count; pressing adds or takes back
/// yours.
fn marker(ui: &Ui, fs: &Fs, id: freespeak_core::bots::MessageId, chip: &crate::emoji::Chip, own: &str, hue: Color) -> El {
    let unit = ui.theme().spacing.unit;
    let th = ui.theme();
    let mine = chip.who.iter().any(|f| f == own);
    let bg = th.colors.panel.mix_oklab(hue, if mine { 0.45 } else { 0.18 });
    let fg = ensure_contrast(th.colors.text, bg, 4.5);
    let mut el = ui
        .el("studio_marker")
        .row()
        .gap(unit)
        .align(Align::Center)
        .height(28.0)
        .padding(Insets::symmetric(0.0, unit * 2.0))
        .style(StylePatch::new().background(bg).radius(14.0).border(hue).border_width(if mine { 2.0 } else { 1.0 }).foreground(fg));
    match kit::emoji(fs, &chip.emoji, 18.0) {
        Some(img) => el = el.child(w::image(ui, img, String::new()).width(18.0).height(18.0).semantics(Semantics::new(Role::Image).hidden(true))),
        None => el = el.child(w::text(ui, chip.emoji.chars().take(8).collect::<String>()).style(StylePatch::new().foreground(fg))),
    }
    let n = chip.who.len();
    el = el.child(w::text(ui, n.to_string()).style(StylePatch::new().foreground(fg).weight(700.0)));
    let name = tf!("{} {}", kit::emoji_name(&chip.emoji), n);
    let (f, e) = (fs.clone(), chip.emoji.clone());
    let el = kit::press(el, move || name.clone(), move || Some(mine), move || stage::react(&f, id, &e));
    w::tooltip(&el, kit::emoji_name(&chip.emoji));
    el
}

// ----- The desk: channel strips and the master section -----

fn desk_row(ui: &Ui, fs: &Fs, people: Memo<Vec<Person>>, now: Memo<Option<Now>>, show_safety: Signal<bool>) -> El {
    let unit = ui.theme().spacing.unit;
    let leaves = kit::room_leaves(people, now);
    // On a tall window the faders grow, so the desk fills the height as in the picture
    // (in steps, so a resize rebuilds the strips only now and then).
    let room = fs.room_height;
    let fader_len = Memo::new(move || ((room.get() - 660.0).clamp(FADER, FADER_MAX) / 30.0).floor() * 30.0);
    let keys = Memo::new(move || (leaves.get(), fader_len.get()));
    // The strips share the width between the rack and the master section, and scroll
    // sideways once they are down to their narrowest.
    let strips = ui
        .el("studio_strips")
        .row()
        .gap(unit * 2.0)
        .padding(Insets::all(unit * 2.0))
        .align(Align::Stretch)
        .layout(|l| {
            l.min_width = Length::Percent(1.0);
            l.min_height = Length::Percent(1.0);
        });
    let (u, f) = (ui.clone(), fs.clone());
    let strips = kit::rebuild(strips, keys, move |h, (leaves, len)| {
        if leaves.is_empty() {
            let _ = h.clone().child(
                w::column(&u)
                    .grow(1.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .gap(unit * 2.0)
                    .padding(Insets::all(unit * 6.0))
                    .child(w::heading(&u, 3, t("No node on the desk")))
                    .child(w::text(&u, t("Press a voice node in the rack to bring its people up as channel strips.")).variant("muted")),
            );
            return;
        }
        for leaf in leaves {
            let _ = h.clone().child(strip(&u, &f, people, *leaf, *len));
        }
    });
    let scroller = ui
        .el("studio_strip_scroll")
        .scroll()
        .scroll_x()
        .row()
        .grow(1.0)
        .layout(|l| {
            l.min_width = Length::Px(0.0);
            l.max_height = Length::Auto;
        })
        .semantics(Semantics::new(Role::Group).label(t("Channel strips").to_owned()))
        .child(strips);
    w::row(ui)
        .fill_width()
        .grow(1.0)
        .gap(unit * 2.0)
        .align(Align::Stretch)
        .layout(|l| l.shrink = 0.0)
        .child(scroller)
        .child(master(ui, fs, people, now, show_safety))
}

/// Fader length in the strips, and the longest it grows to on a tall window.
const FADER: f32 = 150.0;
const FADER_MAX: f32 = 330.0;

fn strip(ui: &Ui, fs: &Fs, people: Memo<Vec<Person>>, leaf: u32, fader_len: f32) -> El {
    let unit = ui.theme().spacing.unit;
    let one = kit::one(people, leaf);
    let Some(first) = one.get_untracked().ok().flatten() else { return w::spacer(ui) };
    let name = kit::who(&first);
    let you = first.you;
    let th = ui.theme();
    let k = desk(&th);

    // The head: a talk lamp (a lit dot with sound waves while talking, a slashed ring when
    // silenced), then the avatar in its frame.
    let lamp_el = ui.el("studio_talk_lamp").fill_width().height(18.0).paint(move |cx| {
        let k = desk(cx.theme);
        let Some(p) = one.get() else { return };
        let c = Point::new(10.0, 9.0);
        if p.muted_for_me || (p.you && p.muted) {
            let mut s = Stroke::new(2.0);
            s.cap = remedy_ui::paint::StrokeCap::Round;
            cx.list.push(Item::StrokePath { path: Path::circle(c, 5.0), stroke: s.clone(), brush: Brush::Solid(k.red) });
            let mut l = Path::new();
            l.move_to(Point::new(c.x - 4.0, c.y + 4.0));
            l.line_to(Point::new(c.x + 4.0, c.y - 4.0));
            cx.list.push(Item::StrokePath { path: l, stroke: s, brush: Brush::Solid(k.red) });
        } else {
            lamp(cx, c, 4.5, if p.soloed { k.amber } else { k.led }, p.speaking);
            if p.speaking {
                for (i, rr) in [8.0f32, 12.0].iter().enumerate() {
                    let mut a = Path::new();
                    let x = c.x + 4.0 + i as f32 * 3.0;
                    a.move_to(Point::new(x, c.y - rr * 0.45));
                    a.quad_to(Point::new(x + rr * 0.35, c.y), Point::new(x, c.y + rr * 0.45));
                    cx.list.push(Item::StrokePath { path: a, stroke: Stroke::new(1.5), brush: Brush::Solid(k.led.with_alpha(0.8 - i as f32 * 0.25)) });
                }
            }
        }
        if p.soloed {
            let _ = cx.text(t("SOLO"), Point::new(cx.size.width - 4.0, 9.0), Vec2::new(1.0, 0.5), TextPaint { size: 10.0, weight: 700.0, color: k.amber, mono: true });
        }
    });
    let pic = stage::avatar(ui, fs, &first.fp, &name, 64.0);
    let frame = ui
        .el("studio_avatar_frame")
        .row()
        .justify(Justify::Center)
        .padding(Insets::all(4.0))
        .paint(move |cx| {
            let k = desk(cx.theme);
            let r = Rect::new((cx.size.width - 72.0) / 2.0, 0.0, (cx.size.width + 72.0) / 2.0, 72.0);
            let speaking = one.with(|p| p.as_ref().is_some_and(|p| p.speaking));
            if speaking {
                kit::glow(cx, r, 8.0, k.led.with_alpha(0.55), 14.0);
            }
            cx.list.fill_rounded(r, CornerRadii::all(8.0), Brush::Solid(k.off));
            cx.list.border(r, CornerRadii::all(8.0), if speaking { 2.0 } else { 1.0 }, if speaking { k.led } else { k.edge });
        })
        .child(pic);
    let name_el = w::text(ui, name.clone()).truncate().style(StylePatch::new().weight(600.0).text_align(remedy_ui::style::TextAlign::Center)).fill_width().layout(|l| l.align_self = Some(Align::Center));
    // A Memo: `one` changes with every voice level, the words far less often.
    let state = Memo::new(move || one.with(|p| p.as_ref().map(kit::state_words).unwrap_or_default()));
    let state = w::text(ui, move || state.get())
        .truncate()
        .variant("small")
        .fill_width();

    // The meter: their live level, as a column of LEDs with a scale.
    let meter_name = tf!("{} level", name);
    let meter = ui
        .el("studio_meter")
        .width(22.0)
        .height(fader_len)
        .layout(|l| l.shrink = 0.0)
        .paint(move |cx| {
            let k = desk(cx.theme);
            let level = one.with(|p| p.as_ref().map_or(0.0, |p| p.level));
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            cx.list.fill_rounded(r, CornerRadii::all(3.0), Brush::Solid(k.off));
            cx.list.border(r, CornerRadii::all(3.0), 1.0, k.edge);
            kit::leds(cx, r.deflate(Insets::all(4.0)), 18, level, [k.led, k.amber, k.red], k.off, true, 2.0);
        })
        .semantics(move || Semantics::new(Role::Progress).label(meter_name.clone()).numeric(f64::from(one.with(|p| p.as_ref().map_or(0.0, |p| p.level))), 0.0, 1.0));

    let body = if you {
        // Your own strip: no fader or mute for yourself, only your level and your mic.
        w::column(ui)
            .gap(unit * 2.0)
            .align(Align::Center)
            .child(
                w::row(ui)
                    .gap(unit * 2.0)
                    .align(Align::End)
                    .child(w::text(ui, move || if one.with(|p| p.as_ref().is_some_and(|p| p.muted)) { t("Your microphone is off").to_owned() } else { t("Your microphone").to_owned() }).variant("small").width(70.0))
                    .child(meter),
            )
    } else {
        let value = Signal::new(f64::from(first.volume));
        let _ = Effect::new(move || {
            let v = one.with(|p| p.as_ref().map_or(1.0, |p| p.volume));
            if (value.get_untracked().unwrap_or(1.0) - f64::from(v)).abs() > 1e-3 {
                value.set(f64::from(v));
            }
        });
        let f = fs.clone();
        let _ = Effect::new(move || {
            let v = value.get() as f32;
            // Only a move of the fader by the person changes the volume.
            let model = untrack(|| one.with(|p| p.as_ref().map_or(1.0, |p| p.volume)));
            if (v - model).abs() > 1e-3 {
                stage::set_volume(&f, leaf, v);
            }
        });
        let fd = fader(
            ui,
            tf!("Volume for {}", name),
            value,
            FaderOptions::default().range(0.0, f64::from(MAX_VOLUME)).ticks(9).length(fader_len).value_text(|v| format!("{}%", (v * 100.0).round() as u32)),
        );
        w::tooltip(&fd, t("How loud they are for you only. Drag, scroll, or use the arrow keys."));
        let (f1, f2) = (fs.clone(), fs.clone());
        let n1 = name.clone();
        let n2 = name.clone();
        let mute = plate(ui, t("MUTE"), k.accent, move || tf!("Mute {}", n1), move || one.with(|p| p.as_ref().is_some_and(|p| p.muted_for_me)), move || stage::toggle_mute_for_me(&f1, leaf));
        w::tooltip(&mute, t("Silence them for you only. Nobody else is told."));
        let solo = plate(ui, t("SOLO"), k.amber, move || tf!("Solo {}", n2), move || one.with(|p| p.as_ref().is_some_and(|p| p.soloed)), move || stage::toggle_solo(&f2, leaf));
        w::tooltip(&solo, t("Hear only the soloed people, for you only."));
        w::column(ui)
            .gap(unit * 2.0)
            .align(Align::Center)
            .child(w::row(ui).gap(unit * 3.0).align(Align::Center).child(fd).child(meter))
            .child(w::column(ui).gap(unit * 1.5).fill_width().child(mute).child(solo))
    };
    ui.el("studio_strip")
        .column()
        .grow(1.0)
        .layout(|l| {
            l.shrink = 0.0;
            l.min_width = Length::Px(150.0);
            l.max_width = Length::Px(260.0);
        })
        .gap(unit * 1.5)
        .padding(Insets::symmetric(unit * 3.0, unit * 3.0))
        .style(StylePatch::new().background(k.panel).radius(th.radii.medium))
        .paint(move |cx| {
            let k = desk(cx.theme);
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            if !kit::nine(cx, ID, "strip_panel", 16, 12.0, r) {
                panel(cx, r, &k, false, leaf.wrapping_mul(7349));
                // A centre seam and scribble strip, as a real desk has.
                cx.list.fill_rect(Rect::new(10.0, cx.size.height - 4.0, cx.size.width - 10.0, cx.size.height - 3.0), Brush::Solid(Color::BLACK.with_alpha(0.25)));
            }
        })
        .semantics(Semantics::new(Role::Group).label(name))
        .child(lamp_el)
        .child(frame)
        .child(name_el)
        .child(state)
        .child(body)
}

/// A square desk button with a lit cap: `cap` letters on it, named by `name`, lit in `color`
/// while `on`.
fn plate(ui: &Ui, cap: &str, color: Color, name: impl Fn() -> String + 'static, on: impl Fn() -> bool + 'static, f: impl Fn() + 'static) -> El {
    let on = Rc::new(on);
    let on2 = on.clone();
    let th = ui.theme();
    let base = th.colors.card;
    let lit_bg = base.mix_oklab(color, 0.55);
    let fg_lit = ensure_contrast(th.colors.text, lit_bg, 4.5);
    let fg_base = ensure_contrast(th.colors.text, base, 4.5);
    let el = ui
        .el("studio_plate")
        .row()
        .fill_width()
        .height(32.0)
        .justify(Justify::Center)
        .align(Align::Center)
        .style(StylePatch::new().radius(th.radii.small))
        .child(w::text(ui, cap.to_owned()).style(StylePatch::new().weight(700.0).text_size(th.type_scale.small + 1.0)))
        .paint(move |cx| {
            let lit = on2();
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            let rad = CornerRadii::all(cx.theme.radii.small);
            cx.list.push(Item::Shadow { rect: r, radii: rad, offset: Vec2::new(0.0, 2.0), blur: 3.0, spread: 0.0, color: Color::BLACK.with_alpha(0.5) });
            if lit {
                kit::glow(cx, r, cx.theme.radii.small, color.with_alpha(0.55), 12.0);
            }
            let face = if lit { lit_bg } else { base };
            cx.list.fill_rounded(r, rad, kit::vgrad(r, face.mix_oklab(Color::WHITE, 0.1), face.mix_oklab(Color::BLACK, 0.12)));
            cx.list.border(r, rad, 1.0, if lit { color } else { color.with_alpha(0.55) });
            // The lit strip along the cap's top.
            cx.list.fill_rect(Rect::new(6.0, 3.0, cx.size.width - 6.0, 5.0), Brush::Solid(if lit { color.mix_oklab(Color::WHITE, 0.3) } else { color.with_alpha(0.25) }));
        });
    // The cap's background is what its letters sit on.
    let me = el.clone();
    let on3 = on.clone();
    let el = el.bind(move || {
        let lit = on3();
        let _ = me.clone().style(StylePatch::new().background(if lit { lit_bg } else { base }).foreground(if lit { fg_lit } else { fg_base }).radius(th.radii.small));
        me.repaint();
    });
    kit::press(el, name, move || Some(on()), f)
}

fn master(ui: &Ui, fs: &Fs, people: Memo<Vec<Person>>, now: Memo<Option<Now>>, show_safety: Signal<bool>) -> El {
    let unit = ui.theme().spacing.unit;
    let th = ui.theme();
    let k = desk(&th);
    let voice = fs.revs.voice;
    // A Memo: the display is laid out again when the figures change, not on every voice update.
    let words = Memo::new(move || {
        voice.get();
        now.with(|n| match n {
            Some(n) if n.voice_room.is_some() => format!("{}  {}", n.voice_room_name, n.since.map(stage::clock).unwrap_or_default()),
            _ => t("OFF AIR").to_owned(),
        })
    });
    let shown = display_text(
        ui,
        move || words.get(),
        DisplayOptions::default(),
    )
    .fill_width();
    let f1 = fs.clone();
    let open = stage::mic_open(fs);
    let mic = big_button(
        ui,
        move || kit::mic_name(&now.get()),
        move || stage::toggle_mic(&f1),
        BigButtonOptions::default().look(ButtonLook::Plate).size(40.0).variant("ok").hide_label(true).lit(move || open.get()),
    );
    let mic = cap_icon(mic, w::Icon::Mic, 18.0, k.off, 22.0, move || now.with(|n| n.as_ref().is_some_and(|n| n.muted)));
    w::tooltip(&mic, crate::stage::mic_tip(fs));
    let f2 = fs.clone();
    let deafen = big_button(
        ui,
        t("Deafen"),
        move || stage::toggle_deafen(&f2),
        BigButtonOptions::default().look(ButtonLook::Plate).size(40.0).variant("danger").hide_label(true).lit(move || now.with(|n| n.as_ref().is_some_and(|n| n.deafened))),
    );
    let deafen = cap_icon(deafen, w::Icon::Headphones, 18.0, Color::WHITE, 22.0, move || now.with(|n| n.as_ref().is_some_and(|n| n.deafened)));
    w::tooltip(&deafen, t("Stop hearing everyone. Your microphone is not changed."));

    // Talk by: a rotary switch with three positions.
    let pos = Signal::new(0.0f64);
    let _ = Effect::new(move || {
        let m = now.with(|n| n.as_ref().map_or(VoiceMode::Vad, |n| n.mode));
        let i = kit::MODES.iter().position(|x| *x == m).unwrap_or(1) as f64;
        if pos.get_untracked().unwrap_or(-1.0) != i {
            pos.set(i);
        }
    });
    let f3 = fs.clone();
    let _ = Effect::new(move || {
        let i = pos.get().round().clamp(0.0, 2.0) as usize;
        let want = kit::MODES[i];
        if untrack(|| now.with(|n| n.as_ref().map(|n| n.mode))) != Some(want) {
            stage::set_mode(&f3, want);
        }
    });
    let rotary = knob(ui, t("Talk by"), pos, KnobOptions::default().range(0.0, 2.0).step(1.0).sweep(120.0).size(64.0).value_text(|v| kit::mode_name(kit::MODES[(v.round().clamp(0.0, 2.0)) as usize])));
    w::tooltip(&rotary, t("How your microphone turns on: hold to talk, when you speak, or always"));
    let mode_marks = w::column(ui).gap(2.0).children_of(kit::MODES.iter().map(|m| {
        let m = *m;
        let on_fg = ensure_contrast(k.led, th.colors.panel, 4.5);
        let off_fg = ensure_contrast(th.colors.muted, th.colors.panel, 4.5);
        w::text(ui, kit::mode_short(m))
            .style(StylePatch::new().text_size(th.type_scale.small).mono(true))
            .bind_style(move || {
                let on = now.with(|n| n.as_ref().is_some_and(|n| n.mode == m));
                StylePatch::new().foreground(if on { on_fg } else { off_fg }).weight(if on { 700.0 } else { 400.0 })
            })
    }));
    let talk = w::row(ui).gap(unit * 3.0).align(Align::Center).child(rotary).child(mode_marks);

    // Lit by the talk key too, so it is seen to register.
    let (held, down) = (Signal::new(false), stage::talk_key_down(fs));
    let f4 = fs.clone();
    let _ = Effect::new(move || {
        let down = held.get();
        untrack(|| stage::ptt(&f4, down));
    });
    let u = ui.clone();
    let hold = show(ui, move || now.with(|n| n.as_ref().is_some_and(|n| n.mode == VoiceMode::Ptt)), move || {
        big_button(&u, t("Hold to talk"), || {}, BigButtonOptions::default().look(ButtonLook::Plate).size(36.0).variant("warn").held(held).lit(move || held.get() || down.get()))
    })
    .el();

    // The master meter: the loudest of the room, left and right.
    let leaves = kit::room_leaves(people, now);
    let master_level = Memo::new(move || {
        let ls = leaves.get();
        people.with(|v| v.iter().filter(|p| ls.contains(&p.leaf)).map(|p| p.level).fold(0.0f32, f32::max))
    });
    let meters = ui
        .el("studio_master_meter")
        .width(40.0)
        .height(150.0)
        .layout(|l| l.shrink = 0.0)
        .paint(move |cx| {
            let k = desk(cx.theme);
            let lv = master_level.get();
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            cx.list.fill_rounded(r, CornerRadii::all(3.0), Brush::Solid(k.off));
            cx.list.border(r, CornerRadii::all(3.0), 1.0, k.edge);
            let half = (cx.size.width - 12.0) / 2.0;
            kit::leds(cx, Rect::new(4.0, 4.0, 4.0 + half, cx.size.height - 4.0), 20, lv, [k.led, k.amber, k.red], k.off, true, 2.0);
            kit::leds(cx, Rect::new(8.0 + half, 4.0, 8.0 + half * 2.0, cx.size.height - 4.0), 20, lv * 0.94, [k.led, k.amber, k.red], k.off, true, 2.0);
        })
        .semantics(move || Semantics::new(Role::Progress).label(t("Node level").to_owned()).numeric(f64::from(master_level.get()), 0.0, 1.0));

    let caption_fg = ensure_contrast(th.colors.muted, th.colors.panel, 4.5);
    let controls = w::column(ui)
        .gap(unit * 2.0)
        .grow(1.0)
        .child(w::row(ui).gap(unit * 2.0).child(mic).child(deafen))
        .child(talk)
        .child(hold)
        .child(stage::share_controls(ui, fs));
    ui.el("studio_master")
        .column()
        .width(272.0)
        .layout(|l| l.shrink = 0.0)
        .gap(unit * 2.0)
        .padding(Insets::all(unit * 3.0))
        .style(StylePatch::new().background(th.colors.panel).radius(th.radii.medium))
        .paint(move |cx| {
            let k = desk(cx.theme);
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            if !kit::nine(cx, ID, "master_panel", 16, 12.0, r) {
                panel(cx, r, &k, true, 4242);
                cx.list.border(r, CornerRadii::all(cx.theme.radii.medium), 1.0, k.accent.with_alpha(0.45));
            }
        })
        .semantics(Semantics::new(Role::Group).label(t("Master").to_owned()))
        .child(w::text(ui, t("MASTER")).style(StylePatch::new().foreground(caption_fg).weight(700.0).text_size(th.type_scale.small)))
        .child(shown)
        .child(w::row(ui).gap(unit * 3.0).align(Align::Start).child(controls).child(meters))
        .child(w::spacer(ui).grow(1.0))
        .child(sealed(ui, fs, show_safety))
}

/// A big button with its name as an icon on the cap, in `ink`, with a line of `slash` through
/// it while `off()`.
pub(super) fn cap_icon(b: El, icon: w::Icon, size: f32, ink: Color, slash: f32, off: impl Fn() -> bool + 'static) -> El {
    let ui = b.ui().clone();
    let face = ui.el("cap_face").row().align(Align::Center).justify(Justify::Center).width(slash).height(slash).pass_through()
        .style(StylePatch::new().foreground(ink))
        .child(w::icon(&ui, icon, size).style(StylePatch::new().foreground(ink)));
    b.row().align(Align::Center).justify(Justify::Center).child(crate::views::glyphs::struck(face, slash, off))
}

/// The master section's seal: end-to-end encryption and the room's safety number, lit.
/// Pressing it opens the full number and the host's fingerprint.
fn sealed(ui: &Ui, fs: &Fs, show_safety: Signal<bool>) -> El {
    let th = ui.theme();
    let unit = th.spacing.unit;
    let k = desk(&th);
    let number = stage::safety_short(fs);
    let head_fg = ensure_contrast(k.led, k.off, 4.5);
    let body_fg = ensure_contrast(k.text, k.off, 7.0);
    let body = ui
        .el("studio_sealed")
        .column()
        .fill_width()
        .align(Align::Center)
        .justify(Justify::Center)
        .gap(unit * 0.5)
        .padding(Insets::symmetric(unit * 2.0, unit * 2.0))
        .paint(move |cx| {
            let k = desk(cx.theme);
            let r = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
            if kit::slot(cx, ID, "sealed_plate", r) {
                return;
            }
            let rad = CornerRadii::all(cx.theme.radii.large);
            kit::glow(cx, r, cx.theme.radii.large, k.led.with_alpha(0.3), 14.0);
            cx.list.fill_rounded(r, rad, kit::vgrad(r, k.off.mix_oklab(k.panel, 0.3), k.off));
            cx.list.border(r, rad, 2.0, k.led.with_alpha(0.85));
        })
        .child(w::text(ui, t("E2E SEALED")).nowrap().style(StylePatch::new().foreground(head_fg).weight(700.0).text_size(th.type_scale.title).mono(true)))
        .child(w::text(ui, number.clone()).nowrap().style(StylePatch::new().foreground(body_fg).mono(true)));
    let el = kit::press(body, move || tf!("End-to-end encrypted. Safety number {}", number.clone()), move || Some(show_safety.get()), move || show_safety.update(|o| *o = !*o));
    w::tooltip(&el, t("Press to see the full number and the host's fingerprint. Compare them with the others outside FreeSpeak."));
    el
}

/// Small conveniences on elements used above.
trait ElExt {
    fn children_of(self, it: impl Iterator<Item = El>) -> El;
    fn bind_style(self, f: impl Fn() -> StylePatch + 'static) -> El;
}

impl ElExt for El {
    fn children_of(self, it: impl Iterator<Item = El>) -> El {
        it.fold(self, El::child)
    }

    fn bind_style(self, f: impl Fn() -> StylePatch + 'static) -> El {
        let me = self.clone();
        self.bind(move || {
            let _ = me.clone().style(f());
        })
    }
}
