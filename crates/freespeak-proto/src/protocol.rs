//! Control-plane messages (admission and reconnect). These are signed where
//! it matters, but they are *not* MLS application messages and never carry
//! conversation keys.

use crate::error::{Error, Result};
use crate::mls::MemberInfo;
use crate::node::NodeKind;
use crate::rooms::{RoomKind, RoomOp, RoomState, SpaceRoom, GENERAL_TEXT_ROOM_ID};

pub const PROTO_VERSION: u8 = 1;

pub const HELLO: u8 = 1;
pub const JOIN_REQUEST: u8 = 2;
pub const JOIN_ACCEPT: u8 = 3;
pub const JOIN_REJECT: u8 = 4;
pub const AUTH: u8 = 5;
pub const AUTH_OK: u8 = 6;
pub const AUTH_FAIL: u8 = 7;
pub const REMOVED: u8 = 8;
/// The device's channel secret, sealed to the greeting's key. The only frame
/// a device sends before the channel is encrypted.
pub const CHANNEL: u8 = 9;
/// Protocol 2 (docs/design/protocol-2.md): join and sign in without a
/// space-wide MLS group.
pub const JOIN_REQUEST2: u8 = 10;
pub const JOIN_ACCEPT2: u8 = 11;
pub const AUTH2: u8 = 12;
pub const AUTH_OK2: u8 = 13;

/// The protocol this build speaks, sent at the end of the host's greeting
/// and of a device's join or sign-in. Protocol 1 hosts send nothing there.
/// Protocol 3 (docs/design/protocol-3.md): chat and files sealed end to end.
pub const PROTOCOL: u8 = 3;
/// What a host tells a device that speaks an older protocol.
pub const NEEDS_NEWER_APP: &str = "This hub needs a newer FreeSpeak. Update FreeSpeak to join.";
/// What a host tells a banned device that signs in or joins. The host writes
/// these two out in full where it refuses (the language scanner finds texts
/// there); a test in freespeak-core checks they match.
pub const BANNED: &str = "you are banned from this hub";
/// What a host tells a device that signs in after it was removed.
pub const NOT_A_MEMBER: &str = "this device is not a member of this hub (it may have been removed)";
/// What a device says when the host speaks an older protocol.
pub const HOST_NEEDS_UPDATE: &str = "This host runs an older FreeSpeak. Ask them to update.";

pub const CHAT_MAGIC: &[u8; 4] = b"FSCH";
/// Longest chat line. Anything longer is a file.
pub const MAX_TEXT_BYTES: usize = 32 * 1024;
pub const APP_TEXT: u8 = 1;
pub const APP_FILE: u8 = 2;
pub const APP_AVATAR: u8 = 3;
pub const APP_DISPLAY_NAME: u8 = 4;
pub const APP_TRANSFER_MANIFEST: u8 = 5;
pub const APP_TRANSFER_CHUNK: u8 = 6;
pub const APP_TRANSFER_CONTROL: u8 = 7;
pub const APP_LINK_PREVIEW: u8 = 8;
pub const APP_HOST_POLICY: u8 = 9;
pub const APP_GAME_INDEX: u8 = 10;
pub const APP_ROOM_STATE: u8 = 11;
pub const APP_ROOM_JOIN: u8 = 12;
pub const APP_ROOM_OP: u8 = 13;
pub const APP_ROLE_STATE: u8 = 14;
pub const APP_MOD_OP: u8 = 15;
pub const APP_BOT: u8 = crate::bots::APP_BOT;
/// A sticker sent as its own art source. A v0.2.0 peer ignores it.
pub const APP_STICKER: u8 = 17;
/// Start, stop and keyframe requests for a screen share.
pub const APP_SCREEN: u8 = 18;
/// Voice keys: announcements of sealing keys, and sealed copies of a speaker's key.
pub const APP_VOICE_KEY: u8 = 19;
/// Who is in the space (protocol 2, host only): the whole roster or changes.
pub const APP_ROSTER: u8 = 20;
/// Who moved between rooms (protocol 2, host only), instead of the whole room state.
pub const APP_ROOM_SEATS: u8 = 21;
/// Role, ban, mute and bot changes (protocol 2, host only), instead of the whole role state.
pub const APP_ROLE_CHANGES: u8 = 22;
/// A member asks the host for a room's earlier messages.
pub const APP_HISTORY_GET: u8 = 23;
/// The host's answer: stored messages, oldest first.
pub const APP_HISTORY: u8 = 24;
/// Most messages one history answer carries.
pub const MAX_HISTORY_ITEMS: usize = 100;
/// A device says which rooms it is showing (protocol 2).
pub const APP_WATCH: u8 = 25;
/// The host's unread counts for rooms a device is not showing.
pub const APP_UNREAD: u8 = 26;
/// Most rooms one device may watch by name.
pub const MAX_WATCHED: usize = 64;
/// A device asks for Home, saying which version it has (0: none).
pub const APP_HOME_GET: u8 = 27;
/// The host's Home for this member (what their role may see); empty text
/// when the device's version is current.
pub const APP_HOME: u8 = 28;
/// An editor's change to Home, made against version `base`.
pub const APP_HOME_EDIT: u8 = 29;
/// Home changed: devices showing it ask for the new version.
pub const APP_HOME_CHANGED: u8 = 30;
/// An edit was refused, and why; the editor reloads.
pub const APP_HOME_REJECTED: u8 = 31;
/// A device asks for a Home block's live data.
pub const APP_HOME_DATA_GET: u8 = 32;
/// A block's data as this member sees it ([`crate::home_data::BlockView`]).
pub const APP_HOME_DATA: u8 = 33;
/// A member acts on a block: post, react, comment, vote, RSVP.
pub const APP_HOME_ACT: u8 = 34;
/// A block's data changed (at most once a second): showing it, fetch it.
pub const APP_HOME_DATA_CHANGED: u8 = 35;
/// An act was refused, and why.
pub const APP_HOME_ACT_REFUSED: u8 = 36;
/// A member with Manage bots asks for the host bots.
pub const APP_BOTS_GET: u8 = 37;
/// The host bots, for a member with Manage bots.
pub const APP_BOTS: u8 = 38;
/// Add (id 0) or change a host bot.
pub const APP_BOT_PUT: u8 = 39;
pub const APP_BOT_REMOVE: u8 = 40;
pub const APP_BOT_ENABLE: u8 = 41;
/// How a bot change went, to whoever asked.
pub const APP_BOT_RESULT: u8 = 42;
/// Most host bots listed.
pub const MAX_HOST_BOTS: usize = 256;
/// A device asks for the members with these ids (a large space's partial roster).
pub const APP_ROSTER_GET: u8 = 43;
/// A device asks for a page of the member list.
pub const APP_ROSTER_PAGE: u8 = 44;
/// A page of the member list.
pub const APP_ROSTER_PAGE_RESULT: u8 = 45;
// 46 and 47 were search on the host (protocol 2), retired in protocol 3:
// the host cannot read what it would search.
/// A sealed message ([`crate::sealed::Envelope`]): the host reads its header only.
pub const APP_SEALED: u8 = crate::sealed::APP_SEALED;
/// A device's box key for this hub, signed by its device key
/// ([`box_key_sign_payload`]). The host keeps it and serves it in roster entries.
pub const APP_BOX_KEY: u8 = 49;
/// A room key from its giver ([`crate::room_keys::RoomKeyMsg`]): the signed
/// header and copies sealed to readers. The host keeps it in their mailboxes.
pub const APP_ROOM_KEY: u8 = 50;
/// A device asks for the room keys in its mailbox, from number `since` on.
pub const APP_KEYS_GET: u8 = 51;
/// A device cannot open a message: whoever holds `key_id`, give it again.
pub const APP_KEY_ASK: u8 = 52;
/// The host asks a reader to give a room's key to readers who lack it.
pub const APP_KEY_NEEDED: u8 = 53;
/// A device asks for a history-on room's generations older than `from`.
pub const APP_CHAIN_GET: u8 = 54;
/// A room's generation headers, answering [`APP_CHAIN_GET`].
pub const APP_CHAIN: u8 = 55;
/// A device asks who reads a room, a page at a time.
pub const APP_READERS_GET: u8 = 56;
/// A page of a room's readers.
pub const APP_READERS: u8 = 57;
/// Who began or stopped reading a room.
pub const APP_READERS_CHANGED: u8 = 58;
/// Most readers in one page.
pub const MAX_READERS_PAGE: usize = 1000;
/// Most generation headers in one chain answer.
pub const MAX_CHAIN: usize = 256;
/// A file sent whole in one message: small, because every receiver keeps it
/// in memory before anyone is asked. Larger files go in pieces, which wait
/// for the receiver's say.
pub const SINGLE_FILE_MAX: usize = 256 * 1024;
/// The largest avatar picture.
pub const MAX_AVATAR_BYTES: usize = 128 * 1024;
/// The longest link preview title and description, in bytes.
pub const MAX_PREVIEW_TITLE_BYTES: usize = 200;
pub const MAX_PREVIEW_DESCRIPTION_BYTES: usize = 400;
/// Deprecated name kept so older call sites compile. Not a policy cap.
pub const MAX_ATTACHMENT_BYTES: usize = SINGLE_FILE_MAX;
pub const MAX_AVATAR_SRC_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_DISPLAY_NAME_BYTES: usize = 64;

#[derive(Clone, Debug)]
pub enum Control {
    Hello {
        nonce: [u8; 32],
        host_public_key: Vec<u8>,
        /// Trailing on the wire so older decoders can ignore it.
        node: NodeKind,
        /// A key made for this connection only; a joining device seals its
        /// invite to it so nobody on the way can read the invite.
        box_public: Vec<u8>,
        /// The host's signature over all of the above (`hello_sign_payload`).
        /// A greeting without a valid one is not answered.
        signature: Vec<u8>,
        /// The protocol the host speaks, trailing on the wire (absent: 1).
        /// Not signed, so protocol 1 devices can still check the greeting;
        /// changing it in transit only makes the device refuse to go on.
        protocol: u8,
    },
    JoinRequest {
        invite_raw: Vec<u8>,
        key_package: Vec<u8>,
        device_public_key: Vec<u8>,
        pseudonym: String,
        signature: Vec<u8>,
    },
    JoinAccept {
        welcome: Vec<u8>,
        commit: Vec<u8>,
        group_id: Vec<u8>,
        your_leaf: u32,
        members: Vec<MemberInfo>,
    },
    JoinReject {
        reason: String,
    },
    Auth {
        device_public_key: Vec<u8>,
        last_epoch: u64,
        signature: Vec<u8>,
    },
    AuthOk {
        leaf: u32,
        epoch: u64,
        group_id: Vec<u8>,
        members: Vec<MemberInfo>,
    },
    AuthFail {
        reason: String,
    },
    Removed,
    /// The device's channel secret, sealed to the key in the host's greeting
    /// (`channel::device_open`). Everything after it is encrypted.
    Channel { sealed: Vec<u8> },
    /// Protocol 2: ask to join with an invite. No key package: membership is
    /// the host's roster.
    JoinRequest2 {
        invite_raw: Vec<u8>,
        device_public_key: Vec<u8>,
        pseudonym: String,
        bot: bool,
        signature: Vec<u8>,
        /// The protocol the device speaks, trailing (absent: 2). Not signed:
        /// the channel is already open.
        protocol: u8,
    },
    /// Protocol 2: joined. The roster follows as host state. The host's box
    /// key rides along so the joiner's first safety number matches the host's.
    JoinAccept2 { space_id: Vec<u8>, your_id: u32, host_box_key: Option<crate::members::SignedBoxKey> },
    /// Protocol 2: sign in again with the device key.
    Auth2 { device_public_key: Vec<u8>, signature: Vec<u8>, protocol: u8 },
    /// Protocol 2: signed in. The roster and space state follow.
    AuthOk2 {
        space_id: Vec<u8>,
        your_id: u32,
        /// The host tags its UDP datagrams to a device whose binds ask
        /// ([`UDP_BIND_MAC`]). Said over the sealed session, so the device
        /// can refuse untagged UDP from the start. A trailing flags byte;
        /// older hosts send none (false), older devices ignore it.
        udp_tags: bool,
    },
}

fn put_bytes(buf: &mut Vec<u8>, data: &[u8]) {
    buf.extend_from_slice(&(data.len() as u32).to_be_bytes());
    buf.extend_from_slice(data);
}

fn take_bytes<'a>(data: &'a [u8], pos: &mut usize) -> Result<&'a [u8]> {
    if *pos + 4 > data.len() {
        return Err(Error::protocol("truncated length"));
    }
    let n = u32::from_be_bytes(data[*pos..*pos + 4].try_into().unwrap()) as usize;
    *pos += 4;
    if *pos + n > data.len() {
        return Err(Error::protocol("truncated bytes"));
    }
    let s = &data[*pos..*pos + n];
    *pos += n;
    Ok(s)
}

fn take_u32(data: &[u8], pos: &mut usize) -> Result<u32> {
    if *pos + 4 > data.len() {
        return Err(Error::protocol("truncated u32"));
    }
    let v = u32::from_be_bytes(data[*pos..*pos + 4].try_into().unwrap());
    *pos += 4;
    Ok(v)
}

fn take_u64(data: &[u8], pos: &mut usize) -> Result<u64> {
    if *pos + 8 > data.len() {
        return Err(Error::protocol("truncated u64"));
    }
    let v = u64::from_be_bytes(data[*pos..*pos + 8].try_into().unwrap());
    *pos += 8;
    Ok(v)
}

/// Reject a declared count before `Vec::with_capacity` sees it.
///
/// `n` must fit in `hard_max` and in the bytes still unread, assuming each
/// element is at least `min_each` bytes. `n == 0` is allowed.
pub fn cap_count(n: u32, remaining: usize, min_each: usize, hard_max: usize) -> Result<usize> {
    let n = n as usize;
    if min_each == 0 || n > hard_max || n > remaining / min_each {
        return Err(Error::protocol("declared count exceeds the message"));
    }
    Ok(n)
}

fn encode_members(buf: &mut Vec<u8>, members: &[MemberInfo]) {
    buf.extend_from_slice(&(members.len() as u32).to_be_bytes());
    for m in members {
        buf.extend_from_slice(&m.leaf.to_be_bytes());
        put_bytes(buf, m.pseudonym.as_bytes());
        put_bytes(buf, &m.signature_key);
    }
}

fn decode_members(data: &[u8], pos: &mut usize) -> Result<Vec<MemberInfo>> {
    let n = take_u32(data, pos)?;
    // leaf u32 + two length prefixes. Real members are larger.
    let n = cap_count(n, data.len().saturating_sub(*pos), 12, 4096)?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let leaf = take_u32(data, pos)?;
        let pseudonym = String::from_utf8(take_bytes(data, pos)?.to_vec())
            .map_err(|_| Error::protocol("pseudonym is not utf-8"))?;
        let signature_key = take_bytes(data, pos)?.to_vec();
        out.push(MemberInfo {
            leaf,
            pseudonym,
            signature_key,
            is_bot: false,
        });
    }
    Ok(out)
}

impl Control {
    pub fn encode(&self) -> Vec<u8> {
        let mut buf = vec![PROTO_VERSION];
        match self {
            Control::Hello {
                nonce,
                host_public_key,
                node,
                box_public,
                signature,
                protocol,
            } => {
                buf.push(HELLO);
                buf.extend_from_slice(nonce);
                put_bytes(&mut buf, host_public_key);
                buf.push(node.as_u8());
                put_bytes(&mut buf, box_public);
                put_bytes(&mut buf, signature);
                buf.push(*protocol);
            }
            Control::JoinRequest {
                invite_raw,
                key_package,
                device_public_key,
                pseudonym,
                signature,
            } => {
                buf.push(JOIN_REQUEST);
                put_bytes(&mut buf, invite_raw);
                put_bytes(&mut buf, key_package);
                put_bytes(&mut buf, device_public_key);
                put_bytes(&mut buf, pseudonym.as_bytes());
                put_bytes(&mut buf, signature);
            }
            Control::JoinAccept {
                welcome,
                commit,
                group_id,
                your_leaf,
                members,
            } => {
                buf.push(JOIN_ACCEPT);
                put_bytes(&mut buf, welcome);
                put_bytes(&mut buf, commit);
                put_bytes(&mut buf, group_id);
                buf.extend_from_slice(&your_leaf.to_be_bytes());
                encode_members(&mut buf, members);
            }
            Control::JoinReject { reason } => {
                buf.push(JOIN_REJECT);
                put_bytes(&mut buf, reason.as_bytes());
            }
            Control::Auth {
                device_public_key,
                last_epoch,
                signature,
            } => {
                buf.push(AUTH);
                put_bytes(&mut buf, device_public_key);
                buf.extend_from_slice(&last_epoch.to_be_bytes());
                put_bytes(&mut buf, signature);
            }
            Control::AuthOk {
                leaf,
                epoch,
                group_id,
                members,
            } => {
                buf.push(AUTH_OK);
                buf.extend_from_slice(&leaf.to_be_bytes());
                buf.extend_from_slice(&epoch.to_be_bytes());
                put_bytes(&mut buf, group_id);
                encode_members(&mut buf, members);
            }
            Control::AuthFail { reason } => {
                buf.push(AUTH_FAIL);
                put_bytes(&mut buf, reason.as_bytes());
            }
            Control::Removed => {
                buf.push(REMOVED);
            }
            Control::Channel { sealed } => {
                buf.push(CHANNEL);
                put_bytes(&mut buf, sealed);
            }
            Control::JoinRequest2 { invite_raw, device_public_key, pseudonym, bot, signature, protocol } => {
                buf.push(JOIN_REQUEST2);
                put_bytes(&mut buf, invite_raw);
                put_bytes(&mut buf, device_public_key);
                put_bytes(&mut buf, pseudonym.as_bytes());
                buf.push(u8::from(*bot));
                put_bytes(&mut buf, signature);
                if *protocol > 2 {
                    buf.push(*protocol);
                }
            }
            Control::JoinAccept2 { space_id, your_id, host_box_key } => {
                buf.push(JOIN_ACCEPT2);
                put_bytes(&mut buf, space_id);
                buf.extend_from_slice(&your_id.to_be_bytes());
                if let Some(k) = host_box_key {
                    k.encode(&mut buf);
                }
            }
            Control::Auth2 { device_public_key, signature, protocol } => {
                buf.push(AUTH2);
                put_bytes(&mut buf, device_public_key);
                put_bytes(&mut buf, signature);
                if *protocol > 2 {
                    buf.push(*protocol);
                }
            }
            Control::AuthOk2 { space_id, your_id, udp_tags } => {
                buf.push(AUTH_OK2);
                put_bytes(&mut buf, space_id);
                buf.extend_from_slice(&your_id.to_be_bytes());
                if *udp_tags {
                    buf.push(AUTH_OK_UDP_TAGS);
                }
            }
        }
        buf
    }

    pub fn decode(data: &[u8]) -> Result<Self> {
        if data.len() < 2 {
            return Err(Error::protocol("control message too short"));
        }
        if data[0] != PROTO_VERSION {
            return Err(Error::protocol(format!(
                "unsupported control version {}",
                data[0]
            )));
        }
        let typ = data[1];
        let mut pos = 2;
        match typ {
            HELLO => {
                if pos + 32 > data.len() {
                    return Err(Error::protocol("truncated hello nonce"));
                }
                let mut nonce = [0u8; 32];
                nonce.copy_from_slice(&data[pos..pos + 32]);
                pos += 32;
                let host_public_key = take_bytes(data, &mut pos)?.to_vec();
                let node = if pos < data.len() {
                    let n = NodeKind::from_u8(data[pos]).unwrap_or_default();
                    pos += 1;
                    n
                } else {
                    NodeKind::Combined
                };
                // An older host sends neither; such a greeting fails the check.
                let (box_public, signature) = if pos < data.len() {
                    let b = take_bytes(data, &mut pos)?.to_vec();
                    (b, take_bytes(data, &mut pos)?.to_vec())
                } else {
                    (Vec::new(), Vec::new())
                };
                // Protocol 1 hosts end here.
                let protocol = data.get(pos).copied().unwrap_or(1);
                Ok(Control::Hello {
                    nonce,
                    host_public_key,
                    node,
                    box_public,
                    signature,
                    protocol,
                })
            }
            JOIN_REQUEST2 => {
                let invite_raw = take_bytes(data, &mut pos)?.to_vec();
                let device_public_key = take_bytes(data, &mut pos)?.to_vec();
                let pseudonym = String::from_utf8(take_bytes(data, &mut pos)?.to_vec())
                    .map_err(|_| Error::protocol("pseudonym is not utf-8"))?;
                let bot = *data.get(pos).ok_or_else(|| Error::protocol("truncated join request"))? != 0;
                pos += 1;
                let signature = take_bytes(data, &mut pos)?.to_vec();
                let protocol = data.get(pos).copied().unwrap_or(2);
                Ok(Control::JoinRequest2 { invite_raw, device_public_key, pseudonym, bot, signature, protocol })
            }
            JOIN_ACCEPT2 => {
                let space_id = take_bytes(data, &mut pos)?.to_vec();
                let your_id = take_u32(data, &mut pos)?;
                let host_box_key = if pos < data.len() { Some(crate::members::SignedBoxKey::decode(data, &mut pos)?) } else { None };
                Ok(Control::JoinAccept2 { space_id, your_id, host_box_key })
            }
            AUTH2 => {
                let device_public_key = take_bytes(data, &mut pos)?.to_vec();
                let signature = take_bytes(data, &mut pos)?.to_vec();
                let protocol = data.get(pos).copied().unwrap_or(2);
                Ok(Control::Auth2 { device_public_key, signature, protocol })
            }
            AUTH_OK2 => {
                let space_id = take_bytes(data, &mut pos)?.to_vec();
                let your_id = take_u32(data, &mut pos)?;
                let udp_tags = data.get(pos).is_some_and(|f| f & AUTH_OK_UDP_TAGS != 0);
                Ok(Control::AuthOk2 { space_id, your_id, udp_tags })
            }
            JOIN_REQUEST => {
                let invite_raw = take_bytes(data, &mut pos)?.to_vec();
                let key_package = take_bytes(data, &mut pos)?.to_vec();
                let device_public_key = take_bytes(data, &mut pos)?.to_vec();
                let pseudonym = String::from_utf8(take_bytes(data, &mut pos)?.to_vec())
                    .map_err(|_| Error::protocol("pseudonym is not utf-8"))?;
                let signature = take_bytes(data, &mut pos)?.to_vec();
                Ok(Control::JoinRequest {
                    invite_raw,
                    key_package,
                    device_public_key,
                    pseudonym,
                    signature,
                })
            }
            JOIN_ACCEPT => {
                let welcome = take_bytes(data, &mut pos)?.to_vec();
                let commit = take_bytes(data, &mut pos)?.to_vec();
                let group_id = take_bytes(data, &mut pos)?.to_vec();
                let your_leaf = take_u32(data, &mut pos)?;
                let members = decode_members(data, &mut pos)?;
                Ok(Control::JoinAccept {
                    welcome,
                    commit,
                    group_id,
                    your_leaf,
                    members,
                })
            }
            JOIN_REJECT => {
                let reason = String::from_utf8(take_bytes(data, &mut pos)?.to_vec())
                    .map_err(|_| Error::protocol("reject reason is not utf-8"))?;
                Ok(Control::JoinReject { reason })
            }
            AUTH => {
                let device_public_key = take_bytes(data, &mut pos)?.to_vec();
                let last_epoch = take_u64(data, &mut pos)?;
                let signature = take_bytes(data, &mut pos)?.to_vec();
                Ok(Control::Auth {
                    device_public_key,
                    last_epoch,
                    signature,
                })
            }
            AUTH_OK => {
                let leaf = take_u32(data, &mut pos)?;
                let epoch = take_u64(data, &mut pos)?;
                let group_id = take_bytes(data, &mut pos)?.to_vec();
                let members = decode_members(data, &mut pos)?;
                Ok(Control::AuthOk {
                    leaf,
                    epoch,
                    group_id,
                    members,
                })
            }
            AUTH_FAIL => {
                let reason = String::from_utf8(take_bytes(data, &mut pos)?.to_vec())
                    .map_err(|_| Error::protocol("auth fail reason is not utf-8"))?;
                Ok(Control::AuthFail { reason })
            }
            REMOVED => Ok(Control::Removed),
            CHANNEL => Ok(Control::Channel { sealed: take_bytes(data, &mut pos)?.to_vec() }),
            other => Err(Error::protocol(format!("unknown control type {other}"))),
        }
    }
}

/// Bytes the joiner signs over (possession proof).
pub fn join_sign_payload(
    nonce: &[u8],
    invite_raw: &[u8],
    key_package: &[u8],
    pseudonym: &str,
) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(b"freespeak-join-v1");
    p.extend_from_slice(&(nonce.len() as u32).to_be_bytes());
    p.extend_from_slice(nonce);
    p.extend_from_slice(&(invite_raw.len() as u32).to_be_bytes());
    p.extend_from_slice(invite_raw);
    p.extend_from_slice(&(key_package.len() as u32).to_be_bytes());
    p.extend_from_slice(key_package);
    p.extend_from_slice(pseudonym.as_bytes());
    p
}

/// What a returning device signs. The host key and group id are part of it,
/// so a proof made for one host cannot be passed on to another.
pub fn auth_sign_payload(nonce: &[u8], last_epoch: u64, host_public_key: &[u8], group_id: &[u8]) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(b"freespeak-auth-v2");
    p.extend_from_slice(nonce);
    p.extend_from_slice(&last_epoch.to_be_bytes());
    p.extend_from_slice(&(host_public_key.len() as u32).to_be_bytes());
    p.extend_from_slice(host_public_key);
    p.extend_from_slice(&(group_id.len() as u32).to_be_bytes());
    p.extend_from_slice(group_id);
    p
}

/// What a protocol-2 join request signs (device key).
pub fn join2_sign_payload(nonce: &[u8], invite_raw: &[u8], pseudonym: &str, bot: bool) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(b"freespeak-join-p2");
    put_bytes(&mut p, nonce);
    put_bytes(&mut p, invite_raw);
    put_bytes(&mut p, pseudonym.as_bytes());
    p.push(u8::from(bot));
    p
}

/// What a protocol-2 sign-in signs (device key): this connection's nonce,
/// the host and the space, so it is good for nothing else.
pub fn auth2_sign_payload(nonce: &[u8], host_public_key: &[u8], space_id: &[u8]) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(b"freespeak-auth-p2");
    put_bytes(&mut p, nonce);
    put_bytes(&mut p, host_public_key);
    put_bytes(&mut p, space_id);
    p
}

pub fn encode_chat_text(text: &str) -> Vec<u8> {
    encode_app_text(text)
}

pub fn decode_chat_text(data: &[u8]) -> Result<(u64, String)> {
    match decode_app_payload(data)? {
        AppPayload::Text { ts, text, .. } => Ok((ts, text)),
        _ => Err(Error::protocol("not a chat text payload")),
    }
}

/// Application plaintext carried inside an MLS application message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppPayload {
    Text {
        ts: u64,
        text: String,
        room_id: u32,
    },
    File {
        ts: u64,
        name: String,
        bytes: Vec<u8>,
        room_id: u32,
    },
    /// Signed by the sender's device key ([`profile_signed_by`]).
    Avatar {
        ts: u64,
        png: Vec<u8>,
        signature: Vec<u8>,
    },
    /// Signed by the sender's device key ([`profile_signed_by`]).
    DisplayName {
        ts: u64,
        name: String,
        signature: Vec<u8>,
    },
    Manifest(crate::transfer::Manifest),
    Chunk {
        id: crate::transfer::TransferId,
        index: u32,
        ciphertext: Vec<u8>,
    },
    TransferControl(crate::transfer::TransferControl),
    LinkPreview {
        ts: u64,
        preview: crate::links::LinkPreview,
        room_id: u32,
    },
    HostPolicy {
        ts: u64,
        text: String,
    },
    GameIndex {
        ts: u64,
        text: String,
    },
    RoomState(RoomState),
    RoleState(Box<crate::roles::RoleState>),
    ModOp(crate::roles::ModOp),
    RoomJoin {
        room_id: u32,
    },
    RoomOp(RoomOp),
    Bot(crate::bots::BotPayload),
    /// A sticker that is not part of the built-in art, carried as source.
    Sticker {
        ts: u64,
        room_id: u32,
        source: String,
    },
    /// Start, stop or keyframe request for a screen share.
    Screen(crate::screen::ScreenOp),
    /// A voice key announcement or sealed copies of a speaker's voice key,
    /// with the signed bytes and the sender's signature over them
    /// ([`voice_key_sign_payload`]).
    VoiceKey { msg: crate::voice_keys::VoiceKeyMsg, body: Vec<u8>, signature: Vec<u8> },
    /// Who is in the space (protocol 2, from the host only).
    Roster(crate::members::RosterUpdate),
    /// Who moved between rooms (from the host only).
    RoomSeats(Vec<crate::rooms::Seat>),
    /// Changes to roles, bans, mutes and bots (from the host only).
    RoleChanges(Vec<crate::roles::RoleChange>),
    /// "Up to `limit` messages of `room` before number `before`" (0: the newest).
    HistoryGet { room: u32, before: u64, limit: u16 },
    /// Stored messages of `room`, oldest first; `more` when earlier ones exist.
    History { room: u32, items: Vec<HistoryItem>, more: bool },
    /// Rooms this device is showing. `all`: send everything (the start).
    /// Otherwise rooms with history on that are not listed get only unread
    /// counts; their messages can be fetched as history.
    Watch { all: bool, rooms: Vec<u32> },
    /// Unread messages, and whether one mentions this member, per room
    /// not watched.
    Unread(Vec<Unread>),
    HomeGet { have: u64 },
    /// `text` is a Home in its file form ([`crate::home::Home::format`]),
    /// or empty when `have` was current.
    Home { version: u64, text: String },
    /// `ops` one per line ([`crate::home::format_ops`]).
    HomeEdit { base: u64, ops: String },
    HomeChanged { version: u64 },
    HomeRejected { version: u64, reason: String },
    HomeDataGet { block: u64 },
    HomeData { block: u64, text: String },
    /// One act ([`crate::home_data::HomeAct::format`]).
    HomeAct { block: u64, text: String },
    HomeDataChanged { block: u64, version: u64 },
    HomeActRefused { block: u64, reason: String },
    BotsGet,
    Bots(Vec<HostBotEntry>),
    /// `config` is the bot's settings file; `script` its Lua (may be empty).
    BotPut { id: u32, scopes: u32, role: u32, config: String, script: String },
    BotRemove { id: u32 },
    BotEnable { id: u32, on: bool },
    BotResult { ok: bool, id: u32, message: String },
    RosterGet { ids: Vec<u32> },
    /// Members with ids from `after` on (0: the start), at most `limit`;
    /// only those online when `online` is set.
    RosterPage { after: u32, limit: u16, online: bool },
    /// `members` is the page; `online` the ids in it that are online;
    /// `next` where the next page starts (0: the end); `total` how many
    /// there are (online ones, when asked for those).
    RosterPageResult { members: crate::members::RosterUpdate, online: Vec<u32>, next: u32, total: u32 },
    /// The sender's box key (to the host only).
    BoxKey(crate::members::SignedBoxKey),
    /// A sealed message: the header for the host, the rest for readers.
    Sealed(Box<crate::sealed::Envelope>),
    RoomKey(Box<crate::room_keys::RoomKeyMsg>),
    KeysGet { since: u64 },
    KeyAsk { room: u32, key_id: crate::sealed::KeyId },
    KeyNeeded { room: u32, members: Vec<u32> },
    ChainGet { room: u32, from: crate::sealed::KeyId },
    Chain { room: u32, headers: Vec<crate::room_keys::RoomKeyHeader> },
    ReadersGet { room: u32, after: u32, limit: u16 },
    /// A page of readers (their roster entries; `host` marks the host
    /// member); `next` is where the next page starts (0: the end).
    Readers { room: u32, version: u64, members: crate::members::RosterUpdate, next: u32 },
    ReadersChanged { room: u32, version: u64, added: crate::members::RosterUpdate, removed: Vec<u32> },
    /// Forward-compatible: older typetags are skipped by the client.
    Unknown { typ: u8, ts: u64 },
}

/// Unread messages in a room a device is not showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unread {
    pub room: u32,
    pub count: u32,
    pub mention: bool,
}

pub fn encode_app_watch(all: bool, rooms: &[u32]) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_WATCH);
    p.push(u8::from(all));
    let rooms = &rooms[..rooms.len().min(MAX_WATCHED)];
    p.extend_from_slice(&(rooms.len() as u32).to_be_bytes());
    for r in rooms {
        p.extend_from_slice(&r.to_be_bytes());
    }
    p
}

pub fn encode_app_unread(counts: &[Unread]) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_UNREAD);
    p.extend_from_slice(&(counts.len() as u32).to_be_bytes());
    for u in counts {
        p.extend_from_slice(&u.room.to_be_bytes());
        p.extend_from_slice(&u.count.to_be_bytes());
        p.push(u8::from(u.mention));
    }
    p
}

fn app_u64_and_text(typ: u8, n: u64, text: &str) -> Vec<u8> {
    let mut p = Vec::with_capacity(16 + text.len());
    put_app_header(&mut p, typ);
    p.extend_from_slice(&n.to_be_bytes());
    put_bytes(&mut p, text.as_bytes());
    p
}

pub fn encode_app_home_get(have: u64) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_HOME_GET);
    p.extend_from_slice(&have.to_be_bytes());
    p
}

pub fn encode_app_home(version: u64, text: &str) -> Vec<u8> {
    app_u64_and_text(APP_HOME, version, text)
}

pub fn encode_app_home_edit(base: u64, ops: &str) -> Vec<u8> {
    app_u64_and_text(APP_HOME_EDIT, base, ops)
}

pub fn encode_app_home_changed(version: u64) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_HOME_CHANGED);
    p.extend_from_slice(&version.to_be_bytes());
    p
}

pub fn encode_app_home_rejected(version: u64, reason: &str) -> Vec<u8> {
    app_u64_and_text(APP_HOME_REJECTED, version, reason)
}

pub fn encode_app_home_data_get(block: u64) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_HOME_DATA_GET);
    p.extend_from_slice(&block.to_be_bytes());
    p
}

pub fn encode_app_home_data(block: u64, text: &str) -> Vec<u8> {
    app_u64_and_text(APP_HOME_DATA, block, text)
}

pub fn encode_app_home_act(block: u64, act: &crate::home_data::HomeAct) -> Vec<u8> {
    app_u64_and_text(APP_HOME_ACT, block, &act.format())
}

pub fn encode_app_home_data_changed(block: u64, version: u64) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_HOME_DATA_CHANGED);
    p.extend_from_slice(&block.to_be_bytes());
    p.extend_from_slice(&version.to_be_bytes());
    p
}

pub fn encode_app_home_act_refused(block: u64, reason: &str) -> Vec<u8> {
    app_u64_and_text(APP_HOME_ACT_REFUSED, block, reason)
}

/// A host bot as a manager sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostBotEntry {
    pub id: u32,
    pub scopes: u32,
    pub role: u32,
    /// Its settings file (rules, or the recipe and its settings).
    pub config: String,
    /// Its Lua, for those who may write bot scripts; otherwise empty.
    pub script: String,
    /// Each rule in plain words.
    pub summaries: Vec<String>,
}

pub fn encode_app_bots_get() -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_BOTS_GET);
    // Reserved; every payload has at least four bytes after its header.
    p.extend_from_slice(&0u32.to_be_bytes());
    p
}

pub fn encode_app_bots(bots: &[HostBotEntry]) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_BOTS);
    let bots = &bots[..bots.len().min(MAX_HOST_BOTS)];
    p.extend_from_slice(&(bots.len() as u32).to_be_bytes());
    for b in bots {
        p.extend_from_slice(&b.id.to_be_bytes());
        p.extend_from_slice(&b.scopes.to_be_bytes());
        p.extend_from_slice(&b.role.to_be_bytes());
        put_bytes(&mut p, b.config.as_bytes());
        put_bytes(&mut p, b.script.as_bytes());
        put_bytes(&mut p, b.summaries.join("\n").as_bytes());
    }
    p
}

pub fn encode_app_bot_put(id: u32, scopes: u32, role: u32, config: &str, script: &str) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_BOT_PUT);
    p.extend_from_slice(&id.to_be_bytes());
    p.extend_from_slice(&scopes.to_be_bytes());
    p.extend_from_slice(&role.to_be_bytes());
    put_bytes(&mut p, config.as_bytes());
    put_bytes(&mut p, script.as_bytes());
    p
}

pub fn encode_app_bot_remove(id: u32) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_BOT_REMOVE);
    p.extend_from_slice(&id.to_be_bytes());
    p
}

pub fn encode_app_bot_enable(id: u32, on: bool) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_BOT_ENABLE);
    p.extend_from_slice(&id.to_be_bytes());
    p.push(u8::from(on));
    p
}

pub fn encode_app_bot_result(ok: bool, id: u32, message: &str) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_BOT_RESULT);
    p.push(u8::from(ok));
    p.extend_from_slice(&id.to_be_bytes());
    put_bytes(&mut p, message.as_bytes());
    p
}

pub fn encode_app_roster_get(ids: &[u32]) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_ROSTER_GET);
    let ids = &ids[..ids.len().min(crate::members::MAX_ROSTER_ASK)];
    p.extend_from_slice(&(ids.len() as u32).to_be_bytes());
    for id in ids {
        p.extend_from_slice(&id.to_be_bytes());
    }
    p
}

pub fn encode_app_roster_page(after: u32, limit: u16, online: bool) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_ROSTER_PAGE);
    p.extend_from_slice(&after.to_be_bytes());
    p.extend_from_slice(&limit.to_be_bytes());
    p.push(u8::from(online));
    p
}

pub fn encode_app_roster_page_result(members: &crate::members::RosterUpdate, online: &[u32], next: u32, total: u32) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_ROSTER_PAGE_RESULT);
    p.extend_from_slice(&next.to_be_bytes());
    p.extend_from_slice(&total.to_be_bytes());
    p.extend_from_slice(&(online.len() as u32).to_be_bytes());
    for id in online {
        p.extend_from_slice(&id.to_be_bytes());
    }
    put_bytes(&mut p, &members.encode_body());
    p
}

fn take_text(data: &[u8], pos: &mut usize, max: usize) -> Result<String> {
    let raw = take_bytes(data, pos)?;
    if raw.len() > max {
        return Err(Error::protocol("a bot's text is too big"));
    }
    String::from_utf8(raw.to_vec()).map_err(|_| Error::protocol("a bot's text is not utf-8"))
}

/// Most bytes of a bot's settings file or script on the wire.
pub const MAX_BOT_TEXT: usize = 256 << 10;

/// One stored message, as the host keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryItem {
    /// Its number in its room.
    pub seq: u64,
    pub author: u32,
    /// When the host stored it (seconds since 1970).
    pub at: u64,
    /// The application payload as its author sent it.
    pub payload: Vec<u8>,
}

pub fn encode_app_history_get(room: u32, before: u64, limit: u16) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_HISTORY_GET);
    p.extend_from_slice(&room.to_be_bytes());
    p.extend_from_slice(&before.to_be_bytes());
    p.extend_from_slice(&limit.to_be_bytes());
    p
}

pub fn encode_app_room_key(msg: &crate::room_keys::RoomKeyMsg) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_ROOM_KEY);
    p.extend_from_slice(&msg.encode());
    p
}

pub fn encode_app_keys_get(since: u64) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_KEYS_GET);
    p.extend_from_slice(&since.to_be_bytes());
    p
}

pub fn encode_app_key_ask(room: u32, key_id: &crate::sealed::KeyId) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_KEY_ASK);
    p.extend_from_slice(&room.to_be_bytes());
    p.extend_from_slice(key_id);
    p
}

pub fn encode_app_key_needed(room: u32, members: &[u32]) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_KEY_NEEDED);
    p.extend_from_slice(&room.to_be_bytes());
    let members = &members[..members.len().min(crate::room_keys::MAX_COPIES)];
    p.extend_from_slice(&(members.len() as u32).to_be_bytes());
    members.iter().for_each(|m| p.extend_from_slice(&m.to_be_bytes()));
    p
}

pub fn encode_app_chain_get(room: u32, from: &crate::sealed::KeyId) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_CHAIN_GET);
    p.extend_from_slice(&room.to_be_bytes());
    p.extend_from_slice(from);
    p
}

/// The newest [`MAX_CHAIN`] of `headers`.
pub fn encode_app_chain(room: u32, headers: &[crate::room_keys::RoomKeyHeader]) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_CHAIN);
    p.extend_from_slice(&room.to_be_bytes());
    let headers = &headers[headers.len().saturating_sub(MAX_CHAIN)..];
    p.extend_from_slice(&(headers.len() as u32).to_be_bytes());
    for h in headers {
        let mut b = Vec::new();
        h.encode(&mut b);
        put_bytes(&mut p, &b);
    }
    p
}

pub fn encode_app_readers_get(room: u32, after: u32, limit: u16) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_READERS_GET);
    p.extend_from_slice(&room.to_be_bytes());
    p.extend_from_slice(&after.to_be_bytes());
    p.extend_from_slice(&limit.to_be_bytes());
    p
}

pub fn encode_app_readers(room: u32, version: u64, members: &crate::members::RosterUpdate, next: u32) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_READERS);
    p.extend_from_slice(&room.to_be_bytes());
    p.extend_from_slice(&version.to_be_bytes());
    p.extend_from_slice(&next.to_be_bytes());
    put_bytes(&mut p, &members.encode_body());
    p
}

pub fn encode_app_readers_changed(room: u32, version: u64, added: &crate::members::RosterUpdate, removed: &[u32]) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_READERS_CHANGED);
    p.extend_from_slice(&room.to_be_bytes());
    p.extend_from_slice(&version.to_be_bytes());
    put_bytes(&mut p, &added.encode_body());
    p.extend_from_slice(&(removed.len() as u32).to_be_bytes());
    removed.iter().for_each(|m| p.extend_from_slice(&m.to_be_bytes()));
    p
}

/// What a bot's plaintext message is signed over (protocol 3): the hub,
/// who sent it, and the payload. Bots may post in the clear (a host bot's
/// words come from the host anyway); the signature stops the host putting
/// words in an external bot's mouth, or anyone's who is not a bot.
pub fn plain_sign_payload(space_id: &[u8], sender: u32, body: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(32 + space_id.len() + body.len());
    p.extend_from_slice(b"freespeak-plain-v3");
    put_bytes(&mut p, space_id);
    p.extend_from_slice(&sender.to_be_bytes());
    put_bytes(&mut p, body);
    p
}

const PLAIN_SIG_LEN: usize = 64;

/// A chat payload with its sender's signature on the end.
pub fn sign_plain(mut payload: Vec<u8>, space_id: &[u8], sender: u32, sign: impl FnOnce(&[u8]) -> Result<Vec<u8>>) -> Result<Vec<u8>> {
    let signature = sign(&plain_sign_payload(space_id, sender, &payload))?;
    put_bytes(&mut payload, &signature);
    Ok(payload)
}

/// A signed plaintext payload as (payload, signature), or `None` when it
/// carries no signature.
pub fn split_signed_plain(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let at = data.len().checked_sub(4 + PLAIN_SIG_LEN)?;
    (data[at..at + 4] == (PLAIN_SIG_LEN as u32).to_be_bytes()).then(|| (&data[..at], &data[at + 4..]))
}

/// The payload of a plaintext message `key` signed as `sender`'s in this
/// hub, or `None`. Check against the pinned key.
pub fn plain_signed_by<'a>(space_id: &[u8], sender: u32, data: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let (body, sig) = split_signed_plain(data)?;
    crate::identity::verify_ed25519(key, &plain_sign_payload(space_id, sender, body), sig).ok().map(|_| body)
}

pub fn encode_app_history(room: u32, items: &[HistoryItem], more: bool) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_HISTORY);
    p.extend_from_slice(&room.to_be_bytes());
    p.push(u8::from(more));
    p.extend_from_slice(&(items.len() as u32).to_be_bytes());
    for it in items {
        p.extend_from_slice(&it.seq.to_be_bytes());
        p.extend_from_slice(&it.author.to_be_bytes());
        p.extend_from_slice(&it.at.to_be_bytes());
        put_bytes(&mut p, &it.payload);
    }
    p
}

fn put_app_header(buf: &mut Vec<u8>, typ: u8) {
    buf.extend_from_slice(CHAT_MAGIC);
    buf.push(typ);
    buf.extend_from_slice(&crate::frame::unix_millis().to_be_bytes());
}

pub fn encode_app_text(text: &str) -> Vec<u8> {
    encode_app_text_in(text, GENERAL_TEXT_ROOM_ID)
}

pub fn encode_app_text_in(text: &str, room_id: u32) -> Vec<u8> {
    encode_app_text_at(text, room_id, crate::frame::unix_millis())
}

/// Text with a timestamp the caller chose, so the sender can work out the
/// same message id the receivers derive (`bots::legacy_message_id`).
pub fn encode_app_text_at(text: &str, room_id: u32, ts: u64) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(CHAT_MAGIC);
    p.push(APP_TEXT);
    p.extend_from_slice(&ts.to_be_bytes());
    let t = text.as_bytes();
    p.extend_from_slice(&(t.len() as u32).to_be_bytes());
    p.extend_from_slice(t);
    p.extend_from_slice(&room_id.to_be_bytes());
    p
}

/// A voice key message, signed by its sender's device key (protocol 2). The
/// host relays these and also sends the roster, so the signature alone does
/// not stop it: it is checked against the key each device pinned for the
/// sender's id when it first saw it (`members::KeyPins`). Together they stop
/// the host announcing a sealing key of its own in a member's name (and
/// collecting the room's voice keys) or handing out a voice key in a
/// member's name.
pub fn encode_app_voice_key(
    msg: &crate::voice_keys::VoiceKeyMsg,
    sender: u32,
    sign: impl FnOnce(&[u8]) -> Result<Vec<u8>>,
) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    msg.encode(&mut body);
    let signature = sign(&voice_key_sign_payload(sender, &body))?;
    let mut p = Vec::new();
    put_app_header(&mut p, APP_VOICE_KEY);
    put_bytes(&mut p, &body);
    put_bytes(&mut p, &signature);
    Ok(p)
}

/// A device's box key for this hub, as the host receives it from the device.
pub fn encode_app_box_key(key: &crate::members::SignedBoxKey) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_BOX_KEY);
    key.encode(&mut p);
    p
}

/// What a box key's signature covers: the hub, the member it belongs to, the
/// key and when it was made.
pub fn box_key_sign_payload(space_id: &[u8], member_id: u32, box_public: &[u8], created: u64) -> Vec<u8> {
    let mut p = Vec::with_capacity(64 + space_id.len() + box_public.len());
    p.extend_from_slice(b"freespeak-boxkey-v3");
    put_bytes(&mut p, space_id);
    p.extend_from_slice(&member_id.to_be_bytes());
    put_bytes(&mut p, box_public);
    p.extend_from_slice(&created.to_be_bytes());
    p
}

/// What a name's or avatar's signature covers: the hub, who sent it, and the
/// payload up to the signature (type and time included).
pub fn profile_sign_payload(space_id: &[u8], sender: u32, body: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(32 + space_id.len() + body.len());
    p.extend_from_slice(b"freespeak-profile-v3");
    put_bytes(&mut p, space_id);
    p.extend_from_slice(&sender.to_be_bytes());
    put_bytes(&mut p, body);
    p
}

/// Sign a name or avatar from [`encode_app_display_name`] or
/// [`encode_app_avatar`]: the signature goes on the end.
pub fn sign_profile(mut payload: Vec<u8>, space_id: &[u8], sender: u32, sign: impl FnOnce(&[u8]) -> Result<Vec<u8>>) -> Result<Vec<u8>> {
    let signature = sign(&profile_sign_payload(space_id, sender, &payload))?;
    put_bytes(&mut payload, &signature);
    Ok(payload)
}

/// Whether `key` signed this name or avatar payload, whose decoded signature
/// is `signature`, as `sender`'s in this hub. Check against the pinned key.
pub fn profile_signed_by(space_id: &[u8], sender: u32, payload: &[u8], signature: &[u8], key: &[u8]) -> bool {
    let Some(body) = payload.len().checked_sub(4 + signature.len()).map(|n| &payload[..n]) else { return false };
    !signature.is_empty() && crate::identity::verify_ed25519(key, &profile_sign_payload(space_id, sender, body), signature).is_ok()
}

/// What a voice key message's signature covers: who sent it and what it says.
pub fn voice_key_sign_payload(sender: u32, body: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(32 + body.len());
    p.extend_from_slice(b"freespeak-voicekey-p2");
    p.extend_from_slice(&sender.to_be_bytes());
    put_bytes(&mut p, body);
    p
}

pub fn encode_app_screen(op: &crate::screen::ScreenOp) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_SCREEN);
    op.encode(&mut p);
    p
}

/// What the host signs in its greeting. Everything a device acts on before it
/// has proof of the host is in here: the nonce it signs back, the host key it
/// checks, what kind of node this is, and the key it seals its invite to.
pub fn hello_sign_payload(nonce: &[u8; 32], host_public_key: &[u8], node: NodeKind, box_public: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(64 + host_public_key.len() + box_public.len());
    p.extend_from_slice(b"freespeak-hello-v1");
    p.extend_from_slice(nonce);
    put_bytes(&mut p, host_public_key);
    p.push(node.as_u8());
    put_bytes(&mut p, box_public);
    p
}

/// Accept a greeting only from the expected host: the same key, and a
/// signature by that key over the greeting. Returns the sealing key.
pub fn check_hello(hello: &Control, expected_host_key: &[u8]) -> Result<([u8; 32], NodeKind, Vec<u8>)> {
    let Control::Hello { nonce, host_public_key, node, box_public, signature, protocol } = hello else {
        return Err(Error::protocol("expected Hello"));
    };
    if *protocol < PROTOCOL {
        return Err(Error::protocol(HOST_NEEDS_UPDATE));
    }
    if !ct_eq(host_public_key, expected_host_key) {
        return Err(Error::protocol("the host's key is not the one this device expects (possible impersonation)"));
    }
    if signature.is_empty() || box_public.len() != crate::seal::PUBLIC_LEN {
        return Err(Error::protocol("the host's greeting is not signed; the host needs to be updated"));
    }
    crate::identity::verify_ed25519(expected_host_key, &hello_sign_payload(nonce, host_public_key, *node, box_public), signature)
        .map_err(|_| Error::protocol("the host's greeting is not signed by the host (possible impersonation)"))?;
    Ok((*nonce, *node, box_public.clone()))
}

/// What a sealed invite starts with in a join request.
const SEALED_INVITE: &[u8; 4] = b"FSI1";
const INVITE_SEAL_INFO: &[u8] = b"freespeak-invite-v1";

/// Seal an invite to the key from the host's greeting. The nonce of the
/// greeting is bound in, so it opens on that connection only.
pub fn seal_invite(invite_raw: &[u8], box_public: &[u8], nonce: &[u8; 32]) -> Result<Vec<u8>> {
    let mut out = SEALED_INVITE.to_vec();
    out.extend_from_slice(&crate::seal::seal_to(box_public, INVITE_SEAL_INFO, nonce, invite_raw)?);
    Ok(out)
}

/// The invite in a join request, sealed to this connection's key. Sealing
/// came before the encrypted channel, so every device that can open the
/// channel seals: a bare invite is refused.
pub fn open_invite(field: &[u8], key: Option<&crate::seal::BoxKey>, nonce: &[u8; 32]) -> Result<Vec<u8>> {
    match (field.strip_prefix(SEALED_INVITE.as_slice()), key) {
        (Some(sealed), Some(key)) => key
            .open(INVITE_SEAL_INFO, nonce, sealed)
            .map_err(|_| Error::invite("the invite could not be opened")),
        _ => Err(Error::invite("the invite could not be opened")),
    }
}

/// What a client puts in a UDP bind datagram so the host can tie a voice
/// address to its encrypted TCP session: a tag over the device's leaf and
/// the datagram's sequence number, keyed by a secret only the two ends of
/// that session hold (see [`crate::channel::Keys::bind`]). Bind datagrams
/// travel in the clear, so the sequence number is new each time and the host
/// takes only one newer than the last, close to its own clock: a copy of
/// one cannot be sent again from another address. (The first version keyed
/// it by the greeting's nonce, which crossed the network in the clear.)
pub fn udp_bind_token(bind_key: &[u8; 32], leaf: u32, seq: u64) -> [u8; 8] {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"freespeak-udp-bind-v2");
    h.update(bind_key);
    h.update(leaf.to_be_bytes());
    h.update(seq.to_be_bytes());
    let d = h.finalize();
    let mut out = [0u8; 8];
    out.copy_from_slice(&d[..8]);
    out
}

/// How far a bind's sequence number (milliseconds on the device's clock) may
/// be from the host's clock.
pub const UDP_BIND_CLOCK_SLACK_MS: u64 = 120_000;

/// Whether the host takes a bind with this `tag` and sequence number `seq`
/// from `leaf`: the tag right for the session's key, the number near the
/// host's clock (`now_ms`), and newer than the last bind it took (`last`).
pub fn udp_bind_ok(bind_key: &[u8; 32], leaf: u32, seq: u64, tag: &[u8], last: Option<u64>, now_ms: u64) -> bool {
    seq.abs_diff(now_ms) <= UDP_BIND_CLOCK_SLACK_MS
        && last.is_none_or(|l| seq > l)
        && ct_eq(tag, &udp_bind_token(bind_key, leaf, seq))
}

/// Set in a UDP bind's epoch field (otherwise unused in a bind; older hosts
/// ignore it): this device checks a tag on every datagram from the host.
/// A host that understands it then appends [`udp_mac`] to everything it sends
/// that device by UDP; the device takes no untagged datagram once it has seen
/// a tagged one, and before that only a bind acknowledgement (which names one
/// of its own binds). Without the tag a member on the same network could send
/// from the host's address and play frames as any speaker in the room.
pub const UDP_BIND_MAC: u64 = 1;
/// Bit in [`Control::AuthOk2`]'s trailing flags byte: see its `udp_tags`.
const AUTH_OK_UDP_TAGS: u8 = 1;
/// Bytes of tag after a datagram from the host.
pub const UDP_MAC_LEN: usize = 16;

/// The key that tags datagrams from the host to one device: from that
/// session's bind key, under its own label (HKDF-SHA256).
pub fn udp_mac_key(bind_key: &[u8; 32]) -> [u8; 32] {
    let okm = crate::sframe::with_aead(|c| c.hkdf_expand(openmls_traits::types::HashType::Sha2_256, bind_key, b"freespeak-udp-mac-v1", 32));
    let mut out = [0u8; 32];
    // Cannot fail for a 32-byte key; were it to, the zero key matches no real tag.
    if let Ok(okm) = okm {
        out.copy_from_slice(okm.as_slice());
    }
    out
}

fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    debug_assert!(key.len() <= 64);
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for (i, k) in key.iter().enumerate() {
        ipad[i] ^= k;
        opad[i] ^= k;
    }
    let mut h = Sha256::new();
    h.update(ipad);
    for p in parts {
        h.update(p);
    }
    let inner = h.finalize();
    let mut h = Sha256::new();
    h.update(opad);
    h.update(inner);
    h.finalize().into()
}

/// The tag the host appends to `datagram` for the device holding `mac_key`:
/// HMAC-SHA256 over a direction label and the whole datagram, cut to 16 bytes.
pub fn udp_mac(mac_key: &[u8; 32], datagram: &[u8]) -> [u8; UDP_MAC_LEN] {
    let d = hmac_sha256(mac_key, &[b"freespeak-udp-host-to-device-v1", datagram]);
    let mut out = [0u8; UDP_MAC_LEN];
    out.copy_from_slice(&d[..UDP_MAC_LEN]);
    out
}

/// The datagram without its tag, if it ends in the right one.
pub fn udp_mac_open<'a>(mac_key: &[u8; 32], tagged: &'a [u8]) -> Option<&'a [u8]> {
    let split = tagged.len().checked_sub(UDP_MAC_LEN)?;
    let (body, tag) = tagged.split_at(split);
    ct_eq(tag, &udp_mac(mac_key, body)).then_some(body)
}

/// Compare two byte strings without stopping at the first difference.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A sticker as its art source. The source is checked before it is sent.
pub fn encode_app_sticker(source: &str, room_id: u32) -> Result<Vec<u8>> {
    crate::art::builtin()
        .parse_sticker(source)
        .map_err(|e| Error::protocol(format!("sticker: {}", e.message)))?;
    let mut p = Vec::new();
    put_app_header(&mut p, APP_STICKER);
    p.extend_from_slice(&room_id.to_be_bytes());
    let s = source.as_bytes();
    p.extend_from_slice(&(s.len() as u32).to_be_bytes());
    p.extend_from_slice(s);
    Ok(p)
}

pub fn encode_app_file(name: &str, bytes: &[u8]) -> Result<Vec<u8>> {
    encode_app_file_in(name, bytes, GENERAL_TEXT_ROOM_ID)
}

pub fn encode_app_file_in(name: &str, bytes: &[u8], room_id: u32) -> Result<Vec<u8>> {
    if bytes.len() > SINGLE_FILE_MAX {
        return Err(Error::protocol(format!(
            "file is {} bytes; a single message cannot exceed {SINGLE_FILE_MAX}. Use a chunked transfer.",
            bytes.len()
        )));
    }
    crate::transfer::validate_name(name)?;
    let mut p = Vec::new();
    put_app_header(&mut p, APP_FILE);
    let n = name.as_bytes();
    p.extend_from_slice(&(n.len() as u32).to_be_bytes());
    p.extend_from_slice(n);
    p.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    p.extend_from_slice(bytes);
    p.extend_from_slice(&room_id.to_be_bytes());
    Ok(p)
}

pub fn encode_app_avatar(png: &[u8]) -> Result<Vec<u8>> {
    if png.len() > MAX_AVATAR_BYTES {
        return Err(Error::protocol("avatar is too large"));
    }
    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if png.len() < 8 || &png[0..8] != PNG {
        return Err(Error::protocol("avatar must be a PNG image"));
    }
    let mut p = Vec::new();
    put_app_header(&mut p, APP_AVATAR);
    p.extend_from_slice(&(png.len() as u32).to_be_bytes());
    p.extend_from_slice(png);
    Ok(p)
}

pub fn encode_app_display_name(name: &str) -> Result<Vec<u8>> {
    let name = name.trim();
    if name.is_empty() || name.len() > MAX_DISPLAY_NAME_BYTES {
        return Err(Error::protocol("display name must be 1 to 64 bytes"));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(Error::protocol("display name contains control characters"));
    }
    let mut p = Vec::new();
    put_app_header(&mut p, APP_DISPLAY_NAME);
    let n = name.as_bytes();
    p.extend_from_slice(&(n.len() as u32).to_be_bytes());
    p.extend_from_slice(n);
    Ok(p)
}

pub fn encode_app_manifest(m: &crate::transfer::Manifest) -> Result<Vec<u8>> {
    crate::transfer::manifest_consistent(m)?;
    let mut p = Vec::new();
    put_app_header(&mut p, APP_TRANSFER_MANIFEST);
    p.extend_from_slice(&m.id.0);
    put_app_bytes(&mut p, m.name.as_bytes());
    put_app_bytes(&mut p, m.mime.as_bytes());
    p.extend_from_slice(&m.total_len.to_be_bytes());
    p.extend_from_slice(&m.chunk_size.to_be_bytes());
    p.extend_from_slice(&m.chunk_count.to_be_bytes());
    p.extend_from_slice(&m.sha256);
    p.extend_from_slice(&m.flags.to_be_bytes());
    p.extend_from_slice(&m.room_id.to_be_bytes());
    p.extend_from_slice(&m.key);
    Ok(p)
}

pub fn encode_app_chunk(
    id: crate::transfer::TransferId,
    index: u32,
    ciphertext: &[u8],
) -> Result<Vec<u8>> {
    if ciphertext.len() + 64 > crate::frame::MAX_PAYLOAD {
        return Err(Error::protocol(
            "transfer chunk exceeds the wire payload cap",
        ));
    }
    let mut p = Vec::new();
    put_app_header(&mut p, APP_TRANSFER_CHUNK);
    p.extend_from_slice(&id.0);
    p.extend_from_slice(&index.to_be_bytes());
    put_app_bytes(&mut p, ciphertext);
    Ok(p)
}

pub fn encode_app_transfer_control(c: &crate::transfer::TransferControl) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_TRANSFER_CONTROL);
    p.extend_from_slice(&c.id.0);
    p.push(c.kind as u8);
    p.extend_from_slice(&c.index.to_be_bytes());
    p
}

pub fn encode_app_link_preview(prev: &crate::links::LinkPreview) -> Result<Vec<u8>> {
    encode_app_link_preview_in(prev, GENERAL_TEXT_ROOM_ID)
}

pub fn encode_app_link_preview_in(
    prev: &crate::links::LinkPreview,
    room_id: u32,
) -> Result<Vec<u8>> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_LINK_PREVIEW);
    put_app_bytes(&mut p, prev.url.as_bytes());
    put_app_bytes(&mut p, prev.title.as_bytes());
    put_app_bytes(&mut p, prev.description.as_bytes());
    p.extend_from_slice(&room_id.to_be_bytes());
    Ok(p)
}

pub fn encode_app_host_policy(text: &str) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_HOST_POLICY);
    put_app_bytes(&mut p, text.as_bytes());
    p
}

pub fn encode_app_game_index(text: &str) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_GAME_INDEX);
    put_app_bytes(&mut p, text.as_bytes());
    p
}

fn put_app_bytes(buf: &mut Vec<u8>, data: &[u8]) {
    buf.extend_from_slice(&(data.len() as u32).to_be_bytes());
    buf.extend_from_slice(data);
}

/// A payload of a fixed shape ends where its last field does: bytes after it
/// would ride along to every receiver unread.
fn at_end(data: &[u8], pos: usize) -> Result<()> {
    if pos == data.len() {
        Ok(())
    } else {
        Err(Error::protocol("unexpected bytes after the payload"))
    }
}

fn take_optional_room(data: &[u8], pos: &mut usize) -> u32 {
    if *pos + 4 <= data.len() {
        let v = u32::from_be_bytes(data[*pos..*pos + 4].try_into().unwrap());
        *pos += 4;
        if v == 0 {
            GENERAL_TEXT_ROOM_ID
        } else {
            v
        }
    } else {
        GENERAL_TEXT_ROOM_ID
    }
}

fn encode_space_room(buf: &mut Vec<u8>, r: &SpaceRoom) {
    buf.extend_from_slice(&r.id.to_be_bytes());
    put_app_bytes(buf, r.name.as_bytes());
    buf.push(r.kind.as_u8());
    buf.extend_from_slice(&r.max_users.to_be_bytes());
    buf.push(if r.builtin { 1 } else { 0 });
}

fn decode_space_room(data: &[u8], pos: &mut usize) -> Result<SpaceRoom> {
    if *pos + 4 > data.len() {
        return Err(Error::protocol("truncated node id"));
    }
    let id = u32::from_be_bytes(data[*pos..*pos + 4].try_into().unwrap());
    *pos += 4;
    if *pos + 4 > data.len() {
        return Err(Error::protocol("truncated node name"));
    }
    let n = u32::from_be_bytes(data[*pos..*pos + 4].try_into().unwrap()) as usize;
    *pos += 4;
    if *pos + n + 1 + 4 + 1 > data.len() {
        return Err(Error::protocol("truncated node body"));
    }
    let name = String::from_utf8(data[*pos..*pos + n].to_vec())
        .map_err(|_| Error::protocol("node name is not utf-8"))?;
    *pos += n;
    let kind = RoomKind::from_u8(data[*pos])?;
    *pos += 1;
    let max_users = u32::from_be_bytes(data[*pos..*pos + 4].try_into().unwrap());
    *pos += 4;
    let builtin = data[*pos] != 0;
    *pos += 1;
    Ok(SpaceRoom {
        id,
        name,
        kind,
        max_users,
        builtin,
                private: false,
                history: false,
                slow_secs: 0,
        })
}

pub fn encode_app_room_state(state: &RoomState) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_ROOM_STATE);
    p.extend_from_slice(&(state.rooms.len() as u32).to_be_bytes());
    for r in &state.rooms {
        encode_space_room(&mut p, r);
    }
    p.extend_from_slice(&(state.occupancy.len() as u32).to_be_bytes());
    for (leaf, room) in &state.occupancy {
        p.extend_from_slice(&leaf.to_be_bytes());
        p.extend_from_slice(&room.to_be_bytes());
    }
    let private: Vec<u32> = state
        .rooms
        .iter()
        .filter(|r| r.private)
        .map(|r| r.id)
        .collect();
    p.extend_from_slice(&(private.len() as u32).to_be_bytes());
    for id in private {
        p.extend_from_slice(&id.to_be_bytes());
    }
    let history: Vec<u32> = state.rooms.iter().filter(|r| r.history).map(|r| r.id).collect();
    p.extend_from_slice(&(history.len() as u32).to_be_bytes());
    for id in history {
        p.extend_from_slice(&id.to_be_bytes());
    }
    let slow: Vec<(u32, u32)> = state.rooms.iter().filter(|r| r.slow_secs > 0).map(|r| (r.id, r.slow_secs)).collect();
    p.extend_from_slice(&(slow.len() as u32).to_be_bytes());
    for (id, secs) in slow {
        p.extend_from_slice(&id.to_be_bytes());
        p.extend_from_slice(&secs.to_be_bytes());
    }
    p
}

pub fn encode_app_room_join(room_id: u32) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_ROOM_JOIN);
    p.extend_from_slice(&room_id.to_be_bytes());
    p
}

pub fn encode_app_room_op(op: &RoomOp) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_ROOM_OP);
    match op {
        RoomOp::Create {
            name,
            kind,
            max_users,
        } => {
            p.push(1);
            put_app_bytes(&mut p, name.as_bytes());
            p.push(kind.as_u8());
            p.extend_from_slice(&max_users.to_be_bytes());
        }
        RoomOp::Rename { id, name } => {
            p.push(2);
            p.extend_from_slice(&id.to_be_bytes());
            put_app_bytes(&mut p, name.as_bytes());
        }
        RoomOp::Delete { id } => {
            p.push(3);
            p.extend_from_slice(&id.to_be_bytes());
        }
        RoomOp::Reorder { ids } => {
            p.push(4);
            p.extend_from_slice(&(ids.len() as u32).to_be_bytes());
            for id in ids {
                p.extend_from_slice(&id.to_be_bytes());
            }
        }
        RoomOp::SetLimit { id, max_users } => {
            p.push(5);
            p.extend_from_slice(&id.to_be_bytes());
            p.extend_from_slice(&max_users.to_be_bytes());
        }
        RoomOp::SetPrivate { id, private } => {
            p.push(6);
            p.extend_from_slice(&id.to_be_bytes());
            p.push(if *private { 1 } else { 0 });
        }
        RoomOp::SetHistory { id, on } => {
            p.push(7);
            p.extend_from_slice(&id.to_be_bytes());
            p.push(u8::from(*on));
        }
        RoomOp::SetSlowMode { id, secs } => {
            p.push(8);
            p.extend_from_slice(&id.to_be_bytes());
            p.extend_from_slice(&secs.to_be_bytes());
        }
    }
    p
}

pub fn encode_app_roster(update: &crate::members::RosterUpdate) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_ROSTER);
    p.extend_from_slice(&update.encode_body());
    p
}

pub fn encode_app_room_seats(seats: &[crate::rooms::Seat]) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_ROOM_SEATS);
    p.extend_from_slice(&crate::rooms::encode_seats(seats));
    p
}

pub fn encode_app_role_changes(changes: &[crate::roles::RoleChange]) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_ROLE_CHANGES);
    p.extend_from_slice(&crate::roles::encode_role_changes(changes));
    p
}

pub fn encode_app_role_state(state: &crate::roles::RoleState) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_ROLE_STATE);
    p.extend_from_slice(&state.encode_body());
    p
}

pub fn encode_app_mod_op(op: &crate::roles::ModOp) -> Vec<u8> {
    let mut p = Vec::new();
    put_app_header(&mut p, APP_MOD_OP);
    p.extend_from_slice(&op.encode_body());
    p
}

pub fn encode_app_bot(payload: &crate::bots::BotPayload) -> Result<Vec<u8>> {
    let body = crate::bots::encode_bot_body(payload)?;
    let mut p = Vec::new();
    put_app_header(&mut p, APP_BOT);
    p.extend_from_slice(&body);
    Ok(p)
}

pub fn decode_app_payload(data: &[u8]) -> Result<AppPayload> {

    if data.len() < 4 + 1 + 8 + 4 || &data[0..4] != CHAT_MAGIC {
        return Err(Error::protocol("not a chat payload"));
    }
    let typ = data[4];
    let ts = u64::from_be_bytes(data[5..13].try_into().unwrap());
    let mut pos = 13;
    let take = |pos: &mut usize| -> Result<&[u8]> {
        if *pos + 4 > data.len() {
            return Err(Error::protocol("truncated app payload"));
        }
        let n = u32::from_be_bytes(data[*pos..*pos + 4].try_into().unwrap()) as usize;
        *pos += 4;
        if *pos + n > data.len() {
            return Err(Error::protocol("truncated app payload body"));
        }
        let s = &data[*pos..*pos + n];
        *pos += n;
        Ok(s)
    };
    match typ {
        APP_TEXT => {
            let raw = take(&mut pos)?;
            if raw.len() > MAX_TEXT_BYTES {
                return Err(Error::protocol("chat text is too long"));
            }
            let text = String::from_utf8(raw.to_vec())
                .map_err(|_| Error::protocol("chat text is not utf-8"))?;
            let room_id = take_optional_room(data, &mut pos);
            at_end(data, pos)?;
            Ok(AppPayload::Text { ts, text, room_id })
        }
        APP_FILE => {
            let name = String::from_utf8(take(&mut pos)?.to_vec())
                .map_err(|_| Error::protocol("file name is not utf-8"))?;
            crate::transfer::validate_name(&name)?;
            let bytes = take(&mut pos)?.to_vec();
            if bytes.len() > SINGLE_FILE_MAX {
                return Err(Error::protocol("attachment exceeds the single-message cap"));
            }
            let room_id = take_optional_room(data, &mut pos);
            at_end(data, pos)?;
            Ok(AppPayload::File {
                ts,
                name,
                bytes,
                room_id,
            })
        }
        APP_AVATAR => {
            let png = take(&mut pos)?.to_vec();
            if png.len() > MAX_AVATAR_BYTES {
                return Err(Error::protocol("avatar is too large"));
            }
            let signature = take(&mut pos)?.to_vec();
            at_end(data, pos)?;
            Ok(AppPayload::Avatar { ts, png, signature })
        }
        APP_DISPLAY_NAME => {
            let raw = take(&mut pos)?;
            if raw.len() > MAX_DISPLAY_NAME_BYTES {
                return Err(Error::protocol("display name is too long"));
            }
            let name = String::from_utf8(raw.to_vec())
                .map_err(|_| Error::protocol("display name is not utf-8"))?;
            let signature = take(&mut pos)?.to_vec();
            at_end(data, pos)?;
            Ok(AppPayload::DisplayName { ts, name, signature })
        }
        APP_TRANSFER_MANIFEST => {
            if pos + 16 > data.len() {
                return Err(Error::protocol("truncated transfer manifest"));
            }
            let id = crate::transfer::TransferId::from_bytes(&data[pos..pos + 16])?;
            pos += 16;
            let name = String::from_utf8(take(&mut pos)?.to_vec())
                .map_err(|_| Error::protocol("manifest name is not utf-8"))?;
            let mime = String::from_utf8(take(&mut pos)?.to_vec())
                .map_err(|_| Error::protocol("manifest mime is not utf-8"))?;
            if pos + 8 + 4 + 4 + 32 + 4 > data.len() {
                return Err(Error::protocol("truncated transfer manifest"));
            }
            let total_len = u64::from_be_bytes(data[pos..pos + 8].try_into().unwrap());
            pos += 8;
            let chunk_size = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
            pos += 4;
            let chunk_count = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
            pos += 4;
            let mut sha256 = [0u8; 32];
            sha256.copy_from_slice(&data[pos..pos + 32]);
            pos += 32;
            let flags = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
            pos += 4;
            let room_id = take_optional_room(data, &mut pos);
            // Protocol 2: the pieces' key travels with the manifest.
            let key: [u8; 16] = data
                .get(pos..pos + 16)
                .and_then(|k| k.try_into().ok())
                .ok_or_else(|| Error::protocol("transfer manifest has no key"))?;
            at_end(data, pos + 16)?;
            let man = crate::transfer::Manifest {
                id,
                name,
                mime,
                total_len,
                chunk_size,
                chunk_count,
                sha256,
                flags,
                room_id,
                key,
            };
            crate::transfer::manifest_consistent(&man)?;
            Ok(AppPayload::Manifest(man))
        }
        APP_TRANSFER_CHUNK => {
            if pos + 16 + 4 > data.len() {
                return Err(Error::protocol("truncated transfer chunk"));
            }
            let id = crate::transfer::TransferId::from_bytes(&data[pos..pos + 16])?;
            pos += 16;
            let index = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
            pos += 4;
            let ciphertext = take(&mut pos)?.to_vec();
            at_end(data, pos)?;
            Ok(AppPayload::Chunk {
                id,
                index,
                ciphertext,
            })
        }
        APP_TRANSFER_CONTROL => {
            if pos + 16 + 1 + 4 > data.len() {
                return Err(Error::protocol("truncated transfer control"));
            }
            let id = crate::transfer::TransferId::from_bytes(&data[pos..pos + 16])?;
            pos += 16;
            let kind = crate::transfer::ControlKind::from_u8(data[pos])?;
            pos += 1;
            let index = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
            at_end(data, pos + 4)?;
            Ok(AppPayload::TransferControl(
                crate::transfer::TransferControl { id, kind, index },
            ))
        }
        APP_LINK_PREVIEW => {
            let url = String::from_utf8(take(&mut pos)?.to_vec())
                .map_err(|_| Error::protocol("preview url is not utf-8"))?;
            // Only a link the app would make clickable, with a short, clean title.
            let url = crate::links::normalize_url(&url).ok_or_else(|| Error::protocol("preview url is not a web link"))?;
            let title = take(&mut pos)?;
            let description = take(&mut pos)?;
            if title.len() > MAX_PREVIEW_TITLE_BYTES || description.len() > MAX_PREVIEW_DESCRIPTION_BYTES {
                return Err(Error::protocol("preview text is too long"));
            }
            let title = crate::links::sanitize_text(
                std::str::from_utf8(title).map_err(|_| Error::protocol("preview title is not utf-8"))?,
                MAX_PREVIEW_TITLE_BYTES,
            );
            let description = crate::links::sanitize_text(
                std::str::from_utf8(description).map_err(|_| Error::protocol("preview description is not utf-8"))?,
                MAX_PREVIEW_DESCRIPTION_BYTES,
            );
            let room_id = take_optional_room(data, &mut pos);
            at_end(data, pos)?;
            Ok(AppPayload::LinkPreview {
                ts,
                preview: crate::links::LinkPreview {
                    url,
                    title,
                    description,
                },
                room_id,
            })
        }
        APP_HOST_POLICY => {
            let text = String::from_utf8(take(&mut pos)?.to_vec())
                .map_err(|_| Error::protocol("host policy is not utf-8"))?;
            Ok(AppPayload::HostPolicy { ts, text })
        }
        APP_GAME_INDEX => {
            let text = String::from_utf8(take(&mut pos)?.to_vec())
                .map_err(|_| Error::protocol("game index is not utf-8"))?;
            Ok(AppPayload::GameIndex { ts, text })
        }
        APP_ROOM_STATE => {
            if pos + 4 > data.len() {
                return Err(Error::protocol("truncated node state"));
            }
            let n_raw = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
            pos += 4;
            // id + name length + kind + max + builtin, with an empty name.
            let n = cap_count(n_raw, data.len().saturating_sub(pos), 14, 4096)?;
            let mut rooms = Vec::with_capacity(n);
            for _ in 0..n {
                rooms.push(decode_space_room(data, &mut pos)?);
            }
            if pos + 4 > data.len() {
                return Err(Error::protocol("truncated node occupancy"));
            }
            let m_raw = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
            pos += 4;
            let m = cap_count(m_raw, data.len().saturating_sub(pos), 8, 4096)?;
            let mut occupancy = Vec::with_capacity(m);
            for _ in 0..m {
                if pos + 8 > data.len() {
                    return Err(Error::protocol("truncated node occupancy entry"));
                }
                let leaf = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
                pos += 4;
                let room = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
                pos += 4;
                occupancy.push((leaf, room));
            }
            if pos + 4 <= data.len() {
                let k_raw = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
                pos += 4;
                let k = cap_count(k_raw, data.len().saturating_sub(pos), 4, 4096)?;
                let mut private = Vec::with_capacity(k);
                for _ in 0..k {
                    if pos + 4 > data.len() {
                        return Err(Error::protocol("truncated private node list"));
                    }
                    private.push(u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()));
                    pos += 4;
                }
                // Sorted once: up to 4096 rooms against 4096 ids stays cheap.
                private.sort_unstable();
                for r in &mut rooms {
                    r.private = private.binary_search(&r.id).is_ok();
                }
            }
            if pos + 4 <= data.len() {
                let k_raw = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
                pos += 4;
                let k = cap_count(k_raw, data.len().saturating_sub(pos), 4, 4096)?;
                let mut history = Vec::with_capacity(k);
                for _ in 0..k {
                    history.push(u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()));
                    pos += 4;
                }
                // Sorted once: up to 4096 rooms against 4096 ids stays cheap.
                history.sort_unstable();
                for r in &mut rooms {
                    r.history = history.binary_search(&r.id).is_ok();
                }
            }
            if pos + 4 <= data.len() {
                let k_raw = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
                pos += 4;
                let k = cap_count(k_raw, data.len().saturating_sub(pos), 8, 4096)?;
                for _ in 0..k {
                    let id = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
                    let secs = u32::from_be_bytes(data[pos + 4..pos + 8].try_into().unwrap());
                    pos += 8;
                    if let Some(r) = rooms.iter_mut().find(|r| r.id == id) {
                        r.slow_secs = secs.min(crate::rooms::MAX_SLOW_SECS);
                    }
                }
            }
            Ok(AppPayload::RoomState(RoomState { rooms, occupancy }))
        }
        APP_ROSTER => Ok(AppPayload::Roster(crate::members::RosterUpdate::decode_body(&data[pos..])?)),
        APP_ROOM_SEATS => Ok(AppPayload::RoomSeats(crate::rooms::decode_seats(&data[pos..])?)),
        APP_ROLE_CHANGES => Ok(AppPayload::RoleChanges(crate::roles::decode_role_changes(&data[pos..])?)),
        APP_WATCH => {
            let all = *data.get(pos).ok_or_else(|| Error::protocol("truncated watch"))? != 0;
            pos += 1;
            let n_raw = take_u32(data, &mut pos)?;
            let n = cap_count(n_raw, data.len().saturating_sub(pos), 4, MAX_WATCHED)?;
            let mut rooms = Vec::with_capacity(n);
            for _ in 0..n {
                rooms.push(take_u32(data, &mut pos)?);
            }
            Ok(AppPayload::Watch { all, rooms })
        }
        APP_UNREAD => {
            let n_raw = take_u32(data, &mut pos)?;
            let n = cap_count(n_raw, data.len().saturating_sub(pos), 9, 4096)?;
            let mut out = Vec::with_capacity(n);
            for _ in 0..n {
                let room = take_u32(data, &mut pos)?;
                let count = take_u32(data, &mut pos)?;
                let mention = *data.get(pos).ok_or_else(|| Error::protocol("truncated unread"))? != 0;
                pos += 1;
                out.push(Unread { room, count, mention });
            }
            Ok(AppPayload::Unread(out))
        }
        APP_HOME_GET => Ok(AppPayload::HomeGet { have: take_u64(data, &mut pos)? }),
        APP_HOME_CHANGED => Ok(AppPayload::HomeChanged { version: take_u64(data, &mut pos)? }),
        APP_HOME_DATA_GET => Ok(AppPayload::HomeDataGet { block: take_u64(data, &mut pos)? }),
        APP_BOTS_GET => Ok(AppPayload::BotsGet),
        APP_ROSTER_GET => {
            let n_raw = take_u32(data, &mut pos)?;
            let n = cap_count(n_raw, data.len().saturating_sub(pos), 4, crate::members::MAX_ROSTER_ASK)?;
            let mut ids = Vec::with_capacity(n);
            for _ in 0..n {
                ids.push(take_u32(data, &mut pos)?);
            }
            Ok(AppPayload::RosterGet { ids })
        }
        APP_ROSTER_PAGE => {
            let after = take_u32(data, &mut pos)?;
            let limit = data.get(pos..pos + 2).map(|b| u16::from_be_bytes([b[0], b[1]])).ok_or_else(|| Error::protocol("truncated roster page"))?;
            let online = *data.get(pos + 2).ok_or_else(|| Error::protocol("truncated roster page"))? != 0;
            Ok(AppPayload::RosterPage { after, limit, online })
        }
        APP_ROSTER_PAGE_RESULT => {
            let next = take_u32(data, &mut pos)?;
            let total = take_u32(data, &mut pos)?;
            let n_raw = take_u32(data, &mut pos)?;
            let n = cap_count(n_raw, data.len().saturating_sub(pos), 4, crate::members::MAX_ROSTER_PAGE)?;
            let mut online = Vec::with_capacity(n);
            for _ in 0..n {
                online.push(take_u32(data, &mut pos)?);
            }
            let members = crate::members::RosterUpdate::decode_body(take_bytes(data, &mut pos)?)?;
            if members.entries.len() > crate::members::MAX_ROSTER_PAGE {
                return Err(Error::protocol("a member page is too long"));
            }
            Ok(AppPayload::RosterPageResult { members, online, next, total })
        }
        APP_BOTS => {
            let n_raw = take_u32(data, &mut pos)?;
            let n = cap_count(n_raw, data.len().saturating_sub(pos), 24, MAX_HOST_BOTS)?;
            let mut bots = Vec::with_capacity(n);
            for _ in 0..n {
                let id = take_u32(data, &mut pos)?;
                let scopes = take_u32(data, &mut pos)?;
                let role = take_u32(data, &mut pos)?;
                let config = take_text(data, &mut pos, MAX_BOT_TEXT)?;
                let script = take_text(data, &mut pos, MAX_BOT_TEXT)?;
                let summaries = take_text(data, &mut pos, MAX_BOT_TEXT)?;
                let summaries = summaries.lines().map(str::to_string).collect();
                bots.push(HostBotEntry { id, scopes, role, config, script, summaries });
            }
            Ok(AppPayload::Bots(bots))
        }
        APP_BOT_PUT => {
            let id = take_u32(data, &mut pos)?;
            let scopes = take_u32(data, &mut pos)?;
            let role = take_u32(data, &mut pos)?;
            let config = take_text(data, &mut pos, MAX_BOT_TEXT)?;
            let script = take_text(data, &mut pos, MAX_BOT_TEXT)?;
            Ok(AppPayload::BotPut { id, scopes, role, config, script })
        }
        APP_BOT_REMOVE => Ok(AppPayload::BotRemove { id: take_u32(data, &mut pos)? }),
        APP_BOT_ENABLE => {
            let id = take_u32(data, &mut pos)?;
            let on = *data.get(pos).ok_or_else(|| Error::protocol("truncated bot switch"))? != 0;
            Ok(AppPayload::BotEnable { id, on })
        }
        APP_BOT_RESULT => {
            let ok = *data.get(pos).ok_or_else(|| Error::protocol("truncated bot result"))? != 0;
            pos += 1;
            let id = take_u32(data, &mut pos)?;
            let message = take_text(data, &mut pos, 4096)?;
            Ok(AppPayload::BotResult { ok, id, message })
        }
        APP_HOME_DATA_CHANGED => {
            let block = take_u64(data, &mut pos)?;
            Ok(AppPayload::HomeDataChanged { block, version: take_u64(data, &mut pos)? })
        }
        APP_HOME_DATA | APP_HOME_ACT | APP_HOME_ACT_REFUSED => {
            let block = take_u64(data, &mut pos)?;
            let raw = take_bytes(data, &mut pos)?;
            if raw.len() > crate::home::MAX_HOME_BYTES {
                return Err(Error::protocol("Home data is too big"));
            }
            let text = String::from_utf8(raw.to_vec()).map_err(|_| Error::protocol("Home data is not utf-8"))?;
            Ok(match typ {
                APP_HOME_DATA => AppPayload::HomeData { block, text },
                APP_HOME_ACT => AppPayload::HomeAct { block, text },
                _ => AppPayload::HomeActRefused { block, reason: text },
            })
        }
        APP_HOME | APP_HOME_EDIT | APP_HOME_REJECTED => {
            let n = take_u64(data, &mut pos)?;
            let raw = take_bytes(data, &mut pos)?;
            if raw.len() > crate::home::MAX_HOME_BYTES {
                return Err(Error::protocol("Home is too big"));
            }
            let text = String::from_utf8(raw.to_vec()).map_err(|_| Error::protocol("Home is not utf-8"))?;
            Ok(match typ {
                APP_HOME => AppPayload::Home { version: n, text },
                APP_HOME_EDIT => AppPayload::HomeEdit { base: n, ops: text },
                _ => AppPayload::HomeRejected { version: n, reason: text },
            })
        }
        APP_HISTORY_GET => {
            let room = take_u32(data, &mut pos)?;
            let before = take_u64(data, &mut pos)?;
            let limit = data.get(pos..pos + 2).map(|b| u16::from_be_bytes([b[0], b[1]])).ok_or_else(|| Error::protocol("truncated history request"))?;
            Ok(AppPayload::HistoryGet { room, before, limit })
        }
        APP_HISTORY => {
            let room = take_u32(data, &mut pos)?;
            let more = *data.get(pos).ok_or_else(|| Error::protocol("truncated history"))? != 0;
            pos += 1;
            let n_raw = take_u32(data, &mut pos)?;
            // seq + author + time + length
            let n = cap_count(n_raw, data.len().saturating_sub(pos), 24, MAX_HISTORY_ITEMS)?;
            let mut items = Vec::with_capacity(n);
            for _ in 0..n {
                let seq = take_u64(data, &mut pos)?;
                let author = take_u32(data, &mut pos)?;
                let at = take_u64(data, &mut pos)?;
                let payload = take_bytes(data, &mut pos)?.to_vec();
                items.push(HistoryItem { seq, author, at, payload });
            }
            Ok(AppPayload::History { room, items, more })
        }
        APP_ROLE_STATE => {
            let state = crate::roles::RoleState::decode_body(&data[pos..])?;
            Ok(AppPayload::RoleState(Box::new(state)))
        }
        APP_MOD_OP => {
            let op = crate::roles::ModOp::decode_body(&data[pos..])?;
            Ok(AppPayload::ModOp(op))
        }
        APP_ROOM_JOIN => {
            if pos + 4 > data.len() {
                return Err(Error::protocol("truncated node join"));
            }
            let room_id = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
            at_end(data, pos + 4)?;
            Ok(AppPayload::RoomJoin { room_id })
        }
        APP_ROOM_OP => {
            if pos >= data.len() {
                return Err(Error::protocol("truncated node op"));
            }
            let tag = data[pos];
            pos += 1;
            let op = match tag {
                1 => {
                    let name = String::from_utf8(take(&mut pos)?.to_vec())
                        .map_err(|_| Error::protocol("node name is not utf-8"))?;
                    if pos + 1 + 4 > data.len() {
                        return Err(Error::protocol("truncated node create"));
                    }
                    let kind = RoomKind::from_u8(data[pos])?;
                    pos += 1;
                    let max_users = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
                    RoomOp::Create {
                        name,
                        kind,
                        max_users,
                    }
                }
                2 => {
                    if pos + 4 > data.len() {
                        return Err(Error::protocol("truncated node rename"));
                    }
                    let id = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
                    pos += 4;
                    let name = String::from_utf8(take(&mut pos)?.to_vec())
                        .map_err(|_| Error::protocol("node name is not utf-8"))?;
                    RoomOp::Rename { id, name }
                }
                3 => {
                    if pos + 4 > data.len() {
                        return Err(Error::protocol("truncated node delete"));
                    }
                    let id = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
                    RoomOp::Delete { id }
                }
                4 => {
                    if pos + 4 > data.len() {
                        return Err(Error::protocol("truncated node reorder"));
                    }
                    let n_raw = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
                    pos += 4;
                    let n = cap_count(n_raw, data.len().saturating_sub(pos), 4, 4096)?;
                    let mut ids = Vec::with_capacity(n);
                    for _ in 0..n {
                        if pos + 4 > data.len() {
                            return Err(Error::protocol("truncated node reorder id"));
                        }
                        ids.push(u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()));
                        pos += 4;
                    }
                    RoomOp::Reorder { ids }
                }
                5 => {
                    if pos + 8 > data.len() {
                        return Err(Error::protocol("truncated node limit"));
                    }
                    let id = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
                    pos += 4;
                    let max_users = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
                    RoomOp::SetLimit { id, max_users }
                }
                6 => {
                    if pos + 4 + 1 > data.len() {
                        return Err(Error::protocol("truncated node private flag"));
                    }
                    let id = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
                    pos += 4;
                    let private = data[pos] != 0;
                    RoomOp::SetPrivate { id, private }
                }
                7 => {
                    if pos + 4 + 1 > data.len() {
                        return Err(Error::protocol("truncated node history flag"));
                    }
                    let id = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
                    pos += 4;
                    RoomOp::SetHistory { id, on: data[pos] != 0 }
                }
                8 => {
                    if pos + 8 > data.len() {
                        return Err(Error::protocol("truncated slow mode"));
                    }
                    let id = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
                    let secs = u32::from_be_bytes(data[pos + 4..pos + 8].try_into().unwrap());
                    RoomOp::SetSlowMode { id, secs }
                }
                _ => return Err(Error::protocol("unknown node operation")),
            };
            Ok(AppPayload::RoomOp(op))
        }
        APP_BOT => {
            let body = &data[pos..];
            Ok(AppPayload::Bot(crate::bots::decode_bot_body(body)?))
        }
        APP_STICKER => {
            let room_id = take_u32(data, &mut pos)?;
            let body = take(&mut pos)?;
            if body.len() > crate::art::MAX_STICKER_SOURCE_BYTES {
                return Err(Error::protocol("sticker is too large"));
            }
            let source = String::from_utf8(body.to_vec())
                .map_err(|_| Error::protocol("sticker is not utf-8"))?;
            at_end(data, pos)?;
            Ok(AppPayload::Sticker {
                ts,
                room_id: if room_id == 0 { GENERAL_TEXT_ROOM_ID } else { room_id },
                source,
            })
        }
        APP_SCREEN => Ok(AppPayload::Screen(crate::screen::ScreenOp::decode(&data[13..])?)),
        APP_VOICE_KEY => {
            let mut at = 13;
            let body = take_bytes(data, &mut at)?.to_vec();
            let signature = take_bytes(data, &mut at)?.to_vec();
            let msg = crate::voice_keys::VoiceKeyMsg::decode(&body)?;
            Ok(AppPayload::VoiceKey { msg, body, signature })
        }
        APP_BOX_KEY => {
            let key = crate::members::SignedBoxKey::decode(data, &mut pos)?;
            at_end(data, pos)?;
            Ok(AppPayload::BoxKey(key))
        }
        APP_SEALED => Ok(AppPayload::Sealed(Box::new(crate::sealed::Envelope::decode(data)?))),
        APP_ROOM_KEY => Ok(AppPayload::RoomKey(Box::new(crate::room_keys::RoomKeyMsg::decode(&data[pos..])?))),
        APP_KEYS_GET => {
            let since = take_u64(data, &mut pos)?;
            at_end(data, pos)?;
            Ok(AppPayload::KeysGet { since })
        }
        APP_KEY_ASK | APP_CHAIN_GET => {
            let room = take_u32(data, &mut pos)?;
            let key_id: crate::sealed::KeyId = data.get(pos..pos + 16).and_then(|k| k.try_into().ok()).ok_or_else(|| Error::protocol("truncated key ask"))?;
            at_end(data, pos + 16)?;
            Ok(if typ == APP_KEY_ASK { AppPayload::KeyAsk { room, key_id } } else { AppPayload::ChainGet { room, from: key_id } })
        }
        APP_KEY_NEEDED => {
            let room = take_u32(data, &mut pos)?;
            let n = cap_count(take_u32(data, &mut pos)?, data.len().saturating_sub(pos), 4, crate::room_keys::MAX_COPIES)?;
            let members = (0..n).map(|_| take_u32(data, &mut pos)).collect::<Result<Vec<_>>>()?;
            at_end(data, pos)?;
            Ok(AppPayload::KeyNeeded { room, members })
        }
        APP_CHAIN => {
            let room = take_u32(data, &mut pos)?;
            // A header is at least 84 bytes, behind its length.
            let n = cap_count(take_u32(data, &mut pos)?, data.len().saturating_sub(pos), 88, MAX_CHAIN)?;
            let headers = (0..n).map(|_| crate::room_keys::RoomKeyHeader::decode(take_bytes(data, &mut pos)?)).collect::<Result<Vec<_>>>()?;
            at_end(data, pos)?;
            Ok(AppPayload::Chain { room, headers })
        }
        APP_READERS_GET => {
            let room = take_u32(data, &mut pos)?;
            let after = take_u32(data, &mut pos)?;
            let limit = data.get(pos..pos + 2).map(|b| u16::from_be_bytes([b[0], b[1]])).ok_or_else(|| Error::protocol("truncated readers request"))?;
            at_end(data, pos + 2)?;
            Ok(AppPayload::ReadersGet { room, after, limit })
        }
        APP_READERS => {
            let room = take_u32(data, &mut pos)?;
            let version = take_u64(data, &mut pos)?;
            let next = take_u32(data, &mut pos)?;
            let members = crate::members::RosterUpdate::decode_body(take_bytes(data, &mut pos)?)?;
            at_end(data, pos)?;
            if members.entries.len() > MAX_READERS_PAGE {
                return Err(Error::protocol("a readers page is too long"));
            }
            Ok(AppPayload::Readers { room, version, members, next })
        }
        APP_READERS_CHANGED => {
            let room = take_u32(data, &mut pos)?;
            let version = take_u64(data, &mut pos)?;
            let added = crate::members::RosterUpdate::decode_body(take_bytes(data, &mut pos)?)?;
            let n = cap_count(take_u32(data, &mut pos)?, data.len().saturating_sub(pos), 4, crate::members::MAX_ROSTER_ENTRIES)?;
            let removed = (0..n).map(|_| take_u32(data, &mut pos)).collect::<Result<Vec<_>>>()?;
            at_end(data, pos)?;
            Ok(AppPayload::ReadersChanged { room, version, added, removed })
        }
        typ => Ok(AppPayload::Unknown { typ, ts }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sign_in_answer_says_whether_the_host_tags_udp() {
        for tags in [true, false] {
            let raw = Control::AuthOk2 { space_id: vec![1, 2], your_id: 9, udp_tags: tags }.encode();
            let Ok(Control::AuthOk2 { your_id: 9, udp_tags, .. }) = Control::decode(&raw) else { panic!() };
            assert_eq!(udp_tags, tags);
        }
        // An older host sends no flags byte; the trailing byte is all a newer one adds.
        let new = Control::AuthOk2 { space_id: vec![1, 2], your_id: 9, udp_tags: true }.encode();
        let old = Control::AuthOk2 { space_id: vec![1, 2], your_id: 9, udp_tags: false }.encode();
        assert_eq!(&new[..new.len() - 1], &old[..]);
    }

    #[test]
    fn udp_tags_are_hmac_and_open_only_with_the_session_key() {
        // RFC 4231 test case 2.
        let d = hmac_sha256(b"Jefe", &[b"what do ya ", b"want for nothing?"]);
        let want = "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843";
        assert_eq!(d.iter().map(|b| format!("{b:02x}")).collect::<String>(), want);

        let bind = [7u8; 32];
        let key = udp_mac_key(&bind);
        assert_ne!(key, bind, "the bind key itself must not tag");
        assert_ne!(key, [0u8; 32]);
        let dgram = b"FSK1 some voice datagram".to_vec();
        let mut tagged = dgram.clone();
        tagged.extend_from_slice(&udp_mac(&key, &dgram));
        assert_eq!(udp_mac_open(&key, &tagged), Some(&dgram[..]));
        // Another session's key, a changed byte, no tag, or a short datagram: refused.
        assert_eq!(udp_mac_open(&udp_mac_key(&[8u8; 32]), &tagged), None);
        let mut bad = tagged.clone();
        bad[2] ^= 1;
        assert_eq!(udp_mac_open(&key, &bad), None);
        assert_eq!(udp_mac_open(&key, &dgram), None);
        assert_eq!(udp_mac_open(&key, &tagged[..10]), None);
    }

    #[test]
    fn a_voice_bind_cannot_be_copied_or_made_without_the_session_key() {
        let key = [3u8; 32];
        let now = 1_700_000_000_000u64;
        let tag = udp_bind_token(&key, 4, now);
        assert!(udp_bind_ok(&key, 4, now, &tag, None, now));
        // The same datagram again, from anywhere: not newer than the last.
        assert!(!udp_bind_ok(&key, 4, now, &tag, Some(now), now), "a copied bind was taken");
        // Without the key, or for another member, or far from the clock.
        assert!(!udp_bind_ok(&[0u8; 32], 4, now, &tag, None, now));
        assert!(!udp_bind_ok(&key, 5, now, &tag, None, now));
        let old = now - UDP_BIND_CLOCK_SLACK_MS - 1;
        assert!(!udp_bind_ok(&key, 4, old, &udp_bind_token(&key, 4, old), None, now), "a stale bind was taken");
        // A newer one is.
        let next = now + 1;
        assert!(udp_bind_ok(&key, 4, next, &udp_bind_token(&key, 4, next), Some(now), now));
    }

    #[test]
    fn a_device_says_its_protocol_and_an_old_one_reads_as_two() {
        let req = Control::Auth2 { device_public_key: vec![1; 32], signature: vec![2; 64], protocol: PROTOCOL };
        assert!(matches!(Control::decode(&req.encode()).unwrap(), Control::Auth2 { protocol: 3, .. }));
        let mut old = req.encode();
        old.pop();
        assert!(matches!(Control::decode(&old).unwrap(), Control::Auth2 { protocol: 2, .. }));
        let join = Control::JoinRequest2 { invite_raw: vec![1], device_public_key: vec![2], pseudonym: "a".into(), bot: false, signature: vec![3], protocol: PROTOCOL };
        assert!(matches!(Control::decode(&join.encode()).unwrap(), Control::JoinRequest2 { protocol: 3, .. }));
        let mut old = join.encode();
        old.pop();
        assert!(matches!(Control::decode(&old).unwrap(), Control::JoinRequest2 { protocol: 2, .. }));
    }

    #[test]
    fn protocol_3_messages_round_trip_and_hostile_counts_are_refused() {
        let k = [7u8; 16];
        assert_eq!(decode_app_payload(&encode_app_keys_get(9)).unwrap(), AppPayload::KeysGet { since: 9 });
        assert_eq!(decode_app_payload(&encode_app_key_ask(3, &k)).unwrap(), AppPayload::KeyAsk { room: 3, key_id: k });
        assert_eq!(decode_app_payload(&encode_app_chain_get(3, &k)).unwrap(), AppPayload::ChainGet { room: 3, from: k });
        assert_eq!(decode_app_payload(&encode_app_key_needed(3, &[4, 5])).unwrap(), AppPayload::KeyNeeded { room: 3, members: vec![4, 5] });
        assert_eq!(decode_app_payload(&encode_app_readers_get(3, 10, 500)).unwrap(), AppPayload::ReadersGet { room: 3, after: 10, limit: 500 });
        let page = crate::members::RosterUpdate::default();
        assert_eq!(decode_app_payload(&encode_app_readers(3, 2, &page, 0)).unwrap(), AppPayload::Readers { room: 3, version: 2, members: page.clone(), next: 0 });
        assert_eq!(
            decode_app_payload(&encode_app_readers_changed(3, 4, &page, &[9])).unwrap(),
            AppPayload::ReadersChanged { room: 3, version: 4, added: page, removed: vec![9] }
        );
        let h = crate::room_keys::RoomKeyHeader { room: 3, key_id: k, kind: 1, parent: [0; 16], created: 5, reason: 1, recipients_count: 1, recipients_hash: [1; 32], link: Vec::new() };
        assert_eq!(decode_app_payload(&encode_app_chain(3, std::slice::from_ref(&h))).unwrap(), AppPayload::Chain { room: 3, headers: vec![h] });
        // A count far past what the message holds is refused before anything is set aside.
        let mut big = encode_app_key_needed(3, &[4]);
        big[17..21].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(decode_app_payload(&big).is_err());
        let mut tail = encode_app_keys_get(1);
        tail.push(0);
        assert!(decode_app_payload(&tail).is_err(), "trailing bytes were read");
    }

    #[test]
    fn plaintext_is_believed_only_with_the_senders_signature() {
        let id = crate::identity::DeviceIdentity::generate_bot("b").unwrap();
        let body = encode_app_text_in("hi", 3);
        let signed = sign_plain(body.clone(), b"hub", 7, |p| id.sign(p)).unwrap();
        assert_eq!(plain_signed_by(b"hub", 7, &signed, id.public_key()), Some(body.as_slice()));
        assert!(plain_signed_by(b"hub", 8, &signed, id.public_key()).is_none(), "re-attributed");
        assert!(plain_signed_by(b"hub2", 7, &signed, id.public_key()).is_none(), "another hub");
        assert!(plain_signed_by(b"hub", 7, &body, id.public_key()).is_none(), "unsigned");
        let mut bad = signed.clone();
        bad[15] ^= 1;
        assert!(plain_signed_by(b"hub", 7, &bad, id.public_key()).is_none(), "changed");
    }

    #[test]
    fn control_roundtrip() {
        let mut nonce = [0u8; 32];
        nonce[1] = 7;
        let hello = Control::Hello {
            protocol: crate::protocol::PROTOCOL,
            nonce,
            host_public_key: vec![1, 2, 3],
            node: NodeKind::Speak,
            box_public: vec![4; 32],
            signature: vec![5; 64],
        };
        let back = Control::decode(&hello.encode()).unwrap();
        match back {
            Control::Hello { nonce: n, host_public_key, node, box_public, signature, .. } => {
                assert_eq!(n[1], 7);
                assert_eq!(host_public_key, vec![1, 2, 3]);
                assert_eq!(node, NodeKind::Speak);
                assert_eq!(box_public, vec![4; 32]);
                assert_eq!(signature, vec![5; 64]);
            }
            _ => panic!("wrong variant"),
        }
        // A step-1 Hello (no node byte, nothing after) still decodes, as an
        // unsigned Combined greeting.
        let mut old = vec![PROTO_VERSION, HELLO];
        old.extend_from_slice(&nonce);
        put_bytes(&mut old, &[1, 2, 3]);
        match Control::decode(&old).unwrap() {
            Control::Hello { node, signature, .. } => {
                assert_eq!(node, NodeKind::Combined);
                assert!(signature.is_empty());
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn a_greeting_counts_only_when_the_expected_host_signed_it() {
        let host = crate::identity::DeviceIdentity::generate(true, "h").unwrap();
        let other = crate::identity::DeviceIdentity::generate(true, "o").unwrap();
        let boxk = crate::seal::BoxKey::generate().unwrap();
        let nonce = [9u8; 32];
        let make = |signer: &crate::identity::DeviceIdentity, node: NodeKind| {
            let payload = hello_sign_payload(&nonce, host.public_key(), node, &boxk.public);
            Control::Hello {
                protocol: crate::protocol::PROTOCOL,
                nonce,
                host_public_key: host.public_key().to_vec(),
                node,
                box_public: boxk.public.clone(),
                signature: signer.sign(&payload).unwrap(),
            }
        };
        let good = make(&host, NodeKind::Combined);
        let (n, node, key) = check_hello(&good, host.public_key()).unwrap();
        assert_eq!((n, node, key), (nonce, NodeKind::Combined, boxk.public.clone()));
        // Someone else's key, or the right key claimed but signed by another.
        assert!(check_hello(&good, other.public_key()).is_err());
        assert!(check_hello(&make(&other, NodeKind::Combined), host.public_key()).is_err());
        // A changed field breaks the signature.
        let Control::Hello { signature, .. } = make(&host, NodeKind::Speak) else { unreachable!() };
        let mixed = Control::Hello {
            protocol: crate::protocol::PROTOCOL,
            nonce,
            host_public_key: host.public_key().to_vec(),
            node: NodeKind::Combined,
            box_public: boxk.public.clone(),
            signature,
        };
        assert!(check_hello(&mixed, host.public_key()).is_err());
        // An unsigned greeting is refused.
        let bare = Control::Hello {
            protocol: crate::protocol::PROTOCOL,
            nonce,
            host_public_key: host.public_key().to_vec(),
            node: NodeKind::Combined,
            box_public: Vec::new(),
            signature: Vec::new(),
        };
        assert!(check_hello(&bare, host.public_key()).is_err());

        // The invite opens with the greeting's key on that connection only.
        let sealed = seal_invite(b"invite", &boxk.public, &nonce).unwrap();
        assert!(!sealed.windows(6).any(|w| w == b"invite"), "the invite is readable on the wire");
        assert_eq!(open_invite(&sealed, Some(&boxk), &nonce).unwrap(), b"invite");
        assert!(open_invite(&sealed, Some(&boxk), &[1u8; 32]).is_err());
        let wrong = crate::seal::BoxKey::generate().unwrap();
        assert!(open_invite(&sealed, Some(&wrong), &nonce).is_err());
        // A device older than sealing still sends it as it is.
        assert!(open_invite(b"plain", Some(&boxk), &nonce).is_err(), "a bare invite is refused");
    }

    #[test]
    fn chat_text_roundtrip() {
        let bytes = encode_chat_text("hello");
        let (_ts, text) = decode_chat_text(&bytes).unwrap();
        assert_eq!(text, "hello");
    }

    /// A file sent whole, built by hand so its size is not checked on the way out.
    fn raw_file(len: usize) -> Vec<u8> {
        let mut p = Vec::new();
        put_app_header(&mut p, APP_FILE);
        put_app_bytes(&mut p, b"big.png");
        put_app_bytes(&mut p, &vec![0u8; len]);
        p.extend_from_slice(&1u32.to_be_bytes());
        p
    }

    #[test]
    fn a_large_file_sent_whole_does_not_decode() {
        assert!(decode_app_payload(&raw_file(7 * 1024 * 1024)).is_err(), "a 7 MiB file in one message was taken");
        assert!(decode_app_payload(&raw_file(SINGLE_FILE_MAX)).is_ok());
        const { assert!(SINGLE_FILE_MAX <= 256 * 1024) };
    }

    #[test]
    fn bytes_after_a_payload_are_refused() {
        let preview = crate::links::LinkPreview { url: "https://example.org/".into(), title: "t".into(), description: String::new() };
        let sticker = encode_app_sticker(STICKER, 1).unwrap();
        for good in [
            encode_app_text_in("hi", 1),
            encode_app_file("a.txt", b"x").unwrap(),
            sign_profile(encode_app_display_name("Joe").unwrap(), b"s", 1, |_| Ok(vec![1; 64])).unwrap(),
            encode_app_link_preview_in(&preview, 1).unwrap(),
            sticker,
        ] {
            assert!(decode_app_payload(&good).is_ok());
            let mut padded = good.clone();
            padded.extend_from_slice(&[0u8; 4096]);
            assert!(decode_app_payload(&padded).is_err(), "padding rode along on type {}", good[4]);
        }
        let mut avatar = Vec::new();
        put_app_header(&mut avatar, APP_AVATAR);
        put_app_bytes(&mut avatar, &vec![0u8; MAX_AVATAR_BYTES + 1]);
        assert!(decode_app_payload(&avatar).is_err(), "an oversized avatar decoded");
    }

    #[test]
    fn link_previews_are_short_and_point_at_a_real_link() {
        let mut long = crate::links::LinkPreview { url: "https://example.org/".into(), title: "x".repeat(201), description: String::new() };
        assert!(decode_app_payload(&encode_app_link_preview_in(&long, 1).unwrap()).is_err());
        long.title = "ok".into();
        long.description = "y".repeat(401);
        assert!(decode_app_payload(&encode_app_link_preview_in(&long, 1).unwrap()).is_err());
        long.description.clear();
        long.url = "https://accounts.google.com@evil.example/".into();
        assert!(decode_app_payload(&encode_app_link_preview_in(&long, 1).unwrap()).is_err());
        long.url = "https://example.org/".into();
        long.title = "a\u{202E}b".into();
        match decode_app_payload(&encode_app_link_preview_in(&long, 1).unwrap()).unwrap() {
            AppPayload::LinkPreview { preview, .. } => assert_eq!(preview.title, "ab"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn file_and_name_payload_roundtrip() {
        let f = encode_app_file("notes.txt", b"hello file").unwrap();
        match decode_app_payload(&f).unwrap() {
            AppPayload::File { name, bytes, .. } => {
                assert_eq!(name, "notes.txt");
                assert_eq!(bytes, b"hello file");
            }
            other => panic!("{other:?}"),
        }
        assert!(encode_app_file("../x", b"a").is_err());
        assert!(encode_app_file("x", &vec![0u8; SINGLE_FILE_MAX + 1]).is_err());
        let small = encode_app_file("x", b"hi").unwrap();
        match decode_app_payload(&small).unwrap() {
            AppPayload::File { bytes, .. } => assert_eq!(bytes, b"hi"),
            _ => panic!("expected file"),
        }
        let n = encode_app_display_name("Turbo Pickle").unwrap();
        assert!(decode_app_payload(&n).is_err(), "an unsigned name was read");
        let id = crate::identity::DeviceIdentity::generate(false, "a").unwrap();
        let n = sign_profile(n, b"space", 3, |b| id.sign(b)).unwrap();
        match decode_app_payload(&n).unwrap() {
            AppPayload::DisplayName { name, signature, .. } => {
                assert_eq!(name, "Turbo Pickle");
                assert!(profile_signed_by(b"space", 3, &n, &signature, id.public_key()));
                assert!(!profile_signed_by(b"space", 4, &n, &signature, id.public_key()), "another member's name");
                assert!(!profile_signed_by(b"other", 3, &n, &signature, id.public_key()), "another hub's name");
            }
            other => panic!("{other:?}"),
        }
        assert!(decode_chat_text(&n).is_err());
        match decode_app_payload(&f).unwrap() {
            AppPayload::File { room_id, .. } => {
                assert_eq!(room_id, GENERAL_TEXT_ROOM_ID)
            }
            _ => panic!("expected file"),
        }
    }

    #[test]
    fn text_room_id_is_optional_on_the_wire() {
        let modern = encode_app_text_in("hello", 5);
        match decode_app_payload(&modern).unwrap() {
            AppPayload::Text { text, room_id, .. } => {
                assert_eq!(text, "hello");
                assert_eq!(room_id, 5);
            }
            other => panic!("{other:?}"),
        }
        // Legacy payload: magic + typ + ts + text, no trailing room id.
        let mut legacy = Vec::new();
        legacy.extend_from_slice(CHAT_MAGIC);
        legacy.push(APP_TEXT);
        legacy.extend_from_slice(&0u64.to_be_bytes());
        let t = b"old";
        legacy.extend_from_slice(&(t.len() as u32).to_be_bytes());
        legacy.extend_from_slice(t);
        match decode_app_payload(&legacy).unwrap() {
            AppPayload::Text { text, room_id, .. } => {
                assert_eq!(text, "old");
                assert_eq!(room_id, GENERAL_TEXT_ROOM_ID);
            }
            other => panic!("{other:?}"),
        }
        let state = encode_app_room_state(&RoomState {
            rooms: crate::rooms::default_rooms(crate::node::NodeKind::Combined),
            occupancy: vec![(7, crate::rooms::GENERAL_VOICE_ROOM_ID)],
        });
        // import GENERAL_VOICE in this module - added at top
        match decode_app_payload(&state).unwrap() {
            AppPayload::RoomState(s) => {
                assert_eq!(s.rooms.len(), 2);
                assert_eq!(s.occupancy, vec![(7, crate::rooms::GENERAL_VOICE_ROOM_ID)]);
            }
            other => panic!("{other:?}"),
        }
        let op = encode_app_room_op(&RoomOp::Create {
            name: "Lounge".into(),
            kind: RoomKind::Text,
            max_users: 0,
        });
        match decode_app_payload(&op).unwrap() {
            AppPayload::RoomOp(RoomOp::Create { name, kind, .. }) => {
                assert_eq!(name, "Lounge");
                assert_eq!(kind, RoomKind::Text);
            }
            other => panic!("{other:?}"),
        }
    }

    const STICKER: &str = "sticker my_cat | cat\n  fill #ffaa33\n  circle 32 34 22\n";

    #[test]
    fn sticker_roundtrip() {
        let p = encode_app_sticker(STICKER, 7).unwrap();
        match decode_app_payload(&p).unwrap() {
            AppPayload::Sticker { room_id, source, .. } => {
                assert_eq!(room_id, 7);
                assert_eq!(source, STICKER);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn sticker_is_checked_before_it_is_sent_and_when_it_arrives() {
        assert!(encode_app_sticker("not art", 1).is_err());
        assert!(encode_app_sticker("emoji x\n circle 1 1 1\n", 1).is_err());
        let big = format!("sticker x\n circle 32 32 9\n// {}\n", "z".repeat(crate::art::MAX_STICKER_SOURCE_BYTES));
        assert!(encode_app_sticker(&big, 1).is_err());

        // A hand-built payload over the cap, or cut short, does not decode.
        let mut p = Vec::new();
        put_app_header(&mut p, APP_STICKER);
        p.extend_from_slice(&1u32.to_be_bytes());
        p.extend_from_slice(&(big.len() as u32).to_be_bytes());
        p.extend_from_slice(big.as_bytes());
        assert!(decode_app_payload(&p).is_err());
        let ok = encode_app_sticker(STICKER, 1).unwrap();
        assert!(decode_app_payload(&ok[..ok.len() - 3]).is_err());
        let mut not_utf8 = ok.clone();
        let last = not_utf8.len() - 1;
        not_utf8[last] = 0xFF;
        assert!(decode_app_payload(&not_utf8).is_err());
    }

    #[test]
    fn text_with_a_chosen_timestamp_gives_both_sides_the_same_id() {
        let p = encode_app_text_at("gg \u{1F525}", 3, 1_700_000_000_123);
        match decode_app_payload(&p).unwrap() {
            AppPayload::Text { ts, text, room_id } => {
                assert_eq!(ts, 1_700_000_000_123);
                assert_eq!(text, "gg \u{1F525}");
                assert_eq!(room_id, 3);
                let sender = crate::bots::legacy_message_id(4, 1_700_000_000_123, 3, "gg \u{1F525}");
                let receiver = crate::bots::legacy_message_id(4, ts, room_id, &text);
                assert_eq!(sender, receiver);
            }
            other => panic!("{other:?}"),
        }
    }

    /// What a v0.2.0 client does with a type it has never heard of: its
    /// decoder ends in the same catch-all arm, so the sticker is skipped.
    #[test]
    fn an_older_client_skips_a_sticker() {
        let mut p = encode_app_sticker(STICKER, 1).unwrap();
        p[4] = 200;
        assert!(matches!(decode_app_payload(&p).unwrap(), AppPayload::Unknown { typ: 200, .. }));
    }

    fn lcg(seed: &mut u64) -> u8 {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (*seed >> 33) as u8
    }

    #[test]
    fn parsers_reject_hostile_counts_without_panic() {
        let mut seed = 0xC0FFEE_u64;
        for _ in 0..200 {
            let len = 32 + (lcg(&mut seed) as usize);
            let mut buf = vec![0u8; len];
            for b in &mut buf {
                *b = lcg(&mut seed);
            }
            if buf.len() >= 4 {
                buf[0..4].copy_from_slice(&u32::MAX.to_be_bytes());
            }
            let _ = decode_app_payload(&buf);
            let _ = Control::decode(&buf);
            let _ = crate::roles::RoleState::decode_body(&buf);
        }

        let mut join = vec![PROTO_VERSION, JOIN_ACCEPT];
        for _ in 0..3 {
            join.extend_from_slice(&0u32.to_be_bytes());
        }
        join.extend_from_slice(&0u32.to_be_bytes());
        join.extend_from_slice(&u32::MAX.to_be_bytes());
        assert!(Control::decode(&join).is_err());

        let mut auth = vec![PROTO_VERSION, AUTH_OK];
        auth.extend_from_slice(&0u32.to_be_bytes());
        auth.extend_from_slice(&0u64.to_be_bytes());
        auth.extend_from_slice(&0u32.to_be_bytes());
        auth.extend_from_slice(&u32::MAX.to_be_bytes());
        assert!(Control::decode(&auth).is_err());

        for name in ["../x", "C:evil.txt", "..", "CON.txt", "evil.exe."] {
            let mut p = Vec::new();
            p.extend_from_slice(CHAT_MAGIC);
            p.push(APP_FILE);
            p.extend_from_slice(&0u64.to_be_bytes());
            let nb = name.as_bytes();
            p.extend_from_slice(&(nb.len() as u32).to_be_bytes());
            p.extend_from_slice(nb);
            p.extend_from_slice(&1u32.to_be_bytes());
            p.push(b'a');
            assert!(decode_app_payload(&p).is_err(), "{name}");
        }

        let mut man = Vec::new();
        man.extend_from_slice(CHAT_MAGIC);
        man.push(APP_TRANSFER_MANIFEST);
        man.extend_from_slice(&0u64.to_be_bytes());
        man.extend_from_slice(&[0u8; 16]);
        let put = |buf: &mut Vec<u8>, b: &[u8]| {
            buf.extend_from_slice(&(b.len() as u32).to_be_bytes());
            buf.extend_from_slice(b);
        };
        put(&mut man, b"blob.bin");
        put(&mut man, b"application/octet-stream");
        man.extend_from_slice(&1u64.to_be_bytes());
        man.extend_from_slice(&(256u32 * 1024).to_be_bytes());
        man.extend_from_slice(&u32::MAX.to_be_bytes());
        man.extend_from_slice(&[0u8; 32]);
        man.extend_from_slice(&0u32.to_be_bytes());
        assert!(decode_app_payload(&man).is_err());

        let mut rooms = Vec::new();
        rooms.extend_from_slice(CHAT_MAGIC);
        rooms.push(APP_ROOM_STATE);
        rooms.extend_from_slice(&0u64.to_be_bytes());
        rooms.extend_from_slice(&u32::MAX.to_be_bytes());
        assert!(decode_app_payload(&rooms).is_err());

        assert!(crate::roles::RoleState::decode_body(&u32::MAX.to_be_bytes()).is_err());
    }
}

#[cfg(test)]
mod history_wire {
    use super::*;

    #[test]
    fn history_round_trips() {
        let req = encode_app_history_get(3, 77, 50);
        assert_eq!(decode_app_payload(&req).unwrap(), AppPayload::HistoryGet { room: 3, before: 77, limit: 50 });
        let items = vec![HistoryItem { seq: 5, author: 9, at: 1_700_000_000, payload: encode_app_text_in("hi", 3) }];
        match decode_app_payload(&encode_app_history(3, &items, true)).unwrap() {
            AppPayload::History { room, items: got, more } => assert_eq!((room, got, more), (3, items.clone(), true)),
            other => panic!("{other:?}"),
        }
        assert_eq!(decode_app_payload(&encode_app_watch(false, &[3, 4])).unwrap(), AppPayload::Watch { all: false, rooms: vec![3, 4] });
        let u = vec![Unread { room: 3, count: 12, mention: true }];
        assert_eq!(decode_app_payload(&encode_app_unread(&u)).unwrap(), AppPayload::Unread(u));
        assert_eq!(decode_app_payload(&encode_app_home_get(4)).unwrap(), AppPayload::HomeGet { have: 4 });
        assert_eq!(decode_app_payload(&encode_app_home(5, "home version=5")).unwrap(), AppPayload::Home { version: 5, text: "home version=5".into() });
        assert_eq!(decode_app_payload(&encode_app_home_edit(5, "remove_block id=1")).unwrap(), AppPayload::HomeEdit { base: 5, ops: "remove_block id=1".into() });
        assert_eq!(decode_app_payload(&encode_app_home_changed(6)).unwrap(), AppPayload::HomeChanged { version: 6 });
        assert_eq!(decode_app_payload(&encode_app_home_rejected(6, "no")).unwrap(), AppPayload::HomeRejected { version: 6, reason: "no".into() });
        let act = crate::home_data::HomeAct::React { item: 3, emoji: "🎉".into(), on: true };
        assert_eq!(decode_app_payload(&encode_app_home_act(7, &act)).unwrap(), AppPayload::HomeAct { block: 7, text: act.format() });
        assert_eq!(decode_app_payload(&encode_app_home_data_changed(7, 9)).unwrap(), AppPayload::HomeDataChanged { block: 7, version: 9 });
        assert_eq!(decode_app_payload(&encode_app_home_data_get(7)).unwrap(), AppPayload::HomeDataGet { block: 7 });
        let entry = HostBotEntry { id: 9, scopes: 1, role: 4, config: "name=x\nrecipe=dice\n".into(), script: String::new(), summaries: vec!["a".into(), "b".into()] };
        assert_eq!(decode_app_payload(&encode_app_bots(std::slice::from_ref(&entry))).unwrap(), AppPayload::Bots(vec![entry]));
        assert_eq!(
            decode_app_payload(&encode_app_bot_put(0, 1, 4, "name=x", "return {}")).unwrap(),
            AppPayload::BotPut { id: 0, scopes: 1, role: 4, config: "name=x".into(), script: "return {}".into() }
        );
        assert_eq!(decode_app_payload(&encode_app_bot_enable(9, true)).unwrap(), AppPayload::BotEnable { id: 9, on: true });
        assert_eq!(decode_app_payload(&encode_app_bots_get()).unwrap(), AppPayload::BotsGet);
        assert_eq!(decode_app_payload(&encode_app_roster_get(&[3, 9])).unwrap(), AppPayload::RosterGet { ids: vec![3, 9] });
        assert_eq!(decode_app_payload(&encode_app_roster_page(7, 50, true)).unwrap(), AppPayload::RosterPage { after: 7, limit: 50, online: true });
        let page = crate::members::RosterUpdate { full: false, partial: false, entries: vec![] };
        assert_eq!(
            decode_app_payload(&encode_app_roster_page_result(&page, &[4], 9, 120)).unwrap(),
            AppPayload::RosterPageResult { members: page.clone(), online: vec![4], next: 9, total: 120 }
        );
        let partial = crate::members::RosterUpdate { full: true, partial: true, entries: vec![] };
        assert_eq!(crate::members::RosterUpdate::decode_body(&partial.encode_body()).unwrap(), partial);
        assert_eq!(decode_app_payload(&encode_app_bot_remove(9)).unwrap(), AppPayload::BotRemove { id: 9 });
        assert_eq!(decode_app_payload(&encode_app_bot_result(false, 9, "no")).unwrap(), AppPayload::BotResult { ok: false, id: 9, message: "no".into() });
        let mut cut = encode_app_history(3, &items, false);
        cut.truncate(cut.len() - 1);
        assert!(decode_app_payload(&cut).is_err());
    }
}
