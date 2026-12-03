//! Shared by the Metro, Notebook and Tabletop theme tests: a space hosted here in a test
//! window, filled with made-up people, rooms and messages, pressed and dragged through the
//! accessibility tree and the pointer, and pictured.
#![allow(dead_code)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use freespeak_core::bots::ChatMessage;
use freespeak_core::rooms::{RoomKind, RoomOp, GENERAL_TEXT_ROOM_ID, GENERAL_VOICE_ROOM_ID};
use freespeak_ui::fs::Fs;
use freespeak_ui::logic::GuiLaunch;
use freespeak_ui::model::{ChatEntry, ChatLine, Live, MemberRow, Model, Screen, SessionState};
use remedy_ui::a11y::{Action, Role};
use remedy_ui::testing::TestApp;
use remedy_ui::Window;

pub struct Temp(pub PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub struct Run {
    pub app: TestApp,
    pub fs: Fs,
    pub win: Window,
    _tmp: Temp,
    // Last, so it is let go after the window: one run at a time, since the window size
    // (FREESPEAK_TEST_SIZE) and the language in use are the whole process's.
    _one: std::sync::MutexGuard<'static, ()>,
}

static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A window `size` (`1280x800`) on a space hosted here, in theme `id`.
pub fn start(id: &str, size: &str) -> Run {
    let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("fs-theme-{id}-{size}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    std::fs::write(dir.join("settings.txt"), "onboarded=yes\n").expect("settings");
    // The window takes the asked size only in quiet test runs.
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    std::env::set_var("FREESPEAK_TEST_SIZE", size);
    let launch = GuiLaunch { data_dir: dir.clone(), smoke: true, shot_tour: false, shot_out: dir.join("shots"), invite: None, start_minimized: false, auto_join: false, theme: None };
    let fs = Fs::new(Model::new(launch));
    let f2 = fs.clone();
    let win = Rc::new(RefCell::new(None));
    let w2 = win.clone();
    let mut app = TestApp::new(freespeak_ui::app::config(&fs), move |app| {
        *w2.borrow_mut() = Some(freespeak_ui::app::open(app, &f2));
    });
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
    assert!(fs.with(|m| matches!(m.screen, Screen::Session(_))), "the hub started");
    let id2 = id.to_owned();
    fs.act(move |m| m.change_settings(|s| s.ui_theme = id2));
    let win = win.borrow().clone().expect("the window");
    let mut run = Run { app, fs, win, _tmp: Temp(dir), _one: one };
    run.settle(10);
    assert_eq!(run.fs.with(|m| freespeak_ui::themes::current(m).id), id);
    run
}

impl Run {
    pub fn settle(&mut self, n: usize) {
        for _ in 0..n {
            self.app.frames(2);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn session<T: Default>(&self, f: impl FnOnce(&SessionState) -> T) -> T {
        self.fs.with(|m| match &m.screen {
            Screen::Session(s) => f(s),
            _ => T::default(),
        })
    }

    pub fn edit(&self, f: impl FnOnce(&mut SessionState) + 'static) {
        self.fs.act(move |m| {
            if let Screen::Session(s) = &mut m.screen {
                f(s);
            }
            m.dirty |= freespeak_ui::model::dirty::ALL;
        });
    }

    /// Every (role, name) a screen reader hears.
    pub fn names(&self) -> Vec<(Role, String)> {
        self.app.reader_view().into_iter().filter_map(|n| n.name.map(|s| (n.role, s))).collect()
    }

    pub fn has(&self, part: &str) -> bool {
        let p = part.to_lowercase();
        self.names().iter().any(|(_, n)| n.to_lowercase().contains(&p))
    }

    /// The node whose name holds `part`, with one of `roles`.
    pub fn node(&self, part: &str, roles: &[Role]) -> Option<remedy_ui::a11y::ReaderNode> {
        let p = part.to_lowercase();
        self.app.reader_view().into_iter().find(|n| roles.contains(&n.role) && n.name.as_ref().is_some_and(|s| s.to_lowercase().contains(&p)))
    }

    /// Presses the button whose name holds `part`.
    pub fn press(&mut self, part: &str) -> bool {
        let Some(n) = self.node(part, &[Role::Button, Role::Tab, Role::ListItem, Role::Link]) else { return false };
        let done = self.app.ui().is_some_and(|ui| ui.accessibility_action(n.id, Action::Click));
        self.settle(3);
        done
    }

    /// Opens the menu behind the button called `path[0]` and presses the rest, one menu in
    /// another.
    pub fn menu(&mut self, path: &[&str]) -> bool {
        let Some((button, entries)) = path.split_first() else { return false };
        if !self.app.press(Role::Button, button) {
            return false;
        }
        self.settle(2);
        entries.iter().all(|entry| {
            let done = self.app.press(Role::MenuItem, entry);
            self.settle(3);
            done
        })
    }

    /// Runs a slider action on the slider whose name holds `part`.
    pub fn slide(&mut self, part: &str, a: Action) -> bool {
        let Some(n) = self.node(part, &[Role::Slider]) else { return false };
        let done = self.app.ui().is_some_and(|ui| ui.accessibility_action(n.id, a));
        self.settle(2);
        done
    }

    /// The element of the node whose name holds `part`.
    pub fn el(&self, part: &str, roles: &[Role]) -> Option<remedy_ui::El> {
        let n = self.node(part, roles)?;
        self.app.ui()?.element_by_node_id(n.id)
    }

    /// Drags from the middle of the element named like `part` by `dx`, `dy`.
    pub fn drag(&mut self, part: &str, roles: &[Role], dx: f32, dy: f32) -> bool {
        let Some(b) = self.el(part, roles).and_then(|e| e.bounds()) else { return false };
        let at = remedy_ui::core::Point::new((b.min.x + b.max.x) / 2.0, (b.min.y + b.max.y) / 2.0);
        let Some(ui) = self.app.ui() else { return false };
        use remedy_ui::input::{PointerEvent, PointerPhase};
        ui.pointer(&PointerEvent::new(PointerPhase::Down, at));
        self.app.frames(1);
        for k in 1..=4 {
            let f = k as f32 / 4.0;
            ui.pointer(&PointerEvent::new(PointerPhase::Move, remedy_ui::core::Point::new(at.x + dx * f, at.y + dy * f)));
            self.app.frames(1);
        }
        ui.pointer(&PointerEvent::new(PointerPhase::Up, remedy_ui::core::Point::new(at.x + dx, at.y + dy)));
        self.settle(3);
        true
    }

    /// Saves the window as a PNG.
    pub fn shot(&mut self, path: &Path) {
        self.settle(4);
        let got = Rc::new(RefCell::new(None));
        let g = got.clone();
        self.win.snapshot(move |p| *g.borrow_mut() = p);
        self.app.frames(1);
        let pic = got.borrow_mut().take().expect("a picture");
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut rgba = pic.pixels.to_vec();
        for p in rgba.as_chunks_mut::<4>().0 {
            p[3] = 255;
        }
        freespeak_core::media::save_rgba_png(path, pic.width, pic.height, &rgba).expect("save");
    }

    pub fn audit(&self) -> Vec<String> {
        let ui = self.app.ui().expect("ui");
        remedy_ui::devtools::audit(&ui).into_iter().map(|p| format!("{p:?}")).collect()
    }

    pub fn room_id(&self, name: &str) -> Option<u32> {
        self.session(|s| s.rooms.rooms.iter().find(|r| r.name == name).map(|r| r.id))
    }

    pub fn own_leaf(&self) -> u32 {
        self.session(|s| s.own_leaf)
    }
}

/// Adds rooms through the host (real rooms).
pub fn add_rooms(run: &mut Run, rooms: &[(&str, bool)]) {
    for (name, voice) in rooms {
        let (n, kind) = ((*name).to_owned(), if *voice { RoomKind::Voice } else { RoomKind::Text });
        run.fs.act(move |m| {
            if let Screen::Session(s) = &m.screen {
                if let Live::Host(h) = &s.live {
                    let _ = h.apply_room_op(RoomOp::Create { name: n, kind, max_users: 0 });
                }
            }
        });
    }
    run.settle(8);
}

/// A made-up key fingerprint for `n`.
pub fn fp(n: u32) -> String {
    (0..32).map(|i| format!("{:02x}", (n.wrapping_mul(2_654_435_761).rotate_left(i) ^ (i * 37)) as u8)).collect()
}

/// Made-up people (`name`, voice room) who stay: the member refresh is held off so the
/// host's own list does not replace them.
pub fn add_people(run: &mut Run, people: &[(String, Option<u32>)]) -> Vec<u32> {
    let people = people.to_vec();
    let leaves: Vec<u32> = (0..people.len() as u32).map(|i| 1000 + i).collect();
    let l2 = leaves.clone();
    run.edit(move |s| {
        s.last_member_refresh = Instant::now() + Duration::from_secs(24 * 3600);
        for ((name, room), leaf) in people.into_iter().zip(l2) {
            s.members.push(MemberRow { leaf, name, fingerprint: fp(leaf), volume: 1.0 });
            if let Some(r) = room {
                s.rooms.occupancy.push((leaf, r));
            }
        }
    });
    run.settle(4);
    leaves
}

/// A message from `leaf` (named `name`) in text room `room`, `ago` seconds back; its id.
pub fn add_message(run: &mut Run, room: u32, leaf: u32, name: &str, text: &str, ago: u64) -> [u8; 16] {
    let mut id = [0u8; 16];
    id[..4].copy_from_slice(&leaf.to_le_bytes());
    id[4..12].copy_from_slice(&(text.len() as u64 ^ ago.rotate_left(17)).to_le_bytes());
    id[12] = text.bytes().fold(0u8, |a, b| a.wrapping_add(b));
    let (name, text, own) = (name.to_owned(), text.to_owned(), leaf == run.own_leaf());
    run.edit(move |s| {
        let fingerprint = if own { s.own_fp.clone() } else { fp(leaf) };
        let msg = ChatMessage { sender_leaf: leaf, pseudonym: name, fingerprint, text, room_id: room, msg_id: id, ..Default::default() };
        s.messages.push(ChatEntry { line: ChatLine::Text(msg), at: SystemTime::now() - Duration::from_secs(ago) });
    });
    id
}

/// Reactions `emoji` from `who` (fingerprints) on message `id`.
pub fn add_reaction(run: &mut Run, id: [u8; 16], emoji: &str, who: Vec<String>) {
    let emoji = emoji.to_owned();
    run.edit(move |s| s.reactions.entry(id).or_default().push(freespeak_ui::emoji::Chip { emoji, who }));
}

/// `leaf` talks now, at `level`.
pub fn talk(run: &mut Run, leaf: u32, level: f32) {
    run.edit(move |s| {
        s.last_spoke.insert(leaf, Instant::now() + Duration::from_secs(3600));
    });
    run.fs.act(move |m| {
        m.levels.insert(leaf, (level, Instant::now() + Duration::from_secs(3600)));
    });
}

/// The populated session the screenshots show: rooms with people, one talking, messages
/// with reactions.
pub fn populate(run: &mut Run) -> Vec<u32> {
    add_rooms(run, &[("Lounge", false), ("Off-topic", false), ("Stage", true), ("AFK", true)]);
    let stage = run.room_id("Stage").unwrap_or(GENERAL_VOICE_ROOM_ID);
    let afk = run.room_id("AFK").unwrap_or(GENERAL_VOICE_ROOM_ID);
    freespeak_ui::stage::join_voice(&run.fs, GENERAL_VOICE_ROOM_ID);
    run.settle(6);
    let leaves = add_people(run, &[
        ("Maple Wren".into(), Some(GENERAL_VOICE_ROOM_ID)),
        ("River Crow".into(), Some(GENERAL_VOICE_ROOM_ID)),
        ("Otter Lynn".into(), Some(stage)),
        ("Juniper Moss".into(), Some(stage)),
        ("Cedar Finch".into(), None),
        ("Sable Quill".into(), None),
        ("Fern Hollow".into(), Some(afk)),
    ]);
    freespeak_ui::stage::open_text(&run.fs, GENERAL_TEXT_ROOM_ID);
    let me = run.own_leaf();
    let a = add_message(run, GENERAL_TEXT_ROOM_ID, leaves[1], "River Crow", "Stage at eight? I'll bring the setlist.", 600);
    let b = add_message(run, GENERAL_TEXT_ROOM_ID, leaves[0], "Maple Wren", "pushing the build now :rocket: then coffee", 240);
    let _ = add_message(run, GENERAL_TEXT_ROOM_ID, me, "You", "On my way, save me a seat", 90);
    let _ = add_message(run, GENERAL_TEXT_ROOM_ID, leaves[3], "Juniper Moss", "GG everyone :fire:", 30);
    add_reaction(run, b, ":thumbsup:", vec![fp(leaves[1]), fp(leaves[2])]);
    add_reaction(run, b, ":rocket:", vec![fp(leaves[3])]);
    add_reaction(run, a, ":heart:", vec![fp(leaves[0])]);
    let lounge = run.room_id("Lounge").unwrap_or(GENERAL_TEXT_ROOM_ID);
    run.edit(move |s| {
        s.unread.insert(lounge, 2);
    });
    talk(run, leaves[0], 0.8);
    run.settle(8);
    leaves
}

/// Where the screenshots go.
pub fn shots_dir() -> PathBuf {
    std::env::var_os("FREESPEAK_THEME_SHOTS").map_or_else(|| std::env::temp_dir().join("freespeak-theme-shots"), PathBuf::from)
}
