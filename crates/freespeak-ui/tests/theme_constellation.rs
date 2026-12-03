//! The Constellation theme's own interactions (docs/design/themes.md, "Constellation"):
//! pressing a constellation flies there (joins a voice room, opens a text room); the people
//! of your voice room orbit as sliders of their volume for you; the floating dock's Mic,
//! Deafen and talk mode do what they say; the newest message is the centre bubble; crowded
//! (+N), empty and right-to-left spaces stay inside the window. With
//! `FREESPEAK_THEME_SHOTS=<dir>` it saves `constellation-desktop.png` and `-phone.png`.

#[path = "theme_terrarium/support.rs"]
mod support;

use freespeak_ui::stage;
use support::*;

const ID: &str = "constellation";

#[test]
fn constellation_interactions() {
    let mut s = Session::open(ID, "1280x800");
    let rooms = s.populate(2, 0);
    for r in &rooms {
        assert!(s.has(&r.name), "node {:?} is a constellation", r.name);
    }
    assert!(s.has("the newest message"), "the bubble at the centre");
    // Flying to a constellation joins its voice room.
    let afk = s.room("AFK");
    assert!(s.press_named("AFK, voice node"));
    s.settle(6);
    assert_eq!(s.my_voice_room(), Some(afk), "pressing a voice constellation joins it");
    let off = s.room("Off-topic");
    assert!(s.press_named("Off-topic, text node"));
    assert_eq!(s.fs.with(|m| stage::now_of(m).map(|n| n.text_room)), Some(off), "and a text one opens it");
    // On the Stage, Cedar Finch orbits; his volume is set from his planet.
    assert!(s.press_named("Stage, voice node"));
    s.settle(6);
    let cedar = s.leaf_of("Cedar Finch");
    let v0 = s.volume(cedar);
    assert!(s.slide("Cedar Finch", false), "Cedar Finch is a slider");
    assert!(s.volume(cedar) < v0, "turned down for me");
    // The dock.
    let before = s.muted();
    assert!(s.press_named("Mic o"));
    assert_ne!(s.muted(), before);
    assert!(s.press_named("Mic o"));
    assert!(s.app.press(remedy_ui::a11y::Role::Button, "VAD") || s.app.press(remedy_ui::a11y::Role::Button, "PTT"));
    s.settle(2);
    assert!(s.app.press(remedy_ui::a11y::Role::MenuItemRadio, "Open mic"));
    s.settle(2);
    assert_eq!(s.fs.with(|m| m.settings.voice_mode), freespeak_core::voice::VoiceMode::Open);
    let lounge = s.room("Lounge");
    stage::open_text(&s.fs, lounge);
    s.settle(3);
    assert!(s.press_named("Earlier messages"));
    assert!(s.has("pushing the build"), "earlier messages open beside the sky");
    s.audit_clean("constellation populated");
}

#[test]
fn constellation_crowds_empties_and_right_to_left() {
    let mut s = Session::open(ID, "1280x800");
    stage::open_text(&s.fs, freespeak_core::rooms::GENERAL_TEXT_ROOM_ID);
    s.settle(4);
    assert!(s.has("no messages yet"));
    s.audit_clean("constellation empty");
    s.populate(40, 16);
    assert!(s.press_named("Stage, voice node"));
    s.settle(6);
    assert!(s.has("more in the node"), "past two orbits the rest are counted");
    for r in s.fs.with(stage::rooms_of) {
        assert!(s.has(&r.name), "node {:?} is in the sky", r.name);
    }
    s.audit_clean("constellation crowded");
    s.rtl();
    s.audit_clean("constellation right to left");
    s.ltr();
}

#[test]
fn constellation_pictures() {
    pictures(ID);
}
