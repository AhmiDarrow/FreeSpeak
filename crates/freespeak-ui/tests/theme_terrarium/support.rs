//! A hosted space on the in-memory window host for the Terrarium, Constellation and River
//! tests: made-up people, rooms and messages put straight into the model, presses by the
//! names a screen reader hears, the accessibility audit, right to left, and pictures of the
//! window.
#![allow(dead_code)]

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use freespeak_core::host::ChatMessage;
use freespeak_core::rooms::{RoomKind, RoomOp};
use freespeak_ui::fs::Fs;
use freespeak_ui::logic::GuiLaunch;
use freespeak_ui::model::{ChatEntry, ChatLine, Live, MemberRow, Model, Screen, SessionState};
use freespeak_ui::stage::{self, Room};
use remedy_ui::a11y::{Action, Role};
use remedy_ui::testing::TestApp;
use remedy_ui::Window;

/// One window at a time: the window size is read from the environment.
static ONE: Mutex<()> = Mutex::new(());

pub const FIRST_LEAF: u32 = 9000;

pub struct Session {
    pub app: TestApp,
    pub fs: Fs,
    win: Rc<RefCell<Option<Window>>>,
    dir: PathBuf,
    /// Made-up people and their voice rooms, put back after the host sends its rooms.
    seated: Vec<(u32, u32)>,
    _one: MutexGuard<'static, ()>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.fs.act(Model::leave_session);
        self.app.frames(2);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Session {
    /// A window of `size` ("1280x800") on a space hosted here, shown in `theme`.
    pub fn open(theme: &str, size: &str) -> Session {
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("fs-{theme}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        std::fs::write(dir.join("settings.txt"), format!("onboarded=yes\nui_theme={theme}\ndisplay_name=Amber Walrus\n")).expect("settings");
        // The window takes the asked size only in quiet test runs.
        std::env::set_var("FREESPEAK_CI_QUIET", "1");
        std::env::set_var("FREESPEAK_TEST_SIZE", size);
        let launch = GuiLaunch { data_dir: dir.clone(), smoke: true, shot_tour: false, shot_out: dir.join("shots"), invite: None, start_minimized: false, auto_join: false, theme: None };
        let fs = Fs::new(Model::new(launch));
        let win = Rc::new(RefCell::new(None));
        let (f2, w2) = (fs.clone(), win.clone());
        let app = TestApp::new(freespeak_ui::app::config(&fs), move |app| {
            *w2.borrow_mut() = Some(freespeak_ui::app::open(app, &f2));
        });
        let mut s = Session { app, fs, win, dir, seated: Vec::new(), _one: one };
        let id = theme.to_owned();
        s.fs.act(move |m| {
            m.change_settings(|st| st.ui_theme = id);
            m.host_settings.bind = "127.0.0.1:0".into();
            m.start_host();
        });
        for _ in 0..80 {
            s.app.frames(2);
            if s.fs.with(|m| matches!(m.screen, Screen::Session(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(s.fs.with(|m| matches!(m.screen, Screen::Session(_))), "the hub started");
        s.session(|st| st.last_member_refresh = Instant::now() + Duration::from_secs(36_000));
        s.settle(8);
        assert_eq!(s.fs.with(|m| freespeak_ui::themes::current(m).id), theme, "the theme is on screen");
        s
    }

    pub fn settle(&mut self, n: usize) {
        for _ in 0..n {
            self.app.frames(2);
            std::thread::sleep(Duration::from_millis(20));
        }
        self.reseat();
    }

    /// Changes the session directly; every view looks again.
    pub fn session<T: Default>(&self, f: impl FnOnce(&mut SessionState) -> T) -> T {
        self.fs.act(|m| match &mut m.screen {
            Screen::Session(s) => f(s),
            _ => T::default(),
        })
    }

    fn reseat(&mut self) {
        let seated = self.seated.clone();
        if seated.is_empty() {
            return;
        }
        let missing = self.fs.with(|m| match &m.screen {
            Screen::Session(s) => seated.iter().any(|x| !s.rooms.occupancy.contains(x)),
            _ => false,
        });
        if missing {
            self.session(move |s| {
                s.rooms.occupancy.retain(|(l, _)| !seated.iter().any(|(x, _)| x == l));
                s.rooms.occupancy.extend(seated);
                s.last_member_refresh = Instant::now() + Duration::from_secs(36_000);
            });
            self.app.frames(2);
        }
    }

    /// Adds rooms (name, voice) through the host, as the room form does.
    pub fn rooms(&mut self, rooms: &[(String, bool)]) {
        let ops: Vec<RoomOp> = rooms.iter().map(|(n, v)| RoomOp::Create { name: n.clone(), kind: if *v { RoomKind::Voice } else { RoomKind::Text }, max_users: 0 }).collect();
        self.fs.with(|m| {
            if let Screen::Session(s) = &m.screen {
                if let Live::Host(h) = &s.live {
                    for op in ops {
                        let _ = h.apply_room_op(op);
                    }
                }
            }
        });
        for _ in 0..60 {
            self.settle(1);
            let have = self.fs.with(stage::rooms_of);
            if rooms.iter().all(|(n, _)| have.iter().any(|r| &r.name == n)) {
                break;
            }
        }
    }

    pub fn room(&self, name: &str) -> u32 {
        self.fs.with(stage::rooms_of).into_iter().find(|r| r.name == name).map_or(0, |r| r.id)
    }

    /// Adds made-up people, each in the voice room named (or none); returns their leaves.
    pub fn people(&mut self, who: &[(String, Option<String>)]) -> Vec<u32> {
        let ids: Vec<Option<u32>> = who.iter().map(|(_, r)| r.as_ref().map(|r| self.room(r))).collect();
        let names: Vec<String> = who.iter().map(|(n, _)| n.clone()).collect();
        let leaves = self.session(move |s| {
            let start = FIRST_LEAF + s.members.iter().filter(|m| m.leaf >= FIRST_LEAF).count() as u32;
            let mut out = Vec::new();
            for (i, (name, room)) in names.into_iter().zip(ids).enumerate() {
                let leaf = start + i as u32;
                let fp = format!("{:064x}", u128::from(leaf).wrapping_mul(0x9E37_79B9_7F4A_7C15_F39C_C060_5CED_C835));
                s.members.push(MemberRow { leaf, name, fingerprint: fp, volume: 1.0 });
                out.push((leaf, room));
            }
            s.last_member_refresh = Instant::now() + Duration::from_secs(36_000);
            out
        });
        for (leaf, room) in &leaves {
            if let Some(r) = room {
                self.seated.push((*leaf, *r));
            }
        }
        self.reseat();
        leaves.into_iter().map(|(l, _)| l).collect()
    }

    /// Joins the voice room named.
    pub fn join(&mut self, room: &str) {
        let id = self.room(room);
        stage::join_voice(&self.fs, id);
        self.settle(6);
    }

    /// `leaf` talks now at `level` (it fades in about half a second).
    pub fn talk(&self, leaf: u32, level: f32) {
        self.fs.act(move |m| {
            m.levels.insert(leaf, (level, Instant::now()));
            if let Screen::Session(s) = &mut m.screen {
                s.last_spoke.insert(leaf, Instant::now());
            }
        });
    }

    /// A message from `leaf` in the open text room, `ago` seconds back, with reactions.
    pub fn say(&self, leaf: u32, text: &str, ago: u64, reactions: &[(&str, usize)]) {
        let text = text.to_owned();
        let reactions: Vec<(String, usize)> = reactions.iter().map(|(e, n)| ((*e).to_owned(), *n)).collect();
        self.session(move |s| {
            let who = s.members.iter().find(|m| m.leaf == leaf).cloned().or_else(|| s.members.first().cloned());
            let Some(who) = who else { return };
            let n = s.messages.len() as u32;
            let mut id = [7u8; 16];
            id[..4].copy_from_slice(&n.to_le_bytes());
            id[4..8].copy_from_slice(&leaf.to_le_bytes());
            let msg = ChatMessage { sender_leaf: who.leaf, pseudonym: who.name.clone(), fingerprint: who.fingerprint.clone(), text, room_id: s.current_text_room, msg_id: id, ..ChatMessage::default() };
            let at = SystemTime::now() - Duration::from_secs(ago);
            s.messages.push(ChatEntry { line: ChatLine::Text(msg), at });
            s.messages.sort_by_key(|e| e.at);
            if !reactions.is_empty() {
                let fps: Vec<String> = s.members.iter().map(|m| m.fingerprint.clone()).collect();
                let chips = reactions.into_iter().map(|(emoji, k)| freespeak_ui::emoji::Chip { emoji, who: fps.iter().take(k.max(1)).cloned().collect() }).collect();
                s.reactions.insert(id, chips);
            }
        });
    }

    /// A populated space: Lounge and Off-topic (text), Stage and AFK (voice) and `extra`
    /// more rooms with long names; you, Maple Wren (talking) and River Crow in the first
    /// voice room, `crowd` more on the Stage, Otter Lynn on the AFK, Juniper Fox not in
    /// voice; messages with reactions in the Lounge. Returns the rooms.
    pub fn populate(&mut self, crowd: usize, extra: usize) -> Vec<Room> {
        let mut rooms: Vec<(String, bool)> = vec![("Lounge".into(), false), ("Off-topic".into(), false), ("Stage".into(), true), ("AFK".into(), true)];
        for i in 0..extra {
            rooms.push((format!("A rather long node name for testing number {}", i + 1), i % 2 == 0));
        }
        self.rooms(&rooms);
        let general = self.fs.with(|m| stage::rooms_of(m).into_iter().find(|r| r.voice).map(|r| r.name)).unwrap_or_default();
        self.join(&general);
        let mut who: Vec<(String, Option<String>)> = vec![
            ("Maple Wren".into(), Some(general.clone())),
            ("River Crow".into(), Some(general.clone())),
            ("Otter Lynn".into(), Some("AFK".into())),
            ("Cedar Finch".into(), Some("Stage".into())),
            ("Juniper Fox".into(), None),
        ];
        for i in 0..crowd {
            who.push((format!("Guest {:02}", i + 1), Some("Stage".into())));
        }
        let leaves = self.people(&who);
        let lounge = self.room("Lounge");
        stage::open_text(&self.fs, lounge);
        self.settle(2);
        self.say(leaves[1], "Anyone in the Lounge? I posted a clip.", 900, &[]);
        self.say(leaves[0], "pushing the build now \u{1F680} then coffee \u{2615}", 420, &[(":rocket:", 1)]);
        self.say(leaves[1], "nice, the new theme looks great", 300, &[(":thumbsup:", 2)]);
        self.say(leaves[3], "the river one is my favourite", 200, &[]);
        self.say(leaves[0], "GG", 60, &[(":trophy:", 3), (":fire:", 1)]);
        self.talk(leaves[0], 0.85);
        self.settle(6);
        self.fs.with(stage::rooms_of)
    }

    pub fn names(&self) -> Vec<(Role, String)> {
        self.app.reader_view().into_iter().filter_map(|n| n.name.map(|s| (n.role, s.to_lowercase()))).collect()
    }

    pub fn has(&self, part: &str) -> bool {
        let part = part.to_lowercase();
        self.names().iter().any(|(_, n)| n.contains(&part))
    }

    /// Presses the first control whose name holds `part`.
    pub fn press_named(&mut self, part: &str) -> bool {
        let part = part.to_lowercase();
        let hit = self.app.reader_view().into_iter().find(|n| {
            n.name.as_ref().is_some_and(|s| s.to_lowercase().contains(&part))
                && matches!(n.role, Role::Button | Role::Check | Role::Switch | Role::Radio | Role::ListItem | Role::Link | Role::Tab)
        });
        let (Some(n), Some(ui)) = (hit, self.app.ui()) else { return false };
        let done = ui.accessibility_action(n.id, Action::Click);
        self.settle(3);
        done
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

    /// Turns the volume slider of the person named up or down.
    pub fn slide(&mut self, name: &str, up: bool) -> bool {
        self.act(Role::Slider, name, if up { Action::Increment } else { Action::Decrement })
    }

    pub fn leaf_of(&self, name: &str) -> u32 {
        self.fs.with(stage::people_of).into_iter().find(|p| p.name == name).map_or(0, |p| p.leaf)
    }

    pub fn volume(&self, leaf: u32) -> f32 {
        self.fs.with(stage::people_of).into_iter().find(|p| p.leaf == leaf).map_or(-1.0, |p| p.volume)
    }

    pub fn my_voice_room(&self) -> Option<u32> {
        self.fs.with(|m| stage::now_of(m).and_then(|n| n.voice_room))
    }

    pub fn muted(&self) -> bool {
        self.fs.with(|m| stage::now_of(m).is_some_and(|n| n.muted))
    }

    /// The accessibility audit finds nothing, and nothing reaches past the window.
    pub fn audit_clean(&mut self, what: &str) {
        self.settle(3);
        let ui = self.app.ui().expect("the window");
        let problems = remedy_ui::devtools::audit(&ui);
        assert!(problems.is_empty(), "{what}: accessibility audit: {problems:?}");
    }

    /// Switches to a right-to-left language (a made-up Hebrew with no words of its own).
    pub fn rtl(&mut self) {
        let langs = self.dir.join("langs");
        let _ = std::fs::create_dir_all(&langs);
        std::fs::write(langs.join("he.flang"), "# freespeak-language 1\nname = \"Test RTL\"\ncode = \"he\"\ndirection = \"rtl\"\nplural = \"one-other\"\n").expect("language file");
        let _ = freespeak_ui::lang::set(&langs, "he");
        self.fs.act(|m| m.change_settings(|s| s.language = "he".into()));
        self.settle(8);
        assert!(freespeak_ui::lang::is_rtl(), "right to left is on");
    }

    /// Back to English.
    pub fn ltr(&mut self) {
        let _ = freespeak_ui::lang::set(&self.dir.join("langs"), "en");
        self.fs.act(|m| m.change_settings(|s| s.language = "en".into()));
        self.settle(4);
    }

    /// Saves a picture of the window as `name`.png in the shots folder.
    pub fn shot(&mut self, name: &str) {
        self.settle(4);
        let window = self.win.borrow().clone().expect("the window");
        let got = Rc::new(RefCell::new(None));
        let g = got.clone();
        window.snapshot(move |p| *g.borrow_mut() = p);
        self.app.frames(1);
        let picture = got.borrow_mut().take().expect("a picture of the window");
        let dir = shots_dir();
        let _ = std::fs::create_dir_all(&dir);
        let mut rgba = picture.pixels.to_vec();
        for p in rgba.as_chunks_mut::<4>().0 {
            p[3] = 255;
        }
        freespeak_core::media::save_rgba_png(&dir.join(format!("{name}.png")), picture.width, picture.height, &rgba).expect("save the picture");
    }
}

/// Where pictures go: `FREESPEAK_THEME_SHOTS`, when set.
pub fn shots_dir() -> PathBuf {
    std::env::var_os("FREESPEAK_THEME_SHOTS").map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("freespeak-theme-shots"))
}

/// Pictures are taken only when `FREESPEAK_THEME_SHOTS` is set.
pub fn shots_wanted() -> bool {
    std::env::var_os("FREESPEAK_THEME_SHOTS").is_some()
}

/// Pictures of `theme` in a populated space, at a desk window's size and a phone's.
pub fn pictures(theme: &str) {
    if !shots_wanted() {
        return;
    }
    // The desktop, a phone, and FreeSpeak's own first window (app.rs opens it at 1080 x 760).
    for (size, tag) in [("1280x800", "desktop"), ("400x800", "phone"), ("1080x760", "window")] {
        let mut s = Session::open(theme, size);
        let rooms = s.populate(2, 0);
        let maple = s.leaf_of("Maple Wren");
        let _ = rooms;
        s.talk(maple, 0.9);
        s.app.frames(2);
        s.shot(&format!("{theme}-{tag}"));
    }
}
