//! Treehouse's interactions (docs/design/themes.md, "Treehouse"): houses are voice rooms
//! and pressing one climbs in; every room is listed at the side, voice rooms with the faces
//! inside and text rooms with a lantern that says when they are unread; the talker's name
//! is carved on the trunk; twenty rooms, long names and right to left stay in the window.
//! With `FREESPEAK_SHOTS` set, it saves `treehouse-desktop.png`, `treehouse-crowded.png`
//! and `treehouse-phone.png` there.

mod pixel_world;

use freespeak_ui::model::Screen;
use pixel_world::*;

#[test]
fn a_tree_of_houses_and_lanterns() {
    let mut w = world("treehouse", "1280x800");
    let ids = populate(&mut w);
    let (lounge, stage_room) = (ids[2], ids[4]);
    for part in ["general, voice node", "stage, voice node, 2 people", "lounge, text node, 1 unread", "off-topic, text node"] {
        assert!(has(&w.app, part), "{part:?} in {:?}", names(&w.app));
    }
    speak(&w.fs, "River Crow");
    w.app.frames(2);
    assert!(has(&w.app, "river crow is talking"), "the name carved on the trunk: {:?}", names(&w.app));
    speak(&w.fs, "River Crow");
    shot(&mut w, "treehouse-desktop");
    let problems = audit(&w);
    assert!(problems.is_empty(), "audit: {problems:?}");

    assert!(press(&mut w.app, "lounge, text node"));
    settle(&mut w.app, 3);
    assert_eq!(session(&w.fs, |s| s.current_text_room), lounge, "the list opened the Lounge");
    assert!(press(&mut w.app, "stage, voice node"));
    assert!(until(&mut w, 10, move |m| matches!(&m.screen, Screen::Session(s) if s.rooms.voice_room_of(s.own_leaf) == Some(stage_room))), "climbed into the Stage");
}

#[test]
fn many_text_rooms_are_all_listed() {
    let mut w = world("treehouse", "1280x800");
    let list: Vec<String> = (0..9).map(|i| format!("Quiet corner {i}")).collect();
    let refs: Vec<(&str, bool)> = list.iter().map(|n| (n.as_str(), false)).collect();
    let ids = rooms(&mut w, &refs);
    settle(&mut w.app, 4);
    for n in &list {
        assert!(has(&w.app, n), "{n} is listed");
    }
    let last = *ids.last().unwrap();
    assert!(press(&mut w.app, "quiet corner 8, text node"));
    settle(&mut w.app, 3);
    assert_eq!(session(&w.fs, |s| s.current_text_room), last);
}

#[test]
fn a_crowded_tree_right_to_left() {
    let mut w = world("treehouse", "1280x800");
    let list: Vec<(String, bool)> = (0..20).map(|i| (format!("Treehouse node {i} with a long name"), i % 2 == 0)).collect();
    let refs: Vec<(&str, bool)> = list.iter().map(|(n, v)| (n.as_str(), *v)).collect();
    let ids = rooms(&mut w, &refs);
    let crowd: Vec<String> = (0..6).map(|i| format!("Climber {i}")).collect();
    let people: Vec<(&str, Option<u32>, Option<&str>)> = crowd.iter().map(|n| (n.as_str(), Some(ids[2]), None)).collect();
    peers(&mut w, &people, ids[1]);
    settle(&mut w.app, 6);
    assert!(has(&w.app, "treehouse node 19 with a long name"), "{:?}", names(&w.app));
    shot(&mut w, "treehouse-crowded");
    let problems = audit(&w);
    assert!(problems.is_empty(), "audit: {problems:?}");
    if let Some(ui) = w.app.ui() {
        let _ = ui.root().layout(|l| l.direction = remedy_ui::layout::Direction::Rtl);
    }
    settle(&mut w.app, 6);
    let problems = audit(&w);
    assert!(problems.is_empty(), "audit in right to left: {problems:?}");
}

#[test]
fn a_phone_tree() {
    let mut w = world("treehouse", "400x800");
    populate(&mut w);
    speak(&w.fs, "River Crow");
    shot(&mut w, "treehouse-phone");
    for part in ["general, voice node", "lounge, text node", "mic", "deafen", "talk by", "theme"] {
        assert!(has(&w.app, part), "{part:?} on a phone");
    }
    let problems = audit(&w);
    assert!(problems.is_empty(), "audit: {problems:?}");
}
