//! The Radio theme's own interactions (docs/design/themes.md, "Radio"; Decisions): the dial
//! selects, and resting on a station half a second goes there while turning past stations does
//! not hop rooms; a station key goes there at once; a VU meter sets that person's volume; the
//! tape prints the messages with times; and it holds up empty, crowded and right to left, at
//! a desk's size and a phone's.

use std::time::Duration;

use freespeak_ui::themes::radio::REST;
use freespeak_ui::themes::studio::demo::{shots_dir, Rig};
use remedy_ui::a11y::{Action, Role};
use remedy_ui::input::{Key, KeyEvent};

fn voice_room(rig: &Rig) -> Option<u32> {
    rig.fs.with(|m| freespeak_ui::stage::now_of(m).and_then(|n| n.voice_room))
}

fn audit_clean(rig: &Rig, what: &str) {
    let ui = rig.app.ui().expect("the window");
    let problems = remedy_ui::devtools::audit(&ui);
    assert!(problems.is_empty(), "{what}: accessibility audit: {problems:?}");
}

fn wait(rig: &mut Rig, d: Duration) {
    let end = std::time::Instant::now() + d;
    while std::time::Instant::now() < end {
        rig.settle(1);
    }
}

#[test]
fn radio_tuning() {
    let mut rig = Rig::new("1280x800", "radio");
    let leaves = rig.populate();
    rig.shot(&shots_dir().join("radio-desktop.png"));
    audit_clean(&rig, "populated radio");
    let start = voice_room(&rig);
    assert!(start.is_some(), "in a voice node");

    // Turning past stations quickly does not hop rooms.
    let dial = rig.find(Role::Slider, "tuning dial").expect("the dial");
    dial.focus();
    rig.settle(1);
    rig.app.key(KeyEvent::press(Key::End));
    rig.settle(1);
    rig.app.key(KeyEvent::press(Key::Home));
    rig.settle(1);
    assert_eq!(voice_room(&rig), start, "turning past does not hop");
    // Resting on a station half a second goes there.
    let rooms = rig.fs.with(freespeak_ui::stage::rooms_of);
    let stage_at = rooms.iter().position(|r| r.name == "Stage").expect("the Stage station");
    rig.app.key(KeyEvent::press(Key::Home));
    for _ in 0..stage_at {
        rig.app.key(KeyEvent::press(Key::ArrowRight));
        rig.settle(1);
    }
    wait(&mut rig, REST / 3);
    assert_eq!(voice_room(&rig), start, "not before the rest is up");
    wait(&mut rig, REST + Duration::from_millis(400));
    assert_eq!(voice_room(&rig), Some(rig.room("Stage")), "resting on Stage joins it");
    assert!(rig.has("volume for otter lynn"), "its people are on the meters");

    // A station key goes there at once.
    let general = rooms.iter().find(|r| r.voice && r.name != "Stage" && r.name != "AFK").map(|r| r.name.clone()).expect("general voice");
    assert!(rig.act(Role::Button, &format!("{}, ", general.to_lowercase()), Action::Click));
    rig.settle(4);
    assert_eq!(voice_room(&rig), Some(rig.room(&general)), "pressing a station joins at once");

    // A VU meter sets that person's volume.
    let vu = rig.find(Role::Slider, "volume for maple wren").expect("Maple's meter");
    vu.focus();
    rig.settle(1);
    rig.app.key(KeyEvent::press(Key::ArrowDown));
    rig.settle(3);
    let v = rig.fs.with(freespeak_ui::stage::people_of).into_iter().find(|p| p.leaf == leaves[0]).map_or(1.0, |p| p.volume);
    assert!(v < 1.0, "Maple turned down: {v}");

    // The tape prints the messages with their times.
    assert!(rig.has("pushing the build now"), "the tape: {:?}", rig.names());
    assert!(rig.names().iter().any(|(r, n)| *r == Role::ListItem && n.len() > 9 && n.as_bytes()[2] == b':' && n.as_bytes()[5] == b':'), "slips start with the time");
}

#[test]
fn radio_crowded_rtl_and_phone() {
    let mut rig = Rig::new("1280x800", "radio");
    // A hub opens on its Home; the theme is on screen once a node is.
    freespeak_ui::stage::open_text(&rig.fs, freespeak_core::rooms::GENERAL_TEXT_ROOM_ID);
    rig.settle(4);
    let general = rig.fs.with(|m| freespeak_ui::stage::rooms_of(m).into_iter().find(|r| r.voice).map(|r| r.name)).unwrap_or_default();
    // Empty: nothing on the air until a voice room is joined.
    if voice_room(&rig).is_none() {
        assert!(rig.has("nothing on the air") || rig.names().iter().any(|(_, n)| n.contains("tuning")), "empty radio explains itself");
    }
    let rooms: Vec<(String, bool)> = (0..18).map(|i| (format!("Station {i} with a rather long name"), i % 2 == 0)).collect();
    let refs: Vec<(&str, bool)> = rooms.iter().map(|(n, v)| (n.as_str(), *v)).collect();
    rig.rooms(&refs);
    rig.join(&general);
    let names: Vec<String> = (0..40).map(|i| format!("Listener {i} Whose Name Goes On And On")).collect();
    let who: Vec<(&str, Option<&str>)> = names.iter().map(|n| (n.as_str(), Some(general.as_str()))).collect();
    rig.people(&who);
    rig.settle(8);
    let meters = rig.names().iter().filter(|(r, n)| *r == Role::Slider && n.starts_with("volume for listener")).count();
    assert_eq!(meters, 40, "a VU meter for each of the 40");
    for r in &rooms {
        assert!(rig.has(&r.0), "station {:?} is on the dial", r.0);
    }
    audit_clean(&rig, "crowded radio");
    rig.fs.act(|m| m.change_settings(|s| s.language = "ar".into()));
    // By the clock, not by frames: the window rebuilds in the new direction and its moves
    // run on time, which a fast machine's ten frames may not reach the end of.
    wait(&mut rig, Duration::from_millis(1200));
    audit_clean(&rig, "right to left");
    drop(rig);

    let mut phone = Rig::new("400x800", "radio");
    phone.populate();
    phone.shot(&shots_dir().join("radio-phone.png"));
    audit_clean(&phone, "phone radio");
    assert!(phone.has("tuning dial"), "the phone radio draws its own dial");
    let stations = phone.find(Role::Group, "stations").and_then(|el| el.bounds()).expect("station controls");
    assert!(stations.width() >= 290.0, "the station controls fill the phone's content area: {stations:?}");
}
