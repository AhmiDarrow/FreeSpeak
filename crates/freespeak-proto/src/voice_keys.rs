//! Voice and screen-share keys that only the people meant to hear or see
//! hold.
//!
//! Every speaker makes its own random voice key and seals it, one copy each,
//! to the people in its voice room. Every screen share gets its own random
//! key, sealed to the people it is for: the sharer's voice room, or the one
//! person it was shared with. Nobody else can work these keys out: not a
//! member in another room, and not the host unless the host is one of those
//! people. When someone leaves the room the speaker, and any share to the
//! room, makes a new key, so the one who left cannot keep listening or
//! watching even if the media still reached them.
//!
//! The key a copy is sealed to is announced by each device when its voice
//! starts, or when a share meant for it starts; a member who only chats
//! announces nothing. Announcements and copies go through the host signed by
//! the sender's device key, checked against the key each device pinned for
//! that member id, and a copy names its sender, its holder,
//! the key's generation and, for a share, the stream, so it cannot be passed
//! off as anyone else's.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::error::{Error, Result};
use crate::screen::{StreamId, Target};
use crate::seal::{self, BoxKey};

/// Length of a voice or share key.
pub const KEY_LEN: usize = 16;
const SEAL_INFO: &[u8] = b"freespeak-voice-key-v1";
const SHARE_SEAL_INFO: &[u8] = b"freespeak-share-key-v1";
/// Most copies in one message: far more than a voice room holds.
const MAX_ENTRIES: usize = 1024;
const ANNOUNCE: u8 = 1;
const DELIVER: u8 = 2;
const SHARE: u8 = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoiceKeyMsg {
    /// "Seal my copies to this key." `reply` asks everyone to announce theirs
    /// back and to send this device their current keys again.
    Announce { box_public: Vec<u8>, reply: bool },
    /// The sender's voice key, generation `gen`, sealed once per holder.
    Deliver { gen: u32, entries: Vec<(u32, Vec<u8>)> },
    /// The key of the sender's share `stream_id`, sealed once per viewer.
    Share { stream_id: StreamId, gen: u32, entries: Vec<(u32, Vec<u8>)> },
}

impl VoiceKeyMsg {
    pub fn encode(&self, out: &mut Vec<u8>) {
        let entries_out = |out: &mut Vec<u8>, gen: &u32, entries: &[(u32, Vec<u8>)]| {
            out.extend_from_slice(&gen.to_be_bytes());
            out.extend_from_slice(&(entries.len() as u32).to_be_bytes());
            for (leaf, sealed) in entries {
                out.extend_from_slice(&leaf.to_be_bytes());
                put(out, sealed);
            }
        };
        match self {
            VoiceKeyMsg::Announce { box_public, reply } => {
                out.push(ANNOUNCE);
                out.push(u8::from(*reply));
                put(out, box_public);
            }
            VoiceKeyMsg::Deliver { gen, entries } => {
                out.push(DELIVER);
                entries_out(out, gen, entries);
            }
            VoiceKeyMsg::Share { stream_id, gen, entries } => {
                out.push(SHARE);
                out.extend_from_slice(stream_id);
                entries_out(out, gen, entries);
            }
        }
    }

    pub fn decode(data: &[u8]) -> Result<Self> {
        let mut r = Reader { data, pos: 0 };
        let entries_in = |r: &mut Reader| -> Result<(u32, Copies)> {
            let gen = r.u32()?;
            let n = r.u32()? as usize;
            if n > MAX_ENTRIES {
                return Err(Error::protocol("too many voice key copies"));
            }
            let mut entries = Vec::with_capacity(n);
            for _ in 0..n {
                let leaf = r.u32()?;
                entries.push((leaf, r.bytes()?.to_vec()));
            }
            Ok((gen, entries))
        };
        match r.u8()? {
            ANNOUNCE => {
                let reply = r.u8()? != 0;
                let box_public = r.bytes()?.to_vec();
                if box_public.len() != seal::PUBLIC_LEN {
                    return Err(Error::protocol("voice key announcement has the wrong key length"));
                }
                Ok(VoiceKeyMsg::Announce { box_public, reply })
            }
            DELIVER => {
                let (gen, entries) = entries_in(&mut r)?;
                Ok(VoiceKeyMsg::Deliver { gen, entries })
            }
            SHARE => {
                let mut stream_id = [0u8; 8];
                stream_id.copy_from_slice(r.take(8)?);
                let (gen, entries) = entries_in(&mut r)?;
                Ok(VoiceKeyMsg::Share { stream_id, gen, entries })
            }
            _ => Err(Error::protocol("unknown voice key message")),
        }
    }
}

/// Sealed copies of one key, by holder.
type Copies = Vec<(u32, Vec<u8>)>;

fn put(out: &mut Vec<u8>, b: &[u8]) {
    out.extend_from_slice(&(b.len() as u16).to_be_bytes());
    out.extend_from_slice(b);
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let s = self
            .data
            .get(self.pos..self.pos + n)
            .ok_or_else(|| Error::protocol("truncated voice key message"))?;
        self.pos += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn bytes(&mut self) -> Result<&'a [u8]> {
        let b = self.take(2)?;
        let n = u16::from_be_bytes([b[0], b[1]]) as usize;
        self.take(n)
    }
}

/// What a copy is bound to: whose key, for whom, which generation, and for
/// a share which stream.
fn aad(sender: u32, holder: u32, gen: u32, stream: Option<&StreamId>) -> Vec<u8> {
    let mut a = Vec::with_capacity(20);
    a.extend_from_slice(&sender.to_be_bytes());
    a.extend_from_slice(&holder.to_be_bytes());
    a.extend_from_slice(&gen.to_be_bytes());
    if let Some(s) = stream {
        a.extend_from_slice(s);
    }
    a
}

fn fresh_key() -> Result<Vec<u8>> {
    Ok(crate::identity::random_bytes::<KEY_LEN>()?.to_vec())
}

/// A key this device hands out: its generation and who holds it now.
struct OutKey {
    key: Vec<u8>,
    gen: u32,
    /// Sealed a copy since the last resend; not sealed to again until then.
    holders: HashSet<u32>,
    /// Ever handed this generation. Only a new key empties it: a resend or
    /// a fresh announcement makes a copy go out again, but whoever got one
    /// still has the key, and must lose it when they leave.
    given: HashSet<u32>,
}

impl OutKey {
    fn new() -> Result<Self> {
        Ok(Self {
            key: fresh_key()?,
            gen: u32::from_be_bytes(crate::identity::random_bytes::<4>()?),
            holders: HashSet::new(),
            given: HashSet::new(),
        })
    }

    /// A new key when someone who was given this one is no longer meant to
    /// have it.
    fn renew_if_lost(&mut self, meant: &BTreeSet<u32>) -> Result<()> {
        if self.given.iter().any(|h| !meant.contains(h)) {
            self.key = fresh_key()?;
            self.gen = self.gen.wrapping_add(1);
            self.holders.clear();
            self.given.clear();
        }
        Ok(())
    }

    /// Seal the key to each of `meant` who announced and lacks it.
    fn seal_missing(
        &mut self,
        own: u32,
        meant: &BTreeSet<u32>,
        boxes: &HashMap<u32, Vec<u8>>,
        info: &[u8],
        stream: Option<&StreamId>,
    ) -> Result<Vec<(u32, Vec<u8>)>> {
        let mut entries = Vec::new();
        for leaf in meant {
            if self.holders.contains(leaf) {
                continue;
            }
            let Some(public) = boxes.get(leaf) else { continue };
            // A key that cannot be sealed to (all zero, or of low order) is
            // that member's problem alone: skip it, or one member could stop
            // everyone else in the room getting the key.
            if let Ok(sealed) = seal::seal_to(public, info, &aad(own, *leaf, self.gen, stream), &self.key) {
                entries.push((*leaf, sealed));
            }
        }
        for (leaf, _) in &entries {
            self.holders.insert(*leaf);
            self.given.insert(*leaf);
        }
        Ok(entries)
    }
}

/// A share key another device gave this one, and the one before it.
#[derive(Clone)]
struct InKey {
    gen: u32,
    key: Vec<u8>,
    prev: Option<Vec<u8>>,
}

/// One device's voice and share keys for its session.
pub struct Keyring {
    own_leaf: u32,
    boxk: BoxKey,
    voice: OutKey,
    /// The others in this device's voice room.
    room: BTreeSet<u32>,
    /// What each other device asked its copies to be sealed to.
    boxes: HashMap<u32, Vec<u8>>,
    /// Voice keys others gave this device, by sender: (generation, key).
    received: HashMap<u32, (u32, Vec<u8>)>,
    /// This device's own shares.
    shares: HashMap<StreamId, (Target, OutKey)>,
    /// Keys of others' shares that are for this device, by (sharer, stream).
    share_in: HashMap<(u32, StreamId), InKey>,
    /// Others' shares this device knows are for it.
    expected: HashSet<(u32, StreamId)>,
    /// When this device last asked for keys it lacks.
    asked_at: Option<std::time::Instant>,
    /// When to send the copies just handed out once more.
    resend_at: Option<std::time::Instant>,
    /// Whether this device's voice runs. Only then does it hand out a voice
    /// key or answer announcements: a member who only chats costs the room
    /// nothing.
    voice_on: bool,
    /// Whether this device has announced its sealing key on this connection.
    announced: bool,
    /// When each member's last request for copies was taken.
    answered: HashMap<u32, std::time::Instant>,
}

/// Copies are sent a second time this long after they were handed out. A
/// holder who lost one but still has the key before it would not know to
/// ask: it cannot tell a key changed.
const RESEND_AFTER: std::time::Duration = std::time::Duration::from_millis(1500);

/// How often a device asks again while a key meant for it has not arrived.
/// A group message sent just as the group changes can be lost; asking again
/// is how the keys still arrive.
const ASK_AGAIN: std::time::Duration = std::time::Duration::from_secs(2);

/// A member's request for copies is taken at most this often, so one member
/// cannot make everyone in voice flood the hub. Honest asks come every
/// `ASK_AGAIN`.
const ANSWER_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

impl Keyring {
    pub fn new(own_leaf: u32) -> Result<Self> {
        Ok(Self {
            own_leaf,
            boxk: BoxKey::generate()?,
            voice: OutKey::new()?,
            room: BTreeSet::new(),
            boxes: HashMap::new(),
            received: HashMap::new(),
            shares: HashMap::new(),
            share_in: HashMap::new(),
            expected: HashSet::new(),
            asked_at: None,
            resend_at: None,
            voice_on: false,
            announced: false,
            answered: HashMap::new(),
        })
    }

    /// This device's voice started: announce, asking the others in voice for
    /// their sealing keys, and hand out this device's voice key.
    pub fn voice_started(&mut self) -> Result<Vec<VoiceKeyMsg>> {
        self.voice_on = true;
        self.announced = true;
        let mut out = vec![self.announce(true)];
        out.extend(self.deliver_missing()?);
        Ok(out)
    }

    /// This device's voice stopped: it no longer hands out its voice key,
    /// answers announcements, or asks for others' keys.
    pub fn voice_stopped(&mut self) {
        self.voice_on = false;
    }

    /// The connection to the host was made again: others may have restarted
    /// and lost this device's sealing key.
    pub fn reconnected(&mut self) -> Vec<VoiceKeyMsg> {
        self.announced = false;
        if self.voice_on || !self.expected.is_empty() {
            self.announced = true;
            vec![self.announce(true)]
        } else {
            Vec::new()
        }
    }

    /// Called now and then. Sends the copies handed out a moment ago once
    /// more, and asks for copies again when a key meant for this device, from
    /// someone who has announced, is missing.
    pub fn tick(&mut self, now: std::time::Instant) -> Vec<VoiceKeyMsg> {
        let mut out = Vec::new();
        if self.resend_at.is_some_and(|t| now >= t) {
            self.resend_at = None;
            self.voice.holders.clear();
            for (_, k) in self.shares.values_mut() {
                k.holders.clear();
            }
            out.extend(self.seal_all().unwrap_or_default());
        }
        let voice = self.voice_on && self.room.iter().any(|l| self.boxes.contains_key(l) && !self.received.contains_key(l));
        let share = self.expected.iter().any(|slot| !self.share_in.contains_key(slot));
        if (voice || share) && !self.asked_at.is_some_and(|t| now.duration_since(t) < ASK_AGAIN) {
            self.asked_at = Some(now);
            self.announced = true;
            // "Send me your copies again": answered with copies by whoever has
            // one for this device, and with an announcement only by those in voice.
            out.push(self.announce(true));
        }
        out
    }

    /// This device's announcement, sent when its session starts with `reply`.
    pub fn announce(&self, reply: bool) -> VoiceKeyMsg {
        VoiceKeyMsg::Announce { box_public: self.boxk.public.clone(), reply }
    }

    /// The keys for the voice engine: this device's own, and each sender's
    /// in the room that gave it one.
    pub fn keys(&self) -> HashMap<u32, Vec<u8>> {
        let mut out: HashMap<u32, Vec<u8>> =
            self.received.iter().map(|(leaf, (_, k))| (*leaf, k.clone())).collect();
        out.insert(self.own_leaf, self.voice.key.clone());
        out
    }

    /// The key of this device's own share.
    pub fn share_key(&self, stream_id: &StreamId) -> Option<Vec<u8>> {
        self.shares.get(stream_id).map(|(_, k)| k.key.clone())
    }

    /// The keys to try for a part of someone else's share: the current one,
    /// then the one before it.
    pub fn share_keys_from(&self, sharer: u32, stream_id: &StreamId) -> Vec<Vec<u8>> {
        match self.share_in.get(&(sharer, *stream_id)) {
            Some(k) => std::iter::once(k.key.clone()).chain(k.prev.clone()).collect(),
            None => Vec::new(),
        }
    }

    fn viewers(&self, target: &Target) -> BTreeSet<u32> {
        match target {
            Target::Room => self.room.clone(),
            Target::Member(l) if *l != self.own_leaf => [*l].into(),
            Target::Member(_) => BTreeSet::new(),
        }
    }

    /// This device starts a share. Returns what to send.
    pub fn start_share(&mut self, stream_id: StreamId, target: Target) -> Result<Vec<VoiceKeyMsg>> {
        self.shares.insert(stream_id, (target, OutKey::new()?));
        self.deliver_missing()
    }

    pub fn stop_share(&mut self, stream_id: &StreamId) {
        self.shares.remove(stream_id);
    }

    /// Someone else's share has started that is for this device: its key is
    /// asked for again until it arrives.
    /// Only one share per sharer runs, so its older streams are forgotten;
    /// the key of this stream is kept, as it can arrive before the start.
    /// Returns an announcement to send when the sharer cannot have this
    /// device's sealing key yet.
    pub fn expect_share(&mut self, sharer: u32, stream_id: StreamId) -> Option<VoiceKeyMsg> {
        if sharer == self.own_leaf {
            return None;
        }
        self.expected.retain(|(l, s)| *l != sharer || *s == stream_id);
        self.share_in.retain(|(l, s), _| *l != sharer || *s == stream_id);
        self.expected.insert((sharer, stream_id));
        if self.announced {
            return None;
        }
        self.announced = true;
        Some(self.announce(false))
    }

    /// Someone else's share has stopped (or another replaced it).
    pub fn forget_shares_of(&mut self, sharer: u32) {
        self.expected.retain(|(l, _)| *l != sharer);
        self.share_in.retain(|(l, _), _| *l != sharer);
    }

    /// The room changed: who else is in this device's voice room now. When
    /// someone who held the voice key, or the key of a share to the room, is
    /// gone, a new key is made for those left. Returns what to send.
    pub fn set_room(&mut self, room: BTreeSet<u32>) -> Result<Vec<VoiceKeyMsg>> {
        let room: BTreeSet<u32> = room.into_iter().filter(|l| *l != self.own_leaf).collect();
        self.voice.renew_if_lost(&room)?;
        self.received.retain(|leaf, _| room.contains(leaf));
        self.room = room;
        let targets: Vec<(StreamId, Target)> = self.shares.iter().map(|(s, (t, _))| (*s, *t)).collect();
        for (s, t) in targets {
            let meant = self.viewers(&t);
            if let Some((_, k)) = self.shares.get_mut(&s) {
                k.renew_if_lost(&meant)?;
            }
        }
        self.deliver_missing()
    }

    /// A key message from `from`, as the group delivered it. Returns what to
    /// send back, and whether the voice keys changed.
    pub fn on_message(&mut self, from: u32, msg: VoiceKeyMsg) -> Result<(Vec<VoiceKeyMsg>, bool)> {
        if from == self.own_leaf {
            return Ok((Vec::new(), false));
        }
        match msg {
            VoiceKeyMsg::Announce { box_public, reply } => {
                let now = std::time::Instant::now();
                let reply = reply && !self.answered.get(&from).is_some_and(|t| now.duration_since(*t) < ANSWER_EVERY);
                if reply {
                    self.answered.retain(|_, t| now.duration_since(*t) < ANSWER_EVERY);
                    self.answered.insert(from, now);
                }
                if self.boxes.get(&from) != Some(&box_public) || reply {
                    // A new key to seal to (the copy sealed to the old one is
                    // no use), or a device asking for copies: it may never
                    // have got this one.
                    self.voice.holders.remove(&from);
                    for (_, k) in self.shares.values_mut() {
                        k.holders.remove(&from);
                    }
                    self.boxes.insert(from, box_public);
                }
                let mut out = Vec::new();
                // Only a device in voice answers, and only someone in its room:
                // it has a voice key to give and wants the asker's.
                if reply && self.voice_on && self.room.contains(&from) {
                    out.push(self.announce(false));
                }
                out.extend(self.deliver_missing()?);
                Ok((out, false))
            }
            VoiceKeyMsg::Deliver { gen, entries } => {
                if !self.room.contains(&from) {
                    return Ok((Vec::new(), false));
                }
                let Some((_, sealed)) = entries.iter().find(|(leaf, _)| *leaf == self.own_leaf) else {
                    return Ok((Vec::new(), false));
                };
                let key = self.boxk.open(SEAL_INFO, &aad(from, self.own_leaf, gen, None), sealed)?;
                if key.len() != KEY_LEN {
                    return Err(Error::crypto("a voice key has the wrong length"));
                }
                let changed = self.received.get(&from) != Some(&(gen, key.clone()));
                self.received.insert(from, (gen, key));
                Ok((Vec::new(), changed))
            }
            VoiceKeyMsg::Share { stream_id, gen, entries } => {
                let Some((_, sealed)) = entries.iter().find(|(leaf, _)| *leaf == self.own_leaf) else {
                    return Ok((Vec::new(), false));
                };
                let key = self.boxk.open(SHARE_SEAL_INFO, &aad(from, self.own_leaf, gen, Some(&stream_id)), sealed)?;
                if key.len() != KEY_LEN {
                    return Err(Error::crypto("a voice key has the wrong length"));
                }
                // One share per sharer runs, so its older streams' keys go: a
                // sharer cannot fill this device with keys of made-up streams.
                self.share_in.retain(|(l, s), _| *l != from || *s == stream_id);
                let slot = (from, stream_id);
                let prev = match self.share_in.get(&slot) {
                    Some(old) if old.gen == gen => old.prev.clone(),
                    Some(old) => Some(old.key.clone()),
                    None => None,
                };
                self.share_in.insert(slot, InKey { gen, key, prev });
                Ok((Vec::new(), false))
            }
        }
    }

    /// Seal the current keys to everyone meant to hold them who has announced
    /// and does not hold them yet, and send them once more a moment later.
    fn deliver_missing(&mut self) -> Result<Vec<VoiceKeyMsg>> {
        let out = self.seal_all()?;
        if !out.is_empty() {
            self.resend_at = Some(std::time::Instant::now() + RESEND_AFTER);
        }
        Ok(out)
    }

    fn seal_all(&mut self) -> Result<Vec<VoiceKeyMsg>> {
        let mut out = Vec::new();
        if self.voice_on {
            let room = self.room.clone();
            let entries = self.voice.seal_missing(self.own_leaf, &room, &self.boxes, SEAL_INFO, None)?;
            if !entries.is_empty() {
                out.push(VoiceKeyMsg::Deliver { gen: self.voice.gen, entries });
            }
        }
        let ids: Vec<StreamId> = self.shares.keys().copied().collect();
        for s in ids {
            let meant = match self.shares.get(&s) {
                Some((t, _)) => self.viewers(t),
                None => continue,
            };
            let own = self.own_leaf;
            let boxes = &self.boxes;
            if let Some((_, k)) = self.shares.get_mut(&s) {
                let entries = k.seal_missing(own, &meant, boxes, SHARE_SEAL_INFO, Some(&s))?;
                if !entries.is_empty() {
                    out.push(VoiceKeyMsg::Share { stream_id: s, gen: k.gen, entries });
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pass every message from `from` to all the others, as the group does,
    /// until nothing more is sent.
    fn settle(rings: &mut [(u32, Keyring)], mut queue: Vec<(u32, VoiceKeyMsg)>) {
        let mut rounds = 0;
        while let Some((from, msg)) = queue.pop() {
            rounds += 1;
            assert!(rounds < 1000, "messages never stop");
            // Through the wire format, as it travels.
            let mut wire = Vec::new();
            msg.encode(&mut wire);
            let msg = VoiceKeyMsg::decode(&wire).unwrap();
            for (leaf, ring) in rings.iter_mut() {
                if *leaf == from {
                    continue;
                }
                let (out, _) = ring.on_message(from, msg.clone()).unwrap();
                queue.extend(out.into_iter().map(|m| (*leaf, m)));
            }
        }
    }

    fn set_rooms(rings: &mut [(u32, Keyring)], rooms: &[(u32, u32)]) -> Vec<(u32, VoiceKeyMsg)> {
        let mut out = Vec::new();
        for (leaf, ring) in rings.iter_mut() {
            let mine = rooms.iter().find(|(l, _)| l == leaf).map(|(_, r)| *r);
            let peers: BTreeSet<u32> =
                rooms.iter().filter(|(l, r)| Some(*r) == mine && l != leaf).map(|(l, _)| *l).collect();
            out.extend(ring.set_room(peers).unwrap().into_iter().map(|m| (*leaf, m)));
        }
        out
    }

    fn holds(rings: &[(u32, Keyring)], holder: u32, sender: u32) -> bool {
        let own = rings.iter().find(|(l, _)| *l == sender).unwrap().1.keys()[&sender].clone();
        rings.iter().find(|(l, _)| *l == holder).unwrap().1.keys().get(&sender) == Some(&own)
    }

    #[test]
    fn only_the_people_in_a_room_hold_its_speakers_keys() {
        // 1 and 2 talk in room 10; 3 is in room 20; 0 is the host, in no room.
        let mut rings: Vec<(u32, Keyring)> = [0, 1, 2, 3].iter().map(|l| (*l, Keyring::new(*l).unwrap())).collect();
        let mut q = set_rooms(&mut rings, &[(1, 10), (2, 10), (3, 20)]);
        for (l, r) in rings.iter_mut() {
            q.extend(r.voice_started().unwrap().into_iter().map(|m| (*l, m)));
        }
        settle(&mut rings, q);
        assert!(holds(&rings, 2, 1) && holds(&rings, 1, 2), "the two in the node cannot hear each other");
        for outsider in [0, 3] {
            assert!(!holds(&rings, outsider, 1) && !holds(&rings, outsider, 2), "{outsider} holds a key of node 10");
        }

        // 3 moves into room 10 and gets the keys; nobody else changes key.
        let before = rings[1].1.keys()[&1].clone();
        let q = set_rooms(&mut rings, &[(1, 10), (2, 10), (3, 10)]);
        settle(&mut rings, q);
        assert!(holds(&rings, 3, 1) && holds(&rings, 3, 2) && holds(&rings, 1, 3));
        assert_eq!(rings[1].1.keys()[&1], before, "a newcomer made the others change key");

        // 2 leaves: 1 and 3 make new keys, and 2 has neither.
        let kept_by_2 = rings[2].1.keys().get(&1).cloned();
        let q = set_rooms(&mut rings, &[(1, 10), (2, 20), (3, 10)]);
        settle(&mut rings, q);
        assert_ne!(rings[1].1.keys()[&1], before, "the key did not change when someone left");
        assert!(holds(&rings, 3, 1) && holds(&rings, 1, 3));
        assert!(!holds(&rings, 2, 1) && !holds(&rings, 2, 3), "the one who left still holds a key");
        assert_ne!(kept_by_2, Some(rings[1].1.keys()[&1].clone()));
    }

    #[test]
    fn a_key_that_cannot_be_sealed_to_does_not_stop_the_room() {
        // 1, 2 and 3 talk in room 10. 4 is in the room too, and announces an
        // all-zero key, which nothing can be sealed to.
        let mut rings: Vec<(u32, Keyring)> = [1, 2, 3].iter().map(|l| (*l, Keyring::new(*l).unwrap())).collect();
        let rooms = [(1, 10), (2, 10), (3, 10), (4, 10)];
        let mut q = set_rooms(&mut rings, &rooms);
        let bad = VoiceKeyMsg::Announce { box_public: vec![0; seal::PUBLIC_LEN], reply: true };
        for (_, ring) in rings.iter_mut() {
            ring.on_message(4, bad.clone()).expect("a bad key failed the whole message");
        }
        for (l, r) in rings.iter_mut() {
            q.extend(r.voice_started().unwrap().into_iter().map(|m| (*l, m)));
        }
        settle(&mut rings, q);
        assert!(holds(&rings, 2, 1) && holds(&rings, 3, 1) && holds(&rings, 1, 2), "one bad key kept the node from its keys");

        // A resend goes out, then 2 leaves: 1 must still change its key,
        // though the resend began counting who holds it from nothing.
        let before = rings[0].1.keys()[&1].clone();
        let later = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut q = Vec::new();
        for (l, r) in rings.iter_mut() {
            q.extend(r.tick(later).into_iter().map(|m| (*l, m)));
        }
        settle(&mut rings, q);
        let q = set_rooms(&mut rings, &[(1, 10), (2, 20), (3, 10), (4, 10)]);
        settle(&mut rings, q);
        assert_ne!(rings[0].1.keys()[&1], before, "the one who left can still listen");
        assert!(holds(&rings, 3, 1) && !holds(&rings, 2, 1));
    }

    fn share_holds(rings: &[(u32, Keyring)], viewer: u32, sharer: u32, s: &StreamId) -> bool {
        let key = rings.iter().find(|(l, _)| *l == sharer).unwrap().1.share_key(s).unwrap();
        rings.iter().find(|(l, _)| *l == viewer).unwrap().1.share_keys_from(sharer, s).first() == Some(&key)
    }

    #[test]
    fn a_share_key_reaches_only_the_people_it_is_for() {
        // 1, 2 and 3 in room 10; 4 in room 20; 0 the host in no room.
        let mut rings: Vec<(u32, Keyring)> = [0, 1, 2, 3, 4].iter().map(|l| (*l, Keyring::new(*l).unwrap())).collect();
        let mut q = set_rooms(&mut rings, &[(1, 10), (2, 10), (3, 10), (4, 20)]);
        for (l, r) in rings.iter_mut() {
            q.extend(r.voice_started().unwrap().into_iter().map(|m| (*l, m)));
        }
        settle(&mut rings, q);

        // 1 shares to the room, and 2 shares to 4 alone.
        let room_share = [1u8; 8];
        let one_share = [2u8; 8];
        let mut q: Vec<(u32, VoiceKeyMsg)> = rings[1].1.start_share(room_share, Target::Room).unwrap().into_iter().map(|m| (1, m)).collect();
        q.extend(rings[2].1.start_share(one_share, Target::Member(4)).unwrap().into_iter().map(|m| (2, m)));
        settle(&mut rings, q);
        assert!(share_holds(&rings, 2, 1, &room_share) && share_holds(&rings, 3, 1, &room_share));
        for outsider in [0, 4] {
            assert!(!share_holds(&rings, outsider, 1, &room_share), "{outsider} can see a share to node 10");
        }
        assert!(share_holds(&rings, 4, 2, &one_share), "the one it was shared with cannot see it");
        for outsider in [0, 1, 3] {
            assert!(!share_holds(&rings, outsider, 2, &one_share), "{outsider} can see a share meant for 4");
        }

        // 3 leaves the room: the share to the room gets a new key 3 lacks,
        // while 2 keeps the old one too, for parts already on the way.
        let before = rings[1].1.share_key(&room_share).unwrap();
        let q = set_rooms(&mut rings, &[(1, 10), (2, 10), (3, 20), (4, 20)]);
        settle(&mut rings, q);
        assert_ne!(rings[1].1.share_key(&room_share).unwrap(), before);
        assert!(share_holds(&rings, 2, 1, &room_share));
        assert!(!share_holds(&rings, 3, 1, &room_share), "the one who left still sees the node's share");
        assert_eq!(rings[2].1.share_keys_from(1, &room_share).get(1), Some(&before));
        // The share to 4 alone did not change when the room did.
        assert!(share_holds(&rings, 4, 2, &one_share));
    }

    #[test]
    fn a_lost_share_key_is_asked_for_again() {
        let mut a = Keyring::new(1).unwrap();
        let mut b = Keyring::new(2).unwrap();
        a.on_message(2, b.announce(false)).unwrap();
        b.on_message(1, a.announce(false)).unwrap();
        let s = [9u8; 8];
        let _lost = a.start_share(s, Target::Member(2)).unwrap();
        b.expect_share(1, s);
        let ask = b.tick(std::time::Instant::now()).into_iter().find(|m| matches!(m, VoiceKeyMsg::Announce { reply: true, .. })).expect("2 asks for the share key");
        let (again, _) = a.on_message(2, ask).unwrap();
        for m in again {
            b.on_message(1, m).unwrap();
        }
        assert_eq!(b.share_keys_from(1, &s).first(), a.share_key(&s).as_ref());
    }

    #[test]
    fn a_lost_copy_is_asked_for_again_and_arrives() {
        let mut a = Keyring::new(1).unwrap();
        let mut b = Keyring::new(2).unwrap();
        a.set_room([2].into()).unwrap();
        b.set_room([1].into()).unwrap();
        let _ = (a.voice_started().unwrap(), b.voice_started().unwrap());
        // Both announce; 1's copy for 2 is lost on the way.
        let (lost, _) = a.on_message(2, b.announce(true)).unwrap();
        assert!(lost.iter().any(|m| matches!(m, VoiceKeyMsg::Deliver { .. })));
        let (to_a, _) = b.on_message(1, a.announce(false)).unwrap();
        for m in to_a {
            a.on_message(2, m).unwrap();
        }
        assert!(a.keys().contains_key(&2) && !b.keys().contains_key(&1));
        // 2 notices and asks; 1 seals its key to 2 again.
        let now = std::time::Instant::now();
        let ask = b.tick(now).into_iter().find(|m| matches!(m, VoiceKeyMsg::Announce { reply: true, .. })).expect("2 asks for the missing key");
        assert!(b.tick(now).iter().all(|m| !matches!(m, VoiceKeyMsg::Announce { .. })), "asks again at once");
        // An honest ask comes `ASK_AGAIN` after the first one.
        a.answered.clear();
        let (again, _) = a.on_message(2, ask).unwrap();
        for m in again {
            b.on_message(1, m).unwrap();
        }
        assert_eq!(b.keys().get(&1), a.keys().get(&1));
        assert!(b.tick(now + ASK_AGAIN * 2).iter().all(|m| !matches!(m, VoiceKeyMsg::Announce { .. })), "asks with nothing missing");
    }

    #[test]
    fn a_copy_opens_only_for_its_holder_and_from_its_sender() {
        let mut a = Keyring::new(1).unwrap();
        let mut b = Keyring::new(2).unwrap();
        let mut c = Keyring::new(3).unwrap();
        a.set_room([2, 3].into()).unwrap();
        b.set_room([1, 3].into()).unwrap();
        c.set_room([1, 2].into()).unwrap();
        let _ = (a.voice_started().unwrap(), b.voice_started().unwrap(), c.voice_started().unwrap());
        // Once both have announced, 1 seals its key to each of them.
        let (mut sent, _) = a.on_message(2, b.announce(false)).unwrap();
        sent.extend(a.on_message(3, c.announce(false)).unwrap().0);
        let mut entries = Vec::new();
        let mut gen = 0;
        for m in sent {
            if let VoiceKeyMsg::Deliver { gen: g, entries: e } = m {
                gen = g;
                entries.extend(e);
            }
        }
        assert_eq!(entries.len(), 2);
        let deliver = VoiceKeyMsg::Deliver { gen, entries };
        // 3 passes on 1's copies as if they were its own: nothing opens.
        assert!(b.on_message(3, deliver.clone()).is_err());
        // From 1 they open, for each holder.
        assert!(b.on_message(1, deliver.clone()).unwrap().1);
        assert!(c.on_message(1, deliver).unwrap().1);
        assert_eq!(b.keys()[&1], a.keys()[&1]);
    }

    #[test]
    fn asks_for_copies_are_answered_only_from_the_room_and_not_too_often() {
        let mut a = Keyring::new(1).unwrap();
        let b = Keyring::new(2).unwrap();
        let outsider = Keyring::new(9).unwrap();
        a.set_room([2].into()).unwrap();
        let _ = a.voice_started().unwrap();
        let answers = |out: &[VoiceKeyMsg]| out.iter().filter(|m| matches!(m, VoiceKeyMsg::Announce { .. })).count();
        let (out, _) = a.on_message(9, outsider.announce(true)).unwrap();
        assert_eq!(answers(&out), 0, "someone outside the room was answered");
        let (out, _) = a.on_message(2, b.announce(true)).unwrap();
        assert_eq!(answers(&out), 1);
        assert!(out.iter().any(|m| matches!(m, VoiceKeyMsg::Deliver { .. })));
        // Asking again at once costs nothing.
        for _ in 0..100 {
            let (out, _) = a.on_message(2, b.announce(true)).unwrap();
            assert!(out.is_empty(), "a flood of asks was answered");
        }
    }

    #[test]
    fn a_sharer_holds_one_stream_key_at_most() {
        let mut a = Keyring::new(1).unwrap();
        let mut b = Keyring::new(2).unwrap();
        a.on_message(2, b.announce(false)).unwrap();
        b.on_message(1, a.announce(false)).unwrap();
        for n in 0..50u8 {
            for m in a.start_share([n; 8], Target::Member(2)).unwrap() {
                b.on_message(1, m).unwrap();
            }
        }
        assert_eq!(b.share_in.len(), 1, "made-up streams filled the keyring");
        assert!(!b.share_keys_from(1, &[49; 8]).is_empty(), "the newest stream lost its key");
    }
}
