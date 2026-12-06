//! The Prism backdrop behind the whole app: each one draws behind a real session (a hub
//! hosted here, people, messages), the interface stays on top, and Settings → Appearance →
//! Backdrop and Backdrop quality change it live. `FREESPEAK_BACKDROP_SHOTS=<dir>` saves a
//! picture of each.

#[path = "theme_metro/support.rs"]
mod support;

use freespeak_core::settings::{BackdropQuality, PrismBackdrop};
use support::*;

fn effects_shown(run: &Run) -> usize {
    let Some(ui) = run.app.ui() else { return 0 };
    let tree = ui.tree();
    let mut n = 0;
    for layer in ui.layers() {
        for id in std::iter::once(layer.id()).chain(tree.descendants(layer.id())) {
            if ui.element(id).info().is_some_and(|i| i.widget == "effect") {
                n += 1;
            }
        }
    }
    n
}

/// Mean brightness of the window's pixels, 0 to 255.
fn picture(run: &mut Run) -> (u32, u32, Vec<u8>) {
    run.settle(4);
    let got = std::rc::Rc::new(std::cell::RefCell::new(None));
    let g = got.clone();
    run.win.snapshot(move |p| *g.borrow_mut() = p);
    run.app.frames(1);
    let pic = got.borrow_mut().take().expect("a picture");
    (pic.width, pic.height, pic.pixels.to_vec())
}

#[test]
fn every_backdrop_draws_behind_the_app_and_the_settings_change_it() {
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    let dir = std::env::var_os("FREESPEAK_BACKDROP_SHOTS").map(std::path::PathBuf::from);
    for (theme, size) in [("traditional", "1280x800"), ("radio", "1280x800")] {
        let mut run = start(theme, size);
        let people = populate(&mut run);
        let room = run.session(|s| s.current_text_room);
        add_message(&mut run, room, people[1], "River Crow", "The aurora behind the whole app looks unreal.", 3);
        add_message(&mut run, room, people[2 % people.len()], "Maple", "Flames next. Then nebula.", 2);
        run.fs.act(|m| m.change_settings(|s| s.prism_backdrop = PrismBackdrop::None));
        run.settle(6);
        assert_eq!(effects_shown(&run), 0, "{theme}: None draws no backdrop");
        let (_, _, plain) = picture(&mut run);
        for b in PrismBackdrop::ALL.into_iter().filter(|b| *b != PrismBackdrop::None) {
            run.fs.act(move |m| {
                m.change_settings(|s| {
                    s.prism_backdrop = b;
                    s.backdrop_quality = BackdropQuality::High;
                })
            });
            run.settle(8);
            assert_eq!(effects_shown(&run), 1, "{theme}: {b:?} draws one backdrop");
            let (w, h, px) = picture(&mut run);
            assert_ne!(px, plain, "{theme}: {b:?} changes the picture");
            if let Some(d) = &dir {
                let mut rgba = px.clone();
                for p in rgba.chunks_exact_mut(4) {
                    p[3] = 255;
                }
                let path = d.join(format!("{theme}-{}.png", b.as_str()));
                let _ = std::fs::create_dir_all(d);
                freespeak_core::media::save_rgba_png(&path, w, h, &rgba).expect("save");
            }
        }
        // Quality changes live and keeps the backdrop.
        for q in BackdropQuality::ALL {
            run.fs.act(move |m| m.change_settings(|s| s.backdrop_quality = q));
            run.settle(4);
            assert_eq!(effects_shown(&run), 1, "{theme}: quality {q:?} keeps the backdrop");
        }
        // And back to none.
        run.fs.act(|m| m.change_settings(|s| s.prism_backdrop = PrismBackdrop::None));
        run.settle(6);
        assert_eq!(effects_shown(&run), 0, "{theme}: None again");
        assert!(run.audit().iter().all(|p| !p.contains("Panic")), "{theme}: {:?}", run.audit());
    }
}
