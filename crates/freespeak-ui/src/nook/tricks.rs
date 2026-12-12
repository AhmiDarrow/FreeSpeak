//! Resident-taught choreography, recorded in habitat coordinates.
mod score;

use super::{button, change, name, outings::visit, state, Book, Fs, Pose};
use remedy_ui::{
    core::{Color, Point, Rect},
    input::PointerPhase,
    paint::{Brush, Item, Path, Stroke},
    reactive::Signal,
    widgets as w, El, Ui,
};
use crate::{lang::t, tf};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

const LIMIT: usize = 6;
const SAMPLES: usize = 32;
type Dot = [u8; 2];

#[derive(Clone, Serialize, Deserialize)]
struct Trick {
    title: String,
    origin: String,
    line: [Dot; SAMPLES],
    beat_ms: u16,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Repertoire {
    moves: Vec<Trick>,
    cue: Option<(String, u64)>,
    quiet: bool,
}

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

// Sample by distance instead of pointer event count, so a slowly drawn corner is
// remembered as clearly as a fast sweep. Byte coordinates keep a journal small.
fn trace(points: &[Dot]) -> Option<[Dot; SAMPLES]> {
    let mut lengths = vec![0.0f32];
    for pair in points.windows(2) {
        let [a, b] = [pair[0], pair[1]];
        lengths.push(
            lengths.last()?
                + (f32::from(a[0]) - f32::from(b[0])).hypot(f32::from(a[1]) - f32::from(b[1])),
        );
    }
    let total = *lengths.last()?;
    if total < 12.0 {
        return None;
    }
    let mut edge = 1;
    Some(std::array::from_fn(|i| {
        let distance = total * i as f32 / (SAMPLES - 1) as f32;
        while edge + 1 < lengths.len() && lengths[edge] < distance {
            edge += 1;
        }
        let part = ((distance - lengths[edge - 1])
            / (lengths[edge] - lengths[edge - 1]).max(0.001))
        .clamp(0.0, 1.0);
        std::array::from_fn(|axis| {
            let a = f32::from(points[edge - 1][axis]);
            (a + (f32::from(points[edge][axis]) - a) * part).round() as u8
        })
    }))
}

impl Repertoire {
    fn available(&self, title: &str) -> Result<(), &'static str> {
        if self
            .moves
            .iter()
            .any(|m| m.title.eq_ignore_ascii_case(title))
        {
            return Err(t("A move already has that name."));
        }
        if self.moves.len() >= LIMIT {
            return Err(t("All six moves are in use. Forget one to make room."));
        }
        Ok(())
    }

    fn learn(&mut self, trick: Trick) -> Result<(), &'static str> {
        self.available(&trick.title)?;
        self.moves.push(trick);
        Ok(())
    }

    pub(super) fn playback(&self, id: &str, now: u64, pose: Pose) -> Option<(&str, [f32; 2])> {
        if self.moves.is_empty() || pose == Pose::Sleep {
            return None;
        }
        let cue = self.cue.as_ref().and_then(|(title, start)| {
            let elapsed = now.checked_sub(*start)?;
            let m = self.moves.iter().find(|m| m.title == *title)?;
            (elapsed < u64::from(m.beat_ms) * 2).then_some((m, elapsed))
        });
        let (m, elapsed) = if let Some(cue) = cue {
            cue
        } else {
            if self.quiet || pose != Pose::Idle {
                return None;
            }
            let phase = id
                .bytes()
                .fold(0u64, |acc, b| (acc * 31 + u64::from(b)) % 89_000);
            let clock = now.saturating_add(phase);
            let m = &self.moves[(clock / 89_000 % self.moves.len() as u64) as usize];
            let elapsed = clock % 89_000;
            if elapsed >= u64::from(m.beat_ms) {
                return None;
            }
            (m, elapsed)
        };
        let duration = u64::from(m.beat_ms).max(1);
        let progress = (elapsed % duration) as f32 / duration as f32 * (SAMPLES - 1) as f32;
        let i = progress as usize;
        let next = (i + 1).min(SAMPLES - 1);
        Some((
            &m.title,
            std::array::from_fn(|axis| {
                let a = f32::from(m.line[i][axis]);
                (a + (f32::from(m.line[next][axis]) - a) * progress.fract()) / 255.0
            }),
        ))
    }
}

/// Scale the same learned route down to fit the rail tile. Residents without
/// any lessons keep the original portrait and incur no choreography timer.
pub(super) fn widget(ui: &Ui, fs: &Fs) -> El {
    use remedy_ui::{
        core::Vec2,
        layout::{Align, Justify},
        paint::Affine,
        reactive::{untrack, Memo},
        viz::{Clock, Moved, Ticker},
    };
    let outer = w::row(ui).width(38.0).height(38.0).clip();
    let f = fs.clone();
    let choice = Memo::new(move || {
        f.revs.screen.get();
        f.revs.settings.get();
        f.revs.rooms.get();
        f.nook.revision.get();
        let book = f.nook.book.borrow();
        let (theme, reduced) =
            f.with(|m| (crate::themes::current(m).id, m.settings.reduced_motion));
        let id = book.companion(theme);
        let moves = book
            .memories
            .get(&id)
            .is_some_and(|m| !m.repertoire.moves.is_empty());
        (id, moves, reduced)
    });
    let (u, f, out) = (ui.clone(), fs.clone(), outer.clone());
    outer.bind(move || {
        let (id, moves, reduced) = choice.get();
        let still = u.reduced_motion() || reduced;
        untrack(|| {
            out.clear();
            if !moves || still {
                let _ = out.clone().child(super::live(&u, &f, None, 38.0));
                return;
            }
            let layer = w::row(&u)
                .width(38.0)
                .height(38.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .child(super::live(&u, &f, None, 32.0))
                .isolate_paint();
            let _ = out.clone().child(layer.clone());
            let (frame, home) = (layer.clone(), f.nook.clone());
            let drive = Ticker::ambient(&layer, Clock::system(), move |_| {
                let book = home.book.borrow();
                let pos = book.memories.get(&id).and_then(|m| {
                    m.repertoire
                        .playback(&id, now_ms(), super::pose(&book, &id))
                });
                let offset = pos.map_or(Vec2::new(0.0, 0.0), |(_, p)| {
                    Vec2::new((p[0] - 0.5) * 6.0, (p[1] - 0.5) * 6.0)
                });
                frame.set_layer_transform(Affine::translate(offset));
                Moved {
                    changed: false,
                    pending: true,
                }
            });
            drive.set_min_interval(std::time::Duration::from_millis(100));
            drive.kick();
        });
    })
}

fn line_art(ui: &Ui, points: Signal<Vec<Dot>>, width: f32, height: f32) -> El {
    let ink = ui.theme().colors.accent;
    let paper = ui.theme().colors.panel;
    w::canvas(ui, move |cx| {
        cx.list.fill_rect(
            Rect::from_origin_size(Point::ZERO, cx.size),
            Brush::Solid(paper),
        );
        let project = |dot: Dot| {
            Point::new(
                4.0 + f32::from(dot[0]) / 255.0 * (cx.size.width - 8.0),
                4.0 + f32::from(dot[1]) / 255.0 * (cx.size.height - 8.0),
            )
        };
        let dots = points.get();
        let Some(&start) = dots.first() else { return };
        let mut path = Path::new();
        path.move_to(project(start));
        for &dot in dots.iter().skip(1) {
            path.line_to(project(dot));
        }
        cx.list.push(Item::StrokePath {
            path,
            brush: Brush::Solid(ink),
            stroke: Stroke::new(2.5),
        });
        let p = project(start);
        cx.list.fill_rect(
            Rect::new(p.x - 2.5, p.y - 2.5, p.x + 2.5, p.y + 2.5),
            Brush::Solid(Color::WHITE),
        );
    })
    .width(width)
    .height(height)
}

fn editor(ui: &Ui, fs: &Fs, id: &str, book: &Book) -> El {
    let points = Signal::new(Vec::<Dot>::new());
    let hint = Signal::new(String::new());
    let drawing = Signal::new(false);
    let pad = line_art(ui, points, 218.0, 92.0);
    let canvas = pad.clone();
    let pad = pad.on_pointer(move |ev| {
        let Some(b) = canvas.bounds() else {
            return false;
        };
        let dot = [
            ((ev.position.x - b.min.x - 4.0) / (b.width() - 8.0).max(1.0) * 255.0).clamp(0.0, 255.0)
                as u8,
            ((ev.position.y - b.min.y - 4.0) / (b.height() - 8.0).max(1.0) * 255.0)
                .clamp(0.0, 255.0) as u8,
        ];
        match ev.phase {
            PointerPhase::Down => {
                points.set(vec![dot]);
                drawing.set(true);
            }
            PointerPhase::Move | PointerPhase::Up if drawing.get_untracked().unwrap_or(false) => {
                points.update(|v| {
                    if v.len() < 512 && v.last() != Some(&dot) {
                        v.push(dot);
                    }
                });
                if ev.phase == PointerPhase::Up {
                    drawing.set(false);
                }
            }
            PointerPhase::Cancel => drawing.set(false),
            _ => return false,
        }
        canvas.repaint();
        true
    });
    let mut keys = w::wrap(ui).gap(4.0);
    for (label, dx, dy) in [
        (t("Left"), -51, 0),
        (t("Up"), 0, -51),
        (t("Right"), 51, 0),
        (t("Down"), 0, 51),
    ] {
        keys = keys.child(button(ui, label, move || {
            points.update(|v| {
                if v.is_empty() {
                    v.push([128, 128]);
                }
                let p = *v.last().unwrap();
                let dot = [
                    (i32::from(p[0]) + dx).clamp(0, 255) as u8,
                    (i32::from(p[1]) + dy).clamp(0, 255) as u8,
                ];
                if dot != p && v.len() < 512 {
                    v.push(dot);
                }
            })
        }));
    }
    keys = keys
        .child(button(ui, t("Undo point"), move || {
            points.update(|v| {
                v.pop();
            })
        }))
        .child(button(ui, t("Clear trail"), move || points.set(Vec::new())));
    let field = w::text_input(ui, t("Move name"));
    let memory = book.memories.get(id);
    let next = (1..=LIMIT + 1)
        .find(|n| {
            memory.is_none_or(|m| {
                !m.repertoire
                    .moves
                    .iter()
                    .any(|r| r.title == tf!("Move {}", n))
            })
        })
        .unwrap_or(1);
    field.set_value(&tf!("Move {}", next));
    let duration = Signal::new(3200u16);
    let mut tempos = w::wrap(ui).gap(4.0);
    for (label, ms) in [(t("Quick"), 1800u16), (t("Steady"), 3200), (t("Dreamy"), 5000)] {
        tempos = tempos.child(button(ui, label, move || duration.set(ms)));
    }
    let (import_fs, import_name) = (fs.clone(), field.clone());
    let import = button(ui, t("Import move"), move || {
        let field = import_name.clone();
        score::open(&import_fs, move |score| {
            if points.try_update(|p| *p = score.points).is_ok() {
                field.set_value(&score.title);
                duration.set(score.beat_ms);
                hint.set(String::new());
            }
        });
    });
    let (f, key, input) = (fs.clone(), id.to_owned(), field.clone());
    let teach = button(ui, t("Remember this move"), move || {
        let title = input.value().trim().to_owned();
        if title.is_empty() || title.chars().count() > 32 || title.chars().any(char::is_control) {
            hint.set(t("Give the move a name of 1–32 characters.").into());
            return;
        }
        let Some(line) = trace(&points.get_untracked().unwrap_or_default()) else {
            hint.set(t("Draw a longer trail or add a direction.").into());
            return;
        };
        let trick = Trick {
            title: title.clone(),
            origin: key.clone(),
            line,
            beat_ms: duration.get_untracked().unwrap_or(3200),
        };
        let who = name(&f.nook.book.borrow(), &key);
        let issue = f
            .nook
            .book
            .borrow()
            .memories
            .get(&key)
            .and_then(|m| m.repertoire.available(&title).err());
        if let Some(msg) = issue {
            hint.set(msg.into());
            return;
        }
        change(&f, |b| {
            let m = b.memories.entry(key.clone()).or_default();
            if m.repertoire.learn(trick).is_ok() {
                m.repertoire.cue = Some((title.clone(), now_ms()));
                m.play(state::now());
                m.note = tf!("{} learned {}.", who, title);
            }
        });
    });
    w::column(ui)
        .gap(6.0)
        .child(w::text(
            ui,
            t("Draw one stroke or build a trail with the arrows. The white dot marks the start."),
        ))
        .child(pad)
        .child(keys)
        .child(field.el().width(218.0))
        .child(tempos)
        .child(w::text(ui, move || {
            let ms = duration.get();
            let preset = match ms {
                1800 => t("Quick"),
                3200 => t("Steady"),
                5000 => t("Dreamy"),
                _ => t("Custom"),
            };
            tf!("Tempo · {} ({} s)", preset, format!("{:.1}", f32::from(ms) / 1000.0))
        }))
        .child(w::wrap(ui).gap(4.0).child(teach).child(import))
        .child(w::text(ui, move || hint.get()))
}

pub(super) fn panel(ui: &Ui, fs: &Fs, id: &str, book: &Book) -> El {
    let open = Signal::new(false);
    let mut area = w::column(ui).gap(6.0).child(
        w::row(ui).child(
            w::button(
                ui,
                move || {
                    if open.get() {
                        t("Close move workshop")
                    } else {
                        t("Teach a move")
                    }
                    .to_owned()
                },
                move || open.update(|v| *v = !*v),
            )
            .variant("quiet"),
        ),
    );
    let u = ui.clone();
    let f = fs.clone();
    let key = id.to_owned();
    area = area.child(crate::settings::when(
        ui,
        move || open.get(),
        move || editor(&u, &f, &key, &f.nook.book.borrow()),
    ));
    let Some(memory) = book
        .memories
        .get(id)
        .filter(|m| !m.repertoire.moves.is_empty())
    else {
        return area;
    };
    for m in &memory.repertoire.moves {
        let (f, key, title) = (fs.clone(), id.to_owned(), m.title.clone());
        let perform = button(ui, tf!("Perform {}", title), move || {
            change(&f, |b| {
                let m = b.memories.entry(key.clone()).or_default();
                m.repertoire.cue = Some((title.clone(), now_ms()));
                m.play(state::now());
                m.note = tf!("You cued {}.", title);
            })
        });
        let (f, key, title) = (fs.clone(), id.to_owned(), m.title.clone());
        let forget = button(ui, tf!("Forget {}", title), move || {
            change(&f, |b| {
                let m = b.memories.entry(key.clone()).or_default();
                m.repertoire.moves.retain(|r| r.title != title);
                if m.repertoire.cue.as_ref().is_some_and(|(t, _)| t == &title) {
                    m.repertoire.cue = None;
                }
            })
        });
        let (save_fs, score) = (fs.clone(), m.clone());
        let export = button(ui, tf!("Export {}", m.title), move || {
            score::save(&save_fs, &score)
        });
        let dots = Signal::new(m.line.to_vec());
        let mut row = w::wrap(ui)
            .gap(6.0)
            .child(line_art(ui, dots, 65.0, 32.0))
            .child(perform)
            .child(crate::settings::hide_when(forget, move || !open.get()))
            .child(crate::settings::hide_when(export, move || !open.get()));
        if m.origin != id {
            row = row.child(w::text(ui, tf!("Created by {}", name(book, &m.origin))));
        }
        if memory.outing.is_some() {
            let (f, key, trick) = (fs.clone(), id.to_owned(), m.clone());
            row = row.child(button(
                ui,
                tf!("Teach {} to the host", m.title),
                move || {
                    change(&f, |book| {
                        let Some((host, _)) = visit(book, &key, state::now()) else {
                            return;
                        };
                        let host = host.to_owned();
                        let who = name(book, &host);
                        let learned = book
                            .memories
                            .entry(host)
                            .or_default()
                            .repertoire
                            .learn(trick.clone());
                        book.memories.entry(key.clone()).or_default().note = match learned {
                            Ok(()) => tf!("{} learned {}.", who, trick.title),
                            Err(reason) => format!("{who}: {reason}"),
                        };
                    })
                },
            ));
        }
        area = area.child(row);
    }
    let (f, key) = (fs.clone(), id.to_owned());
    area.child(w::row(ui).child(button(
        ui,
        if memory.repertoire.quiet {
            t("Allow spontaneous moves")
        } else {
            t("Only perform when asked")
        },
        move || {
            change(&f, |b| {
                let r = &mut b.memories.entry(key.clone()).or_default().repertoire;
                r.quiet = !r.quiet;
            })
        },
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn motion(title: &str) -> Trick {
        Trick {
            title: title.into(),
            origin: "riffle".into(),
            line: trace(&[[0, 255], [255, 0]]).unwrap(),
            beat_ms: 2000,
        }
    }
    #[test]
    fn trace_preserves_the_path_despite_pointer_event_density() {
        assert!(trace(&[]).is_none());
        assert!(trace(&[[2, 2]; 3]).is_none());
        let sparse = trace(&[[0, 0], [240, 0], [240, 240]]).unwrap();
        let dense = trace(&[[0, 0], [0, 0], [20, 0], [240, 0], [240, 240], [240, 240]]).unwrap();
        assert_eq!(dense, sparse);
        assert_eq!(dense[0], [0, 0]);
        assert_eq!(dense[31], [240, 240]);
    }

    #[test]
    fn cues_rest_autonomy_and_capacity_survive_a_round_trip() {
        let mut r = Repertoire::default();
        r.learn(motion("Ripple")).unwrap();
        assert!(r.learn(motion("ripple")).is_err());
        r.cue = Some(("Ripple".into(), 1000));
        r.quiet = true;
        assert_eq!(
            r.playback("riffle", 1000, Pose::Play).unwrap().1,
            [0.0, 1.0]
        );
        let middle = r.playback("riffle", 2000, Pose::Play).unwrap().1;
        assert!((middle[0] - 0.5).abs() < 0.01);
        assert!(r.playback("riffle", 2000, Pose::Sleep).is_none());
        assert!(r.playback("riffle", 5000, Pose::Idle).is_none());
        for i in 1..LIMIT {
            r.learn(motion(&format!("Variation {i}"))).unwrap();
        }
        assert!(r.learn(motion("Extra")).is_err());
        let mut restored: Repertoire =
            serde_json::from_slice(&serde_json::to_vec(&r).unwrap()).unwrap();
        assert_eq!(restored.moves[0].origin, "riffle");
        restored.quiet = false;
        assert!((90000..179000)
            .step_by(100)
            .any(|t| restored.playback("riffle", t, Pose::Idle).is_some()));
    }
}
