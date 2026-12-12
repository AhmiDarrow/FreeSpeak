//! Protocol 3 on a device (docs/design/protocol-3.md): one hub's room key
//! rings, sealing what this device sends and verifying and opening what it
//! receives. Used by every member's device (`client.rs`) and by the desktop
//! host's own member (`host.rs`); a headless host keeps none.
//!
//! The rings themselves are pure ([`crate::room_keys`]); this keeps them on
//! disk (sealed with the vault key), feeds them readers and key messages,
//! holds what cannot be opened yet, and checks what was opened the way the
//! host used to before it could no longer read it.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::bots::{BotPayload, MessageId};
use crate::error::{Error, Result};
use crate::protocol::{self, AppPayload};
use crate::room_keys::{Device, Opened, Out, ReaderInfo, RoomKeyHeader, RoomKeyMsg, RoomRing, Sender};
use crate::sealed::{self, Draft, Envelope, KeyId};

/// How long a send waits for the current key of a history-on room before
/// this device makes a new generation itself (with no link back).
const KEY_WAIT: Duration = Duration::from_secs(3);
/// How long a send waits for the room's readers before it is given up.
const READERS_WAIT: Duration = Duration::from_secs(10);
/// How often a loop ticks the keys when no message waits for one.
pub const KEY_TICK_EVERY: Duration = Duration::from_millis(50);
/// Envelopes held for a key, per room and in all.
const MAX_WAITING: usize = 256;
const MAX_WAITING_ALL: usize = 4096;
/// Room keys that came before their room's readers, in all.
const MAX_EARLY_KEYS: usize = 1024;
/// Rooms with something held for them (messages, keys, reader pages).
const MAX_ROOMS_HELD: usize = 256;
/// Readers of one room this device keeps while its pages arrive.
const MAX_READERS_KEPT: usize = 1 << 20;
/// The recipient list behind a new key is checked in rooms up to this size.
pub const CHECK_RECIPIENTS_UP_TO: usize = 2000;
/// How far an opened payload's own time may be from its envelope's.
const MAX_INNER_SKEW_MS: u64 = 10 * 60 * 1000;
/// Plaintext bot messages whose author is remembered, for their edits.
const MAX_PLAIN_AUTHORS: usize = 4096;
/// What the rings file starts with (inside its vault seal).
const KEYS_MAGIC: &[u8; 4] = b"RKS1";
/// How often the rings are written to disk at most.
const SAVE_EVERY: Duration = Duration::from_secs(2);

/// How a sender's key and rights are looked up while opening.
pub struct Lookup<'a> {
    /// The device key pinned for a member id.
    pub signing: &'a dyn Fn(u32) -> Option<Vec<u8>>,
    /// Whether a member may manage messages in a room (deletes by others).
    pub manages: &'a dyn Fn(u32, u32) -> bool,
    /// Whether a member is a bot.
    pub is_bot: &'a dyn Fn(u32) -> bool,
}

/// An envelope opened and checked: its inner payload, decoded.
#[derive(Clone, Debug)]
pub struct OpenedMsg {
    pub sender: u32,
    pub env: Envelope,
    pub inner: Vec<u8>,
}

/// What a send became.
pub enum Sent {
    /// Payloads to send now, in order (room keys first, the envelope last).
    Now(Vec<Vec<u8>>),
    /// Waiting a moment for the room's key or readers; it goes from
    /// [`Keys::tick`]. The message's id.
    Later(MessageId),
}

/// What [`Keys::tick`] and the key handlers give back.
#[derive(Default)]
pub struct Outcome {
    /// Payloads to send to the host.
    pub send: Vec<Vec<u8>>,
    /// Envelopes held for a key that now opened.
    pub opened: Vec<OpenedMsg>,
    /// Members a new key went to that this device does not see as readers.
    pub strangers: Vec<(u32, u32)>,
}

struct Waiting {
    sender: u32,
    env: Envelope,
    /// Live (a repeat is refused) or from history.
    live: bool,
}

struct Pending {
    until: Instant,
    room: u32,
    draft: Draft,
}

/// One hub's rings on this device.
pub struct Keys {
    dev: Arc<Device>,
    rings: HashMap<u32, RoomRing>,
    /// Saved ring states not yet opened in a ring.
    saved: HashMap<u32, Vec<u8>>,
    /// Rooms whose whole reader list has arrived, at this version.
    readers_version: HashMap<u32, u64>,
    /// A room's readers while its pages arrive.
    paging: HashMap<u32, Vec<ReaderInfo>>,
    early_keys: HashMap<u32, Vec<(u32, RoomKeyMsg)>>,
    waiting: HashMap<u32, VecDeque<Waiting>>,
    pending: Vec<Pending>,
    /// Rooms where a send already waited for the current key this session.
    waited: HashSet<u32>,
    /// The host said this device's mailbox was all sent (this session).
    drained: bool,
    /// Rooms whose current key the host says this device lacks: a reader
    /// was asked to give it, so a send waits a moment for it.
    expected: HashSet<u32>,
    history: HashMap<u32, bool>,
    plain_authors: HashMap<MessageId, u32>,
    plain_order: VecDeque<MessageId>,
    path: Option<PathBuf>,
    vault: Option<[u8; 16]>,
    dirty: bool,
    saved_at: Instant,
}

/// The `room_keys` messages a ring wants sent, as payloads.
fn payloads(room: u32, outs: Vec<Out>) -> Vec<Vec<u8>> {
    outs.into_iter()
        .map(|o| match o {
            Out::RoomKey(m) => protocol::encode_app_room_key(&m),
            Out::KeyAsk(k) => protocol::encode_app_key_ask(room, &k),
            Out::ChainGet(k) => protocol::encode_app_chain_get(room, &k),
        })
        .collect()
}

fn now_ms() -> u64 {
    crate::frame::unix_millis()
}

impl Keys {
    /// The rings of the hub in `dir`, for member `me`, signing with `identity`
    /// and opening with `boxk`. `path` keeps them (sealed with `vault`).
    pub fn new(space_id: Vec<u8>, me: u32, boxk: crate::seal::BoxKey, identity: Arc<crate::identity::DeviceIdentity>, path: Option<PathBuf>, vault: Option<[u8; 16]>) -> Self {
        let dev = Arc::new(Device { space_id, id: me, boxk, sign: Box::new(move |p: &[u8]| identity.sign(p)) });
        let mut k = Self {
            dev,
            rings: HashMap::new(),
            saved: HashMap::new(),
            readers_version: HashMap::new(),
            paging: HashMap::new(),
            early_keys: HashMap::new(),
            waiting: HashMap::new(),
            pending: Vec::new(),
            waited: HashSet::new(),
            drained: false,
            expected: HashSet::new(),
            history: HashMap::new(),
            plain_authors: HashMap::new(),
            plain_order: VecDeque::new(),
            path,
            vault,
            dirty: false,
            saved_at: Instant::now(),
        };
        k.load();
        k
    }

    /// The keys of a hub's data folder: its box key, the device identity and
    /// the rings file beside them.
    pub fn for_dir(dir: &crate::paths::DataDir, space_id: Vec<u8>, me: u32) -> Result<Self> {
        let identity = Arc::new(crate::identity::DeviceIdentity::load(&dir.identity())?);
        let (boxk, _) = crate::seal::BoxKey::load_or_create(&dir.box_key())?;
        let vault = std::fs::read(dir.identity()).ok().and_then(|b| crate::vault::key_from_identity_file(&b).ok());
        Ok(Self::new(space_id, me, boxk, identity, Some(dir.room_keys()), vault))
    }

    pub fn me(&self) -> u32 {
        self.dev.id
    }

    fn load(&mut self) {
        let (Some(path), Some(key)) = (&self.path, &self.vault) else { return };
        let Ok(blob) = std::fs::read(path) else { return };
        let Ok(plain) = crate::vault::open(key, crate::vault::PURPOSE_ROOM_KEYS, &blob) else {
            eprintln!("freespeak: the room keys file did not open; keys are asked for again");
            return;
        };
        // Each room: its id, its history setting (so a restart is no off-to-on
        // switch, which would start a generation with no link back), its state.
        let Some(body) = plain.strip_prefix(KEYS_MAGIC.as_slice()) else { return };
        let mut pos = 0usize;
        while pos + 9 <= body.len() {
            let room = u32::from_be_bytes(body[pos..pos + 4].try_into().unwrap_or_default());
            let history = body[pos + 4] != 0;
            let n = u32::from_be_bytes(body[pos + 5..pos + 9].try_into().unwrap_or_default()) as usize;
            pos += 9;
            let Some(state) = pos.checked_add(n).and_then(|end| body.get(pos..end)) else { break };
            self.saved.insert(room, state.to_vec());
            self.history.insert(room, history);
            pos += n;
        }
    }

    /// Write the rings now (`force`) or when due.
    pub fn save(&mut self, force: bool) {
        if !self.dirty || (!force && self.saved_at.elapsed() < SAVE_EVERY) {
            return;
        }
        let (Some(path), Some(key)) = (&self.path, &self.vault) else { return };
        let mut plain = KEYS_MAGIC.to_vec();
        let history = &self.history;
        let mut put = |room: u32, state: &[u8]| {
            plain.extend_from_slice(&room.to_be_bytes());
            plain.push(u8::from(history.get(&room).copied().unwrap_or(false)));
            plain.extend_from_slice(&(state.len() as u32).to_be_bytes());
            plain.extend_from_slice(state);
        };
        for (room, ring) in &self.rings {
            put(*room, &ring.save_state());
        }
        for (room, state) in self.saved.iter().filter(|(r, _)| !self.rings.contains_key(r)) {
            put(*room, state);
        }
        match crate::vault::seal(key, crate::vault::PURPOSE_ROOM_KEYS, &plain) {
            Ok(blob) => {
                if let Err(e) = crate::storage::atomic_write(path, &blob) {
                    eprintln!("freespeak: room keys could not be kept: {e}");
                }
            }
            Err(e) => eprintln!("freespeak: room keys could not be sealed: {e}"),
        }
        self.dirty = false;
        self.saved_at = Instant::now();
    }

    fn ring(&mut self, room: u32) -> &mut RoomRing {
        let history = self.history.get(&room).copied().unwrap_or(false);
        let (dev, saved) = (&self.dev, &mut self.saved);
        self.rings.entry(room).or_insert_with(|| {
            let mut r = RoomRing::new(dev.clone(), room, history);
            if let Some(state) = saved.remove(&room) {
                let _ = r.load_state(&state);
            }
            r
        })
    }

    /// A room's history setting, as the host's room list says.
    pub fn set_history(&mut self, room: u32, on: bool) {
        let before = self.history.insert(room, on);
        if before.is_some_and(|b| b != on) || (before.is_none() && self.rings.contains_key(&room)) {
            let since = now_ms();
            self.ring(room).set_history(on, since);
            self.dirty = true;
        }
    }

    pub fn set_moderator(&mut self, room: u32, on: bool) {
        self.ring(room).set_moderator(on);
    }

    /// Whether this device knows who reads `room`.
    pub fn knows_readers(&self, room: u32) -> bool {
        self.readers_version.contains_key(&room)
    }

    pub fn readers_version(&self, room: u32) -> Option<u64> {
        self.readers_version.get(&room).copied()
    }

    /// The room's readers as this device has them.
    pub fn readers(&self, room: u32) -> Vec<ReaderInfo> {
        self.rings.get(&room).map(|r| r.readers().values().cloned().collect()).unwrap_or_default()
    }

    /// Whether this device reads `room`.
    pub fn reads(&self, room: u32) -> bool {
        self.rings.get(&room).is_some_and(|r| r.readers().contains_key(&self.dev.id))
    }

    /// Members given a key here who this device does not see as readers.
    pub fn flagged(&self, room: u32) -> Vec<u32> {
        self.rings.get(&room).map(|r| r.flagged().iter().copied().collect()).unwrap_or_default()
    }

    /// A page of `room`'s readers (already checked against the pins). Returns
    /// where the next page starts, when there is one.
    pub fn on_readers_page(&mut self, room: u32, version: u64, page: Vec<ReaderInfo>, next: u32, who: &Lookup) -> (Option<u32>, Outcome) {
        if !self.paging.contains_key(&room) && self.paging.len() >= MAX_ROOMS_HELD {
            return (None, Outcome::default());
        }
        let held = self.paging.entry(room).or_default();
        // A list that never ends is not kept for ever.
        if held.len() >= MAX_READERS_KEPT {
            self.paging.remove(&room);
            return (None, Outcome::default());
        }
        held.extend(page);
        if next != 0 {
            return (Some(next), Outcome::default());
        }
        let all = self.paging.remove(&room).unwrap_or_default();
        (None, self.set_readers(room, version, all, who))
    }

    /// A change to a room's readers. False when this device must fetch the
    /// whole list again (it missed a version).
    pub fn on_readers_changed(&mut self, room: u32, version: u64, added: Vec<ReaderInfo>, removed: &[u32], who: &Lookup) -> (bool, Outcome) {
        match self.readers_version.get(&room) {
            Some(v) if v.checked_add(1) == Some(version) => {}
            Some(v) if *v >= version => return (true, Outcome::default()),
            _ => return (false, Outcome::default()),
        }
        let mut all: HashMap<u32, ReaderInfo> = self.readers(room).into_iter().map(|r| (r.id, r)).collect();
        for id in removed {
            all.remove(id);
        }
        for r in added {
            all.insert(r.id, r);
        }
        (true, self.set_readers(room, version, all.into_values().collect(), who))
    }

    fn set_readers(&mut self, room: u32, version: u64, readers: Vec<ReaderInfo>, who: &Lookup) -> Outcome {
        self.ring(room).set_readers(readers);
        self.readers_version.insert(room, version);
        self.dirty = true;
        let mut out = Outcome::default();
        // Keys that came before their readers.
        for (from, msg) in self.early_keys.remove(&room).unwrap_or_default() {
            let _ = self.take_room_key(&mut out, room, from, &msg);
        }
        out.opened = self.retry(room, who);
        out
    }

    /// Seal an FSCH payload this device sends, when it is one that is sealed.
    /// `None`: it goes as it is. `mentioned` lists the member ids a text names.
    /// A press on a card is sealed to the card's author: `card_box` gives
    /// their box key (none for a host bot, whose presses go in the clear).
    pub fn seal(&mut self, payload: &[u8], mentioned: &dyn Fn(&str) -> Vec<u32>, card_box: &dyn Fn(u32) -> Option<Vec<u8>>) -> Option<Result<Sent>> {
        let draft = match draft_of(payload, mentioned) {
            Some(Ok(d)) => d,
            Some(Err(e)) => return Some(Err(e)),
            None => return None,
        };
        let (room, draft) = match draft {
            Outgoing::Room(room, mut d) => {
                // Which message an edit, delete or reaction is about: its author too.
                if d.target != [0; 16] {
                    d.target_author = if d.kind == sealed::KIND_EDIT { self.dev.id } else { self.author_of(room, &d.target).unwrap_or(0) };
                }
                (room, d)
            }
            Outgoing::Callback { room, card } => {
                // A press on a sealed card: sealed to its author alone, or not
                // sent. Only a card that came in the clear (a bot's, whose words
                // the host has anyway) gets its press in the clear. Whose card
                // it is must be clear.
                let sealed_author = self.rings.get(&room).and_then(|r| r.author_of(&card));
                let author = match (sealed_author, self.plain_author(&card)) {
                    (Some(a), None) => a,
                    (None, Some(_)) => return None,
                    _ => return Some(Err(Error::protocol("it is not clear whose card that is"))),
                };
                let Some(to) = card_box(author) else {
                    return Some(Err(Error::protocol("this device has no key to seal that press to")));
                };
                let r = self.ring(room).send_callback(now_ms(), (card, author), &to, payload).map(|env| Sent::Now(vec![env.encode()]));
                self.dirty = true;
                return Some(r);
            }
        };
        Some(self.seal_draft(room, draft))
    }

    fn seal_draft(&mut self, room: u32, mut draft: Draft) -> Result<Sent> {
        if draft.msg_id == [0; 16] {
            draft.msg_id = crate::bots::new_id()?;
        }
        let need_readers = !self.knows_readers(room);
        // Risk of a new generation with no link back: before making one, wait a
        // moment for the mailbox and for a key the host said is coming.
        let need_key = self.key_due(room) && !self.ring(room).has_key() && !self.waited.contains(&room);
        if need_readers || need_key {
            if need_key && !need_readers {
                self.waited.insert(room);
            }
            if self.pending.len() >= 256 {
                return Err(Error::protocol("too many messages are waiting for a room key"));
            }
            let wait = if need_readers { READERS_WAIT } else { KEY_WAIT };
            let id = draft.msg_id;
            self.pending.push(Pending { until: Instant::now() + wait, room, draft });
            return Ok(Sent::Later(id));
        }
        let me = self.dev.id;
        let ring = self.ring(room);
        if !ring.readers().contains_key(&me) {
            return Err(Error::protocol("this device does not read that room"));
        }
        let (outs, env) = ring.send(now_ms(), &draft)?;
        self.dirty = true;
        let mut p = payloads(room, outs);
        p.push(env.encode());
        Ok(Sent::Now(p))
    }

    /// Verify and open a live envelope from `sender`. `Ok(None)`: held until
    /// its key (or its sender's key) arrives, and asked for.
    pub fn open_live(&mut self, sender: u32, env: Envelope, who: &Lookup) -> Result<Option<OpenedMsg>> {
        self.open(sender, env, true, who)
    }

    /// Open an envelope from history: a message seen live is no repeat here.
    pub fn open_history(&mut self, sender: u32, env: Envelope, who: &Lookup) -> Result<Option<OpenedMsg>> {
        self.open(sender, env, false, who)
    }

    fn open(&mut self, sender: u32, env: Envelope, live: bool, who: &Lookup) -> Result<Option<OpenedMsg>> {
        let room = env.room;
        // A live message is taken only from a reader: until the room's readers
        // are known, it waits.
        // No ring for a room this device does not know: a host could name any.
        let known = self.history.contains_key(&room) || self.rings.contains_key(&room);
        let Some(signing) = (who.signing)(sender).filter(|_| known && (!live || self.knows_readers(room))) else {
            self.hold(Waiting { sender, env, live });
            return Ok(None);
        };
        let s = Sender { id: sender, signing: &signing, manage_messages: (who.manages)(sender, room) };
        let ring = self.ring(room);
        let opened = if live { ring.open(&s, &env)? } else { ring.open_history(&s, &env)? };
        self.dirty = true;
        match opened {
            Opened::Plain(inner) => {
                check_inner(&env, &inner, (who.is_bot)(sender))?;
                // A message is (author, id): shown only when its id is one
                // author's alone, and changed only by what names that author.
                let clear = match env.kind {
                    sealed::KIND_POST | sealed::KIND_FILE => {
                        self.author_of(room, &env.msg_id) == Some(sender) && self.plain_author(&env.msg_id).is_none_or(|a| a == sender)
                    }
                    sealed::KIND_EDIT | sealed::KIND_DELETE | sealed::KIND_REACTION => self.author_of(room, &env.target) == Some(env.target_author),
                    _ => true,
                };
                if !clear {
                    return Err(Error::protocol("a message whose author is not clear"));
                }
                Ok(Some(OpenedMsg { sender, env, inner }))
            }
            Opened::NeedKey(_) => {
                self.hold(Waiting { sender, env, live });
                Ok(None)
            }
        }
    }

    fn hold(&mut self, w: Waiting) {
        let room = w.env.room;
        // Rooms this device does not know are not held for (a host could make up many).
        if !self.history.contains_key(&room) && !self.waiting.contains_key(&room) && self.waiting.len() >= MAX_ROOMS_HELD {
            return;
        }
        if self.waiting.get(&room).is_some_and(|q| q.iter().any(|x| x.sender == w.sender && x.env.msg_id == w.env.msg_id)) {
            return;
        }
        // Full: the oldest of the room that holds most goes, whichever room it is.
        let total: usize = self.waiting.values().map(VecDeque::len).sum();
        if total >= MAX_WAITING_ALL {
            if let Some(q) = self.waiting.values_mut().max_by_key(|q| q.len()) {
                q.pop_front();
            }
        }
        let q = self.waiting.entry(room).or_default();
        if q.len() >= MAX_WAITING {
            q.pop_front();
        }
        q.push_back(w);
    }

    /// Messages held for a key, in all rooms.
    pub fn held_count(&self) -> usize {
        self.waiting.values().map(VecDeque::len).sum()
    }

    /// Ids of messages held for a key in `room`.
    pub fn waiting_ids(&self, room: u32) -> Vec<MessageId> {
        self.waiting.get(&room).map(|q| q.iter().map(|w| w.env.msg_id).collect()).unwrap_or_default()
    }

    /// Try the envelopes held in `room` again.
    fn retry(&mut self, room: u32, who: &Lookup) -> Vec<OpenedMsg> {
        let held: Vec<Waiting> = self.waiting.remove(&room).map(Vec::from).unwrap_or_default();
        let mut out = Vec::new();
        for w in held {
            if let Ok(Some(m)) = self.open(w.sender, w.env, w.live, who) {
                out.push(m);
            }
        }
        out
    }

    /// Try everything held again (a roster change brought senders' keys).
    pub fn retry_all(&mut self, who: &Lookup) -> Vec<OpenedMsg> {
        let rooms: Vec<u32> = self.waiting.keys().copied().collect();
        rooms.into_iter().flat_map(|r| self.retry(r, who)).collect()
    }

    fn take_room_key(&mut self, out: &mut Outcome, room: u32, from: u32, msg: &RoomKeyMsg) -> Result<()> {
        let ring = self.ring(room);
        ring.on_room_key(now_ms(), from, msg)?;
        // A new generation's whole recipient list is in it when it fits one
        // message: checked against the signed hash in rooms of a size where
        // that is cheap.
        let h = &msg.header;
        let readers = ring.readers().len();
        if h.kind == crate::room_keys::KIND_GENERATION && msg.copies.len() < crate::room_keys::MAX_COPIES && readers <= CHECK_RECIPIENTS_UP_TO {
            let ids: Vec<u32> = msg.copies.iter().map(|(m, _)| *m).chain([from]).collect();
            if let Ok(bad) = ring.check_recipients(&h.key_id, &ids) {
                out.strangers.extend(bad.into_iter().map(|m| (room, m)));
            }
        }
        if self.rings.get(&room).is_some_and(RoomRing::has_key) {
            self.expected.remove(&room);
        }
        self.dirty = true;
        Ok(())
    }

    /// A `RoomKey` from `from`, as the host relayed it.
    pub fn on_room_key(&mut self, from: u32, msg: RoomKeyMsg, who: &Lookup) -> Outcome {
        let room = msg.header.room;
        let mut out = Outcome::default();
        if !self.knows_readers(room) {
            let all: usize = self.early_keys.values().map(Vec::len).sum();
            if all < MAX_EARLY_KEYS && (self.early_keys.contains_key(&room) || self.early_keys.len() < MAX_ROOMS_HELD) {
                self.early_keys.entry(room).or_default().push((from, msg));
            }
            return out;
        }
        if self.take_room_key(&mut out, room, from, &msg).is_ok() {
            out.opened = self.retry(room, who);
        }
        out
    }

    pub fn on_key_ask(&mut self, from: u32, room: u32, kid: &KeyId) -> Vec<Vec<u8>> {
        if !self.knows_readers(room) {
            return Vec::new();
        }
        let outs = self.ring(room).on_key_ask(now_ms(), from, kid).unwrap_or_default();
        self.dirty |= !outs.is_empty();
        payloads(room, outs)
    }

    pub fn on_key_needed(&mut self, room: u32, members: &[u32]) -> Vec<Vec<u8>> {
        if !self.knows_readers(room) {
            return Vec::new();
        }
        let outs = self.ring(room).on_key_needed(now_ms(), members).unwrap_or_default();
        self.dirty |= !outs.is_empty();
        payloads(room, outs)
    }

    pub fn on_chain(&mut self, room: u32, headers: &[RoomKeyHeader], who: &Lookup) -> Vec<OpenedMsg> {
        if self.ring(room).on_chain(headers) == 0 {
            return Vec::new();
        }
        self.dirty = true;
        self.retry(room, who)
    }

    /// Messages wait for a key or for who reads their node: [`Self::tick`] is due soon.
    pub fn waiting(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Ask again for missing keys, rotate as a moderator, and send what was
    /// waiting for a key or for readers.
    pub fn tick(&mut self, who: &Lookup) -> Outcome {
        let now = now_ms();
        let mut out = Outcome::default();
        let rooms: Vec<u32> = self.rings.keys().copied().collect();
        for room in rooms {
            if !self.knows_readers(room) {
                continue;
            }
            let outs = self.ring(room).tick(now).unwrap_or_default();
            if outs.iter().any(|o| matches!(o, Out::RoomKey(_))) {
                self.dirty = true;
            }
            out.send.extend(payloads(room, outs));
        }
        let due: Vec<Pending> = {
            let at = Instant::now();
            let (go, keep): (Vec<Pending>, Vec<Pending>) = std::mem::take(&mut self.pending).into_iter().partition(|p| {
                let known = self.readers_version.contains_key(&p.room);
                let keyed = self.rings.get(&p.room).is_some_and(RoomRing::has_key);
                at >= p.until || (known && (keyed || !(!self.drained || self.expected.contains(&p.room))))
            });
            self.pending = keep;
            go
        };
        for p in due {
            if !self.knows_readers(p.room) {
                eprintln!("freespeak: a message to node {} was dropped: who reads it never arrived", p.room);
                continue;
            }
            self.waited.insert(p.room);
            match self.seal_draft(p.room, p.draft) {
                Ok(Sent::Now(ps)) => out.send.extend(ps),
                Ok(Sent::Later(_)) => {}
                Err(e) => eprintln!("freespeak: a message to node {} was not sent: {e}", p.room),
            }
        }
        let _ = who;
        self.save(false);
        out
    }

    /// Whether a key for `room` may still come: the mailbox is not all in,
    /// or the host said one is on its way.
    fn key_due(&self, room: u32) -> bool {
        !self.drained || self.expected.contains(&room)
    }

    /// The host's word that this device's mailbox was all sent
    /// (`KeyNeeded` for room 0) or, for a room, that a reader was asked to
    /// give it the key it lacks.
    pub fn on_mailbox_note(&mut self, room: u32) {
        if room == 0 {
            self.drained = true;
        } else {
            self.expected.insert(room);
        }
    }

    /// A new session: the mailbox is asked for again.
    pub fn mailbox_asked(&mut self) {
        self.drained = false;
        self.expected.clear();
    }

    /// Whether this device ever held a key for `room` (this session or kept).
    pub fn held_key(&self, room: u32) -> bool {
        self.rings.get(&room).is_some_and(RoomRing::has_key) || self.saved.contains_key(&room)
    }

    /// Whether messages are waiting to be sent.
    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// A bot's plaintext post, remembered so only it edits it.
    pub fn note_plain_author(&mut self, room: u32, id: MessageId, author: u32) -> bool {
        // An id a sealed message already has is not taken by a plaintext one.
        if self.rings.get(&room).is_some_and(|r| r.author_of(&id).is_some()) {
            return false;
        }
        match self.plain_authors.get(&id) {
            Some(a) => *a == author,
            None => {
                if self.plain_order.len() >= MAX_PLAIN_AUTHORS {
                    if let Some(old) = self.plain_order.pop_front() {
                        self.plain_authors.remove(&old);
                    }
                }
                self.plain_authors.insert(id, author);
                self.plain_order.push_back(id);
                true
            }
        }
    }

    pub fn plain_author(&self, id: &MessageId) -> Option<u32> {
        self.plain_authors.get(id).copied()
    }

    /// Who wrote `id`, sealed or plain, as this device knows.
    pub fn author_of(&self, room: u32, id: &MessageId) -> Option<u32> {
        self.rings.get(&room).and_then(|r| r.author_of(id)).or_else(|| self.plain_author(id))
    }
}

/// What an FSCH payload becomes when sealed.
enum Outgoing {
    Room(u32, Draft),
    /// A press on card `card` in `room`: sealed to its author.
    Callback { room: u32, card: MessageId },
}

/// The ids a post's header names, and its "everyone" flag.
fn mention_draft(text: &str, all: bool, mentioned: &dyn Fn(&str) -> Vec<u32>) -> (Vec<u32>, bool) {
    let m = crate::bots::parse_mentions(text);
    let mut ids = mentioned(text);
    ids.sort_unstable();
    ids.dedup();
    ids.truncate(sealed::MAX_MENTIONS);
    (ids, m.everyone || all)
}

/// The draft an FSCH payload is sealed as, or `None` for what stays in the
/// clear (names, avatars, voice keys, transfer pieces, slash commands, game
/// packs and themes, and everything the host writes).
fn draft_of(payload: &[u8], mentioned: &dyn Fn(&str) -> Vec<u32>) -> Option<Result<Outgoing>> {
    use sealed::{KIND_DELETE, KIND_EDIT, KIND_FILE, KIND_POST, KIND_REACTION};
    let post = |room: u32, kind: u8, target: MessageId, text: &str, all: bool, msg_id: MessageId| {
        let (mentions, everyone) = if kind == KIND_POST { mention_draft(text, all, mentioned) } else { (Vec::new(), false) };
        Outgoing::Room(room, Draft { kind, msg_id, target, target_author: 0, mentions, everyone, file_hint: None, inner: payload.to_vec() })
    };
    let d = match protocol::decode_app_payload(payload) {
        Ok(AppPayload::Text { text, room_id, .. }) => post(room_id, KIND_POST, [0; 16], &text, false, [0; 16]),
        Ok(AppPayload::Sticker { room_id, .. }) | Ok(AppPayload::File { room_id, .. }) | Ok(AppPayload::LinkPreview { room_id, .. }) => {
            post(room_id, KIND_POST, [0; 16], "", false, [0; 16])
        }
        Ok(AppPayload::Manifest(m)) if m.flags & (crate::transfer::FLAG_GAME | crate::transfer::FLAG_THEME) == 0 => Outgoing::Room(
            m.room_id,
            Draft { kind: KIND_FILE, file_hint: Some(m.hint()), inner: payload.to_vec(), ..Draft::default() },
        ),
        Ok(AppPayload::Bot(b)) => match b {
            BotPayload::Rich(m) if m.room_id != 0 => post(m.room_id, KIND_POST, [0; 16], &m.text, m.mention_all, m.id),
            BotPayload::Edit(e) => post(e.room_id, KIND_EDIT, e.id, "", false, [0; 16]),
            BotPayload::Delete(d) => post(d.room_id, KIND_DELETE, d.id, "", false, [0; 16]),
            BotPayload::Reaction(r) => post(r.room_id, KIND_REACTION, r.message_id, "", false, [0; 16]),
            BotPayload::Callback(c) => Outgoing::Callback { room: c.room_id, card: c.message_id? },
            _ => return None,
        },
        Ok(_) => return None,
        Err(e) => return Some(Err(e)),
    };
    if let Outgoing::Room(_, d) = &d {
        if d.inner.len() > sealed::MAX_INNER {
            return Some(Err(Error::protocol("a message this large goes as a file")));
        }
    }
    Some(Ok(d))
}

/// Whether a payload is one that is sealed, so arriving in the clear it is
/// taken only from a bot that signed it (or, for a game pack or theme, from
/// its signed publisher).
pub fn sealed_kind(payload: &[u8]) -> bool {
    match payload.get(4).copied() {
        Some(protocol::APP_TEXT | protocol::APP_FILE | protocol::APP_LINK_PREVIEW | protocol::APP_STICKER | protocol::APP_TRANSFER_MANIFEST) => true,
        Some(protocol::APP_BOT) => matches!(
            protocol::decode_app_payload(payload),
            Ok(AppPayload::Bot(BotPayload::Rich(_) | BotPayload::Edit(_) | BotPayload::Delete(_) | BotPayload::Reaction(_)))
        ),
        _ => false,
    }
}

/// Whether a payload this device sends goes sealed when it can be: what
/// [`sealed_kind`] names, and a press on a card (sealed to its author).
pub fn sealable(payload: &[u8]) -> bool {
    sealed_kind(payload)
        || (payload.get(4) == Some(&protocol::APP_BOT)
            && matches!(protocol::decode_app_payload(payload), Ok(AppPayload::Bot(BotPayload::Callback(c))) if c.message_id.is_some()))
}

/// The text of an opened payload, for its mentions.
pub fn inner_text(p: &AppPayload) -> &str {
    match p {
        AppPayload::Text { text, .. } => text,
        AppPayload::Bot(BotPayload::Rich(m)) => &m.text,
        _ => "",
    }
}

/// The room a chat payload names.
pub fn payload_room(payload: &[u8]) -> Option<u32> {
    inner_room(&protocol::decode_app_payload(payload).ok()?)
}

/// The room an opened payload names.
fn inner_room(p: &AppPayload) -> Option<u32> {
    match p {
        AppPayload::Text { room_id, .. }
        | AppPayload::Sticker { room_id, .. }
        | AppPayload::File { room_id, .. }
        | AppPayload::LinkPreview { room_id, .. } => Some(*room_id),
        AppPayload::Manifest(m) => Some(m.room_id),
        AppPayload::Bot(b) => crate::bots::payload_room(b),
        _ => None,
    }
}

/// The checks the host made before it could no longer read messages, made
/// by the receiver on what it opened: the inner payload is in the envelope's
/// room, of a type its kind allows, about the message its target names, of
/// about the same time; a sticker parses within the bounds every device
/// uses; an edit keeps to the card limits; a file matches its hint and is no
/// program when a bot sends it.
pub fn check_inner(env: &Envelope, inner: &[u8], from_bot: bool) -> Result<AppPayload> {
    use sealed::{KIND_CALLBACK, KIND_DELETE, KIND_EDIT, KIND_FILE, KIND_POST, KIND_REACTION};
    if env.kind == KIND_DELETE && inner.is_empty() {
        return Ok(AppPayload::Bot(BotPayload::Delete(crate::bots::MessageDelete { id: env.target, room_id: env.room })));
    }
    let bad = |why: &str| Err(Error::protocol(format!("a sealed message was refused: {why}")));
    let p = protocol::decode_app_payload(inner)?;
    if inner_room(&p) != Some(env.room) {
        return bad("its inside names another room");
    }
    let ts = inner.get(5..13).map(|b| u64::from_be_bytes(b.try_into().unwrap_or_default())).unwrap_or(0);
    if ts.abs_diff(env.ts_ms) > MAX_INNER_SKEW_MS {
        return bad("its inside is from another time");
    }
    let fits = match (&p, env.kind) {
        (AppPayload::Text { .. } | AppPayload::File { .. } | AppPayload::LinkPreview { .. } | AppPayload::Sticker { .. }, KIND_POST) => true,
        (AppPayload::Bot(BotPayload::Rich(m)), KIND_POST) => m.id == env.msg_id && crate::bots::validate_rich(m).is_ok(),
        (AppPayload::Bot(BotPayload::Edit(e)), KIND_EDIT) => e.id == env.target && crate::bots::validate_edit(e).is_ok(),
        (AppPayload::Bot(BotPayload::Delete(d)), KIND_DELETE) => d.id == env.target,
        (AppPayload::Bot(BotPayload::Reaction(r)), KIND_REACTION) => r.message_id == env.target,
        (AppPayload::Bot(BotPayload::Callback(_)), KIND_CALLBACK) => true,
        (AppPayload::Manifest(m), KIND_FILE) => env.file_hint == Some(m.hint()),
        _ => false,
    };
    if !fits {
        return bad("its inside does not fit its kind");
    }
    match &p {
        AppPayload::Sticker { source, .. } if crate::art::builtin().parse_sticker(source).is_err() => return bad("a sticker that does not parse"),
        AppPayload::File { name, .. } if from_bot && crate::link_safety::is_executable_name(name) => return bad("a bot may not send a program"),
        AppPayload::Manifest(m) if from_bot && crate::link_safety::is_executable_name(&m.name) => return bad("a bot may not offer a program"),
        _ => {}
    }
    Ok(p)
}

/// Whether mentions `m` name the member with this fingerprint and name.
pub fn mentions_member(m: &crate::bots::Mentions, fingerprint: &str, name: &str) -> bool {
    let squashed: String = name.chars().filter(|c| !c.is_whitespace()).collect();
    let first = name.split_whitespace().next().unwrap_or("");
    m.everyone
        || m.fingerprints.iter().any(|f| f == fingerprint)
        || m.names.iter().any(|n| n.eq_ignore_ascii_case(&squashed) || n.eq_ignore_ascii_case(first))
}

/// Whether an opened message mentions this member: its header says so (by
/// id, or "everyone" from someone who is not a bot) and its text agrees.
pub fn mentions_me(env: &Envelope, me: u32, from_bot: bool, text: &str, fingerprint: &str, name: &str) -> bool {
    let flagged = env.mentions.contains(&me) || (env.everyone && !from_bot);
    let mut m = crate::bots::parse_mentions(text);
    if from_bot {
        m.everyone = false;
    }
    flagged && mentions_member(&m, fingerprint, name)
}

/// The member ids a text names, among `members` (id, fingerprint, name).
pub fn mentioned_ids<'a>(text: &str, members: impl Iterator<Item = (u32, &'a str, &'a str)>) -> Vec<u32> {
    let m = crate::bots::parse_mentions(text);
    if m.fingerprints.is_empty() && m.names.is_empty() {
        return Vec::new();
    }
    let named = crate::bots::Mentions { everyone: false, ..m };
    members.filter(|(_, fp, name)| mentions_member(&named, fp, name)).map(|(id, _, _)| id).take(sealed::MAX_MENTIONS).collect()
}

/// A room's readers from the host's page: each entry's key is the pinned
/// one (`KeyPins::check` ran first); one whose key the host tried to change
/// is listed but never sealed to. Who is the host and who is a bot comes
/// from this device's own roster, not from the page: a host cannot list
/// itself as anyone else, nor a bot as a person (who would be given roots).
pub fn readers_from(entries: &[crate::members::RosterEntry], book: &crate::members::MemberBook) -> Vec<ReaderInfo> {
    entries
        .iter()
        .filter(|e| !e.gone)
        .map(|e| ReaderInfo {
            id: e.id,
            signing: e.public_key.clone(),
            box_public: if book.key_changed(e.id) { Vec::new() } else { e.box_key.as_ref().map(|k| k.public.clone()).unwrap_or_default() },
            host: book.host_id() == Some(e.id),
            bot: e.bot || book.get(e.id).is_some_and(|m| m.is_bot),
        })
        .collect()
}

/// The message id a send returned: an envelope's, or (for a send that
/// waits a moment for its room's key) the id it will go out with.
pub fn sent_msg_id(frame: &crate::frame::WireFrame) -> Option<MessageId> {
    if let Ok(env) = Envelope::decode(&frame.payload) {
        return Some(env.msg_id);
    }
    frame.payload.get(..16).filter(|_| frame.payload.len() == 16).and_then(|b| b.try_into().ok())
}

/// Readers by id, for tests and the room's info.
pub fn reader_ids(readers: &[ReaderInfo]) -> BTreeSet<u32> {
    readers.iter().map(|r| r.id).collect()
}

/// The newest signed time of each member's name and avatar this device (or
/// the host) took, kept on disk: an older signed one played back is refused,
/// so the host cannot put back a name someone changed.
#[derive(Default)]
pub struct ProfileClock {
    times: HashMap<(u32, u8), u64>,
    path: Option<PathBuf>,
    /// Changed since last written, by [`Self::note_later`].
    dirty: bool,
}

impl ProfileClock {
    pub fn load(path: PathBuf) -> Self {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let times = text
            .lines()
            .filter_map(|l| {
                let mut w = l.split_whitespace().map(|x| x.parse::<u64>().ok());
                let (id, typ, ts) = (w.next()??, w.next()??, w.next()??);
                Some(((u32::try_from(id).ok()?, u8::try_from(typ).ok()?), ts))
            })
            .collect();
        Self { times, path: Some(path), dirty: false }
    }

    /// Whether a name or avatar (`typ`) signed at `ts` is newer than the last one taken.
    pub fn newer(&self, id: u32, typ: u8, ts: u64) -> bool {
        self.times.get(&(id, typ)).is_none_or(|t| ts > *t)
    }

    pub fn note(&mut self, id: u32, typ: u8, ts: u64) {
        self.note_later(id, typ, ts);
        self.save();
    }

    /// [`Self::note`], written by the next [`Self::save`].
    pub fn note_later(&mut self, id: u32, typ: u8, ts: u64) {
        if self.newer(id, typ, ts) {
            self.times.insert((id, typ), ts);
            self.dirty = true;
        }
    }

    /// Write what changed since the last write.
    pub fn save(&mut self) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        if let Some(p) = &self.path {
            let text: String = self.times.iter().map(|((id, typ), ts)| format!("{id} {typ} {ts}\n")).collect();
            let _ = crate::storage::atomic_write(p, text.as_bytes());
        }
    }

    /// Times kept, counting name and picture apart.
    pub fn len(&self) -> usize {
        self.times.len()
    }

    pub fn is_empty(&self) -> bool {
        self.times.is_empty()
    }

    /// Whether anything is kept for member `id`.
    pub fn knows(&self, id: u32) -> bool {
        self.times.contains_key(&(id, crate::protocol::APP_AVATAR)) || self.times.contains_key(&(id, crate::protocol::APP_DISPLAY_NAME))
    }

    /// Keep only the members `keep` takes.
    pub fn retain(&mut self, keep: impl Fn(u32) -> bool) {
        let before = self.times.len();
        self.times.retain(|(id, _), _| keep(*id));
        self.dirty |= self.times.len() != before;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sealed::{FileHint, KIND_EDIT, KIND_FILE, KIND_POST, KIND_REACTION};

    fn sealed(kind: u8, target: MessageId, msg_id: MessageId, inner: Vec<u8>, hint: Option<FileHint>) -> Envelope {
        let id = crate::identity::DeviceIdentity::generate(false, "a").unwrap();
        let d = Draft { kind, msg_id, target, file_hint: hint, inner, ..Draft::default() };
        Envelope::seal_with_lane(b"hub", 1, 3, now_ms(), 1, [7; 16], &[9; 32], &d, &|p| id.sign(p)).unwrap()
    }

    fn manifest(name: &str) -> crate::transfer::Manifest {
        crate::transfer::Manifest {
            id: crate::transfer::TransferId([5; 16]),
            name: name.into(),
            mime: "text/plain".into(),
            total_len: 10,
            chunk_size: 64 * 1024,
            chunk_count: 1,
            sha256: [1; 32],
            flags: 0,
            room_id: 3,
            key: [2; 16],
        }
    }

    #[test]
    fn what_was_opened_must_fit_its_envelope() {
        let text = protocol::encode_app_text_in("hi", 3);
        assert!(check_inner(&sealed(KIND_POST, [0; 16], [0; 16], text.clone(), None), &text, false).is_ok());
        // Another room inside than outside.
        let other = protocol::encode_app_text_in("hi", 4);
        assert!(check_inner(&sealed(KIND_POST, [0; 16], [0; 16], other.clone(), None), &other, false).is_err());
        // A text where an edit or a reaction belongs.
        assert!(check_inner(&sealed(KIND_EDIT, [1; 16], [0; 16], text.clone(), None), &text, false).is_err());
        assert!(check_inner(&sealed(KIND_REACTION, [1; 16], [0; 16], text.clone(), None), &text, false).is_err());
        // From another time than its envelope says.
        let old = protocol::encode_app_text_at("hi", 3, now_ms() - 3_600_000);
        assert!(check_inner(&sealed(KIND_POST, [0; 16], [0; 16], old.clone(), None), &old, false).is_err());
        // A card under another id than its envelope's.
        let card = crate::bots::RichMessage::new(3, "card").unwrap();
        let p = protocol::encode_app_bot(&BotPayload::Rich(card.clone())).unwrap();
        assert!(check_inner(&sealed(KIND_POST, [0; 16], card.id, p.clone(), None), &p, false).is_ok());
        assert!(check_inner(&sealed(KIND_POST, [0; 16], [8; 16], p.clone(), None), &p, false).is_err());
        // An edit of another message than its envelope names, or past the card limits.
        let edit = crate::bots::MessageEdit { id: [6; 16], room_id: 3, text: "x".into(), cards: vec![], components: vec![] };
        let p = protocol::encode_app_bot(&BotPayload::Edit(edit.clone())).unwrap();
        assert!(check_inner(&sealed(KIND_EDIT, [6; 16], [0; 16], p.clone(), None), &p, false).is_ok());
        assert!(check_inner(&sealed(KIND_EDIT, [7; 16], [0; 16], p.clone(), None), &p, false).is_err());
        // An edit past the card limits does not even decode; check_inner's own check is the second wall.
        let long = crate::bots::MessageEdit { text: "x".repeat(crate::bots::MAX_RICH_TEXT + 1), ..edit };
        assert!(crate::bots::validate_edit(&long).is_err());
        // A sticker that does not parse.
        let mut bad = b"FSCH".to_vec();
        bad.push(protocol::APP_STICKER);
        bad.extend_from_slice(&now_ms().to_be_bytes());
        bad.extend_from_slice(&3u32.to_be_bytes());
        bad.extend_from_slice(&5u32.to_be_bytes());
        bad.extend_from_slice(b"junk!");
        assert!(check_inner(&sealed(KIND_POST, [0; 16], [0; 16], bad.clone(), None), &bad, false).is_err());
    }

    #[test]
    fn a_file_must_match_its_hint_and_a_bot_sends_no_program() {
        let m = manifest("notes.txt");
        let p = protocol::encode_app_manifest(&m).unwrap();
        assert!(check_inner(&sealed(KIND_FILE, [0; 16], [0; 16], p.clone(), Some(m.hint())), &p, false).is_ok());
        // A hint that says another size, another id, or a picture it is not.
        for hint in [FileHint { total_len: 11, ..m.hint() }, FileHint { transfer_id: [6; 16], ..m.hint() }, FileHint { flags: crate::transfer::FLAG_IMAGE, ..m.hint() }] {
            assert!(check_inner(&sealed(KIND_FILE, [0; 16], [0; 16], p.clone(), Some(hint)), &p, false).is_err(), "{hint:?}");
        }
        // A program, from a bot: refused by the receivers (the host cannot see the name).
        let exe = manifest("setup.exe");
        let p = protocol::encode_app_manifest(&exe).unwrap();
        assert!(check_inner(&sealed(KIND_FILE, [0; 16], [0; 16], p.clone(), Some(exe.hint())), &p, true).is_err());
        assert!(check_inner(&sealed(KIND_FILE, [0; 16], [0; 16], p.clone(), Some(exe.hint())), &p, false).is_ok(), "a person may send one");
        let whole = protocol::encode_app_file_in("run.exe", b"MZ", 3).unwrap();
        assert!(check_inner(&sealed(KIND_POST, [0; 16], [0; 16], whole.clone(), None), &whole, true).is_err());
    }

    #[test]
    fn names_and_avatars_must_be_newer_than_the_last_taken_across_restarts() {
        let path = std::env::temp_dir().join(format!("fs-profile-clock-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut c = ProfileClock::load(path.clone());
        assert!(c.newer(3, protocol::APP_DISPLAY_NAME, 10));
        c.note(3, protocol::APP_DISPLAY_NAME, 10);
        assert!(!c.newer(3, protocol::APP_DISPLAY_NAME, 10), "the same one again");
        assert!(!c.newer(3, protocol::APP_DISPLAY_NAME, 9), "an older one played back");
        assert!(c.newer(3, protocol::APP_AVATAR, 9), "avatars count apart");
        let again = ProfileClock::load(path.clone());
        assert!(!again.newer(3, protocol::APP_DISPLAY_NAME, 9), "forgotten after a restart");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn keys_ledger_and_sending_numbers_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("fs-keys-restart-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ids: Vec<Arc<crate::identity::DeviceIdentity>> = (0..2).map(|i| Arc::new(crate::identity::DeviceIdentity::generate(false, format!("d{i}")).unwrap())).collect();
        let boxes: Vec<Vec<u8>> = (0..2).map(|_| crate::seal::BoxKey::generate().unwrap().to_bytes()).collect();
        let readers: Vec<ReaderInfo> = (0..2)
            .map(|i| ReaderInfo { id: i as u32 + 1, signing: ids[i].public_key().to_vec(), box_public: crate::seal::BoxKey::from_bytes(&boxes[i]).unwrap().public.clone(), host: false, bot: false })
            .collect();
        let keys_a = ids[0].public_key().to_vec();
        let signing = move |_: u32| Some(keys_a.clone());
        let who = Lookup { signing: &signing, manages: &|_, _| false, is_bot: &|_| false };
        let open = |i: usize| {
            let mut k = Keys::new(b"hub".to_vec(), i as u32 + 1, crate::seal::BoxKey::from_bytes(&boxes[i]).unwrap(), ids[i].clone(), Some(dir.join(format!("k{i}"))), Some([4; 16]));
            k.on_mailbox_note(0);
            // The readers may come before the room list: the ring is made first.
            let _ = k.on_readers_page(3, 1, readers.clone(), 0, &who);
            k.set_history(3, true);
            k
        };
        let (mut a, mut b) = (open(0), open(1));
        let text = protocol::encode_app_text_in("kept", 3);
        let Some(Ok(Sent::Now(ps))) = a.seal(&text, &|_| Vec::new(), &|_| None) else { panic!("not sealed") };
        let env = Envelope::decode(ps.last().unwrap()).unwrap();
        for p in &ps[..ps.len() - 1] {
            let Ok(AppPayload::RoomKey(m)) = protocol::decode_app_payload(p) else { panic!() };
            let _ = b.on_room_key(1, *m, &who);
        }
        assert!(matches!(b.open_live(1, env.clone(), &who), Ok(Some(_))));
        a.save(true);
        b.save(true);
        drop((a, b));
        let (mut a, mut b) = (open(0), open(1));
        // The key is still held, and the message is still a repeat.
        assert!(b.open_live(1, env.clone(), &who).is_err(), "a repeat opened after a restart");
        assert!(matches!(b.open_history(1, env.clone(), &who), Ok(Some(_))), "the key was lost in the restart");
        // Sending numbers go on from where they were.
        let Some(Ok(Sent::Now(ps))) = a.seal(&text, &|_| Vec::new(), &|_| None) else { panic!("not sealed") };
        let next = Envelope::decode(ps.last().unwrap()).unwrap();
        assert!(next.sender_seq > env.sender_seq, "{} after {}", next.sender_seq, env.sender_seq);
        assert_eq!(next.key_id, env.key_id, "a new key for no reason after a restart");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_message_is_its_author_and_id_and_a_press_on_an_unclear_card_is_refused() {
        let ids: Vec<Arc<crate::identity::DeviceIdentity>> = (0..3).map(|i| Arc::new(crate::identity::DeviceIdentity::generate(false, format!("d{i}")).unwrap())).collect();
        let boxes: Vec<Vec<u8>> = (0..3).map(|_| crate::seal::BoxKey::generate().unwrap().to_bytes()).collect();
        let readers: Vec<ReaderInfo> = (0..3)
            .map(|i| ReaderInfo { id: i as u32 + 1, signing: ids[i].public_key().to_vec(), box_public: crate::seal::BoxKey::from_bytes(&boxes[i]).unwrap().public.clone(), host: false, bot: false })
            .collect();
        let pubs: Vec<Vec<u8>> = ids.iter().map(|i| i.public_key().to_vec()).collect();
        let signing = move |id: u32| pubs.get(id.checked_sub(1)? as usize).cloned();
        let who = Lookup { signing: &signing, manages: &|_, _| false, is_bot: &|_| false };
        let mut k: Vec<Keys> = (0..3)
            .map(|i| {
                let mut k = Keys::new(b"hub".to_vec(), i as u32 + 1, crate::seal::BoxKey::from_bytes(&boxes[i]).unwrap(), ids[i].clone(), None, None);
                k.on_mailbox_note(0);
                let _ = k.on_readers_page(3, 1, readers.clone(), 0, &who);
                k
            })
            .collect();
        // Sends from `i`, given to everyone; the envelope.
        let send = |k: &mut Vec<Keys>, i: usize, payload: &[u8]| {
            let Some(Ok(Sent::Now(ps))) = k[i].seal(payload, &|_| Vec::new(), &|_| None) else { panic!("not sealed") };
            for p in &ps[..ps.len() - 1] {
                let Ok(AppPayload::RoomKey(m)) = protocol::decode_app_payload(p) else { panic!() };
                for (j, kj) in k.iter_mut().enumerate().filter(|(j, _)| *j != i) {
                    let _ = j;
                    let _ = kj.on_room_key(i as u32 + 1, (*m).clone(), &who);
                }
            }
            Envelope::decode(ps.last().unwrap()).unwrap()
        };
        let card = crate::bots::RichMessage::new(3, "vote here").unwrap();
        let a_card = send(&mut k, 0, &protocol::encode_app_bot(&BotPayload::Rich(card.clone())).unwrap());
        assert!(matches!(k[1].open_live(1, a_card, &who), Ok(Some(_))));
        // A sealed card's id is not taken by a plaintext one.
        assert!(!k[1].note_plain_author(3, card.id, 2), "a plaintext message took a sealed one's id");
        // A choice on a sealed card is sealed to its author, like a button; with no key to seal to, it is not sent.
        let choose = crate::bots::Callback { kind: crate::bots::CallbackKind::Select, message_id: Some(card.id), action_id: "pick".into(), ..crate::bots::Callback::command(3, "").unwrap() };
        let p = protocol::encode_app_bot(&BotPayload::Callback(choose)).unwrap();
        let a_box = crate::seal::BoxKey::from_bytes(&boxes[0]).unwrap().public.clone();
        let Some(Ok(Sent::Now(ps))) = k[1].seal(&p, &|_| Vec::new(), &|_| Some(a_box.clone())) else { panic!("a choice was not sealed") };
        let env = Envelope::decode(&ps[0]).unwrap();
        assert_eq!((env.kind, env.target, env.target_author), (crate::sealed::KIND_CALLBACK, card.id, 1));
        assert!(matches!(k[1].seal(&p, &|_| Vec::new(), &|_| None), Some(Err(_))), "a press went in the clear for want of a key");
        // C posts a card under A's id: not shown, and A's card is no longer clear.
        let c_card = send(&mut k, 2, &protocol::encode_app_bot(&BotPayload::Rich(card.clone())).unwrap());
        assert!(k[1].open_live(3, c_card, &who).is_err(), "a second author's message under one id was shown");
        let press = crate::bots::Callback { kind: crate::bots::CallbackKind::Button, message_id: Some(card.id), action_id: "yes".into(), ..crate::bots::Callback::command(3, "").unwrap() };
        let p = protocol::encode_app_bot(&BotPayload::Callback(press)).unwrap();
        assert!(matches!(k[1].seal(&p, &|_| Vec::new(), &|_| Some(vec![1; 32])), Some(Err(_))), "a press on an unclear card was sent");
        // A reaction names its message's author; one naming someone else is refused.
        let text = send(&mut k, 0, &protocol::encode_app_text_in("hello", 3));
        assert!(matches!(k[1].open_live(1, text.clone(), &who), Ok(Some(_))));
        assert!(matches!(k[2].open_live(1, text.clone(), &who), Ok(Some(_))));
        let react = protocol::encode_app_bot(&BotPayload::Reaction(crate::bots::ReactionOp { message_id: text.msg_id, room_id: 3, emoji: "👍".into(), add: true })).unwrap();
        let r = send(&mut k, 2, &react);
        assert_eq!(r.target_author, 1, "the reaction did not name the message's author");
        assert!(matches!(k[1].open_live(3, r, &who), Ok(Some(_))));
    }

    #[test]
    fn what_is_held_for_rooms_this_device_does_not_know_is_bounded() {
        let id = Arc::new(crate::identity::DeviceIdentity::generate(false, "d").unwrap());
        let mut k = Keys::new(b"hub".to_vec(), 1, crate::seal::BoxKey::generate().unwrap(), id.clone(), None, None);
        let signing = |_: u32| None;
        let who = Lookup { signing: &signing, manages: &|_, _| false, is_bot: &|_| false };
        for room in 0..5000u32 {
            let d = Draft { kind: KIND_POST, inner: protocol::encode_app_text_in("x", room), ..Draft::default() };
            let env = Envelope::seal_with_lane(b"hub", 2, room, now_ms(), 1, [7; 16], &[9; 32], &d, &|p| id.sign(p)).unwrap();
            let _ = k.open_live(2, env, &who);
        }
        assert!(k.held_count() <= MAX_WAITING_ALL, "{} held", k.held_count());
        assert!(k.waiting.len() <= MAX_ROOMS_HELD, "{} rooms held", k.waiting.len());
        assert!(k.rings.len() <= 1, "rings were made for rooms nobody named");
    }
}
