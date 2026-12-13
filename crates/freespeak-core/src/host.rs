//! Headless host: admission, admin MLS commits, and ciphertext forwarding.
//! Peers connect only to the host; they never learn one another's IPs.

use std::collections::HashMap;
use std::io::Write;
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, Sender};

use crate::crc32::crc32;
use crate::error::{Error, Result};
use crate::frame::{
    WireFrame, CHANNEL_APPLICATION, CHANNEL_CONTROL,
    CHANNEL_MLS, CHANNEL_SCREEN, CHANNEL_VOICE, SENDER_UNASSIGNED,
};
use crate::game::GameIndex;
use crate::host_settings::HostSettings;
use crate::identity::{self, DeviceIdentity};
use crate::invite::{now_unix, Invite, InviteKind, InviteStore};
use crate::log::{AppendLog, REC_MEMBERSHIP};
use crate::mls::MemberInfo;
use crate::net;
use crate::node::{self, NodeKind};
use crate::paths::DataDir;
use crate::protocol::{self, Control};
use crate::roles::{self, ModOp, PERM_ATTACH, PERM_CREATE_ROOMS, PERM_JOIN, PERM_MANAGE_ROOMS, PERM_SEND, PERM_SPEAK, PERM_VIEW};
use crate::rooms::{self, RoomKind, RoomOp, RoomState, GENERAL_TEXT_ROOM_ID};
use crate::space::{self, SpaceEvent};
use crate::storage::atomic_write;
use crate::transfer::{self, ControlKind, Manifest, TransferId, TransferManager};
use crate::voice::{
    self, VoiceCmd, VoiceConfig, VoiceLink, VoiceQuality, VoiceStats, VoiceStatsSnapshot,
};

/// Run `$body` with `$who`, a [`crate::e2e::Lookup`] over the host's roster
/// and roles, borrowed beside the host member's own keys.
macro_rules! with_lookup {
    ($core:ident, $who:ident, $body:expr) => {{
        let book = &$core.roster;
        let rs = &$core.host_settings.roles;
        let own = $core.self_id;
        let signing = |id: u32| book.get(id).map(|m| m.signature_key.clone());
        let manages = |id: u32, room: u32| id == own || rs.has(&book.fingerprint(id), Some(room), roles::PERM_MANAGE_MESSAGES);
        let is_bot = |id: u32| book.get(id).is_some_and(|m| m.is_bot);
        let $who = crate::e2e::Lookup { signing: &signing, manages: &manages, is_bot: &is_bot };
        $body
    }};
}

/// Rich messages whose author the host remembers.
const MAX_RICH_AUTHORS: usize = 4096;
/// Room key messages the host keeps in members' mailboxes (protocol 3).
const MAX_MAIL: usize = 8192;
/// Generation headers kept per room, for devices walking back a room's history.
const MAX_CHAIN_KEPT: usize = protocol::MAX_CHAIN;
/// Online readers asked to give a key to a member who lacks it.
const KEY_HELPERS: usize = 3;
/// What one member's room keys may take of the relay each second: a
/// rotation in a large room is many pages.
const KEY_RELAY_BYTES_PER_SEC: u64 = 2 << 20;

/// Why a host will not start: its data folder still holds chat history from
/// before end-to-end encryption, which must be erased first
/// ([`erase_old_history`]). It cannot be undone, so it is never done unasked.
pub const HISTORY_ERASE_NEEDED: &str = "this hub still keeps chat history from before end-to-end encryption; it must be erased for good before the hub can start (copies on members' devices stay there)";

fn hex_id(id: &crate::bots::MessageId) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

/// The file that says a host's data folder runs on protocol 3.
fn protocol_marker(dir: &DataDir) -> PathBuf {
    dir.root.join("protocol-3")
}

/// Whether the host in `data_dir` must erase its old plaintext chat history
/// before it starts on protocol 3: it ran an older protocol and kept some.
pub fn needs_history_erase(data_dir: &std::path::Path) -> bool {
    let dir = DataDir::new(data_dir.to_path_buf());
    !protocol_marker(&dir).exists() && std::fs::read_dir(dir.chat_store()).is_ok_and(|mut d| d.next().is_some())
}

/// Erase the host's chat history from before end-to-end encryption, for good,
/// and mark its data folder as running protocol 3. Members' devices keep
/// their own copies. **This cannot be undone.**
pub fn erase_old_history(data_dir: &std::path::Path) -> Result<()> {
    let dir = DataDir::new(data_dir.to_path_buf());
    match std::fs::remove_dir_all(dir.chat_store()) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(Error::storage(format!("old history could not be erased: {e}"))),
    }
    let _ = std::fs::remove_dir_all(dir.kept_files());
    // Bots' audit log held the text of what they sent before.
    let _ = std::fs::remove_file(dir.bot_audit());
    std::fs::create_dir_all(&dir.root)?;
    atomic_write(&protocol_marker(&dir), b"3\n")
}

/// A test build's hook on every frame the host sends a member: what it
/// returns goes in place of the frame (none drops it, two repeat it). It
/// plays a hostile host in tests; a build for people to use has none.
#[cfg(any(debug_assertions, feature = "ci-hooks"))]
pub type Tamper = Arc<std::sync::Mutex<dyn FnMut(Option<u32>, WireFrame) -> Vec<WireFrame> + Send>>;
/// A test build's hook on every application frame the host gets from a
/// device, once the channel has opened it.
#[cfg(any(debug_assertions, feature = "ci-hooks"))]
pub type Heard = Arc<std::sync::Mutex<dyn FnMut(&WireFrame) + Send>>;
const ADMITTED_MAGIC: [u8; 8] = *b"FSAD\x01\x00\x00\x00";
pub const DEFAULT_INVITE_TTL_SECS: u64 = 7 * 24 * 3600;
pub const DEFAULT_INVITE_MAX_USES: u32 = 8;
/// Live TCP sessions, authenticated or not, unless the host settings say
/// otherwise ([`HostSettings::max_connections`]). One more is closed.
pub const DEFAULT_MAX_HOST_CONNS: usize = crate::host_settings::DEFAULT_MAX_CONNECTIONS as usize;
/// Payload cap before join or auth. Authenticated members keep [`MAX_PAYLOAD`].
pub const PREAUTH_MAX_PAYLOAD: usize = 256 * 1024;
/// How long a bound voice address may go unheard; devices bind at least once a second.
/// Voice seats by leaf, with each room's leaves kept beside them so a voice
/// packet visits its own room, not every connection. Reads go through
/// `Deref`; every change goes through these methods, which keep both in step.
#[derive(Default)]
struct VoiceSeats {
    seats: HashMap<u32, u32>,
    by_room: HashMap<u32, Vec<u32>>,
}

impl std::ops::Deref for VoiceSeats {
    type Target = HashMap<u32, u32>;
    fn deref(&self) -> &Self::Target {
        &self.seats
    }
}

impl VoiceSeats {
    /// The leaves seated in `room`.
    fn members(&self, room: u32) -> &[u32] {
        self.by_room.get(&room).map_or(&[][..], Vec::as_slice)
    }

    fn unseat(&mut self, leaf: u32, room: u32) {
        if let Some(v) = self.by_room.get_mut(&room) {
            v.retain(|l| *l != leaf);
            if v.is_empty() {
                self.by_room.remove(&room);
            }
        }
    }

    fn insert(&mut self, leaf: u32, room: u32) -> Option<u32> {
        let old = self.seats.insert(leaf, room);
        if old != Some(room) {
            if let Some(o) = old {
                self.unseat(leaf, o);
            }
            self.by_room.entry(room).or_default().push(leaf);
        }
        old
    }

    fn remove(&mut self, leaf: &u32) -> Option<u32> {
        let old = self.seats.remove(leaf);
        if let Some(o) = old {
            self.unseat(*leaf, o);
        }
        old
    }

    /// Rare (rooms or rights changed): rebuilt whole.
    fn retain(&mut self, f: impl FnMut(&u32, &mut u32) -> bool) {
        self.seats.retain(f);
        self.by_room.clear();
        for (leaf, room) in &self.seats {
            self.by_room.entry(*room).or_default().push(*leaf);
        }
    }
}

const UDP_SILENT: Duration = Duration::from_secs(15);
/// A socket that never finishes join or auth is closed after this long.
pub const UNAUTH_DEADLINE: Duration = Duration::from_secs(15);

pub fn unauth_expired(accepted_at: Instant, now: Instant, authenticated: bool) -> bool {
    !authenticated && now.saturating_duration_since(accepted_at) >= UNAUTH_DEADLINE
}

/// Connections that have not finished join or auth, across every source.
/// Members who have authenticated always keep the rest of the connection
/// limit, so a flood of half-open sockets cannot lock them out.
pub const MAX_UNAUTH_CONNS: usize = 24;
// Members must keep places of their own, however low the limit is set.
const _: () = assert!(MAX_UNAUTH_CONNS < crate::host_settings::MIN_MAX_CONNECTIONS as usize);
/// Half-open connections from one IPv4 address or one IPv6 /64.
pub const MAX_UNAUTH_PER_ADDRESS: usize = 8;
/// Half-open connections that came in through the relay, from every address
/// together. Direct arrivals keep the rest of [`MAX_UNAUTH_CONNS`].
pub const MAX_UNAUTH_VIA_RELAY: usize = 16;
const _: () = assert!(MAX_UNAUTH_VIA_RELAY < MAX_UNAUTH_CONNS);
/// Half-open connections through the relay from one address, as the relay
/// reports it. To the host every relayed connection comes from the relay's
/// address; the relay says who is behind each one, so one machine flooding
/// the relay fills only its own share and other members still get in.
pub const MAX_UNAUTH_PER_RELAYED_ADDRESS: usize = 4;
/// Half-open connections from one IPv6 /48 together: whoever holds a /48
/// holds 65,536 /64s.
pub const MAX_UNAUTH_PER_V6_48: usize = 2 * MAX_UNAUTH_PER_ADDRESS;
/// New connections a second from one address (an IPv6 /48), and how many at
/// once: a flood must not push members out before they sign in by opening
/// and closing connections as fast as it can.
pub const NEW_CONNS_PER_SEC: f64 = 4.0;
pub const NEW_CONNS_BURST: f64 = 16.0;

/// An address a half-open connection is counted by.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Peer {
    V4(std::net::Ipv4Addr),
    /// The /64 prefix: one IPv6 subscriber usually holds a whole /64.
    V6(u64),
}

impl Peer {
    fn of(a: std::net::IpAddr) -> Peer {
        match a {
            std::net::IpAddr::V4(a) => Peer::V4(a),
            std::net::IpAddr::V6(a) => match a.to_ipv4_mapped() {
                Some(v4) => Peer::V4(v4),
                None => Peer::V6(u64::from_be_bytes(a.octets()[..8].try_into().unwrap_or([0; 8]))),
            },
        }
    }
}

/// Where a half-open connection comes from, for its allowance.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Source {
    V4(std::net::Ipv4Addr),
    /// The /64 prefix: one IPv6 subscriber usually holds a whole /64.
    V6(u64),
    /// Through the relay, from the address the relay says the member came
    /// from (`None` when it did not say). The relay is not trusted with
    /// anything here: a relay that lies can only crowd out its own members,
    /// and it could refuse to carry them anyway.
    Relay(Option<Peer>),
    /// This machine itself. Not limited: whoever is on it already holds the
    /// host's files, and local test rooms join many devices at once.
    Loopback,
    /// The peer's address could not be read.
    Unknown,
}

impl Source {
    pub fn of(addr: Option<std::net::IpAddr>) -> Source {
        match addr {
            Some(a) if a.is_loopback() => Source::Loopback,
            Some(std::net::IpAddr::V4(a)) => Source::V4(a),
            Some(std::net::IpAddr::V6(a)) => match a.to_ipv4_mapped() {
                Some(v4) if v4.is_loopback() => Source::Loopback,
                Some(v4) => Source::V4(v4),
                None => Source::V6(u64::from_be_bytes(a.octets()[..8].try_into().unwrap_or([0; 8]))),
            },
            None => Source::Unknown,
        }
    }

    /// A connection the relay brought, from the address it reported.
    pub fn relayed(from: Option<std::net::IpAddr>) -> Source {
        Source::Relay(from.map(Peer::of))
    }

    /// The source a whole IPv6 /48 shares, for its rate and its cap.
    fn group(self) -> Source {
        const SLASH_48: u64 = !0xffff;
        match self {
            Source::V6(p) => Source::V6(p & SLASH_48),
            Source::Relay(Some(Peer::V6(p))) => Source::Relay(Some(Peer::V6(p & SLASH_48))),
            other => other,
        }
    }

    fn allowance(self) -> usize {
        match self {
            Source::Relay(_) => MAX_UNAUTH_PER_RELAYED_ADDRESS,
            _ => MAX_UNAUTH_PER_ADDRESS,
        }
    }
}

/// Counts half-open connections, by source and in total, and remembers
/// each one's age and socket so that, under a flood, the host can make room
/// for a newcomer instead of turning it away.
#[derive(Default)]
pub struct Pending {
    inner: std::sync::Mutex<PendingInner>,
}

#[derive(Default)]
struct PendingInner {
    by_source: HashMap<Source, usize>,
    held: HashMap<u64, Held>,
    next: u64,
    /// New-connection tokens for each source's group, and when they were counted.
    rate: HashMap<Source, (f64, Instant)>,
}

struct Held {
    source: Source,
    at: Instant,
    /// The host is acting on this connection's join or sign-in right now;
    /// its place is not taken from it until that is done.
    busy: bool,
    /// Shutting this down ends the connection; its threads then drop it.
    closer: Option<TcpStream>,
}

/// One half-open connection's place. It is given back when the connection
/// authenticates (the host drops it then) or closes, or taken from it when
/// the host makes room under a flood.
pub struct PendingSlot {
    pending: Arc<Pending>,
    id: u64,
    source: Source,
}

impl PendingInner {
    fn count(&self, pick: impl Fn(&Source) -> bool) -> usize {
        self.by_source.iter().filter(|(k, _)| pick(k)).map(|(_, v)| v).sum()
    }

    /// One new connection from `group`, if its rate allows.
    fn take_token(&mut self, group: Source) -> bool {
        let now = Instant::now();
        let refill = |(t, at): (f64, Instant)| (t + now.duration_since(at).as_secs_f64() * NEW_CONNS_PER_SEC).min(NEW_CONNS_BURST);
        if self.rate.len() >= 4096 {
            // Sources back at a full bucket need no entry.
            self.rate.retain(|_, v| refill(*v) < NEW_CONNS_BURST);
        }
        let tokens = self.rate.get(&group).map_or(NEW_CONNS_BURST, |v| refill(*v));
        if tokens < 1.0 {
            return false;
        }
        self.rate.insert(group, (tokens - 1.0, now));
        true
    }

    fn release(&mut self, id: u64) -> Option<Held> {
        let held = self.held.remove(&id)?;
        if let Some(n) = self.by_source.get_mut(&held.source) {
            *n -= 1;
            if *n == 0 {
                self.by_source.remove(&held.source);
            }
        }
        Some(held)
    }

    /// Close one place among the sources `pick` selects, to make room for a
    /// newcomer from a source that holds `mine` places. The place taken is
    /// the oldest of the source holding the most, and only if that source
    /// holds more than the newcomer does now. So an address flooding with
    /// many connections loses them first; when every place is held by a
    /// different address, someone new still gets in, in place of the
    /// oldest; and an address that already holds places cannot take an
    /// equal's to get more. A flood then has to keep opening connections
    /// faster than a member finishes joining, rather than one every few
    /// seconds to refill places as they time out. False when nothing may be
    /// taken.
    fn make_room(&mut self, pick: impl Fn(&Source) -> bool, mine: usize) -> bool {
        let victim = self
            .held
            .iter()
            .filter(|(_, h)| pick(&h.source) && !h.busy)
            .max_by(|(_, a), (_, b)| {
                let (na, nb) = (self.by_source[&a.source], self.by_source[&b.source]);
                // Most places first; among equals, the oldest.
                na.cmp(&nb).then(b.at.cmp(&a.at))
            })
            .map(|(id, h)| (*id, self.by_source[&h.source]));
        let Some((id, theirs)) = victim else { return false };
        if theirs <= mine {
            return false;
        }
        if let Some(Held { closer: Some(s), .. }) = self.release(id) {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
        true
    }
}

impl Pending {
    /// A place for a half-open connection from `source`, or `None` to close
    /// it. `closer` is a handle on its socket, so the place can be taken
    /// back under a flood.
    pub fn admit(self: &Arc<Self>, source: Source, closer: Option<TcpStream>) -> Option<PendingSlot> {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let mine = g.by_source.get(&source).copied().unwrap_or(0);
        if source != Source::Loopback {
            // A source at its own share is refused outright: it cannot push
            // out its own older connections to cycle through.
            if mine >= source.allowance() {
                return None;
            }
            let group = source.group();
            if matches!(source, Source::V6(_) | Source::Relay(Some(Peer::V6(_))))
                && g.count(|s| s.group() == group) >= MAX_UNAUTH_PER_V6_48
            {
                return None;
            }
            if !g.take_token(group) {
                return None;
            }
            let is_relay = |s: &Source| matches!(s, Source::Relay(_));
            if is_relay(&source) && g.count(is_relay) >= MAX_UNAUTH_VIA_RELAY && !g.make_room(is_relay, mine) {
                return None;
            }
            let counted = |s: &Source| *s != Source::Loopback;
            if g.count(counted) >= MAX_UNAUTH_CONNS && !g.make_room(counted, mine) {
                return None;
            }
        }
        g.by_source.insert(source, mine + 1);
        let id = g.next;
        g.next += 1;
        g.held.insert(id, Held { source, at: Instant::now(), busy: false, closer });
        Some(PendingSlot { pending: self.clone(), id, source })
    }

    #[cfg(test)]
    fn total(&self) -> usize {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).count(|s| *s != Source::Loopback)
    }
}

impl PendingSlot {
    /// Keep this place while the host acts on a join or sign-in, so the
    /// connection is not closed after the invite is spent or the device
    /// added but before it hears back. False if the place was already taken:
    /// then the request must not be acted on, since the reply cannot reach
    /// the device. Call [`PendingSlot::done`] afterwards; a request the host
    /// refused must not keep the place safe, or junk requests could hold
    /// places through a flood.
    pub fn busy(&self) -> bool {
        let mut g = self.pending.inner.lock().unwrap_or_else(|p| p.into_inner());
        match g.held.get_mut(&self.id) {
            Some(h) => {
                h.busy = true;
                true
            }
            None => false,
        }
    }

    /// The host has finished acting on this connection's request.
    pub fn done(&self) {
        let mut g = self.pending.inner.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(h) = g.held.get_mut(&self.id) {
            h.busy = false;
        }
    }

    /// Whether this place was taken back to make room under a flood.
    #[cfg(test)]
    fn taken(&self) -> bool {
        !self.pending.inner.lock().unwrap().held.contains_key(&self.id)
    }
}

impl Drop for PendingSlot {
    fn drop(&mut self) {
        // Already gone if it was taken back to make room.
        let mut g = self.pending.inner.lock().unwrap_or_else(|p| p.into_inner());
        g.release(self.id);
    }
}

impl std::fmt::Debug for PendingSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PendingSlot({:?})", self.source)
    }
}

/// Live connections and how many the host may hold. The limit follows the
/// host settings while running.
#[derive(Debug)]
struct ConnLimit {
    live: AtomicUsize,
    max: AtomicUsize,
}

impl ConnLimit {
    fn new(max: u32) -> Self {
        Self { live: AtomicUsize::new(0), max: AtomicUsize::new(max as usize) }
    }

    fn set_max(&self, max: u32) {
        self.max.store(max as usize, Ordering::SeqCst);
    }
}

fn try_admit(limit: &ConnLimit) -> bool {
    let live = &limit.live;
    loop {
        let n = live.load(Ordering::SeqCst);
        if n >= limit.max.load(Ordering::SeqCst) {
            return false;
        }
        if live
            .compare_exchange(n, n + 1, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            return true;
        }
    }
}

fn release_conn(limit: &ConnLimit) {
    let live = &limit.live;
    loop {
        let n = live.load(Ordering::SeqCst);
        let Some(next) = n.checked_sub(1) else {
            return;
        };
        if live
            .compare_exchange(n, next, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            return;
        }
    }
}

/// A chat line as the host and devices hand it to the UI (defined with the
/// bot models in `freespeak-proto`).
pub use crate::bots::ChatMessage;

/// Inbound file attachment (already decrypted). `scan` is filled locally
/// after decryption and before the file is opened or saved.
#[derive(Clone, Debug)]
pub struct FileMessage {
    pub sender_leaf: u32,
    pub pseudonym: String,
    pub fingerprint: String,
    pub filename: String,
    pub bytes: Vec<u8>,
    pub scan: crate::scan::ScanStatus,
    pub room_id: u32,
}

/// Display-name or custom-avatar update from a group member (E2E).
#[derive(Clone, Debug)]
pub struct ProfileUpdate {
    pub sender_leaf: u32,
    pub fingerprint: String,
    pub display_name: Option<String>,
    pub avatar_png: Option<Vec<u8>>,
}

#[derive(Clone, Debug)]
pub struct Admitted {
    pub public_key: Vec<u8>,
    pub leaf: u32,
    pub pseudonym: String,
    pub active: bool,
}

#[derive(Clone, Debug)]
pub struct HostSnapshot {
    pub members: Vec<MemberInfo>,
    pub safety_number: String,
    pub host_fingerprint: String,
    pub local_addr: SocketAddr,
    pub group_id: Vec<u8>,
    pub node: NodeKind,
    pub leaf: u32,
}

enum Event {
    /// The routes to give out in invites changed.
    Advertise(String),
    Accepted {
        conn_id: u64,
        tx: crate::netloop::ConnTx,
        closer: Option<TcpStream>,
        large_frames: Arc<AtomicBool>,
        queued: Arc<AtomicUsize>,
        /// Made for this connection when it was accepted; the connection's
        /// threads hold them too, to open the channel.
        nonce: [u8; 32],
        box_key: Arc<crate::seal::BoxKey>,
        /// Filled when the connection's channel opens.
        bind: BindCell,
        /// Its half-open allowance, given back once it authenticates.
        pending: PendingSlot,
    },
    DropClients {
        reply: Sender<Result<()>>,
    },
    Frame {
        conn_id: u64,
        frame: WireFrame,
    },
    Disconnected {
        conn_id: u64,
    },
    IssueInvite {
        ttl_secs: u64,
        max_uses: u32,
        save_as_default: bool,
        reply: Sender<Result<Invite>>,
    },
    /// One invite, or (`None`) every invite.
    Revoke {
        id: Option<[u8; 16]>,
        reply: Sender<Result<()>>,
    },
    SendChat {
        text: String,
        room_id: u32,
        reply: Sender<Result<WireFrame>>,
    },
    LocalHistory { room: u32, before: u64, limit: u16 },
    SendPayload {
        payload: Vec<u8>,
        reply: Sender<Result<WireFrame>>,
    },
    ScreenFrame {
        stream_id: crate::screen::StreamId,
        frame_no: u32,
        flags: u8,
        data: Vec<u8>,
        reply: Sender<Result<()>>,
    },
    JoinRoom {
        room_id: u32,
        reply: Sender<Result<()>>,
    },
    RoomOp {
        op: RoomOp,
        reply: Sender<Result<()>>,
    },
    ModOp {
        op: ModOp,
        reply: Sender<Result<()>>,
    },
    IssueBotInvite {
        ttl_secs: u64,
        max_uses: u32,
        scopes: u32,
        reply: Sender<Result<Invite>>,
    },
    StopBot {
        fingerprint: String,
        reply: Sender<Result<()>>,
    },
    SetBotScopes {
        fingerprint: String,
        scopes: u32,
        reply: Sender<Result<()>>,
    },
    SetScan {
        enabled: bool,
        bin: Option<std::path::PathBuf>,
        reply: Sender<Result<()>>,
    },
    SetAutoReceive {
        auto: transfer::AutoReceive,
        reply: Sender<Result<()>>,
    },
    Remove {
        leaf: u32,
        reply: Sender<Result<()>>,
    },
    Snapshot {
        reply: Sender<Result<HostSnapshot>>,
    },
    RoomSnapshot {
        reply: Sender<RoomState>,
    },
    UdpFrame {
        src: SocketAddr,
        frame: WireFrame,
    },
    StartVoice {
        cfg: VoiceConfig,
        reply: Sender<
            Result<(
                Receiver<crate::voice::DecodedFrame>,
                std::sync::Arc<VoiceStats>,
            )>,
        >,
    },
    /// Stop this device's voice (microphone and speakers); `start_voice` may run again.
    StopVoice,
    Voice(VoiceCmd),
    LocalVoice(WireFrame),
    OfferTransfer {
        path: PathBuf,
        name: String,
        flags: u32,
        room_id: u32,
        reply: Sender<Result<Manifest>>,
    },
    OfferBytes {
        name: String,
        bytes: Vec<u8>,
        flags: u32,
        room_id: u32,
        reply: Sender<Result<Manifest>>,
    },
    TransferCtl {
        id: TransferId,
        kind: ControlKind,
        reply: Sender<Result<()>>,
    },
    ApplyHostSettings {
        settings: Box<HostSettings>,
        reply: Sender<Result<()>>,
    },
    PublishGame {
        path: PathBuf,
        key: Option<String>,
        reply: Sender<Result<Manifest>>,
    },
    RequestGame {
        key: String,
        reply: Sender<Result<()>>,
    },
    HostBotPut {
        config: Box<crate::hostbots::BotConfig>,
        scopes: u32,
        role: u32,
        reply: Sender<Result<u32>>,
    },
    HostBotRemove {
        id: u32,
        reply: Sender<Result<()>>,
    },
    HostBotList {
        reply: Sender<Vec<crate::hostbots::BotStatus>>,
    },
    /// A host bot's web request has its answer.
    BotWeb(crate::botweb::Reply),
    /// A received file was put together off the core loop.
    TransferFinished(XferFinished),
    HostBotEnable {
        id: u32,
        on: bool,
        reply: Sender<Result<()>>,
    },
    HomeOp {
        op: HomeCall,
        reply: Sender<Result<(u64, Option<crate::home::Home>)>>,
    },
    HomeView {
        block: u64,
        reply: Sender<Result<crate::home_data::BlockView>>,
    },
    #[cfg(any(debug_assertions, feature = "ci-hooks"))]
    SetTamper(Option<Tamper>),
    #[cfg(any(debug_assertions, feature = "ci-hooks"))]
    SetHeard(Option<Heard>),
    Shutdown,
}

/// A stored or relayed payload without a bot's signature on the end.
fn plain_body(payload: &[u8]) -> &[u8] {
    if payload.get(4) == Some(&protocol::APP_SEALED) {
        return payload;
    }
    protocol::split_signed_plain(payload).map_or(payload, |(b, _)| b)
}

/// What a stored message is about, from its sealed header or a bot's
/// plaintext: (kind, its own id, the id it changes, the author of the message
/// it is or changes, when known). A message is (author, id): ids alone are
/// not unique once the host forgot who wrote one.
fn stored_kind(author: u32, payload: &[u8]) -> Option<(u8, crate::bots::MessageId, crate::bots::MessageId, Option<u32>)> {
    use crate::sealed::{KIND_DELETE, KIND_EDIT, KIND_POST, KIND_REACTION};
    if payload.get(4) == Some(&protocol::APP_SEALED) {
        let e = crate::sealed::Envelope::decode(payload).ok()?;
        let whose = if e.kind == KIND_POST || e.kind == crate::sealed::KIND_FILE { author } else { e.target_author };
        return Some((e.kind, e.msg_id, e.target, Some(whose)));
    }
    match protocol::decode_app_payload(plain_body(payload)).ok()? {
        protocol::AppPayload::Text { text, room_id, ts } => Some((KIND_POST, crate::bots::legacy_message_id(author, ts, room_id, &text), [0; 16], Some(author))),
        protocol::AppPayload::Sticker { ts, room_id, source } => Some((KIND_POST, crate::bots::legacy_message_id(author, ts, room_id, &source), [0; 16], Some(author))),
        protocol::AppPayload::Bot(crate::bots::BotPayload::Rich(m)) => Some((KIND_POST, m.id, [0; 16], Some(author))),
        // Only the author edits a message.
        protocol::AppPayload::Bot(crate::bots::BotPayload::Edit(e)) => Some((KIND_EDIT, [0; 16], e.id, Some(author))),
        // A bot's delete does not name whose message it removes.
        protocol::AppPayload::Bot(crate::bots::BotPayload::Delete(d)) => Some((KIND_DELETE, [0; 16], d.id, None)),
        protocol::AppPayload::Bot(crate::bots::BotPayload::Reaction(r)) => Some((KIND_REACTION, [0; 16], r.message_id, None)),
        _ => None,
    }
}

/// The deletes and edits among a room's stored messages, from their headers,
/// so history shows what the room shows now. Edits are kept by the number of
/// their record, not their text, so this stays small.
#[derive(Default)]
struct RoomChanges {
    deleted: std::collections::HashSet<(u32, crate::bots::MessageId)>,
    /// A bot's deletes whose author could not be found (after a restart, or once the
    /// author left): hidden by id alone, as bots are the host's own. Members' deletes are
    /// sealed and always name the author, so this never lets one member erase another's post.
    deleted_by_bot: std::collections::HashSet<crate::bots::MessageId>,
    edits: HashMap<(u32, crate::bots::MessageId), u64>,
}

impl RoomChanges {
    /// `owner` names the author of a message a bot's delete removes (it does
    /// not say); unknown, the message goes by its id.
    fn note(&mut self, seq: u64, author: u32, payload: &[u8], owner: impl Fn(&crate::bots::MessageId) -> Option<u32>) {
        match stored_kind(author, payload) {
            Some((crate::sealed::KIND_DELETE, _, target, whose)) => {
                match whose.or_else(|| owner(&target)) {
                    Some(who) => {
                        self.deleted.insert((who, target));
                    }
                    None => {
                        self.deleted_by_bot.insert(target);
                    }
                }
            }
            Some((crate::sealed::KIND_EDIT, _, target, whose)) => {
                self.edits.insert((whose.unwrap_or(author), target), seq);
            }
            _ => {}
        }
    }
}

/// Room keys the host keeps for its members: each `RoomKey` with its giver,
/// served to every recipient who asks (their mailbox), and each room's
/// generation headers (its chain). The host cannot open any of it. Bounded
/// per giver and room and in bytes, so one reader cannot push out the rest;
/// kept on disk by appending, rewritten whole only once much was dropped.
#[derive(Default)]
struct Mailbox {
    items: std::collections::VecDeque<(u64, u32, crate::room_keys::RoomKeyMsg)>,
    next: u64,
    bytes: usize,
    chain: HashMap<u32, Vec<(u32, crate::room_keys::RoomKeyHeader)>>,
    /// Each room's newest key as the host saw it, and who was given it.
    current: HashMap<u32, (crate::sealed::KeyId, u64, std::collections::BTreeSet<u32>)>,
    /// Records not yet on disk, and how many on disk were dropped since it was written whole.
    appends: Vec<u8>,
    dropped: usize,
    dirty: bool,
}

const MAILBOX_MAGIC: &[u8; 8] = b"FSMB\x02\x00\x00\x00";
/// Key messages one giver keeps per room in the mailbox.
const MAIL_PER_GIVER_ROOM: usize = 64;
/// Bytes the whole mailbox may hold.
const MAIL_BYTES: usize = 32 << 20;
/// Generations one giver keeps in a room's chain.
const CHAIN_PER_GIVER: usize = 32;

fn mail_record(seq: u64, giver: u32, msg: &crate::room_keys::RoomKeyMsg) -> Vec<u8> {
    let b = msg.encode();
    let mut out = Vec::with_capacity(16 + b.len());
    out.extend_from_slice(&seq.to_be_bytes());
    out.extend_from_slice(&giver.to_be_bytes());
    out.extend_from_slice(&(b.len() as u32).to_be_bytes());
    out.extend_from_slice(&b);
    out
}

impl Mailbox {
    /// Keep a key message the host checked (signed by its giver, a reader;
    /// copies only for readers).
    fn add(&mut self, giver: u32, msg: crate::room_keys::RoomKeyMsg) {
        self.take(self.next + 1, giver, msg, true);
    }

    fn take(&mut self, seq: u64, giver: u32, msg: crate::room_keys::RoomKeyMsg, fresh: bool) {
        use crate::room_keys::{KIND_COPY, KIND_GENERATION, KIND_STEP};
        let h = &msg.header;
        let ids = msg.copies.iter().map(|(m, _)| *m);
        match (h.kind, self.current.get_mut(&h.room)) {
            (KIND_GENERATION, cur) if cur.as_ref().is_none_or(|(k, created, _)| (h.created, h.key_id) > (*created, *k)) => {
                self.current.insert(h.room, (h.key_id, h.created, ids.chain([giver]).collect()));
            }
            (KIND_STEP, Some((k, _, holders))) if *k == h.parent => {
                *k = h.key_id;
                holders.extend(ids);
            }
            (KIND_COPY | KIND_GENERATION, Some((k, _, holders))) if *k == h.key_id => holders.extend(ids),
            _ => {}
        }
        if h.kind == KIND_GENERATION {
            let chain = self.chain.entry(h.room).or_default();
            if !chain.iter().any(|(_, c)| c.key_id == h.key_id) {
                if chain.iter().filter(|(g, _)| *g == giver).count() >= CHAIN_PER_GIVER {
                    if let Some(i) = chain.iter().position(|(g, _)| *g == giver) {
                        chain.remove(i);
                    }
                }
                chain.push((giver, h.clone()));
                if chain.len() > MAX_CHAIN_KEPT {
                    chain.remove(0);
                }
            }
        }
        if msg.copies.is_empty() {
            return;
        }
        let room = h.room;
        // One giver's messages in a room push out only their own.
        if self.items.iter().filter(|(_, g, m)| *g == giver && m.header.room == room).count() >= MAIL_PER_GIVER_ROOM {
            if let Some(i) = self.items.iter().position(|(_, g, m)| *g == giver && m.header.room == room) {
                self.drop_at(i);
            }
        }
        let record = mail_record(seq, giver, &msg);
        self.bytes += record.len();
        if fresh {
            self.appends.extend_from_slice(&record);
            self.dirty = true;
        }
        self.next = self.next.max(seq);
        self.items.push_back((seq, giver, msg));
        while self.bytes > MAIL_BYTES || self.items.len() > MAX_MAIL {
            self.drop_at(0);
        }
    }

    fn drop_at(&mut self, i: usize) {
        if let Some((seq, giver, m)) = self.items.remove(i) {
            self.bytes = self.bytes.saturating_sub(mail_record(seq, giver, &m).len());
            self.dropped += 1;
        }
    }

    /// The generation headers of `room`, for devices walking back its history.
    fn chain_of(&self, room: u32) -> Vec<crate::room_keys::RoomKeyHeader> {
        self.chain.get(&room).map(|c| c.iter().map(|(_, h)| h.clone()).collect()).unwrap_or_default()
    }

    /// Write what is new: appended, or the whole once much was dropped.
    fn save(&mut self, path: &std::path::Path) -> Result<()> {
        if self.dropped > self.items.len() || !path.exists() {
            atomic_write(path, &self.encode())?;
        } else if !self.appends.is_empty() {
            std::fs::OpenOptions::new().append(true).open(path)?.write_all(&self.appends)?;
        }
        self.appends.clear();
        self.dropped = 0;
        self.dirty = false;
        Ok(())
    }

    /// Whether `member` holds `room`'s newest key, as far as the host saw;
    /// `None` when the room has no key yet.
    fn holds(&self, room: u32, member: u32) -> Option<bool> {
        self.current.get(&room).map(|(_, _, h)| h.contains(&member))
    }

    /// `member`'s copies from number `since` on, each as its giver sent it
    /// but with only this member's copy filled in.
    fn for_member(&self, member: u32, since: u64) -> Vec<(u32, crate::room_keys::RoomKeyMsg)> {
        self.items
            .iter()
            .filter(|(seq, _, m)| *seq > since && m.copies.iter().any(|(id, _)| *id == member))
            .map(|(_, giver, m)| {
                let copies = m.copies.iter().map(|(id, c)| (*id, if *id == member { c.clone() } else { Vec::new() })).collect();
                (*giver, crate::room_keys::RoomKeyMsg { header: m.header.clone(), signature: m.signature.clone(), copies })
            })
            .collect()
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = MAILBOX_MAGIC.to_vec();
        for (seq, giver, m) in &self.items {
            out.extend_from_slice(&mail_record(*seq, *giver, m));
        }
        out
    }

    /// The mailbox kept on disk; what does not read ends it (members ask
    /// again with `KeyAsk`).
    fn load(path: &std::path::Path) -> Self {
        let mut mb = Mailbox::default();
        let Ok(data) = std::fs::read(path) else { return mb };
        if data.get(..8) != Some(MAILBOX_MAGIC.as_slice()) {
            return mb;
        }
        let mut pos = 8;
        while let Some(head) = data.get(pos..pos + 16) {
            let seq = u64::from_be_bytes(head[..8].try_into().unwrap_or_default());
            let giver = u32::from_be_bytes(head[8..12].try_into().unwrap_or_default());
            let n = u32::from_be_bytes(head[12..16].try_into().unwrap_or_default()) as usize;
            let Some(Ok(m)) = data.get(pos + 16..(pos + 16).saturating_add(n)).map(crate::room_keys::RoomKeyMsg::decode) else { break };
            pos += 16 + n;
            mb.take(seq, giver, m, false);
        }
        // A tail that does not read (a crash mid-append) is written over on
        // the next save; appended after it, new records would never read back.
        mb.dropped = if pos == data.len() { 0 } else { usize::MAX };
        mb.dirty = pos != data.len();
        mb
    }
}

/// What the host's own UI asks of Home.
enum HomeCall {
    Get,
    Act { block: u64, act: crate::home_data::HomeAct },
    Edit { base: u64, ops: Vec<crate::home::HomeOp> },
    Replace(Box<crate::home::Home>),
}

/// A connection's UDP bind key (see [`crate::channel::Keys::bind`]), set by
/// its reader thread once the channel opens.
pub(crate) type BindCell = Arc<std::sync::OnceLock<[u8; 32]>>;

struct Conn {
    tx: crate::netloop::ConnTx,
    closer: Option<TcpStream>,
    /// Keys this session's UDP voice binds.
    bind: BindCell,
    nonce: [u8; 32],
    /// The key a joining device seals its invite to, made for this connection.
    box_key: Arc<crate::seal::BoxKey>,
    leaf: Option<u32>,
    public_key: Option<Vec<u8>>,
    /// `public_key` as a fingerprint, worked out once at join or auth.
    fingerprint: Option<String>,
    accepted_at: Instant,
    /// Shared with the reader thread. False until join or auth sets the leaf.
    large_frames: Arc<AtomicBool>,
    /// Payload bytes waiting to be written to this peer. Shared with the writer thread.
    queued: Arc<AtomicUsize>,
    /// Held until join or auth succeeds; see [`Pending`].
    pending: Option<PendingSlot>,
    /// The rooms this device shows, once it says (`None`: everything).
    watch: std::cell::RefCell<Option<Watch>>,
    /// It has made its one join or sign-in.
    attempted: bool,
    #[cfg(any(debug_assertions, feature = "ci-hooks"))]
    tamper: Option<Tamper>,
}

/// What a device watches, and its unread counts for rooms it does not.
#[derive(Default)]
struct Watch {
    rooms: std::collections::HashSet<u32>,
    /// room -> (unread, mentions this member)
    unread: std::collections::BTreeMap<u32, (u32, bool)>,
    /// Counts changed since they were last sent.
    dirty: bool,
}

/// Who a message mentions, as the host can tell: by member id from a sealed
/// header, or from a bot's plaintext.
enum Mentioned {
    Ids { everyone: bool, ids: Vec<u32> },
    Text(crate::bots::Mentions),
}

impl Mentioned {
    fn names(&self, id: u32, fingerprint: &str, name: &str) -> bool {
        match self {
            Mentioned::Ids { everyone, ids } => *everyone || ids.contains(&id),
            Mentioned::Text(m) => crate::e2e::mentions_member(m, fingerprint, name),
        }
    }
}

/// Whether a message counts as unread, and the mentions in it.
fn unread_kind(payload: &[u8]) -> Option<Mentioned> {
    if payload.get(4) == Some(&protocol::APP_SEALED) {
        let e = crate::sealed::Envelope::decode(payload).ok()?;
        return (e.kind == crate::sealed::KIND_POST).then_some(Mentioned::Ids { everyone: e.everyone, ids: e.mentions });
    }
    let payload = plain_body(payload);
    match payload.get(4).copied() {
        Some(protocol::APP_TEXT) => match protocol::decode_app_payload(payload) {
            Ok(protocol::AppPayload::Text { text, .. }) => Some(Mentioned::Text(crate::bots::parse_mentions(&text))),
            _ => None,
        },
        Some(protocol::APP_STICKER) => Some(Mentioned::Text(crate::bots::Mentions::default())),
        Some(protocol::APP_BOT) => match protocol::decode_app_payload(payload) {
            Ok(protocol::AppPayload::Bot(crate::bots::BotPayload::Rich(m))) => Some(Mentioned::Text(crate::bots::parse_mentions(&m.text))),
            _ => None,
        },
        _ => None,
    }
}

/// What the host will hold for one peer that is not reading. Past this the
/// session is closed: a member that stops reading must not be able to make
/// the host keep everything it would have sent. Two of the largest frames;
/// with thousands of members, a few hundred slow ones must not take
/// gigabytes.
const MAX_QUEUED_BYTES: usize = 2 * crate::frame::MAX_PAYLOAD;
/// What one member may pass on to everyone else each second, file pieces
/// aside, and in one burst: enough for the largest whole-message file.
const APP_RELAY_BYTES_PER_SEC: u64 = 256 * 1024;
/// The largest file piece the host relays: four times what apps send, plus room for framing.
const MAX_RELAYED_CHUNK: usize = 4 * transfer::DEFAULT_CHUNK_SIZE as usize + 4096;
const APP_RELAY_BURST: u64 = 2 * PREAUTH_MAX_PAYLOAD as u64;

/// How much of each kind of event, host or client, waits for the program
/// using it. Past this new events are dropped: a member must not be able to
/// grow memory without bound by sending faster than the program reads, and
/// some programs (the command-line host) never read some of these at all.
/// Files carry their bytes, so they get the fewest places.
pub const CHAT_QUEUE: usize = 4096;
pub const FILE_QUEUE: usize = 32;
pub const PROFILE_QUEUE: usize = 256;
pub const SPACE_QUEUE: usize = 4096;

/// A kept file on its way to a member, or to the host's own member (no connection).
struct Giving {
    conn: Option<u64>,
    member: u32,
    plan: crate::filestore::Plan,
    next: u32,
}

/// How fast one member is given kept files; three at once share the host's whole pace.
const GIVE_BYTES_PER_SEC: u64 = 8 * 1024 * 1024;
const GIVE_BURST: u64 = 4 * 1024 * 1024;
/// Files one member is given at a time: more asked for wait until they ask again.
const MAX_GIVING: usize = 32;
/// A peer with this much waiting is not given more: a person's chat and voice come first.
const GIVE_WHILE_QUEUED: usize = 2 * 1024 * 1024;

/// Queue a frame for a peer. False when the peer is gone or too far behind.
fn conn_push(c: &Conn, frame: WireFrame) -> bool {
    #[cfg(any(debug_assertions, feature = "ci-hooks"))]
    if let Some(t) = &c.tamper {
        let frames = t.lock().map(|mut f| f(c.leaf, frame)).unwrap_or_default();
        return frames.into_iter().all(|f| conn_push_now(c, f));
    }
    conn_push_now(c, frame)
}

fn conn_push_now(c: &Conn, frame: WireFrame) -> bool {
    let n = frame.payload.len();
    if c.queued.load(Ordering::SeqCst).saturating_add(n) > MAX_QUEUED_BYTES {
        if let Some(sock) = &c.closer {
            let _ = sock.shutdown(std::net::Shutdown::Both);
        }
        return false;
    }
    c.queued.fetch_add(n, Ordering::SeqCst);
    if c.tx.send(frame).is_err() {
        c.queued.fetch_sub(n, Ordering::SeqCst);
        return false;
    }
    true
}

// This file has a single writer. A separate reservation stays durable when the GUI
// saves host-settings.txt independently of the running host.
struct RoomIdReservations {
    path: PathBuf,
    last: u32,
}

impl RoomIdReservations {
    fn open(path: PathBuf) -> Result<Self> {
        let last = match std::fs::read_to_string(&path) {
            Ok(text) => text.trim().parse::<u32>().ok().filter(|id| *id >= 3)
                .ok_or_else(|| Error::storage("invalid host node ID reservation"))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => 2,
            Err(error) => return Err(Error::storage(format!("host node ID reservation: {error}"))),
        };
        Ok(Self { path, last })
    }

    fn reserve_through(&mut self, id: u32) -> Result<()> {
        if id > self.last {
            atomic_write(&self.path, format!("{id}\n").as_bytes())?;
            self.last = id;
        }
        Ok(())
    }
}

struct HostCore {
    dir: DataDir,
    advertise: String,
    local_addr: SocketAddr,
    identity: DeviceIdentity,
    /// This space's id (an existing space keeps its old MLS group id).
    space_id: Vec<u8>,
    /// Who is in the space: the host and every active member, by id.
    roster: crate::members::MemberBook,
    /// The next member id. Ids are never reused.
    next_member_id: u32,
    /// The host's own member id ([`HOST_MEMBER_ID`]).
    self_id: u32,
    invites: InviteStore,
    admitted: Vec<Admitted>,
    messages: AppendLog,
    conns: HashMap<u64, Conn>,
    conn_live: Arc<ConnLimit>,
    control_seq: u64,
    app_seq: u64,
    chat_tx: Sender<ChatMessage>,
    file_tx: Sender<FileMessage>,
    profile_tx: Sender<ProfileUpdate>,
    display_names: std::collections::HashMap<String, String>,
    scan_enabled: bool,
    scan_bin: Option<std::path::PathBuf>,
    /// Started the first time a file needs scanning.
    scan_worker: Option<crate::scan::ScanWorker>,
    /// Pace of this device's own file pieces.
    chunk_pace: crate::screen::ByteBudget,
    /// What is relayed of each member's file pieces.
    chunk_relay: HashMap<u32, crate::screen::ByteBudget>,
    /// What is relayed of each member's voice.
    voice_relay: HashMap<u32, crate::screen::ByteBudget>,
    node: NodeKind,
    udp_tx: Sender<UdpSend>,
    udp_peers: HashMap<u32, SocketAddr>,
    /// When each bound voice address was last heard from (bind or voice).
    udp_seen: HashMap<u32, Instant>,
    /// The cookie sent to an address that bound but has not yet shown it
    /// receives what is sent there.
    udp_cookies: HashMap<u32, (SocketAddr, [u8; 8])>,
    /// Each session's last accepted UDP bind sequence number.
    udp_bind_seq: HashMap<u32, u64>,
    /// The tag key of each member whose binds ask for tagged datagrams.
    udp_mac: HashMap<u32, [u8; 32]>,
    /// Sockets of removed members, closed once their notice is sent; shut
    /// here after a grace period in case the peer never reads it.
    lingering: Vec<(Instant, TcpStream)>,
    leaf_to_conn: HashMap<u32, u64>,
    impair: Impair,
    rng: u64,
    delayed: Vec<DelayedVoice>,
    voice: Option<VoiceLink>,
    /// The host's own voice keys while its voice runs, as on any device.
    voice_keys: Option<crate::voice_keys::Keyring>,
    xfer: TransferManager,
    space_tx: Sender<SpaceEvent>,
    /// Whole frames of shares this device is a viewer of, for the UI.
    screen_tx: Sender<crate::screen::ScreenFrame>,
    screen_asm: crate::screen::Assembler,
    /// Shares in progress, by sharer leaf, with each sharer's byte budget.
    screens: HashMap<u32, (crate::screen::StreamInfo, crate::screen::ByteBudget)>,
    /// Who was in the host's own voice room at the last look (as `voice_peers` on a member's
    /// device): someone new while the host shares to the room is told about the share again.
    voice_peers: std::collections::BTreeSet<u32>,
    host_settings: HostSettings,
    room_ids: RoomIdReservations,
    game: GameIndex,
    /// Voice-room membership for connected (and recently connected) leaves.
    leaf_room: VoiceSeats,
    /// Text-room membership (one text room per member).
    leaf_text: HashMap<u32, u32>,
    bot_rate: crate::bots::SlotLimiter,
    /// Chat-rate limit for every member. File chunks are not counted.
    member_rate: crate::bots::SlotLimiter,
    /// Messages people read (text, stickers, cards, files, previews), per member.
    message_rate: crate::bots::SlotLimiter,
    /// Bytes each member has passed on to others, file pieces aside.
    app_relay: HashMap<u32, crate::screen::ByteBudget>,
    /// (member, room) whose last message in a slow room already had its preview.
    slow_preview: std::collections::HashSet<(u32, u32)>,
    /// Who wrote each recent message, by fingerprint. Not by leaf: MLS gives
    /// a removed member's leaf to the next person who joins, who must not
    /// inherit the right to change the removed member's messages.
    rich_authors: HashMap<crate::bots::MessageId, String>,
    rich_order: std::collections::VecDeque<crate::bots::MessageId>,
    /// Each offered transfer's sender and room (`None` for a game file, which
    /// is for everyone), learned from its manifest, so its chunks and
    /// controls reach only the people who may see that room.
    xfer_routes: XferRoutes,
    xfer_order: std::collections::VecDeque<crate::transfer::TransferId>,
    /// When each game file was last offered to the group on request.
    game_offered: HashMap<String, Instant>,
    audit: crate::bot_audit::AuditLog,
    /// Bots that run inside the host (recipes, rules, Lua).
    hostbots: crate::hostbots::Engine,
    /// When host bots' saved values were last written.
    hostbots_flushed: Instant,
    /// Carries out host bots' web requests, started on the first one.
    bot_web: Option<crate::botweb::Worker>,
    /// How the web worker hands answers back to the core.
    core_tx: Option<Sender<Event>>,
    /// Puts received files together, one after another, started on the first.
    xfer_finish: Option<Sender<XferFinish>>,
    /// Web requests each bot has waiting.
    bot_web_waiting: HashMap<u32, u32>,
    /// Web requests from all bots this minute: (minute, count).
    bot_web_minute: (u64, u32),
    /// The room and role state every connected device has now, so a change
    /// goes out as only what changed (protocol 2). `None`: never sent.
    sent_rooms: Option<RoomState>,
    sent_roles: Option<crate::roles::RoleState>,
    /// What was said in each text room, for members to fetch.
    chat_store: crate::chatstore::ChatStore,
    /// The files of rooms with history, sealed, and who is being given which.
    files: crate::filestore::FileStore,
    giving: std::collections::VecDeque<Giving>,
    /// What the host gives of kept files, in all and to each member.
    give_pace: crate::screen::ByteBudget,
    give_paces: HashMap<u32, crate::screen::ByteBudget>,
    /// When old messages were last pruned.
    chat_pruned: Instant,
    /// History requests, per member: reading the store costs disk.
    history_rate: crate::bots::SlotLimiter,
    /// Member-list requests, per member.
    roster_rate: crate::bots::SlotLimiter,
    /// Display name and avatar changes, per member.
    profile_rate: crate::bots::SlotLimiter,
    /// When each (viewer, sharer) pair last had a stand-alone picture asked for.
    keyframe_asks: HashMap<(u32, u32), Instant>,
    /// Bots' messages to members who were not connected: (when, bot,
    /// payload), delivered when they sign in. Kept in memory, a day at most.
    held_whispers: HashMap<u32, Vec<(Instant, u32, Vec<u8>)>>,
    /// Deletes and edits of rooms whose history someone asked for.
    room_changes: HashMap<u32, RoomChanges>,
    /// The host member's own room keys (protocol 3): it reads every room
    /// when run from the desktop app, and a headless one only rooms opened
    /// to its bots.
    keys: crate::e2e::Keys,
    /// Room keys kept for members ([`Mailbox`]), on disk.
    mailbox: Mailbox,
    mailbox_saved: Instant,
    /// When the host member's keys were last ticked ([`KEY_TICK_EVERY`]).
    keys_ticked: Instant,
    /// Each text room's readers as last sent, with its version.
    readers: HashMap<u32, (u64, Readers)>,
    /// Who may read what changed: worked out again at the next tick.
    readers_dirty: bool,
    /// Room keys each member passed on, against their own budget.
    key_relay: HashMap<u32, crate::screen::ByteBudget>,
    /// Key requests (asks, chains, reader lists), per member.
    key_rate: crate::bots::SlotLimiter,
    keys_get_rate: crate::bots::SlotLimiter,
    /// Host bots' device keys: their plaintext posts are signed with them.
    host_bot_keys: HashMap<u32, Arc<DeviceIdentity>>,
    /// The sealed message whose inside is being handled now: its id, and
    /// whether it mentions the host's own member.
    opened: Option<(crate::bots::MessageId, bool)>,
    /// Each member's newest signed name and avatar times.
    profile_clock: crate::e2e::ProfileClock,
    #[cfg(any(debug_assertions, feature = "ci-hooks"))]
    tamper: Option<Tamper>,
    #[cfg(any(debug_assertions, feature = "ci-hooks"))]
    heard: Option<Heard>,
    /// When each member last wrote in each slow-mode room.
    slow_last: HashMap<(u32, u32), Instant>,
    /// New members in the last minute, for the space and per invite.
    recent_joins: std::collections::VecDeque<Instant>,
    invite_joins: HashMap<[u8; 16], std::collections::VecDeque<Instant>>,
    /// When unread counts last went out.
    unread_sent: Instant,
    /// The space's Home, and the objects each recent edit touched (to
    /// merge edits made against an older version).
    home: crate::home::Home,
    home_log: std::collections::VecDeque<(u64, Vec<u64>)>,
    /// Each role's view of the current version, as sent.
    home_views: HashMap<(u32, bool), String>,
    /// The view of Home each member was last sent (see [`HostCore::send_home`]).
    home_sent: HashMap<u32, (u32, bool)>,
    /// Home's live data: stored acts per block, folded on first use.
    home_store: crate::chatstore::ChatStore,
    home_blocks: HashMap<u64, crate::home_data::BlockState>,
    /// Blocks whose data changed since devices were last told.
    home_dirty: std::collections::BTreeSet<u64>,
    /// Acts stored per block since its last snapshot.
    home_acts: HashMap<u64, u32>,
    /// Edits made against a version below this are not merged: it is the
    /// version at start and after an import, whose history is not kept.
    home_floor: u64,
    /// Home acts and data fetches per member, and fetches of Home itself.
    home_rate: crate::bots::SlotLimiter,
    home_get_rate: crate::bots::SlotLimiter,
    home_data_rate: crate::bots::SlotLimiter,
}

/// A block's log is folded into one snapshot record after this many acts,
/// so its file stays small and a restart reads little.
const HOME_COMPACT_EVERY: u32 = 1000;

/// Edits kept to merge against.
const HOME_LOG: usize = 128;
/// Home data reads a member may make at once: a whole Home's worth of blocks, and the values.
const HOME_DATA_BURST: f64 = (crate::home::MAX_BLOCKS + 16) as f64;

/// Load Home, or make the starter one. A Home that does not read is kept
/// aside (`home.fsh.broken`), not lost, and the starter takes its place.
fn load_home(dir: &DataDir) -> (crate::home::Home, Option<String>) {
    let path = dir.home_file();
    match std::fs::read_to_string(&path) {
        Ok(text) => match crate::home::Home::parse(&text) {
            Ok(h) => (h, None),
            Err(e) => {
                let _ = std::fs::rename(&path, path.with_extension("fsh.broken"));
                let h = crate::home::Home::starter();
                let _ = save_home(dir, &h);
                (h, Some(format!("Home did not read ({e}); kept as home.fsh.broken, and a new one started")))
            }
        },
        Err(_) => {
            let h = crate::home::Home::starter();
            let _ = save_home(dir, &h);
            (h, None)
        }
    }
}

fn save_home(dir: &DataDir, home: &crate::home::Home) -> Result<()> {
    let path = dir.home_file();
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    atomic_write(&path, home.format().as_bytes())
}

/// A game file asked for again within this is not offered again.
const GAME_OFFER_EVERY: Duration = Duration::from_secs(30);

/// Transfers whose room the host remembers. An older one forgotten is sent
/// again by its sender on resume, which re-offers the manifest.
const MAX_XFER_ROUTES: usize = 4096;
/// Routes one member's transfers may hold, so one member cannot push out everyone else's.
const MAX_XFER_ROUTES_PER_OWNER: usize = 32;

/// Voice relayed per member, generous for the best quality FreeSpeak sends (96 kbit/s).
const VOICE_RELAY_BYTES_PER_SEC: u64 = 64 << 10;

/// One member's voice relay budget: the rate above, with two seconds of burst.
fn voice_budget() -> crate::screen::ByteBudget {
    crate::screen::ByteBudget::new(VOICE_RELAY_BYTES_PER_SEC, 2 * VOICE_RELAY_BYTES_PER_SEC)
}

/// Whether a message stored at `at` (seconds, 0: before dates were kept) is
/// past a retention of `days` (0: kept for good) at time `now`.
fn past_retention(at: u64, days: u32, now: u64) -> bool {
    days != 0 && at != 0 && at < now.saturating_sub(u64::from(days) * 86_400)
}

type XferRoutes = HashMap<TransferId, (u32, Option<u32>)>;

/// Record that `owner` offered transfer `id` in `room`; false when the id is someone else's.
/// A full owner forgets their own oldest route; only a full table forgets the oldest of all.
fn remember_route(order: &mut std::collections::VecDeque<TransferId>, routes: &mut XferRoutes, id: TransferId, owner: u32, room: Option<u32>) -> bool {
    match routes.get(&id) {
        Some((o, _)) if *o != owner => return false,
        Some(_) => {}
        None => {
            let is_mine = |t: &TransferId| routes.get(t).is_some_and(|(o, _)| *o == owner);
            let evict = if order.iter().filter(|t| is_mine(t)).count() >= MAX_XFER_ROUTES_PER_OWNER {
                order.iter().position(is_mine)
            } else {
                (order.len() >= MAX_XFER_ROUTES).then_some(0)
            };
            if let Some(old) = evict.and_then(|i| order.remove(i)) {
                routes.remove(&old);
            }
            order.push_back(id);
        }
    }
    routes.insert(id, (owner, room));
    true
}

/// A room's readers, each with the box key they were last listed with.
type Readers = std::collections::BTreeMap<u32, Vec<u8>>;

/// Who an application message goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    /// Every member.
    All,
    /// Members who may view this room.
    Room(u32),
    /// Nobody: a chunk or control for a transfer the host does not know,
    /// or a chunk from someone other than the one who offered it.
    Drop,
}

pub struct HostHandle {
    ev_tx: Sender<Event>,
    chat_rx: Receiver<ChatMessage>,
    file_rx: Receiver<FileMessage>,
    profile_rx: Receiver<ProfileUpdate>,
    space_rx: Receiver<SpaceEvent>,
    screen_rx: Receiver<crate::screen::ScreenFrame>,
    pub local_addr: SocketAddr,
    pub data_dir: PathBuf,
    shutdown: Arc<AtomicBool>,
    /// Dropped on shutdown: the accept loops waiting on it wake at once.
    wake: std::sync::Mutex<Option<Sender<()>>>,
    /// Ends (disconnects) once every thread holding one of the host's sockets has let it go.
    sockets_gone: Receiver<()>,
    /// Ends once the reach loop has stopped and taken back the router's forwarding.
    reach_gone: Receiver<()>,
    /// The UDP sockets' own ports, poked on shutdown so a read waiting on them returns.
    udp_ports: Vec<SocketAddr>,
    voice_decoded: std::sync::Mutex<Option<Receiver<crate::voice::DecodedFrame>>>,
    voice_stats: std::sync::Mutex<Option<std::sync::Arc<VoiceStats>>>,
    reach: Arc<std::sync::Mutex<Reachability>>,
    /// The app's own relay, when it runs ([`HostHandle::set_app_relay`]).
    app_relay: Arc<std::sync::Mutex<Option<AppRelay>>>,
    /// Whether this hub's settings put it on the app's relay (`relay_here`).
    app_relay_wanted: Arc<AtomicBool>,
    /// What this hub's settings let the reach loop open now ([`ReachWanted`]).
    reach_wanted: Arc<ReachWanted>,
}

/// What a hub's settings let it open to the internet, read live by the reach
/// loop, so turning a setting off takes back what it opened.
#[derive(Default)]
struct ReachWanted {
    /// Ask the router to forward the port and open IPv6 (`open_router_port`).
    router: AtomicBool,
    /// Any way in from the internet is on (the router, the app's relay or a
    /// relay): only then do invites carry the public and IPv6 routes.
    internet: AtomicBool,
}

impl ReachWanted {
    fn set(&self, s: &HostSettings) {
        self.router.store(s.open_router_port, Ordering::SeqCst);
        self.internet.store(s.open_router_port || s.relay_here || !s.relay.trim().is_empty(), Ordering::SeqCst);
    }
}

/// The app's own relay as a hub sees it: where to register (this machine),
/// and the addresses people outside reach it at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppRelay {
    pub dial: String,
    pub advertised: Vec<String>,
}

/// How the host can be reached right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reachability {
    /// What the router said about forwarding the port.
    pub router: crate::portmap::Reach,
    /// The relay this host is set to use, if any, and whether it is
    /// registered there now.
    pub relay: Option<String>,
    pub relay_up: bool,
    /// Whether this hub is registered at the app's own relay now.
    pub app_relay_up: bool,
    /// Whether people can reach this host directly over IPv6.
    pub ipv6: crate::portmap::Reach6,
    /// The routes new invites carry, in the order they are tried.
    pub routes: String,
}

impl HostHandle {
    /// Queue a page for the local host member, through the same room history and keys
    /// a remote reader uses. The reply arrives as a space event.
    pub fn request_history(&self, room: u32, before: u64, limit: u16) -> Result<()> {
        self.ev_tx.send(Event::LocalHistory { room, before, limit: limit.min(100) }).map_err(|_| Error::Closed)
    }

    /// How this host can be reached right now: the router, the relay, and
    /// the routes new invites carry.
    pub fn reachability(&self) -> Reachability {
        self.reach.lock().map(|r| r.clone()).unwrap_or_else(|e| e.into_inner().clone())
    }

    /// Puts this hub on the app's relay (`Some`), or takes it off. It registers
    /// only while its own settings ask for it too ([`HostHandle::wants_app_relay`]).
    pub fn set_app_relay(&self, relay: Option<AppRelay>) {
        *self.app_relay.lock().unwrap_or_else(|e| e.into_inner()) = relay;
    }

    /// Whether this hub's settings put it on the app's relay.
    pub fn wants_app_relay(&self) -> bool {
        self.app_relay_wanted.load(Ordering::SeqCst)
    }

    pub fn issue_invite(&self, ttl_secs: u64, max_uses: u32) -> Result<Invite> {
        self.issue_member_invite(ttl_secs, max_uses, true)
    }

    /// Sign a share link without replacing the hub's default invite file.
    pub fn issue_share_invite(&self, ttl_secs: u64, max_uses: u32) -> Result<Invite> {
        self.issue_member_invite(ttl_secs, max_uses, false)
    }

    fn issue_member_invite(&self, ttl_secs: u64, max_uses: u32, save_as_default: bool) -> Result<Invite> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::IssueInvite {
                ttl_secs,
                max_uses,
                save_as_default,
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    /// Get the hub's reusable member invite for its current advertised routes.
    pub fn permanent_invite(&self) -> Result<Invite> {
        self.issue_share_invite(u64::MAX, u32::MAX)
    }

    pub fn revoke(&self, id: [u8; 16]) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::Revoke { id: Some(id), reply: tx })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    /// Revoke every invite this hub has issued: nobody new can join until
    /// it issues another. Members stay.
    pub fn revoke_all_invites(&self) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx.send(Event::Revoke { id: None, reply: tx }).map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10)).map_err(|_| Error::Timeout)?
    }

    /// Test builds: play a hostile host. `f` sees every frame on its way to
    /// a member (`None`: not signed in yet) and returns what goes instead.
    #[cfg(any(debug_assertions, feature = "ci-hooks"))]
    pub fn set_tamper(&self, f: Option<Tamper>) -> Result<()> {
        self.ev_tx.send(Event::SetTamper(f)).map_err(|_| Error::Closed)
    }

    /// Test builds: `f` sees every application frame a device sends the host.
    #[cfg(any(debug_assertions, feature = "ci-hooks"))]
    pub fn set_heard(&self, f: Option<Heard>) -> Result<()> {
        self.ev_tx.send(Event::SetHeard(f)).map_err(|_| Error::Closed)
    }

    pub fn send_chat(&self, text: &str) -> Result<WireFrame> {
        self.send_chat_in(text, GENERAL_TEXT_ROOM_ID)
    }

    pub fn send_chat_in(&self, text: &str, room_id: u32) -> Result<WireFrame> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::SendChat {
                text: text.to_string(),
                room_id,
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    pub fn join_room(&self, room_id: u32) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::JoinRoom { room_id, reply: tx })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    pub fn apply_room_op(&self, op: RoomOp) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::RoomOp { op, reply: tx })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    pub fn apply_mod_op(&self, op: ModOp) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::ModOp { op, reply: tx })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    pub fn issue_bot_invite(&self, ttl_secs: u64, max_uses: u32) -> Result<Invite> {
        self.issue_bot_invite_with_scopes(ttl_secs, max_uses, crate::bots::SCOPE_DEFAULT)
    }

    /// Issue a bot invite with the scopes the host has explicitly approved.
    pub fn issue_bot_invite_with_scopes(
        &self,
        ttl_secs: u64,
        max_uses: u32,
        scopes: u32,
    ) -> Result<Invite> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::IssueBotInvite {
                ttl_secs,
                max_uses,
                scopes,
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    /// Instant kill switch: mute, ban, and record an audit entry.
    pub fn stop_bot(&self, fingerprint: &str) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::StopBot {
                fingerprint: fingerprint.to_string(),
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    pub fn set_bot_scopes(&self, fingerprint: &str, scopes: u32) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::SetBotScopes {
                fingerprint: fingerprint.to_string(),
                scopes,
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    /// Add a host bot (with `config.id` 0) or change one. It becomes a
    /// member of the space with the `bot` label, these bot scopes and this
    /// role, and starts at once. Returns its member id. A recipe, rule or
    /// script that does not load is refused with what is wrong.
    pub fn put_host_bot(&self, config: crate::hostbots::BotConfig, scopes: u32, role: u32) -> Result<u32> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::HostBotPut { config: Box::new(config), scopes, role, reply: tx })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(15)).map_err(|_| Error::Timeout)?
    }

    /// Remove a host bot: it leaves the space, and its rules, script and
    /// saved values are deleted.
    pub fn remove_host_bot(&self, id: u32) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx.send(Event::HostBotRemove { id, reply: tx }).map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(15)).map_err(|_| Error::Timeout)?
    }

    /// The space's whole Home, as the host keeps it.
    pub fn home(&self) -> Result<crate::home::Home> {
        self.home_call(HomeCall::Get).and_then(|(_, h)| h.ok_or(Error::Closed))
    }

    /// Change Home as its host (who may always). `base` is the version the
    /// change was made against. Returns the new version.
    pub fn edit_home(&self, base: u64, ops: Vec<crate::home::HomeOp>) -> Result<u64> {
        self.home_call(HomeCall::Edit { base, ops }).map(|(v, _)| v)
    }

    /// A Home block's live data as the host sees it.
    pub fn home_data(&self, block: u64) -> Result<crate::home_data::BlockView> {
        let (tx, rx) = unbounded();
        self.ev_tx.send(Event::HomeView { block, reply: tx }).map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(15)).map_err(|_| Error::Timeout)?
    }

    /// Act on a Home block as the host (post, publish a value, …).
    pub fn home_act(&self, block: u64, act: crate::home_data::HomeAct) -> Result<u64> {
        self.home_call(HomeCall::Act { block, act }).map(|(v, _)| v)
    }

    /// Replace Home whole (importing a `home.fsh`). Returns the new version.
    pub fn replace_home(&self, home: crate::home::Home) -> Result<u64> {
        self.home_call(HomeCall::Replace(Box::new(home))).map(|(v, _)| v)
    }

    fn home_call(&self, op: HomeCall) -> Result<(u64, Option<crate::home::Home>)> {
        let (tx, rx) = unbounded();
        self.ev_tx.send(Event::HomeOp { op, reply: tx }).map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(15)).map_err(|_| Error::Timeout)?
    }

    /// Turn a host bot on (clearing a pause) or off.
    pub fn enable_host_bot(&self, id: u32, on: bool) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx.send(Event::HostBotEnable { id, on, reply: tx }).map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(15)).map_err(|_| Error::Timeout)?
    }

    /// Every host bot, with its rules in plain words and whether it is paused.
    pub fn host_bots(&self) -> Result<Vec<crate::hostbots::BotStatus>> {
        let (tx, rx) = unbounded();
        self.ev_tx.send(Event::HostBotList { reply: tx }).map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10)).map_err(|_| Error::Timeout)
    }

    pub fn bot_audit_recent(&self, limit: usize) -> Result<Vec<crate::bot_audit::AuditEntry>> {
        crate::bot_audit::AuditLog::open(
            crate::paths::DataDir::new(self.data_dir.clone()).bot_audit(),
        )
        .recent(limit)
    }

    pub fn send_bot(&self, payload: crate::bots::BotPayload) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_bot(&payload)?)
    }

    pub fn send_rich(&self, msg: crate::bots::RichMessage) -> Result<WireFrame> {
        self.send_bot(crate::bots::BotPayload::Rich(msg))
    }

    pub fn send_callback(&self, cb: crate::bots::Callback) -> Result<WireFrame> {
        self.send_bot(crate::bots::BotPayload::Callback(cb))
    }

    pub fn send_payload(&self, payload: Vec<u8>) -> Result<WireFrame> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::SendPayload { payload, reply: tx })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(15))
            .map_err(|_| Error::Timeout)?
    }

    /// Announce, stop, or ask for a full picture of a screen share.
    pub fn send_screen_op(&self, op: crate::screen::ScreenOp) -> Result<()> {
        self.send_payload(protocol::encode_app_screen(&op)).map(|_| ())
    }

    /// Send one encoded frame of a share this device announced, or with
    /// `FLAG_AUDIO` one packet of its sound.
    pub fn send_screen_frame(
        &self,
        stream_id: crate::screen::StreamId,
        frame_no: u32,
        flags: u8,
        data: Vec<u8>,
    ) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::ScreenFrame { stream_id, frame_no, flags, data, reply: tx })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(15)).map_err(|_| Error::Timeout)?
    }

    /// A sender for the thread that captures and encodes a share.
    pub fn screen_sender(&self) -> crate::screen::ScreenSender {
        let (ops, frames) = (self.ev_tx.clone(), self.ev_tx.clone());
        crate::screen::ScreenSender::new(
            move |op| {
                let (tx, rx) = unbounded();
                ops.send(Event::SendPayload { payload: protocol::encode_app_screen(&op), reply: tx })
                    .map_err(|_| Error::Closed)?;
                rx.recv_timeout(Duration::from_secs(15)).map_err(|_| Error::Timeout)?.map(|_| ())
            },
            move |stream_id, frame_no, flags, data| {
                let (tx, rx) = unbounded();
                frames
                    .send(Event::ScreenFrame { stream_id, frame_no, flags, data, reply: tx })
                    .map_err(|_| Error::Closed)?;
                rx.recv_timeout(Duration::from_secs(15)).map_err(|_| Error::Timeout)?
            },
        )
    }

    /// The next whole frame of a share this device is watching, if one is ready.
    pub fn try_recv_screen(&self) -> Option<crate::screen::ScreenFrame> {
        self.screen_rx.try_recv().ok()
    }

    pub fn send_file(&self, name: &str, bytes: &[u8]) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_file(name, bytes)?)
    }

    pub fn send_avatar_png(&self, png: &[u8]) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_avatar(png)?)
    }

    pub fn send_display_name(&self, name: &str) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_display_name(name)?)
    }

    /// Choose which offered files this device takes without being asked.
    pub fn set_auto_receive(&self, auto: transfer::AutoReceive) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::SetAutoReceive { auto, reply: tx })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| Error::Timeout)?
    }

    pub fn set_scan(&self, enabled: bool, bin: Option<std::path::PathBuf>) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::SetScan {
                enabled,
                bin,
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| Error::Timeout)?
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Option<ChatMessage> {
        self.chat_rx.recv_timeout(timeout).ok()
    }

    pub fn try_recv(&self) -> Option<ChatMessage> {
        self.chat_rx.try_recv().ok()
    }

    pub fn try_recv_file(&self) -> Option<FileMessage> {
        self.file_rx.try_recv().ok()
    }

    pub fn recv_file_timeout(&self, timeout: Duration) -> Option<FileMessage> {
        self.file_rx.recv_timeout(timeout).ok()
    }

    pub fn try_recv_profile(&self) -> Option<ProfileUpdate> {
        self.profile_rx.try_recv().ok()
    }

    pub fn recv_profile_timeout(&self, timeout: Duration) -> Option<ProfileUpdate> {
        self.profile_rx.recv_timeout(timeout).ok()
    }

    pub fn remove(&self, leaf: u32) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::Remove { leaf, reply: tx })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    /// Read the current catalog and seats without relying on previously queued updates.
    pub fn room_snapshot(&self) -> Result<RoomState> {
        let (tx, rx) = unbounded();
        self.ev_tx.send(Event::RoomSnapshot { reply: tx }).map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(5)).map_err(|_| Error::Timeout)
    }

    pub fn snapshot(&self) -> Result<HostSnapshot> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::Snapshot { reply: tx })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    /// Close every client TCP socket without shutting the host down.
    /// Admitted members stay in the MLS group and can Auth again.
    pub fn drop_clients(&self) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::DropClients { reply: tx })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = self.ev_tx.send(Event::Shutdown);
        // Wake whatever waits on the host's sockets, then give them a moment to close, so
        // the space can be opened again on the same port straight away.
        drop(self.wake.lock().ok().and_then(|mut w| w.take()));
        if let Ok(poke) = UdpSocket::bind(if self.udp_ports.iter().any(SocketAddr::is_ipv6) { "[::]:0" } else { "0.0.0.0:0" }) {
            for at in &self.udp_ports {
                let _ = poke.send_to(&[], at);
            }
        }
        let until = Instant::now() + SOCKETS_GONE_WAIT;
        while let Err(crossbeam_channel::RecvTimeoutError::Timeout) =
            self.sockets_gone.recv_timeout(until.saturating_duration_since(Instant::now()))
        {
            if Instant::now() >= until {
                break;
            }
        }
        // So the router hears the forwarding taken back before the app quits; bounded,
        // since a router that does not answer cannot hold the quit up.
        let _ = self.reach_gone.recv_timeout(REACH_GONE_WAIT);
    }

    pub fn start_voice(&self, cfg: VoiceConfig) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::StartVoice { cfg, reply: tx })
            .map_err(|_| Error::Closed)?;
        let (decoded, stats) = rx
            .recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)??;
        if let Ok(mut guard) = self.voice_decoded.lock() {
            *guard = Some(decoded);
        }
        if let Ok(mut guard) = self.voice_stats.lock() {
            *guard = Some(stats);
        }
        Ok(())
    }

    /// Stops this device's voice: the microphone and speakers close. The host keeps running.
    pub fn stop_voice(&self) -> Result<()> {
        self.ev_tx.send(Event::StopVoice).map_err(|_| Error::Closed)
    }

    fn voice_cmd(&self, cmd: VoiceCmd) -> Result<()> {
        self.ev_tx
            .send(Event::Voice(cmd))
            .map_err(|_| Error::Closed)
    }

    /// Thread-safe mute/deafen/PTT control for the tray and hotkeys.
    pub fn voice_control(&self) -> crate::voice::VoiceControl {
        let tx = self.ev_tx.clone();
        crate::voice::VoiceControl::new(move |c| tx.send(Event::Voice(c)).is_ok())
    }

    pub fn set_mute(&self, mute: bool) -> Result<()> {
        self.voice_cmd(VoiceCmd::SetMute(mute))
    }
    pub fn set_deafen(&self, deafen: bool) -> Result<()> {
        self.voice_cmd(VoiceCmd::SetDeafen(deafen))
    }
    pub fn set_volume(&self, leaf: u32, gain: f32) -> Result<()> {
        self.voice_cmd(VoiceCmd::SetVolume { leaf, gain })
    }
    /// How loud the sound of `sharer`'s screen share plays here. 0 mutes it.
    pub fn set_share_volume(&self, sharer: u32, gain: f32) -> Result<()> {
        self.voice_cmd(VoiceCmd::SetShareVolume { sharer, gain })
    }
    pub fn set_ptt(&self, down: bool) -> Result<()> {
        self.voice_cmd(VoiceCmd::SetPtt(down))
    }
    pub fn set_mode(&self, mode: crate::voice::VoiceMode) -> Result<()> {
        self.voice_cmd(VoiceCmd::SetMode(mode))
    }
    pub fn set_transport(&self, t: crate::voice::VoiceTransport) -> Result<()> {
        self.voice_cmd(VoiceCmd::SetTransport(t))
    }
    pub fn set_noise_suppression(&self, on: bool) -> Result<()> {
        self.voice_cmd(VoiceCmd::SetNoiseSuppression(on))
    }

    pub fn set_echo_cancellation(&self, on: bool) -> Result<()> {
        self.voice_cmd(VoiceCmd::SetEchoCancellation(on))
    }
    pub fn set_voice_quality(&self, q: VoiceQuality) -> Result<()> {
        self.voice_cmd(VoiceCmd::SetQuality(q))
    }
    pub fn voice_stats(&self) -> Option<VoiceStatsSnapshot> {
        self.voice_stats.lock().ok()?.as_ref().map(|s| s.snapshot())
    }
    pub fn try_recv_decoded(&self) -> Option<crate::voice::DecodedFrame> {
        let guard = self.voice_decoded.lock().ok()?;
        guard.as_ref()?.try_recv().ok()
    }

    pub fn try_recv_space(&self) -> Option<SpaceEvent> {
        self.space_rx.try_recv().ok()
    }

    pub fn offer_transfer(
        &self,
        path: &std::path::Path,
        name: &str,
        flags: u32,
    ) -> Result<Manifest> {
        self.offer_transfer_in(path, name, flags, 0)
    }

    pub fn offer_transfer_in(
        &self,
        path: &std::path::Path,
        name: &str,
        flags: u32,
        room_id: u32,
    ) -> Result<Manifest> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::OfferTransfer {
                path: path.to_path_buf(),
                name: name.to_string(),
                flags,
                room_id,
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(60))
            .map_err(|_| Error::Timeout)?
    }

    pub fn offer_transfer_bytes(&self, name: &str, bytes: &[u8], flags: u32) -> Result<Manifest> {
        self.offer_transfer_bytes_in(name, bytes, flags, 0)
    }

    pub fn offer_transfer_bytes_in(
        &self,
        name: &str,
        bytes: &[u8],
        flags: u32,
        room_id: u32,
    ) -> Result<Manifest> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::OfferBytes {
                name: name.to_string(),
                bytes: bytes.to_vec(),
                flags,
                room_id,
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(60))
            .map_err(|_| Error::Timeout)?
    }

    pub fn control_transfer(&self, id: TransferId, kind: ControlKind) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::TransferCtl {
                id,
                kind,
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    pub fn apply_host_settings(&self, settings: HostSettings) -> Result<()> {
        self.app_relay_wanted.store(settings.relay_here, Ordering::SeqCst);
        self.reach_wanted.set(&settings);
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::ApplyHostSettings {
                settings: Box::new(settings),
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(15))
            .map_err(|_| Error::Timeout)?
    }

    pub fn publish_game(&self, path: &std::path::Path, key: Option<String>) -> Result<Manifest> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::PublishGame {
                path: path.to_path_buf(),
                key,
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(60))
            .map_err(|_| Error::Timeout)?
    }

    pub fn request_game(&self, key: &str) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Event::RequestGame {
                key: key.to_string(),
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(15))
            .map_err(|_| Error::Timeout)?
    }
}

impl Drop for HostHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Optional loss/jitter injection applied only when forwarding voice.
/// Production hosts leave this at default (no impairment).
#[derive(Clone, Debug, Default)]
pub struct Impair {
    pub drop_rate: f64,
    pub jitter_max_ms: u64,
    pub seed: u64,
}

struct DelayedVoice {
    at: Instant,
    udp: Option<UdpDest>,
    tcp: Option<u64>,
    frame: WireFrame,
    bytes: Option<std::sync::Arc<[u8]>>,
}

/// A received file to put together on the finishing thread, and how to
/// report it: through `on_space_transfer` (a member's file) or, for the
/// host's own accept of a held file, as a plain event.
struct XferFinish {
    job: transfer::FinishJob,
    sender_leaf: u32,
    pseudo: String,
    fp: String,
    publish: bool,
}

struct XferFinished {
    done: transfer::Finished,
    sender_leaf: u32,
    pseudo: String,
    fp: String,
    publish: bool,
}

/// A voice address, and the key that tags what goes there when the device
/// asked for tags ([`protocol::UDP_BIND_MAC`]).
type UdpDest = (SocketAddr, Option<[u8; 32]>);

/// One UDP datagram, already encoded, possibly fanned out to many peers.
/// The send thread appends each peer's tag, so the core loop does no hashing.
struct UdpSend {
    dests: Vec<UdpDest>,
    bytes: std::sync::Arc<[u8]>,
}

pub struct HostConfig {
    pub data_dir: PathBuf,
    pub bind: String,
    pub advertise: Option<String>,
    pub node: NodeKind,
    pub impair: Impair,
}

impl HostCore {
    /// Make written chat records durable on their clock (or now, at
    /// shutdown). Everything else is saved where it changes.
    fn save_if_due(&mut self, now: bool) {
        let _ = if now { self.messages.sync() } else { self.messages.sync_if_due() };
    }

    fn persist_all(&mut self) -> Result<()> {
        self.invites.save(&self.dir.invites())?;
        save_admitted(&self.dir.admitted(), &self.admitted)?;
        let _ = self.host_settings.save(&self.dir.host_settings());
        Ok(())
    }

    /// Send a roster message to everyone (who joined, who left).
    fn publish_roster(&mut self, update: crate::members::RosterUpdate) {
        self.readers_dirty = true;
        let _ = self.send_payload(protocol::encode_app_roster(&update));
    }

    /// A host-authored payload to one connection only (a full roster for a
    /// device that just signed in).
    fn send_to_conn(&mut self, conn_id: u64, payload: Vec<u8>) {
        let frame = WireFrame::new(CHANNEL_APPLICATION, self.self_id, 0, self.app_seq, payload);
        self.app_seq += 1;
        if let Some(c) = self.conns.get(&conn_id) {
            let _ = conn_push(c, frame);
        }
    }

    fn send_control(&mut self, conn_id: u64, ctrl: &Control) -> Result<()> {
        let seq = self.control_seq;
        self.control_seq += 1;
        let frame = WireFrame::new(CHANNEL_CONTROL, SENDER_UNASSIGNED, 0, seq, ctrl.encode());
        if let Some(c) = self.conns.get(&conn_id) {
            if !conn_push(c, frame) {
                return Err(Error::Closed);
            }
        }
        Ok(())
    }

    /// One live session per device. When `leaf` signs in on `current`, its
    /// other sessions are closed: a reconnecting device's old session is
    /// dead or about to be, and a member must not be able to hold every
    /// connection the host allows with one key, nor make the host queue a
    /// copy of everything for each session it stops reading.
    fn close_older_sessions(&mut self, leaf: u32, current: u64) {
        for (id, c) in self.conns.iter_mut() {
            if *id == current || c.leaf != Some(leaf) {
                continue;
            }
            // Out of fanout at once; its threads end when the socket closes,
            // and the disconnect is handled as for any other connection.
            c.leaf = None;
            if let Some(sock) = &c.closer {
                let _ = sock.shutdown(std::net::Shutdown::Both);
            }
        }
    }

    /// Where an application message from `sender` goes. Messages posted in a
    /// room go only to members who may view it: every member holds the
    /// group's key, so the host not sending them is what keeps a private
    /// room private from members (not from the host, which reads them).
    /// A manifest records its transfer's room for the chunks that follow.
    fn route_of(&mut self, sender: u32, bytes: &[u8]) -> Route {
        use protocol::AppPayload as P;
        let known = |routes: &HashMap<_, (u32, Option<u32>)>, id| match routes.get(id) {
            Some((_, Some(room))) => Route::Room(*room),
            Some((_, None)) => Route::All,
            None => Route::Drop,
        };
        match protocol::decode_app_payload(bytes) {
            Ok(P::Text { room_id, .. })
            | Ok(P::File { room_id, .. })
            | Ok(P::LinkPreview { room_id, .. })
            | Ok(P::Sticker { room_id, .. }) => Route::Room(room_id),
            Ok(P::Bot(b)) => crate::bots::payload_room(&b).map_or(Route::All, Route::Room),
            Ok(P::Manifest(m)) => {
                let room = (m.flags & crate::transfer::FLAG_GAME == 0).then_some(m.room_id);
                if !remember_route(&mut self.xfer_order, &mut self.xfer_routes, m.id, sender, room) {
                    // Another member's transfer id: not theirs to re-offer.
                    return Route::Drop;
                }
                room.map_or(Route::All, Route::Room)
            }
            Ok(P::Chunk { id, .. }) => match self.xfer_routes.get(&id) {
                Some((owner, _)) if *owner == sender => known(&self.xfer_routes, &id),
                _ => Route::Drop,
            },
            Ok(P::TransferControl(c)) => known(&self.xfer_routes, &c.id),
            // Answered by the host to the asker alone.
            Ok(P::HistoryGet { .. }) | Ok(P::History { .. }) | Ok(P::Watch { .. }) | Ok(P::Unread(_)) => Route::Drop,
            Ok(P::HomeGet { .. }) | Ok(P::HomeEdit { .. }) | Ok(P::Home { .. }) | Ok(P::HomeRejected { .. }) => Route::Drop,
            Ok(P::HomeDataGet { .. }) | Ok(P::HomeAct { .. }) | Ok(P::HomeData { .. }) | Ok(P::HomeActRefused { .. }) => Route::Drop,
            Ok(P::BotsGet) | Ok(P::Bots(_)) | Ok(P::BotPut { .. }) | Ok(P::BotRemove { .. }) | Ok(P::BotEnable { .. }) | Ok(P::BotResult { .. }) => Route::Drop,
            Ok(P::RosterGet { .. }) | Ok(P::RosterPage { .. }) | Ok(P::RosterPageResult { .. }) => Route::Drop,
            // Kept by the host and served in roster entries.
            Ok(P::BoxKey(_)) => Route::Drop,
            // Sealed: by its header's room. A file's pieces follow its hint.
            Ok(P::Sealed(e)) => {
                if let Some(h) = e.file_hint {
                    if !remember_route(&mut self.xfer_order, &mut self.xfer_routes, TransferId(h.transfer_id), sender, Some(e.room)) {
                        return Route::Drop;
                    }
                }
                Route::Room(e.room)
            }
            Ok(P::RoomKey(m)) => Route::Room(m.header.room),
            // Answered by the host, or passed to a room's readers by it.
            Ok(P::KeysGet { .. }) | Ok(P::KeyAsk { .. }) | Ok(P::ChainGet { .. }) | Ok(P::ReadersGet { .. }) => Route::Drop,
            Ok(P::KeyNeeded { .. }) | Ok(P::Chain { .. }) | Ok(P::Readers { .. }) | Ok(P::ReadersChanged { .. }) => Route::Drop,
            // Applied by the host, which tells everyone the outcome; the request itself (an unban's fingerprint) stays here.
            Ok(P::RoomJoin { .. }) | Ok(P::RoomOp(_)) | Ok(P::ModOp(_)) => Route::Drop,
            Ok(P::GameIndex { text, .. }) if space::parse_game_get(&text).is_some() || space::parse_theme_get(&text).is_some() => Route::Drop,
            _ => Route::All,
        }
    }

    /// [`fanout`](Self::fanout) along a [`Route`].
    fn fanout_route(&self, frame: &WireFrame, except: Option<u64>, route: Route) {
        let room = match route {
            Route::All => return self.fanout(frame, except),
            Route::Drop => return,
            Route::Room(room) => room,
        };
        // In a room with history, a device that is not showing it gets only
        // a count (it can fetch the messages later); elsewhere, everything.
        // Room keys always go: a device fetching the history later needs them.
        let filterable = self.host_settings.room(room).is_some_and(|r| r.history) && frame.payload.get(4) != Some(&protocol::APP_ROOM_KEY);
        let counted = if filterable { unread_kind(&frame.payload) } else { None };
        // A room key goes only to those it holds copies for; a press on a card
        // only to the card's author (who pressed what is not everyone's to know).
        let only: Option<std::collections::HashSet<u32>> = match frame.payload.get(4) {
            Some(&protocol::APP_ROOM_KEY) => match protocol::decode_app_payload(&frame.payload) {
                Ok(protocol::AppPayload::RoomKey(m)) => Some(m.copies.iter().map(|(id, _)| *id).collect()),
                _ => return,
            },
            Some(&protocol::APP_SEALED) => match crate::sealed::Envelope::decode(&frame.payload) {
                Ok(e) if e.kind == crate::sealed::KIND_CALLBACK => Some([e.target_author].into()),
                Ok(_) => None,
                Err(_) => return,
            },
            _ => None,
        };
        // Everyone with a role has the same permissions in a room, so the
        // permission is worked out once per role, not once per member.
        let roles = &self.host_settings.roles;
        let mut by_role: HashMap<u32, bool> = HashMap::new();
        for (id, c) in &self.conns {
            if Some(*id) == except || c.leaf.is_none() || only.as_ref().is_some_and(|o| !c.leaf.is_some_and(|l| o.contains(&l))) {
                continue;
            }
            let Some(fp) = c.fingerprint.as_deref() else {
                continue;
            };
            let role = roles.role_id_of(fp);
            let may_view = *by_role
                .entry(role)
                .or_insert_with(|| roles.effective_for_role(role, Some(room)) & PERM_VIEW == PERM_VIEW);
            if !may_view && !roles.is_room_guest(room, fp) {
                continue;
            }
            if filterable {
                if let Some(w) = c.watch.borrow_mut().as_mut().filter(|w| !w.rooms.contains(&room)) {
                    if let Some(m) = &counted {
                        let mention = c.leaf.is_some_and(|l| m.names(l, fp, &self.lookup_member(l).0));
                        let e = w.unread.entry(room).or_insert((0, false));
                        e.0 = e.0.saturating_add(1);
                        e.1 |= mention;
                        w.dirty = true;
                    }
                    continue;
                }
            }
            let _ = conn_push(c, frame.clone());
        }
    }

    fn fanout(&self, frame: &WireFrame, except: Option<u64>) {
        for (id, c) in &self.conns {
            if Some(*id) == except {
                continue;
            }
            if c.leaf.is_none() {
                continue;
            }
            let _ = conn_push(c, frame.clone());
        }
    }

    fn members(&self) -> Vec<MemberInfo> {
        self.roster.list().to_vec()
    }

    fn safety(&self) -> Result<String> {
        self.roster.safety_number(&self.space_id)
    }

    /// A device that still speaks protocol 1: tell it plainly to update.
    fn refuse_old_protocol(&mut self, conn_id: u64, req: &Control) -> Result<()> {
        let reason = protocol::NEEDS_NEWER_APP.to_string();
        let reply = match req {
            Control::JoinRequest { .. } => Control::JoinReject { reason: reason.clone() },
            _ => Control::AuthFail { reason: reason.clone() },
        };
        let _ = self.send_control(conn_id, &reply);
        Err(Error::protocol(reason))
    }

    fn handle_join2(&mut self, conn_id: u64, req: Control) -> Result<()> {
        let Control::JoinRequest2 { invite_raw, device_public_key, pseudonym, bot, signature, protocol: version } = req else {
            return Err(Error::protocol("expected join request"));
        };
        // No mixed mode: a device that cannot seal is told to update.
        if version < protocol::PROTOCOL {
            let _ = self.send_control(conn_id, &Control::JoinReject { reason: protocol::NEEDS_NEWER_APP.into() });
            return Err(Error::protocol(protocol::NEEDS_NEWER_APP));
        }
        let conn = self.conns.get(&conn_id).ok_or_else(|| Error::protocol("unknown connection"))?;
        let nonce = conn.nonce;
        // Sealed to this connection's key by any current device.
        let invite_raw = protocol::open_invite(&invite_raw, Some(&conn.box_key), &nonce)?;
        let invite = Invite::decode_raw(&invite_raw)?;
        if invite.host_public_key != self.identity.public_key() {
            return Err(Error::invite("invite is for a different host"));
        }
        let fp = identity::format_fingerprint(&device_public_key)?;
        // The reason goes to the device as it is; the device shows it in
        // its own language (every message here is in the language template).
        let refuse = |core: &mut Self, e: Error| -> Result<()> {
            let reason = match &e {
                Error::Invite(m) => m.clone(),
                other => other.to_string(),
            };
            let _ = core.send_control(conn_id, &Control::JoinReject { reason });
            Err(e)
        };
        if self.host_settings.roles.is_banned(&fp) {
            return refuse(self, Error::invite("you are banned from this hub"));
        }
        let limit = self.host_settings.max_members as usize;
        // The host itself is not counted.
        if limit > 0 && self.roster.len().saturating_sub(1) >= limit {
            return refuse(self, Error::invite("this hub is full"));
        }
        // Checked now, spent only once the request has proved itself, so a
        // failed or forged request cannot use up an invite.
        self.invites.check(&invite, now_unix())?;
        let payload = protocol::join2_sign_payload(&nonce, &invite_raw, &pseudonym, bot);
        identity::verify_ed25519(&device_public_key, &payload, &signature)
            .map_err(|_| Error::invite("possession proof failed"))?;
        if (invite.kind == InviteKind::Bot) != bot {
            self.audit_bot(&fp, crate::bot_audit::AuditAction::ImpersonationRejected, "invite kind does not match the request");
            return refuse(self, Error::invite("this invite is for a different kind of member"));
        }
        if self.roster.id_of_key(&device_public_key).is_some() {
            return refuse(self, Error::invite("this device is already a member"));
        }
        // Shown to everyone: bounded and stripped of controls and look-alike tricks.
        let pseudonym = crate::names::display_safe(&pseudonym);
        // A newcomer holds no role yet, so may not join under a staff-sounding name.
        let pseudonym = if crate::names::claims_staff(&pseudonym) { crate::names::name_from_seed(&device_public_key) } else { pseudonym };
        if !self.join_allowed(&invite.invite_id) {
            return refuse(self, Error::invite("this hub is taking new members slowly; try again in a minute"));
        }
        self.invites.consume(&invite, now_unix())?;
        let id = self.next_member_id;
        self.next_member_id += 1;
        self.admitted.push(Admitted { public_key: device_public_key.clone(), leaf: id, pseudonym: pseudonym.clone(), active: true });
        let member = MemberInfo { leaf: id, pseudonym: pseudonym.clone(), signature_key: device_public_key.clone(), is_bot: bot };
        self.roster.insert(member.clone(), false);
        if bot {
            let scopes = self.invites.get(&invite.invite_id).map(|r| r.bot_scopes).unwrap_or(0);
            self.host_settings.roles.set_bot_scopes(fp.clone(), scopes);
            self.audit_bot(&fp, crate::bot_audit::AuditAction::Joined, &format!("scopes={scopes}"));
            if scopes != 0 {
                self.audit_bot(&fp, crate::bot_audit::AuditAction::ScopeGranted, &format!("{scopes}"));
            }
        }
        self.persist_all()?;
        let _ = self.messages.append_durable(REC_MEMBERSHIP, format!("add id={id} name={pseudonym}").as_bytes());
        let host_box_key = self.roster.box_key(self.self_id).cloned();
        self.send_control(conn_id, &Control::JoinAccept2 { space_id: self.space_id.clone(), your_id: id, host_box_key })?;
        // Joining is all this connection does; the device signs in on a new
        // one to talk. Everyone else hears who joined.
        let entry = self.roster.entry(&member, false);
        self.publish_roster(crate::members::RosterUpdate { full: false, partial: false, entries: vec![entry] });
        let _ = self.space_tx.try_send(SpaceEvent::MembershipChanged);
        if bot {
            let _ = self.publish_roles();
        }
        let member = self.member_ref(id);
        self.hostbot_event(crate::hostbots::Event::Join { member });
        Ok(())
    }

    /// Whether one more member may join now, under the space's and the
    /// invite's limits per minute (counted when allowed).
    fn join_allowed(&mut self, invite: &[u8; 16]) -> bool {
        let now = Instant::now();
        let minute = Duration::from_secs(60);
        let (all, per_invite) = (self.host_settings.joins_per_minute as usize, self.host_settings.invite_joins_per_minute as usize);
        while self.recent_joins.front().is_some_and(|t| now.duration_since(*t) >= minute) {
            self.recent_joins.pop_front();
        }
        self.invite_joins.retain(|_, q| {
            while q.front().is_some_and(|t| now.duration_since(*t) >= minute) {
                q.pop_front();
            }
            !q.is_empty()
        });
        let used = self.invite_joins.get(invite).map_or(0, |q| q.len());
        if (all > 0 && self.recent_joins.len() >= all) || (per_invite > 0 && used >= per_invite) {
            return false;
        }
        self.recent_joins.push_back(now);
        self.invite_joins.entry(*invite).or_default().push_back(now);
        true
    }

    fn handle_auth2(&mut self, conn_id: u64, req: Control) -> Result<()> {
        let Control::Auth2 { device_public_key, signature, protocol: version } = req else {
            return Err(Error::protocol("expected auth"));
        };
        if version < protocol::PROTOCOL {
            let _ = self.send_control(conn_id, &Control::AuthFail { reason: protocol::NEEDS_NEWER_APP.into() });
            return Err(Error::protocol(protocol::NEEDS_NEWER_APP));
        }
        let nonce = self.conns.get(&conn_id).ok_or_else(|| Error::protocol("unknown connection"))?.nonce;
        let payload = protocol::auth2_sign_payload(&nonce, self.identity.public_key(), &self.space_id);
        identity::verify_ed25519(&device_public_key, &payload, &signature)
            .map_err(|_| Error::invite("auth signature failed"))?;
        let fp = identity::format_fingerprint(&device_public_key).unwrap_or_default();
        let fail = |core: &mut Self, e: Error| -> Result<()> {
            let reason = match &e {
                Error::Invite(m) => m.clone(),
                other => other.to_string(),
            };
            let _ = core.send_control(conn_id, &Control::AuthFail { reason });
            Err(e)
        };
        if self.host_settings.roles.is_banned(&fp) {
            return fail(self, Error::invite("you are banned from this hub"));
        }
        let Some(id) = self.roster.id_of_key(&device_public_key).filter(|id| *id != self.self_id) else {
            return fail(self, Error::invite("this device is not a member of this hub (it may have been removed)"));
        };
        if let Some(c) = self.conns.get_mut(&conn_id) {
            c.leaf = Some(id);
            c.fingerprint = Some(fp);
            c.public_key = Some(device_public_key);
            c.large_frames.store(true, Ordering::SeqCst);
            c.pending = None;
        }
        if self.leaf_to_conn.insert(id, conn_id) != Some(conn_id) {
            // A new session: the voice address bound under the old one no
            // longer counts, and its binds are keyed afresh.
            self.udp_peers.remove(&id);
            self.udp_bind_seq.remove(&id);
            self.udp_mac.remove(&id);
            self.udp_cookies.remove(&id);
        }
        self.close_older_sessions(id, conn_id);
        self.log_connection(id, "connected");
        // Over the sealed session: the device then takes no untagged UDP from us.
        self.send_control(conn_id, &Control::AuthOk2 { space_id: self.space_id.clone(), your_id: id, udp_tags: true })?;
        // Who is here, to this device only; then the space's state. In a
        // large space, only the host and the device itself: it asks for the
        // others as it meets them.
        let first = if self.roster.len() <= self.host_settings.full_roster_up_to as usize {
            self.roster.full_update()
        } else {
            let entries = [self.self_id, id].iter().filter_map(|m| self.roster.get(*m).map(|x| self.roster.entry(x, false))).collect();
            crate::members::RosterUpdate { full: true, partial: true, entries }
        };
        self.send_to_conn(conn_id, protocol::encode_app_roster(&first));
        let _ = self.send_space_snapshot(conn_id);
        // Bots' messages held for this member while they were away.
        if let Some(held) = self.held_whispers.remove(&id) {
            for (at, bot, payload) in held {
                if at.elapsed() < Duration::from_secs(86_400) && self.roster.contains(bot) {
                    let frame = WireFrame::new(CHANNEL_APPLICATION, bot, 0, self.app_seq, payload);
                    self.app_seq += 1;
                    if let Some(c) = self.conns.get(&conn_id) {
                        let _ = conn_push(c, frame);
                    }
                }
            }
        }
        Ok(())
    }

    fn handle_application(&mut self, conn_id: u64, frame: WireFrame) -> Result<()> {
        if !self.node.allows_chat() {
            return Err(Error::protocol("this host does not carry chat"));
        }
        let sender = self
            .conns
            .get(&conn_id)
            .and_then(|c| c.leaf)
            .ok_or_else(|| Error::protocol("unauthenticated application frame"))?;
        if frame.sender != sender {
            return Err(Error::protocol("sender does not match this session"));
        }
        // The frame came over this connection's channel, which encrypts and
        // authenticates it and refuses repeats; who sent it is who signed in.
        let bytes = frame.payload;
        let typ = bytes.get(4).copied();
        let fp = self.fingerprint_of(sender);
        // The staff's Home and bot edits are never passed on, and may be large.
        let staff_edit = match typ {
            Some(protocol::APP_HOME_EDIT) => self.host_settings.roles.has(&fp, None, roles::PERM_EDIT_HOME),
            Some(protocol::APP_BOT_PUT) => self.host_settings.roles.has(&fp, None, roles::PERM_MANAGE_BOTS),
            _ => false,
        };
        // Size before anything else: only a file's own pieces, and the staff's edits, may be large.
        if bytes.len() > PREAUTH_MAX_PAYLOAD
            && !staff_edit
            && !matches!(typ, Some(protocol::APP_FILE | protocol::APP_TRANSFER_CHUNK | protocol::APP_TRANSFER_MANIFEST))
        {
            return Ok(());
        }
        if (self.host_settings.roles.is_bot(&fp) || self.member_is_bot(sender)) && !self.bot_rate.allow(sender) {
            self.audit_bot(&fp, crate::bot_audit::AuditAction::RateLimited, "application frame");
            return Ok(());
        }
        // Rates and byte budgets before any signature is checked or anything
        // decoded: they need only the type and length. File pieces and room
        // keys have byte budgets of their own; everything else a member sends
        // is limited by count, and by bytes unless it is a staff edit. A piece
        // over the budget is dropped, and its receivers ask for it again.
        let is_chunk = typ == Some(protocol::APP_TRANSFER_CHUNK);
        let is_key = typ == Some(protocol::APP_ROOM_KEY);
        // Every app sends pieces of DEFAULT_CHUNK_SIZE; a far larger one is copied once per
        // receiver and can fill their queues, so it is not relayed.
        if is_chunk && bytes.len() > MAX_RELAYED_CHUNK {
            return Ok(());
        }
        if is_chunk {
            let budget = self
                .chunk_relay
                .entry(sender)
                .or_insert_with(|| crate::screen::ByteBudget::new(transfer::RELAY_BYTES_PER_SEC, transfer::RELAY_BURST));
            if !budget.allow(bytes.len()) {
                return Ok(());
            }
        } else if is_key {
            let budget = self.key_relay.entry(sender).or_insert_with(|| crate::screen::ByteBudget::new(KEY_RELAY_BYTES_PER_SEC, 2 * KEY_RELAY_BYTES_PER_SEC));
            if !budget.allow(bytes.len()) {
                return Ok(());
            }
        } else {
            if !self.member_rate.allow(sender) {
                return Ok(());
            }
            if !staff_edit {
                let budget = self
                    .app_relay
                    .entry(sender)
                    .or_insert_with(|| crate::screen::ByteBudget::new(APP_RELAY_BYTES_PER_SEC, APP_RELAY_BURST));
                if !budget.allow(bytes.len()) {
                    return Ok(());
                }
            }
        }
        // What is sealed for everyone else comes in the clear only from a bot
        // that signed it, or as a game pack or theme its publisher signed.
        let plain = if crate::e2e::sealed_kind(&bytes) {
            match self.plain_from(sender, &bytes) {
                Some(body) => Some(body.to_vec()),
                None => return Ok(()),
            }
        } else {
            None
        };
        let body: &[u8] = plain.as_deref().unwrap_or(&bytes);
        if !self.app_allowed(sender, body) {
            return Ok(());
        }
        // Messages people read have a lower rate of their own.
        let is_message = unread_kind(body).is_some() || matches!(typ, Some(protocol::APP_FILE | protocol::APP_LINK_PREVIEW));
        if is_message && !self.message_rate.allow(sender) {
            return Ok(());
        }
        // A name or picture is written to disk by everyone: passed on only as often as kept.
        if matches!(typ, Some(protocol::APP_AVATAR | protocol::APP_DISPLAY_NAME | protocol::APP_BOX_KEY)) && !self.profile_rate.allow(sender) {
            return Ok(());
        }
        // Each forced picture is many frames' worth for the sharer and every viewer:
        // a viewer asks for one at most once a second per share.
        if body.get(4) == Some(&protocol::APP_SCREEN) {
            if let Ok(protocol::AppPayload::Screen(crate::screen::ScreenOp::KeyframeRequest { sharer, .. })) = protocol::decode_app_payload(body) {
                let now = Instant::now();
                if self.keyframe_asks.get(&(sender, sharer)).is_some_and(|t| now.duration_since(*t) < Duration::from_secs(1)) {
                    return Ok(());
                }
                self.keyframe_asks.insert((sender, sharer), now);
            }
        }
        if typ == Some(protocol::APP_TRANSFER_CONTROL) {
            if let Ok(protocol::AppPayload::TransferControl(c)) = protocol::decode_app_payload(body) {
                if c.kind == transfer::ControlKind::Request && self.give_file(sender, Some(conn_id), &c) {
                    return Ok(());
                }
                // Its sender takes a file back: the host's copy goes too.
                if c.kind == transfer::ControlKind::Cancel && self.files.author(&c.id.0) == Some(sender) {
                    self.files.remove(&c.id.0);
                }
            }
        }
        let route = self.route_of(sender, body);
        if let Route::Room(room) = route {
            if !self.slow_mode_allows(sender, room, body) {
                return Ok(());
            }
        }
        self.dispatch_app(sender, body);
        drop(plain);
        self.relay_app(sender, bytes, Some(conn_id), route);
        Ok(())
    }

    /// A message that is sealed for everyone else, sent in the clear: the
    /// payload when its sender's key signed it and it is a bot (or a game
    /// pack or theme, signed by its publisher).
    fn plain_from<'a>(&self, sender: u32, bytes: &'a [u8]) -> Option<&'a [u8]> {
        let key = &self.roster.get(sender)?.signature_key;
        let body = protocol::plain_signed_by(&self.space_id, sender, bytes, key)?;
        let publisher = matches!(protocol::decode_app_payload(body), Ok(protocol::AppPayload::Manifest(m)) if m.flags & (transfer::FLAG_GAME | transfer::FLAG_THEME) != 0);
        let bot = self.member_is_bot(sender) || self.host_settings.roles.is_bot(&self.fingerprint_of(sender));
        (bot || publisher).then_some(body)
    }

    /// Slow mode: a message (text, sticker, card) in a slow room waits its
    /// turn. Whoever may manage messages there is not slowed, nor the host.
    fn slow_mode_allows(&mut self, member: u32, room: u32, payload: &[u8]) -> bool {
        let secs = self.host_settings.room(room).map_or(0, |r| r.slow_secs);
        let preview = payload.get(4) == Some(&protocol::APP_LINK_PREVIEW);
        if secs == 0 || member == self.self_id || (!preview && unread_kind(payload).is_none()) {
            return true;
        }
        let fp = self.fingerprint_of(member);
        if self.host_settings.roles.has(&fp, Some(room), roles::PERM_MANAGE_MESSAGES) {
            return true;
        }
        let now = Instant::now();
        let wait = Duration::from_secs(secs as u64);
        let recent = self.slow_last.get(&(member, room)).is_some_and(|t| now.duration_since(*t) < wait);
        if preview {
            // A preview goes with the message before it: one, while that message is recent.
            return recent && self.slow_preview.insert((member, room));
        }
        if recent {
            return false;
        }
        if self.slow_last.len() > 200_000 {
            self.slow_last.retain(|_, t| now.duration_since(*t) < Duration::from_secs(crate::rooms::MAX_SLOW_SECS as u64));
            self.slow_preview.clear();
        }
        self.slow_last.insert((member, room), now);
        self.slow_preview.remove(&(member, room));
        true
    }

    /// Pass an application payload on along `route`, stamped with its
    /// author's member id.
    fn relay_app(&mut self, author: u32, payload: Vec<u8>, except: Option<u64>, route: Route) -> WireFrame {
        if let Route::Room(room) = route {
            if payload.get(4) == Some(&protocol::APP_TRANSFER_CHUNK) {
                self.keep_piece(author, &payload);
            } else {
                self.store_message(room, author, &payload);
            }
        }
        let frame = WireFrame::new(CHANNEL_APPLICATION, author, 0, self.app_seq, payload);
        self.app_seq += 1;
        self.fanout_route(&frame, except, route);
        frame
    }

    /// A piece of a file whose message was kept is kept too, as it was sent.
    fn keep_piece(&mut self, author: u32, payload: &[u8]) {
        let Ok(protocol::AppPayload::Chunk { id, index, ciphertext }) = protocol::decode_app_payload(payload) else { return };
        if let Err(e) = self.files.put(&id.0, author, index, &ciphertext) {
            self.note_problem(&e.to_string());
        }
    }

    /// Whether `member` may read room `id` back.
    fn reads_back(&self, member: u32, id: u32) -> bool {
        self.host_settings.room(id).is_some_and(|r| r.history && r.kind == RoomKind::Text)
            && (member == self.self_id || self.host_settings.roles.has(&self.fingerprint_of(member), Some(id), PERM_VIEW))
    }

    /// A device asks for a file from piece `c.index` on. One the host has whole, of a room the
    /// member may read back, it gives itself, to that member alone, so it does not matter that
    /// the sender left. False: not one of those, so the sender is asked.
    fn give_file(&mut self, member: u32, conn: Option<u64>, c: &transfer::TransferControl) -> bool {
        let Some(plan) = self.files.whole(&c.id.0).filter(|p| self.reads_back(member, p.room)) else { return false };
        let mine = |g: &&Giving| g.member == member;
        let on_its_way = self.giving.iter().filter(mine).any(|g| g.plan.id == plan.id && g.conn == conn);
        if !on_its_way && self.giving.iter().filter(mine).count() < MAX_GIVING {
            self.giving.push_back(Giving { conn, member, plan, next: c.index });
        }
        true
    }

    /// Sends the next pieces of the files being given, a piece to each in turn.
    fn pump_files(&mut self) {
        let mut waited = 0;
        // A few at a time: this runs beside voice, and those passed over are first next time.
        while waited < self.giving.len().min(MAX_GIVING) {
            let Some(mut g) = self.giving.pop_front() else { return };
            // Left, or may not read there any more.
            if g.conn.is_some_and(|c| !self.conns.contains_key(&c)) || !self.reads_back(g.member, g.plan.room) {
                continue;
            }
            let len = g.plan.piece_size as usize;
            let busy = g.conn.and_then(|c| self.conns.get(&c)).is_some_and(|c| c.queued.load(Ordering::SeqCst) > GIVE_WHILE_QUEUED);
            let theirs = self.give_paces.entry(g.member).or_insert_with(|| crate::screen::ByteBudget::new(GIVE_BYTES_PER_SEC, GIVE_BURST));
            if busy || !theirs.allow(len) || !self.give_pace.allow(len) {
                self.giving.push_back(g);
                waited += 1;
                continue;
            }
            waited = 0;
            // Gone meanwhile (the limit, its sender): the device asks again, and then no longer.
            let Some(sealed) = self.files.piece(&g.plan.id, g.next) else { continue };
            let Ok(payload) = protocol::encode_app_chunk(TransferId(g.plan.id), g.next, &sealed) else { continue };
            match g.conn.and_then(|c| self.conns.get(&c)) {
                Some(c) => {
                    let frame = WireFrame::new(CHANNEL_APPLICATION, g.plan.author, 0, self.app_seq, payload);
                    self.app_seq += 1;
                    let _ = conn_push(c, frame);
                }
                None => self.dispatch_app(g.plan.author, &payload),
            }
            g.next += 1;
            if g.next < g.plan.pieces {
                self.giving.push_back(g);
            }
        }
        if self.giving.is_empty() {
            self.give_paces.clear();
        }
    }

    /// Keep a text room's messages (posts, files' messages, edits, deletes, reactions), as
    /// they were sent (sealed, or a bot's signed plaintext), in the store.
    /// What else passes through is not kept.
    fn store_message(&mut self, room: u32, author: u32, payload: &[u8]) {
        use crate::sealed::{KIND_DELETE, KIND_EDIT, KIND_FILE, KIND_POST, KIND_REACTION};
        // A room without history keeps nothing: turning it on later must not show what was said before.
        if self.host_settings.room(room).is_none_or(|r| r.kind != RoomKind::Text || !r.history) {
            return;
        }
        match stored_kind(author, payload) {
            Some((KIND_POST | KIND_EDIT | KIND_DELETE | KIND_REACTION, _, _, _)) => {}
            Some((KIND_FILE, _, _, _)) => {
                let Some(h) = crate::sealed::Envelope::decode(payload).ok().and_then(|e| e.file_hint) else { return };
                self.files.begin(crate::filestore::Plan { id: h.transfer_id, room, author, total_len: h.total_len, piece_size: h.chunk_size, pieces: h.chunk_count });
            }
            _ => return,
        }
        match self.chat_store.append(room.into(), author, payload) {
            Ok(seq) => {
                if let Some(c) = self.room_changes.get_mut(&room) {
                    let (rich, roster) = (&self.rich_authors, &self.roster);
                    c.note(seq, author, payload, |id| {
                        let fp = rich.get(id)?;
                        roster.list().iter().map(|m| m.leaf).find(|&m| roster.fingerprint(m) == *fp)
                    });
                }
            }
            Err(e) => self.note_problem(&format!("a message was not stored: {e}")),
        }
    }

    /// Home as `member` may see it (an editor sees all), unless the device
    /// already has this version.
    fn send_home(&mut self, member: u32, have: u64) {
        let Some(&conn) = self.leaf_to_conn.get(&member) else { return };
        let version = self.home.version;
        let view = self.home_view_of(member);
        // "Unchanged" only when the member also has the view of their role now: a role
        // change shows them other pages without Home itself changing.
        if have == version && self.home_sent.get(&member) == Some(&view) {
            self.send_to_conn(conn, protocol::encode_app_home(version, ""));
            return;
        }
        let home = &self.home;
        let text = self.home_views.entry(view).or_insert_with(|| home.for_role(view.0, view.1).format()).clone();
        self.home_sent.insert(member, view);
        self.send_to_conn(conn, protocol::encode_app_home(version, &text));
    }

    /// Which view of Home `member` gets: their role, and whether they see everything
    /// (they may edit it).
    fn home_view_of(&self, member: u32) -> (u32, bool) {
        let fp = self.fingerprint_of(member);
        (self.host_settings.roles.role_id_of(&fp), self.host_settings.roles.has(&fp, None, roles::PERM_EDIT_HOME))
    }

    /// After roles changed: members holding Home get it again where their view changed.
    fn refresh_home_views(&mut self) {
        self.home_sent.retain(|leaf, _| self.leaf_to_conn.contains_key(leaf));
        let stale: Vec<u32> = self.home_sent.iter().filter(|(leaf, view)| self.home_view_of(**leaf) != **view).map(|(l, _)| *l).collect();
        for leaf in stale {
            self.send_home(leaf, 0);
        }
    }

    /// Apply an edit made against version `base`. A newer Home is fine when
    /// the edits since `base` touched none of what this one touches;
    /// otherwise it is refused and the editor reloads.
    fn edit_home(&mut self, editor: u32, base: u64, ops_text: &str) -> Result<u64> {
        // Permission before parsing: nobody without it makes the host read their edit.
        if editor != self.self_id && !self.host_settings.roles.has(&self.fingerprint_of(editor), None, roles::PERM_EDIT_HOME) {
            return Err(Error::protocol("you may not edit Home"));
        }
        let ops = crate::home::parse_ops(ops_text)?;
        if editor != self.self_id {
            let fp = self.fingerprint_of(editor);
            let roles_now = &self.host_settings.roles;
            if ops.iter().any(|o| o.is_script()) && !roles_now.has(&fp, None, roles::PERM_ADD_WIDGETS) {
                return Err(Error::protocol("you may not add custom widgets"));
            }
        }
        if base != self.home.version && base < self.home_floor {
            return Err(Error::protocol("Home changed meanwhile; reload it and try again"));
        }
        if base != self.home.version {
            let oldest = self.home_log.front().map_or(self.home.version, |(v, _)| *v);
            if base > self.home.version || base + 1 < oldest {
                return Err(Error::protocol("Home changed meanwhile; reload it and try again"));
            }
            let mine: std::collections::HashSet<u64> = ops.iter().flat_map(|o| o.touches()).collect();
            let clash = self.home_log.iter().filter(|(v, _)| *v > base).any(|(_, t)| t.iter().any(|id| mine.contains(id)));
            if clash {
                return Err(Error::protocol("someone changed the same part of Home meanwhile; reload it and try again"));
            }
        }
        let next = self.home.apply(&ops)?;
        save_home(&self.dir, &next)?;
        let version = next.version;
        self.drop_removed_blocks(&next);
        self.home = next;
        self.home_views.clear();
        self.home_log.push_back((version, ops.iter().flat_map(|o| o.touches()).collect()));
        while self.home_log.len() > HOME_LOG {
            self.home_log.pop_front();
        }
        let _ = self.send_payload(protocol::encode_app_home_changed(version));
        Ok(version)
    }

    /// A block of Home as `member` may see it (`None` for the values block).
    /// Err when there is no such block for them.
    fn home_block_for(&self, member: u32, block: u64) -> Result<Option<crate::home::Block>> {
        if block == crate::home_data::VALUES_BLOCK {
            return Ok(None);
        }
        let fp = self.fingerprint_of(member);
        let everything = member == self.self_id || self.host_settings.roles.has(&fp, None, roles::PERM_EDIT_HOME);
        let role = self.host_settings.roles.role_id_of(&fp);
        self.home.visible_block(block, role, everything).cloned().map(Some).ok_or_else(|| Error::protocol("no such block"))
    }

    /// A block's live data, folded from its stored acts the first time.
    fn home_state(&mut self, block: u64) -> Result<&mut crate::home_data::BlockState> {
        if !self.home_blocks.contains_key(&block) {
            let mut state = crate::home_data::BlockState::default();
            let mut acts = 0u32;
            for m in self.home_store.all(block)? {
                let Ok(text) = std::str::from_utf8(&m.payload) else { continue };
                if let Some(snap) = crate::home_data::BlockState::from_snapshot(text) {
                    state = snap;
                    acts = 0;
                } else if let Ok(act) = crate::home_data::HomeAct::parse(text) {
                    state.fold(m.seq, m.author, m.at, &act);
                    acts += 1;
                }
            }
            self.home_blocks.insert(block, state);
            self.home_acts.insert(block, acts);
        }
        Ok(self.home_blocks.get_mut(&block).expect("inserted above"))
    }

    fn home_view(&mut self, member: u32, block: u64) -> Result<crate::home_data::BlockView> {
        let b = self.home_block_for(member, block)?;
        let now = now_unix();
        let state = self.home_state(block)?;
        Ok(crate::home_data::view(state, b.as_ref(), member, now))
    }

    /// `member` acts on a block: checked against the widget, its settings
    /// and the member's permissions, stored, and folded in.
    fn home_act(&mut self, member: u32, block: u64, text: &str) -> Result<u64> {
        let act = crate::home_data::HomeAct::parse(text)?;
        let b = self.home_block_for(member, block)?;
        let fp = self.fingerprint_of(member);
        let host = member == self.self_id;
        let actor = crate::home_data::Actor {
            id: member,
            may_post: host || self.host_settings.roles.has(&fp, None, roles::PERM_POST_HOME),
            may_moderate: host || self.host_settings.roles.has(&fp, None, roles::PERM_MANAGE_MESSAGES),
            publisher: host || self.hostbots.is_host_bot(member),
        };
        let now = now_unix();
        crate::home_data::check_act(self.home_state(block)?, b.as_ref(), &act, actor, now)?;
        let line = act.format();
        let seq = self.home_store.append(block, member, line.as_bytes())?;
        self.home_state(block)?.fold(seq, member, now, &act);
        self.home_dirty.insert(block);
        // Fold the log into one snapshot now and then.
        let acts = self.home_acts.entry(block).or_insert(0);
        *acts += 1;
        if *acts >= HOME_COMPACT_EVERY {
            *acts = 0;
            let snap = self.home_state(block)?.snapshot();
            let own = self.self_id;
            if let Err(e) = self.home_store.compact(block, own, snap.as_bytes()) {
                self.note_problem(&format!("Home data could not be compacted: {e}"));
            }
        }
        Ok(seq)
    }

    /// Tell devices which blocks' data changed (from `chat_tick`, once a second).
    fn flush_home_data(&mut self) {
        let dirty = std::mem::take(&mut self.home_dirty);
        for block in dirty {
            let version = self.home_blocks.get(&block).map_or(0, |s| s.version);
            let _ = self.space_tx.try_send(SpaceEvent::HomeDataChanged { block, version });
            // Only to those who can see the block: that it is busy is not
            // everyone's to know.
            let frame = WireFrame::new(CHANNEL_APPLICATION, self.self_id, 0, self.app_seq, protocol::encode_app_home_data_changed(block, version));
            self.app_seq += 1;
            let mut by_role: HashMap<(u32, bool), bool> = HashMap::new();
            for c in self.conns.values() {
                let Some(fp) = c.fingerprint.as_deref().filter(|_| c.leaf.is_some()) else { continue };
                let roles_now = &self.host_settings.roles;
                let key = (roles_now.role_id_of(fp), roles_now.has(fp, None, roles::PERM_EDIT_HOME));
                let home = &self.home;
                let sees = *by_role
                    .entry(key)
                    .or_insert_with(|| block == crate::home_data::VALUES_BLOCK || home.visible_block(block, key.0, key.1).is_some());
                if sees {
                    let _ = conn_push(c, frame.clone());
                }
            }
        }
    }

    /// A block that is gone takes its data with it: a later block given the
    /// same id starts empty.
    fn drop_removed_blocks(&mut self, next: &crate::home::Home) {
        let keep: std::collections::HashSet<u64> = next.block_ids().into_iter().collect();
        // Votes are kept by a choice's place in the list: when the choices were reordered or
        // some taken out, the old votes would count for other choices, so they go. Choices
        // only added at the end keep them.
        let choices = |b: &crate::home::Block| -> Vec<String> {
            b.setting("choices").unwrap_or("").lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect()
        };
        let mut recount = Vec::new();
        for id in self.home.block_ids() {
            if let (Some(old), Some(new)) = (self.home.block(id), next.block(id)) {
                if old.kind == "poll" && new.kind == "poll" && !choices(new).starts_with(&choices(old)) {
                    recount.push(id);
                }
            }
        }
        for id in recount {
            self.home_store.drop_room(id);
            self.home_blocks.remove(&id);
            self.home_acts.remove(&id);
            self.home_dirty.insert(id);
        }
        for id in self.home.block_ids() {
            if !keep.contains(&id) {
                self.home_store.drop_room(id);
                self.home_blocks.remove(&id);
                self.home_acts.remove(&id);
                self.home_dirty.remove(&id);
            }
        }
    }

    /// Replace Home whole (an import). Checked like any Home.
    fn replace_home(&mut self, mut home: crate::home::Home) -> Result<u64> {
        home.version = self.home.version + 1;
        home.check()?;
        save_home(&self.dir, &home)?;
        let version = home.version;
        self.drop_removed_blocks(&home);
        self.home = home;
        self.home_floor = version;
        self.home_views.clear();
        // Everything changed: older edits cannot be merged.
        self.home_log.clear();
        self.home_log.push_back((version, vec![crate::home::THEME_ID]));
        let _ = self.send_payload(protocol::encode_app_home_changed(version));
        Ok(version)
    }

    /// Stored messages as the room reads now: none older than the space's
    /// retention, none deleted since, and of each message's edits only the
    /// newest, sent right after the message even from outside the page. The
    /// host cannot read an edit to merge it: the device merges it, after
    /// checking its author signed it.
    fn as_now(&mut self, room: u32, msgs: Vec<crate::chatstore::Stored>) -> Vec<crate::chatstore::Stored> {
        use crate::sealed::{KIND_DELETE, KIND_EDIT, KIND_FILE, KIND_POST, KIND_REACTION};
        if !self.room_changes.contains_key(&room) {
            // shortcut: only deletes and edits within the newest BUILD_BYTES are seen at first; enough unless a room's history is huge.
            let mut c = RoomChanges::default();
            match self.chat_store.newest(room.into(), crate::search::BUILD_BYTES) {
                Ok(all) => {
                    // A bot's delete names no author: the first stored post with its id is the one it removes.
                    let mut posts: HashMap<crate::bots::MessageId, u32> = HashMap::new();
                    for m in &all {
                        if let Some((KIND_POST, id, _, _)) = stored_kind(m.author, &m.payload) {
                            posts.entry(id).or_insert(m.author);
                        }
                        c.note(m.seq, m.author, &m.payload, |id| posts.get(id).copied());
                    }
                }
                Err(e) => self.note_problem(&format!("a node's edits could not be read: {e}")),
            }
            self.room_changes.insert(room, c);
        }
        let (days, now) = (self.host_settings.retention_days, now_unix());
        let changes = &self.room_changes[&room];
        let in_page: std::collections::HashSet<u64> = msgs.iter().map(|m| m.seq).collect();
        let mut out = Vec::with_capacity(msgs.len());
        let mut wanted = Vec::new();
        for m in msgs {
            // The newest segment is never pruned, so retention is also kept here, by each record's time.
            if past_retention(m.at, days, now) {
                continue;
            }
            match stored_kind(m.author, &m.payload) {
                Some((KIND_POST, id, _, _)) => {
                    if changes.deleted.contains(&(m.author, id)) || changes.deleted_by_bot.contains(&id) {
                        continue;
                    }
                    if let Some(&s) = changes.edits.get(&(m.author, id)).filter(|s| !in_page.contains(s)) {
                        wanted.push((out.len(), s));
                    }
                }
                // Shown only with the file itself: one not kept (too large, or pushed out) has nothing to open.
                Some((KIND_FILE, id, _, _)) => {
                    let here = crate::sealed::Envelope::decode(&m.payload).ok().and_then(|e| e.file_hint).is_some_and(|h| self.files.whole(&h.transfer_id).is_some());
                    if !here || changes.deleted.contains(&(m.author, id)) {
                        continue;
                    }
                }
                Some((KIND_EDIT, _, target, whose)) => {
                    let key = (whose.unwrap_or(m.author), target);
                    if changes.deleted.contains(&key) || changes.edits.get(&key) != Some(&m.seq) {
                        continue;
                    }
                }
                Some((KIND_REACTION, _, target, Some(whose))) if changes.deleted.contains(&(whose, target)) => continue,
                Some((KIND_DELETE, _, _, _)) => continue,
                _ => {}
            }
            out.push(m);
        }
        if wanted.is_empty() {
            return out;
        }
        let seqs: Vec<u64> = wanted.iter().map(|(_, s)| *s).collect();
        let edits = self.chat_store.get(room.into(), &seqs).unwrap_or_default();
        for (i, s) in wanted.into_iter().rev() {
            if let Some(e) = edits.iter().find(|e| e.seq == s) {
                out.insert(i + 1, e.clone());
            }
        }
        out
    }

    /// A member asked for a room's earlier messages: only for a room whose
    /// history the host turned on, and that the member may view.
    fn answer_history(&mut self, member: u32, room: u32, before: u64, limit: u16) {
        let allowed = self.reads_back(member, room);
        let Some(&conn) = self.leaf_to_conn.get(&member) else { return };
        let (page, more) = if allowed { self.kept_history(room, before, limit) } else { (Vec::new(), false) };
        let items: Vec<_> = page.into_iter()
            .map(|m| protocol::HistoryItem { seq: m.seq, author: m.author, at: m.at, payload: m.payload })
            .collect();
        self.send_to_conn(conn, protocol::encode_app_history(room, &items, more));
    }

    fn kept_history(&mut self, room: u32, before: u64, limit: u16) -> (Vec<crate::chatstore::Stored>, bool) {
        match self.chat_store.before(room.into(), before, limit as usize) {
            Ok((msgs, more)) => (self.as_now(room, msgs), more),
            Err(e) => {
                self.note_problem(&format!("history could not be read: {e}"));
                (Vec::new(), false)
            }
        }
    }

    fn local_history(&mut self, room: u32, before: u64, limit: u16) {
        let allowed = self.host_settings.room(room).is_some_and(|r| r.history && r.kind == RoomKind::Text)
            && self.reads(room, self.self_id);
        let (page, more) = if allowed { self.kept_history(room, before, limit) } else { (Vec::new(), false) };
        let mut items: Vec<_> = page.into_iter().filter_map(|m| self.local_history_entry(room, m)).collect();
        space::merge_edits(&mut items);
        let found = space::recall_files(&mut self.xfer, room, &mut items);
        let _ = self.space_tx.try_send(SpaceEvent::History { room, items, more });
        for ev in found {
            space::scan_completed(&ev, self.scan_enabled, self.scan_bin.as_deref(), &self.space_tx);
        }
    }

    fn local_history_entry(&mut self, room: u32, stored: crate::chatstore::Stored) -> Option<space::HistoryEntry> {
        let (author, seq, at) = (stored.author, stored.seq, stored.at);
        let (pseudonym, fingerprint) = self.lookup_member(author);
        let base = ChatMessage { sender_leaf: author, pseudonym, fingerprint, is_bot: self.member_is_bot(author), ..Default::default() };
        let (payload, id) = if stored.payload.get(4) == Some(&protocol::APP_SEALED) {
            let env = crate::sealed::Envelope::decode(&stored.payload).ok()?;
            let (id, kind, target, ts) = (env.msg_id, env.kind, env.target, env.ts_ms);
            if env.room != room {
                return None;
            }
            match with_lookup!(self, who, self.keys.open_history(author, env, &who)) {
                Ok(Some(m)) => {
                    if kind == crate::sealed::KIND_EDIT && self.keys.author_of(room, &target) != Some(author) {
                        return None;
                    }
                    (protocol::decode_app_payload(&m.inner).ok()?, Some(id))
                }
                Ok(None) if kind == crate::sealed::KIND_POST => {
                    let chat = ChatMessage { room_id: room, ts, msg_id: id, locked: true, ..base };
                    let payload = protocol::AppPayload::Unknown { typ: protocol::APP_SEALED, ts };
                    return Some(space::HistoryEntry { seq, at, author, chat: Some(chat), payload, file: None });
                }
                _ => return None,
            }
        } else {
            (protocol::decode_app_payload(self.plain_from(author, &stored.payload)?).ok()?, None)
        };
        let chat = space::history_chat(base, &payload, id)
            .filter(|c| c.room_id == room || (c.room_id == 0 && room == GENERAL_TEXT_ROOM_ID));
        Some(space::HistoryEntry { seq, at, author, chat, payload, file: None })
    }

    fn send_chat(&mut self, text: String, room_id: u32) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_text_in(&text, room_id))
    }

    fn send_payload(&mut self, payload: Vec<u8>) -> Result<WireFrame> {
        self.send_payload_flags(payload, true)
    }

    fn send_payload_flags(&mut self, payload: Vec<u8>, _persist: bool) -> Result<WireFrame> {
        if !self.node.allows_chat() {
            return Err(Error::protocol("this host does not carry chat"));
        }
        let own = self.self_id;
        let payload = match payload.get(4) {
            Some(&(protocol::APP_AVATAR | protocol::APP_DISPLAY_NAME)) => protocol::sign_profile(payload, &self.space_id, own, |b| self.identity.sign(b))?,
            _ => payload,
        };
        if crate::e2e::sealable(&payload) {
            return self.send_sealed(payload);
        }
        if let Ok(protocol::AppPayload::TransferControl(c)) = protocol::decode_app_payload(&payload) {
            if c.kind == transfer::ControlKind::Request && self.give_file(own, None, &c) {
                return Ok(WireFrame::new(CHANNEL_APPLICATION, own, 0, 0, payload));
            }
            if c.kind == transfer::ControlKind::Cancel && self.files.author(&c.id.0) == Some(own) {
                self.files.remove(&c.id.0);
            }
        }
        let route = self.route_of(own, &payload);
        self.dispatch_app(own, &payload);
        Ok(self.relay_app(own, payload, None, route))
    }

    /// The host member's own message: shown here at once, and sealed to its
    /// room's readers; or, what is not sealed (a game pack, a theme, a press
    /// on a host bot's card), signed by the host in the clear.
    fn send_sealed(&mut self, payload: Vec<u8>) -> Result<WireFrame> {
        let own = self.self_id;
        let sealed = {
            let (roster, names, bots) = (&self.roster, &self.display_names, &self.hostbots);
            let mentioned = |text: &str| {
                let members: Vec<(u32, String, String)> = roster
                    .list()
                    .iter()
                    .map(|m| {
                        let fp = roster.fingerprint(m.leaf);
                        let name = names.get(&crate::names::fingerprint_key(&fp)).cloned().unwrap_or_else(|| m.pseudonym.clone());
                        (m.leaf, fp, name)
                    })
                    .collect();
                crate::e2e::mentioned_ids(text, members.iter().map(|(id, fp, n)| (*id, fp.as_str(), n.as_str())))
            };
            let card_box = |author: u32| (author != own && !bots.is_host_bot(author)).then(|| roster.sealable(author).map(<[u8]>::to_vec)).flatten();
            self.keys.seal(&payload, &mentioned, &card_box)
        };
        match sealed {
            None if crate::e2e::sealed_kind(&payload) => {
                let signed = protocol::sign_plain(payload.clone(), &self.space_id, own, |b| self.identity.sign(b))?;
                let route = self.route_of(own, &payload);
                self.dispatch_app(own, &payload);
                Ok(self.relay_app(own, signed, None, route))
            }
            None => {
                let route = self.route_of(own, &payload);
                self.dispatch_app(own, &payload);
                Ok(self.relay_app(own, payload, None, route))
            }
            Some(Err(e)) => Err(e),
            Some(Ok(sent)) => {
                let id = match &sent {
                    crate::e2e::Sent::Later(id) => *id,
                    crate::e2e::Sent::Now(ps) => ps.last().and_then(|p| crate::sealed::Envelope::decode(p).ok()).map_or([0; 16], |e| e.msg_id),
                };
                // Shown here at once, as the host's own messages always were.
                self.opened = Some((id, false));
                self.dispatch_app(own, &payload);
                self.opened = None;
                match sent {
                    crate::e2e::Sent::Now(ps) => {
                        let mut last = None;
                        for p in ps {
                            last = Some(self.relay_own(p));
                        }
                        last.ok_or_else(|| Error::protocol("nothing was sealed"))
                    }
                    crate::e2e::Sent::Later(id) => Ok(WireFrame::new(CHANNEL_APPLICATION, own, 0, 0, id.to_vec())),
                }
            }
        }
    }

    /// A key message or sealed envelope the host member made, passed on.
    fn relay_own(&mut self, payload: Vec<u8>) -> WireFrame {
        let own = self.self_id;
        let route = self.route_of(own, &payload);
        match protocol::decode_app_payload(&payload) {
            Ok(protocol::AppPayload::RoomKey(m)) => self.keep_room_key(own, &m),
            Ok(protocol::AppPayload::Sealed(e)) if matches!(e.kind, crate::sealed::KIND_POST | crate::sealed::KIND_FILE) => {
                let fp = self.fingerprint_of(own);
                self.note_rich_author(e.msg_id, fp);
            }
            _ => {}
        }
        self.relay_app(own, payload, None, route)
    }

    fn display_name_for(&self, fingerprint: &str) -> Option<String> {
        let key = crate::names::fingerprint_key(fingerprint);
        self.display_names.get(&key).cloned()
    }

    /// A name or avatar signed by the key its sender signs in with.
    fn profile_signed(&self, sender: u32, payload: &[u8], signature: &[u8]) -> bool {
        self.roster.get(sender).is_some_and(|m| protocol::profile_signed_by(&self.space_id, sender, payload, signature, &m.signature_key))
    }

    fn lookup_member(&self, id: u32) -> (String, String) {
        match self.roster.get(id) {
            Some(m) => {
                let fp = self.roster.fingerprint(id);
                let name = self.display_name_for(&fp).unwrap_or_else(|| m.pseudonym.clone());
                (name, fp)
            }
            None => ("?".into(), String::new()),
        }
    }

    /// The fingerprint of member `id`, without the display name.
    fn fingerprint_of(&self, id: u32) -> String {
        self.roster.fingerprint(id)
    }

    fn is_member_leaf(&self, id: u32) -> bool {
        self.roster.contains(id)
    }

    fn dispatch_app(&mut self, sender_leaf: u32, bytes: &[u8]) {
        let (pseudo, fp) = self.lookup_member(sender_leaf);
        match protocol::decode_app_payload(bytes) {
            Ok(protocol::AppPayload::Text { text, room_id, ts }) => {
                // Sealed: the envelope's id. A bot's plaintext: worked out from it.
                let (msg_id, mention) = self.opened.unwrap_or_else(|| (crate::bots::legacy_message_id(sender_leaf, ts, room_id, &text), false));
                if self.opened.is_none() {
                    self.keys.note_plain_author(room_id, msg_id, sender_leaf);
                }
                // A plain message can be edited or deleted by its author like
                // a rich one: remember who wrote it.
                self.note_rich_author(msg_id, fp.clone());
                let for_bots = (!self.hostbots.is_empty()).then(|| text.clone());
                let _ = self.chat_tx.try_send(ChatMessage {
                    ts,
                    msg_id,
                    sender_leaf,
                    pseudonym: pseudo,
                    fingerprint: fp,
                    text,
                    room_id,
                    is_bot: self.member_is_bot(sender_leaf),
                    mention,
                    ..Default::default()
                });
                if let Some(text) = for_bots {
                    let member = self.member_ref(sender_leaf);
                    self.hostbot_event(crate::hostbots::Event::Message { room: room_id, msg: msg_id, member, text: Some(text) });
                }
            }
            Ok(protocol::AppPayload::File {
                name,
                bytes,
                room_id,
                ..
            }) => {
                let msg = FileMessage {
                    sender_leaf,
                    pseudonym: pseudo,
                    fingerprint: fp,
                    filename: name,
                    bytes,
                    scan: crate::scan::ScanStatus::NotScanned { reason: "not scanned yet".into() },
                    room_id,
                };
                // Scanned off this thread: a scan must not stop the host.
                crate::scan::deliver(&mut self.scan_worker, self.scan_enabled, self.scan_bin.as_deref(), msg, &self.file_tx);
            }
            Ok(protocol::AppPayload::BoxKey(key)) => {
                // Checked against the key this member signs in with, for this hub and id.
                let signed = sender_leaf != self.self_id && self.roster.get(sender_leaf).is_some_and(|m| key.verify(&self.space_id, sender_leaf, &m.signature_key));
                if signed && self.roster.set_box_key(sender_leaf, key) {
                    if let Some(m) = self.roster.get(sender_leaf).cloned() {
                        let entry = self.roster.entry(&m, false);
                        let record = box_key_record(vec![entry.clone()]);
                        let kept = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.box_keys()).and_then(|mut f| f.write_all(&record));
                        if let Err(e) = kept {
                            eprintln!("freespeak host: a box key could not be kept: {e}");
                        }
                        self.publish_roster(crate::members::RosterUpdate { full: false, partial: false, entries: vec![entry] });
                        let _ = self.space_tx.try_send(SpaceEvent::MembershipChanged);
                    }
                }
            }
            Ok(protocol::AppPayload::Avatar { png, ts, .. }) => {
                self.profile_clock.note(sender_leaf, protocol::APP_AVATAR, ts);
                // Each change is written and synced: how often a member sends one is limited
                // before it gets here (handle_application), and repeats are skipped.
                if crate::avatar::acceptable_received(&png) {
                    let path = self.dir.avatar_file(&fp);
                    if !std::fs::read(&path).is_ok_and(|b| b == png) {
                        let _ = std::fs::create_dir_all(self.dir.avatars());
                        let _ = crate::storage::atomic_write(&path, &png);
                    }
                    let _ = self.profile_tx.try_send(ProfileUpdate {
                        sender_leaf,
                        fingerprint: fp,
                        display_name: None,
                        avatar_png: Some(png),
                    });
                }
            }
            Ok(protocol::AppPayload::DisplayName { name, ts, .. }) => {
                self.profile_clock.note(sender_leaf, protocol::APP_DISPLAY_NAME, ts);
                let key = crate::names::fingerprint_key(&fp);
                if !name.is_empty()
                    && name.len() <= protocol::MAX_DISPLAY_NAME_BYTES
                    && crate::names::name_ok(&name)
                {
                    if self.display_names.get(&key) != Some(&name) {
                        self.display_names.insert(key, name.clone());
                        let _ = crate::names::save_book(&self.dir.display_names(), &self.display_names);
                    }
                    let _ = self.profile_tx.try_send(ProfileUpdate {
                        sender_leaf,
                        fingerprint: fp,
                        display_name: Some(name),
                        avatar_png: None,
                    });
                }
            }
            Ok(
                ref payload @ (protocol::AppPayload::Manifest(_)
                | protocol::AppPayload::Chunk { .. }
                | protocol::AppPayload::TransferControl(_)),
            ) => {
                match space::handle_app(
                    &mut self.xfer,
                    self.self_id,
                    sender_leaf,
                    payload,
                ) {
                    Ok(Some(ev)) => self.on_space_transfer(ev, sender_leaf, &pseudo, &fp),
                    Ok(None) => self.finish_transfers(sender_leaf, &pseudo, &fp, true),
                    Err(e) => {
                        let _ = self.space_tx.try_send(SpaceEvent::Transfer {
                            event: transfer::TransferEvent::Failed {
                                id: transfer::TransferId([0u8; 16]),
                                reason: e.to_string(),
                            },
                            sender_leaf,
                            pseudonym: pseudo.clone(),
                            fingerprint: fp.clone(),
                        });
                    }
                }
            }
            Ok(protocol::AppPayload::LinkPreview {
                preview, room_id, ..
            }) => {
                let _ = self.chat_tx.try_send(crate::host::ChatMessage {
                    sender_leaf,
                    pseudonym: pseudo.clone(),
                    fingerprint: fp.clone(),
                    text: format!("[preview] {} — {}", preview.title, preview.url),
                    room_id,
                    ..Default::default()
                });
            }
            Ok(protocol::AppPayload::HostPolicy { .. }) => {
                // Only the host sends a policy, and what goes out is the members' trimmed
                // copy (space::for_members): the host keeps and shows its own full settings.
                self.xfer.max_bytes = self.host_settings.max_attachment_bytes;
                let _ = self.space_tx.try_send(SpaceEvent::Policy(self.host_settings.clone()));
            }
            Ok(protocol::AppPayload::GameIndex { text, .. }) => {
                if let Some(sha) = space::parse_theme_get(&text) {
                    // A member asks for the space's theme: only the package the policy
                    // announces, only as published, and at most once a while (each offer
                    // goes to everyone).
                    let now = Instant::now();
                    let key = format!("theme:{sha}");
                    let recent = self.game_offered.get(&key).is_some_and(|t| now.duration_since(*t) < GAME_OFFER_EVERY);
                    // Only the announced package is looked at, and looking (hashing it) counts
                    // as an offer: a file that no longer matches is not hashed again for
                    // every member who asks.
                    let announced = self.host_settings.theme_sha256 == sha;
                    if !recent && announced {
                        if self.game_offered.len() >= crate::game::MAX_INDEX_ENTRIES {
                            self.game_offered.retain(|_, t| now.duration_since(*t) < GAME_OFFER_EVERY);
                        }
                        self.game_offered.insert(key, now);
                        if let Some(path) = space::resolve_theme_file(&self.dir.host_themes(), &self.host_settings, &sha) {
                            let _ = self.offer_xfer(&path, &format!("{sha}.fstheme"), transfer::FLAG_THEME, 0);
                        }
                    }
                } else if let Some(key) = space::parse_game_get(&text) {
                    // Each offer goes to the whole group, so one file is
                    // offered at most once a while, however often it is asked for.
                    let now = Instant::now();
                    let recent = self.game_offered.get(&key).is_some_and(|t| now.duration_since(*t) < GAME_OFFER_EVERY);
                    // Only a published key is looked at, and looking (hashing the file)
                    // counts as an offer, whether or not the file still matches.
                    let published = self.game.get(&key).is_some();
                    let path = if recent || !published {
                        None
                    } else {
                        if self.game_offered.len() >= crate::game::MAX_INDEX_ENTRIES {
                            self.game_offered.retain(|_, t| now.duration_since(*t) < GAME_OFFER_EVERY);
                        }
                        self.game_offered.insert(key.clone(), now);
                        space::resolve_game_file(&self.dir.game_files(), &self.game, &key)
                    };
                    if let Some(path) = path {
                        let name = path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("game.bin")
                            .to_string();
                        let _ = self.offer_xfer(&path, &name, transfer::FLAG_GAME, 0);
                    }
                } else if let Ok(idx) = GameIndex::parse(&text) {
                    self.game = idx.clone();
                    let _ = crate::game::save(&self.dir.game_files(), &idx);
                    let _ = self.space_tx.try_send(SpaceEvent::Game(idx));
                }
            }
            Ok(protocol::AppPayload::RoomJoin { room_id }) => {
                let _ = self.assign_voice_room(sender_leaf, room_id);
            }
            Ok(protocol::AppPayload::RoomOp(op)) => {
                let _ = self.apply_room_op(sender_leaf, op);
            }
            Ok(protocol::AppPayload::ModOp(op)) => {
                let _ = self.apply_mod_op(sender_leaf, op);
            }
            // The host's own roster, echoed by its own send; nothing to do.
            Ok(protocol::AppPayload::Roster(_)) => {}
            Ok(protocol::AppPayload::RoleState(_)) => {
                // What went out is the members' copy, without the ban list; the host's UI keeps it.
                if sender_leaf == self.self_id {
                    let _ =self.space_tx.try_send(SpaceEvent::Roles(self.host_settings.roles.clone()));
                }
            }
            Ok(protocol::AppPayload::RoomSeats(_)) => {
                if sender_leaf == self.self_id {
                    // `publish_rooms` already holds the state with these seats.
                    if let Some(state) = self.sent_rooms.clone() {
                        self.refresh_voice_room(&state);
                        let _ = self.space_tx.try_send(SpaceEvent::Rooms(state));
                    }
                }
            }
            // The host's own role changes; `publish_roles` told its UI.
            Ok(protocol::AppPayload::RoleChanges(_)) => {}
            Ok(protocol::AppPayload::HistoryGet { room, before, limit }) => {
                if sender_leaf != self.self_id && self.history_rate.allow(sender_leaf) {
                    self.answer_history(sender_leaf, room, before, limit);
                }
            }
            Ok(protocol::AppPayload::History { .. }) => {}
            Ok(protocol::AppPayload::Watch { all, rooms }) => {
                if let Some(c) = self.leaf_to_conn.get(&sender_leaf).and_then(|id| self.conns.get(id)) {
                    let mut w = c.watch.borrow_mut();
                    if all {
                        *w = None;
                    } else {
                        let old = w.take().unwrap_or_default();
                        let rooms: std::collections::HashSet<u32> = rooms.into_iter().collect();
                        // What is shown now is read.
                        let unread = old.unread.into_iter().filter(|(r, _)| !rooms.contains(r)).collect();
                        *w = Some(Watch { rooms, unread, dirty: true });
                    }
                }
            }
            Ok(protocol::AppPayload::Unread(_)) => {}
            Ok(protocol::AppPayload::HomeGet { have }) => {
                if sender_leaf != self.self_id && self.home_get_rate.allow(sender_leaf) {
                    self.send_home(sender_leaf, have);
                }
            }
            Ok(protocol::AppPayload::HomeEdit { base, ops }) => {
                if sender_leaf != self.self_id {
                    if let Err(e) = self.edit_home(sender_leaf, base, &ops) {
                        if let Some(&conn) = self.leaf_to_conn.get(&sender_leaf) {
                            let reason = match &e {
                                Error::Protocol(m) => m.clone(),
                                other => other.to_string(),
                            };
                            self.send_to_conn(conn, protocol::encode_app_home_rejected(self.home.version, &reason));
                        }
                    }
                }
            }
            Ok(protocol::AppPayload::HomeChanged { version }) => {
                if sender_leaf == self.self_id {
                    let _ = self.space_tx.try_send(SpaceEvent::HomeChanged { version });
                }
            }
            Ok(protocol::AppPayload::Home { .. }) | Ok(protocol::AppPayload::HomeRejected { .. }) => {}
            Ok(protocol::AppPayload::HomeDataGet { block }) => {
                // Reads have a budget of their own: opening a big Home must not use up what
                // a member has for voting or posting, nor leave blocks past the first few empty.
                if sender_leaf != self.self_id && self.home_data_rate.allow(sender_leaf) {
                    let conn = self.leaf_to_conn.get(&sender_leaf).copied();
                    if let (Some(conn), Ok(view)) = (conn, self.home_view(sender_leaf, block)) {
                        self.send_to_conn(conn, protocol::encode_app_home_data(block, &view.format()));
                    }
                }
            }
            Ok(protocol::AppPayload::HomeAct { block, text }) => {
                if sender_leaf != self.self_id {
                    let res = if self.home_rate.allow(sender_leaf) {
                        self.home_act(sender_leaf, block, &text)
                    } else {
                        Err(Error::protocol("you are doing that too fast"))
                    };
                    if let Err(e) = res {
                        if let Some(&conn) = self.leaf_to_conn.get(&sender_leaf) {
                            let reason = match &e {
                                Error::Protocol(m) => m.clone(),
                                other => other.to_string(),
                            };
                            self.send_to_conn(conn, protocol::encode_app_home_act_refused(block, &reason));
                        }
                    }
                }
            }
            Ok(protocol::AppPayload::HomeDataChanged { block, version }) => {
                if sender_leaf == self.self_id {
                    let _ = self.space_tx.try_send(SpaceEvent::HomeDataChanged { block, version });
                }
            }
            Ok(protocol::AppPayload::HomeData { .. }) | Ok(protocol::AppPayload::HomeActRefused { .. }) => {}
            Ok(protocol::AppPayload::RosterGet { ids }) => {
                if sender_leaf != self.self_id && self.roster_rate.allow(sender_leaf) {
                    let entries = ids.iter().filter_map(|id| self.roster.get(*id).map(|m| self.roster.entry(m, false))).collect();
                    let update = crate::members::RosterUpdate { full: false, partial: false, entries };
                    if let Some(&conn) = self.leaf_to_conn.get(&sender_leaf) {
                        self.send_to_conn(conn, protocol::encode_app_roster(&update));
                    }
                }
            }
            Ok(protocol::AppPayload::RosterPage { after, limit, online }) => {
                if sender_leaf != self.self_id && self.roster_rate.allow(sender_leaf) {
                    let limit = (limit as usize).clamp(1, crate::members::MAX_ROSTER_PAGE);
                    let is_online = |id: u32| id == self.self_id || self.leaf_to_conn.contains_key(&id);
                    let (entries, next) = self.roster.page(after, limit, |id| !online || is_online(id));
                    let on: Vec<u32> = entries.iter().map(|e| e.id).filter(|id| is_online(*id)).collect();
                    let total = if online { self.leaf_to_conn.len() as u32 + 1 } else { self.roster.len() as u32 };
                    let update = crate::members::RosterUpdate { full: false, partial: false, entries };
                    if let Some(&conn) = self.leaf_to_conn.get(&sender_leaf) {
                        self.send_to_conn(conn, protocol::encode_app_roster_page_result(&update, &on, next, total));
                    }
                }
            }
            Ok(protocol::AppPayload::RosterPageResult { .. }) => {}
            Ok(protocol::AppPayload::Sealed(env)) => self.on_sealed(sender_leaf, *env),
            Ok(protocol::AppPayload::RoomKey(msg)) => {
                self.keep_room_key(sender_leaf, &msg);
                if sender_leaf != self.self_id {
                    let out = with_lookup!(self, who, self.keys.on_room_key(sender_leaf, *msg, &who));
                    self.after_keys(out);
                }
            }
            Ok(protocol::AppPayload::KeysGet { since }) => {
                // Once a session, so seldom: answering reads the whole mailbox.
                if sender_leaf != self.self_id && self.keys_get_rate.allow(sender_leaf) {
                    self.answer_keys_get(sender_leaf, since);
                }
            }
            Ok(protocol::AppPayload::KeyAsk { room, key_id }) => {
                if sender_leaf != self.self_id && self.key_rate.allow(sender_leaf) {
                    self.pass_key_ask(sender_leaf, room, &key_id);
                }
            }
            Ok(protocol::AppPayload::ChainGet { room, .. }) => {
                if sender_leaf != self.self_id && self.key_rate.allow(sender_leaf) {
                    if let Some(&conn) = self.leaf_to_conn.get(&sender_leaf) {
                        let chain = self.mailbox.chain_of(room);
                        self.send_to_conn(conn, protocol::encode_app_chain(room, &chain));
                    }
                }
            }
            Ok(protocol::AppPayload::ReadersGet { room, after, limit }) => {
                if sender_leaf != self.self_id && self.key_rate.allow(sender_leaf) {
                    self.answer_readers(sender_leaf, room, after, limit);
                }
            }
            // The host's own word; it never takes them from a member.
            Ok(protocol::AppPayload::KeyNeeded { .. })
            | Ok(protocol::AppPayload::Chain { .. })
            | Ok(protocol::AppPayload::Readers { .. })
            | Ok(protocol::AppPayload::ReadersChanged { .. }) => {}
            Ok(protocol::AppPayload::BotsGet) => {
                if sender_leaf != self.self_id {
                    if let Some(list) = self.bots_for(sender_leaf) {
                        if let Some(&conn) = self.leaf_to_conn.get(&sender_leaf) {
                            self.send_to_conn(conn, protocol::encode_app_bots(&list));
                        }
                    }
                }
            }
            Ok(protocol::AppPayload::BotPut { id, scopes, role, config, script }) => {
                if sender_leaf != self.self_id {
                    let res = self.remote_bot_put(sender_leaf, id, scopes, role, &config, &script);
                    self.bot_result(sender_leaf, id, res);
                }
            }
            Ok(protocol::AppPayload::BotRemove { id }) => {
                if sender_leaf != self.self_id {
                    let res = self.remote_bot_check(sender_leaf, id).and_then(|_| self.remove_leaf(id).map(|_| id));
                    self.bot_result(sender_leaf, id, res);
                }
            }
            Ok(protocol::AppPayload::BotEnable { id, on }) => {
                if sender_leaf != self.self_id {
                    let res = self.remote_bot_check(sender_leaf, id).and_then(|_| self.hostbots.set_enabled(id, on, now_unix()).map(|_| id));
                    self.bot_result(sender_leaf, id, res);
                }
            }
            Ok(protocol::AppPayload::Bots(_)) | Ok(protocol::AppPayload::BotResult { .. }) => {}
            Ok(protocol::AppPayload::RoomState(state)) => {
                if sender_leaf == self.self_id {
                    // Every change of who sits where goes out through here.
                    self.refresh_voice_room(&state);
                    let _ = self.space_tx.try_send(SpaceEvent::Rooms(state));
                }
            }
            Ok(protocol::AppPayload::Sticker { ts, room_id, source }) => {
                // The art is parsed here, with the same bounds on every device,
                // and a sticker that does not parse is dropped.
                if let Ok(glyph) = crate::art::builtin().parse_sticker(&source) {
                    let text = format!(":{}:", glyph.name);
                    let msg_id = self.opened.map_or_else(|| crate::bots::legacy_message_id(sender_leaf, ts, room_id, &source), |(id, _)| id);
                    let _ = self.chat_tx.try_send(crate::host::ChatMessage {
                        sender_leaf,
                        pseudonym: pseudo.clone(),
                        fingerprint: fp.clone(),
                        msg_id,
                        ts,
                        text,
                        room_id,
                        sticker: Some(source),
                        is_bot: self.member_is_bot(sender_leaf),
                        ..Default::default()
                    });
                }
            }
            Ok(protocol::AppPayload::Bot(payload)) => {
                self.dispatch_bot(sender_leaf, payload, &pseudo, &fp);
            }
            Ok(protocol::AppPayload::Screen(op)) => {
                use crate::screen::ScreenOp;
                let own = self.self_id;
                match op {
                    ScreenOp::Start(info) => {
                        let rate = self.host_settings.screen_max_kbps.max(1) as u64 * 1000 / 8;
                        // Two seconds of burst lets a keyframe through without starving what follows.
                        // A share announced again, or swapped for a new one, keeps what it has
                        // spent: a fresh budget starts full, so restarting must not buy a burst.
                        let old = self.screens.remove(&sender_leaf);
                        let budget = match &old {
                            Some((_, b)) => b.clone(),
                            None => crate::screen::ByteBudget::new(rate, rate * 2),
                        };
                        self.screens.insert(sender_leaf, (info, budget));
                        let for_me = sender_leaf != own && self.screen_viewer(sender_leaf, &info, own);
                        let out = match self.voice_keys.as_mut() {
                            // The host's own share: its key goes, sealed, to the people it is for.
                            // The same share announced again (for someone who came later)
                            // keeps its key.
                            Some(_) if sender_leaf == own && old.as_ref().is_some_and(|(o, _)| o.stream_id == info.stream_id) => Vec::new(),
                            Some(ring) if sender_leaf == own => {
                                if let Some((o, _)) = old {
                                    ring.stop_share(&o.stream_id);
                                }
                                ring.start_share(info.stream_id, info.target).unwrap_or_default()
                            }
                            Some(ring) => {
                                if for_me {
                                    ring.expect_share(sender_leaf, info.stream_id).into_iter().collect()
                                } else {
                                    ring.forget_shares_of(sender_leaf);
                                    Vec::new()
                                }
                            }
                            None => Vec::new(),
                        };
                        self.send_voice_key_msgs(out);
                    }
                    ScreenOp::Stop { stream_id } => {
                        if self.screens.get(&sender_leaf).is_some_and(|(i, _)| i.stream_id == stream_id) {
                            self.screens.remove(&sender_leaf);
                            if let Some(v) = &self.voice {
                                let _ = v.send(VoiceCmd::ShareAudioEnd { sharer: sender_leaf });
                            }
                        }
                        self.screen_asm.forget(sender_leaf, Some(stream_id));
                        if let Some(ring) = self.voice_keys.as_mut() {
                            if sender_leaf == own {
                                ring.stop_share(&stream_id);
                            } else {
                                ring.forget_shares_of(sender_leaf);
                            }
                        }
                    }
                    ScreenOp::KeyframeRequest { .. } => {}
                }
                let _ = self.space_tx.try_send(SpaceEvent::Screen { leaf: sender_leaf, op });
            }
            Ok(protocol::AppPayload::VoiceKey { msg, body, signature }) => {
                // Signed by the member it claims to be from, or ignored.
                let signed_by_sender = self.roster.get(sender_leaf).is_some_and(|m| {
                    identity::verify_ed25519(&m.signature_key, &protocol::voice_key_sign_payload(sender_leaf, &body), &signature).is_ok()
                });
                if !signed_by_sender {
                    return;
                }
                let Some(ring) = self.voice_keys.as_mut() else { return };
                if let Ok((out, changed)) = ring.on_message(sender_leaf, msg) {
                    self.send_voice_key_msgs(out);
                    if changed {
                        self.push_voice_keys();
                    }
                }
            }
            Ok(protocol::AppPayload::Unknown { .. }) => {}
            Err(_) => {}
        }
    }

    /// A sealed message from a member: its author is noted from the header
    /// (only they may edit it), and its inside is handled where the host
    /// member reads the room. Elsewhere host bots hear only that a message
    /// was sent.
    fn on_sealed(&mut self, sender: u32, env: crate::sealed::Envelope) {
        use crate::sealed::{KIND_FILE, KIND_POST};
        if matches!(env.kind, KIND_POST | KIND_FILE) {
            let fp = self.fingerprint_of(sender);
            self.note_rich_author(env.msg_id, fp);
        }
        if sender == self.self_id {
            return;
        }
        if !self.keys.reads(env.room) {
            if env.kind == KIND_POST && !self.hostbots.is_empty() {
                let member = self.member_ref(sender);
                self.hostbot_event(crate::hostbots::Event::Message { room: env.room, msg: env.msg_id, member, text: None });
            }
            return;
        }
        if let Ok(Some(m)) = with_lookup!(self, who, self.keys.open_live(sender, env, &who)) {
            self.dispatch_opened(m);
        }
    }

    /// Handle what a sealed message held, as from its author.
    fn dispatch_opened(&mut self, m: crate::e2e::OpenedMsg) {
        let own = self.self_id;
        let from_bot = self.member_is_bot(m.sender);
        let (name, fp) = self.lookup_member(own);
        let text = protocol::decode_app_payload(&m.inner).map(|p| crate::e2e::inner_text(&p).to_string()).unwrap_or_default();
        let mention = crate::e2e::mentions_me(&m.env, own, from_bot, &text, &fp, &name);
        self.opened = Some((m.env.msg_id, mention));
        self.dispatch_app(m.sender, &m.inner);
        self.opened = None;
    }

    /// What the host member's keys answered: sent on, opened, warned about.
    fn after_keys(&mut self, out: crate::e2e::Outcome) {
        for p in out.send {
            self.relay_own(p);
        }
        for m in out.opened {
            self.dispatch_opened(m);
        }
        for (room, leaf) in out.strangers {
            let _ = self.space_tx.try_send(SpaceEvent::UnknownReader { room, leaf });
        }
    }

    /// Keep a checked key message in the mailbox, with only the copies for
    /// the room's readers.
    fn keep_room_key(&mut self, giver: u32, msg: &crate::room_keys::RoomKeyMsg) {
        let room = msg.header.room;
        let mut msg = msg.clone();
        msg.copies.retain(|(id, _)| self.reads(room, *id));
        self.mailbox.add(giver, msg);
    }

    /// Whether `member` reads `room`, as the host last told everyone.
    fn reads(&self, room: u32, member: u32) -> bool {
        self.readers.get(&room).is_some_and(|(_, s)| s.contains_key(&member))
    }

    /// A device signed in and asks for its mailbox: every key sealed to it,
    /// each from its giver. Rooms it reads whose newest key it was never
    /// given are asked of online readers who hold it.
    fn answer_keys_get(&mut self, member: u32, since: u64) {
        let Some(&conn) = self.leaf_to_conn.get(&member) else { return };
        for (giver, msg) in self.mailbox.for_member(member, since) {
            let frame = WireFrame::new(CHANNEL_APPLICATION, giver, 0, self.app_seq, protocol::encode_app_room_key(&msg));
            self.app_seq += 1;
            if let Some(c) = self.conns.get(&conn) {
                let _ = conn_push(c, frame);
            }
        }
        let rooms: Vec<u32> = self.readers.iter().filter(|(_, (_, s))| s.contains_key(&member)).map(|(r, _)| *r).collect();
        for room in rooms {
            if self.mailbox.holds(room, member) == Some(false) {
                self.key_needed(room, &[member]);
                // To the device itself: a key is coming, so it waits for it
                // rather than make a new generation with no link back.
                self.send_to_conn(conn, protocol::encode_app_key_needed(room, &[member]));
            }
        }
        // Room 0: that was all of the mailbox.
        self.send_to_conn(conn, protocol::encode_app_key_needed(0, &[]));
    }

    /// Ask a few online readers who hold `room`'s newest key to give it to `members`.
    fn key_needed(&mut self, room: u32, members: &[u32]) {
        let Some((_, _, holders)) = self.mailbox.current.get(&room) else { return };
        let own = self.self_id;
        let helpers: Vec<u32> = holders
            .iter()
            .copied()
            .filter(|h| !members.contains(h) && self.reads(room, *h) && (*h == own || self.leaf_to_conn.contains_key(h)))
            .take(KEY_HELPERS)
            .collect();
        for h in helpers {
            if h == own {
                let out = self.keys.on_key_needed(room, members);
                for p in out {
                    self.relay_own(p);
                }
            } else if let Some(&conn) = self.leaf_to_conn.get(&h) {
                self.send_to_conn(conn, protocol::encode_app_key_needed(room, members));
            }
        }
    }

    /// A device cannot open a message: its ask goes to the room's online
    /// readers, from it, and the host member answers if it can.
    fn pass_key_ask(&mut self, asker: u32, room: u32, key_id: &crate::sealed::KeyId) {
        if !self.reads(room, asker) {
            return;
        }
        let frame = WireFrame::new(CHANNEL_APPLICATION, asker, 0, self.app_seq, protocol::encode_app_key_ask(room, key_id));
        self.app_seq += 1;
        // A few online readers who hold the room's key, not everyone: one ask
        // must not make every reader answer.
        let own = self.self_id;
        let helpers: Vec<u32> = self
            .mailbox
            .current
            .get(&room)
            .map(|(_, _, h)| h.iter().copied().filter(|m| *m != asker && *m != own && self.reads(room, *m) && self.leaf_to_conn.contains_key(m)).take(KEY_HELPERS).collect())
            .unwrap_or_default();
        for h in helpers {
            if let Some(c) = self.leaf_to_conn.get(&h).and_then(|id| self.conns.get(id)) {
                let _ = conn_push(c, frame.clone());
            }
        }
        if self.keys.reads(room) {
            for p in self.keys.on_key_ask(asker, room, key_id) {
                self.relay_own(p);
            }
        }
    }

    /// A page of `room`'s readers, for a member who reads it (who reads a
    /// private room is not everyone's to know).
    fn answer_readers(&mut self, member: u32, room: u32, after: u32, limit: u16) {
        let Some(&conn) = self.leaf_to_conn.get(&member) else { return };
        let (version, entries, next) = match self.readers.get(&room).filter(|(_, s)| s.contains_key(&member)) {
            Some((v, set)) => {
                let limit = (limit as usize).clamp(1, protocol::MAX_READERS_PAGE);
                let page: Vec<u32> = set.range(after..).map(|(id, _)| *id).take(limit + 1).collect();
                let next = page.get(limit).copied().unwrap_or(0);
                let entries = page.iter().take(limit).filter_map(|id| self.roster.get(*id).map(|m| self.roster.entry(m, false))).collect();
                (*v, entries, next)
            }
            None => (0, Vec::new(), 0),
        };
        let page = crate::members::RosterUpdate { full: false, partial: false, entries };
        self.send_to_conn(conn, protocol::encode_app_readers(room, version, &page, next));
    }

    /// Who reads `room` now: members who may view it, bots it is opened to,
    /// and the host's own member when it reads (the desktop app always; a
    /// headless host only where a room is opened to one of its bots, whose
    /// reading it does).
    fn readers_of(&self, room: u32) -> Readers {
        let roles = &self.host_settings.roles;
        let bots = self.host_settings.bots_of(room);
        let host_reads = self.host_settings.host_reads || bots.iter().any(|b| self.hostbots.is_host_bot(*b));
        let mut by_role: HashMap<u32, bool> = HashMap::new();
        let mut out = Readers::new();
        let key = |id: u32| self.roster.box_key(id).map(|k| k.public.clone()).unwrap_or_default();
        for m in self.roster.list() {
            if m.leaf == self.self_id {
                if host_reads {
                    out.insert(m.leaf, key(m.leaf));
                }
                continue;
            }
            if self.hostbots.is_host_bot(m.leaf) {
                continue;
            }
            let fp = self.roster.fingerprint(m.leaf);
            if (m.is_bot || roles.is_bot(&fp)) && !bots.contains(&m.leaf) {
                continue;
            }
            let role = roles.role_id_of(&fp);
            let view = *by_role.entry(role).or_insert_with(|| roles.effective_for_role(role, Some(room)) & PERM_VIEW == PERM_VIEW);
            if view || roles.is_room_guest(room, &fp) {
                out.insert(m.leaf, key(m.leaf));
            }
        }
        out
    }

    /// Work out every room's readers again and tell each room's readers what
    /// changed; members who start reading are given the key by a reader.
    fn refresh_readers(&mut self) {
        self.readers_dirty = false;
        let rooms: Vec<u32> = self.host_settings.rooms.iter().map(|r| r.id).collect();
        self.readers.retain(|r, _| rooms.contains(r));
        for room in rooms {
            let now = self.readers_of(room);
            let (version, before) = self.readers.get(&room).cloned().unwrap_or_default();
            if version != 0 && now == before {
                continue;
            }
            let version = version + 1;
            // New readers, and readers whose box key is new: their entries again.
            let added: Vec<u32> = now.iter().filter(|(id, k)| before.get(id) != Some(k)).map(|(id, _)| *id).collect();
            let removed: Vec<u32> = before.keys().filter(|id| !now.contains_key(id)).copied().collect();
            let fresh: Vec<u32> = added.iter().copied().filter(|id| !before.contains_key(id)).collect();
            self.readers.insert(room, (version, now.clone()));
            // The host member's own ring hears the whole list.
            let entries: Vec<crate::members::RosterEntry> = now.keys().filter_map(|id| self.roster.get(*id).map(|m| self.roster.entry(m, false))).collect();
            let _ = self.space_tx.try_send(SpaceEvent::Readers { room, readers: entries.iter().map(|e| (e.id, e.host, e.bot)).collect() });
            let infos = crate::e2e::readers_from(&entries, &self.roster);
            let (_, out) = with_lookup!(self, who, self.keys.on_readers_page(room, version, infos, 0, &who));
            self.after_keys(out);
            let moderator = self.host_settings.roles.has(&self.fingerprint_of(self.self_id), Some(room), roles::PERM_MANAGE_MESSAGES);
            self.keys.set_moderator(room, moderator);
            if version == 1 {
                continue;
            }
            let add = crate::members::RosterUpdate { full: false, partial: false, entries: entries.into_iter().filter(|e| added.contains(&e.id)).collect() };
            let frame = WireFrame::new(CHANNEL_APPLICATION, self.self_id, 0, self.app_seq, protocol::encode_app_readers_changed(room, version, &add, &removed));
            self.app_seq += 1;
            for c in self.conns.values() {
                if c.leaf.is_some_and(|l| now.contains_key(&l)) {
                    let _ = conn_push(c, frame.clone());
                }
            }
            // A reader whose box key just came may have been skipped by the last key too.
            let online: Vec<u32> = added.into_iter().filter(|m| self.leaf_to_conn.contains_key(m) && (fresh.contains(m) || self.mailbox.holds(room, *m) == Some(false))).collect();
            if !online.is_empty() {
                self.key_needed(room, &online);
            }
        }
    }

    /// Whether a member may start, stop or steer a screen share.
    fn screen_op_allowed(&self, leaf: u32, fp: &str, op: &crate::screen::ScreenOp) -> bool {
        use crate::screen::{ScreenOp, Target};
        if self.host_settings.roles.is_bot(fp) {
            return false;
        }
        match op {
            ScreenOp::Start(info) => {
                if !self.host_settings.screenshare_enabled {
                    return false;
                }
                // Sharing is speaking with pictures: the same room and the same right.
                let Some(room) = self.leaf_room.get(&leaf).copied() else {
                    return false;
                };
                if self.host_settings.roles.is_muted(fp) || !self.host_settings.roles.has(fp, Some(room), PERM_SPEAK) {
                    return false;
                }
                match info.target {
                    Target::Room => true,
                    Target::Member(to) => to != leaf && self.is_member_leaf(to),
                }
            }
            ScreenOp::Stop { .. } => true,
            ScreenOp::KeyframeRequest { sharer, stream_id } => {
                // Only someone the share is for may ask its sharer for anything.
                self.screens
                    .get(sharer)
                    .is_some_and(|(i, _)| i.stream_id == *stream_id && self.screen_viewer(*sharer, i, leaf))
            }
        }
    }

    /// True when `viewer` is someone `sharer`'s stream is for.
    fn screen_viewer(&self, sharer: u32, info: &crate::screen::StreamInfo, viewer: u32) -> bool {
        if viewer == sharer {
            return false;
        }
        match info.target {
            crate::screen::Target::Member(to) => to == viewer,
            crate::screen::Target::Room => {
                let room = self.leaf_room.get(&sharer);
                room.is_some() && self.leaf_room.get(&viewer) == room
            }
        }
    }

    /// Relay one sealed part of a share to the people it is for.
    fn handle_screen(&mut self, conn_id: u64, frame: WireFrame) -> Result<()> {
        let leaf = self
            .conns
            .get(&conn_id)
            .and_then(|c| c.leaf)
            .ok_or_else(|| Error::protocol("unauthenticated screen frame"))?;
        if frame.sender != leaf {
            return Err(Error::protocol("sender leaf does not match this session"));
        }
        self.relay_screen(leaf, &frame);
        Ok(())
    }

    fn relay_screen(&mut self, sharer: u32, frame: &WireFrame) {
        let Ok((header, _)) = crate::screen::PartHeader::parse(&frame.payload) else {
            return;
        };
        let own = self.self_id;
        let Some((info, budget)) = self.screens.get_mut(&sharer) else {
            return;
        };
        if info.stream_id != header.stream_id {
            return;
        }
        // Sound only on a share that announced it. The host cannot open the
        // part, but the flag is bound into its tag, so this check is sound.
        if header.is_audio() && !info.sound {
            return;
        }
        // The host's own share is not metered against itself.
        if sharer != own && !budget.allow(frame.payload.len()) {
            return;
        }
        let info = *info;
        // The sharer must still be allowed to speak where they are.
        let fp = self.fingerprint_of(sharer);
        let room = self.leaf_room.get(&sharer).copied();
        if sharer != own
            && (room.is_none() || self.host_settings.roles.is_muted(&fp) || !self.host_settings.roles.has(&fp, room, PERM_SPEAK))
        {
            return;
        }
        // Only the leaves the share can be for, not every connection.
        let to;
        let candidates: &[u32] = match info.target {
            crate::screen::Target::Member(m) => {
                to = [m];
                &to
            }
            crate::screen::Target::Room => room.map_or(&[][..], |r| self.leaf_room.members(r)),
        };
        let dests: Vec<u64> = candidates
            .iter()
            .filter(|l| self.screen_viewer(sharer, &info, **l))
            .filter_map(|l| self.leaf_to_conn.get(l).copied().filter(|id| self.conns.get(id).is_some_and(|c| c.leaf == Some(*l))))
            .collect();
        for id in dests {
            if let Some(c) = self.conns.get(&id) {
                let _ = conn_push(c, frame.clone());
            }
        }
        // The person at the host watches like anyone else the share is for.
        if self.screen_viewer(sharer, &info, own) {
            // With the key the sharer sealed to the host, or the one before it.
            let keys = self.voice_keys.as_ref().map(|r| r.share_keys_from(sharer, &header.stream_id)).unwrap_or_default();
            for key in keys {
                match self.screen_asm.push(sharer, frame.epoch, &key, &frame.payload) {
                    Ok(Some(crate::screen::ScreenPiece::Frame(whole))) => {
                        let _ = self.screen_tx.try_send(whole);
                        break;
                    }
                    Ok(Some(crate::screen::ScreenPiece::Audio(sound))) => {
                        if let Some(v) = self.voice.as_ref().filter(|v| v.cmd.len() < crate::client::VOICE_IN_BACKLOG) {
                            let _ = v.send(VoiceCmd::ShareAudio {
                                sharer: sound.sender,
                                stream_id: sound.stream_id,
                                packet_no: sound.packet_no,
                                data: sound.data,
                            });
                        }
                        break;
                    }
                    Ok(None) => break,
                    Err(_) => continue,
                }
            }
        }
    }

    /// Seal and send one frame, or one packet of sound, of the host's own share.
    fn send_screen_frame(&mut self, stream_id: crate::screen::StreamId, frame_no: u32, flags: u8, data: &[u8]) -> Result<()> {
        let own = self.self_id;
        let Some((mine, _)) = self.screens.get(&own).filter(|(i, _)| i.stream_id == stream_id) else {
            return Err(Error::protocol("that share is not running"));
        };
        let sound = flags & crate::screen::FLAG_AUDIO != 0;
        if sound && !mine.sound {
            return Err(Error::protocol("that share was not announced with sound"));
        }
        let epoch = 0;
        let key = self
            .voice_keys
            .as_ref()
            .and_then(|r| r.share_key(&stream_id))
            .ok_or_else(|| Error::crypto("that share has no key"))?;
        let payloads = if sound {
            vec![crate::screen::seal_audio(&key, epoch, stream_id, frame_no, data)?]
        } else {
            crate::screen::seal_frame(&key, epoch, stream_id, frame_no, flags, data)?
        };
        for payload in payloads {
            let frame = WireFrame::new(CHANNEL_SCREEN, own, epoch, 0, payload);
            self.relay_screen(own, &frame);
        }
        Ok(())
    }

    fn member_is_bot(&self, id: u32) -> bool {
        self.roster.get(id).is_some_and(|m| m.is_bot)
    }

    fn audit_bot(&self, fp: &str, action: crate::bot_audit::AuditAction, detail: &str) {
        let _ = self.audit.append(&crate::bot_audit::AuditEntry::new(fp, action, detail));
    }

    /// Member `id` as host bots see them.
    fn member_ref(&self, id: u32) -> crate::hostbots::MemberRef {
        let (name, fingerprint) = self.lookup_member(id);
        crate::hostbots::MemberRef {
            id,
            role: self.host_settings.roles.role_id_of(&fingerprint),
            is_bot: self.member_is_bot(id) || self.host_settings.roles.is_bot(&fingerprint),
            name,
            fingerprint,
        }
    }

    /// Tell the host bots something happened, and carry out what they do.
    fn hostbot_event(&mut self, ev: crate::hostbots::Event) {
        if self.hostbots.is_empty() {
            return;
        }
        let outs = self.hostbots.handle(&ev, now_unix());
        self.hostbot_run(outs);
    }

    /// The message store: group-committed writes, and old messages pruned
    /// hourly. Who reads what, worked out again after a change; the host
    /// member's keys asking, rotating and sending what waited for a key; and
    /// the mailbox kept.
    fn chat_tick(&mut self) {
        self.chat_store.sync_if_due();
        if self.readers_dirty {
            self.refresh_readers();
        }
        // A message waiting for a key goes at once; asking again and rotating need no more
        // than a few looks a second, not one per voice packet.
        if self.keys.waiting() || self.keys_ticked.elapsed() >= crate::e2e::KEY_TICK_EVERY {
            self.keys_ticked = Instant::now();
            let out = with_lookup!(self, who, self.keys.tick(&who));
            self.after_keys(out);
        }
        if self.mailbox.dirty && self.mailbox_saved.elapsed() >= Duration::from_secs(2) {
            self.mailbox.dirty = false;
            self.mailbox_saved = Instant::now();
            if let Err(e) = self.mailbox.save(&self.dir.root.join("mailbox.bin")) {
                self.note_problem(&format!("room keys for members were not kept: {e}"));
            }
        }
        // Unread counts and Home data changes, at most once a second.
        if self.unread_sent.elapsed() >= Duration::from_secs(1) {
            self.unread_sent = Instant::now();
            self.home_store.sync_if_due();
            self.flush_home_data();
            let mut out = Vec::new();
            for (id, c) in &self.conns {
                if let Some(w) = c.watch.borrow_mut().as_mut().filter(|w| w.dirty) {
                    w.dirty = false;
                    let counts: Vec<protocol::Unread> =
                        w.unread.iter().map(|(&room, &(count, mention))| protocol::Unread { room, count, mention }).collect();
                    out.push((*id, protocol::encode_app_unread(&counts)));
                }
            }
            for (id, payload) in out {
                self.send_to_conn(id, payload);
            }
        }
        if self.chat_pruned.elapsed() >= Duration::from_secs(3600) {
            self.chat_pruned = Instant::now();
            self.chat_store.prune(self.host_settings.retention_days);
            self.files.prune(self.host_settings.retention_days, std::time::SystemTime::now());
            self.chat_store.close_writers();
        }
    }

    /// Timed rules, script timers and waiting actions; saved values now and then.
    fn hostbot_tick(&mut self) {
        if self.hostbots.is_empty() {
            return;
        }
        let now = now_unix();
        if self.hostbots.next_due().is_some_and(|t| t <= now) {
            let outs = self.hostbots.tick(now);
            self.hostbot_run(outs);
        }
        if self.hostbots_flushed.elapsed() >= Duration::from_secs(5) {
            self.hostbots.flush();
            self.hostbots_flushed = Instant::now();
        }
    }

    fn hostbot_run(&mut self, outs: Vec<crate::hostbots::Out>) {
        for out in outs {
            self.hostbot_act(out);
        }
        for (id, what) in self.hostbots.take_dropped() {
            let fp = self.fingerprint_of(id);
            self.audit_bot(&fp, crate::bot_audit::AuditAction::RateLimited, &what);
        }
        for (id, why) in self.hostbots.take_paused() {
            let fp = self.fingerprint_of(id);
            self.audit_bot(&fp, crate::bot_audit::AuditAction::Paused, &why);
            let (name, _) = self.lookup_member(id);
            self.note_problem(&format!("host bot {name} was paused: {why}"));
        }
    }

    /// Do what a host bot asked, as the bot: the same checks as anything a
    /// bot sends (its role, its scopes, the bot rate limit), then the same
    /// path as a message from any member.
    fn hostbot_act(&mut self, out: crate::hostbots::Out) {
        use crate::bots::{BotPayload, Button, Card, ComponentRow, MessageDelete, ReactionOp, RichMessage};
        use crate::hostbots::Action as A;
        let bot = out.bot;
        if !self.roster.contains(bot) {
            return;
        }
        let rich = |m: Result<RichMessage>| -> Option<Vec<u8>> {
            let m = m.ok()?;
            crate::bots::validate_rich(&m).ok()?;
            protocol::encode_app_bot(&BotPayload::Rich(m)).ok()
        };
        let payload = match &out.action {
            A::Send { room, text, reply_to: None } => Some(protocol::encode_app_text_in(text, *room)),
            A::Send { room, text, reply_to: Some(to) } => rich(RichMessage::new(*room, text.clone()).map(|m| m.reply_to(*to))),
            A::Card { id, room, title, text, buttons } => rich(RichMessage::new(*room, String::new()).map(|mut m| {
                m.id = *id;
                let mut card = Card::new().title(title.clone());
                if !text.is_empty() {
                    card = card.description(text.clone());
                }
                m = m.card(card);
                for row in buttons.chunks(crate::bots::MAX_BUTTONS_PER_ROW).take(crate::bots::MAX_ACTION_ROWS) {
                    m = m.row(ComponentRow::buttons(row.iter().map(|(l, id)| Button::primary(l.clone(), id.clone())).collect()));
                }
                m
            })),
            A::React { room, msg, emoji } => protocol::encode_app_bot(&BotPayload::Reaction(ReactionOp {
                message_id: *msg,
                room_id: *room,
                emoji: emoji.clone(),
                add: true,
            }))
            .ok(),
            A::Delete { room, msg } => protocol::encode_app_bot(&BotPayload::Delete(MessageDelete { id: *msg, room_id: *room })).ok(),
            A::SetRole { member, role } => Some(protocol::encode_app_mod_op(&ModOp::SetRole { leaf: *member, role_id: *role })),
            A::Move { member, room } => Some(protocol::encode_app_mod_op(&ModOp::Move { leaf: *member, room_id: *room })),
            A::Mute { member, muted } => Some(protocol::encode_app_mod_op(&ModOp::ServerMute { leaf: *member, muted: *muted })),
            A::Kick { member } => Some(protocol::encode_app_mod_op(&ModOp::Kick { leaf: *member })),
            // Home acts go straight to Home, as the bot.
            A::Whisper { member, text } => {
                self.hostbot_whisper(bot, *member, text, &out.why);
                return;
            }
            A::OpenTicket { member, text } => {
                self.hostbot_open_ticket(bot, *member, text, &out.why);
                return;
            }
            A::CloseTicket { room } => {
                self.hostbot_close_ticket(bot, *room, &out.why);
                return;
            }
            A::Fetch { name, url } => {
                let job = crate::botweb::Job::Get { url: url.clone() };
                self.hostbot_web(bot, name, job, &out);
                return;
            }
            A::Check { name, host, port } => {
                let job = crate::botweb::Job::Probe { host: host.clone(), port: *port };
                self.hostbot_web(bot, name, job, &out);
                return;
            }
            A::PostHome { block, fields } => {
                let act = crate::home_data::HomeAct::Post { fields: fields.clone() };
                self.hostbot_home(bot, *block, &act, &out.why);
                return;
            }
            A::SetData { key, value } => {
                let act = crate::home_data::HomeAct::SetValue { key: key.clone(), value: value.clone() };
                self.hostbot_home(bot, crate::home_data::VALUES_BLOCK, &act, &out.why);
                return;
            }
        };
        let fp = self.fingerprint_of(bot);
        let what = format!("{} ({})", out.action.describe(), out.why);
        let Some(payload) = payload else {
            self.audit_bot(&fp, crate::bot_audit::AuditAction::Refused, &format!("{what}: not a valid message"));
            return;
        };
        if !self.app_allowed(bot, &payload) {
            self.audit_bot(&fp, crate::bot_audit::AuditAction::Refused, &format!("{what}: its role or scopes do not allow it"));
            return;
        }
        if !self.bot_rate.allow(bot) {
            self.audit_bot(&fp, crate::bot_audit::AuditAction::RateLimited, &what);
            return;
        }
        // In the clear (its words come from the host anyway), signed with the
        // bot's own key so devices know it from anyone else's.
        let signed = if crate::e2e::sealed_kind(&payload) {
            let Some(key) = self.host_bot_keys.get(&bot).cloned() else {
                self.audit_bot(&fp, crate::bot_audit::AuditAction::Refused, &format!("{what}: the bot has no key to sign with"));
                return;
            };
            match protocol::sign_plain(payload.clone(), &self.space_id, bot, |b| key.sign(b)) {
                Ok(s) => s,
                Err(_) => return,
            }
        } else {
            payload.clone()
        };
        self.audit_bot(&fp, crate::bot_audit::AuditAction::Acted, &what);
        let route = self.route_of(bot, &payload);
        self.dispatch_app(bot, &payload);
        self.relay_app(bot, signed, None, route);
    }

    /// The host bots, for a member with Manage bots (scripts only for those
    /// who may write them).
    fn bots_for(&self, member: u32) -> Option<Vec<protocol::HostBotEntry>> {
        let fp = self.fingerprint_of(member);
        let roles_now = &self.host_settings.roles;
        if !roles_now.has(&fp, None, roles::PERM_MANAGE_BOTS) {
            return None;
        }
        let scripts = roles_now.has(&fp, None, roles::PERM_WRITE_BOT_SCRIPTS);
        Some(
            self.hostbots
                .status()
                .into_iter()
                .map(|s| {
                    let bfp = self.fingerprint_of(s.config.id);
                    protocol::HostBotEntry {
                        id: s.config.id,
                        scopes: roles_now.bot_scopes_of(&bfp),
                        role: roles_now.role_id_of(&bfp),
                        script: match (&s.config.kind, scripts) {
                            (crate::hostbots::BotKind::Script(src), true) => src.clone(),
                            _ => String::new(),
                        },
                        config: s.config.format(),
                        summaries: s.summaries,
                    }
                })
                .collect(),
        )
    }

    /// Whether someone may run a bot with `role`: never Owner, and nothing
    /// the role allows that they do not hold themselves, at a rank no higher
    /// than theirs. (People need a higher rank to manage people, so equals
    /// cannot remove each other; a bot cannot do more than its manager can.)
    fn may_handle_bot_role(&self, actor: &str, role: u32) -> bool {
        let r = &self.host_settings.roles;
        if !r.owner_fingerprint.is_empty() && actor == r.owner_fingerprint {
            return role != roles::ROLE_OWNER;
        }
        let Some(def) = r.role(role) else { return false };
        role != roles::ROLE_OWNER && def.permissions & !r.effective(actor, None) == 0 && roles::role_rank(r.role_id_of(actor)) >= roles::role_rank(role)
    }

    /// May `member` change host bot `id`? Manage bots, and its role is one
    /// they may manage.
    fn remote_bot_check(&self, member: u32, id: u32) -> Result<()> {
        let fp = self.fingerprint_of(member);
        let roles_now = &self.host_settings.roles;
        if !roles_now.has(&fp, None, roles::PERM_MANAGE_BOTS) {
            return Err(Error::protocol("you may not manage bots"));
        }
        if !self.hostbots.is_host_bot(id) {
            return Err(Error::protocol("no such host bot"));
        }
        let role = roles_now.role_id_of(&self.fingerprint_of(id));
        if !self.may_handle_bot_role(&fp, role) {
            return Err(Error::protocol("that bot's role is above yours"));
        }
        if self.hostbots.config(id).is_some_and(|c| c.is_script()) && !roles_now.has(&fp, None, roles::PERM_WRITE_BOT_SCRIPTS) {
            return Err(Error::protocol("you may not change bots with scripts"));
        }
        Ok(())
    }

    /// Add (`id` 0) or change a host bot for a member with Manage bots. A
    /// script needs Write bot scripts; the bot's role must be one they may
    /// give (at or below their own, granting nothing they do not hold).
    fn remote_bot_put(&mut self, member: u32, id: u32, scopes: u32, role: u32, config: &str, script: &str) -> Result<u32> {
        if id != 0 {
            self.remote_bot_check(member, id)?;
        }
        let fp = self.fingerprint_of(member);
        let roles_now = &self.host_settings.roles;
        if !roles_now.has(&fp, None, roles::PERM_MANAGE_BOTS) {
            return Err(Error::protocol("you may not manage bots"));
        }
        let script = (!script.is_empty()).then(|| script.to_string());
        let mut c = crate::hostbots::BotConfig::parse(id, config, script)?;
        c.id = id;
        if c.is_script() && !roles_now.has(&fp, None, roles::PERM_WRITE_BOT_SCRIPTS) {
            return Err(Error::protocol("you may not write bot scripts"));
        }
        // What a bot may reach on the web is as trusted as its script.
        let web_before = self.hostbots.config(id).filter(|_| id != 0).map(|c| c.web.clone()).unwrap_or_default();
        if c.web != web_before && !roles_now.has(&fp, None, roles::PERM_WRITE_BOT_SCRIPTS) {
            return Err(Error::protocol("you may not change what a bot may reach on the web"));
        }
        if !self.may_handle_bot_role(&fp, role) {
            return Err(Error::protocol("you may not give a bot that role"));
        }
        let name = c.name.clone();
        let got = self.hostbot_put(c, scopes, role)?;
        let bfp = self.fingerprint_of(got);
        self.audit_bot(&bfp, crate::bot_audit::AuditAction::ScopeGranted, &format!("{name}: set by {fp}, scopes={scopes}, role={role}"));
        Ok(got)
    }

    fn bot_result(&mut self, member: u32, id: u32, res: Result<u32>) {
        let Some(&conn) = self.leaf_to_conn.get(&member) else { return };
        let payload = match res {
            Ok(got) => protocol::encode_app_bot_result(true, got, ""),
            Err(e) => {
                let reason = match &e {
                    Error::Protocol(m) => m.clone(),
                    other => other.to_string(),
                };
                protocol::encode_app_bot_result(false, id, &reason)
            }
        };
        self.send_to_conn(conn, payload);
    }

    /// A host bot's web request or check: only to the hosts on its list,
    /// only when the host allows bots on the web, a few at a time. The
    /// answer comes back as [`Event::BotWeb`].
    fn hostbot_web(&mut self, bot: u32, name: &str, job: crate::botweb::Job, out: &crate::hostbots::Out) {
        let fp = self.fingerprint_of(bot);
        let what = format!("{} ({})", out.action.describe(), out.why);
        let refuse = |core: &mut Self, why: &str| {
            core.audit_bot(&fp, crate::bot_audit::AuditAction::Refused, &format!("{what}: {why}"));
            if let Some(tx) = &core.core_tx {
                let reply = crate::botweb::Reply { bot, name: name.to_string(), ok: false, status: 0, body: why.to_string(), ms: 0, detail: String::new() };
                let _ = tx.send(Event::BotWeb(reply));
                *core.bot_web_waiting.entry(bot).or_insert(0) += 1;
            }
        };
        if !self.host_settings.bot_web {
            return refuse(self, "this host does not let bots on the web");
        }
        let allowed = self.hostbots.config(bot).map(|c| c.web_hosts()).unwrap_or_default();
        if allowed.is_empty() {
            return refuse(self, "the bot has no web list");
        }
        if self.bot_web_waiting.get(&bot).copied().unwrap_or(0) >= BOT_WEB_WAITING {
            return refuse(self, "too many requests are waiting");
        }
        // All bots together: however many there are, the host is not a
        // way to hammer someone else's server.
        let minute = now_unix() / 60;
        if self.bot_web_minute.0 != minute {
            self.bot_web_minute = (minute, 0);
        }
        if self.bot_web_minute.1 >= BOT_WEB_PER_MINUTE {
            return refuse(self, "the host's bots made enough web requests this minute");
        }
        self.bot_web_minute.1 += 1;
        if self.bot_web.is_none() {
            let Some(tx) = self.core_tx.clone() else { return };
            self.bot_web = Some(crate::botweb::Worker::start(move |r| {
                let _ = tx.send(Event::BotWeb(r));
            }));
        }
        // The public addresses invites give out are this host too (through
        // the router, they can reach its own network).
        let own = self.advertise.split(',').filter_map(|r| r.trim().parse::<std::net::SocketAddr>().ok()).map(|a| a.ip()).collect();
        let req = crate::botweb::Request { bot, name: name.to_string(), job, allowed, allow_local: self.host_settings.bot_web_local, own };
        if self.bot_web.as_ref().is_some_and(|w| w.submit(req)) {
            *self.bot_web_waiting.entry(bot).or_insert(0) += 1;
            self.audit_bot(&fp, crate::bot_audit::AuditAction::Acted, &what);
        } else {
            refuse(self, "the host is busy with other bots' requests");
        }
    }

    /// A host bot's message to one member alone: needs the bot's DM scope,
    /// goes only to that member's device, and is not stored. The device
    /// shows it only if its member allowed this bot to message them.
    fn hostbot_whisper(&mut self, bot: u32, member: u32, text: &str, why: &str) {
        let fp = self.fingerprint_of(bot);
        let what = format!("whispered to member {member} ({why})");
        if !self.host_settings.roles.bot_has_scope(&fp, crate::bots::SCOPE_DM) {
            self.audit_bot(&fp, crate::bot_audit::AuditAction::Refused, &format!("{what}: no DM scope"));
            return;
        }
        if crate::bots::is_mass_mention(text) || !self.bot_rate.allow(bot) {
            self.audit_bot(&fp, crate::bot_audit::AuditAction::Refused, &what);
            return;
        }
        if !self.roster.contains(member) {
            return;
        }
        let Ok(msg) = crate::bots::RichMessage::new(0, text.to_string()) else { return };
        let Ok(payload) = protocol::encode_app_bot(&crate::bots::BotPayload::Rich(msg)) else { return };
        let Some(key) = self.host_bot_keys.get(&bot).cloned() else { return };
        let Ok(payload) = protocol::sign_plain(payload, &self.space_id, bot, |b| key.sign(b)) else { return };
        let Some(&conn) = self.leaf_to_conn.get(&member) else {
            // Not connected (a welcome sent as they join): held for their sign-in.
            if self.held_whispers.len() < 100_000 {
                let held = self.held_whispers.entry(member).or_default();
                if held.len() < 20 {
                    held.push((Instant::now(), bot, payload));
                }
            }
            self.audit_bot(&fp, crate::bot_audit::AuditAction::Acted, &format!("{what}, held until they connect"));
            return;
        };
        let frame = WireFrame::new(CHANNEL_APPLICATION, bot, 0, self.app_seq, payload);
        self.app_seq += 1;
        if let Some(c) = self.conns.get(&conn) {
            let _ = conn_push(c, frame);
        }
        self.audit_bot(&fp, crate::bot_audit::AuditAction::Acted, &what);
    }

    /// Carry out a room or moderation step as the bot, with the same checks
    /// as if it sent it.
    fn as_bot(&mut self, bot: u32, payload: Vec<u8>) -> Result<()> {
        if !self.app_allowed(bot, &payload) {
            return Err(Error::protocol("its role or scopes do not allow it"));
        }
        match protocol::decode_app_payload(&payload)? {
            protocol::AppPayload::RoomOp(op) => self.apply_room_op(bot, op),
            protocol::AppPayload::ModOp(op) => self.apply_mod_op(bot, op),
            _ => Err(Error::protocol("not a node or moderation step")),
        }
    }

    /// A ticket: a new room hidden from every role that may not manage
    /// messages, with the member let in as its guest and the bot's greeting
    /// in it. Needs the bot's role to create rooms, manage roles and rooms.
    fn hostbot_open_ticket(&mut self, bot: u32, member: u32, text: &str, why: &str) {
        let fp = self.fingerprint_of(bot);
        let res = (|| -> Result<u32> {
            let (name, _) = self.lookup_member(member);
            let name = format!("ticket-{}", crate::names::display_safe(&name).chars().filter(|c| c.is_alphanumeric()).take(24).collect::<String>().to_lowercase());
            let name = if name == "ticket-" { format!("ticket-{member}") } else { name };
            self.as_bot(bot, protocol::encode_app_room_op(&RoomOp::Create { name: name.clone(), kind: RoomKind::Text, max_users: 0 }))?;
            let room = self.host_settings.rooms.iter().filter(|r| r.name == name).map(|r| r.id).max().ok_or_else(|| Error::protocol("the node was not made"))?;
            // Hidden from everyone who may not manage messages (staff keep it).
            let hide: Vec<u32> = self.host_settings.roles.roles.iter().filter(|r| r.permissions & roles::PERM_MANAGE_MESSAGES == 0 && r.id != roles::ROLE_OWNER).map(|r| r.id).collect();
            for role_id in hide {
                let ov = ModOp::SetOverride { room_id: room, role_id, permissions: 0, mask: PERM_VIEW | PERM_JOIN | PERM_SEND };
                self.as_bot(bot, protocol::encode_app_mod_op(&ov))?;
            }
            self.as_bot(bot, protocol::encode_app_room_op(&RoomOp::SetPrivate { id: room, private: true }))?;
            self.as_bot(bot, protocol::encode_app_mod_op(&ModOp::SetRoomGuest { room_id: room, leaf: member, on: true }))?;
            // Opened to the bot that made it, which reads `!close` there (members see it does).
            self.host_settings.open_to_bot(room, bot, true);
            let _ = self.host_settings.save(&self.dir.host_settings());
            self.hostbots.set_open_rooms(open_rooms(&self.host_settings));
            self.readers_dirty = true;
            Ok(room)
        })();
        match res {
            Ok(room) => {
                self.audit_bot(&fp, crate::bot_audit::AuditAction::Acted, &format!("opened ticket node {room} for member {member} ({why})"));
                if !text.is_empty() {
                    self.hostbot_act(crate::hostbots::Out { bot, action: crate::hostbots::Action::Send { room, text: text.to_string(), reply_to: None }, why: why.to_string() });
                }
            }
            Err(e) => self.audit_bot(&fp, crate::bot_audit::AuditAction::Refused, &format!("open a ticket for member {member} ({why}): {e}")),
        }
    }

    /// Close a ticket: its guests leave and it is renamed `closed-…`, kept
    /// for staff. Only rooms named `ticket-…`.
    fn hostbot_close_ticket(&mut self, bot: u32, room: u32, why: &str) {
        let fp = self.fingerprint_of(bot);
        let res = (|| -> Result<()> {
            let name = self.host_settings.room(room).map(|r| r.name.clone()).ok_or_else(|| Error::protocol("unknown node"))?;
            let rest = name.strip_prefix("ticket-").ok_or_else(|| Error::protocol("not a ticket node"))?.to_string();
            let guests: Vec<String> = self.host_settings.roles.room_guests().iter().filter(|(r, _)| *r == room).map(|(_, f)| f.clone()).collect();
            for g in guests {
                if let Some(leaf) = self.roster.list().iter().find(|m| self.roster.fingerprint(m.leaf) == g).map(|m| m.leaf) {
                    self.as_bot(bot, protocol::encode_app_mod_op(&ModOp::SetRoomGuest { room_id: room, leaf, on: false }))?;
                } else {
                    self.host_settings.roles.set_room_guest(room, g, false);
                }
            }
            self.as_bot(bot, protocol::encode_app_room_op(&RoomOp::Rename { id: room, name: format!("closed-{rest}") }))
        })();
        match res {
            Ok(()) => self.audit_bot(&fp, crate::bot_audit::AuditAction::Acted, &format!("closed ticket node {room} ({why})")),
            Err(e) => self.audit_bot(&fp, crate::bot_audit::AuditAction::Refused, &format!("close ticket node {room} ({why}): {e}")),
        }
    }

    /// A host bot's Home act, with the bot rate limit and the audit log.
    fn hostbot_home(&mut self, bot: u32, block: u64, act: &crate::home_data::HomeAct, why: &str) {
        let fp = self.fingerprint_of(bot);
        if !self.bot_rate.allow(bot) {
            self.audit_bot(&fp, crate::bot_audit::AuditAction::RateLimited, why);
            return;
        }
        let what = format!("{} ({why})", act.format());
        match self.home_act(bot, block, &act.format()) {
            Ok(_) => self.audit_bot(&fp, crate::bot_audit::AuditAction::Acted, &what),
            Err(e) => self.audit_bot(&fp, crate::bot_audit::AuditAction::Refused, &format!("{what}: {e}")),
        }
    }

    /// Add a host bot (id 0) or change one; see [`HostHandle::put_host_bot`].
    fn hostbot_put(&mut self, mut config: crate::hostbots::BotConfig, scopes: u32, role: u32) -> Result<u32> {
        if self.host_settings.roles.role(role).is_none() {
            return Err(Error::protocol("no such role"));
        }
        if role == roles::ROLE_OWNER {
            return Err(Error::protocol("a bot cannot be an owner"));
        }
        let now = now_unix();
        if config.id != 0 {
            if !self.hostbots.is_host_bot(config.id) {
                return Err(Error::protocol("no such host bot"));
            }
            let id = config.id;
            self.hostbots.put(config, now)?;
            let fp = self.fingerprint_of(id);
            self.host_settings.roles.set_bot_scopes(fp.clone(), scopes);
            self.host_settings.roles.set_assignment(fp.clone(), role)?;
            let _ = self.host_settings.save(&self.dir.host_settings());
            self.audit_bot(&fp, crate::bot_audit::AuditAction::ScopeGranted, &format!("{scopes}"));
            let _ = self.publish_roles();
            return Ok(id);
        }
        // The bot list members get holds this many, so more would be hidden yet running.
        if self.hostbots.ids().len() >= protocol::MAX_HOST_BOTS {
            return Err(Error::protocol(format!("a space has at most {} host bots", protocol::MAX_HOST_BOTS)));
        }
        for w in crate::hostbots::Engine::validate(&config)? {
            self.note_problem(&format!("host bot {}: {w}", config.name));
        }
        // The host keeps the bot's key to sign its posts; no device signs in as it.
        let signer = DeviceIdentity::generate_bot(config.name.clone())?;
        let key = signer.public_key().to_vec();
        let fp = identity::format_fingerprint(&key)?;
        let name = crate::names::display_safe(&config.name);
        let id = self.next_member_id;
        config.id = id;
        std::fs::create_dir_all(self.dir.host_bots())?;
        signer.save(&host_bot_key_file(&self.dir, id))?;
        self.hostbots.put(config, now)?;
        self.host_bot_keys.insert(id, Arc::new(signer));
        self.next_member_id += 1;
        self.admitted.push(Admitted { public_key: key.clone(), leaf: id, pseudonym: name.clone(), active: true });
        let member = MemberInfo { leaf: id, pseudonym: name.clone(), signature_key: key, is_bot: true };
        self.roster.insert(member.clone(), false);
        self.host_settings.roles.mark_bot(fp.clone());
        self.host_settings.roles.set_bot_scopes(fp.clone(), scopes);
        self.host_settings.roles.set_assignment(fp.clone(), role)?;
        self.persist_all()?;
        let _ = self.messages.append_durable(REC_MEMBERSHIP, format!("add id={id} name={name} host-bot").as_bytes());
        self.audit_bot(&fp, crate::bot_audit::AuditAction::Joined, &format!("host bot, scopes={scopes}"));
        let entry = self.roster.entry(&member, false);
        self.publish_roster(crate::members::RosterUpdate { full: false, partial: false, entries: vec![entry] });
        let _ = self.space_tx.try_send(SpaceEvent::MembershipChanged);
        let _ = self.publish_roles();
        Ok(id)
    }

    fn dispatch_bot(
        &mut self,
        sender_leaf: u32,
        payload: crate::bots::BotPayload,
        pseudo: &str,
        fp: &str,
    ) {
        use crate::bots::{BotEvent, BotPayload};
        let is_bot = self.member_is_bot(sender_leaf);
        match payload {
            BotPayload::Rich(msg) => {
                if is_bot && crate::bots::deny_mass_mention(&msg.text).is_err() {
                    // The message's id, not its words: the audit log outlives retention and deletes.
                    self.audit_bot(fp, crate::bot_audit::AuditAction::MassMentionDenied, &hex_id(&msg.id));
                    return;
                }
                self.note_rich_author(msg.id, fp.to_owned());
                if self.opened.is_none() {
                    self.keys.note_plain_author(msg.room_id, msg.id, sender_leaf);
                }
                if is_bot {
                    self.audit_bot(fp, crate::bot_audit::AuditAction::Sent, &hex_id(&msg.id));
                }
                let chat = ChatMessage {
                    sender_leaf,
                    pseudonym: pseudo.to_string(),
                    fingerprint: fp.to_string(),
                    text: msg.text.clone(),
                    room_id: msg.room_id,
                    ts: msg.ts,
                    msg_id: msg.id,
                    rich: Some(Box::new(msg)),
                    is_bot,
                    mention: self.opened.is_some_and(|(_, m)| m),
                    ..Default::default()
                };
                let _ = self.chat_tx.try_send(chat);
            }
            BotPayload::Callback(cb) => {
                // A button on a host bot's card goes to that bot.
                if cb.kind == crate::bots::CallbackKind::Button && !self.hostbots.is_empty() {
                    let owner = cb.message_id.and_then(|m| self.rich_authors.get(&m).cloned());
                    let to = owner.and_then(|fp| self.hostbots.ids().into_iter().find(|id| self.fingerprint_of(*id) == fp));
                    if let (Some(to), Some(msg)) = (to, cb.message_id) {
                        let member = self.member_ref(sender_leaf);
                        let ev = crate::hostbots::Event::Button { room: cb.room_id, msg, member, id: cb.action_id.clone(), to };
                        self.hostbot_event(ev);
                    }
                }
                let _ = self.space_tx.try_send(crate::space::SpaceEvent::Bot(BotEvent::Callback(cb)));
            }
            BotPayload::Suggestions(s) => {
                let _ = self.space_tx.try_send(crate::space::SpaceEvent::Bot(BotEvent::Suggestions(s)));
            }
            BotPayload::Commands(c) => {
                let _ = self.space_tx.try_send(crate::space::SpaceEvent::Bot(BotEvent::Commands { set: c, fingerprint: fp.to_string() }));
            }
            BotPayload::Reaction(op) => {
                if !self.hostbots.is_empty() {
                    let member = self.member_ref(sender_leaf);
                    self.hostbot_event(crate::hostbots::Event::Reaction {
                        room: op.room_id,
                        msg: op.message_id,
                        member,
                        emoji: op.emoji.clone(),
                        added: op.add,
                    });
                }
                let ev = if op.add {
                    BotEvent::ReactionAdd {
                        op,
                        fingerprint: fp.to_string(),
                        pseudonym: pseudo.to_string(),
                    }
                } else {
                    BotEvent::ReactionRemove {
                        op,
                        fingerprint: fp.to_string(),
                        pseudonym: pseudo.to_string(),
                    }
                };
                let _ = self.space_tx.try_send(crate::space::SpaceEvent::Bot(ev));
            }
            BotPayload::Edit(e) => {
                let _ = self.space_tx.try_send(crate::space::SpaceEvent::Bot(BotEvent::MessageEdit { edit: e, fingerprint: fp.to_string() }));
            }
            BotPayload::Delete(d) => {
                let _ = self.space_tx.try_send(crate::space::SpaceEvent::Bot(BotEvent::MessageDelete { del: d, fingerprint: fp.to_string() }));
            }
            BotPayload::Presence(update) => {
                let _ = self.space_tx.try_send(crate::space::SpaceEvent::Bot(BotEvent::Presence {
                    fingerprint: fp.to_string(),
                    update,
                }));
            }
        }
    }

    fn current_room_state(&self) -> RoomState {
        let connected = std::iter::once(self.self_id)
            .chain(self.leaf_to_conn.keys().copied().filter(|leaf| *leaf != self.self_id));
        let seats = |rooms: &HashMap<u32, u32>, kind| {
            connected.clone().filter_map(move |leaf| {
                let id = *rooms.get(&leaf)?;
                self.host_settings.room(id).filter(|room| room.kind == kind)?;
                Some((leaf, id))
            }).collect::<Vec<_>>()
        };
        let mut occupancy = seats(&self.leaf_room, RoomKind::Voice);
        occupancy.extend(seats(&self.leaf_text, RoomKind::Text));
        RoomState {
            rooms: self.host_settings.rooms.clone(),
            occupancy,
        }
    }

    /// Tell everyone about role changes: only what changed when that is all
    /// (one member's new role), the whole state when roles themselves did.
    fn publish_roles(&mut self) -> Result<()> {
        self.readers_dirty = true;
        self.refresh_home_views();
        let full = self.host_settings.roles.clone();
        // Members get theirs without the ban list (`space::roles_for_members`).
        let state = space::roles_for_members(&full);
        let changes = self.sent_roles.as_ref().and_then(|old| old.changes_to(&state));
        self.sent_roles = Some(state.clone());
        match changes {
            Some(c) if c.is_empty() => {}
            Some(c) => {
                self.send_payload(protocol::encode_app_role_changes(&c))?;
            }
            None => {
                self.send_payload(protocol::encode_app_role_state(&state))?;
            }
        }
        let _ = self.space_tx.try_send(SpaceEvent::Roles(full));
        Ok(())
    }

    /// Tell everyone who moved (or, when rooms changed, the whole state).
    fn publish_rooms(&mut self) -> Result<()> {
        // Seats do not change who reads a room (`readers_of`); room changes mark readers themselves.
        // The host member's rings follow each room's history setting, as every device's do.
        for r in &self.host_settings.rooms {
            self.keys.set_history(r.id, r.history);
        }
        let state = self.current_room_state();
        let seats = self.sent_rooms.as_ref().and_then(|old| old.seat_changes(&state));
        self.sent_rooms = Some(state.clone());
        match seats {
            Some(s) if s.is_empty() => {}
            // The host's own copy follows in `dispatch_app` (RoomSeats from itself).
            Some(s) => {
                self.send_payload(protocol::encode_app_room_seats(&s))?;
            }
            None => {
                self.send_payload(protocol::encode_app_room_state(&state))?;
            }
        }
        Ok(())
    }

    /// Everything a device needs on connecting, to that device only: the
    /// host's settings, the game index, rooms and roles. Then everyone else
    /// hears just that this member is here (a seat change).
    fn send_space_snapshot(&mut self, conn_id: u64) -> Result<()> {
        self.host_settings.ensure_rooms();
        self.send_to_conn(conn_id, space::policy_payload(&self.host_settings, &self.advertise));
        if self.host_settings.game_files_enabled || self.node.allows_game_files() {
            self.send_to_conn(conn_id, space::game_payload(&self.game));
        }
        let rooms = self.current_room_state();
        self.send_to_conn(conn_id, protocol::encode_app_room_state(&rooms));
        self.send_to_conn(conn_id, protocol::encode_app_role_state(&space::roles_for_members(&self.host_settings.roles)));
        let first = self.publish_rooms();
        let second = self.publish_roles();
        first.and(second)
    }

    fn assign_voice_room(&mut self, leaf: u32, room_id: u32) -> Result<()> {
        if room_id != crate::rooms::NO_VOICE_ROOM_ID {
            return self.assign_room(leaf, room_id);
        }
        let Some(old) = self.leaf_room.remove(&leaf) else { return Ok(()) };
        let res = self.publish_rooms();
        if !self.hostbots.is_empty() {
            let member = self.member_ref(leaf);
            self.hostbot_event(crate::hostbots::Event::Voice { room: old, member, joined: false });
        }
        res
    }

    fn assign_room(&mut self, leaf: u32, room_id: u32) -> Result<()> {
        self.host_settings.ensure_rooms();
        let room = self
            .host_settings
            .room(room_id)
            .cloned()
            .ok_or_else(|| Error::protocol("unknown node"))?;
        let fp = self.fingerprint_of(leaf);
        if !self.host_settings.roles.has(&fp, Some(room_id), PERM_VIEW)
            || !self.host_settings.roles.has(&fp, Some(room_id), PERM_JOIN)
        {
            return Err(Error::protocol(
                "you do not have permission to join that node",
            ));
        }
        let already = match room.kind {
            RoomKind::Voice => self.leaf_room.get(&leaf).copied() == Some(room_id),
            RoomKind::Text => self.leaf_text.get(&leaf).copied() == Some(room_id),
        };
        if !already && room.max_users > 0 {
            let n = self.current_room_state().count_in(room_id) as u32;
            if n >= room.max_users {
                return Err(Error::protocol("that node is full"));
            }
        }
        let mut voice_change = None;
        match room.kind {
            RoomKind::Voice => {
                let before = self.leaf_room.insert(leaf, room_id);
                if before != Some(room_id) {
                    voice_change = Some(before);
                }
            }
            RoomKind::Text => {
                self.leaf_text.insert(leaf, room_id);
            }
        }
        let res = self.publish_rooms();
        if let Some(before) = voice_change.filter(|_| !self.hostbots.is_empty()) {
            let member = self.member_ref(leaf);
            if let Some(old) = before {
                self.hostbot_event(crate::hostbots::Event::Voice { room: old, member: member.clone(), joined: false });
            }
            self.hostbot_event(crate::hostbots::Event::Voice { room: room_id, member, joined: true });
        }
        res
    }

    fn apply_room_op(&mut self, sender_leaf: u32, op: RoomOp) -> Result<()> {
        let own = self.self_id;
        let fp = self.fingerprint_of(sender_leaf);
        if sender_leaf != own && !self.room_op_allowed(&fp, &op) {
            return Err(Error::protocol(
                "you do not have permission to change nodes",
            ));
        }
        let deleted = match &op {
            RoomOp::Delete { id } => Some(*id),
            _ => None,
        };
        let mut settings = self.host_settings.clone();
        let id = rooms::apply_op_after(&mut settings.rooms, self.node, &op, self.room_ids.last)?;
        let overrides_changed = deleted.is_some_and(|id| settings.roles.clear_room_overrides(id));
        let recommendation_changed = settings.clear_ineligible_recommendations();
        let appearance_changed = deleted.is_some_and(|id| {
            let colour = settings.node_colours.remove(&id);
            let theme = settings.node_themes.remove(&id);
            let image = settings.node_media.remove(&(id, true));
            let sound = settings.node_media.remove(&(id, false));
            colour.is_some() || theme.is_some() || image.is_some() || sound.is_some()
        });
        self.room_ids.reserve_through(id)?;
        settings.save(&self.dir.host_settings())?;
        self.host_settings = settings;
        self.readers_dirty = true;
        if let Some(id) = deleted {
            if overrides_changed {
                let _ = self.publish_roles();
            }
            self.chat_store.drop_room(id.into());
            self.files.drop_room(id);
            self.room_changes.remove(&id);
            self.leaf_room.retain(|_, r| *r != id);
            self.leaf_text.retain(|_, r| *r != id);
        }

        self.publish_rooms()?;
        if recommendation_changed || appearance_changed {
            self.send_payload(space::policy_payload(&self.host_settings, &self.advertise))?;
        }
        Ok(())
    }

    /// Whether member `fp` may make this room change.
    fn room_op_allowed(&self, fp: &str, op: &RoomOp) -> bool {
        let roles_now = &self.host_settings.roles;
        if matches!(op, RoomOp::Create { .. }) {
            return roles_now.has(fp, None, PERM_CREATE_ROOMS) || self.host_settings.members_can_create_rooms;
        }
        // Who may read a room's past is a privacy choice: Manage rooms only,
        // never the "members can edit rooms" shortcut, which is the Member role holding it.
        if matches!(op, RoomOp::SetHistory { .. } | RoomOp::SetSlowMode { .. }) {
            return roles_now.has(fp, None, PERM_MANAGE_ROOMS) && roles_now.role_id_of(fp) != roles::ROLE_MEMBER;
        }
        roles_now.has(fp, None, PERM_MANAGE_ROOMS) || self.host_settings.members_can_edit_rooms
    }

    /// True unless `fp` is a bot that was not granted `scope`. A refusal is
    /// written to the bot audit log. A scope is needed as well as the role
    /// permission, never instead of it.
    fn bot_scope_ok(&self, fp: &str, scope: u32, what: &str) -> bool {
        if !self.host_settings.roles.is_bot(fp) || self.host_settings.roles.bot_has_scope(fp, scope) {
            return true;
        }
        self.audit_bot(fp, crate::bot_audit::AuditAction::ScopeDenied, what);
        false
    }

    /// Whether `fp` may post a file named `name` in `room_id`, sent whole or
    /// offered in pieces.
    fn file_allowed(&self, fp: &str, room_id: u32, name: &str) -> bool {
        if self.host_settings.roles.is_bot(fp) {
            if crate::link_safety::is_executable_name(name) {
                self.audit_bot(fp, crate::bot_audit::AuditAction::FileBlocked, name);
                return false;
            }
            if !self.host_settings.roles.bot_has_scope(fp, crate::bots::SCOPE_FILES) {
                self.audit_bot(fp, crate::bot_audit::AuditAction::ScopeDenied, "files");
                return false;
            }
        }
        self.host_settings.roles.has(fp, Some(room_id), PERM_ATTACH)
            && self.host_settings.roles.has(fp, Some(room_id), PERM_VIEW)
    }

    /// Whether `fp` may say `text` in `room_id`: a bot needs the chat scope,
    /// everyone needs Send and View, and pinging everyone needs its own permission.
    fn chat_allowed(&self, fp: &str, room_id: u32, text: &str, mention_all: bool) -> bool {
        if !self.mention_allowed(fp, text, mention_all) {
            return false;
        }
        if self.host_settings.roles.is_bot(fp) && !self.host_settings.roles.bot_has_scope(fp, crate::bots::SCOPE_CHAT) {
            self.audit_bot(fp, crate::bot_audit::AuditAction::ScopeDenied, "chat");
            return false;
        }
        self.host_settings.roles.has(fp, Some(room_id), PERM_SEND) && self.host_settings.roles.has(fp, Some(room_id), PERM_VIEW)
    }

    /// @everyone and @here sound on every device: never from a bot, and from a
    /// person only with Mention everyone.
    fn mention_allowed(&self, fp: &str, text: &str, mention_all: bool) -> bool {
        if !(mention_all || crate::bots::is_mass_mention(text)) {
            return true;
        }
        if self.host_settings.roles.is_bot(fp) {
            self.audit_bot(fp, crate::bot_audit::AuditAction::MassMentionDenied, text);
            return false;
        }
        self.host_settings.roles.has(fp, None, roles::PERM_MENTION_EVERYONE)
    }

    /// Someone the hub's members would take for staff: who may remove members or their messages.
    fn is_staff(&self, fp: &str) -> bool {
        let r = &self.host_settings.roles;
        r.has(fp, None, roles::PERM_KICK) || r.has(fp, None, roles::PERM_MANAGE_MESSAGES) || r.has(fp, None, roles::PERM_MANAGE_ROLES)
    }

    fn app_allowed(&self, sender_leaf: u32, bytes: &[u8]) -> bool {
        let own = self.self_id;
        if sender_leaf == own {
            return true;
        }
        let fp = self.fingerprint_of(sender_leaf);
        if self.host_settings.roles.is_banned(&fp) {
            return false;
        }
        match protocol::decode_app_payload(bytes) {
            Ok(protocol::AppPayload::Text { room_id, text, .. }) => self.chat_allowed(&fp, room_id, &text, false),
            // Sent whole, a file is in every receiver's memory before anyone is asked: the
            // hub's size limit applies to it as to a file sent in pieces.
            Ok(protocol::AppPayload::File { room_id, name, bytes, .. }) => {
                let max = self.host_settings.max_attachment_bytes;
                (max == 0 || bytes.len() as u64 <= max) && self.file_allowed(&fp, room_id, &name)
            }
            // A preview shows as a line of chat: the same rules as a message, and the host's switch.
            Ok(protocol::AppPayload::LinkPreview { room_id, preview, .. }) => {
                self.host_settings.link_previews_allowed
                    && self.host_settings.roles.has(&fp, Some(room_id), PERM_ATTACH)
                    && self.chat_allowed(&fp, room_id, &format!("{} {}", preview.title, preview.description), false)
            }
            // An offer in pieces is the same file as one sent whole, and gets
            // the same checks: a bot may not offer a program, and the sender
            // must be able to see the room.
            // Only the host sends a space's theme; a member's file never poses as one.
            Ok(protocol::AppPayload::Manifest(m)) => {
                m.flags & transfer::FLAG_THEME == 0 && self.file_allowed(&fp, m.room_id, &m.name)
            }
            Ok(protocol::AppPayload::RoomJoin { room_id }) => {
                // Leaving only removes the sender's seat and never needs join permission.
                if room_id == crate::rooms::NO_VOICE_ROOM_ID {
                    return true;
                }
                // Joining a room is how a member gets into voice.
                if !self.bot_scope_ok(&fp, crate::bots::SCOPE_VOICE, "voice") {
                    return false;
                }
                self.host_settings.roles.has(&fp, Some(room_id), PERM_VIEW)
                    && self.host_settings.roles.has(&fp, Some(room_id), PERM_JOIN)
            }
            Ok(protocol::AppPayload::RoomOp(op)) => {
                if !self.bot_scope_ok(&fp, crate::bots::SCOPE_ROOMS, "rooms") {
                    return false;
                }
                self.room_op_allowed(&fp, &op)
            }
            Ok(protocol::AppPayload::ModOp(op)) => {
                if !self.bot_scope_ok(&fp, crate::bots::SCOPE_MODERATE, "moderate") {
                    return false;
                }
                let (bit, room) = roles::required_perm(&op);
                self.host_settings.roles.has(&fp, room, bit)
            }
            // A member asks for a game file with "GET,<key>", and gets only
            // what the host published under that key; only the host
            // publishes the index itself.
            Ok(protocol::AppPayload::GameIndex { text, .. }) => {
                space::parse_game_get(&text).is_some() || space::parse_theme_get(&text).is_some()
            }
            Ok(protocol::AppPayload::HostPolicy { .. })
            | Ok(protocol::AppPayload::RoomState(_))
            | Ok(protocol::AppPayload::RoleState(_))
            // Who is in the space is the host's word alone.
            | Ok(protocol::AppPayload::Roster(_))
            | Ok(protocol::AppPayload::RoomSeats(_))
            | Ok(protocol::AppPayload::RoleChanges(_))
            | Ok(protocol::AppPayload::History { .. })
            | Ok(protocol::AppPayload::Unread(_))
            | Ok(protocol::AppPayload::Home { .. })
            | Ok(protocol::AppPayload::HomeChanged { .. })
            | Ok(protocol::AppPayload::HomeRejected { .. })
            | Ok(protocol::AppPayload::HomeData { .. })
            | Ok(protocol::AppPayload::HomeDataChanged { .. })
            | Ok(protocol::AppPayload::HomeActRefused { .. }) => false,
            Ok(protocol::AppPayload::HomeDataGet { .. }) | Ok(protocol::AppPayload::HomeAct { .. }) => true,
            // Checked where they are answered (Manage bots, Write bot scripts, rank).
            Ok(protocol::AppPayload::BotsGet)
            | Ok(protocol::AppPayload::BotPut { .. })
            | Ok(protocol::AppPayload::BotRemove { .. })
            | Ok(protocol::AppPayload::BotEnable { .. }) => !self.host_settings.roles.is_bot(&fp),
            Ok(protocol::AppPayload::Bots(_)) | Ok(protocol::AppPayload::BotResult { .. }) => false,
            Ok(protocol::AppPayload::RosterGet { .. }) | Ok(protocol::AppPayload::RosterPage { .. }) => true,
            Ok(protocol::AppPayload::RosterPageResult { .. }) => false,
            Ok(protocol::AppPayload::Sealed(e)) => self.sealed_allowed(sender_leaf, &fp, &e),
            // A key for a room only from one of its readers; asking, by them.
            // Signed by its giver's own key and not made ahead of time: a
            // reader cannot pin a room's newest key, nor fill the mailbox with
            // junk in someone's name.
            Ok(protocol::AppPayload::RoomKey(m)) => {
                self.reads(m.header.room, sender_leaf)
                    && self.roster.get(sender_leaf).is_some_and(|g| m.signed_by(&self.space_id, sender_leaf, &g.signature_key, crate::frame::unix_millis()))
            }
            Ok(protocol::AppPayload::KeyAsk { room, .. }) | Ok(protocol::AppPayload::ChainGet { room, .. }) => self.reads(room, sender_leaf),
            Ok(protocol::AppPayload::KeysGet { .. }) | Ok(protocol::AppPayload::ReadersGet { .. }) => true,
            Ok(protocol::AppPayload::KeyNeeded { .. })
            | Ok(protocol::AppPayload::Chain { .. })
            | Ok(protocol::AppPayload::Readers { .. })
            | Ok(protocol::AppPayload::ReadersChanged { .. }) => false,
            // Asking and editing are checked where they are answered.
            Ok(protocol::AppPayload::HomeGet { .. }) | Ok(protocol::AppPayload::HomeEdit { .. }) => true,
            Ok(protocol::AppPayload::Watch { .. }) => true,
            // Asking is always allowed; the answer checks the room.
            Ok(protocol::AppPayload::HistoryGet { .. }) => true,
            Ok(protocol::AppPayload::Bot(payload)) => {
                use crate::bots::BotPayload;
                let is_bot = self.host_settings.roles.is_bot(&fp);
                if let crate::bots::BotPayload::Rich(m) = &payload {
                    if !self.mention_allowed(&fp, &m.text, m.mention_all) {
                        return false;
                    }
                }
                if is_bot {
                    if let Some(needed) = crate::bots::required_scope(&payload) {
                        if !self.host_settings.roles.bot_has_scope(&fp, needed) {
                            self.audit_bot(&fp, crate::bot_audit::AuditAction::ScopeDenied, "bot payload");
                            return false;
                        }
                    }
                }
                // Everyone, bot or not, needs to see and send in the room a payload names.
                if let Some(room) = crate::bots::payload_room(&payload) {
                    if !self.host_settings.roles.has(&fp, Some(room), PERM_SEND)
                        || !self.host_settings.roles.has(&fp, Some(room), PERM_VIEW)
                    {
                        return false;
                    }
                }
                match &payload {
                    // Slash commands, and suggestions for them, belong to bots.
                    BotPayload::Commands(_) | BotPayload::Suggestions(_) => is_bot,
                    // A message id already written by someone else cannot be reused.
                    BotPayload::Rich(m) => self.rich_authors.get(&m.id).is_none_or(|a| *a == fp),
                    // Only the author changes a message.
                    BotPayload::Edit(e) => self.rich_authors.get(&e.id).is_some_and(|a| *a == fp),
                    // The author deletes it, or someone who may remove members.
                    BotPayload::Delete(d) => {
                        self.rich_authors.get(&d.id).is_some_and(|a| *a == fp)
                            || self.host_settings.roles.has(&fp, Some(d.room_id), roles::PERM_MANAGE_MESSAGES)
                    }
                    _ => true,
                }
            }
            Ok(protocol::AppPayload::Sticker { room_id, source, .. }) => {
                // Permissions first: nobody without them makes the host parse anything.
                self.host_settings.roles.has(&fp, Some(room_id), PERM_SEND)
                    && self.host_settings.roles.has(&fp, Some(room_id), PERM_VIEW)
                    && (!self.host_settings.roles.is_bot(&fp)
                        || self.host_settings.roles.bot_has_scope(&fp, crate::bots::SCOPE_CHAT))
                    && crate::art::builtin().parse_sticker(&source).is_ok()
            }
            Ok(protocol::AppPayload::Chunk { .. }) | Ok(protocol::AppPayload::TransferControl(_)) => {
                !self.host_settings.roles.is_bot(&fp)
                    || self.host_settings.roles.bot_has_scope(&fp, crate::bots::SCOPE_FILES)
            }
            // Passed on to everyone and kept on their disks: only what they would keep.
            // Signed by the member: the host passes on their bytes as they are, or nothing.
            Ok(protocol::AppPayload::Avatar { png, signature, ts }) => {
                self.profile_signed(sender_leaf, bytes, &signature)
                    && self.profile_clock.newer(sender_leaf, protocol::APP_AVATAR, ts)
                    && crate::avatar::acceptable_received(&png)
            }
            Ok(protocol::AppPayload::DisplayName { name, signature, ts }) => {
                self.profile_signed(sender_leaf, bytes, &signature)
                    && self.profile_clock.newer(sender_leaf, protocol::APP_DISPLAY_NAME, ts)
                    && crate::names::name_ok(&name)
                    && (!crate::names::claims_staff(&name) || self.is_staff(&fp))
            }
            Ok(protocol::AppPayload::BoxKey(_)) => true,
            Ok(protocol::AppPayload::Screen(op)) => self.screen_op_allowed(sender_leaf, &fp, &op),
            // Voice keys only from someone who may be in voice.
            Ok(protocol::AppPayload::VoiceKey { .. }) => {
                !self.host_settings.roles.is_bot(&fp)
                    || self.host_settings.roles.bot_has_scope(&fp, crate::bots::SCOPE_VOICE)
            }
            Ok(protocol::AppPayload::Unknown { .. }) => false,
            // Fail closed: what the host cannot read, it does not pass on.
            Err(_) => false,
        }
    }

    /// What the host checks of a sealed message, from its header alone:
    /// View and Send in its room, a bot's scopes, "everyone" only with the
    /// permission, a file's size and that it poses as no game pack or theme,
    /// and that only a message's author edits it (or someone who may manage
    /// messages deletes it). The rest is checked by the receivers.
    fn sealed_allowed(&self, sender: u32, fp: &str, e: &crate::sealed::Envelope) -> bool {
        use crate::sealed::{KIND_CALLBACK, KIND_DELETE, KIND_EDIT, KIND_FILE, KIND_POST, KIND_REACTION};
        let r = &self.host_settings.roles;
        let room = Some(e.room);
        if self.host_settings.room(e.room).is_none() || !r.has(fp, room, PERM_SEND) || !r.has(fp, room, PERM_VIEW) {
            return false;
        }
        if !self.mention_allowed(fp, "", e.everyone) {
            return false;
        }
        // A message is (author, id). Ids are first come at the host, so one
        // id names one author here; what changes a message names that author.
        let new_id = || self.rich_authors.get(&e.msg_id).is_none_or(|a| a == fp);
        let named = || self.rich_authors.get(&e.target).is_none_or(|a| *a == self.fingerprint_of(e.target_author));
        let author = || e.target_author == sender && self.rich_authors.get(&e.target).is_some_and(|a| a == fp);
        match e.kind {
            KIND_POST => self.bot_scope_ok(fp, crate::bots::SCOPE_CHAT, "chat") && new_id(),
            KIND_FILE => {
                let Some(h) = e.file_hint else { return false };
                let max = self.host_settings.max_attachment_bytes;
                h.flags & (transfer::FLAG_GAME | transfer::FLAG_THEME) == 0
                    && (max == 0 || h.total_len <= max)
                    && r.has(fp, room, PERM_ATTACH)
                    && self.bot_scope_ok(fp, crate::bots::SCOPE_FILES, "files")
                    && new_id()
            }
            KIND_EDIT => author() && self.bot_scope_ok(fp, crate::bots::SCOPE_CHAT, "chat"),
            KIND_DELETE => named() && (author() || r.has(fp, room, roles::PERM_MANAGE_MESSAGES)) && self.bot_scope_ok(fp, crate::bots::SCOPE_MODERATE, "moderate"),
            KIND_REACTION => named() && self.bot_scope_ok(fp, crate::bots::SCOPE_CHAT, "chat"),
            KIND_CALLBACK => named(),
            _ => false,
        }
    }

    fn apply_mod_op(&mut self, sender_leaf: u32, op: ModOp) -> Result<()> {
        let own = self.self_id;
        let actor = self.fingerprint_of(sender_leaf);
        if sender_leaf != own {
            let (bit, room) = roles::required_perm(&op);
            if !self.host_settings.roles.has(&actor, room, bit) {
                return Err(Error::protocol("you do not have permission to do that"));
            }
        }
        let target_leaf = match &op {
            ModOp::Kick { leaf }
            | ModOp::Ban { leaf }
            | ModOp::ServerMute { leaf, .. }
            | ModOp::Move { leaf, .. }
            | ModOp::SetRole { leaf, .. }
            // Letting someone into a room is done to them: never to yourself, nor to your equal.
            | ModOp::SetRoomGuest { leaf, .. } => Some(*leaf),
            _ => None,
        };
        if let Some(leaf) = target_leaf {
            if leaf == own {
                return Err(Error::protocol("the owner cannot be a moderation target"));
            }
            if !self.roster.contains(leaf) {
                return Err(Error::protocol("no such member"));
            }
            let target = self.fingerprint_of(leaf);
            if sender_leaf != own
                && !roles::can_moderate_target(&self.host_settings.roles, &actor, &target)
            {
                return Err(Error::protocol("you cannot moderate that member"));
            }
            // Removing a host bot deletes its rules and script: only for whoever may remove it as a bot.
            if sender_leaf != own && matches!(op, ModOp::Kick { .. } | ModOp::Ban { .. }) && self.hostbots.is_host_bot(leaf) {
                self.remote_bot_check(sender_leaf, leaf)?;
            }
        }
        if sender_leaf != own {
            let roles_now = &self.host_settings.roles;
            let ok = match &op {
                // Giving someone a role grants what it allows: nobody grants a
                // permission they do not hold.
                ModOp::SetRole { role_id, .. } => {
                    let grants = roles_now.role(*role_id).map_or(0, |r| r.permissions);
                    roles::can_manage_role(roles_now, &actor, Some(*role_id), grants)
                }
                ModOp::CreateRole { permissions, .. } => roles::can_manage_role(roles_now, &actor, None, *permissions),
                ModOp::UpdateRole { id, permissions, .. } => {
                    roles::can_manage_role(roles_now, &actor, Some(*id), permissions.unwrap_or(0))
                }
                ModOp::DeleteRole { id } => roles::can_manage_role(roles_now, &actor, Some(*id), 0),
                ModOp::SetOverride { role_id, permissions, mask, .. } => {
                    roles::can_manage_role(roles_now, &actor, Some(*role_id), *permissions & *mask)
                }
                ModOp::ClearOverride { role_id, .. } => roles::can_manage_role(roles_now, &actor, Some(*role_id), 0),
                // A guest may view, join, send and attach: nobody lets someone in further than they may go.
                ModOp::SetRoomGuest { room_id, on: true, .. } => {
                    roles_now.has(&actor, Some(*room_id), roles::GUEST_ROOM_PERMS)
                }
                _ => true,
            };
            if !ok {
                return Err(Error::protocol("you cannot change a role at or above your own, or grant what you do not hold"));
            }
        }
        match op {
            ModOp::Kick { leaf } => self.remove_leaf(leaf)?,
            ModOp::Ban { leaf } => {
                let fp = self.fingerprint_of(leaf);
                self.host_settings.roles.ban(fp)?;
                self.remove_leaf(leaf)?;
            }
            ModOp::Unban { fingerprint } => self.host_settings.roles.unban(&fingerprint),
            ModOp::ServerMute { leaf, muted } => {
                let fp = self.fingerprint_of(leaf);
                self.host_settings.roles.set_muted(fp, muted)?;
            }
            ModOp::Move { leaf, room_id } => {
                self.assign_room(leaf, room_id)?;
            }
            ModOp::SetRole { leaf, role_id } => {
                let fp = self.fingerprint_of(leaf);
                self.host_settings.roles.set_assignment(fp, role_id)?;
            }
            ModOp::CreateRole { name, permissions } => {
                let _ = self.host_settings.roles.add_custom_role(&name, permissions)?;
            }
            ModOp::UpdateRole {
                id,
                name,
                permissions,
            } => self.host_settings.roles.update_role(id, name, permissions)?,
            ModOp::DeleteRole { id } => self.host_settings.roles.delete_role(id)?,
            ModOp::SetOverride {
                room_id,
                role_id,
                permissions,
                mask,
            } => {
                // A rule for a room that does not exist yet would apply to
                // whatever room later gets that id.
                if !self.host_settings.rooms.iter().any(|r| r.id == room_id) {
                    return Err(Error::protocol("unknown node"));
                }
                self.host_settings.roles.set_override(roles::RoomOverride {
                    room_id,
                    role_id,
                    permissions,
                    mask,
                })?
            }
            ModOp::ClearOverride { room_id, role_id } => {
                self.host_settings.roles.clear_override(room_id, role_id);
            }
            ModOp::SetRoomGuest { room_id, leaf, on } => {
                if !self.host_settings.rooms.iter().any(|r| r.id == room_id) {
                    return Err(Error::protocol("unknown node"));
                }
                if !self.roster.contains(leaf) {
                    return Err(Error::protocol("no such member"));
                }
                let fp = self.fingerprint_of(leaf);
                self.host_settings.roles.set_room_guest(room_id, fp, on);
            }
        }
        self.host_settings.pull_member_shortcuts();
        let recommendation_changed = self.host_settings.clear_ineligible_recommendations();
        let _ = self.host_settings.save(&self.dir.host_settings());
        self.publish_roles()?;
        if self.drop_unpermitted_seats() {
            self.publish_rooms()?;
        }
        if recommendation_changed {
            self.send_payload(space::policy_payload(&self.host_settings, &self.advertise))?;
        }
        Ok(())
    }

    fn remove_leaf(&mut self, leaf: u32) -> Result<()> {
        if leaf == self.self_id {
            return Err(Error::protocol("the host cannot remove itself"));
        }
        let Some(member) = self.roster.get(leaf).cloned() else {
            return Err(Error::protocol("no such member"));
        };
        let removed_key = Some(member.signature_key.clone());
        // Someone removed who comes back with an invite starts over: no role
        // above Member and no room passes. Bans and mutes stay; a guest stays a guest.
        let fp = self.fingerprint_of(leaf);
        if !matches!(self.host_settings.roles.role_id_of(&fp), roles::ROLE_MEMBER | roles::ROLE_GUEST) {
            let _ = self.host_settings.roles.set_assignment(fp.clone(), roles::ROLE_MEMBER);
        }
        let passes: Vec<u32> = self.host_settings.roles.room_guests().iter().filter(|(_, f)| *f == fp).map(|(r, _)| *r).collect();
        for room in passes {
            self.host_settings.roles.set_room_guest(room, fp.clone(), false);
        }
        let gone = self.roster.entry(&member, true);
        let leaving = self.member_ref(leaf);
        // A host bot removed (or stopped with the kill switch) is gone for
        // good: its rules, script and saved values with it. Members its
        // timeouts still had muted are unmuted now.
        let unmute = self.hostbots.remove(leaf);
        self.roster.remove(leaf);
        for a in self.admitted.iter_mut().filter(|a| a.active) {
            let same_device = match &removed_key {
                Some(key) => a.public_key == *key,
                None => a.leaf == leaf,
            };
            if same_device {
                a.active = false;
            }
        }
        self.persist_all()?;
        let _ = self.space_tx.try_send(SpaceEvent::MembershipChanged);
        let _ = self.messages.append_durable(REC_MEMBERSHIP, format!("remove id={leaf}").as_bytes());
        self.publish_roster(crate::members::RosterUpdate { full: false, partial: false, entries: vec![gone] });
        // Tell the removed connection, then drop it.
        let ids: Vec<u64> = self
            .conns
            .iter()
            .filter(|(_, c)| c.leaf == Some(leaf))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            // Best effort: the peer may already be gone, and it is being dropped either way.
            let _ = self.send_control(id, &Control::Removed);
            if let Some(c) = self.conns.remove(&id) {
                // Close once the notice is written. Shutting the read side
                // here instead made the worker see end-of-stream and drop the
                // link before it wrote the notice, so the device never learnt
                // it was removed and kept signing in again.
                c.tx.close_when_sent();
                if let Some(sock) = c.closer {
                    self.lingering.push((Instant::now() + REMOVED_GRACE, sock));
                }
                release_conn(&self.conn_live);
            }
        }
        // Everything kept under the removed member's id goes with it.
        self.xfer_routes.retain(|_, (owner, _)| *owner != leaf);
        self.xfer_order.retain(|id| self.xfer_routes.contains_key(id));
        self.chunk_relay.remove(&leaf);
        self.voice_relay.remove(&leaf);
        self.member_rate.forget(leaf);
        self.message_rate.forget(leaf);
        self.keyframe_asks.retain(|(viewer, sharer), _| *viewer != leaf && *sharer != leaf);
        self.app_relay.remove(&leaf);
        self.key_relay.remove(&leaf);
        self.bot_rate.forget(leaf);
        for rate in [&mut self.history_rate, &mut self.roster_rate, &mut self.profile_rate, &mut self.key_rate, &mut self.keys_get_rate, &mut self.home_rate, &mut self.home_get_rate, &mut self.home_data_rate] {
            rate.forget(leaf);
        }
        self.held_whispers.remove(&leaf);
        self.udp_seen.remove(&leaf);
        self.udp_cookies.remove(&leaf);
        self.udp_bind_seq.remove(&leaf);
        self.udp_mac.remove(&leaf);
        self.slow_last.retain(|(m, _), _| *m != leaf);
        self.slow_preview.retain(|(m, _)| *m != leaf);
        // Drop any UDP association for the removed leaf.
        self.udp_peers.remove(&leaf);
        self.screens.remove(&leaf);
        self.screen_asm.forget(leaf, None);
        self.leaf_to_conn.remove(&leaf);
        self.leaf_room.remove(&leaf);
        self.leaf_text.remove(&leaf);
        let _ = self.publish_rooms();
        for m in unmute {
            if self.roster.contains(m) {
                let fp = self.fingerprint_of(m);
                let _ = self.host_settings.roles.set_muted(fp, false);
            }
        }
        let _ = self.host_settings.save(&self.dir.host_settings());
        let _ = self.publish_roles();
        self.hostbot_event(crate::hostbots::Event::Leave { member: leaving });
        Ok(())
    }

    fn on_space_transfer(
        &mut self,
        ev: transfer::TransferEvent,
        sender_leaf: u32,
        pseudo: &str,
        fp: &str,
    ) {
        space::scan_completed(&ev, self.scan_enabled, self.scan_bin.as_deref(), &self.space_tx);
        if let transfer::TransferEvent::Completed { path, manifest, .. } = &ev {
            // The game flag is set by the sender, so it is only a request.
            // The game area is the host's unless the host opened it to members.
            let may_publish = sender_leaf == self.self_id
                || (self.host_settings.game_files_enabled && self.host_settings.members_can_publish_game);
            if manifest.flags & transfer::FLAG_GAME != 0 && may_publish {
                // A member's file never replaces the host's (or another member's), and is never a program.
                let owner = if sender_leaf == self.self_id { crate::game::HOST_OWNER } else { fp };
                let published = if owner != crate::game::HOST_OWNER && crate::link_safety::is_executable_name(&manifest.name) {
                    Err(Error::protocol("a member may not publish a program"))
                } else {
                    crate::game::publish_as(&self.dir.game_files(), &manifest.name, path, None, owner)
                }
                .and_then(|_| crate::game::load(&self.dir.game_files()));
                match published {
                    Ok(idx) => {
                        self.game = idx.clone();
                        let _ = self.space_tx.try_send(SpaceEvent::Game(idx.clone()));
                        if let Err(e) = self.send_payload(space::game_payload(&idx)) {
                            self.note_problem(&format!("game index was not sent: {e}"));
                        }
                    }
                    Err(e) => self.note_problem(&format!("game file from leaf {sender_leaf} was not published: {e}")),
                }
            }
        }
        space::emit(&self.space_tx, ev, sender_leaf, pseudo, fp);
    }

    fn offer_xfer(
        &mut self,
        path: &std::path::Path,
        name: &str,
        flags: u32,
        room_id: u32,
    ) -> Result<Manifest> {
        let mut man = space::offer_path(
            &mut self.xfer,
            path,
            name,
            flags,
        )?;
        man.room_id = if room_id == 0 {
            GENERAL_TEXT_ROOM_ID
        } else {
            room_id
        };
        self.send_payload(protocol::encode_app_manifest(&man)?)?;
        let leaf = self.self_id;
        let (pseudo, fp) = self.lookup_member(leaf);
        space::emit(
            &self.space_tx,
            transfer::TransferEvent::Offered(man.clone()),
            leaf,
            &pseudo,
            &fp,
        );
        Ok(man)
    }

    fn offer_xfer_bytes(
        &mut self,
        name: &str,
        bytes: &[u8],
        flags: u32,
        room_id: u32,
    ) -> Result<Manifest> {
        let mut man = space::offer_bytes(
            &mut self.xfer,
            name,
            bytes,
            flags,
        )?;
        man.room_id = if room_id == 0 {
            GENERAL_TEXT_ROOM_ID
        } else {
            room_id
        };
        self.send_payload(protocol::encode_app_manifest(&man)?)?;
        let leaf = self.self_id;
        let (pseudo, fp) = self.lookup_member(leaf);
        space::emit(
            &self.space_tx,
            transfer::TransferEvent::Offered(man.clone()),
            leaf,
            &pseudo,
            &fp,
        );
        Ok(man)
    }

    fn control_xfer(&mut self, id: TransferId, kind: ControlKind) -> Result<()> {
        let local_only = space::stays_local(&self.xfer, id, kind);
        let (payload, ev) = space::local_control(&mut self.xfer, id, kind)?;
        let leaf = self.self_id;
        let (pseudo, fp) = self.lookup_member(leaf);
        // Queued before anything can fail below, so an accepted file is never left half-done.
        self.finish_transfers(leaf, &pseudo, &fp, false);
        if !local_only {
            self.send_payload(payload)?;
        }
        if let Some(ev) = ev {
            space::emit(&self.space_tx, ev, leaf, &pseudo, &fp);
        }
        Ok(())
    }

    /// Put together, on the finishing thread, the files whose last piece just
    /// came; each is reported as [`Event::TransferFinished`], in order.
    fn finish_transfers(&mut self, sender_leaf: u32, pseudo: &str, fp: &str, publish: bool) {
        let jobs = self.xfer.take_finishing();
        if jobs.is_empty() {
            return;
        }
        if self.xfer_finish.is_none() {
            if let Some(core) = self.core_tx.clone() {
                let (tx, rx) = crossbeam_channel::unbounded::<XferFinish>();
                let started = thread::Builder::new().name("host-xfer-finish".into()).spawn(move || {
                    for t in rx {
                        let done = t.job.run();
                        let f = XferFinished { done, sender_leaf: t.sender_leaf, pseudo: t.pseudo, fp: t.fp, publish: t.publish };
                        let _ = core.send(Event::TransferFinished(f));
                    }
                });
                if started.is_ok() {
                    self.xfer_finish = Some(tx);
                }
            }
        }
        for job in jobs {
            let mut task = XferFinish { job, sender_leaf, pseudo: pseudo.to_string(), fp: fp.to_string(), publish };
            if let Some(tx) = &self.xfer_finish {
                match tx.send(task) {
                    Ok(()) => continue,
                    Err(e) => task = e.0,
                }
            }
            // No core loop or no thread: here, as before.
            let done = task.job.run();
            self.transfer_finished(XferFinished { done, sender_leaf: task.sender_leaf, pseudo: task.pseudo, fp: task.fp, publish: task.publish });
        }
    }

    fn transfer_finished(&mut self, f: XferFinished) {
        let ev = self.xfer.finished(f.done);
        if f.publish {
            self.on_space_transfer(ev, f.sender_leaf, &f.pseudo, &f.fp);
        } else {
            space::emit(&self.space_tx, ev, f.sender_leaf, &f.pseudo, &f.fp);
        }
    }

    fn pump_transfers(&mut self) {
        self.pump_files();
        for ask in space::stalled_requests(&mut self.xfer, &self.space_tx) {
            let _ = self.send_payload(ask);
        }
        let leaf = self.self_id;
        let (pseudo, fp) = self.lookup_member(leaf);
        let space_tx = self.space_tx.clone();
        // Pump needs &mut self for send_payload_flags and &mut xfer. Split by
        // taking the manager temporarily is messy; inline a small loop here.
        let ids = self.xfer.pending_out_ids();
        if ids.is_empty() {
            return;
        }
        let mut sent = 0usize;
        // As many as the pace allows now, decided up front so the last one
        // sent is the one that saves the group state.
        let budget = transfer::paced_batch(&mut self.chunk_pace, 4);
        for id in ids {
            while sent < budget {
                match self.xfer.next_chunk_payload(id) {
                    Ok(Some(payload)) => {
                        sent += 1;
                        let persist = sent == budget || self.xfer.pending_out_ids().is_empty();
                        if self.send_payload_flags(payload, persist).is_err() {
                            return;
                        }
                        if let Some((n, total)) = self.xfer.outbound_progress(id) {
                            space::emit(
                                &space_tx,
                                transfer::TransferEvent::ChunkSent {
                                    id,
                                    index: n.saturating_sub(1),
                                    sent: n,
                                    total,
                                },
                                leaf,
                                &pseudo,
                                &fp,
                            );
                        }
                    }
                    Ok(None) => break,
                    Err(e) => {
                        if self.xfer.is_outbound(id) {
                            let (cancel, ev) = space::unreadable_out(&mut self.xfer, id, &e);
                            if let Some(cancel) = cancel {
                                let _ = self.send_payload_flags(cancel, true);
                            }
                            space::emit(&space_tx, ev, leaf, &pseudo, &fp);
                        }
                        break;
                    }
                }
            }
        }
    }

    fn broadcast_space(&mut self) -> Result<()> {
        self.host_settings.ensure_rooms();
        // Every part is attempted. The first failure is reported after the rest
        // have gone out, so a bad game index cannot keep rooms and roles from a joiner.
        let mut first: Result<()> = Ok(());
        let mut keep = |r: Result<()>| {
            if let (Ok(()), Err(e)) = (&first, r) {
                first = Err(e);
            }
        };
        keep(self.send_payload(space::policy_payload(&self.host_settings, &self.advertise)).map(|_| ()));
        if self.host_settings.game_files_enabled || self.node.allows_game_files() {
            keep(self.send_payload(space::game_payload(&self.game)).map(|_| ()));
        }
        keep(self.publish_rooms());
        keep(self.publish_roles());
        first
    }

    /// Record something that went wrong where there is no caller to return it to.
    fn note_problem(&mut self, what: &str) {
        if let Err(e) = self.messages.append(crate::log::REC_MEMBERSHIP, format!("problem: {what}").as_bytes()) {
            eprintln!("freespeak host: {what} (and the log could not be written: {e})");
        }
    }

    /// With Settings → Host → Log connections on: one line per member
    /// connecting or leaving, in `connections.log` in the space's folder.
    /// Time, name and fingerprint only; no addresses. Kept under 1 MiB by
    /// moving the old file to `connections.old.log`.
    fn log_connection(&self, leaf: u32, what: &str) {
        if !self.host_settings.log_connections {
            return;
        }
        let (name, fp) = self.lookup_member(leaf);
        let path = self.dir.root.join("connections.log");
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > 1 << 20) {
            let _ = std::fs::rename(&path, self.dir.root.join("connections.old.log"));
        }
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let line = format!("{secs} {what} leaf={leaf} name={:?} fingerprint={fp}\n", crate::names::printable(&name));
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
        if let Err(e) = written {
            eprintln!("freespeak host: the connection log could not be written: {e}");
        }
    }

    /// Remember who wrote a rich message, so only they can edit or delete it.
    fn note_rich_author(&mut self, id: crate::bots::MessageId, fingerprint: String) {
        if self.rich_authors.contains_key(&id) {
            return;
        }
        if self.rich_order.len() >= MAX_RICH_AUTHORS {
            if let Some(old) = self.rich_order.pop_front() {
                self.rich_authors.remove(&old);
            }
        }
        self.rich_order.push_back(id);
        self.rich_authors.insert(id, fingerprint);
    }

    fn apply_settings(&mut self, mut settings: HostSettings) -> Result<()> {
        settings.ensure_rooms();
        let highest_id = self.host_settings.rooms.iter().chain(&settings.rooms)
            .map(|room| room.id).max().unwrap_or(0);
        self.room_ids.reserve_through(highest_id)?;
        settings.clear_ineligible_recommendations();
        self.node = settings.node;
        self.xfer.max_bytes = settings.max_attachment_bytes;
        (self.xfer.keep_bytes, self.xfer.keep_days) = (settings.received_files_max_bytes, settings.received_files_days);
        self.files.max_bytes = settings.kept_files_max_bytes;
        self.leaf_room.retain(|_, id| settings.room(*id).is_some_and(|room| room.kind == RoomKind::Voice));
        self.leaf_text.retain(|_, id| settings.room(*id).is_some_and(|room| room.kind == RoomKind::Text));
        settings.save(&self.dir.host_settings())?;
        let _ = crate::node::save_node_kind(&self.dir.node_kind(), settings.node);
        self.conn_live.set_max(settings.max_connections);
        for room in settings.rooms.iter() {
            self.keys.set_history(room.id, room.history);
        }
        self.host_settings = settings;
        self.drop_unpermitted_seats();
        self.hostbots.set_open_rooms(open_rooms(&self.host_settings));
        self.readers_dirty = true;
        self.broadcast_space()
    }

    /// Members who may no longer view and join the room they sit in leave
    /// it (voice and screens follow seats). True when anyone left; the
    /// caller publishes rooms.
    fn drop_unpermitted_seats(&mut self) -> bool {
        let (roles, roster, own) = (&self.host_settings.roles, &self.roster, self.self_id);
        let may = |leaf: &u32, room: &mut u32| {
            let fp = roster.fingerprint(*leaf);
            *leaf == own || (roles.has(&fp, Some(*room), PERM_VIEW) && roles.has(&fp, Some(*room), PERM_JOIN))
        };
        let before = self.leaf_room.len() + self.leaf_text.len();
        let mut unseated = Vec::new();
        self.leaf_room.retain(|leaf, room| {
            let keep = may(leaf, room);
            if !keep {
                unseated.push((*leaf, *room));
            }
            keep
        });
        self.leaf_text.retain(may);
        // As for any other leave: host bots hear it, and a share from that seat ends.
        for (leaf, room) in unseated {
            if !self.hostbots.is_empty() {
                let member = self.member_ref(leaf);
                self.hostbot_event(crate::hostbots::Event::Voice { room, member, joined: false });
            }
            if let Some((info, _)) = self.screens.remove(&leaf) {
                self.screen_asm.forget(leaf, Some(info.stream_id));
                let stop = crate::screen::ScreenOp::Stop { stream_id: info.stream_id };
                let _ = self.space_tx.try_send(SpaceEvent::Screen { leaf, op: stop });
            }
        }
        before != self.leaf_room.len() + self.leaf_text.len()
    }

    fn publish_game(&mut self, path: &std::path::Path, key: Option<String>) -> Result<Manifest> {
        let key = key.unwrap_or_else(|| {
            path.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("pack")
                .to_string()
        });
        let entry = crate::game::publish_as(&self.dir.game_files(), &key, path, None, crate::game::HOST_OWNER)?;
        self.game = crate::game::load(&self.dir.game_files())?;
        let man = self.offer_xfer(path, &entry.filename, transfer::FLAG_GAME, 0)?;
        self.send_payload(space::game_payload(&self.game))?;
        let _ = self.space_tx.try_send(SpaceEvent::Game(self.game.clone()));
        Ok(man)
    }

    fn request_game(&mut self, key: &str) -> Result<()> {
        if let Some(path) = space::resolve_game_file(&self.dir.game_files(), &self.game, key) {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("game.bin")
                .to_string();
            self.offer_xfer(&path, &name, transfer::FLAG_GAME, 0)?;
            Ok(())
        } else {
            Err(Error::protocol("no such game file"))
        }
    }

    fn export_keys(&self) -> (u64, HashMap<u32, Vec<u8>>, bool) {
        let active = true;
        let epoch = 0;
        let keys = match (&self.voice_keys, active) {
            (Some(ring), true) => ring.keys(),
            _ => HashMap::new(),
        };
        (epoch, keys, active)
    }

    /// Ask the room again for a voice key that has not arrived.
    fn voice_key_tick(&mut self) {
        let out = self.voice_keys.as_mut().map(|r| r.tick(Instant::now())).unwrap_or_default();
        if !out.is_empty() {
            self.send_voice_key_msgs(out);
        }
    }

    fn send_voice_key_msgs(&mut self, msgs: Vec<crate::voice_keys::VoiceKeyMsg>) {
        for m in msgs {
            let me = self.self_id;
            if let Ok(payload) = protocol::encode_app_voice_key(&m, me, |b| self.identity.sign(b)) {
                let _ = self.send_payload(payload);
            }
        }
    }

    /// Hand out or renew the host's own voice key for the people in its voice room.
    fn refresh_voice_room(&mut self, state: &RoomState) {
        let own = self.self_id;
        let peers = state.voice_peers_of(own);
        let newcomers = peers.iter().any(|l| !self.voice_peers.contains(l));
        self.voice_peers = peers.clone();
        // The host's own share to the room is announced again for whoever came in after it
        // started; its key reaches them below like every holder's, once they announce.
        if newcomers {
            if let Some((info, _)) = self.screens.get(&own).filter(|(i, _)| i.target == crate::screen::Target::Room) {
                let info = *info;
                let _ = self.send_payload(protocol::encode_app_screen(&crate::screen::ScreenOp::Start(info)));
            }
        }
        let Some(ring) = self.voice_keys.as_mut() else { return };
        // Shares to the room the host has just come into are now for it.
        let mut out = Vec::new();
        for (sharer, (info, _)) in &self.screens {
            if *sharer != own && info.target == crate::screen::Target::Room && peers.contains(sharer) {
                out.extend(ring.expect_share(*sharer, info.stream_id));
            }
        }
        if let Ok(more) = ring.set_room(peers) {
            out.extend(more);
        }
        self.send_voice_key_msgs(out);
        self.push_voice_keys();
    }

    fn push_voice_keys(&self) {
        if let Some(v) = &self.voice {
            let (epoch, keys, active) = self.export_keys();
            let _ = v.send(VoiceCmd::Keys {
                epoch,
                keys,
                active,
            });
        }
    }

    fn start_voice(
        &mut self,
        cfg: VoiceConfig,
        tcp_out: Sender<WireFrame>,
    ) -> Result<(
        Receiver<crate::voice::DecodedFrame>,
        std::sync::Arc<VoiceStats>,
    )> {
        if !self.node.allows_voice() {
            return Err(Error::protocol("this host does not carry voice"));
        }
        if self.voice.is_some() {
            return Err(Error::protocol("voice is already running"));
        }
        if !true {
            return Err(Error::mls("this device is no longer in the group"));
        }
        if self.voice_keys.is_none() {
            self.voice_keys = Some(crate::voice_keys::Keyring::new(self.self_id)?);
        }
        let (epoch, keys, _) = self.export_keys();
        // The host already owns the UDP bind; the voice worker uses tcp_out,
        // which is fanned out as Event::LocalVoice. bind_udp is expected to fail.
        let (link, decoded) = voice::start(voice::VoiceStart {
            leaf: self.self_id,
            // The host owns the UDP socket and never binds to itself.
            bind_key: [0u8; 32],
            udp_tagged: false,
            epoch,
            keys,
            host_addr: self.advertise.clone(),
            tcp_out,
            cfg,
        })?;
        let stats = link.stats.clone();
        self.voice = Some(link);
        let out = self.voice_keys.as_mut().map(|r| r.voice_started()).transpose()?.unwrap_or_default();
        self.send_voice_key_msgs(out);
        let state = self.current_room_state();
        self.refresh_voice_room(&state);
        Ok((decoded, stats))
    }

    fn handle_voice(
        &mut self,
        src: Option<SocketAddr>,
        conn_id: Option<u64>,
        frame: WireFrame,
    ) -> Result<()> {
        if !self.node.allows_voice() {
            return Ok(());
        }
        if frame.channel != CHANNEL_VOICE || frame.payload.len() > crate::voice::MAX_VOICE_PAYLOAD {
            return Ok(());
        }
        let leaf = if let Some(id) = conn_id {
            self.conns
                .get(&id)
                .and_then(|c| c.leaf)
                .ok_or_else(|| Error::protocol("unauthenticated voice frame"))?
        } else {
            // UDP carries no session, and anyone can put a member's leaf in
            // the header. A voice address is learned only from a bind that
            // carries the token of that member's authenticated TCP session,
            // and media is taken only from the address that bound.
            let sender = frame.sender;
            let Some(addr) = src else {
                return Ok(());
            };
            let Some(bind_key) = self
                .leaf_to_conn
                .get(&sender)
                .and_then(|id| self.conns.get(id))
                .and_then(|c| c.bind.get().copied())
            else {
                return Ok(());
            };
            if frame.payload.len() <= 16 {
                // A bind: its tag must be right for its sequence number, and
                // the number newer than this session's last bind and near
                // the host's clock, so a bind seen on the network cannot be
                // sent again from somewhere else.
                let seq = frame.sequence;
                let (tag, echoed) = frame.payload.split_at(frame.payload.len().min(8));
                let want = protocol::udp_bind_token(&bind_key, sender, seq);
                let last = self.udp_bind_seq.get(&sender).copied();
                if protocol::udp_bind_ok(&bind_key, sender, seq, tag, last, crate::frame::unix_millis()) {
                    self.udp_bind_seq.insert(sender, seq);
                    // Every bind says again whether the device wants tags, so
                    // an older client on a new session is never sent them.
                    if frame.epoch & protocol::UDP_BIND_MAC != 0 {
                        self.udp_mac.insert(sender, protocol::udp_mac_key(&bind_key));
                    } else {
                        self.udp_mac.remove(&sender);
                    }
                    // The tag proves the session, not the address: a member
                    // could bind from a forged one and aim the room's voice
                    // at someone else. Voice goes to an address only once it
                    // has echoed a cookie sent there.
                    let mut ack = want.to_vec();
                    let cookie = self.udp_cookies.get(&sender).filter(|(a, _)| *a == addr).map(|(_, c)| *c);
                    if self.udp_peers.get(&sender) == Some(&addr) || cookie.is_some_and(|c| protocol::ct_eq(echoed, &c)) {
                        self.udp_peers.insert(sender, addr);
                        self.udp_seen.insert(sender, Instant::now());
                        self.udp_cookies.remove(&sender);
                    } else {
                        // The same cookie again for the same address, so binds
                        // already on their way do not undo each other.
                        let Some(c) = cookie.or_else(|| identity::random_bytes::<8>().ok()) else {
                            return Ok(());
                        };
                        self.udp_cookies.insert(sender, (addr, c));
                        ack.extend_from_slice(&c);
                    }
                    // The tag alone says the bind landed; with a cookie, asks
                    // for it back. Until it hears the tag alone the device
                    // keeps its voice on the TCP session, so a blocked or
                    // unusable UDP path costs nothing but the faster route.
                    let ack = WireFrame::new(CHANNEL_VOICE, self.self_id, 0, 0, ack);
                    if let Ok(bytes) = ack.encode() {
                        let _ = self.udp_tx.send(UdpSend {
                            dests: vec![(addr, self.udp_mac.get(&sender).copied())],
                            bytes: std::sync::Arc::<[u8]>::from(bytes),
                        });
                    }
                }
                return Ok(());
            }
            if self.udp_peers.get(&sender) != Some(&addr) {
                return Ok(());
            }
            self.udp_seen.insert(sender, Instant::now());
            sender
        };
        if frame.sender != leaf {
            return Ok(());
        }
        // A bot is heard only with the voice scope. Looked up only when the
        // space has bots at all, since this runs for every voice packet.
        if !self.host_settings.roles.bots().is_empty() {
            let fp = self.roster.fingerprint_ref(leaf);
            if self.host_settings.roles.is_bot(fp)
                && !self.host_settings.roles.bot_has_scope(fp, crate::bots::SCOPE_VOICE)
            {
                return Ok(());
            }
        }
        // Keepalive over TCP: nothing to forward.
        if frame.payload.len() <= 8 {
            return Ok(());
        }
        // There are no epochs in protocol 2; any other value would open
        // replay windows without limit.
        if frame.epoch != 0 {
            return Ok(());
        }
        // The host is a ciphertext relay and keeps no replay window: it
        // cannot authenticate voice, and a forged sequence number recorded
        // here would shut the real sender out. Receivers check after
        // decrypting; the byte budget below bounds a replayed flood.
        // Voice tops out near 12 KB/s; past this budget a member is flooding the room, so drop it.
        if !self.voice_relay.entry(leaf).or_insert_with(voice_budget).allow(frame.payload.len()) {
            return Ok(());
        }
        // The person at the host hears a member only when the same rules
        // that gate the relay allow it: not muted, allowed to speak, same room.
        let relayed = self.fanout_voice(&frame, Some(leaf));
        let own = self.self_id;
        if relayed && self.voice_room_of(leaf) == self.voice_room_of(own) {
            // Late voice is worth nothing: a worker that fell behind drops it.
            if let Some(v) = self.voice.as_ref().filter(|v| v.cmd.len() < crate::client::VOICE_IN_BACKLOG) {
                let _ = v.send(VoiceCmd::Incoming(frame));
            }
        }
        Ok(())
    }

    fn voice_room_of(&self, leaf: u32) -> Option<u32> {
        self.leaf_room.get(&leaf).copied()
    }

    /// Relay a voice frame to the sender's room. False when the sender may not speak.
    fn fanout_voice(&mut self, frame: &WireFrame, except_leaf: Option<u32>) -> bool {
        let src_leaf = except_leaf.unwrap_or(self.self_id);
        // A leaf in no room is heard by nobody and hears nobody.
        let Some(src_room) = self.leaf_room.get(&src_leaf).copied() else {
            return false;
        };
        let src_fp = self.roster.fingerprint_ref(src_leaf);
        let roles = &self.host_settings.roles;
        if roles.is_muted(src_fp) || !roles.has(src_fp, Some(src_room), PERM_SPEAK) {
            return false;
        }
        // Only the sender's room is visited. A connection's leaf is the one
        // `leaf_to_conn` maps to it (older sessions are cleared at sign-in).
        let now = Instant::now();
        let mut udp_dests: Vec<UdpDest> = Vec::new();
        let mut tcp_dests: Vec<u64> = Vec::new();
        for &leaf in self.leaf_room.members(src_room) {
            if Some(leaf) == except_leaf {
                continue;
            }
            let Some(&conn) = self.leaf_to_conn.get(&leaf) else {
                continue;
            };
            // An address silent this long gets voice no more (the session
            // still does); the entry itself is pruned by `udp_tick`.
            let udp = self.udp_peers.get(&leaf).filter(|_| self.udp_seen.get(&leaf).is_some_and(|t| now.duration_since(*t) < UDP_SILENT));
            match udp {
                Some(addr) => udp_dests.push((*addr, self.udp_mac.get(&leaf).copied())),
                None if self.conns.get(&conn).is_some_and(|c| c.leaf == Some(leaf)) => tcp_dests.push(conn),
                None => {}
            }
        }
        let encoded = if udp_dests.is_empty() {
            None
        } else {
            frame.encode().ok().map(std::sync::Arc::<[u8]>::from)
        };
        let impair = self.impair.drop_rate > 0.0 || self.impair.jitter_max_ms > 0;
        if !impair {
            if let Some(bytes) = encoded {
                let _ = self.udp_tx.send(UdpSend {
                    dests: udp_dests,
                    bytes,
                });
            }
            for id in tcp_dests {
                if let Some(c) = self.conns.get(&id) {
                    let _ = conn_push(c, frame.clone());
                }
            }
            return true;
        }
        for dest in udp_dests {
            self.queue_or_send(Some(dest), None, frame, encoded.clone());
        }
        for id in tcp_dests {
            self.queue_or_send(None, Some(id), frame, None);
        }
        true
    }

    fn queue_or_send(
        &mut self,
        udp: Option<UdpDest>,
        tcp: Option<u64>,
        frame: &WireFrame,
        bytes: Option<std::sync::Arc<[u8]>>,
    ) {
        if self.should_drop() {
            return;
        }
        let delay = self.jitter_delay_ms();
        if delay == 0 {
            self.send_voice_now(udp, tcp, frame, bytes);
        } else {
            self.delayed.push(DelayedVoice {
                at: Instant::now() + Duration::from_millis(delay),
                udp,
                tcp,
                frame: frame.clone(),
                bytes,
            });
        }
    }

    fn send_voice_now(
        &self,
        udp: Option<UdpDest>,
        tcp: Option<u64>,
        frame: &WireFrame,
        bytes: Option<std::sync::Arc<[u8]>>,
    ) {
        if let Some(dest) = udp {
            let bytes = bytes.or_else(|| frame.encode().ok().map(std::sync::Arc::<[u8]>::from));
            if let Some(bytes) = bytes {
                let _ = self.udp_tx.send(UdpSend {
                    dests: vec![dest],
                    bytes,
                });
            }
        }
        if let Some(id) = tcp {
            if let Some(c) = self.conns.get(&id) {
                let _ = conn_push(c, frame.clone());
            }
        }
    }

    fn flush_delayed(&mut self) {
        let now = Instant::now();
        let mut ready = Vec::new();
        self.delayed.retain(|d| {
            if d.at <= now {
                ready.push((d.udp, d.tcp, d.frame.clone(), d.bytes.clone()));
                false
            } else {
                true
            }
        });
        for (udp, tcp, frame, bytes) in ready {
            self.send_voice_now(udp, tcp, &frame, bytes);
        }
    }

    fn should_drop(&mut self) -> bool {
        if self.impair.drop_rate <= 0.0 {
            return false;
        }
        (f64::from(self.next_u32()) / f64::from(u32::MAX)) < self.impair.drop_rate
    }

    fn jitter_delay_ms(&mut self) -> u64 {
        if self.impair.jitter_max_ms == 0 {
            return 0;
        }
        u64::from(self.next_u32()) % (self.impair.jitter_max_ms + 1)
    }

    fn next_u32(&mut self) -> u32 {
        let mut x = self.rng;
        if x == 0 {
            x = 0x9E37_79B9_7F4A_7C15;
        }
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        x as u32
    }
}

impl HostCore {
    /// Sleep until the next delayed voice flush, the next transfer pump, or
    /// an inbound event. Idle spaces wait up to 500 ms instead of spinning
    /// at 100 Hz.
    fn next_core_wait(&self) -> Duration {
        const IDLE: Duration = Duration::from_millis(500);
        const XFER: Duration = Duration::from_millis(10);
        let now = Instant::now();
        let mut wait = IDLE;
        if let Some(at) = self.delayed.iter().map(|d| d.at).min() {
            let d = at.saturating_duration_since(now);
            wait = wait.min(if d.is_zero() {
                Duration::from_millis(1)
            } else {
                d
            });
        }
        if !self.xfer.pending_out_ids().is_empty() || !self.giving.is_empty() {
            wait = wait.min(XFER);
        }
        // A live call still needs 20 ms flush/playout discipline even if
        // an inbound event should also wake the loop. Idle spaces keep
        // the 500 ms wait.
        if self.voice.is_some() {
            wait = wait.min(XFER);
        }
        // Wake for the group commit of written chat records and for the
        // save of received key state, so a quiet space still saves on time.
        if let Some(d) = self.messages.sync_wait() {
            wait = wait.min(d.max(Duration::from_millis(1)));
        }
        if let Some(d) = self.chat_store.sync_wait() {
            wait = wait.min(d.max(Duration::from_millis(1)));
        }
        wait
    }

    /// An address silent this long is forgotten; `fanout_voice` already
    /// skips it between prunes.
    fn prune_udp_peers(&mut self) {
        let now = Instant::now();
        let seen = &self.udp_seen;
        self.udp_peers.retain(|leaf, _| seen.get(leaf).is_some_and(|t| now.duration_since(*t) < UDP_SILENT));
    }

    fn sweep_unauth(&mut self) {
        let now = Instant::now();
        self.lingering.retain(|(at, sock)| {
            if *at > now {
                return true;
            }
            let _ = sock.shutdown(std::net::Shutdown::Both);
            false
        });
        let stale: Vec<u64> = self
            .conns
            .iter()
            .filter(|(_, c)| unauth_expired(c.accepted_at, now, c.leaf.is_some()))
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            if let Some(c) = self.conns.get(&id) {
                if let Some(sock) = &c.closer {
                    let _ = sock.shutdown(std::net::Shutdown::Both);
                }
            }
        }
    }
}

/// How long a removed member's socket stays open for its notice to be read.
const REMOVED_GRACE: Duration = Duration::from_secs(3);

/// How often the core sweeps whole tables (half-open sessions, silent voice addresses).
const CORE_SWEEP: Duration = Duration::from_millis(250);
/// UDP voice frames waiting for the core; past this they are dropped, as UDP would.
const UDP_IN_QUEUE: usize = 512;

/// Web requests one host bot may have waiting at once: two slow bots
/// cannot hold every worker.
const BOT_WEB_WAITING: u32 = 2;
/// Web requests all host bots together may make a minute.
const BOT_WEB_PER_MINUTE: u32 = 120;

/// How often transfers are pumped while the core loop is busy.
pub(crate) const XFER_PUMP_EVERY: Duration = Duration::from_millis(20);

fn run_core(
    mut core: HostCore,
    ev_tx: Sender<Event>,
    ev_rx: Receiver<Event>,
    mut udp_rx: Receiver<Event>,
    shutdown: Arc<AtomicBool>,
) {
    core.core_tx = Some(ev_tx.clone());
    let mut next_sweep = Instant::now();
    // Transfers are pumped on a clock too: while people talk the loop never
    // idles, and the host's own file sends would stall.
    let mut next_pump = Instant::now();
    while !shutdown.load(Ordering::SeqCst) {
        // Whole-table sweeps on a clock, not on every voice packet.
        if Instant::now() >= next_sweep {
            next_sweep = Instant::now() + CORE_SWEEP;
            core.sweep_unauth();
            core.prune_udp_peers();
        }
        core.voice_key_tick();
        core.hostbot_tick();
        core.chat_tick();
        let wait = core.next_core_wait();
        // UDP voice has its own queue: a flood of it cannot crowd out
        // sign-ins and other events, and `select!` picks fairly when both wait.
        let ev = crossbeam_channel::select! {
            recv(ev_rx) -> ev => match ev {
                Ok(ev) => ev,
                Err(_) => break,
            },
            recv(udp_rx) -> ev => match ev {
                Ok(ev) => ev,
                Err(_) => {
                    // No UDP sockets (or they closed): stop watching that queue.
                    udp_rx = crossbeam_channel::never();
                    continue;
                }
            },
            default(wait) => {
                core.flush_delayed();
                next_pump = Instant::now() + XFER_PUMP_EVERY;
                core.pump_transfers();
                continue;
            }
        };
        core.flush_delayed();
        if Instant::now() >= next_pump {
            next_pump = Instant::now() + XFER_PUMP_EVERY;
            core.pump_transfers();
        }
        match ev {
            Event::Advertise(routes) => {
                core.advertise = routes;
                // Members keep the routes they hear, so a phone that joined on this
                // Wi-Fi can come back over mobile data once the port or a relay opens.
                let policy = space::policy_payload(&core.host_settings, &core.advertise);
                let _ = core.send_payload(policy);
            }
            Event::Accepted {
                conn_id,
                tx,
                closer,
                large_frames,
                queued,
                nonce,
                box_key,
                bind,
                pending,
            } => {
                let box_public = box_key.public.clone();
                core.conns.insert(
                    conn_id,
                    Conn {
                        tx,
                        closer,
                        nonce,
                        box_key,
                        bind,
                        leaf: None,
                        public_key: None,
                        fingerprint: None,
                        accepted_at: Instant::now(),
                        large_frames,
                        queued,
                        pending: Some(pending),
                        watch: std::cell::RefCell::new(None),
                        attempted: false,
                        #[cfg(any(debug_assertions, feature = "ci-hooks"))]
                        tamper: core.tamper.clone(),
                    },
                );
                let host_public_key = core.identity.public_key().to_vec();
                let signed = protocol::hello_sign_payload(&nonce, &host_public_key, core.node, &box_public);
                let signature = core.identity.sign(&signed).unwrap_or_default();
                let hello = Control::Hello {
                    nonce,
                    host_public_key,
                    node: core.node,
                    box_public,
                    signature,
                    protocol: protocol::PROTOCOL,
                };
                let _ = core.send_control(conn_id, &hello);
            }
            Event::Frame { conn_id, frame } => {
                // One join or sign-in per connection, closed once refused: each
                // costs a signature check on this one thread, and a repeated
                // sign-in would send the whole space state again for nothing.
                let attempt = frame.channel == CHANNEL_CONTROL
                    && matches!(
                        frame.payload.get(1).copied(),
                        Some(protocol::JOIN_REQUEST | protocol::JOIN_REQUEST2 | protocol::AUTH | protocol::AUTH2)
                    );
                if attempt {
                    let Some(c) = core.conns.get_mut(&conn_id) else { continue };
                    if std::mem::replace(&mut c.attempted, true) {
                        c.tx.close_when_sent();
                        continue;
                    }
                }
                // Read before the frame moves into its handler: nothing else is used after.
                let (channel, typ) = (frame.channel, frame.payload.get(1).copied().unwrap_or(0));
                let result = match frame.channel {
                    CHANNEL_CONTROL => match Control::decode(&frame.payload) {
                        Ok(old @ (Control::JoinRequest { .. } | Control::Auth { .. })) => core.refuse_old_protocol(conn_id, &old),
                        Ok(req @ (Control::JoinRequest2 { .. } | Control::Auth2 { .. })) => {
                            // A connection whose place was taken to make room
                            // is already closed: acting on its request would
                            // spend an invite or add a device that never
                            // hears back.
                            let open = core.conns.get(&conn_id).and_then(|c| c.pending.as_ref()).is_none_or(|s| s.busy());
                            if !open {
                                continue;
                            }
                            let r = if matches!(req, Control::JoinRequest2 { .. }) {
                                core.handle_join2(conn_id, req)
                            } else {
                                core.handle_auth2(conn_id, req)
                            };
                            // Still pending only if it was refused.
                            if let Some(s) = core.conns.get(&conn_id).and_then(|c| c.pending.as_ref()) {
                                s.done();
                            }
                            r
                        }
                        // The type only: echoing the control would send a sender back
                        // several times what it sent.
                        Ok(_) => Err(Error::protocol(format!(
                            "unexpected control from client: {}",
                            frame.payload.get(1).copied().unwrap_or(0)
                        ))),
                        Err(e) => Err(e),
                    },
                    CHANNEL_APPLICATION => {
                        #[cfg(any(debug_assertions, feature = "ci-hooks"))]
                        if let Some(h) = &core.heard {
                            if let Ok(mut h) = h.lock() {
                                h(&frame);
                            }
                        }
                        core.handle_application(conn_id, frame)
                    }
                    // No space-wide group in protocol 2.
                    CHANNEL_MLS => Ok(()),
                    CHANNEL_VOICE => core.handle_voice(None, Some(conn_id), frame),
                    CHANNEL_SCREEN => core.handle_screen(conn_id, frame),
                    _ => Ok(()),
                };
                if let Err(e) = result {
                    // Reject the request; keep the host up.
                    let reason = format!("{e}");
                    if channel == CHANNEL_CONTROL {
                        let ctrl = if typ == protocol::JOIN_REQUEST || typ == protocol::JOIN_REQUEST2 {
                            Control::JoinReject { reason }
                        } else {
                            Control::AuthFail { reason }
                        };
                        let _ = core.send_control(conn_id, &ctrl);
                    }
                    if attempt {
                        if let Some(c) = core.conns.get(&conn_id) {
                            c.tx.close_when_sent();
                        }
                    }
                }
            }
            Event::Disconnected { conn_id } => {
                if let Some(c) = core.conns.remove(&conn_id) {
                    release_conn(&core.conn_live);
                    if let Some(leaf) = c.leaf {
                        // Only when this was the member's current session. A
                        // device's earlier connection (the one it joined on)
                        // can close after its new session has already bound a
                        // voice address, and that address must stay.
                        if core.leaf_to_conn.get(&leaf) == Some(&conn_id) {
                            core.log_connection(leaf, "left");
                            core.udp_peers.remove(&leaf);
                            core.leaf_to_conn.remove(&leaf);
                            // A share ends with the session that announced it.
                            if let Some((info, _)) = core.screens.remove(&leaf) {
                                core.screen_asm.forget(leaf, Some(info.stream_id));
                                let stop = crate::screen::ScreenOp::Stop { stream_id: info.stream_id };
                                let _ = core.space_tx.try_send(SpaceEvent::Screen { leaf, op: stop });
                            }
                        }
                        let _ = core.publish_rooms();
                    }
                }
            }
            Event::UdpFrame { src, frame } => {
                let _ = core.handle_voice(Some(src), None, frame);
            }
            Event::StartVoice { cfg, reply } => {
                let (tcp_out, tcp_rx) = unbounded();
                let ev = ev_tx.clone();
                let _ = thread::Builder::new()
                    .name("host-voice-fwd".into())
                    .spawn(move || {
                        while let Ok(frame) = tcp_rx.recv() {
                            if ev.send(Event::LocalVoice(frame)).is_err() {
                                break;
                            }
                        }
                    });
                let _ = reply.send(core.start_voice(cfg, tcp_out));
            }
            Event::StopVoice => {
                core.voice = None;
                if let Some(r) = core.voice_keys.as_mut() {
                    r.voice_stopped();
                }
            }
            Event::Voice(cmd) => {
                if let Some(v) = &core.voice {
                    let _ = v.send(cmd);
                }
            }
            Event::LocalVoice(frame) => {
                let _ = core.fanout_voice(&frame, None);
            }
            Event::IssueInvite {
                ttl_secs,
                max_uses,
                save_as_default,
                reply,
            } => {
                let res = (|| {
                    let permanent = ttl_secs == u64::MAX && max_uses == u32::MAX;
                    if permanent {
                        let active = core.invites.list().into_iter().find(|record| {
                            !record.revoked
                                && record.invite.is_permanent_member()
                                && record.invite.advertise == core.advertise
                        });
                        if let Some(record) = active {
                            return Ok(record.invite.clone());
                        }
                    }

                    let inv = Invite::issue(
                        &core.identity,
                        core.advertise.clone(),
                        ttl_secs,
                        max_uses,
                        now_unix(),
                    )?;
                    core.invites.insert(inv.clone());
                    if let Err(error) = core.invites.save(&core.dir.invites()) {
                        let _ = core.invites.revoke(&inv.invite_id);
                        return Err(error);
                    }
                    if save_as_default && !permanent {
                        inv.write_file(&core.dir.invite_file())?;
                    }
                    Ok(inv)
                })();
                let _ = reply.send(res);
            }
            Event::Revoke { id, reply } => {
                let res = match id {
                    Some(id) => core.invites.revoke(&id),
                    None => {
                        core.invites.revoke_all();
                        Ok(())
                    }
                }
                .and_then(|_| {
                    core.invites.save(&core.dir.invites())?;
                    Ok(())
                });
                let _ = reply.send(res);
            }
            Event::SendChat {
                text,
                room_id,
                reply,
            } => {
                let _ = reply.send(core.send_chat(text, room_id));
            }
            Event::JoinRoom { room_id, reply } => {
                let leaf = core.self_id;
                let _ = reply.send(core.assign_voice_room(leaf, room_id));
            }
            Event::RoomOp { op, reply } => {
                let leaf = core.self_id;
                let _ = reply.send(core.apply_room_op(leaf, op));
            }
            Event::ModOp { op, reply } => {
                let leaf = core.self_id;
                let _ = reply.send(core.apply_mod_op(leaf, op));
            }
            Event::IssueBotInvite {
                ttl_secs,
                max_uses,
                scopes,
                reply,
            } => {
                let res = (|| {
                    let inv = Invite::issue_bot(
                        &core.identity,
                        core.advertise.clone(),
                        ttl_secs,
                        max_uses,
                        now_unix(),
                    )?;
                    core.invites.insert_with_scopes(inv.clone(), scopes);
                    core.invites.save(&core.dir.invites())?;
                    Ok(inv)
                })();
                let _ = reply.send(res);
            }
            Event::StopBot { fingerprint, reply } => {
                let res = (|| {
                    let members = core.members();
                    let leaf = members.iter().find(|m| {
                        identity::format_fingerprint(&m.signature_key).ok().as_deref()
                            == Some(fingerprint.as_str())
                    }).map(|m| m.leaf);
                    if let Some(leaf) = leaf {
                        let _ = core.apply_mod_op(core.self_id, ModOp::ServerMute { leaf, muted: true });
                        core.apply_mod_op(core.self_id, ModOp::Ban { leaf })?;
                    }
                    core.audit_bot(
                        &fingerprint,
                        crate::bot_audit::AuditAction::Killed,
                        "host kill switch",
                    );
                    Ok(())
                })();
                let _ = reply.send(res);
            }
            Event::SetBotScopes { fingerprint, scopes, reply } => {
                let res = {
                    core.host_settings.roles.set_bot_scopes(fingerprint.clone(), scopes);
                    let _ = core.host_settings.save(&core.dir.host_settings());
                    // A bot that lost the voice scope leaves its voice room now.
                    if !crate::bots::has_scope(scopes, crate::bots::SCOPE_VOICE) {
                        let leaves: Vec<u32> = core.leaf_room.keys().copied().collect();
                        let mut moved = false;
                        for leaf in leaves {
                            if core.fingerprint_of(leaf) == fingerprint {
                                core.leaf_room.remove(&leaf);
                                moved = true;
                            }
                        }
                        if moved {
                            let _ = core.publish_rooms();
                        }
                    }
                    core.audit_bot(
                        &fingerprint,
                        crate::bot_audit::AuditAction::ScopeGranted,
                        &scopes.to_string(),
                    );
                    core.publish_roles()
                };
                let _ = reply.send(res);
            }
            Event::SendPayload { payload, reply } => {
                let _ = reply.send(core.send_payload(payload));
            }
            Event::ScreenFrame { stream_id, frame_no, flags, data, reply } => {
                let _ = reply.send(core.send_screen_frame(stream_id, frame_no, flags, &data));
            }
            Event::SetAutoReceive { auto, reply } => {
                core.xfer.auto = auto;
                let _ = reply.send(Ok(()));
            }
            Event::SetScan {
                enabled,
                bin,
                reply,
            } => {
                core.scan_enabled = enabled;
                core.scan_bin = bin;
                let _ = reply.send(Ok(()));
            }
            Event::Remove { leaf, reply } => {
                let _ = reply.send(core.remove_leaf(leaf));
            }
            Event::RoomSnapshot { reply } => {
                let _ = reply.send(core.current_room_state());
            }
            Event::LocalHistory { room, before, limit } => core.local_history(room, before, limit),
            Event::Snapshot { reply } => {
                let res = (|| {
                    Ok(HostSnapshot {
                        members: core.members(),
                        safety_number: core.safety()?,
                        host_fingerprint: core.identity.fingerprint()?,
                        local_addr: core.local_addr,
                        group_id: core.space_id.clone(),
                        node: core.node,
                        leaf: core.self_id,
                    })
                })();
                let _ = reply.send(res);
            }
            Event::OfferTransfer {
                path,
                name,
                flags,
                room_id,
                reply,
            } => {
                let _ = reply.send(core.offer_xfer(&path, &name, flags, room_id));
            }
            Event::OfferBytes {
                name,
                bytes,
                flags,
                room_id,
                reply,
            } => {
                let _ = reply.send(core.offer_xfer_bytes(&name, &bytes, flags, room_id));
            }
            Event::TransferCtl { id, kind, reply } => {
                let _ = reply.send(core.control_xfer(id, kind));
            }
            Event::ApplyHostSettings { settings, reply } => {
                let _ = reply.send(core.apply_settings(*settings));
            }
            Event::PublishGame { path, key, reply } => {
                let _ = reply.send(core.publish_game(&path, key));
            }
            Event::RequestGame { key, reply } => {
                let _ = reply.send(core.request_game(&key));
            }
            Event::DropClients { reply } => {
                for c in core.conns.values() {
                    if let Some(s) = &c.closer {
                        let _ = s.shutdown(std::net::Shutdown::Both);
                    }
                }
                let _ = reply.send(Ok(()));
            }
            Event::HostBotPut { config, scopes, role, reply } => {
                let _ = reply.send(core.hostbot_put(*config, scopes, role));
            }
            Event::HostBotRemove { id, reply } => {
                let res = if core.hostbots.is_host_bot(id) {
                    core.remove_leaf(id)
                } else {
                    Err(Error::protocol("no such host bot"))
                };
                let _ = reply.send(res);
            }
            Event::TransferFinished(f) => core.transfer_finished(f),
            Event::BotWeb(reply) => {
                if let Some(n) = core.bot_web_waiting.get_mut(&reply.bot) {
                    *n = n.saturating_sub(1);
                }
                if !reply.detail.is_empty() {
                    let fp = core.fingerprint_of(reply.bot);
                    core.audit_bot(&fp, crate::bot_audit::AuditAction::Refused, &format!("web request {:?}: {}", reply.name, reply.detail));
                }
                let outs = core.hostbots.web_reply(&reply, now_unix());
                core.hostbot_run(outs);
            }
            Event::HostBotList { reply } => {
                let _ = reply.send(core.hostbots.status());
            }
            Event::HomeView { block, reply } => {
                let own = core.self_id;
                let _ = reply.send(core.home_view(own, block));
            }
            Event::HomeOp { op, reply } => {
                let res = match op {
                    HomeCall::Get => Ok((core.home.version, Some(core.home.clone()))),
                    HomeCall::Edit { base, ops } => {
                        let text = crate::home::format_ops(&ops);
                        let own = core.self_id;
                        core.edit_home(own, base, &text).map(|v| (v, None))
                    }
                    HomeCall::Replace(home) => core.replace_home(*home).map(|v| (v, None)),
                    HomeCall::Act { block, act } => {
                        let own = core.self_id;
                        core.home_act(own, block, &act.format()).map(|v| (v, None))
                    }

                };
                let _ = reply.send(res);
            }
            Event::HostBotEnable { id, on, reply } => {
                let _ = reply.send(core.hostbots.set_enabled(id, on, now_unix()));
            }
            #[cfg(any(debug_assertions, feature = "ci-hooks"))]
            Event::SetTamper(t) => {
                for c in core.conns.values_mut() {
                    c.tamper = t.clone();
                }
                core.tamper = t;
            }
            #[cfg(any(debug_assertions, feature = "ci-hooks"))]
            Event::SetHeard(h) => core.heard = h,
            Event::Shutdown => break,
        }
        core.save_if_due(false);
    }
    core.save_if_due(true);
    core.keys.save(true);
    let _ = core.mailbox.save(&core.dir.root.join("mailbox.bin"));
    core.hostbots.flush();
}

/// The rooms each host bot reads (the host's setting), for the bots.
fn open_rooms(s: &HostSettings) -> HashMap<u32, std::collections::HashSet<u32>> {
    let mut out: HashMap<u32, std::collections::HashSet<u32>> = HashMap::new();
    for (room, bot) in &s.room_bots {
        out.entry(*bot).or_default().insert(*room);
    }
    out
}

fn host_bot_key_file(dir: &DataDir, id: u32) -> PathBuf {
    dir.host_bots().join(format!("{id}.key"))
}

/// Each host bot's key, kept by the host to sign the bot's posts.
fn load_host_bot_keys(dir: &DataDir, hostbots: &crate::hostbots::Engine) -> HashMap<u32, Arc<DeviceIdentity>> {
    hostbots.ids().into_iter().filter_map(|id| DeviceIdentity::load(&host_bot_key_file(dir, id)).ok().map(|k| (id, Arc::new(k)))).collect()
}

/// Host bots made before protocol 3 had no key kept. Each becomes a new
/// member: a new id with a new key, its rules, values and rooms carried
/// over, and the old member gone. Devices that pinned the old key then meet
/// a new bot, rather than see its key change and refuse all it says.
fn migrate_legacy_host_bots(dir: &DataDir, admitted: &mut Vec<Admitted>, roster: &mut crate::members::MemberBook, settings: &mut HostSettings, next_id: &mut u32) -> Result<()> {
    let Ok(entries) = std::fs::read_dir(dir.host_bots()) else { return Ok(()) };
    let mut old: Vec<u32> = entries
        .flatten()
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".bot")).and_then(|n| n.parse().ok()))
        .filter(|id| !host_bot_key_file(dir, *id).exists())
        .collect();
    old.sort_unstable();
    for id in old {
        let Some(m) = roster.get(id).cloned() else { continue };
        let signer = DeviceIdentity::generate_bot(m.pseudonym.clone())?;
        let new = *next_id;
        *next_id += 1;
        for ext in ["bot", "lua", "values", "state"] {
            let from = dir.host_bots().join(format!("{id}.{ext}"));
            if from.exists() {
                std::fs::rename(&from, dir.host_bots().join(format!("{new}.{ext}")))?;
            }
        }
        signer.save(&host_bot_key_file(dir, new))?;
        let (old_fp, new_fp) = (roster.fingerprint(id), identity::format_fingerprint(signer.public_key())?);
        let roles = &mut settings.roles;
        let (role, scopes) = (roles.role_id_of(&old_fp), roles.bot_scopes_of(&old_fp));
        roles.mark_bot(new_fp.clone());
        roles.set_bot_scopes(new_fp.clone(), scopes);
        let _ = roles.set_assignment(new_fp, role);
        for a in admitted.iter_mut().filter(|a| a.leaf == id) {
            a.active = false;
        }
        admitted.push(Admitted { public_key: signer.public_key().to_vec(), leaf: new, pseudonym: m.pseudonym.clone(), active: true });
        roster.remove(id);
        roster.insert(MemberInfo { leaf: new, signature_key: signer.public_key().to_vec(), ..m }, false);
        for rb in settings.room_bots.iter_mut().filter(|rb| rb.1 == id) {
            rb.1 = new;
        }
    }
    Ok(())
}


/// How long a device has to open the encrypted channel after the greeting.
pub(crate) const CHANNEL_WAIT: Duration = Duration::from_secs(30);

/// Create (or load) a host and start listening. Returns immediately with a handle.
pub fn start(config: HostConfig) -> Result<HostHandle> {
    let dir = DataDir::new(config.data_dir.clone());
    dir.ensure()?;
    let room_ids = RoomIdReservations::open(dir.host_room_id_reservation())?;
    // The host's plaintext history is erased only when someone said so.
    if needs_history_erase(&dir.root) {
        return Err(Error::protocol(HISTORY_ERASE_NEEDED));
    }
    if !protocol_marker(&dir).exists() {
        atomic_write(&protocol_marker(&dir), b"3\n")?;
    }
    init_host_space(&dir)?;

    let identity = if dir.identity().exists() {
        DeviceIdentity::load(&dir.identity())?
    } else {
        let settings = crate::settings::Settings::load(&dir.settings()).unwrap_or_default();
        let name = if !settings.display_name.trim().is_empty() {
            settings.display_name
        } else {
            crate::names::generate_name().unwrap_or_else(|_| "Sleepy Walrus".into())
        };
        let id = DeviceIdentity::generate(true, name)?;
        id.save(&dir.identity())?;
        id
    };

    // The space's id. An existing space keeps its MLS group id, so devices
    // that signed in before protocol 2 sign in to the same space.
    let space_id = if dir.group_id().exists() {
        std::fs::read(dir.group_id())?
    } else {
        let id = identity::random_bytes::<16>()?.to_vec();
        atomic_write(&dir.group_id(), &id)?;
        id
    };

    let invites = if dir.invites().exists() {
        InviteStore::load(&dir.invites())?
    } else {
        InviteStore::new()
    };
    let admitted = if dir.admitted().exists() {
        load_admitted(&dir.admitted())?
    } else {
        Vec::new()
    };
    // Chat history older than the space's retention goes before the log opens.
    let retention = HostSettings::load(&dir.host_settings()).map(|s| s.retention_days).unwrap_or(0);
    if let Err(e) = crate::log::prune_older_than(&dir.messages(), retention) {
        eprintln!("freespeak host: old history could not be removed: {e}");
    }
    let messages = AppendLog::open(dir.messages())?;
    node::save_node_kind(&dir.node_kind(), config.node)?;

    let mut listener = net::listen(&config.bind)?;
    let mut local_addr = listener.local_addr()?;
    let mut udp_socket = UdpSocket::bind(local_addr).ok();
    // The OS allocates TCP and UDP ports independently. When it picks the port
    // for us and that number is reserved or busy for UDP, let UDP pick
    // instead. TCP-selected ports can cluster in a UDP exclusion range.
    if udp_socket.is_none() && config.bind.rsplit_once(':').is_some_and(|(_, port)| port.parse::<u16>() == Ok(0)) {
        let mut automatic = local_addr;
        automatic.set_port(0);
        for _ in 0..8 {
            let Ok(udp) = UdpSocket::bind(automatic) else { break };
            let Ok(addr) = udp.local_addr() else { break };
            if let Ok(candidate) = net::listen(addr) {
                listener = candidate;
                local_addr = addr;
                udp_socket = Some(udp);
                break;
            }
        }
    }
    // The same port over IPv6, beside the IPv4 one. Where the system has no
    // IPv6, or something else holds the port there, the host runs on IPv4.
    let v6_addr = net::v6_twin(local_addr);
    let listener6 = v6_addr.and_then(|a| net::listen_v6_only(a).ok());
    let explicit_advertise = config.advertise.is_some();
    let advertise = match config.advertise.clone() {
        Some(a) => a,
        None => {
            let ip = if local_addr.ip().is_loopback() {
                local_addr.ip().to_string()
            } else {
                net::guess_advertise_host()
            };
            format!("{}:{}", ip, local_addr.port())
        }
    };

    // Bounded: a peer sending faster than the host works waits in its own
    // socket instead of filling the host's memory.
    let (ev_tx, ev_rx) = crossbeam_channel::bounded(4096);
    let (udp_ev_tx, udp_ev_rx) = crossbeam_channel::bounded(UDP_IN_QUEUE);
    let (chat_tx, chat_rx) = crossbeam_channel::bounded(crate::host::CHAT_QUEUE);
    let (file_tx, file_rx) = crossbeam_channel::bounded(crate::host::FILE_QUEUE);
    let (profile_tx, profile_rx) = crossbeam_channel::bounded(crate::host::PROFILE_QUEUE);
    let shutdown = Arc::new(AtomicBool::new(false));
    let settings = crate::settings::Settings::load(&dir.settings()).unwrap_or_default();
    let display_names = crate::names::load_book(&dir.display_names());
    let mut host_settings = HostSettings::load(&dir.host_settings()).unwrap_or_else(|_| HostSettings {
        node: config.node,
        ..HostSettings::default()
    });
    if let Ok(fp) = identity.fingerprint() {
        if host_settings.roles.owner_fingerprint.is_empty() {
            host_settings.roles.owner_fingerprint = fp;
        }
    }
    host_settings.sync_member_shortcuts();
    let reach_settings = host_settings.relay.clone();
    let reach_wanted = Arc::new(ReachWanted::default());
    reach_wanted.set(&host_settings);
    let relay_salt = space_id.clone();
    let app_relay_wanted = Arc::new(AtomicBool::new(host_settings.relay_here));
    let advertise_base = advertise.clone();
    let game = crate::game::load(&dir.game_files()).unwrap_or_default();
    let mut xfer = TransferManager::new(dir.transfers(), host_settings.max_attachment_bytes)?;
    (xfer.keep_bytes, xfer.keep_days) = (host_settings.received_files_max_bytes, host_settings.received_files_days);
    // Reading, hashing and writing a whole file must not hold up the voice relay.
    xfer.defer_finish = true;
    let (space_tx, space_rx) = crossbeam_channel::bounded(SPACE_QUEUE);
    // Bounded and lossy: a UI that falls behind drops frames instead of holding them.
    let (screen_tx, screen_rx) = crossbeam_channel::bounded(crate::screen::UI_QUEUE);

    let (udp_tx, udp_rx) = unbounded::<UdpSend>();
    let rng = if config.impair.seed == 0 {
        crate::frame::unix_millis() ^ 0xA5A5_5A5A_F00D_BEEF
    } else {
        config.impair.seed
    };

    let audit_path = dir.bot_audit();
    let _ = crate::netloop::raise_fd_limit();
    let conn_live = Arc::new(ConnLimit::new(host_settings.max_connections));
    let own_keyring = crate::voice_keys::Keyring::new(HOST_MEMBER_ID).ok();
    let (mut admitted, mut roster, mut next_member_id) = build_roster(admitted, &identity, &host_settings)?;
    load_box_keys(&dir, &identity, &space_id, &mut roster)?;
    forget_mls_state(&dir);
    migrate_legacy_host_bots(&dir, &mut admitted, &mut roster, &mut host_settings, &mut next_member_id)?;
    save_admitted(&dir.admitted(), &admitted)?;
    let _ = host_settings.save(&dir.host_settings());
    let (mut hostbots, hostbot_problems) = crate::hostbots::Engine::load(&dir.host_bots(), now_unix());
    hostbots.set_open_rooms(open_rooms(&host_settings));
    let host_bot_keys = load_host_bot_keys(&dir, &hostbots);
    let mut keys = crate::e2e::Keys::for_dir(&dir, space_id.clone(), HOST_MEMBER_ID)?;
    // The host is the mailbox: nothing more is coming to it.
    keys.on_mailbox_note(0);
    for r in &host_settings.rooms {
        keys.set_history(r.id, r.history);
    }
    let mailbox = Mailbox::load(&dir.root.join("mailbox.bin"));
    let (home, home_problem) = load_home(&dir);
    let dir_for_home_data = dir.home_data();
    let home_version_at_start = home.version;
    let mut chat_store = crate::chatstore::ChatStore::open(dir.chat_store());
    chat_store.prune(host_settings.retention_days);
    let mut files = crate::filestore::FileStore::open(dir.kept_files(), host_settings.kept_files_max_bytes);
    files.prune(host_settings.retention_days, std::time::SystemTime::now());
    let profile_clock = crate::e2e::ProfileClock::load(dir.root.join("profile-times.txt"));
    let mut core = HostCore {
        dir,
        advertise,
        local_addr,
        identity,
        space_id,
        roster,
        next_member_id,
        self_id: HOST_MEMBER_ID,
        invites,
        admitted,
        messages,
        conns: HashMap::new(),
        conn_live: Arc::clone(&conn_live),
        control_seq: 1,
        app_seq: 1,
        chat_tx,
        file_tx,
        profile_tx,
        display_names,
        scan_enabled: settings.scan_enabled,
        scan_bin: settings.scan_bin.map(PathBuf::from),
        scan_worker: None,
        chunk_pace: transfer::send_pace(),
        chunk_relay: HashMap::new(),
        voice_relay: HashMap::new(),
        node: config.node,
        udp_tx,
        udp_peers: HashMap::new(),
        udp_seen: HashMap::new(),
        udp_cookies: HashMap::new(),
        udp_bind_seq: HashMap::new(),
        udp_mac: HashMap::new(),
        lingering: Vec::new(),
        leaf_to_conn: HashMap::new(),
        impair: config.impair,
        rng,
        delayed: Vec::new(),
        voice: None,
        // For the host's whole run: its voice keys and share keys are sealed
        // to the key it announces, and others seal theirs to it.
        voice_keys: own_keyring,
        xfer,
        space_tx,
        screen_tx,
        screen_asm: crate::screen::Assembler::new(),
        screens: HashMap::new(),
        voice_peers: Default::default(),
        host_settings,
        room_ids,
        game,
        leaf_room: VoiceSeats::default(),
        leaf_text: HashMap::new(),
        bot_rate: crate::bots::SlotLimiter::new(16.0, 8.0),
        member_rate: crate::bots::SlotLimiter::new(60.0, 20.0),
        message_rate: crate::bots::SlotLimiter::new(10.0, 5.0),
        app_relay: HashMap::new(),
        slow_preview: Default::default(),
        rich_authors: HashMap::new(),
        rich_order: std::collections::VecDeque::new(),
        xfer_routes: HashMap::new(),
        xfer_order: std::collections::VecDeque::new(),
        game_offered: HashMap::new(),
        audit: crate::bot_audit::AuditLog::open(audit_path),
        hostbots,
        hostbots_flushed: Instant::now(),
        bot_web: None,
        core_tx: None,
        xfer_finish: None,
        bot_web_waiting: HashMap::new(),
        bot_web_minute: (0, 0),
        sent_rooms: None,
        sent_roles: None,
        chat_store,
        files,
        giving: Default::default(),
        give_pace: crate::screen::ByteBudget::new(3 * GIVE_BYTES_PER_SEC, GIVE_BURST),
        give_paces: HashMap::new(),
        chat_pruned: Instant::now(),
        history_rate: crate::bots::SlotLimiter::new(10.0, 2.0),
        roster_rate: crate::bots::SlotLimiter::new(20.0, 10.0),
        // A few name or picture changes a minute: each is written to disk.
        profile_rate: crate::bots::SlotLimiter::new(6.0, 0.1),
        keyframe_asks: HashMap::new(),
        held_whispers: HashMap::new(),
        room_changes: HashMap::new(),
        keys,
        mailbox,
        mailbox_saved: Instant::now(),
        keys_ticked: Instant::now(),
        readers: HashMap::new(),
        readers_dirty: true,
        key_relay: HashMap::new(),
        key_rate: crate::bots::SlotLimiter::new(60.0, 30.0),
        keys_get_rate: crate::bots::SlotLimiter::new(3.0, 0.1),
        host_bot_keys,
        opened: None,
        profile_clock,
        #[cfg(any(debug_assertions, feature = "ci-hooks"))]
        tamper: None,
        #[cfg(any(debug_assertions, feature = "ci-hooks"))]
        heard: None,
        slow_last: HashMap::new(),
        recent_joins: std::collections::VecDeque::new(),
        invite_joins: HashMap::new(),
        unread_sent: Instant::now(),
        home,
        home_log: std::collections::VecDeque::new(),
        home_views: HashMap::new(),
        home_sent: HashMap::new(),
        home_store: crate::chatstore::ChatStore::open(dir_for_home_data),
        home_blocks: HashMap::new(),
        home_dirty: std::collections::BTreeSet::new(),
        home_acts: HashMap::new(),
        home_floor: home_version_at_start,
        home_rate: crate::bots::SlotLimiter::new(20.0, 4.0),
        home_get_rate: crate::bots::SlotLimiter::new(5.0, 0.5),
        home_data_rate: crate::bots::SlotLimiter::new(HOME_DATA_BURST, 8.0),
    };
    if let Some(p) = home_problem {
        core.note_problem(&p);
    }
    for p in hostbot_problems {
        core.note_problem(&format!("a host bot did not load: {p}"));
    }

    let sd1 = shutdown.clone();
    let ev_tx_core = ev_tx.clone();
    let _ = thread::Builder::new()
        .name("host-core".into())
        .spawn(move || run_core(core, ev_tx_core, ev_rx, udp_ev_rx, sd1));

    // Members the relay brings, and those arriving over IPv6, come in here
    // and are taken like any other.
    let (inject_tx, inject_rx) = crossbeam_channel::bounded::<TcpStream>(64);
    let (relay_tx, relay_rx) = crossbeam_channel::bounded::<crate::relay::Relayed>(64);
    let has_v6 = listener6.is_some();
    // Each thread holding a socket keeps a `gone` sender until it lets the socket go;
    // `wake` wakes those that wait.
    let (gone, sockets_gone) = crossbeam_channel::bounded::<()>(0);
    let (wake, woken) = crossbeam_channel::bounded::<()>(0);
    if let Some(l6) = listener6 {
        let (tx, sd, w, g) = (inject_tx.clone(), shutdown.clone(), woken.clone(), gone.clone());
        let _ = thread::Builder::new().name("host-accept6".into()).spawn(move || {
            accept6_loop(l6, tx, sd, w);
            drop(g);
        });
    }
    let ev_tx2 = ev_tx.clone();
    let sd2 = shutdown.clone();
    let live2 = Arc::clone(&conn_live);
    let g2 = gone.clone();
    let _ = thread::Builder::new()
        .name("host-accept".into())
        .spawn(move || accept_loop(listener, inject_rx, relay_rx, woken, ev_tx2, sd2, live2, g2));

    let relay = Some(reach_settings.trim().to_string()).filter(|r| !r.is_empty());
    let relay_up = Arc::new(AtomicBool::new(false));
    if let Some(addr) = relay.clone() {
        if let Ok(signer) = DeviceIdentity::load(&DataDir::new(config.data_dir.clone()).identity()) {
            let key = signer.public_key().to_vec();
            let (up, sd, tx, salt) = (relay_up.clone(), shutdown.clone(), relay_tx.clone(), relay_salt.clone());
            // In this hub's own slot, as on the app's relay: hubs that share a key
            // (every hub of one app) would otherwise take one slot from each other.
            let _ = thread::Builder::new().name("host-relay".into()).spawn(move || {
                crate::relay::host_loop(addr, Some(salt), move |m| signer.sign(m), key, tx, up, sd)
            });
        }
    }
    let app_relay = Arc::new(std::sync::Mutex::new(None::<AppRelay>));
    // Ends once the reach loop has taken back what it opened on the router.
    let (reach_done, reach_gone) = crossbeam_channel::bounded::<()>(0);
    let reach = Arc::new(std::sync::Mutex::new(Reachability {
        router: crate::portmap::Reach::Unknown,
        relay: relay.clone(),
        relay_up: false,
        app_relay_up: false,
        ipv6: crate::portmap::Reach6::Unknown,
        routes: advertise_base.clone(),
    }));
    {
        // The router is asked only for a host that others could reach on
        // this network, only when no address was set by hand, and only while
        // its settings ask for it.
        let router_allowed = !explicit_advertise && !local_addr.ip().is_loopback();
        // A global IPv6 address goes into invites only for a host listening
        // on every address and not given its address by hand.
        let v6 = has_v6 && local_addr.ip().is_unspecified() && !explicit_advertise;
        let (reach, ev, sd, up) = (reach.clone(), ev_tx.clone(), shutdown.clone(), relay_up.clone());
        let port = local_addr.port();
        let app = AppRelayLink {
            relay: app_relay.clone(),
            wanted: app_relay_wanted.clone(),
            identity: DataDir::new(config.data_dir.clone()).identity(),
            salt: relay_salt,
            incoming: relay_tx,
        };
        let opts = ReachOptions { port, router_allowed, wanted: reach_wanted.clone(), v6, base: advertise_base, relay, app };
        let _ = thread::Builder::new()
            .name("host-reach".into())
            .spawn(move || {
                reach_loop(opts, up, reach, ev, sd);
                drop(reach_done);
            });
    }

    let mut udp_socks: Vec<UdpSocket> = udp_socket.into_iter().collect();
    if let Some(sock) = v6_addr.filter(|_| has_v6).and_then(|a| net::udp_v6_only(a).ok()) {
        udp_socks.push(sock);
    }
    // Where to poke each socket from this machine (an "every address" socket by loopback).
    let udp_ports: Vec<SocketAddr> = udp_socks
        .iter()
        .filter_map(|s| s.local_addr().ok())
        .map(|mut a| {
            if a.ip().is_unspecified() {
                a.set_ip(if a.is_ipv6() { std::net::Ipv6Addr::LOCALHOST.into() } else { std::net::Ipv4Addr::LOCALHOST.into() });
            }
            a
        })
        .collect();
    if udp_socks.is_empty() {
        // TCP-only host; voice clients will use the TCP fallback.
        drop(udp_rx);
        drop(udp_ev_tx);
    } else {
        let ev_tx3 = udp_ev_tx;
        let sd3 = shutdown.clone();
        let g3 = gone.clone();
        let _ = thread::Builder::new()
            .name("host-udp".into())
            .spawn(move || udp_loop(udp_socks, ev_tx3, udp_rx, sd3, g3));
    }
    drop(gone);

    Ok(HostHandle {
        ev_tx,
        chat_rx,
        file_rx,
        profile_rx,
        space_rx,
        screen_rx,
        local_addr,
        data_dir: config.data_dir,
        shutdown,
        wake: std::sync::Mutex::new(Some(wake)),
        sockets_gone,
        udp_ports,
        voice_decoded: std::sync::Mutex::new(None),
        voice_stats: std::sync::Mutex::new(None),
        reach,
        app_relay,
        app_relay_wanted,
        reach_wanted,
        reach_gone,
    })
}

struct ReachOptions {
    port: u16,
    /// The router may be asked at all (not a loopback host, no address set by hand).
    router_allowed: bool,
    /// What the settings ask for now.
    wanted: Arc<ReachWanted>,
    /// Look for a global IPv6 address and offer it.
    v6: bool,
    /// This network's address.
    base: String,
    relay: Option<String>,
    app: AppRelayLink,
}

/// What the reach loop needs to keep a hub on the app's own relay.
struct AppRelayLink {
    relay: Arc<std::sync::Mutex<Option<AppRelay>>>,
    wanted: Arc<AtomicBool>,
    /// The hub's identity file: it signs its registration.
    identity: PathBuf,
    /// Names this hub's slot apart from the app's other hubs (its space id).
    salt: Vec<u8>,
    incoming: Sender<crate::relay::Relayed>,
}

/// A registration at the app's relay that runs until its `stop`.
struct AppRelayRun {
    relay: AppRelay,
    up: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl AppRelayLink {
    /// Starts, moves or ends the registration so it matches what is asked now.
    fn follow(&self, run: &mut Option<AppRelayRun>, shutdown: &AtomicBool) {
        let want = self.relay.lock().unwrap_or_else(|e| e.into_inner()).clone().filter(|_| self.wanted.load(Ordering::SeqCst) && !shutdown.load(Ordering::SeqCst));
        if run.as_ref().map(|r| &r.relay) == want.as_ref() {
            return;
        }
        if let Some(old) = run.take() {
            old.stop.store(true, Ordering::SeqCst);
        }
        let (Some(relay), Ok(signer)) = (want, DeviceIdentity::load(&self.identity)) else { return };
        let (up, stop) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let (key, salt, tx, u, s, dial) = (signer.public_key().to_vec(), self.salt.clone(), self.incoming.clone(), up.clone(), stop.clone(), relay.dial.clone());
        let _ = thread::Builder::new()
            .name("host-app-relay".into())
            .spawn(move || crate::relay::host_loop(dial, Some(salt), move |m| signer.sign(m), key, tx, u, s));
        *run = Some(AppRelayRun { relay, up, stop });
    }
}

/// Keep the host reachable: ask the router to forward the port (and to let
/// IPv6 in) and keep that renewed, and keep the routes invites carry up to
/// date with what works: the public address, the IPv6 address, this
/// network's address, the relay.
fn reach_loop(
    o: ReachOptions,
    relay_up: Arc<AtomicBool>,
    reach: Arc<std::sync::Mutex<Reachability>>,
    ev_tx: Sender<Event>,
    shutdown: Arc<AtomicBool>,
) {
    use crate::portmap::{Reach, Reach6};
    let mut mapping: Option<crate::portmap::Mapping> = None;
    // The router is asked once each time the setting turns on, not again and again.
    let mut router_tried = false;
    let set_router = |r: Reach| {
        if let Ok(mut g) = reach.lock() {
            g.router = r;
        }
    };
    // IPv6: the address can change (temporary addresses rotate), so it is
    // looked at again now and then and the opening follows it.
    let mut v6_addr: Option<std::net::Ipv6Addr> = None;
    let mut pinholes: Option<crate::portmap::Pinholes> = None;
    let mut v6_checked: Option<Instant> = None;
    let mut v6_with_router = false;
    let mut renewed = Instant::now();
    let mut last = String::new();
    let mut app_run: Option<AppRelayRun> = None;
    let slot = DeviceIdentity::load(&o.app.identity).map(|i| crate::relay::slot_id(i.public_key(), Some(&o.app.salt))).unwrap_or_default();
    while !shutdown.load(Ordering::SeqCst) {
        o.app.follow(&mut app_run, &shutdown);
        let want_router = o.router_allowed && o.wanted.router.load(Ordering::SeqCst);
        let internet = o.wanted.internet.load(Ordering::SeqCst);
        if want_router && !router_tried {
            router_tried = true;
            match crate::portmap::open(o.port) {
                Ok(m) => {
                    set_router(Reach::Open { public: m.public, via: m.via });
                    mapping = Some(m);
                    renewed = Instant::now();
                }
                Err(why) => set_router(why),
            }
        } else if !want_router && router_tried {
            // Turned off: the forwarding goes now, not when the hub closes.
            router_tried = false;
            if let Some(m) = mapping.take() {
                m.remove();
            }
            set_router(Reach::Unknown);
        }
        let renew_every = mapping
            .as_ref()
            .map_or(Duration::from_secs(crate::portmap::LEASE_SECS as u64 / 3), |m| m.renew_after());
        if renewed.elapsed() > renew_every {
            if let Some(m) = &mapping {
                let _ = m.renew();
            }
            if let Some(p) = &pinholes {
                let _ = p.renew();
            }
            renewed = Instant::now();
        }
        let v6_on = o.v6 && internet;
        if !v6_on || v6_with_router != want_router {
            // Home only, or the router setting changed: close the openings and forget
            // the address, so it is looked at afresh when it is wanted again.
            if let Some(p) = pinholes.take() {
                p.remove();
            }
            if v6_addr.take().is_some() || v6_checked.is_some() {
                v6_checked = None;
                if let Ok(mut r) = reach.lock() {
                    r.ipv6 = Reach6::Unknown;
                }
            }
            v6_with_router = want_router;
        }
        if v6_on && v6_checked.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
            let first = v6_checked.is_none();
            v6_checked = Some(Instant::now());
            let now = crate::net::global_ipv6();
            if now != v6_addr || first {
                if let Some(p) = pinholes.take() {
                    p.remove();
                }
                v6_addr = now;
                let state = match now {
                    None => Reach6::NoAddress,
                    Some(ip) => {
                        let addr = SocketAddr::new(std::net::IpAddr::V6(ip), o.port);
                        if want_router {
                            match crate::portmap::open_v6(addr) {
                                Ok((state, p)) => {
                                    pinholes = p;
                                    state
                                }
                                Err(why) => Reach6::Unconfirmed { addr, why },
                            }
                        } else {
                            Reach6::Unconfirmed { addr, why: "the router was not asked".into() }
                        }
                    }
                };
                if let Ok(mut r) = reach.lock() {
                    r.ipv6 = state;
                }
            }
        }
        // The app's own relay, by its slot for this hub: all of this app's hubs share it.
        let app_up = app_run.as_ref().is_some_and(|r| r.up.load(Ordering::SeqCst));
        let mut relays = Vec::new();
        if let (Some(run), true) = (&app_run, app_up) {
            relays.extend(run.relay.advertised.iter().map(|a| format!("{}{a}/{slot}", crate::relay::SCHEME)));
        }
        if let (Some(r), true) = (&o.relay, relay_up.load(Ordering::SeqCst)) {
            relays.push(format!("{}{r}/{slot}", crate::relay::SCHEME));
        }
        let v6_route = v6_addr.map(|ip| SocketAddr::new(std::net::IpAddr::V6(ip), o.port));
        let joined = routes_for(&o.base, v6_route, mapping.as_ref().map(|m| m.public), &relays, internet);
        let up_changed = reach.lock().map(|r| r.app_relay_up != app_up).unwrap_or(false);
        if joined != last || up_changed {
            last = joined.clone();
            if let Ok(mut r) = reach.lock() {
                r.app_relay_up = app_up;
                r.relay_up = relay_up.load(Ordering::SeqCst);
                r.routes = joined.clone();
            }
            let _ = ev_tx.send(Event::Advertise(joined));
        }
        // Short naps, so a shutdown is seen at once.
        for _ in 0..10 {
            if shutdown.load(Ordering::SeqCst) {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
    if let Some(run) = app_run {
        run.stop.store(true, Ordering::SeqCst);
    }
    if let Some(m) = mapping {
        m.remove();
    }
    if let Some(p) = pinholes {
        p.remove();
    }
}

/// The routes invites carry, in the order members try them: this network
/// first (a member at home goes straight there, not out and back through the
/// router), then IPv6 (direct, no address translation), then the router's
/// forwarded port, then the relays for everyone else. IPv6 and the public
/// address go out only while the hub is open to the internet (`internet`): a
/// hub for this home network only does not hand out its global IPv6 address,
/// which some routers let anyone reach.
fn routes_for(base: &str, v6: Option<SocketAddr>, public: Option<SocketAddr>, relays: &[String], internet: bool) -> String {
    let mut routes = vec![base.to_string()];
    if internet {
        routes.extend(v6.map(|a| a.to_string()));
        routes.extend(public.map(|a| a.to_string()));
    }
    routes.extend(relays.iter().cloned());
    routes.join(",")
}

/// Take connections on the IPv6 listener and hand them to the accept loop.
fn accept6_loop(
    listener: TcpListener,
    to_accept: Sender<TcpStream>,
    shutdown: Arc<AtomicBool>,
    woken: Receiver<()>,
) {
    let _ = listener.set_nonblocking(true);
    // Between looks at the port it waits on `woken`, which ends the wait on shutdown.
    let pause = || {
        let _ = woken.recv_timeout(Duration::from_millis(50));
    };
    while !shutdown.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                // A full queue means the host is swamped: this one is turned away.
                if let Err(crossbeam_channel::TrySendError::Disconnected(_)) = to_accept.try_send(stream) {
                    break;
                }
            }
            Err(_) => pause(),
        }
    }
}

/// The next connection to take, from wherever one is waiting. The IPv6 and
/// relay queues are looked at on every turn, so a flood on the IPv4 port
/// cannot starve them.
/// How long the accept loop waits for a connection before looking at the port again.
const ACCEPT_WAIT: Duration = Duration::from_millis(250);
/// How long shutting a host down waits for its sockets to close.
const SOCKETS_GONE_WAIT: Duration = Duration::from_secs(1);
/// How long shutting a host down waits for the router to hear its forwarding taken back.
const REACH_GONE_WAIT: Duration = Duration::from_secs(3);

fn next_connection(
    listener: &TcpListener,
    injected: &mut Receiver<TcpStream>,
    relayed: &mut Receiver<crate::relay::Relayed>,
    woken: &Receiver<()>,
) -> std::result::Result<(TcpStream, Source), bool> {
    if let Ok((s, from)) = relayed.try_recv() {
        return Ok((s, Source::relayed(from)));
    }
    if let Ok(s) = injected.try_recv() {
        let src = Source::of(s.peer_addr().ok().map(|a| a.ip()));
        return Ok((s, src));
    }
    match listener.accept() {
        Ok((stream, peer)) => Ok((stream, Source::of(Some(peer.ip())))),
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
            // A channel nobody can send on any more (no relay, no IPv6) is always "ready"
            // with its end: it is set aside for one that never is, or this loop would spin.
            // `woken` ends the wait at once on shutdown.
            crossbeam_channel::select! {
                recv(relayed) -> s => s.map(|(s, from)| (s, Source::relayed(from))).map_err(|_| {
                    *relayed = crossbeam_channel::never();
                    true
                }),
                recv(injected) -> s => s
                    .map(|s| {
                        let src = Source::of(s.peer_addr().ok().map(|a| a.ip()));
                        (s, src)
                    })
                    .map_err(|_| {
                        *injected = crossbeam_channel::never();
                        true
                    }),
                recv(woken) -> _ => Err(true),
                default(ACCEPT_WAIT) => Err(true),
            }
        }
        Err(_) => Err(false),
    }
}

/// `woken` ends its waits on shutdown; `gone` is dropped once the port is let go.
#[allow(clippy::too_many_arguments)]
fn accept_loop(
    listener: TcpListener,
    mut injected: Receiver<TcpStream>,
    mut relayed: Receiver<crate::relay::Relayed>,
    woken: Receiver<()>,
    ev_tx: Sender<Event>,
    shutdown: Arc<AtomicBool>,
    conn_live: Arc<ConnLimit>,
    gone: Sender<()>,
) {
    let _ = listener.set_nonblocking(true);
    // The connections' worker threads: they hand frames to the core, and
    // hold them (reading no further) while the core's queue is full.
    let deliver_tx = ev_tx.clone();
    let deliver: Arc<crate::netloop::Deliver> = Arc::new(move |ev| {
        use crate::netloop::LinkEvent;
        let ev = match ev {
            LinkEvent::Frame { conn_id, frame } => Event::Frame { conn_id, frame },
            LinkEvent::Disconnected { conn_id } => Event::Disconnected { conn_id },
        };
        match deliver_tx.try_send(ev) {
            Ok(()) => Ok(true),
            Err(crossbeam_channel::TrySendError::Full(ev)) => Err(match ev {
                Event::Frame { conn_id, frame } => LinkEvent::Frame { conn_id, frame },
                Event::Disconnected { conn_id } => LinkEvent::Disconnected { conn_id },
                _ => unreachable!("only link events are delivered"),
            }),
            Err(crossbeam_channel::TrySendError::Disconnected(_)) => Ok(false),
        }
    });
    let pool = match crate::netloop::NetPool::start(crate::netloop::NetPool::default_threads(), deliver, shutdown.clone()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("freespeak host: the connection threads could not start: {e}");
            return;
        }
    };
    let mut next_id = 1u64;
    let pending = Arc::new(Pending::default());
    while !shutdown.load(Ordering::SeqCst) {
        // A connection on the port, over IPv6, or one the relay brought in.
        let accepted = next_connection(&listener, &mut injected, &mut relayed, &woken);
        match accepted {
            Ok((stream, source)) => {
                let _ = stream.set_nodelay(true);
                // A handle on the socket, so its place can be taken back
                // under a flood by closing it. Without one, taking the place
                // would stop counting a connection that stays open, so a
                // socket that cannot be cloned is not let in.
                let Ok(closer) = stream.try_clone() else {
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    continue;
                };
                // Its source's half-open allowance first, then a place among
                // all connections. Either refusal just closes the socket.
                let Some(slot) = pending.admit(source, Some(closer)) else {
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    continue;
                };
                if !try_admit(&conn_live) {
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    continue;
                }
                // No randomness, no session: a fixed nonce would let an old
                // proof be replayed, and a known key would open the channel.
                let fresh = identity::random_bytes::<32>().and_then(|n| Ok((n, crate::seal::BoxKey::generate()?)));
                let Ok((nonce, box_key)) = fresh else {
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    release_conn(&conn_live);
                    continue;
                };
                let box_key = Arc::new(box_key);
                let conn_id = next_id;
                next_id += 1;
                let closer = stream.try_clone().ok();
                let large_frames = Arc::new(AtomicBool::new(false));
                let queued = Arc::new(AtomicUsize::new(0));
                let bind: BindCell = Arc::default();
                let prepared = pool.prepare(
                    stream,
                    conn_id,
                    nonce,
                    Arc::clone(&box_key),
                    Arc::clone(&bind),
                    Arc::clone(&large_frames),
                    Arc::clone(&queued),
                );
                let Ok((tx, link)) = prepared else {
                    release_conn(&conn_live);
                    continue;
                };
                let core_tx = tx.clone();
                // Never wait on a swamped core: the newcomer is turned away
                // (its link and place go with it) and the port stays served.
                let sent = ev_tx.try_send(Event::Accepted {
                        conn_id,
                        tx: core_tx,
                        closer,
                        large_frames: Arc::clone(&large_frames),
                        queued: Arc::clone(&queued),
                        nonce,
                        box_key: Arc::clone(&box_key),
                        bind: Arc::clone(&bind),
                        pending: slot,
                    });
                if let Err(e) = sent {
                    release_conn(&conn_live);
                    if matches!(e, crossbeam_channel::TrySendError::Disconnected(_)) {
                        break;
                    }
                    continue;
                }
                // After the core knows the connection, so its first frame
                // never arrives before it.
                pool.run_link(&tx, link);
            }
            Err(true) => {}
            Err(false) => {
                if shutdown.load(Ordering::SeqCst) {
                    break;
                }
                let _ = woken.recv_timeout(Duration::from_millis(100));
            }
        }
    }
    // The port goes first, so the space can be opened on it again at once.
    drop(listener);
    drop(gone);
}

fn udp_loop(
    socks: Vec<UdpSocket>,
    ev_tx: Sender<Event>,
    out_rx: Receiver<UdpSend>,
    shutdown: Arc<AtomicBool>,
    gone: Sender<()>,
) {
    // One sender for both families: each packet leaves on the socket of its
    // destination's family.
    let senders: Vec<UdpSocket> = socks.iter().filter_map(|s| s.try_clone().ok()).collect();
    let _ = thread::Builder::new()
        .name("host-udp-send".into())
        .spawn({
            let gone = gone.clone();
            move || {
            let _gone = gone;
            while let Ok(msg) = out_rx.recv() {
                let mut tagged = Vec::new();
                for (addr, mac) in msg.dests {
                    let sock = senders
                        .iter()
                        .find(|s| s.local_addr().is_ok_and(|l| l.is_ipv6() == addr.is_ipv6()));
                    let Some(sock) = sock else { continue };
                    let bytes = match mac {
                        Some(key) => {
                            tagged.clear();
                            tagged.extend_from_slice(&msg.bytes);
                            tagged.extend_from_slice(&protocol::udp_mac(&key, &msg.bytes));
                            &tagged[..]
                        }
                        None => &msg.bytes[..],
                    };
                    let _ = sock.send_to(bytes, addr);
                }
            }
            }
        });
    let mut socks = socks.into_iter();
    let first = socks.next();
    for sock in socks {
        let (ev, sd, g) = (ev_tx.clone(), shutdown.clone(), gone.clone());
        let _ = thread::Builder::new().name("host-udp6".into()).spawn(move || {
            udp_recv_loop(sock, ev, sd);
            drop(g);
        });
    }
    if let Some(sock) = first {
        udp_recv_loop(sock, ev_tx, shutdown);
    }
    drop(gone);
}

fn udp_recv_loop(sock: UdpSocket, ev_tx: Sender<Event>, shutdown: Arc<AtomicBool>) {
    let _ = sock.set_read_timeout(Some(Duration::from_millis(500)));
    let mut buf = [0u8; 4096];
    while !shutdown.load(Ordering::SeqCst) {
        match sock.recv_from(&mut buf) {
            Ok((n, src)) => {
                if let Ok(frame) = WireFrame::decode(&buf[..n]) {
                    // Only voice travels by UDP. Anything else here would skip
                    // the checks its own channel gets on TCP.
                    if frame.channel != CHANNEL_VOICE {
                        continue;
                    }
                    // Lossy like UDP itself: a full core queue drops the packet.
                    if let Err(crossbeam_channel::TrySendError::Disconnected(_)) = ev_tx.try_send(Event::UdpFrame { src, frame }) {
                        break;
                    }
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::TimedOut
                    || e.kind() == std::io::ErrorKind::WouldBlock =>
            {
                continue;
            }
            Err(_) => {
                if shutdown.load(Ordering::SeqCst) {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

/// The host's member id. It was the host's MLS leaf in every space made
/// before protocol 2, so it stays the same.
pub const HOST_MEMBER_ID: u32 = 0;

/// The roster from the admitted list (protocol 2 migration included):
/// active members keep their id; a removed member's record whose id was
/// given out again gets a fresh one, so no id ever means two people; the
/// next id is one past the largest. The host is member 0.
fn build_roster(
    mut admitted: Vec<Admitted>,
    identity: &DeviceIdentity,
    settings: &HostSettings,
) -> Result<(Vec<Admitted>, crate::members::MemberBook, u32)> {
    let mut next = admitted.iter().map(|a| a.leaf).max().map_or(1, |m| m.saturating_add(1)).max(1);
    let active: std::collections::HashSet<u32> = admitted.iter().filter(|a| a.active).map(|a| a.leaf).collect();
    for a in admitted.iter_mut().filter(|a| !a.active) {
        if active.contains(&a.leaf) || a.leaf == HOST_MEMBER_ID {
            a.leaf = next;
            next += 1;
        }
    }
    let mut book = crate::members::MemberBook::default();
    book.insert(
        MemberInfo {
            leaf: HOST_MEMBER_ID,
            pseudonym: identity.pseudonym.clone(),
            signature_key: identity.public_key().to_vec(),
            is_bot: false,
        },
        true,
    );
    for a in admitted.iter().filter(|a| a.active && a.leaf != HOST_MEMBER_ID) {
        let fp = identity::format_fingerprint(&a.public_key).unwrap_or_default();
        book.insert(
            MemberInfo { leaf: a.leaf, pseudonym: a.pseudonym.clone(), signature_key: a.public_key.clone(), is_bot: settings.roles.is_bot(&fp) },
            false,
        );
    }
    Ok((admitted, book, next))
}

/// The host's own box key, signed, and the members' box keys it was given.
/// Their file is an append log (a record per change), made compact here.
fn load_box_keys(dir: &DataDir, identity: &DeviceIdentity, space_id: &[u8], roster: &mut crate::members::MemberBook) -> Result<()> {
    let (own, created) = crate::seal::BoxKey::load_or_create(&dir.box_key())?;
    roster.set_box_key(HOST_MEMBER_ID, crate::members::SignedBoxKey::sign(space_id, HOST_MEMBER_ID, &own.public, created, |b| identity.sign(b))?);
    let data = std::fs::read(dir.box_keys()).unwrap_or_default();
    let mut pos = 0;
    // A torn last record (a crash while appending) ends the log; members announce again at sign-in.
    while let Some(n) = data.get(pos..pos + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize) {
        let Some(Ok(rec)) = data.get(pos + 4..(pos + 4).saturating_add(n)).map(crate::members::RosterUpdate::decode_body) else { break };
        pos += 4 + n;
        for e in rec.entries.into_iter().filter(|e| e.id != HOST_MEMBER_ID) {
            if let Some(k) = e.box_key {
                roster.set_box_key(e.id, k);
            }
        }
    }
    let entries: Vec<_> = roster.list().iter().filter(|m| m.leaf != HOST_MEMBER_ID).filter(|m| roster.box_key(m.leaf).is_some()).map(|m| roster.entry(m, false)).collect();
    atomic_write(&dir.box_keys(), &box_key_record(entries))
}

fn box_key_record(entries: Vec<crate::members::RosterEntry>) -> Vec<u8> {
    let body = crate::members::RosterUpdate { full: false, partial: false, entries }.encode_body();
    [&(body.len() as u32).to_be_bytes()[..], &body].concat()
}

/// Protocol 2 has no MLS group: once a space runs on it, its old group state
/// and kept commits are deleted, so they are not left on disk or in backups.
pub(crate) fn forget_mls_state(dir: &DataDir) {
    let _ = std::fs::remove_file(dir.mls_state());
    let _ = std::fs::remove_file(dir.commits());
}

fn init_host_space(dir: &DataDir) -> Result<()> {
    std::fs::create_dir_all(dir.host_space())?;
    let index = dir.host_space().join("index.md");
    if !index.exists() {
        let body = "# Host Space\n\nThis is a local FreeSpeak Host Space.\n\nLater versions will render this page in a locked-down engine with no scripts and no network access.\n\nThis software is pre-alpha.\n";
        let mut f = std::fs::File::create(&index)?;
        f.write_all(body.as_bytes())?;
    }
    Ok(())
}


fn save_admitted(path: &std::path::Path, list: &[Admitted]) -> Result<()> {
    let mut body = Vec::new();
    body.extend_from_slice(&ADMITTED_MAGIC);
    body.extend_from_slice(&(list.len() as u32).to_be_bytes());
    for a in list {
        body.extend_from_slice(&(a.public_key.len() as u32).to_be_bytes());
        body.extend_from_slice(&a.public_key);
        body.extend_from_slice(&a.leaf.to_be_bytes());
        let n = a.pseudonym.as_bytes();
        body.extend_from_slice(&(n.len() as u32).to_be_bytes());
        body.extend_from_slice(n);
        body.push(if a.active { 1 } else { 0 });
    }
    let crc = crc32(&body);
    body.extend_from_slice(&crc.to_be_bytes());
    atomic_write(path, &body)
}

fn load_admitted(path: &std::path::Path) -> Result<Vec<Admitted>> {
    let data = std::fs::read(path)?;
    if data.len() < 12 + 4 {
        return Err(Error::storage("admitted list too short"));
    }
    let (body, crc_b) = data.split_at(data.len() - 4);
    if body[0..8] != ADMITTED_MAGIC {
        return Err(Error::storage("bad admitted magic"));
    }
    if crc32(body) != u32::from_be_bytes(crc_b.try_into().unwrap()) {
        return Err(Error::storage("admitted checksum mismatch"));
    }
    let count = u32::from_be_bytes(body[8..12].try_into().unwrap()) as usize;
    // Minimum record: key length, leaf, name length, active byte.
    if count > body[12..].len() / 13 {
        return Err(Error::storage("admitted count exceeds the file"));
    }
    let mut pos = 12;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        if pos + 4 > body.len() {
            return Err(Error::storage("truncated admitted key length"));
        }
        let klen = u32::from_be_bytes(body[pos..pos + 4].try_into().unwrap()) as usize;
        pos += 4;
        if klen > body.len().saturating_sub(pos) {
            return Err(Error::storage("truncated admitted key"));
        }
        let public_key = body[pos..pos + klen].to_vec();
        pos += klen;
        if pos + 4 > body.len() {
            return Err(Error::storage("truncated admitted leaf"));
        }
        let leaf = u32::from_be_bytes(body[pos..pos + 4].try_into().unwrap());
        pos += 4;
        if pos + 4 > body.len() {
            return Err(Error::storage("truncated admitted name length"));
        }
        let nlen = u32::from_be_bytes(body[pos..pos + 4].try_into().unwrap()) as usize;
        pos += 4;
        if nlen > body.len().saturating_sub(pos) || pos + nlen >= body.len() {
            return Err(Error::storage("truncated admitted name"));
        }
        let pseudonym = String::from_utf8(body[pos..pos + nlen].to_vec())
            .map_err(|_| Error::storage("admitted pseudonym is not utf-8"))?;
        pos += nlen;
        let active = body[pos] != 0;
        pos += 1;
        out.push(Admitted {
            public_key,
            leaf,
            pseudonym,
            active,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_delete_of_a_reused_id_does_not_remove_the_first_authors_post() {
        use crate::sealed::{Envelope, KIND_DELETE, KIND_POST};
        let env = |kind, msg_id, target, target_author| {
            Envelope { ts_ms: 1, room: 1, kind, msg_id, target, target_author, sender_seq: 1, key_id: [1; 16], mentions: Vec::new(), everyone: false, file_hint: None, sealed: vec![0; 16], signature: vec![0; 64] }.encode()
        };
        let id = [7; 16];
        let mut c = RoomChanges::default();
        // Victim 1 posts; 2 reposts the id (after a restart the host no longer knows it), then deletes "their" post.
        c.note(1, 1, &env(KIND_POST, id, [0; 16], 0), |_| None);
        c.note(2, 2, &env(KIND_POST, id, [0; 16], 0), |_| None);
        c.note(3, 2, &env(KIND_DELETE, [9; 16], id, 2), |_| None);
        assert!(c.deleted.contains(&(2, id)));
        assert!(!c.deleted.contains(&(1, id)), "the victim's post was deleted from history");
    }

    fn key_msg(room: u32, kind: u8, n: u8, copies: usize) -> crate::room_keys::RoomKeyMsg {
        let header = crate::room_keys::RoomKeyHeader { room, key_id: [n; 16], kind, parent: [0; 16], created: n as u64, reason: 1, recipients_count: 0, recipients_hash: [0; 32], link: Vec::new() };
        crate::room_keys::RoomKeyMsg { header, signature: vec![0; 64], copies: (0..copies as u32).map(|m| (m + 1, vec![7; 90])).collect() }
    }

    /// One reader's key messages push out only their own, in their room; the
    /// chain keeps others' generations; what is kept survives a restart by
    /// appending.
    #[test]
    fn one_reader_cannot_push_others_out_of_the_mailbox_or_the_chain() {
        use crate::room_keys::{KIND_COPY, KIND_GENERATION};
        let mut mb = Mailbox::default();
        mb.add(2, key_msg(1, KIND_GENERATION, 1, 3));
        for n in 0..200u8 {
            mb.add(9, key_msg(1, KIND_COPY, n, 1));
            mb.add(9, key_msg(1, KIND_GENERATION, 100u8.wrapping_add(n), 0));
        }
        assert_eq!(mb.items.iter().filter(|(_, g, _)| *g == 9).count(), MAIL_PER_GIVER_ROOM);
        assert!(mb.items.iter().any(|(_, g, _)| *g == 2), "an honest key was pushed out");
        assert!(mb.chain_of(1).iter().any(|h| h.key_id == [1; 16]), "an honest generation was pushed out of the chain");
        assert!(mb.chain.get(&1).unwrap().iter().filter(|(g, _)| *g == 9).count() <= CHAIN_PER_GIVER);
        let path = std::env::temp_dir().join(format!("fs-mailbox-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        mb.save(&path).unwrap();
        mb.add(3, key_msg(2, KIND_GENERATION, 5, 2));
        mb.save(&path).unwrap();
        let back = Mailbox::load(&path);
        assert_eq!(back.items.len(), mb.items.len());
        assert!(back.items.iter().any(|(_, g, m)| *g == 3 && m.header.room == 2), "the appended key was lost");
        let _ = std::fs::remove_file(path);
    }

    /// A save torn by a crash does not cost the keys given after the restart.
    #[test]
    fn keys_given_after_a_torn_save_read_back() {
        use crate::room_keys::KIND_GENERATION;
        let path = std::env::temp_dir().join(format!("fs-mailbox-torn-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut mb = Mailbox::default();
        mb.add(2, key_msg(1, KIND_GENERATION, 1, 2));
        mb.save(&path).unwrap();
        std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(&[1, 2, 3, 4, 5]).unwrap();
        let mut mb = Mailbox::load(&path);
        assert_eq!(mb.items.len(), 1);
        mb.add(3, key_msg(2, KIND_GENERATION, 2, 2));
        mb.save(&path).unwrap();
        let back = Mailbox::load(&path);
        assert!(back.items.iter().any(|(_, g, _)| *g == 3), "the key given after the restart was lost");
        assert_eq!(back.items.len(), 2);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn the_mailbox_is_bounded_in_bytes() {
        let mut mb = Mailbox::default();
        for g in 0..500u32 {
            mb.add(g, key_msg(g, crate::room_keys::KIND_COPY, 1, 1024));
        }
        assert!(mb.bytes <= MAIL_BYTES, "{} bytes kept", mb.bytes);
    }

    /// A hub for this home network only hands out no IPv6 or public address, even
    /// where the machine has a global IPv6 address.
    #[test]
    fn a_home_only_hub_advertises_no_ipv6_or_public_route() {
        let v6: SocketAddr = "[2001:470:1::5]:7420".parse().unwrap();
        let public: SocketAddr = "203.0.113.7:7420".parse().unwrap();
        assert_eq!(routes_for("192.168.1.5:7420", Some(v6), Some(public), &[], false), "192.168.1.5:7420");
        assert_eq!(
            routes_for("192.168.1.5:7420", Some(v6), Some(public), &["relay://r:7430".into()], true),
            "192.168.1.5:7420,[2001:470:1::5]:7420,203.0.113.7:7420,relay://r:7430"
        );
        let w = ReachWanted::default();
        w.set(&HostSettings::default());
        assert!(!w.router.load(Ordering::SeqCst) && !w.internet.load(Ordering::SeqCst), "the defaults open nothing");
        w.set(&HostSettings { relay_here: true, ..HostSettings::default() });
        assert!(!w.router.load(Ordering::SeqCst) && w.internet.load(Ordering::SeqCst));
    }

    /// An idle host with no relay and no IPv6 waits for connections; it does not spin a core
    /// on channels nobody sends on.
    #[test]
    fn an_idle_accept_loop_waits_rather_than_spins() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let (_, mut injected) = crossbeam_channel::bounded::<TcpStream>(1);
        let (_, mut relayed) = crossbeam_channel::bounded::<crate::relay::Relayed>(1);
        let (_wake, woken) = crossbeam_channel::bounded::<()>(0);
        let start = Instant::now();
        let mut tries = 0;
        while start.elapsed() < Duration::from_millis(600) {
            assert!(matches!(next_connection(&listener, &mut injected, &mut relayed, &woken), Err(true)));
            tries += 1;
        }
        // Two that find a channel ended (each set aside then), then a wait each quarter second.
        assert!(tries <= 6, "{tries} tries in 600 ms");
    }

    #[test]
    fn deleted_room_ids_are_reserved_across_host_restarts() {
        let path = std::env::temp_dir().join(format!(
            "fs-node-id-{}-{}.txt",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let node = NodeKind::Combined;
        let create = RoomOp::Create { name: "Project".into(), kind: RoomKind::Text, max_users: 0 };
        let mut settings = HostSettings::for_node(node);
        let old_id = rooms::apply_op(&mut settings.rooms, node, &create).unwrap();
        let mut reservations = RoomIdReservations::open(path.clone()).unwrap();
        let deleted_id = rooms::apply_op_after(&mut settings.rooms, node, &RoomOp::Delete { id: old_id }, reservations.last).unwrap();
        reservations.reserve_through(deleted_id).unwrap();

        let restarted = RoomIdReservations::open(path.clone()).unwrap();
        assert_eq!(restarted.last, old_id);
        assert_eq!(rooms::apply_op_after(&mut settings.rooms, node, &create, restarted.last).unwrap(), old_id + 1);

        atomic_write(&path, b"incomplete").unwrap();
        assert!(RoomIdReservations::open(path.clone()).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn load_admitted_rejects_a_short_checksummed_body() {
        let mut body = Vec::new();
        body.extend_from_slice(&ADMITTED_MAGIC);
        body.extend_from_slice(&1u32.to_be_bytes());
        let crc = crc32(&body);
        body.extend_from_slice(&crc.to_be_bytes());
        let path = std::env::temp_dir().join(format!(
            "fs-admitted-{}-{}.bin",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        atomic_write(&path, &body).unwrap();
        assert!(load_admitted(&path).is_err());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn voice_seats_keep_each_rooms_leaves_in_step() {
        let mut s = VoiceSeats::default();
        let room = |s: &VoiceSeats, r: u32| {
            let mut v = s.members(r).to_vec();
            v.sort_unstable();
            v
        };
        assert_eq!(s.insert(1, 10), None);
        s.insert(2, 10);
        s.insert(3, 20);
        assert_eq!(s.insert(1, 10), Some(10), "a seat taken again is not doubled");
        assert_eq!(room(&s, 10), vec![1, 2]);
        assert_eq!(s.insert(2, 20), Some(10), "a move leaves the old room");
        assert_eq!((room(&s, 10), room(&s, 20)), (vec![1], vec![2, 3]));
        assert_eq!(s.remove(&1), Some(10));
        assert_eq!(s.remove(&1), None);
        assert!(s.members(10).is_empty());
        s.retain(|leaf, _| *leaf != 3);
        assert_eq!(room(&s, 20), vec![2]);
        assert_eq!(s.get(&2), Some(&20), "reads go through to the seats");
    }

    #[test]
    fn unauth_deadline_is_fifteen_seconds() {
        let t0 = Instant::now();
        assert!(!unauth_expired(t0, t0, false));
        assert!(!unauth_expired(t0, t0 + Duration::from_secs(14), false));
        assert!(unauth_expired(t0, t0 + UNAUTH_DEADLINE, false));
        assert!(!unauth_expired(t0, t0 + Duration::from_secs(60), true));
    }

    #[test]
    fn voice_at_the_best_quality_passes_and_a_flood_is_cut_off() {
        let mut b = voice_budget();
        // Two seconds of 96 kbit/s Opus at 50 frames a second, sent at once, with room to spare.
        assert!((0..100).all(|_| b.allow(400)));
        let mut flood = voice_budget();
        let through = (0..1000).filter(|_| flood.allow(crate::voice::MAX_VOICE_PAYLOAD)).count();
        assert!(through < 100, "{through} full frames went through at once");
    }

    #[test]
    fn history_past_the_retention_is_not_served() {
        let now = 100 * 86_400;
        assert!(past_retention(now - 31 * 86_400, 30, now));
        assert!(!past_retention(now - 29 * 86_400, 30, now));
        assert!(!past_retention(1, 0, now), "0 days keeps everything");
        assert!(!past_retention(0, 30, now), "undated records stay");
    }

    #[test]
    fn one_member_cannot_push_out_everyone_elses_transfer_routes() {
        let id = |o: u32, n: u32| {
            let mut b = [0u8; 16];
            b[..4].copy_from_slice(&o.to_be_bytes());
            b[4..8].copy_from_slice(&n.to_be_bytes());
            TransferId(b)
        };
        let (mut order, mut routes) = (std::collections::VecDeque::new(), XferRoutes::new());
        assert!(remember_route(&mut order, &mut routes, id(1, 0), 1, Some(1)));
        for n in 0..MAX_XFER_ROUTES as u32 {
            assert!(remember_route(&mut order, &mut routes, id(2, n), 2, Some(1)));
        }
        assert!(routes.contains_key(&id(1, 0)), "the other member's route stays");
        assert_eq!(routes.values().filter(|(o, _)| *o == 2).count(), MAX_XFER_ROUTES_PER_OWNER);
        assert!(routes.contains_key(&id(2, MAX_XFER_ROUTES as u32 - 1)) && !routes.contains_key(&id(2, 0)), "their own oldest went");
        assert!(!remember_route(&mut order, &mut routes, id(1, 0), 2, None), "not theirs to re-offer");
        assert_eq!(order.len(), routes.len());
    }
}

#[cfg(test)]
mod admission_tests {
    use super::*;
    use std::io::Read;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    fn v4(a: u8, b: u8) -> Source {
        Source::of(Some(IpAddr::V4(Ipv4Addr::new(203, 0, a, b))))
    }

    fn relayed(b: u8) -> Source {
        Source::relayed(Some(IpAddr::V4(Ipv4Addr::new(192, 0, 2, b))))
    }

    #[test]
    fn one_address_gets_only_its_share_of_half_open_connections() {
        let p = Arc::new(Pending::default());
        let a = v4(113, 7);
        let held: Vec<_> = (0..MAX_UNAUTH_PER_ADDRESS).map(|_| p.admit(a, None).expect("within allowance")).collect();
        assert!(p.admit(a, None).is_none(), "an address went past its allowance");
        assert!(held.iter().all(|s| !s.taken()), "an address pushed out its own connections");
        // Another address is still welcome.
        assert!(p.admit(v4(113, 8), None).is_some());
        drop(held);
        assert!(p.admit(a, None).is_some(), "the allowance came back when the connections went");
    }

    #[test]
    fn a_whole_ipv6_slash_64_counts_as_one_address() {
        let p = Arc::new(Pending::default());
        let base = 0x2001_0db8_0001_0002_u128 << 64;
        let held: Vec<_> = (0..MAX_UNAUTH_PER_ADDRESS as u128)
            .map(|i| p.admit(Source::of(Some(IpAddr::V6(Ipv6Addr::from(base | (i + 1))))), None).unwrap())
            .collect();
        let other_in_same_64 = Source::of(Some(IpAddr::V6(Ipv6Addr::from(base | 0xdead))));
        assert!(p.admit(other_in_same_64, None).is_none());
        drop(held);
        // A /48 holds 65,536 /64s: together they get only a little more than one.
        let p = Arc::new(Pending::default());
        let in_48 = |n: u128| Source::of(Some(IpAddr::V6(Ipv6Addr::from(base | (n << 64) | 1))));
        let got: Vec<_> = (0..1000u128).filter_map(|n| p.admit(in_48(n), None)).collect();
        assert!(got.len() <= MAX_UNAUTH_PER_V6_48, "{} half-open connections from one /48", got.len());
        assert!(p.admit(v4(1, 1), None).is_some(), "an address outside it is still welcome");
    }

    #[test]
    fn one_address_cannot_open_connections_faster_than_its_rate() {
        let p = Arc::new(Pending::default());
        let a = v4(120, 1);
        // Opened and closed at once, over and over, to push others out.
        let quick = (0..100).filter(|_| p.admit(a, None).is_some()).count();
        assert!(quick <= NEW_CONNS_BURST as usize, "{quick} new connections at once");
        std::thread::sleep(Duration::from_millis(600));
        assert!(p.admit(a, None).is_some(), "the rate came back");
        assert!((0..100).all(|_| p.admit(Source::Loopback, None).is_some()), "this machine is not limited");
    }

    #[test]
    fn a_flood_from_several_addresses_cannot_keep_a_newcomer_out() {
        let p = Arc::new(Pending::default());
        // Three addresses fill every place.
        let flood: Vec<Vec<_>> = (1..=3u8)
            .map(|b| (0..MAX_UNAUTH_PER_ADDRESS).map(|_| p.admit(v4(113, b), None).unwrap()).collect())
            .collect();
        assert_eq!(p.total(), MAX_UNAUTH_CONNS);
        let newcomer = p.admit(v4(9, 9), None).expect("a newcomer was turned away by a flood");
        assert_eq!(p.total(), MAX_UNAUTH_CONNS, "making node went past the limit");
        // The place came from the oldest connection of an address holding the most.
        assert!(flood[0][0].taken(), "the oldest flood connection was not the one closed");
        assert_eq!(flood.iter().flatten().filter(|s| s.taken()).count(), 1);
        assert!(!newcomer.taken());
    }

    #[test]
    fn under_a_flood_from_many_addresses_only_the_oldest_gives_way() {
        let p = Arc::new(Pending::default());
        // Every place held by a different address, one each.
        let held: Vec<_> = (0..MAX_UNAUTH_CONNS as u8).map(|b| p.admit(v4(50, b), None).unwrap()).collect();
        // Someone new still gets in, in place of the oldest.
        let newcomer = p.admit(v4(51, 1), None).expect("a newcomer was kept out by a many-address flood");
        assert!(held[0].taken());
        assert_eq!(held.iter().filter(|s| s.taken()).count(), 1);
        // But an address that already holds a place cannot take an equal's
        // place to get a second one.
        assert!(p.admit(v4(51, 1), None).is_none());
        assert!(p.admit(v4(50, 5), None).is_none());
        assert_eq!(held.iter().filter(|s| s.taken()).count(), 1);
        assert!(!newcomer.taken());
    }

    #[test]
    fn a_relayed_flood_makes_room_inside_the_relays_share_only() {
        let p = Arc::new(Pending::default());
        let direct: Vec<_> = (0..4u8).map(|b| p.admit(v4(60, b), None).unwrap()).collect();
        let flood: Vec<_> = (1..=4u8)
            .flat_map(|b| (0..MAX_UNAUTH_PER_RELAYED_ADDRESS).map(move |_| b))
            .map(|b| p.admit(relayed(b), None).unwrap())
            .collect();
        assert_eq!(flood.len(), MAX_UNAUTH_VIA_RELAY);
        let member = p.admit(relayed(200), None).expect("a relayed member was kept out");
        assert!(flood[0].taken(), "node was not made from the relayed flood");
        assert!(direct.iter().all(|s| !s.taken()), "a relayed arrival pushed out a direct one");
        assert!(!member.taken());
        // An address behind the relay at its own share is still refused.
        assert!(p.admit(relayed(2), None).is_none());
    }

    #[test]
    fn making_room_closes_the_connection_it_takes_the_place_from() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let p = Arc::new(Pending::default());
        let mut clients = Vec::new();
        let mut slots = Vec::new();
        for b in 1..=3u8 {
            for _ in 0..MAX_UNAUTH_PER_ADDRESS {
                let c = TcpStream::connect(addr).unwrap();
                let (server, _) = listener.accept().unwrap();
                // Pretend these came from the internet, three addresses.
                slots.push(p.admit(v4(70, b), Some(server)).unwrap());
                clients.push(c);
            }
        }
        let _newcomer = p.admit(v4(71, 1), None).unwrap();
        let mut first = clients.remove(0);
        first.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut b = [0u8; 8];
        assert!(matches!(first.read(&mut b), Ok(0)), "the connection whose place was taken stayed open");
        // The others were left alone.
        let second = &mut clients[0];
        second.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        assert!(second.read(&mut b).is_err(), "a connection that kept its place was closed");
    }

    #[test]
    fn a_connection_the_host_is_answering_keeps_its_place() {
        let p = Arc::new(Pending::default());
        let flood: Vec<Vec<_>> = (1..=3u8)
            .map(|b| (0..MAX_UNAUTH_PER_ADDRESS).map(|_| p.admit(v4(90, b), None).unwrap()).collect())
            .collect();
        // The host is acting on the oldest one's join.
        assert!(flood[0][0].busy());
        let _newcomer = p.admit(v4(91, 1), None).unwrap();
        assert!(!flood[0][0].taken(), "a connection was closed while the host answered it");
        assert!(flood[0][1].taken(), "node was not made from the next oldest");
        // Once answered (and refused), it is fair game again.
        flood[0][0].done();
        // The other two addresses hold more, so they give way first; then
        // all three are level and the oldest of all goes.
        let _more: Vec<_> = (2..=4u8).map(|b| p.admit(v4(91, b), None).unwrap()).collect();
        assert!(flood[1][0].taken() && flood[2][0].taken());
        assert!(flood[0][0].taken(), "a refused request kept its place safe");
        // A place already taken is not acted on.
        assert!(!flood[0][1].busy());
    }

    #[test]
    fn this_machine_is_never_limited_or_pushed_out() {
        let p = Arc::new(Pending::default());
        let local: Vec<_> = (0..100).map(|_| p.admit(Source::Loopback, None).unwrap()).collect();
        let _flood: Vec<_> = (0..=255u8)
            .flat_map(|b| (0..MAX_UNAUTH_PER_ADDRESS).map(move |_| b))
            .filter_map(|b| p.admit(v4(80, b), None))
            .collect();
        assert!(local.iter().all(|s| !s.taken()));
        assert_eq!(p.total(), MAX_UNAUTH_CONNS);
    }
}
