//! The Terrarium theme's own interactions (docs/design/themes.md, "Terrarium"): pressing a
//! mushroom joins its voice room and a plant opens its text room; the control jars do what
//! their labels say (Mic, Deafen, Talk by); a creature is a slider of that person's volume
//! for you; the shelf names every space and friend; crowded, empty, many-room and
//! right-to-left spaces lay out without anything off the window. With
//! `FREESPEAK_THEME_SHOTS=<dir>` it also saves `terrarium-desktop.png` and
//! `terrarium-phone.png` of a populated space.

#[path = "theme_terrarium/support.rs"]
mod support;

use freespeak_ui::stage;
use support::*;

const ID: &str = "terrarium";

#[test]
fn terrarium_interactions() {
    let mut s = Session::open(ID, "1280x800");
    let rooms = s.populate(4, 2);

    // Every room is named, and every place on the shelf.
    for r in &rooms {
        assert!(s.has(&r.name), "node {:?} is shown", r.name);
    }
    for p in s.fs.with(stage::places_of) {
        assert!(s.has(&p.name), "place {:?} is on the shelf", p.name);
    }
    assert!(s.has("you are here"), "the jar in front is marked");

    // A mushroom joins its voice room.
    let afk = rooms.iter().find(|r| r.name == "AFK").expect("AFK").id;
    assert!(s.press_named("AFK, voice node"), "press the AFK mushroom");
    s.settle(6);
    assert_eq!(s.my_voice_room(), Some(afk), "pressing a mushroom joins");
    // A plant opens its text room.
    assert!(s.press_named("Off-topic, text node"));
    s.settle(3);
    let off = rooms.iter().find(|r| r.name == "Off-topic").expect("Off-topic").id;
    assert_eq!(s.fs.with(|m| stage::now_of(m).map(|n| n.text_room)), Some(off), "pressing a plant opens it");

    // The control jars.
    let before = s.muted();
    assert!(s.press_named("Mic o"));
    assert_ne!(s.muted(), before, "the Mic jar");
    assert!(s.press_named("Mic o"));
    let talk_by = |s: &mut Session, name: &str| {
        let on = match s.fs.with(|m| m.settings.voice_mode) {
            freespeak_core::voice::VoiceMode::Ptt => "PTT",
            freespeak_core::voice::VoiceMode::Vad => "VAD",
            freespeak_core::voice::VoiceMode::Open => "Open mic",
        };
        assert!(s.app.press(remedy_ui::a11y::Role::Button, on));
        s.settle(2);
        assert!(s.app.press(remedy_ui::a11y::Role::MenuItemRadio, name));
        s.settle(2);
    };
    talk_by(&mut s, "VAD");
    assert_eq!(s.fs.with(|m| m.settings.voice_mode), freespeak_core::voice::VoiceMode::Vad);
    talk_by(&mut s, "PTT");
    s.settle(2);
    assert_eq!(s.fs.with(|m| m.settings.voice_mode), freespeak_core::voice::VoiceMode::Ptt);
    assert!(s.has("hold to talk"), "Hold to talk while talking by PTT");

    // A creature is a slider of how loud that person is for you.
    assert!(s.press_named("Stage, voice node"));
    s.settle(6);
    let maple = s.leaf_of("Maple Wren");
    let v0 = s.volume(maple);
    assert!(s.slide("Maple Wren", true), "a creature takes Increment");
    assert!(s.volume(maple) > v0, "its volume went up ({v0} -> {})", s.volume(maple));
    s.audit_clean("terrarium populated");
}

#[test]
fn terrarium_crowds_empties_and_right_to_left() {
    let mut s = Session::open(ID, "1280x800");
    // Forty people in one room, twenty rooms, long names.
    s.populate(40, 16);
    assert!(s.has("more:"), "a crowded mushroom says how many more");
    assert!(s.has("more nodes"), "nodes past the jar's ten wait in a seed packet");
    assert!(s.press_named("more nodes"));
    let all = s.fs.with(stage::rooms_of);
    for r in &all {
        assert!(s.has(&r.name), "node {:?} is reachable", r.name);
    }
    s.audit_clean("terrarium crowded");
    s.rtl();
    s.audit_clean("terrarium right to left");
    s.ltr();
}

#[test]
fn terrarium_pictures() {
    pictures(ID);
}

#[test]
fn terrarium_empty_space() {
    let mut s = Session::open(ID, "1280x800");
    freespeak_ui::stage::open_text(&s.fs, freespeak_core::rooms::GENERAL_TEXT_ROOM_ID);
    s.settle(4);
    assert!(s.has("no messages yet"), "an empty drop says so");
    s.audit_clean("terrarium empty");
}
