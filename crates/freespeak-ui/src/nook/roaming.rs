//! Optional hub policy selects the resident. Visibility and care remain local.
use super::{button, change, live, name, resident, state, Book, Fs, Pose, RESIDENTS};
use crate::model::Model;
use remedy_ui::{
    a11y::{Role, Semantics},
    core::{Insets, Size},
    layout::{Length, Position},
    reactive::{untrack, Memo},
    viz::{Clock, Moved, Ticker},
    widgets as w, El, Ui,
};

const SIDE: f32 = 64.0;

pub(crate) fn host_picker(ui: &Ui, fs: &Fs) -> El {
    let mut options = vec![
        ("Off".into(), String::new()),
        (
            "Follow each member’s theme companion".into(),
            "theme".into(),
        ),
    ];
    options.extend(RESIDENTS.iter().map(|r| (r.name.into(), r.id.into())));
    let current = fs.with(|m| m.host_settings.hub_mascot.clone());
    if !current.is_empty() && !options.iter().any(|(_, key)| key == &current) {
        options.push((name(&fs.nook.book.borrow(), &current), current));
    }
    let edit = fs.nook.mascot_edit.clone();
    let select = crate::settings::host_choice(
        ui,
        fs,
        "Roaming mascot",
        options,
        |h| h.hub_mascot.clone(),
        move |h, id| {
            edit.set(edit.get().wrapping_add(1));
            if h.hub_mascot != id {
                h.hub_mascot_sheet.clear();
                h.hub_mascot = id;
            }
        },
    );
    w::field(ui, "Roaming mascot", select)
}

fn selected(m: &Model, book: &Book) -> Option<([u8; 16], String)> {
    let s = m.session_ref()?;
    let hub = s.roster_id?;
    if s.is_dm || book.hidden_hub_mascots.contains(&hub) {
        return None;
    }
    let policy = m.session_policy()?;
    let key = &policy.hub_mascot;
    if key.is_empty() {
        return None;
    }
    let id = if key == "theme" {
        book.companion(crate::themes::current(m).id)
    } else {
        key.clone()
    };
    if id.is_empty()
        || resident(&id).is_none()
        && !book.custom.contains_key(&id)
        && policy.hub_mascot_sheet.is_empty()
    {
        return None;
    }
    Some((hub, id))
}

fn attach(fs: &Fs, hub: [u8; 16], key: String, sheet: Vec<u8>) {
    fs.act(|m| {
        let Some(dir) = m
            .session_ref()
            .filter(|s| s.is_host && !s.is_dm && s.roster_id == Some(hub))
            .map(|s| s.session_dir.clone())
        else {
            return;
        };
        if dir != m.editing_host_dir {
            if let Err(e) = m.load_host_settings(dir) {
                m.error = Some(crate::lang::error(&e));
                return;
            }
        }
        m.host_settings.hub_mascot = key;
        m.host_settings.hub_mascot_sheet = sheet;
        m.persist_host();
    });
}

pub(super) fn controls(ui: &Ui, fs: &Fs, id: &str) -> El {
    let holder = w::column(ui).gap(4.0);
    let (u, f, key, out) = (ui.clone(), fs.clone(), id.to_owned(), holder.clone());
    let f2 = fs.clone();
    let settings = Memo::new(move || {
        f2.revs.screen.get();
        f2.revs.rooms.get();
        f2.revs.settings.get();
        f2.nook.revision.get();
        f2.with(|m| {
            let s = m.session_ref().filter(|s| !s.is_dm)?;
            let hub = s.roster_id?;
            Some((
                hub,
                s.is_host,
                m.session_policy()?.hub_mascot.clone(),
                f2.nook.book.borrow().hidden_hub_mascots.contains(&hub),
            ))
        })
    });
    holder.bind(move || {
        let setting = settings.get();
        untrack(|| {
            out.clear();
            let Some((hub, host, choice, hidden)) = setting else {
                return;
            };
            if !host && choice.is_empty() {
                return;
            }
            let book = f.nook.book.borrow();
            let mut row = w::wrap(&u).gap(6.0);
            if host && choice != key {
                let (f, id) = (f.clone(), key.clone());
                let custom = book.custom.get(&id).map(|p| p.clips[0].clone());
                row = row.child(button(
                    &u,
                    format!("Let {} roam in this hub", name(&book, &id)),
                    move || {
                        if let Some(sha) = &custom {
                            let Some(path) = state::custom_file(&f.nook.root, sha) else {
                                return;
                            };
                            let f = f.clone();
                            let id = id.clone();
                            if let Some(app) = f.app() {
                                let generation = f.nook.mascot_edit.get().wrapping_add(1);
                                f.nook.mascot_edit.set(generation);
                                app.background(
                                    move || preview_sheet(&path),
                                    move |result| {
                                        if f.nook.mascot_edit.get() != generation {
                                            return;
                                        }
                                        match result {
                                            Ok(sheet) => attach(&f, hub, id, sheet),
                                            Err(err) => f.act(|m| m.error = Some(err)),
                                        }
                                    },
                                );
                            }
                        } else {
                            f.nook
                                .mascot_edit
                                .set(f.nook.mascot_edit.get().wrapping_add(1));
                            attach(&f, hub, id.clone(), Vec::new());
                        }
                    },
                ));
            }
            if !choice.is_empty() {
                if host {
                    let f = f.clone();
                    row = row.child(button(&u, "Remove hub mascot", move || {
                        f.nook
                            .mascot_edit
                            .set(f.nook.mascot_edit.get().wrapping_add(1));
                        attach(&f, hub, String::new(), Vec::new());
                    }));
                }
                let f = f.clone();
                row = row.child(button(
                    &u,
                    if hidden {
                        "Show roaming mascot on this device"
                    } else {
                        "Hide roaming mascot on this device"
                    },
                    move || {
                        change(&f, |b| {
                            if hidden {
                                b.hidden_hub_mascots.remove(&hub);
                            } else {
                                b.hidden_hub_mascots.insert(hub);
                            }
                        })
                    },
                ));
            }
            let label = match choice.as_str() {
                "" => "Off".into(),
                "theme" => "Theme companion".into(),
                id => name(&book, id),
            };
            let _ = out
                .clone()
                .child(w::heading(&u, 3, format!("Hub mascot · {label}")))
                .child(row);
        });
    })
}

// A bounded, metadata-free strip for a custom resident's shared hub appearance.
fn preview_sheet(path: &std::path::Path) -> Result<Vec<u8>, String> {
    use image::{
        codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
        imageops::{overlay, FilterType},
        AnimationDecoder, DynamicImage, ImageFormat, RgbaImage,
    };
    use std::io::{Cursor, Read};
    let mut data = Vec::new();
    let max = 32 * 1024 * 1024;
    std::fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(max + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > max {
        return Err("Mascot art is too large.".into());
    }
    let still =
        freespeak_core::media::decode_checked(&data, 2048, 4_194_304).map_err(|e| e.to_string())?;
    let src = Cursor::new(data.as_slice());
    let frames = match image::guess_format(&data).map_err(|e| e.to_string())? {
        ImageFormat::Gif => Some(
            GifDecoder::new(src)
                .map_err(|e| e.to_string())?
                .into_frames(),
        ),
        ImageFormat::WebP => {
            let d = WebPDecoder::new(src).map_err(|e| e.to_string())?;
            d.has_animation().then(|| d.into_frames())
        }
        ImageFormat::Png => {
            let d = PngDecoder::new(src).map_err(|e| e.to_string())?;
            if d.is_apng().map_err(|e| e.to_string())? {
                Some(d.apng().map_err(|e| e.to_string())?.into_frames())
            } else {
                None
            }
        }
        _ => None,
    };
    let mut cells = Vec::new();
    if let Some(frames) = frames {
        for frame in frames.take(4) {
            let img = DynamicImage::ImageRgba8(frame.map_err(|e| e.to_string())?.into_buffer());
            cells.push(img.resize(64, 64, FilterType::Lanczos3).to_rgba8());
        }
    }
    if cells.is_empty() {
        cells.push(still.resize(64, 64, FilterType::Lanczos3).to_rgba8());
    }
    let mut sheet = RgbaImage::new(128, 128);
    for i in 0..4 {
        let cell = &cells[i % cells.len()];
        overlay(
            &mut sheet,
            cell,
            (i % 2 * 64 + (64 - cell.width() as usize) / 2) as i64,
            (i / 2 * 64 + (64 - cell.height() as usize) / 2) as i64,
        );
    }
    let mut png = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(sheet)
        .write_to(&mut png, ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(png.into_inner())
}

// Smooth trips between reproducible waypoints, with a pause to look around at each stop.
fn point(seed: u32, stop: u64) -> (f32, f32) {
    let mut x = seed.wrapping_add((stop as u32).wrapping_mul(0x9e3779b9));
    x ^= x >> 16;
    x = x.wrapping_mul(0x85ebca6b);
    x ^= x >> 13;
    x = x.wrapping_mul(0xc2b2ae35);
    x ^= x >> 16;
    (
        0.035 + 0.93 * (x & 65535) as f32 / 65535.0,
        0.04 + 0.92 * (x >> 16) as f32 / 65535.0,
    )
}

// Keep the current leg when the window resizes or the animal lies down.
#[derive(Default)]
struct Walk {
    stop: u64,
    phase: f32,
    duration: f32,
    speed: f32,
    resident: Option<&'static super::Resident>,
}

impl Walk {
    /// The same hub seed gives each resident a repeatable geography of its own.
    /// Sample absolute stops so sleep, resizing and turn animations keep the route intact.
    fn waypoint(&self, seed: u32, stop: u64) -> (f32, f32) {
        let (x, y) = point(seed, stop);
        let opposite = if stop.is_multiple_of(2) { x } else { 1.0 - x };
        let lane = (stop % 3) as f32;
        match self.resident.map(|r| r.id) {
            Some("echo") if stop % 4 == 3 => point(seed, stop - 2),
            Some("parcel") => (
                if stop.is_multiple_of(2) {
                    0.06 + 0.27 * x
                } else {
                    0.67 + 0.27 * x
                },
                0.08 + 0.73 * y,
            ),
            Some("wick") => match stop % 4 {
                0 => (x, 0.09 + 0.12 * y),
                1 => (0.78 + 0.14 * x, y),
                2 => (x, 0.78 + 0.14 * y),
                _ => (0.08 + 0.14 * x, y),
            },
            Some("smudge") => (x, 0.10 + 0.8 * (0.62 * opposite + 0.38 * y)),
            Some("fader") => (x, 0.20 + 0.23 * ((stop / 2) % 3) as f32 + 0.06 * y),
            Some("bonus") => (
                if stop.is_multiple_of(2) {
                    0.12 + 0.27 * x
                } else {
                    0.61 + 0.27 * x
                },
                0.30 + 0.24 * y,
            ),
            Some("stub") => (0.13 + 0.34 * lane + 0.06 * x, 0.24 + 0.52 * y),
            Some("dewey") => (x, 0.43 + 0.48 * y),
            Some("lyra") => (
                if stop.is_multiple_of(2) {
                    0.08 + 0.3 * x
                } else {
                    0.62 + 0.3 * x
                },
                if stop % 4 < 2 {
                    0.1 + 0.22 * y
                } else {
                    0.62 + 0.23 * y
                },
            ),
            Some("hertz") => (x, 0.06 + 0.42 * y),
            Some("cinder") => (0.24 + 0.52 * x, 0.31 + 0.53 * y),
            Some("riffle") => (
                x,
                0.34 + 0.47 * (0.5 + 0.5 * (x * std::f32::consts::TAU + lane).sin()) + 0.10 * y,
            ),
            Some("purl") => {
                let (camp_x, camp_y) =
                    [(0.22, 0.45), (0.46, 0.18), (0.79, 0.46), (0.48, 0.78)][(stop % 4) as usize];
                (camp_x + (x - 0.5) * 0.26, camp_y + (y - 0.5) * 0.24)
            }
            _ => (x, y),
        }
    }

    fn advance(&mut self, dt: f32, seed: u32, size: Size, gait: super::outings::Gait, awake: bool) {
        if size.width <= SIDE || size.height <= SIDE {
            return;
        }
        // A stalled or backgrounded frame must never send the resident across the screen.
        let dt = dt.min(0.15);
        let target = if awake { 1.0 } else { 0.0 };
        let previous = self.speed;
        self.speed += (target - self.speed) * (1.0 - (-dt / 0.25).exp());
        if (self.speed - target).abs() < 0.001 {
            self.speed = target;
        }
        if self.duration == 0.0 {
            let (a, b) = self.waypoint(seed, self.stop);
            let (c, d) = self.waypoint(seed, self.stop + 1);
            let distance = ((a - c) * (size.width - SIDE)).hypot((b - d) * (size.height - SIDE));
            use super::outings::Gait::*;
            let pace = match gait {
                Glide => 88.0,
                Hop => 78.0,
                Waddle => 65.0,
                Creep => 52.0,
                Perch => 74.0,
            };
            self.duration =
                (distance / (pace * self.resident.map_or(1.0, |r| r.pace)) * 1.6).clamp(1.6, 48.0);
        }
        self.phase += dt * (previous + self.speed) * 0.5;
        if self.phase >= self.duration + self.pause(seed) {
            self.phase -= self.duration + self.pause(seed);
            self.stop += 1;
            self.duration = 0.0;
        }
    }

    fn pause(&self, seed: u32) -> f32 {
        (0.65 + point(seed.rotate_left(8), self.stop).0 * 1.45)
            * self.resident.map_or(1.0, |r| r.linger)
    }

    fn location(&self, seed: u32, size: Size, gait: super::outings::Gait) -> (f32, f32) {
        self.sample(seed, size, gait).0
    }

    fn sample(
        &self,
        seed: u32,
        size: Size,
        gait: super::outings::Gait,
    ) -> ((f32, f32), (f32, f32)) {
        let (x, y) = self.waypoint(seed, self.stop);
        let (tx, ty) = self.waypoint(seed, self.stop + 1);
        let (w, h) = ((size.width - SIDE).max(0.0), (size.height - SIDE).max(0.0));
        let t = ((self.phase - self.pause(seed)) / self.duration.max(0.001)).clamp(0.0, 1.0);
        // Quintic easing leaves and reaches each resting position with zero acceleration.
        let u = t * t * t * (10.0 + t * (6.0 * t - 15.0));
        let (dx, dy) = ((tx - x) * w, (ty - y) * h);
        let dist = dx.hypot(dy);
        let bend = (point(seed.rotate_right(7), self.stop).1 - 0.5) * 0.55;
        let cx = ((x * w + tx * w) * 0.5 - dy * bend).clamp(0.0, w);
        let cy = ((y * h + ty * h) * 0.5 + dx * bend).clamp(0.0, h);
        let v = 1.0 - u;
        use super::outings::Gait::*;
        let (stride, lift) = match gait {
            Hop => (37.0, 5.2),
            Glide => (120.0, 1.3),
            Waddle => (28.0, 2.0),
            Creep => (36.0, 0.65),
            Perch => (46.0, 3.2),
        };
        let step = (u * dist / stride * std::f32::consts::PI).sin().powi(2);
        let rise = 4.0 * u * v * lift * step * self.speed;
        (
            (
                v * v * x * w + 2.0 * u * v * cx + u * u * tx * w,
                (v * v * y * h + 2.0 * u * v * cy + u * u * ty * h - rise).max(0.0),
            ),
            (
                v * (cx - x * w) + u * (tx * w - cx),
                v * (cy - y * h) + u * (ty * h - cy),
            ),
        )
    }
}

fn guest_art(ui: &Ui, bytes: &[u8], still: bool) -> Option<El> {
    use remedy_ui::stage as st;
    let img = remedy_ui::image::decode_for_box(bytes, None, false)
        .ok()?
        .image;
    let frames = if still { vec![0] } else { vec![0, 1, 2, 3] };
    let sheet = st::SpriteSheet::new(img, 64, 64).state("walk", frames, 6.0);
    Some(
        st::sprite(
            ui,
            "Hub mascot",
            sheet,
            "walk",
            st::SpriteOptions::default().scale(st::PixelScale::Fit),
        )
        .width(SIDE)
        .height(SIDE),
    )
}

// Coordinates are fractions of the available travel area, so a visit survives resize.
type Position2 = (f32, f32);

fn extent(size: Size) -> Position2 {
    ((size.width - SIDE).max(0.), (size.height - SIDE).max(0.))
}

struct Visit {
    kind: super::interaction::Touch,
    start: Position2,
    goal: Position2,
    home: Position2,
    elapsed: f32,
    approach: f32,
    hold: f32,
    retreat: f32,
}

impl Visit {
    fn sample(&self, area: Position2) -> (Position2, Option<f32>) {
        let (a, b, progress) = if self.elapsed < self.approach {
            (self.start, self.goal, self.elapsed / self.approach)
        } else if self.elapsed < self.approach + self.hold {
            return (
                (self.goal.0 * area.0, self.goal.1 * area.1),
                Some(((self.elapsed - self.approach) / self.hold).clamp(0., 1.)),
            );
        } else {
            (
                self.goal,
                self.home,
                (self.elapsed - self.approach - self.hold) / self.retreat,
            )
        };
        let u = super::interaction::ease(progress.clamp(0., 1.));
        (
            (
                (a.0 + (b.0 - a.0) * u) * area.0,
                (a.1 + (b.1 - a.1) * u) * area.1,
            ),
            None,
        )
    }
}

fn wander(ui: &Ui, fs: &Fs, stage: &El, hub: [u8; 16], id: &str, still: bool) -> El {
    let local = resident(id).is_some() || fs.nook.book.borrow().custom.contains_key(id);
    let mut player = resident(id)
        .filter(|_| !still)
        .and_then(|r| super::locomotion::Player::new(ui, r, SIDE, fs.app()));
    let image = if let Some(p) = &player {
        p.view()
    } else if local {
        if still {
            super::portrait(ui, fs, id, Pose::Idle, SIDE)
        } else {
            live(ui, fs, Some(id.to_owned()), SIDE)
        }
    } else {
        let img = fs.with(|m| {
            m.session_policy()
                .and_then(|p| guest_art(ui, &p.hub_mascot_sheet, still))
        });
        let Some(img) = img else {
            return ui.el("empty").pass_through();
        };
        img
    };
    let body = ui
        .el("roaming_resident")
        .width(SIDE)
        .height(SIDE)
        .child(image)
        .layout(|l| l.position = Position::Absolute)
        .semantics(Semantics::new(Role::Image).label(format!(
            "Roaming mascot: {}",
            name(&fs.nook.book.borrow(), id)
        )));
    let status_body = body.clone();
    let tap_body = body.clone();
    let seed = hub
        .iter()
        .chain(id.as_bytes())
        .fold(2166136261u32, |a, &b| {
            (a ^ u32::from(b)).wrapping_mul(16777619)
        });
    let size = std::rc::Rc::new(std::cell::Cell::new(Size::new(0.0, 0.0)));
    let gait = super::outings::gait(&fs.nook.book.borrow(), id);
    let walk = std::rc::Rc::new(std::cell::RefCell::new(Walk {
        resident: resident(id),
        ..Walk::default()
    }));
    let last = std::rc::Rc::new(std::cell::Cell::new(None));
    let visit = std::rc::Rc::new(std::cell::RefCell::new(None::<Visit>));
    let place = {
        let last = last.clone();
        let body = body.clone();
        move |(x, y): (f32, f32)| {
            if last.replace(Some((x, y))) == Some((x, y)) {
                return;
            }
            body.set_animated(remedy_ui::motion::Target::Translate(
                remedy_ui::core::Vec2::new(x, y),
            ));
        }
    };
    let resized = place.clone();
    let measured = size.clone();
    let resized_path = walk.clone();
    let resizing_visit = visit.clone();
    let playing = std::rc::Rc::new(std::cell::Cell::new(false));
    let partner = std::rc::Rc::new(std::cell::RefCell::new(super::partner::Partner::default()));
    let static_actor = partner.clone();
    let static_region = stage.clone();
    let static_game = playing.clone();
    let game_dock = (0.30, 0.025);
    let canvas = ui
        .el("hub_mascot_plane")
        .isolate_paint()
        .fill_width()
        .layout(|l| l.height = Length::Percent(1.0))
        .child(body)
        .on_resize(move |s| {
            measured.set(s);
            if still && static_game.get() {
                let area = extent(s);
                if let (Some(at), Some(rect)) = (
                    static_actor.borrow().position(),
                    static_region.parent().and_then(|p| p.bounds()),
                ) {
                    resized((
                        (at.x - rect.min.x - SIDE * 0.5).clamp(0., area.0),
                        (at.y - rect.min.y - SIDE + 4.).clamp(0., area.1),
                    ));
                } else {
                    resized((game_dock.0 * area.0, game_dock.1 * area.1));
                }
                return;
            }
            resized(resizing_visit.borrow().as_ref().map_or_else(
                || resized_path.borrow().location(seed, s, gait),
                |v| v.sample(extent(s)).0,
            ));
        });
    let active = fs.nook.visitor;
    let v = visit.clone();
    let region = canvas.clone();
    let measured = size.clone();
    let path = walk.clone();
    let rest_place = place.clone();
    let profile = resident(id);
    let restore = place.clone();
    let view_size = size.clone();
    let restore_path = walk.clone();
    let still_playing = playing.clone();
    let last_game_position = last.clone();
    let partner_goal = partner.clone();
    let game_target = playing.clone();
    let leaving = visit.clone();
    let game_size = size.clone();
    let game_open = remedy_ui::reactive::Signal::new(false);
    let visitor = std::rc::Rc::new(super::interaction::Visitor {
        name: name(&fs.nook.book.borrow(), id),
        id: id.to_owned(),
        game_open,
        playing: playing.clone(),
        partner: partner.clone(),
        still,
        end_game: Box::new(move |won| {
            let mut visit = leaving.borrow_mut();
            if let Some(v) = visit.as_mut() {
                let area = extent(game_size.get());
                let pos = last_game_position.get().unwrap_or_else(|| v.sample(area).0);
                let here = (pos.0 / area.0.max(1.), pos.1 / area.1.max(1.));
                v.start = here;
                v.goal = here;
                v.kind = super::interaction::Touch::Play;
                v.approach = 0.;
                v.elapsed = 0.;
                v.hold = if won { 1.2 } else { 0.08 };
                let distance = ((here.0 - v.home.0) * area.0).hypot((here.1 - v.home.1) * area.1);
                v.retreat = (distance / (210. * profile.map_or(1., |r| r.pace))).clamp(0.12, 5.);
            }
        }),
        dismiss: Box::new(move || {
            if still && !still_playing.get() {
                restore(restore_path.borrow().location(seed, view_size.get(), gait));
            }
        }),
        act: Box::new(move |kind, at| {
            let Some(rect) = region.bounds() else { return };
            let size = measured.get();
            let area = extent(size);
            let norm = |(x, y): Position2| {
                (
                    (x / area.0.max(1.)).clamp(0., 1.),
                    (y / area.1.max(1.)).clamp(0., 1.),
                )
            };
            let home = norm(path.borrow().location(seed, size, gait));
            let start = last.get().map(norm).unwrap_or(home);
            let goal = if game_target.get() {
                partner_goal.borrow().position().map_or(game_dock, |p| {
                    norm((p.x - rect.min.x - SIDE * 0.5, p.y - rect.min.y - SIDE + 4.))
                })
            } else {
                norm((at.x - rect.min.x, at.y - rect.min.y))
            };
            if still {
                rest_place((goal.0 * area.0, goal.1 * area.1));
                return;
            }
            let (pace, linger) = profile.map_or((1., 1.), |r| (r.pace, r.linger));
            let duration = |from: Position2| {
                (((from.0 - goal.0) * area.0).hypot((from.1 - goal.1) * area.1) / (210. * pace))
                    .clamp(0.12, 5.)
            };
            *v.borrow_mut() = Some(Visit {
                kind,
                start,
                goal,
                home,
                elapsed: 0.,
                approach: duration(start),
                retreat: duration(home),
                hold: linger
                    + match kind {
                        super::interaction::Touch::Play => 1.8,
                        _ => 1.2,
                    },
            });
        }),
    });
    let token = std::rc::Rc::downgrade(&visitor);
    let direct = std::rc::Rc::new(std::cell::Cell::new(false));
    let direct_status = direct.clone();
    let tapped = visitor.clone();
    let journal = fs.clone();
    let tap_status = tap_body.clone();
    let label = format!("Roaming mascot: {}", visitor.name);
    let canvas = super::interaction::direct_taps(ui, stage, canvas, tap_body, move |kind, at| {
        (tapped.act)(kind, at);
        if kind == super::interaction::Touch::Play {
            super::play_toy(&journal, &tapped.id, None);
        }
        direct_status.set(true);
        let response = super::interaction::reply(&tapped.id, kind);
        let _ = tap_status
            .clone()
            .semantics(Semantics::new(Role::Image).label(format!("{label}, {response}")));
    });
    active.set(Some(visitor));
    let canvas = canvas.on_removed(move || {
        if active
            .get_untracked()
            .ok()
            .flatten()
            .is_some_and(|v| token.ptr_eq(&std::rc::Rc::downgrade(&v)))
        {
            active.set(None);
        }
        game_open.dispose();
    });
    if !still {
        let f = fs.clone();
        let id = id.to_owned();
        let board_plane = canvas.clone();
        let board_pace = profile.map_or(1., |r| r.pace);
        let mut board_status = None;
        let mut status = None;
        let label = format!("Roaming mascot: {}", name(&fs.nook.book.borrow(), &id));
        let activity =
            |f: &Fs| f.with(|m| m.session_ref().map(|s| s.hub_activity).unwrap_or_default());
        let mut attention = super::attention::Attention::new(activity(&f));
        let (linger, turn) = resident(&id).map_or((1.0, 0.6), |r| (r.linger, r.turn_secs));
        // The element owns the rate handle; the timer holds only a weak reference to it.
        let rate = std::rc::Rc::new(std::cell::OnceCell::<Ticker>::new());
        let clock_rate = std::rc::Rc::downgrade(&rate);
        let owner = rate.clone();
        let _ = canvas.clone().on_removed(move || drop(owner));
        let ticker = Ticker::ambient(&canvas, Clock::system(), move |dt| {
            let pose = super::pose(&f.nook.book.borrow(), &id);
            let awake = pose != Pose::Sleep;
            let dt = dt.as_secs_f32().min(0.15);
            let response = attention.step(
                activity(&f),
                std::time::Instant::now(),
                dt,
                awake,
                linger,
                turn,
            );
            let mut visiting = visit.borrow_mut();
            if let Some(v) = visiting.as_mut() {
                let area = extent(size.get());
                let hold_end = v.approach + v.hold * 0.96;
                let mut actor = partner.borrow_mut();
                let in_game = playing.get() || actor.winning();
                let on_board = in_game && v.elapsed >= v.approach;
                let (board_pose, finished) = if on_board {
                    actor.tick(&id, board_pace, dt)
                } else {
                    (None, false)
                };
                if in_game {
                    if let (Some(at), Some(rect)) = (actor.position(), board_plane.bounds()) {
                        v.goal = (
                            ((at.x - rect.min.x - SIDE * 0.5) / area.0.max(1.)).clamp(0., 1.),
                            ((at.y - rect.min.y - SIDE + 4.) / area.1.max(1.)).clamp(0., 1.),
                        );
                    }
                }
                let landing = actor.take_landing();
                drop(actor);
                let beat = board_pose.map(|p| p.beat);
                if beat != board_status {
                    board_status = beat;
                    use super::partner::Beat;
                    let text = match beat {
                        Some(Beat::Notice) => format!("{label}, reacting to your move"),
                        Some(Beat::Turn) => format!("{label}, taking a board turn"),
                        Some(Beat::Win) => format!("{label}, celebrating the win"),
                        None => label.clone(),
                    };
                    let _ = status_body
                        .clone()
                        .semantics(Semantics::new(Role::Image).label(text));
                }
                let waiting = on_board && board_pose.is_none();
                let (before, _) = v.sample(area);
                let end = if in_game {
                    hold_end
                } else {
                    v.approach + v.hold + v.retreat
                };
                let next = (v.elapsed + dt).min(end);
                let old = std::mem::replace(&mut v.elapsed, next);
                let (after, gesture) = v.sample(area);
                let delta = (after.0 - before.0, after.1 - before.1);
                let turning = gesture.is_none()
                    && delta.0.hypot(delta.1) > 0.001
                    && player.as_mut().is_some_and(|p| p.steer(delta, dt, true));
                if turning {
                    v.elapsed = old;
                } else {
                    place(after);
                    if let Some(p) = &mut player {
                        if let Some(pose) = board_pose {
                            p.board_pose(pose, dt);
                        } else if waiting {
                            p.wait_at_piece(dt);
                        } else if let Some(t) = gesture {
                            p.touch(v.kind, t, dt);
                        } else {
                            p.travel(delta.0.hypot(delta.1), dt, Pose::Idle);
                        }
                    }
                }
                if finished {
                    // Leave from the final board position with the existing eased retreat.
                    v.start = v.goal;
                    v.elapsed = 0.;
                    v.approach = 0.;
                    v.hold = 0.08;
                    partner.borrow_mut().reset();
                }
                if v.elapsed >= v.approach + v.hold + v.retreat {
                    walk.borrow_mut().speed = 0.;
                    *visiting = None;
                }
                if let Some(rate) = clock_rate.upgrade().and_then(|r| r.get().cloned()) {
                    rate.set_min_interval(std::time::Duration::from_millis(if waiting {
                        125
                    } else {
                        34
                    }));
                }
                drop(visiting);
                if let Some(land) = landing {
                    land();
                }
                return Moved {
                    changed: false,
                    pending: true,
                };
            }
            let cue = response.gesture.map(|(cue, _)| cue);
            if direct.replace(false) || board_status.take().is_some() || cue != status {
                status = cue;
                let text = match cue {
                    Some(super::attention::Cue::Join) => format!("{label}, greeting a new arrival"),
                    Some(super::attention::Cue::Speech) => {
                        format!("{label}, listening to a speaker")
                    }
                    None => label.clone(),
                };
                let _ = status_body
                    .clone()
                    .semantics(Semantics::new(Role::Image).label(text));
            }
            let mut path = walk.borrow_mut();
            let pause_left = (path.pause(seed) - path.phase).max(0.0);
            let mut distance = 0.0;
            let mut turning = false;
            if response.pace > 0.0 && (awake || path.speed > 0.0) {
                let (before, heading) = path.sample(seed, size.get(), gait);
                turning = response.gesture.is_none()
                    && path.resident.is_some_and(|r| pause_left <= r.turn_secs)
                    && player
                        .as_mut()
                        .is_some_and(|p| p.steer(heading, dt * response.pace, awake));
                if turning {
                    path.phase += (dt * response.pace).min(pause_left);
                } else {
                    path.advance(dt * response.pace, seed, size.get(), gait, awake);
                    let after = path.location(seed, size.get(), gait);
                    distance = (after.0 - before.0).hypot(after.1 - before.1);
                    if after != before {
                        place(after);
                    }
                }
            }
            if let Some(p) = &mut player {
                if let Some((cue, frame)) = response.gesture {
                    p.react(cue, frame, dt);
                } else if !turning {
                    p.travel(distance, dt, pose);
                }
            }
            // Faster only while changing pose, braking, turning or crossing the hub.
            let resting = (!awake && path.speed == 0.0)
                || (pause_left > turn + 0.15 && response.gesture.is_none());
            if let Some(rate) = clock_rate.upgrade().and_then(|r| r.get().cloned()) {
                rate.set_min_interval(std::time::Duration::from_millis(if resting {
                    125
                } else {
                    34
                }));
            }
            Moved {
                changed: false,
                pending: true,
            }
        });
        let _ = rate.set(ticker.clone());
        ticker.kick();
    }
    canvas
}

pub(crate) fn workspace(ui: &Ui, fs: &Fs, stage: El) -> El {
    let overlay = ui
        .el("hub_mascot_overlay")
        .layout(|l| {
            l.position = Position::Absolute;
            l.inset = Insets::ZERO;
            l.width = Length::Percent(1.0);
            l.height = Length::Percent(1.0);
        })
        .clip()
        .disabled(true);
    let f = fs.clone();
    let u = ui.clone();
    let pick = Memo::new(move || {
        f.revs.screen.get();
        f.revs.settings.get();
        f.revs.rooms.get();
        f.nook.revision.get();
        let reduced = u.reduced_motion();
        f.with(|m| {
            let book = f.nook.book.borrow();
            let (hub, id) = selected(m, &book)?;
            if matches!(
                crate::themes::current(m).why,
                crate::themes::Why::Blocked(_)
            ) || m
                .theme_dl
                .as_ref()
                .is_some_and(|d| d.state == crate::themes::custom::download::State::Asking)
            {
                return None;
            }
            Some((hub, id, reduced || m.settings.reduced_motion))
        })
    });
    let (u, f, out) = (ui.clone(), fs.clone(), overlay.clone());
    let input_stage = stage.clone();
    let overlay = overlay.bind(move || {
        let choice = pick.get();
        untrack(|| {
            out.clear();
            if let Some((hub, id, still)) = choice {
                let _ = out
                    .clone()
                    .child(wander(&u, &f, &input_stage, hub, &id, still));
            }
        });
    });
    let field = stage
        .layout(|l| {
            l.position = Position::Relative;
            l.min_height = Length::Px(0.);
        })
        .grow(1.);
    w::column(ui)
        .fill_width()
        .grow(1.)
        .child(super::hub_games::dock(ui, fs))
        .child(field)
        .layout(|l| {
            l.position = Position::Relative;
            // The transcript scrolls inside this workspace, even with a long history.
            l.min_height = Length::Px(0.0);
            l.basis = Length::Px(0.0);
        })
        .child(overlay)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::GenericImageView;

    #[test]
    fn visits_arrive_hold_and_return_to_the_same_route_after_resize() {
        let mut visit = Visit {
            kind: super::super::interaction::Touch::Pet,
            start: (0.75, 0.25),
            goal: (0.25, 0.5),
            home: (0.5, 0.75),
            approach: 2.,
            hold: 2.,
            retreat: 2.,
            elapsed: 0.,
        };
        let area = (400., 200.);
        assert_eq!(visit.sample(area), ((300., 50.), None));
        visit.elapsed = 2.;
        assert_eq!(visit.sample(area), ((100., 100.), Some(0.)));
        visit.elapsed = 3.;
        assert_eq!(visit.sample((800., 200.)), ((200., 100.), Some(0.5)));
        visit.elapsed = 4.;
        assert_eq!(visit.sample(area), ((100., 100.), None));
        visit.elapsed = 6.;
        assert_eq!(visit.sample(area), ((200., 150.), None));
    }

    #[test]
    fn each_resident_takes_a_distinct_route_inside_the_hub() {
        let mut routes = std::collections::BTreeSet::new();
        for resident in &RESIDENTS {
            let walk = Walk {
                resident: Some(resident),
                ..Walk::default()
            };
            let route: Vec<_> = (0..20)
                .map(|stop| {
                    let (x, y) = walk.waypoint(17, stop);
                    assert!((0.0..1.0).contains(&x) && (0.0..1.0).contains(&y));
                    (x.to_bits(), y.to_bits())
                })
                .collect();
            assert!(routes.insert(route), "{}", resident.name);
        }
    }

    #[test]
    fn walk_is_continuous_across_stops_sleep_and_different_frame_rates() {
        use super::super::outings::Gait::Hop;
        let size = Size::new(1280.0, 720.0);
        let simulate = |fps: u32| {
            let mut walk = Walk::default();
            let mut prev = walk.location(42, size, Hop);
            let mut at_rest = None;
            for frame in 0..(fps * 60) {
                let awake = !(14 * fps..23 * fps).contains(&frame);
                walk.advance(1.0 / fps as f32, 42, size, Hop, awake);
                let p = walk.location(42, size, Hop);
                assert!((p.0 - prev.0).hypot(p.1 - prev.1) < 250.0 / fps as f32);
                assert!(
                    (0.0..=size.width - SIDE).contains(&p.0)
                        && (0.0..=size.height - SIDE).contains(&p.1)
                );
                if frame == 20 * fps {
                    at_rest = Some(p);
                }
                if frame == 22 * fps {
                    assert_eq!(at_rest, Some(p));
                }
                prev = p;
            }
            assert!(walk.stop > 1);
            prev
        };
        let (a, b) = (simulate(30), simulate(120));
        assert!((a.0 - b.0).hypot(a.1 - b.1) < 1.0);
    }

    #[test]
    fn guest_sheet_preserves_motion_and_transparency() {
        let clip =
            std::env::temp_dir().join(format!("fs-roaming-preview-{}.webp", std::process::id()));
        std::fs::write(&clip, RESIDENTS[0].clips[0]).unwrap();
        let png = preview_sheet(&clip).unwrap();
        std::fs::remove_file(clip).unwrap();
        assert!(freespeak_core::avatar::acceptable_received(&png));
        let sheet = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(sheet.dimensions(), (128, 128));
        assert_ne!(
            sheet.view(0, 0, 64, 64).to_image(),
            sheet.view(64, 0, 64, 64).to_image()
        );
        assert!(sheet.pixels().any(|pixel| pixel[3] == 0));
    }
}
