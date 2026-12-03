//! The River theme's own interactions (docs/design/themes.md, "River"): messages are stones
//! on a timeline; keys and the wheel move back through history and "Back to now" returns;
//! reaching the oldest stone asks the host for older messages, which then flow in (two
//! devices: a host and a member); branches enter their rooms; the pier holds your voice
//! room's people as sliders of their volume for you; crowded, empty and right-to-left
//! spaces stay inside the window. With `FREESPEAK_THEME_SHOTS=<dir>` it saves
//! `river-desktop.png` and `river-phone.png`.

#[path = "theme_terrarium/support.rs"]
mod support;

use std::time::Duration;

use freespeak_core::rooms::RoomOp;
use freespeak_ui::fs::Fs;
use freespeak_ui::logic::GuiLaunch;
use freespeak_ui::model::{ChatLine, Live, Model, Screen};
use freespeak_ui::stage;
use remedy_ui::a11y::Role;
use remedy_ui::input::{Key, KeyEvent};
use remedy_ui::testing::TestApp;
use support::*;

const ID: &str = "river";
const RIVER: &str = "Messages, oldest on the left";

fn stones(app: &TestApp) -> Vec<String> {
    app.reader_view().into_iter().filter(|n| n.role == Role::ListItem).filter_map(|n| n.name).collect()
}

/// Focuses the river and presses `key` on it.
fn key_on_river(app: &mut TestApp, key: Key) {
    if let Some(river) = app.find(Role::List, RIVER) {
        river.focus();
    }
    app.frames(1);
    app.key(KeyEvent::press(key));
}

#[test]
fn river_interactions() {
    let mut s = Session::open(ID, "1280x800");
    let rooms = s.populate(2, 0);
    for r in &rooms {
        assert!(s.has(&r.name), "node {:?} is a branch", r.name);
    }
    assert!(stones(&s.app).iter().any(|n| n.contains("GG")), "the newest message is a stone: {:?}", stones(&s.app));
    // Back through history: Home goes to the oldest stone; "Back to now" comes back.
    key_on_river(&mut s.app, Key::Home);
    s.settle(4);
    assert!(stones(&s.app).iter().any(|n| n.contains("Anyone in the Lounge")), "the oldest stone is in view: {:?}", stones(&s.app));
    assert!(s.press_named("Back to now"), "a way back to now once scrolled");
    s.settle(4);
    assert!(!s.has("back to now"), "and it goes once there");
    // A branch enters its room.
    let afk = s.room("AFK");
    assert!(s.press_named("AFK, voice node"));
    s.settle(6);
    assert_eq!(s.my_voice_room(), Some(afk));
    let off = s.room("Off-topic");
    assert!(s.press_named("Off-topic, text node"));
    assert_eq!(s.fs.with(|m| stage::now_of(m).map(|n| n.text_room)), Some(off));
    // The pier: others on it are sliders.
    assert!(s.press_named("Stage, voice node"));
    s.settle(6);
    let cedar = s.leaf_of("Cedar Finch");
    let v0 = s.volume(cedar);
    assert!(s.slide("Cedar Finch", true), "Cedar Finch is on the pier");
    assert!(s.volume(cedar) > v0);
    let before = s.muted();
    assert!(s.press_named("Mic o"));
    assert_ne!(s.muted(), before);
    s.audit_clean("river populated");
}

#[test]
fn river_crowds_empties_and_right_to_left() {
    crowds_empties_and_right_to_left("1280x800");
}

/// The size the app opens at: the river is shorter, and the pier's people scroll on it.
#[test]
fn river_crowds_at_the_default_window_size() {
    crowds_empties_and_right_to_left("1080x760");
}

fn crowds_empties_and_right_to_left(size: &str) {
    let mut s = Session::open(ID, size);
    s.audit_clean("river empty");
    s.populate(40, 16);
    assert!(s.press_named("Stage, voice node"));
    s.settle(6);
    assert!(s.has("more:"), "a crowded pier counts the rest");
    for r in s.fs.with(stage::rooms_of) {
        assert!(s.has(&r.name), "node {:?} is a branch", r.name);
    }
    s.audit_clean("river crowded");
    s.rtl();
    s.audit_clean("river right to left");
    s.ltr();
}

#[test]
fn river_pictures() {
    pictures(ID);
}

/// Two devices: the host keeps history for General and sends 120 messages; a member joins
/// in River; taking the river back to its oldest stone fetches older messages from the
/// host, which flow in as stones.
#[test]
fn scrolling_the_river_back_fetches_older_messages() {
    // The host only hosts: Traditional in a small window draws fast, so the frames it
    // turns while the member works cost little.
    let mut host = Session::open("traditional", "480x640");
    let general = host.fs.with(|m| stage::now_of(m).map(|n| n.text_room)).unwrap_or(1);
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
    for i in 0..120 {
        stage::send(&host.fs, &format!("history line {i:03}"));
        if i % 20 == 0 {
            host.settle(1);
        }
    }
    host.settle(10);

    // The member: a data folder of their own, joining with the invite, shown in River.
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("fs-river-member-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("member dir");
    std::fs::write(dir.join("settings.txt"), "onboarded=yes\nui_theme=river\ndisplay_name=Member Moth\n").expect("settings");
    let launch = GuiLaunch { data_dir: dir.clone(), smoke: true, shot_tour: false, shot_out: dir.join("shots"), invite: Some(invite), start_minimized: false, auto_join: true, theme: None };
    let fs = Fs::new(Model::new(launch));
    let f2 = fs.clone();
    std::env::set_var("FREESPEAK_TEST_SIZE", "1280x800");
    let mut app = TestApp::new(freespeak_ui::app::config(&fs), move |app| {
        let _ = freespeak_ui::app::open(app, &f2);
    });
    let member = |fs: &Fs| fs.with(|m| matches!(&m.screen, Screen::Session(s) if matches!(s.live, Live::Client(_))));
    for _ in 0..200 {
        app.frames(2);
        host.settle(1);
        if member(&fs) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(member(&fs), "the member joined");
    // A first join shows the safety numbers large for a few seconds; let them fold away
    // into their chip before reading the river.
    app.frames(2);
    app.host().advance(freespeak_ui::views::safety_intro::SHOWN_FOR + Duration::from_secs(1));
    app.frames(4);
    assert!(app.find(Role::Dialog, "Safety numbers").is_none(), "the safety numbers folded away");
    stage::open_text(&fs, general);
    let count = |fs: &Fs| {
        fs.with(|m| match &m.screen {
            Screen::Session(s) => s.messages.iter().filter(|e| matches!(&e.line, ChatLine::Text(t) if t.text.starts_with("history line"))).count(),
            _ => 0,
        })
    };
    // The room's recent messages arrive; wait until they stop coming.
    let mut seen = usize::MAX;
    for _ in 0..40 {
        app.frames(2);
        host.settle(1);
        let now = count(&fs);
        if now == seen && now > 0 {
            break;
        }
        seen = now;
    }
    let before = count(&fs);
    // Take the river back to its oldest stone, again and again: older messages arrive.
    for _ in 0..12 {
        key_on_river(&mut app, Key::Home);
        for _ in 0..10 {
            app.frames(2);
            host.settle(1);
            std::thread::sleep(Duration::from_millis(30));
        }
        // All of the room's history is here: the oldest stone is on the river.
        if count(&fs) >= 120 && stones(&app).iter().any(|n| n.contains("history line 000")) {
            break;
        }
    }
    let after = count(&fs);
    assert!(after > before, "scrolling back fetched older messages ({before} before, {after} after)");
    assert!(stones(&app).iter().any(|n| n.contains("history line 0")), "older stones are on the river: {:?}", stones(&app));
    fs.act(Model::leave_session);
    app.frames(2);
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}
