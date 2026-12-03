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
    let settings = bounds(&run, "Settings");
    assert!(lounge.min.x > 850.0 && settings.min.x > lounge.max.x, "{lounge:?} / {settings:?}");
    assert!(run.app.press(Role::Button, "Move node sidebar left"));
    assert!(run.app.press(Role::Button, "Move navigation rail left"));
    run.settle(5);
    let lounge = bounds(&run, "Lounge");
    let settings = bounds(&run, "Settings");
    assert!(lounge.max.x < 400.0 && settings.max.x < lounge.min.x, "{lounge:?} / {settings:?}");
    assert!(run.app.press(Role::Button, "Move node sidebar right"));
    assert!(run.app.press(Role::Button, "Move navigation rail right"));
    run.settle(5);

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

#[test]
fn multiline_writing_keeps_enter_in_the_draft_until_the_send_shortcut() {
    use remedy_ui::input::{Key, KeyEvent, Modifiers};
    use freespeak_ui::model::ChatLine;
    let mut run = start("traditional", "1280x800");
    let room = run.session(|s| s.current_text_room);
    freespeak_ui::stage::open_text(&run.fs, room);
    run.settle(3);
    let field = run.app.find(Role::MultilineTextInput, "Message").unwrap();
    field.focus();
    run.app.type_text("First paragraph");
    run.fs.act(|m| m.change_settings(|s| s.enter_newline = true));
    run.settle(2);
    let enter = |run: &mut Run, modifiers| run.app.key(KeyEvent::press(Key::Enter).with_modifiers(modifiers));
    enter(&mut run, Modifiers::NONE);
    run.app.type_text("Second paragraph");
    let message = "First paragraph\nSecond paragraph";
    assert_eq!(run.session(|s| s.draft.clone()), message);
    let primary = Modifiers::primary(run.app.ui().unwrap().platform());
    let mut composing = KeyEvent::press(Key::Enter).with_modifiers(primary);
    composing.composing = true;
    run.app.key(composing);
    let mut repeat = KeyEvent::press(Key::Enter).with_modifiers(primary);
    repeat.repeat = true;
    run.app.key(repeat);
    assert_eq!(run.session(|s| s.draft.clone()), message);
    enter(&mut run, primary);
    run.settle(5);
    assert!(run.session(|s| s.draft.is_empty()));
    assert_eq!(run.session(|s| s.messages.iter().filter(|e| matches!(&e.line, ChatLine::Text(m) if m.text == message)).count()), 1);
    run.fs.act(|m| m.change_settings(|s| s.enter_newline = false));
    run.settle(2);
    run.app.type_text("Default");
    enter(&mut run, Modifiers::SHIFT);
    run.app.type_text("again");
    assert_eq!(run.session(|s| s.draft.clone()), "Default\nagain");
    enter(&mut run, Modifiers::NONE);
    run.settle(3);
    assert!(run.session(|s| s.draft.is_empty()));
}

#[test]
fn text_node_pins_survive_reopening_and_cycle_in_hub_order() {
    use remedy_ui::input::{Key, KeyEvent, Modifiers};
    let mut run = start("traditional", "1280x800");
    populate(&mut run);
    let hub = run.session(|s| s.roster_id.unwrap());
    let lounge = run.room_id("Lounge").unwrap();
    let other = run.room_id("Off-topic").unwrap();
    let action = |run: &mut Run, name: &str| {
        assert!(run.app.press(Role::Button, "Chat panel options"));
        assert!(run.app.press(Role::MenuItem, "Text nodes"));
        assert!(run.app.press(Role::MenuItem, name));
        run.settle(3);
    };
    let first = |run: &Run| run.fs.with(|m| freespeak_ui::views::session::side_view(m).unwrap().text[0].room.id);
    assert!(run.app.press(Role::Button, "Options for text node Off-topic"));
    assert!(run.app.press(Role::MenuItem, "Pin this text node"));
    run.settle(3);
    assert_eq!(first(&run), other);
    freespeak_ui::stage::open_text(&run.fs, lounge);
    run.settle(3);
    action(&mut run, "Pin this text node");
    assert_eq!(first(&run), lounge);
    run.fs.act(|m| { m.leave_session(); m.open_space(hub); });
    run.settle(10);
    assert_eq!(first(&run), lounge);
    assert!(run.app.press(Role::Button, "Chat panel options"));
    assert!(run.app.press(Role::MenuItem, "Text nodes"));
    assert!(run.app.press(Role::MenuItem, "Go to text node"));
    let choices: Vec<_> = run.names().into_iter().filter_map(|(role, name)| (role == Role::MenuItem).then_some(name)).collect();
    let lounge_choice = choices.iter().find(|name| name.starts_with("Lounge · Pinned")).unwrap_or_else(|| panic!("{choices:?}"));
    assert!(run.app.press(Role::MenuItem, lounge_choice));
    run.settle(3);
    for expected in [other, lounge] {
        let mut key = KeyEvent::press(Key::ArrowDown);
        key.modifiers = Modifiers { alt: true, shift: true, ..Modifiers::NONE };
        run.app.key(key);
        run.settle(3);
        assert_eq!(run.session(|s| s.current_text_room), expected);
    }
    action(&mut run, "Unpin this text node");
    assert_eq!(first(&run), other);
}

#[test]
fn docked_chat_resizes_the_transcript_on_wide_and_narrow_windows() {
    use freespeak_core::settings::PanelDock;
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    for (size, wide) in [("1280x800", true), ("420x800", false)] {
        let mut run = start("traditional", size);
        populate(&mut run);
        run.fs.act(|m| m.change_settings(|s| s.chat_panel.dock = PanelDock::Right));
        run.settle(4);
        let bounds = |run: &Run| run.app.find(Role::List, "Messages").unwrap().bounds().unwrap();
        let before = bounds(&run);
        run.fs.act(|m| m.change_settings(|s| { s.chat_dock_width = 480; s.chat_stack_percent = 55; }));
        run.settle(4);
        let after = bounds(&run);
        if wide {
            assert!((after.width() - before.width() - 180.0).abs() < 2.0, "{before:?} -> {after:?}");
        } else {
            assert!(after.height() > before.height() + 80.0, "{before:?} -> {after:?}");
            assert!((after.width() - before.width()).abs() < 2.0);
        }
    }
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
    assert!(run.app.press(Role::Button, "Move panel right"));
    run.settle(4);
    assert_eq!(run.fs.with(|m| m.settings.chat_panel.dock), PanelDock::Right);
    let options = run.app.find(Role::Button, "Chat panel options").and_then(|el| el.bounds()).expect("docked chat");
    let rail = run.app.find(Role::Group, "Places").and_then(|el| el.bounds()).expect("navigation rail");
    assert!(options.min.x >= rail.min.x - 300.0 && options.max.x <= rail.min.x, "{options:?} / {rail:?}");

    // The form as it opens, without asking this computer for its displays: a build machine
    // may have none, and then only a notice shows.
    run.edit(|s| {
        s.share.dialog = Some(freespeak_ui::share::Dialog { gpus: Vec::new(), display: None, windows: Vec::new(), window: None, sound: false, to: None, system_picker: true });
    });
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

#[test]
fn an_attached_share_resizes_without_covering_the_composer() {
    use freespeak_core::settings::Settings;
    use remedy_ui::core::Point;
    use remedy_ui::input::{Buttons, Key, KeyEvent, PointerEvent, PointerPhase};
    let mut run = start("traditional", "1280x800");
    let people = populate(&mut run);
    let room = run.session(|s| s.current_text_room);
    freespeak_ui::stage::open_text(&run.fs, room);
    run.edit(move |s| s.share.tour_picture(people[1], 16, 9, [24, 60, 96, 255].repeat(16 * 9)));
    run.settle(8);
    if std::env::var_os("FREESPEAK_SHOTS").is_some() {
        run.shot(&shots_dir().join("traditional-share-viewer.png"));
    }
    let options = run.app.reader_view().into_iter().filter(|n| {
        n.role == Role::Button && n.name.as_deref() == Some("Screen sharing panel options")
    }).count();
    assert_eq!(options, 1, "the viewer supplies its own placement controls");
    let grip = run.app.find(Role::Slider, "Resize shared screen").expect("share separator");
    let initial = grip.bounds().unwrap();
    let ui = run.app.ui().unwrap();
    let at = Point::new((initial.min.x + initial.max.x) * 0.5, (initial.min.y + initial.max.y) * 0.5);
    let moved = Point::new(at.x, at.y + 90.0);
    ui.pointer(&PointerEvent::new(PointerPhase::Down, at));
    ui.pointer(&PointerEvent::new(PointerPhase::Move, moved).with_buttons(Buttons::PRIMARY));
    run.settle(3);
    ui.pointer(&PointerEvent::new(PointerPhase::Up, moved));
    run.settle(4);
    assert!(grip.bounds().unwrap().min.y > initial.min.y + 45.0, "mouse drag moves the divider");

    grip.focus();
    run.app.key(KeyEvent::press(Key::End));
    run.settle(4);
    let bottom = grip.bounds().unwrap().max.y;
    let composer = run.app.find(Role::MultilineTextInput, "Message").expect("composer");
    let composer = composer.bounds().unwrap();
    assert!(composer.min.y >= bottom, "chat remains below the share: grip ends at {bottom}, composer is {composer:?}");
    run.app.key(KeyEvent::press(Key::Home));
    run.settle(4);
    assert!(grip.bounds().unwrap().max.y < bottom - 45.0, "keyboard shrinks the picture");
    let file = run.fs.with(|m| freespeak_core::paths::DataDir::new(m.data_dir.clone()).settings());
    assert_eq!(Settings::load(&file).unwrap().share_stage_percent, 18);
}


#[test]
fn saved_workspaces_switch_panel_layout_from_the_rail_without_leaving_the_node() {
    use freespeak_core::settings::{PanelDock, PanelPlacement, Settings, WorkspaceLayout};
    use freespeak_ui::fs::Overlay;
    use remedy_ui::input::{Key, KeyEvent};

    let mut run = start("traditional", "1280x800");
    let room = run.session(|s| s.current_text_room);
    freespeak_ui::stage::open_text(&run.fs, room);
    let configure = |run: &Run, right, height, chat, share| {
        run.fs.act(|m| m.change_settings(|s| {
            s.navigation_right = right;
            s.nodes_right = right;
            s.share_left = !right;
            s.ring_hidden = right;
            s.share_stage_percent = height;
            s.chat_panel = chat;
            s.share_panel = share;
        }));
        run.fs.share_stage_percent.set(f32::from(height));
    };
    let dock = |side| PanelPlacement { dock: side, floating: false };
    configure(&run, false, 48, dock(PanelDock::Right), dock(PanelDock::Left));
    let calls = run.fs.with(|m| WorkspaceLayout::capture(&m.settings));
    freespeak_ui::stage::open_theme_picker(&run.fs);
    run.settle(4);
    assert!(run.app.press(Role::Button, "Panel layout"), "{:?}", run.names());
    let save = |run: &mut Run, name| {
        assert!(run.app.press(Role::Button, "Save current layout"), "{:?}", run.names());
        run.settle(2);
        let name_field = run.app.find(Role::TextInput, "Workspace name").expect("workspace name");
        name_field.focus();
        run.app.type_text(name);
        run.app.key(KeyEvent::press(Key::Enter));
        run.settle(3);
    };
    save(&mut run, "Calls");
    save(&mut run, "Calls");
    assert!(run.has("A workspace already has that name."));
    run.app.key(KeyEvent::press(Key::Escape));

    configure(&run, true, 25, dock(PanelDock::Left), dock(PanelDock::Right));
    let streams = run.fs.with(|m| WorkspaceLayout::capture(&m.settings));
    save(&mut run, "Streams");
    assert!(run.app.press(Role::Button, "Workspace options for Streams"));
    assert!(run.app.press(Role::MenuItem, "Rename"));
    run.settle(2);
    run.app.type_text("Watching");
    run.app.key(KeyEvent::press(Key::Enter));
    run.settle(3);
    assert!(run.fs.with(|m| m.settings.workspaces.iter().any(|item| item.name == "Watching")));

    run.fs.overlay.set(Overlay::None);
    run.edit(|s| s.draft = "An unsent note".to_owned());
    run.settle(4);
    let pick = |run: &mut Run, name| {
        assert!(run.app.press(Role::Button, "Workspaces"), "{:?}", run.names());
        assert!(run.app.press(Role::MenuItem, name), "{:?}", run.names());
        run.settle(3);
    };
    pick(&mut run, "Calls");
    assert_eq!(run.fs.with(|m| WorkspaceLayout::capture(&m.settings)), calls);
    assert_eq!(run.fs.share_stage_percent.get_untracked().unwrap(), 48.0);
    assert_eq!(run.session(|s| s.current_text_room), room);
    assert_eq!(run.session(|s| s.draft.clone()), "An unsent note");
    pick(&mut run, "Watching");
    assert_eq!(run.fs.with(|m| WorkspaceLayout::capture(&m.settings)), streams);
    assert_eq!(run.fs.share_stage_percent.get_untracked().unwrap(), 25.0);
    let file = run.fs.with(|m| freespeak_core::paths::DataDir::new(m.data_dir.clone()).settings());
    let settings = Settings::load(&file).unwrap();
    assert_eq!(settings.workspaces.len(), 2);
    assert_eq!(WorkspaceLayout::capture(&settings), streams);
    assert_eq!(settings.ui_theme, "traditional");

    configure(&run, true, 31, dock(PanelDock::Left), dock(PanelDock::Right));
    freespeak_ui::stage::open_theme_picker(&run.fs);
    run.settle(4);
    if run.app.find(Role::Button, "Save current layout").is_none() {
        assert!(run.app.press(Role::Button, "Panel layout"));
    }
    assert!(run.app.press(Role::Button, "Workspace options for Watching"));
    assert!(run.app.press(Role::MenuItem, "Update from current layout"));
    assert!(run.app.press(Role::Button, "Workspace options for Calls"));
    assert!(run.app.press(Role::MenuItem, "Remove"));
    assert!(run.app.press(Role::Button, "Remove"));
    run.settle(3);
    let saved = Settings::load(&file).unwrap().workspaces;
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].name, "Watching");
    assert_eq!(saved[0].layout.share_stage_percent, 31);
}

#[test]
fn compact_voice_bar_keeps_primary_controls_together_on_a_phone() {
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    let mut run = start("traditional", "400x800");
    populate(&mut run);
    freespeak_ui::stage::set_mode(&run.fs, freespeak_core::voice::VoiceMode::Vad);
    run.settle(4);

    let bounds = |run: &Run, label| {
        run.app.find(Role::Button, label).unwrap().bounds().unwrap()
    };
    let mic = bounds(&run, "Mic on");
    assert!((mic.center().y - bounds(&run, "Deafen").center().y).abs() < 4.0);
    assert!((mic.center().y - bounds(&run, "VAD").center().y).abs() < 4.0);
    if freespeak_video::sharing_supported() {
        assert!((mic.center().y - bounds(&run, "Share screen").center().y).abs() < 4.0);
    }

    if std::env::var_os("FREESPEAK_THEME_SHOTS").is_some() {
        run.shot(&shots_dir().join("compact-voice-toolbar.png"));
    }

    assert!(run.app.press(Role::Button, "Mic on"));
    run.settle(2);
    assert!(run.app.find(Role::Button, "Mic off").is_some());
    assert!(run.app.press(Role::Button, "Deafen"));
    run.settle(2);
    assert!(run.session(|s| s.deafened));
    assert!(run.app.press(Role::Button, "VAD"));
    run.settle(3);
    assert!(run.app.press(Role::MenuItemRadio, "PTT"));
    run.settle(3);
    assert!(run.app.find(Role::Button, "PTT").is_some());
    assert!(run.app.find(Role::Button, "Hold to talk").is_some());
    assert!(run.app.press(Role::Button, "PTT"));
    run.settle(3);
    let ptt = run.app.find(Role::MenuItemRadio, "PTT").unwrap();
    assert_eq!(ptt.info().unwrap().semantics.unwrap().checked_state(), Some(true));
    if std::env::var_os("FREESPEAK_THEME_SHOTS").is_some() {
        run.shot(&shots_dir().join("compact-voice-mode-menu.png"));
    }
}


#[test]
fn navigation_rail_and_node_sidebar_can_collapse_on_desktop_and_phone() {
    use freespeak_core::settings::Settings;

    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    for (size, desktop) in [("1280x800", true), ("400x800", false)] {
        let mut run = start("traditional", size);
        populate(&mut run);
        run.settle(3);

        let rail_width = |run: &Run| run.app.find(Role::Group, "Places").unwrap().bounds().unwrap().width();
        let expanded = rail_width(&run);
        assert!(run.press("Collapse navigation rail"));
        assert!(rail_width(&run) < expanded);
        assert!(!run.has("Visit the Nook"));
        assert!(run.app.find(Role::MultilineTextInput, "Message").is_some());
        let saved = run.fs.with(|m| Settings::parse(&m.settings.to_text()));
        assert!(saved.navigation_collapsed);

        if !desktop && std::env::var_os("FREESPEAK_THEME_SHOTS").is_some() {
            run.shot(&shots_dir().join("collapsed-navigation-phone.png"));
        }

        if desktop {
            assert!(run.press("Collapse node sidebar"));
            assert!(!run.has("Add a node"));
            let saved = run.fs.with(|m| Settings::parse(&m.settings.to_text()));
            assert!(saved.nodes_collapsed);
            assert!(run.press("Expand node sidebar"));
        } else {
            assert!(run.app.press(Role::Button, "Nodes"));
            run.settle(3);
            assert!(run.has("Add a node"));
            assert!(run.press("Collapse node sidebar"));
            assert!(!run.has("Add a node"));
            assert!(run.app.press(Role::Button, "Nodes"));
            run.settle(3);
        }
        assert!(run.has("Add a node"));
        if !desktop {
            assert!(run.press("Collapse node sidebar"));
        }
        assert!(run.press("Expand navigation rail"), "{size}: {:?}", run.names());
        assert_eq!(rail_width(&run), expanded);
        assert!(run.has("Visit the Nook"));
        let failures = run.app.ui().unwrap().failures();
        assert!(failures.is_empty(), "{size}: {failures:?}");
    }
}


#[test]
fn compact_node_controls_disclose_the_form_and_keep_delete_in_the_menu() {
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    let mut run = start("traditional", "1280x800");
    populate(&mut run);
    run.settle(3);

    assert!(run.app.find(Role::TextInput, "Node name").is_none());
    assert!(run.app.find(Role::Button, "Delete this node").is_none());
    assert!(run.press("Add a node"));
    assert!(run.app.find(Role::TextInput, "Node name").is_some());
    assert!(run.press("Add a node"));
    assert!(run.app.find(Role::TextInput, "Node name").is_none());

    assert!(run.press("Options for text node General"));
    assert!(run.app.find(Role::MenuItem, "Rename node").is_some());
    assert!(run.app.find(Role::MenuItem, "Delete this node").is_none());
    run.app.key(remedy_ui::input::KeyEvent::press(remedy_ui::input::Key::Escape));
    run.settle(2);
    assert!(run.press("Options for text node Off-topic"));
    assert!(run.app.find(Role::MenuItem, "Copy node name").is_some());
    assert!(run.app.press(Role::MenuItem, "Delete this node"));
    run.settle(3);
    assert!(run.app.find(Role::Dialog, "Delete Off-topic?").is_some());
    assert!(run.press("Cancel"));
    assert!(run.room_id("Off-topic").is_some());
}
