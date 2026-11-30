//! The Notebook theme's interactions (docs/design/themes.md, "Notebook"): turning to a tab
//! opens its room (a voice tab joins), the circle doodles the people in your voice room and
//! sets their volume by drag, keys and screen reader, scribbles show who talks, lines are
//! written on the page, and crowded, empty and right-to-left spaces stay readable. It also
//! saves the screenshots.

#[path = "theme_metro/support.rs"]
mod support;

use freespeak_core::rooms::{GENERAL_TEXT_ROOM_ID, GENERAL_VOICE_ROOM_ID};
use remedy_ui::a11y::{Action, Role};
use support::*;

const ID: &str = "notebook";

#[test]
fn notebook_desktop() {
    let mut run = start(ID, "1280x800");
    let leaves = populate(&mut run);
    run.shot(&shots_dir().join("notebook-desktop.png"));

    // Every room is a tab, with its count.
    assert!(run.node("General, voice, 3 in it", &[Role::Tab]).is_some(), "voice tab: {:?}", run.names());
    assert!(run.node("Lounge, 2 unread", &[Role::Tab]).is_some(), "text tab");
    // The circle holds the people in your room, and the page the latest lines.
    assert!(run.node("Maple Wren", &[Role::Slider]).is_some());
    assert!(run.node("Otter Lynn", &[Role::Slider]).is_none());
    assert!(run.has("GG everyone"));
    assert!(run.has("Write here"));
    assert!(run.has("Wax seal"));

    // Turning to a voice tab joins; a text tab opens.
    assert!(run.press("Stage, voice"));
    run.settle(6);
    let stage = run.room_id("Stage").expect("Stage");
    assert_eq!(run.session(|s| s.rooms.voice_room_of(s.own_leaf)), Some(stage));
    // Joining refreshes the rooms from the host, which does not know the made-up people.
    let otter = leaves[2];
    run.edit(move |s| s.rooms.occupancy.push((otter, stage)));
    run.settle(4);
    assert!(run.node("Otter Lynn", &[Role::Slider]).is_some(), "Otter is doodled on the circle now");
    assert!(run.press("Lounge"));
    assert_eq!(run.session(|s| s.current_text_room), run.room_id("Lounge").expect("Lounge"));

    // Volume: a screen reader's step, then dragging the doodle down.
    let vol = |run: &Run| run.session(|s| s.members.iter().find(|m| m.leaf == otter).map_or(0.0, |m| m.volume));
    assert!(run.slide("Otter Lynn", Action::Decrement));
    assert!((vol(&run) - 0.95).abs() < 0.01, "one step down: {}", vol(&run));
    assert!(run.drag("Otter Lynn", &[Role::Slider], 0.0, 70.0));
    assert!(vol(&run) < 0.6, "dragged down is quieter: {}", vol(&run));
    assert!(run.has("muted for you") || run.has("%"), "the volume is written beside the doodle");

    assert!(run.press("All messages"));
    assert!(run.press("Back to the page"));
    let problems = run.audit();
    assert!(problems.is_empty(), "audit: {problems:?}");
}

#[test]
fn notebook_phone() {
    let mut run = start(ID, "400x800");
    populate(&mut run);
    run.shot(&shots_dir().join("notebook-phone.png"));
    for r in ["General", "Lounge", "Off-topic", "Stage", "AFK"] {
        assert!(run.has(r), "{r} has a tab on the phone");
    }
    assert!(run.press("AFK"));
    assert_eq!(run.session(|s| s.rooms.voice_room_of(s.own_leaf)), run.room_id("AFK"));
    let problems = run.audit();
    assert!(problems.is_empty(), "audit: {problems:?}");
}

#[test]
fn notebook_crowded_empty_and_rtl() {
    let mut run = start(ID, "1280x800");
    freespeak_ui::stage::open_text(&run.fs, GENERAL_TEXT_ROOM_ID);
    run.settle(3);
    assert!(run.has("Nothing written here yet"));
    assert!(run.has("No voice node") || run.node("General", &[Role::Tab]).is_some());
    let rooms: Vec<(String, bool)> = (0..18).map(|i| (format!("Tab {i} with a rather long node name"), i % 3 == 0)).collect();
    let refs: Vec<(&str, bool)> = rooms.iter().map(|(n, v)| (n.as_str(), *v)).collect();
    add_rooms(&mut run, &refs);
    freespeak_ui::stage::join_voice(&run.fs, GENERAL_VOICE_ROOM_ID);
    run.settle(4);
    let people: Vec<(String, Option<u32>)> = (0..40).map(|i| (format!("Person {i} Whose Name Goes On And On"), if i < 30 { Some(GENERAL_VOICE_ROOM_ID) } else { None })).collect();
    add_people(&mut run, &people);
    for i in 0..25 {
        add_message(&mut run, GENERAL_TEXT_ROOM_ID, 1000 + i, "Someone", &format!("line {i} {}", "word ".repeat(i as usize)), 900 - u64::from(i));
    }
    talk(&mut run, 1001, 0.9);
    run.settle(8);
    for (n, _) in &rooms {
        assert!(run.has(n), "{n} has a tab");
    }
    assert!(run.has("more"), "the circle counts who it cannot doodle");
    run.shot(&shots_dir().join("notebook-crowded.png"));
    let problems = run.audit();
    assert!(problems.is_empty(), "crowded audit: {problems:?}");
    run.fs.act(|m| m.change_settings(|s| s.language = "ar".into()));
    run.settle(10);
    run.shot(&shots_dir().join("notebook-rtl.png"));
    let problems = run.audit();
    assert!(problems.is_empty(), "rtl audit: {problems:?}");
}
