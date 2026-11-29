//! Upgrading from the egui FreeSpeak to the RemedyUI one loses nothing. A data directory is
//! made the way the shipped version makes it (settings with many choices changed, the
//! device identity, a hosted space with chat history, a friend, host settings, a skin of
//! the user's own, a sticker, a GIF, a language file, an avatar, and a file FreeSpeak does
//! not know), then the RemedyUI window opens on it, goes through Home and Settings, and
//! closes. Every file must still be there with the same bytes, except the ones the app
//! rewrites by design, which must hold the same data. Only temporary copies are used.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use freespeak_core::host_settings::HostSettings;
use freespeak_core::paths::DataDir;
use freespeak_core::roster::{self, FriendRecord, FriendRole, Roster, SpaceRecord, SpaceRole};
use freespeak_core::settings::Settings;
use freespeak_ui::fs::{Fs, Overlay};
use freespeak_ui::logic::GuiLaunch;
use freespeak_ui::model::{Model, Screen};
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
    let dir = std::env::temp_dir().join(format!("fs-upgrade-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    Temp(dir)
}

/// Every file under `root`, by path relative to it, with its bytes.
fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else { continue };
        for e in read.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(bytes) = std::fs::read(&p) {
                let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().replace('\\', "/");
                out.insert(rel, bytes);
            }
        }
    }
    out
}

fn launch(dir: &Path) -> GuiLaunch {
    GuiLaunch { data_dir: dir.to_path_buf(), smoke: true, shot_tour: false, shot_out: dir.join("shots"), invite: None, start_minimized: false, auto_join: false, theme: None }
}

/// A data directory as the shipped egui FreeSpeak leaves it after some use.
fn shipped_data(dir: &Path) -> Settings {
    let data = DataDir::new(dir.to_path_buf());
    data.ensure().expect("data dir");
    // Settings with choices away from the defaults.
    let mut s = freespeak_ui::logic::load_or_init_settings(dir).expect("settings");
    s.onboarded = true;
    s.display_name = "Velvet Pickle".into();
    s.name_is_custom = true;
    s.skin = "mine".into();
    s.font_size = 17;
    s.ui_scale = 115;
    s.compact_chat = true;
    s.show_timestamps = false;
    s.markdown = false;
    s.sound_volume = 35;
    s.global_hotkeys = true;
    s.global_ptt_key = "Mouse4".into();
    s.mute_key = "Ctrl+Shift+M".into();
    s.emoji_tone = 3;
    s.emoji_recent = vec!["fire".into(), "gg".into()];
    s.ring_hidden = true;
    s.close_to_tray = false;
    s.save(&data.settings()).expect("save settings");
    // The device identity and a space hosted here, with its own identity and host settings.
    let space_id = [7u8; 16];
    let space_dir = dir.join("spaces").join(roster::hex16(&space_id));
    roster::install_identity(dir, &space_dir, true, &s.display_name).expect("hub identity");
    let hs = HostSettings { members_can_create_rooms: true, invite_ttl_secs: 3600, ..Default::default() };
    hs.save(&DataDir::new(space_dir.clone()).host_settings()).expect("host settings");
    hs.save(&data.host_settings()).expect("device host settings");
    // The roster: that space, one joined, and a friend.
    let mut r = Roster::load(dir).unwrap_or_default();
    r.upsert_space(SpaceRecord {
        id: space_id,
        role: SpaceRole::Host,
        name: "Home lab".into(),
        rel_path: format!("spaces/{}", roster::hex16(&space_id)),
        fingerprint: "AB".repeat(16),
        member_count: 3,
        last_activity: 1_700_000_000,
        advertise: "127.0.0.1:7420".into(),
    });
    r.upsert_space(SpaceRecord {
        id: [9u8; 16],
        role: SpaceRole::Joined,
        name: "Book club".into(),
        rel_path: format!("spaces/{}", roster::hex16(&[9u8; 16])),
        fingerprint: "CD".repeat(16),
        member_count: 12,
        last_activity: 1_700_000_100,
        advertise: "203.0.113.5:7420".into(),
    });
    r.upsert_friend(FriendRecord {
        id: [5u8; 16],
        role: FriendRole::Inviter,
        name: "Cedar Finch".into(),
        rel_path: format!("friends/{}", roster::hex16(&[5u8; 16])),
        peer_fingerprint: "EF".repeat(16),
        peer_public_key: vec![1, 2, 3],
        safety_number: "12345 67890 12345 67890".into(),
        advertise: "127.0.0.1:7421".into(),
        unread: 2,
        last_activity: 1_700_000_200,
        blocked: false,
    });
    r.save(dir).expect("roster");
    // The user's own skin, sticker, GIF, language, avatar, and something unknown.
    let skin = freespeak_core::skins::builtin("dark").expect("dark skin");
    let mut mine = skin.clone();
    mine.name = "Mine".into();
    std::fs::create_dir_all(data.skins()).expect("skins");
    std::fs::write(data.skins().join("mine.fskin"), freespeak_core::skins::to_text(&mine)).expect("skin");
    std::fs::create_dir_all(dir.join("stickers")).expect("stickers");
    std::fs::write(dir.join("stickers/my_cat.fsa"), "sticker my_cat | cat\n  fill #ffaa33\n  circle 32 34 22\n").expect("sticker");
    std::fs::create_dir_all(data.gifs()).expect("gifs");
    std::fs::write(data.gifs().join("wave.gif"), tiny_gif()).expect("gif");
    std::fs::create_dir_all(dir.join("langs")).expect("langs");
    std::fs::write(dir.join("langs/xx.flang"), "name = \"Test\"\n").expect("lang");
    std::fs::create_dir_all(data.avatars()).expect("avatars");
    std::fs::write(data.avatar_file(&"EF".repeat(16)), freespeak_core::avatar::default_png(&"EF".repeat(16)).expect("png")).expect("avatar");
    std::fs::write(dir.join("notes-from-a-future-version.txt"), "keep me").expect("unknown file");
    s
}

fn tiny_gif() -> Vec<u8> {
    // A 1 × 1 GIF.
    vec![
        0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 1, 0, 1, 0, 0x80, 0, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0x21, 0xf9, 4, 1, 0, 0, 0, 0, 0x2c, 0, 0, 0, 0, 1,
        0, 1, 0, 0, 2, 2, 0x44, 1, 0, 0x3b,
    ]
}

#[test]
fn the_remedyui_window_keeps_everything_the_egui_version_stored() {
    let tmp = temp("keep");
    let want = shipped_data(&tmp.0);
    let before = snapshot(&tmp.0);
    {
        let fs = Fs::new(Model::new(launch(&tmp.0)));
        // The settings are read as they are.
        assert_eq!(fs.with(|m| m.settings.clone()), want);
        assert!(fs.with(|m| matches!(m.screen, Screen::Home)), "an onboarded device opens on Home");
        assert_eq!(fs.with(|m| m.roster.spaces.len()), 2);
        assert_eq!(fs.with(|m| m.roster.friends.len()), 1);
        let f2 = fs.clone();
        let mut app = TestApp::new(freespeak_ui::app::config(&fs), move |app| {
            let _ = freespeak_ui::app::open(app, &f2);
        });
        app.frames(5);
        assert!(app.find(Role::Heading(1), "Home").is_some());
        let names: Vec<String> = app.reader_view().into_iter().filter_map(|n| n.name).collect();
        assert!(names.iter().any(|n| n.contains("Home lab")), "{names:?}");
        assert!(names.iter().any(|n| n.contains("Cedar Finch")), "{names:?}");
        fs.overlay.set(Overlay::Settings);
        app.frames(5);
        fs.overlay.set(Overlay::None);
        app.frames(5);
    }
    let after = snapshot(&tmp.0);
    for (path, bytes) in &before {
        let Some(now) = after.get(path) else { panic!("{path} is gone") };
        if now == bytes {
            continue;
        }
        // Files the app rewrites by design hold the same data.
        match path.as_str() {
            "settings.txt" => assert_eq!(Settings::parse(&String::from_utf8_lossy(now)), want, "settings changed"),
            p if p.ends_with("roster.txt") || p.contains("roster") => {
                let r = Roster::load(&tmp.0).expect("roster");
                assert_eq!(r.spaces.len(), 2);
                assert_eq!(r.friends.len(), 1);
                assert_eq!(r.friends[0].name, "Cedar Finch");
            }
            p => panic!("{p} changed by opening the window"),
        }
    }
}

#[test]
fn a_change_in_the_remedyui_window_changes_only_that_setting() {
    let tmp = temp("change");
    let want = shipped_data(&tmp.0);
    let path = DataDir::new(tmp.0.clone()).settings();
    let before = std::fs::read_to_string(&path).expect("settings");
    {
        let fs = Fs::new(Model::new(launch(&tmp.0)));
        let f2 = fs.clone();
        let mut app = TestApp::new(freespeak_ui::app::config(&fs), move |app| {
            let _ = freespeak_ui::app::open(app, &f2);
        });
        app.frames(3);
        fs.act(|m| m.change_settings(|s| s.sound_volume = 80));
        app.frames(3);
    }
    let after = std::fs::read_to_string(&path).expect("settings");
    let mut expect = want;
    expect.sound_volume = 80;
    assert_eq!(Settings::parse(&after), expect);
    let changed: Vec<(&str, &str)> = before.lines().zip(after.lines()).filter(|(a, b)| a != b).collect();
    assert_eq!(changed.len(), 1, "only the volume line differs: {changed:?}");
    assert!(changed[0].1.starts_with("sound_volume"));
}

/// A space hosted on this device keeps the rooms saved with it when it is opened again after
/// a restart (an update installs over the app and restarts it). Opening it once applied the
/// app's settings for a new space and saved them over the space's own, dropping its rooms:
/// found on the Android emulator, upgrading the shipped 0.2.0 with a room made in it.
#[test]
fn a_space_hosted_here_keeps_its_rooms_when_it_is_opened_again() {
    use freespeak_core::rooms::{RoomKind, SpaceRoom};
    let tmp = temp("rooms");
    let id = {
        let fs = Fs::new(Model::new(launch(&tmp.0)));
        fs.act(|m| {
            m.host_settings.bind = "127.0.0.1:0".into();
            m.start_host();
        });
        assert!(fs.with(|m| matches!(m.screen, Screen::Session(_))), "the hub started: {:?}", fs.with(|m| m.error.clone()));
        let id = fs.with(|m| m.roster.spaces.iter().find(|s| s.role == SpaceRole::Host).map(|s| s.id));
        let Some(id) = id else { unreachable!("a hosted hub in the roster") };
        fs.act(|m| m.leave_session());
        id
    };
    // A room made in the space, saved with it as the host saves every room change.
    let dir = Roster::load(&tmp.0).ok().and_then(|r| r.space(&id).map(|rec| rec.dir(&tmp.0)));
    let Some(dir) = dir else { unreachable!("the hub's folder") };
    let path = DataDir::new(dir).host_settings();
    let mut own = HostSettings::load(&path).expect("the hub's own settings");
    own.rooms.push(SpaceRoom {
        id: 90,
        name: "Kept node".into(),
        kind: RoomKind::Text,
        max_users: 0,
        builtin: false,
        private: false,
        history: false,
        slow_secs: 0,
    });
    own.save(&path).expect("saved");
    // The app again (after an update), opening the space.
    let fs = Fs::new(Model::new(launch(&tmp.0)));
    fs.act(|m| {
        m.host_settings.bind = "127.0.0.1:0".into();
        m.start_host_id(Some(id));
    });
    assert!(fs.with(|m| matches!(m.screen, Screen::Session(_))), "the hub started again: {:?}", fs.with(|m| m.error.clone()));
    assert!(fs.with(|m| m.host_settings.rooms.iter().any(|r| r.name == "Kept node")), "the hub's settings are the ones open");
    let after = HostSettings::load(&path).expect("still readable");
    assert!(after.rooms.iter().any(|r| r.name == "Kept node"), "the node is still saved with the hub");
    fs.act(|m| m.leave_session());
}
