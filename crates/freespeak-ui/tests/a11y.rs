//! Every screen of a session passes RemedyUI's accessibility audit (names, roles, actions,
//! contrast, targets, nothing off the window): the room with the ring, the chat with a
//! message, its toolbar and reactions, the emoji and GIF pickers, the share form, the
//! moderation menu, the invite and safety panels, Home's dialogs, and the guide — at the
//! usual window size and at a phone's width. One test, one window size after the other,
//! since the size is read from the environment when a window opens.

use std::path::PathBuf;
use std::time::Duration;

use freespeak_ui::fs::{Fs, Overlay};
use freespeak_ui::logic::GuiLaunch;
use freespeak_ui::model::{HomeModal, Model, Screen};
use remedy_ui::a11y::Role;
use remedy_ui::testing::TestApp;

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp(tag: &str) -> Temp {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("fs-a11y-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    std::fs::write(dir.join("settings.txt"), "onboarded=yes\n").expect("settings");
    Temp(dir)
}

fn audit(app: &mut TestApp, what: &str) {
    app.frames(4);
    let Some(ui) = app.ui() else { unreachable!("the window is open") };
    let problems = remedy_ui::devtools::audit(&ui);
    assert!(problems.is_empty(), "{what}: {problems:?}");
}

fn press(app: &mut TestApp, name: &str) -> bool {
    [Role::Button, Role::Tab, Role::Radio, Role::ListItem, Role::Link].into_iter().any(|r| app.press(r, name))
}

fn every_screen(size: &str) {
    let tmp = temp(size);
    std::env::set_var("FREESPEAK_TEST_SIZE", size);
    let launch = GuiLaunch { data_dir: tmp.0.clone(), smoke: true, shot_tour: false, shot_out: tmp.0.join("shots"), invite: None, start_minimized: false, auto_join: false, theme: None };
    let fs = Fs::new(Model::new(launch));
    let f2 = fs.clone();
    let mut app = TestApp::new(freespeak_ui::app::config(&fs), move |app| {
        let _ = freespeak_ui::app::open(app, &f2);
    });
    audit(&mut app, &format!("{size} Home"));
    for modal in [HomeModal::Join, HomeModal::PasteFriend] {
        let m2 = modal.clone();
        fs.act(move |m| m.home_modal = m2);
        audit(&mut app, &format!("{size} Home dialog {modal:?}"));
        fs.act(|m| m.home_modal = HomeModal::None);
    }
    // Settings, tab by tab: on a phone the tabs go above the page, and nothing in a page
    // (the name row, About's heading) runs past the window.
    fs.overlay.set(Overlay::Settings);
    app.frames(3);
    // The page clips what runs past it, so the audit alone cannot see a squeezed page: on a
    // phone the tabs sit above it and its name field has the room of the window.
    let window = size.split('x').next().and_then(|w| w.parse::<f32>().ok()).unwrap_or(1080.0);
    if window < 600.0 {
        assert!(app.press(Role::Tab, "General"));
        app.frames(3);
        let tab = app.find(Role::Tab, "General").and_then(|e| e.bounds()).expect("the General tab");
        let field = app.find_all(Role::TextInput).into_iter().filter_map(|e| e.bounds()).next().expect("the name field");
        assert!(tab.max.y <= field.min.y, "{size}: the tabs are above the page: {tab:?} / {field:?}");
        assert!(field.max.x <= window && field.width() >= window * 0.5, "{size}: the name field has the window's room: {field:?}");
    }
    // Advanced, with every part open, so the audit sees every setting.
    assert!(app.press(Role::Tab, "Advanced"), "{size}: the Simple/Advanced switch");
    app.frames(2);
    for tab in ["General", "Voice", "Chat", "Appearance", "Graphics", "About"] {
        assert!(app.press(Role::Tab, tab), "{size}: no settings tab {tab}");
        app.frames(2);
        for _ in 0..40 {
            let shut = app.reader_view().into_iter().find(|n| n.role == Role::Button && n.states.contains(&"collapsed"));
            let Some(part) = shut else { break };
            assert!(app.ui().expect("window").accessibility_action(part.id, remedy_ui::a11y::Action::Click));
            app.frames(1);
        }
        audit(&mut app, &format!("{size} settings {tab}"));
    }
    fs.overlay.set(Overlay::None);
    app.frames(2);
    // A space hosted here.
    fs.act(|m| {
        m.host_settings.bind = "127.0.0.1:0".into();
        m.start_host();
    });
    for _ in 0..80 {
        app.frames(2);
        if fs.with(|m| matches!(m.screen, Screen::Session(_))) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(fs.with(|m| matches!(m.screen, Screen::Session(_))), "{size}: the hub started");
    audit(&mut app, &format!("{size} the hub's Home"));
    // A hub opens on its Home, which has no message box; its nodes come a moment later.
    for _ in 0..80 {
        if fs.with(|m| freespeak_ui::stage::rooms_of(m).iter().any(|r| !r.voice)) {
            break;
        }
        app.frames(2);
        std::thread::sleep(Duration::from_millis(50));
    }
    freespeak_ui::stage::open_text(&fs, freespeak_core::rooms::GENERAL_TEXT_ROOM_ID);
    app.frames(6);
    audit(&mut app, &format!("{size} session with the ring"));
    fs.act(|m| {
        if let Screen::Session(s) = &mut m.screen {
            s.draft = "Hello :wave: **bold** https://example.org ||secret||".into();
        }
        m.send_draft();
    });
    for _ in 0..20 {
        app.frames(2);
        std::thread::sleep(Duration::from_millis(30));
    }
    audit(&mut app, &format!("{size} chat with a message"));
    let id = fs.with(|m| match &m.screen {
        Screen::Session(s) => s.messages.iter().rev().find_map(|e| match &e.line {
            freespeak_ui::model::ChatLine::Text(t) => Some(t.msg_id),
            _ => None,
        }),
        _ => None,
    });
    if let Some(id) = id {
        fs.act(move |m| m.react(id, "\u{1F525}".into()));
        app.frames(4);
        audit(&mut app, &format!("{size} a message with a reaction"));
        fs.act(move |m| m.react_picker = Some(id));
        audit(&mut app, &format!("{size} the reaction picker"));
        fs.act(|m| m.react_picker = None);
        app.frames(4);
    }
    for (button, what) in [("Emoji and stickers", "emoji picker"), ("Attach", "message menu"), ("Hub menu", "hub menu")] {
        assert!(press(&mut app, button), "{size}: {button}; on screen: {:?}", app.reader_view().into_iter().filter_map(|n| n.name.map(|s| (n.role, s))).collect::<Vec<_>>());
        audit(&mut app, &format!("{size} {what}"));
        app.key(remedy_ui::input::KeyEvent::press(remedy_ui::input::Key::Escape));
        app.frames(4);
    }
    for (button, entry, what) in [("Attach", "GIFs", "GIF library"), ("Hub menu", "Invite", "invite panel")] {
        assert!(press(&mut app, button), "{size}: {button}");
        app.frames(3);
        assert!(app.press(remedy_ui::a11y::Role::MenuItem, entry), "{size}: {entry}");
        audit(&mut app, &format!("{size} {what}"));
        app.key(remedy_ui::input::KeyEvent::press(remedy_ui::input::Key::Escape));
        app.frames(4);
    }
    fs.act(|m| {
        if let Screen::Session(s) = &mut m.screen {
            s.share.open_panel();
        }
    });
    audit(&mut app, &format!("{size} share form"));
    fs.act(|m| {
        if let Screen::Session(s) = &mut m.screen {
            s.share.close_panel();
        }
    });
    if fs.width.get_untracked().unwrap_or(1080.0) < 720.0 {
        press(&mut app, "Nodes");
        audit(&mut app, &format!("{size} nodes drawer"));
        press(&mut app, "Nodes");
    }
    fs.overlay.set(Overlay::Help);
    audit(&mut app, &format!("{size} guide"));
    fs.overlay.set(Overlay::None);
    fs.act(|m| m.leave_session());
    app.frames(4);
}

#[test]
fn every_screen_passes_the_audit_wide_and_narrow() {
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    every_screen("1080x760");
    every_screen("400x760");
}
