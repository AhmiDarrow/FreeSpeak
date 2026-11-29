//! The picture tour ([`freespeak_ui::tour`]) on the in-memory host with the CPU renderer:
//! the same steps `freespeak --shot-tour --out <dir>` takes in the real window, saving the
//! same PNG files. It runs only when `FREESPEAK_TOUR_OUT` names a folder;
//! `FREESPEAK_TOUR_SKIN`, `FREESPEAK_TOUR_LANG`, `FREESPEAK_TOUR_SIZE` and
//! `FREESPEAK_TOUR_DATA` work as the tour module says; `FREESPEAK_TOUR_SCALE` (1.25, 1.5, 2)
//! draws them as a display at that scale shows them.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use freespeak_ui::fs::Fs;
use freespeak_ui::model::Model;
use freespeak_ui::tour::{self, Step};
use remedy_ui::testing::TestApp;

#[test]
fn picture_tour() {
    let Some(out) = std::env::var_os("FREESPEAK_TOUR_OUT").map(PathBuf::from) else { return };
    let (launch, work) = tour::prepare(&out).expect("the tour's data folder");
    let fs = Fs::new(Model::new(launch));
    // This binary has this one test: the window opens quietly, at the size asked for.
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    let win = Rc::new(RefCell::new(None));
    let (f2, w2) = (fs.clone(), win.clone());
    // `FREESPEAK_TOUR_SCALE=2`: the pictures of a 200% display, with no display changed.
    let scale = std::env::var("FREESPEAK_TOUR_SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let mut app = TestApp::at_scale(scale, freespeak_ui::app::config(&fs), move |app| {
        *w2.borrow_mut() = Some(freespeak_ui::app::open(app, &f2));
    });
    app.frames(4);
    let window = win.borrow().clone().expect("the window");
    for step in tour::steps(work.path()) {
        match step {
            Step::Do(f) => {
                if let Some(ui) = app.ui() {
                    f(&fs, &ui);
                }
                app.frames(2);
            }
            Step::Settle(done) => {
                for _ in 0..80 {
                    app.frames(2);
                    if fs.with(|m| done(m)) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                app.frames(4);
            }
            Step::Shot(name) => {
                app.frames(4);
                let got = Rc::new(RefCell::new(None));
                let g = got.clone();
                window.snapshot(move |p| *g.borrow_mut() = p);
                app.frames(1);
                let picture = got.borrow_mut().take().unwrap_or_else(|| panic!("{name}: no picture"));
                tour::save(&out, &name, &picture).expect("save the picture");
            }
        }
    }
}
