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
        run.app.type_text("saffron");
        run.settle(2);
        assert!(run.has("Join Saffron music"), "{theme}");
        assert!(!run.has("Open Indigo work"), "{theme}");
        run.app.key(KeyEvent::press(Key::Escape));
        run.settle(2);
        assert_eq!(run.fs.overlay.get_untracked().ok(), Some(Overlay::None), "{theme}");

        assert!(run.press("Catch up (Ctrl+Shift+K)"), "{theme}");
        assert!(run.has("1 mention"), "{theme}");
        assert!(!run.has("99 unread"), "unknown node in {theme}");
        assert!(run.press("Jump to first unread in Indigo work"), "{theme}");
        assert_eq!(run.session(|s| s.current_text_room), room, "{theme}");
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
