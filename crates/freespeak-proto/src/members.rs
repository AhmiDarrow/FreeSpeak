//! Who is in a space (protocol 2): the host's roster, and the copy each
//! device keeps of it.
//!
//! The host assigns member ids. They start at 1 and are never reused, so
//! nothing kept under an id (authorship, transfers, rate limits) can pass to
//! someone else. The roster travels as host-authored state, application type
//! [`crate::protocol::APP_ROSTER`]: the whole of it when a device signs in,
//! changes as they happen. See docs/design/protocol-2.md.

use std::collections::{HashMap, HashSet};

use crate::error::{Error, Result};
use crate::mls::MemberInfo;

const FLAG_BOT: u8 = 1;
const FLAG_HOST: u8 = 2;
const FLAG_GONE: u8 = 4;
/// A signed box key follows the flags.
const FLAG_BOX: u8 = 8;

/// Most entries one roster message may hold. The message length bounds
/// them first.
pub const MAX_ROSTER_ENTRIES: usize = 1 << 20;
/// Longest member name and device key a roster entry may carry.
const MAX_ENTRY_NAME: usize = 1024;
const MAX_ENTRY_KEY: usize = 256;
/// Most member ids a device pins per space: far below what a pin file can
/// hold, so a host inventing ids cannot make the file unreadable. Once full,
/// the pins kept stay and new ids go unpinned.
pub const MAX_KEY_PINS: usize = 100_000;

/// One member, as the roster sends it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RosterEntry {
    pub id: u32,
    /// Ed25519 device key.
    pub public_key: Vec<u8>,
    pub pseudonym: String,
    pub bot: bool,
    /// The space's host.
    pub host: bool,
    /// Removed: drop this id.
    pub gone: bool,
    /// The member's box key, as the host has it. Believed only once
    /// [`KeyPins::check`] has passed it.
    pub box_key: Option<SignedBoxKey>,
}

/// A member's X25519 box key for one hub, signed by their device key over
/// [`crate::protocol::box_key_sign_payload`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedBoxKey {
    pub public: Vec<u8>,
    /// Unix seconds.
    pub created: u64,
    pub signature: Vec<u8>,
}

impl SignedBoxKey {
    pub fn sign(space_id: &[u8], member_id: u32, public: &[u8], created: u64, sign: impl FnOnce(&[u8]) -> Result<Vec<u8>>) -> Result<Self> {
        let signature = sign(&crate::protocol::box_key_sign_payload(space_id, member_id, public, created))?;
        Ok(Self { public: public.to_vec(), created, signature })
    }

    /// Whether `device_key` signed this as `member_id`'s key in this hub.
    /// Check against the pinned key.
    pub fn verify(&self, space_id: &[u8], member_id: u32, device_key: &[u8]) -> bool {
        self.public.len() == crate::seal::PUBLIC_LEN
            && crate::identity::verify_ed25519(device_key, &crate::protocol::box_key_sign_payload(space_id, member_id, &self.public, self.created), &self.signature).is_ok()
    }

    pub fn encode(&self, buf: &mut Vec<u8>) {
        put_bytes(buf, &self.public);
        buf.extend_from_slice(&self.created.to_be_bytes());
        put_bytes(buf, &self.signature);
    }

    pub fn decode(data: &[u8], pos: &mut usize) -> Result<Self> {
        let public = take_bytes(data, pos)?.to_vec();
        let b = data.get(*pos..*pos + 8).ok_or_else(|| Error::protocol("truncated roster"))?;
        *pos += 8;
        let created = u64::from_be_bytes(b.try_into().unwrap());
        let signature = take_bytes(data, pos)?.to_vec();
        if public.len() != crate::seal::PUBLIC_LEN || signature.len() > 256 {
            return Err(Error::protocol("sealing key has the wrong length"));
        }
        Ok(Self { public, created, signature })
    }
}

/// The whole roster (`full`, replace what you have) or changes to it.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct RosterUpdate {
    pub full: bool,
    /// With `full`: only some members (a large space). Devices ask for the
    /// others as they meet them, and page through the member list.
    pub partial: bool,
    pub entries: Vec<RosterEntry>,
}

/// Most ids one roster request may ask about.
pub const MAX_ROSTER_ASK: usize = 256;
/// Most members one page holds.
pub const MAX_ROSTER_PAGE: usize = 500;

impl RosterUpdate {
    pub fn encode_body(&self) -> Vec<u8> {
        let mut p = Vec::new();
        p.push(u8::from(self.full) | (u8::from(self.partial) << 1));
        p.extend_from_slice(&(self.entries.len() as u32).to_be_bytes());
        for e in &self.entries {
            p.extend_from_slice(&e.id.to_be_bytes());
            put_bytes(&mut p, &e.public_key);
            put_bytes(&mut p, e.pseudonym.as_bytes());
            let flags = (if e.bot { FLAG_BOT } else { 0 })
                | (if e.host { FLAG_HOST } else { 0 })
                | (if e.gone { FLAG_GONE } else { 0 })
                | (if e.box_key.is_some() { FLAG_BOX } else { 0 });
            p.push(flags);
            if let Some(k) = &e.box_key {
                k.encode(&mut p);
            }
        }
        p
    }

    pub fn decode_body(data: &[u8]) -> Result<Self> {
        let mut pos = 0usize;
        let first = *data.first().ok_or_else(|| Error::protocol("empty roster"))?;
        let (full, partial) = (first & 1 != 0, first & 2 != 0);
        pos += 1;
        let n = take_u32(data, &mut pos)?;
        // id + two empty byte strings + flags.
        let n = crate::protocol::cap_count(n, data.len().saturating_sub(pos), 13, MAX_ROSTER_ENTRIES)?;
        let mut entries = Vec::with_capacity(n);
        for _ in 0..n {
            let id = take_u32(data, &mut pos)?;
            let public_key = take_bytes(data, &mut pos)?.to_vec();
            let name = take_bytes(data, &mut pos)?;
            if public_key.len() > MAX_ENTRY_KEY || name.len() > MAX_ENTRY_NAME {
                return Err(Error::protocol("roster entry is too long"));
            }
            let pseudonym = String::from_utf8(name.to_vec()).map_err(|_| Error::protocol("roster name is not utf-8"))?;
            let flags = *data.get(pos).ok_or_else(|| Error::protocol("truncated roster"))?;
            pos += 1;
            let box_key = if flags & FLAG_BOX != 0 { Some(SignedBoxKey::decode(data, &mut pos)?) } else { None };
            entries.push(RosterEntry {
                id,
                public_key,
                pseudonym,
                bot: flags & FLAG_BOT != 0,
                host: flags & FLAG_HOST != 0,
                gone: flags & FLAG_GONE != 0,
                box_key,
            });
        }
        Ok(Self { full, partial, entries })
    }
}

fn put_bytes(buf: &mut Vec<u8>, data: &[u8]) {
    buf.extend_from_slice(&(data.len() as u32).to_be_bytes());
    buf.extend_from_slice(data);
}

fn take_u32(data: &[u8], pos: &mut usize) -> Result<u32> {
    let b = data.get(*pos..*pos + 4).ok_or_else(|| Error::protocol("truncated roster"))?;
    *pos += 4;
    Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn take_bytes<'a>(data: &'a [u8], pos: &mut usize) -> Result<&'a [u8]> {
    let n = take_u32(data, pos)? as usize;
    let end = pos.checked_add(n).ok_or_else(|| Error::protocol("truncated roster"))?;
    let b = data.get(*pos..end).ok_or_else(|| Error::protocol("truncated roster"))?;
    *pos = end;
    Ok(b)
}

/// The members of a space by id, with their fingerprints worked out once.
#[derive(Clone, Debug, Default)]
pub struct MemberBook {
    list: Vec<MemberInfo>,
    fingerprints: Vec<String>,
    by_id: HashMap<u32, usize>,
    /// Device key to the lowest id holding it, so sign-in is not a scan.
    by_key: HashMap<Vec<u8>, u32>,
    host_id: Option<u32>,
    /// Box keys that passed [`KeyPins::check`] (or, on the host, that it checked).
    box_keys: HashMap<u32, SignedBoxKey>,
    /// Members whose key the host tried to change this session: never sealed to.
    key_changed: HashSet<u32>,
}

impl MemberBook {
    /// Everyone, in id order.
    pub fn list(&self) -> &[MemberInfo] {
        &self.list
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn get(&self, id: u32) -> Option<&MemberInfo> {
        self.by_id.get(&id).map(|&i| &self.list[i])
    }

    pub fn contains(&self, id: u32) -> bool {
        self.by_id.contains_key(&id)
    }

    /// The member's fingerprint, or an empty string for an unknown id.
    pub fn fingerprint(&self, id: u32) -> String {
        self.fingerprint_ref(id).to_owned()
    }

    /// [`MemberBook::fingerprint`] without the copy, for per-packet checks.
    pub fn fingerprint_ref(&self, id: u32) -> &str {
        self.by_id.get(&id).map_or("", |&i| self.fingerprints[i].as_str())
    }

    /// The id of the device with this key.
    pub fn id_of_key(&self, public_key: &[u8]) -> Option<u32> {
        self.by_key.get(public_key).copied()
    }

    pub fn host_id(&self) -> Option<u32> {
        self.host_id
    }

    /// Add or replace a member.
    pub fn insert(&mut self, member: MemberInfo, host: bool) {
        let id = member.leaf;
        if host {
            self.host_id = Some(id);
        }
        let fp = crate::identity::format_fingerprint(&member.signature_key).unwrap_or_default();
        if let Some(&i) = self.by_id.get(&id) {
            let rekeyed = self.list[i].signature_key != member.signature_key;
            self.list[i] = member;
            self.fingerprints[i] = fp;
            if rekeyed {
                self.reindex();
            }
            return;
        }
        // Keep id order: new ids are the largest, so this is a push.
        let at = self.list.partition_point(|m| m.leaf < id);
        self.list.insert(at, member);
        self.fingerprints.insert(at, fp);
        if at + 1 == self.list.len() {
            self.by_id.insert(id, at);
            self.by_key.entry(self.list[at].signature_key.clone()).or_insert(id);
        } else {
            self.reindex();
        }
    }

    /// Remove a member. Returns whether they were here.
    pub fn remove(&mut self, id: u32) -> bool {
        self.remove_all(&HashSet::from([id]))
    }

    /// Remove members, in one pass however many. Returns whether any were here.
    fn remove_all(&mut self, ids: &HashSet<u32>) -> bool {
        if !ids.iter().any(|id| self.by_id.contains_key(id)) {
            return false;
        }
        let keep: Vec<bool> = self.list.iter().map(|m| !ids.contains(&m.leaf)).collect();
        let mut k = keep.iter();
        self.list.retain(|_| *k.next().unwrap_or(&true));
        let mut k = keep.iter();
        self.fingerprints.retain(|_| *k.next().unwrap_or(&true));
        for id in ids {
            self.box_keys.remove(id);
        }
        if self.host_id.is_some_and(|h| ids.contains(&h)) {
            self.host_id = None;
        }
        self.reindex();
        true
    }

    fn reindex(&mut self) {
        self.by_id = self.list.iter().enumerate().map(|(i, m)| (m.leaf, i)).collect();
        self.by_key.clear();
        for m in &self.list {
            self.by_key.entry(m.signature_key.clone()).or_insert(m.leaf);
        }
    }

    /// Whether a change (not a whole roster) leaves the host as it is: it
    /// neither removes the host nor names someone else as host. Such a
    /// change can be applied in place, with no copy of the book to fall back on.
    pub fn keeps_host(&self, update: &RosterUpdate) -> bool {
        let host = self.host_id;
        !update.full && host.is_some() && update.entries.iter().all(|e| if e.gone { Some(e.id) != host } else { !e.host || Some(e.id) == host })
    }

    /// Apply a roster message from the host, after [`KeyPins::check`].
    /// Returns whether anything changed.
    pub fn apply(&mut self, update: &RosterUpdate) -> bool {
        // Changes are noted as they are made, not by copying the whole book;
        // a full roster is compared with the book it replaces at the end.
        let old = update.full.then(|| std::mem::take(self));
        if let Some(old) = &old {
            self.key_changed = old.key_changed.clone();
        }
        let mut changed = false;
        // Removals and out-of-order additions are done once, at the end, so
        // a large message costs one pass, not one per entry.
        let mut gone = HashSet::new();
        let mut unsorted = false;
        for e in &update.entries {
            if e.gone {
                gone.insert(e.id);
            } else {
                let m = MemberInfo { leaf: e.id, pseudonym: e.pseudonym.clone(), signature_key: e.public_key.clone(), is_bot: e.bot };
                if self.get(e.id) != Some(&m) || (e.host && self.host_id != Some(e.id)) {
                    if !self.contains(e.id) && self.list.len() >= MAX_ROSTER_ENTRIES {
                        continue;
                    }
                    changed = true;
                    if self.list.last().is_some_and(|l| l.leaf > e.id) && !self.contains(e.id) {
                        unsorted = true;
                        if e.host {
                            self.host_id = Some(e.id);
                        }
                        self.by_id.insert(e.id, self.list.len());
                        self.fingerprints.push(crate::identity::format_fingerprint(&m.signature_key).unwrap_or_default());
                        self.list.push(m);
                    } else {
                        self.insert(m, e.host);
                    }
                }
                // An entry with no key (or one the check dropped) keeps the one already believed.
                if let Some(k) = e.box_key.clone().or_else(|| old.as_ref().and_then(|o| o.box_keys.get(&e.id).cloned())) {
                    changed |= self.set_box_key(e.id, k);
                }
            }
        }
        if unsorted {
            let mut both: Vec<(MemberInfo, String)> = std::mem::take(&mut self.list).into_iter().zip(std::mem::take(&mut self.fingerprints)).collect();
            both.sort_by_key(|(m, _)| m.leaf);
            (self.list, self.fingerprints) = both.into_iter().unzip();
            self.reindex();
        }
        changed |= self.remove_all(&gone);
        match old {
            Some(old) => old.list != self.list || old.host_id != self.host_id || old.box_keys != self.box_keys,
            None => changed,
        }
    }

    /// Keep a box key the caller has checked, only if it was made after the
    /// one held (an older signed key played back is not taken). Returns
    /// whether it is new.
    pub fn set_box_key(&mut self, id: u32, key: SignedBoxKey) -> bool {
        if !self.contains(id) || self.box_keys.get(&id).is_some_and(|old| key.created <= old.created) {
            return false;
        }
        self.box_keys.insert(id, key);
        true
    }

    pub fn box_key(&self, id: u32) -> Option<&SignedBoxKey> {
        self.box_keys.get(&id)
    }

    /// The host sent another key for this member: shown as "key changed", never sealed to.
    pub fn mark_key_changed(&mut self, id: u32) {
        self.key_changed.insert(id);
    }

    pub fn key_changed(&self, id: u32) -> bool {
        self.key_changed.contains(&id)
    }

    /// The box key to seal to for this member, or none: no checked key, or
    /// the host tried to change their key.
    pub fn sealable(&self, id: u32) -> Option<&[u8]> {
        (!self.key_changed(id)).then(|| self.box_keys.get(&id)).flatten().map(|k| k.public.as_slice())
    }

    /// The space's safety number over everyone in the book: ids, device keys and box keys.
    pub fn safety_number(&self, space_id: &[u8]) -> Result<String> {
        let keys: Vec<(u32, &[u8], &[u8])> = self
            .list
            .iter()
            .map(|m| (m.leaf, m.signature_key.as_slice(), self.box_keys.get(&m.leaf).map_or(&[][..], |k| k.public.as_slice())))
            .collect();
        crate::identity::safety_number(space_id, &keys)
    }

    /// The whole book, as a roster message.
    pub fn full_update(&self) -> RosterUpdate {
        RosterUpdate { full: true, partial: false, entries: self.list.iter().map(|m| self.entry(m, false)).collect() }
    }

    /// One member as a roster entry (`gone` to say they were removed).
    /// Members with ids from `from` on that `keep` takes, in id order, at
    /// most `limit`; and where the next page starts (0: no more, since the
    /// host, id 0, is always on the first).
    pub fn page(&self, from: u32, limit: usize, keep: impl Fn(u32) -> bool) -> (Vec<RosterEntry>, u32) {
        let start = self.list.partition_point(|m| m.leaf < from);
        let mut out = Vec::new();
        for m in &self.list[start..] {
            if !keep(m.leaf) {
                continue;
            }
            if out.len() == limit {
                return (out, m.leaf);
            }
            out.push(self.entry(m, false));
        }
        (out, 0)
    }

    pub fn entry(&self, m: &MemberInfo, gone: bool) -> RosterEntry {
        RosterEntry {
            id: m.leaf,
            public_key: m.signature_key.clone(),
            pseudonym: m.pseudonym.clone(),
            bot: m.is_bot,
            host: self.host_id == Some(m.leaf),
            gone,
            box_key: if gone { None } else { self.box_keys.get(&m.leaf).cloned() },
        }
    }
}

/// The device key first seen for each member id in a space, kept on the
/// device, with the name it came under. Ids are never reused, so a later key
/// for a known id is the host lying about who someone is: the pinned key
/// stays.
#[derive(Clone, Debug, Default)]
pub struct KeyPins {
    pins: HashMap<u32, (Vec<u8>, String)>,
    /// The pinned keys under each name, by its look-alike form.
    by_name: HashMap<String, Vec<Vec<u8>>>,
}

impl PartialEq for KeyPins {
    fn eq(&self, other: &Self) -> bool {
        self.pins == other.pins
    }
}

impl Eq for KeyPins {}

fn index_name(by_name: &mut HashMap<String, Vec<Vec<u8>>>, key: &[u8], name: &str) {
    if !name.trim().is_empty() {
        by_name.entry(crate::names::look_alike_key(name.trim())).or_default().push(key.to_vec());
    }
}

impl KeyPins {
    /// The device key pinned for member `id`.
    pub fn key(&self, id: u32) -> Option<&[u8]> {
        self.pins.get(&id).map(|(k, _)| k.as_slice())
    }

    fn pin(&mut self, id: u32, key: Vec<u8>, name: String) {
        index_name(&mut self.by_name, &key, &name);
        self.pins.insert(id, (key, name));
    }

    /// Pin new ids and put the pinned key back on any entry that tries to
    /// change one. Returns the refused entries, with the key they claimed.
    /// Box keys are kept only when signed for this hub and member by the
    /// pinned key, and never on a refused entry.
    pub fn check(&mut self, update: &mut RosterUpdate, space_id: &[u8]) -> Vec<RosterEntry> {
        let mut refused = Vec::new();
        for e in update.entries.iter_mut().filter(|e| !e.gone) {
            let full = self.pins.len() >= MAX_KEY_PINS;
            match self.pins.get_mut(&e.id) {
                Some((k, _)) if *k != e.public_key => {
                    refused.push(e.clone());
                    e.public_key = k.clone();
                    e.box_key = None;
                }
                // Pins kept before names were: the name now.
                Some((k, name)) if name.is_empty() => {
                    *name = e.pseudonym.clone();
                    index_name(&mut self.by_name, k, name);
                }
                Some(_) => {}
                // Full: the pins kept stay, and this id goes unpinned.
                None if full => {}
                None => self.pin(e.id, e.public_key.clone(), e.pseudonym.clone()),
            }
            if e.box_key.as_ref().is_some_and(|b| !b.verify(space_id, e.id, &e.public_key)) {
                e.box_key = None;
            }
        }
        refused
    }

    /// New ids in `update` that come under the name of a member already
    /// pinned, with another key. Ids are kept, so a hostile host cannot give
    /// Bob's id a new key; it could say Bob left and add a "Bob" of its own.
    /// That may be Bob on a new device, or someone posing as him: the person
    /// is told to compare the safety number. Call before [`KeyPins::check`].
    pub fn look_alikes(&self, update: &RosterUpdate) -> Vec<RosterEntry> {
        update
            .entries
            .iter()
            .filter(|e| !e.gone && !self.pins.contains_key(&e.id))
            .filter(|e| self.by_name.get(&crate::names::look_alike_key(e.pseudonym.trim())).is_some_and(|keys| keys.iter().any(|k| *k != e.public_key)))
            .cloned()
            .collect()
    }

    pub fn len(&self) -> usize {
        self.pins.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pins.is_empty()
    }

    /// Stored as a roster body.
    pub fn encode(&self) -> Vec<u8> {
        let mut entries: Vec<RosterEntry> = self
            .pins
            .iter()
            .map(|(&id, (k, name))| RosterEntry { id, public_key: k.clone(), pseudonym: name.clone(), bot: false, host: false, gone: false, box_key: None })
            .collect();
        entries.sort_by_key(|e| e.id);
        RosterUpdate { full: true, partial: false, entries }.encode_body()
    }

    pub fn decode(data: &[u8]) -> Result<Self> {
        let mut pins = Self::default();
        for e in RosterUpdate::decode_body(data)?.entries {
            pins.pin(e.id, e.public_key, e.pseudonym);
        }
        Ok(pins)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_box_key_played_back_is_not_taken() {
        let mut book = MemberBook::default();
        book.insert(member(3, "bob"), false);
        let key = |created: u64, b: u8| SignedBoxKey { public: vec![b; 32], created, signature: vec![1; 64] };
        assert!(book.set_box_key(3, key(10, 1)));
        assert!(!book.set_box_key(3, key(10, 1)), "the same key again is nothing new");
        assert!(!book.set_box_key(3, key(5, 2)), "an older key replaced a newer one");
        assert!(!book.set_box_key(3, key(10, 3)), "a key made at the same time replaced the held one");
        assert_eq!(book.box_key(3).unwrap().public, vec![1; 32]);
        assert!(book.set_box_key(3, key(11, 4)));
        assert!(!book.set_box_key(4, key(12, 5)), "a key for someone not here");
    }

    #[test]
    fn pinned_keys_cannot_be_swapped() {
        let mut host = MemberBook::default();
        host.insert(member(0, "host"), true);
        host.insert(member(3, "bob"), false);
        let mut pins = KeyPins::default();
        let mut first = host.full_update();
        assert!(pins.check(&mut first, b"space").is_empty());
        let mut device = MemberBook::default();
        device.apply(&first);

        // The host gives Bob's id its own key.
        let mut swap = host.entry(host.get(3).unwrap(), false);
        swap.public_key = vec![0; 32];
        swap.pseudonym = "bob".into();
        let mut lie = RosterUpdate { full: false, partial: false, entries: vec![swap] };
        let refused = pins.check(&mut lie, b"space");
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].public_key, vec![0; 32]);
        device.apply(&lie);
        assert_eq!(device.get(3).unwrap().signature_key, vec![3; 32], "the pinned key stays");
        // Kept across restarts, and a removed id stays pinned.
        let mut again = KeyPins::decode(&pins.encode()).unwrap();
        assert_eq!(again, pins);
        let mut gone = RosterUpdate { full: false, partial: false, entries: vec![host.entry(host.get(3).unwrap(), true)] };
        assert!(again.check(&mut gone, b"space").is_empty());
        let mut back = RosterUpdate { full: true, partial: false, entries: vec![RosterEntry { public_key: vec![9; 32], ..host.entry(host.get(3).unwrap(), false) }] };
        assert_eq!(again.check(&mut back, b"space").len(), 1);
    }

    #[test]
    fn a_new_id_under_a_pinned_name_and_another_key_is_flagged() {
        let entry = |id: u32, key: u8, name: &str, gone: bool| RosterEntry { id, public_key: vec![key; 32], pseudonym: name.into(), bot: false, host: false, gone, box_key: None };
        let mut pins = KeyPins::default();
        let mut first = RosterUpdate { full: true, partial: false, entries: vec![entry(0, 0, "host", false), entry(3, 3, "bob", false)] };
        assert!(pins.look_alikes(&first).is_empty());
        pins.check(&mut first, b"space");
        // The host says Bob left and adds a "Bob" of its own, look-alike letters and all.
        let swap = RosterUpdate { full: false, partial: false, entries: vec![entry(3, 3, "bob", true), entry(9, 9, "Воb", false)] };
        assert!(pins.clone().check(&mut swap.clone(), b"space").is_empty(), "the check by id alone sees nothing wrong");
        let flagged = pins.look_alikes(&swap);
        assert_eq!(flagged.iter().map(|e| e.id).collect::<Vec<_>>(), vec![9]);
        // Kept across restarts.
        assert_eq!(KeyPins::decode(&pins.encode()).unwrap().look_alikes(&swap).len(), 1);
        // Someone new under a new name, or two people sharing a name from the start, is not.
        assert!(pins.look_alikes(&RosterUpdate { full: false, partial: false, entries: vec![entry(10, 10, "carol", false)] }).is_empty());
        let fresh = KeyPins::default();
        assert!(fresh.look_alikes(&RosterUpdate { full: true, partial: false, entries: vec![entry(1, 1, "alex", false), entry(2, 2, "alex", false)] }).is_empty());
    }

    #[test]
    fn safety_number_follows_ids_and_keys() {
        let mut a = MemberBook::default();
        a.insert(member(0, "host"), true);
        a.insert(member(3, "bob"), false);
        let before = a.safety_number(b"space").unwrap();
        let mut renamed = a.clone();
        renamed.insert(member(3, "robert"), false);
        assert_eq!(renamed.safety_number(b"space").unwrap(), before, "names are not in the number");
        a.insert(member(4, "carol"), false);
        assert_ne!(a.safety_number(b"space").unwrap(), before);
    }

    fn member(id: u32, name: &str) -> MemberInfo {
        MemberInfo { leaf: id, pseudonym: name.into(), signature_key: vec![id as u8; 32], is_bot: id == 7 }
    }

    #[test]
    fn roster_round_trips_and_applies() {
        let mut host = MemberBook::default();
        host.insert(member(1, "host"), true);
        host.insert(member(3, "bob"), false);
        host.insert(member(2, "alice"), false);
        host.insert(member(7, "botty"), false);
        assert_eq!(host.list().iter().map(|m| m.leaf).collect::<Vec<_>>(), vec![1, 2, 3, 7]);

        let full = RosterUpdate::decode_body(&host.full_update().encode_body()).unwrap();
        let mut device = MemberBook::default();
        assert!(device.apply(&full));
        assert_eq!(device.host_id(), Some(1));
        assert!(device.get(7).unwrap().is_bot);
        assert_eq!(device.fingerprint(2), host.fingerprint(2));
        assert_eq!(device.id_of_key(&[3u8; 32]), Some(3));
        assert_eq!(host.id_of_key(&[7u8; 32]), Some(7), "a pushed member is found by key");
        assert!(!device.apply(&full), "the same roster again changes nothing");

        // Alice leaves, Carol joins.
        let gone = host.entry(host.get(2).unwrap(), true);
        host.remove(2);
        host.insert(member(8, "carol"), false);
        let delta = RosterUpdate { full: false, partial: false, entries: vec![gone, host.entry(host.get(8).unwrap(), false)] };
        let delta = RosterUpdate::decode_body(&delta.encode_body()).unwrap();
        assert!(device.apply(&delta));
        assert_eq!(device.list(), host.list());
        assert!(!device.contains(2));
        assert_eq!(device.fingerprint(2), "");
        assert_eq!(device.id_of_key(&[2u8; 32]), None, "a removed member is still found by key");
        assert_eq!(device.id_of_key(&[8u8; 32]), Some(8));
        // A change is seen without copying the book; the same delta again is none.
        assert!(!device.apply(&delta), "an unchanged delta counted as a change");
        let mut renamed = host.entry(host.get(3).unwrap(), false);
        renamed.pseudonym = "robert".into();
        let rename = RosterUpdate { full: false, partial: false, entries: vec![renamed] };
        assert!(device.apply(&rename));
        assert_eq!(device.get(3).unwrap().pseudonym, "robert");
        let mut crowned = host.entry(host.get(3).unwrap(), false);
        crowned.pseudonym = "robert".into();
        crowned.host = true;
        assert!(device.apply(&RosterUpdate { full: false, partial: false, entries: vec![crowned] }), "a new host counted as no change");
        assert_eq!(device.host_id(), Some(3));
    }

    #[test]
    fn hostile_rosters_are_refused() {
        assert!(RosterUpdate::decode_body(&[]).is_err());
        let mut lie = vec![1];
        lie.extend_from_slice(&u32::MAX.to_be_bytes());
        assert!(RosterUpdate::decode_body(&lie).is_err());
        let long = RosterEntry { id: 1, public_key: vec![1; 32], pseudonym: "x".repeat(MAX_ENTRY_NAME + 1), bot: false, host: false, gone: false, box_key: None };
        assert!(RosterUpdate::decode_body(&RosterUpdate { full: true, partial: false, entries: vec![long] }.encode_body()).is_err());
    }

    #[test]
    fn invented_ids_cannot_fill_the_pins_past_reading() {
        let entry = |id: u32| RosterEntry { id, public_key: vec![(id % 251) as u8; 32], pseudonym: format!("m{id}"), bot: false, host: false, gone: false, box_key: None };
        let mut pins = KeyPins::default();
        let mut flood = RosterUpdate { full: false, partial: false, entries: (0..MAX_KEY_PINS as u32 + 10).map(entry).collect() };
        pins.check(&mut flood, b"space");
        assert_eq!(pins.len(), MAX_KEY_PINS, "pins grew past their cap");
        // What was pinned stays pinned, and the file still reads back.
        let mut again = KeyPins::decode(&pins.encode()).unwrap();
        assert_eq!(again, pins);
        let mut swap = RosterUpdate { full: false, partial: false, entries: vec![RosterEntry { public_key: vec![200; 32], ..entry(5) }] };
        assert_eq!(again.check(&mut swap, b"space").len(), 1);
    }

    #[test]
    fn many_removals_and_additions_out_of_order_apply_in_one_pass() {
        let mut book = MemberBook::default();
        book.insert(member(0, "host"), true);
        let adds: Vec<RosterEntry> = (1..2000u32).rev().map(|id| book.entry(&member(id, "m"), false)).collect();
        assert!(book.apply(&RosterUpdate { full: false, partial: false, entries: adds }));
        assert_eq!(book.list().iter().map(|m| m.leaf).collect::<Vec<_>>(), (0..2000).collect::<Vec<_>>());
        assert_eq!(book.get(1500).unwrap().leaf, 1500);
        let gone: Vec<RosterEntry> = (1..1000u32).map(|id| book.entry(&member(id, "m"), true)).collect();
        assert!(book.keeps_host(&RosterUpdate { full: false, partial: false, entries: gone.clone() }));
        assert!(book.apply(&RosterUpdate { full: false, partial: false, entries: gone }));
        assert_eq!(book.len(), 1001);
        assert_eq!(book.get(1500).unwrap().leaf, 1500);
        assert_eq!(book.host_id(), Some(0));
        assert_eq!(book.id_of_key(&[(1500 % 256) as u8; 32]), Some(1244), "lowest id with the key, as the scan found");
        assert_eq!(book.id_of_key(&[5u8; 32]), Some(1029));
        let mut rekeyed = member(1500, "m");
        rekeyed.signature_key = vec![0xEE; 31];
        book.insert(rekeyed, false);
        assert_eq!(book.id_of_key(&[0xEE; 31]), Some(1500), "a changed key is found");
        assert!(!book.keeps_host(&RosterUpdate { full: false, partial: false, entries: vec![book.entry(&member(0, "host"), true)] }));
    }
}
