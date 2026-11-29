//! Opt-in list for bot direct messages.
//!
//! A bot cannot open a DM with a person until that person has allowed it
//! on this device. The bot's own process is not the gate: the recipient is.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::paths::DataDir;
use crate::storage::atomic_write;

fn allow_path(root: &Path) -> PathBuf {
    DataDir::new(root).bot_dm_allow()
}

fn peers_path(root: &Path) -> PathBuf {
    DataDir::new(root).root.join("bot-peers.txt")
}

fn load_set(path: &Path) -> BTreeSet<String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return BTreeSet::new();
    };
    text.lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect()
}

fn save_set(path: &Path, set: &BTreeSet<String>) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut text = String::from("# bot fingerprints\n");
    for fp in set {
        text.push_str(fp);
        text.push('\n');
    }
    atomic_write(path, text.as_bytes()).map_err(|e| Error::storage(format!("bot dm list: {e}")))
}

/// Remember that this fingerprint belongs to a bot, so later DMs can be gated.
pub fn remember_bot_peer(root: &Path, fingerprint: &str) -> Result<()> {
    if fingerprint.is_empty() {
        return Ok(());
    }
    let path = peers_path(root);
    let mut set = load_set(&path);
    if set.insert(fingerprint.to_string()) {
        save_set(&path, &set)?;
    }
    Ok(())
}

pub fn is_known_bot_peer(root: &Path, fingerprint: &str) -> bool {
    load_set(&peers_path(root)).contains(fingerprint)
}

/// The person on this device opted in to DMs from this bot.
pub fn allow_bot_dm(root: &Path, fingerprint: &str) -> Result<()> {
    if fingerprint.is_empty() {
        return Err(Error::invite("missing bot fingerprint"));
    }
    let path = allow_path(root);
    let mut set = load_set(&path);
    set.insert(fingerprint.to_string());
    save_set(&path, &set)
}

pub fn revoke_bot_dm(root: &Path, fingerprint: &str) -> Result<()> {
    let path = allow_path(root);
    let mut set = load_set(&path);
    set.remove(fingerprint);
    save_set(&path, &set)
}

pub fn is_bot_dm_allowed(root: &Path, fingerprint: &str) -> bool {
    load_set(&allow_path(root)).contains(fingerprint)
}

/// Whether this device may open a DM with `peer_fingerprint`.
///
/// If this process is itself a bot, the call is allowed: the recipient's
/// device is the one that must opt in. If the peer is a known bot, the
/// local person must have opted in.
pub fn dm_permitted(root: &Path, local_is_bot: bool, peer_fingerprint: &str) -> Result<()> {
    if local_is_bot {
        return Ok(());
    }
    if is_known_bot_peer(root, peer_fingerprint) && !is_bot_dm_allowed(root, peer_fingerprint) {
        return Err(Error::invite(
            "this bot cannot message you until you opt in to bot DMs",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let p = std::env::temp_dir().join(format!("fs-bot-dm-{nanos}"));
        let _ = std::fs::create_dir_all(&p);
        p
    }

    #[test]
    fn opt_in_is_required_for_known_bots() {
        let root = tmp();
        remember_bot_peer(&root, "botfp").unwrap();
        assert!(dm_permitted(&root, false, "botfp").is_err());
        allow_bot_dm(&root, "botfp").unwrap();
        assert!(dm_permitted(&root, false, "botfp").is_ok());
        // A bot process may still open its side; the person is the gate.
        revoke_bot_dm(&root, "botfp").unwrap();
        assert!(dm_permitted(&root, true, "botfp").is_ok());
        // Unknown peers (ordinary people) are not gated by this list.
        assert!(dm_permitted(&root, false, "humanfp").is_ok());
        let _ = std::fs::remove_dir_all(root);
    }
}
