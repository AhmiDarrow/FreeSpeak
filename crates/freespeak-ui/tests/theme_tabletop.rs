//! The Tabletop theme's interactions (docs/design/themes.md, "Tabletop"): pressing a deck
//! deals you into its room, decks thicken with activity, tiles light while their person
//! talks and their distance (drag) is their volume for you, messages are notes, and
//! crowded, empty and right-to-left spaces stay readable. It also saves the screenshots.

#[path = "theme_metro/support.rs"]
mod support;

use freespeak_core::rooms::{GENERAL_TEXT_ROOM_ID, GENERAL_VOICE_ROOM_ID};
use remedy_ui::a11y::{Action, Role};
use support::*;

const ID: &str = "tabletop";

#[test]
fn tabletop_desktop() {
    let mut run = start(ID, "1280x800");
    let leaves = populate(&mut run);
    run.shot(&shots_dir().join("tabletop-desktop.png"));

    assert!(run.has("General, voice, 3 in it, dealt in"), "your deck is dealt in: {:?}", run.names());
    assert!(run.has("Lounge, 2 unread"));
    assert!(run.has("Note from Maple Wren"), "messages are notes");
    assert!(run.has("Wax seal"));
    // Six decks fit the desk: the last one is whole, not cut off by the bar.
    let column = run.el("Nodes", &[Role::Group]).and_then(|e| e.bounds()).expect("the decks");
    let last = run.el("Off-topic", &[Role::Button]).and_then(|e| e.bounds()).expect("the last deck");
    assert!(last.max.y <= column.max.y + 0.5, "the last deck ends at {} in a column that ends at {}", last.max.y, column.max.y);
    assert!(run.node("Maple Wren", &[Role::Slider]).is_some(), "Maple's tile is on the table");

    // Pressing a deck deals you in.
    assert!(run.press("Stage, voice"));
    run.settle(6);
    let stage = run.room_id("Stage").expect("Stage");
    assert_eq!(run.session(|s| s.rooms.voice_room_of(s.own_leaf)), Some(stage));
    let otter = leaves[2];
    run.edit(move |s| s.rooms.occupancy.push((otter, stage)));
    run.settle(4);
    assert!(run.names().iter().any(|(_, n)| n.starts_with("Stage, voice") && n.ends_with("dealt in")), "dealt into Stage");
    assert!(run.press("Lounge"));
    assert_eq!(run.session(|s| s.current_text_room), run.room_id("Lounge").expect("Lounge"));

    // Distance is volume: a step from the keyboard, then dragging the tile toward yours
    // (louder) and away (quieter).
    let vol = |run: &Run| run.session(|s| s.members.iter().find(|m| m.leaf == otter).map_or(0.0, |m| m.volume));
    assert!(run.slide("Otter Lynn", Action::Increment));
    assert!((vol(&run) - 1.05).abs() < 0.01);
    let me = run.el("You", &[Role::Image]).or_else(|| run.el("(you)", &[Role::Image])).and_then(|e| e.bounds()).expect("your tile");
    let tile = run.el("Otter Lynn", &[Role::Slider]).and_then(|e| e.bounds()).expect("Otter's tile");
    // From picture to picture: a tile's picture leads it, and its name plate (as long as
    // the name, and yours is made up afresh each run) follows.
    let half = (me.max.y - me.min.y) / 2.0;
    let (mx, my) = (me.min.x + half, (me.min.y + me.max.y) / 2.0);
    let (tx, ty) = (tile.min.x + half, (tile.min.y + tile.max.y) / 2.0);
    let before = vol(&run);
    assert!(run.drag("Otter Lynn", &[Role::Slider], (mx - tx) * 0.5, (my - ty) * 0.5));
    assert!(vol(&run) > before + 0.2, "closer is louder: {} -> {}", before, vol(&run));
    let closer = vol(&run);
    assert!(run.drag("Otter Lynn", &[Role::Slider], (tx - mx) * 1.2, (ty - my) * 1.2));
    assert!(vol(&run) < closer - 0.3, "further is quieter: {}", vol(&run));

    // Talking lights the tile (its state, not only its glow).
    talk(&mut run, otter, 0.9);
    run.settle(4);
    let lit = run.el("Otter Lynn", &[Role::Slider]).and_then(|e| e.info()).is_some_and(|i| i.states.contains(remedy_ui::style::States::CHECKED));
    assert!(lit, "the talking tile is lit");

    assert!(run.press("All messages"));
    assert!(run.press("Back to the desk"));
    let problems = run.audit();
    assert!(problems.is_empty(), "audit: {problems:?}");
}

#[test]
fn tabletop_phone() {
    let mut run = start(ID, "400x800");
    populate(&mut run);
    run.shot(&shots_dir().join("tabletop-phone.png"));
    for r in ["General", "Lounge", "Off-topic", "Stage", "AFK"] {
        assert!(run.has(r), "{r} has a deck on the phone");
    }
    assert!(run.press("AFK"));
    assert_eq!(run.session(|s| s.rooms.voice_room_of(s.own_leaf)), run.room_id("AFK"));
    let problems = run.audit();
    assert!(problems.is_empty(), "audit: {problems:?}");
}

#[test]
fn tabletop_crowded_empty_and_rtl() {
    let mut run = start(ID, "1280x800");
    freespeak_ui::stage::open_text(&run.fs, GENERAL_TEXT_ROOM_ID);
    run.settle(4);
    assert!(run.has("No notes on the desk yet"));
    let rooms: Vec<(String, bool)> = (0..18).map(|i| (format!("Deck {i} with a rather long node name"), i % 2 == 1)).collect();
    let refs: Vec<(&str, bool)> = rooms.iter().map(|(n, v)| (n.as_str(), *v)).collect();
    add_rooms(&mut run, &refs);
    freespeak_ui::stage::join_voice(&run.fs, GENERAL_VOICE_ROOM_ID);
    run.settle(4);
    let people: Vec<(String, Option<u32>)> = (0..40).map(|i| (format!("Person {i} Whose Name Goes On And On"), if i < 30 { Some(GENERAL_VOICE_ROOM_ID) } else { None })).collect();
    add_people(&mut run, &people);
    for i in 0..25 {
        add_message(&mut run, GENERAL_TEXT_ROOM_ID, 1000 + i, "Someone", &format!("note {i} {}", "word ".repeat(i as usize)), 900 - u64::from(i));
    }
    run.settle(8);
    for (n, _) in &rooms {
        assert!(run.has(n), "{n} is a deck");
    }
    assert!(run.has("more"), "the table counts who it cannot seat");
    run.shot(&shots_dir().join("tabletop-crowded.png"));
    let problems = run.audit();
    assert!(problems.is_empty(), "crowded audit: {problems:?}");
    run.fs.act(|m| m.change_settings(|s| s.language = "ar".into()));
    run.settle(10);
    run.shot(&shots_dir().join("tabletop-rtl.png"));
    let problems = run.audit();
    assert!(problems.is_empty(), "rtl audit: {problems:?}");
}
