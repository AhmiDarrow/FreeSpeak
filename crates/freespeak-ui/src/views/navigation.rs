//! Local navigation shared by every theme. Activity is kept only in memory.
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use freespeak_core::bots::MessageId;
use remedy_ui::a11y::{Action, Live as A11yLive, Role, Semantics};
use remedy_ui::core::Insets;
use remedy_ui::input::{Key, Modifiers};
use remedy_ui::layout::{Align, Length};
use remedy_ui::reactive::{Memo, Signal, untrack};
use remedy_ui::widgets as w;
use remedy_ui::{El, Ui};

use crate::fs::{Fs, Overlay};
use crate::lang::t;
use crate::model::{Model, Screen};
use crate::{stage, tf};

type HubId = [u8; 16];
const RECENT_LIMIT: usize = 24;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Attention {
    pub mentions: u32,
    pub replies: u32,
}

#[derive(Default)]
pub struct Navigation {
    favorites: Vec<HubId>,
    recent: Vec<HubId>,
    // Keep numeric room IDs and counts only. Never show a disconnected hub's room names.
    unread: HashMap<HubId, HashMap<u32, UnreadNode>>,
}

struct UnreadNode {
    count: u32,
    first: Option<MessageId>,
    attention: Attention,
}

impl Navigation {
    pub(super) fn has_unread_hub(&self, id: &HubId) -> bool {
        self.unread.contains_key(id)
    }

    pub(super) fn is_favorite(&self, id: &HubId) -> bool {
        self.favorites.contains(id)
    }

    pub fn load(dir: &Path) -> Self {
        let path = dir.join("navigation.json");
        if std::fs::metadata(&path).is_ok_and(|info| info.len() <= 128 * 1024) {
            if let Ok(bytes) = std::fs::read(path) {
                if let Ok((favorites, mut recent)) = serde_json::from_slice::<(Vec<HubId>, Vec<HubId>)>(&bytes) {
                    recent.truncate(RECENT_LIMIT);
                    return Self { favorites, recent, unread: HashMap::new() };
                }
            }
        }
        Self::default()
    }

    fn save(&self, dir: &Path) -> freespeak_core::Result<()> {
        let bytes = serde_json::to_vec(&(&self.favorites, &self.recent))
            .map_err(|e| freespeak_core::Error::storage(e.to_string()))?;
        freespeak_core::storage::atomic_write(&dir.join("navigation.json"), &bytes)
    }

    pub fn remember_unread(&mut self, hub: HubId, session: &crate::model::SessionState) {
        let rooms: HashMap<_, _> = session.unread.iter().filter_map(|(&room, &count)| {
            // A disconnected device cannot revalidate its access to a private node.
            let descriptor = session.rooms.room(room)?;
            if descriptor.private || !session.can_open_text(room) {
                return None;
            }
            Some((room, UnreadNode {
                count,
                first: session.unread_first.get(&room).copied(),
                attention: session.attention.get(&room).copied().unwrap_or_default(),
            }))
        }).collect();
        if rooms.is_empty() {
            self.unread.remove(&hub);
        } else {
            self.unread.insert(hub, rooms);
        }
    }

    pub fn restore_unread(&mut self, hub: HubId, session: &mut crate::model::SessionState) -> bool {
        let Some(rooms) = self.unread.remove(&hub) else { return false };
        for (room, entry) in rooms {
            if !session.can_open_text(room) || session.rooms.room(room).is_none_or(|node| node.private) {
                continue;
            }
            let count = session.unread.entry(room).or_default();
            // The encrypted workspace also restores the same count across restarts.
            *count = (*count).max(entry.count);
            if let Some(id) = entry.first {
                session.unread_first.insert(room, id);
            }
            if entry.attention != Attention::default() {
                let attention = session.attention.entry(room).or_default();
                attention.mentions = attention.mentions.saturating_add(entry.attention.mentions);
                attention.replies = attention.replies.saturating_add(entry.attention.replies);
            }
        }
        true
    }
}

fn save_preferences(m: &mut Model) {
    if let Err(error) = m.navigation.save(&m.data_dir) {
        m.error = Some(tf!("Could not save navigation preferences: {}", error));
        m.dirty |= crate::model::dirty::BANDS;
    }
}

fn favorite_label(name: &str, favorite: bool) -> String {
    if favorite { tf!("Remove {} from favorites", name) } else { tf!("Add {} to favorites", name) }
}

pub(super) fn favorite_menu_item(fs: &Fs, id: HubId, name: &str) -> w::MenuItem {
    let label = fs.with(|m| favorite_label(name, m.navigation.is_favorite(&id)));
    let f = fs.clone();
    w::MenuItem::new(label, move || f.act_on(crate::model::dirty::HOME, |m| toggle_favorite(m, id)))
}

fn toggle_favorite(m: &mut Model, id: HubId) {
    if m.roster.space(&id).is_none() && m.roster.friend(&id).is_none_or(|friend| friend.blocked) {
        return;
    }
    if m.navigation.is_favorite(&id) {
        m.navigation.favorites.retain(|&v| v != id);
    } else {
        m.navigation.favorites.push(id);
    }
    save_preferences(m);
}

/// Record successful navigation including visits through Home or the rail.
pub fn record_visit(m: &mut Model, id: HubId) {
    if m.navigation.recent.first() != Some(&id) {
        m.navigation.recent.retain(|&v| v != id);
        m.navigation.recent.insert(0, id);
        m.navigation.recent.truncate(RECENT_LIMIT);
        save_preferences(m);
    }
}

#[derive(Clone, PartialEq)]
enum Destination {
    Place(stage::Place),
    Room { hub: Option<HubId>, id: u32, voice: bool, first: Option<MessageId> },
}

#[derive(Clone, PartialEq)]
struct Item {
    name: String,
    detail: String,
    destination: Destination,
    favorite: bool,
    pinned: bool,
    score: (u8, usize),
}

fn items(m: &Model, catch_up: bool, filter: usize) -> Vec<Item> {
    let mut result = Vec::new();
    for place in stage::places_of(m) {
        let id = place.id;
        let friend_unread = if place.friend {
            m.roster.friend(&id).map_or(0, |f| f.unread)
        } else {
            0
        };
        let pending_hub = !place.friend && !place.here && m.navigation.unread.contains_key(&id);
        if catch_up && (filter != 0 || friend_unread == 0 && !pending_hub) {
            continue;
        }
        let detail = if friend_unread != 0 {
            tf!("{} unread", friend_unread)
        } else if pending_hub && catch_up {
            t("Open the hub to see its unread nodes").to_owned()
        } else if place.friend {
            t("Friend").to_owned()
        } else {
            t("Hub").to_owned()
        };
        let favorite = m.navigation.is_favorite(&id);
        let recent = m.navigation.recent.iter().position(|p| *p == id).unwrap_or(usize::MAX);
        result.push(Item { name: place.name.clone(), detail, destination: Destination::Place(place), favorite, pinned: false, score: (if favorite { 1 } else { 2 }, recent) });
    }
    if let Screen::Session(s) = &m.screen {
        for room in stage::rooms_of(m) {
            let attention = s.attention.get(&room.id).copied().unwrap_or_default();
            let relevant = match filter {
                1 => attention.mentions > 0,
                2 => attention.replies > 0,
                _ => room.unread != 0 || attention != Attention::default(),
            };
            if catch_up && (room.voice || !relevant) {
                continue;
            }
            let mut notes = Vec::new();
            if room.unread != 0 {
                notes.push(tf!("{} unread", room.unread));
            }
            if attention.mentions != 0 {
                notes.push(crate::lang::tn(attention.mentions.into(), "{} mention", "{} mentions"));
            }
            if attention.replies != 0 {
                notes.push(crate::lang::tn(attention.replies.into(), "{} reply", "{} replies"));
            }
            if notes.is_empty() {
                notes.push(if room.voice { t("Voice node") } else { t("Text node") }.to_owned());
            }
            let first = if catch_up {
                s.unread_first.get(&room.id).copied().filter(|id| {
                    s.messages.iter().any(|entry| matches!(&entry.line, crate::model::ChatLine::Text(msg)
                        if msg.msg_id == *id && !msg.locked && crate::model::resolve_text_room(msg.room_id) == room.id))
                })
            } else {
                None
            };
            let shortcut = if catch_up || s.is_dm { None } else {
                s.roster_id.and_then(|id| m.settings.node_shortcuts.get(&(id, room.id)))
            };
            let pinned = shortcut.is_some_and(|shortcut| shortcut.pinned);
            let name = if let Some(label) = shortcut.map(|value| value.label.as_str()).filter(|label| !label.is_empty()) {
                notes.insert(0, room.name);
                label.to_owned()
            } else {
                room.name
            };
            result.push(Item {
                name,
                detail: notes.join(" · "),
                destination: Destination::Room { hub: s.roster_id, id: room.id, voice: room.voice, first },
                favorite: false,
                pinned,
                score: (if pinned { 0 } else { 2 }, usize::MAX),
            });
        }
    }
    result.sort_by_key(|item| item.score);
    result
}

fn matching(m: &Model, catch_up: bool, filter: usize, query: &str) -> Vec<Item> {
    let query = query.trim_start();
    let (kind, query) = if catch_up {
        (0, query)
    } else {
        let (prefix, query) = match query.as_bytes().first() {
            Some(b'*') => (1, &query[1..]),
            Some(b'@') => (2, &query[1..]),
            Some(b'#') => (3, &query[1..]),
            Some(b'!') => (4, &query[1..]),
            _ => (0, query),
        };
        (if filter == 0 { prefix } else { filter }, query)
    };
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    items(m, catch_up, if catch_up { filter } else { 0 })
        .into_iter()
        .filter(|item| {
            let item_kind = match &item.destination {
                Destination::Place(place) if place.friend => 2,
                Destination::Place(_) => 1,
                Destination::Room { voice: false, .. } => 3,
                Destination::Room { voice: true, .. } => 4,
            };
            if (kind == 5 && !item.pinned) || (kind != 0 && kind != 5 && kind != item_kind) {
                return false;
            }
            let name = item.name.to_lowercase();
            let detail = item.detail.to_lowercase();
            words.iter().all(|word| name.contains(word) || detail.contains(word))
        })
        .take(100)
        .collect()
}

fn open(fs: &Fs, destination: &Destination, jump: bool) {
    match destination {
        Destination::Place(place) => {
            if !fs.with(|m| stage::places_of(m).iter().any(|p| p.id == place.id && p.friend == place.friend)) {
                return;
            }
            fs.unread_jump.set(None);
            stage::go_to(fs, place);
        }
        Destination::Room { hub, id, voice, first } => {
            if !fs.with(|m| m.session_ref().is_some_and(|s| s.roster_id == *hub)
                && stage::rooms_of(m).iter().any(|room| room.id == *id && room.voice == *voice)) {
                return;
            }
            if *voice {
                stage::join_voice(fs, *id);
            } else {
                fs.unread_jump.set(if jump { *first } else { None });
                stage::open_text(fs, *id);
            }
            fs.rooms_open.set(false);
            fs.overlay.set(Overlay::None);
        }
    }
}

/// Shared text rendering calls this so a catch-up jump works in themed timelines too.
pub fn watch_jump(fs: &Fs, line: &El, id: MessageId) {
    if fs.unread_jump.get_untracked().ok().flatten() != Some(id) {
        return;
    }
    let jump = fs.unread_jump;
    let element = line.clone();
    let ui = line.ui().clone();
    ui.after(Duration::ZERO, move || {
        if jump.get_untracked().ok().flatten() == Some(id) && element.ui().tree().contains(element.id()) {
            jump.set(None);
            element.scroll_into_view();
        }
    });
}

pub fn toggle(fs: &Fs, target: Overlay) {
    let was_open = fs.overlay.get_untracked().ok() == Some(target);
    crate::back::close_overlay(fs);
    if !was_open {
        fs.overlay.set(target);
    }
}

/// Leave a local unread marker at an existing message in the currently visible node.
pub fn mark_unread(fs: &Fs, id: MessageId) {
    fs.act_on(crate::model::dirty::ROOMS, |m| {
        let Screen::Session(s) = &mut m.screen else { return };
        let room = s.current_text_room;
        let Some(index) = s.messages.iter().position(|entry| matches!(&entry.line,
            crate::model::ChatLine::Text(msg) if msg.msg_id == id && !msg.locked
                && crate::model::resolve_text_room(msg.room_id) == room))
        else { return };
        let count = s.messages[index..].iter().filter(|entry| matches!(&entry.line,
            crate::model::ChatLine::Text(msg) if !msg.locked
                && crate::model::resolve_text_room(msg.room_id) == room)).count();
        s.unread_first.insert(room, id);
        s.unread.insert(room, count.min(u32::MAX as usize) as u32);
    });
}

pub fn screen(ui: &Ui, fs: &Fs, catch_up: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let dismiss = fs.clone();
    let heading = if catch_up { t("Catch up") } else { t("Quick switcher") };
    let head = w::wrap(ui).fill_width().align(Align::Center).gap(unit * 2.0)
        .child(w::heading(ui, 1, heading).grow(1.0))
        .child(w::icon_button(ui, w::Icon::Close, t("Done"), move || dismiss.overlay.set(Overlay::None)).variant("quiet"));
    let list = w::column(ui).fill_width().gap(unit * 2.0);
    let (out, u, f) = (list.clone(), ui.clone(), fs.clone());
    let query = Signal::new(String::new());
    let filter = Signal::new(0usize);
    let selected = Signal::new(None::<usize>);
    // The row picked with the arrow keys, kept by where it leads: a new message or unread
    // rebuilds the list, and Enter should still open what is highlighted.
    let picked = Signal::new(None::<Destination>);
    let source = f.clone();
    let results = Memo::new(move || {
        let q = query.get();
        let selection = filter.get();
        source.revs.screen.get();
        source.revs.rooms.get();
        source.revs.home.get();
        source.revs.settings.get();
        source.with(|m| matching(m, catch_up, selection, &q))
    });
    let field = ui.text_field("text_input", remedy_ui::view::FieldKind::Single)
        .purpose(remedy_ui::view::InputPurpose::Search)
        .label(t("Filter destinations"))
        .placeholder(t("Filter destinations"));
    w::text_edit_menu(&field);
    let input = field.clone();
    let field = field.on_change(move || {
        selected.set_if_changed(None);
        picked.set(None);
        query.set(input.value());
    });
    let jump = fs.clone();
    let field = field.on_submit(move || {
        let index = selected.get_untracked().ok().flatten().unwrap_or(0);
        let target = results.with(|items| items.get(index).map(|item| item.destination.clone()));
        if let Some(target) = target {
            open(&jump, &target, catch_up);
        }
    });
    let rows = list.clone();
    let input = field.el().on_key_capture(move |event| {
        if !event.pressed || event.modifiers != Modifiers::NONE || !matches!(event.key, Key::ArrowUp | Key::ArrowDown) {
            return false;
        }
        let count = results.with(Vec::len);
        if count == 0 {
            return false;
        }
        let current = selected.get_untracked().ok().flatten();
        let index = if event.key == Key::ArrowDown {
            current.map_or(0, |i| (i + 1).min(count - 1))
        } else {
            current.map_or(count - 1, |i| i.saturating_sub(1))
        };
        selected.set_if_changed(Some(index));
        picked.set(results.with(|items| items.get(index).map(|item| item.destination.clone())));
        if let Some(row) = rows.child_elements().get(index) {
            row.scroll_into_view();
        }
        true
    });
    let focus = input.clone();
    ui.after(Duration::ZERO, move || focus.focus());
    let return_to_search = input.clone();
    let list = list.bind(move || {
        let found = results.get();
        let blank = query.get_untracked().unwrap_or_default().trim().is_empty() && filter.get_untracked().ok() == Some(0);
        untrack(|| {
            let keep = picked.get_untracked().ok().flatten().and_then(|d| found.iter().position(|item| item.destination == d));
            if keep.is_none() {
                picked.set(None);
            }
            selected.set_if_changed(keep);
            out.clear();
            if found.is_empty() {
                let text = if catch_up && blank { t("You are caught up.") } else { t("No matching destinations.") };
                let _ = out.clone().child(w::text(&u, text).variant("muted"));
            }
            for (index, item) in found.into_iter().enumerate() {
                let (target, click) = (item.destination.clone(), f.clone());
                let title = item.name;
                let label = if catch_up && matches!(target, Destination::Room { first: Some(_), .. }) {
                    tf!("Jump to first unread in {}", title)
                } else if matches!(target, Destination::Room { voice: true, .. }) {
                    tf!("Join {}", title)
                } else {
                    tf!("Open {}", title)
                };
                let active = move || selected.get() == Some(index);
                let detail = item.detail;
                let colors = u.theme().derive();
                let description = w::text(&u, detail.clone()).variant("small").style(move || {
                    let ink = if active() { colors.on_accent } else { colors.muted };
                    remedy_ui::style::StylePatch::new().foreground(ink)
                });
                let mut heading = w::row(&u).gap(unit).align(Align::Center);
                if item.pinned {
                    heading = heading.child(w::icon(&u, w::Icon::Pin, 14.0));
                }
                let heading = heading.child(w::text(&u, title.clone()).variant("strong").truncate());
                let destination = u.el("button").column().align(Align::Start).grow(1.0)
                    .layout(|l| l.min_width = Length::Px(0.0))
                    .variant(move || if active() { "primary" } else { "quiet" })
                    .child(heading)
                    .child(description)
                    .on_click(move || open(&click, &target, catch_up))
                    .semantics(move || Semantics::new(Role::Button)
                        .label(label.clone()).description(detail.clone()).selected(active()).action(Action::Click));
                let mut row = w::row(&u).fill_width().align(Align::Center).gap(unit * 2.0).child(destination);
                match item.destination {
                    Destination::Place(place) if !catch_up => {
                        let (favorite, focus) = (f.clone(), return_to_search.clone());
                        let name = favorite_label(&title, item.favorite);
                        row = row.child(w::icon_button(&u, w::Icon::Star, name, move || {
                            favorite.act_on(crate::model::dirty::HOME, |m| toggle_favorite(m, place.id));
                            focus.focus();
                        }).variant(if item.favorite { "primary" } else { "quiet" }));
                    }
                    Destination::Room { hub, id, voice: false, .. } if catch_up => {
                        let (f, focus) = (f.clone(), return_to_search.clone());
                        row = row.child(w::icon_button(&u, w::Icon::Check, tf!("Mark {} as read", title), move || {
                            crate::text_workspace::mark_visible_node_read(&f, hub, id);
                            focus.focus();
                        }).variant("quiet"));
                    }
                    _ => {}
                }
                let _ = out.clone().child(row);
            }
        });
    });
    let tools = w::wrap(ui).gap(unit * 2.0).align(Align::Center).fill_width().child(input.grow(1.0));
    let names = if catch_up {
        vec![t("All activity"), t("Mentions"), t("Replies")]
    } else {
        vec![t("All destinations"), t("Hub"), t("Friend"), t("Text node"), t("Voice node"), t("Pinned nodes")]
    };
    let label = if catch_up { t("Activity filter") } else { t("Show") };
    let tools = tools.child(w::select(ui, label, names.into_iter().map(str::to_owned).collect(), filter));
    let announcement = ui.el("status").height(0.0).semantics(move || {
        let selected = selected.get();
        let name = results.with(|items| selected.and_then(|i| items.get(i)).map(|item| item.name.clone()));
        Semantics::new(Role::Status).label(name.unwrap_or_default()).live(A11yLive::Polite)
    });
    w::column(ui).grow(1.0).fill_width()
        .layout(|l| l.min_height = remedy_ui::layout::Length::Px(0.0))
        .padding(Insets::symmetric(unit * 4.0, unit * 4.0))
        .gap(unit * 3.0).child(head).child(tools)
        .child(w::scroll(ui).grow(1.0).fill_width().child(list).child(announcement))
}
