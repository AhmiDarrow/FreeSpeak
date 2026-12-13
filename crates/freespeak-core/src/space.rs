//! Events and helpers that wire transfers, host policy, and the game
//! file area through a live host or client session.

use std::path::{Path, PathBuf};

use crossbeam_channel::Sender;

use crate::error::Result;
use crate::game::GameIndex;
use crate::host_settings::HostSettings;
use crate::protocol::{self, AppPayload};
use crate::transfer::{
    ControlKind, Manifest, TransferControl, TransferEvent, TransferId, TransferManager,
    DEFAULT_CHUNK_SIZE,
};

/// Client connection to the host (relayed to the GUI).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionStatus {
    /// The TCP session dropped; the client is retrying Auth.
    Reconnecting { attempt: u32, wait_ms: u64 },
    /// Auth completed and the live session is up again.
    Reconnected,
    /// The host turned this device away for good; the client stopped
    /// retrying and the session is over.
    Ended(EndReason),
}

/// Why the host ended a device's session for good.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndReason {
    /// Removed from the hub.
    Removed,
    /// Banned from the hub.
    Banned,
    /// The hub needs a newer FreeSpeak.
    NeedsNewerApp,
}

impl EndReason {
    /// The refusal a host sends, if it is one that retrying cannot change.
    pub fn from_refusal(reason: &str) -> Option<Self> {
        match reason {
            r if r == crate::protocol::BANNED => Some(Self::Banned),
            r if r == crate::protocol::NOT_A_MEMBER => Some(Self::Removed),
            r if r == crate::protocol::NEEDS_NEWER_APP => Some(Self::NeedsNewerApp),
            _ => None,
        }
    }
}

// The policy is the big one; events are few and pass once through a channel, so boxing it
// would only add an allocation.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug)]
pub enum SpaceEvent {
    Connection(ConnectionStatus),
    /// A room's earlier messages, oldest first, answering
    /// [`crate::client::ClientHandle::request_history`]. Empty when the room
    /// keeps no history for members. `more`: earlier ones exist.
    History { room: u32, items: Vec<HistoryEntry>, more: bool },
    /// Fetching a room's older pages for search went on, or stopped: see
    /// [`crate::client::ClientHandle::older`].
    OlderFetched { room: u32 },
    /// Home, answering [`crate::client::ClientHandle::request_home`]:
    /// `None` when the version asked about is current.
    Home { version: u64, home: Option<Box<crate::home::Home>> },
    /// Home changed: ask for it again if it is on screen.
    HomeChanged { version: u64 },
    /// An edit to Home was refused (someone else changed the same part,
    /// or this member may not); reload and try again.
    HomeRejected { version: u64, reason: String },
    /// A Home block's live data, answering
    /// [`crate::client::ClientHandle::request_home_data`].
    HomeData { block: u64, view: crate::home_data::BlockView },
    /// A Home block's data changed: if it is on screen, ask for it again.
    HomeDataChanged { block: u64, version: u64 },
    /// An act on Home was refused, and why.
    HomeActRefused { block: u64, reason: String },
    /// Who reads a room now (protocol 3), as (member id, the host's own
    /// member, a bot). Shown in the room's info: "The host reads this room".
    Readers { room: u32, readers: Vec<(u32, bool, bool)> },
    /// A room key went to someone this device does not see as a reader of
    /// the room: the host may have let someone in to read.
    UnknownReader { room: u32, leaf: u32 },
    /// Someone can now read a room (said in rooms of up to
    /// [`crate::e2e::CHECK_RECIPIENTS_UP_TO`] readers).
    NewReader { room: u32, leaf: u32 },
    /// The hub says its host reads no room, yet lists the host as a reader
    /// of this one (with no bot it is opened to).
    HostReads { room: u32 },
    /// A page of the member list, answering
    /// [`crate::client::ClientHandle::request_member_page`]: the members,
    /// which of them are online, where the next page starts (0: the end),
    /// and how many there are in all.
    MemberPage { members: Vec<crate::mls::MemberInfo>, online: Vec<u32>, next: u32, total: u32 },
    /// The host bots, answering [`crate::client::ClientHandle::request_bots`].
    Bots(Vec<crate::protocol::HostBotEntry>),
    /// How a change to a host bot went: `id` is the bot's (a new bot's, on
    /// success), and `message` why not.
    BotResult { ok: bool, id: u32, message: String },
    /// Unread counts for rooms this device is not watching (see
    /// [`crate::client::ClientHandle::watch_rooms`]). The whole list each time.
    Unread(Vec<crate::protocol::Unread>),
    Transfer {
        event: TransferEvent,
        sender_leaf: u32,
        pseudonym: String,
        fingerprint: String,
    },
    Policy(HostSettings),
    Game(GameIndex),
    /// Membership changed (join, leave, rename). The GUI should refresh the
    /// roster and its safety number.
    MembershipChanged,
    /// The host sent a different device key for a member this device already
    /// knows. The key first seen is kept, so voice signed with the new one is
    /// ignored; the host may be tampering.
    KeyChanged { leaf: u32, name: String },
    /// A new member came under the name of one this device already knows,
    /// with another device key: them on a new device, or the host posing as
    /// them. The person should compare the safety number.
    LookAlike { leaf: u32, name: String },
    /// Room catalog and voice occupancy, from the host.
    Rooms(crate::rooms::RoomState),
    /// Roles, assignments, bans, and bot labels, from the host.
    Roles(crate::roles::RoleState),
    /// Commands, callbacks, edits, and other bot events.
    Bot(crate::bots::BotEvent),
    /// A member started or stopped a screen share, or asked us for a full picture.
    Screen { leaf: u32, op: crate::screen::ScreenOp },
    /// A file that arrived in pieces was scanned, after it completed.
    TransferScanned { id: crate::transfer::TransferId, scan: crate::scan::ScanStatus },
}

/// When scanning is on and `ev` completed a file, scan it on a thread of its
/// own (a scan must not stop the host or the device) and report the result
/// as [`SpaceEvent::TransferScanned`]. A file sent whole is scanned on
/// arrival; this does the same for one sent in pieces.
pub fn scan_completed(ev: &TransferEvent, enabled: bool, scanner: Option<&Path>, tx: &Sender<SpaceEvent>) {
    let TransferEvent::Completed { id, path, .. } = ev else { return };
    if !enabled {
        return;
    }
    let (id, path, scanner, tx) = (*id, path.clone(), scanner.map(Path::to_path_buf), tx.clone());
    let _ = std::thread::Builder::new().name("scan-transfer".into()).spawn(move || {
        let scan = crate::scan::scan_file(scanner.as_deref(), &path);
        let _ = tx.try_send(SpaceEvent::TransferScanned { id, scan });
    });
}

pub fn emit(
    tx: &Sender<SpaceEvent>,
    event: TransferEvent,
    sender_leaf: u32,
    pseudonym: &str,
    fingerprint: &str,
) {
    let _ = tx.try_send(SpaceEvent::Transfer {
        event,
        sender_leaf,
        pseudonym: pseudonym.to_string(),
        fingerprint: fingerprint.to_string(),
    });
}

/// Start an outbound transfer: a random id and a random key for its pieces
/// (the key travels in the manifest). The caller pumps chunks afterwards.
pub fn offer_path(
    mgr: &mut TransferManager,
    path: &Path,
    name: &str,
    flags: u32,
) -> Result<Manifest> {
    let id = TransferId::new()?;
    let key = crate::identity::random_bytes::<16>()?;
    mgr.offer_path_with_id(id, path, name, flags, key, DEFAULT_CHUNK_SIZE)
}

pub fn offer_bytes(
    mgr: &mut TransferManager,
    name: &str,
    bytes: &[u8],
    flags: u32,
) -> Result<Manifest> {
    let id = TransferId::new()?;
    let key = crate::identity::random_bytes::<16>()?;
    let (man, _) = mgr.offer_bytes_with_id(id, name, bytes, flags, key, DEFAULT_CHUNK_SIZE)?;
    Ok(man)
}

/// Apply an inbound transfer payload. Returns the event to surface, if any.
pub fn handle_app(
    mgr: &mut TransferManager,
    own_leaf: u32,
    sender_leaf: u32,
    payload: &AppPayload,
) -> Result<Option<TransferEvent>> {
    match payload {
        AppPayload::Manifest(man) => {
            if sender_leaf == own_leaf && mgr.is_outbound(man.id) {
                return Ok(None);
            }
            Ok(Some(mgr.on_manifest(man.clone(), man.key, sender_leaf)?))
        }
        AppPayload::Chunk {
            id,
            index,
            ciphertext,
        } => {
            // Our own pieces, unless it is a file of ours we are getting back from the host.
            if sender_leaf == own_leaf && !mgr.is_inbound(*id) {
                return Ok(None);
            }
            mgr.on_chunk(*id, *index, ciphertext, sender_leaf)
        }
        AppPayload::TransferControl(ctl) => {
            let from = if sender_leaf == own_leaf { None } else { Some(sender_leaf) };
            mgr.on_control(ctl.clone(), from)
        }
        _ => Ok(None),
    }
}

/// Whether this device's own control stays on this device: pausing or
/// resuming a file coming in pauses only this device's copy (it asks for
/// what it missed when it resumes), never the file for everyone.
pub fn stays_local(mgr: &TransferManager, id: TransferId, kind: ControlKind) -> bool {
    matches!(kind, ControlKind::Pause | ControlKind::Resume) && mgr.is_inbound(id)
}

/// Stalled transfers coming in, as requests to send: each asks its sender
/// for its first missing piece again. Ones that stopped long ago are
/// dropped and reported as failed on `tx`.
pub fn stalled_requests(mgr: &mut TransferManager, tx: &Sender<SpaceEvent>) -> Vec<Vec<u8>> {
    let now = std::time::Instant::now();
    for (ev, sender_leaf) in mgr.evict_idle(now) {
        emit(tx, ev, sender_leaf, "", "");
    }
    mgr.requests_due(now)
        .iter()
        .map(protocol::encode_app_transfer_control)
        .collect()
}

/// Encode a local pause / resume / cancel and apply it to our manager.
pub fn local_control(
    mgr: &mut TransferManager,
    id: TransferId,
    kind: ControlKind,
) -> Result<(Vec<u8>, Option<TransferEvent>)> {
    let ctl = TransferControl { id, kind, index: 0 };
    let ev = mgr.on_control(ctl.clone(), None)?;
    Ok((protocol::encode_app_transfer_control(&ctl), ev))
}

/// A file going out that can no longer be read (moved, deleted or cut short since it was
/// offered): receivers are told it is cancelled, so they stop waiting for it, and this
/// device is told it failed and why.
pub fn unreadable_out(mgr: &mut TransferManager, id: TransferId, err: &crate::error::Error) -> (Option<Vec<u8>>, TransferEvent) {
    let payload = local_control(mgr, id, ControlKind::Cancel).ok().map(|(p, _)| p);
    (payload, TransferEvent::Failed { id, reason: format!("the file could not be read: {err}") })
}

/// Send up to `budget` pending outbound chunks. `send` is given the encoded
/// application payload and whether MLS state should be persisted this time.
pub fn pump(
    mgr: &mut TransferManager,
    budget: usize,
    mut send: impl FnMut(Vec<u8>, bool) -> Result<()>,
    ev: &Sender<SpaceEvent>,
    leaf: u32,
    pseudo: &str,
    fp: &str,
) -> Result<()> {
    let mut sent = 0usize;
    let ids = mgr.pending_out_ids();
    for id in ids {
        while sent < budget {
            match mgr.next_chunk_payload(id)? {
                Some(payload) => {
                    sent += 1;
                    let persist = sent == budget || mgr.pending_out_ids().is_empty();
                    send(payload, persist)?;
                    if let Some((n, total)) = mgr.outbound_progress(id) {
                        emit(
                            ev,
                            TransferEvent::ChunkSent {
                                id,
                                index: n.saturating_sub(1),
                                sent: n,
                                total,
                            },
                            leaf,
                            pseudo,
                            fp,
                        );
                    }
                }
                None => break,
            }
        }
    }
    Ok(())
}

/// The host's settings for members, with `routes`: how to reach the host now.
/// Only what members use ([`for_members`]), not the whole file.
pub fn policy_payload(settings: &HostSettings, routes: &str) -> Vec<u8> {
    protocol::encode_app_host_policy(&format!("{}{ROUTES_KEY}{routes}\n", for_members(settings).to_text()))
}

/// The host's settings as members get them: without where the host listens and
/// how it is reached (the routes say that), its logging, what its bots may
/// reach, or who is banned. Who is server-muted stays: those are members, each
/// mute is announced to everyone, and moderators' Mute and Unmute read it.
pub fn for_members(settings: &HostSettings) -> HostSettings {
    let mut s = settings.clone();
    s.bind.clear();
    s.advertise.clear();
    s.relay.clear();
    s.relay_here = false;
    s.open_router_port = false;
    s.log_connections = false;
    s.log_level.clear();
    s.bot_web_local = false;
    s.roles = roles_for_members(&s.roles);
    s
}

/// A space's roles as members get them: without the ban list, which names
/// people who are not members.
pub fn roles_for_members(roles: &crate::roles::RoleState) -> crate::roles::RoleState {
    let mut r = roles.clone();
    for fp in roles.banned() {
        r.unban(fp);
    }
    r
}

/// The line of a host policy that lists the host's routes, which members keep.
/// Not a setting: older devices skip it.
pub const ROUTES_KEY: &str = "routes=";

pub fn game_payload(index: &GameIndex) -> Vec<u8> {
    protocol::encode_app_game_index(&index.to_text())
}

pub fn parse_game_get(text: &str) -> Option<String> {
    let t = text.trim();
    t.strip_prefix("GET,")
        .or_else(|| t.strip_prefix("get,"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn game_get_payload(key: &str) -> Vec<u8> {
    protocol::encode_app_game_index(&format!("GET,{key}"))
}

/// A member's request for the space's theme package, by its SHA-256.
pub fn theme_get_payload(sha_hex: &str) -> Vec<u8> {
    protocol::encode_app_game_index(&format!("THEME,{sha_hex}"))
}

/// The SHA-256 a member asks for with [`theme_get_payload`].
pub fn parse_theme_get(text: &str) -> Option<String> {
    let sha = text.trim().strip_prefix("THEME,")?.trim();
    crate::theme_pkg::is_sha_hex(sha).then(|| sha.to_owned())
}

/// Where a host keeps the theme package it serves: `<host-space>/themes/<sha>.fstheme`, a
/// copy that never changes once written (a new version is a new file), so a package being
/// sent cannot change under a member's download.
pub fn host_theme_path(themes: &Path, sha_hex: &str) -> PathBuf {
    themes.join(format!("{sha_hex}.fstheme"))
}

/// Keeps `pkg` as the package this host serves, and forgets the ones it served before.
pub fn publish_theme(themes: &Path, pkg: &crate::theme_pkg::Package) -> Result<PathBuf> {
    std::fs::create_dir_all(themes).map_err(|e| crate::error::Error::storage(format!("themes: {e}")))?;
    let path = host_theme_path(themes, &pkg.sha_hex());
    if !path.is_file() {
        crate::storage::atomic_write(&path, &pkg.to_bytes()).map_err(|e| crate::error::Error::storage(format!("theme: {e}")))?;
    }
    if let Ok(rd) = std::fs::read_dir(themes) {
        for ent in rd.flatten() {
            if ent.path() != path && ent.path().extension().is_some_and(|e| e == "fstheme") {
                let _ = std::fs::remove_file(ent.path());
            }
        }
    }
    Ok(path)
}

/// The package to send for a request of `sha_hex`: only the one the policy announces, and
/// only while the file is still exactly that package.
pub fn resolve_theme_file(themes: &Path, policy: &HostSettings, sha_hex: &str) -> Option<PathBuf> {
    if policy.theme_sha256 != sha_hex || !policy.theme.starts_with("custom:") {
        return None;
    }
    let p = host_theme_path(themes, sha_hex);
    let meta = std::fs::metadata(&p).ok()?;
    if meta.len() != policy.theme_size || meta.len() > crate::theme_pkg::MAX_PACKAGE_BYTES {
        return None;
    }
    (crate::transfer::sha256_file(&p).ok().map(|h| crate::theme_pkg::hex(&h)).as_deref() == Some(sha_hex)).then_some(p)
}

pub fn resolve_game_file(root: &Path, index: &GameIndex, key: &str) -> Option<PathBuf> {
    let e = index.get(key)?;
    let p = crate::transfer::contained_join(root, &e.filename).ok()?;
    // Served only as published: a file changed since does not go out under
    // the published key, hash and version.
    if p.is_file() && game_file_hash(&p)? == e.sha256 {
        Some(p)
    } else {
        None
    }
}

/// A game file's hash, remembered by path, size and change time, so asking
/// for a file does not make the host read all of it every time.
fn game_file_hash(p: &Path) -> Option<[u8; 32]> {
    use std::sync::{Mutex, OnceLock};
    type Cache = std::collections::HashMap<PathBuf, (u64, std::time::SystemTime, [u8; 32])>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let meta = std::fs::metadata(p).ok()?;
    let stamp = (meta.len(), meta.modified().ok()?);
    let cache = CACHE.get_or_init(Default::default);
    if let Some(&(len, at, h)) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(p) {
        if (len, at) == stamp {
            return Some(h);
        }
    }
    let h = crate::transfer::sha256_file(p).ok()?;
    let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
    if c.len() >= crate::game::MAX_INDEX_ENTRIES {
        c.clear();
    }
    c.insert(p.to_path_buf(), (stamp.0, stamp.1, h));
    Some(h)
}

/// One message from a room's history.
#[derive(Clone, Debug)]
pub struct HistoryEntry {
    /// Its number in the room: ask for messages before the oldest one held
    /// to page further back.
    pub seq: u64,
    /// When the host stored it (seconds since 1970).
    pub at: u64,
    /// The member who sent it.
    pub author: u32,
    /// As a chat line, for text, stickers and cards.
    pub chat: Option<crate::host::ChatMessage>,
    /// The message itself (also edits, deletes and reactions, to fold in).
    pub payload: crate::protocol::AppPayload,
    /// A file as it stands on this device: here, on its way, or waiting to be accepted.
    pub file: Option<TransferEvent>,
}

/// Takes up the files among a page of `room`'s history: one already on this device is shown
/// from here, a picture (or whatever the person takes unasked) is fetched from the host, and
/// the rest waits to be accepted. Returns the ones already here, to be scanned as new ones are.
pub fn recall_files(mgr: &mut TransferManager, room: u32, items: &mut [HistoryEntry]) -> Vec<TransferEvent> {
    let mut here = Vec::new();
    for e in items {
        let AppPayload::Manifest(man) = &e.payload else { continue };
        // Game packs and themes have ways of their own.
        let its = if man.room_id == 0 { crate::rooms::GENERAL_TEXT_ROOM_ID } else { man.room_id };
        if its != room || man.flags & (crate::transfer::FLAG_GAME | crate::transfer::FLAG_THEME) != 0 {
            continue;
        }
        // shortcut: one that cannot be taken up now (too many coming in) is left out until the page is asked for again.
        let Ok(ev) = mgr.recall(man.clone(), e.author) else { continue };
        if matches!(ev, TransferEvent::Completed { .. }) {
            here.push(ev.clone());
        }
        e.file = Some(ev);
    }
    here
}

/// Show only room messages in a transcript. Edits and other events stay in the page
/// so they can be applied and so paging uses their sequence numbers too.
pub(crate) fn history_chat(base: crate::host::ChatMessage, payload: &AppPayload,
    sealed_id: Option<crate::bots::MessageId>) -> Option<crate::host::ChatMessage> {
    use crate::host::ChatMessage;
    use crate::bots::legacy_message_id;
    let author = base.sender_leaf;
    match payload {
        AppPayload::Text { text, room_id, ts } => Some(ChatMessage {
            ts: *ts,
            msg_id: sealed_id.unwrap_or_else(|| legacy_message_id(author, *ts, *room_id, text)),
            text: text.clone(),
            room_id: *room_id,
            ..base
        }),
        AppPayload::Sticker { ts, room_id, source } => {
            let glyph = crate::art::builtin().parse_sticker(source).ok()?;
            Some(ChatMessage {
                ts: *ts,
                msg_id: sealed_id.unwrap_or_else(|| legacy_message_id(author, *ts, *room_id, source)),
                text: format!(":{}:", glyph.name),
                room_id: *room_id,
                sticker: Some(source.clone()),
                ..base
            })
        }
        AppPayload::Bot(crate::bots::BotPayload::Rich(m)) => Some(ChatMessage {
            ts: m.ts,
            msg_id: m.id,
            text: m.text.clone(),
            room_id: m.room_id,
            rich: Some(Box::new(m.clone())),
            ..base
        }),
        _ => None,
    }
}

/// Fold each edit in a page of history into the message it changes: the host
/// sends a message and its newest edit, which it cannot read to merge. The
/// device checked each edit came from its message's author.
pub fn merge_edits(items: &mut [HistoryEntry]) {
    let edits: Vec<crate::bots::MessageEdit> = items
        .iter()
        .filter_map(|e| match &e.payload {
            AppPayload::Bot(crate::bots::BotPayload::Edit(x)) => Some(x.clone()),
            _ => None,
        })
        .collect();
    for e in edits {
        for c in items.iter_mut().filter_map(|it| it.chat.as_mut()).filter(|c| c.msg_id == e.id) {
            c.text = e.text.clone();
            if let Some(r) = c.rich.as_mut() {
                r.text = e.text.clone();
                r.cards = e.cards.clone();
                r.components = e.components.clone();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file deleted while it goes out stops for everyone instead of staying "sending".
    #[test]
    fn a_file_gone_while_sending_fails_once_and_tells_receivers() {
        let root = std::env::temp_dir().join(format!("fs-unreadable-{}-{}", std::process::id(), crate::frame::unix_millis()));
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("clip.bin");
        std::fs::write(&file, vec![7u8; 300_000]).unwrap();
        let mut mgr = TransferManager::new(root.join("t"), crate::transfer::DEFAULT_HOST_MAX_BYTES).unwrap();
        let man = mgr.offer_path(&file, "clip.bin", 0, [1; 16], 64 * 1024).unwrap();
        assert!(mgr.next_chunk_payload(man.id).unwrap().is_some());
        std::fs::remove_file(&file).unwrap();
        let err = mgr.next_chunk_payload(man.id).unwrap_err();
        let (cancel, ev) = unreadable_out(&mut mgr, man.id, &err);
        assert!(cancel.is_some(), "receivers are told");
        assert!(matches!(ev, TransferEvent::Failed { .. }));
        assert!(mgr.pending_out_ids().is_empty(), "it is not tried again");
        let _ = std::fs::remove_dir_all(root);
    }

    /// Members are told only what they use: not where the host listens, how it is
    /// reached besides the routes, or who is banned.
    #[test]
    fn members_get_only_the_policy_they_use() {
        let mut s = HostSettings {
            bind: "0.0.0.0:7777".into(),
            advertise: "198.51.100.77:7777".into(),
            relay: "secret-relay.example:7430".into(),
            relay_here: true,
            open_router_port: true,
            log_level: "debug-canary".into(),
            ..HostSettings::default()
        };
        s.roles.ban("BANNEDCANARY".into()).unwrap();
        s.roles.set_muted("MUTEDMEMBER".into(), true).unwrap();
        let payload = policy_payload(&s, "192.168.1.5:7420");
        let has = |needle: &str| payload.windows(needle.len()).any(|w| w == needle.as_bytes());
        for leak in ["0.0.0.0:7777", "198.51.100.77", "secret-relay", "debug-canary", "BANNEDCANARY", "relay_here=1", "open_router_port=1"] {
            assert!(!has(leak), "members were sent {leak}");
        }
        assert!(has("routes=192.168.1.5:7420"));
        // Muted members are members, and moderators' Mute and Unmute need it.
        assert!(has("MUTEDMEMBER"));
        let roles = roles_for_members(&s.roles);
        assert!(roles.banned().is_empty() && roles.is_muted("MUTEDMEMBER"));
        assert!(s.roles.is_banned("BANNEDCANARY"), "the host's own list is untouched");
    }
}

#[cfg(test)]
mod end_reason_tests {
    use super::EndReason;

    #[test]
    fn the_host_refuses_in_the_words_a_device_knows_as_final() {
        let host = include_str!("host.rs");
        for (words, end) in [(crate::protocol::BANNED, EndReason::Banned), (crate::protocol::NOT_A_MEMBER, EndReason::Removed)] {
            assert!(host.contains(&format!("Error::invite(\"{words}\")")), "host.rs no longer refuses with {words:?}");
            assert_eq!(EndReason::from_refusal(words), Some(end));
        }
        assert_eq!(EndReason::from_refusal("timed out"), None);
    }
}
