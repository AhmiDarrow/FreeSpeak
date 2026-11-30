//! Voice (the microphone) runs only while this device has a seat in a voice room: opening a hub
//! does not open it by itself, and losing the seat closes it.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use freespeak_core::rooms::{GENERAL_VOICE_ROOM_ID, NO_VOICE_ROOM_ID};
use freespeak_core::voice::VoiceConfig;
use freespeak_ui::logic::GuiLaunch;
use freespeak_ui::model::{Live, Model, Screen};

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn voice_on(m: &Model) -> bool {
    matches!(&m.screen, Screen::Session(s) if s.voice_on)
}

#[test]
fn the_microphone_follows_the_seat_in_a_voice_room() {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("fs-voiceseat-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let _tmp = Temp(dir.clone());
    std::fs::write(dir.join("settings.txt"), "onboarded=yes\n").expect("settings");
    let launch = GuiLaunch { data_dir: dir.clone(), smoke: true, shot_tour: false, shot_out: dir.join("shots"), invite: None, start_minimized: false, auto_join: false, theme: None };
    let mut m = Model::new(launch);
    m.host_settings.bind = "127.0.0.1:0".into();
    m.start_host();
    assert!(matches!(m.screen, Screen::Session(_)), "the hub did not start: {:?}", m.error);
    assert!(!voice_on(&m), "opening the hub opened the microphone before it had a seat");

    // Wait for the room list so the same action used by the UI can join General.
    let end = Instant::now() + Duration::from_secs(10);
    while !matches!(&m.screen, Screen::Session(s) if s.rooms.room(GENERAL_VOICE_ROOM_ID).is_some()) {
        assert!(Instant::now() < end, "the voice room did not arrive");
        m.tick();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!voice_on(&m), "loading the room list opened the microphone");
    freespeak_ui::views::session::switch_voice(&mut m, GENERAL_VOICE_ROOM_ID);
    let end = Instant::now() + Duration::from_secs(10);
    while !voice_on(&m) && Instant::now() < end {
        m.tick();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(voice_on(&m), "seated in a voice room, voice did not start");

    // Leaving the voice room must stop the engine so it can be started again.
    freespeak_ui::views::session::switch_voice(&mut m, NO_VOICE_ROOM_ID);
    let end = Instant::now() + Duration::from_secs(10);
    while voice_on(&m) && Instant::now() < end {
        m.tick();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!voice_on(&m), "without a seat the microphone stayed open");
    let Screen::Session(s) = &m.screen else { unreachable!() };
    let Live::Host(h) = &s.live else { unreachable!("hosting") };
    let cfg = VoiceConfig { backend: freespeak_core::audio::AudioBackendKind::Null, ..VoiceConfig::default() };
    h.start_voice(cfg).expect("the voice engine was still running");
    let _ = h.stop_voice();

    m.leave_session();
    for (_, h) in m.bg_hosts.drain() {
        h.shutdown();
    }
}
