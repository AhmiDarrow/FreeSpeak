//! The Studio theme's own interactions (docs/design/themes.md, "Studio"): the fader sets that
//! person's volume for you, Mute silences them for you only, Solo silences the others, a rack
//! unit switches room, the track scrubs back through the messages and returns to now; and it
//! holds up empty, crowded (40 people, 20 rooms, long names) and right to left. Pictures go to
//! the shots folder.

use freespeak_ui::themes::studio::demo::{shots_dir, Rig};
use remedy_ui::a11y::{Action, Role};
use remedy_ui::input::{Key, KeyEvent};

fn volume_of(rig: &Rig, leaf: u32) -> f32 {
    rig.fs.with(freespeak_ui::stage::people_of).into_iter().find(|p| p.leaf == leaf).map_or(-1.0, |p| p.volume)
}

fn heard(rig: &Rig, leaf: u32) -> f32 {
    rig.fs.with(|m| m.heard_volume(leaf))
}

fn audit_clean(rig: &Rig, what: &str) {
    let ui = rig.app.ui().expect("the window");
    let problems = remedy_ui::devtools::audit(&ui);
    assert!(problems.is_empty(), "{what}: accessibility audit: {problems:?}");
}

#[test]
fn studio_desk() {
    let mut rig = Rig::new("1280x800", "studio");
    let leaves = rig.populate();
    rig.shot(&shots_dir().join("studio-desktop.png"));
    let (maple, river) = (leaves[0], leaves[1]);
    audit_clean(&rig, "populated desk");

    // Every person in the room is a strip with a fader, a meter, Mute and Solo.
    for part in ["volume for maple wren", "maple wren level", "mute maple wren", "solo maple wren", "volume for river crow"] {
        assert!(rig.has(part), "{part:?} is on the desk: {:?}", rig.names());
    }
    // The fader is their volume for you.
    let fader = rig.find(Role::Slider, "volume for maple wren").expect("Maple's fader");
    fader.focus();
    rig.settle(1);
    for _ in 0..5 {
        rig.app.key(KeyEvent::press(Key::ArrowDown));
    }
    rig.settle(3);
    let v = volume_of(&rig, maple);
    assert!(v < 0.95 && v > 0.5, "the fader turned Maple down for you: {v}");
    assert!((volume_of(&rig, river) - 1.0).abs() < 1e-3, "and nobody else");

    // Mute silences them for you only; again brings them back.
    assert!(rig.act(Role::Button, "mute maple wren", Action::Click));
    assert_eq!(heard(&rig, maple), 0.0, "Maple is silenced for you");
    assert!(heard(&rig, river) > 0.0);
    assert!(rig.act(Role::Button, "mute maple wren", Action::Click));
    assert!(heard(&rig, maple) > 0.0, "and back");

    // Solo hears only the soloed.
    assert!(rig.act(Role::Button, "solo river crow", Action::Click));
    assert_eq!(heard(&rig, maple), 0.0, "Solo silences the others");
    assert!(heard(&rig, river) > 0.0, "the soloed is heard");
    assert!(rig.act(Role::Button, "solo river crow", Action::Click));
    assert!(heard(&rig, maple) > 0.0, "Solo off: everyone again");

    // The track scrubs back and comes back to now.
    let track = rig.find(Role::List, "messages").expect("the track");
    track.focus();
    rig.settle(1);
    rig.app.key(KeyEvent::press(Key::Home));
    rig.settle(4);
    assert!(rig.has("back to now"), "scrubbed back: the way to now shows: {:?}", rig.names());
    assert!(rig.act(Role::Button, "back to now", Action::Click));
    rig.settle(4);
    assert!(!rig.has("back to now"), "back at now");
    // Reactions are markers on the track.
    assert!(rig.has("trophy 3") || rig.names().iter().any(|(_, n)| n.contains(" 3")), "the reaction marker: {:?}", rig.names());

    // A rack unit switches room.
    let stage_id = rig.room("Stage");
    assert!(rig.act(Role::Button, "stage, voice node", Action::Click));
    rig.settle(6);
    let here = rig.fs.with(|m| freespeak_ui::stage::now_of(m).and_then(|n| n.voice_room));
    assert_eq!(here, Some(stage_id), "pressing the Stage rack joins it");
    assert!(rig.has("volume for otter lynn"), "its people come up as strips");
}

#[test]
fn studio_crowded_empty_and_rtl() {
    let mut rig = Rig::new("1280x800", "studio");
    // A hub opens on its Home; the theme is on screen once a node is.
    freespeak_ui::stage::open_text(&rig.fs, freespeak_core::rooms::GENERAL_TEXT_ROOM_ID);
    rig.settle(4);
    // Empty: no voice room yet, so the desk says what to do.
    let general = rig.fs.with(|m| freespeak_ui::stage::rooms_of(m).into_iter().find(|r| r.voice).map(|r| r.name)).unwrap_or_default();
    rig.settle(4);
    if rig.fs.with(|m| freespeak_ui::stage::now_of(m).and_then(|n| n.voice_room)).is_none() {
        assert!(rig.has("no node on the desk") || rig.names().iter().any(|(_, n)| n.contains("rack")), "an empty desk explains itself");
    }
    // Crowded: 20 rooms, 40 people with long names in one room.
    let rooms: Vec<(String, bool)> = (0..18).map(|i| (format!("Node number {i} with a rather long name"), i % 2 == 0)).collect();
    let refs: Vec<(&str, bool)> = rooms.iter().map(|(n, v)| (n.as_str(), *v)).collect();
    rig.rooms(&refs);
    rig.join(&general);
    let names: Vec<String> = (0..40).map(|i| format!("Person {i} Whose Name Goes On And On")).collect();
    let who: Vec<(&str, Option<&str>)> = names.iter().map(|n| (n.as_str(), Some(general.as_str()))).collect();
    let leaves = rig.people(&who);
    rig.talk(leaves[3], 0.7);
    rig.settle(8);
    let faders = rig.names().iter().filter(|(r, n)| *r == Role::Slider && n.starts_with("volume for person")).count();
    assert_eq!(faders, 40, "a strip for each of the 40");
    for r in &rooms {
        assert!(rig.has(&r.0), "node {:?} is in the rack", r.0);
    }
    audit_clean(&rig, "crowded desk");
    rig.shot(&shots_dir().join("studio-crowded.png"));

    // Right to left.
    rig.fs.act(|m| m.change_settings(|s| s.language = "ar".into()));
    rig.settle(10);
    audit_clean(&rig, "right to left");
    assert!(rig.has("person 0"), "the strips are still there");
}

#[test]
fn studio_phone_picture() {
    let mut rig = Rig::new("400x800", "studio");
    rig.populate();
    rig.shot(&shots_dir().join("studio-phone.png"));
    // Narrow windows get Traditional's session in Studio's look.
    assert!(rig.has("mic"), "the controls are there on a phone");
}
