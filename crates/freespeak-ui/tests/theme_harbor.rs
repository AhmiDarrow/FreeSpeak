//! Harbor's interactions (docs/design/themes.md, "Harbor"): the boat you are on shows its
//! people with their names and the room's clock; moored boats are the other voice rooms
//! and pressing one boards it; AFK is the rowboat; text rooms are listed under the
//! lighthouse and people not in voice on the dock; crowded decks show "+N"; twenty rooms,
//! long names and right to left stay in the window. With `FREESPEAK_SHOTS` set, it saves
//! `harbor-desktop.png` and `harbor-phone.png` there.

mod pixel_world;

use freespeak_ui::model::Screen;
use pixel_world::*;

#[test]
fn a_harbour_of_boats() {
    let mut w = world("harbor", "1280x800");
    let ids = populate(&mut w);
    let (lounge, stage_room, afk) = (ids[2], ids[4], ids[5]);
    for part in ["stage, voice node, 2 people (board)", "afk, voice node, 1 person (rowboat)", "lounge, text node, 1 unread", "off-topic, text node"] {
        assert!(has(&w.app, part), "{part:?} in {:?}", names(&w.app));
    }
    speak(&w.fs, "River Crow");
    w.app.frames(2);
    assert!(has(&w.app, "river crow, speaking"), "{:?}", names(&w.app));
    assert!(has(&w.app, "amber walrus (you)"));
    assert!(names(&w.app).iter().any(|(_, n)| n.starts_with("00:")), "the clock: {:?}", names(&w.app));
    assert!(has(&w.app, "cedar finch") && has(&w.app, "dice bot"), "people on the dock");
    speak(&w.fs, "River Crow");
    shot(&mut w, "harbor-desktop");
    let problems = audit(&w);
    assert!(problems.is_empty(), "audit: {problems:?}");

    assert!(press(&mut w.app, "lounge, text node"));
    settle(&mut w.app, 3);
    assert_eq!(session(&w.fs, |s| s.current_text_room), lounge);
    assert!(press(&mut w.app, "stage, voice node"));
    assert!(until(&mut w, 10, move |m| matches!(&m.screen, Screen::Session(s) if s.rooms.voice_room_of(s.own_leaf) == Some(stage_room))), "boarded the Stage");
    settle(&mut w.app, 3);
    assert!(has(&w.app, "pebble moth"), "the Stage's people now on deck");
    assert!(press(&mut w.app, "afk, voice node"));
    assert!(until(&mut w, 10, move |m| matches!(&m.screen, Screen::Session(s) if s.rooms.voice_room_of(s.own_leaf) == Some(afk))), "rowed out to AFK");
}

#[test]
fn a_crowded_harbour_right_to_left() {
    let mut w = world("harbor", "1280x800");
    let list: Vec<(String, bool)> = (0..20).map(|i| (format!("Harbour node {i} with a long name"), i % 2 == 0)).collect();
    let refs: Vec<(&str, bool)> = list.iter().map(|(n, v)| (n.as_str(), *v)).collect();
    let ids = rooms(&mut w, &refs);
    freespeak_ui::stage::open_text(&w.fs, freespeak_core::rooms::GENERAL_TEXT_ROOM_ID);
    freespeak_ui::stage::join_voice(&w.fs, ids[2]);
    let crowd: Vec<String> = (0..8).map(|i| format!("Sailor {i}")).collect();
    let people: Vec<(&str, Option<u32>, Option<&str>)> = crowd.iter().map(|n| (n.as_str(), Some(ids[2]), None)).collect();
    peers(&mut w, &people, ids[1]);
    settle(&mut w.app, 6);
    assert!(has(&w.app, "4 more: sailor"), "a crowded deck: {:?}", names(&w.app));
    shot(&mut w, "harbor-crowded");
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
fn a_phone_harbour() {
    let mut w = world("harbor", "400x800");
    populate(&mut w);
    speak(&w.fs, "River Crow");
    shot(&mut w, "harbor-phone");
    for part in ["stage, voice node", "lounge, text node", "mic", "deafen", "talk by", "hub menu"] {
        assert!(has(&w.app, part), "{part:?} on a phone");
    }
    let problems = audit(&w);
    assert!(problems.is_empty(), "audit: {problems:?}");
}
