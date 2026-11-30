//! Keep the outgoing clip on screen while the next pose loads and fades in.
use super::Pose;
use remedy_ui::{
    layout::Position,
    style::StylePatch,
    viz::{Clock, Moved, Ticker},
    El,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

struct Layer {
    id: String,
    pose: Pose,
    el: El,
    alpha: f32,
    start: f32,
}

#[derive(Default)]
pub(super) struct Portraits {
    layers: Rc<RefCell<Vec<Layer>>>,
    generation: Rc<Cell<u64>>,
    still: bool,
}

impl Portraits {
    pub fn show(
        &mut self,
        holder: &El,
        id: &str,
        pose: Pose,
        still: bool,
        make: impl FnOnce() -> El,
    ) {
        let mut layers = self.layers.borrow_mut();
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        if still || self.still {
            holder.clear();
            layers.clear();
        }
        self.still = still;
        for layer in layers.iter_mut() {
            layer.start = layer.alpha;
        }
        let next = layers
            .iter()
            .position(|l| l.id == id && l.pose == pose)
            .unwrap_or_else(|| {
                let alpha = if layers.is_empty() { 1.0 } else { 0.0 };
                let el = make()
                    .layout(|l| l.position = Position::Absolute)
                    .style(StylePatch::new().opacity(alpha));
                let _ = holder.clone().child(el.clone());
                layers.push(Layer {
                    id: id.to_owned(),
                    pose,
                    el,
                    alpha,
                    start: alpha,
                });
                layers.len() - 1
            });
        if layers.len() == 1 {
            return;
        }
        drop(layers);
        let (layers, token) = (self.layers.clone(), self.generation.clone());
        let mut elapsed = 0.0_f32;
        let duration = if pose == Pose::Sleep { 0.56 } else { 0.36 };
        let timer = Ticker::new(holder, Clock::system(), move |dt| {
            if token.get() != generation {
                return Moved::default();
            }
            elapsed += dt.as_secs_f32().min(0.08);
            let t = ((elapsed - 0.10) / duration).clamp(0.0, 1.0);
            let mix = t * t * (3.0 - 2.0 * t);
            let mut layers = layers.borrow_mut();
            for (i, layer) in layers.iter_mut().enumerate() {
                let target = if i == next { 1.0 } else { 0.0 };
                layer.alpha = layer.start + (target - layer.start) * mix;
                let _ = layer
                    .el
                    .clone()
                    .style(StylePatch::new().opacity(layer.alpha));
            }
            if t >= 1.0 {
                let keep = layers.remove(next);
                for old in layers.drain(..) {
                    old.el.remove();
                }
                layers.push(keep);
            }
            Moved {
                changed: false,
                pending: t < 1.0,
            }
        });
        timer.kick();
    }
}
