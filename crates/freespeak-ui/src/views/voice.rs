//! Voice: the ring (the voice room as a circle of seats, each lit while that person speaks,
//! with how loud each one is for you set by dragging the seat or with the arrow keys) and
//! the voice bar (microphone, deafen, how the microphone turns on, hold to talk, sharing).

use std::cell::Cell;
use std::f32::consts::TAU;
use std::rc::Rc;
use std::time::{Duration, Instant};

use freespeak_core::voice::VoiceMode;
use remedy_ui::a11y::{Action, Role, Semantics};
use remedy_ui::core::{Insets, Point, Rect, Size, Vec2};
use remedy_ui::input::{Key, PointerPhase};
use remedy_ui::layout::{Align, Length, Position};
use remedy_ui::core::CornerRadii;
use remedy_ui::paint::{Brush, Path, Stroke};
use remedy_ui::reactive::{Memo, Signal};
use remedy_ui::style::{States, StylePatch};
use remedy_ui::view::TextPaint;
use remedy_ui::widgets as w;
use remedy_ui::{show, El, Ui};

use crate::fs::Fs;
use crate::lang::t;
use crate::model::{self, dirty, Live, Model, Screen};
use crate::tf;
use crate::views::session::with_session;

/// Seats drawn on the ring; past this the last seat says how many more there are.
pub const MAX_SEATS: usize = 16;
/// The loudest anyone can be set to for you.
pub const MAX_VOLUME: f32 = 2.0;

/// Where a seat sits, and which way is outwards.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub at: Point,
    pub dir: Vec2,
}

/// `n` places around a circle, the first at the top, clockwise.
pub fn places(n: usize, centre: Point, radius: f32) -> Vec<Place> {
    (0..n)
        .map(|i| {
            let a = TAU * i as f32 / n as f32 - TAU / 4.0;
            let dir = Vec2::new(a.cos(), a.sin());
            Place { at: Point::new(centre.x + dir.x * radius, centre.y + dir.y * radius), dir }
        })
        .collect()
}

/// A seat's side for `n` seats on a circle of `radius`, at most `base`.
pub fn seat_side(n: usize, radius: f32, base: f32) -> f32 {
    if n < 2 {
        return base;
    }
    let chord = 2.0 * radius * (TAU / (2.0 * n as f32)).sin();
    base.min(chord - 8.0).max(24.0)
}

/// Seats shown, and how many more there are.
pub fn seats_shown(n: usize) -> (usize, usize) {
    if n <= MAX_SEATS { (n, 0) } else { (MAX_SEATS - 1, n - (MAX_SEATS - 1)) }
}

/// How far above its place on the ring a seat of side `side` sits at `volume`: level at
/// 100%, higher when louder, lower when quieter, so a dragged seat follows the pointer's way
/// and stays where its volume puts it.
pub fn seat_lift(volume: f32, side: f32) -> f32 {
    (volume.clamp(0.0, MAX_VOLUME) - 1.0) * seat_travel(side)
}

/// How far a seat of side `side` moves for each 100% of volume. Dragging changes the volume
/// by the same measure, so a dragged seat stays under the pointer.
pub fn seat_travel(side: f32) -> f32 {
    side.clamp(24.0, 56.0)
}

/// The volume after dragging a seat of side `side` by `dy` down.
pub fn dragged_volume(volume: f32, dy: f32, side: f32) -> f32 {
    drag_snap(volume - dy / seat_travel(side))
}

/// One step of a person's volume for the arrow keys and assistive technology; Page Up and
/// Page Down move five.
pub const VOLUME_STEP: f32 = 0.05;

/// A dragged volume: whole percents, and caught at 100% when within 4 of it, so it is easy
/// to put back to as they send it.
pub fn drag_snap(v: f32) -> f32 {
    let v = (v.clamp(0.0, MAX_VOLUME) * 100.0).round() / 100.0;
    if (v - 1.0).abs() < 0.04 { 1.0 } else { v }
}

/// The volume `key` moves `v` to on a person's volume control: the arrows one step (Right
/// louder, or Left when `rtl`), Page Up and Page Down five, Home silent, End the loudest; on
/// the step grid, so 97% goes to 100%, not 102%. `None` for any other key.
pub fn key_volume(v: f32, key: &Key, rtl: bool) -> Option<f32> {
    let next = match key {
        Key::ArrowUp => v + VOLUME_STEP,
        Key::ArrowDown => v - VOLUME_STEP,
        Key::ArrowRight if rtl => v - VOLUME_STEP,
        Key::ArrowLeft if rtl => v + VOLUME_STEP,
        Key::ArrowRight => v + VOLUME_STEP,
        Key::ArrowLeft => v - VOLUME_STEP,
        Key::PageUp => v + VOLUME_STEP * 5.0,
        Key::PageDown => v - VOLUME_STEP * 5.0,
        Key::Home => 0.0,
        Key::End => MAX_VOLUME,
        _ => return None,
    };
    Some(on_step(next))
}

/// `v` on the step grid, in range.
fn on_step(v: f32) -> f32 {
    ((v / VOLUME_STEP).round() * VOLUME_STEP).clamp(0.0, MAX_VOLUME)
}

/// A volume as people read it: "85%".
pub fn percent(v: f32) -> String {
    format!("{}%", (v * 100.0).round() as u32)
}

/// Makes `el` the volume control for `leaf`, named `label`: [`key_volume`]'s keys, Enter to
/// mute them for you or bring them back, and to assistive technology a slider in percent
/// that says when they are muted for you, whose click is Mute for me. Without `sideways` Left
/// and Right are left to the theme (moving between people). The theme adds its own drag
/// (through [`drag_snap`]).
pub fn volume_keys(
    el: El,
    fs: &Fs,
    leaf: u32,
    sideways: bool,
    label: impl Fn() -> String + 'static,
    volume: impl Fn() -> f32 + Clone + 'static,
    muted: impl Fn() -> bool + 'static,
) -> El {
    let (f1, f2, v1, v2) = (fs.clone(), fs.clone(), volume.clone(), volume.clone());
    let me = el.clone();
    el.focusable(true)
        .on_key(move |e| {
            if !e.pressed {
                return false;
            }
            if e.key == Key::Enter {
                crate::stage::toggle_mute_for_me(&f1, leaf);
                return true;
            }
            if !sideways && matches!(e.key, Key::ArrowLeft | Key::ArrowRight) {
                return false;
            }
            let Some(v) = key_volume(remedy_ui::reactive::untrack(&v1), &e.key, me.is_rtl()) else { return false };
            crate::stage::set_volume(&f1, leaf, v);
            true
        })
        .semantics(move || {
            let v = volume();
            Semantics::new(Role::Slider)
                .label(label())
                .numeric(f64::from((v * 100.0).round()), 0.0, f64::from(MAX_VOLUME * 100.0))
                .value(if muted() { tf!("{}, muted for you", percent(v)) } else { percent(v) })
                .description(t("Up and down set how loud they are for you; Enter mutes them for you only.").to_owned())
                .action(Action::Increment)
                .action(Action::Decrement)
                .action(Action::Click)
        })
        .on_accessibility_action(move |a| {
            let v = remedy_ui::reactive::untrack(&v2);
            match a {
                Action::Increment => crate::stage::set_volume(&f2, leaf, on_step(v + VOLUME_STEP)),
                Action::Decrement => crate::stage::set_volume(&f2, leaf, on_step(v - VOLUME_STEP)),
                Action::Click => crate::stage::toggle_mute_for_me(&f2, leaf),
                _ => return false,
            }
            true
        })
}

/// A person's volume in a menu: a slider in percent named `label` (5% steps), how loud it is
/// now written beside it, and Mute for me. It follows a change made anywhere else (a seat,
/// the keys) without being rebuilt, so a drag on it is never dropped.
pub fn volume_row(
    ui: &Ui,
    fs: &Fs,
    leaf: u32,
    label: String,
    volume: impl Fn() -> f32 + Clone + 'static,
    muted: impl Fn() -> bool + 'static,
) -> El {
    use remedy_ui::reactive::{untrack, Effect};
    let unit = ui.theme().spacing.unit;
    let pct = Signal::new(f64::from((untrack(&volume) * 100.0).round()));
    let (f, v1, v2) = (fs.clone(), volume.clone(), volume);
    // The slider moved by the person sets the volume...
    let _ = Effect::new(move || {
        let want = pct.get() as f32 / 100.0;
        if (untrack(&v1) - want).abs() > 0.004 {
            crate::stage::set_volume(&f, leaf, want);
        }
    });
    // ...and a volume set anywhere else moves the slider.
    let _ = Effect::new(move || {
        let now = f64::from((v2() * 100.0).round());
        if (untrack(|| pct.get()) - now).abs() > 0.5 {
            pct.set(now);
        }
    });
    let words = w::text(ui, move || percent(pct.get() as f32 / 100.0)).variant("small").nowrap().width(unit * 10.0).layout(|l| l.shrink = 0.0);
    let f = fs.clone();
    let mute = w::button(ui, move || if muted() { t("Unmute for me").to_owned() } else { t("Mute for me").to_owned() }, move || crate::stage::toggle_mute_for_me(&f, leaf))
        .variant("quiet")
        .layout(|l| l.shrink = 0.0);
    w::row(ui)
        .fill_width()
        .gap(unit * 2.0)
        .align(Align::Center)
        .child(w::slider(ui, label, pct, 0.0, f64::from(MAX_VOLUME * 100.0), f64::from(VOLUME_STEP * 100.0)).grow(1.0).layout(|l| l.min_width = Length::Px(0.0)))
        .child(words)
        .child(mute)
}

/// Time in the room, as hours, minutes and seconds.
pub fn clock(t: Duration) -> String {
    let s = t.as_secs();
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// One seat.
#[derive(Clone, Debug, PartialEq)]
pub struct Seat {
    pub leaf: u32,
    pub fp: String,
    pub name: String,
    pub speaking: bool,
    pub you: bool,
    pub muted: bool,
    pub bot: bool,
    pub sharing: bool,
    pub volume: f32,
    /// Silenced for you only.
    pub muted_for_me: bool,
}

/// The ring as it is now.
#[derive(Clone, Debug, PartialEq)]
struct RingView {
    room: String,
    accent: Option<remedy_ui::core::Color>,
    /// When this device came into the room (the clock ticks with the voice signal).
    since: Instant,
    seats: Vec<Seat>,
}

fn ring_view(m: &Model) -> Option<RingView> {
    let Screen::Session(s) = &m.screen else { return None };
    let room = s.voice_room()?;
    let labels = model::space_view_labels(&s.members);
    let bots = s.role_state.bots().to_vec();
    let sharers = s.share.sharers(s.own_leaf);
    let seats = s
        .rooms
        .occupancy
        .iter()
        .filter(|(_, id)| *id == room)
        .filter_map(|(leaf, _)| s.members.iter().find(|x| x.leaf == *leaf))
        .map(|x| Seat {
            leaf: x.leaf,
            fp: x.fingerprint.clone(),
            name: labels.get(&x.fingerprint).cloned().unwrap_or_else(|| x.name.clone()),
            speaking: s.last_spoke.get(&x.leaf).is_some_and(|t| t.elapsed() < Duration::from_millis(400)),
            you: x.leaf == s.own_leaf,
            muted: x.leaf == s.own_leaf && s.muted,
            bot: bots.iter().any(|f| f == &x.fingerprint),
            sharing: sharers.contains(&x.leaf),
            volume: x.volume,
            muted_for_me: m.muted_for_me.contains(&x.leaf),
        })
        .collect();
    Some(RingView { room: s.rooms.room(room).map(|r| r.name.clone()).unwrap_or_default(), accent: super::node_style::colour(m, room), since: s.voice_since.1, seats })
}

/// The ring over the chat while in a voice room (unless hidden in the settings). While a
/// share is set up, running or watched the ring moves into the column beside the room.
pub fn ring_area(ui: &Ui, fs: &Fs) -> El {
    let (voice, members, settings, share) = (fs.revs.voice, fs.revs.members, fs.revs.settings, fs.revs.share);
    let f1 = fs.clone();
    let (room, panels) = (fs.room_height, fs.strip_panels);
    let shown = Memo::new(move || {
        voice.get();
        members.get();
        settings.get();
        share.get();
        // Leave room for the chat composer when the phone's keyboard reduces the viewport.
        // The ring also steps aside while the invite or safety numbers need the same space.
        let height = room.get();
        let narrow = f1.width.get() < 800.0;
        let crowded = short_room(height) || (narrow && height > 0.0 && height < 560.0)
            || (panels.get() > 0.0 && height - panels.get() - 110.0 < 300.0);
        !crowded && f1.with(|m| !m.settings.ring_hidden && m.in_voice() && !with_session(m, |s| s.share.wants_side()))
    });
    let (u, f) = (ui.clone(), fs.clone());
    show(ui, move || shown.get(), move || ring(&u, &f, false)).el()
}

fn short_room(height: f32) -> bool {
    height > 0.0 && height < 440.0
}

/// The ring's sizes from the skin: its height, a seat's side and a seat's rounding.
fn skin_ring(m: &Model) -> (f32, f32, f32) {
    (f32::from(m.skin.ring("height", 300)), f32::from(m.skin.ring("seat", 56)), f32::from(m.skin.ring("rounding", 12)))
}

/// The ring's height in a room `room` px tall: the skin's, but never more than half of what
/// is left under the strip and over the voice bar (a little over a third in a short window),
/// so the chat and its box always fit; 150 px at least.
pub fn ring_height(skin_height: f32, room: f32) -> f32 {
    let room = room - 110.0;
    let part = if room < 480.0 { 0.36 } else { 0.5 };
    skin_height.min(room * part).max(150.0)
}

/// The ring, `compact` beside a share.
pub fn ring(ui: &Ui, fs: &Fs, compact: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let (voice, members, rooms, settings) = (fs.revs.voice, fs.revs.members, fs.revs.rooms, fs.revs.settings);
    let f1 = fs.clone();
    let view = Memo::new(move || {
        voice.get();
        members.get();
        rooms.get();
        f1.with(ring_view)
    });
    let f0 = fs.clone();
    let sizes = Memo::new(move || {
        settings.get();
        f0.with(skin_ring)
    });
    let size = Signal::new(Size::new(0.0, 0.0));
    // The circle, the room's name, how long you have been in it, and a mark per person
    // that rises while they speak. The painter reads the frame clock for the time.
    let background = super::node_style::background(fs, true);
    let face = w::canvas(ui, move |cx| {
        // The model marks the voice once a second for the clock; the view above stays equal
        // in a quiet room, so the painter reads the mark itself or the clock would stand still.
        voice.get();
        let Some(v) = view.get() else { return };
        let (wd, ht) = (cx.size.width, cx.size.height);
        let centre = Point::new(wd / 2.0, ht / 2.0 + 6.0);
        let radius = ring_radius(wd, ht, compact, sizes.get().1);
        let line = v.accent.unwrap_or_else(|| cx.theme.derive().line);
        cx.list.border(
            Rect::new(centre.x - radius, centre.y - radius, centre.x + radius, centre.y + radius),
            CornerRadii::all(radius),
            1.0,
            line,
        );
        let mut dashed = Path::new();
        let inner = radius * 0.64;
        for i in 0..48 {
            let a0 = TAU * i as f32 / 48.0;
            let a1 = a0 + TAU / 48.0 * 0.45;
            dashed.move_to(Point::new(centre.x + inner * a0.cos(), centre.y + inner * a0.sin()));
            dashed.line_to(Point::new(centre.x + inner * a1.cos(), centre.y + inner * a1.sin()));
        }
        cx.list.push(remedy_ui::paint::Item::StrokePath { path: dashed, stroke: Stroke::new(1.0), brush: Brush::Solid(line) });
        let big = if radius < 80.0 { 14.0 } else { 17.0 };
        let title = TextPaint { size: big, weight: 700.0, color: cx.theme.colors.text, mono: false };
        cx.text(&v.room, Point::new(centre.x, centre.y - 16.0), Vec2::new(0.5, 0.5), title);
        let small = TextPaint { size: cx.theme.type_scale.small * 0.9, weight: 400.0, color: cx.theme.colors.muted, mono: true };
        cx.text(&clock(v.since.elapsed()), Point::new(centre.x, centre.y + 5.0), Vec2::new(0.5, 0.5), small);
        let speaking = cx.theme.colors.custom.get("speaking").copied().unwrap_or(cx.theme.colors.accent);
        let marks = v.seats.len().min(24);
        let left = centre.x - (marks as f32 * 5.0 - 2.0) / 2.0;
        for (i, seat) in v.seats.iter().take(marks).enumerate() {
            let (h, c) = if seat.speaking { (14.0, speaking) } else { (4.0, line) };
            let x = left + i as f32 * 5.0;
            cx.list.fill_rounded(Rect::new(x, centre.y + 32.0 - h, x + 3.0, centre.y + 32.0), CornerRadii::all(1.0), Brush::Solid(c));
        }
    })
    .fill_width()
    .grow(1.0)
    .on_resize(move |s| {
        if size.is_alive() {
            size.set_if_changed(s);
        }
    });
    // The seats are placed again only when who sits on the ring or its size changes; what
    // changes while people talk (speaking, volume, muted) follows on each seat, so a seat
    // being dragged stays the same element under the pointer.
    let layout = Memo::new(move || {
        let leaves: Vec<u32> = view.with(|v| v.as_ref().map(|v| v.seats.iter().map(|s| s.leaf).collect()).unwrap_or_default());
        (leaves, size.get(), sizes.get())
    });
    let seats = ui.el("ring_seats").layout(|l| {
        l.position = Position::Absolute;
        l.inset = Insets::all(0.0);
    });
    let holder = seats.clone();
    let (u, f) = (ui.clone(), fs.clone());
    let _ = seats.clone().bind(move || {
        let (leaves, sz, (_, seat, rounding)) = layout.get();
        remedy_ui::reactive::untrack(|| {
            holder.clear();
            for el in seat_els(&u, &f, view, &leaves, sz, compact, seat, rounding) {
                let _ = holder.clone().child(el);
            }
        });
    });
    let f2 = fs.clone();
    let hide = w::button(ui, if compact { t("Hide") } else { t("Hide ring") }, move || f2.act(|m| m.change_settings(|s| s.ring_hidden = true)))
        .variant("quiet");
    w::tooltip(&hide, t("You stay in the node. Show it again from the bar above."));
    let head = w::row(ui)
        .fill_width()
        .align(Align::Center)
        .padding(Insets::symmetric(unit * 3.0, if compact { unit * 3.0 } else { unit * 4.0 }))
        .child(w::text(ui, t("THE RING")).variant("caption").grow(1.0))
        .child(hide);
    let mut area = ui
        .el("ring")
        .column()
        .fill_width()
        .layout(|l| l.shrink = 0.0)
        .variant("ring")
        .semantics(Semantics::new(Role::Group).label(t("The ring").to_owned()))
        .child(head)
        .child(ui.el("ring_body").fill_width().grow(1.0)
            .paint(move |cx| super::node_style::paint_background(cx, background.get()))
            .child(face).child(seats));
    let (room, panels, width) = (fs.room_height, fs.strip_panels, fs.width);
    let height = Memo::new(move || {
        if compact {
            return 196.0;
        }
        let available = room.get() - panels.get();
        let height = ring_height(sizes.get().0, available);
        // Wrapped controls and the composer need space for at least one message above them.
        if width.get() < 800.0 { height.min((available * 0.25).max(150.0)) } else { height }
    });
    let a2 = area.clone();
    area = area.bind(move || {
        let h = height.get();
        let _ = a2.clone().height(h);
    });
    if !compact {
        // The hint needs a tall ring; on a short one it would run under a seat.
        let any_other = Memo::new(move || height.get() >= 270.0 && view.with(|v| v.as_ref().is_some_and(|v| v.seats.iter().any(|s| !s.you))));
        let u = ui.clone();
        let hint = show(ui, move || any_other.get(), move || {
            w::text(&u, t("Drag a seat up or down to set how loud that person is for you.")).variant("small").padding(Insets::symmetric(unit, unit * 5.0))
        })
        .el();
        area = area.child(hint);
    }
    area
}

/// The width of a seat's name beside it.
const NAME_WIDTH: f32 = 160.0;

fn ring_radius(wd: f32, ht: f32, compact: bool, seat: f32) -> f32 {
    let base = if compact { seat.min(44.0) } else { seat };
    let fits = (ht / 2.0).min(if compact { wd / 2.0 } else { f32::INFINITY });
    let radius = (fits - base / 2.0 - 12.0).clamp(40.0, 150.0);
    // On a short ring the seats shrink with it, so the middle stays clear.
    let base = base.min(radius * 0.62);
    (fits - base / 2.0 - 12.0).clamp(40.0, 150.0)
}

/// The seats as elements on the ring: each an avatar a person can be set louder or quieter
/// with (drag, arrow keys, or assistive technology's slider actions).
#[allow(clippy::too_many_arguments)]
fn seat_els(ui: &Ui, fs: &Fs, view: Memo<Option<RingView>>, leaves: &[u32], size: Size, compact: bool, seat: f32, rounding: f32) -> Vec<El> {
    if size.width <= 0.0 {
        return Vec::new();
    }
    let centre = Point::new(size.width / 2.0, size.height / 2.0 + 6.0);
    let radius = ring_radius(size.width, size.height, compact, seat);
    let base = if compact { seat.min(44.0) } else { seat }.min(radius * 0.62);
    let (shown, rest) = seats_shown(leaves.len());
    let drawn = shown + usize::from(rest > 0);
    let side = seat_side(drawn, radius, base);
    let spots = places(drawn, centre, radius);
    let mut out = Vec::new();
    for (leaf, place) in leaves.iter().take(shown).zip(&spots) {
        let leaf = *leaf;
        let one = Memo::new(move || view.with(|v| v.as_ref().and_then(|v| v.seats.iter().find(|s| s.leaf == leaf).cloned())));
        if let Some(first) = one.get_untracked().ok().flatten() {
            // A name goes beside its seat only where it fits inside the ring's width (a
            // narrow window has none to spare); otherwise it is told on hover, as when compact.
            let to_left = place.dir.x < -0.2;
            let fits = if to_left {
                place.at.x - side / 2.0 - 10.0 - NAME_WIDTH >= 0.0
            } else {
                place.at.x + side / 2.0 + 10.0 + NAME_WIDTH <= size.width
            };
            out.push(seat_el(ui, fs, one, &first, *place, side, rounding, compact || !fits));
        }
    }
    if rest > 0 {
        let at = spots[shown].at;
        let more = w::text(ui, format!("+{rest}"))
            .width(side)
            .height(side)
            .variant("seat-more")
            .style(StylePatch::new().radius(rounding))
            .layout(|l| l.shrink = 0.0);
        out.push(w::place_at(more, Point::new(at.x - side / 2.0, at.y - side / 2.0)));
    }
    out
}

/// What is said beside a seat: microphone off, or how loud they are for you when that is
/// not as sent, or while it is being set (`adjusting`).
pub fn seat_detail(seat: &Seat, adjusting: bool) -> Option<String> {
    if seat.muted {
        Some(t("microphone off").to_owned())
    } else if seat.muted_for_me {
        Some(t("muted for you").to_owned())
    } else if !seat.you && (adjusting || (seat.volume - 1.0).abs() > 0.005) {
        Some(tf!("volume {}%", (seat.volume * 100.0).round() as u32))
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn seat_el(ui: &Ui, fs: &Fs, one: Memo<Option<Seat>>, first: &Seat, place: Place, side: f32, rounding: f32, compact: bool) -> El {
    let mut label = first.name.clone();
    if first.you {
        label.push_str(t(" (you)"));
    }
    if first.bot {
        label.push_str(t(" (bot)"));
    }
    let you = first.you;
    let leaf = first.leaf;
    // Hovered or dragged: the volume shows while it is being set.
    let adjusting = Signal::new(false);
    let quiet = Memo::new(move || one.with(|s| s.as_ref().is_some_and(|s| s.muted || (!s.you && (s.muted_for_me || s.volume == 0.0)))));
    let detail = Memo::new(move || {
        let adj = adjusting.get();
        one.with(|s| s.as_ref().and_then(|s| seat_detail(s, adj)))
    });
    let volume = move || one.with(|s| s.as_ref().map_or(1.0, |s| s.volume));
    let pic = crate::views::avatar(ui, fs, &first.fp, &label, side - 4.0).style(StylePatch::new().radius((rounding - 2.0).max(0.0)));
    let tile = ui
        .el("seat")
        .width(side)
        .height(side)
        .row()
        .align(Align::Center)
        .justify(remedy_ui::layout::Justify::Center)
        .layout(|l| l.shrink = 0.0)
        .style(StylePatch::new().radius(rounding))
        .child(pic);
    let t2 = tile.clone();
    let mut tile = tile.bind(move || {
        t2.state(States::CHECKED, one.with(|s| s.as_ref().is_some_and(|s| s.speaking)));
        t2.state(States::DISABLED, quiet.get());
    });
    // A small screen in the corner of whoever is sharing theirs.
    let u_badge = ui.clone();
    let badge = show(ui, move || one.with(|s| s.as_ref().is_some_and(|s| s.sharing)), move || {
        w::place_at(u_badge.el("seat_sharing").width(16.0).height(12.0), Point::new(side - 13.0, side - 11.0))
    })
    .el();
    tile = tile.child(badge);
    if !you {
        let f1 = fs.clone();
        let start: Rc<Cell<Option<(f32, f32)>>> = Rc::default();
        let (tip_label, label2) = (label.clone(), label.clone());
        tile = tile
            .on_hover(move |on| adjusting.set(on))
            .on_pointer(move |e| {
                match e.phase {
                    // The main button drags; any other press is not the seat's.
                    PointerPhase::Down if !e.buttons.contains(remedy_ui::input::Buttons::PRIMARY) => return false,
                    PointerPhase::Down => {
                        let v0 = f1.with(|m| with_session(m, |s| s.members.iter().find(|x| x.leaf == leaf).map(|x| x.volume))).unwrap_or(1.0);
                        start.set(Some((e.position.y, v0)));
                        adjusting.set(true);
                    }
                    PointerPhase::Move => {
                        let Some((y0, v0)) = start.get() else { return false };
                        let v = dragged_volume(v0, e.position.y - y0, side);
                        f1.act_on(dirty::VOICE | dirty::MEMBERS, |m| m.set_member_volume(leaf, v));
                    }
                    _ => start.set(None),
                }
                true
            });
        let muted = move || one.with(|s| s.as_ref().is_some_and(|s| s.muted_for_me));
        tile = volume_keys(tile, fs, leaf, true, move || label2.clone(), volume, muted);
        w::tooltip(&tile, move || match detail.get() {
            Some(d) => format!("{tip_label}, {d}"),
            None => tip_label.clone(),
        });
    } else {
        tile = tile.semantics(Semantics::new(Role::Image).label(label.clone()));
    }
    let at = Point::new(place.at.x - side / 2.0, place.at.y - side / 2.0);
    // The seat rides up and down with its volume, while it is dragged and after.
    let lift = Memo::new(move || if you { 0.0 } else { seat_lift(volume(), side) });
    let tile = w::place_at(tile, at);
    let t3 = tile.clone();
    let tile = tile.bind(move || {
        let y = at.y - lift.get();
        let _ = t3.clone().layout(move |l| l.inset.top = y);
    });
    if compact {
        // No room for names here: they are told on hover.
        return tile;
    }
    // The name beside the seat, on the outer side.
    let to_left = place.dir.x < -0.2;
    let name = w::text(ui, label).nowrap().variant(move || if quiet.get() { "muted" } else { "small" });
    let u2 = ui.clone();
    let more = show(ui, move || detail.with(Option::is_some), move || w::text(&u2, move || detail.get().unwrap_or_default()).nowrap().variant("small")).el();
    let words = w::column(ui).gap(0.0).child(name).child(more);
    let words = words.layout(move |l| {
        l.position = Position::Absolute;
        l.width = Length::Px(NAME_WIDTH);
        if to_left {
            l.inset = Insets { top: place.at.y - 10.0, start: place.at.x - side / 2.0 - 10.0 - NAME_WIDTH, end: remedy_ui::layout::AUTO, bottom: remedy_ui::layout::AUTO };
            l.align_items = Align::End;
        } else {
            l.inset = Insets { top: place.at.y - 10.0, start: place.at.x + side / 2.0 + 10.0, end: remedy_ui::layout::AUTO, bottom: remedy_ui::layout::AUTO };
        }
    });
    // The name keeps beside its seat as the seat rides with its volume.
    let w2 = words.clone();
    let words = words.bind(move || {
        let y = place.at.y - 10.0 - lift.get();
        let _ = w2.clone().layout(move |l| l.inset.top = y);
    });
    ui.el("seat_group").child(tile).child(words)
}


/// Local call status displayed by the standard and themed session strips.
pub fn health(ui: &Ui, fs: &Fs) -> El {
    let (voice, rooms, settings) = (fs.revs.voice, fs.revs.rooms, fs.revs.settings);
    let fs = fs.clone();
    let state = Memo::new(move || {
        voice.get();
        rooms.get();
        settings.get();
        fs.with(|m| {
            with_session(m, |s| {
                s.rooms.voice_room_of(s.own_leaf)?;
                Some((s.live.voice_stats()?, s.is_host, m.settings.voice_mode == VoiceMode::Ptt && !s.muted))
            })
        })
    });
    let u = ui.clone();
    show(ui, move || state.with(Option::is_some), move || {
        let route = Memo::new(move || state.with(|call| match call {
            Some((_, true, _)) => t("Voice on this hub"),
            Some((stats, _, _)) if stats.udp_active => t("Voice via UDP"),
            Some(_) => t("Voice via TCP"),
            None => "",
        }));
        let route = w::text(&u, move || route.get().to_owned()).variant("small");
        let u_ptt = u.clone();
        let ptt = show(&u, move || state.with(|call| call.is_some_and(|(_, _, ptt)| ptt)), move || {
            w::text(&u_ptt, move || {
                if state.with(|call| call.is_some_and(|(stats, _, _)| stats.ptt_down)) {
                    t("Talk key held").to_owned()
                } else {
                    t("Talk key ready").to_owned()
                }
            }).variant("small")
        }).el();

        // Stable 10 ms steps avoid relaying clock jitter to the layout.
        let shown_ms = Cell::new(None);
        let delay_ms = Memo::new(move || {
            let ms = state.with(|call| call.map_or(0, |(stats, _, _)| stats.playout_delay_ms));
            let shown = match shown_ms.get() {
                _ if ms == 0 => None,
                Some(last) if ms.abs_diff(last) < 10 => Some(last),
                _ => Some((ms + 5) / 10 * 10),
            };
            shown_ms.set(shown);
            shown
        });
        let u_delay = u.clone();
        let delay = show(&u, move || delay_ms.with(Option::is_some), move || {
            let el = w::text(&u_delay, move || delay_ms.with(|ms| ms.map_or_else(String::new, |ms| tf!("delay {} ms", ms))))
                .variant(move || if delay_ms.with(|ms| ms.is_some_and(|ms| ms >= 150)) { "warn" } else { "small" });
            w::tooltip(&el, t("How far behind the people talking you hear them: the network plus the buffer that smooths it. Your and their sound cards add a little more. Settings → Voice → Voice delay."));
            el
        }).el();

        // Packet counters change many times per second. Update the label only when its
        // displayed tenth of a percent changes.
        let loss_tenths = Memo::new(move || state.with(|call| {
            let (stats, _, _) = call.as_ref()?;
            if stats.packets_recv == 0 {
                return None;
            }
            let total = stats.packets_recv as f64 + stats.concealed as f64;
            Some((stats.concealed as f64 * 1000.0 / total).round() as u16)
        }));
        let u_loss = u.clone();
        let loss = show(&u, move || loss_tenths.with(Option::is_some), move || {
            let el = w::text(&u_loss, move || loss_tenths.with(|lost| {
                lost.map_or_else(String::new, |n| tf!("voice loss {}%", format!("{:.1}", f64::from(n) / 10.0)))
            })).variant(move || if loss_tenths.with(|lost| lost.is_some_and(|n| n >= 50)) { "warn" } else { "small" });
            w::tooltip(&el, t("The share of voice packets that did not arrive and were filled in."));
            el
        }).el();
        let u_device = u.clone();
        let device = show(&u, move || state.with(|call| call.is_some_and(|(stats, _, _)| stats.no_audio_device)), move || {
            w::text(&u_device, t("No microphone or speaker could be opened. Check Settings → Voice.")).variant("warn")
        }).el();
        w::wrap(&u).gap(u.theme().spacing.unit * 2.0).align(Align::Center)
            .layout(|layout| layout.min_width = Length::Px(0.0))
            .child(route).child(ptt).child(delay).child(loss).child(device)
    }).el()
}

type BarState = (bool, bool, VoiceMode, bool, String);

/// Muted, deafened, the voice mode, whether to suggest Poor connection, the mute key.
fn bar_state(fs: &Fs) -> Memo<BarState> {
    let (voice, settings) = (fs.revs.voice, fs.revs.settings);
    let f1 = fs.clone();
    Memo::new(move || {
        voice.get();
        settings.get();
        f1.with(|m| {
            with_session(m, |s| {
                Some({
                let suggest = !m.settings.poor_connection
                    && !m.poor_dismissed
                    && match &s.live {
                        Live::Host(h) => h.voice_stats().is_some_and(|st| st.suggest_poor),
                        Live::Client(c) => c.voice_stats().is_some_and(|st| st.suggest_poor),
                    };
                (s.muted, s.deafened, m.settings.voice_mode, suggest, m.settings.mute_key.clone())
                })
            })
            .unwrap_or((false, false, m.settings.voice_mode, false, String::new()))
        })
    })
}

/// The microphone switch, as the voice bar has it (themes place it on its own).
pub fn mic_button(ui: &Ui, fs: &Fs) -> El {
    mic(ui, fs, bar_state(fs))
}

/// Deafen, as the voice bar has it.
pub fn deafen_button(ui: &Ui, fs: &Fs) -> El {
    deafen(ui, fs, bar_state(fs))
}

/// Talk by: push-to-talk, voice detection or open microphone.
pub fn talk_mode(ui: &Ui, fs: &Fs) -> El {
    mode(ui, fs, bar_state(fs))
}

/// Hold to talk, shown in push-to-talk.
pub fn hold_to_talk(ui: &Ui, fs: &Fs) -> El {
    hold(ui, fs, bar_state(fs))
}

fn mic(ui: &Ui, fs: &Fs, state: Memo<BarState>) -> El {
    let f2 = fs.clone();
    // A lit button for a live microphone; the alarm colour while it is off.
    let mic = w::button(ui, move || if state.get().0 { t("Mic off").to_owned() } else { t("Mic on").to_owned() }, move || f2.act(toggle_mute))
        .variant(move || if state.get().0 { "alarm" } else { "" });
    let m2 = mic.clone();
    let mic = mic.bind(move || {
        m2.state(States::CHECKED, true);
    });
    w::tooltip(&mic, mic_tip(fs));
    mic
}

/// The microphone's tooltip, with the mute key when one is set (themes' microphones too).
pub fn mic_tip(fs: &Fs) -> impl Fn() -> String + 'static {
    let state = bar_state(fs);
    move || {
        let key = state.get().4;
        if key.trim().is_empty() { t("Turn your microphone on or off").to_owned() } else { tf!("Turn your microphone on or off ({})", key) }
    }
}

fn deafen(ui: &Ui, fs: &Fs, state: Memo<BarState>) -> El {
    let f3 = fs.clone();
    let deaf_on = Signal::new(false);
    let _ = remedy_ui::reactive::Effect::new(move || deaf_on.set(state.get().1));
    let deafen = w::toggle_button(ui, t("Deafen"), deaf_on).variant("alarm");
    let _ = remedy_ui::reactive::Effect::new(move || {
        let want = deaf_on.get();
        remedy_ui::reactive::untrack(|| {
            if f3.with(|m| with_session(m, |s| s.deafened)) != want {
                f3.act(toggle_deafen);
            }
        });
    });
    w::tooltip(&deafen, t("Stop hearing everyone. Your microphone is not changed."));
    deafen
}

fn mode(ui: &Ui, fs: &Fs, state: Memo<BarState>) -> El {
    let f4 = fs.clone();
    let modes = [VoiceMode::Ptt, VoiceMode::Vad, VoiceMode::Open];
    let mode_idx = Signal::new(1usize);
    let _ = remedy_ui::reactive::Effect::new(move || {
        let m = state.get().2;
        mode_idx.set(modes.iter().position(|x| *x == m).unwrap_or(1));
    });
    let _ = remedy_ui::reactive::Effect::new(move || {
        let i = mode_idx.get();
        let mode = modes[i.min(2)];
        remedy_ui::reactive::untrack(|| {
            if f4.with(|m| m.settings.voice_mode) != mode {
                f4.act(move |m| {
                    m.change_settings(|s| s.voice_mode = mode);
                    if let Screen::Session(s) = &m.screen {
                        let _ = match &s.live {
                            Live::Host(h) => h.set_mode(mode),
                            Live::Client(c) => c.set_mode(mode),
                        };
                    }
                });
            }
        });
    });
    w::segmented(ui, t("Talk by"), &["PTT", "VAD", t("Open mic")], mode_idx)
}

fn hold(ui: &Ui, fs: &Fs, state: Memo<BarState>) -> El {
    let f5 = fs.clone();
    let u = ui.clone();
    show(ui, move || state.get().2 == VoiceMode::Ptt, move || {
        // Held by the pointer, Space or Enter; a screen reader's click talks until the next.
        crate::themes::terrarium::kit::hold(w::button(&u, t("Hold to talk"), || {}).variant("quiet"), &f5, Signal::new(false))
    })
    .el()
}

/// "This call looks lossy. Turn on Poor connection?" while that is suggested, for the voice
/// bar and the themes' controls.
pub fn poor_suggestion(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let state = bar_state(fs);
    let (u2, f6, f7) = (ui.clone(), fs.clone(), fs.clone());
    show(ui, move || state.get().3, move || {
        let (a, b) = (f6.clone(), f7.clone());
        w::wrap(&u2)
            .gap(unit * 2.0)
            .align(Align::Center)
            .padding(Insets::symmetric(unit, unit * 4.0))
            .child(w::text(&u2, t("This call looks lossy. Turn on Poor connection in Settings?")).variant("muted"))
            .child(w::button(&u2, t("Enable"), move || a.act(|m| {
                m.poor_dismissed = true;
                m.change_settings(|s| s.poor_connection = true);
            })).variant("quiet"))
            .child(w::button(&u2, t("Dismiss"), move || b.act(|m| m.poor_dismissed = true)).variant("quiet"))
    })
    .el()
}

fn compact_mode(ui: &Ui, fs: &Fs, state: Memo<BarState>) -> El {
    let modes = [(VoiceMode::Ptt, "PTT"), (VoiceMode::Vad, "VAD"), (VoiceMode::Open, t("Open mic"))];
    let items = modes.into_iter().map(|(mode, label)| {
        let fs = fs.clone();
        w::MenuItem::radio(label, move || state.get().2 == mode, move || crate::stage::set_mode(&fs, mode))
    }).collect();
    let button = w::menu_button(ui, move || {
        match state.get().2 {
            VoiceMode::Ptt => "PTT",
            VoiceMode::Vad => "VAD",
            VoiceMode::Open => t("Open mic"),
        }.to_owned()
    }, items).variant("voice-control");
    w::tooltip(&button, t("Talk by"));
    w::row(ui).semantics(Semantics::new(Role::Group).label(t("Talk by"))).child(button)
}

// The voice bar under the chat.
pub fn bar(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let state = bar_state(fs);
    let f = fs.clone();
    let mic = w::icon_button(ui, w::Icon::Mic, move || {
        if state.get().0 { t("Mic off") } else { t("Mic on") }.to_owned()
    }, move || f.act(toggle_mute))
        .variant(move || if state.get().0 { "voice-alert" } else { "voice-control" });
    let indicator = mic.clone();
    let mic = mic.bind(move || {
        indicator.state(States::CHECKED, true);
    });

    let f = fs.clone();
    let deafen = w::icon_button(ui, w::Icon::Headphones, t("Deafen"), move || f.act(toggle_deafen))
        .variant("voice-alert")
        .semantics(move || Semantics::new(Role::Button).label(t("Deafen")).checked(state.get().1).action(Action::Click));
    let indicator = deafen.clone();
    let deafen = deafen.bind(move || {
        indicator.state(States::CHECKED, state.get().1);
    });

    let bar = w::wrap(ui)
        .fill_width()
        .gap(unit)
        .align(Align::Center)
        .padding(Insets::symmetric(unit * 1.5, unit * 3.0))
        .child(mic)
        .child(deafen)
        .child(compact_mode(ui, fs, state))
        .child(hold(ui, fs, state))
        .child(crate::views::share::compact_bar_controls(ui, fs));
    w::column(ui).fill_width().child(w::divider(ui, false)).child(poor_suggestion(ui, fs)).child(bar)
}

/// Turns the microphone off or on.
pub fn toggle_mute(m: &mut Model) {
    if let Screen::Session(s) = &mut m.screen {
        s.muted = !s.muted;
        crate::sounds::play(&m.settings, if s.muted { crate::sounds::Chime::Mute } else { crate::sounds::Chime::Unmute });
        let _ = match &s.live {
            Live::Host(h) => h.set_mute(s.muted),
            Live::Client(c) => c.set_mute(s.muted),
        };
        crate::background::bridge().set_flags(s.muted, s.deafened);
    }
}

/// Stops or starts hearing everyone.
pub fn toggle_deafen(m: &mut Model) {
    if let Screen::Session(s) = &mut m.screen {
        s.deafened = !s.deafened;
        let _ = match &s.live {
            Live::Host(h) => h.set_deafen(s.deafened),
            Live::Client(c) => c.set_deafen(s.deafened),
        };
        crate::background::bridge().set_flags(s.muted, s.deafened);
    }
}

/// Push to talk held (`down`) or let go.
pub fn set_ptt(m: &mut Model, down: bool) {
    if let Screen::Session(s) = &m.screen {
        let _ = match &s.live {
            Live::Host(h) => h.set_ptt(down),
            Live::Client(c) => c.set_ptt(down),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_seat_is_at_the_top_and_the_rest_go_clockwise() {
        let c = Point::new(100.0, 100.0);
        let four = places(4, c, 50.0);
        let near = |a: Point, b: (f32, f32)| (a.x - b.0).abs() < 0.01 && (a.y - b.1).abs() < 0.01;
        assert!(near(four[0].at, (100.0, 50.0)), "top");
        assert!(near(four[1].at, (150.0, 100.0)), "right");
        assert!(near(four[2].at, (100.0, 150.0)), "bottom");
        assert!(near(four[3].at, (50.0, 100.0)), "left");
        assert!(places(0, c, 50.0).is_empty());
        assert_eq!(places(1, c, 50.0).len(), 1);
    }

    #[test]
    fn many_people_share_the_last_seat_and_volume_stays_in_range() {
        assert_eq!(seats_shown(3), (3, 0));
        assert_eq!(seats_shown(MAX_SEATS), (MAX_SEATS, 0));
        assert_eq!(seats_shown(MAX_SEATS + 4), (MAX_SEATS - 1, 5));
        assert_eq!(dragged_volume(1.0, seat_travel(48.0), 48.0), 0.0);
        assert_eq!(dragged_volume(1.0, -10.0 * seat_travel(48.0), 48.0), MAX_VOLUME);
        assert_eq!(clock(Duration::from_secs(3723)), "01:02:03");
        assert!(seat_side(12, 100.0, 56.0) <= 56.0);
    }

    #[test]
    fn volume_keys_and_drags_land_on_sensible_values() {
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        // A drag keeps whole percents and catches 100% when close to it.
        assert!(near(drag_snap(0.97), 1.0) && near(drag_snap(1.035), 1.0));
        assert!(near(drag_snap(0.953), 0.95) && near(drag_snap(1.5), 1.5));
        assert_eq!(drag_snap(-1.0), 0.0);
        assert_eq!(drag_snap(9.0), MAX_VOLUME);
        // Keys step on a 5% grid, in range.
        assert!(near(key_volume(0.97, &Key::ArrowUp, false).unwrap_or(0.0), 1.0));
        assert!(near(key_volume(1.0, &Key::PageDown, false).unwrap_or(0.0), 0.75));
        assert!(near(key_volume(1.0, &Key::ArrowLeft, true).unwrap_or(0.0), 1.05), "Left is louder right to left");
        assert_eq!(key_volume(1.0, &Key::Home, false), Some(0.0));
        assert_eq!(key_volume(1.9, &Key::PageUp, false), Some(MAX_VOLUME));
        assert_eq!(key_volume(1.0, &Key::Enter, false), None);
        assert_eq!(percent(0.849), "85%");
    }
}
