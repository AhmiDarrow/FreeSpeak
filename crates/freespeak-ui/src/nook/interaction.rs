use super::{resident, Fs};
use crate::{lang::t, tf, tk};
use remedy_ui::{
    core::{Insets, Point},
    reactive::{untrack, Signal},
    widgets as w, El, Ui,
};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Touch {
    Call,
    Pet,
    Play,
}

pub(super) struct Visitor {
    pub name: String,
    pub id: String,
    pub game_open: Signal<bool>,
    pub playing: Rc<std::cell::Cell<bool>>,
    pub partner: Rc<RefCell<super::partner::Partner>>,
    pub still: bool,
    pub end_game: Box<dyn Fn(bool)>,
    pub dismiss: Box<dyn Fn()>,
    pub act: Box<dyn Fn(Touch, Point)>,
}

pub(super) fn reply(id: &str, action: Touch) -> &'static str {
    if action == Touch::Play {
        return t(resident(id).map_or(tk!("Your companion joins in the game."), |r| r.response));
    }
    let (call, pet) = match id {
        "echo" => (
            t("Echo follows your voice, ears first."),
            t("Echo presses one ear into your palm, then offers the other."),
        ),
        "parcel" => (
            t("Parcel banks in for a delivery."),
            t("Parcel tucks its wings and lets the mailbag slip to one side."),
        ),
        "wick" => (
            t("Wick brings its lantern over."),
            t("Wick nestles against your wrist until the lantern stops swinging."),
        ),
        "smudge" => (
            t("Smudge curls toward you like a doodled comma."),
            t("Smudge leaves a tiny ink thumbprint on your hand."),
        ),
        "fader" => (
            t("Fader steps over on the downbeat."),
            t("Fader taps the beat of your strokes with one paw."),
        ),
        "bonus" => (
            t("Bonus shuffles over with a token."),
            t("Bonus raises its token for a high five."),
        ),
        "stub" => (
            t("Stub makes an unscheduled stop for you."),
            t("Stub tips its ticket wing for a scratch underneath."),
        ),
        "dewey" => (
            t("Dewey feels its way toward you."),
            t("Dewey folds its feelers, then slowly uncurls them around your finger."),
        ),
        "lyra" => (
            t("Lyra bounds over and plants its feet."),
            t("Lyra lowers its starry ears into your hand."),
        ),
        "hertz" => (
            t("Hertz tunes in and glides over."),
            t("Hertz tilts one antenna toward your fingertip."),
        ),
        "cinder" => (
            t("Cinder brings its toasting stick along."),
            t("Cinder leans into your palm, keeping the marshmallow upright."),
        ),
        "riffle" => (
            t("Riffle paddles over with a pebble."),
            t("Riffle rolls over and balances its pebble on its belly."),
        ),
        "purl" => (
            t("Purl marches over, shield at the ready."),
            t("Purl lowers its button shield for a pat on the head."),
        ),
        _ => (
            t("Your companion comes over."),
            t("Your companion settles into your hand."),
        ),
    };
    if action == Touch::Call {
        call
    } else {
        pet
    }
}

// Each resident has a different series of held and revisited poses for a stroke.
pub(super) fn stroke(id: &str, t: f32) -> f32 {
    let beats = match id {
        "echo" => [0, 4, 2, 6, 3, 0],
        "parcel" => [0, 6, 4, 4, 2, 0],
        "wick" => [0, 2, 5, 5, 4, 0],
        "smudge" => [0, 3, 7, 2, 5, 0],
        "fader" => [0, 3, 1, 3, 1, 0],
        "bonus" => [0, 7, 7, 1, 4, 0],
        "stub" => [0, 2, 2, 6, 6, 0],
        "dewey" => [0, 1, 3, 5, 7, 0],
        "lyra" => [0, 5, 7, 5, 2, 0],
        "hertz" => [0, 3, 6, 3, 6, 0],
        "cinder" => [0, 4, 4, 3, 5, 0],
        "riffle" => [0, 2, 6, 7, 4, 0],
        "purl" => [0, 1, 5, 5, 2, 0],
        _ => [0, 2, 4, 4, 2, 0],
    };
    let phase = t.clamp(0., 1.) * 5.;
    let i = (phase as usize).min(4);
    let k = ease(phase - i as f32);
    beats[i] as f32 + (beats[i + 1] as f32 - beats[i] as f32) * k
}

pub(super) fn ease(t: f32) -> f32 {
    t * t * t * (10. + t * (6. * t - 15.))
}

// The sprite stays out of hit testing. Observe only this workspace and only while
// its resident exists. A control underneath keeps its normal focus and event route.
pub(super) fn direct_taps(
    ui: &Ui,
    stage: &El,
    owner: El,
    sprite: El,
    act: impl Fn(Touch, Point) + 'static,
) -> El {
    use remedy_ui::{
        core::tree::Phase,
        input::{Buttons, PointerEvent, PointerPhase},
    };
    use std::{
        cell::Cell,
        time::{Duration, Instant},
    };
    let tree = ui.tree();
    let boundary = stage.id();
    let ui = ui.clone();
    let down = Cell::new(None::<(u32, Point, Instant)>);
    let last_pet = Cell::new(None::<Instant>);
    let handler = tree.on::<PointerEvent>(boundary, Phase::Capture, move |_, event| {
        let point = event.position;
        let moved = |from: Point| {
            let dx = point.x - from.x;
            let dy = point.y - from.y;
            dx * dx + dy * dy > 8. * 8.
        };
        match event.phase {
            PointerPhase::Down => {
                down.set(None);
                if event.buttons != Buttons::PRIMARY {
                    return;
                }
                let Some(bounds) = sprite.bounds() else {
                    return;
                };
                let bounds = bounds.translate(sprite.drawn_offset().0);
                let center = bounds.center();
                let radius = bounds.width().min(bounds.height()) * 0.5;
                if (point.x - center.x).powi(2) + (point.y - center.y).powi(2) > radius * radius {
                    return;
                }
                if free_background(&ui, point, boundary) {
                    down.set(Some((event.id, point, Instant::now())));
                }
            }
            PointerPhase::Move => {
                if down
                    .get()
                    .is_some_and(|(id, from, _)| id == event.id && moved(from))
                {
                    down.set(None);
                }
            }
            PointerPhase::Cancel => down.set(None),
            PointerPhase::Up => {
                let Some((id, from, began)) = down.take() else {
                    return;
                };
                if id != event.id
                    || moved(from)
                    || began.elapsed() > Duration::from_millis(750)
                    || !free_background(&ui, point, boundary)
                {
                    return;
                }
                // The resident may have taken a step between contact and release.
                let Some(bounds) = sprite.bounds() else {
                    return;
                };
                let now = Instant::now();
                let kind = if last_pet
                    .take()
                    .is_some_and(|at| now.duration_since(at) <= Duration::from_secs(2))
                {
                    Touch::Play
                } else {
                    last_pet.set(Some(now));
                    Touch::Pet
                };
                act(kind, bounds.translate(sprite.drawn_offset().0).min);
            }
        }
    });
    owner.on_removed(move || {
        if let Ok(handler) = handler {
            let _ = tree.off(boundary, handler);
        }
    })
}

fn free_background(ui: &Ui, point: Point, boundary: remedy_ui::core::tree::ElementId) -> bool {
    let mut target = ui.element_at(point);
    while let Some(el) = target {
        if el.id() == boundary {
            return true;
        }
        let Some(info) = el.info() else { return false };
        if info.clickable
            || info.pointer
            || info.field
            || info.focusable
            || info.inline_link
            || info.text.as_ref().is_some_and(|s| !s.is_empty())
            || info.semantics.as_ref().is_some_and(|s| {
                !s.actions().is_empty()
                    || matches!(
                        s.role(),
                        remedy_ui::a11y::Role::Toolbar | remedy_ui::a11y::Role::Menu
                    )
            })
        {
            return false;
        }
        target = el.parent();
    }
    false
}

pub(crate) fn rail(ui: &Ui, fs: &Fs) -> El {
    let active = fs.nook.visitor;
    let holder = w::column(ui);
    let out = holder.clone();
    let u = ui.clone();
    holder.bind(move || {
        let visitor = active.get();
        untrack(|| {
            out.clear();
            let Some(visitor) = visitor else { return };
            let anchor = u.el("mascot_interaction_anchor");
            let a = anchor.clone();
            let ui = u.clone();
            let popup: Rc<RefCell<Option<El>>> = Default::default();
            let showing = popup.clone();
            let label = tf!("Interact with {}", visitor.name);
            let b = w::button(&u, t("Pet"), move || {
                let previous = showing.borrow_mut().take();
                if let Some(old) = previous {
                    old.remove();
                    return;
                }
                let feedback = Signal::new(visitor.name.clone());
                let panel = w::column(&ui).width(224.).padding(Insets::all(8.)).gap(4.);
                let mut content = panel
                    .clone()
                    .child(w::text(&ui, move || feedback.get()))
                    .child(
                        w::text(&ui, t("Tap the roaming mascot to pet it. Tap again to play."))
                            .variant("muted"),
                    );
                for (action, title) in [
                    (Touch::Call, t("Call over")),
                    (Touch::Pet, t("Pet mascot")),
                    (Touch::Play, t("Play together")),
                ] {
                    let v = visitor.clone();
                    let panel = panel.clone();
                    content = content.child(w::button(&ui, title, move || {
                        if let Some(rect) = panel.bounds() {
                            (v.act)(action, Point::new(rect.max.x + 8., rect.min.y));
                            feedback.set(reply(&v.id, action).to_owned());
                        }
                    }));
                }
                let v = visitor.clone();
                let close_menu = showing.clone();
                let launch = tf!("Start game · {}", super::hub_games::title(&v.id));
                content = content.child(w::button(&ui, launch, move || {
                    let old = close_menu.borrow_mut().take();
                    if let Some(menu) = old {
                        menu.remove();
                    }
                    if !v.game_open.get_untracked().unwrap_or(false) {
                        v.playing.set(true);
                        v.game_open.set(true);
                        (v.act)(Touch::Play, Point::ZERO);
                    }
                }));
                let open = showing.clone();
                let v = visitor.clone();
                let pop = w::popover(&ui, &a, content).on_removed(move || {
                    open.borrow_mut().take();
                    (v.dismiss)();
                    feedback.dispose();
                });
                *showing.borrow_mut() = Some(pop);
            })
            .width(44.)
            .semantics(
                remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Button)
                    .label(label.clone())
                    .action(remedy_ui::a11y::Action::Click),
            );
            w::tooltip(&b, move || label.clone());
            let anchor = anchor.child(b).on_removed(move || {
                let old = popup.borrow_mut().take();
                if let Some(old) = old {
                    old.remove();
                }
            });
            let _ = out.clone().child(anchor);
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_resident_has_its_own_stroke_and_three_replies() {
        use std::collections::HashSet;
        let mut strokes = HashSet::new();
        let mut replies = HashSet::new();
        for r in &super::super::RESIDENTS {
            let frames: Vec<_> = (0..=20)
                .map(|n| stroke(r.id, n as f32 / 20.).to_bits())
                .collect();
            assert!(strokes.insert(frames), "{}", r.name);
            for kind in [Touch::Call, Touch::Pet, Touch::Play] {
                assert!(replies.insert(reply(r.id, kind)), "{}", r.name);
            }
        }
    }
}
