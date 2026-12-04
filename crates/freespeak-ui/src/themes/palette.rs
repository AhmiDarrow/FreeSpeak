//! The person's colours in a theme drawn in its own. Such a theme makes every colour through
//! one helper, which passes it through [`tint`]: while a palette is set, the whole scene
//! moves to it. Lightness follows the theme's own steps (background, panel, card, muted,
//! text) to the palette's, in order, so what read on the theme's paper reads on the new one;
//! hue follows the nearest of the theme's roles.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use remedy_ui::core::Color;
use remedy_ui::style::ColorRoles;

struct Map {
    /// Lightness steps, from the theme's to the palette's, darkest first.
    steps: Vec<(f32, f32)>,
    /// A role of the theme (Oklab) and how far its hue moves.
    roles: Vec<([f32; 3], [f32; 2])>,
    salt: u64,
    made: HashMap<[u32; 4], Color>,
}

thread_local! {
    static MAP: RefCell<Option<Map>> = const { RefCell::new(None) };
}

fn bits(c: Color) -> [u32; 4] {
    [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()]
}

fn roles(c: &ColorRoles) -> [Color; 9] {
    [c.bg, c.panel, c.card, c.muted, c.text, c.accent, c.ok, c.warn, c.danger]
}

impl Map {
    fn new(own: &ColorRoles, wanted: &ColorRoles) -> Map {
        let pairs: Vec<([f32; 4], [f32; 4])> = roles(own).iter().zip(roles(wanted)).map(|(a, b)| (a.to_oklab(), b.to_oklab())).collect();
        let mut steps: Vec<(f32, f32)> = pairs[..5].iter().map(|(a, b)| (a[0], b[0])).collect();
        steps.sort_by(|a, b| a.0.total_cmp(&b.0));
        steps.dedup_by(|b, a| b.0 - a.0 < 0.01);
        // Between light and dark the order never turns back, so contrast is kept in order.
        let rising = steps.last().map(|s| s.1) >= steps.first().map(|s| s.1);
        for i in 1..steps.len() {
            let before = steps[i - 1].1;
            steps[i].1 = if rising { steps[i].1.max(before) } else { steps[i].1.min(before) };
        }
        let roles = pairs.iter().map(|(a, b)| ([a[0], a[1], a[2]], [b[1] - a[1], b[2] - a[2]])).collect();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for (a, b) in &pairs {
            for v in a.iter().chain(b) {
                v.to_bits().hash(&mut h);
            }
        }
        Map { steps, roles, salt: h.finish() | 1, made: HashMap::new() }
    }

    fn lightness(&self, l: f32) -> f32 {
        let (Some(first), Some(last)) = (self.steps.first(), self.steps.last()) else { return l };
        if l <= first.0 {
            return first.1;
        }
        if l >= last.0 {
            return last.1;
        }
        let i = self.steps.partition_point(|s| s.0 <= l);
        let ((a, x), (b, y)) = (self.steps[i - 1], self.steps[i]);
        x + (y - x) * (l - a) / (b - a)
    }

    fn tint(&self, c: Color) -> Color {
        let [l, a, b, alpha] = c.to_oklab();
        let (mut sum, mut da, mut db) = (0.0, 0.0, 0.0);
        for (at, by) in &self.roles {
            let d = (l - at[0]).powi(2) + (a - at[1]).powi(2) + (b - at[2]).powi(2);
            let w = 1.0 / (d + 1e-4).powi(2);
            sum += w;
            da += w * by[0];
            db += w * by[1];
        }
        Color::from_oklab(self.lightness(l), a + da / sum, b + db / sum, alpha)
    }
}

/// Sets the palette scenes are drawn in: from the theme's `own` colours to the `wanted` ones.
/// `None` leaves every theme as drawn.
pub fn set(change: Option<(&ColorRoles, &ColorRoles)>) {
    let new = change.map(|(own, wanted)| Map::new(own, wanted));
    MAP.with(|m| {
        let mut m = m.borrow_mut();
        if m.as_ref().map(|m| m.salt) != new.as_ref().map(|m| m.salt) {
            *m = new;
        }
    });
}

/// `c`, a colour of a theme's own, in the palette set.
pub fn tint(c: Color) -> Color {
    MAP.with(|m| {
        let mut m = m.borrow_mut();
        let Some(m) = m.as_mut() else { return c };
        if let Some(done) = m.made.get(&bits(c)) {
            return *done;
        }
        let new = m.tint(c);
        // A scene names some hundreds; textures mix more than is worth keeping.
        if m.made.len() < 8192 {
            m.made.insert(bits(c), new);
        }
        new
    })
}

/// Part of every kept picture's key, so one palette's are never shown in another (0: none set).
pub fn salt() -> u64 {
    MAP.with(|m| m.borrow().as_ref().map_or(0, |m| m.salt))
}

/// Runs `f` with themes in their own colours (the theme picker's tiles).
pub fn own<T>(f: impl FnOnce() -> T) -> T {
    let kept = MAP.with(|m| m.borrow_mut().take());
    let out = f();
    MAP.with(|m| *m.borrow_mut() = kept);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use remedy_ui::style::Theme;

    /// Every theme in every palette: its text stays readable on its own surfaces, painted as
    /// the scenes paint them.
    #[test]
    fn every_theme_reads_in_every_palette() {
        for id in freespeak_core::skins::builtin_ids() {
            let skin = crate::skin::theme(&freespeak_core::skins::builtin(id).unwrap()).0;
            for info in crate::themes::all().iter().filter(|i| !i.accepts_skins) {
                let mut own = Theme::dark_forest();
                set(None);
                (info.tune)(&mut own);
                set(Some((&own.colors, &skin.colors)));
                assert_ne!(salt(), 0);
                let (text, muted) = (tint(own.colors.text), tint(own.colors.muted));
                for ground in [own.colors.bg, own.colors.panel, own.colors.card].map(tint) {
                    assert!(text.contrast(ground) >= 4.5, "{} in {id}: text {:.1}", info.id, text.contrast(ground));
                    assert!(muted.contrast(ground) >= 3.0, "{} in {id}: muted {:.1}", info.id, muted.contrast(ground));
                }
                // Without a palette nothing changes.
                super::own(|| assert_eq!(tint(own.colors.text), own.colors.text));
                set(None);
                assert_eq!((salt(), tint(own.colors.accent)), (0, own.colors.accent));
            }
        }
    }
}
