//! Room keys for sealed chat (protocol 3): one key per room per generation,
//! held only by the room's readers.
//!
//! A generation has a random root. Its lanes hash forward from the root
//! (`L1 = HKDF(R, lane)`, `L(s+1) = HKDF(L(s), step)`) and messages are sealed
//! under a lane. A reader who leaves makes the next sender (or, sooner, an
//! online moderator) start a new generation, sealed one copy per reader. A
//! newcomer who must not read the past (any newcomer of a history-off room,
//! and every bot) gets the next lane after one step; everyone else hashes
//! forward. In a history-on room, ordinary readers get the root, and each new
//! root wraps the one before it, so a newcomer can walk back but someone
//! removed cannot walk forward.
//!
//! Every `RoomKey` header is signed by its giver, checked against the key
//! pinned for them, and a copy must open to the key its header names. This
//! is pure state: the caller feeds reader lists, key messages and the time,
//! and sends what comes back.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::error::{Error, Result};
use crate::seal::{self, BoxKey};
use crate::sealed::{self, Cursor, Draft, Envelope, KeyId, Ledger};

const LANE: &[u8] = b"freespeak-lane-v3";
const STEP: &[u8] = b"freespeak-step-v3";
const KEY_ID_LABEL: &[u8] = b"freespeak-room-key-id";
const COPY_INFO: &[u8] = b"freespeak-room-key-v3";
const SIGN_LABEL: &[u8] = b"freespeak-roomkey-v3";
const LINK: &[u8] = b"freespeak-link-v3";

pub const KIND_GENERATION: u8 = 1;
pub const KIND_STEP: u8 = 2;
pub const KIND_COPY: u8 = 3;

pub const REASON_FIRST: u8 = 1;
pub const REASON_REMOVED: u8 = 2;
pub const REASON_AGE: u8 = 3;
pub const REASON_USES: u8 = 4;
pub const REASON_HISTORY_ON: u8 = 5;
pub const REASON_JOINED: u8 = 6;
pub const REASON_RESEND: u8 = 7;
/// The current key's signed recipient list could not be checked against
/// this device's readers.
pub const REASON_UNCHECKED: u8 = 8;

/// Most copies in one `RoomKey` message; more go in further pages.
pub const MAX_COPIES: usize = 1024;
/// A copy is HPKE's 2-byte length, KEM output, a tag byte, 32 bytes and a tag.
const MAX_COPY: usize = 128;
/// A link is a root and its tag.
const LINK_LEN: usize = 32 + 16;
const SIG_LEN: usize = 64;

const DAY_MS: u64 = 24 * 60 * 60 * 1000;
const MAX_AGE_MS: u64 = 7 * DAY_MS;
const MAX_USES: u64 = 100_000;
/// How far a lane is looked for ahead of a root or of the current lane.
const MAX_STEPS: usize = 1024;
/// Steps seen in a generation before a new one is made, well inside `MAX_STEPS`
/// since a device may not have seen them all.
const ROTATE_AFTER_STEPS: u32 = 512;
/// A key made further ahead of this device's clock is refused.
const MAX_SKEW_MS: u64 = 10 * 60 * 1000;
/// A missing key is asked for again after this, doubling up to 16 times it.
const ASK_AGAIN_MS: u64 = 2000;
/// A missing key is no longer asked for this long after the first ask;
/// opening its message again (when keys or readers change) asks anew.
const WANT_FOR_MS: u64 = 5 * 60 * 1000;
const ANSWER_EVERY_MS: u64 = 1000;
/// The proactive rotation of a moderator waits up to this long.
pub const PROACTIVE_MAX_MS: u64 = 10_000;
const MAX_WANTED: usize = 256;
/// Lanes and roots a device keeps on disk per room.
const MAX_KEPT_LANES: usize = 4096;
/// Start lanes (the current one, then the newest roots) whose next lanes'
/// ids are kept, so a key id not held costs a lookup, not 1024 hashes each.
const MAX_INDEXED: usize = 64;

pub fn key_id(key: &[u8; 32]) -> Result<KeyId> {
    let mut d = KEY_ID_LABEL.to_vec();
    d.extend_from_slice(key);
    let h = crate::identity::sha256(&d)?;
    let mut id = [0u8; 16];
    id.copy_from_slice(&h[..16]);
    Ok(id)
}

fn lane_of(root: &[u8; 32]) -> Result<[u8; 32]> {
    sealed::hkdf(&[], root, LANE)
}

fn step(lane: &[u8; 32]) -> Result<[u8; 32]> {
    sealed::hkdf(&[], lane, STEP)
}

/// The key a generation's link is sealed with: not the root itself, which
/// is also what its lanes are derived from.
fn link_key(root: &[u8; 32]) -> Result<[u8; 32]> {
    sealed::hkdf(&[], root, LINK)
}

/// The lane named `want` within `MAX_STEPS` steps of `from`, `from` included.
fn walk(from: [u8; 32], want: &KeyId) -> Result<Option<[u8; 32]>> {
    Ok(walk_n(from, want)?.map(|(l, _)| l))
}

/// [`walk`], with how many steps it took.
fn walk_n(from: [u8; 32], want: &KeyId) -> Result<Option<([u8; 32], u32)>> {
    let mut l = from;
    for n in 0..MAX_STEPS as u32 {
        if key_id(&l)? == *want {
            return Ok(Some((l, n)));
        }
        l = step(&l)?;
    }
    Ok(None)
}

/// SHA-256 of the sorted, distinct ids.
pub fn recipients_hash(ids: &BTreeSet<u32>) -> Result<[u8; 32]> {
    let mut d = Vec::with_capacity(4 * ids.len());
    for id in ids {
        d.extend_from_slice(&id.to_be_bytes());
    }
    crate::identity::sha256(&d)
}

/// One reader of a room as the host lists it, after `KeyPins` and the box
/// key signature were checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderInfo {
    pub id: u32,
    /// The pinned Ed25519 device key.
    pub signing: Vec<u8>,
    /// The member's X25519 box key for this hub.
    pub box_public: Vec<u8>,
    /// The desktop host's own member.
    pub host: bool,
    /// Bots read forward only.
    pub bot: bool,
}

/// The signed part of a `RoomKey` message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomKeyHeader {
    pub room: u32,
    /// The lane this message gives.
    pub key_id: KeyId,
    pub kind: u8,
    /// A generation: the generation before it (its first lane's id). A step:
    /// the lane it steps from. A copy: zero.
    pub parent: KeyId,
    /// When the generation was made, by the giver's clock.
    pub created: u64,
    pub reason: u8,
    pub recipients_count: u32,
    /// [`recipients_hash`] of everyone who holds the key after this message.
    pub recipients_hash: [u8; 32],
    /// History-on generations: the root before, sealed under this one.
    pub link: Vec<u8>,
}

impl RoomKeyHeader {
    pub fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.room.to_be_bytes());
        out.extend_from_slice(&self.key_id);
        out.push(self.kind);
        out.extend_from_slice(&self.parent);
        out.extend_from_slice(&self.created.to_be_bytes());
        out.push(self.reason);
        out.extend_from_slice(&self.recipients_count.to_be_bytes());
        out.extend_from_slice(&self.recipients_hash);
        out.extend_from_slice(&(self.link.len() as u16).to_be_bytes());
        out.extend_from_slice(&self.link);
    }

    fn read(r: &mut Cursor) -> Result<Self> {
        let h = Self {
            room: r.u32()?,
            key_id: r.arr()?,
            kind: r.u8()?,
            parent: r.arr()?,
            created: r.u64()?,
            reason: r.u8()?,
            recipients_count: r.u32()?,
            recipients_hash: r.arr()?,
            link: r.short(LINK_LEN)?.to_vec(),
        };
        if !(KIND_GENERATION..=KIND_COPY).contains(&h.kind) {
            return Err(Error::protocol("unknown room key kind"));
        }
        if !(h.link.is_empty() || (h.kind == KIND_GENERATION && h.link.len() == LINK_LEN)) {
            return Err(Error::protocol("a room key link has the wrong size"));
        }
        Ok(h)
    }

    pub fn decode(data: &[u8]) -> Result<Self> {
        let mut r = Cursor::new(data);
        let h = Self::read(&mut r)?;
        r.end()?;
        Ok(h)
    }

    fn bytes(&self) -> Vec<u8> {
        let mut b = Vec::new();
        self.encode(&mut b);
        b
    }
}

/// A `RoomKey` message: the signed header and up to [`MAX_COPIES`] copies,
/// one per recipient. The giver is the member the host says sent it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomKeyMsg {
    pub header: RoomKeyHeader,
    pub signature: Vec<u8>,
    pub copies: Vec<(u32, Vec<u8>)>,
}

impl RoomKeyMsg {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = self.header.bytes();
        out.extend_from_slice(&(self.signature.len() as u16).to_be_bytes());
        out.extend_from_slice(&self.signature);
        out.extend_from_slice(&(self.copies.len() as u16).to_be_bytes());
        for (m, c) in &self.copies {
            out.extend_from_slice(&m.to_be_bytes());
            out.extend_from_slice(&(c.len() as u16).to_be_bytes());
            out.extend_from_slice(c);
        }
        out
    }

    pub fn decode(data: &[u8]) -> Result<Self> {
        let mut r = Cursor::new(data);
        let header = RoomKeyHeader::read(&mut r)?;
        let signature = r.short(SIG_LEN)?.to_vec();
        if signature.len() != SIG_LEN {
            return Err(Error::protocol("a room key is not signed"));
        }
        let n = r.u16()? as usize;
        if n > MAX_COPIES {
            return Err(Error::protocol("too many room key copies"));
        }
        let mut copies = Vec::with_capacity(n);
        for _ in 0..n {
            let m = r.u32()?;
            copies.push((m, r.short(MAX_COPY)?.to_vec()));
        }
        r.end()?;
        Ok(Self { header, signature, copies })
    }
}

impl RoomKeyMsg {
    /// Whether `signing` (the key pinned for `giver`) signed this header in
    /// this hub, and it was not made ahead of `now`: what the host checks
    /// before it keeps the key for anyone.
    pub fn signed_by(&self, space_id: &[u8], giver: u32, signing: &[u8], now: u64) -> bool {
        self.header.created <= now.saturating_add(MAX_SKEW_MS)
            && crate::identity::verify_ed25519(signing, &sign_payload(space_id, giver, &self.header), &self.signature).is_ok()
    }
}

fn sign_payload(space_id: &[u8], giver: u32, header: &RoomKeyHeader) -> Vec<u8> {
    let mut p = SIGN_LABEL.to_vec();
    sealed::put_space(&mut p, space_id);
    p.extend_from_slice(&giver.to_be_bytes());
    p.extend_from_slice(&header.bytes());
    p
}

fn copy_aad(space_id: &[u8], room: u32, key_id: &KeyId, giver: u32, member: u32) -> Vec<u8> {
    let mut a = Vec::new();
    sealed::put_space(&mut a, space_id);
    a.extend_from_slice(&room.to_be_bytes());
    a.extend_from_slice(key_id);
    a.extend_from_slice(&giver.to_be_bytes());
    a.extend_from_slice(&member.to_be_bytes());
    a
}

fn link_aad(key_id: &KeyId, parent: &KeyId) -> [u8; 32] {
    let mut a = [0u8; 32];
    a[..16].copy_from_slice(key_id);
    a[16..].copy_from_slice(parent);
    a
}

/// A copy holds a lane (tag 0) or, for ordinary readers of a history-on
/// room, the generation's root (tag 1).
enum Secret {
    Lane([u8; 32]),
    Root([u8; 32]),
}

/// Signs with a device key.
pub type Signer = Box<dyn Fn(&[u8]) -> Result<Vec<u8>> + Send + Sync>;

/// This device in one hub: shared by its rooms' rings.
pub struct Device {
    pub space_id: Vec<u8>,
    pub id: u32,
    pub boxk: BoxKey,
    /// Signs with the device key.
    pub sign: Signer,
}

/// The author of an envelope as the caller knows them.
pub struct Sender<'a> {
    pub id: u32,
    /// The key pinned for this member id.
    pub signing: &'a [u8],
    /// Whether they hold PERM_MANAGE_MESSAGES in the room.
    pub manage_messages: bool,
}

/// What a ring wants sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Out {
    RoomKey(RoomKeyMsg),
    /// `KeyAsk {room, key_id}`: a message could not be opened.
    KeyAsk(KeyId),
    /// `ChainGet {room, from}`: a history-on room's older generations, back
    /// from the one named.
    ChainGet(KeyId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opened {
    /// The inner FSCH payload.
    Plain(Vec<u8>),
    /// No key yet. It is asked for by [`RoomRing::tick`]; open again when
    /// one arrives.
    NeedKey(KeyId),
}

#[derive(Clone)]
struct Lane {
    key: [u8; 32],
    created: u64,
    recipients_hash: [u8; 32],
    /// Who this device knows from a signed list (or its own seals) was
    /// given this lane: they may have it again.
    holders: BTreeSet<u32>,
    /// A lane it was stepped from (its generation's first, when known) and
    /// how many steps on: two lanes from one start compare without hashing,
    /// so a header played back costs nothing. Not kept on disk.
    pos: Option<(KeyId, u32)>,
}

/// A key missing for a message.
#[derive(Clone, Copy)]
struct Want {
    /// Order recorded in, to drop the oldest when full.
    order: u64,
    first_ask: Option<u64>,
    last_ask: Option<u64>,
    asks: u32,
}

/// One room's keys on one device.
pub struct RoomRing {
    dev: Arc<Device>,
    room: u32,
    history: bool,
    /// History was turned on since the current key was made: the next
    /// generation has no link back, and none before it gives out its root.
    history_fresh: bool,
    moderator: bool,
    readers: BTreeMap<u32, ReaderInfo>,
    lanes: HashMap<KeyId, Lane>,
    /// Roots held, by their first lane's id.
    roots: HashMap<KeyId, [u8; 32]>,
    current: Option<KeyId>,
    /// The generation of `current`, when its root is held.
    gen_root: Option<KeyId>,
    /// Who this device was told holds the current lane, so it is not sent
    /// unasked. Copy ids are unsigned: this never decides who may be sealed it.
    holders: BTreeSet<u32>,
    /// Everyone seen as a reader, or as a recipient, while this generation
    /// was current. One of them leaving makes a new generation; this, not
    /// the copies, so a host cannot stop a rotation by hiding one.
    seen: BTreeSet<u32>,
    /// Who may be sealed the current lane (or root) itself, not a step past
    /// it: readers when this device made it, else those in its signed list.
    entitled: BTreeSet<u32>,
    /// Everyone who holds a lane of the current generation, from its signed
    /// recipient lists. `None`: a list did not check, so this device makes a
    /// new generation before it sends.
    verified: Option<BTreeSet<u32>>,
    /// Signed recipient hashes of the current generation already checked.
    checked: HashSet<[u8; 32]>,
    /// Ids named by headers of the current generation whose list did not
    /// check yet, as a later page may complete it.
    unchecked: BTreeSet<u32>,
    uses: u64,
    steps: u32,
    flagged: BTreeSet<u32>,
    wanted: HashMap<KeyId, Want>,
    wanted_n: u64,
    /// Ids of the lanes ahead of each indexed start: (start, steps from it).
    ahead_ix: HashMap<KeyId, (KeyId, u16)>,
    indexed: HashSet<KeyId>,
    /// [`Self::ahead`] answers for lanes with no common start, worked out once.
    ahead_memo: std::cell::RefCell<HashMap<(KeyId, KeyId), bool>>,
    /// The parent each generation's link was taken for: one only.
    chained: HashMap<KeyId, KeyId>,
    answered: HashMap<u32, u64>,
    rotate_at: Option<u64>,
    jitter: Box<dyn FnMut() -> u64 + Send>,
    ledger: Ledger,
    seq: u64,
}

fn random_jitter() -> u64 {
    crate::identity::random_bytes::<8>().map(u64::from_be_bytes).unwrap_or(0) % (PROACTIVE_MAX_MS + 1)
}

impl RoomRing {
    pub fn new(dev: Arc<Device>, room: u32, history: bool) -> Self {
        Self {
            dev,
            room,
            history,
            history_fresh: false,
            moderator: false,
            readers: BTreeMap::new(),
            lanes: HashMap::new(),
            roots: HashMap::new(),
            current: None,
            gen_root: None,
            holders: BTreeSet::new(),
            seen: BTreeSet::new(),
            entitled: BTreeSet::new(),
            verified: None,
            checked: HashSet::new(),
            unchecked: BTreeSet::new(),
            uses: 0,
            steps: 0,
            flagged: BTreeSet::new(),
            wanted: HashMap::new(),
            wanted_n: 0,
            ahead_ix: HashMap::new(),
            indexed: HashSet::new(),
            ahead_memo: Default::default(),
            chained: HashMap::new(),
            answered: HashMap::new(),
            rotate_at: None,
            jitter: Box::new(random_jitter),
            ledger: Ledger::default(),
            seq: 0,
        }
    }

    /// Replace the 0 to 10 s random wait before a proactive rotation.
    pub fn set_jitter(&mut self, f: impl FnMut() -> u64 + Send + 'static) {
        self.jitter = Box::new(f);
    }

    /// Whether this device holds PERM_MANAGE_MESSAGES here, and so rotates
    /// soon after a removal rather than at its next send.
    pub fn set_moderator(&mut self, on: bool) {
        self.moderator = on;
    }

    /// The room's history setting. Turning it on makes a new generation with
    /// no link back before the next send, and the current one's root is no
    /// longer given out, so what was said while it was off stays closed.
    /// `since` is not used: a host-given time must not decide this.
    pub fn set_history(&mut self, on: bool, _since: u64) {
        if on && !self.history {
            self.history_fresh = true;
            self.gen_root = None;
        }
        self.history = on;
    }

    /// The last `sender_seq` this device used here, kept on disk.
    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub fn set_seq(&mut self, seq: u64) {
        self.seq = self.seq.max(seq);
    }

    /// The room's readers now, as the host lists them.
    pub fn set_readers(&mut self, readers: impl IntoIterator<Item = ReaderInfo>) {
        self.readers = readers.into_iter().map(|r| (r.id, r)).collect();
        if self.current.is_some() {
            self.seen.extend(self.readers.keys().copied());
        }
    }

    pub fn readers(&self) -> &BTreeMap<u32, ReaderInfo> {
        &self.readers
    }

    /// Members given the current key who this device does not see as readers.
    pub fn flagged(&self) -> &BTreeSet<u32> {
        &self.flagged
    }

    /// The lane messages are sealed under now.
    pub fn current(&self) -> Option<KeyId> {
        self.current
    }

    fn rotation_reason(&self, now: u64) -> Option<u8> {
        let Some(cur) = self.current.and_then(|k| self.lanes.get(&k)) else {
            return Some(REASON_FIRST);
        };
        if self.seen.iter().any(|m| !self.readers.contains_key(m)) {
            Some(REASON_REMOVED)
        } else if self.history && self.history_fresh {
            Some(REASON_HISTORY_ON)
        } else if !self.verified.as_ref().is_some_and(|v| v.iter().all(|m| self.readers.contains_key(m))) {
            Some(REASON_UNCHECKED)
        } else if now.saturating_sub(cur.created) > MAX_AGE_MS {
            Some(REASON_AGE)
        } else if self.uses >= MAX_USES || self.steps >= ROTATE_AFTER_STEPS {
            Some(REASON_USES)
        } else {
            None
        }
    }

    pub fn needs_rotation(&self, now: u64) -> bool {
        self.rotation_reason(now).is_some()
    }

    fn me(&self) -> u32 {
        self.dev.id
    }

    #[allow(clippy::too_many_arguments)]
    fn header(&self, kind: u8, key_id: KeyId, parent: KeyId, created: u64, reason: u8, holders: &BTreeSet<u32>, link: Vec<u8>) -> Result<RoomKeyHeader> {
        Ok(RoomKeyHeader {
            room: self.room,
            key_id,
            kind,
            parent,
            created,
            reason,
            recipients_count: holders.len() as u32,
            recipients_hash: recipients_hash(holders)?,
            link,
        })
    }

    /// Seal `lane` (or `root`, for ordinary readers of a history-on room) to
    /// each of `members`. A box key that cannot be sealed to is skipped, so
    /// one member cannot stop the others getting the key.
    fn copies(&self, key_id: &KeyId, lane: &[u8; 32], root: Option<&[u8; 32]>, members: &[u32]) -> Vec<(u32, Vec<u8>)> {
        let mut out = Vec::new();
        for m in members {
            let Some(r) = self.readers.get(m) else { continue };
            let mut secret = Vec::with_capacity(33);
            match root.filter(|_| self.history && !r.bot) {
                Some(root) => {
                    secret.push(1);
                    secret.extend_from_slice(root);
                }
                None => {
                    secret.push(0);
                    secret.extend_from_slice(lane);
                }
            }
            let aad = copy_aad(&self.dev.space_id, self.room, key_id, self.me(), *m);
            if let Ok(c) = seal::seal_to(&r.box_public, COPY_INFO, &aad, &secret) {
                out.push((*m, c));
            }
        }
        out
    }

    fn signed(&self, header: RoomKeyHeader, copies: Vec<(u32, Vec<u8>)>) -> Result<Vec<Out>> {
        let signature = (self.dev.sign)(&sign_payload(&self.dev.space_id, self.me(), &header))?;
        let msg = |copies: &[(u32, Vec<u8>)]| Out::RoomKey(RoomKeyMsg { header: header.clone(), signature: signature.clone(), copies: copies.to_vec() });
        if copies.is_empty() {
            return Ok(vec![msg(&[])]);
        }
        Ok(copies.chunks(MAX_COPIES).map(msg).collect())
    }

    /// Start a new generation and seal it to every reader.
    fn rotate(&mut self, now: u64, reason: u8) -> Result<Vec<Out>> {
        let root = crate::identity::random_bytes::<32>()?;
        let lane = lane_of(&root)?;
        // Later than the generation it replaces, so every device takes it as newer.
        let now = self.current.and_then(|c| self.lanes.get(&c)).map_or(now, |l| now.max(l.created.saturating_add(1)));
        let kid = key_id(&lane)?;
        let back = self.gen_root.filter(|_| self.history && !self.history_fresh).and_then(|g| self.roots.get(&g).map(|r| (g, *r)));
        let (parent, link) = match back {
            Some((g, old)) => (g, sealed::aead_seal(&link_key(&root)?, &link_aad(&kid, &g), &old)?),
            None => (self.current.unwrap_or_default(), Vec::new()),
        };
        let others: Vec<u32> = self.readers.keys().copied().filter(|m| *m != self.me()).collect();
        let copies = self.copies(&kid, &lane, Some(&root), &others);
        let mut holders: BTreeSet<u32> = copies.iter().map(|(m, _)| *m).collect();
        holders.insert(self.me());
        let header = self.header(KIND_GENERATION, kid, parent, now, reason, &holders, link)?;
        self.roots.insert(kid, root);
        self.lanes.insert(kid, Lane { key: lane, created: now, recipients_hash: header.recipients_hash, holders: holders.clone(), pos: Some((kid, 0)) });
        self.current = Some(kid);
        self.gen_root = Some(kid);
        self.seen = self.readers.keys().copied().collect();
        self.entitled = self.seen.clone();
        self.verified = Some(holders.clone());
        self.checked = [header.recipients_hash].into();
        self.unchecked.clear();
        self.holders = holders;
        self.history_fresh = false;
        self.flagged.clear();
        self.uses = 0;
        self.steps = 0;
        self.rotate_at = None;
        self.signed(header, copies)
    }

    /// Give the current key to those of `members` who are readers. The lane
    /// itself (or the root) goes only to those entitled to it, again when
    /// `force`. Anyone else gets the next lane after one step, so they cannot
    /// read what came before, and the other senders take that lane only once
    /// its signed recipient list checks. An ordinary newcomer to a
    /// history-on room gets a new generation instead: a root copy would reach
    /// them alone, and the others would never learn who else holds the key.
    fn give(&mut self, now: u64, members: &[u32], force: bool) -> Result<Vec<Out>> {
        let Some(cur) = self.current else { return Ok(Vec::new()) };
        let Some(lane) = self.lanes.get(&cur).cloned() else { return Ok(Vec::new()) };
        let root = self.gen_root.and_then(|g| self.roots.get(&g)).copied().filter(|_| self.history);
        let (mut again, mut forward) = (Vec::new(), Vec::new());
        for m in members {
            let Some(r) = self.readers.get(m) else { continue };
            if *m == self.me() {
                continue;
            }
            if self.entitled.contains(m) {
                if force || !self.holders.contains(m) {
                    again.push(*m);
                }
            } else if self.holders.contains(m) && !force {
                // Said to hold it (unsigned): only asking brings them a key.
            } else if root.is_some() && !r.bot {
                return self.rotate(now, REASON_JOINED);
            } else {
                forward.push(*m);
            }
        }
        // Every lane of the generation, as far as its signed lists show, and the new recipients.
        let mut set = self.verified.clone().unwrap_or_else(|| self.holders.clone());
        set.insert(self.me());
        let mut out = Vec::new();
        if !again.is_empty() {
            let copies = self.copies(&cur, &lane.key, root.as_ref(), &again);
            if !copies.is_empty() {
                let got: Vec<u32> = copies.iter().map(|(m, _)| *m).collect();
                set.extend(&got);
                self.holders.extend(&got);
                if let Some(l) = self.lanes.get_mut(&cur) {
                    l.holders.extend(&got);
                }
                let header = self.header(KIND_COPY, cur, [0; 16], lane.created, REASON_RESEND, &set, Vec::new())?;
                self.trust_own(&set, header.recipients_hash);
                out.extend(self.signed(header, copies)?);
            }
        }
        if !forward.is_empty() {
            let next = step(&lane.key)?;
            let nid = key_id(&next)?;
            let copies = self.copies(&nid, &next, None, &forward);
            if !copies.is_empty() {
                let got: Vec<u32> = copies.iter().map(|(m, _)| *m).collect();
                set.extend(&got);
                self.holders.extend(&got);
                let header = self.header(KIND_STEP, nid, cur, lane.created, REASON_JOINED, &set, Vec::new())?;
                let held: BTreeSet<u32> = self.verified.iter().flatten().copied().chain(got.iter().copied()).chain([self.me()]).collect();
                self.lanes.insert(nid, Lane { key: next, created: lane.created, recipients_hash: header.recipients_hash, holders: held, pos: lane.pos.map(|(g, i)| (g, i + 1)) });
                self.current = Some(nid);
                self.entitled = self.readers.keys().copied().collect();
                self.trust_own(&set, header.recipients_hash);
                self.steps += 1;
                out.extend(self.signed(header, copies)?);
            }
        }
        Ok(out)
    }

    /// A recipient list this device signed: it still checks only if what it
    /// grew from did.
    fn trust_own(&mut self, set: &BTreeSet<u32>, hash: [u8; 32]) {
        if self.verified.is_some() {
            self.verified = Some(set.clone());
            self.checked.insert(hash);
        }
    }

    /// Before sending: a new generation when one is due (the lazy rule),
    /// else the key for readers this device does not know hold it.
    pub fn prepare_send(&mut self, now: u64) -> Result<Vec<Out>> {
        if !self.readers.contains_key(&self.me()) {
            return Err(Error::protocol("this device does not read the room"));
        }
        if let Some(reason) = self.rotation_reason(now) {
            return self.rotate(now, reason);
        }
        let missing: Vec<u32> = self.readers.keys().copied().filter(|m| !self.holders.contains(m)).collect();
        self.give(now, &missing, false)
    }

    /// Seal a message to the room. Returns the key messages to send first.
    /// A draft's `target_author` left zero is filled in when this device
    /// knows the one author of its target.
    pub fn send(&mut self, now: u64, draft: &Draft) -> Result<(Vec<Out>, Envelope)> {
        let out = self.prepare_send(now)?;
        let kid = self.current.ok_or_else(|| Error::crypto("no room key"))?;
        let lane = self.lanes.get(&kid).ok_or_else(|| Error::crypto("no room key"))?.key;
        let mut draft = draft.clone();
        if draft.target_author == 0 && draft.target != [0; 16] {
            draft.target_author = self.ledger.author(&draft.target).unwrap_or(0);
        }
        self.seq += 1;
        let env = Envelope::seal_with_lane(&self.dev.space_id, self.me(), self.room, now, self.seq, kid, &lane, &draft, &*self.dev.sign)?;
        self.uses += 1;
        // Own messages are remembered as sent, so an echo is a repeat and own edits check.
        let _ = self.ledger.admit(self.me(), true, &env);
        Ok((out, env))
    }

    /// A callback on `card` to its author, sealed to their box key alone.
    pub fn send_callback(&mut self, now: u64, card: (crate::bots::MessageId, u32), to_box: &[u8], inner: &[u8]) -> Result<Envelope> {
        self.seq += 1;
        Envelope::seal_to_member(&self.dev.space_id, self.me(), self.room, now, self.seq, card, to_box, inner, &*self.dev.sign)
    }

    /// Verify and open an envelope `sender` wrote. Refused: a bad signature
    /// (any change, another author, another hub), another room, a sender
    /// this device does not see as a reader, a repeat, and edits and deletes
    /// [`Ledger::admit`] refuses.
    pub fn open(&mut self, sender: &Sender, env: &Envelope) -> Result<Opened> {
        env.verify(&self.dev.space_id, sender.id, sender.signing)?;
        if env.room != self.room {
            return Err(Error::protocol("a sealed message for another room"));
        }
        // Else a removed member keeps posting under a key it still holds, with the host's help.
        if !self.readers.contains_key(&sender.id) {
            return Err(Error::protocol("a sealed message from someone who does not read the room"));
        }
        if self.ledger.is_repeat(sender.id, env) {
            return Err(Error::Replay);
        }
        let inner = if env.kind == sealed::KIND_CALLBACK {
            env.open_as_member(&self.dev.space_id, sender.id, &self.dev.boxk)?
        } else if env.kind == sealed::KIND_DELETE && env.sealed.is_empty() {
            Vec::new()
        } else {
            let Some(lane) = self.find_lane(&env.key_id)? else {
                self.want(env.key_id);
                return Ok(Opened::NeedKey(env.key_id));
            };
            let inner = env.open_with_lane(&self.dev.space_id, sender.id, &lane)?;
            if Some(env.key_id) == self.current {
                self.uses += 1;
            }
            inner
        };
        self.ledger.admit(sender.id, sender.manage_messages, env)?;
        Ok(Opened::Plain(inner))
    }

    /// Verify and open an envelope from history: as [`Self::open`], but a
    /// message seen before is no repeat there. A post's author is noted, so
    /// its edits check; edits are not applied here, the caller checks them
    /// against [`Self::author_of`].
    pub fn open_history(&mut self, sender: &Sender, env: &Envelope) -> Result<Opened> {
        env.verify(&self.dev.space_id, sender.id, sender.signing)?;
        if env.room != self.room {
            return Err(Error::protocol("a sealed message for another room"));
        }
        if env.kind == sealed::KIND_CALLBACK {
            return Err(Error::protocol("a callback in history"));
        }
        if env.kind == sealed::KIND_DELETE && env.sealed.is_empty() {
            return Ok(Opened::Plain(Vec::new()));
        }
        let Some(lane) = self.find_lane(&env.key_id)? else {
            self.want(env.key_id);
            return Ok(Opened::NeedKey(env.key_id));
        };
        let inner = env.open_with_lane(&self.dev.space_id, sender.id, &lane)?;
        self.ledger.remember(sender.id, env);
        Ok(Opened::Plain(inner))
    }

    /// Note a key missing for a message. When full, the one noted longest
    /// ago makes room, so ids no one can give cannot keep real ones out.
    fn want(&mut self, kid: KeyId) {
        if self.wanted.contains_key(&kid) {
            return;
        }
        if self.wanted.len() >= MAX_WANTED {
            if let Some(old) = self.wanted.iter().min_by_key(|(_, w)| w.order).map(|(k, _)| *k) {
                self.wanted.remove(&old);
            }
        }
        self.wanted_n += 1;
        self.wanted.insert(kid, Want { order: self.wanted_n, first_ask: None, last_ask: None, asks: 0 });
    }

    /// Who wrote message `id`, when this device knows exactly one author of it.
    pub fn author_of(&self, id: &crate::bots::MessageId) -> Option<u32> {
        self.ledger.author(id)
    }

    /// Whether `author` wrote message `id`, as this device knows.
    pub fn wrote(&self, author: u32, id: &crate::bots::MessageId) -> bool {
        self.ledger.wrote(author, id)
    }

    pub fn room(&self) -> u32 {
        self.room
    }

    /// Whether this device holds a lane to send under.
    pub fn has_key(&self) -> bool {
        self.current.is_some()
    }

    /// What this device keeps of the room across restarts: its keys, who it
    /// saw read while the current one was current, its sending number and
    /// the ledger. Seal it with the vault key before writing it.
    pub fn save_state(&self) -> Vec<u8> {
        let mut out = vec![2u8];
        out.extend_from_slice(&u64::from(self.history_fresh).to_be_bytes());
        out.extend_from_slice(&self.seq.to_be_bytes());
        out.extend_from_slice(&self.uses.to_be_bytes());
        out.extend_from_slice(&self.steps.to_be_bytes());
        let opt = |out: &mut Vec<u8>, k: &Option<KeyId>| match k {
            Some(k) => {
                out.push(1);
                out.extend_from_slice(k);
            }
            None => out.push(0),
        };
        opt(&mut out, &self.current);
        opt(&mut out, &self.gen_root);
        let ids = |out: &mut Vec<u8>, set: &BTreeSet<u32>| {
            out.extend_from_slice(&(set.len() as u32).to_be_bytes());
            set.iter().for_each(|m| out.extend_from_slice(&m.to_be_bytes()));
        };
        ids(&mut out, &self.holders);
        ids(&mut out, &self.seen);
        ids(&mut out, &self.entitled);
        match &self.verified {
            Some(v) => {
                out.push(1);
                ids(&mut out, v);
            }
            None => out.push(0),
        }
        // The newest lanes, the current one always among them.
        let mut lanes: Vec<(&KeyId, &Lane)> = self.lanes.iter().collect();
        lanes.sort_by_key(|(k, l)| (Some(**k) != self.current, std::cmp::Reverse(l.created)));
        lanes.truncate(MAX_KEPT_LANES);
        out.extend_from_slice(&(lanes.len() as u32).to_be_bytes());
        for (k, l) in lanes {
            out.extend_from_slice(k);
            out.extend_from_slice(&l.key);
            out.extend_from_slice(&l.created.to_be_bytes());
            out.extend_from_slice(&l.recipients_hash);
            ids(&mut out, &l.holders);
        }
        let roots = self.newest_roots(MAX_KEPT_LANES);
        out.extend_from_slice(&(roots.len() as u32).to_be_bytes());
        for k in roots {
            out.extend_from_slice(&k);
            out.extend_from_slice(&self.roots[&k]);
        }
        self.ledger.encode(&mut out);
        out
    }

    /// Take back what [`Self::save_state`] kept. Nothing is changed if it
    /// does not read.
    pub fn load_state(&mut self, data: &[u8]) -> Result<()> {
        let mut r = Cursor::new(data);
        let version = r.u8()?;
        if !(1..=2).contains(&version) {
            return Err(Error::protocol("unknown room key state"));
        }
        // Version 1 kept a time there: any time set means history was turned on.
        let (fresh, seq, uses, steps) = (r.u64()? != 0, r.u64()?, r.u64()?, r.u32()?);
        let opt = |r: &mut Cursor| -> Result<Option<KeyId>> { Ok(if r.u8()? == 1 { Some(r.arr()?) } else { None }) };
        let (current, gen_root) = (opt(&mut r)?, opt(&mut r)?);
        let ids = |r: &mut Cursor| -> Result<BTreeSet<u32>> {
            let n = r.u32()? as usize;
            if n > 1 << 20 {
                return Err(Error::protocol("too many ids in room key state"));
            }
            (0..n).map(|_| r.u32()).collect()
        };
        let (holders, seen) = (ids(&mut r)?, ids(&mut r)?);
        let (entitled, verified) = if version == 2 {
            (ids(&mut r)?, if r.u8()? == 1 { Some(ids(&mut r)?) } else { None })
        } else {
            (BTreeSet::new(), None)
        };
        let n = r.u32()? as usize;
        if n > MAX_KEPT_LANES {
            return Err(Error::protocol("too many lanes in room key state"));
        }
        let mut lanes = HashMap::new();
        for _ in 0..n {
            let k: KeyId = r.arr()?;
            let lane = Lane { key: r.arr()?, created: r.u64()?, recipients_hash: r.arr()?, holders: ids(&mut r)?, pos: None };
            lanes.insert(k, lane);
        }
        let n = r.u32()? as usize;
        if n > MAX_KEPT_LANES {
            return Err(Error::protocol("too many roots in room key state"));
        }
        let mut roots = HashMap::new();
        for _ in 0..n {
            let k: KeyId = r.arr()?;
            roots.insert(k, r.arr()?);
        }
        let ledger = Ledger::read(&mut r)?;
        r.end()?;
        (self.history_fresh, self.seq, self.uses, self.steps) = (fresh, seq, uses, steps);
        (self.current, self.gen_root, self.holders, self.seen) = (current.filter(|c| lanes.contains_key(c)), gen_root, holders, seen);
        (self.entitled, self.verified) = (entitled, verified);
        (self.lanes, self.roots, self.ledger) = (lanes, roots, ledger);
        self.ahead_ix.clear();
        self.indexed.clear();
        Ok(())
    }

    /// The ids of up to `n` roots to keep: the current generation's first, then the newest.
    fn newest_roots(&self, n: usize) -> Vec<KeyId> {
        let mut roots: Vec<(bool, u64, KeyId)> =
            self.roots.keys().map(|g| (Some(*g) != self.gen_root, self.lanes.get(g).map_or(0, |l| l.created), *g)).collect();
        roots.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
        roots.into_iter().take(n).map(|(_, _, g)| g).collect()
    }

    /// Keeps what a member's keys can make this device hold to what it would keep on
    /// disk: past a quarter more than that, the oldest lanes and roots are let go (the
    /// current ones stay), and the links and answers worked out for them with them.
    fn keep_bounded(&mut self) {
        const TRIM_AT: usize = MAX_KEPT_LANES + MAX_KEPT_LANES / 4;
        let mut trimmed = false;
        if self.lanes.len() > TRIM_AT {
            let mut lanes: Vec<(bool, std::cmp::Reverse<u64>, KeyId)> =
                self.lanes.iter().map(|(k, l)| (Some(*k) != self.current, std::cmp::Reverse(l.created), *k)).collect();
            lanes.sort_unstable();
            for (_, _, k) in lanes.into_iter().skip(MAX_KEPT_LANES) {
                self.lanes.remove(&k);
            }
            trimmed = true;
        }
        if self.roots.len() > TRIM_AT {
            let keep: HashSet<KeyId> = self.newest_roots(MAX_KEPT_LANES).into_iter().collect();
            self.roots.retain(|k, _| keep.contains(k));
            trimmed = true;
        }
        if self.chained.len() > TRIM_AT {
            let (lanes, roots) = (&self.lanes, &self.roots);
            self.chained.retain(|k, _| lanes.contains_key(k) || roots.contains_key(k));
        }
        if self.ahead_memo.borrow().len() > TRIM_AT {
            self.ahead_memo.borrow_mut().clear();
        }
        if trimmed {
            self.ahead_ix.clear();
            self.indexed.clear();
        }
    }

    /// Index the lanes ahead of the current lane and the newest roots, once each.
    fn index(&mut self) -> Result<()> {
        let mut roots: Vec<(u64, KeyId)> = self.roots.keys().map(|g| (self.lanes.get(g).map_or(0, |l| l.created), *g)).collect();
        roots.sort_unstable_by(|a, b| b.cmp(a));
        let mut starts: Vec<KeyId> = self.current.into_iter().chain(self.gen_root).collect();
        starts.extend(roots.into_iter().map(|(_, g)| g));
        starts.truncate(MAX_INDEXED);
        if self.indexed.len() >= 2 * MAX_INDEXED {
            self.ahead_ix.clear();
            self.indexed.clear();
        }
        for s in starts {
            if self.indexed.contains(&s) {
                continue;
            }
            let mut l = match (self.lanes.get(&s), self.roots.get(&s)) {
                (Some(l), _) => l.key,
                (None, Some(r)) => lane_of(r)?,
                (None, None) => continue,
            };
            for n in 0..MAX_STEPS as u16 {
                self.ahead_ix.entry(key_id(&l)?).or_insert((s, n));
                l = step(&l)?;
            }
            self.indexed.insert(s);
        }
        Ok(())
    }

    /// The lane `kid` names: held, or ahead of the current lane or a root held.
    fn find_lane(&mut self, kid: &KeyId) -> Result<Option<[u8; 32]>> {
        if let Some(l) = self.lanes.get(kid) {
            return Ok(Some(l.key));
        }
        self.index()?;
        let Some(&(start, n)) = self.ahead_ix.get(kid) else { return Ok(None) };
        let (mut key, created, pos) = match (self.lanes.get(&start), self.roots.get(&start)) {
            (Some(l), _) => (l.key, l.created, l.pos.map(|(g, i)| (g, i + u32::from(n)))),
            (None, Some(r)) => (lane_of(r)?, 0, Some((start, u32::from(n)))),
            (None, None) => return Ok(None),
        };
        for _ in 0..n {
            key = step(&key)?;
        }
        if key_id(&key)? != *kid {
            return Ok(None);
        }
        self.lanes.insert(*kid, Lane { key, created, recipients_hash: [0; 32], holders: BTreeSet::new(), pos });
        Ok(Some(key))
    }

    fn open_copy(&self, from: u32, h: &RoomKeyHeader, sealed: &[u8]) -> Result<Secret> {
        let aad = copy_aad(&self.dev.space_id, self.room, &h.key_id, from, self.me());
        let s = self.dev.boxk.open(COPY_INFO, &aad, sealed)?;
        let mut key = [0u8; 32];
        match (s.first(), s.get(1..)) {
            (Some(0), Some(k)) if k.len() == 32 => {
                key.copy_from_slice(k);
                Ok(Secret::Lane(key))
            }
            (Some(1), Some(k)) if k.len() == 32 => {
                key.copy_from_slice(k);
                Ok(Secret::Root(key))
            }
            _ => Err(Error::crypto("a room key copy holds no key")),
        }
    }

    /// A `RoomKey` message the host says `from` sent. Refused unless the
    /// header verifies against `from`'s pinned key, `from` reads the room,
    /// and this device's copy (if any) opens to the key the header names.
    /// A header for a lane held, with no copy here, still has its recipient
    /// list checked.
    pub fn on_room_key(&mut self, now: u64, from: u32, msg: &RoomKeyMsg) -> Result<()> {
        if from == self.me() {
            return Ok(());
        }
        self.keep_bounded();
        let giver = self.readers.get(&from).ok_or_else(|| Error::crypto("a room key from someone who does not read the room"))?;
        let h = &msg.header;
        crate::identity::verify_ed25519(&giver.signing, &sign_payload(&self.dev.space_id, from, h), &msg.signature)?;
        if h.room != self.room {
            return Err(Error::protocol("a room key for another room"));
        }
        if h.created > now.saturating_add(MAX_SKEW_MS) {
            return Err(Error::protocol("a room key made in the future"));
        }
        if h.kind == KIND_GENERATION && !h.link.is_empty() {
            // The signed parent: a chain header naming another is refused.
            self.chained.entry(h.key_id).or_insert(h.parent);
        }
        let ids: BTreeSet<u32> = msg.copies.iter().map(|(m, _)| *m).collect();
        let own = match msg.copies.iter().find(|(m, _)| *m == self.me()) {
            Some((_, c)) => Some(self.open_copy(from, h, c)?),
            None => None,
        };
        let mismatch = || Error::crypto("a room key copy does not match its key id");
        let (lane, gen, pos) = match (h.kind, own) {
            (KIND_GENERATION, Some(Secret::Root(r))) => {
                let l = lane_of(&r)?;
                if key_id(&l)? != h.key_id {
                    return Err(mismatch());
                }
                self.roots.insert(h.key_id, r);
                (l, Some(h.key_id), Some((h.key_id, 0)))
            }
            (KIND_STEP, _) if self.lanes.contains_key(&h.parent) => {
                let parent = &self.lanes[&h.parent];
                let l = step(&parent.key)?;
                if key_id(&l)? != h.key_id {
                    return Err(mismatch());
                }
                (l, None, parent.pos.map(|(g, i)| (g, i + 1)))
            }
            (KIND_COPY, Some(Secret::Root(r))) => {
                let first = lane_of(&r)?;
                let (l, n) = walk_n(first, &h.key_id)?.ok_or_else(mismatch)?;
                let g = key_id(&first)?;
                self.roots.insert(g, r);
                let me = self.me();
                self.lanes.entry(g).or_insert(Lane { key: first, created: h.created, recipients_hash: [0; 32], holders: [from, me].into(), pos: Some((g, 0)) });
                (l, Some(g), Some((g, n)))
            }
            (_, Some(Secret::Lane(l))) => {
                if key_id(&l)? != h.key_id {
                    return Err(mismatch());
                }
                // Its generation's start is not known here: lanes stepped from it count from it.
                (l, None, Some((h.key_id, 0)))
            }
            (_, Some(Secret::Root(_))) => return Err(Error::crypto("a root given where only a lane may be")),
            (_, None) if self.lanes.contains_key(&h.key_id) => return self.note(h, from, &ids),
            (_, None) => return Ok(()),
        };
        self.store(h, lane, gen, pos, from, &ids)
    }

    /// The list behind a header's signed hash, from what it names (unsigned)
    /// and what this device checked before: kept only if it gives that hash.
    fn signed_list(&self, h: &RoomKeyHeader, giver: u32, ids: &BTreeSet<u32>) -> Result<Option<BTreeSet<u32>>> {
        let mut named = ids.clone();
        named.insert(giver);
        let mut grown = self.verified.clone().unwrap_or_default();
        grown.extend(&named);
        let mut paged = grown.clone();
        paged.extend(&self.unchecked);
        let readers: BTreeSet<u32> = self.readers.keys().copied().collect();
        for s in [named, grown, paged, readers] {
            if recipients_hash(&s)? == h.recipients_hash {
                return Ok(Some(s));
            }
        }
        Ok(None)
    }

    /// Check a verified header for a lane held against this device's view:
    /// for the current generation, anyone in its list who is not a reader is
    /// flagged and brings a new generation, and a list that does not check
    /// brings one before the next send.
    fn note(&mut self, h: &RoomKeyHeader, giver: u32, ids: &BTreeSet<u32>) -> Result<()> {
        let list = self.signed_list(h, giver, ids)?;
        if let (Some(l), Some(lane)) = (&list, self.lanes.get_mut(&h.key_id)) {
            lane.holders.extend(l);
        }
        let current = match self.current {
            Some(c) => c == h.key_id || self.same_gen(&c, &h.key_id)?,
            None => false,
        };
        if !current || self.checked.contains(&h.recipients_hash) {
            return Ok(());
        }
        let named = ids.iter().copied().chain([giver]);
        self.seen.extend(named.clone());
        self.flagged.extend(named.filter(|m| !self.readers.contains_key(m)));
        match list {
            Some(l) => {
                let strangers: Vec<u32> = l.iter().copied().filter(|m| !self.readers.contains_key(m)).collect();
                self.flagged.extend(&strangers);
                self.seen.extend(&strangers);
                self.holders.extend(&l);
                self.entitled.extend(l.iter().filter(|m| self.readers.contains_key(m)));
                self.checked.insert(h.recipients_hash);
                self.unchecked.clear();
                self.verified = Some(l);
            }
            None => {
                self.unchecked.extend(ids.iter().copied().chain([giver]));
                self.verified = None;
            }
        }
        Ok(())
    }

    /// Keep a lane that arrived, and make it current if it is the newest.
    fn store(&mut self, h: &RoomKeyHeader, key: [u8; 32], gen: Option<KeyId>, pos: Option<(KeyId, u32)>, giver: u32, ids: &BTreeSet<u32>) -> Result<()> {
        // A lane's time is the generation's: a later header cannot move it.
        let created = match self.lanes.get(&h.key_id) {
            Some(l) if l.created != 0 => l.created,
            _ if h.kind == KIND_STEP => self.lanes.get(&h.parent).map(|p| p.created).filter(|c| *c != 0).unwrap_or(h.created),
            _ => h.created,
        };
        let mut held: BTreeSet<u32> = [giver, self.me()].into();
        let mut pos = pos;
        if let Some(old) = self.lanes.get(&h.key_id) {
            held.extend(&old.holders);
            pos = old.pos.or(pos);
        }
        self.lanes.insert(h.key_id, Lane { key, created, recipients_hash: h.recipients_hash, holders: held, pos });
        self.wanted.remove(&h.key_id);
        let same = match self.current {
            Some(c) => c == h.key_id || self.same_gen(&c, &h.key_id)?,
            None => false,
        };
        let newer = match self.current {
            None => true,
            Some(c) => c != h.key_id && self.newer(&h.key_id, &c)?,
        };
        if newer && !same {
            self.seen = self.readers.keys().copied().collect();
            self.entitled = [self.me(), giver].into();
            self.holders = [self.me(), giver].into();
            self.verified = None;
            self.checked.clear();
            self.unchecked.clear();
            self.flagged.clear();
            self.uses = 0;
            self.steps = 0;
            self.gen_root = gen;
            if gen.is_some() {
                self.history_fresh = false;
            }
        } else if newer && h.kind == KIND_STEP {
            self.steps += 1;
        }
        if newer {
            self.current = Some(h.key_id);
        }
        if newer || same {
            // A root of the generation from before history was turned on is not given out.
            if gen.is_some() && !self.history_fresh {
                self.gen_root = gen;
            }
            self.holders.extend(ids.iter().copied().chain([giver]));
        }
        self.note(h, giver, ids)
    }

    /// Whether `b` is `a` or one of the lanes ahead of it.
    fn ahead(&self, a: &KeyId, b: &KeyId) -> Result<bool> {
        let Some(la) = self.lanes.get(a) else { return Ok(false) };
        if let (Some((ga, ia)), Some((gb, ib))) = (la.pos, self.lanes.get(b).and_then(|l| l.pos)) {
            if ga == gb {
                return Ok(ib >= ia && ((ib - ia) as usize) < MAX_STEPS);
            }
        }
        // A lane's id is its key's hash, so the answer never changes: a
        // header played back again costs a lookup, not a thousand hashes.
        if let Some(&r) = self.ahead_memo.borrow().get(&(*a, *b)) {
            return Ok(r);
        }
        let r = walk(la.key, b)?.is_some();
        let mut memo = self.ahead_memo.borrow_mut();
        if memo.len() >= MAX_KEPT_LANES {
            memo.clear();
        }
        memo.insert((*a, *b), r);
        Ok(r)
    }

    fn same_gen(&self, a: &KeyId, b: &KeyId) -> Result<bool> {
        let created = |k: &KeyId| self.lanes.get(k).map(|l| l.created);
        Ok(created(a) == created(b) && (self.ahead(a, b)? || self.ahead(b, a)?))
    }

    /// Whether `a` replaces `b` as the lane to send under: a later
    /// generation, a lane ahead in the same one, or, for two generations made
    /// in the same millisecond, the larger id, so every device picks the same.
    fn newer(&self, a: &KeyId, b: &KeyId) -> Result<bool> {
        let (Some(la), Some(lb)) = (self.lanes.get(a), self.lanes.get(b)) else { return Ok(false) };
        if la.created != lb.created {
            return Ok(la.created > lb.created);
        }
        if self.ahead(b, a)? {
            return Ok(true);
        }
        if self.ahead(a, b)? {
            return Ok(false);
        }
        Ok(a > b)
    }

    /// Older generation headers (from `ChainGet`), any order. Each link is
    /// opened with a root already held and must open to the root its parent
    /// names, so the walk goes back only. A generation has one parent: two
    /// headers naming different ones, or one other than its signed header
    /// named, are refused. Returns how many roots were gained.
    pub fn on_chain(&mut self, headers: &[RoomKeyHeader]) -> usize {
        let usable: Vec<&RoomKeyHeader> = headers.iter().filter(|h| h.kind == KIND_GENERATION && h.room == self.room && h.link.len() == LINK_LEN).collect();
        let mut parents: HashMap<KeyId, Option<KeyId>> = HashMap::new();
        for h in &usable {
            parents.entry(h.key_id).and_modify(|p| *p = p.filter(|p| *p == h.parent)).or_insert(Some(h.parent));
        }
        let mut gained = 0;
        loop {
            let mut progress = false;
            for h in &usable {
                if parents.get(&h.key_id) != Some(&Some(h.parent)) || self.chained.get(&h.key_id).is_some_and(|p| *p != h.parent) {
                    continue;
                }
                if self.roots.contains_key(&h.parent) {
                    continue;
                }
                let Some(r) = self.roots.get(&h.key_id) else { continue };
                let Ok(lk) = link_key(r) else { continue };
                let Ok(old) = sealed::aead_open(&lk, &link_aad(&h.key_id, &h.parent), &h.link) else { continue };
                let Ok(old) = <[u8; 32]>::try_from(old.as_slice()) else { continue };
                if lane_of(&old).and_then(|l| key_id(&l)).ok() != Some(h.parent) {
                    continue;
                }
                self.roots.insert(h.parent, old);
                self.chained.insert(h.key_id, h.parent);
                progress = true;
                gained += 1;
            }
            if !progress {
                break;
            }
        }
        gained
    }

    /// The full recipient list behind a key's signed hash. Returns those in
    /// it this device does not see as readers; for the current generation,
    /// that brings a new one, and for the current lane the list now checks.
    pub fn check_recipients(&mut self, kid: &KeyId, ids: &[u32]) -> Result<Vec<u32>> {
        let lane = self.lanes.get(kid).ok_or_else(|| Error::crypto("no such room key"))?;
        let ids: BTreeSet<u32> = ids.iter().copied().collect();
        let hash = recipients_hash(&ids)?;
        if hash != lane.recipients_hash {
            return Err(Error::crypto("a recipient list does not match its signed hash"));
        }
        let bad: Vec<u32> = ids.iter().copied().filter(|m| !self.readers.contains_key(m)).collect();
        self.flagged.extend(&bad);
        let current = match self.current {
            Some(c) => c == *kid || self.same_gen(&c, kid)?,
            None => false,
        };
        if current {
            self.seen.extend(&bad);
        }
        if self.current == Some(*kid) {
            self.entitled.extend(ids.iter().filter(|m| self.readers.contains_key(m)));
            self.holders.extend(&ids);
            self.checked.insert(hash);
            self.unchecked.clear();
            self.verified = Some(ids);
        }
        Ok(bad)
    }

    fn take_ask(&mut self, now: u64, m: u32) -> bool {
        if self.answered.get(&m).is_some_and(|t| now.saturating_sub(*t) < ANSWER_EVERY_MS) {
            return false;
        }
        self.answered.retain(|_, t| now.saturating_sub(*t) < ANSWER_EVERY_MS);
        self.answered.insert(m, now);
        true
    }

    /// `KeyNeeded {room, members}` from the host: copies for those this
    /// device sees as readers, each at most once a second.
    pub fn on_key_needed(&mut self, now: u64, members: &[u32]) -> Result<Vec<Out>> {
        if !self.readers.contains_key(&self.me()) {
            return Ok(Vec::new());
        }
        let mut ms = Vec::new();
        for m in members {
            if self.readers.contains_key(m) && self.take_ask(now, *m) {
                ms.push(*m);
            }
        }
        self.give(now, &ms, true)
    }

    /// `KeyAsk {room, key_id}` from `from`, a reader. The current key is
    /// given as [`Self::give`] gives it; an older lane only to someone this
    /// device knows was given it (or a lane before it in the same
    /// generation), since an older lane may be from before the asker could read.
    pub fn on_key_ask(&mut self, now: u64, from: u32, kid: &KeyId) -> Result<Vec<Out>> {
        if !self.readers.contains_key(&self.me()) || !self.readers.contains_key(&from) || from == self.me() {
            return Ok(Vec::new());
        }
        if !self.take_ask(now, from) {
            return Ok(Vec::new());
        }
        if self.current == Some(*kid) {
            return self.give(now, &[from], true);
        }
        let Some(lane) = self.lanes.get(kid).cloned() else { return Ok(Vec::new()) };
        let mut held = lane.holders.contains(&from);
        for (id, l) in &self.lanes {
            if held {
                break;
            }
            held = l.created == lane.created && l.holders.contains(&from) && self.ahead(id, kid)?;
        }
        if !held {
            return Ok(Vec::new());
        }
        let copies = self.copies(kid, &lane.key, None, &[from]);
        if copies.is_empty() {
            return Ok(Vec::new());
        }
        let header = self.header(KIND_COPY, *kid, [0; 16], lane.created, REASON_RESEND, &lane.holders, Vec::new())?;
        // Same holders: the signed hash stays the one the lane was given with.
        let header = RoomKeyHeader { recipients_count: lane.holders.len() as u32, recipients_hash: lane.recipients_hash, ..header };
        self.signed(header, copies)
    }

    /// Called now and then: asks again for missing keys (after 2 s, then
    /// waiting twice as long each time, for at most 5 minutes), and runs a
    /// moderator's proactive rotation, which stands down if a new key
    /// arrives first.
    pub fn tick(&mut self, now: u64) -> Result<Vec<Out>> {
        let mut out = Vec::new();
        let wanted: Vec<KeyId> = self.wanted.keys().copied().collect();
        let mut asked = false;
        for k in wanted {
            if self.find_lane(&k)?.is_some() {
                self.wanted.remove(&k);
                continue;
            }
            let Some(w) = self.wanted.get_mut(&k) else { continue };
            if w.first_ask.is_some_and(|t| now.saturating_sub(t) > WANT_FOR_MS) {
                self.wanted.remove(&k);
                continue;
            }
            if w.last_ask.is_some_and(|t| now.saturating_sub(t) < ASK_AGAIN_MS << w.asks.saturating_sub(1).min(4)) {
                continue;
            }
            w.first_ask.get_or_insert(now);
            w.last_ask = Some(now);
            w.asks += 1;
            out.push(Out::KeyAsk(k));
            asked = true;
        }
        if asked && self.history {
            if let Some(g) = self.gen_root.or_else(|| self.roots.keys().next().copied()) {
                out.push(Out::ChainGet(g));
            }
        }
        // Only a moderator holding the current key rotates: the reasons, which look at every
        // reader, are worked out only then.
        let due = self.moderator && self.current.is_some() && self.readers.contains_key(&self.me());
        match due.then(|| self.rotation_reason(now)).flatten() {
            None => self.rotate_at = None,
            Some(reason) => match self.rotate_at {
                None => self.rotate_at = Some(now.saturating_add((self.jitter)().min(PROACTIVE_MAX_MS))),
                Some(t) if now >= t => out.extend(self.rotate(now, reason)?),
                Some(_) => {}
            },
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::DeviceIdentity;
    use crate::sealed::{KIND_DELETE, KIND_EDIT, KIND_POST};

    const ROOM: u32 = 7;
    const T0: u64 = 1_000_000;

    struct Peer {
        info: ReaderInfo,
        ring: RoomRing,
    }

    fn device(space: &[u8], id: u32, bot: bool) -> (ReaderInfo, Arc<Device>) {
        let ident = Arc::new(DeviceIdentity::generate(false, format!("m{id}")).unwrap());
        let boxk = BoxKey::generate().unwrap();
        let info = ReaderInfo { id, signing: ident.public_key().to_vec(), box_public: boxk.public.clone(), host: false, bot };
        let dev = Arc::new(Device { space_id: space.to_vec(), id, boxk, sign: Box::new(move |p: &[u8]| ident.sign(p)) });
        (info, dev)
    }

    /// A hub of devices around one room, and a hostile host between them.
    struct Net {
        peers: Vec<Peer>,
        /// Every generation header the host saw, served on `ChainGet`.
        mailbox: Vec<RoomKeyHeader>,
        now: u64,
    }

    /// What the host hands `to` when `from` sends `msg`: as sent, dropped,
    /// repeated, re-attributed, changed or swapped for something else.
    type Relay<'a> = dyn FnMut(u32, u32, &RoomKeyMsg) -> Vec<(u32, RoomKeyMsg)> + 'a;

    fn honest(from: u32, _to: u32, m: &RoomKeyMsg) -> Vec<(u32, RoomKeyMsg)> {
        vec![(from, m.clone())]
    }

    impl Net {
        fn new(ids: &[(u32, bool)], history: bool) -> Self {
            let peers = ids
                .iter()
                .map(|(id, bot)| {
                    let (info, dev) = device(b"hub-1", *id, *bot);
                    let mut ring = RoomRing::new(dev, ROOM, history);
                    ring.set_jitter(|| 0);
                    Peer { info, ring }
                })
                .collect();
            Self { peers, mailbox: Vec::new(), now: T0 }
        }

        fn peer(&mut self, id: u32) -> &mut Peer {
            self.peers.iter_mut().find(|p| p.info.id == id).unwrap()
        }

        fn info(&self, id: u32) -> ReaderInfo {
            self.peers.iter().find(|p| p.info.id == id).unwrap().info.clone()
        }

        /// Every device's view of who reads the room.
        fn set_readers(&mut self, ids: &[u32]) {
            let infos: Vec<ReaderInfo> = ids.iter().map(|i| self.info(*i)).collect();
            for p in &mut self.peers {
                p.ring.set_readers(infos.clone());
            }
        }

        /// Pass every message to every other device, through the wire format
        /// and the relay, until nothing more is sent.
        fn settle(&mut self, mut queue: Vec<(u32, Out)>, relay: &mut Relay) {
            let mut rounds = 0;
            while let Some((from, out)) = queue.pop() {
                rounds += 1;
                assert!(rounds < 1000, "messages never stop");
                match out {
                    Out::RoomKey(m) => {
                        let m = RoomKeyMsg::decode(&m.encode()).unwrap();
                        if m.header.kind == KIND_GENERATION {
                            self.mailbox.push(m.header.clone());
                        }
                        for p in self.peers.iter_mut().filter(|p| p.info.id != from) {
                            for (f, m) in relay(from, p.info.id, &m) {
                                let _ = p.ring.on_room_key(self.now, f, &m);
                            }
                        }
                    }
                    Out::KeyAsk(k) => {
                        for p in self.peers.iter_mut().filter(|p| p.info.id != from) {
                            let id = p.info.id;
                            queue.extend(p.ring.on_key_ask(self.now, from, &k).unwrap().into_iter().map(|o| (id, o)));
                        }
                    }
                    Out::ChainGet(_) => {
                        let mailbox = self.mailbox.clone();
                        self.peer(from).ring.on_chain(&mailbox);
                    }
                }
            }
        }

        fn send_with(&mut self, from: u32, text: &str, relay: &mut Relay) -> Envelope {
            let now = self.now;
            let d = Draft { kind: KIND_POST, inner: text.as_bytes().to_vec(), ..Draft::default() };
            let (out, env) = self.peer(from).ring.send(now, &d).unwrap();
            self.settle(out.into_iter().map(|o| (from, o)).collect(), relay);
            Envelope::decode(&env.encode()).unwrap()
        }

        fn send(&mut self, from: u32, text: &str) -> Envelope {
            self.send_with(from, text, &mut honest)
        }

        fn open(&mut self, who: u32, from: u32, env: &Envelope) -> Result<Opened> {
            let signing = self.info(from).signing;
            self.peer(who).ring.open(&Sender { id: from, signing: &signing, manage_messages: false }, env)
        }

        fn reads(&mut self, who: u32, from: u32, env: &Envelope) -> bool {
            matches!(self.open(who, from, env), Ok(Opened::Plain(_)))
        }

        /// Every device ticks at `now` and what they send settles.
        fn tick_all(&mut self) {
            let now = self.now;
            let mut q = Vec::new();
            for p in &mut self.peers {
                let id = p.info.id;
                q.extend(p.ring.tick(now).unwrap().into_iter().map(|o| (id, o)));
            }
            self.settle(q, &mut honest);
        }
    }

    #[test]
    fn a_flood_of_old_keys_is_let_go_and_the_current_ones_stay() {
        let mut net = Net::new(&[(1, false), (2, false)], true);
        net.set_readers(&[1, 2]);
        let m1 = net.send(1, "before");
        assert!(net.reads(2, 1, &m1));
        let ring = &mut net.peer(2).ring;
        let (current, gen_root) = (ring.current.unwrap(), ring.gen_root.unwrap());
        for i in 0..(MAX_KEPT_LANES * 2) as u32 {
            let mut k: KeyId = Default::default();
            k[..4].copy_from_slice(&i.to_be_bytes());
            k[k.len() - 1] = 0xee;
            ring.lanes.insert(k, Lane { key: [1; 32], created: 1, recipients_hash: [0; 32], holders: BTreeSet::new(), pos: None });
            ring.roots.insert(k, [2; 32]);
            ring.chained.insert(k, k);
        }
        ring.keep_bounded();
        assert_eq!(ring.lanes.len(), MAX_KEPT_LANES);
        assert_eq!(ring.roots.len(), MAX_KEPT_LANES);
        assert!(ring.chained.len() <= MAX_KEPT_LANES * 2);
        assert!(ring.lanes.contains_key(&current) && ring.roots.contains_key(&gen_root));
        // What is saved keeps the current generation's root too.
        let saved = ring.save_state();
        let root = ring.roots[&gen_root];
        ring.roots.clear();
        ring.load_state(&saved).unwrap();
        assert_eq!(ring.roots.get(&gen_root), Some(&root));
        let m2 = net.send(1, "after");
        assert!(net.reads(2, 1, &m2));
    }

    #[test]
    fn only_readers_open_and_a_headless_host_cannot() {
        // 0 is the member of a headless host, 9 a member without VIEW. The
        // relay hands them everything anyway.
        let mut net = Net::new(&[(0, false), (1, false), (2, false), (3, false), (9, false)], false);
        net.set_readers(&[1, 2, 3]);
        let m = net.send(1, "hello");
        assert!(net.reads(2, 1, &m) && net.reads(3, 1, &m));
        for outsider in [0, 9] {
            assert!(matches!(net.open(outsider, 1, &m), Ok(Opened::NeedKey(_))), "{outsider} read the room");
        }
        // And asking does not help.
        net.now += 5000;
        net.tick_all();
        assert!(matches!(net.open(0, 1, &m), Ok(Opened::NeedKey(_))));
    }

    #[test]
    fn a_removed_reader_cannot_open_the_first_message_after() {
        let mut net = Net::new(&[(1, false), (2, false), (3, false)], true);
        net.set_readers(&[1, 2, 3]);
        let m1 = net.send(1, "before");
        assert!(net.reads(3, 1, &m1));
        net.set_readers(&[1, 2]);
        // 3 still holds its device and the host hands it everything.
        let infos = [1, 2, 3].map(|i| net.info(i));
        net.peer(3).ring.set_readers(infos);
        let m2 = net.send(2, "after");
        assert_ne!(m1.key_id, m2.key_id, "no new key after a removal");
        assert!(net.reads(1, 2, &m2));
        assert!(matches!(net.open(3, 2, &m2), Ok(Opened::NeedKey(_))), "a removed reader read on");
        // The chain does not take it forward either.
        let mailbox = net.mailbox.clone();
        assert_eq!(net.peer(3).ring.on_chain(&mailbox), 0);
        assert!(matches!(net.open(3, 2, &m2), Ok(Opened::NeedKey(_))));
    }

    #[test]
    fn a_newcomer_to_a_history_off_room_cannot_read_from_before() {
        let mut net = Net::new(&[(1, false), (2, false), (4, false), (9, false)], false);
        net.set_readers(&[1, 2]);
        let m1 = net.send(1, "before 4 came");
        net.set_readers(&[1, 2, 4]);
        // The host asks 2 for keys for 4 and for 9, who is no reader.
        let now = net.now;
        let out = net.peer(2).ring.on_key_needed(now, &[4, 9]).unwrap();
        net.settle(out.into_iter().map(|o| (2, o)).collect(), &mut honest);
        let m2 = net.send(1, "after");
        assert!(net.reads(4, 1, &m2), "the newcomer cannot read");
        assert!(net.reads(2, 1, &m2), "an old reader did not hash forward");
        assert!(!net.reads(9, 1, &m2));
        // Handed the older message, and asking for its key, 4 gets nothing.
        assert!(matches!(net.open(4, 1, &m1), Ok(Opened::NeedKey(_))));
        net.now += 5000;
        net.tick_all();
        assert!(matches!(net.open(4, 1, &m1), Ok(Opened::NeedKey(_))), "a newcomer read from before it joined");
    }

    #[test]
    fn a_newcomer_to_a_history_on_room_walks_the_chain() {
        let mut net = Net::new(&[(1, false), (2, false), (3, false), (5, false)], true);
        net.set_readers(&[1, 2, 3]);
        let m1 = net.send(1, "generation one");
        net.set_readers(&[1, 2]);
        let m2 = net.send(1, "generation two");
        assert_ne!(m1.key_id, m2.key_id);
        net.set_readers(&[1, 2, 5]);
        // 5 is in no signed list of generation two: 2 makes a new one for it,
        // seen by everyone, rather than handing it that generation's root alone.
        let m3 = net.send(2, "with 5");
        assert_ne!(m3.key_id, m2.key_id);
        assert!(net.reads(5, 2, &m3), "the newcomer cannot read this generation");
        assert!(matches!(net.open(5, 1, &m1), Ok(Opened::NeedKey(_))));
        // It asks, walks back through the chain, and reads.
        net.now += 5000;
        net.tick_all();
        assert!(net.reads(5, 1, &m2) && net.reads(5, 1, &m1), "the newcomer could not walk back");
        // 3, removed before generation two, cannot walk forward.
        let mailbox = net.mailbox.clone();
        net.peer(3).ring.on_chain(&mailbox);
        assert!(!net.reads(3, 1, &m2) && !net.reads(3, 2, &m3));
    }

    #[test]
    fn a_bot_cannot_open_anything_from_before_it_became_a_reader() {
        let mut net = Net::new(&[(1, false), (2, false), (6, true)], true);
        net.set_readers(&[1, 2]);
        let m1 = net.send(1, "private");
        net.set_readers(&[1, 2, 6]);
        let m2 = net.send(1, "the bot reads this");
        assert!(net.reads(6, 1, &m2) && net.reads(2, 1, &m2));
        net.now += 5000;
        net.tick_all();
        assert!(matches!(net.open(6, 1, &m1), Ok(Opened::NeedKey(_))), "a bot read from before it came");
    }

    #[test]
    fn forgery_fails_for_any_change_another_author_or_another_hub() {
        let mut net = Net::new(&[(1, false), (2, false), (3, false)], false);
        net.set_readers(&[1, 2, 3]);
        let d = Draft { kind: KIND_POST, mentions: vec![2], inner: b"hi".to_vec(), ..Draft::default() };
        let now = net.now;
        let (out, m) = net.peer(1).ring.send(now, &d).unwrap();
        net.settle(out.into_iter().map(|o| (1, o)).collect(), &mut honest);
        let mut bent: Vec<Envelope> = Vec::new();
        let mut change = |f: &dyn Fn(&mut Envelope)| {
            let mut e = m.clone();
            f(&mut e);
            bent.push(e);
        };
        change(&|e| e.room = 8);
        change(&|e| e.kind = KIND_EDIT);
        change(&|e| e.target = [1; 16]);
        change(&|e| e.mentions = vec![3]);
        change(&|e| e.everyone = true);
        change(&|e| e.key_id[0] ^= 1);
        change(&|e| e.sealed[0] ^= 1);
        change(&|e| e.ts_ms += 1);
        change(&|e| e.sender_seq += 1);
        for e in &bent {
            assert!(net.open(2, 1, e).is_err(), "a changed message opened: {e:?}");
        }
        // Passed off as 3's, by name or with 3's key.
        assert!(net.open(2, 3, &m).is_err());
        let k1 = net.info(1).signing;
        assert!(net.peer(2).ring.open(&Sender { id: 3, signing: &k1, manage_messages: false }, &m).is_err());
        // Played into another hub.
        let (info, dev) = device(b"hub-2", 2, false);
        let mut other = RoomRing::new(dev, ROOM, false);
        other.set_readers([info]);
        assert!(other.open(&Sender { id: 1, signing: &k1, manage_messages: false }, &m).is_err());
        assert!(m.verify(b"hub-2", 1, &k1).is_err());
        // The real one still opens.
        assert!(net.reads(2, 1, &m));
    }

    #[test]
    fn a_room_key_from_someone_who_is_not_a_reader_is_refused() {
        let mut net = Net::new(&[(1, false), (2, false), (9, false)], false);
        net.set_readers(&[1, 2]);
        // 9 believes it reads, and makes a key.
        let infos = [1, 2, 9].map(|i| net.info(i));
        net.peer(9).ring.set_readers(infos);
        let now = net.now;
        let out = net.peer(9).ring.prepare_send(now).unwrap();
        let Out::RoomKey(msg) = &out[0] else { panic!() };
        assert!(net.peer(2).ring.on_room_key(now, 9, msg).is_err());
        // Re-attributed to reader 1, its signature fails.
        assert!(net.peer(2).ring.on_room_key(now, 1, msg).is_err());
        assert!(net.peer(2).ring.current().is_none());
    }

    #[test]
    fn the_host_keeps_a_key_only_signed_by_its_giver_and_not_from_ahead() {
        let mut net = Net::new(&[(1, false), (2, false)], false);
        net.set_readers(&[1, 2]);
        let now = net.now;
        let out = net.peer(1).ring.prepare_send(now).unwrap();
        let Out::RoomKey(msg) = &out[0] else { panic!() };
        let (one, two) = (net.info(1).signing, net.info(2).signing);
        assert!(msg.signed_by(b"hub-1", 1, &one, now));
        assert!(!msg.signed_by(b"hub-1", 2, &two, now), "taken as another giver's");
        assert!(!msg.signed_by(b"hub-2", 1, &one, now), "taken in another hub");
        let mut ahead = msg.clone();
        ahead.header.created = u64::MAX;
        assert!(!ahead.signed_by(b"hub-1", 1, &one, now), "a changed header was taken");
        assert!(!msg.signed_by(b"hub-1", 1, &one, msg.header.created.saturating_sub(MAX_SKEW_MS + 1)), "a key made ahead was taken");
    }

    #[test]
    fn a_copy_that_does_not_match_its_key_id_is_refused() {
        let mut net = Net::new(&[(1, false), (2, false)], false);
        net.set_readers(&[1, 2]);
        let r1 = &net.peer(1).ring;
        let lane = [5u8; 32];
        let claimed = key_id(&[6u8; 32]).unwrap();
        let copies = r1.copies(&claimed, &lane, None, &[2]);
        let header = r1.header(KIND_GENERATION, claimed, [0; 16], T0, REASON_FIRST, &[1, 2].into(), Vec::new()).unwrap();
        let out = r1.signed(header, copies).unwrap();
        let Out::RoomKey(msg) = &out[0] else { panic!() };
        assert!(net.peer(2).ring.on_room_key(T0, 1, msg).is_err());
        assert!(net.peer(2).ring.current().is_none());
    }

    #[test]
    fn a_repeated_message_is_dropped() {
        let mut net = Net::new(&[(1, false), (2, false)], false);
        net.set_readers(&[1, 2]);
        let m = net.send(1, "once");
        assert!(net.reads(2, 1, &m));
        assert!(matches!(net.open(2, 1, &m), Err(Error::Replay)));
    }

    fn sealed_as(net: &mut Net, from: u32, kind: u8, target: [u8; 16]) -> Envelope {
        let now = net.now;
        let d = Draft { kind, target, inner: b"x".to_vec(), ..Draft::default() };
        let (out, env) = net.peer(from).ring.send(now, &d).unwrap();
        net.settle(out.into_iter().map(|o| (from, o)).collect(), &mut honest);
        env
    }

    #[test]
    fn edits_only_from_the_author_and_never_older() {
        let mut net = Net::new(&[(1, false), (2, false), (3, false)], false);
        net.set_readers(&[1, 2, 3]);
        let post = net.send(1, "draft");
        assert!(net.reads(3, 1, &post));
        let by_other = sealed_as(&mut net, 2, KIND_EDIT, post.msg_id);
        assert!(net.open(3, 2, &by_other).is_err(), "someone else edited the message");
        let e1 = sealed_as(&mut net, 1, KIND_EDIT, post.msg_id);
        let e2 = sealed_as(&mut net, 1, KIND_EDIT, post.msg_id);
        assert!(net.reads(3, 1, &e2));
        assert!(matches!(net.open(3, 1, &e1), Err(Error::Stale)), "an old edit applied over a newer one");
        assert!(matches!(net.open(3, 1, &e2), Err(Error::Replay)));
    }

    #[test]
    fn a_delete_needs_a_signature_and_the_permission() {
        let mut net = Net::new(&[(1, false), (2, false), (3, false)], false);
        net.set_readers(&[1, 2, 3]);
        let post = net.send(1, "keep me");
        assert!(net.reads(3, 1, &post));
        let now = net.now;
        let d = Draft { kind: KIND_DELETE, target: post.msg_id, ..Draft::default() };
        let (_, del) = net.peer(2).ring.send(now, &d).unwrap();
        assert!(del.sealed.is_empty());
        let mut unsigned = del.clone();
        unsigned.signature.clear();
        assert!(Envelope::decode(&unsigned.encode()).is_err());
        assert!(net.open(3, 2, &unsigned).is_err(), "an unsigned delete was taken");
        assert!(net.open(3, 2, &del).is_err(), "a delete without the permission was taken");
        let k2 = net.info(2).signing;
        let ok = net.peer(3).ring.open(&Sender { id: 2, signing: &k2, manage_messages: true }, &del).unwrap();
        assert_eq!(ok, Opened::Plain(Vec::new()));
    }

    #[test]
    fn a_withheld_key_is_asked_for_again() {
        let mut net = Net::new(&[(1, false), (2, false)], false);
        net.set_readers(&[1, 2]);
        // The host drops every copy for 2.
        let mut withhold = |from: u32, to: u32, m: &RoomKeyMsg| if to == 2 { Vec::new() } else { vec![(from, m.clone())] };
        let m = net.send_with(1, "hello", &mut withhold);
        assert!(matches!(net.open(2, 1, &m), Ok(Opened::NeedKey(_))));
        let now = net.now;
        let ask = net.peer(2).ring.tick(now).unwrap();
        assert!(ask.iter().any(|o| matches!(o, Out::KeyAsk(k) if *k == m.key_id)));
        // That ask is lost too. Not asked again at once, but 2 s later.
        assert!(net.peer(2).ring.tick(now + 500).unwrap().is_empty());
        net.now += ASK_AGAIN_MS;
        net.tick_all();
        assert!(net.reads(2, 1, &m), "the key never arrived");
    }

    #[test]
    fn a_reader_whose_box_key_came_late_gets_the_lane_it_missed() {
        let mut net = Net::new(&[(1, false), (2, false)], false);
        let mut late = net.info(2);
        late.box_public.clear();
        let one = net.info(1);
        net.peer(1).ring.set_readers([one.clone(), late]);
        let m = net.send(1, "said while 2 had no box key");
        net.set_readers(&[1, 2]);
        let now = net.now;
        let out = net.peer(1).ring.on_key_needed(now, &[2]).unwrap();
        net.settle(out.into_iter().map(|o| (1, o)).collect(), &mut honest);
        assert!(net.reads(2, 1, &m), "a reader from the start was given only a step past it");
    }

    #[test]
    fn an_older_lane_is_given_again_only_to_who_held_it() {
        let mut net = Net::new(&[(1, false), (2, false), (3, false)], false);
        net.set_readers(&[1, 2]);
        let old = net.send(1, "before 3");
        // 3 comes in: a forward-only step, so the old lane is no longer current.
        net.set_readers(&[1, 2, 3]);
        let new = net.send(1, "with 3");
        assert_ne!(new.key_id, old.key_id);
        let now = net.now;
        assert!(net.peer(1).ring.on_key_ask(now, 3, &old.key_id).unwrap().is_empty(), "a newcomer got a lane from before it");
        assert_eq!(net.peer(1).ring.on_key_ask(now, 2, &old.key_id).unwrap().len(), 1, "a holder could not get its lane again");
    }

    #[test]
    fn a_rings_state_survives_a_restart_and_repeats_stay_refused() {
        let mut net = Net::new(&[(1, false), (2, false)], false);
        net.set_readers(&[1, 2]);
        let m = net.send(1, "kept");
        assert!(net.reads(2, 1, &m));
        let saved = net.peer(2).ring.save_state();
        let dev = net.peer(2).ring.dev.clone();
        let mut again = RoomRing::new(dev, ROOM, false);
        again.load_state(&saved).unwrap();
        again.set_readers([net.info(1), net.info(2)]);
        let signing = net.info(1).signing;
        let s = Sender { id: 1, signing: &signing, manage_messages: false };
        assert!(matches!(again.open(&s, &m), Err(Error::Replay)), "a repeat opened after a restart");
        assert!(matches!(again.open_history(&s, &m), Ok(Opened::Plain(_))), "history no longer opens");
        assert_eq!(again.seq(), net.peer(2).ring.seq());
        // Bad state is refused whole.
        for n in 0..saved.len() {
            assert!(again.load_state(&saved[..n]).is_err());
        }
    }

    #[test]
    fn a_full_ledger_forgets_the_oldest_and_refuses_older_than_it_forgot() {
        let id = DeviceIdentity::generate(false, "a").unwrap();
        let mut l = Ledger::default();
        let seal = |ts: u64| {
            let d = Draft { kind: KIND_POST, inner: b"x".to_vec(), ..Draft::default() };
            Envelope::seal_with_lane(b"hub", 1, ROOM, ts, ts, [3; 16], &[9; 32], &d, &|p| id.sign(p)).unwrap()
        };
        let first = seal(1);
        l.admit(1, false, &first).unwrap();
        for ts in 2..=(crate::sealed::MAX_LEDGER as u64 + 1) {
            let mut e = first.clone();
            e.msg_id[..8].copy_from_slice(&ts.to_be_bytes());
            e.ts_ms = ts;
            l.admit(1, false, &e).unwrap();
        }
        assert!(l.author(&first.msg_id).is_none(), "the oldest was kept");
        assert!(matches!(l.admit(1, false, &first), Err(Error::Replay)), "a forgotten message came back");
        let mut out = Vec::new();
        l.encode(&mut out);
        let back = Ledger::read(&mut Cursor::new(&out)).unwrap();
        assert!(back.author(&first.msg_id).is_none());
    }

    #[test]
    fn a_recipient_who_is_not_a_reader_is_flagged() {
        let mut net = Net::new(&[(1, false), (2, false), (9, false)], false);
        net.set_readers(&[1, 2]);
        // The host told 1 that 9 reads too.
        let infos = [1, 2, 9].map(|i| net.info(i));
        net.peer(1).ring.set_readers(infos);
        let m = net.send(1, "who else reads?");
        let r2 = &mut net.peer(2).ring;
        assert!(r2.flagged().contains(&9));
        assert!(r2.needs_rotation(T0), "a key 9 holds is kept");
        assert_eq!(r2.check_recipients(&m.key_id, &[1, 2, 9]).unwrap(), vec![9]);
        assert!(r2.check_recipients(&m.key_id, &[1, 2]).is_err(), "a list that does not match the hash was taken");
    }

    #[test]
    fn two_concurrent_rotations_both_open() {
        let mut net = Net::new(&[(1, false), (2, false), (3, false)], false);
        net.set_readers(&[1, 2, 3]);
        let _ = net.send(1, "first");
        net.set_readers(&[1, 2]);
        let now = net.now;
        // Both rotate before either hears of the other.
        let d = Draft { kind: KIND_POST, inner: b"a".to_vec(), ..Draft::default() };
        let (o1, a) = net.peer(1).ring.send(now, &d).unwrap();
        let (o2, b) = net.peer(2).ring.send(now + 1, &d).unwrap();
        assert_ne!(a.key_id, b.key_id);
        let mut q: Vec<(u32, Out)> = o1.into_iter().map(|o| (1, o)).collect();
        q.extend(o2.into_iter().map(|o| (2, o)));
        net.settle(q, &mut honest);
        assert!(net.reads(2, 1, &a) && net.reads(1, 2, &b));
        assert!(!net.reads(3, 1, &a) && !net.reads(3, 2, &b));
        assert_eq!(net.peer(1).ring.current(), net.peer(2).ring.current(), "the two never settled on one key");
    }

    #[test]
    fn one_bad_box_key_does_not_stop_a_rotation() {
        let mut net = Net::new(&[(1, false), (2, false), (3, false), (4, false)], false);
        net.peer(4).info.box_public = vec![0; seal::PUBLIC_LEN];
        net.set_readers(&[1, 2, 3, 4]);
        let m = net.send(1, "hello");
        assert!(net.reads(2, 1, &m) && net.reads(3, 1, &m));
        net.set_readers(&[1, 2, 4]);
        let m2 = net.send(1, "after 3 left");
        assert_ne!(m.key_id, m2.key_id);
        assert!(net.reads(2, 1, &m2) && !net.reads(3, 1, &m2));
    }

    #[test]
    fn a_moderator_rotates_after_a_delay_and_stands_down_for_a_newer_key() {
        let mut net = Net::new(&[(1, false), (2, false), (3, false)], false);
        net.set_readers(&[1, 2, 3]);
        let _ = net.send(1, "first");
        net.peer(2).ring.set_moderator(true);
        net.peer(2).ring.set_jitter(|| 4000);
        net.set_readers(&[1, 2]);
        let now = net.now;
        assert!(net.peer(2).ring.tick(now).unwrap().is_empty(), "rotated without waiting");
        let out = net.peer(2).ring.tick(now + 4000).unwrap();
        assert!(out.iter().any(|o| matches!(o, Out::RoomKey(m) if m.header.kind == KIND_GENERATION)));

        // Again, but 1 sends (rotating lazily) before 2's wait is over.
        net.settle(out.into_iter().map(|o| (2, o)).collect(), &mut honest);
        // Someone else leaves.
        net.peer(1).ring.seen.insert(42);
        net.peer(2).ring.seen.insert(42);
        assert!(net.peer(2).ring.tick(now + 5000).unwrap().is_empty());
        net.now = now + 5001;
        let _ = net.send(1, "lazy");
        assert!(!net.peer(2).ring.needs_rotation(now + 5001));
        assert!(net.peer(2).ring.tick(now + 20_000).unwrap().is_empty(), "rotated after a new key arrived");
    }

    #[test]
    fn a_hostile_relay_gives_nothing_away_and_asking_recovers() {
        let mut net = Net::new(&[(1, false), (2, false), (3, false), (4, false), (9, false)], true);
        net.set_readers(&[1, 2, 3, 4]);
        let first = net.send(1, "first");
        net.set_readers(&[1, 2, 3]);
        let infos = [1, 2, 3, 4, 9].map(|i| net.info(i));
        net.peer(9).ring.set_readers(infos);
        // Every message is repeated, re-attributed to another reader, its
        // copies swapped between members and handed to the removed 4 and the
        // outsider 9; 2's own copy is dropped, and 9's own key is injected.
        let injected = {
            let now = net.now;
            let out = net.peer(9).ring.prepare_send(now).unwrap();
            let Out::RoomKey(m) = &out[0] else { panic!() };
            m.clone()
        };
        let mut chaos = |from: u32, to: u32, m: &RoomKeyMsg| {
            let mut swapped = m.clone();
            let ids: Vec<u32> = swapped.copies.iter().map(|(i, _)| *i).collect();
            for (n, c) in swapped.copies.iter_mut().enumerate() {
                c.0 = ids[(n + 1) % ids.len()];
            }
            let mut dropped = m.clone();
            dropped.copies.retain(|(i, _)| *i != 2);
            vec![(9, injected.clone()), (from % 3 + 1, m.clone()), (from, swapped), (from, dropped.clone()), (from, dropped)]
                .into_iter()
                .filter(|(_, x)| to != 2 || x.copies.iter().all(|(i, _)| *i != 2))
                .collect()
        };
        let m = net.send_with(1, "after 4 left", &mut chaos);
        assert!(net.reads(3, 1, &m));
        for outsider in [4, 9] {
            assert!(!net.reads(outsider, 1, &m), "{outsider} read through the relay");
        }
        assert!(matches!(net.open(2, 1, &m), Ok(Opened::NeedKey(_))));
        assert_ne!(net.peer(3).ring.current(), Some(injected.header.key_id), "a key from an outsider was taken");
        net.now += ASK_AGAIN_MS;
        net.tick_all();
        assert!(net.reads(2, 1, &m), "asking did not recover the dropped key");
        assert!(net.reads(2, 1, &first));
    }

    /// A relay that hands every key message on and keeps a copy of each.
    fn keeping(kept: &mut Vec<RoomKeyMsg>) -> impl FnMut(u32, u32, &RoomKeyMsg) -> Vec<(u32, RoomKeyMsg)> + '_ {
        move |from, _to, m| {
            kept.push(m.clone());
            vec![(from, m.clone())]
        }
    }

    #[test]
    fn an_unsigned_copy_id_does_not_make_a_holder() {
        let mut net = Net::new(&[(1, false), (2, false), (3, false), (9, false)], false);
        net.set_readers(&[1, 2, 3]);
        let mut kept = Vec::new();
        let m = net.send_with(1, "before 9", &mut keeping(&mut kept));
        // The host admits its puppet 9, tells only 2, and replays 1's key to 2
        // with a junk copy entry naming 9.
        let infos = [1, 2, 3, 9].map(|i| net.info(i));
        net.peer(2).ring.set_readers(infos.clone());
        net.peer(9).ring.set_readers(infos);
        let mut replay = kept[0].clone();
        replay.copies.push((9, vec![0; 40]));
        let now = net.now;
        let _ = net.peer(2).ring.on_room_key(now, 1, &replay);
        let out = net.peer(2).ring.on_key_needed(now, &[9]).unwrap();
        net.settle(out.into_iter().map(|o| (2, o)).collect(), &mut honest);
        assert!(!net.reads(9, 1, &m), "a newcomer was given the lane from before it came");
        // 1 sees 9 in the step's signed list and moves on without it.
        assert!(net.peer(1).ring.flagged().contains(&9));
        let after = net.send(1, "after");
        assert!(!net.reads(9, 1, &after));
    }

    /// 3 is removed, but the host keeps it in 2's reader list, and strips its
    /// copy ids from what the others get.
    fn removal_hidden_from_one(history: bool) {
        let mut net = Net::new(&[(1, false), (2, false), (3, false)], history);
        net.set_readers(&[1, 2, 3]);
        let _ = net.send(1, "before");
        net.set_readers(&[1, 2]);
        let all = [1, 2, 3].map(|i| net.info(i));
        net.peer(2).ring.set_readers(all.clone());
        net.peer(3).ring.set_readers(all);
        let mut strip = |from: u32, to: u32, m: &RoomKeyMsg| {
            let mut m = m.clone();
            if to != 3 {
                m.copies.retain(|(i, _)| *i != 3);
            }
            vec![(from, m)]
        };
        let g2 = net.send_with(1, "3 is gone", &mut strip);
        assert!(!net.reads(3, 1, &g2));
        // 2 sends, and hands 3 something.
        let _ = net.send_with(2, "2 thinks 3 reads", &mut strip);
        let m = net.send_with(1, "after", &mut strip);
        assert!(net.reads(2, 1, &m));
        assert!(!net.reads(3, 1, &m), "a removal hidden from one member let the removed one read the others");
    }

    #[test]
    fn a_removal_hidden_from_one_reader_does_not_reach_the_others_history_off() {
        removal_hidden_from_one(false);
    }

    #[test]
    fn a_removal_hidden_from_one_reader_does_not_reach_the_others_history_on() {
        removal_hidden_from_one(true);
    }

    #[test]
    fn a_late_device_handed_an_old_key_with_a_copy_id_stripped_rotates() {
        let mut net = Net::new(&[(1, false), (2, false), (3, false), (4, false)], false);
        net.set_readers(&[1, 2, 3, 4]);
        // 4 is offline: it gets nothing now.
        let mut kept = Vec::new();
        let mut keep = |from: u32, to: u32, m: &RoomKeyMsg| {
            kept.push(m.clone());
            if to == 4 { Vec::new() } else { vec![(from, m.clone())] }
        };
        let _ = net.send_with(1, "3 still reads", &mut keep);
        net.set_readers(&[1, 2, 4]);
        let infos = [1, 2, 3, 4].map(|i| net.info(i));
        net.peer(3).ring.set_readers(infos);
        // 4 comes back and drains its mailbox, 3's copy id taken out.
        let mut old = kept[0].clone();
        old.copies.retain(|(i, _)| *i != 3);
        let now = net.now;
        net.peer(4).ring.on_room_key(now, 1, &old).unwrap();
        let m = net.send(4, "after 3 left");
        assert_ne!(m.key_id, old.header.key_id, "sent under a key whose recipient list did not check");
        assert!(!net.reads(3, 4, &m));
        assert!(net.reads(1, 4, &m));
    }

    #[test]
    fn turning_history_on_does_not_open_what_was_said_while_it_was_off() {
        let mut net = Net::new(&[(1, false), (2, false), (5, false)], false);
        net.set_readers(&[1, 2]);
        let m0 = net.send(1, "said with history off");
        // History goes on, with a host time from before the key was made.
        for p in &mut net.peers {
            p.ring.set_history(true, 0);
        }
        net.set_readers(&[1, 2, 5]);
        let now = net.now;
        let out = net.peer(1).ring.on_key_needed(now, &[5]).unwrap();
        net.settle(out.into_iter().map(|o| (1, o)).collect(), &mut honest);
        let m1 = net.send(1, "history on");
        assert_ne!(m1.key_id, m0.key_id);
        assert!(net.reads(5, 1, &m1));
        net.now += 5000;
        net.tick_all();
        assert!(matches!(net.open(5, 1, &m0), Ok(Opened::NeedKey(_))), "history from before it was on opened");
        assert!(net.mailbox.iter().all(|h| h.link.is_empty()), "a link back past history being turned on");
    }

    #[test]
    fn unobtainable_key_ids_do_not_keep_real_ones_out() {
        let mut net = Net::new(&[(1, false), (2, false)], true);
        net.set_readers(&[1, 2]);
        let now = net.now;
        let signer = net.peer(1).ring.dev.clone();
        for n in 0..(MAX_WANTED as u64 + 50) {
            let d = Draft { kind: KIND_POST, inner: b"junk".to_vec(), ..Draft::default() };
            let mut kid = [0u8; 16];
            kid[..8].copy_from_slice(&n.to_be_bytes());
            let e = Envelope::seal_with_lane(b"hub-1", 1, ROOM, now, n + 1, kid, &[7; 32], &d, &*signer.sign).unwrap();
            assert!(matches!(net.open(2, 1, &e), Ok(Opened::NeedKey(_))));
        }
        let mut withhold = |from: u32, to: u32, m: &RoomKeyMsg| if to == 2 { Vec::new() } else { vec![(from, m.clone())] };
        let real = net.send_with(1, "real", &mut withhold);
        assert!(matches!(net.open(2, 1, &real), Ok(Opened::NeedKey(_))));
        let out = net.peer(2).ring.tick(now).unwrap();
        assert!(out.iter().any(|o| matches!(o, Out::KeyAsk(k) if *k == real.key_id)), "a real key was kept out by junk");
        assert!(out.iter().filter(|o| matches!(o, Out::ChainGet(_))).count() <= 1, "one chain ask per missing key");
        // A key no one gives is given up on.
        let _ = net.peer(2).ring.tick(now + WANT_FOR_MS + 1).unwrap();
        assert!(net.peer(2).ring.wanted.is_empty());
    }

    #[test]
    fn a_later_header_does_not_move_a_lanes_time() {
        let mut net = Net::new(&[(1, false), (2, false)], false);
        net.now = 30 * DAY_MS;
        net.set_readers(&[1, 2]);
        let _ = net.send(1, "hello");
        let r1 = &net.peer(1).ring;
        let cur = r1.current().unwrap();
        let lane = r1.lanes[&cur].key;
        let copies = r1.copies(&cur, &lane, None, &[2]);
        // A copy of the current lane, signed as made long ago.
        let header = r1.header(KIND_COPY, cur, [0; 16], 1, REASON_RESEND, &[1, 2].into(), Vec::new()).unwrap();
        let out = r1.signed(header, copies).unwrap();
        let Out::RoomKey(msg) = &out[0] else { panic!() };
        let now = net.now;
        net.peer(2).ring.on_room_key(now, 1, msg).unwrap();
        assert!(!net.peer(2).ring.needs_rotation(now), "a re-sent copy made the key look old");
    }

    #[test]
    fn a_played_back_step_header_is_compared_without_hashing() {
        let mut net = Net::new(&[(1, false), (2, false), (4, false), (5, false)], false);
        net.set_readers(&[1, 2]);
        let _ = net.send(1, "first");
        let mut steps = Vec::new();
        for (n, readers) in [(4u32, vec![1, 2, 4]), (5, vec![1, 2, 4, 5])] {
            net.set_readers(&readers);
            let now = net.now;
            let out = net.peer(1).ring.on_key_needed(now, &[n]).unwrap();
            steps.extend(out.iter().filter_map(|o| match o {
                Out::RoomKey(m) if m.header.kind == KIND_STEP => Some(m.clone()),
                _ => None,
            }));
            net.settle(out.into_iter().map(|o| (1, o)).collect(), &mut honest);
        }
        assert_eq!(steps.len(), 2);
        let now = net.now;
        let two = &mut net.peer(2).ring;
        let cur = two.current();
        // The host plays back the first step's real header.
        two.on_room_key(now, 1, &steps[0]).unwrap();
        assert_eq!(two.current(), cur, "an older lane became current");
        assert!(two.ahead_memo.borrow().is_empty(), "lanes of one generation were compared by hashing");
    }

    #[test]
    fn a_removed_member_cannot_post_under_a_key_it_still_holds() {
        let mut net = Net::new(&[(1, false), (2, false), (3, false)], false);
        net.set_readers(&[1, 2, 3]);
        let _ = net.send(1, "before");
        net.set_readers(&[1, 2]);
        let infos = [1, 2, 3].map(|i| net.info(i));
        net.peer(3).ring.set_readers(infos);
        let now = net.now;
        let d = Draft { kind: KIND_POST, inner: b"still here".to_vec(), ..Draft::default() };
        let (_, m) = net.peer(3).ring.send(now, &d).unwrap();
        assert!(net.open(1, 3, &m).is_err(), "a removed member's post was taken");
    }

    #[test]
    fn links_use_their_own_key_and_a_generation_has_one_parent() {
        let mut net = Net::new(&[(1, false), (2, false), (3, false), (5, false)], true);
        net.set_readers(&[1, 2, 3]);
        let _ = net.send(1, "one");
        net.set_readers(&[1, 2]);
        let m2 = net.send(1, "two");
        let g2 = m2.key_id;
        let real = net.mailbox.iter().find(|h| h.key_id == g2).unwrap().clone();
        let r2 = net.peer(2).ring.roots[&g2];
        assert!(sealed::aead_open(&r2, &link_aad(&g2, &real.parent), &real.link).is_err(), "a link sealed with the root itself");
        // 2, a reader of generation two, forges a second link for it to a root of its own.
        let other = [8u8; 32];
        let p = key_id(&lane_of(&other).unwrap()).unwrap();
        let link = sealed::aead_seal(&link_key(&r2).unwrap(), &link_aad(&g2, &p), &other).unwrap();
        let forged = RoomKeyHeader { parent: p, link, ..real.clone() };
        net.set_readers(&[1, 2, 5]);
        let _ = net.send(2, "with 5");
        let mut chain = net.mailbox.clone();
        chain.insert(0, forged);
        // Having seen generation two's signed header, 5 knows its parent.
        assert_eq!(net.peer(5).ring.chained.get(&g2), Some(&real.parent));
        let mut blank = RoomRing::new(net.peer(5).ring.dev.clone(), ROOM, true);
        blank.roots = net.peer(5).ring.roots.clone();
        net.peer(5).ring.on_chain(&chain);
        assert!(!net.peer(5).ring.roots.contains_key(&p), "a parent other than the signed one was taken");
        // A device that never saw it takes neither of two parents.
        blank.on_chain(&chain);
        assert!(!blank.roots.contains_key(&p) && !blank.roots.contains_key(&real.parent), "a second parent was taken");
    }

    #[test]
    fn hostile_room_key_lengths_and_counts_are_refused() {
        let mut net = Net::new(&[(1, false), (2, false), (3, false)], true);
        net.set_readers(&[1, 2, 3]);
        let now = net.now;
        let out = net.peer(1).ring.prepare_send(now).unwrap();
        let Out::RoomKey(msg) = &out[0] else { panic!() };
        let wire = msg.encode();
        assert_eq!(&RoomKeyMsg::decode(&wire).unwrap(), msg);
        for n in 0..wire.len() {
            assert!(RoomKeyMsg::decode(&wire[..n]).is_err(), "a key message cut to {n} bytes was read");
        }
        let mut long = wire.clone();
        long.push(0);
        assert!(RoomKeyMsg::decode(&long).is_err());
        // Too many copies.
        let mut many = msg.clone();
        many.copies = vec![(2, vec![0; 10]); MAX_COPIES + 1];
        assert!(RoomKeyMsg::decode(&many.encode()).is_err());
        // An oversize copy, link or signature.
        let mut big = msg.clone();
        big.copies = vec![(2, vec![0; MAX_COPY + 1])];
        assert!(RoomKeyMsg::decode(&big.encode()).is_err());
        let mut link = msg.clone();
        link.header.link = vec![0; 1000];
        assert!(RoomKeyMsg::decode(&link.encode()).is_err());
        let mut unsigned = msg.clone();
        unsigned.signature.clear();
        assert!(RoomKeyMsg::decode(&unsigned.encode()).is_err());
        let mut kind = msg.clone();
        kind.header.kind = 9;
        assert!(RoomKeyMsg::decode(&kind.encode()).is_err());
        for i in 0..wire.len() {
            let mut f = wire.clone();
            f[i] ^= 0xff;
            let _ = RoomKeyMsg::decode(&f);
        }
        // Many copies are paged.
        let page = net.peer(1).ring.signed(msg.header.clone(), vec![(2, vec![1]); MAX_COPIES + 5]).unwrap();
        assert_eq!(page.len(), 2);
    }
}
