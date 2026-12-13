//! Search on the device (protocol 3, docs/design/protocol-3.md section 5):
//! the host can no longer read what it keeps, so each device keeps what it
//! opened, per room, in a [`ChatStore`] whose every record is sealed with the
//! vault key, and searches it with a [`SearchIndex`]. Nothing about a search
//! is ever sent; fetching older pages asks only for a room and a position.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use crate::bots::MessageId;
use crate::chatstore::ChatStore;
use crate::host::ChatMessage;
use crate::paths::DataDir;
use crate::search::{self, SearchIndex};

/// Most bytes of a room's older history one "Search older messages too" fetches.
pub const OLDER_BYTES: u64 = search::BUILD_BYTES;

const PUT: u8 = 1;
const EDIT: u8 = 2;
const DELETE: u8 = 3;

/// A message found on this device.
#[derive(Clone, Debug)]
pub struct Hit {
    pub msg: ChatMessage,
    /// When it was stored or heard (seconds since 1970).
    pub at: u64,
    /// A copy kept from before end-to-end encryption.
    pub old: bool,
}

/// How far fetching a room's older pages has got.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Older {
    pub messages: u64,
    pub bytes: u64,
    pub running: bool,
    /// It stopped by itself: at the start of what the hub keeps, or at [`OLDER_BYTES`].
    pub done: bool,
    /// It reached the start of what the hub keeps.
    pub whole: bool,
}

/// Message time and local insertion order, so equal timestamps sort together.
type OrderKey = (u64, u64);

/// What a record changed.
enum Change {
    /// A message newer than every one held, at this key.
    Newest(OrderKey),
    Other,
}

#[derive(Default)]
struct Room {
    msgs: BTreeMap<OrderKey, Hit>,
    keys: HashMap<MessageId, OrderKey>,
    next_order: u64,
}

/// A small reader over a record.
struct Rd<'a>(&'a [u8]);
impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = (self.0.get(..n)?, self.0.get(n..)?);
        self.0 = b;
        Some(a)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_be_bytes(self.take(8)?.try_into().ok()?))
    }
    fn id(&mut self) -> Option<MessageId> {
        self.take(16)?.try_into().ok()
    }
    fn str(&mut self, n: usize) -> Option<String> {
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
}

impl Room {
    /// Apply one record; `None`: nothing changed.
    fn apply(&mut self, room: u32, rec: &[u8]) -> Option<Change> {
        let (&op, rest) = rec.split_first()?;
        let mut r = Rd(rest);
        let id = r.id()?;
        match op {
            PUT => {
                let (author, ts, at) = (r.u32()?, r.u64()?, r.u64()?);
                let n = u16::from_be_bytes(r.take(2)?.try_into().ok()?) as usize;
                let pseudonym = r.str(n)?;
                let text = r.str(r.0.len())?;
                if let Some(k) = self.keys.get(&id) {
                    let h = self.msgs.get_mut(k)?;
                    if h.msg.text == text || h.msg.sender_leaf != author {
                        return None;
                    }
                    h.msg.text = text;
                    return Some(Change::Other);
                }
                let time = if ts > 0 { ts } else { at.saturating_mul(1000) };
                let key = (time, self.next_order);
                self.next_order += 1;
                let newest = self.msgs.last_key_value().is_none_or(|(k, _)| *k < key);
                let msg = ChatMessage { sender_leaf: author, pseudonym, text, room_id: room, ts, msg_id: id, ..Default::default() };
                self.msgs.insert(key, Hit { msg, at, old: false });
                self.keys.insert(id, key);
                Some(if newest { Change::Newest(key) } else { Change::Other })
            }
            EDIT => {
                let author = r.u32()?;
                let text = r.str(r.0.len())?;
                let h = self.msgs.get_mut(self.keys.get(&id)?)?;
                // Only its author changes a message.
                if h.msg.sender_leaf != author || h.msg.text == text {
                    return None;
                }
                h.msg.text = text;
                Some(Change::Other)
            }
            DELETE => {
                let k = self.keys.remove(&id)?;
                self.msgs.remove(&k);
                Some(Change::Other)
            }
            _ => None,
        }
    }
}

/// What this device opened, kept sealed on disk, and searched there.
#[derive(Default)]
pub struct LocalSearch {
    /// None without a vault key: then nothing is written.
    store: Option<(ChatStore, [u8; 16])>,
    /// Where `store` keeps its files, for [`Self::preload`].
    root: PathBuf,
    index: SearchIndex<OrderKey>,
    rooms: HashMap<u32, Room>,
    /// The plaintext log of protocol 2, read when first searched.
    legacy_path: Option<PathBuf>,
    legacy: Option<Vec<Hit>>,
    older: HashMap<u32, Older>,
    /// Rooms with a page of [`Self::older`]'s fetch on its way.
    awaiting: HashSet<u32>,
    /// Records for rooms not read from disk yet, applied once they are (see [`Self::load_soon`]).
    pending: HashMap<u32, Vec<Vec<u8>>>,
    /// Rooms being read on a thread of their own.
    loading: HashSet<u32>,
}

/// Records held for one unread room at most: a room is read in moments, so this is only
/// a bound for a disk that has stopped answering.
const PENDING_MAX: usize = 20_000;

/// All of a room's records kept on this device, opened and applied in order: every message
/// stays searchable (a cap would drop the oldest). [`LocalSearch::preload`] does this off the lock.
fn load(store: &mut ChatStore, key: &[u8; 16], id: u32) -> Option<Room> {
    let mut r = Room::default();
    for rec in store.all(id as u64).ok()? {
        if let Ok(plain) = crate::vault::open(key, &purpose(id), &rec.payload) {
            r.apply(id, &plain);
        }
    }
    Some(r)
}

/// One room's records are bound to it.
fn purpose(room: u32) -> Vec<u8> {
    [crate::vault::PURPOSE_LOCAL_SEARCH, &room.to_be_bytes()].concat()
}

impl LocalSearch {
    pub fn open(dir: &DataDir) -> Self {
        let vault = std::fs::read(dir.identity()).ok().and_then(|b| crate::vault::key_from_identity_file(&b).ok());
        Self { store: vault.map(|k| (ChatStore::open(dir.local_search()), k)), root: dir.local_search(), legacy_path: Some(dir.messages()), ..Default::default() }
    }

    fn room(&mut self, id: u32) -> &mut Room {
        self.ensure(id);
        self.rooms.entry(id).or_default()
    }

    /// Reads `id` if it is not held yet, then applies what arrived for it meanwhile.
    fn ensure(&mut self, id: u32) {
        if !self.rooms.contains_key(&id) {
            let store = &mut self.store;
            let r = store.as_mut().and_then(|(s, key)| load(s, key, id)).unwrap_or_default();
            self.rooms.insert(id, r);
        }
        if let Some(recs) = self.pending.remove(&id) {
            for rec in recs {
                self.record(id, rec);
            }
        }
    }

    /// For the network thread: reads `room` on a thread of its own, so a long history never
    /// holds up chat and voice. What arrives for it meanwhile waits in memory, and is applied
    /// (and written) once the room is read, so nothing is written twice.
    pub fn load_soon(found: &std::sync::Arc<std::sync::Mutex<LocalSearch>>, room: u32) {
        let start = found.lock().is_ok_and(|mut f| f.store.is_some() && !f.rooms.contains_key(&room) && f.loading.insert(room));
        if !start {
            return;
        }
        let found2 = found.clone();
        let read = move || {
            LocalSearch::preload(&found2, room);
            if let Ok(mut f) = found2.lock() {
                f.loading.remove(&room);
                f.ensure(room);
            }
        };
        if std::thread::Builder::new().name("freespeak-search-load".into()).spawn(read).is_err() {
            if let Ok(mut f) = found.lock() {
                f.loading.remove(&room);
            }
            LocalSearch::preload(found, room);
        }
    }

    /// Reads `room` from disk without holding `found`, so a long history does not keep the
    /// network thread and the window waiting on the lock; then keeps it unless another
    /// caller got there first. Anything written to a room is written after it is loaded,
    /// under the lock, so a copy read here is never missing a record.
    pub fn preload(found: &std::sync::Mutex<LocalSearch>, room: u32) {
        let job = found.lock().ok().and_then(|f| match &f.store {
            Some((_, key)) if !f.rooms.contains_key(&room) => Some((f.root.clone(), *key)),
            _ => None,
        });
        let Some((root, key)) = job else { return };
        // A second reader over the same files: opening one only reads.
        // A read that failed (a segment caught mid-roll-over, say) keeps nothing: the room
        // is then loaded under the lock on first use, as before, rather than cached empty.
        let Some(r) = load(&mut ChatStore::open(root), &key, room) else { return };
        if let Ok(mut f) = found.lock() {
            f.rooms.entry(room).or_insert(r);
            f.ensure(room);
        }
    }

    fn record(&mut self, room: u32, rec: Vec<u8>) {
        if self.loading.contains(&room) && !self.rooms.contains_key(&room) {
            let held = self.pending.entry(room).or_default();
            if held.len() < PENDING_MAX {
                held.push(rec);
            }
            return;
        }
        let Some(change) = self.room(room).apply(room, &rec) else { return };
        // A newest message joins the index in place; anything else out of order builds it again.
        match change {
            Change::Newest(k) => self.index.add(room as u64, k, &self.rooms[&room].msgs[&k].msg.text),
            Change::Other => self.index.drop_room(room as u64),
        }
        if let Some((s, key)) = &mut self.store {
            if let Ok(sealed) = crate::vault::seal(key, &purpose(room), &rec) {
                let _ = s.append(room as u64, 0, &sealed);
            }
        }
    }

    /// Keep a message this device opened (never one waiting for its key).
    pub fn put(&mut self, m: &ChatMessage, at: u64) {
        if m.locked || m.text.is_empty() || m.msg_id == [0; 16] {
            return;
        }
        let name = m.pseudonym.as_bytes();
        let name = &name[..name.len().min(u16::MAX as usize)];
        let mut rec = vec![PUT];
        rec.extend_from_slice(&m.msg_id);
        rec.extend_from_slice(&m.sender_leaf.to_be_bytes());
        rec.extend_from_slice(&m.ts.to_be_bytes());
        rec.extend_from_slice(&at.to_be_bytes());
        rec.extend_from_slice(&(name.len() as u16).to_be_bytes());
        rec.extend_from_slice(name);
        rec.extend_from_slice(m.text.as_bytes());
        self.record(m.room_id, rec);
    }

    /// Its author changed a message.
    pub fn edit(&mut self, room: u32, id: MessageId, author: u32, text: &str) {
        let mut rec = vec![EDIT];
        rec.extend_from_slice(&id);
        rec.extend_from_slice(&author.to_be_bytes());
        rec.extend_from_slice(text.as_bytes());
        self.record(room, rec);
    }

    pub fn delete(&mut self, room: u32, id: MessageId) {
        let mut rec = vec![DELETE];
        rec.extend_from_slice(&id);
        self.record(room, rec);
    }

    /// The messages of `room` holding every word of `query`, newest first, at most
    /// [`search::MAX_RESULTS`]; copies from before end-to-end encryption last.
    pub fn search(&mut self, room: u32, query: &str) -> Vec<Hit> {
        if search::words(query).is_empty() {
            return Vec::new();
        }
        self.room(room);
        let r = &self.rooms[&room];
        if !self.index.built(room as u64) {
            self.index.build(room as u64, r.msgs.iter().map(|(k, h)| (*k, h.msg.text.clone())));
        }
        let (keys, _) = self.index.candidates_before(room as u64, query, None, search::MAX_RESULTS);
        let mut out: Vec<Hit> = keys.iter().filter_map(|k| r.msgs.get(k)).filter(|h| search::matches(&h.msg.text, query)).cloned().collect();
        let remaining = search::MAX_RESULTS - out.len();
        if remaining > 0 {
            let legacy = self.legacy.get_or_insert_with(|| self.legacy_path.as_deref().map(legacy_copies).unwrap_or_default());
            out.extend(
                legacy.iter().rev()
                    .filter(|h| h.msg.room_id == room && search::matches(&h.msg.text, query))
                    .take(remaining)
                    .cloned(),
            );
        }
        out
    }

    /// A small window of messages the device has already opened, starting just before the
    /// reading bookmark. No host request and no copies from the legacy plaintext log.
    pub(crate) fn around(&mut self, room: u32, id: MessageId) -> Vec<Hit> {
        let room = self.room(room);
        let Some(&at) = room.keys.get(&id) else { return Vec::new() };
        let mut page: Vec<_> = room.msgs.range(..at).rev().take(20).map(|(_, hit)| hit.clone()).collect();
        page.reverse();
        page.extend(room.msgs.range(at..).take(80).map(|(_, hit)| hit.clone()));
        page
    }

    /// Resolve one exact reference from the local encrypted message store.
    pub fn saved_message(&mut self, room: u32, id: MessageId) -> Option<Hit> {
        let r = self.room(room);
        r.msgs.get(r.keys.get(&id)?).cloned()
    }

    /// Apply local metadata filters before the result limit.
    pub fn matching(&mut self, room: u32, predicate: impl Fn(&Hit) -> bool) -> Vec<Hit> {
        self.room(room).msgs.values().rev().filter(|hit| predicate(hit)).take(search::MAX_RESULTS).cloned().collect()
    }

    /// Make written records durable on their clock.
    pub fn sync_if_due(&mut self) {
        if let Some((s, _)) = &mut self.store {
            s.sync_if_due();
        }
    }

    pub fn older(&self, room: u32) -> Option<Older> {
        self.older.get(&room).copied()
    }

    /// Start fetching `room`'s older pages: false when it is already running.
    pub(crate) fn start_older(&mut self, room: u32) -> bool {
        if self.older.get(&room).is_some_and(|o| o.running) || self.awaiting.contains(&room) {
            return false;
        }
        self.older.insert(room, Older { running: true, ..Default::default() });
        self.awaiting.insert(room);
        true
    }

    pub fn cancel_older(&mut self, room: u32) {
        if let Some(o) = self.older.get_mut(&room) {
            o.running = false;
        }
    }

    /// The request for the next page could not be sent: the fetch stops.
    pub(crate) fn older_unsent(&mut self, room: u32) {
        self.awaiting.remove(&room);
        self.cancel_older(room);
    }

    /// The fetch's page is due for `room` (the answer is its, not the window's).
    pub(crate) fn awaits(&self, room: u32) -> bool {
        self.awaiting.contains(&room)
    }

    /// A page of the fetch came: where the next one starts, if it goes on.
    pub(crate) fn older_page(&mut self, room: u32, messages: u64, bytes: u64, oldest: u64, more: bool) -> Option<u64> {
        self.awaiting.remove(&room);
        let o = self.older.get_mut(&room)?;
        if !o.running {
            return None;
        }
        o.messages += messages;
        o.bytes += bytes;
        if more && oldest > 1 && o.bytes < OLDER_BYTES {
            self.awaiting.insert(room);
            return Some(oldest);
        }
        *o = Older { running: false, done: true, whole: !more, ..*o };
        None
    }
}

/// The chat lines kept in the clear before end-to-end encryption
/// (`room=<id> <name>: <text>`), as they were written.
fn legacy_copies(path: &std::path::Path) -> Vec<Hit> {
    let recs = crate::log::read_file(path).unwrap_or_default();
    recs.into_iter()
        .filter(|r| r.typ == crate::log::REC_CHAT)
        .filter_map(|r| {
            let line = String::from_utf8(r.payload).ok()?;
            let (room, rest) = line.strip_prefix("room=")?.split_once(' ')?;
            let (name, text) = rest.split_once(": ")?;
            let room_id: u32 = room.parse().ok()?;
            let at = r.at.unwrap_or(0);
            let msg = ChatMessage { pseudonym: name.into(), text: text.into(), room_id, msg_id: crate::bots::legacy_message_id(0, at, room_id, text), ..Default::default() };
            Some(Hit { msg, at, old: true })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: u8, author: u32, ts: u64, text: &str) -> ChatMessage {
        ChatMessage { msg_id: [id; 16], sender_leaf: author, pseudonym: "ann".into(), ts, text: text.into(), room_id: 1, ..Default::default() }
    }

    #[test]
    fn equal_timestamps_keep_distinct_messages_in_order() {
        let mut local = LocalSearch::default();
        local.put(&msg(1, 5, u64::MAX - 1, "map one"), 1);
        local.put(&msg(2, 5, u64::MAX, "map two"), 2);
        assert_eq!(local.search(1, "map").len(), 2);
        // Equal timestamps after the search index exists also get distinct keys.
        local.put(&msg(3, 5, u64::MAX, "map three"), 3);
        local.put(&msg(4, 5, u64::MAX - 1, "map four"), 4);
        let ids = |hits: Vec<Hit>| hits.iter().map(|h| h.msg.msg_id[0]).collect::<Vec<_>>();
        assert_eq!(ids(local.search(1, "map")), vec![3, 2, 4, 1]);
        assert_eq!(ids(local.matching(1, |_| true)), vec![3, 2, 4, 1]);
        local.delete(1, [2; 16]);
        assert_eq!(ids(local.search(1, "map")), vec![3, 4, 1]);
    }

    #[test]
    fn kept_sealed_edited_deleted_and_back_after_a_restart() {
        let root = std::env::temp_dir().join(format!("fs-local-search-{}-{}", std::process::id(), crate::frame::unix_millis()));
        let dir = DataDir::new(root.clone());
        dir.ensure().unwrap();
        std::fs::write(dir.identity(), b"an identity").unwrap();
        {
            let mut s = LocalSearch::open(&dir);
            s.put(&msg(1, 5, 1000, "raid at nine"), 1);
            s.put(&msg(3, 5, 3000, "raid snacks"), 3);
            // An older page arrives after the newer message.
            s.put(&msg(2, 6, 2000, "the raid map"), 2);
            assert_eq!(s.search(1, "raid").iter().map(|h| h.msg.msg_id[0]).collect::<Vec<_>>(), vec![3, 2, 1]);
            s.edit(1, [1; 16], 6, "not the author's: raid kept");
            s.edit(1, [1; 16], 5, "meeting at nine");
            s.delete(1, [2; 16]);
            s.put(&ChatMessage { locked: true, ..msg(4, 5, 4000, "raid") }, 4);
            assert_eq!(s.search(1, "raid").len(), 1);
            assert_eq!(s.search(1, "meeting")[0].msg.msg_id, [1; 16]);
            s.store.as_mut().unwrap().0.close_writers();
        }
        let mut files = Vec::new();
        for e in std::fs::read_dir(dir.local_search().join("1")).unwrap().flatten() {
            files.extend(std::fs::read(e.path()).unwrap());
        }
        assert!(!files.is_empty() && !files.windows(4).any(|w| w == b"raid" || w == b"nine"), "the plaintext is on disk");
        let mut s = LocalSearch::open(&dir);
        assert_eq!(s.search(1, "raid").iter().map(|h| h.msg.text.clone()).collect::<Vec<_>>(), vec!["raid snacks"]);
        assert_eq!(s.search(1, "meeting nine").len(), 1);
        let page: Vec<_> = s.around(1, [3; 16]).into_iter().map(|hit| hit.msg.text).collect();
        assert_eq!(page, ["meeting at nine", "raid snacks"]);
        assert!(s.around(1, [2; 16]).is_empty());
        assert!(s.around(2, [3; 16]).is_empty());
        // Loaded outside the lock, the room is the same; a room loaded already is kept.
        let found = std::sync::Mutex::new(LocalSearch::open(&dir));
        LocalSearch::preload(&found, 1);
        assert!(found.lock().unwrap().rooms.contains_key(&1));
        found.lock().unwrap().put(&msg(5, 5, 5000, "raid again"), 5);
        LocalSearch::preload(&found, 1);
        let texts: Vec<_> = found.lock().unwrap().search(1, "raid").into_iter().map(|h| h.msg.text).collect();
        assert_eq!(texts, ["raid again", "raid snacks"]);

        // Read on a thread of its own: what arrives while the room is read waits, then is
        // applied once, so a message heard again is not written twice.
        let found = std::sync::Arc::new(std::sync::Mutex::new(LocalSearch::open(&dir)));
        {
            let mut f = found.lock().unwrap();
            f.loading.insert(1);
            f.put(&msg(6, 5, 6000, "raid at dawn"), 6);
            f.put(&msg(5, 5, 5000, "raid again"), 5);
            assert!(!f.rooms.contains_key(&1), "nothing is read on the network thread");
            f.loading.remove(&1);
        }
        LocalSearch::load_soon(&found, 1);
        let texts = |found: &std::sync::Mutex<LocalSearch>| -> Vec<String> {
            found.lock().unwrap().search(1, "raid").into_iter().map(|h| h.msg.text).collect()
        };
        assert_eq!(texts(&found), ["raid at dawn", "raid again", "raid snacks"]);
        found.lock().unwrap().store.as_mut().unwrap().0.close_writers();
        let again = std::sync::Mutex::new(LocalSearch::open(&dir));
        assert_eq!(texts(&again), ["raid at dawn", "raid again", "raid snacks"], "kept once each");
        let _ = std::fs::remove_dir_all(root);
    }
}
