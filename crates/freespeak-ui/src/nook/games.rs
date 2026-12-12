//! Small, repeatable games. Every challenge also works without a timer or pointer.
use super::{button, change, Fs, Memory};
use crate::{lang::t, tf, tk};
use remedy_ui::{
    core::Point,
    input::PointerPhase,
    paint::{Brush, Path, Stroke},
    reactive::Signal,
    widgets as w, El, Ui,
};

pub(super) fn finish(fs: &Fs, id: &str, note: String) {
    change(fs, |b| {
        let m = b.memories.entry(id.into()).or_insert_with(Memory::default);
        m.games = m.games.saturating_add(1);
        m.play(super::state::now());
        m.note = note;
    });
}

fn rhythm(ui: &Ui, fs: &Fs, id: &str, seed: u64) -> El {
    let pads = match id {
        "wick" => [tk!("Low bell"), tk!("Middle bell"), tk!("High bell")],
        "fader" => [tk!("Bass"), tk!("Clap"), tk!("Hat")],
        _ => [tk!("Tap"), tk!("Clap"), tk!("Knock")],
    };
    let first = (seed % 3) as usize;
    let pattern = [
        first,
        (first + 1 + (seed / 3 % 2) as usize) % 3,
        (first + 2) % 3,
    ];
    let sequence = pattern.map(|i| t(pads[i])).join("  ·  ");
    let progress = Signal::new(None::<usize>);
    let hint = Signal::new(sequence.clone());
    let cue = sequence.clone();
    let start = button(ui, t("Cover the pattern"), move || {
        progress.set(Some(0));
        hint.set(t("Your turn. Play the three sounds in order.").into());
    });
    let mut controls = w::wrap(ui).gap(6.0).child(start);
    for (i, pad) in pads.into_iter().enumerate() {
        let (f, key, cue) = (fs.clone(), id.to_owned(), cue.clone());
        controls = controls.child(button(ui, t(pad), move || {
            f.with(|m| {
                if !m.smoke {
                    crate::sounds::nook_note(&m.settings, [261.6, 329.6, 392.0][i]);
                }
            });
            let Some(step) = progress.get_untracked().ok().flatten() else {
                return;
            };
            if pattern[step] != i {
                progress.set(None);
                hint.set(tf!("Try again · {}", cue));
            } else if step == 2 {
                finish(&f, &key, tf!("A perfect duet! {}", cue));
            } else {
                progress.set(Some(step + 1));
                hint.set(tf!("{} of 3 beats played", step + 1));
            }
        }));
    }
    w::column(ui)
        .gap(6.0)
        .child(w::text(ui, move || hint.get()))
        .child(controls)
}

fn sketch(ui: &Ui, fs: &Fs) -> El {
    let points = Signal::new(Vec::<Point>::new());
    let drawing = Signal::new(false);
    let ink = ui.theme().colors.accent;
    let paper = ui.theme().colors.panel;
    let pad = w::canvas(ui, move |cx| {
        cx.list.fill_rect(
            remedy_ui::core::Rect::from_origin_size(Point::ZERO, cx.size),
            Brush::Solid(paper),
        );
        let pts = points.get();
        if let Some(first) = pts.first() {
            let mut path = Path::new();
            path.move_to(*first);
            for &p in &pts[1..] {
                path.line_to(p);
            }
            cx.list.push(remedy_ui::paint::Item::StrokePath {
                path,
                brush: Brush::Solid(ink),
                stroke: Stroke::new(3.0),
            });
        }
    })
    .width(212.0)
    .height(66.0);
    let copy = pad.clone();
    let pad = pad.on_pointer(move |ev| {
        let Some(bounds) = copy.bounds() else {
            return false;
        };
        let p = Point::new(
            (ev.position.x - bounds.min.x).clamp(0.0, bounds.width()),
            (ev.position.y - bounds.min.y).clamp(0.0, bounds.height()),
        );
        match ev.phase {
            PointerPhase::Down => {
                points.set(vec![p]);
                drawing.set(true);
            }
            PointerPhase::Move if drawing.get_untracked().unwrap_or(false) => {
                points.update(|v| {
                    if v.len() < 512 {
                        v.push(p);
                    }
                });
            }
            PointerPhase::Up | PointerPhase::Cancel => drawing.set(false),
            _ => return false,
        }
        copy.repaint();
        true
    });
    let f = fs.clone();
    let finish_drawing = button(ui, t("Let Smudge finish"), move || {
        let pts = points.get_untracked().unwrap_or_default();
        let (Some(a), Some(b)) = (pts.first(), pts.last()) else {
            return;
        };
        let closed = pts.len() > 4 && (a.x - b.x).hypot(a.y - b.y) < 20.0;
        finish(
            &f,
            "smudge",
            if closed {
                t("Smudge gives your loop two wheels and a tiny bicycle bell.")
            } else {
                t("Smudge gives your line six legs and a pair of antennae.")
            }
            .into(),
        );
    });
    let loop_button = button(ui, t("Sketch a loop"), move || {
        points.set(
            (0..=24)
                .map(|i| {
                    let angle = i as f32 * std::f32::consts::TAU / 24.0;
                    Point::new(100.0 + 36.0 * angle.cos(), 33.0 + 22.0 * angle.sin())
                })
                .collect(),
        )
    });
    w::column(ui).gap(4.0).child(pad).child(
        w::wrap(ui)
            .gap(6.0)
            .child(loop_button)
            .child(finish_drawing),
    )
}

pub(super) fn workbench(ui: &Ui, fs: &Fs, id: &str, rounds: u64) -> El {
    let games = fs
        .nook
        .book
        .borrow()
        .memories
        .get(id)
        .map_or(0, |m| m.games);
    let seed = rounds.wrapping_add(u64::from(games));
    if matches!(id, "echo" | "wick" | "fader") {
        return rhythm(ui, fs, id, seed);
    }
    if id == "smudge" {
        return sketch(ui, fs);
    }
    let (axis, verb, goal) = match id {
        "parcel" => (t("Wing angle"), t("Launch plane"), t("land on the mailbox")),
        "bonus" => (t("Flipper power"), t("Flip token"), t("bank the token")),
        "stub" => (t("Track switch"), t("Depart"), t("reach the platform")),
        "dewey" => (t("Mist height"), t("Spray"), t("join the two droplets")),
        "lyra" => (t("Star height"), t("Leap"), t("catch the star")),
        "hertz" => (t("Tuning dial"), t("Tune in"), t("find the station")),
        "cinder" => (t("Heat"), t("Turn the stick"), t("toast both sides")),
        "riffle" => (t("Launch angle"), t("Skip"), t("reach the far ripple")),
        "purl" => (t("Shield angle"), t("Advance"), t("cross the drawbridge")),
        _ => (t("Throw strength"), t("Toss"), t("land beside the toy")),
    };
    let target = (seed.wrapping_mul(17).wrapping_add(id.len() as u64 * 7) % 75 + 12) as i32;
    let value = Signal::new(50.0);
    let hint = Signal::new(tf!("{} · aim for {} to {}.", axis, target, goal));
    let slider = w::slider(ui, axis, value, 0.0, 100.0, 1.0).width(168.0);
    let (f, key) = (fs.clone(), id.to_owned());
    let roll = button(ui, verb, move || {
        let offset = value.get_untracked().unwrap_or(50.0) as i32 - target;
        if offset.abs() <= 5 {
            let who = super::name(&f.nook.book.borrow(), &key);
            finish(
                &f,
                &key,
                tf!("Right on target! You helped {} {}.", who, goal),
            );
        } else {
            hint.set(tf!("{} · aim for {}.",
                if offset < 0 {
                    t("A little higher")
                } else {
                    t("A little lower")
                },
                target
            ));
        }
    });
    w::column(ui)
        .gap(4.0)
        .child(w::text(ui, move || hint.get()).variant("muted"))
        .child(w::wrap(ui).gap(8.0).child(slider).child(roll))
}
