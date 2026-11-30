//! A people's theme's tuner (docs/themes.md, `tuner`): resting on a station joins its room,
//! and a join still waiting when the rooms change (the dial is rebuilt) never fires into the
//! new dial. Red team, November 2026, finding 11.

#[path = "theme_terrarium/support.rs"]
mod support;

use std::collections::BTreeMap;
use std::time::Duration;

use freespeak_core::theme_pkg::Package;
use remedy_ui::a11y::{Action, Role};
use support::*;

fn wait(s: &mut Session, ms: u64) {
    let until = std::time::Instant::now() + Duration::from_millis(ms);
    while std::time::Instant::now() < until {
        s.settle(1);
    }
}

#[test]
fn a_join_waiting_on_the_tuner_dies_with_its_dial() {
    let mut s = Session::open("traditional", "1280x800");
    s.rooms(&[("Stage".to_owned(), true)]);
    let dir = s.fs.with(|m| m.data_dir.clone());
    let mut f = BTreeMap::new();
    f.insert("theme.toml".to_owned(), b"id = \"dial\"\nname = \"Dial\"\napi = 1\nauthor = \"Ann\"\n".to_vec());
    f.insert("screens/session.rui".to_owned(), b"column(grow: 1, fill_width: true) { tuner(label: \"Nodes dial\") chat() voice_bar() settings_button() }".to_vec());
    let pkg = Package::from_files(f).expect("a package");
    std::fs::create_dir_all(dir.join("themes")).expect("themes folder");
    std::fs::write(dir.join("themes/dial.fstheme"), pkg.to_bytes()).expect("install");
    s.fs.act(|m| {
        m.custom_themes = freespeak_ui::themes::custom::Registry::scan(&m.data_dir);
        m.change_settings(|st| st.ui_theme = "custom:dial".into());
    });
    s.settle(8);
    assert_eq!(s.fs.with(|m| freespeak_ui::themes::current(m).id), "custom:dial", "the theme is on screen");
    freespeak_ui::stage::open_text(&s.fs, freespeak_core::rooms::GENERAL_TEXT_ROOM_ID);
    s.settle(4);
    let general = s.room("General");
    let stage = s.room("Stage");
    s.join("General");
    assert_eq!(s.my_voice_room(), Some(general));

    // Resting on a station joins it.
    assert!(s.act(Role::Slider, "nodes dial", Action::Increment), "the dial turns");
    wait(&mut s, 900);
    assert_eq!(s.my_voice_room(), Some(stage), "resting on Stage joined it");

    // Turned back, then the rooms change before the half second is up: no join.
    assert!(s.act(Role::Slider, "nodes dial", Action::Decrement));
    s.rooms(&[("Late node".to_owned(), true)]);
    wait(&mut s, 900);
    assert_eq!(s.my_voice_room(), Some(stage), "the old dial's join did not fire");
}
