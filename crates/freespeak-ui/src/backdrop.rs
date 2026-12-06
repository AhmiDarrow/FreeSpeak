//! The Prism backdrop: one of RemedyUI's built-in effects (an aurora, flames, a nebula, silk,
//! clouds) drawn behind the whole app, with the interface's surfaces see-through over it.
//!
//! Settings → Appearance → Backdrop picks it and how much it may cost (Auto, High, Low, Off).
//! The engine draws it at a fraction of the window's pixels, at its own frame rate, in a layer
//! of its own (an effect frame never repaints the interface), and holds it while FreeSpeak is
//! minimized, hidden or in the background (with "Slow down while FreeSpeak is in the
//! background" on), and still under Reduce motion and Lightweight graphics.

use std::cell::RefCell;
use std::rc::Rc;

use freespeak_core::settings::{BackdropQuality as Q, PrismBackdrop, Settings};
use remedy_ui::core::{Color, Insets};
use remedy_ui::effects::{Backdrop, BackdropQuality, Instance, backdrop, library};
use remedy_ui::layout::{Length, Position};
use remedy_ui::style::{Style, Theme};
use remedy_ui::view::{El, Ui};

use crate::fs::Fs;

/// The custom theme token holding the opaque background the backdrop draws over.
const BASE: &str = "backdrop_base";

/// True when the settings draw a backdrop.
pub fn active(s: &Settings) -> bool {
    s.prism_backdrop.effect().is_some()
}

/// The engine's quality for the settings' (Lightweight graphics: a still picture).
pub fn quality(s: &Settings) -> BackdropQuality {
    if s.lightweight_graphics {
        return BackdropQuality::Off;
    }
    match s.backdrop_quality {
        Q::Auto => BackdropQuality::Auto,
        Q::High => BackdropQuality::High,
        Q::Low => BackdropQuality::Low,
        Q::Off => BackdropQuality::Off,
    }
}

/// Makes the theme's surfaces see-through over a backdrop: the window's background mostly
/// (the backdrop shows), panels and cards a little (text stays easy to read). The opaque
/// background is kept as a token for what the backdrop draws over.
pub fn tune(theme: &mut Theme, s: &Settings) {
    let c = &mut theme.colors;
    let base = c.bg.with_alpha(1.0);
    c.custom.insert(BASE.into(), base);
    if !active(s) {
        return;
    }
    // Bright pictures (a fire's white core, a nebula's stars) get a deeper veil so text over
    // the chat stays calm; soft ones show more.
    let veil = match s.prism_backdrop {
        PrismBackdrop::Flames => 0.56,
        PrismBackdrop::Nebula => 0.46,
        _ => 0.34,
    };
    c.bg = base.with_alpha(veil);
    c.panel = c.panel.with_alpha(0.74);
    c.card = c.card.with_alpha(0.82);
}

fn fill(el: El) -> El {
    el.layout(|l| {
        l.position = Position::Absolute;
        l.inset = Insets::ZERO;
        l.width = Length::Percent(1.0);
        l.height = Length::Percent(1.0);
    })
}

/// The backdrop layer: the first child of the window's root, following the settings.
pub fn layer(ui: &Ui, fs: &Fs) -> El {
    let holder = fill(ui.el("backdrop"));
    let shown: Rc<RefCell<Option<(PrismBackdrop, Backdrop, El)>>> = Rc::new(RefCell::new(None));
    let (fs2, ui2, h2) = (fs.clone(), ui.clone(), holder.clone());
    let settings = fs.revs.settings;
    holder.bind(move || {
        settings.get();
        let (which, q, base) = fs2.with(|m| {
            let mut t = crate::app::theme_for(m);
            let base = t.colors.custom.remove(BASE).unwrap_or(Color::rgb8(12, 18, 15));
            (m.settings.prism_backdrop, quality(&m.settings), base)
        });
        let _ = h2.clone().style(Style::new().background(if which.effect().is_some() { base } else { Color::TRANSPARENT }));
        let mut cur = shown.borrow_mut();
        if let Some((was, b, _)) = cur.as_ref() {
            if *was == which {
                if b.quality() != q {
                    b.set_quality(q);
                }
                return;
            }
        }
        if let Some((_, _, el)) = cur.take() {
            el.remove();
        }
        let Some(effect) = which.effect().and_then(library) else { return };
        let (el, b) = backdrop(&ui2, Instance::new(effect), q);
        let _ = h2.clone().child(el.clone());
        *cur = Some((which, b, el));
    })
}
