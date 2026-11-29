//! The sealed chat envelope of protocol 3 (app type 48).
//!
//! The host sees the header (room, kind, ids, mentions, a file hint) and
//! nothing of the inner payload, which is today's FSCH payload, padded and
//! sealed under a key only the room's readers hold ([`crate::room_keys`]).
//! Every envelope is signed by its author's device key over the hub, the
//! author and every byte, so the host can neither forge nor move one.

use std::collections::{BTreeSet, HashMap, HashSet};

use openmls::prelude::AeadType;
use openmls_traits::types::HashType;

use crate::bots::MessageId;
use crate::error::{Error, Result};
use crate::protocol::CHAT_MAGIC;
use crate::seal::{self, BoxKey};
use crate::sframe::with_aead;

pub const APP_SEALED: u8 = 48;
pub const KIND_POST: u8 = 1;
pub const KIND_EDIT: u8 = 2;
pub const KIND_DELETE: u8 = 3;
pub const KIND_REACTION: u8 = 4;
pub const KIND_FILE: u8 = 5;
/// Sealed with HPKE to one member (the author of a card), not to the room.
pub const KIND_CALLBACK: u8 = 6;

/// Names a room key: `SHA-256("freespeak-room-key-id" || key)[..16]`.
pub type KeyId = [u8; 16];

/// Largest inner payload sealed.
pub const MAX_INNER: usize = 32 * 1024;
/// Most member ids one message may mention.
pub const MAX_MENTIONS: usize = 256;
/// Padded inner payload plus the AEAD tag, or HPKE's KEM output and tag.
const MAX_SEALED: usize = padded_len(MAX_INNER) + 64;
const SIG_LEN: usize = 64;
const TAG_LEN: usize = 16;
const MSG_INFO: &[u8] = b"freespeak-msg-v3";
const SIGN_LABEL: &[u8] = b"freespeak-sealed-v3";
const CALLBACK_INFO: &[u8] = b"freespeak-callback-v3";

/// Size of an inner payload of `n` bytes once padded: a 4-byte length, then
/// up to the next 256 bytes until 4 KiB, then the next 4 KiB.
pub const fn padded_len(n: usize) -> usize {
    let n = n + 4;
    let step = if n <= 4096 { 256 } else { 4096 };
    n.div_ceil(step) * step
}

fn pad(inner: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(padded_len(inner.len()));
    p.extend_from_slice(&(inner.len() as u32).to_be_bytes());
    p.extend_from_slice(inner);
    p.resize(padded_len(inner.len()), 0);
    p
}

fn unpad(p: &[u8]) -> Result<Vec<u8>> {
    let n = p.get(..4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    match n {
        Some(n) if n <= p.len() - 4 => Ok(p[4..4 + n].to_vec()),
        _ => Err(Error::crypto("a sealed message has a bad length inside")),
    }
}

/// HKDF-SHA256 to 32 bytes.
pub(crate) fn hkdf(salt: &[u8], ikm: &[u8], info: &[u8]) -> Result<[u8; 32]> {
    with_aead(|c| {
        let prk = c.hkdf_extract(HashType::Sha2_256, salt, ikm).map_err(|e| Error::crypto(format!("hkdf: {e:?}")))?;
        let okm = c
            .hkdf_expand(HashType::Sha2_256, prk.as_slice(), info, 32)
            .map_err(|e| Error::crypto(format!("hkdf: {e:?}")))?;
        let mut out = [0u8; 32];
        out.copy_from_slice(okm.as_slice());
        Ok(out)
    })
}

/// ChaCha20-Poly1305 with a zero nonce: every key here seals one thing only.
pub(crate) fn aead_seal(key: &[u8; 32], aad: &[u8], plain: &[u8]) -> Result<Vec<u8>> {
    with_aead(|c| {
        c.aead_encrypt(AeadType::ChaCha20Poly1305, key, plain, &[0u8; 12], aad)
            .map_err(|e| Error::crypto(format!("seal: {e}")))
    })
}

pub(crate) fn aead_open(key: &[u8; 32], aad: &[u8], sealed: &[u8]) -> Result<Vec<u8>> {
    with_aead(|c| {
        c.aead_decrypt(AeadType::ChaCha20Poly1305, key, sealed, &[0u8; 12], aad)
            .map_err(|_| Error::crypto("a sealed message did not open"))
    })
}

/// A hub id, length first, so no two (hub, rest) pairs read the same.
pub(crate) fn put_space(out: &mut Vec<u8>, space_id: &[u8]) {
    out.extend_from_slice(&(space_id.len().min(u16::MAX as usize) as u16).to_be_bytes());
    out.extend_from_slice(&space_id[..space_id.len().min(u16::MAX as usize)]);
}

/// A bounds-checked reader of untrusted bytes.
pub(crate) struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let s = self
            .pos
            .checked_add(n)
            .and_then(|end| self.data.get(self.pos..end))
            .ok_or_else(|| Error::protocol("truncated sealed message"))?;
        self.pos += n;
        Ok(s)
    }
    pub(crate) fn arr<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut a = [0u8; N];
        a.copy_from_slice(self.take(N)?);
        Ok(a)
    }
    pub(crate) fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub(crate) fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.arr()?))
    }
    pub(crate) fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.arr()?))
    }
    pub(crate) fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_be_bytes(self.arr()?))
    }
    /// Bytes behind a u16 length, at most `max` of them.
    pub(crate) fn short(&mut self, max: usize) -> Result<&'a [u8]> {
        let n = self.u16()? as usize;
        if n > max {
            return Err(Error::protocol("a field in a sealed message is too long"));
        }
        self.take(n)
    }
    pub(crate) fn end(&self) -> Result<()> {
        if self.pos == self.data.len() {
            Ok(())
        } else {
            Err(Error::protocol("trailing bytes after a sealed message"))
        }
    }
}

/// What a kind-5 envelope says about its file in the clear, for routing and
/// the relay's byte budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileHint {
    pub transfer_id: [u8; 16],
    pub total_len: u64,
    pub chunk_size: u32,
    pub chunk_count: u32,
    pub flags: u32,
}

/// What a sender fills in; the rest of the envelope comes from its key ring.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    pub kind: u8,
    /// The message's id: a card's own id, or zero for a random one.
    pub msg_id: MessageId,
    /// The message an edit, delete or reaction changes; else zero.
    pub target: MessageId,
    /// Who wrote `target`. Zero: the ring fills it in when it knows.
    pub target_author: u32,
    pub mentions: Vec<u32>,
    pub everyone: bool,
    pub file_hint: Option<FileHint>,
    /// Today's FSCH payload. May be empty for a delete.
    pub inner: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Envelope {
    /// The sender's clock, signed.
    pub ts_ms: u64,
    pub room: u32,
    pub kind: u8,
    pub msg_id: MessageId,
    pub target: MessageId,
    /// Who wrote `target`: a message is named by its author and id, so one
    /// member cannot take over an id another used.
    pub target_author: u32,
    pub sender_seq: u64,
    /// Zero for a callback.
    pub key_id: KeyId,
    pub mentions: Vec<u32>,
    pub everyone: bool,
    pub file_hint: Option<FileHint>,
    pub sealed: Vec<u8>,
    pub signature: Vec<u8>,
}

impl Envelope {
    fn header(&self) -> Vec<u8> {
        let mut h = Vec::with_capacity(96 + 4 * self.mentions.len());
        h.extend_from_slice(CHAT_MAGIC);
        h.push(APP_SEALED);
        h.extend_from_slice(&self.ts_ms.to_be_bytes());
        h.extend_from_slice(&self.room.to_be_bytes());
        h.push(self.kind);
        h.extend_from_slice(&self.msg_id);
        h.extend_from_slice(&self.target);
        h.extend_from_slice(&self.target_author.to_be_bytes());
        h.extend_from_slice(&self.sender_seq.to_be_bytes());
        h.extend_from_slice(&self.key_id);
        h.extend_from_slice(&(self.mentions.len() as u16).to_be_bytes());
        for m in &self.mentions {
            h.extend_from_slice(&m.to_be_bytes());
        }
        h.push(u8::from(self.everyone));
        if let Some(f) = &self.file_hint {
            h.extend_from_slice(&f.transfer_id);
            h.extend_from_slice(&f.total_len.to_be_bytes());
            h.extend_from_slice(&f.chunk_size.to_be_bytes());
            h.extend_from_slice(&f.chunk_count.to_be_bytes());
            h.extend_from_slice(&f.flags.to_be_bytes());
        }
        h
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = self.header();
        out.extend_from_slice(&(self.sealed.len() as u32).to_be_bytes());
        out.extend_from_slice(&self.sealed);
        out.extend_from_slice(&(self.signature.len() as u16).to_be_bytes());
        out.extend_from_slice(&self.signature);
        out
    }

    pub fn decode(data: &[u8]) -> Result<Self> {
        let mut r = Cursor::new(data);
        if r.take(4)? != CHAT_MAGIC || r.u8()? != APP_SEALED {
            return Err(Error::protocol("not a sealed message"));
        }
        let ts_ms = r.u64()?;
        let room = r.u32()?;
        let kind = r.u8()?;
        if !(KIND_POST..=KIND_CALLBACK).contains(&kind) {
            return Err(Error::protocol("unknown sealed message kind"));
        }
        let msg_id = r.arr()?;
        let target = r.arr()?;
        let target_author = r.u32()?;
        let sender_seq = r.u64()?;
        let key_id: KeyId = r.arr()?;
        if kind == KIND_CALLBACK && key_id != [0; 16] {
            return Err(Error::protocol("a callback names a room key"));
        }
        let n = r.u16()? as usize;
        if n > MAX_MENTIONS {
            return Err(Error::protocol("too many mentions"));
        }
        let mut mentions = Vec::with_capacity(n);
        for _ in 0..n {
            mentions.push(r.u32()?);
        }
        // Only 0 or 1: the signature covers the byte as re-encoded, so other bits would go unsigned.
        let everyone = match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(Error::protocol("a sealed message has unknown flags")),
        };
        let file_hint = if kind == KIND_FILE {
            Some(FileHint { transfer_id: r.arr()?, total_len: r.u64()?, chunk_size: r.u32()?, chunk_count: r.u32()?, flags: r.u32()? })
        } else {
            None
        };
        let len = r.u32()? as usize;
        if len > MAX_SEALED || (len < TAG_LEN && !(len == 0 && kind == KIND_DELETE)) {
            return Err(Error::protocol("a sealed message has the wrong size"));
        }
        let sealed = r.take(len)?.to_vec();
        let signature = r.short(SIG_LEN)?.to_vec();
        if signature.len() != SIG_LEN {
            return Err(Error::protocol("a sealed message is not signed"));
        }
        r.end()?;
        Ok(Self { ts_ms, room, kind, msg_id, target, target_author, sender_seq, key_id, mentions, everyone, file_hint, sealed, signature })
    }

    fn aad(&self, space_id: &[u8], sender: u32) -> Vec<u8> {
        let mut a = Vec::new();
        put_space(&mut a, space_id);
        a.extend_from_slice(&sender.to_be_bytes());
        a.extend_from_slice(&self.header());
        a
    }

    fn sign_payload(&self, space_id: &[u8], sender: u32) -> Vec<u8> {
        let mut p = SIGN_LABEL.to_vec();
        p.extend_from_slice(&self.aad(space_id, sender));
        p.extend_from_slice(&(self.sealed.len() as u32).to_be_bytes());
        p.extend_from_slice(&self.sealed);
        p
    }

    fn draft(room: u32, ts_ms: u64, sender_seq: u64, key_id: KeyId, d: &Draft) -> Result<Self> {
        if d.mentions.len() > MAX_MENTIONS || d.inner.len() > MAX_INNER {
            return Err(Error::protocol("a message is too large to seal"));
        }
        if !(KIND_POST..=KIND_CALLBACK).contains(&d.kind) || (d.kind == KIND_FILE) != d.file_hint.is_some() {
            return Err(Error::protocol("a message kind and its file hint do not agree"));
        }
        Ok(Self {
            ts_ms,
            room,
            kind: d.kind,
            msg_id: if d.msg_id == [0; 16] { crate::identity::random_bytes()? } else { d.msg_id },
            target: d.target,
            target_author: d.target_author,
            sender_seq,
            key_id,
            mentions: d.mentions.clone(),
            everyone: d.everyone,
            file_hint: d.file_hint,
            sealed: Vec::new(),
            signature: Vec::new(),
        })
    }

    fn sign(mut self, space_id: &[u8], sender: u32, sign: &dyn Fn(&[u8]) -> Result<Vec<u8>>) -> Result<Self> {
        self.signature = sign(&self.sign_payload(space_id, sender))?;
        Ok(self)
    }

    /// Seal `d` under the room lane `lane` named `key_id`.
    #[allow(clippy::too_many_arguments)]
    pub fn seal_with_lane(
        space_id: &[u8],
        sender: u32,
        room: u32,
        ts_ms: u64,
        sender_seq: u64,
        key_id: KeyId,
        lane: &[u8; 32],
        d: &Draft,
        sign: &dyn Fn(&[u8]) -> Result<Vec<u8>>,
    ) -> Result<Self> {
        if d.kind == KIND_CALLBACK {
            return Err(Error::protocol("a callback is sealed to its member, not the room"));
        }
        let mut env = Self::draft(room, ts_ms, sender_seq, key_id, d)?;
        if !(d.kind == KIND_DELETE && d.inner.is_empty()) {
            let mk = message_key(lane, &key_id, sender, &env.msg_id)?;
            env.sealed = aead_seal(&mk, &env.aad(space_id, sender), &pad(&d.inner))?;
        }
        env.sign(space_id, sender, sign)
    }

    /// A kind-6 callback on card `target` by `target_author`, sealed to the
    /// card author's box key alone. The host routes it to that author only.
    #[allow(clippy::too_many_arguments)]
    pub fn seal_to_member(
        space_id: &[u8],
        sender: u32,
        room: u32,
        ts_ms: u64,
        sender_seq: u64,
        (target, target_author): (MessageId, u32),
        box_public: &[u8],
        inner: &[u8],
        sign: &dyn Fn(&[u8]) -> Result<Vec<u8>>,
    ) -> Result<Self> {
        let d = Draft { kind: KIND_CALLBACK, target, target_author, inner: inner.to_vec(), ..Draft::default() };
        let mut env = Self::draft(room, ts_ms, sender_seq, [0; 16], &d)?;
        env.sealed = seal::seal_to(box_public, CALLBACK_INFO, &env.aad(space_id, sender), &pad(inner))?;
        env.sign(space_id, sender, sign)
    }

    /// The author's signature, against the key pinned for `sender`.
    pub fn verify(&self, space_id: &[u8], sender: u32, signing: &[u8]) -> Result<()> {
        crate::identity::verify_ed25519(signing, &self.sign_payload(space_id, sender), &self.signature)
    }

    /// The inner payload, under the lane `key_id` names. Check the signature first.
    pub fn open_with_lane(&self, space_id: &[u8], sender: u32, lane: &[u8; 32]) -> Result<Vec<u8>> {
        if self.kind == KIND_DELETE && self.sealed.is_empty() {
            return Ok(Vec::new());
        }
        let mk = message_key(lane, &self.key_id, sender, &self.msg_id)?;
        unpad(&aead_open(&mk, &self.aad(space_id, sender), &self.sealed)?)
    }

    /// The inner payload of a callback sealed to this device.
    pub fn open_as_member(&self, space_id: &[u8], sender: u32, boxk: &BoxKey) -> Result<Vec<u8>> {
        if self.kind != KIND_CALLBACK {
            return Err(Error::protocol("not a callback"));
        }
        unpad(&boxk.open(CALLBACK_INFO, &self.aad(space_id, sender), &self.sealed)?)
    }
}

/// One key per message, so many senders share a lane with a zero nonce.
fn message_key(lane: &[u8; 32], key_id: &KeyId, sender: u32, msg_id: &MessageId) -> Result<[u8; 32]> {
    let mut info = MSG_INFO.to_vec();
    info.extend_from_slice(&sender.to_be_bytes());
    info.extend_from_slice(msg_id);
    hkdf(key_id, lane, &info)
}

/// Envelopes one room's ledger remembers; the oldest are forgotten past it.
pub const MAX_LEDGER: usize = 20_000;

/// What a room's receivers remember of the envelopes they opened: which
/// were seen, who wrote each message, and the newest edit of each. A message
/// is named by (author, id): ids are chosen by senders and visible to the
/// host, so the first to use one must not own it for everyone. Kept on disk
/// (sealed with the vault key by the caller) and capped: what is forgotten
/// is older than `floor_ms`, and a live envelope older than that is refused,
/// so forgetting never lets a repeat in.
#[derive(Default)]
pub struct Ledger {
    seen: HashSet<(u32, MessageId)>,
    authors: BTreeSet<(MessageId, u32)>,
    edit_seq: HashMap<(u32, MessageId), u64>,
    /// (sender's time, sender, id) in the order taken, to forget the oldest.
    order: std::collections::VecDeque<(u64, u32, MessageId)>,
    floor_ms: u64,
}

impl Ledger {
    /// Who wrote message `id`, when this ledger knows exactly one author of it.
    pub fn author(&self, id: &MessageId) -> Option<u32> {
        let mut it = self.authors.range((*id, 0)..=(*id, u32::MAX)).map(|(_, a)| *a);
        match (it.next(), it.next()) {
            (Some(a), None) => Some(a),
            _ => None,
        }
    }

    /// Whether `author` wrote message `id`, as far as this ledger knows.
    pub fn wrote(&self, author: u32, id: &MessageId) -> bool {
        self.authors.contains(&(*id, author))
    }

    /// Whether a live envelope from `sender` was taken before, or is older
    /// than what was forgotten.
    pub fn is_repeat(&self, sender: u32, env: &Envelope) -> bool {
        self.seen.contains(&(sender, env.msg_id)) || (self.floor_ms > 0 && env.ts_ms <= self.floor_ms)
    }

    /// Note the author of a message seen in history (not live): a repeat
    /// there is harmless.
    pub fn remember(&mut self, sender: u32, env: &Envelope) {
        if matches!(env.kind, KIND_POST | KIND_FILE) && self.authors.insert((env.msg_id, sender)) {
            self.order.push_back((env.ts_ms, sender, env.msg_id));
            self.prune();
        }
    }

    fn prune(&mut self) {
        while self.order.len() > MAX_LEDGER {
            let Some((ts, sender, id)) = self.order.pop_front() else { break };
            self.floor_ms = self.floor_ms.max(ts);
            self.seen.remove(&(sender, id));
            if self.authors.remove(&(id, sender)) {
                self.edit_seq.remove(&(sender, id));
            }
        }
    }

    pub fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.floor_ms.to_be_bytes());
        out.extend_from_slice(&(self.order.len() as u32).to_be_bytes());
        for (ts, sender, id) in &self.order {
            out.extend_from_slice(&ts.to_be_bytes());
            out.extend_from_slice(&sender.to_be_bytes());
            out.extend_from_slice(id);
            // Whether the sender wrote it (it may be a post seen in history), and its newest edit.
            out.push(u8::from(self.seen.contains(&(*sender, *id))));
            let author = if self.wrote(*sender, id) { *sender } else { u32::MAX };
            out.extend_from_slice(&author.to_be_bytes());
            out.extend_from_slice(&self.edit_seq.get(&(*sender, *id)).copied().unwrap_or(0).to_be_bytes());
        }
    }

    pub(crate) fn read(r: &mut Cursor) -> Result<Self> {
        let mut l = Ledger { floor_ms: r.u64()?, ..Ledger::default() };
        let n = r.u32()? as usize;
        if n > MAX_LEDGER {
            return Err(Error::protocol("a ledger is too long"));
        }
        for _ in 0..n {
            let (ts, sender, id): (u64, u32, MessageId) = (r.u64()?, r.u32()?, r.arr()?);
            let seen = r.u8()? != 0;
            let author = r.u32()?;
            let edit = r.u64()?;
            if seen {
                l.seen.insert((sender, id));
            }
            if author != u32::MAX {
                l.authors.insert((id, author));
                l.edit_seq.insert((author, id), edit);
            }
            l.order.push_back((ts, sender, id));
        }
        Ok(l)
    }

    /// Take an opened, verified envelope from `sender`, or refuse it: a
    /// repeat, a message id the sender already used, an edit by anyone but
    /// the author or older than the one applied, a delete by anyone but the
    /// author without `can_manage` (PERM_MANAGE_MESSAGES in the room).
    pub fn admit(&mut self, sender: u32, can_manage: bool, env: &Envelope) -> Result<()> {
        if self.is_repeat(sender, env) {
            return Err(Error::Replay);
        }
        let own_target = env.target_author == sender && self.wrote(sender, &env.target);
        match env.kind {
            KIND_EDIT => {
                if !own_target {
                    return Err(Error::protocol("an edit by someone who did not write the message"));
                }
                let key = (sender, env.target);
                if self.edit_seq.get(&key).is_some_and(|s| env.sender_seq <= *s) {
                    return Err(Error::Stale);
                }
                self.edit_seq.insert(key, env.sender_seq);
            }
            KIND_DELETE if !own_target && !can_manage => {
                return Err(Error::protocol("a delete without the permission"));
            }
            KIND_POST | KIND_FILE | KIND_CALLBACK => {
                if !self.authors.insert((env.msg_id, sender)) {
                    return Err(Error::protocol("a message id already used"));
                }
                self.edit_seq.insert((sender, env.msg_id), env.sender_seq);
            }
            _ => {}
        }
        self.seen.insert((sender, env.msg_id));
        self.order.push_back((env.ts_ms, sender, env.msg_id));
        self.prune();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padding_sizes_match_the_spec() {
        assert_eq!(padded_len(0), 256);
        assert_eq!(padded_len(252), 256);
        assert_eq!(padded_len(253), 512);
        assert_eq!(padded_len(4092), 4096);
        assert_eq!(padded_len(4093), 8192);
        assert_eq!(padded_len(8188), 8192);
        assert_eq!(padded_len(8189), 12288);
        for n in [0, 1, 255, 4092, 4093, 9000] {
            let inner = vec![7u8; n];
            let p = pad(&inner);
            assert_eq!(p.len(), padded_len(n));
            assert_eq!(unpad(&p).unwrap(), inner);
        }
        let mut bad = pad(b"hi");
        bad[..4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(unpad(&bad).is_err());
        assert!(unpad(&[1, 2]).is_err());
    }

    fn sample() -> Envelope {
        let id = crate::identity::DeviceIdentity::generate(false, "a").unwrap();
        let d = Draft {
            kind: KIND_FILE,
            mentions: vec![1, 2, 3],
            file_hint: Some(FileHint { transfer_id: [4; 16], total_len: 10, chunk_size: 5, chunk_count: 2, flags: 1 }),
            inner: b"manifest".to_vec(),
            ..Draft::default()
        };
        Envelope::seal_with_lane(b"hub", 1, 7, 99, 1, [3; 16], &[9; 32], &d, &|p| id.sign(p)).unwrap()
    }

    #[test]
    fn hostile_lengths_and_counts_are_refused() {
        let env = sample();
        let wire = env.encode();
        assert_eq!(Envelope::decode(&wire).unwrap(), env);
        // Every truncation, and anything trailing, is refused without a panic.
        for n in 0..wire.len() {
            assert!(Envelope::decode(&wire[..n]).is_err(), "a message cut to {n} bytes was read");
        }
        let mut long = wire.clone();
        long.push(0);
        assert!(Envelope::decode(&long).is_err());
        // Offsets: magic 4, type 1, ts 8, room 4 -> kind at 17; mentions count at 17+1+16+16+4+8+16 = 78.
        let mut k = wire.clone();
        k[17] = 9;
        assert!(Envelope::decode(&k).is_err(), "an unknown kind was read");
        let mut m = wire.clone();
        m[78..80].copy_from_slice(&u16::MAX.to_be_bytes());
        assert!(Envelope::decode(&m).is_err(), "a huge mention count was read");
        // The flags byte after 3 mentions: only 0 or 1, as no other bit is signed.
        let flag = 80 + 12;
        for bad in [2u8, 0x80, 0xff] {
            let mut f = wire.clone();
            f[flag] = bad;
            assert!(Envelope::decode(&f).is_err(), "flags {bad:#x} were read");
        }
        // The sealed length: after the flag and the 36-byte hint.
        let at = flag + 1 + 36;
        let mut s = wire.clone();
        s[at..at + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(Envelope::decode(&s).is_err(), "a huge sealed length was read");
        // No signature, or a short one.
        let mut unsigned = env.clone();
        unsigned.signature.clear();
        assert!(Envelope::decode(&unsigned.encode()).is_err());
        unsigned.signature = vec![0; 63];
        assert!(Envelope::decode(&unsigned.encode()).is_err());
        // Flipped bytes anywhere never panic.
        for i in 0..wire.len() {
            let mut f = wire.clone();
            f[i] ^= 0xff;
            let _ = Envelope::decode(&f);
        }
    }

    #[test]
    fn one_sender_cannot_take_over_a_message_id_another_used() {
        let ids = [1, 2].map(|n| crate::identity::DeviceIdentity::generate(false, format!("m{n}")).unwrap());
        let env = |sender: u32, kind: u8, msg_id: MessageId, target: MessageId, target_author: u32, seq: u64| {
            let d = Draft { kind, msg_id, target, target_author, inner: b"x".to_vec(), ..Draft::default() };
            let id = &ids[sender as usize - 1];
            Envelope::seal_with_lane(b"hub", sender, 7, 10 + seq, seq, [3; 16], &[9; 32], &d, &|p| id.sign(p)).unwrap()
        };
        let m = [5u8; 16];
        let mut l = Ledger::default();
        // 2 posts first under the id 1 then uses: 1's post still goes in.
        l.admit(2, false, &env(2, KIND_POST, m, [0; 16], 0, 1)).unwrap();
        l.admit(1, false, &env(1, KIND_POST, m, [0; 16], 0, 1)).unwrap();
        assert!(l.wrote(1, &m) && l.wrote(2, &m));
        assert_eq!(l.author(&m), None, "an id two members used was given to one");
        // 1 edits its own; 2 cannot edit or delete 1's by naming it.
        l.admit(1, false, &env(1, KIND_EDIT, [6; 16], m, 1, 2)).unwrap();
        assert!(l.admit(2, false, &env(2, KIND_EDIT, [7; 16], m, 1, 2)).is_err());
        assert!(l.admit(2, false, &env(2, KIND_DELETE, [8; 16], m, 1, 3)).is_err());
        // 2's edit of its own message does not count against 1's.
        l.admit(2, false, &env(2, KIND_EDIT, [9; 16], m, 2, 4)).unwrap();
        l.admit(1, false, &env(1, KIND_EDIT, [10; 16], m, 1, 3)).unwrap();
        // Kept across a restart.
        let mut out = Vec::new();
        l.encode(&mut out);
        let back = Ledger::read(&mut Cursor::new(&out)).unwrap();
        assert!(back.wrote(1, &m) && back.wrote(2, &m));
        let mut back = back;
        assert!(matches!(back.admit(1, false, &env(1, KIND_EDIT, [11; 16], m, 1, 3)), Err(Error::Stale)));
    }

    #[test]
    fn a_callback_opens_only_for_its_member() {
        let id = crate::identity::DeviceIdentity::generate(false, "a").unwrap();
        let card_author = BoxKey::generate().unwrap();
        let other = BoxKey::generate().unwrap();
        let env = Envelope::seal_to_member(b"hub", 1, 7, 5, 1, ([4; 16], 2), &card_author.public, b"press", &|p| id.sign(p)).unwrap();
        let env = Envelope::decode(&env.encode()).unwrap();
        env.verify(b"hub", 1, id.public_key()).unwrap();
        assert_eq!(env.open_as_member(b"hub", 1, &card_author).unwrap(), b"press");
        assert!(env.open_as_member(b"hub", 1, &other).is_err());
        assert!(env.open_as_member(b"hub", 2, &card_author).is_err(), "re-attributed callback opened");
    }
}
