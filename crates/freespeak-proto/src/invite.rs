//! Signed, revocable, accountless invite tokens.
//!
//! An invite is a capability: it authorizes a connection to the host. It never
//! contains conversation or MLS keys. Admission (presenting a valid invite) is
//! a separate step from being added to the MLS group.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::base64;
use crate::crc32::crc32;
use crate::error::{Error, Result};
use crate::identity::{self, DeviceIdentity};
use crate::storage::atomic_write;

pub const INVITE_PREFIX: &str = "freespeak-invite:";
pub const BOT_INVITE_PREFIX: &str = "freespeak-bot-invite:";
// The three variable-length fields each have a u16 length. Allow room for
// their full Base64 representation, the fixed fields, prefix and whitespace.
const MAX_INVITE_TEXT_BYTES: usize = 512 * 1024;
const RAW_MAGIC: &[u8; 6] = b"FSINV1";
const STORE_MAGIC: [u8; 8] = *b"FSIS\x01\x00\x00\x00";
const STORE_MAGIC_V2: [u8; 8] = *b"FSIS\x02\x00\x00\x00";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InviteKind {
    #[default]
    Member = 0,
    Bot = 1,
}

impl InviteKind {
    pub fn from_u8(v: u8) -> Result<Self> {
        match v {
            0 => Ok(Self::Member),
            1 => Ok(Self::Bot),
            other => Err(Error::invite(format!("unknown invite kind {other}"))),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invite {
    pub invite_id: [u8; 16],
    pub host_public_key: Vec<u8>,
    pub advertise: String,
    pub issued_at: u64,
    pub expires_at: u64,
    pub max_uses: u32,
    pub kind: InviteKind,
    pub signature: Vec<u8>,
}

impl Invite {
    pub fn issue(
        host: &DeviceIdentity,
        advertise: impl Into<String>,
        ttl_secs: u64,
        max_uses: u32,
        now: u64,
    ) -> Result<Self> {
        Self::issue_kind(host, advertise, ttl_secs, max_uses, now, InviteKind::Member)
    }

    pub fn issue_bot(
        host: &DeviceIdentity,
        advertise: impl Into<String>,
        ttl_secs: u64,
        max_uses: u32,
        now: u64,
    ) -> Result<Self> {
        Self::issue_kind(host, advertise, ttl_secs, max_uses, now, InviteKind::Bot)
    }

    pub fn issue_kind(
        host: &DeviceIdentity,
        advertise: impl Into<String>,
        ttl_secs: u64,
        max_uses: u32,
        now: u64,
        kind: InviteKind,
    ) -> Result<Self> {
        if max_uses == 0 {
            return Err(Error::invite("max_uses must be at least 1"));
        }
        let invite_id = identity::random_bytes::<16>()?;
        let issued_at = now;
        let expires_at = now.saturating_add(ttl_secs);
        let advertise = advertise.into();
        let mut token = Self {
            invite_id,
            host_public_key: host.public_key().to_vec(),
            advertise,
            issued_at,
            expires_at,
            max_uses,
            kind,
            signature: Vec::new(),
        };
        let sig = host.sign(&token.signed_payload())?;
        token.signature = sig;
        Ok(token)
    }

    fn version(&self) -> u8 {
        if self.kind == InviteKind::Member {
            1
        } else {
            2
        }
    }

    fn signed_payload(&self) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend_from_slice(RAW_MAGIC);
        p.push(self.version());
        p.extend_from_slice(&self.invite_id);
        p.extend_from_slice(&(self.host_public_key.len() as u16).to_be_bytes());
        p.extend_from_slice(&self.host_public_key);
        let adv = self.advertise.as_bytes();
        p.extend_from_slice(&(adv.len() as u16).to_be_bytes());
        p.extend_from_slice(adv);
        p.extend_from_slice(&self.issued_at.to_be_bytes());
        p.extend_from_slice(&self.expires_at.to_be_bytes());
        p.extend_from_slice(&self.max_uses.to_be_bytes());
        if self.version() >= 2 {
            p.push(self.kind as u8);
        }
        p
    }

    pub fn encode_raw(&self) -> Vec<u8> {
        let mut p = self.signed_payload();
        p.extend_from_slice(&(self.signature.len() as u16).to_be_bytes());
        p.extend_from_slice(&self.signature);
        p
    }

    pub fn decode_raw(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < 6 + 1 + 16 + 2 {
            return Err(Error::invite("invite too short"));
        }
        if &bytes[0..6] != RAW_MAGIC {
            return Err(Error::invite("bad invite magic"));
        }
        let version = bytes[6];
        if version != 1 && version != 2 {
            return Err(Error::invite("unsupported invite version"));
        }
        let mut pos = 7;
        let mut invite_id = [0u8; 16];
        invite_id.copy_from_slice(&bytes[pos..pos + 16]);
        pos += 16;
        let take = |pos: &mut usize, n: usize| -> Result<&[u8]> {
            if *pos + n > bytes.len() {
                return Err(Error::invite("truncated invite"));
            }
            let s = &bytes[*pos..*pos + n];
            *pos += n;
            Ok(s)
        };
        let klen = u16::from_be_bytes(take(&mut pos, 2)?.try_into().unwrap()) as usize;
        let host_public_key = take(&mut pos, klen)?.to_vec();
        let alen = u16::from_be_bytes(take(&mut pos, 2)?.try_into().unwrap()) as usize;
        let advertise = String::from_utf8(take(&mut pos, alen)?.to_vec())
            .map_err(|_| Error::invite("advertise address is not utf-8"))?;
        let issued_at = u64::from_be_bytes(take(&mut pos, 8)?.try_into().unwrap());
        let expires_at = u64::from_be_bytes(take(&mut pos, 8)?.try_into().unwrap());
        let max_uses = u32::from_be_bytes(take(&mut pos, 4)?.try_into().unwrap());
        let kind = if version >= 2 {
            InviteKind::from_u8(take(&mut pos, 1)?[0])?
        } else {
            InviteKind::Member
        };
        let slen = u16::from_be_bytes(take(&mut pos, 2)?.try_into().unwrap()) as usize;
        let signature = take(&mut pos, slen)?.to_vec();
        if pos != bytes.len() {
            return Err(Error::invite("trailing invite bytes"));
        }
        Ok(Self {
            invite_id,
            host_public_key,
            advertise,
            issued_at,
            expires_at,
            max_uses,
            kind,
            signature,
        })
    }

    pub fn is_permanent_member(&self) -> bool {
        self.expires_at == u64::MAX && self.has_unlimited_uses()
    }

    fn has_unlimited_uses(&self) -> bool {
        self.kind == InviteKind::Member && self.max_uses == u32::MAX
    }

    pub fn to_string_token(&self) -> String {
        let prefix = if self.kind == InviteKind::Bot {
            BOT_INVITE_PREFIX
        } else {
            INVITE_PREFIX
        };
        self.to_string_token_prefixed(prefix)
    }

    pub fn to_string_token_prefixed(&self, prefix: &str) -> String {
        format!("{prefix}{}", base64::encode(&self.encode_raw()))
    }

    pub fn parse(input: &str) -> Result<Self> {
        let s = input.trim();
        if s.starts_with(BOT_INVITE_PREFIX) {
            Self::parse_prefixed(s, BOT_INVITE_PREFIX)
        } else {
            Self::parse_prefixed(s, INVITE_PREFIX)
        }
    }

    /// Parse a token that must carry `prefix`. A space invite cannot be used
    /// as a friend invite, and the other way around.
    pub fn parse_prefixed(input: &str, prefix: &str) -> Result<Self> {
        let s = input.trim();
        if s.len() > MAX_INVITE_TEXT_BYTES {
            return Err(Error::invite("payload too large"));
        }
        let raw = if let Some(rest) = s.strip_prefix(prefix) {
            base64::decode(rest).map_err(Error::invite)?
        } else if prefix == INVITE_PREFIX {
            // Bare base64. Never a path: see [`Invite::read_arg`].
            base64::decode(s).map_err(|_| Error::invite("not a freespeak invite string or file"))?
        } else {
            return Err(Error::invite(format!("not a {prefix} token")));
        };
        Self::decode_raw(&raw)
    }

    /// An invite given on the command line: the token, or a file holding it
    /// (read once, as text). Only the command line takes paths; pasted or
    /// opened text goes to [`Invite::parse`], which never touches a file.
    pub fn read_arg(arg: &str) -> Result<String> {
        let s = arg.trim();
        if !s.starts_with(INVITE_PREFIX) && !s.starts_with(BOT_INVITE_PREFIX) && Path::new(s).is_file() {
            let mut text = String::new();
            std::fs::File::open(s)?
                .take(MAX_INVITE_TEXT_BYTES as u64 + 1)
                .read_to_string(&mut text)?;
            if text.len() > MAX_INVITE_TEXT_BYTES {
                return Err(Error::invite("payload too large"));
            }
            return Ok(text.trim().to_owned());
        }
        Ok(s.to_string())
    }

    pub fn verify_signature(&self) -> Result<()> {
        identity::verify_ed25519(
            &self.host_public_key,
            &self.signed_payload(),
            &self.signature,
        )
        .map_err(|_| Error::invite("invite signature is invalid"))
    }

    pub fn write_file(&self, path: &Path) -> Result<()> {
        let mut text = self.to_string_token();
        text.push('\n');
        atomic_write(path, text.as_bytes())
    }
}

#[derive(Clone, Debug)]
pub struct InviteRecord {
    pub invite: Invite,
    pub uses: u32,
    pub revoked: bool,
    /// Host-approved bot scopes for this invite (0 until the host ticks boxes).
    pub bot_scopes: u32,
}

impl InviteRecord {
    pub fn remaining(&self) -> u32 {
        self.invite.max_uses.saturating_sub(self.uses)
    }
}

/// In-memory invite ledger, persisted as a single atomic snapshot.
#[derive(Clone, Debug, Default)]
pub struct InviteStore {
    records: HashMap<[u8; 16], InviteRecord>,
}

impl InviteStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, invite: Invite) {
        self.insert_with_scopes(invite, 0);
    }

    pub fn insert_with_scopes(&mut self, invite: Invite, bot_scopes: u32) {
        self.records.insert(
            invite.invite_id,
            InviteRecord {
                invite,
                uses: 0,
                revoked: false,
                bot_scopes,
            },
        );
    }

    pub fn get(&self, id: &[u8; 16]) -> Option<&InviteRecord> {
        self.records.get(id)
    }

    pub fn revoke(&mut self, id: &[u8; 16]) -> Result<()> {
        match self.records.get_mut(id) {
            Some(r) => {
                r.revoked = true;
                Ok(())
            }
            None => Err(Error::invite("unknown invite")),
        }
    }

    /// Revoke every invite. Returns how many were still open.
    pub fn revoke_all(&mut self) -> usize {
        self.records.values_mut().map(|r| !std::mem::replace(&mut r.revoked, true)).filter(|was_open| *was_open).count()
    }

    /// Check expiry / revocation / remaining uses without consuming a use.
    pub fn check(&self, invite: &Invite, now: u64) -> Result<()> {
        invite.verify_signature()?;
        let rec = self
            .records
            .get(&invite.invite_id)
            .ok_or_else(|| Error::invite("unknown or unissued invite"))?;
        if rec.invite.host_public_key != invite.host_public_key
            || rec.invite.signature != invite.signature
        {
            return Err(Error::invite("invite does not match the issued token"));
        }
        if rec.revoked {
            return Err(Error::invite("invite has been revoked"));
        }
        if now >= rec.invite.expires_at {
            return Err(Error::invite("invite has expired"));
        }
        if !rec.invite.has_unlimited_uses() && rec.uses >= rec.invite.max_uses {
            return Err(Error::invite("invite has no remaining uses"));
        }
        Ok(())
    }

    /// Verify and consume one use. Returns the record after incrementing.
    pub fn consume(&mut self, invite: &Invite, now: u64) -> Result<&InviteRecord> {
        self.check(invite, now)?;
        let rec = self.records.get_mut(&invite.invite_id).unwrap();
        rec.uses = rec.uses.saturating_add(1);
        Ok(rec)
    }

    pub fn list(&self) -> Vec<&InviteRecord> {
        self.records.values().collect()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let mut body = Vec::new();
        body.extend_from_slice(&STORE_MAGIC_V2);
        body.extend_from_slice(&(self.records.len() as u32).to_be_bytes());
        for rec in self.records.values() {
            let raw = rec.invite.encode_raw();
            body.extend_from_slice(&(raw.len() as u32).to_be_bytes());
            body.extend_from_slice(&raw);
            body.extend_from_slice(&rec.uses.to_be_bytes());
            body.push(if rec.revoked { 1 } else { 0 });
            body.extend_from_slice(&rec.bot_scopes.to_be_bytes());
        }
        let crc = crc32(&body);
        body.extend_from_slice(&crc.to_be_bytes());
        atomic_write(path, &body)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let data = std::fs::read(path)?;
        if data.len() < 8 + 4 + 4 {
            return Err(Error::invite("invite store too short"));
        }
        let (body, crc_b) = data.split_at(data.len() - 4);
        let ver = if body[0..8] == STORE_MAGIC {
            1u8
        } else if body[0..8] == STORE_MAGIC_V2 {
            2u8
        } else {
            return Err(Error::invite("bad invite store magic"));
        };
        if crc32(body) != u32::from_be_bytes(crc_b.try_into().unwrap()) {
            return Err(Error::invite("invite store checksum mismatch"));
        }
        let count = u32::from_be_bytes(body[8..12].try_into().unwrap()) as usize;
        let mut pos = 12;
        let mut store = Self::new();
        for _ in 0..count {
            if pos + 4 > body.len() {
                return Err(Error::invite("truncated invite store"));
            }
            let n = u32::from_be_bytes(body[pos..pos + 4].try_into().unwrap()) as usize;
            pos += 4;
            if pos + n + 4 + 1 > body.len() {
                return Err(Error::invite("truncated invite record"));
            }
            let invite = Invite::decode_raw(&body[pos..pos + n])?;
            pos += n;
            let uses = u32::from_be_bytes(body[pos..pos + 4].try_into().unwrap());
            pos += 4;
            let revoked = body[pos] != 0;
            pos += 1;
            let bot_scopes = if ver >= 2 {
                if pos + 4 > body.len() {
                    return Err(Error::invite("truncated invite scopes"));
                }
                let v = u32::from_be_bytes(body[pos..pos + 4].try_into().unwrap());
                pos += 4;
                v
            } else {
                0
            };
            store.records.insert(
                invite.invite_id,
                InviteRecord {
                    invite,
                    uses,
                    revoked,
                    bot_scopes,
                },
            );
        }
        Ok(store)
    }
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host() -> DeviceIdentity {
        DeviceIdentity::generate(true, "host").unwrap()
    }

    #[test]
    fn issue_parse_and_signature() {
        let host = host();
        let inv = Invite::issue(&host, "192.168.1.10:7420", 3600, 2, 1_000).unwrap();
        inv.verify_signature().unwrap();
        let s = inv.to_string_token();
        assert!(s.starts_with(INVITE_PREFIX));
        let parsed = Invite::parse(&s).unwrap();
        assert_eq!(parsed, inv);
        parsed.verify_signature().unwrap();
    }

    #[test]
    fn oversized_invite_text_is_refused_before_decoding() {
        let text = format!("{INVITE_PREFIX}{}", "A".repeat(MAX_INVITE_TEXT_BYTES));
        let error = Invite::parse(&text).unwrap_err();
        assert!(error.to_string().contains("payload too large"));
    }

    #[test]
    fn expiry_is_rejected() {
        let host = host();
        let inv = Invite::issue(&host, "127.0.0.1:7420", 10, 1, 1_000).unwrap();
        let mut store = InviteStore::new();
        store.insert(inv.clone());
        store.check(&inv, 1_005).unwrap();
        let err = store.check(&inv, 1_010).unwrap_err();
        assert!(format!("{err}").contains("expired"));
    }

    #[test]
    fn max_uses_is_enforced() {
        let host = host();
        let inv = Invite::issue(&host, "127.0.0.1:7420", 100, 2, 1_000).unwrap();
        let mut store = InviteStore::new();
        store.insert(inv.clone());
        store.consume(&inv, 1_001).unwrap();
        store.consume(&inv, 1_001).unwrap();
        let err = store.consume(&inv, 1_001).unwrap_err();
        assert!(format!("{err}").contains("remaining uses"));
    }

    #[test]
    fn revocation_is_enforced() {
        let host = host();
        let inv = Invite::issue(&host, "127.0.0.1:7420", 100, 5, 1_000).unwrap();
        let mut store = InviteStore::new();
        store.insert(inv.clone());
        store.revoke(&inv.invite_id).unwrap();
        let err = store.consume(&inv, 1_001).unwrap_err();
        assert!(format!("{err}").contains("revoked"));
    }

    #[test]
    fn store_persists_uses_and_revocation() {
        let host = host();
        let inv = Invite::issue(&host, "127.0.0.1:7420", 100, 3, 1_000).unwrap();
        let mut store = InviteStore::new();
        store.insert(inv.clone());
        store.consume(&inv, 1_001).unwrap();
        let mut path = std::env::temp_dir();
        path.push(format!("freespeak-invites-{}.bin", std::process::id()));
        store.save(&path).unwrap();
        let mut loaded = InviteStore::load(&path).unwrap();
        assert_eq!(loaded.get(&inv.invite_id).unwrap().uses, 1);
        loaded.revoke(&inv.invite_id).unwrap();
        loaded.save(&path).unwrap();
        let loaded = InviteStore::load(&path).unwrap();
        assert!(loaded.get(&inv.invite_id).unwrap().revoked);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn revoke_all_revokes_every_invite() {
        let host = host();
        let mut store = InviteStore::new();
        let a = Invite::issue(&host, "127.0.0.1:7420", 100, 5, 1_000).unwrap();
        let b = Invite::issue_bot(&host, "127.0.0.1:7420", 100, 5, 1_000).unwrap();
        store.insert(a.clone());
        store.insert(b.clone());
        assert_eq!(store.revoke_all(), 2);
        assert!(store.check(&a, 1_001).is_err() && store.check(&b, 1_001).is_err());
    }

    /// Pasted or opened text is parsed, never taken as a path: on Windows a
    /// `\\server\share` path would reach out to that server and hand it the
    /// user's login hash.
    #[test]
    fn a_pasted_path_is_not_read() {
        let inv = Invite::issue(&host(), "127.0.0.1:7420", 100, 1, 1_000).unwrap();
        let path = std::env::temp_dir().join(format!("fs-invite-path-{}.txt", std::process::id()));
        inv.write_file(&path).unwrap();
        let p = path.display().to_string();
        assert!(Invite::parse(&p).is_err(), "a path was read as an invite");
        assert!(Invite::parse(r"\\192.0.2.1\share\invite.txt").is_err());
        // The command line reads a file it is pointed at, once.
        assert_eq!(Invite::parse(&Invite::read_arg(&p).unwrap()).unwrap(), inv);
        assert_eq!(Invite::read_arg(&inv.to_string_token()).unwrap(), inv.to_string_token());
        // A file naming itself is not followed round.
        std::fs::write(&path, &p).unwrap();
        assert!(Invite::parse(&Invite::read_arg(&p).unwrap()).is_err());
        let _ = std::fs::remove_file(&path);
    }
}
