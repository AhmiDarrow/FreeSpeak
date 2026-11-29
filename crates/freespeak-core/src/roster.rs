//! Local roster of spaces and friends, stored in an encrypted vault.
//!
//! Nothing here is uploaded. Names are local labels the user chooses. A
//! space or friend can be renamed on this device without changing what
//! anyone else sees.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::{Error, Result};
use crate::identity::{self, DeviceIdentity};
use crate::paths::DataDir;
use crate::storage::atomic_write;
use crate::vault;

pub const FRIEND_INVITE_PREFIX: &str = "freespeak-friend:";
pub const FRIEND_PORT: u16 = 7421;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpaceRole {
    Host,
    Joined,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FriendRole {
    Inviter,
    Accepter,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceRecord {
    pub id: [u8; 16],
    pub role: SpaceRole,
    pub name: String,
    pub rel_path: String,
    pub fingerprint: String,
    pub member_count: u32,
    pub last_activity: u64,
    pub advertise: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendRecord {
    pub id: [u8; 16],
    pub role: FriendRole,
    pub name: String,
    pub rel_path: String,
    pub peer_fingerprint: String,
    pub peer_public_key: Vec<u8>,
    pub safety_number: String,
    pub advertise: String,
    pub unread: u32,
    pub last_activity: u64,
    pub blocked: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Roster {
    pub spaces: Vec<SpaceRecord>,
    pub friends: Vec<FriendRecord>,
}

impl SpaceRecord {
    pub fn dir(&self, root: &Path) -> PathBuf {
        resolve_rel(root, &self.rel_path)
    }
}

impl FriendRecord {
    pub fn dir(&self, root: &Path) -> PathBuf {
        resolve_rel(root, &self.rel_path)
    }
}

pub fn resolve_rel(root: &Path, rel: &str) -> PathBuf {
    if rel.is_empty() || rel == "." {
        root.to_path_buf()
    } else {
        root.join(rel)
    }
}

pub fn hex16(id: &[u8; 16]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn parse_hex16(s: &str) -> Result<[u8; 16]> {
    if s.len() != 32 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(Error::storage("bad roster id"));
    }
    let mut id = [0u8; 16];
    for i in 0..16 {
        id[i] = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16)
            .map_err(|_| Error::storage("bad roster id"))?;
    }
    Ok(id)
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn format_activity(ts: u64) -> String {
    if ts == 0 {
        return "No activity yet".into();
    }
    let now = now_secs();
    if now < ts {
        return "Just now".into();
    }
    let ago = now - ts;
    if ago < 45 {
        "Just now".into()
    } else if ago < 90 {
        "A minute ago".into()
    } else if ago < 3600 {
        format!("{} min ago", ago / 60)
    } else if ago < 36 * 3600 {
        format!("{} hr ago", ago / 3600)
    } else {
        format!("{} days ago", ago / 86400)
    }
}

/// Copy (or create) the device identity into `dest`, with a role flag and name.
pub fn install_identity(root: &Path, dest: &Path, is_host: bool, name: &str) -> Result<DeviceIdentity> {
    let root_dir = DataDir::new(root);
    root_dir.ensure()?;
    let mut id = if root_dir.identity().exists() {
        DeviceIdentity::load(&root_dir.identity())?
    } else {
        let generated = DeviceIdentity::generate(false, name)?;
        generated.save(&root_dir.identity())?;
        generated
    };
    id.is_host = is_host;
    if !name.trim().is_empty() {
        id.pseudonym = name.trim().to_string();
    }
    std::fs::create_dir_all(dest)?;
    id.save(&DataDir::new(dest).identity())?;
    Ok(id)
}

fn vault_key(root: &Path) -> Result<[u8; 16]> {
    let path = DataDir::new(root).identity();
    if !path.exists() {
        return Err(Error::identity("no device identity; cannot open the roster vault"));
    }
    let bytes = std::fs::read(&path)?;
    vault::key_from_identity_file(&bytes)
}

impl Roster {
    pub fn path(root: &Path) -> PathBuf {
        DataDir::new(root).roster()
    }

    pub fn load(root: &Path) -> Result<Self> {
        let path = Self::path(root);
        if !path.exists() {
            let mut r = Self::default();
            r.migrate_legacy(root)?;
            if !r.is_empty() {
                let _ = r.save(root);
            }
            return Ok(r);
        }
        let key = vault_key(root)?;
        let blob = std::fs::read(&path)?;
        let plain = vault::open(&key, vault::PURPOSE_ROSTER, &blob)?;
        Self::decode(&plain)
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        let key = vault_key(root)?;
        let plain = self.encode();
        let blob = vault::seal(&key, vault::PURPOSE_ROSTER, &plain)?;
        atomic_write(&Self::path(root), &blob)
    }

    pub fn is_empty(&self) -> bool {
        self.spaces.is_empty() && self.friends.is_empty()
    }

    pub fn space(&self, id: &[u8; 16]) -> Option<&SpaceRecord> {
        self.spaces.iter().find(|s| &s.id == id)
    }

    pub fn space_mut(&mut self, id: &[u8; 16]) -> Option<&mut SpaceRecord> {
        self.spaces.iter_mut().find(|s| &s.id == id)
    }

    pub fn friend(&self, id: &[u8; 16]) -> Option<&FriendRecord> {
        self.friends.iter().find(|s| &s.id == id)
    }

    pub fn friend_mut(&mut self, id: &[u8; 16]) -> Option<&mut FriendRecord> {
        self.friends.iter_mut().find(|s| &s.id == id)
    }

    pub fn friend_by_peer(&self, fp: &str) -> Option<&FriendRecord> {
        self.friends.iter().find(|s| s.peer_fingerprint == fp)
    }

    pub fn upsert_space(&mut self, rec: SpaceRecord) {
        if let Some(existing) = self.space_mut(&rec.id) {
            *existing = rec;
        } else {
            self.spaces.push(rec);
        }
    }

    pub fn upsert_friend(&mut self, rec: FriendRecord) {
        if let Some(existing) = self.friend_mut(&rec.id) {
            *existing = rec;
        } else {
            self.friends.push(rec);
        }
    }

    pub fn rename_space(&mut self, id: &[u8; 16], name: &str) -> Result<()> {
        let s = self.space_mut(id).ok_or_else(|| Error::storage("unknown hub"))?;
        let n = name.trim();
        if n.is_empty() {
            return Err(Error::storage("name is empty"));
        }
        s.name = n.to_string();
        Ok(())
    }

    pub fn rename_friend(&mut self, id: &[u8; 16], name: &str) -> Result<()> {
        let s = self.friend_mut(id).ok_or_else(|| Error::storage("unknown friend"))?;
        let n = name.trim();
        if n.is_empty() {
            return Err(Error::storage("name is empty"));
        }
        s.name = n.to_string();
        Ok(())
    }

    pub fn set_blocked(&mut self, id: &[u8; 16], blocked: bool) -> Result<()> {
        let s = self.friend_mut(id).ok_or_else(|| Error::storage("unknown friend"))?;
        s.blocked = blocked;
        Ok(())
    }

    pub fn remove_space(&mut self, id: &[u8; 16]) -> Option<SpaceRecord> {
        if let Some(i) = self.spaces.iter().position(|s| &s.id == id) {
            Some(self.spaces.remove(i))
        } else {
            None
        }
    }

    pub fn remove_friend(&mut self, id: &[u8; 16]) -> Option<FriendRecord> {
        if let Some(i) = self.friends.iter().position(|s| &s.id == id) {
            Some(self.friends.remove(i))
        } else {
            None
        }
    }

    pub fn hosted(&self) -> Vec<&SpaceRecord> {
        self.spaces.iter().filter(|s| s.role == SpaceRole::Host).collect()
    }

    pub fn joined(&self) -> Vec<&SpaceRecord> {
        self.spaces.iter().filter(|s| s.role == SpaceRole::Joined).collect()
    }

    pub fn visible_friends(&self) -> Vec<&FriendRecord> {
        // Blocked friends stay in the list so they can be unblocked, at the end.
        let mut v: Vec<_> = self.friends.iter().collect();
        v.sort_by_key(|f| (f.blocked, std::cmp::Reverse(f.last_activity)));
        v
    }

    fn migrate_legacy(&mut self, root: &Path) -> Result<()> {
        let dir = DataDir::new(root);
        if !dir.identity().exists() || !dir.group_id().exists() {
            return Ok(());
        }
        let id = DeviceIdentity::load(&dir.identity()).ok();
        let is_host = id.as_ref().map(|i| i.is_host).unwrap_or(false);
        let fp = id
            .as_ref()
            .and_then(|i| i.fingerprint().ok())
            .unwrap_or_default();
        if self.spaces.iter().any(|s| s.rel_path == ".") {
            return Ok(());
        }
        let rec = SpaceRecord {
            id: identity::random_bytes::<16>().unwrap_or([0u8; 16]),
            role: if is_host {
                SpaceRole::Host
            } else {
                SpaceRole::Joined
            },
            name: if is_host {
                "My hub".into()
            } else {
                "Joined hub".into()
            },
            rel_path: ".".into(),
            fingerprint: fp,
            member_count: 1,
            last_activity: now_secs(),
            advertise: String::new(),
        };
        // A client data dir also has host-info; a host may not.
        if is_host || dir.host_info().exists() {
            self.spaces.push(rec);
        }
        Ok(())
    }

    fn encode(&self) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(b"FSROS001");
        b.extend_from_slice(&(self.spaces.len() as u32).to_be_bytes());
        for s in &self.spaces {
            put_id(&mut b, &s.id);
            b.push(match s.role {
                SpaceRole::Host => 1,
                SpaceRole::Joined => 2,
            });
            put_str(&mut b, &s.name);
            put_str(&mut b, &s.rel_path);
            put_str(&mut b, &s.fingerprint);
            b.extend_from_slice(&s.member_count.to_be_bytes());
            b.extend_from_slice(&s.last_activity.to_be_bytes());
            put_str(&mut b, &s.advertise);
        }
        b.extend_from_slice(&(self.friends.len() as u32).to_be_bytes());
        for f in &self.friends {
            put_id(&mut b, &f.id);
            b.push(match f.role {
                FriendRole::Inviter => 1,
                FriendRole::Accepter => 2,
            });
            put_str(&mut b, &f.name);
            put_str(&mut b, &f.rel_path);
            put_str(&mut b, &f.peer_fingerprint);
            put_bytes(&mut b, &f.peer_public_key);
            put_str(&mut b, &f.safety_number);
            put_str(&mut b, &f.advertise);
            b.extend_from_slice(&f.unread.to_be_bytes());
            b.extend_from_slice(&f.last_activity.to_be_bytes());
            b.push(u8::from(f.blocked));
        }
        b
    }

    fn decode(data: &[u8]) -> Result<Self> {
        if data.len() < 8 + 4 {
            return Err(Error::storage("roster too short"));
        }
        if &data[..8] != b"FSROS001" {
            return Err(Error::storage("bad roster magic"));
        }
        let mut pos = 8;
        let nspaces = take_u32(data, &mut pos)?;
        let mut spaces = Vec::new();
        for _ in 0..nspaces {
            let id = take_id(data, &mut pos)?;
            let role = match take_u8(data, &mut pos)? {
                1 => SpaceRole::Host,
                2 => SpaceRole::Joined,
                _ => return Err(Error::storage("bad hub role")),
            };
            let name = take_str(data, &mut pos)?;
            let rel_path = take_str(data, &mut pos)?;
            let fingerprint = take_str(data, &mut pos)?;
            let member_count = take_u32(data, &mut pos)?;
            let last_activity = take_u64(data, &mut pos)?;
            let advertise = take_str(data, &mut pos)?;
            spaces.push(SpaceRecord {
                id,
                role,
                name,
                rel_path,
                fingerprint,
                member_count,
                last_activity,
                advertise,
            });
        }
        let nfriends = take_u32(data, &mut pos)?;
        let mut friends = Vec::new();
        for _ in 0..nfriends {
            let id = take_id(data, &mut pos)?;
            let role = match take_u8(data, &mut pos)? {
                1 => FriendRole::Inviter,
                2 => FriendRole::Accepter,
                _ => return Err(Error::storage("bad friend role")),
            };
            let name = take_str(data, &mut pos)?;
            let rel_path = take_str(data, &mut pos)?;
            let peer_fingerprint = take_str(data, &mut pos)?;
            let peer_public_key = take_bytes(data, &mut pos)?;
            let safety_number = take_str(data, &mut pos)?;
            let advertise = take_str(data, &mut pos)?;
            let unread = take_u32(data, &mut pos)?;
            let last_activity = take_u64(data, &mut pos)?;
            let blocked = take_u8(data, &mut pos)? != 0;
            friends.push(FriendRecord {
                id,
                role,
                name,
                rel_path,
                peer_fingerprint,
                peer_public_key,
                safety_number,
                advertise,
                unread,
                last_activity,
                blocked,
            });
        }
        if pos != data.len() {
            return Err(Error::storage("trailing roster bytes"));
        }
        Ok(Self { spaces, friends })
    }
}

fn put_id(b: &mut Vec<u8>, id: &[u8; 16]) {
    b.extend_from_slice(id);
}

fn put_str(b: &mut Vec<u8>, s: &str) {
    put_bytes(b, s.as_bytes());
}

fn put_bytes(b: &mut Vec<u8>, s: &[u8]) {
    b.extend_from_slice(&(s.len() as u32).to_be_bytes());
    b.extend_from_slice(s);
}

fn take_u8(data: &[u8], pos: &mut usize) -> Result<u8> {
    if *pos >= data.len() {
        return Err(Error::storage("truncated roster"));
    }
    let v = data[*pos];
    *pos += 1;
    Ok(v)
}

fn take_u32(data: &[u8], pos: &mut usize) -> Result<u32> {
    if *pos + 4 > data.len() {
        return Err(Error::storage("truncated roster"));
    }
    let v = u32::from_be_bytes(data[*pos..*pos + 4].try_into().unwrap());
    *pos += 4;
    Ok(v)
}

fn take_u64(data: &[u8], pos: &mut usize) -> Result<u64> {
    if *pos + 8 > data.len() {
        return Err(Error::storage("truncated roster"));
    }
    let v = u64::from_be_bytes(data[*pos..*pos + 8].try_into().unwrap());
    *pos += 8;
    Ok(v)
}

fn take_id(data: &[u8], pos: &mut usize) -> Result<[u8; 16]> {
    if *pos + 16 > data.len() {
        return Err(Error::storage("truncated roster"));
    }
    let mut id = [0u8; 16];
    id.copy_from_slice(&data[*pos..*pos + 16]);
    *pos += 16;
    Ok(id)
}

fn take_bytes(data: &[u8], pos: &mut usize) -> Result<Vec<u8>> {
    let n = take_u32(data, pos)? as usize;
    if *pos + n > data.len() {
        return Err(Error::storage("truncated roster"));
    }
    let s = data[*pos..*pos + n].to_vec();
    *pos += n;
    Ok(s)
}

fn take_str(data: &[u8], pos: &mut usize) -> Result<String> {
    String::from_utf8(take_bytes(data, pos)?).map_err(|_| Error::storage("roster text is not utf-8"))
}

/// Remove a space or friend directory, but never the device root itself.
pub fn remove_data_dir(root: &Path, rec_dir: &Path) -> Result<()> {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let rec = rec_dir.canonicalize().unwrap_or_else(|_| rec_dir.to_path_buf());
    if rec == root {
        return Ok(());
    }
    if rec.starts_with(&root) && rec != root {
        let _ = std::fs::remove_dir_all(&rec);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "fs-roster-{}-{}",
            std::process::id(),
            identity::random_bytes::<8>().unwrap().iter().map(|b| format!("{b:02x}")).collect::<String>()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn encrypted_roundtrip_rename_and_block() {
        let root = tmp();
        install_identity(&root, &root.join("friends").join("x"), false, "Cedar Finch").unwrap();
        let mut r = Roster::default();
        let sid = identity::random_bytes::<16>().unwrap();
        let fid = identity::random_bytes::<16>().unwrap();
        r.upsert_space(SpaceRecord {
            id: sid,
            role: SpaceRole::Host,
            name: "Lab".into(),
            rel_path: "spaces/lab".into(),
            fingerprint: "AAAA".into(),
            member_count: 2,
            last_activity: 42,
            advertise: "127.0.0.1:7420".into(),
        });
        r.upsert_friend(FriendRecord {
            id: fid,
            role: FriendRole::Inviter,
            name: "Pal".into(),
            rel_path: "friends/x".into(),
            peer_fingerprint: "BBBB".into(),
            peer_public_key: vec![1, 2, 3],
            safety_number: "SAFE".into(),
            advertise: "127.0.0.1:7421".into(),
            unread: 3,
            last_activity: 99,
            blocked: false,
        });
        r.save(&root).unwrap();
        // The on-disk file must not contain the friend's name in the clear.
        let raw = std::fs::read(Roster::path(&root)).unwrap();
        assert!(!raw.windows(3).any(|w| w == b"Pal"));
        assert!(!raw.windows(3).any(|w| w == b"Lab"));
        let loaded = Roster::load(&root).unwrap();
        assert_eq!(loaded, r);
        let mut loaded = loaded;
        loaded.rename_space(&sid, "Workshop").unwrap();
        loaded.rename_friend(&fid, "Old pal").unwrap();
        loaded.set_blocked(&fid, true).unwrap();
        loaded.save(&root).unwrap();
        let again = Roster::load(&root).unwrap();
        assert_eq!(again.space(&sid).unwrap().name, "Workshop");
        assert_eq!(again.friend(&fid).unwrap().name, "Old pal");
        assert!(again.friend(&fid).unwrap().blocked);
        let _ = std::fs::remove_dir_all(&root);
    }
}
