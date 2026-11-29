//! Private friend pairing and 1:1 DMs over a two-member MLS group.
//!
//! A one-time `freespeak-friend:` invite (the same text can be a code, a
//! link, or a QR payload) exchanges identity keys. After that, messages use
//! the existing MLS stack in a 2-member group. There is no account and no
//! central server. The friend list is stored in the local encrypted roster.

use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::client::{self, ClientHandle};
use crate::error::{Error, Result};
use crate::host::{self, HostConfig, HostHandle};
use crate::identity::{self, DeviceIdentity};
use crate::invite::Invite;
use crate::net;
use crate::node::NodeKind;
use crate::roster::{
    self, hex16, now_secs, FriendRecord, FriendRole, Roster, FRIEND_INVITE_PREFIX, FRIEND_PORT,
};

pub const DEFAULT_FRIEND_TTL_SECS: u64 = 24 * 60 * 60;

pub struct FriendOffer {
    pub record: FriendRecord,
    pub token: String,
    pub handle: HostHandle,
}

pub enum DmSession {
    Host(HostHandle),
    Client(ClientHandle),
}

impl DmSession {
    pub fn send_chat(&self, text: &str) -> Result<()> {
        match self {
            DmSession::Host(h) => h.send_chat(text).map(|_| ()),
            DmSession::Client(c) => c.send_chat(text).map(|_| ()),
        }
    }

    pub fn try_recv(&self) -> Option<crate::host::ChatMessage> {
        match self {
            DmSession::Host(h) => h.try_recv(),
            DmSession::Client(c) => c.try_recv(),
        }
    }

    pub fn shutdown(&self) {
        match self {
            DmSession::Host(h) => h.shutdown(),
            DmSession::Client(c) => c.shutdown(),
        }
    }

    pub fn is_host(&self) -> bool {
        matches!(self, DmSession::Host(_))
    }

    pub fn snapshot_safety(&self) -> Result<(String, String, u32)> {
        match self {
            DmSession::Host(h) => {
                let s = h.snapshot()?;
                Ok((s.safety_number, s.host_fingerprint, s.members.len() as u32))
            }
            DmSession::Client(c) => {
                let s = c.snapshot()?;
                Ok((s.safety_number, s.host_fingerprint, s.members.len() as u32))
            }
        }
    }
}

fn new_friend_dir(root: &Path, id: &[u8; 16]) -> PathBuf {
    root.join("friends").join(hex16(id))
}

fn rel_friend_path(id: &[u8; 16]) -> String {
    format!("friends/{}", hex16(id))
}

fn bind_from_advertise(advertise: &str) -> String {
    // Re-bind the same port we advertised on. Fall back to the default
    // friends port if the saved address cannot be parsed.
    if let Some((_, port)) = advertise.rsplit_once(':') {
        if port.parse::<u16>().is_ok() {
            if advertise.starts_with('[') {
                return format!("[::]:{port}");
            }
            // Keep a loopback advertise loopback; otherwise listen on all
            // interfaces so a LAN friend can reconnect.
            if advertise.starts_with("127.") || advertise.starts_with("localhost:") {
                return format!("127.0.0.1:{port}");
            }
            return format!("0.0.0.0:{port}");
        }
    }
    format!("0.0.0.0:{FRIEND_PORT}")
}

/// Start listening and issue a one-time friend invite.
///
/// A friend's DM host never asks the router to open a port: its folder has no
/// host settings, and their default opens nothing. A friend on another network
/// reaches it through the app's relay, when the host turned that on.
pub fn offer(root: &Path, bind: &str, name: &str) -> Result<FriendOffer> {
    let id = identity::random_bytes::<16>()?;
    let dir = new_friend_dir(root, &id);
    roster::install_identity(root, &dir, true, name)?;
    let handle = host::start(HostConfig {
        data_dir: dir.clone(),
        bind: bind.to_string(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })?;
    let snap = handle.snapshot()?;
    let advertise = snap.local_addr.to_string();
    let invite = handle.issue_invite(DEFAULT_FRIEND_TTL_SECS, 1)?;
    // Re-issue is bound to the host's advertised address, which host::start
    // already set from the real local_addr when advertise is None.
    let token = invite.to_string_token_prefixed(FRIEND_INVITE_PREFIX);
    let record = FriendRecord {
        id,
        role: FriendRole::Inviter,
        name: if name.trim().is_empty() {
            "New friend".into()
        } else {
            // Placeholder until the peer has joined and we know their name.
            "Pending invite".into()
        },
        rel_path: rel_friend_path(&id),
        peer_fingerprint: String::new(),
        peer_public_key: Vec::new(),
        safety_number: snap.safety_number,
        advertise: advertise.clone(),
        unread: 0,
        last_activity: now_secs(),
        blocked: false,
    };
    let mut roster = Roster::load(root)?;
    roster.upsert_friend(record.clone());
    roster.save(root)?;
    let _ = advertise;
    Ok(FriendOffer {
        record,
        token,
        handle,
    })
}

/// Consume a `freespeak-friend:` token, form a 2-member MLS group, and persist.
pub fn accept(root: &Path, token: &str, name: &str) -> Result<FriendRecord> {
    let invite = Invite::parse_prefixed(token, FRIEND_INVITE_PREFIX)?;
    invite.verify_signature()?;
    let now = now_secs();
    if now > invite.expires_at {
        return Err(Error::invite("this friend invite has expired"));
    }
    let peer_fp = identity::format_fingerprint(&invite.host_public_key)?;
    let mut roster = Roster::load(root)?;
    if let Some(existing) = roster.friend_by_peer(&peer_fp) {
        if existing.blocked {
            return Err(Error::invite("this peer is blocked on this device"));
        }
        return Err(Error::invite("you are already friends with this peer"));
    }
    let id = identity::random_bytes::<16>()?;
    let dir = new_friend_dir(root, &id);
    roster::install_identity(root, &dir, false, name)?;
    let info = client::join_invite(dir, &invite, Some(name.to_string()))?;
    let peer_name = info
        .members
        .iter()
        .find(|m| {
            identity::format_fingerprint(&m.signature_key)
                .map(|fp| fp == peer_fp)
                .unwrap_or(false)
        })
        .map(|m| m.pseudonym.clone())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Friend".into());
    let record = FriendRecord {
        id,
        role: FriendRole::Accepter,
        name: peer_name,
        rel_path: rel_friend_path(&id),
        peer_fingerprint: peer_fp,
        peer_public_key: invite.host_public_key.clone(),
        safety_number: info.safety_number,
        advertise: invite.advertise.clone(),
        unread: 0,
        last_activity: now_secs(),
        blocked: false,
    };
    roster.upsert_friend(record.clone());
    roster.save(root)?;
    Ok(record)
}

/// After the peer has joined, fill in their name and keys on the inviter side.
pub fn finish_offer(root: &Path, offer: &FriendOffer) -> Result<FriendRecord> {
    let snap = offer.handle.snapshot()?;
    let own = DeviceIdentity::load(&crate::paths::DataDir::new(root).identity())
        .ok()
        .and_then(|i| i.fingerprint().ok())
        .unwrap_or_default();
    let peer = snap.members.iter().find(|m| {
        identity::format_fingerprint(&m.signature_key)
            .map(|fp| fp != own)
            .unwrap_or(false)
    });
    let mut roster = Roster::load(root)?;
    let rec = roster
        .friend_mut(&offer.record.id)
        .ok_or_else(|| Error::storage("missing friend offer in the roster"))?;
    rec.safety_number = snap.safety_number.clone();
    rec.advertise = snap.local_addr.to_string();
    rec.last_activity = now_secs();
    if let Some(p) = peer {
        rec.name = if p.pseudonym.trim().is_empty() {
            "Friend".into()
        } else {
            p.pseudonym.clone()
        };
        rec.peer_public_key = p.signature_key.clone();
        rec.peer_fingerprint = identity::format_fingerprint(&p.signature_key)?;
        if p.is_bot {
            let _ = crate::bot_dm::remember_bot_peer(root, &rec.peer_fingerprint);
        }
    }
    let out = rec.clone();
    roster.save(root)?;
    Ok(out)
}

/// Open (or resume) a 1:1 DM. Blocked peers are refused.
pub fn open_dm(root: &Path, id: &[u8; 16]) -> Result<DmSession> {
    let roster = Roster::load(root)?;
    let rec = roster
        .friend(id)
        .cloned()
        .ok_or_else(|| Error::storage("unknown friend"))?;
    if rec.blocked {
        return Err(Error::invite("this peer is blocked on this device"));
    }
    let local_is_bot = crate::DeviceIdentity::load(&crate::paths::DataDir::new(root).identity())
        .map(|i| i.is_bot)
        .unwrap_or(false);
    crate::bot_dm::dm_permitted(root, local_is_bot, &rec.peer_fingerprint)?;
    let dir = rec.dir(root);
    match rec.role {
        FriendRole::Inviter => {
            // A friend chat's host is this device and holds only that chat,
            // whose copies stay on both devices: its old history goes without
            // a prompt (the release notes say so).
            if host::needs_history_erase(&dir) {
                host::erase_old_history(&dir)?;
            }
            let bind = bind_from_advertise(&rec.advertise);
            let handle = host::start(HostConfig {
                data_dir: dir,
                bind,
                advertise: Some(rec.advertise.clone()),
                node: NodeKind::Combined,
                impair: Default::default(),
            })?;
            Ok(DmSession::Host(handle))
        }
        FriendRole::Accepter => {
            let (handle, _) = client::chat(dir)?;
            Ok(DmSession::Client(handle))
        }
    }
}

pub fn rename(root: &Path, id: &[u8; 16], name: &str) -> Result<()> {
    let mut roster = Roster::load(root)?;
    roster.rename_friend(id, name)?;
    roster.save(root)
}

pub fn block(root: &Path, id: &[u8; 16]) -> Result<()> {
    let mut roster = Roster::load(root)?;
    roster.set_blocked(id, true)?;
    roster.save(root)
}

pub fn unblock(root: &Path, id: &[u8; 16]) -> Result<()> {
    let mut roster = Roster::load(root)?;
    roster.set_blocked(id, false)?;
    roster.save(root)
}

pub fn remove(root: &Path, id: &[u8; 16]) -> Result<()> {
    let mut roster = Roster::load(root)?;
    if let Some(rec) = roster.remove_friend(id) {
        roster.save(root)?;
        roster::remove_data_dir(root, &rec.dir(root))?;
        return Ok(());
    }
    Err(Error::storage("unknown friend"))
}

/// Cheap reachability probe for a friend's last known address.
pub fn probe_online(advertise: &str, timeout: Duration) -> bool {
    if advertise.trim().is_empty() {
        return false;
    }
    match net::connect(advertise, timeout) {
        Ok(_s) => true,
        Err(_) => false,
    }
}

/// Used by tests and the GUI to wait for a chat message.
pub fn wait_chat(session: &DmSession, contains: &str, tries: u32) -> Result<crate::host::ChatMessage> {
    for _ in 0..tries {
        if let Some(m) = session.try_recv() {
            if m.text.contains(contains) {
                return Ok(m);
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(Error::Timeout)
}

// Silence unused import in some check cfgs
#[allow(dead_code)]
fn _tcp(_: TcpStream) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "fs-friend-{}-{}",
            std::process::id(),
            identity::random_bytes::<4>().unwrap().iter().map(|b| format!("{b:02x}")).collect::<String>()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn drain(session: &DmSession) {
        while session.try_recv().is_some() {}
    }

    #[test]
    fn friend_token_rejects_space_invite_prefix() {
        let root = tmp();
        roster::install_identity(&root, &root.join("tmp"), true, "Host").unwrap();
        let offer = offer(&root, "127.0.0.1:0", "Host").unwrap();
        assert!(offer.token.starts_with(FRIEND_INVITE_PREFIX));
        assert!(Invite::parse(&offer.token).is_err());
        Invite::parse_prefixed(&offer.token, FRIEND_INVITE_PREFIX).unwrap();
        offer.handle.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn pair_two_instances_dm_both_ways_and_block() {
        let alice_root = tmp();
        let bob_root = tmp();
        roster::install_identity(&alice_root, &alice_root.join("tmp"), false, "Alice").unwrap();
        roster::install_identity(&bob_root, &bob_root.join("tmp"), false, "Bob").unwrap();

        let offer = offer(&alice_root, "127.0.0.1:0", "Alice").unwrap();
        let bob_rec = accept(&bob_root, &offer.token, "Bob").unwrap();
        assert!(!bob_rec.peer_fingerprint.is_empty());
        assert!(!bob_rec.safety_number.is_empty());
        assert!(!bob_rec.blocked);

        let alice_rec = finish_offer(&alice_root, &offer).unwrap();
        assert!(!alice_rec.peer_fingerprint.is_empty());
        assert_eq!(alice_rec.safety_number, bob_rec.safety_number);

        // Alice is already hosting the 2-member group. Bob reconnects.
        let bob_dm = open_dm(&bob_root, &bob_rec.id).unwrap();
        let alice_dm = DmSession::Host(offer.handle);

        alice_dm.send_chat("hello from alice").unwrap();
        let got = wait_chat(&bob_dm, "hello from alice", 80).unwrap();
        assert_eq!(got.text, "hello from alice");

        bob_dm.send_chat("hello from bob").unwrap();
        let got = wait_chat(&alice_dm, "hello from bob", 80).unwrap();
        assert_eq!(got.text, "hello from bob");
        drain(&alice_dm);
        drain(&bob_dm);

        // A friend chat from before protocol 3 opens: its old history goes on its own.
        alice_dm.shutdown();
        std::thread::sleep(Duration::from_millis(200));
        let dir = Roster::load(&alice_root).unwrap().friend(&alice_rec.id).unwrap().dir(&alice_root);
        let d = crate::paths::DataDir::new(dir.clone());
        std::fs::create_dir_all(d.chat_store()).unwrap();
        std::fs::write(d.chat_store().join("old.log"), b"from before").unwrap();
        let _ = std::fs::remove_file(dir.join("protocol-3"));
        assert!(host::needs_history_erase(&dir));
        let alice_dm = open_dm(&alice_root, &alice_rec.id).expect("a friend chat with old history did not open");
        assert!(!host::needs_history_erase(&dir));

        // Block on Alice's side, shut the host, and refuse to reopen.
        block(&alice_root, &alice_rec.id).unwrap();
        assert!(Roster::load(&alice_root).unwrap().friend(&alice_rec.id).unwrap().blocked);
        alice_dm.shutdown();
        bob_dm.shutdown();
        std::thread::sleep(Duration::from_millis(80));

        let blocked = open_dm(&alice_root, &alice_rec.id);
        assert!(blocked.is_err(), "blocked inviter must not host a DM");

        // Bob may still try; the inviter is no longer listening (and would
        // not start a listener while blocked).
        let bob_retry = open_dm(&bob_root, &bob_rec.id);
        assert!(bob_retry.is_err(), "blocked peer must not be able to complete a DM");

        // Local rename and remove stay on this device.
        rename(&bob_root, &bob_rec.id, "Alice (work)").unwrap();
        assert_eq!(
            Roster::load(&bob_root).unwrap().friend(&bob_rec.id).unwrap().name,
            "Alice (work)"
        );
        remove(&bob_root, &bob_rec.id).unwrap();
        assert!(Roster::load(&bob_root).unwrap().friend(&bob_rec.id).is_none());

        let _ = std::fs::remove_dir_all(&alice_root);
        let _ = std::fs::remove_dir_all(&bob_root);
    }
}
