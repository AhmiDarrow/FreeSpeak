//! The picture tour: every screen of FreeSpeak, saved as PNG files under the names the egui
//! build's `--shot-tour` used. `freespeak --shot-tour --out <dir>` runs it in the real window
//! ([`run_live`]); `tests/tour.rs` runs the same steps on the in-memory host.
//!
//! It never touches the person's own data: [`prepare`] makes a fresh data folder in
//! `FREESPEAK_TOUR_DATA` (the system's temporary folder by default). Settings shows the data
//! folder and suggests a backup file in the person's Documents, so for pictures that say
//! nothing about the computer, give a relative path (`target/tour-data`): the folder is then
//! shown as that relative path, and the suggested backup file lands in the tour's own folder
//! too (the tour process's `USERPROFILE` is pointed there). In the language and skin
//! `FREESPEAK_TOUR_LANG` and `FREESPEAK_TOUR_SKIN` ask for (`en` and `dark`), and removes it
//! afterwards. `FREESPEAK_TOUR_SIZE` (`WxH`) sizes the window, `FREESPEAK_TOUR_THEME` picks the
//! theme and `FREESPEAK_TOUR_ZOOM` (a percent, 50 to 300) sets FreeSpeak's own Interface size, which
//! is how the tour checks larger scaling: it never changes the computer's display settings. The people in the pictures are
//! made-up members and a made-up friend who join over the loopback network; every name is
//! one FreeSpeak generates or the egui tour used.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use freespeak_core::client;
use freespeak_core::friend;
use freespeak_core::roles::{ModOp, PERM_VIEW, ROLE_MEMBER};
use freespeak_core::rooms::{RoomKind, RoomOp, GENERAL_TEXT_ROOM_ID, GENERAL_VOICE_ROOM_ID};
use freespeak_core::roster::{self, Roster, SpaceRole};
use remedy_ui::a11y::{Action, Role};
use remedy_ui::input::{Key, KeyEvent};
use remedy_ui::{App, Ui, Window};

use crate::fs::{Fs, Overlay};
use crate::logic::{FirstStep, GuiLaunch, SettingsTab};
use crate::model::{Live, Model, Screen};

/// The tour's own data folder, removed when dropped.
pub struct Workspace(PathBuf);

impl Workspace {
    /// The folder: the data folder is `data` inside it, the made-up people's beside it.
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A fresh data folder for a tour writing to `out`, and the launch that opens FreeSpeak on it.
pub fn prepare(out: &Path) -> Result<(GuiLaunch, Workspace), String> {
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let base = std::env::var_os("FREESPEAK_TOUR_DATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let work = Workspace(base.join(format!("fs-tour-{}-{nanos}", std::process::id())));
    // The backup suggestion (Settings, General) is under the person's Documents: in the tour,
    // under the tour's own folder. Only this process sees the change.
    std::fs::create_dir_all(work.0.join("Documents")).map_err(|e| format!("{}: {e}", work.0.display()))?;
    std::env::set_var("USERPROFILE", &work.0);
    let data = work.0.join("data");
    std::fs::create_dir_all(&data).map_err(|e| format!("{}: {e}", data.display()))?;
    // A settings file as a new install has it, in the language and skin asked for.
    std::fs::write(data.join("settings.txt"), format!("language={}\nskin={}\nui_scale={}\n", lang(), skin(), zoom()))
        .map_err(|e| format!("{}: {e}", data.display()))?;
    let launch = GuiLaunch {
        data_dir: data,
        // No tray, notifications or background work: the tour only looks.
        smoke: true,
        shot_tour: true,
        shot_out: out.to_path_buf(),
        invite: None,
        start_minimized: false,
        auto_join: false,
        // `FREESPEAK_TOUR_THEME=<id>`: the tour in that theme (Traditional without it).
        theme: std::env::var("FREESPEAK_TOUR_THEME").ok(),
    };
    Ok((launch, work))
}

fn lang() -> String {
    std::env::var("FREESPEAK_TOUR_LANG").unwrap_or_else(|_| "en".into())
}

/// FreeSpeak's own Interface size for the tour, in percent (`FREESPEAK_TOUR_ZOOM`, 100 without it).
fn zoom() -> u16 {
    std::env::var("FREESPEAK_TOUR_ZOOM").ok().and_then(|v| v.trim().trim_end_matches('%').parse::<u16>().ok()).unwrap_or(100).clamp(50, 300)
}

fn skin() -> String {
    std::env::var("FREESPEAK_TOUR_SKIN").unwrap_or_else(|_| "dark".into())
}

/// The window size `FREESPEAK_TOUR_SIZE` asks for (`WxH`).
pub fn size() -> Option<(f32, f32)> {
    let s = std::env::var("FREESPEAK_TOUR_SIZE").ok()?;
    let (w, h) = s.split_once('x')?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
}

/// A change a step makes: to the model, or to the window through its controls.
pub type Change = Box<dyn FnOnce(&Fs, &Ui)>;

/// One step of the tour.
pub enum Step {
    /// Change something (the model, or the window through its controls).
    Do(Change),
    /// Wait, giving the network a moment, until this holds (or a few seconds pass).
    Settle(Box<dyn Fn(&Model) -> bool>),
    /// Save a picture of the window as `<name>.png`.
    Shot(String),
}

fn act(f: impl FnOnce(&Fs, &Ui) + 'static) -> Step {
    Step::Do(Box::new(f))
}

fn shot(name: &str) -> Step {
    Step::Shot(name.to_owned())
}

fn settle(done: impl Fn(&Model) -> bool + 'static) -> Step {
    Step::Settle(Box::new(done))
}

/// Saves a window picture (premultiplied; the window is opaque, so alpha becomes opaque).
pub fn save(out: &Path, name: &str, picture: &remedy_ui::paint::Image) -> Result<(), String> {
    let mut rgba = picture.pixels.to_vec();
    for p in rgba.as_chunks_mut::<4>().0 {
        p[3] = 255;
    }
    let path = out.join(format!("{name}.png"));
    freespeak_core::media::save_rgba_png(&path, picture.width, picture.height, &rgba).map_err(|e| format!("{}: {e}", path.display()))
}

fn go(step: FirstStep) -> Step {
    act(move |fs, _| {
        fs.act(move |m| {
            if let Screen::FirstRun(fr) = &mut m.screen {
                fr.step = step;
            }
        })
    })
}

/// Opens Settings on `tab`.
fn settings(tab: SettingsTab) -> [Step; 2] {
    [act(|fs, _| fs.overlay.set(Overlay::None)), act(move |fs, _| {
        fs.act(move |m| m.settings_tab = Some(tab));
        fs.overlay.set(Overlay::Settings);
    })]
}

/// Presses the control named `name`, whatever kind of control it is.
pub fn press(ui: &Ui, name: &str) -> bool {
    let roles = [Role::Button, Role::Tab, Role::Radio, Role::ListItem, Role::Link, Role::Switch, Role::MenuItem];
    let node = ui.reader_view().into_iter().find(|n| roles.contains(&n.role) && n.name.as_deref() == Some(name));
    node.is_some_and(|n| ui.accessibility_action(n.id, Action::Click))
}

/// Scrolls the page so the part named `name` (a section, or a caption) starts in view, with
/// what follows it under it.
pub fn reveal(ui: &Ui, name: &str) -> bool {
    let nodes = ui.reader_view();
    let node = nodes.iter().find(|n| n.role == Role::Group && n.name.as_deref() == Some(name)).or_else(|| nodes.iter().find(|n| n.name.as_deref() == Some(name)));
    let Some(el) = node.and_then(|n| ui.element_by_node_id(n.id)) else { return false };
    if let Some(head) = nodes.iter().find(|n| n.role == Role::Button && n.name.as_deref() == Some(name) && n.expanded == Some(false)) {
        ui.accessibility_action(head.id, Action::Click);
    }
    let width = el.bounds().map_or(0.0, |b| b.width());
    el.scroll_rect_into_view(remedy_ui::core::Rect::new(0.0, 0.0, width, 420.0));
    true
}

/// Focuses the text field named `name` and types `text` into it, key by key.
pub fn type_into(ui: &Ui, name: &str, text: &str) {
    let node = ui.reader_view().into_iter().find(|n| {
        matches!(n.role, Role::TextInput | Role::SearchInput | Role::MultilineTextInput)
            && n.name.as_deref() == Some(name)
    });
    let Some(el) = node.and_then(|n| ui.element_by_node_id(n.id)) else { return };
    el.focus();
    for c in text.chars() {
        let key = if c == ' ' { Key::Space } else { Key::Character(c.to_lowercase().collect()) };
        let press = KeyEvent::press(key.clone()).with_text(Some(c.to_string()));
        ui.key(&press);
        ui.key(&KeyEvent::release(key));
    }
}

fn with_host(fs: &Fs, f: impl FnOnce(&freespeak_core::host::HostHandle)) {
    fs.with(|m| {
        if let Screen::Session(s) = &m.screen {
            if let Live::Host(h) = &s.live {
                f(h);
            }
        }
    });
}

/// Members who join the space on their own threads: two on the Stage, one AFK, and two
/// lines in the Lounge (the egui tour's people).
fn seed_rooms(fs: &Fs, parent: &Path) {
    let mut invite = None;
    with_host(fs, |h| {
        for (name, kind) in [("Lounge", RoomKind::Text), ("Off-topic", RoomKind::Text), ("Stage", RoomKind::Voice), ("AFK", RoomKind::Voice)] {
            let _ = h.apply_room_op(RoomOp::Create { name: name.into(), kind, max_users: 0 });
        }
        invite = h.issue_invite(3600, 8).ok().map(|i| i.to_string_token());
    });
    let Some(invite) = invite else { return };
    let room = |name: &str| fs.with(|m| match &m.screen {
        Screen::Session(s) => s.rooms.rooms.iter().find(|r| r.name == name).map(|r| r.id),
        _ => None,
    });
    let (lounge, stage, afk) = (room("Lounge").unwrap_or(3), room("Stage").unwrap_or(5), room("AFK").unwrap_or(6));
    let peers: [(&str, u32, Option<&str>); 3] = [
        ("Maple Wren", stage, Some("Anyone in the Lounge? I posted a clip.")),
        ("River Crow", stage, Some("Yes \u{2014} saving it here so General stays quiet.")),
        ("Otter Lynn", afk, None),
    ];
    for (i, (name, voice, msg)) in peers.into_iter().enumerate() {
        let (parent, invite, name, msg) = (parent.to_path_buf(), invite.clone(), name.to_owned(), msg.map(str::to_owned));
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(250 * (i as u64 + 1)));
            let dir = parent.join(format!("peer-{}", name.replace(' ', "-").to_lowercase()));
            let _ = std::fs::create_dir_all(&dir);
            if client::join(dir.clone(), &invite, Some(name)).is_err() {
                return;
            }
            let Ok((c, _)) = client::chat(dir) else { return };
            let _ = c.join_room(voice);
            if let Some(text) = msg {
                std::thread::sleep(Duration::from_millis(400));
                let _ = c.send_chat_in(&text, lounge);
            }
            std::thread::sleep(Duration::from_secs(60));
            c.shutdown();
        });
    }
}

/// A private Staff room, and Dice the bot with a card and a look-alike link.
fn seed_roles_bots(fs: &Fs, parent: &Path) {
    let mut token = None;
    with_host(fs, |h| {
        let _ = h.apply_room_op(RoomOp::Create { name: "Staff".into(), kind: RoomKind::Text, max_users: 4 });
        token = h.issue_bot_invite_with_scopes(3600, 1, freespeak_core::bots::SCOPE_CHAT).ok().map(|i| i.to_string_token());
    });
    let staff = fs.with(|m| match &m.screen {
        Screen::Session(s) => s.rooms.rooms.iter().find(|r| r.name == "Staff").map(|r| r.id),
        _ => None,
    });
    if let Some(staff) = staff {
        with_host(fs, |h| {
            let _ = h.apply_room_op(RoomOp::SetPrivate { id: staff, private: true });
            let _ = h.apply_mod_op(ModOp::SetOverride { room_id: staff, role_id: ROLE_MEMBER, permissions: 0, mask: PERM_VIEW });
        });
    }
    let Some(token) = token else { return };
    let dir = parent.join("bot-dice");
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        let _ = std::fs::create_dir_all(&dir);
        if client::join_bot(dir.clone(), &token, Some("Dice".into())).is_err() {
            return;
        }
        let Ok((c, _)) = client::chat(dir) else { return };
        let _ = c.join_room(GENERAL_VOICE_ROOM_ID);
        std::thread::sleep(Duration::from_millis(400));
        let _ = c.send_chat_in("Hi, I am a bot. Try !roll 2d6.", GENERAL_TEXT_ROOM_ID);
        if let Ok(rich) = freespeak_core::RichMessage::new(GENERAL_TEXT_ROOM_ID, "")
            .map(|m| m.card(freespeak_core::Card::new().title("Today's roll").description("2d6 came up 5 and 6.").color(0x5a8c7e)))
        {
            let _ = c.send_rich(rich);
        }
        let _ = c.send_chat_in("Careful with links: https://p\u{0430}ypal.com/login", GENERAL_TEXT_ROOM_ID);
        std::thread::sleep(Duration::from_secs(60));
        c.shutdown();
    });
}

/// A friend, Cedar Finch, paired on the loopback network, with one unread message.
fn seed_friend(fs: &Fs, parent: &Path) -> Option<[u8; 16]> {
    let cedar = parent.join("friend-cedar");
    let _ = std::fs::create_dir_all(&cedar);
    roster::install_identity(&cedar, &cedar.join("tmp"), false, "Cedar Finch").ok()?;
    let (data, name) = fs.with(|m| (m.data_dir.clone(), m.settings.display_name.clone()));
    let offer = friend::offer(&data, "127.0.0.1:0", &name).ok()?;
    friend::accept(&cedar, &offer.token, "Cedar Finch").ok()?;
    let _ = friend::finish_offer(&data, &offer);
    let id = offer.record.id;
    fs.act(move |m| {
        m.bg_hosts.insert(id, offer.handle);
        if let Ok(r) = Roster::load(&m.data_dir) {
            m.roster = r;
        }
        if let Some(f) = m.roster.friends.iter_mut().find(|f| f.id == id) {
            if f.name == "Pending invite" || f.name.is_empty() {
                f.name = "Cedar Finch".into();
            }
            f.unread = 1;
        }
        if let Some(s) = m.roster.spaces.iter_mut().find(|s| s.role == SpaceRole::Host) {
            if s.name == "My hub" {
                s.name = "Home lab".into();
            }
        }
        let _ = m.roster.save(&m.data_dir);
        m.online.insert(id, true);
    });
    Some(id)
}

/// The tour, step by step, with the made-up people's folders under `work`.
pub fn steps(work: &Path) -> Vec<Step> {
    let work = work.to_path_buf();
    let (w1, w2, w3) = (work.clone(), work.clone(), work);
    let friend: Rc<std::cell::Cell<Option<[u8; 16]>>> = Rc::default();
    let (f1, f2) = (friend.clone(), friend);
    let mut v = vec![
        // The first run.
        shot("01-welcome"),
        go(FirstStep::Name),
        shot("02-name"),
        go(FirstStep::Look),
        shot("34-first-run-look"),
        go(FirstStep::Voice),
        shot("35-first-run-voice"),
        go(FirstStep::Ready),
        shot("36-first-run-ready"),
        go(FirstStep::Host),
        shot("04-host-setup"),
        // A space hosted here, with people in its rooms.
        act(|fs, _| {
            fs.act(|m| {
                m.settings.onboarded = true;
                m.persist();
                // Any free port, also where a hub already runs.
                if let Screen::FirstRun(fr) = &mut m.screen {
                    fr.bind = "127.0.0.1:0".into();
                }
                m.host_settings.bind = "127.0.0.1:0".into();
                m.start_host();
            })
        }),
        settle(|m| matches!(m.screen, Screen::Session(_))),
        shot("05-session"),
        act(move |fs, _| seed_rooms(fs, &w1)),
        settle(|m| match &m.screen {
            Screen::Session(s) => s.members.len() >= 4 && s.unread.values().any(|n| *n > 0),
            _ => false,
        }),
        shot("14-rooms-session"),
        act(|_, ui| type_into(ui, "Node name", "Clips")),
        shot("15-room-create"),
        act(|fs, _| {
            if let Some(room) = fs.with(crate::stage::rooms_of).into_iter().find(|r| !r.voice) {
                crate::stage::open_text(fs, room.id);
            }
        }),
        // Chat with FreeSpeak's emoji, the pickers and completion.
        act(|fs, _| {
            fs.act(|m| {
                if let Screen::Session(s) = &mut m.screen {
                    s.draft = "gg :fire: :tada: that was close".into();
                }
                m.send_draft();
            })
        }),
        settle(|_| true),
        shot("25-emoji-chat"),
        act(|_, ui| {
            press(ui, "Emoji and stickers");
        }),
        shot("26-emoji-picker"),
        act(|_, ui| {
            press(ui, "Stickers");
        }),
        shot("27-sticker-picker"),
        act(|_, ui| {
            press(ui, "Emoji and stickers");
        }),
        act(|_, ui| type_into(ui, "Message", ":fi")),
        shot("28-emoji-complete"),
        act(|fs, _| {
            fs.act(|m| {
                if let Screen::Session(s) = &mut m.screen {
                    s.draft.clear();
                }
            })
        }),
        // The GIF library and GIPHY.
        act(|_, ui| {
            press(ui, "Attach");
        }),
        act(|_, ui| {
            press(ui, "GIFs");
        }),
        shot("09-gif-library"),
        act(|_, ui| {
            press(ui, "GIPHY");
        }),
        shot("09b-gif-giphy"),
        act(|_, ui| {
            press(ui, "Close");
        }),
        // Screen sharing: someone's share on the stage (a still picture standing in for a
        // captured screen, as the egui tour did).
        act(|fs, _| {
            let sharer = fs.with(|m| match &m.screen {
                Screen::Session(s) => s.members.iter().find(|x| x.leaf != s.own_leaf).map(|x| x.leaf),
                _ => None,
            });
            let Some(leaf) = sharer else { return };
            let (w, h) = (640u16, 360u16);
            let mut px = Vec::with_capacity(usize::from(w) * usize::from(h) * 4);
            for y in 0..h {
                for x in 0..w {
                    let k = if (x / 40 + y / 40) % 2 == 0 { 1.0 } else { 0.8 };
                    px.extend([(90.0 * k) as u8, (140.0 * k) as u8, (126.0 * k) as u8, 255]);
                }
            }
            fs.act_on(crate::model::dirty::SHARE, move |m| {
                if let Screen::Session(s) = &mut m.screen {
                    s.share.tour_picture(leaf, w, h, px);
                }
            });
        }),
        settle(|_| true),
        shot("29-share-stage-stand-in"),
        act(|fs, _| {
            fs.act_on(crate::model::dirty::SHARE, |m| {
                if let Screen::Session(s) = &mut m.screen {
                    s.share.streams.clear();
                }
            })
        }),
        // Screen sharing: the form beside the room.
        act(|fs, _| {
            fs.act_on(crate::model::dirty::SHARE, |m| {
                if let Screen::Session(s) = &mut m.screen {
                    s.share.open_panel();
                }
            })
        }),
        shot("30-share-panel"),
        act(|fs, _| {
            fs.act_on(crate::model::dirty::SHARE, |m| {
                if let Screen::Session(s) = &mut m.screen {
                    s.share.close_panel();
                }
            })
        }),
        // Roles, a private room and a bot.
        act(move |fs, _| seed_roles_bots(fs, &w2)),
        settle(|m| match &m.screen {
            Screen::Session(s) => !s.role_state.bots().is_empty() && s.messages.len() >= 6,
            _ => false,
        }),
        shot("20-bot-in-space"),
        shot("22-bot-card"),
        shot("23-bot-link-warning"),
    ];
    // Settings, every tab, and the host's pages.
    for (tab, name) in [
        (SettingsTab::General, "06-settings-general"),
        (SettingsTab::Voice, "07-settings-voice"),
        (SettingsTab::Chat, "08-settings-chat"),
        (SettingsTab::Appearance, "12-settings-appearance"),
        (SettingsTab::Graphics, "31-settings-graphics"),
        (SettingsTab::Host, "10-settings-host"),
    ] {
        v.extend(settings(tab));
        v.push(shot(name));
    }
    // Each of the host's parts in turn, scrolled to.
    v.push(act(|_, ui| {
        reveal(ui, "Nodes");
    }));
    v.push(shot("16-settings-host-rooms-simple"));
    v.push(act(|_, ui| {
        press(ui, "Advanced");
    }));
    for (part, name) in [
        ("Nodes", "17-settings-host-rooms-advanced"),
        ("Roles and permissions", "18-roles-permissions"),
        ("Node override", "19-room-override"),
        ("Bots", "21-bot-permissions"),
        ("Recent bot actions (this device)", "24-bot-audit"),
    ] {
        v.push(act(move |_, ui| {
            if !reveal(ui, part) && part.starts_with("Recent") {
                // No bot has acted on this device yet: the bots' part is the nearest.
                reveal(ui, "Bots");
            }
        }));
        v.push(shot(name));
    }
    v.extend(settings(SettingsTab::About));
    v.push(shot("11-settings-about"));
    // The guide, and a search in it.
    v.push(act(|fs, _| fs.overlay.set(Overlay::Help)));
    v.push(shot("32-help"));
    v.push(act(|_, ui| type_into(ui, "Search the guide", "invite")));
    v.push(shot("33-help-search"));
    v.push(act(|fs, _| fs.overlay.set(Overlay::None)));
    // Home with a friend, and the friend's conversation.
    v.push(act(move |fs, _| {
        f1.set(seed_friend(fs, &w3));
        fs.act(|m| m.leave_session());
    }));
    v.push(settle(|m| matches!(m.screen, Screen::Home)));
    v.push(shot("03-home"));
    v.push(act(move |fs, _| {
        if let Some(id) = f2.get() {
            fs.act(move |m| m.open_friend_dm(id));
        }
    }));
    v.push(settle(|m| matches!(m.screen, Screen::Session(_))));
    v.push(shot("13-friends-dm"));
    v.push(act(|fs, _| fs.act(|m| m.leave_session())));
    v.push(settle(|m| matches!(m.screen, Screen::Home)));
    // Every built-in skin, on Home.
    for id in freespeak_core::skins::builtin_ids() {
        v.push(act(move |fs, _| fs.act(move |m| m.change_settings(|s| s.skin = id.to_owned()))));
        v.push(shot(&format!("skin-{id}")));
    }
    let back = skin();
    v.push(act(move |fs, _| fs.act(move |m| m.change_settings(|s| s.skin = back.clone()))));
    v
}

/// How long the real window gets after a change before the next step, and how a wait polls.
const STEP: Duration = Duration::from_millis(150);
const POLL: Duration = Duration::from_millis(100);
/// The longest a [`Step::Settle`] waits.
const SETTLE_FOR: Duration = Duration::from_secs(4);

/// Runs the tour in the open window `win`, saving pictures into `out`, then quits; `work`
/// (the tour's data folder) goes when the app has quit. What failed is printed.
pub fn run_live(app: &App, win: &Window, fs: &Fs, out: PathBuf, work: &Path) {
    let steps: std::collections::VecDeque<Step> = steps(work).into();
    let state = Rc::new(std::cell::RefCell::new(steps));
    next(app.clone(), win.clone(), fs.clone(), Rc::new(out), state, STEP);
}

type Queue = Rc<std::cell::RefCell<std::collections::VecDeque<Step>>>;

/// Runs the next step after `wait`.
fn next(app: App, win: Window, fs: Fs, out: Rc<PathBuf>, queue: Queue, wait: Duration) {
    let a = app.clone();
    a.after(wait, move || {
        let step = queue.borrow_mut().pop_front();
        let Some(step) = step else {
            println!("picture tour: done, pictures in {}", out.display());
            app.quit();
            return;
        };
        match step {
            Step::Do(f) => {
                if let Some(ui) = win.ui() {
                    f(&fs, &ui);
                }
                next(app, win, fs, out, queue, STEP);
            }
            Step::Settle(done) => {
                let until = std::time::Instant::now() + SETTLE_FOR;
                wait_until(app, win, fs, out, queue, done, until);
            }
            Step::Shot(name) => {
                let (a2, w2, f2, o2, q2) = (app.clone(), win.clone(), fs.clone(), out.clone(), queue.clone());
                win.snapshot(move |pic| {
                    match pic {
                        Some(p) => {
                            if let Err(e) = save(&o2, &name, &p) {
                                eprintln!("picture tour: {name}: {e}");
                            }
                        }
                        None => eprintln!("picture tour: {name}: the window drew no picture"),
                    }
                    next(a2, w2, f2, o2, q2, STEP);
                });
            }
        }
    });
}

fn wait_until(app: App, win: Window, fs: Fs, out: Rc<PathBuf>, queue: Queue, done: Box<dyn Fn(&Model) -> bool>, until: std::time::Instant) {
    if fs.with(|m| done(m)) || std::time::Instant::now() >= until {
        next(app, win, fs, out, queue, STEP);
        return;
    }
    let a = app.clone();
    a.after(POLL, move || wait_until(app, win, fs, out, queue, done, until));
}
