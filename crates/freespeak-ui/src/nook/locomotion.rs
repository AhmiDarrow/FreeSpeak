//! Distance drives the feet. A change of heading plays a finite pivot before
//! translation resumes. Mirroring the same atlas keeps the pivot reversible.
use super::{Pose, Resident};
use remedy_ui::{
    core::{CornerRadii, Rect},
    paint::{Affine, Blend, Image, Item, Sampling},
    widgets, El, PaintCx, Ui,
};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Rest(Pose),
    Board(super::partner::Beat),
    Walk,
    Turn,
    React(super::attention::Cue),
    Touch(super::interaction::Touch),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Cel {
    index: usize,
    left: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct Drawing {
    old: Cel,
    new: Cel,
    mix: f32,
    between: f32,
}

pub(super) struct Player {
    art: &'static Resident,
    drawing: Rc<Cell<Drawing>>,
    view: El,
    action: Action,
    left: bool,
    pivot: f32,
    steps: f32,
    rest: f32,
    departing: bool,
}

impl Player {
    pub fn new(
        ui: &Ui,
        art: &'static Resident,
        side: f32,
        app: Option<remedy_ui::App>,
    ) -> Option<Self> {
        let cell = (side * ui.scale()).ceil().clamp(1.0, 128.0) as u32;
        let decode = move || {
            remedy_ui::image::decode_for_box(art.motion, Some((8 * cell, 9 * cell)), false)
                .ok()
                .map(|d| d.image)
        };
        let pixels = Rc::new(std::cell::OnceCell::<Image>::new());
        let cached = pixels.clone();
        // The small, already bundled portrait covers the first visit while the full
        // sheet decodes. Release it as soon as the worker publishes the sheet.
        let portrait = Rc::new(std::cell::RefCell::new(if app.is_some() {
            remedy_ui::image::decode_for_box(art.thumb, Some((cell, cell)), false)
                .ok()
                .map(|d| d.image)
        } else {
            None
        }));
        let loading = portrait.clone();
        let cel = Cel {
            index: 32,
            left: false,
        };
        let drawing = Rc::new(Cell::new(Drawing {
            old: cel,
            new: cel,
            mix: 1.0,
            between: 0.0,
        }));
        let displayed = drawing.clone();
        let sampling = if matches!(art.id, "bonus" | "cinder") {
            Sampling::Nearest
        } else {
            Sampling::Linear
        };
        let view = widgets::canvas(ui, move |cx| {
            let Some(atlas) = cached.get() else {
                if let Some(image) = loading.borrow().as_ref() {
                    cx.list.push(Item::Image {
                        image: image.clone(),
                        rect: Rect::new(0.0, 0.0, cx.size.width, cx.size.height),
                        radii: CornerRadii::ZERO,
                        sampling,
                    });
                }
                return;
            };
            let frame = displayed.get();
            let blend = frame.mix * frame.mix * (3. - 2. * frame.mix);
            if frame.mix < 1.0 {
                paint(cx, atlas, frame.old, 1.0 - blend, sampling);
            }
            if frame.mix >= 1.0 && frame.between > 0.0 {
                paint(cx, atlas, frame.new, 1.0 - frame.between, sampling);
                paint(
                    cx,
                    atlas,
                    Cel {
                        index: frame.new.index + 1,
                        ..frame.new
                    },
                    frame.between,
                    sampling,
                );
            } else {
                paint(cx, atlas, frame.new, blend, sampling);
            }
        })
        .width(side)
        .height(side)
        .pass_through();
        if let Some(app) = app {
            let alive = Rc::downgrade(&pixels);
            let ready = view.clone();
            let job = app.background(decode, move |image| {
                if let (Some(slot), Some(image)) = (alive.upgrade(), image) {
                    let _ = slot.set(image);
                    portrait.borrow_mut().take();
                    ready.repaint();
                }
            });
            let _ = view.clone().on_removed(move || job.cancel());
        } else {
            let _ = pixels.set(decode()?);
        }
        Some(Self {
            art,
            drawing,
            view,
            action: Action::Rest(Pose::Idle),
            left: false,
            pivot: 0.0,
            steps: 0.0,
            rest: 0.0,
            departing: false,
        })
    }

    pub fn view(&self) -> El {
        self.view.clone()
    }

    /// Dead band around vertical travel prevents chatter at the apex of an arc.
    pub fn steer(&mut self, heading: (f32, f32), dt: f32, awake: bool) -> bool {
        let (x, y) = heading;
        if !awake {
            return false;
        }
        if self.pivot == 0.0 && x.abs() > 0.14 * x.hypot(y) && (x < 0.0) != self.left {
            self.pivot = f32::EPSILON;
        }
        if self.pivot == 0.0 {
            return false;
        }
        self.pivot = (self.pivot + dt / self.art.turn_secs).min(1.0);
        let index = 16 + (self.pivot * 15.0).round() as usize;
        self.show(
            Action::Turn,
            Cel {
                index,
                left: self.left,
            },
            dt,
        );
        if self.pivot >= 1.0 {
            self.left = !self.left;
            self.pivot = 0.0;
            self.steps = 0.0;
            self.departing = true;
        }
        true
    }

    pub fn travel(&mut self, distance: f32, dt: f32, pose: Pose) {
        let stepping = distance > dt * 1.8;
        if stepping || pose == Pose::Sleep {
            self.departing = false;
        }
        let (action, index) = if (stepping || self.departing) && pose != Pose::Sleep {
            self.steps = (self.steps + distance / self.art.stride).fract();
            (Action::Walk, (self.steps * 16.0) as usize)
        } else {
            self.rest = (self.rest + dt * (5.5 / self.art.linger)) % 8.0;
            let first = match pose {
                Pose::Idle => 32,
                Pose::Play => 40,
                Pose::Sleep => 48,
            };
            (Action::Rest(pose), first + self.rest as usize)
        };
        self.show(
            action,
            Cel {
                index,
                left: self.left,
            },
            dt,
        );
    }

    pub fn react(&mut self, cue: super::attention::Cue, frame: f32, dt: f32) {
        self.departing = false;
        let row = match cue {
            super::attention::Cue::Join => 56,
            super::attention::Cue::Speech => 64,
        };
        self.gesture(Action::React(cue), row, frame, dt);
    }

    pub fn touch(&mut self, kind: super::interaction::Touch, progress: f32, dt: f32) {
        use super::interaction::{stroke, Touch};
        let (row, frame) = match kind {
            Touch::Call => (56, 7. * super::interaction::ease(progress)),
            Touch::Pet => (64, stroke(self.art.id, progress)),
            Touch::Play => (40, 7. * progress),
        };
        self.gesture(Action::Touch(kind), row, frame, dt);
    }

    pub fn wait_at_piece(&mut self, dt: f32) {
        self.departing = false;
        self.show(
            Action::Rest(Pose::Idle),
            Cel {
                index: 32,
                left: self.left,
            },
            dt,
        );
    }

    pub fn board_pose(&mut self, pose: super::partner::Pose, dt: f32) {
        use super::partner::Beat;
        if let Some(left) = pose.face_left {
            self.left = left;
            self.pivot = 0.;
        }
        let row = match pose.beat {
            Beat::Notice => 64,
            Beat::Turn => 40,
            Beat::Win => 56,
        };
        self.gesture(Action::Board(pose.beat), row, pose.frame.clamp(0., 7.), dt);
    }

    fn gesture(&mut self, action: Action, row: usize, frame: f32, dt: f32) {
        self.departing = false;
        self.show(
            action,
            Cel {
                index: row + frame.floor() as usize,
                left: self.left,
            },
            dt,
        );
        let mut drawing = self.drawing.get();
        let fraction = (frame.fract() * 16.0).round() / 16.0;
        if drawing.between != fraction {
            drawing.between = fraction;
            self.drawing.set(drawing);
            self.view.repaint();
        }
    }

    fn show(&mut self, action: Action, cel: Cel, dt: f32) {
        let mut d = self.drawing.get();
        if self.action != action {
            d.old = if d.mix >= 0.5 { d.new } else { d.old };
            d.mix = 0.0;
            self.action = action;
        }
        if !matches!(
            action,
            Action::React(_) | Action::Touch(_) | Action::Board(_)
        ) {
            d.between = 0.0;
        }
        d.new = cel;
        d.mix = (d.mix
            + dt / if action == Action::Rest(Pose::Sleep) {
                0.48
            } else {
                0.16
            })
        .min(1.0);
        if self.drawing.replace(d) != d {
            self.view.repaint();
        }
    }
}

fn paint(cx: &mut PaintCx<'_>, image: &Image, cel: Cel, opacity: f32, sampling: Sampling) {
    if opacity <= 0.0 {
        return;
    }
    let (w, h) = (cx.size.width, cx.size.height);
    if opacity < 1.0 {
        cx.list.push(Item::PushLayer {
            opacity,
            blend: Blend::Normal,
        });
    }
    cx.list
        .push_clip(Rect::new(0.0, 0.0, w, h), CornerRadii::ZERO);
    if cel.left {
        cx.list
            .push(Item::PushTransform(Affine([-1.0, 0.0, 0.0, 1.0, w, 0.0])));
    }
    let x = -(cel.index as i32 % 8) as f32 * w;
    let y = -(cel.index as i32 / 8) as f32 * h;
    cx.list.push(Item::Image {
        image: image.clone(),
        rect: Rect::new(x, y, x + w * 8.0, y + h * 9.0),
        radii: CornerRadii::ZERO,
        sampling,
    });
    if cel.left {
        cx.list.push(Item::PopTransform);
    }
    cx.list.pop_clip();
    if opacity < 1.0 {
        cx.list.push(Item::PopLayer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nook::RESIDENTS;

    #[test]
    fn one_x_hub_only_keeps_a_display_sized_sheet() {
        let decoded =
            remedy_ui::image::decode_for_box(RESIDENTS[0].motion, Some((512, 576)), false).unwrap();
        assert_eq!((decoded.image.width, decoded.image.height), (512, 576));
        assert_eq!(decoded.image.pixels.len(), 1_179_648);
    }

    #[test]
    fn every_resident_plants_its_feet_to_turn_and_steps_by_distance() {
        let ui = Ui::new(
            remedy_ui::style::Theme::dark_forest(),
            remedy_ui::style::StyleSheet::new(),
            remedy_ui::text::FontCollection::new(),
        );
        for r in &RESIDENTS {
            let mut p = Player::new(&ui, r, 54.0, None).unwrap();
            assert!(!p.steer((-0.01, 1.0), 1.0 / 60.0, true));
            assert!(p.steer((-1.0, 0.0), 1.0 / 60.0, true));
            let paused = p.pivot;
            assert!(!p.steer((-1.0, 0.0), 0.1, false));
            assert_eq!(p.pivot, paused);
            let mut frames = 0;
            while p.steer((-1.0, 0.0), 1.0 / 60.0, true) {
                frames += 1;
                assert!(frames < 90);
            }
            assert!(p.left && frames > 15);
            assert_eq!(p.drawing.get().new.index, 31);
            p.travel(r.stride / 4.0, 0.016, Pose::Idle);
            assert!(p.drawing.get().new.left);
            assert_eq!(p.drawing.get().new.index, 4);
            p.travel(r.stride * 0.25, 0.016, Pose::Sleep);
            assert!(p.drawing.get().new.index >= 48);
            assert_eq!(p.steps, 0.25);
        }
    }
}
