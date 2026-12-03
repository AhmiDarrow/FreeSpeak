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
fn node_menus_rename_over_mouse_and_keyboard() {
    use remedy_ui::{
        a11y::Role,
        core::Point,
        input::{Buttons, Key, KeyEvent, Modifiers, PointerEvent, PointerPhase},
    };
    let mut w = world("treehouse", "1280x800");
    let ids = rooms(&mut w, &[("Planning", false)]);
    let text = ids[2];
    let open = session(&w.fs, |s| s.current_text_room);
    freespeak_ui::stage::open_text(&w.fs, open);
    settle(&mut w.app, 5);
    let row = w.app.find(Role::Button, "Planning, text node").expect("text node row");
    let b = row.bounds().unwrap();
    let at = Point::new((b.min.x + b.max.x) / 2.0, (b.min.y + b.max.y) / 2.0);
    let ui = w.app.ui().unwrap();
    ui.pointer(&PointerEvent::new(PointerPhase::Down, at).with_buttons(Buttons::SECONDARY));
    w.app.frames(2);
    ui.pointer(&PointerEvent::new(PointerPhase::Up, at));
    w.app.frames(2);
    assert!(w.app.find(Role::MenuItem, "Rename node").is_some(), "{:?}", names(&w.app));
    shot(&mut w, "treehouse-node-menu");
    assert!(w.app.press(Role::MenuItem, "Rename node"));
    w.app.frames(2);
    assert!(w.app.find(Role::TextInput, "Node name").is_some());
    w.app.type_text("Project notes");
    w.app.key(KeyEvent::press(Key::Enter));
    assert!(until(&mut w, 20, |m| m.session_ref().unwrap().rooms.room(text).unwrap().name == "Project notes"));
    assert_eq!(session(&w.fs, |s| s.current_text_room), open);
    // The side list changes sides from the hub menu.
    let side = |app: &remedy_ui::testing::TestApp| app.find(Role::Button, "Project notes, text node").and_then(|e| e.bounds()).expect("the node's row").min.x;
    assert!(side(&w.app) > 900.0);
    for (entry, left) in [("Move node sidebar left", true), ("Move node sidebar right", false)] {
        for (role, name) in [(Role::Button, "Hub menu"), (Role::MenuItem, "Node sidebar options"), (Role::MenuItem, entry)] {
            assert!(w.app.press(role, name), "{name}");
            settle(&mut w.app, 2);
        }
        assert_eq!(side(&w.app) < 350.0, left, "{entry}");
    }

    let voice = ids[0];
    let row = w.app.find(Role::Button, "General, voice node, empty (climb in)").expect("voice node row");
    row.focus();
    w.app.key(KeyEvent::press(Key::F(10)).with_modifiers(Modifiers { shift: true, ..Default::default() }));
    assert!(w.app.find(Role::MenuItem, "Copy node name").is_some());
    w.app.key(KeyEvent::press(Key::Escape));
    w.app.key(KeyEvent::press(Key::F(2)));
    w.app.frames(2);
    assert!(w.app.find(Role::TextInput, "Node name").is_some());
    w.app.type_text("Hangout");
    assert!(w.app.press(Role::Button, "Save"));
    assert!(until(&mut w, 20, |m| m.session_ref().unwrap().rooms.room(voice).unwrap().name == "Hangout"));
    assert_eq!(session(&w.fs, |s| s.rooms.voice_room_of(s.own_leaf)), None);

    // A member without edit rights still gets the local unread and copy actions.
    w.fs.act(|m| {
        let Screen::Session(s) = &mut m.screen else { unreachable!() };
        s.is_host = false;
        s.role_state = Default::default();
        if let Some(policy) = &mut s.space_policy {
            policy.members_can_edit_rooms = false;
        }
        s.unread.insert(text, 2);
    });
    settle(&mut w.app, 3);
    let row = w.app.find(Role::Button, "Project notes, text node, 2 unread").expect("unread text node");
    row.focus();
    w.app.key(KeyEvent::press(Key::ArrowUp));
    assert!(w.app.node(Role::Button, "General, text node, open").is_some_and(|n| n.focused));
    w.app.key(KeyEvent::press(Key::ArrowDown));
    assert!(row.is_focused());
    w.app.key(KeyEvent::press(Key::F(2)));
    assert!(w.app.find(Role::TextInput, "Node name").is_none());
    w.app.key(KeyEvent::press(Key::F(10)).with_modifiers(Modifiers { shift: true, ..Default::default() }));
    assert!(w.app.find(Role::MenuItem, "Rename node").is_none());
    assert!(w.app.find(Role::MenuItem, "Copy node name").is_some());
    assert!(w.app.press(Role::MenuItem, "Notifications"));
    assert!(w.app.press(Role::MenuItemRadio, "Mentions and replies only"));
    let hub = session(&w.fs, |s| s.roster_id).unwrap();
    let prefs = || w.fs.with(|m| m.settings.node_notifications(hub, text));
    assert_eq!(prefs().mode, freespeak_core::settings::NodeAlertMode::Directed);
    let menu = |app: &mut remedy_ui::testing::TestApp| {
        app.find(Role::Button, "Project notes, text node, 2 unread").unwrap().focus();
        app.key(KeyEvent::press(Key::F(10)).with_modifiers(Modifiers { shift: true, ..Default::default() }));
    };
    menu(&mut w.app);
    assert!(w.app.press(Role::MenuItem, "Notifications"));
    assert!(w.app.press(Role::MenuItem, "Snooze for 1 hour"));
    let now = freespeak_core::frame::unix_millis();
    assert!(prefs().is_snoozed(now));
    assert_eq!(prefs().mode_at(prefs().snooze_until), freespeak_core::settings::NodeAlertMode::Directed);
    menu(&mut w.app);
    assert!(w.app.press(Role::MenuItem, "Notifications"));
    assert!(w.app.press(Role::MenuItem, "Resume notifications"));
    assert!(!prefs().is_snoozed(now));
    menu(&mut w.app);
    assert!(w.app.press(Role::MenuItem, "Mark node as read"));
    assert!(session(&w.fs, |s| !s.unread.contains_key(&text)));
    assert_eq!(session(&w.fs, |s| s.current_text_room), open);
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
    for part in ["general, voice node", "lounge, text node", "mic", "deafen", "talk by", "hub menu"] {
        assert!(has(&w.app, part), "{part:?} on a phone");
    }
    let problems = audit(&w);
    assert!(problems.is_empty(), "audit: {problems:?}");
}
