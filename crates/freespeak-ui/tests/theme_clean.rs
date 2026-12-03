//! The Clean theme: its glass keeps text readable, and it holds up populated at a desk's
//! size and a phone's (pictures in `shots_dir()`).

use freespeak_ui::themes::studio::demo::{shots_dir, Rig};

#[test]
fn clean_glass_on_desktop_and_phone() {
    // Without it the window ignores the size asked for.
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    let mut t = remedy_ui::style::Theme::dark_forest();
    (freespeak_ui::themes::clean::info().tune)(&mut t);
    // The panes are at most 6% white over the background, so text is checked there.
    let pane = remedy_ui::core::Color::WHITE.with_alpha(0.11).over(t.colors.bg);
    assert!(t.colors.text.contrast(pane) >= 7.0);
    assert!(t.colors.muted.contrast(pane) >= 4.5);

    for (size, name) in [("1280x800", "clean-desktop.png"), ("390x844", "clean-phone.png")] {
        let mut rig = Rig::new(size, "clean");
        rig.populate();
        rig.shot(&shots_dir().join(name));
        let ui = rig.app.ui().expect("the window");
        let problems = remedy_ui::devtools::audit(&ui);
        assert!(problems.is_empty(), "{size}: accessibility audit: {problems:?}");
    }

    // Everything that folds, folded: the rail, the node sidebar and the ring.
    let mut rig = Rig::new("1280x800", "clean");
    rig.populate();
    rig.fs.act(|m| m.change_settings(|s| {
        s.navigation_collapsed = true;
        s.nodes_collapsed = true;
        s.ring_hidden = true;
    }));
    // Muted and deafened, which the icons say by a line through them.
    freespeak_ui::stage::toggle_mic(&rig.fs);
    freespeak_ui::stage::toggle_deafen(&rig.fs);
    rig.shot(&shots_dir().join("clean-folded.png"));
    let ui = rig.app.ui().expect("the window");
    let problems = remedy_ui::devtools::audit(&ui);
    assert!(problems.is_empty(), "folded: accessibility audit: {problems:?}");
}
