//! Local navigation shared by every theme. Activity is kept only in memory.
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use freespeak_core::bots::MessageId;
use remedy_ui::core::Insets;
use remedy_ui::layout::Align;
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

fn toggle_favorite(m: &mut Model, id: HubId) {
    if m.navigation.favorites.contains(&id) {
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
    Room { id: u32, voice: bool, first: Option<MessageId> },
}

#[derive(Clone, PartialEq)]
struct Item {
    name: String,
    detail: String,
    destination: Destination,
    favorite: bool,
    score: (bool, usize),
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
        let favorite = m.navigation.favorites.contains(&id);
        let recent = m.navigation.recent.iter().position(|p| *p == id).unwrap_or(usize::MAX);
        result.push(Item { name: place.name.clone(), detail, destination: Destination::Place(place), favorite, score: (!favorite, recent) });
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
            let first = s.unread_first.get(&room.id).copied().filter(|id| {
                s.messages.iter().any(|entry| matches!(&entry.line, crate::model::ChatLine::Text(msg) if msg.msg_id == *id && !msg.locked))
            });
            result.push(Item {
                name: room.name,
                detail: notes.join(" · "),
                destination: Destination::Room { id: room.id, voice: room.voice, first },
                favorite: false,
                score: (true, usize::MAX),
            });
        }
    }
    result.sort_by_key(|item| item.score);
    result
}

fn matching(m: &Model, catch_up: bool, filter: usize, query: &str) -> Vec<Item> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    items(m, catch_up, filter)
        .into_iter()
        .filter(|item| {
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
        Destination::Room { id, voice, first } => {
            if !fs.with(|m| stage::rooms_of(m).iter().any(|room| room.id == *id && room.voice == *voice)) {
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
        .child(w::button(ui, t("Done"), move || dismiss.overlay.set(Overlay::None)).variant("quiet"));
    let list = w::column(ui).fill_width().gap(unit * 2.0);
    let (out, u, f) = (list.clone(), ui.clone(), fs.clone());
    let query = Signal::new(String::new());
    let filter = Signal::new(0usize);
    let field = ui.text_field("text_input", remedy_ui::view::FieldKind::Single)
        .purpose(remedy_ui::view::InputPurpose::Search)
        .label(t("Filter destinations"))
        .placeholder(t("Filter destinations"));
    w::text_edit_menu(&field);
    let input = field.clone();
    let field = field.on_change(move || query.set(input.value()));
    let jump = fs.clone();
    let field = field.on_submit(move || {
        if let Some(item) = jump.with(|m| matching(m, catch_up, filter.get_untracked().unwrap_or_default(), &query.get_untracked().unwrap_or_default()).into_iter().next()) {
            open(&jump, &item.destination, catch_up);
        }
    });
    let input = field.el();
    if !catch_up {
        let focus = input.clone();
        ui.after(Duration::ZERO, move || focus.focus());
    }
    let source = f.clone();
    let results = Memo::new(move || {
        let q = query.get();
        let selection = filter.get();
        source.revs.screen.get();
        source.revs.rooms.get();
        source.revs.home.get();
        source.with(|m| matching(m, catch_up, selection, &q))
    });
    let list = list.bind(move || {
        let found = results.get();
        let blank = query.get_untracked().unwrap_or_default().trim().is_empty() && filter.get_untracked().ok() == Some(0);
        untrack(|| {
            out.clear();
            if found.is_empty() {
                let text = if catch_up && blank { t("You are caught up.") } else { t("No matching destinations.") };
                let _ = out.clone().child(w::text(&u, text).variant("muted"));
            }
            for item in found {
                let (target, click) = (item.destination.clone(), f.clone());
                let title = item.name.clone();
                let label = if catch_up && matches!(target, Destination::Room { first: Some(_), .. }) {
                    tf!("Jump to first unread in {}", title)
                } else if matches!(target, Destination::Room { voice: true, .. }) {
                    tf!("Join {}", title)
                } else {
                    tf!("Open {}", title)
                };
                let mut row = w::wrap(&u).fill_width().align(Align::Center).gap(unit * 2.0)
                    .child(w::column(&u).grow(1.0).child(w::text(&u, title.clone()).variant("strong")).child(w::text(&u, item.detail).variant("small")))
                    .child(w::button(&u, label, move || open(&click, &target, catch_up)).variant("quiet"));
                if let Destination::Place(place) = item.destination {
                    if !catch_up {
                        let favorite = f.clone();
                        let name = if item.favorite { tf!("Remove {} from favorites", title) } else { tf!("Add {} to favorites", title) };
                        row = row.child(w::button(&u, name, move || favorite.act_on(crate::model::dirty::HOME, |m| toggle_favorite(m, place.id))).variant("quiet"));
                    }
                }
                let _ = out.clone().child(row);
            }
        });
    });
    let tools = w::wrap(ui).gap(unit * 2.0).align(Align::Center).fill_width().child(input.grow(1.0));
    let tools = if catch_up {
        let names = [t("All activity"), t("Mentions"), t("Replies")].map(str::to_owned).to_vec();
        tools.child(w::select(ui, t("Activity filter"), names, filter))
    } else {
        tools
    };
    w::column(ui).grow(1.0).fill_width()
        .layout(|l| l.min_height = remedy_ui::layout::Length::Px(0.0))
        .padding(Insets::symmetric(unit * 4.0, unit * 4.0))
        .gap(unit * 3.0).child(head).child(tools)
        .child(w::scroll(ui).grow(1.0).fill_width().child(list))
}
