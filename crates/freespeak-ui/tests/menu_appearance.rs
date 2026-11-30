#[path = "theme_metro/support.rs"]
mod support;

use remedy_ui::a11y::Role;
use support::{add_message, populate, start};

#[test]
fn chat_menu_shortcuts_fit_the_open_submenu() {
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    for (theme, skin, size) in [
        ("traditional", "light", "420x800"),
        ("radio", "dark", "1280x800"),
    ] {
        let mut run = start(theme, size);
        let people = populate(&mut run);
        run.fs.act(|m| {
            m.change_settings(|s| {
                s.skin = skin.into();
                s.chat_panel.dock = freespeak_core::settings::PanelDock::Right;
            })
        });
        let room = run.session(|s| s.current_text_room);
        let question = "Can we run through the last song before the show?";
        let original = add_message(&mut run, room, people[1], "River Crow", question, 2);
        let own = run.own_leaf();
        let reply = add_message(
            &mut run,
            room,
            own,
            "You",
            "Yes. I'll bring the setlist.",
            1,
        );
        run.edit(move |s| {
            use freespeak_ui::model::ChatLine;
            let message = s
                .messages
                .iter_mut()
                .find_map(|entry| match &mut entry.line {
                    ChatLine::Text(m) if m.msg_id == reply => Some(m),
                    _ => None,
                })
                .unwrap();
            message.rich = Some(Box::new(
                freespeak_core::bots::RichMessage::new(room, message.text.clone())
                    .unwrap()
                    .reply_to(original),
            ));
        });
        run.settle(4);
        let excerpt = run
            .app
            .find_all(Role::Label)
            .into_iter()
            .find(|el| el.info().is_some_and(|i| i.variant == "quote-excerpt"))
            .expect("reply excerpt in the docked chat");
        let quote_box = excerpt.parent().unwrap().bounds().unwrap();
        let text_box = excerpt.bounds().unwrap();
        assert!(text_box.width() > 0.0 && text_box.max.x <= quote_box.max.x);
        if let Some(dir) = std::env::var_os("FREESPEAK_THEME_SHOTS") {
            run.shot(&std::path::PathBuf::from(dir).join(format!("reply-{theme}-{skin}.png")));
        }
        assert!(run.app.press(Role::Button, "Chat panel options"));
        run.settle(2);
        assert!(run.app.press(Role::MenuItem, "Text nodes"));
        run.app.key(remedy_ui::input::KeyEvent::press(
            remedy_ui::input::Key::ArrowDown,
        ));
        run.settle(3);
        let item = run
            .app
            .find(Role::MenuItem, "Next unread text node")
            .expect("shortcut entry");
        let menu = item.parent().unwrap().bounds().unwrap();
        let mut label = None;
        let mut shortcut = None;
        for child in item.child_elements() {
            match child.info().unwrap().widget {
                "menu_label" => label = child.bounds(),
                "menu_shortcut" => shortcut = child.bounds(),
                _ => {}
            }
        }
        let (label, key) = (label.unwrap(), shortcut.unwrap());
        assert!(
            key.width() > 0.0 && label.max.x <= key.min.x && key.max.x <= menu.max.x,
            "{theme}: {label:?} {key:?} {menu:?}"
        );
        if let Some(dir) = std::env::var_os("FREESPEAK_THEME_SHOTS") {
            run.shot(&std::path::PathBuf::from(dir).join(format!("menu-{theme}-{skin}.png")));
        }
    }
}
