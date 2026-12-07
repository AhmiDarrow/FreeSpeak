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
        // The person's own effect: a file in the profile's backdrops folder.
        let folder = run.fs.with(|m| freespeak_core::paths::DataDir::new(m.data_dir.clone()).backdrops());
        std::fs::create_dir_all(&folder).expect("backdrops folder");
        std::fs::write(
            folder.join("dusk.rfx"),
            "effect dusk { fps 20; scale 0.4; pass p { out = vec4(0.1, 0.2 + 0.2 * fbm(uv * 3.0 + vec2(time * 0.05, 0.0), 4), 0.4, 1.0); } }",
        )
        .expect("write");
        run.fs.act(|m| m.change_settings(|s| s.prism_backdrop = PrismBackdrop::None));
        run.settle(6);
        assert_eq!(effects_shown(&run), 0, "{theme}: None draws no backdrop");
        let (_, _, plain) = picture(&mut run);
        for b in PrismBackdrop::ALL.into_iter().filter(|b| *b != PrismBackdrop::None) {
            run.fs.act(move |m| {
                m.change_settings(|s| {
                    s.prism_backdrop = b;
                    s.backdrop_custom = "dusk.rfx".into();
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

#[test]
fn an_effect_file_that_does_not_compile_draws_nothing_and_says_why() {
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    let mut run = start("traditional", "1280x800");
    let _ = populate(&mut run);
    let folder = run.fs.with(|m| freespeak_core::paths::DataDir::new(m.data_dir.clone()).backdrops());
    std::fs::create_dir_all(&folder).expect("backdrops folder");
    let choose = |run: &mut Run, name: &'static str| {
        run.fs.act(move |m| {
            m.change_settings(|s| {
                s.prism_backdrop = PrismBackdrop::Custom;
                s.backdrop_custom = name.into();
                s.backdrop_quality = BackdropQuality::High;
            })
        });
        run.settle(8);
    };
    // Broken, hostile, too long, not text, missing: the app keeps running with no backdrop.
    std::fs::write(folder.join("typo.rfx"), "effect x { pass p { out = nope(1.0); } }").expect("write");
    std::fs::write(folder.join("binary.rfx"), [0xffu8, 0xfe, 0x00]).expect("write");
    std::fs::write(folder.join("huge.rfx"), vec![b'x'; 100_000]).expect("write");
    for name in ["typo.rfx", "binary.rfx", "huge.rfx", "missing.rfx"] {
        choose(&mut run, name);
        assert_eq!(effects_shown(&run), 0, "{name}: nothing is drawn");
        assert!(run.fs.backdrop_problem.get().starts_with(name), "{name}: says why: {:?}", run.fs.backdrop_problem.get());
    }
    // A good file after the bad ones draws, and the message goes away.
    std::fs::write(folder.join("good.rfx"), "effect g { fps 20; scale 0.4; pass p { out = vec4(0.2, 0.3, 0.5, 1.0); } }").expect("write");
    choose(&mut run, "good.rfx");
    assert_eq!(effects_shown(&run), 1);
    assert_eq!(run.fs.backdrop_problem.get(), "");
}
