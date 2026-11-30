//! The Metro theme's interactions (docs/design/themes.md, "Metro"): pressing a station
//! goes there, the add-a-room line makes a room, the board shows the latest messages with
//! their times, "Now boarding" lists your voice room and sets volumes, and crowded,
//! empty and right-to-left spaces stay readable. With `FREESPEAK_THEME_SHOTS` (or by
//! default) it also saves the screenshots.

#[path = "theme_metro/support.rs"]
mod support;

use freespeak_core::rooms::{GENERAL_TEXT_ROOM_ID, GENERAL_VOICE_ROOM_ID};
use remedy_ui::a11y::{Action, Role};
use support::*;

const ID: &str = "metro";

#[test]
fn metro_desktop() {
    let mut run = start(ID, "1280x800");
    let leaves = populate(&mut run);
    run.shot(&shots_dir().join("metro-desktop.png"));

    // Every room is a station, with its count in its name.
    assert!(run.has("General, 3 in it"), "the voice station counts its people: {:?}", run.names());
    assert!(run.has("Lounge, 2 unread"), "the text station counts unread");
    // The departures board shows the latest message with its time.
    assert!(run.has("Departures board"));
    assert!(run.has("GG everyone"), "the newest departure");
    // Now boarding lists who is in your voice room.
    assert!(run.node("Maple Wren", &[Role::Slider]).is_some(), "Maple boards with a volume slider");
    assert!(run.node("Otter Lynn", &[Role::Slider]).is_none(), "Otter is on another line");

    // Pressing a voice station joins that room; a text station opens it.
    assert!(run.press("Stage"));
    run.settle(6);
    let stage = run.room_id("Stage").expect("Stage");
    assert_eq!(run.session(|s| s.rooms.voice_room_of(s.own_leaf)), Some(stage), "the Stage station joined it");
    // Joining refreshes the rooms from the host, which does not know the made-up people.
    let otter = leaves[2];
    run.edit(move |s| s.rooms.occupancy.push((otter, stage)));
    run.settle(4);
    assert!(run.node("Otter Lynn", &[Role::Slider]).is_some(), "now Otter boards with you");
    assert!(run.press("Lounge"));
    let lounge = run.room_id("Lounge").expect("Lounge");
    assert_eq!(run.session(|s| s.current_text_room), lounge, "the Lounge station opened it");

    // Volume from the keyboard and screen reader, and by dragging the row sideways.
    let vol = |run: &Run| run.session(|s| s.members.iter().find(|m| m.leaf == otter).map_or(0.0, |m| m.volume));
    assert!(run.slide("Otter Lynn", Action::Increment));
    assert!((vol(&run) - 1.05).abs() < 0.01, "one step up: {}", vol(&run));
    assert!(run.drag("Otter Lynn", &[Role::Slider], -80.0, 0.0));
    assert!(vol(&run) < 0.7, "dragged left is quieter: {}", vol(&run));

    // The add-a-room line makes a room.
    assert!(run.press("New voice node"));
    let field = run.el("Node name", &[Role::TextInput]).expect("the name field");
    field.focus();
    run.app.type_text("Workshop");
    run.app.key(remedy_ui::input::KeyEvent::press(remedy_ui::input::Key::Enter));
    run.settle(10);
    assert!(run.room_id("Workshop").is_some(), "the new station opened a node");
    assert!(run.has("Workshop"), "and it is on the map");

    // All messages swaps in the full chat and back.
    assert!(run.press("All messages"));
    assert!(run.press("Show the map"));
    assert!(run.has("Stage"));
    let problems = run.audit();
    assert!(problems.is_empty(), "audit: {problems:?}");
}

#[test]
fn metro_phone() {
    let mut run = start(ID, "400x800");
    populate(&mut run);
    run.shot(&shots_dir().join("metro-phone.png"));
    for r in ["General", "Lounge", "Off-topic", "Stage", "AFK"] {
        assert!(run.has(r), "{r} on the phone map");
    }
    assert!(run.press("AFK"));
    let afk = run.room_id("AFK").expect("AFK");
    assert_eq!(run.session(|s| s.rooms.voice_room_of(s.own_leaf)), Some(afk));
    let problems = run.audit();
    assert!(problems.is_empty(), "audit: {problems:?}");
}

#[test]
fn metro_crowded_empty_and_rtl() {
    let mut run = start(ID, "1280x800");
    freespeak_ui::stage::open_text(&run.fs, GENERAL_TEXT_ROOM_ID);
    run.settle(3);
    // Empty: only the built-in rooms, nobody else, no messages.
    assert!(run.has("General"));
    assert!(run.has("No departures yet"));
    // Crowded: 20 rooms, 40 people with long names.
    let rooms: Vec<(String, bool)> = (0..18).map(|i| (format!("Node number {i} with a rather long name"), i % 2 == 0)).collect();
    let refs: Vec<(&str, bool)> = rooms.iter().map(|(n, v)| (n.as_str(), *v)).collect();
    add_rooms(&mut run, &refs);
    freespeak_ui::stage::join_voice(&run.fs, GENERAL_VOICE_ROOM_ID);
    run.settle(4);
    let people: Vec<(String, Option<u32>)> = (0..40).map(|i| (format!("Person {i} Whose Name Goes On And On"), if i < 20 { Some(GENERAL_VOICE_ROOM_ID) } else { None })).collect();
    add_people(&mut run, &people);
    for i in 0..30 {
        add_message(&mut run, GENERAL_TEXT_ROOM_ID, 1000 + i, "Someone", &format!("message {i} {}", "word ".repeat(i as usize)), 1000 - u64::from(i));
    }
    run.settle(8);
    for (n, _) in &rooms {
        assert!(run.has(n), "{n} is a station");
    }
    assert!(run.has("General, 21 in it"));
    assert!(run.has("more"), "people past the line's node are counted");
    run.shot(&shots_dir().join("metro-crowded.png"));
    let problems = run.audit();
    assert!(problems.is_empty(), "crowded audit: {problems:?}");
    // Right to left.
    run.fs.act(|m| m.change_settings(|s| s.language = "ar".into()));
    run.settle(10);
    assert!(run.has("General"));
    run.shot(&shots_dir().join("metro-rtl.png"));
    let problems = run.audit();
    assert!(problems.is_empty(), "rtl audit: {problems:?}");
}

#[test]
fn phone_can_open_the_current_node_menu_from_the_header() {
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    let mut phone = start(ID, "420x800");
    populate(&mut phone);
    phone.fs.act(|m| m.change_settings(|s| s.skin = "light".into()));
    phone.settle(4);
    assert!(phone.press("Options for text node General"));
    assert!(phone.app.find(Role::MenuItem, "Copy node name").is_some());
    if std::env::var_os("FREESPEAK_THEME_SHOTS").is_some() {
        phone.shot(&shots_dir().join("metro-light-phone-node-menu.png"));
    }
}
