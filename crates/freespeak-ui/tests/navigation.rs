#[path = "theme_metro/support.rs"]
mod support;

use freespeak_ui::fs::Overlay;
use freespeak_ui::model::ChatAction;
use freespeak_ui::stage;
use remedy_ui::a11y::Role;
use remedy_ui::input::{Key, KeyEvent, Modifiers};
use support::{add_message, add_rooms, start};

#[test]
fn shared_navigation_works_on_every_theme_at_phone_width() {
    for theme in freespeak_ui::themes::FINISHED {
        let mut run = start(theme, "360x640");
        add_rooms(&mut run, &[("Indigo work", false), ("Saffron music", true)]);
        let room = run.room_id("Indigo work").expect("text node");
        let general = run.room_id("General").expect("default text node");
        stage::open_text(&run.fs, general);
        run.settle(2);
        run.app.find(Role::MultilineTextInput, "Message").expect("message composer").focus();
        run.app.type_text("General draft stays here");
        run.settle(2);
        let id = add_message(&mut run, room, 22, "Sam", "Local catch-up anchor", 3);
        run.edit(move |s| {
            s.unread.insert(room, 1);
            s.unread_first.insert(room, id);
            s.attention.entry(room).or_default().mentions = 1;
            s.unread.insert(u32::MAX, 99);
        });

        run.app.key(KeyEvent::press(Key::Character("k".into())).with_modifiers(Modifiers::CTRL));
        run.settle(3);
        assert_eq!(run.fs.overlay.get_untracked().ok(), Some(Overlay::QuickSwitch), "{theme}");
        let input = run.app.find(Role::SearchInput, "Filter destinations").expect("switcher search");
        input.focus();
        run.app.type_text("!saffron");
        run.settle(2);
        assert!(run.has("Join Saffron music"), "{theme}");
        assert!(!run.has("Open Indigo work"), "{theme}");
        run.app.key(KeyEvent::press(Key::Escape));
        run.settle(2);
        assert_eq!(run.fs.overlay.get_untracked().ok(), Some(Overlay::None), "{theme}");

        // Clean's rail is folded on a phone.
        if run.app.find(Role::Button, "App menu").is_none() {
            assert!(run.press("Expand navigation rail"), "{theme}");
        }
        assert!(run.menu(&["App menu", "Catch up"]), "{theme}");
        assert!(run.has("1 mention"), "{theme}");
        assert!(!run.has("99 unread"), "unknown node in {theme}");
        assert!(run.press("Jump to first unread in Indigo work"), "{theme}");
        assert_eq!(run.session(|s| s.current_text_room), room, "{theme}");
        for _ in 0..20 {
            if !run.session(|s| s.unread.contains_key(&room)) {
                break;
            }
            run.settle(1);
        }
        assert!(!run.session(|s| s.unread.contains_key(&room)), "{theme}");
        assert!(run.has("Local catch-up anchor"), "{theme}");
        assert_eq!(run.fs.unread_jump.get_untracked().ok().flatten(), None, "{theme}");
        assert!(run.session(|s| s.draft.is_empty()), "draft crossed nodes in {theme}");
        run.app.find(Role::MultilineTextInput, "Message").expect("message composer").focus();
        run.app.type_text("Unsent Indigo draft");
        run.settle(2);
        run.fs.act(move |m| m.do_chat_action(ChatAction::Save { id }));
        assert_eq!(run.fs.with(|m| stage::saved_here(m, room)).len(), 1, "{theme}");
        assert!(run.fs.with(|m| stage::saved_here(m, general)).is_empty(), "{theme}");
        stage::open_text(&run.fs, general);
        assert_eq!(run.session(|s| s.draft.clone()), "General draft stays here", "{theme}");
        stage::open_text(&run.fs, room);
        assert_eq!(run.session(|s| s.draft.clone()), "Unsent Indigo draft", "{theme}");

        run.app.key(KeyEvent::press(Key::Character("f".into())).with_modifiers(Modifiers::CTRL));
        run.settle(3);
        run.app.find(Role::ComboBox, "Show").expect("search mode").focus();
        run.app.key(KeyEvent::press(Key::ArrowUp));
        run.settle(3);
        assert!(run.node("Local catch-up anchor", &[Role::ListItem]).is_some(), "saved result in {theme}");
        assert!(!run.has("Unsent Indigo draft"), "draft in saved results in {theme}");
        run.app.key(KeyEvent::press(Key::Escape));
        run.settle(2);
        run.fs.act(move |m| m.do_chat_action(ChatAction::Save { id }));
        assert!(run.fs.with(|m| stage::saved_here(m, room)).is_empty(), "{theme}");

        freespeak_ui::views::navigation::mark_unread(&run.fs, id);
        assert_eq!(run.session(|s| s.unread_first.get(&room).copied()), Some(id), "{theme}");

        stage::open_text(&run.fs, general);
        run.app.key(KeyEvent::press(Key::Character("k".into())).with_modifiers(Modifiers::CTRL));
        run.settle(3);
        run.app.find(Role::SearchInput, "Filter destinations").expect("switcher search").focus();
        run.app.type_text("indigo");
        run.settle(2);
        assert!(run.has("Open Indigo work"), "{theme}");
        run.app.key(KeyEvent::press(Key::Enter));
        run.settle(3);
        assert_eq!(run.fs.overlay.get_untracked().ok(), Some(Overlay::None), "{theme}");
        assert_eq!(run.session(|s| s.current_text_room), room, "{theme}");
        assert_eq!(run.session(|s| s.draft.clone()), "Unsent Indigo draft", "{theme}");
    }
}


#[test]
fn destination_selection_catch_up_and_favorites_are_direct() {
    let mut run = start("traditional", "960x700");
    add_rooms(&mut run, &[("Indigo One", false), ("Indigo Two", false), ("Indigo Voice", true)]);
    let one = run.room_id("Indigo One").unwrap();
    let two = run.room_id("Indigo Two").unwrap();
    let hub = run.session(|s| s.roster_id.unwrap());
    let name = run.fs.with(|m| m.roster.space(&hub).unwrap().name.clone());
    let open_switcher = KeyEvent::press(Key::Character("k".into())).with_modifiers(Modifiers::CTRL);
    run.app.key(open_switcher.clone());
    run.settle(3);
    run.app.type_text("#indigo");
    run.settle(3);
    assert!(run.has("Open Indigo One") && run.has("Open Indigo Two"));
    assert!(!run.has("Join Indigo Voice"));
    let problems = remedy_ui::devtools::audit(&run.app.ui().unwrap());
    assert!(problems.is_empty(), "{problems:?}");
    run.app.key(KeyEvent::press(Key::ArrowDown));
    run.app.key(KeyEvent::press(Key::ArrowDown));
    run.settle(2);
    assert!(run.app.node(Role::Button, "Open Indigo Two").is_some_and(|node| node.selected == Some(true)));
    assert!(run.app.node(Role::Status, "Indigo Two").is_some());
    if std::env::var_os("FREESPEAK_THEME_SHOTS").is_some() {
        run.shot(&support::shots_dir().join("quick-switcher.png"));
    }
    run.app.key(KeyEvent::press(Key::Enter));
    run.settle(4);
    assert_eq!(run.session(|s| s.current_text_room), two);

    run.edit(move |s| {
        s.unread.insert(one, 3);
        s.attention.entry(one).or_default().mentions = 1;
    });
    assert!(run.menu(&["App menu", "Catch up"]));
    assert!(run.app.press(Role::Button, "Mark Indigo One as read"));
    assert!(!run.session(|s| s.unread.contains_key(&one) || s.attention.contains_key(&one)));
    assert_eq!(run.session(|s| s.current_text_room), two);
    assert_eq!(run.fs.overlay.get_untracked().ok(), Some(Overlay::CatchUp));
    run.app.key(KeyEvent::press(Key::Escape));
    run.settle(3);

    let open_menu = KeyEvent::press(Key::F(10)).with_modifiers(Modifiers { shift: true, ..Default::default() });
    run.app.find(Role::Button, &name).expect("hub tile").focus();
    run.app.key(open_menu.clone());
    assert!(run.app.press(Role::MenuItem, &format!("Add {name} to favorites")));
    run.settle(3);
    let data = run.fs.with(|m| m.data_dir.clone());
    let (favorites, _): (Vec<[u8; 16]>, Vec<[u8; 16]>) =
        serde_json::from_slice(&std::fs::read(data.join("navigation.json")).unwrap()).unwrap();
    assert!(favorites.contains(&hub));
    run.app.find(Role::Button, &name).expect("hub tile").focus();
    run.app.key(open_menu);
    assert!(run.app.press(Role::MenuItem, &format!("Remove {name} from favorites")));
}


#[test]
fn personal_node_shortcuts_pin_and_search_without_renaming_the_node() {
    let mut run = start("traditional", "960x700");
    add_rooms(&mut run, &[("Planning", false)]);
    let room = run.room_id("Planning").unwrap();
    let general = run.room_id("General").unwrap();
    let hub = run.session(|s| s.roster_id.unwrap());
    stage::open_text(&run.fs, general);
    run.settle(3);
    let menu = |run: &mut support::Run| {
        run.el("Planning", &[Role::ListItem, Role::Button]).expect("Planning node").focus();
        run.app.key(KeyEvent::press(Key::F(10)).with_modifiers(Modifiers { shift: true, ..Default::default() }));
        assert!(run.app.press(Role::MenuItem, "Personal shortcuts"), "{:?}", run.names());
    };
    menu(&mut run);
    assert!(run.app.press(Role::MenuItem, "Pin node"));
    run.settle(2);
    menu(&mut run);
    assert!(run.app.press(Role::MenuItem, "Personal label"));
    run.settle(2);
    run.app.type_text("Design desk");
    run.app.key(KeyEvent::press(Key::Enter));
    run.settle(3);
    assert_eq!(run.session(|s| s.rooms.room(room).unwrap().name.clone()), "Planning");
    let file = run.fs.with(|m| freespeak_core::paths::DataDir::new(m.data_dir.clone()).settings());
    let saved = freespeak_core::settings::Settings::load(&file).unwrap();
    assert_eq!(saved.node_shortcuts.get(&(hub, room)).unwrap().label, "Design desk");
    assert!(saved.node_shortcuts.get(&(hub, room)).unwrap().pinned);

    run.app.key(KeyEvent::press(Key::Character("k".into())).with_modifiers(Modifiers::CTRL));
    run.settle(3);
    assert!(run.app.press(Role::ComboBox, "Show"));
    assert!(run.app.press(Role::Option, "Pinned nodes"));
    run.settle(2);
    assert!(run.has("Open Design desk"), "{:?}", run.names());
    assert!(!run.has("Open General"));
    assert!(run.has("Planning"));
    run.app.find(Role::SearchInput, "Filter destinations").unwrap().focus();
    run.app.type_text("Planning");
    run.settle(2);
    assert!(run.has("Open Design desk"));
    assert!(run.app.press(Role::Button, "Open Design desk"));
    assert_eq!(run.session(|s| s.current_text_room), room);
}
