//! The Arcade theme's own interactions (docs/design/themes.md, "Arcade"): the ROOMS menu walks
//! with the arrow keys and Enter goes in; the joystick picks a player with left and right and
//! sets their volume with up and down; players carry level bars; its own palette passes the
//! skin balancing rules; and it holds up empty, crowded and right to left, at a desk's size and
//! a phone's.

use freespeak_ui::themes::arcade::palette;
use freespeak_ui::themes::studio::demo::{shots_dir, Rig};
use remedy_ui::a11y::{Action, Role};
use remedy_ui::input::{Key, KeyEvent};

fn audit_clean(rig: &Rig, what: &str) {
    let ui = rig.app.ui().expect("the window");
    let problems = remedy_ui::devtools::audit(&ui);
    assert!(problems.is_empty(), "{what}: accessibility audit: {problems:?}");
}

#[test]
fn the_palette_passes_the_balancing_rules() {
    use palette::*;
    for s in [BG, PANEL, CARD] {
        assert!(TEXT.contrast(s) >= 7.0, "text on {s:?}");
        assert!(MUTED.contrast(s) >= 4.5, "muted on {s:?}");
        assert!(VIOLET.contrast(s) >= 4.5, "accent as text on {s:?}");
        for mark in [RED, YELLOW, GREEN] {
            assert!(mark.contrast(s) >= 3.0, "mark {mark:?} on {s:?}");
        }
    }
    // The theme keeps it whatever the skin.
    let mut t = remedy_ui::style::Theme::dark_forest();
    (freespeak_ui::themes::arcade::info().tune)(&mut t);
    assert_eq!(t.colors.bg, BG);
    assert!(!freespeak_ui::themes::arcade::info().accepts_skins);
}

#[test]
fn arcade_menu_and_joystick() {
    let mut rig = Rig::new("1280x800", "arcade");
    let leaves = rig.populate();
    rig.shot(&shots_dir().join("arcade-desktop.png"));
    audit_clean(&rig, "populated cabinet");
    for part in ["maple wren level", "river crow level", "joystick"] {
        assert!(rig.has(part), "{part:?}: {:?}", rig.names());
    }

    // The joystick: right picks the next player, up turns them up.
    let stick = rig.find(Role::Slider, "joystick").expect("the joystick");
    stick.focus();
    rig.settle(1);
    let picked = |rig: &Rig| rig.names().into_iter().find(|(r, n)| *r == Role::Slider && n.starts_with("joystick")).map(|(_, n)| n).unwrap_or_default();
    let first = picked(&rig);
    rig.app.key(KeyEvent::press(Key::ArrowRight));
    rig.settle(3);
    let second = picked(&rig);
    assert_ne!(first, second, "right picks another player");
    let who = if second.contains("maple") { leaves[0] } else { leaves[1] };
    rig.app.key(KeyEvent::press(Key::ArrowUp));
    rig.app.key(KeyEvent::press(Key::ArrowUp));
    rig.settle(3);
    let v = rig.fs.with(freespeak_ui::stage::people_of).into_iter().find(|p| p.leaf == who).map_or(0.0, |p| p.volume);
    assert!(v > 1.05, "up turned the picked player up: {v}");
    rig.app.key(KeyEvent::press(Key::ArrowLeft));
    rig.settle(3);
    assert_eq!(picked(&rig), first, "left goes back");

    // The ROOMS menu: arrows walk it, Enter goes in.
    let item = rig.find(Role::Button, "general, voice").expect("the first voice node in the menu");
    item.focus();
    rig.settle(1);
    let rooms = rig.fs.with(freespeak_ui::stage::rooms_of);
    let from = rooms.iter().position(|r| r.name == "General" && r.voice).unwrap_or(0);
    let to = rooms.iter().position(|r| r.name == "Stage").expect("Stage");
    for _ in 0..(to + rooms.len() - from) % rooms.len() {
        rig.app.key(KeyEvent::press(Key::ArrowDown));
        rig.settle(1);
    }
    rig.app.key(KeyEvent::press(Key::Enter));
    rig.app.key(KeyEvent::release(Key::Enter));
    rig.settle(6);
    let here = rig.fs.with(|m| freespeak_ui::stage::now_of(m).and_then(|n| n.voice_room));
    assert_eq!(here, Some(rig.room("Stage")), "walking down to Stage and pressing Enter joins it");
    assert!(rig.has("otter lynn level"), "the Stage's players are on: {:?}", rig.names());
    assert!(rig.act(Role::Button, "general, voice", Action::Click));
}

#[test]
fn arcade_crowded_rtl_and_phone() {
    let mut rig = Rig::new("1280x800", "arcade");
    // A hub opens on its Home; the theme is on screen once a node is.
    freespeak_ui::stage::open_text(&rig.fs, freespeak_core::rooms::GENERAL_TEXT_ROOM_ID);
    rig.settle(4);
    let general = rig.fs.with(|m| freespeak_ui::stage::rooms_of(m).into_iter().find(|r| r.voice).map(|r| r.name)).unwrap_or_default();
    let rooms: Vec<(String, bool)> = (0..18).map(|i| (format!("Level {i} with a rather long name"), i % 2 == 0)).collect();
    let refs: Vec<(&str, bool)> = rooms.iter().map(|(n, v)| (n.as_str(), *v)).collect();
    rig.rooms(&refs);
    rig.join(&general);
    let names: Vec<String> = (0..40).map(|i| format!("Player {i} Whose Name Goes On And On")).collect();
    let who: Vec<(&str, Option<&str>)> = names.iter().map(|n| (n.as_str(), Some(general.as_str()))).collect();
    rig.people(&who);
    rig.settle(8);
    let bars = rig.names().iter().filter(|(r, n)| *r == Role::Progress && n.starts_with("player") && n.ends_with("level")).count();
    assert_eq!(bars, 40, "a level bar over each of the 40 players");
    for r in &rooms {
        assert!(rig.has(&r.0), "node {:?} is in the menu", r.0);
    }
    audit_clean(&rig, "crowded cabinet");
    rig.fs.act(|m| m.change_settings(|s| s.language = "ar".into()));
    rig.settle(10);
    audit_clean(&rig, "right to left");
    drop(rig);

    let mut phone = Rig::new("400x800", "arcade");
    phone.populate();
    phone.shot(&shots_dir().join("arcade-phone.png"));
    audit_clean(&phone, "phone cabinet");
    assert!(phone.has("joystick"), "the upright cabinet keeps its joystick");
}
