//! A space to try the Studio, Radio and Arcade stages on in tests: a space hosted here on the
//! in-memory window host, with made-up people, rooms and messages put straight into the model,
//! and pictures of the window saved as PNG. Only built for tests (`test-host`).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use freespeak_core::host::ChatMessage;
use freespeak_core::rooms::{RoomKind, RoomOp};
use remedy_ui::a11y::{Action, Role};
use remedy_ui::testing::TestApp;
use remedy_ui::Window;

use crate::fs::Fs;
use crate::logic::GuiLaunch;
use crate::model::{ChatEntry, ChatLine, Live, MemberRow, Model, Screen, SessionState};

/// A running window on a hosted space.
pub struct Rig {
    pub app: TestApp,
    pub fs: Fs,
    win: Rc<RefCell<Option<Window>>>,
    dir: PathBuf,
    /// The made-up people's voice rooms. The host knows nothing of them, so the room state
    /// it sends after a join leaves them out; `settle` seats them again.
    seats: Vec<(u32, u32)>,
    // Last, so it is let go after the window: one rig at a time, since the window size
    // (FREESPEAK_TEST_SIZE) and the language in use are the whole process's.
    _one: std::sync::MutexGuard<'static, ()>,
}

static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

impl Drop for Rig {
    fn drop(&mut self) {
        self.fs.act(Model::leave_session);
        self.app.frames(2);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The leaf the made-up people start at.
pub const FIRST_LEAF: u32 = 9000;

impl Rig {
    /// Opens the window at `size` (`"1280x800"`), hosts a space and shows it in `theme`.
    pub fn new(size: &str, theme: &str) -> Rig {
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("fs-theme-{theme}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        std::fs::write(dir.join("settings.txt"), format!("onboarded=yes\nui_theme={theme}\n")).expect("settings");
        // The window takes the asked size only in quiet test runs.
        std::env::set_var("FREESPEAK_CI_QUIET", "1");
        std::env::set_var("FREESPEAK_TEST_SIZE", size);
        let launch = GuiLaunch { data_dir: dir.clone(), smoke: true, shot_tour: false, shot_out: dir.join("shots"), invite: None, start_minimized: false, auto_join: false, theme: None };
        let fs = Fs::new(Model::new(launch));
        let win = Rc::new(RefCell::new(None));
        let (f2, w2) = (fs.clone(), win.clone());
        let app = TestApp::new(crate::app::config(&fs), move |app| {
            *w2.borrow_mut() = Some(crate::app::open(app, &f2));
        });
        let mut rig = Rig { app, fs, win, dir, seats: Vec::new(), _one: one };
        let id = theme.to_owned();
        rig.fs.act(move |m| {
            m.change_settings(|s| s.ui_theme = id);
            m.host_settings.bind = "127.0.0.1:0".into();
            m.start_host();
        });
        for _ in 0..80 {
            rig.app.frames(2);
            if rig.fs.with(|m| matches!(m.screen, Screen::Session(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(rig.fs.with(|m| matches!(m.screen, Screen::Session(_))), "the hub started");
        // Made-up people stay: the fallback refresh from the host would drop them.
        rig.session(|s| s.last_member_refresh = Instant::now() + Duration::from_secs(36_000));
        rig.settle(8);
        rig
    }

    /// Runs frames, letting time pass.
    pub fn settle(&mut self, n: usize) {
        for _ in 0..n {
            self.app.frames(2);
            self.reseat();
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Puts back any made-up person the host's room state dropped.
    fn reseat(&mut self) {
        let seats = self.seats.clone();
        let missing = self.fs.with(|m| match &m.screen {
            Screen::Session(s) => seats.iter().any(|(l, _)| !s.rooms.occupancy.iter().any(|(o, _)| o == l)),
            _ => false,
        });
        if missing {
            self.session(move |s| {
                for (l, r) in seats {
                    if !s.rooms.occupancy.iter().any(|(o, _)| *o == l) {
                        s.rooms.occupancy.push((l, r));
                    }
                }
            });
        }
    }

    /// Changes the session directly, and has every view look again.
    pub fn session<T: Default>(&self, f: impl FnOnce(&mut SessionState) -> T) -> T {
        self.fs.act(|m| match &mut m.screen {
            Screen::Session(s) => f(s),
            _ => T::default(),
        })
    }

    /// Adds rooms (name, voice) through the host, as the room form does.
    pub fn rooms(&mut self, rooms: &[(&str, bool)]) {
        let ops: Vec<RoomOp> = rooms
            .iter()
            .map(|(n, v)| RoomOp::Create { name: (*n).to_owned(), kind: if *v { RoomKind::Voice } else { RoomKind::Text }, max_users: 0 })
            .collect();
        self.fs.with(|m| {
            if let Screen::Session(s) = &m.screen {
                if let Live::Host(h) = &s.live {
                    for op in ops {
                        let _ = h.apply_room_op(op);
                    }
                }
            }
        });
        for _ in 0..40 {
            self.settle(1);
            let have = self.fs.with(crate::stage::rooms_of);
            if rooms.iter().all(|(n, _)| have.iter().any(|r| r.name == *n)) {
                break;
            }
        }
        self.session(|s| s.last_member_refresh = Instant::now() + Duration::from_secs(36_000));
    }

    /// The id of the room called `name`.
    pub fn room(&self, name: &str) -> u32 {
        self.fs.with(crate::stage::rooms_of).into_iter().find(|r| r.name == name).map_or(0, |r| r.id)
    }

    /// Adds made-up people, each in the voice room named (or none); returns their leaves.
    pub fn people(&mut self, who: &[(&str, Option<&str>)]) -> Vec<u32> {
        let ids: Vec<Option<u32>> = who.iter().map(|(_, r)| r.map(|r| self.room(r))).collect();
        let names: Vec<String> = who.iter().map(|(n, _)| (*n).to_owned()).collect();
        let rooms = ids.clone();
        let leaves = self.session(move |s| {
            let start = FIRST_LEAF + s.members.iter().filter(|m| m.leaf >= FIRST_LEAF).count() as u32;
            let mut out = Vec::new();
            for (i, (name, room)) in names.into_iter().zip(ids).enumerate() {
                let leaf = start + i as u32;
                let fp = format!("{:064x}", u128::from(leaf).wrapping_mul(0x9E37_79B9_7F4A_7C15_F39C_C060_5CED_C835));
                s.members.push(MemberRow { leaf, name, fingerprint: fp, volume: 1.0 });
                if let Some(r) = room {
                    s.rooms.occupancy.push((leaf, r));
                }
                out.push(leaf);
            }
            s.last_member_refresh = Instant::now() + Duration::from_secs(36_000);
            out
        });
        for (l, r) in leaves.iter().zip(rooms) {
            if let Some(r) = r {
                self.seats.push((*l, r));
            }
        }
        leaves
    }

    /// Puts you in the voice room named, as joining does on the model's side.
    pub fn join(&mut self, room: &str) {
        let id = self.room(room);
        crate::stage::join_voice(&self.fs, id);
        self.settle(6);
        self.session(|s| s.last_member_refresh = Instant::now() + Duration::from_secs(36_000));
    }

    /// Makes `leaf` talk now at `level`.
    pub fn talk(&self, leaf: u32, level: f32) {
        self.fs.act(move |m| {
            m.levels.insert(leaf, (level, Instant::now()));
            if let Screen::Session(s) = &mut m.screen {
                s.last_spoke.insert(leaf, Instant::now());
            }
        });
    }

    /// Adds a message from `leaf` in the open text room, `ago` seconds back, with reactions
    /// (emoji, how many).
    pub fn say(&self, leaf: u32, text: &str, ago: u64, reactions: &[(&str, usize)]) {
        let text = text.to_owned();
        let reactions: Vec<(String, usize)> = reactions.iter().map(|(e, n)| ((*e).to_owned(), *n)).collect();
        self.session(move |s| {
            let Some(who) = s.members.iter().find(|m| m.leaf == leaf).cloned() else { return };
            let n = s.messages.len() as u8;
            let id = [n.wrapping_add(1), (leaf & 0xff) as u8, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, n];
            let msg = ChatMessage {
                sender_leaf: leaf,
                pseudonym: who.name.clone(),
                fingerprint: who.fingerprint.clone(),
                text,
                room_id: s.current_text_room,
                msg_id: id,
                ..ChatMessage::default()
            };
            let at = SystemTime::now() - Duration::from_secs(ago);
            s.messages.push(ChatEntry { line: ChatLine::Text(msg), at });
            if !reactions.is_empty() {
                let fps: Vec<String> = s.members.iter().map(|m| m.fingerprint.clone()).collect();
                let chips = reactions
                    .into_iter()
                    .map(|(emoji, k)| crate::emoji::Chip { emoji, who: fps.iter().take(k.max(1)).cloned().collect() })
                    .collect();
                s.reactions.insert(id, chips);
            }
        });
    }

    /// Every name a screen reader hears, lower-cased.
    pub fn names(&self) -> Vec<(Role, String)> {
        self.app.reader_view().into_iter().filter_map(|n| n.name.map(|s| (n.role, s.to_lowercase()))).collect()
    }

    pub fn has(&self, part: &str) -> bool {
        let part = part.to_lowercase();
        self.names().iter().any(|(_, n)| n.contains(&part))
    }

    /// The first element of `role` whose name holds `part`.
    pub fn find(&self, role: Role, part: &str) -> Option<remedy_ui::El> {
        let part = part.to_lowercase();
        let n = self.app.reader_view().into_iter().find(|n| n.role == role && n.name.as_ref().is_some_and(|s| s.to_lowercase().contains(&part)))?;
        self.app.ui()?.element_by_node_id(n.id)
    }

    /// Does `action` on the first node of `role` whose name holds `part`.
    pub fn act(&mut self, role: Role, part: &str, action: Action) -> bool {
        let part = part.to_lowercase();
        let hit = self.app.reader_view().into_iter().find(|n| n.role == role && n.name.as_ref().is_some_and(|s| s.to_lowercase().contains(&part)));
        let (Some(n), Some(ui)) = (hit, self.app.ui()) else { return false };
        let done = ui.accessibility_action(n.id, action);
        self.settle(2);
        done
    }

    /// Saves a picture of the window to `path`.
    pub fn shot(&mut self, path: &std::path::Path) {
        self.settle(4);
        let window = self.win.borrow().clone().expect("the window");
        let got = Rc::new(RefCell::new(None));
        let g = got.clone();
        window.snapshot(move |p| *g.borrow_mut() = p);
        self.app.frames(1);
        let picture = got.borrow_mut().take().expect("a picture of the window");
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut rgba = picture.pixels.to_vec();
        for p in rgba.as_chunks_mut::<4>().0 {
            p[3] = 255;
        }
        freespeak_core::media::save_rgba_png(path, picture.width, picture.height, &rgba).expect("save the picture");
    }

    /// A populated space for pictures: rooms with people, someone talking, messages with
    /// reactions.
    pub fn populate(&mut self) -> Vec<u32> {
        self.rooms(&[("Lounge", false), ("Off-topic", false), ("Stage", true), ("AFK", true)]);
        let general = self.fs.with(|m| crate::stage::rooms_of(m).into_iter().find(|r| r.voice).map(|r| r.name)).unwrap_or_default();
        self.join(&general);
        let leaves = self.people(&[("Maple Wren", Some(&general)), ("River Crow", Some(&general)), ("Otter Lynn", Some("Stage")), ("Cedar Finch", Some("Stage")), ("Juniper Fox", None)]);
        if let Some(r) = self.fs.with(crate::stage::rooms_of).into_iter().find(|r| !r.voice) {
            crate::stage::open_text(&self.fs, r.id);
        }
        self.say(leaves[0], "pushing the build now \u{1F680} then coffee \u{2615}", 420, &[]);
        self.say(leaves[1], "nice, the desk theme looks great", 300, &[(":thumbsup:", 2)]);
        self.say(leaves[0], "GG", 120, &[(":trophy:", 3), (":fire:", 1)]);
        self.say(leaves[1], "anyone up for a round later?", 40, &[]);
        self.talk(leaves[0], 0.85);
        self.settle(6);
        leaves
    }
}

/// Where the theme pictures go.
pub fn shots_dir() -> PathBuf {
    std::env::var_os("FREESPEAK_THEME_SHOTS").map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("freespeak-theme-shots"))
}
