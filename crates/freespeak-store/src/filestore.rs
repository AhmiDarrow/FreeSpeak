//! Files members sent to rooms with history, kept by the host so people who were away or joined
//! later can have them too. The host holds the sealed pieces as they were sent and cannot open
//! them: their key is inside the file's sealed message, beside them in the chat store.
//!
//! Each file is `<root>/<room>/<id>.data` (its pieces, each at its place) and, once every piece
//! is there, `<id>.meta`. One without the other is the rest of a stopped send, removed at start.

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::error::{Error, Result};

/// What sealing adds to each piece (AES-GCM's tag).
const TAG: u64 = 16;
/// The smallest and largest pieces kept: what apps send, with room to change.
const PIECE: std::ops::RangeInclusive<u32> = 16 * 1024..=1024 * 1024;

pub type FileId = [u8; 16];

/// What a file's message says of it in the clear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub id: FileId,
    pub room: u32,
    pub author: u32,
    pub total_len: u64,
    pub piece_size: u32,
    pub pieces: u32,
}

impl Plan {
    /// The sealed length of piece `index`, when the plan has it.
    fn sealed_len(&self, index: u32) -> Option<u64> {
        let from = u64::from(index) * u64::from(self.piece_size);
        (index < self.pieces).then(|| (self.total_len - from).min(u64::from(self.piece_size)) + TAG)
    }

    fn at(&self, index: u32) -> u64 {
        u64::from(index) * (u64::from(self.piece_size) + TAG)
    }

    fn sealed_total(&self) -> u64 {
        self.total_len + u64::from(self.pieces) * TAG
    }

    /// Its numbers fit together, so every piece has one place and one length.
    fn sound(&self) -> bool {
        PIECE.contains(&self.piece_size)
            && u64::from(self.pieces) == self.total_len.div_ceil(u64::from(self.piece_size))
            && self.total_len > 0
    }
}

struct Kept {
    plan: Plan,
    /// Pieces here; empty once the file is whole.
    have: BTreeSet<u32>,
    whole: bool,
    /// Bytes on disk.
    bytes: u64,
    since: SystemTime,
}

pub struct FileStore {
    root: PathBuf,
    /// Most bytes kept (0: no limit); one member may hold a quarter of it.
    pub max_bytes: u64,
    files: HashMap<FileId, Kept>,
}

fn hex(id: &FileId) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<FileId> {
    let mut id = [0u8; 16];
    if s.len() != 32 || !s.is_ascii() {
        return None;
    }
    for (i, b) in id.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(id)
}

impl FileStore {
    pub fn open(root: impl Into<PathBuf>, max_bytes: u64) -> Self {
        let mut me = Self { root: root.into(), max_bytes, files: HashMap::new() };
        let rooms = fs::read_dir(&me.root).into_iter().flatten().flatten();
        for (room, dir) in rooms.filter_map(|e| Some((e.file_name().to_str()?.parse::<u32>().ok()?, e.path()))) {
            for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = e.path();
                let Some(id) = path.file_stem().and_then(|s| s.to_str()).and_then(unhex) else { continue };
                if path.extension().is_some_and(|x| x == "data") {
                    match read_meta(&path.with_extension("meta"), id, room) {
                        Some(plan) if e.metadata().is_ok_and(|m| m.len() == plan.sealed_total()) => {
                            let since = e.metadata().and_then(|m| m.modified()).unwrap_or_else(|_| SystemTime::now());
                            me.files.insert(id, Kept { plan, have: BTreeSet::new(), whole: true, bytes: plan.sealed_total(), since });
                        }
                        _ => {
                            let _ = fs::remove_file(&path);
                            let _ = fs::remove_file(path.with_extension("meta"));
                        }
                    }
                }
            }
        }
        me
    }

    fn data(&self, p: &Plan) -> PathBuf {
        self.root.join(p.room.to_string()).join(format!("{}.data", hex(&p.id)))
    }

    /// The most one member's files may take (`None`: no limit).
    fn member_cap(&self) -> Option<u64> {
        (self.max_bytes > 0).then_some(self.max_bytes / 4)
    }

    /// A file's message came: its pieces are kept as they come. An id already here, a plan
    /// that does not add up, and a file larger than one member's share are not kept.
    pub fn begin(&mut self, plan: Plan) {
        if plan.sound() && !self.files.contains_key(&plan.id) && self.member_cap().is_none_or(|cap| plan.sealed_total() <= cap) {
            self.files.insert(plan.id, Kept { plan, have: BTreeSet::new(), whole: false, bytes: 0, since: SystemTime::now() });
        }
    }

    /// Keeps a piece `author` sent of a file begun here; a piece of any other is ignored.
    /// What it costs is counted as it comes, so a file only announced pushes nothing out.
    /// A file costs as far as its furthest piece reaches, not the sum of its pieces: a
    /// piece written far into an empty file fills the gap before it with zeros on most
    /// Windows file systems, and that space is used even before anything is written there.
    pub fn put(&mut self, id: &FileId, author: u32, index: u32, sealed: &[u8]) -> Result<()> {
        let Some(k) = self.files.get(id).filter(|k| !k.whole && k.plan.author == author) else { return Ok(()) };
        let plan = k.plan;
        if k.have.contains(&index) || plan.sealed_len(index) != Some(sealed.len() as u64) {
            return Ok(());
        }
        let reach = plan.at(index) + sealed.len() as u64;
        self.make_room(id, author, reach.saturating_sub(k.bytes));
        let path = self.data(&plan);
        if let Err(e) = write_at(&path, plan.at(index), sealed) {
            self.remove(id);
            return Err(Error::storage(format!("a file was not kept: {e}")));
        }
        let Some(k) = self.files.get_mut(id) else { return Ok(()) };
        k.have.insert(index);
        k.bytes = k.bytes.max(reach);
        if k.have.len() as u32 == plan.pieces {
            // Not synced: a piece a crash cut short does not open, and the file says so there.
            let meta = format!("{} {} {} {}", plan.author, plan.total_len, plan.piece_size, plan.pieces);
            if let Err(e) = crate::storage::atomic_write(&path.with_extension("meta"), meta.as_bytes()) {
                self.remove(id);
                return Err(Error::storage(format!("a file was not kept: {e}")));
            }
            k.whole = true;
            k.have = BTreeSet::new();
        }
        Ok(())
    }

    /// Oldest first, removes the member's own files past their share, then anyone's past the
    /// whole: never the file `keep` itself.
    fn make_room(&mut self, keep: &FileId, author: u32, more: u64) {
        let Some(cap) = self.member_cap() else { return };
        loop {
            let (all, theirs) = self.files.values().fold((0, 0), |(a, t), k| (a + k.bytes, t + if k.plan.author == author { k.bytes } else { 0 }));
            let only = if theirs + more > cap {
                Some(author)
            } else if all + more > self.max_bytes {
                None
            } else {
                return;
            };
            let oldest = self
                .files
                .values()
                .filter(|k| k.plan.id != *keep && k.bytes > 0 && only.is_none_or(|a| k.plan.author == a))
                .min_by_key(|k| k.since)
                .map(|k| k.plan.id);
            match oldest {
                Some(id) => self.remove(&id),
                None => return,
            }
        }
    }

    /// The whole file's plan, when every piece is here.
    pub fn whole(&self, id: &FileId) -> Option<Plan> {
        self.files.get(id).filter(|k| k.whole).map(|k| k.plan)
    }

    /// Who sent a file kept here, whole or still coming.
    pub fn author(&self, id: &FileId) -> Option<u32> {
        self.files.get(id).map(|k| k.plan.author)
    }

    /// A piece of a whole file.
    pub fn piece(&self, id: &FileId, index: u32) -> Option<Vec<u8>> {
        let plan = self.whole(id)?;
        let mut out = vec![0; plan.sealed_len(index)? as usize];
        let mut f = File::open(self.data(&plan)).ok()?;
        f.seek(SeekFrom::Start(plan.at(index))).ok()?;
        f.read_exact(&mut out).ok()?;
        Some(out)
    }

    pub fn remove(&mut self, id: &FileId) {
        if let Some(k) = self.files.remove(id) {
            let path = self.data(&k.plan);
            let _ = fs::remove_file(path.with_extension("meta"));
            let _ = fs::remove_file(path);
        }
    }

    pub fn drop_room(&mut self, room: u32) {
        self.files.retain(|_, k| k.plan.room != room);
        let _ = fs::remove_dir_all(self.root.join(room.to_string()));
    }

    /// Removes files older than `days` (0: none), and sends that stopped a day ago.
    pub fn prune(&mut self, days: u32, now: SystemTime) {
        let older = |k: &Kept, d: u64| now.duration_since(k.since).is_ok_and(|age| age > Duration::from_secs(d * 86_400));
        let gone: Vec<FileId> =
            self.files.values().filter(|k| (days > 0 && older(k, days.into())) || (!k.whole && older(k, 1))).map(|k| k.plan.id).collect();
        for id in gone {
            self.remove(&id);
        }
    }
}

fn read_meta(path: &Path, id: FileId, room: u32) -> Option<Plan> {
    let text = fs::read_to_string(path).ok()?;
    let mut n = text.split_whitespace();
    let plan = Plan {
        id,
        room,
        author: n.next()?.parse().ok()?,
        total_len: n.next()?.parse().ok()?,
        piece_size: n.next()?.parse().ok()?,
        pieces: n.next()?.parse().ok()?,
    };
    plan.sound().then_some(plan)
}

fn write_at(path: &Path, at: u64, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut f = OpenOptions::new().create(true).truncate(false).write(true).open(path)?;
    f.seek(SeekFrom::Start(at))?;
    f.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: u32 = 16 * 1024;

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn tmp(label: &str) -> Tmp {
        let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
        Tmp(std::env::temp_dir().join(format!("fs-filestore-{label}-{}-{nanos}", std::process::id())))
    }

    fn plan(id: u8, author: u32, len: u64) -> Plan {
        Plan { id: [id; 16], room: 1, author, total_len: len, piece_size: P, pieces: len.div_ceil(P.into()) as u32 }
    }

    fn send(s: &mut FileStore, p: Plan) {
        s.begin(p);
        for i in 0..p.pieces {
            s.put(&p.id, p.author, i, &vec![i as u8 + p.id[0]; p.sealed_len(i).unwrap() as usize]).unwrap();
        }
    }

    #[test]
    fn a_whole_file_is_given_back_also_after_a_restart_and_a_part_is_not() {
        let dir = tmp("whole");
        let mut s = FileStore::open(&dir.0, 0);
        let p = plan(7, 3, u64::from(P) * 2 + 5);
        s.begin(p);
        // Out of order, twice, and one that is not the author's or not the right length.
        for i in [2, 0, 0] {
            s.put(&p.id, 3, i, &vec![i as u8; p.sealed_len(i).unwrap() as usize]).unwrap();
        }
        s.put(&p.id, 4, 1, &vec![9; p.sealed_len(1).unwrap() as usize]).unwrap();
        s.put(&p.id, 3, 1, &[9; 20]).unwrap();
        assert!(s.whole(&p.id).is_none() && s.piece(&p.id, 0).is_none(), "a part is not given out");
        let half = plan(8, 3, 100);
        s.begin(half);
        s.put(&p.id, 3, 1, &vec![1; p.sealed_len(1).unwrap() as usize]).unwrap();
        for s in [&s, &FileStore::open(&dir.0, 0)] {
            assert_eq!(s.whole(&p.id), Some(p));
            assert_eq!(s.piece(&p.id, 2), Some(vec![2; 21]));
            assert_eq!(s.piece(&p.id, 1), Some(vec![1; P as usize + 16]));
            assert_eq!(s.piece(&p.id, 3), None);
        }
        assert!(FileStore::open(&dir.0, 0).whole(&half.id).is_none());
    }

    #[test]
    fn a_stopped_send_and_a_damaged_file_are_gone_at_the_next_start() {
        let dir = tmp("part");
        let mut s = FileStore::open(&dir.0, 0);
        let (a, b) = (plan(1, 1, u64::from(P) * 2), plan(2, 1, 10));
        s.begin(a);
        s.put(&a.id, 1, 0, &vec![0; P as usize + 16]).unwrap();
        send(&mut s, b);
        let data = s.data(&b);
        fs::write(&data, b"short").unwrap();
        let s = FileStore::open(&dir.0, 0);
        assert!(s.whole(&a.id).is_none() && s.whole(&b.id).is_none());
        assert_eq!(fs::read_dir(dir.0.join("1")).unwrap().count(), 0, "nothing left behind");
    }

    #[test]
    fn a_last_piece_sent_alone_costs_the_whole_file_it_reaches_across() {
        let dir = tmp("reach");
        let one = u64::from(P) + 16;
        // Room for eight pieces in all, two for each member.
        let mut s = FileStore::open(&dir.0, one * 8);
        send(&mut s, plan(1, 1, P.into()));
        // Member 2 announces files of two pieces and sends only the second piece of each:
        // the file on disk reaches across both, so each counts as two.
        for id in 10..14 {
            let p = plan(id, 2, u64::from(P) * 2);
            s.begin(p);
            s.put(&p.id, 2, 1, &vec![1; p.sealed_len(1).unwrap() as usize]).unwrap();
        }
        let theirs: u64 = s.files.values().filter(|k| k.plan.author == 2).map(|k| k.bytes).sum();
        assert!(theirs <= one * 2, "member 2 holds {theirs} bytes, more than their share");
        assert!(s.whole(&[1; 16]).is_some(), "another member's file stays");
    }

    #[test]
    fn one_member_fills_only_their_share_and_the_oldest_goes_first() {
        let dir = tmp("share");
        let one = u64::from(P) + 16;
        // Eight files in all, so two for each member.
        let mut s = FileStore::open(&dir.0, one * 8);
        send(&mut s, plan(1, 1, P.into()));
        for id in 10..20 {
            send(&mut s, plan(id, 2, P.into()));
        }
        assert!(s.whole(&[1; 16]).is_some(), "another member's file stays");
        assert_eq!((10..20).filter(|i| s.whole(&[*i; 16]).is_some()).collect::<Vec<_>>(), vec![18, 19]);
        // Too large for a share: not kept, and it pushes nothing out.
        send(&mut s, plan(30, 2, u64::from(P) * 3));
        assert!(s.whole(&[30; 16]).is_none() && s.whole(&[19; 16]).is_some());
        // Announcing files costs the others nothing.
        for id in 40..80 {
            s.begin(plan(id, 3, P.into()));
        }
        assert!(s.whole(&[1; 16]).is_some() && s.whole(&[18; 16]).is_some());
    }

    #[test]
    fn plans_that_do_not_add_up_and_ids_in_use_are_refused() {
        let dir = tmp("plans");
        let mut s = FileStore::open(&dir.0, 0);
        for bad in [
            Plan { pieces: 5, ..plan(1, 1, 10) },
            Plan { piece_size: 0, ..plan(1, 1, 10) },
            Plan { piece_size: u32::MAX, pieces: 1, ..plan(1, 1, 10) },
            Plan { total_len: u64::MAX, pieces: u32::MAX, ..plan(1, 1, 10) },
            Plan { total_len: 0, pieces: 0, ..plan(1, 1, 10) },
        ] {
            s.begin(bad);
            s.put(&bad.id, 1, 0, &[0; 26]).unwrap();
            assert!(s.files.is_empty(), "{bad:?}");
        }
        send(&mut s, plan(1, 1, 10));
        s.begin(Plan { author: 2, ..plan(1, 1, 10) });
        s.put(&[1; 16], 2, 0, &[0; 26]).unwrap();
        assert_eq!(s.piece(&[1; 16], 0), Some(vec![1; 26]), "another member does not replace it");
    }

    #[test]
    fn files_go_with_their_node_and_their_days() {
        let dir = tmp("days");
        let mut s = FileStore::open(&dir.0, 0);
        send(&mut s, plan(1, 1, 10));
        send(&mut s, Plan { room: 2, ..plan(2, 1, 10) });
        s.prune(0, SystemTime::now() + Duration::from_secs(90 * 86_400));
        assert!(s.whole(&[1; 16]).is_some(), "0 days keeps everything");
        s.drop_room(2);
        assert!(s.whole(&[2; 16]).is_none() && s.whole(&[1; 16]).is_some() && !dir.0.join("2").exists());
        s.prune(30, SystemTime::now() + Duration::from_secs(31 * 86_400));
        assert!(s.whole(&[1; 16]).is_none());
    }
}
