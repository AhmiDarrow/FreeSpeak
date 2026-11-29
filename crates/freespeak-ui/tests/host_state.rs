//! The host settings Settings edits belong to the hub on screen, and saving one of them keeps
//! what the running host changed by itself (a room a member made, a ban).

use std::path::PathBuf;

use freespeak_core::host_settings::HostSettings;
use freespeak_core::paths::DataDir;
use freespeak_core::rooms::{RoomKind, RoomOp};
use freespeak_ui::logic::GuiLaunch;
use freespeak_ui::model::{Live, Model, Screen};

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn model(tag: &str) -> (Temp, Model) {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("fs-hoststate-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    std::fs::write(dir.join("settings.txt"), "onboarded=yes\n").expect("settings");
    let launch = GuiLaunch { data_dir: dir.clone(), smoke: true, shot_tour: false, shot_out: dir.join("shots"), invite: None, start_minimized: false, auto_join: false, theme: None };
    let m = Model::new(launch);
    (Temp(dir), m)
}

fn host(m: &mut Model) -> [u8; 16] {
    m.host_settings.bind = "127.0.0.1:0".into();
    m.start_host();
    let Screen::Session(s) = &m.screen else { panic!("the hub did not start: {:?}", m.error) };
    s.roster_id.expect("a hosted hub is in the roster")
}

fn saved(m: &Model) -> HostSettings {
    HostSettings::load(&DataDir::new(m.editing_host_dir.clone()).host_settings()).expect("host settings")
}

#[test]
fn a_room_the_running_host_made_survives_saving_another_setting() {
    let (_tmp, mut m) = model("room");
    host(&mut m);
    let Screen::Session(s) = &m.screen else { unreachable!() };
    let Live::Host(h) = &s.live else { unreachable!("hosting") };
    h.apply_room_op(RoomOp::Create { name: "made-by-a-member".into(), kind: RoomKind::Text, max_users: 0 }).expect("room made");
    assert!(saved(&m).rooms.iter().any(|r| r.name == "made-by-a-member"), "the host saved its room");
    // Settings changes one thing, from the copy it read before the room was made.
    m.host_settings.max_members = 7;
    m.persist_host();
    let after = saved(&m);
    assert_eq!(after.max_members, 7);
    assert!(after.rooms.iter().any(|r| r.name == "made-by-a-member"), "the room was saved over");
    assert!(m.host_settings.rooms.iter().any(|r| r.name == "made-by-a-member"), "and Settings shows it");
    m.leave_session();
    for (_, h) in m.bg_hosts.drain() {
        h.shutdown();
    }
}

#[test]
fn reopening_a_hub_running_in_the_background_edits_that_hub() {
    let (_tmp, mut m) = model("reopen");
    let a = host(&mut m);
    let a_dir = m.editing_host_dir.clone();
    m.host_settings.max_members = 11;
    m.persist_host();
    m.leave_session();
    let b = host(&mut m);
    assert_ne!(a, b);
    m.host_settings.max_members = 22;
    m.persist_host();
    m.leave_session();
    // A runs in the background: opening it again points Settings → Host at A.
    m.open_space(a);
    assert!(matches!(m.screen, Screen::Session(_)));
    assert_eq!(m.editing_host_dir, a_dir);
    assert_eq!(m.host_settings.max_members, 11);
    m.leave_session();
    for (_, h) in m.bg_hosts.drain() {
        h.shutdown();
    }
}
