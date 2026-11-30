use crate::model::HubActivity;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Cue {
    Join,
    Speech,
}

#[derive(Clone, Copy)]
pub(super) struct Response {
    pub gesture: Option<(Cue, f32)>,
    pub pace: f32,
}

pub(super) struct Attention {
    seen: HubActivity,
    active: Option<(Cue, f32)>,
    next: [Option<Instant>; 2],
}

impl Attention {
    pub fn new(seen: HubActivity) -> Self {
        Self {
            seen,
            active: None,
            next: [None; 2],
        }
    }

    pub fn step(
        &mut self,
        events: HubActivity,
        now: Instant,
        dt: f32,
        awake: bool,
        linger: f32,
        turn: f32,
    ) -> Response {
        let fresh = |event: Option<Instant>, previous| {
            event != previous
                && event.is_some_and(|at| {
                    now.saturating_duration_since(at) < Duration::from_millis(750)
                })
        };
        let joined = fresh(events.joined, self.seen.joined);
        let spoke = fresh(events.speech, self.seen.speech);
        self.seen = events;
        if !awake {
            self.active = None;
        }
        let ready = |kind: Cue| self.next[kind as usize].is_none_or(|at| at <= now);
        let cue = if joined && ready(Cue::Join) {
            Some(Cue::Join)
        } else if spoke && ready(Cue::Speech) {
            Some(Cue::Speech)
        } else {
            None
        };
        if let Some(cue) = cue.filter(|_| awake && self.active.is_none()) {
            self.active = Some((cue, 0.0));
            self.next[cue as usize] = Some(now + Duration::from_secs_f32(4.5 + linger * 2.0));
        }
        if let Some((cue, elapsed)) = &mut self.active {
            *elapsed += dt;
            let gesture = if *cue == Cue::Join {
                0.92 + linger * 0.42
            } else {
                0.72 + linger * 0.51
            };
            let brake = 0.20 + turn * 0.18;
            let resume = 0.30 + linger * 0.34;
            let t = *elapsed;
            let smooth = |x: f32| {
                let x = x.clamp(0.0, 1.0);
                x * x * (3.0 - 2.0 * x)
            };
            if t < brake + gesture + resume {
                let pace = 1.0 - smooth(t / brake) + smooth((t - brake - gesture) / resume);
                let frame = 7.0 * smooth((t - brake * 0.45) / (gesture + brake * 0.55));
                return Response {
                    pace,
                    gesture: (t < brake + gesture).then_some((*cue, frame)),
                };
            }
            self.active = None;
        }
        Response {
            gesture: None,
            pace: 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notices_new_edges_once_and_resumes_continuously() {
        let start = Instant::now();
        let initial = HubActivity {
            joined: Some(start),
            speech: None,
        };
        let mut a = Attention::new(initial);
        assert!(a
            .step(initial, start, 0.02, true, 1.0, 0.5)
            .gesture
            .is_none());
        let mut events = initial;
        let mut worst = 0.0_f32;
        let mut speed = 1.0;
        let mut stopped = false;
        for n in 1..250 {
            let now = start + Duration::from_millis(n * 20);
            events.joined = Some(now);
            if n == 1 {
                events.speech = Some(now);
            }
            let r = a.step(events, now, 0.02, true, 1.0, 0.5);
            if n == 1 {
                assert_eq!(r.gesture.unwrap().0, Cue::Join);
            }
            assert!(r.gesture.is_none_or(|(kind, _)| kind == Cue::Join));
            worst = worst.max((speed - r.pace).abs());
            stopped |= r.pace == 0.0;
            speed = r.pace;
        }
        assert!(stopped && worst < 0.12 && speed == 1.0);
        let later = start + Duration::from_secs(9);
        events.speech = Some(later);
        assert!(a
            .step(events, later, 0.02, false, 1.0, 0.5)
            .gesture
            .is_none());
        assert!(a
            .step(events, later, 0.02, true, 1.0, 0.5)
            .gesture
            .is_none());
        events.speech = Some(later + Duration::from_secs(1));
        assert!(a
            .step(events, later + Duration::from_secs(3), 0.02, true, 1.0, 0.5)
            .gesture
            .is_none());
    }
}
