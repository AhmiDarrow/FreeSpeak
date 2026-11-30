//! A score drives the existing resident atlas and the point where its feet meet the board.
use super::interaction::ease;
use remedy_ui::{core::Point, El};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Beat {
    Notice,
    Turn,
    Win,
}

#[derive(Clone, Copy)]
struct Gesture {
    // Four poses in the resident's eight-cel gesture row, and the offset at each pose.
    frames: [u8; 4],
    reach: (i8, i8),
    repeat: u8,
}
const fn g(frames: [u8; 4], x: i8, y: i8, repeat: u8) -> Gesture {
    Gesture {
        frames,
        reach: (x, y),
        repeat,
    }
}
fn score(id: &str) -> [Gesture; 3] {
    // Listen, perform the move, celebrate. Feet return to the piece after each phrase.
    match id {
        "echo" => [
            g([0, 4, 2, 0], 2, -2, 2),
            g([0, 6, 1, 0], 4, -3, 2),
            g([0, 7, 2, 0], 3, -6, 3),
        ],
        "parcel" => [
            g([1, 6, 3, 0], -4, -2, 1),
            g([0, 3, 7, 1], 9, -7, 1),
            g([1, 5, 7, 0], 8, -8, 2),
        ],
        "wick" => [
            g([0, 2, 5, 1], -3, 1, 1),
            g([1, 7, 4, 0], 5, -2, 2),
            g([0, 5, 3, 0], 7, -3, 2),
        ],
        "smudge" => [
            g([0, 6, 2, 1], 3, 2, 1),
            g([1, 4, 7, 0], 7, 3, 2),
            g([0, 7, 1, 0], -5, -6, 2),
        ],
        "fader" => [
            g([0, 3, 1, 0], 0, 2, 2),
            g([0, 5, 2, 1], 3, 3, 3),
            g([1, 6, 4, 0], 5, -3, 3),
        ],
        "bonus" => [
            g([0, 7, 5, 0], -4, -1, 1),
            g([0, 7, 1, 0], 9, -2, 1),
            g([0, 6, 1, 0], 6, -8, 3),
        ],
        "stub" => [
            g([1, 3, 5, 1], 2, -1, 1),
            g([0, 6, 6, 1], 2, 4, 1),
            g([1, 7, 4, 1], 3, -4, 2),
        ],
        "dewey" => [
            g([0, 1, 4, 0], 4, 0, 1),
            g([0, 2, 6, 1], 6, -3, 1),
            g([0, 4, 7, 1], 3, -5, 1),
        ],
        "lyra" => [
            g([0, 3, 6, 0], -2, 2, 1),
            g([0, 7, 3, 1], 4, -9, 1),
            g([1, 7, 2, 0], 5, -10, 2),
        ],
        "hertz" => [
            g([1, 5, 2, 0], -3, -2, 2),
            g([0, 4, 6, 0], 6, -4, 2),
            g([0, 7, 5, 1], 7, -6, 2),
        ],
        "cinder" => [
            g([0, 4, 5, 0], 3, 1, 1),
            g([1, 6, 2, 0], 5, 2, 2),
            g([1, 5, 2, 0], 4, -5, 3),
        ],
        "riffle" => [
            g([0, 2, 5, 0], -3, 2, 1),
            g([0, 3, 7, 0], 7, -5, 1),
            g([0, 6, 7, 0], 6, -7, 2),
        ],
        "purl" => [
            g([0, 1, 5, 1], -2, 1, 1),
            g([1, 6, 4, 0], 7, -1, 1),
            g([0, 7, 7, 1], 2, -7, 1),
        ],
        _ => [
            g([0, 3, 2, 0], 2, 0, 1),
            g([0, 6, 3, 0], 4, -3, 1),
            g([0, 7, 2, 0], 3, -5, 2),
        ],
    }
}

#[derive(Clone, Copy)]
pub(super) struct Pose {
    pub beat: Beat,
    pub frame: f32,
    pub face_left: Option<bool>,
    offset: (f32, f32),
}
fn pose(id: &str, beat: Beat, t: f32, setback: bool) -> Pose {
    let gesture = score(id)[beat as usize];
    let cycles = t.clamp(0., 1.) * f32::from(gesture.repeat);
    let u = if t >= 1. { 1. } else { cycles.fract() };
    let phase = u * 3.;
    let i = (phase as usize).min(2);
    let a = f32::from(gesture.frames[i]);
    let b = f32::from(gesture.frames[i + 1]);
    let frame = a + (b - a) * ease(phase - i as f32);
    let lift = (u * std::f32::consts::PI).sin().powi(2);
    let lean = if setback && beat == Beat::Notice {
        -1.
    } else {
        1.
    };
    Pose {
        beat,
        frame: if setback && beat == Beat::Notice {
            7. - frame
        } else {
            frame
        },
        face_left: None,
        offset: (
            f32::from(gesture.reach.0) * lift * lean,
            f32::from(gesture.reach.1) * lift * lean,
        ),
    }
}

#[derive(Default)]
pub(super) struct Partner {
    anchor: Option<El>,
    pub point: Point,
    from: Point,
    to: Point,
    elapsed: f32,
    beat: Option<Beat>,
    setback: bool,
    won: bool,
    // Publish the latest board at contact. Repeated input replaces the pending move.
    contact: Option<Box<dyn FnOnce()>>,
    landed: bool,
}
impl Partner {
    pub fn mount(&mut self, anchor: El, at: Point) {
        *self = Self {
            anchor: Some(anchor),
            point: at,
            from: at,
            to: at,
            ..Self::default()
        };
    }
    pub fn winning(&self) -> bool {
        self.won
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn take_landing(&mut self) -> Option<Box<dyn FnOnce()>> {
        if std::mem::take(&mut self.landed) {
            self.contact.take()
        } else {
            None
        }
    }
    pub fn position(&self) -> Option<Point> {
        let bounds = self.anchor.as_ref()?.bounds()?;
        Some(Point::new(
            bounds.min.x + self.point.x,
            bounds.min.y + self.point.y,
        ))
    }
    pub fn play(
        &mut self,
        to: Point,
        setback: bool,
        won: bool,
        still: bool,
        contact: impl FnOnce() + 'static,
    ) {
        self.from = self.point;
        self.to = to;
        self.elapsed = 0.;
        self.setback = setback;
        self.landed = false;
        if still {
            self.point = to;
            contact();
            return;
        }
        self.won = won;
        self.beat = Some(Beat::Notice);
        self.contact = Some(Box::new(contact));
    }
    // Return the last victory pose for one tick before handing the actor back to its walk.
    pub fn tick(&mut self, id: &str, pace: f32, dt: f32) -> (Option<Pose>, bool) {
        let Some(beat) = self.beat else {
            return (None, false);
        };
        let duration = match beat {
            Beat::Notice => 0.28,
            Beat::Turn => 0.62,
            Beat::Win => 0.92,
        } / pace;
        self.elapsed += dt;
        let t = (self.elapsed / duration).min(1.);
        let mut base = pose(id, beat, t, self.setback);
        let dx = self.to.x - self.from.x;
        if beat == Beat::Turn && dx.abs() > 3. {
            base.face_left = Some(dx < 0.);
        }
        let progress = match beat {
            Beat::Notice => 0.,
            Beat::Turn => ease((t / 0.68).min(1.)),
            Beat::Win => 1.,
        };
        self.point = Point::new(
            self.from.x + (self.to.x - self.from.x) * progress + base.offset.0,
            self.from.y + (self.to.y - self.from.y) * progress + base.offset.1,
        );
        if beat == Beat::Turn && t >= 0.68 && self.contact.is_some() {
            self.landed = true;
        }
        let finished = t == 1. && beat == Beat::Win;
        if t == 1. {
            self.elapsed -= duration;
            self.beat = match beat {
                Beat::Notice => Some(Beat::Turn),
                Beat::Turn if self.won => Some(Beat::Win),
                _ => None,
            };
            if finished {
                self.won = false;
            }
        }
        (Some(base), finished)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, collections::HashSet, rc::Rc};

    #[test]
    fn every_resident_has_three_distinct_bounded_performances() {
        for beat in [Beat::Notice, Beat::Turn, Beat::Win] {
            let mut scores = HashSet::new();
            for r in &super::super::RESIDENTS {
                let samples: Vec<_> = (0..=24)
                    .map(|n| {
                        let p = pose(r.id, beat, n as f32 / 24., false);
                        assert!((0. ..=7.).contains(&p.frame));
                        (
                            p.frame.to_bits(),
                            p.offset.0.to_bits(),
                            p.offset.1.to_bits(),
                        )
                    })
                    .collect();
                assert!(scores.insert(samples), "{} {beat:?}", r.name);
            }
        }
    }

    #[test]
    fn the_latest_move_lands_once_before_celebration_and_returns_to_its_piece() {
        let landed = Rc::new(Cell::new(0u8));
        let mut p = Partner::default();
        p.play(Point::new(10., 10.), true, false, false, || {
            panic!("replaced move")
        });
        let hit = landed.clone();
        let target = Point::new(70., 16.);
        p.play(target, false, true, false, move || hit.set(hit.get() + 1));
        let mut beats = Vec::new();
        let mut finished = false;
        for _ in 0..180 {
            let (pose, done) = p.tick("riffle", 1., 1. / 60.);
            if let Some(publish) = p.take_landing() {
                publish();
            }
            if let Some(pose) = pose {
                if beats.last() != Some(&pose.beat) {
                    beats.push(pose.beat);
                }
                if pose.beat == Beat::Win {
                    assert_eq!(landed.get(), 1);
                }
            }
            if done {
                finished = true;
                break;
            }
        }
        assert_eq!(beats, [Beat::Notice, Beat::Turn, Beat::Win]);
        assert!(finished && !p.winning());
        assert!((p.point.x - target.x).abs() < 0.001 && (p.point.y - target.y).abs() < 0.001);
        assert!(p.tick("riffle", 1., 0.1).0.is_none());
        p.play(Point::ZERO, false, true, true, || {});
        assert_eq!(p.point, Point::ZERO);
        p.play(target, false, false, false, || panic!("cancelled move"));
        p.reset();
        assert!(p.tick("riffle", 1., 0.1).0.is_none());
    }
}
