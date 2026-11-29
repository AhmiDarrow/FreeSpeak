//! Per-session drafts and saved-message references, sealed with the local identity.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use freespeak_core::{bots::MessageId, paths::DataDir, storage::atomic_write, vault};

const PURPOSE: &[u8] = b"private-conversation-state";
const SAVE_DELAY: Duration = Duration::from_millis(400);

#[derive(Default)]
pub struct LocalChat {
    store: Option<(PathBuf, [u8; 16], Vec<u8>)>,
    drafts: BTreeMap<u32, String>,
    saved: BTreeMap<u32, BTreeSet<MessageId>>,
    changed: Option<Instant>,
}

impl LocalChat {
    pub fn load(profile: &Path, session: &Path, id: Option<[u8; 16]>, friend: bool) -> Self {
        let Some(id) = id else { return Self::default() };
        if session.as_os_str().is_empty() {
            return Self::default();
        }
        let Ok(identity) = std::fs::read(DataDir::new(profile.to_path_buf()).identity()) else {
            return Self::default();
        };
        let Ok(key) = vault::key_from_identity_file(&identity) else {
            return Self::default();
        };
        let path = session.join("private-conversation-state.vault");
        let mut state = Self::default();
        let purpose = [PURPOSE, &[u8::from(friend)], &id].concat();
        state.store = Some((path.clone(), key, purpose.clone()));
        if let Ok(bytes) = std::fs::read(&path) {
            let Ok(plain) = vault::open(&key, &purpose, &bytes) else {
                // Keep an unreadable file intact.
                state.store = None;
                return state;
            };
            let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(&plain) else {
                state.store = None;
                return state;
            };
            let (Ok(drafts), Ok(saved)) = (
                serde_json::from_value(value["drafts"].take()),
                serde_json::from_value(value["saved"].take()),
            ) else {
                state.store = None;
                return state;
            };
            state.drafts = drafts;
            state.saved = saved;
        }
        state
    }

    pub fn draft(&self, room: u32) -> &str {
        self.drafts.get(&room).map(String::as_str).unwrap_or_default()
    }

    pub fn remember(&mut self, room: u32, draft: &str) {
        if self.draft(room) == draft {
            return;
        }
        if draft.is_empty() {
            self.drafts.remove(&room);
        } else {
            self.drafts.insert(room, draft.to_owned());
        }
        self.changed = Some(Instant::now());
    }

    pub fn saved(&self, room: u32, id: &MessageId) -> bool {
        self.saved.get(&room).is_some_and(|ids| ids.contains(id))
    }

    pub fn saved_ids(&self, room: u32) -> impl Iterator<Item = MessageId> + '_ {
        self.saved.get(&room).into_iter().flatten().copied()
    }

    pub fn toggle(&mut self, room: u32, id: MessageId) {
        let ids = self.saved.entry(room).or_default();
        if !ids.remove(&id) {
            ids.insert(id);
        }
        if ids.is_empty() {
            self.saved.remove(&room);
        }
        self.changed = Some(Instant::now());
        self.flush();
    }

    pub fn forget(&mut self, room: u32, id: &MessageId) {
        if self.saved(room, id) {
            self.toggle(room, *id);
        }
    }

    pub fn retain_rooms(&mut self, visible: impl Fn(u32) -> bool) {
        let before = self.drafts.len() + self.saved.len();
        self.drafts.retain(|id, _| visible(*id));
        self.saved.retain(|id, _| visible(*id));
        if before != self.drafts.len() + self.saved.len() {
            self.changed = Some(Instant::now());
            self.flush();
        }
    }

    pub fn flush_if_due(&mut self) {
        if self.changed.is_some_and(|at| at.elapsed() >= SAVE_DELAY) {
            self.flush();
        }
    }

    pub fn flush(&mut self) {
        if self.changed.take().is_none() {
            return;
        }
        let Some((path, key, purpose)) = &self.store else { return };
        let sealed = serde_json::to_vec(&serde_json::json!({
            "drafts": self.drafts,
            "saved": self.saved,
        }))
        .ok()
        .and_then(|plain| vault::seal(key, purpose, &plain).ok());
        if !sealed.is_some_and(|blob| atomic_write(path, &blob).is_ok()) {
            self.changed = Some(Instant::now());
        }
    }
}

impl Drop for LocalChat {
    fn drop(&mut self) {
        self.flush();
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_conversations_keep_separate_drafts_and_seal_saved_references() {
        let nonce = freespeak_core::identity::random_bytes::<16>().unwrap();
        let root = std::env::temp_dir().join(format!("fs-local-chat-{nonce:?}"));
        let session = root.join("session");
        std::fs::create_dir_all(&session).unwrap();
        std::fs::write(DataDir::new(root.clone()).identity(), b"test vault key").unwrap();

        let id = [1; 16];
        let mut state = LocalChat::load(&root, &session, Some(id), false);
        state.remember(1, "first local draft");
        state.remember(2, "separate local draft");
        state.toggle(2, [3; 16]);
        drop(state);

        let mut state = LocalChat::load(&root, &session, Some(id), false);
        assert_eq!(state.draft(1), "first local draft");
        assert_eq!(state.draft(2), "separate local draft");
        assert_eq!(state.saved_ids(2).collect::<Vec<_>>(), vec![[3; 16]]);
        let unrelated = LocalChat::load(&root, &session, Some([2; 16]), false);
        assert!(unrelated.draft(2).is_empty());
        assert_eq!(unrelated.saved_ids(2).count(), 0);

        state.retain_rooms(|room| room == 1);
        let restored = LocalChat::load(&root, &session, Some(id), false);
        assert!(restored.draft(2).is_empty());
        assert_eq!(restored.saved_ids(2).count(), 0);
        assert!(!std::fs::read(session.join("private-conversation-state.vault")).unwrap().windows(17).any(|w| w == b"first local draft"));
        let _ = std::fs::remove_dir_all(root);
    }
}
