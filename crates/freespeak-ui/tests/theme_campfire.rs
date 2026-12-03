//! Campfire's interactions (docs/design/themes.md, "Campfire"): fires are voice rooms and
//! pressing one walks your figure there and joins; boards open text rooms and say when
//! they are unread; the AFK room is the pond; everyone round a fire is told to screen
//! readers, crowded fires too; and the camp holds twenty rooms, long names and right to
//! left without anything leaving the window. With `FREESPEAK_SHOTS` set, it saves
//! `campfire-desktop.png` and `campfire-phone.png` there.

mod pixel_world;

use std::time::{Duration, Instant};

use freespeak_core::rooms::GENERAL_VOICE_ROOM_ID;
use freespeak_ui::model::Screen;
use pixel_world::*;

fn voice_room_of_you(w: &World) -> Option<u32> {
    session(&w.fs, |s| Some(s.rooms.voice_room_of(s.own_leaf)).flatten())
}

#[test]
fn a_camp_of_fires_boards_and_a_pond() {
    let mut w = world("campfire", "1280x800");
    let ids = populate(&mut w);
    let (lounge, stage_room) = (ids[2], ids[4]);
    // Every room, by what it is.
    for part in ["general, voice node, 4 people", "stage, voice node, 2 people", "afk, voice node, 1 person", "lounge, text node, 1 unread", "off-topic, text node"] {
        assert!(has(&w.app, part), "{part:?} in {:?}", names(&w.app));
    }
    // People round the fires and at the trailhead, with what they are doing.
    speak(&w.fs, "River Crow");
    w.app.frames(2);
    assert!(has(&w.app, "river crow, speaking"), "the talker is told: {:?}", names(&w.app));
    assert!(has(&w.app, "amber walrus (you)"));
    assert!(has(&w.app, "pebble moth") && has(&w.app, "otter lynn") && has(&w.app, "cedar finch"));
    speak(&w.fs, "River Crow");
    shot(&mut w, "campfire-desktop");
    let problems = audit(&w);
    assert!(problems.is_empty(), "audit: {problems:?}");

    // A board opens its room.
    assert!(press(&mut w.app, "lounge, text node"));
    settle(&mut w.app, 3);
    assert_eq!(session(&w.fs, |s| s.current_text_room), lounge, "the board opened the Lounge");

    // A fire: your figure walks there, then you are in the room.
    let before = Instant::now();
    assert!(press(&mut w.app, "stage, voice node"));
    w.app.frames(2);
    assert_eq!(voice_room_of_you(&w), Some(GENERAL_VOICE_ROOM_ID), "still walking");
    // A slow machine (a debug build drawing on the processor) walks in more frames.
    assert!(until(&mut w, 30, move |m| matches!(&m.screen, Screen::Session(s) if s.rooms.voice_room_of(s.own_leaf) == Some(stage_room))), "joined the Stage");
    assert!(before.elapsed() >= Duration::from_millis(150), "the walk takes a moment");

    // Under reduced motion the press joins at once.
    if let Some(ui) = w.app.ui() {
        ui.set_reduced_motion(true);
    }
    settle(&mut w.app, 2);
    assert!(press(&mut w.app, "general, voice node"));
    settle(&mut w.app, 2);
    assert_eq!(voice_room_of_you(&w), Some(GENERAL_VOICE_ROOM_ID), "joined at once");
}

/// The pixel themes' own clock (Campfire, Harbor, Treehouse) keeps to Settings → Appearance
/// → Animated backgrounds: with Still, nothing ticks, so nothing is drawn again.
#[test]
fn the_ambient_clock_stops_when_backgrounds_hold_still() {
    let mut w = world("campfire", "1280x800");
    let Some(ui) = w.app.ui() else { unreachable!("a window") };
    let (tick, _alive) = freespeak_ui::themes::campfire::kit::ticker(&ui, Duration::from_millis(10), true);
    settle(&mut w.app, 8);
    let moving = tick.get();
    assert!(moving > 0, "it ticks while backgrounds move");
    let still = freespeak_core::settings::Settings { animated_backgrounds: freespeak_core::settings::AnimatedBackgrounds::Still, ..Default::default() };
    ui.set_ambient_policy(freespeak_ui::app::ambient_policy(&still));
    settle(&mut w.app, 4);
    let held = tick.get();
    settle(&mut w.app, 8);
    assert_eq!(tick.get(), held, "still: no tick, no repaint");
}

#[test]
fn a_crowded_camp_with_long_names_right_to_left() {
    let mut w = world("campfire", "1280x800");
    let mut list: Vec<(String, bool)> = (0..18).map(|i| (format!("Node number {i} with a rather long name indeed"), i % 2 == 0)).collect();
    list.push(("AFK".into(), true));
    let refs: Vec<(&str, bool)> = list.iter().map(|(n, v)| (n.as_str(), *v)).collect();
    let ids = rooms(&mut w, &refs);
    freespeak_ui::stage::open_text(&w.fs, freespeak_core::rooms::GENERAL_TEXT_ROOM_ID);
    // Twelve people round one fire: ten seats, the last saying who else is there.
    let crowd: Vec<String> = (0..12).map(|i| format!("Camper {i:02}")).collect();
    let people: Vec<(&str, Option<u32>, Option<&str>)> = crowd.iter().map(|n| (n.as_str(), Some(ids[2]), None)).collect();
    peers(&mut w, &people, ids[1]);
    settle(&mut w.app, 6);
    assert!(has(&w.app, "3 more: camper"), "the +N seat names the rest: {:?}", names(&w.app));
    for (n, _) in &list {
        assert!(has(&w.app, n), "{n} shown");
    }
    shot(&mut w, "campfire-crowded");
    let problems = audit(&w);
    assert!(problems.is_empty(), "audit: {problems:?}");
    // Right to left: the same, mirrored where the layout mirrors.
    if let Some(ui) = w.app.ui() {
        let _ = ui.root().layout(|l| l.direction = remedy_ui::layout::Direction::Rtl);
    }
    settle(&mut w.app, 8);
    let problems = audit(&w);
    assert!(problems.is_empty(), "audit in right to left: {problems:?}");
}

#[test]
fn a_phone_camp() {
    let mut w = world("campfire", "400x800");
    populate(&mut w);
    speak(&w.fs, "River Crow");
    shot(&mut w, "campfire-phone");
    for part in ["general, voice node", "lounge, text node", "mic", "deafen", "talk by", "hub menu"] {
        assert!(has(&w.app, part), "{part:?} on a phone");
    }
    let problems = audit(&w);
    assert!(problems.is_empty(), "audit: {problems:?}");
}

#[test]
fn an_empty_camp() {
    let mut w = world("campfire", "1280x800");
    settle(&mut w.app, 4);
    assert!(has(&w.app, "general, voice node"), "{:?}", names(&w.app));
    let problems = audit(&w);
    assert!(problems.is_empty(), "audit: {problems:?}");
}
