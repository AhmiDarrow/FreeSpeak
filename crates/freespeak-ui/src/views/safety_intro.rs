//! The safety numbers on a first join: shown large over the window for a few seconds, then
//! folded away into the strip's Safety number chip, which opens them again.
//!
//! Every theme gets the same: the panel is a dialog in the theme's own colours, and the chip
//! (or the theme's own picture of it) is how to see the numbers after.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use remedy_ui::core::Insets;
use remedy_ui::layout::{Align, Length};
use remedy_ui::reactive::untrack;
use remedy_ui::widgets as w;
use remedy_ui::{El, Ui};

use crate::fs::Fs;
use crate::lang::t;
use crate::model::Screen;
use crate::views::caption;
use crate::views::session::with_session;

/// How long the numbers stay up on their own.
pub const SHOWN_FOR: Duration = Duration::from_secs(5);
/// While the pointer rests on them they stay; once it leaves, this much longer.
const AFTER_HOVER: Duration = Duration::from_secs(2);

/// Watches for a first join (the session asks for its safety numbers to be shown) and shows
/// them; `on` is the element the watch lives with.
pub fn watch(ui: &Ui, fs: &Fs, on: El) -> El {
    let (u, f) = (ui.clone(), fs.clone());
    let screen = fs.revs.screen;
    let voice = fs.revs.voice;
    on.bind(move || {
        screen.get();
        voice.get();
        let wanted = untrack(|| f.with(|m| with_session(m, |s| s.show_safety)));
        if !wanted {
            return;
        }
        // Asked once: the flag is spent here, so a theme built later starts folded.
        f.act_on(0, |m| {
            if let Screen::Session(s) = &mut m.screen {
                s.show_safety = false;
            }
        });
        let (u2, f2) = (u.clone(), f.clone());
        u.after(Duration::ZERO, move || show_now(&u2, &f2));
    })
}

/// Shows the numbers now, large, and folds them away after [`SHOWN_FOR`].
pub fn show_now(ui: &Ui, fs: &Fs) {
    let (number, host_fp) = fs.with(|m| with_session(m, |s| (s.safety.clone(), s.host_fp.clone())));
    if number.is_empty() {
        return;
    }
    let unit = ui.theme().spacing.unit;
    let line = |label: &str, value: String| {
        w::column(ui)
            .fill_width()
            .gap(unit)
            .child(caption(ui, label))
            .child(w::text(ui, value).variant("code").selectable(true))
    };
    let modal_slot: Rc<std::cell::RefCell<Option<w::Modal>>> = Rc::default();
    let close = {
        let slot = modal_slot.clone();
        move || {
            if let Some(m) = slot.borrow_mut().take() {
                m.close();
            }
        }
    };
    let f = fs.clone();
    let copy_number = number.clone();
    let copy = w::button(ui, t("Copy safety number"), move || {
        let n = copy_number.clone();
        f.act(move |m| m.copy_text = Some(n));
    })
    .variant("quiet");
    let c1 = close.clone();
    let done = w::button(ui, t("Done"), c1).variant("primary");
    w::tooltip(&done, t("Fold the numbers away. The Safety number chip at the top opens them again."));
    let buttons = w::row(ui).gap(unit * 2.0).align(Align::Center).child(copy).child(done);
    let body = w::column(ui)
        .gap(unit * 3.0)
        .padding(Insets::all(unit * 2.0))
        .layout(|l| l.min_width = Length::Px(320.0))
        .child(w::heading(ui, 2, t("Check who you're talking to")))
        .child(w::text(ui, t("Compare these with the others in the hub, by voice or in person. If they match, no one is listening in.")).variant("muted"))
        .child(line(t("Group safety number"), number))
        .child(line(t("Host fingerprint"), host_fp))
        .child(w::text(ui, t("This folds into the Safety number chip in a few seconds.")).variant("small"))
        .child(buttons);
    // While the pointer is on it, it stays up.
    let resting = Rc::new(Cell::new(false));
    let r2 = resting.clone();
    let body = body.on_hover(move |on| r2.set(on));
    let m = w::modal(ui, t("Safety numbers"), body, true);
    let _ = m.body().variant("safety");
    *modal_slot.borrow_mut() = Some(m);
    fold_later(ui, SHOWN_FOR, resting, close);
}

fn fold_later(ui: &Ui, after: Duration, resting: Rc<Cell<bool>>, close: impl Fn() + Clone + 'static) {
    let u = ui.clone();
    ui.after(after, move || {
        if resting.get() {
            fold_later(&u, AFTER_HOVER, resting.clone(), close.clone());
        } else {
            close();
        }
    });
}
