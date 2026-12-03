//! A populated space for the pixel-art themes' tests (Campfire, Treehouse, Harbor): a
//! space hosted here with made-up members who join over the loopback network, sit in its
//! voice rooms and write in its text rooms; helpers to press by name, read what a screen
//! reader hears, and save a picture of the window.

#![allow(dead_code)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use freespeak_core::client;
use freespeak_core::rooms::{RoomKind, RoomOp, GENERAL_TEXT_ROOM_ID, GENERAL_VOICE_ROOM_ID};
use freespeak_ui::fs::Fs;
use freespeak_ui::logic::GuiLaunch;
use freespeak_ui::model::{Live, Model, Screen, SessionState};
use remedy_ui::a11y::Role;
use remedy_ui::testing::TestApp;
use remedy_ui::Window;

pub struct Temp(pub PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub struct World {
    pub app: TestApp,
    pub fs: Fs,
    pub win: Window,
    pub tmp: Temp,
    pub invite: String,
    // Last, so it is let go after the window: one world at a time, since the window size
    // (FREESPEAK_TEST_SIZE) is the whole process's.
    _one: std::sync::MutexGuard<'static, ()>,
}

static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn settle(app: &mut TestApp, n: usize) {
    for _ in 0..n {
        app.frames(2);
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Waits (up to about `secs`) for `done`.
pub fn until(w: &mut World, secs: u64, done: impl Fn(&Model) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        w.app.frames(2);
        if w.fs.with(&done) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    false
}

pub fn session<T: Default>(fs: &Fs, f: impl FnOnce(&SessionState) -> T) -> T {
    fs.with(|m| match &m.screen {
        Screen::Session(s) => f(s),
        _ => T::default(),
    })
}

/// A space hosted here, shown in `theme`, in a window of `size` ("1280x800").
pub fn world(theme: &str, size: &str) -> World {
    let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("fs-pixel-{theme}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    std::fs::write(dir.join("settings.txt"), format!("onboarded=yes\nui_theme={theme}\ndisplay_name=Amber Walrus\n")).expect("settings");
    // The window takes the asked size only in quiet test runs.
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    std::env::set_var("FREESPEAK_TEST_SIZE", size);
    let launch = GuiLaunch { data_dir: dir.clone(), smoke: true, shot_tour: false, shot_out: dir.join("shots"), invite: None, start_minimized: false, auto_join: false, theme: None };
    let fs = Fs::new(Model::new(launch));
    let win = Rc::new(RefCell::new(None));
    let (f2, w2) = (fs.clone(), win.clone());
    let mut app = TestApp::new(freespeak_ui::app::config(&fs), move |app| {
        *w2.borrow_mut() = Some(freespeak_ui::app::open(app, &f2));
    });
    fs.act(|m| {
        m.host_settings.bind = "127.0.0.1:0".into();
        m.start_host();
    });
    for _ in 0..100 {
        app.frames(2);
        if fs.with(|m| matches!(m.screen, Screen::Session(_))) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(fs.with(|m| matches!(m.screen, Screen::Session(_))), "the hub started");
    let win = win.borrow().clone().expect("the window");
    let mut invite = String::new();
    with_host(&fs, |h| invite = h.issue_invite(3600, 64).map(|i| i.to_string_token()).unwrap_or_default());
    let id = theme.to_owned();
    fs.act(move |m| m.change_settings(|s| s.ui_theme = id));
    let mut w = World { app, fs, win, tmp: Temp(dir), invite, _one: one };
    settle(&mut w.app, 6);
    w
}

pub fn with_host(fs: &Fs, f: impl FnOnce(&freespeak_core::host::HostHandle)) {
    fs.with(|m| {
        if let Screen::Session(s) = &m.screen {
            if let Live::Host(h) = &s.live {
                f(h);
            }
        }
    });
}

/// Makes rooms (`name`, voice) and returns their ids, General's two first.
pub fn rooms(w: &mut World, list: &[(&str, bool)]) -> Vec<u32> {
    with_host(&w.fs, |h| {
        for (name, voice) in list {
            let kind = if *voice { RoomKind::Voice } else { RoomKind::Text };
            let _ = h.apply_room_op(RoomOp::Create { name: (*name).into(), kind, max_users: 0 });
        }
    });
    let n = list.len() + 2;
    until(w, 10, |m| matches!(&m.screen, Screen::Session(s) if s.rooms.rooms.len() >= n));
    let mut ids = vec![GENERAL_VOICE_ROOM_ID, GENERAL_TEXT_ROOM_ID];
    for (name, _) in list {
        ids.push(room_id(&w.fs, name).unwrap_or(0));
    }
    ids
}

pub fn room_id(fs: &Fs, name: &str) -> Option<u32> {
    session(fs, |s| s.rooms.rooms.iter().find(|r| r.name == name).map(|r| r.id))
}

/// Made-up members joining on their own threads: each goes to its voice room (if any) and
/// says its line in `text_room` (if any), then stays a minute.
pub fn peers(w: &mut World, list: &[(&str, Option<u32>, Option<&str>)], text_room: u32) {
    let start = session(&w.fs, |s| s.members.len());
    for (i, (name, voice, msg)) in list.iter().enumerate() {
        let (parent, invite, name, msg, voice) = (w.tmp.0.clone(), w.invite.clone(), (*name).to_owned(), msg.map(str::to_owned), *voice);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120 * (i as u64 + 1)));
            // Each call's peers get their own folders (their own devices), or a later call
            // would rejoin as an earlier peer.
            let dir = parent.join(format!("peer-{start}-{i}"));
            let _ = std::fs::create_dir_all(&dir);
            if let Err(e) = client::join(dir.clone(), &invite, Some(name.clone())) {
                eprintln!("{name} could not join: {e}");
                return;
            }
            let Ok((c, _)) = client::chat(dir) else { return };
            if let Some(v) = voice {
                let _ = c.join_room(v);
            }
            if let Some(text) = msg {
                std::thread::sleep(Duration::from_millis(300));
                let _ = c.send_chat_in(&text, text_room);
            }
            std::thread::sleep(Duration::from_secs(90));
            c.shutdown();
        });
    }
    let want = start + list.len();
    until(w, 30, move |m| match &m.screen {
        Screen::Session(s) => s.members.len() >= want && list.iter().all(|(name, voice, _)| {
            s.members.iter().any(|m| m.name == *name && voice.is_none_or(|id| s.rooms.voice_room_of(m.leaf) == Some(id)))
        }),
        _ => false,
    });
}

/// Marks the member called `name` as talking now.
pub fn speak(fs: &Fs, name: &str) {
    let name = name.to_owned();
    fs.act(move |m| {
        if let Screen::Session(s) = &mut m.screen {
            if let Some(leaf) = s.members.iter().find(|x| x.name == name).map(|x| x.leaf) {
                s.last_spoke.insert(leaf, Instant::now());
            }
        }
    });
}

/// Every name a screen reader hears, lower-cased.
pub fn names(app: &TestApp) -> Vec<(Role, String)> {
    app.reader_view().into_iter().filter_map(|n| n.name.map(|s| (n.role, s.to_lowercase()))).collect()
}

pub fn has(app: &TestApp, part: &str) -> bool {
    let part = part.to_lowercase();
    names(app).iter().any(|(_, n)| n.contains(&part))
}

/// Presses the first button whose name holds `part`.
pub fn press(app: &mut TestApp, part: &str) -> bool {
    let part = part.to_lowercase();
    let hit = app.reader_view().into_iter().find(|n| n.name.as_ref().is_some_and(|s| s.to_lowercase().contains(&part)) && matches!(n.role, Role::Button));
    let (Some(n), Some(ui)) = (hit, app.ui()) else { return false };
    let done = ui.accessibility_action(n.id, remedy_ui::a11y::Action::Click);
    app.frames(2);
    done
}

/// Saves the window as `<dir>/<name>.png` when `FREESPEAK_SHOTS` names a folder.
pub fn shot(w: &mut World, name: &str) {
    let Some(dir) = std::env::var_os("FREESPEAK_SHOTS").map(PathBuf::from) else { return };
    let _ = std::fs::create_dir_all(&dir);
    w.app.frames(4);
    let got = Rc::new(RefCell::new(None));
    let g = got.clone();
    w.win.snapshot(move |p| *g.borrow_mut() = p);
    w.app.frames(1);
    let picture = got.borrow_mut().take().unwrap_or_else(|| panic!("{name}: no picture"));
    freespeak_ui::tour::save(Path::new(&dir), name, &picture).expect("save the picture");
}

/// The audit's problems, for the window as it is.
pub fn audit(w: &World) -> Vec<String> {
    let Some(ui) = w.app.ui() else { return vec!["no window".into()] };
    remedy_ui::devtools::audit(&ui).into_iter().map(|p| format!("{p:?}")).collect()
}

/// A populated space as the screenshots show it: the host (Amber Walrus) in General with
/// three others, one talking (General holds four); two on the Stage; one AFK; two not in voice; lines in General
/// with a reaction, and unread messages in the Lounge.
pub fn populate(w: &mut World) -> Vec<u32> {
    let ids = rooms(w, &[("Lounge", false), ("Off-topic", false), ("Stage", true), ("AFK", true)]);
    let (lounge, stage_room, afk) = (ids[2], ids[4], ids[5]);
    let fs = w.fs.clone();
    freespeak_ui::stage::join_voice(&fs, GENERAL_VOICE_ROOM_ID);
    peers(
        w,
        &[
            ("River Crow", Some(GENERAL_VOICE_ROOM_ID), Some("pushing the build now, then coffee")),
            ("Maple Wren", Some(GENERAL_VOICE_ROOM_ID), Some("GG! that fixed the lag for me")),
            ("Juniper Fox", Some(GENERAL_VOICE_ROOM_ID), None),
            ("Pebble Moth", Some(stage_room), None),
            ("Sable Heron", Some(stage_room), None),
            ("Otter Lynn", Some(afk), None),
        ],
        GENERAL_TEXT_ROOM_ID,
    );
    // Everyone who connects is seated in General when there is room, so General holds
    // four: the two who come in next stay out of voice, at the trailhead or on the dock.
    with_host(&w.fs, |h| {
        let _ = h.apply_room_op(RoomOp::SetLimit { id: GENERAL_VOICE_ROOM_ID, max_users: 4 });
    });
    peers(w, &[("Cedar Finch", None, Some("anyone up for a game later?")), ("Dice Bot", None, None)], GENERAL_TEXT_ROOM_ID);
    freespeak_ui::stage::open_text(&fs, GENERAL_TEXT_ROOM_ID);
    until(w, 10, |m| matches!(&m.screen, Screen::Session(s) if s.messages.len() >= 3));
    // Unread in the Lounge: a line said there while General is open.
    peers(w, &[("Willow Tern", None, Some("left the clip here"))], lounge);
    until(w, 10, move |m| matches!(&m.screen, Screen::Session(s) if s.unread.get(&lounge).copied().unwrap_or(0) > 0));
    // A reaction on the first line.
    let first = fs.with(|m| freespeak_ui::views::chat::lines(m).into_iter().find_map(|l| match l {
        freespeak_ui::views::chat::Line::Text(t) => Some(t.id),
        _ => None,
    }));
    if let Some(id) = first {
        freespeak_ui::stage::react(&fs, id, "\u{1F44D}");
    }
    settle(&mut w.app, 10);
    ids
}
