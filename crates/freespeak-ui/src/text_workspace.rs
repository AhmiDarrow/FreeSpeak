//! The text workspace for one hub, encrypted with that device's hub identity.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::Path;
use std::time::{Duration, Instant};

use freespeak_core::{paths::DataDir, storage::atomic_write, vault, Result};
use serde_json::{json, Value};

use crate::model::{open_text_node, SessionState};

const PURPOSE: &[u8] = b"freespeak/text-workspace/v1";
const MAX_FILE: u64 = 16 * 1024 * 1024;

#[derive(Default, PartialEq, Eq)]
struct Saved {
    last: Option<(u32, String)>,
    drafts: BTreeMap<u32, (String, String)>,
    reading: BTreeMap<u32, (String, u32, Option<String>)>,
    nodes: BTreeMap<u32, NodePreference>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct NodePreference {
    name: String,
    kind: u8,
    pub colour: NodeColour,
    pub volume: u8,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chime_file: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum NodeColour { Hub, Skin, Rgb(u32) }

#[cfg(test)]
#[test]
fn existing_node_preferences_inherit_both_hub_themes() {
    let old = json!({"name":"General", "kind":0, "colour":"Skin", "volume":40});
    let pref: NodePreference = serde_json::from_value(old).unwrap();
    assert_eq!((pref.colour, pref.volume), (NodeColour::Skin, 40));
    assert!(pref.background.is_none() && pref.sound.is_none());
    assert!(!pref.pinned);
}

#[derive(Default)]
pub(crate) struct Workspace {
    saved: Saved,
    nodes: BTreeMap<u32, NodePreference>,
    key: Option<[u8; 16]>,
    pending: bool,
    next_save: Option<Instant>,
    pub last: Option<u32>,
    pub previous: Option<u32>,
    pub cleared: Option<(u32, String)>,
    pub anchors: BTreeMap<u32, String>,
    pub reader: bool,
    pub visit: Option<Instant>,
}

fn file(dir: &Path) -> std::path::PathBuf {
    dir.join("text-workspace.bin")
}

fn load(dir: &Path, key: &[u8; 16]) -> Option<Saved> {
    let mut blob = Vec::new();
    std::fs::File::open(file(dir)).ok()?.take(MAX_FILE + 1).read_to_end(&mut blob).ok()?;
    if blob.len() as u64 > MAX_FILE {
        return None;
    }
    let plain = vault::open(key, PURPOSE, &blob).ok()?;
    let value: Value = serde_json::from_slice(&plain).ok()?;
    let last = value.get("last").and_then(|v| {
        Some((u32::try_from(v.get(0)?.as_u64()?).ok()?, v.get(1)?.as_str()?.to_owned()))
    });
    let drafts = value.get("drafts")?.as_array()?.iter().take(freespeak_core::rooms::MAX_ROOMS)
        .filter_map(|v| Some((u32::try_from(v.get(0)?.as_u64()?).ok()?, (v.get(1)?.as_str()?.to_owned(), v.get(2)?.as_str()?.to_owned()))))
        .collect();
    let reading = value.get("reading").and_then(Value::as_array).into_iter().flatten()
        .take(freespeak_core::rooms::MAX_ROOMS)
        .filter_map(|v| {
            let id = u32::try_from(v.get(0)?.as_u64()?).ok()?;
            let name = v.get(1)?.as_str()?.to_owned();
            let unread = u32::try_from(v.get(2)?.as_u64()?).ok()?;
            let key = v.get(3).and_then(Value::as_str)
                .filter(|key| key.len() == 33 && key.starts_with('t') && key[1..].bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_owned);
            Some((id, (name, unread, key)))
        }).collect();
    let nodes = value.get("nodes").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    Some(Saved { last, drafts, reading, nodes })
}

impl Workspace {
    pub fn open(dir: &Path) -> Self {
        let key = std::fs::read(DataDir::new(dir.to_path_buf()).identity()).ok()
            .and_then(|identity| vault::key_from_identity_file(&identity).ok());
        let saved = key.as_ref().and_then(|key| load(dir, key)).unwrap_or_default();
        let pending = saved.last.is_some() || !saved.drafts.is_empty() || !saved.reading.is_empty();
        Self { nodes: saved.nodes.clone(), saved, key, pending, visit: Some(Instant::now()), ..Self::default() }
    }

    pub fn is_restoring(&self) -> bool {
        self.pending
    }

    pub fn has_destination(&self) -> bool {
        self.last.is_some() || (self.pending && self.saved.last.is_some())
    }
}

pub(crate) fn node_preference(s: &SessionState, id: u32) -> Option<&NodePreference> {
    let pref = s.compose.workspace.nodes.get(&id)?;
    let room = s.rooms.room(id)?;
    (pref.name == room.name && pref.kind == room.kind.as_u8()).then_some(pref)
}

pub(crate) fn change_node(s: &mut SessionState, id: u32, change: impl FnOnce(&mut NodePreference)) -> Result<()> {
    let Some(room) = s.rooms.room(id) else { return Ok(()) };
    let mut pref = node_preference(s, id).cloned().unwrap_or_else(|| NodePreference {
        name: room.name.clone(), kind: room.kind.as_u8(), colour: NodeColour::Hub, volume: 100, pinned: false, background: None, sound: None, image_file: None, chime_file: None,
    });
    change(&mut pref);
    if !pref.pinned && pref.colour == NodeColour::Hub && pref.volume == 100 && pref.background.is_none() && pref.sound.is_none()
        && pref.image_file.is_none() && pref.chime_file.is_none() {
        s.compose.workspace.nodes.remove(&id);
    } else {
        s.compose.workspace.nodes.insert(id, pref);
    }
    save(s, true)
}

pub(crate) fn node_file(s: &SessionState, id: u32, image: bool) -> Option<&str> {
    if let Some(pref) = node_preference(s, id) {
        let local = if image { &pref.background } else { &pref.sound };
        if let Some(choice) = local {
            return if choice == "file" {
                if image { pref.image_file.as_deref() } else { pref.chime_file.as_deref() }
            } else { None };
        }
    }
    s.space_policy.as_ref()?.node_media.get(&(id, image)).map(AsRef::as_ref)
}

pub(crate) fn node_themes(s: &SessionState, id: u32) -> freespeak_core::host_settings::NodeThemes {
    use freespeak_core::host_settings::NodeTheme;
    let mut theme = s.space_policy.as_ref().and_then(|p| p.node_themes.get(&id)).copied().unwrap_or_default();
    if let Some(pref) = node_preference(s, id) {
        if let Some(background) = pref.background.as_deref().and_then(NodeTheme::parse) {
            theme.background = background;
        }
        if let Some(sound) = pref.sound.as_deref().and_then(NodeTheme::parse) {
            theme.sound = sound;
        }
    }
    theme
}

pub(crate) fn visible(s: &SessionState, id: u32) -> bool {
    s.can_open_text(id)
}

pub(crate) fn load_reading_page(s: &mut SessionState, room: u32) -> bool {
    use crate::model::{ChatEntry, ChatLine, Live};
    let Some(key) = s.compose.workspace.anchors.get(&room) else { return false };
    let Live::Client(client) = &s.live else { return false };
    let Some(hex) = key.strip_prefix('t') else { return false };
    let mut id = [0; 16];
    for (i, byte) in id.iter_mut().enumerate() {
        let Some(value) = hex.get(i * 2..i * 2 + 2).and_then(|n| u8::from_str_radix(n, 16).ok()) else { return false };
        *byte = value;
    }
    let held: std::collections::HashSet<_> = s.messages.iter().filter_map(|entry| match &entry.line {
        ChatLine::Text(chat) => Some(chat.msg_id),
        _ => None,
    }).collect();
    if held.contains(&id) { return false; }
    let before = s.messages.len();
    for hit in client.local_reading_page(room, id) {
        let mut chat = hit.msg;
        if held.contains(&chat.msg_id) { continue; }
        if let Some(member) = s.members.iter().find(|member| member.leaf == chat.sender_leaf) {
            chat.fingerprint = member.fingerprint.clone();
        }
        s.messages.push(ChatEntry { line: ChatLine::Text(chat), at: std::time::UNIX_EPOCH + Duration::from_secs(hit.at) });
    }
    if s.messages.len() == before { return false; }
    s.messages.sort_by_key(|entry| entry.at);
    true
}

/// Restore only after the hub supplies its room catalog and access policy.
pub(crate) fn restore(s: &mut SessionState) {
    if !s.compose.workspace.pending || s.rooms.rooms.is_empty() || (!s.is_host && s.space_policy.is_none()) {
        return;
    }
    s.compose.workspace.pending = false;
    let last = s.compose.workspace.saved.last.as_ref()
        .filter(|(id, name)| visible(s, *id) && s.rooms.room(*id).is_some_and(|room| room.name == *name))
        .map(|(id, _)| *id);
    let drafts: Vec<_> = s.compose.workspace.saved.drafts.iter()
        .filter(|(id, (name, _))| visible(s, **id) && s.rooms.room(**id).is_some_and(|room| room.name == *name))
        .map(|(id, (_, text))| (*id, text.clone())).collect();
    let reading: Vec<_> = s.compose.workspace.saved.reading.iter()
        .filter(|(id, (name, _, _))| visible(s, **id) && s.rooms.room(**id).is_some_and(|room| room.name == *name))
        .map(|(id, (_, count, anchor))| (*id, *count, anchor.clone())).collect();
    for (id, count, anchor) in reading {
        if count > 0 {
            let unread = s.unread.entry(id).or_default();
            *unread = unread.saturating_add(count);
        }
        if let Some(key) = anchor {
            s.compose.workspace.anchors.insert(id, key);
        }
    }
    let current = s.current_text_room;
    for (id, text) in drafts {
        if id == current {
            if s.draft.is_empty() {
                s.draft = text;
            }
        } else {
            s.compose.node_drafts.entry(id).or_insert(text);
        }
    }
    if s.compose.workspace.last.is_none() {
        if let Some(id) = last {
            open_text_node(s, id);
        } else if s.compose.workspace.saved.last.is_some() {
            if let Some(id) = s.rooms.rooms.iter().find(|room| visible(s, room.id)).map(|room| room.id) {
                open_text_node(s, id);
            }
        }
    }
}

pub(crate) fn save(s: &mut SessionState, force: bool) -> Result<()> {
    let work = &s.compose.workspace;
    let now = Instant::now();
    if s.is_dm || work.pending || work.key.is_none() || (!force && work.next_save.is_some_and(|at| at > now)) {
        return Ok(());
    }
    let key = work.key.expect("checked above");
    s.compose.workspace.next_save = Some(now + Duration::from_millis(750));
    let label = |id| s.rooms.room(id).filter(|_| visible(s, id)).map(|room| room.name.clone());
    let active = s.compose.editing.as_ref().map_or(s.draft.as_str(), |(_, before)| before.as_str());
    let last = s.compose.workspace.last.or_else(|| (!active.is_empty()).then_some(s.current_text_room))
        .and_then(|id| Some((id, label(id)?)));
    let mut drafts: BTreeMap<_, _> = s.compose.node_drafts.iter().filter(|(_, text)| !text.is_empty())
        .filter_map(|(id, text)| Some((*id, (label(*id)?, text.clone())))).collect();
    if !active.is_empty() {
        if let Some(name) = label(s.current_text_room) {
            drafts.insert(s.current_text_room, (name, active.into()));
        }
    }
    let reading = s.rooms.rooms.iter().filter(|r| visible(s, r.id)).filter_map(|r| {
        let unread = s.unread.get(&r.id).copied().unwrap_or_default();
        let anchor = s.compose.workspace.anchors.get(&r.id).cloned();
        (unread > 0 || anchor.is_some()).then_some((r.id, (r.name.clone(), unread, anchor)))
    }).collect();
    let workspace = &s.compose.workspace;
    let saved = &workspace.saved;
    if last == saved.last && drafts == saved.drafts && reading == saved.reading && workspace.nodes == saved.nodes {
        return Ok(());
    }
    let next = Saved { last, drafts, reading, nodes: workspace.nodes.clone() };
    let entries: Vec<_> = next.drafts.iter().map(|(id, (name, text))| json!([id, name, text])).collect();
    let reading: Vec<_> = next.reading.iter().map(|(id, (name, unread, anchor))| json!([id, name, unread, anchor])).collect();
    let plain = json!({ "last": next.last, "drafts": entries, "reading": reading, "nodes": next.nodes }).to_string();
    let bytes = vault::seal(&key, PURPOSE, plain.as_bytes())?;
    if bytes.len() as u64 > MAX_FILE {
        return Ok(());
    }
    atomic_write(&file(&s.session_dir), &bytes)?;
    s.compose.workspace.saved = next;
    Ok(())
}

/// Clear unread markers and leave the saved reading position intact.
pub(crate) fn mark_node_read(s: &mut SessionState, id: u32) -> bool {
    let unread = s.unread.remove(&id).is_some();
    let marker = s.unread_first.remove(&id).is_some();
    let attention = s.attention.remove(&id).is_some();
    unread || marker || attention
}

/// Mark one visible node as read without changing the open node or reading position.
pub(crate) fn mark_visible_node_read(fs: &crate::fs::Fs, hub: Option<[u8; 16]>, room: u32) {
    fs.act_on(0, |m| {
        let crate::model::Screen::Session(s) = &mut m.screen else { return };
        if s.roster_id == hub && visible(s, room) && mark_node_read(s, room) {
            m.dirty |= crate::model::dirty::ROOMS | crate::model::dirty::HOME;
        }
    });
}

pub(crate) fn reconcile_node_preferences(s: &mut SessionState, incoming: &freespeak_core::rooms::RoomState) {
    s.compose.workspace.nodes.retain(|id, pref| {
        let Some(room) = incoming.room(*id) else { return false };
        if room.kind.as_u8() != pref.kind { return false; }
        if s.rooms.room(*id).is_some_and(|old| old.name == pref.name && old.kind == room.kind) {
            pref.name.clone_from(&room.name);
        }
        room.name == pref.name
    });
}

/// A visible reader moved to a message, or reached the newest messages.
pub(crate) fn read_position(fs: &crate::fs::Fs, room: u32, anchor: Option<String>) {
    fs.act_on(0, |m| {
        let crate::model::Screen::Session(s) = &mut m.screen else { return };
        if s.current_text_room != room || !visible(s, room) {
            return;
        }
        match anchor {
            Some(key) => {
                if s.compose.workspace.anchors.get(&room) != Some(&key) {
                    s.compose.workspace.anchors.insert(room, key);
                }
            }
            None => {
                s.compose.workspace.anchors.remove(&room);
                if mark_node_read(s, room) {
                    m.dirty |= crate::model::dirty::ROOMS | crate::model::dirty::HOME;
                }
            }
        }
    });
}

#[derive(Clone, Copy)]
pub(crate) enum TextAction {
    Previous,
    TogglePin,
    NextPinned,
    NextUnread,
    NextDraft,
    MarkRead,
    CopyName,
    ClearDraft,
    RestoreDraft,
    Focus,
}

fn nodes(s: &SessionState) -> impl Iterator<Item = &freespeak_core::rooms::SpaceRoom> {
    s.rooms.rooms.iter().filter(|room| visible(s, room.id))
}

/// Pinned rooms first, preserving the hub's order within each group.
pub(crate) fn ordered_nodes(s: &SessionState) -> Vec<&freespeak_core::rooms::SpaceRoom> {
    let mut rooms: Vec<_> = nodes(s).collect();
    rooms.sort_by_key(|room| !pinned(s, room));
    rooms
}

fn pinned(s: &SessionState, room: &freespeak_core::rooms::SpaceRoom) -> bool {
    s.compose.workspace.nodes.get(&room.id)
        .is_some_and(|p| p.pinned && p.name == room.name && p.kind == room.kind.as_u8())
}

fn next_pinned(s: &SessionState) -> Option<u32> {
    next(s, |id| id != s.current_text_room && node_preference(s, id).is_some_and(|p| p.pinned))
}

fn next(s: &SessionState, predicate: impl Fn(u32) -> bool) -> Option<u32> {
    let order: Vec<_> = nodes(s).map(|r| r.id).collect();
    let start = order.iter().position(|id| *id == s.current_text_room).map_or(0, |i| i + 1);
    order[start..].iter().chain(&order[..start]).copied().find(|id| predicate(*id))
}

pub(crate) fn next_unread(s: &SessionState) -> Option<u32> {
    next(s, |id| s.unread.get(&id).is_some_and(|count| *count > 0))
}

fn next_draft(s: &SessionState) -> Option<u32> {
    next(s, |id| s.compose.node_drafts.get(&id).is_some_and(|draft| !draft.is_empty()))
}

fn enabled(s: &SessionState, action: TextAction) -> bool {
    match action {
        TextAction::Previous => s.compose.workspace.previous.is_some_and(|id| visible(s, id)),
        TextAction::TogglePin => !s.is_dm && visible(s, s.current_text_room),
        TextAction::NextPinned => next_pinned(s).is_some(),
        TextAction::NextUnread => next_unread(s).is_some(),
        TextAction::NextDraft => next_draft(s).is_some(),
        TextAction::MarkRead => nodes(s).any(|node| s.unread.get(&node.id).is_some_and(|n| *n > 0)),
        TextAction::CopyName | TextAction::Focus => visible(s, s.current_text_room),
        TextAction::ClearDraft => visible(s, s.current_text_room) && s.compose.editing.is_none() && !s.draft.is_empty(),
        TextAction::RestoreDraft => visible(s, s.current_text_room) && s.compose.editing.is_none() && s.draft.is_empty()
            && s.compose.workspace.cleared.as_ref().is_some_and(|(id, _)| *id == s.current_text_room),
    }
}

pub(crate) fn run(fs: &crate::fs::Fs, action: TextAction) -> bool {
    fs.act_on(0, |m| {
        let crate::model::Screen::Session(s) = &mut m.screen else { return false };
        if !enabled(s, action) {
            return false;
        }
        match action {
            TextAction::TogglePin => {
                if let Err(e) = change_node(s, s.current_text_room, |p| p.pinned = !p.pinned) {
                    m.error = Some(crate::lang::error(&e));
                }
            }
            TextAction::NextPinned => {
                if let Some(id) = next_pinned(s) { open_text_node(s, id); }
            }
            TextAction::Previous => {
                if let Some(id) = s.compose.workspace.previous { open_text_node(s, id); }
            }
            TextAction::NextUnread => {
                if let Some(id) = next_unread(s) { open_text_node(s, id); }
            }
            TextAction::NextDraft => {
                if let Some(id) = next_draft(s) { open_text_node(s, id); }
            }
            TextAction::MarkRead => {
                let visible: Vec<_> = nodes(s).map(|node| node.id).collect();
                for id in visible {
                    mark_node_read(s, id);
                }
            }
            TextAction::CopyName => {
                m.copy_text = s.rooms.room(s.current_text_room).map(|node| node.name.clone());
            }
            TextAction::ClearDraft => {
                s.compose.workspace.cleared = Some((s.current_text_room, std::mem::take(&mut s.draft)));
            }
            TextAction::RestoreDraft => {
                if let Some((_, draft)) = s.compose.workspace.cleared.take() {
                    s.draft = draft;
                }
            }
            TextAction::Focus => {
                open_text_node(s, s.current_text_room);
                s.compose.focus = true;
            }
        }
        use crate::model::dirty;
        m.dirty |= dirty::ROOMS | dirty::CHAT | dirty::COMPOSE | dirty::HOME;
        true
    })
}

pub(crate) fn menu(fs: &crate::fs::Fs) -> remedy_ui::widgets::MenuItem {
    use crate::lang::t;
    use remedy_ui::widgets::MenuItem;
    let fs = fs.clone();
    MenuItem::submenu_with(t("Text nodes"), move || fs.with(|m| {
        let Some(s) = m.session_ref() else { return Vec::new() };
        let action = |title, command| {
            let f = fs.clone();
            MenuItem::new(title, move || { run(&f, command); }).disabled(!enabled(s, command))
        };
        let mut entries = vec![
            action(t("Previous text node"), TextAction::Previous).shortcut("Alt+Up"),
            action(t("Next unread text node"), TextAction::NextUnread).shortcut("Alt+Down"),
            action(t("Next draft"), TextAction::NextDraft),
            action(t("Mark all text nodes as read"), TextAction::MarkRead),
            action(t("Copy node name"), TextAction::CopyName),
            action(t("Clear draft"), TextAction::ClearDraft),
            action(t("Restore cleared draft"), TextAction::RestoreDraft),
            action(t("Focus message box"), TextAction::Focus).shortcut("F6"),
        ];
        if !s.is_dm {
            let pinned = node_preference(s, s.current_text_room).is_some_and(|p| p.pinned);
            entries.insert(0, action(if pinned { t("Unpin this text node") } else { t("Pin this text node") }, TextAction::TogglePin));
            entries.insert(1, action(t("Next pinned text node"), TextAction::NextPinned).shortcut("Alt+Shift+Down"));
        }
        let pick = ordered_nodes(s).into_iter().map(|node| {
            let mut name = node.name.clone();
            if pinned(s, node) {
                name.push_str(" · ");
                name.push_str(t("Pinned"));
            }
            let draft = if node.id == s.current_text_room {
            Some(s.compose.editing.as_ref().map_or(&s.draft, |(_, before)| before))
        } else {
            s.compose.node_drafts.get(&node.id)
        };
            if draft.is_some_and(|d| !d.is_empty()) {
                name.push_str(" · ");
                name.push_str(t("Draft"));
            }
            if let Some(count) = s.unread.get(&node.id).filter(|count| **count > 0) {
                name.push_str(" · ");
                name.push_str(&crate::tf!("{} unread", count));
            }
            let id = node.id;
            let f = fs.clone();
            MenuItem::new(name, move || crate::stage::open_text(&f, id))
        }).collect();
        entries.insert(0, MenuItem::submenu(t("Go to text node"), pick));
        entries
    }))
}

/// The same shortcuts work in the main window and in a detached chat.
pub(crate) fn bind_shortcuts(root: &remedy_ui::El, fs: &crate::fs::Fs) {
    let text = fs.clone();
    let _ = root.clone().on_key_capture(move |event| shortcut(&text, event));
}

pub(crate) fn shortcut(text: &crate::fs::Fs, e: &remedy_ui::input::KeyEvent) -> bool {
    use remedy_ui::input::{Key, Modifiers};
    if !e.pressed || e.repeat || crate::background::bridge().recording()
            || text.overlay.get_untracked().ok() != Some(crate::fs::Overlay::None)
        {
            return false;
        }
        match (&e.key, e.modifiers) {
            (Key::ArrowDown, m) if m.alt && m.shift && !m.ctrl && !m.meta => run(text, TextAction::NextPinned),
            (Key::F(6), Modifiers::NONE) => run(text, TextAction::Focus),
            (Key::ArrowUp, m) if m.alt && !m.ctrl && !m.shift && !m.meta => run(text, TextAction::Previous),
            (Key::ArrowDown, m) if m.alt && !m.ctrl && !m.shift && !m.meta => run(text, TextAction::NextUnread),
            _ => false,
        }
}
