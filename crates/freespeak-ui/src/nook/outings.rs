//! A resident can wander between habitats and keep illustrated observations from the trip.
mod postcard;

use super::{button, change, live, name, resident, state, Book, Fs, RESIDENTS};
use remedy_ui::{
    image::{Fit, Source},
    layout::{Align, Justify},
    reactive::{untrack, Memo, Signal},
    widgets as w, El, Ui,
};
use crate::{
    lang::{t, tn, translate},
    tf, tk,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

const VISIT_SECS: u64 = 7 * 60;
const ALBUM_SIZE: usize = 24;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Outing {
    start: u64,
    #[serde(default)]
    paused_at: Option<u64>,
    route: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Card {
    host: String,
    caption: String,
}

/// Where `id` lives, in the language in use, or `fallback` for a companion that is not known.
pub(super) fn habitat_or<'a>(book: &'a Book, id: &str, fallback: &'static str) -> &'a str {
    if let Some(r) = resident(id) {
        return t(r.habitat);
    }
    match book.custom.get(id).map(|p| p.habitat.as_str()) {
        // The habitat an adopted mascot gets when its pack names none.
        Some("Your habitat") => t("Your habitat"),
        Some(own) => own,
        None => fallback,
    }
}

fn habitat<'a>(book: &'a Book, id: &str) -> &'a str {
    habitat_or(book, id, t("Windowsill"))
}

// Keep the chosen itinerary stable when new residents are adopted later.
fn depart(book: &Book, id: &str, first: &str, start: u64) -> Outing {
    let mut route: Vec<_> = RESIDENTS
        .iter()
        .map(|r| r.id)
        .chain(book.custom.keys().map(String::as_str))
        .filter(|&host| host != id)
        .map(str::to_owned)
        .collect();
    if let Some(i) = route.iter().position(|s| s == first) {
        route.rotate_left(i);
    }
    Outing {
        route,
        start,
        paused_at: None,
    }
}

pub(super) fn visit<'a>(book: &'a Book, id: &str, now: u64) -> Option<(&'a str, u64)> {
    let outing = book.memories.get(id)?.outing.as_ref()?;
    let stop = outing.paused_at.unwrap_or(now).saturating_sub(outing.start) / VISIT_SECS;
    let n = outing.route.len() as u64;
    if n == 0 {
        return None;
    }
    Some((outing.route[(stop % n) as usize].as_str(), stop / n))
}

/// What a visitor finds at `host`, in English for a resident: show it through `translate`.
fn discovery<'a>(book: &'a Book, host: &str, lap: u64) -> &'a str {
    if let Some(lines) = book
        .custom
        .get(host)
        .map(|pet| &pet.discoveries)
        .filter(|v| !v.is_empty())
    {
        return &lines[(lap % lines.len() as u64) as usize];
    }
    let lines = match host {
        "echo" => [
            tk!("One loose window latch taps back when you knock."),
            tk!("A fox-shaped patch of sun travels up the curtain."),
        ],
        "parcel" => [
            tk!("The smallest mailbox has a feather instead of a flag."),
            tk!("A paper glider came back carrying a seed."),
        ],
        "wick" => [
            tk!("At low tide the bell rope doubles as a crab ladder."),
            tk!("Someone has polished a tiny porthole just for moonlight."),
        ],
        "smudge" => [
            tk!("A beetle in the margin has six legs and seven shoes."),
            tk!("The pencil shavings curl into miniature roses."),
        ],
        "fader" => [
            tk!("The lowest key makes a loose screw sing along."),
            tk!("One fader is marked with a paw print instead of a number."),
        ],
        "bonus" => [
            tk!("Behind the bumper is a token with teeth marks."),
            tk!("The prize machine owes somebody one very long ticket."),
        ],
        "stub" => [
            tk!("Someone punched a star into the last ticket."),
            tk!("The last train on the pocket map stops at a birdbath."),
        ],
        "dewey" => [
            tk!("A drop caught in a fern turns the whole jar upside down."),
            tk!("There is a spiral trail under the tiniest mushroom."),
        ],
        "lyra" => [
            tk!("Two faint stars only look like ears when seen from the grass."),
            tk!("A loose thread of moonlight is caught on the fence."),
        ],
        "hertz" => [
            tk!("Between stations a valve hums the same three notes."),
            tk!("The dial has one extra mark for the midnight moths."),
        ],
        "cinder" => [
            tk!("One marshmallow has a perfect little handprint."),
            tk!("An ember under the kettle looks just like a sleeping newt."),
        ],
        "riffle" => [
            tk!("The quietest pebble skips all the way under the reeds."),
            tk!("Two ripples crossed and made a leaf dance in place."),
        ],
        "purl" => [
            tk!("A button sewn under the bridge is a secret tollbooth."),
            tk!("The map folds into a tent exactly one mouse high."),
        ],
        _ => [
            tk!("Someone saved a little space beside the window."),
            tk!("Two sets of tracks cross on the way home."),
        ],
    };
    lines[(lap % 2) as usize]
}

fn backdrop(fs: &Fs, book: &Book, host: &str) -> Source {
    book.custom
        .get(host)
        .and_then(|p| p.backdrop.as_deref())
        .and_then(|sha| state::custom_file(&fs.nook.root, sha))
        .map(Source::File)
        .unwrap_or_else(|| {
            Source::Bytes(Arc::from(resident(host).unwrap_or(&RESIDENTS[0]).backdrop))
        })
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Gait {
    Hop,
    Glide,
    Waddle,
    Creep,
    Perch,
}

pub(super) fn gait(book: &Book, id: &str) -> Gait {
    if let Some(gait) = book.custom.get(id).and_then(|p| p.gait) {
        return gait;
    }
    match id {
        "lyra" | "purl" | "smudge" => Gait::Hop,
        "parcel" | "hertz" | "riffle" => Gait::Glide,
        "dewey" | "cinder" | "bonus" => Gait::Creep,
        "fader" | "echo" => Gait::Perch,
        _ => Gait::Waddle,
    }
}

// Each step begins and ends on the ground. A settled pet spends most of its time still.
fn offset(gait: Gait, time: f32, span: f32) -> remedy_ui::core::Vec2 {
    let phase = time.rem_euclid(18.0);
    let (start, direction, t) = if phase < 9.0 {
        (-1.0, 1.0, phase)
    } else {
        (1.0, -1.0, phase - 9.0)
    };
    let duration = match gait {
        Gait::Creep => 7.0,
        Gait::Glide => 4.5,
        Gait::Perch => 1.8,
        _ => 3.0,
    };
    let part = (t / duration).min(1.0);
    let ease = part * part * (3.0 - 2.0 * part);
    let stride = (part * std::f32::consts::PI * 3.0).sin().abs();
    let (range, lift) = match gait {
        Gait::Hop => (span, 12.0 * stride),
        Gait::Glide => (span, 9.0 * (part * std::f32::consts::PI).sin()),
        Gait::Waddle => (span * 0.8, 3.0 * stride),
        Gait::Creep => (span * 0.65, stride),
        Gait::Perch => (span * 0.26, 2.0 * stride),
    };
    remedy_ui::core::Vec2::new(range * (start + direction * 2.0 * ease), -lift)
}

#[allow(clippy::too_many_arguments)]
fn moving_figure(
    ui: &Ui,
    fs: &Fs,
    book: &Book,
    id: &str,
    size: f32,
    anchor: f32,
    leader: &str,
    called: Signal<u64>,
) -> El {
    use remedy_ui::{
        core::Vec2,
        paint::Affine,
        viz::{Clock, Moved, Ticker},
    };
    let panel = w::row(ui)
        .align(Align::End)
        .justify(Justify::Center)
        .child(live(ui, fs, Some(id.to_owned()), size))
        .isolate_paint();
    let origin = Vec2::new(anchor, -3.0);
    panel.set_layer_transform(Affine::translate(origin));
    if ui.reduced_motion() || fs.with(|m| m.settings.reduced_motion) {
        return panel;
    }
    let stride = gait(book, id);
    let personal_offset = (id.bytes().map(u32::from).sum::<u32>() % 67) as f32 * 0.1;
    let key = id.to_owned();
    let leader = leader.to_owned();
    let f = fs.clone();
    let layer = panel.clone();
    let mut time = personal_offset;
    let mut current = origin;
    let glints = std::rc::Rc::new(std::cell::RefCell::new(
        std::collections::VecDeque::<Vec2>::with_capacity(12),
    ));
    let paint_glints = glints.clone();
    let tint = if id == leader {
        remedy_ui::core::Color::rgba8(154, 255, 221, 255)
    } else {
        remedy_ui::core::Color::rgba8(255, 222, 140, 255)
    };
    let trail = w::canvas(ui, move |cx| {
        use remedy_ui::{core::Rect, paint::Brush};
        for (i, point) in paint_glints.borrow().iter().enumerate() {
            let alpha = (i + 1) as f32 / 12.0;
            let x = cx.size.width * 0.5 + point.x;
            let y = cx.size.height + point.y - 8.0;
            let radius = 0.6 + 1.2 * alpha;
            cx.list.fill_rect(
                Rect::new(x - radius, y - radius, x + radius, y + radius),
                Brush::Solid(tint.with_alpha(alpha * 0.9)),
            );
        }
    })
    .pass_through();
    let pen = trail.clone();
    let ticker = Ticker::ambient(&panel, Clock::system(), move |dt| {
        let dt = dt.as_secs_f32().min(0.15);
        let sleeping = super::pose(&f.nook.book.borrow(), &key) == super::Pose::Sleep;
        if !sleeping { time += dt; }
        let called_at = called.get_untracked().unwrap_or(0);
        let book = f.nook.book.borrow();
        let routine = book.memories.get(&leader).and_then(|m| {
            m.repertoire.playback(
                &leader,
                super::tricks::now_ms(),
                super::pose(&book, &leader),
            )
        });
        let summoned = called_at > 0 && state::now().saturating_sub(called_at) < 5;
        let target = if sleeping {
            current
        } else if summoned {
            Vec2::new(anchor * 0.78, -1.0)
        } else if let Some((_, [x, y])) = routine {
            let span = if anchor == 0.0 { 40.0 } else { 14.0 };
            let side = if leader != key { -1.0 } else { 1.0 };
            origin + Vec2::new((x * 2.0 - 1.0) * span * side, -(1.0 - y) * 38.0)
        } else {
            origin + offset(stride, time, if anchor == 0.0 { 29.0 } else { 9.0 })
        };
        let ease = 1.0 - (-dt * 8.0).exp();
        current.x += (target.x - current.x) * ease;
        current.y += (target.y - current.y) * ease;
        let mut points = glints.borrow_mut();
        if routine.is_some() && !sleeping && !summoned {
            if points.len() == 12 {
                points.pop_front();
            }
            points.push_back(current);
            pen.repaint();
        } else if points.pop_front().is_some() {
            pen.repaint();
        }
        layer.set_layer_transform(Affine::translate(current));
        Moved {
            changed: false,
            pending: true,
        }
    });
    ticker.kick();
    w::stack(ui, [trail, panel])
}

fn scene(ui: &Ui, fs: &Fs, book: &Book, id: &str, host: &str, still: bool) -> El {
    let background = remedy_ui::image::image(
        ui,
        backdrop(fs, book, host),
        habitat(book, host).to_owned(),
        Fit::Cover,
    )
    .width(234.0)
    .height(186.0);
    let called = Signal::new(0u64);
    if !still {
        let visiting = host != id;
        let size = if visiting { 102.0 } else { 140.0 };
        let mut layers = vec![
            background,
            moving_figure(
                ui,
                fs,
                book,
                id,
                size,
                if visiting { -52.0 } else { 0.0 },
                id,
                called,
            ),
        ];
        if visiting {
            layers.push(moving_figure(ui, fs, book, host, size, 52.0, id, called));
        }
        return w::column(ui)
            .gap(4.0)
            .child(w::stack(ui, layers).width(234.0).height(186.0).clip())
            .child({
                let f = fs.clone();
                let key = id.to_owned();
                let reply = Signal::new(String::new());
                let label = name(book, id);
                w::wrap(ui)
                    .gap(8.0)
                    .child(button(ui, t("Call over"), move || {
                        let now = state::now();
                        let book = f.nook.book.borrow();
                        let memory = book.memories.get(&key);
                        let answer =
                            if memory.is_some_and(|m| m.nap && now.saturating_sub(m.last) < 1800) {
                                tf!("{} stirs, then settles back to sleep.", label)
                            } else if let Some(toy) = memory
                                .and_then(|m| m.favorite())
                                .and_then(|i| resident(&key).map(|r| r.toys[i]))
                            {
                                tf!("{} comes over for another round of {}.", label, crate::lang::within_sentence(t(toy)))
                            } else {
                                tf!("{} peeks over the sill.", label)
                            };
                        called.set(now);
                        reply.set(answer);
                    }))
                    .child(w::text(ui, move || reply.get()).width(148.0))
            });
    }
    let mut figures = w::row(ui).align(Align::End).justify(Justify::Center);
    let size = if host == id { 140.0 } else { 102.0 };
    let figure = |key: &str| {
        let source = resident(key)
            .map(|r| Source::Bytes(Arc::from(r.thumb)))
            .or_else(|| {
                book.custom
                    .get(key)
                    .and_then(|pet| state::custom_file(&fs.nook.root, &pet.clips[0]))
                    .map(Source::File)
            });
        match source {
            Some(src) => remedy_ui::image::image(ui, src, name(book, key), Fit::Contain)
                .width(size)
                .height(size),
            None => w::text(ui, name(book, key)),
        }
    };
    figures = figures.child(figure(id));
    if host != id {
        figures = figures.child(figure(host));
    }
    w::stack(ui, [background, figures])
        .width(234.0)
        .height(186.0)
        .clip()
}

pub(super) fn window(ui: &Ui, fs: &Fs, id: &str) -> El {
    let holder = w::column(ui).gap(4.0);
    let tick = crate::settings::ticker(fs, &holder, 5000);
    let (f, key) = (fs.clone(), id.to_owned());
    let stop = Memo::new(move || {
        tick.get();
        f.nook.revision.get();
        let book = f.nook.book.borrow();
        visit(&book, &key, state::now()).map(|(host, lap)| (host.to_owned(), lap))
    });
    let (out, u, f, key) = (holder.clone(), ui.clone(), fs.clone(), id.to_owned());
    holder.bind(move || {
        let visit = stop.get();
        untrack(|| {
            let book = f.nook.book.borrow();
            let host = visit
                .as_ref()
                .map_or(key.as_str(), |(host, _)| host.as_str());
            out.clear();
            let _ = out.clone().child(scene(&u, &f, &book, &key, host, false));
            if let Some((_, lap)) = visit {
                let _ = out
                    .clone()
                    .child(w::text(&u, tf!("Visiting {}", habitat(&book, host))))
                    .child(w::text(&u, translate(discovery(&book, host, lap))).width(234.0));
            }
        });
    })
}

pub(super) fn gate(ui: &Ui, fs: &Fs, id: &str, book: &Book) -> El {
    let mut area = w::column(ui)
        .gap(8.0)
        .child(w::heading(ui, 3, t("Garden gate")));
    let memory = book.memories.get(id);
    let traveling = memory.is_some_and(|m| m.outing.is_some());
    let (f, key) = (fs.clone(), id.to_owned());
    let mut actions = w::wrap(ui).gap(6.0);
    if traveling {
        let paused = memory
            .and_then(|m| m.outing.as_ref())
            .is_some_and(|o| o.paused_at.is_some());
        let (pause, who) = (fs.clone(), id.to_owned());
        actions = actions.child(button(
            ui,
            if paused {
                t("Resume wandering")
            } else {
                t("Stay here")
            },
            move || {
                change(&pause, |book| {
                    let Some(o) = book.memories.get_mut(&who).and_then(|m| m.outing.as_mut())
                    else {
                        return;
                    };
                    let now = state::now();
                    if let Some(at) = o.paused_at.take() {
                        o.start = o.start.saturating_add(now.saturating_sub(at));
                    } else {
                        o.paused_at = Some(now);
                    }
                })
            },
        ));
        let (save, who) = (fs.clone(), id.to_owned());
        actions = actions
            .child(button(ui, t("Keep a postcard"), move || {
                change(&save, |book| {
                    let Some((host, lap)) = visit(book, &who, state::now()) else {
                        return;
                    };
                    let card = Card {
                        host: host.into(),
                        caption: discovery(book, host, lap).into(),
                    };
                    let album = &mut book.memories.entry(who.clone()).or_default().postcards;
                    album.retain(|old| old != &card);
                    album.insert(0, card);
                    album.truncate(ALBUM_SIZE);
                })
            }))
            .child(button(ui, t("Come home"), move || {
                change(&f, |b| {
                    b.memories.entry(key.clone()).or_default().outing = None;
                })
            }));
    }
    let choosing = Signal::new(false);
    actions = actions.child(button(
        ui,
        if traveling {
            t("Change destination")
        } else {
            t("Open the gate")
        },
        move || choosing.update(|v| *v = !*v),
    ));
    let mut options = w::wrap(ui).gap(6.0);
    for host in RESIDENTS
        .iter()
        .map(|r| r.id)
        .chain(book.custom.keys().map(String::as_str))
        .filter(|h| *h != id)
    {
        let (f, key, host) = (fs.clone(), id.to_owned(), host.to_owned());
        options = options.child(button(ui, habitat(book, &host), move || {
            change(&f, |book| {
                let now = state::now();
                let outing = depart(book, &key, &host, now);
                let m = book.memories.entry(key.clone()).or_default();
                m.exertion = m.fatigue(now);
                m.nap = false;
                m.last = now;
                m.outing = Some(outing);
            })
        }));
    }
    let picker = w::column(ui)
        .gap(4.0)
        .child(w::text(
            ui,
            t("Pick the first stop. Your resident wanders on every seven minutes."),
        ))
        .child(options);
    area = area
        .child(actions)
        .child(crate::settings::hide_when(picker, move || !choosing.get()));
    if let Some(cards) = memory.map(|m| &m.postcards).filter(|c| !c.is_empty()) {
        let at = Signal::new(0usize);
        let holder = w::column(ui).gap(4.0);
        let (out, f, u, key, cards) = (
            holder.clone(),
            fs.clone(),
            ui.clone(),
            id.to_owned(),
            cards.clone(),
        );
        let count = cards.len();
        let holder = holder.bind(move || {
            let index = at.get() % count;
            untrack(|| {
                let card = &cards[index];
                let book = f.nook.book.borrow();
                let (save, who, keepsake) = (f.clone(), key.clone(), card.clone());
                out.clear();
                let _ = out
                    .clone()
                    .child(w::heading(
                        &u,
                        4,
                        tf!("Postcard from {}", habitat(&book, &card.host)),
                    ))
                    .child(scene(&u, &f, &book, &key, &card.host, true))
                    .child(w::text(&u, translate(&card.caption)))
                    .child(button(&u, t("Save postcard as HTML"), move || {
                        postcard::save(&save, &who, &keepsake)
                    }));
            });
        });
        area = area.child(holder);
        if count > 1 {
            area = area.child(button(ui, tn(count as u64, "Browse {} postcard", "Browse {} postcards"), move || {
                at.update(|n| *n = (*n + 1) % count)
            }));
        }
    }
    area
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn itinerary_resumes_offline_and_never_visits_itself() {
        let mut book = Book::default();
        let outing = depart(&book, "echo", "riffle", 100);
        assert_eq!(outing.route.len(), 12);
        assert!(!outing.route.iter().any(|id| id == "echo"));
        book.memories.entry("echo".into()).or_default().outing = Some(outing);
        let saved: Book = serde_json::from_slice(&serde_json::to_vec(&book).unwrap()).unwrap();
        assert_eq!(visit(&saved, "echo", 25), Some(("riffle", 0)));
        assert_eq!(visit(&saved, "echo", 100 + VISIT_SECS), Some(("purl", 0)));
        assert_eq!(
            visit(&saved, "echo", 100 + 12 * VISIT_SECS),
            Some(("riffle", 1))
        );
        assert_ne!(
            discovery(&saved, "riffle", 0),
            discovery(&saved, "riffle", 1)
        );
        let old: Book = serde_json::from_str(r#"{"memories":{"echo":{"games":2}}}"#).unwrap();
        assert!(visit(&old, "echo", 100).is_none());
    }
}
