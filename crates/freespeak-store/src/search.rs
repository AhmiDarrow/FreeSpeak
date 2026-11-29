//! Searching a room's history (large-spaces decision 6, "Search"): an
//! in-memory word index per room, built from the room's stored messages
//! the first time someone searches it and kept current as messages are
//! stored. Words are hashed; every hit is checked against the message's
//! text, so a hash collision never shows a wrong result.

use std::collections::{HashMap, HashSet};

/// Most word entries one room's index keeps; past it the oldest half goes.
pub const MAX_POSTINGS: usize = 4_000_000;
/// Most bytes of a room's newest messages an index is built from.
pub const BUILD_BYTES: u64 = 64 << 20;
/// Most results one search returns.
pub const MAX_RESULTS: usize = 50;
/// Most words a query may have.
pub const MAX_QUERY_WORDS: usize = 8;

/// Most distinct words taken from one text, so one huge message cannot flood an index.
pub const MAX_WORDS: usize = 512;

/// The words of a text, lower-cased, 2 to 32 characters, each once, at most `MAX_WORDS`.
pub fn words(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for w in text.split(|c: char| !c.is_alphanumeric()) {
        let n = w.chars().count();
        if (2..=32).contains(&n) {
            let w = w.to_lowercase();
            if seen.insert(w.clone()) {
                out.push(w);
                if out.len() == MAX_WORDS {
                    break;
                }
            }
        }
    }
    out
}

fn hash(word: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in word.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

struct RoomIndex<K> {
    /// word hash -> message keys, oldest first.
    postings: HashMap<u32, Vec<K>>,
    total: usize,
}

impl<K: Copy + Ord> RoomIndex<K> {
    fn add(&mut self, seq: K, text: &str) {
        for w in words(text) {
            self.postings.entry(hash(&w)).or_default().push(seq);
            self.total += 1;
        }
        if self.total > MAX_POSTINGS {
            // Keep the newer half: find the middle number and drop below it.
            let mut all: Vec<K> = self.postings.values().flat_map(|v| v.iter().copied()).collect();
            all.sort_unstable();
            let cut = all[all.len() / 2];
            self.total = 0;
            self.postings.retain(|_, v| {
                v.retain(|s| *s >= cut);
                !v.is_empty()
            });
            self.total = self.postings.values().map(Vec::len).sum();
        }
    }
}

pub struct SearchIndex<K = u64> {
    rooms: HashMap<u64, RoomIndex<K>>,
}

impl<K> Default for SearchIndex<K> {
    fn default() -> Self {
        Self { rooms: HashMap::new() }
    }
}

impl SearchIndex {
    /// Numbers of messages before `before` (0: any) that may hold every
    /// word of `query`, newest first, at most `limit`; and whether more may.
    /// The caller checks each against its text.
    pub fn candidates(&self, room: u64, query: &str, before: u64, limit: usize) -> (Vec<u64>, bool) {
        self.candidates_before(room, query, (before != 0).then_some(before), limit)
    }
}

impl<K: Copy + Ord> SearchIndex<K> {
    pub fn built(&self, room: u64) -> bool {
        self.rooms.contains_key(&room)
    }

    /// Build a room's index from its messages, oldest first.
    pub fn build(&mut self, room: u64, msgs: impl IntoIterator<Item = (K, String)>) {
        let mut idx = RoomIndex { postings: HashMap::new(), total: 0 };
        for (seq, text) in msgs {
            idx.add(seq, &text);
        }
        self.rooms.insert(room, idx);
    }

    /// A message stored since the index was built.
    pub fn add(&mut self, room: u64, seq: K, text: &str) {
        if let Some(idx) = self.rooms.get_mut(&room) {
            idx.add(seq, text);
        }
    }

    pub fn drop_room(&mut self, room: u64) {
        self.rooms.remove(&room);
    }

    /// Message keys before the optional bound that may hold every word of the query,
    /// newest first, and whether more may match. The caller checks each against its text.
    pub fn candidates_before(&self, room: u64, query: &str, before: Option<K>, limit: usize) -> (Vec<K>, bool) {
        let Some(idx) = self.rooms.get(&room) else { return (Vec::new(), false) };
        let q: Vec<String> = words(query).into_iter().take(MAX_QUERY_WORDS).collect();
        if q.is_empty() {
            return (Vec::new(), false);
        }
        let mut lists: Vec<&Vec<K>> = Vec::new();
        for w in &q {
            match idx.postings.get(&hash(w)) {
                Some(l) => lists.push(l),
                None => return (Vec::new(), false),
            }
        }
        // Walk the shortest list from the newest end; the others are sorted.
        lists.sort_by_key(|l| l.len());
        let mut out = Vec::new();
        for &seq in lists[0].iter().rev() {
            if before.is_some_and(|bound| seq >= bound) {
                continue;
            }
            if lists[1..].iter().all(|l| l.binary_search(&seq).is_ok()) {
                if out.len() == limit {
                    return (out, true);
                }
                out.push(seq);
            }
        }
        (out, false)
    }
}

/// Whether `text` holds every word of `query` (the check after the index).
pub fn matches(text: &str, query: &str) -> bool {
    let have = words(text);
    words(query).iter().take(MAX_QUERY_WORDS).all(|w| have.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_every_word_newest_first() {
        let mut s = SearchIndex::default();
        s.build(1, vec![(1, "The patch is out".to_string()), (2, "patch notes for 1.2".to_string()), (3, "unrelated".to_string())]);
        s.add(1, 4, "Another PATCH, with notes");
        assert_eq!(s.candidates(1, "patch", 0, 10), (vec![4, 2, 1], false));
        assert_eq!(s.candidates(1, "patch notes", 0, 10), (vec![4, 2], false));
        assert_eq!(s.candidates(1, "patch", 4, 1), (vec![2], true), "before 4, one at a time");
        assert_eq!(s.candidates(1, "nothing", 0, 10).0, Vec::<u64>::new());
        assert!(s.candidates(9, "patch", 0, 10).0.is_empty(), "a node never built");
        assert!(matches("Patch notes!", "notes patch") && !matches("patch", "patch notes"));
        assert_eq!(words("a bb, CC-dd x"), vec!["bb", "cc", "dd"]);
    }

    #[test]
    fn a_huge_message_gives_at_most_max_words() {
        let text: String = (0..20_000).map(|i| format!("w{i} w{i} ")).collect();
        let w = words(&text);
        assert_eq!(w.len(), MAX_WORDS);
        assert_eq!(w[0], "w0");
        assert_eq!(w[1], "w1", "repeats are dropped");
    }

    #[test]
    fn an_index_keeps_its_newer_half_when_full() {
        let mut s = SearchIndex::default();
        s.build(1, std::iter::empty());
        let idx = s.rooms.get_mut(&1).unwrap();
        for seq in 0..(MAX_POSTINGS as u64 + 10) {
            idx.postings.entry(1).or_default().push(seq);
        }
        idx.total = MAX_POSTINGS + 10;
        s.add(1, MAX_POSTINGS as u64 + 10, "zz");
        let idx = &s.rooms[&1];
        assert!(idx.total <= MAX_POSTINGS / 2 + 16, "{}", idx.total);
        assert!(idx.postings[&1].first().copied().unwrap() > 1000, "the old ones went");
    }
}
