//! The host's message store: what was said in each text room, kept so
//! members can fetch what they missed (large-spaces decision 6).
//!
//! Each room has a folder of segment files in the crash-safe log format
//! ([`crate::log`]): `<room>/<first seq>.log`, a new one every
//! [`SEGMENT_BYTES`]. A record holds the message's sequence number in its
//! room, its author's member id and the message as it was sent. Fetching
//! "the 50 before #1234" reads one or two segments from the end. Old
//! segments are deleted whole when they pass the space's retention, while
//! the host runs. Writes are group-committed like the rest of the host's
//! logs: a crash loses at most the last 50 ms.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::log::{self, AppendLog, RecordType};

/// A new segment is started past this size.
pub const SEGMENT_BYTES: u64 = 4 << 20;
/// Most messages one fetch returns.
pub const MAX_FETCH: usize = 100;
/// Most bytes of messages one fetch returns.
pub const MAX_FETCH_BYTES: usize = 512 << 10;

const REC_MESSAGE: RecordType = 1;

/// One stored message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    /// Its number in its room, from 1.
    pub seq: u64,
    pub author: u32,
    /// When the host stored it (seconds since 1970).
    pub at: u64,
    /// The application payload, as it was sent.
    pub payload: Vec<u8>,
}

struct RoomLog {
    dir: PathBuf,
    /// First sequence number of each segment, oldest first.
    segments: Vec<u64>,
    writer: Option<AppendLog>,
    written: u64,
    next_seq: u64,
}

pub struct ChatStore {
    root: PathBuf,
    rooms: HashMap<u64, RoomLog>,
    /// Full segments read lately (see [`Sealed`]).
    sealed: Sealed,
}

/// The few full segments read most lately, newest last. A full segment is
/// never written again, so paging back through a room reads and checks each
/// one once rather than once a page.
#[derive(Default)]
struct Sealed(Vec<(PathBuf, std::sync::Arc<Vec<Stored>>)>);

/// Most full segments kept read.
const SEALED_KEPT: usize = 3;

impl Sealed {
    /// The messages of segment `path`; `full` says it is written no more.
    fn read(&mut self, path: PathBuf, full: bool) -> Result<std::sync::Arc<Vec<Stored>>> {
        if let Some(i) = self.0.iter().position(|(p, _)| *p == path) {
            let hit = self.0.remove(i);
            let msgs = hit.1.clone();
            self.0.push(hit);
            return Ok(msgs);
        }
        let msgs = std::sync::Arc::new(log::read_file(&path)?.into_iter().filter_map(decode).collect::<Vec<_>>());
        if full {
            if self.0.len() >= SEALED_KEPT {
                self.0.remove(0);
            }
            self.0.push((path, msgs.clone()));
        }
        Ok(msgs)
    }

    /// Forget what was read under `dir` (its segments are being deleted).
    fn forget(&mut self, dir: &Path) {
        self.0.retain(|(p, _)| !p.starts_with(dir));
    }
}

fn segment_path(dir: &Path, first: u64) -> PathBuf {
    dir.join(format!("{first:020}.log"))
}

fn encode(seq: u64, author: u32, payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(12 + payload.len());
    v.extend_from_slice(&seq.to_be_bytes());
    v.extend_from_slice(&author.to_be_bytes());
    v.extend_from_slice(payload);
    v
}

fn decode(rec: log::Record) -> Option<Stored> {
    if rec.typ != REC_MESSAGE || rec.payload.len() < 12 {
        return None;
    }
    let seq = u64::from_be_bytes(rec.payload[0..8].try_into().ok()?);
    let author = u32::from_be_bytes(rec.payload[8..12].try_into().ok()?);
    Some(Stored { seq, author, at: rec.at.unwrap_or(0), payload: rec.payload[12..].to_vec() })
}

impl RoomLog {
    fn open(dir: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&dir)?;
        let mut segments: Vec<u64> = std::fs::read_dir(&dir)?
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".log")).and_then(|n| n.parse().ok()))
            .collect();
        segments.sort_unstable();
        let next_seq = match segments.last() {
            Some(&first) => log::read_file(&segment_path(&dir, first))?
                .into_iter()
                .rev()
                .find_map(decode)
                .map_or(first, |m| m.seq + 1),
            None => 1,
        };
        Ok(Self { dir, segments, writer: None, written: 0, next_seq })
    }

    fn append(&mut self, author: u32, payload: &[u8]) -> Result<u64> {
        let seq = self.next_seq;
        if self.writer.is_none() || self.written >= SEGMENT_BYTES {
            // The newest segment, or a fresh one once it is full.
            let reuse = self.segments.last().copied().filter(|&f| {
                std::fs::metadata(segment_path(&self.dir, f)).map(|m| m.len() < SEGMENT_BYTES).unwrap_or(false)
            });
            let reuse = reuse.filter(|_| self.writer.is_none());
            let first = reuse.unwrap_or(seq);
            let path = segment_path(&self.dir, first);
            let written = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let writer = AppendLog::open(path)?;
            if reuse.is_none() {
                self.segments.push(first);
            }
            self.writer = Some(writer);
            self.written = written;
        }
        let rec = encode(seq, author, payload);
        self.writer.as_mut().expect("opened above").append(REC_MESSAGE, &rec)?;
        self.written += rec.len() as u64 + 18;
        self.next_seq += 1;
        Ok(seq)
    }

    /// Up to `limit` messages before `before` (0: the newest), oldest first,
    /// and whether there are earlier ones.
    fn before(&mut self, sealed: &mut Sealed, before: u64, limit: usize) -> Result<(Vec<Stored>, bool)> {
        // Reads need no fsync: appends are unbuffered writes, which reads see at once.
        let before = if before == 0 { u64::MAX } else { before };
        let mut out: Vec<Stored> = Vec::new();
        let mut bytes = 0usize;
        let last = self.segments.len().saturating_sub(1);
        for (i, &first) in self.segments.iter().enumerate().rev() {
            if first >= before {
                continue;
            }
            // Every segment but the newest is full.
            let msgs = sealed.read(segment_path(&self.dir, first), i < last)?;
            for m in msgs.iter().rev().filter(|m| m.seq < before) {
                // At least one, however large: a big message must not wall off everything before it.
                if out.len() >= limit || (!out.is_empty() && bytes + m.payload.len() > MAX_FETCH_BYTES) {
                    out.reverse();
                    return Ok((out, true));
                }
                bytes += m.payload.len();
                out.push(m.clone());
            }
            if out.len() >= limit {
                out.reverse();
                return Ok((out, i > 0));
            }
        }
        out.reverse();
        Ok((out, false))
    }

    /// Delete segments whose newest message is older than `cutoff` (never
    /// the one being written).
    fn prune(&mut self, cutoff: std::time::SystemTime) -> usize {
        // A room writes into one segment until it fills, which a quiet room
        // may never do. Once that segment's first message is past retention
        // it is closed and a new one begun, so it can go in turn once its
        // newest message is old too (the room's numbering carries on).
        if let Some(&last) = self.segments.last().filter(|&&f| f < self.next_seq) {
            let cut = cutoff.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let first_at = log::read_file(&segment_path(&self.dir, last))
                .ok()
                .and_then(|recs| recs.into_iter().find_map(decode))
                .map(|m| m.at);
            if first_at.is_some_and(|at| at > 0 && at < cut)
                && AppendLog::open(segment_path(&self.dir, self.next_seq)).is_ok()
            {
                self.writer = None;
                self.segments.push(self.next_seq);
            }
        }
        let mut removed = 0;
        while self.segments.len() > 1 {
            let path = segment_path(&self.dir, self.segments[0]);
            let old = std::fs::metadata(&path).and_then(|m| m.modified()).map(|t| t < cutoff).unwrap_or(false);
            if !old || std::fs::remove_file(&path).is_err() {
                break;
            }
            self.segments.remove(0);
            removed += 1;
        }
        removed
    }
}

impl ChatStore {
    pub fn open(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into(), rooms: HashMap::new(), sealed: Sealed::default() }
    }

    fn room(&mut self, room: u64) -> Result<&mut RoomLog> {
        if !self.rooms.contains_key(&room) {
            let log = RoomLog::open(self.root.join(room.to_string()))?;
            self.rooms.insert(room, log);
        }
        Ok(self.rooms.get_mut(&room).expect("inserted above"))
    }

    /// Store a message; returns its number in the room.
    pub fn append(&mut self, room: u64, author: u32, payload: &[u8]) -> Result<u64> {
        if payload.len() > crate::frame::MAX_PAYLOAD {
            return Err(Error::storage("message too large to store"));
        }
        self.room(room)?.append(author, payload)
    }

    /// Up to `limit` (at most [`MAX_FETCH`]) messages before `before` (0:
    /// the newest), oldest first, and whether earlier ones exist.
    pub fn before(&mut self, room: u64, before: u64, limit: usize) -> Result<(Vec<Stored>, bool)> {
        let mut sealed = std::mem::take(&mut self.sealed);
        let got = self.room(room).and_then(|r| r.before(&mut sealed, before, limit.clamp(1, MAX_FETCH)));
        self.sealed = sealed;
        got
    }

    /// The messages with these numbers (reading only their segments),
    /// oldest first.
    pub fn get(&mut self, room: u64, seqs: &[u64]) -> Result<Vec<Stored>> {
        let r = self.room(room)?;
        let mut firsts: Vec<u64> = seqs
            .iter()
            .filter_map(|s| {
                let i = r.segments.partition_point(|f| f <= s);
                i.checked_sub(1).map(|i| r.segments[i])
            })
            .collect();
        firsts.sort_unstable();
        firsts.dedup();
        let mut out = Vec::new();
        for first in firsts {
            out.extend(log::read_file(&segment_path(&r.dir, first))?.into_iter().filter_map(decode).filter(|m| seqs.contains(&m.seq)));
        }
        out.sort_by_key(|m| m.seq);
        Ok(out)
    }

    /// The newest stored messages of `room`, up to about `max_bytes` of
    /// segments, oldest first.
    pub fn newest(&mut self, room: u64, max_bytes: u64) -> Result<Vec<Stored>> {
        let r = self.room(room)?;
        let mut take = Vec::new();
        let mut bytes = 0u64;
        for &first in r.segments.iter().rev() {
            let len = std::fs::metadata(segment_path(&r.dir, first)).map(|m| m.len()).unwrap_or(0);
            if bytes + len > max_bytes && !take.is_empty() {
                break;
            }
            bytes += len;
            take.push(first);
        }
        take.reverse();
        let mut out = Vec::new();
        for first in take {
            out.extend(log::read_file(&segment_path(&r.dir, first))?.into_iter().filter_map(decode));
        }
        Ok(out)
    }

    /// Every stored message of `room`, oldest first (to fold a Home block's
    /// posts, votes and reactions).
    pub fn all(&mut self, room: u64) -> Result<Vec<Stored>> {
        let r = self.room(room)?;
        let mut out = Vec::new();
        for &first in &r.segments {
            out.extend(log::read_file(&segment_path(&r.dir, first))?.into_iter().filter_map(decode));
        }
        Ok(out)
    }

    /// Replace everything stored for `room` with one record (a snapshot of
    /// what it adds up to). The new record goes in a fresh segment, made
    /// durable, before the old segments are deleted, so a crash between
    /// keeps one or the other. Numbering goes on. Returns its number.
    pub fn compact(&mut self, room: u64, author: u32, payload: &[u8]) -> Result<u64> {
        self.sealed.forget(&self.root.join(room.to_string()));
        let r = self.room(room)?;
        if let Some(w) = r.writer.as_mut() {
            w.sync()?;
        }
        let seq = r.next_seq;
        log::write_snapshot(&segment_path(&r.dir, seq), REC_MESSAGE, &encode(seq, author, payload))?;

        let old = std::mem::replace(&mut r.segments, vec![seq]);
        r.writer = None;
        r.written = 0;
        r.next_seq += 1;
        for first in old.into_iter().filter(|f| *f != seq) {
            let _ = std::fs::remove_file(segment_path(&r.dir, first));
        }
        Ok(seq)
    }

    /// Forget a deleted room's messages.
    pub fn drop_room(&mut self, room: u64) {
        self.rooms.remove(&room);
        self.sealed.forget(&self.root.join(room.to_string()));
        let _ = std::fs::remove_dir_all(self.root.join(room.to_string()));
    }

    /// Delete whole segments older than `days` (0 keeps everything), in
    /// every room on disk. Returns how many segments went.
    pub fn prune(&mut self, days: u32) -> usize {
        if days == 0 {
            return 0;
        }
        let cutoff = std::time::SystemTime::now() - std::time::Duration::from_secs(days as u64 * 86_400);
        let ids: Vec<u64> = std::fs::read_dir(&self.root)
            .map(|d| d.filter_map(|e| e.ok()).filter_map(|e| e.file_name().to_str().and_then(|n| n.parse().ok())).collect())
            .unwrap_or_default();
        let mut removed = 0;
        self.sealed = Sealed::default();
        for id in ids {
            if let Ok(r) = self.room(id) {
                removed += r.prune(cutoff);
            }
        }
        removed
    }

    /// `fsync` rooms whose writes have waited long enough.
    pub fn sync_if_due(&mut self) {
        for r in self.rooms.values_mut() {
            if let Some(w) = r.writer.as_mut() {
                let _ = w.sync_if_due();
            }
        }
    }

    /// How long until [`Self::sync_if_due`] has work.
    pub fn sync_wait(&self) -> Option<std::time::Duration> {
        self.rooms.values().filter_map(|r| r.writer.as_ref()?.sync_wait()).min()
    }

    /// Close idle writers (keeps open files bounded in a space with many rooms).
    pub fn close_writers(&mut self) {
        for r in self.rooms.values_mut() {
            r.writer = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        std::env::temp_dir().join(format!("fs-chatstore-{label}-{}-{nanos}", std::process::id()))
    }

    #[test]
    fn messages_page_back_in_order_and_survive_a_restart() {
        let dir = tmp("page");
        {
            let mut s = ChatStore::open(&dir);
            for i in 1..=250u32 {
                assert_eq!(s.append(3, i % 7, format!("m{i}").as_bytes()).unwrap(), i as u64);
            }
            s.append(4, 1, b"other node").unwrap();
            let (last, more) = s.before(3, 0, 50).unwrap();
            assert!(more);
            assert_eq!(last.len(), 50);
            assert_eq!((last[0].seq, last[49].seq), (201, 250), "oldest first");
            assert_eq!(last[49].payload, b"m250");
            let (page, _) = s.before(3, 201, 50).unwrap();
            assert_eq!((page[0].seq, page[49].seq), (151, 200));
        }
        let mut s = ChatStore::open(&dir);
        assert_eq!(s.append(3, 1, b"after").unwrap(), 251, "numbering goes on");
        let (first, more) = s.before(3, 11, 50).unwrap();
        assert_eq!(first.iter().map(|m| m.seq).collect::<Vec<_>>(), (1..=10).collect::<Vec<_>>());
        assert!(!more);
        assert_eq!(s.before(4, 0, 10).unwrap().0.len(), 1);
        assert_eq!(s.before(9, 0, 10).unwrap(), (Vec::new(), false), "an empty node");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Paging back through full segments gives the same messages as reading
    /// them afresh, and a room made again after it was dropped shows only its
    /// new messages.
    #[test]
    fn full_segments_read_once_still_page_right() {
        let dir = tmp("sealed");
        let mut s = ChatStore::open(&dir);
        let big = vec![b'x'; 600 << 10];
        for i in 1..=20u32 {
            let mut p = format!("m{i}:").into_bytes();
            p.extend_from_slice(&big);
            s.append(2, 1, &p).unwrap();
        }
        assert!(s.room(2).unwrap().segments.len() >= 3, "several segments");
        let mut seen = Vec::new();
        let mut before = 0;
        for _ in 0..2 {
            loop {
                let (page, more) = s.before(2, before, 3).unwrap();
                seen.extend(page.iter().rev().map(|m| m.seq));
                assert!(page.iter().all(|m| m.payload.starts_with(format!("m{}:", m.seq).as_bytes())));
                if !more {
                    break;
                }
                before = page[0].seq;
            }
            before = 0;
        }
        let once: Vec<u64> = (1..=20).rev().collect();
        assert_eq!(seen, [once.clone(), once].concat(), "both passes read every message once, in order");
        s.drop_room(2);
        s.append(2, 1, b"fresh").unwrap();
        let (page, more) = s.before(2, 0, 10).unwrap();
        assert_eq!((page.len(), more), (1, false));
        assert_eq!(page[0].payload, b"fresh");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A quiet room's only segment still goes once it is past retention, and
    /// the room's numbering carries on after it.
    #[test]
    fn a_quiet_rooms_history_passes_retention_too() {
        let dir = tmp("retain");
        let mut s = ChatStore::open(&dir);
        for i in 1..=3u32 {
            s.append(5, 1, format!("old {i}").as_bytes()).unwrap();
        }
        // Everything so far is older than this.
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(120);
        assert_eq!(s.room(5).unwrap().prune(later), 1, "the old segment went");
        assert_eq!(s.before(5, 0, 10).unwrap(), (Vec::new(), false));
        assert_eq!(s.append(5, 1, b"new").unwrap(), 4, "numbering goes on");
        assert_eq!(s.room(5).unwrap().prune(std::time::SystemTime::now() - std::time::Duration::from_secs(60)), 0, "nothing new goes");
        drop(s);
        let mut s = ChatStore::open(&dir);
        let (kept, _) = s.before(5, 0, 10).unwrap();
        assert_eq!(kept.iter().map(|m| m.seq).collect::<Vec<_>>(), vec![4]);
        assert_eq!(s.append(5, 1, b"after").unwrap(), 5);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn compaction_keeps_one_record_and_the_numbering() {
        let dir = tmp("compact");
        let mut s = ChatStore::open(&dir);
        for i in 0..50 {
            s.append(7, 1, format!("act {i}").as_bytes()).unwrap();
        }
        let seq = s.compact(7, 0, b"snapshot").unwrap();
        assert_eq!(seq, 51);
        assert_eq!(s.append(7, 1, b"after").unwrap(), 52);
        let all = s.all(7).unwrap();
        assert_eq!(all.iter().map(|m| m.payload.clone()).collect::<Vec<_>>(), vec![b"snapshot".to_vec(), b"after".to_vec()]);
        drop(s);
        let mut s = ChatStore::open(&dir);
        assert_eq!(s.all(7).unwrap().len(), 2, "after a restart too");
        assert_eq!(s.append(7, 1, b"later").unwrap(), 53);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn failed_compaction_keeps_records_and_allows_retry() {
        let dir = tmp("compact-retry");
        let mut store = ChatStore::open(&dir);
        assert_eq!(store.append(7, 1, b"first").unwrap(), 1);
        let blocked = segment_path(&dir.join("7"), 2);
        std::fs::create_dir(&blocked).unwrap();

        assert!(store.compact(7, 0, b"snapshot").is_err());
        assert_eq!(store.all(7).unwrap()[0].payload, b"first");
        std::fs::remove_dir(&blocked).unwrap();
        assert_eq!(store.compact(7, 0, b"snapshot").unwrap(), 2);
        assert_eq!(store.append(7, 1, b"last").unwrap(), 3);
        drop(store);

        let mut store = ChatStore::open(&dir);
        let messages = store.all(7).unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].payload, b"snapshot");
        assert_eq!(messages[1].payload, b"last");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_message_over_the_fetch_cap_does_not_wall_off_history() {
        let dir = tmp("wall");
        let mut s = ChatStore::open(&dir);
        s.append(1, 1, b"older").unwrap();
        s.append(1, 1, &vec![b'x'; 600 << 10]).unwrap();
        let (got, more) = s.before(1, 0, 10).unwrap();
        assert_eq!(got.len(), 1, "the large message comes alone");
        assert!(more);
        let (older, _) = s.before(1, got[0].seq, 10).unwrap();
        assert_eq!(older[0].payload, b"older");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn segments_roll_over_and_old_ones_go_whole() {
        let dir = tmp("roll");
        let mut s = ChatStore::open(&dir);
        let big = vec![b'x'; 300 << 10];
        for _ in 0..30 {
            s.append(1, 1, &big).unwrap();
        }
        let segs = std::fs::read_dir(dir.join("1")).unwrap().count();
        assert!(segs >= 2, "{segs} segments");
        // A fetch stops at the byte cap and says there is more.
        let (got, more) = s.before(1, 0, 100).unwrap();
        assert!(got.len() < 30 && more && got.iter().map(|m| m.payload.len()).sum::<usize>() <= MAX_FETCH_BYTES);
        // Nothing is old yet; with everything "old", every segment goes (the
        // one being written is closed first, and a fresh one carries on).
        assert_eq!(s.prune(30), 0);
        let room = s.room(1).unwrap();
        let removed = room.prune(std::time::SystemTime::now() + std::time::Duration::from_secs(60));
        assert_eq!(removed, segs);
        assert_eq!(s.append(1, 1, b"still writing").unwrap(), 31);
        let _ = std::fs::remove_dir_all(dir);
    }
}
