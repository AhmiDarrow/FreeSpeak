#[path = "theme_metro/support.rs"]
mod support;

use remedy_ui::a11y::Role;
use support::*;

#[test]
fn traditional_navigation_on_desktop_and_phone() {
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    for (size, narrow) in [("1280x800", false), ("420x800", true)] {
        let mut run = start("traditional", size);
        populate(&mut run);
        run.fs.act(|m| m.change_settings(|s| s.ring_hidden = true));
        run.edit(|s| freespeak_ui::home::set_shown(s, false));
        run.settle(3);
        let author = run.el("View profile: River Crow", &[Role::Button]).expect("clickable chat author");
        let author_box = author.bounds().expect("author bounds");
        let parent = author.parent().and_then(|e| e.parent()).expect("name and timestamp row");
        let time = parent.child_elements().into_iter().find(|e| e.text_content().is_some_and(|v| v.contains(':')))
            .and_then(|e| e.bounds()).expect("message time");
        assert!((time.min.x - author_box.max.x).abs() <= 16.0, "time should sit beside author: {time:?}, {author_box:?}");
        assert!(run.app.find(Role::Button, "Find messages").is_some());
        assert_eq!(run.app.find(Role::Button, "Nodes").is_some(), narrow);
        run.shot(&shots_dir().join(if narrow { "traditional-phone.png" } else { "traditional-desktop.png" }));
        if narrow { assert!(run.press("Nodes")); }
        assert!(run.has("Lounge"), "{:?}", run.names());
    }
    sidebar_positions_detach_and_text_node_drafts();
    chat_and_sharing_panel_placement();
}

fn sidebar_positions_detach_and_text_node_drafts() {
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    let mut run = start("traditional", "1280x800");
    populate(&mut run);
    run.edit(|s| freespeak_ui::home::set_shown(s, false));
    run.settle(5);
    let bounds = |run: &Run, label: &str| {
        run.el(label, &[Role::Button, Role::Tab, Role::ListItem]).and_then(|e| e.bounds())
            .expect("visible control")
    };
    let lounge = bounds(&run, "Lounge");
    assert!(lounge.max.x < 400.0, "{lounge:?}");
    run.fs.act(|m| m.change_settings(|s| { s.nodes_right = true; s.navigation_right = true; }));
    run.settle(5);
    let lounge = bounds(&run, "Lounge");
    let settings = bounds(&run, "Settings");
    assert!(lounge.min.x > 850.0 && settings.min.x > lounge.max.x, "{lounge:?} / {settings:?}");

    let (original, lounge) = run.session(|s| {
        (s.current_text_room, s.rooms.rooms.iter().find(|r| r.name == "Lounge").expect("lounge").id)
    });
    let me = run.own_leaf();
    add_message(&mut run, lounge, me, "You", "Saved in Lounge", 10);
    run.edit(move |s| {
        s.draft = "first draft".into();
        s.unread.clear();
        s.unread.insert(lounge, 2);
    });
    run.settle(3);
    assert!(run.press("Next unread text node"));
    run.settle(8);
    run.session(|s| {
        assert_eq!(s.current_text_room, lounge);
        assert!(!s.unread.contains_key(&lounge));
        assert!(s.draft.is_empty());
    });
    run.edit(|s| s.draft = "lounge draft".into());
    freespeak_ui::stage::open_text(&run.fs, original);
    assert_eq!(run.session(|s| s.draft.clone()), "first draft");
    freespeak_ui::stage::open_text(&run.fs, lounge);
    assert_eq!(run.session(|s| s.draft.clone()), "lounge draft");

    use remedy_ui::input::{Key, KeyEvent, Modifiers};
    let mut previous = KeyEvent::press(Key::ArrowUp);
    previous.modifiers = Modifiers { alt: true, ..Modifiers::NONE };
    run.app.key(previous);
    assert_eq!(run.session(|s| s.current_text_room), original);
    freespeak_ui::stage::open_text(&run.fs, lounge);

    let action = |run: &mut Run, label| {
        assert!(run.app.press(Role::Button, "Chat panel options"), "{:?}", run.names());
        assert!(run.app.press(Role::MenuItem, "Text nodes"));
        assert!(run.app.press(Role::MenuItem, label));
        run.settle(3);
    };
    action(&mut run, "Clear draft");
    assert!(run.session(|s| s.draft.is_empty()));
    action(&mut run, "Restore cleared draft");
    assert_eq!(run.session(|s| s.draft.clone()), "lounge draft");

    if cfg!(any(windows, target_os = "linux", target_os = "macos")) {
        assert!(run.press("Pop out node sidebar"));
        run.settle(5);
        let extra = run.app.runner().app().windows().into_iter().find(|w| w.title() == "Nodes and people")
            .expect("separate node window");
        let detached = extra.ui().expect("the detached window opened");
        assert!(detached.reader_view().iter().any(|node| node.name.as_deref() == Some("Lounge")));
        assert!(run.el("Lounge", &[Role::Button, Role::Tab, Role::ListItem]).is_none());
        extra.close();
        run.settle(5);
        assert!(run.el("Lounge", &[Role::Button, Role::Tab, Role::ListItem]).is_some(), "closing redocks on the saved side");
        assert!(bounds(&run, "Lounge").min.x > 850.0);
    }

    let hub = run.session(|s| s.roster_id).expect("the open hub");
    assert!(run.fs.with(|m| m.in_voice()), "the host selected voice explicitly");
    run.fs.act(|m| {
        m.leave_session();
        m.open_space(hub);
    });
    run.settle(8);
    assert_eq!(run.session(|s| s.roster_id), Some(hub));
    assert!(run.session(|s| !s.voice_on && s.rooms.voice_room_of(s.own_leaf).is_none()));
    assert_eq!(run.session(|s| s.current_text_room), lounge);
    assert_eq!(run.session(|s| s.draft.clone()), "lounge draft");
    assert_eq!(run.session(|s| s.compose.node_drafts.get(&original).cloned()), Some("first draft".into()));
    assert!(!run.fs.with(freespeak_ui::home::shown), "restore the chat, not Home");
    let file = run.session(|s| s.session_dir.join("text-workspace.bin"));
    let sealed = std::fs::read(file).expect("workspace saved on this device");
    assert!(!sealed.windows(b"lounge draft".len()).any(|w| w == b"lounge draft"));
    run.fs.act(|m| {
        m.theme_arg = None;
        m.change_settings(|s| s.ui_theme = "notebook".into());
    });
    run.settle(4);
    assert_eq!(run.fs.with(|m| freespeak_ui::themes::current(m).id), "notebook");
    assert_eq!(run.session(|s| s.current_text_room), lounge);
    assert_eq!(run.session(|s| s.draft.clone()), "lounge draft");
    run.app.key(KeyEvent::press(Key::F(6)));
    assert!(run.app.find(Role::MultilineTextInput, "Message").is_some_and(|el| el.is_focused()));
}

#[test]
fn text_reader_resumes_per_node_and_jumps_to_latest() {
    use remedy_ui::core::Vec2;
    let mut run = start("traditional", "1280x800");
    let people = populate(&mut run);
    let (room, hub) = run.session(|s| (s.current_text_room, s.roster_id));
    let lounge = run.room_id("Lounge").unwrap();
    for n in 0..65 {
        add_message(&mut run, room, people[1], "River Crow", &format!("Reading position {n:02}"), 80 - n);
    }
    run.settle(12);
    let scroller = |run: &Run| run.app.find(Role::List, "Messages").expect("text reader")
        .child_elements().into_iter().find(|el| el.info().is_some_and(|i| i.widget == "scroll")).unwrap();
    assert!(run.app.find(Role::Button, "Jump to latest").and_then(|el| el.bounds()).is_none_or(|b| b.height() == 0.0), "{:?}", run.names());
    scroller(&run).scroll_to_exact(Vec2::new(0.0, 320.0));
    run.settle(15);
    assert!(run.has("Jump to latest"));
    let read_before = |run: &Run| {
        run.app.ui().unwrap().scroll_offset(scroller(run).id()).y
    };
    let at = read_before(&run);
    assert!(at > 200.0, "should be reading above the latest at {at}");
    let leaf = people[1];
    run.edit(move |s| freespeak_ui::model::note_incoming_text(s, leaf, room, true));
    add_message(&mut run, room, leaf, "River Crow", "New after the bookmark", 0);
    run.settle(10);
    assert!((read_before(&run) - at).abs() < 70.0);
    assert_eq!(run.session(|s| s.unread.get(&room).copied()), Some(1));
    freespeak_ui::stage::open_text(&run.fs, lounge);
    run.settle(8);
    assert_eq!(run.session(|s| s.unread.get(&room).copied()), Some(1));
    freespeak_ui::stage::open_text(&run.fs, room);
    run.settle(25);
    assert!((read_before(&run) - at).abs() < 95.0, "bookmark should return to the same message");
    assert!(run.has("1 unread"));
    run.fs.act(|m| m.change_settings(|s| s.ui_theme = "notebook".into()));
    run.settle(24);
    assert!(run.has("Jump to latest"));
    assert!(run.has("1 unread"));
    run.fs.act(|m| {
        m.leave_session();
        m.open_space(hub.unwrap());
    });
    run.settle(16);
    assert_eq!(run.session(|s| s.current_text_room), room);
    assert_eq!(run.session(|s| s.unread.get(&room).copied()), Some(1));
    assert!(run.press("Jump to latest"));
    assert_eq!(run.session(|s| s.unread.get(&room).copied()), None);
}

#[test]
fn reading_state_and_retained_history_survive_a_fresh_model() {
    use freespeak_core::rooms::RoomOp;
    use freespeak_ui::{logic::GuiLaunch, model::{Live, Model}};
    use remedy_ui::core::Vec2;

    let mut run = start("traditional", "1280x800");
    let (room, hub) = run.session(|s| (s.current_text_room, s.roster_id.unwrap()));
    freespeak_ui::stage::open_text(&run.fs, room);
    run.session(|s| {
        let Live::Host(host) = &s.live else { panic!("host fixture") };
        host.apply_room_op(RoomOp::SetHistory { id: room, on: true }).unwrap();
        for n in 0..70 {
            host.send_chat_in(&format!("Kept in history {n:02}"), room).unwrap();
        }
    });
    run.settle(15);
    let scroll = run.app.find(Role::List, "Messages").unwrap().child_elements().into_iter()
        .find(|el| el.info().is_some_and(|i| i.widget == "scroll")).unwrap();
    scroll.scroll_to_exact(Vec2::new(0.0, 340.0));
    run.settle(14);
    run.edit(move |s| { s.unread.insert(room, 3); });
    assert!(run.has("Jump to latest"));
    run.fs.act(move |m| {
        let data_dir = m.data_dir.clone();
        m.leave_session();
        let launch = GuiLaunch {
            shot_out: data_dir.join("shots"), data_dir, smoke: true, shot_tour: false,
            invite: None, start_minimized: false, auto_join: false, theme: None,
        };
        *m = Model::new(launch);
        m.open_space(hub);
    });
    run.settle(65);
    assert_eq!(run.session(|s| s.roster_id), Some(hub));
    assert_eq!(run.session(|s| s.unread.get(&room).copied()), Some(3), "{} retained lines, {:?}",
        run.session(|s| s.messages.len()), run.names().into_iter().filter(|(_, name)| name.starts_with("Kept in history") || name == "Jump to latest").collect::<Vec<_>>());
    assert!(run.has("Kept in history 0"), "the bookmark page was recovered from the hub's retained history");
    assert!(run.press("Jump to latest"));
    assert!(run.has("Kept in history 69"));
    assert_eq!(run.session(|s| s.unread.get(&room).copied()), None);
}

fn chat_and_sharing_panel_placement() {
    use freespeak_core::settings::{PanelDock, Settings};
    let mut run = start("traditional", "1280x800");
    populate(&mut run);
    let choose = |run: &mut Run, button, item| {
        assert!(run.app.press(Role::Button, button), "missing {button}: {:?}", run.names());
        run.settle(2);
        assert!(run.app.press(Role::MenuItem, item), "{:?}", run.names());
        run.settle(4);
    };
    choose(&mut run, "Chat panel options", "Move panel right");
    assert_eq!(run.fs.with(|m| m.settings.chat_panel.dock), PanelDock::Right);
    let options = run.app.find(Role::Button, "Chat panel options").and_then(|el| el.bounds()).expect("docked chat");
    assert!(options.min.x > 960.0, "{options:?}");

    run.edit(|s| s.share.open_panel());
    run.settle(3);
    choose(&mut run, "Screen sharing panel options", "Move panel left");
    assert_eq!(run.fs.with(|m| m.settings.share_panel.dock), PanelDock::Left);
    let options = run.app.find(Role::Button, "Screen sharing panel options").and_then(|el| el.bounds()).expect("docked share");
    assert!(options.max.x < 400.0, "{options:?}");

    if cfg!(any(windows, target_os = "linux", target_os = "macos")) {
        use remedy_ui::core::{Point, Size};
        use remedy_ui::host::Host as _;
        let previous = run.app.host().window_ids();
        choose(&mut run, "Chat panel options", "Pop out");
        let floating = run.app.host().window_ids().into_iter().find(|id| !previous.contains(id)).expect("chat window");
        let size = Size::new(640.0, 510.0);
        let point = Point::new(60.0, 70.0);
        run.app.host().set_position(floating, point).expect("move the chat window");
        run.app.host().user_resize(floating, size);
        run.app.frames(40);
        assert_eq!(run.app.runner().geometry().get("chat-panel"), Some((point, size)));
        choose(&mut run, "Screen sharing panel options", "Pop out");
        for title in ["Chat", "Screen sharing"] {
            let popup = run.app.runner().app().windows().into_iter().find(|w| w.title() == title).expect("the panel popped out");
            assert!(popup.ui().is_some());
            popup.close();
            run.settle(4);
        }
    }
    let file = run.fs.with(|m| freespeak_core::paths::DataDir::new(m.data_dir.clone()).settings());
    let saved = Settings::load(&file).expect("saved settings");
    assert_eq!(saved.chat_panel.dock, PanelDock::Right);
    assert_eq!(saved.share_panel.dock, PanelDock::Left);
    assert!(!saved.chat_panel.floating && !saved.share_panel.floating);
}
