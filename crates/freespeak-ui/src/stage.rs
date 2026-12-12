//! The stage: what every theme reads and may do (docs/design/themes.md, "Presentation
//! API"). A theme decides how a space looks and how it is reached; it reads the space
//! through the memos here and acts only through the commands here, each one a person's
//! own press, key or drag. FreeSpeak's trusted parts (the encryption strip with the safety
//! number, the message box, the chat, the voice bar) are offered whole, so a theme places
//! them but never draws its own version of what they say.

use std::time::{Duration, Instant};

use freespeak_core::rooms::RoomKind;
use freespeak_core::voice::VoiceMode;
use remedy_ui::reactive::{Memo, Signal};
use remedy_ui::{El, Ui, Window};

use crate::fs::{Fs, Overlay};
use crate::model::{self, dirty, ChatLine, Live, Model, Screen};
use crate::views::session::{on_session, side_view, with_session};

/// One person in the space.
#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    pub leaf: u32,
    /// Their key's fingerprint: their avatar, and how they are told apart.
    pub fp: String,
    pub name: String,
    /// The voice room they are in.
    pub room: Option<u32>,
    pub speaking: bool,
    pub you: bool,
    /// Your own microphone is off (only known for you).
    pub muted: bool,
    pub bot: bool,
    pub sharing: bool,
    /// How loud they are for you, 0 to [`crate::views::voice::MAX_VOLUME`].
    pub volume: f32,
    /// Silenced for you only (Studio's Mute).
    pub muted_for_me: bool,
    /// Soloed (Studio's Solo).
    pub soloed: bool,
    /// What they are heard at now: 0 when silenced or soloed out.
    pub heard: f32,
    /// Their live voice level, 0 to 1 (0 when silent or not heard); follows the voice
    /// signal, which ticks while anyone talks and while levels fall back.
    pub level: f32,
}

/// A space or friend you can go to (the rail's places), for stages that show them all.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub id: [u8; 16],
    pub name: String,
    /// A friend's direct conversation rather than a space.
    pub friend: bool,
    /// The one open now.
    pub here: bool,
}

/// One room.
#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    pub id: u32,
    pub name: String,
    pub voice: bool,
    pub private: bool,
    /// You are in this voice room, or this text room is the one open.
    pub here: bool,
    /// Messages you have not seen (text rooms).
    pub unread: u32,
    /// Who is in it (voice rooms), by leaf.
    pub people: Vec<u32>,
    /// Most people it holds; 0 for no limit.
    pub max: u32,
}

/// The space and your part in it now.
#[derive(Clone, Debug, PartialEq)]
pub struct Now {
    pub title: String,
    pub sub: String,
    pub is_dm: bool,
    pub is_host: bool,
    pub voice_room: Option<u32>,
    pub voice_room_name: String,
    /// When you came into the voice room.
    pub since: Option<Instant>,
    pub muted: bool,
    pub deafened: bool,
    pub mode: VoiceMode,
    pub text_room: u32,
    pub text_room_name: String,
    /// The short safety number, for display only; the strip is what verifies.
    pub safety_short: String,
    pub can_create_rooms: bool,
}

/// The rooms, kept current.
pub fn rooms(fs: &Fs) -> Memo<Vec<Room>> {
    let (r, mem, f) = (fs.revs.rooms, fs.revs.members, fs.clone());
    Memo::new(move || {
        r.get();
        mem.get();
        f.with(rooms_of)
    })
}

/// Everyone in the space, kept current (speaking follows the voice signal).
pub fn people(fs: &Fs) -> Memo<Vec<Person>> {
    let (r, mem, v, f) = (fs.revs.rooms, fs.revs.members, fs.revs.voice, fs.clone());
    Memo::new(move || {
        r.get();
        mem.get();
        v.get();
        f.with(people_of)
    })
}

/// The space and your part in it, kept current.
pub fn now(fs: &Fs) -> Memo<Option<Now>> {
    let (r, v, s, sc, f) = (fs.revs.rooms, fs.revs.voice, fs.revs.settings, fs.revs.screen, fs.clone());
    Memo::new(move || {
        r.get();
        v.get();
        s.get();
        sc.get();
        f.with(now_of)
    })
}

/// The open text room's lines, kept current.
pub fn lines(fs: &Fs) -> Memo<Vec<crate::views::chat::Line>> {
    let (c, f) = (fs.revs.chat, fs.clone());
    Memo::new(move || {
        c.get();
        if crate::panels::Panel::Chat.inline(&f) { f.with(crate::views::chat::lines) } else { Vec::new() }
    })
}

pub fn rooms_of(m: &Model) -> Vec<Room> {
    let Some(v) = side_view(m) else { return Vec::new() };
    let unread = |id: u32| with_session(m, |s| s.unread.get(&id).copied().unwrap_or(0));
    let mut out: Vec<Room> = v
        .voice
        .iter()
        .map(|r| Room {
            id: r.room.id,
            name: r.room.name.clone(),
            voice: true,
            private: r.room.private,
            here: r.here,
            unread: 0,
            people: r.people.iter().map(|p| p.leaf).collect(),
            max: r.room.max_users,
        })
        .collect();
    out.extend(v.text.iter().map(|r| Room {
        id: r.room.id,
        name: r.room.name.clone(),
        voice: false,
        private: r.room.private,
        here: r.here,
        unread: unread(r.room.id),
        people: Vec::new(),
        max: 0,
    }));
    out
}

pub fn people_of(m: &Model) -> Vec<Person> {
    let Screen::Session(s) = &m.screen else { return Vec::new() };
    let labels = model::space_view_labels(&s.members);
    let bots = s.role_state.bots().to_vec();
    let sharers = s.share.sharers(s.own_leaf);
    s.members
        .iter()
        .map(|x| Person {
            leaf: x.leaf,
            fp: x.fingerprint.clone(),
            name: labels.get(&x.fingerprint).cloned().unwrap_or_else(|| x.name.clone()),
            room: s.rooms.voice_room_of(x.leaf),
            speaking: s.last_spoke.get(&x.leaf).is_some_and(|t| t.elapsed() < Duration::from_millis(400)),
            you: x.leaf == s.own_leaf,
            muted: x.leaf == s.own_leaf && s.muted,
            bot: bots.iter().any(|f| f == &x.fingerprint),
            sharing: sharers.contains(&x.leaf),
            volume: x.volume,
            muted_for_me: m.muted_for_me.contains(&x.leaf),
            soloed: m.soloed.contains(&x.leaf),
            heard: m.heard_volume(x.leaf),
            level: m.voice_level(x.leaf),
        })
        .collect()
}

/// Every space and friend, kept current.
pub fn places(fs: &Fs) -> Memo<Vec<Place>> {
    let (sc, h, f) = (fs.revs.screen, fs.revs.home, fs.clone());
    Memo::new(move || {
        sc.get();
        h.get();
        f.with(places_of)
    })
}

pub fn places_of(m: &Model) -> Vec<Place> {
    let here = match &m.screen {
        Screen::Session(s) => s.roster_id,
        _ => None,
    };
    let mut out: Vec<Place> = m.roster.spaces.iter().map(|s| Place { id: s.id, name: s.name.clone(), friend: false, here: here == Some(s.id) }).collect();
    out.extend(m.roster.friends.iter().filter(|f| !f.blocked).map(|f| Place { id: f.id, name: f.name.clone(), friend: true, here: here == Some(f.id) }));
    out
}

/// Goes to `place`, leaving the one open (as the rail does).
pub fn go_to(fs: &Fs, place: &Place) {
    let (id, friend) = (place.id, place.friend);
    fs.overlay.set(Overlay::None);
    fs.act(move |m| {
        let here = match &m.screen {
            Screen::Session(s) => s.roster_id,
            _ => None,
        };
        if here == Some(id) {
            return;
        }
        m.leave_session();
        if friend {
            m.open_friend_dm(id);
        } else {
            m.open_space(id);
        }
    });
}

/// Silences `leaf` for you only, or brings them back (Studio's Mute).
pub fn toggle_mute_for_me(fs: &Fs, leaf: u32) {
    fs.act_on(dirty::VOICE | dirty::MEMBERS, move |m| m.toggle_mute_for_me(leaf));
}

/// Solos `leaf` or takes the solo off (Studio's Solo): while anyone is soloed, only the
/// soloed people are heard, for you only.
pub fn toggle_solo(fs: &Fs, leaf: u32) {
    fs.act_on(dirty::VOICE | dirty::MEMBERS, move |m| {
        if !m.soloed.remove(&leaf) {
            m.soloed.insert(leaf);
        }
        m.apply_mix_all();
    });
}

pub fn now_of(m: &Model) -> Option<Now> {
    let v = side_view(m)?;
    let Screen::Session(s) = &m.screen else { return None };
    let voice_room = s.voice_room();
    let name = |id: u32| s.rooms.room(id).map(|r| r.name.clone()).unwrap_or_default();
    Some(Now {
        title: v.title,
        sub: v.sub,
        is_dm: s.is_dm,
        is_host: s.is_host,
        voice_room,
        voice_room_name: voice_room.map(name).unwrap_or_default(),
        since: voice_room.map(|_| s.voice_since.1),
        muted: s.muted,
        deafened: s.deafened,
        mode: m.settings.voice_mode,
        text_room: s.current_text_room,
        text_room_name: name(s.current_text_room),
        safety_short: model::short_safety(&s.safety),
        can_create_rooms: v.can_create,
    })
}

// ----- Commands: each is something the person did. -----

/// Joins voice room `id` (from any room, or none).
pub fn join_voice(fs: &Fs, id: u32) {
    fs.act(move |m| {
        let here = with_session(m, |s| s.voice_room());
        if here != Some(id) {
            crate::views::session::switch_voice(m, id);
        }
    });
}

/// Opens text room `id` in the chat.
pub fn open_text(fs: &Fs, id: u32) {
    fs.act(move |m| {
        on_session(m, |s, _| {
            crate::model::open_text_node(s, id);
        });
    });
}

/// Shared node actions for native and themed room controls.
pub(crate) fn node_context(fs: &Fs, target: El, id: u32) -> El {
    use remedy_ui::{input::{Key, Modifiers}, widgets as w};

    let (f, ui) = (fs.clone(), target.ui().clone());
    let (keys, key_ui) = (f.clone(), ui.clone());
    let target = target.focusable(true).on_key_capture(move |event| {
        if !event.pressed || event.repeat || event.key != Key::F(2) || event.modifiers != Modifiers::NONE {
            return false;
        }
        let Some((hub, _, true, _)) = keys.with(|m| node_actions(m, id)) else { return false };
        rename_node(&key_ui, &keys, hub, id);
        true
    });
    w::context_menu(&target, move || node_menu(&ui, &f, id))
}

pub(crate) fn node_menu(ui: &Ui, fs: &Fs, id: u32) -> Vec<remedy_ui::widgets::MenuItem> {
    use crate::lang::t;
    use remedy_ui::widgets as w;

    let Some((hub, _, may_edit, unread)) = fs.with(|m| node_actions(m, id)) else { return Vec::new() };
    let mut items = Vec::new();
    if may_edit {
        let (f, ui) = (fs.clone(), ui.clone());
        items.push(w::MenuItem::new(t("Rename node"), move || rename_node(&ui, &f, hub, id)).icon(w::Icon::Note).shortcut("F2"));
    }
    if unread {
        let f = fs.clone();
        items.push(w::MenuItem::new(t("Mark node as read"), move || {
            crate::text_workspace::mark_visible_node_read(&f, Some(hub), id);
        }).icon(w::Icon::Check));
    }
    if let Some(notifications) = crate::views::node_notifications::menu(fs, hub, id) {
        items.push(notifications.icon(w::Icon::Volume));
    }
    items.push(crate::views::node_shortcuts::menu(ui, fs, hub, id).icon(w::Icon::Pin));
    items.push(w::MenuItem::separator());
    items.extend(crate::views::node_style::options(fs, id));
    items.push(w::MenuItem::separator());
    let f = fs.clone();
    items.push(w::MenuItem::new(t("Copy node name"), move || {
        f.act_on(0, |m| {
            if let Some((_, name, _, _)) = node_actions(m, id).filter(|(current, _, _, _)| *current == hub) {
                m.copy_text = Some(name);
            }
        });
    }).icon(w::Icon::Copy));
    if fs.with(|m| removable_node(m, hub, id).is_some()) {
        let (ui, fs) = (ui.clone(), fs.clone());
        items.push(w::MenuItem::new(t("Delete this node"), move || confirm_remove_node(&ui, &fs, hub, id)).icon(w::Icon::Trash).danger());
    }
    items
}

fn removable_node(m: &Model, hub: [u8; 16], id: u32) -> Option<String> {
    let (current, name, may_edit, _) = node_actions(m, id)?;
    let room = m.session_ref()?.rooms.room(id)?;
    (current == hub && may_edit && !room.builtin).then_some(name)
}

fn confirm_remove_node(ui: &Ui, fs: &Fs, hub: [u8; 16], id: u32) {
    use crate::lang::t;
    use freespeak_core::rooms::RoomOp;
    use remedy_ui::widgets as w;

    let Some(name) = fs.with(|m| removable_node(m, hub, id)) else { return };
    let fs = fs.clone();
    w::dialog(ui, crate::tf!("Delete {}?", name).as_str(), t("It goes for everyone in the hub."), vec![
        w::DialogButton::new(t("Delete"), "danger", move || {
            fs.act(|m| {
                if removable_node(m, hub, id).is_some() {
                    crate::views::session::room_op(m, RoomOp::Delete { id });
                }
            });
        }),
        w::DialogButton::new(t("Cancel"), "quiet", || {}),
    ]);
}

/// Move through the node buttons in a vertical sidebar with the arrow keys.
pub(crate) fn node_list_keys(list: El) -> El {
    use remedy_ui::input::{Key, Modifiers};

    let list_view = list.clone();
    list.on_key(move |event| {
        if !event.pressed || event.modifiers != Modifiers::NONE {
            return false;
        }
        if !matches!(event.key, Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End) {
            return false;
        }
        let nodes: Vec<_> = list_view.child_elements().into_iter()
            .filter(|el| el.info().is_some_and(|i| i.focusable && !i.hidden)).collect();
        let Some(current) = nodes.iter().position(El::is_focused) else { return false };
        let next = match event.key {
            Key::ArrowUp => (current + nodes.len() - 1) % nodes.len(),
            Key::ArrowDown => (current + 1) % nodes.len(),
            Key::Home => 0,
            Key::End => nodes.len() - 1,
            _ => return false,
        };
        nodes[next].focus_visibly();
        nodes[next].scroll_into_view();
        true
    })
}

fn node_actions(m: &Model, id: u32) -> Option<([u8; 16], String, bool, bool)> {
    use freespeak_core::roles::{PERM_MANAGE_ROOMS, PERM_VIEW};
    let s = m.session_ref().filter(|s| !s.is_dm)?;
    let room = s.rooms.room(id)?;
    if !s.is_host && !s.role_state.has(&s.own_fp, Some(id), PERM_VIEW) {
        return None;
    }
    let may_edit = s.is_host || s.role_state.has(&s.own_fp, None, PERM_MANAGE_ROOMS)
        || s.space_policy.as_ref().is_some_and(|p| p.members_can_edit_rooms);
    Some((s.roster_id?, room.name.clone(), may_edit, room.kind == RoomKind::Text && s.unread.get(&id).is_some_and(|n| *n > 0)))
}

fn rename_node(ui: &Ui, fs: &Fs, hub: [u8; 16], id: u32) {
    use freespeak_core::rooms::{normalize_room_name, RoomOp};
    use remedy_ui::widgets as w;
    use std::rc::Rc;
    use crate::lang::t;
    let Some((_, name, true, _)) = fs.with(|m| node_actions(m, id)).filter(|(current, _, _, _)| *current == hub) else { return };
    let close = Signal::new(false);
    let field = w::text_input(ui, t("Node name")).select_all_on_focus();
    field.set_value(&name);
    w::text_edit_menu(&field);
    let value = field.clone();
    let error = Signal::new(String::new());
    let f = fs.clone();
    let save = Rc::new(move || {
        let name = match normalize_room_name(&value.value()) {
            Ok(name) => name,
            Err(err) => { error.set(crate::lang::error(&err)); return; }
        };
        let ok = f.act(|m| {
            let Some((current_hub, current, true, _)) = node_actions(m, id) else { return false };
            current_hub == hub && (current == name || crate::views::session::room_op(m, RoomOp::Rename { id, name }))
        });
        if ok {
            close.set(true);
        } else {
            error.set(t("Could not rename this node.").to_owned());
        }
    });
    let enter = save.clone();
    let field = field.on_submit(move || enter());
    let form = w::column(ui).width(280.0).layout(crate::views::narrow_dialog).gap(ui.theme().spacing.unit * 2.0)
        .child(w::field(ui, t("Node name"), field.el()))
        .child(w::text(ui, move || error.get()).variant("error"))
        .child(w::wrap(ui).gap(ui.theme().spacing.unit * 2.0)
            .child(w::button(ui, t("Save"), move || save()).variant("primary"))
            .child(w::button(ui, t("Cancel"), move || close.set(true))));
    let modal = w::modal(ui, t("Rename node"), form, true);
    let _ = modal.body().bind(move || { if close.get() { modal.close(); } });
}

/// A room's press: voice rooms are joined, text rooms opened.
pub fn enter(fs: &Fs, room: &Room) {
    if room.voice {
        join_voice(fs, room.id);
    } else {
        open_text(fs, room.id);
    }
}

pub fn toggle_mic(fs: &Fs) {
    fs.act(crate::views::voice::toggle_mute);
}

/// Turns the microphone off; already off, nothing changes.
pub fn mute(fs: &Fs) {
    fs.act(|m| {
        if matches!(&m.screen, Screen::Session(s) if !s.muted) {
            crate::views::voice::toggle_mute(m);
        }
    });
}

pub fn toggle_deafen(fs: &Fs) {
    fs.act(crate::views::voice::toggle_deafen);
}

/// Push to talk held (`down`) or let go.
pub fn ptt(fs: &Fs, down: bool) {
    fs.act_on(dirty::VOICE, move |m| crate::views::voice::set_ptt(m, down));
}

/// How the microphone turns on.
pub fn set_mode(fs: &Fs, mode: VoiceMode) {
    fs.act(move |m| {
        m.change_settings(|s| s.voice_mode = mode);
        if let Screen::Session(s) = &m.screen {
            let _ = match &s.live {
                Live::Host(h) => h.set_mode(mode),
                Live::Client(c) => c.set_mode(mode),
            };
        }
    });
}

/// How loud `leaf` is for you.
pub fn set_volume(fs: &Fs, leaf: u32, volume: f32) {
    let v = volume.clamp(0.0, crate::views::voice::MAX_VOLUME);
    fs.act_on(dirty::VOICE | dirty::MEMBERS, move |m| m.set_member_volume(leaf, v));
}

/// Sends `text` to the open text room, as typed in the message box.
pub fn send(fs: &Fs, text: &str) {
    let text = text.trim().to_owned();
    if text.is_empty() {
        return;
    }
    fs.act(move |m| m.send_text(&text));
}

/// Adds a reaction, or takes it back when it is already yours.
pub fn react(fs: &Fs, id: freespeak_core::bots::MessageId, emoji: &str) {
    let emoji = emoji.to_owned();
    fs.act(move |m| m.do_chat_action(model::ChatAction::React { id, emoji }));
}

pub fn open_settings(fs: &Fs) {
    // The running host changes its own settings (rooms, bans): show them as they are now.
    fs.act(|m| {
        if freespeak_core::paths::DataDir::new(m.editing_host_dir.clone()).host_settings().is_file() {
            let _ = m.load_host_settings(m.editing_host_dir.clone());
        }
    });
    fs.overlay.set(Overlay::Settings);
}

/// Opens Settings at Appearance, where the theme is chosen.
pub fn open_theme_picker(fs: &Fs) {
    fs.act(|m| m.settings_tab = Some(crate::logic::SettingsTab::Appearance));
    fs.overlay.set(Overlay::Settings);
}

/// Leaves the space for Home.
pub fn leave(fs: &Fs) {
    fs.act(Model::leave_session);
}

/// Adds a room, when you may: `voice` for a voice room. False when it was not made (an
/// empty name, no right to, or the host refused; the band says why).
pub fn create_room(fs: &Fs, name: &str, voice: bool) -> bool {
    let name = name.trim().to_owned();
    if name.is_empty() || !fs.with(|m| now_of(m).is_some_and(|n| n.can_create_rooms)) {
        return false;
    }
    let kind = if voice { RoomKind::Voice } else { RoomKind::Text };
    fs.act(move |m| crate::views::session::room_op(m, freespeak_core::rooms::RoomOp::Create { name, kind, max_users: 0 }))
}

/// Asks the host for the open text room's messages from before the oldest one held (about
/// fifty). Does nothing while a request is out or when there is nothing older.
pub fn older(fs: &Fs) {
    request_older(fs);
}

pub(crate) fn request_older(fs: &Fs) -> bool {
    fs.act_on(0, |m| {
        let Screen::Session(s) = &mut m.screen else { return false };
        let room = s.current_text_room;
        if s.history.pending.is_some_and(|(_, at)| at.elapsed() < model::HISTORY_WAIT) || s.history.done.contains(&room) {
            return false;
        }
        let before = s.history.oldest.get(&room).copied().unwrap_or(0);
        let sent = match &s.live {
            Live::Client(c) => c.request_history(room, before, 50).is_ok(),
            Live::Host(h) => h.request_history(room, before, 50).is_ok(),
        };
        if sent {
            s.history.pending = Some((room, std::time::Instant::now()));
        }
        sent
    })
}

/// A text node you can search: its id, its name, and whether the host keeps its history
/// (then its older pages can be fetched, opened here and searched).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Searchable {
    pub id: u32,
    pub name: String,
    pub kept: bool,
}

/// The text nodes of the hub, the open one first. Search runs on this device: the host
/// cannot read the history it keeps (protocol 3).
pub fn searchable_rooms(m: &Model) -> Vec<Searchable> {
    let Screen::Session(s) = &m.screen else { return Vec::new() };
    let client = matches!(s.live, Live::Client(_));
    let mut out: Vec<Searchable> =
        rooms_of(m).into_iter().filter(|r| !r.voice).map(|r| Searchable { kept: client && s.rooms.room(r.id).is_some_and(|d| d.history), id: r.id, name: r.name }).collect();
    out.sort_by_key(|r| r.id != s.current_text_room);
    out
}

/// A message found: the line, when it came, and whether it is a copy kept from before
/// end-to-end encryption.
pub type Hit = (freespeak_core::host::ChatMessage, std::time::SystemTime, bool);

/// The messages of `room` this device holds (on screen, and kept sealed on disk) that hold
/// every word of `query`, newest first, each once.
pub fn find_here(m: &Model, room: u32, query: &str) -> Vec<Hit> {
    let Screen::Session(s) = &m.screen else { return Vec::new() };
    if !s.can_open_text(room) || freespeak_core::search::words(query).is_empty() {
        return Vec::new();
    }
    let mut all: Vec<Hit> = s
        .messages
        .iter()
        .rev()
        .filter_map(|e| match &e.line {
            ChatLine::Text(t) if model::resolve_text_room(t.room_id) == room && !t.locked && !s.compose.deleted.contains(&t.msg_id) && freespeak_core::search::matches(&t.text, query) => Some((t.clone(), e.at, false)),
            _ => None,
        })
        .collect();
    if let Live::Client(c) = &s.live {
        let mut seen: std::collections::HashSet<[u8; 16]> = all.iter().map(|(m, _, _)| m.msg_id).collect();
        for h in c.search_here(room, query) {
            if !s.compose.deleted.contains(&h.msg.msg_id) && seen.insert(h.msg.msg_id) {
                all.push((h.msg, std::time::UNIX_EPOCH + std::time::Duration::from_secs(h.at), h.old));
            }
        }
    }
    all.sort_by_key(|e| std::cmp::Reverse(e.1));
    all.truncate(freespeak_core::search::MAX_RESULTS);
    all
}

/// Filter against local records before capping results.
pub fn find_filtered(m: &Model, room: u32, query: &str, sender: &str, starting: Option<u64>, attachments: bool) -> Vec<Hit> {
    let Screen::Session(s) = &m.screen else { return Vec::new() };
    if !s.can_open_text(room) {
        return Vec::new();
    }
    let sender = sender.trim().to_lowercase();
    let check = |item: &freespeak_core::host::ChatMessage, at: u64| {
        (sender.is_empty() || item.pseudonym.to_lowercase().contains(&sender))
            && starting.is_none_or(|minimum| at >= minimum)
            && recent_enough(m.settings.history_days, at)
            && (query.is_empty() || freespeak_core::search::matches(&item.text, query))
    };
    let mut all = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for entry in s.messages.iter().rev() {
        if !model::message_in_room(&entry.line, room) {
            continue;
        }
        let item = match &entry.line {
            ChatLine::Text(msg) if !attachments && !msg.locked && !s.compose.deleted.contains(&msg.msg_id) => msg.clone(),
            ChatLine::File(file) if attachments => freespeak_core::host::ChatMessage {
                pseudonym: file.pseudonym.clone(),
                text: file.filename.clone(),
                room_id: room,
                ..Default::default()
            },
            ChatLine::Transfer(file) if attachments && !file.cancelled => freespeak_core::host::ChatMessage {
                pseudonym: file.name.clone(),
                text: file.filename.clone(),
                room_id: room,
                ..Default::default()
            },
            _ => continue,
        };
        let at = entry.at.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
        if item.msg_id != [0; 16] {
            seen.insert(item.msg_id);
        }
        if check(&item, at) {
            all.push((item, entry.at, false));
        }
    }
    if !attachments {
        if let Live::Client(client) = &s.live {
            for hit in client.find_local_matching(room, |hit| !seen.contains(&hit.msg.msg_id) && !s.compose.deleted.contains(&hit.msg.msg_id) && check(&hit.msg, hit.at)) {
                all.push((hit.msg, std::time::UNIX_EPOCH + Duration::from_secs(hit.at), hit.old));
            }
        }
    }
    all.sort_by_key(|hit| std::cmp::Reverse(hit.1));
    all.truncate(freespeak_core::search::MAX_RESULTS);
    all
}

fn recent_enough(days: u32, at: u64) -> bool {
    days == 0 || at == 0 || at >= std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default().as_secs().saturating_sub(u64::from(days) * 86_400)
}

/// Saved references resolve only within an openable node and only to current local records.
pub fn saved_here(m: &Model, room: u32) -> Vec<Hit> {
    let Screen::Session(s) = &m.screen else { return Vec::new() };
    if !s.can_open_text(room) {
        return Vec::new();
    }
    let all = s.local_chat.saved_ids(room).filter_map(|id| {
        if s.compose.deleted.contains(&id) {
            return None;
        }
        let live = s.messages.iter().rev().find_map(|entry| match &entry.line {
            ChatLine::Text(msg) if msg.msg_id == id && !msg.locked && model::resolve_text_room(msg.room_id) == room =>
                Some((msg.clone(), entry.at, false)),
            _ => None,
        });
        let hit = live.or_else(|| match &s.live {
            Live::Client(client) => client.saved_message(room, id).map(|hit| (hit.msg, std::time::UNIX_EPOCH + Duration::from_secs(hit.at), hit.old)),
            Live::Host(_) => None,
        })?;
        let at = hit.1.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
        recent_enough(m.settings.history_days, at).then_some(hit)
    });
    let mut all: Vec<_> = all.collect();
    all.sort_by_key(|hit| std::cmp::Reverse(hit.1));
    all.truncate(freespeak_core::search::MAX_RESULTS);
    all
}


/// How far fetching `room`'s older pages has got.
pub fn older_progress(m: &Model, room: u32) -> Option<freespeak_core::local_search::Older> {
    match &m.screen {
        Screen::Session(s) => match &s.live {
            Live::Client(c) => c.older(room),
            Live::Host(_) => None,
        },
        _ => None,
    }
}

/// "Search older messages too": fetch `room`'s older pages, open them here and keep them
/// for search. The host is asked for pages only, never for words.
pub fn search_older(fs: &Fs, room: u32, on: bool) {
    fs.act(move |m| {
        let Screen::Session(s) = &m.screen else { return };
        if !s.can_open_text(room) {
            return;
        }
        if let Live::Client(c) = &s.live {
            if on {
                let _ = c.search_older(room);
            } else {
                c.cancel_older(room);
            }
        }
    });
}

/// Whether older messages of the open text room may still be fetched with [`older`].
pub fn history_more(fs: &Fs) -> Memo<bool> {
    let (c, f) = (fs.revs.chat, fs.clone());
    Memo::new(move || {
        c.get();
        f.with(|m| match &m.screen {
            Screen::Session(s) => matches!(s.live, Live::Client(_)) && !s.history.done.contains(&s.current_text_room),
            _ => false,
        })
    })
}

// ----- FreeSpeak's own parts, placed by a theme as they are. -----

/// One text message as FreeSpeak draws it (emoji, links with their real domain, spoilers,
/// bot cards, reactions): themes draw the paper, card or stone around it, and link safety
/// stays FreeSpeak's.
pub fn message(ui: &Ui, fs: &Fs, line: &crate::views::chat::TextLine) -> El {
    crate::views::chat::text_body(ui, fs, line)
}

/// A file's line with its controls (Accept, Save, Cancel) and picture: every theme shows
/// this, or opens it with [`file_opens`], or its people could not take a file.
pub fn file(ui: &Ui, fs: &Fs, line: &crate::views::chat::Line) -> Option<El> {
    crate::views::chat::file_card(ui, fs, line)
}

/// A file's picture no larger than `w` by `h`; `None` when it is not one, or not here.
pub fn file_thumb(ui: &Ui, fs: &Fs, line: &crate::views::chat::Line, w: f32, h: f32) -> Option<El> {
    crate::views::chat::file_thumb(ui, fs, line, w, h)
}

/// Pressing `el`, a file's line drawn small, opens [`file`].
pub fn file_opens(fs: &Fs, el: El, line: &crate::views::chat::Line, label: String) -> El {
    crate::views::chat::file_opens(fs, el, line, label)
}

/// The strip with encryption, the safety number (and its panel), the connection and the
/// invite. Themes put it where they like; what it says is FreeSpeak's.
pub fn trust_strip(ui: &Ui, fs: &Fs) -> El {
    crate::views::session::strip_with(ui, fs, Signal::new(false), true)
}

/// The strip without its encryption and safety number chips, for a theme that shows them in
/// its picture: `show_safety` opens the safety numbers under it. On a first join they show
/// large over the window for a moment instead (`views::safety_intro`), so start it closed.
pub fn trust_strip_bare(ui: &Ui, fs: &Fs, show_safety: Signal<bool>) -> El {
    crate::views::session::strip_with(ui, fs, show_safety, false)
}

/// The space's safety number, shortened as the strip shows it.
pub fn safety_short(fs: &Fs) -> String {
    fs.with(|m| model::short_safety(&with_session(m, |s| s.safety.clone())))
}

/// The message box: mentions, emoji, GIFs, files, replies and edits.
pub fn composer(ui: &Ui, fs: &Fs) -> El {
    let (u, f) = (ui.clone(), fs.clone());
    crate::panels::only_inline(ui, fs, crate::panels::Panel::Chat, move || crate::views::chat::composer(&u, &f)).fill_width()
}

/// The whole chat of the open room, with the message box.
pub fn chat(ui: &Ui, fs: &Fs) -> El {
    let (u, f) = (ui.clone(), fs.clone());
    let chat = crate::panels::only_inline(ui, fs, crate::panels::Panel::Chat, move || crate::views::chat::chat(&u, &f))
        .grow(1.0).fill_width();
    crate::views::home_board::home_or_chat(ui, fs, chat)
}

/// The voice bar: microphone, deafen, how it turns on, hold to talk, sharing.
pub fn voice_bar(ui: &Ui, fs: &Fs) -> El {
    crate::views::voice::bar(ui, fs)
}

/// The share stage: the line for the share running from here, then what is being watched.
pub fn share_stage(ui: &Ui, fs: &Fs, win: &Window) -> El {
    let (u, f, window) = (ui.clone(), fs.clone(), win.clone());
    crate::panels::only_inline(ui, fs, crate::panels::Panel::Share, move || {
        remedy_ui::widgets::column(&u).fill_width()
            .child(crate::views::share::panel(&u, &f)).child(crate::views::share::stage(&u, &f, &window))
    // The picture keeps its height; the room under it gives way, rather than being drawn over it.
    }).fill_width().layout(|l| l.shrink = 0.0)
}

/// Sharing's buttons, and the suggestion to turn on Poor connection when a call is lossy.
pub fn share_controls(ui: &Ui, fs: &Fs) -> El {
    remedy_ui::widgets::wrap(ui)
        .align(remedy_ui::layout::Align::Center)
        .child(crate::views::share::bar_controls(ui, fs))
        .child(crate::views::voice::poor_suggestion(ui, fs))
}

/// The talk key (or Hold to talk) is held now: your voice is being sent in push to talk.
pub fn talk_key_down(fs: &Fs) -> Memo<bool> {
    let (voice, f) = (fs.revs.voice, fs.clone());
    Memo::new(move || {
        voice.get();
        f.with(|m| with_session(m, |s| s.live.voice_stats().is_some_and(|v| v.ptt_down)))
    })
}

/// The microphone is open: on and, in push to talk, with the talk key held.
pub fn mic_open(fs: &Fs) -> Memo<bool> {
    let (down, now) = (talk_key_down(fs), now(fs));
    Memo::new(move || now.with(|n| n.as_ref().is_some_and(|n| !n.muted && (n.mode != VoiceMode::Ptt || down.get()))))
}

/// The microphone's tooltip, with the mute key when one is set.
pub fn mic_tip(fs: &Fs) -> impl Fn() -> String + 'static {
    crate::views::voice::mic_tip(fs)
}

/// A person's picture (their avatar, or the one made from their key).
pub fn avatar(ui: &Ui, fs: &Fs, fp: &str, name: &str, size: f32) -> El {
    crate::views::avatar(ui, fs, fp, name, size)
}

/// The clock of time in a voice room.
pub fn clock(since: Instant) -> String {
    crate::views::voice::clock(since.elapsed())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outside_a_session_the_stage_is_empty() {
        let dir = std::env::temp_dir().join(format!("fs-stage-{}", std::process::id()));
        let launch = crate::logic::parse_gui_args(&["--data".into(), dir.display().to_string()]);
        let m = Model::new(launch);
        assert!(rooms_of(&m).is_empty());
        assert!(people_of(&m).is_empty());
        assert!(now_of(&m).is_none());
        assert_eq!(m.heard_volume(7), 0.0, "nobody is heard outside a session");
        let _ = std::fs::remove_dir_all(dir);
    }
}
