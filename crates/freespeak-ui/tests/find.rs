//! Finding messages: Ctrl+F in a hub opens the search, typed words find the messages that
//! hold every one of them, from this device and from the node's kept history, each once,
//! newest first; Open goes to the node.

#[path = "theme_metro/support.rs"]
mod support;

use std::time::Duration;

use freespeak_core::rooms::RoomOp;
use freespeak_ui::fs::Overlay;
use freespeak_ui::model::{Live, Screen};
use remedy_ui::a11y::Role;
use remedy_ui::input::{Key, KeyEvent, Modifiers};
use support::*;

fn found(run: &Run) -> Vec<String> {
    run.app.reader_view().into_iter().filter(|n| n.role == Role::ListItem).filter_map(|n| n.name).collect()
}

#[test]
fn reopening_a_running_hub_restores_its_nodes_and_local_draft() {
    let run = start("traditional", "1280x800");
    let general = run.room_id("General").expect("General");
    let hub = run.session(|s| s.roster_id).expect("the locally hosted hub");
    assert!(run.session(|s| s.can_open_text(general)));
    run.edit(move |s| {
        s.switch_text_room(general);
        s.draft = "Keep this unfinished message".into();
    });
    run.fs.act(freespeak_ui::model::Model::leave_session);
    run.fs.act(move |m| m.start_host_id(Some(hub)));
    assert!(run.session(|s| s.can_open_text(general)));
    assert_eq!(run.session(|s| s.draft.clone()), "Keep this unfinished message");
}

#[test]
fn ctrl_f_finds_messages_here_and_in_the_kept_history() {
    let mut run = start("traditional", "1280x800");
    let general = run.room_id("General").expect("General");
    // The host keeps General's history; three messages go into it.
    run.fs.with(|m| {
        if let Screen::Session(s) = &m.screen {
            if let Live::Host(h) = &s.live {
                h.apply_room_op(RoomOp::SetHistory { id: general, on: true }).expect("history on");
                for t in ["Raid at nine", "who has the map?", "raid moved to ten"] {
                    h.send_chat_in(t, general).expect("sent");
                }
            }
        }
    });
    run.settle(10);
    // One more only this window holds.
    let me = run.own_leaf();
    add_message(&mut run, general, me, "Me", "raid snacks are on me", 1);
    run.settle(2);

    run.app.key(KeyEvent::press(Key::Character("f".into())).with_modifiers(Modifiers { ctrl: true, ..Modifiers::default() }));
    run.settle(3);
    assert_eq!(run.fs.overlay.get_untracked().ok(), Some(Overlay::Find), "Ctrl+F opens the search");
    let field = run.app.find(Role::SearchInput, "Words to find").unwrap_or_else(|| panic!("the search field: {:?}", run.names()));
    field.focus();
    run.app.frames(1);
    run.app.type_text("raid");
    run.app.key(KeyEvent::press(Key::Enter));
    for _ in 0..40 {
        run.settle(1);
        if found(&run).len() >= 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    let hits = found(&run);
    assert_eq!(hits.len(), 3, "each message once: {hits:?}");
    assert!(hits.iter().all(|h| h.to_lowercase().contains("raid")), "{hits:?}");
    assert!(hits.iter().any(|h| h.ends_with("raid snacks are on me")), "this device's own: {hits:?}");
    assert!(hits.iter().any(|h| h.ends_with("Raid at nine")), "{hits:?}");
    assert!(!hits.iter().any(|h| h.contains("map")), "{hits:?}");
    // Every word must be in it.
    let field = run.app.find(Role::SearchInput, "Words to find").expect("the search field");
    field.focus();
    run.app.type_text(" ten");
    run.app.key(KeyEvent::press(Key::Enter));
    run.settle(10);
    let hits = found(&run);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0].ends_with("raid moved to ten"));
    assert!(run.audit().is_empty(), "{:?}", run.audit());
    // Open takes you to the node.
    assert!(run.press("Open General"));
    assert_eq!(run.fs.overlay.get_untracked().ok(), Some(Overlay::None));
}

#[test]
fn find_closes_the_picker_when_node_access_is_revoked() {
    use freespeak_core::roles::{RoomOverride, RoleState, PERM_VIEW, ROLE_MEMBER};
    use freespeak_core::space::SpaceEvent;
    use freespeak_ui::model::apply_space;
    use freespeak_ui::stage;
    use remedy_ui::a11y::Action;

    let mut run = start("traditional", "1280x800");
    add_rooms(&mut run, &[("Private workshop", false)]);
    let room = run.room_id("Private workshop").unwrap();
    stage::open_text(&run.fs, room);
    let id = add_message(&mut run, room, 22, "Sam", "Workshop private record", 3);
    run.fs.act(move |m| m.do_chat_action(freespeak_ui::model::ChatAction::Save { id }));
    run.edit(|s| s.draft = "Workshop unsent draft".into());
    run.settle(2);

    run.app.key(KeyEvent::press(Key::Character("f".into())).with_modifiers(Modifiers::CTRL));
    run.settle(3);
    let node = run.node("Node", &[Role::ComboBox]).expect("node picker");
    assert!(run.app.ui().unwrap().accessibility_action(node.id, Action::Click));
    run.settle(2);
    assert!(run.node("Private workshop", &[Role::Option]).is_some());

    run.edit(move |s| {
        s.is_host = false;
        let mut roles = RoleState::default();
        roles.set_override(RoomOverride {
            room_id: room,
            role_id: ROLE_MEMBER,
            permissions: 0,
            mask: PERM_VIEW,
        }).unwrap();
        apply_space(s, SpaceEvent::Roles(roles), s.own_leaf);
        assert!(s.rooms.room(room).is_some(), "catalog is unchanged");
    });
    run.settle(3);
    assert_eq!(run.fs.overlay.get_untracked().ok(), Some(Overlay::None));
    assert!(!run.has("Private workshop"));
    assert!(!run.has("Workshop private record"));
    assert!(run.fs.with(|m| stage::saved_here(m, room)).is_empty());
    assert!(run.session(|s| s.draft.is_empty()));

    run.edit(|s| apply_space(s, SpaceEvent::Roles(RoleState::default()), s.own_leaf));
    stage::open_text(&run.fs, room);
    assert_eq!(run.session(|s| s.current_text_room), room);
    assert!(run.fs.with(|m| stage::saved_here(m, room)).is_empty());
    assert!(run.session(|s| s.draft.is_empty()));
}

/// A member's Find searches on the device: "Search older messages too" fetches the node's
/// older pages from the host, opens them here and finds in them.
#[test]
fn a_member_finds_older_messages_after_fetching_them() {
    use freespeak_ui::fs::Fs;
    use freespeak_ui::logic::GuiLaunch;
    use freespeak_ui::model::Model;
    use freespeak_ui::stage;
    use remedy_ui::a11y::Action;
    use remedy_ui::testing::TestApp;

    let mut host = start("traditional", "480x640");
    let general = host.room_id("General").expect("General");
    let invite = host.fs.with(|m| match &m.screen {
        Screen::Session(s) => match &s.live {
            Live::Host(h) => {
                let _ = h.apply_room_op(RoomOp::SetHistory { id: general, on: true });
                h.issue_invite(3600, 4).ok().map(|i| i.to_string_token())
            }
            _ => None,
        },
        _ => None,
    });
    let invite = invite.expect("an invite");
    host.settle(4);
    // The early one is further back than the pages a member sees on opening the node.
    stage::send(&host.fs, "zanzibar early bird");
    for i in 0..80 {
        stage::send(&host.fs, &format!("later line {i:03}"));
        if i % 20 == 0 {
            host.settle(1);
        }
    }
    host.settle(10);

    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("fs-find-member-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("member dir");
    std::fs::write(dir.join("settings.txt"), "onboarded=yes\ndisplay_name=Member Moth\n").expect("settings");
    let launch = GuiLaunch { data_dir: dir.clone(), smoke: true, shot_tour: false, shot_out: dir.join("shots"), invite: Some(invite), start_minimized: false, auto_join: true, theme: None };
    let fs = Fs::new(Model::new(launch));
    let f2 = fs.clone();
    std::env::set_var("FREESPEAK_TEST_SIZE", "1280x800");
    let mut app = TestApp::new(freespeak_ui::app::config(&fs), move |app| {
        let _ = freespeak_ui::app::open(app, &f2);
    });
    let member = |fs: &Fs| fs.with(|m| matches!(&m.screen, Screen::Session(s) if matches!(s.live, Live::Client(_))));
    let turn = |app: &mut TestApp, host: &mut Run, n: usize| {
        for _ in 0..n {
            app.frames(2);
            host.settle(1);
            std::thread::sleep(Duration::from_millis(30));
        }
    };
    for _ in 0..200 {
        turn(&mut app, &mut host, 1);
        if member(&fs) {
            break;
        }
    }
    assert!(member(&fs), "the member joined");
    app.host().advance(freespeak_ui::views::safety_intro::SHOWN_FOR + Duration::from_secs(1));
    turn(&mut app, &mut host, 10);

    fs.overlay.set(Overlay::Find);
    turn(&mut app, &mut host, 3);
    let field = app.find(Role::SearchInput, "Words to find").expect("the search field");
    field.focus();
    app.frames(1);
    app.type_text("zanzibar");
    let hits = |app: &TestApp| app.reader_view().into_iter().filter(|n| n.role == Role::ListItem).filter_map(|n| n.name).collect::<Vec<_>>();
    let press = |app: &mut TestApp, name: &str| {
        let n = app.reader_view().into_iter().find(|n| n.role == Role::Button && n.name.as_deref() == Some(name));
        n.is_some_and(|n| app.ui().is_some_and(|ui| ui.accessibility_action(n.id, Action::Click)))
    };
    // The key to the room can come after the first pages: press again until found. The
    // match can show a moment before the fetch is marked finished, so wait for both.
    let finished = |app: &TestApp| app.reader_view().into_iter().filter_map(|n| n.name).any(|n| n.starts_with("Searched every older message"));
    for _ in 0..20 {
        let found = hits(&app).iter().any(|h| h.ends_with("zanzibar early bird"));
        if found && finished(&app) {
            break;
        }
        if !found {
            press(&mut app, "Search older messages too");
        }
        turn(&mut app, &mut host, 20);
    }
    let found = hits(&app);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].ends_with("zanzibar early bird"), "{found:?}");
    let names: Vec<String> = app.reader_view().into_iter().filter_map(|n| n.name).collect();
    assert!(names.iter().any(|n| n.starts_with("Searched every older message")), "{names:?}");
    fs.act(Model::leave_session);
    app.frames(2);
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}
