//! A relay that lets anyone reach a host, wherever both of them are.
//!
//! A host behind a router it cannot open, a carrier NAT, a mobile network or
//! an office firewall can still make connections out. So can its members. A
//! relay is a small program anyone can run on any reachable machine
//! (`freespeak relay`): the host keeps one connection to it, and when a
//! member asks for that host, the relay asks the host for a second
//! connection and joins the member's connection to it, byte for byte.
//!
//! The relay does not need to be trusted. What crosses it is the host's
//! signed greeting and then the encrypted channel, with the group's own
//! end-to-end encryption inside that: it cannot read anything, and it cannot
//! pose as the host, because a member checks the greeting's signature
//! against the key in its invite. A host proves its key to the relay by
//! signing a fresh challenge together with its slot and the relay address it
//! dialled, so nobody else can take its place there, and a relay the host
//! uses cannot pass the proof on to register the host somewhere else.
//!
//! A relay someone runs for others (`freespeak relay`) carries only the hosts
//! it is told to (`--allow`), unless it is run `--open` for any host; and each
//! joined member's traffic is held to a rate, so it is no free tunnel.
//!
//! One host can run many hubs, all with the same key, through one relay:
//! each registers its own slot, named by a hash of the key and a value the
//! hub picks (its space id), and its routes say which slot
//! (`relay://host:port/<slot>`). A member asks for that slot; the greeting
//! it gets must still be signed by the key in its invite.
//!
//! The desktop app runs its own relay for the hubs it hosts ([`LocalRelay`]):
//! one port for all of them, which the router is asked to forward. That relay
//! takes registrations only from this machine and only for this app's key,
//! so it never carries anyone else's hubs.
//!
//! Lines are short text; every read is capped and time-limited.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;

use crate::error::{Error, Result};

/// The relay's usual port.
pub const DEFAULT_PORT: u16 = 7430;
/// How a relay route is written in an invite: `relay://host:port`.
pub const SCHEME: &str = "relay://";
const SIGN_CONTEXT: &[u8] = b"freespeak-relay-v2";
const MAX_LINE: usize = 512;
/// Hosts one relay keeps at once.
const MAX_HOSTS: usize = 4096;
/// Members joined to one host through one relay at once.
const MAX_SESSIONS_PER_HOST: usize = 128;
/// How long the host has to answer a member's request.
const ACCEPT_WAIT: Duration = Duration::from_secs(10);
/// A joined pair with no traffic either way for this long is closed. The
/// host and members send keepalives far more often.
const IDLE: Duration = Duration::from_secs(300);
/// Connections one relay holds at once, of every kind. Each one costs a
/// thread (two once joined) and up to four file handles, so this is what
/// keeps a flood from taking the machine down. Lower where the system allows
/// fewer open files ([`max_connections`]).
const MAX_CONNECTIONS: usize = 4096;
/// File handles one connection can hold: its socket, the reader's copy, and
/// the copies a join or a host's registration keeps.
const FDS_PER_CONNECTION: u64 = 4;
/// Connections from one IPv6 /48 at once: one subscriber can hold a /48, so
/// counting by /64 alone lets one subscriber take every connection.
const MAX_CONNECTIONS_PER_NETWORK: usize = 1024;
const _: () = assert!(MAX_CONNECTIONS_PER_NETWORK < MAX_CONNECTIONS);
/// Bytes a second one joined member's traffic may take each way through a
/// relay run for others (more than voice, video and files need, much less
/// than a link), with a burst of [`RATE_BURST`].
const RATE_BYTES_PER_SEC: u64 = 8 * 1024 * 1024;
const RATE_BURST: u64 = 2 * 1024 * 1024;
/// Connections from one address that have not yet said who they are. Many
/// people can share one address (carrier NAT, an office), so this only
/// counts connections still in their opening lines, which take a moment.
const MAX_HANDSHAKES_PER_ADDRESS: usize = 16;
/// A connection's opening lines must all arrive within this, however slowly
/// the bytes trickle in.
#[cfg(not(test))]
const HANDSHAKE_DEADLINE: Duration = Duration::from_secs(10);
#[cfg(test)]
const HANDSHAKE_DEADLINE: Duration = Duration::from_secs(2);
/// `ACCEPT` connections a host has open at once for members the relay
/// announced.
const MAX_HOST_ACCEPTS: usize = 32;
/// Members from one address (an IPv4 address or an IPv6 /64) joined to one
/// host, or waiting for it, at once. Several people behind one shared
/// address can still come in together; one machine cannot take every place.
const MAX_SESSIONS_PER_ADDRESS: usize = 32;
const _: () = assert!(MAX_SESSIONS_PER_ADDRESS < MAX_SESSIONS_PER_HOST);
/// Connections of any kind one address (an IPv4 address or an IPv6 /64)
/// holds at once, so one machine cannot take every connection the relay
/// allows. Generous, for many people behind one shared address.
const MAX_CONNECTIONS_PER_ADDRESS: usize = 256;
const _: () = assert!(MAX_CONNECTIONS_PER_ADDRESS < MAX_CONNECTIONS);
/// Hosts registered from one address, so one machine with many throwaway
/// keys cannot take every host place.
const MAX_HOSTS_PER_ADDRESS: usize = 8;
/// The relay's I/O workers copy into heap buffers and can use a smaller stack.
const THREAD_STACK: usize = 256 * 1024;
/// Incoming connections can verify an Ed25519 host proof. The verification path needs a
/// larger stack, particularly without optimization.
const CONNECTION_STACK: usize = 1024 * 1024;

/// Starts a relay thread, or says it could not (out of threads or memory) instead of
/// panicking the thread that asked.
fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> bool {
    spawn_with_stack(name, THREAD_STACK, f)
}

fn spawn_with_stack(name: &str, stack: usize, f: impl FnOnce() + Send + 'static) -> bool {
    std::thread::Builder::new().name(name.into()).stack_size(stack).spawn(f).is_ok()
}

/// Counts one joined member at a host for as long as it lives, however the join ends.
struct Joined(Arc<AtomicUsize>);

impl Joined {
    fn new(sessions: Arc<AtomicUsize>) -> Joined {
        sessions.fetch_add(1, Ordering::SeqCst);
        Joined(sessions)
    }
}

impl Drop for Joined {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The address a limit counts by: an IPv4 address as it is (an IPv4 address
/// written as IPv6 counts as that IPv4 address), and an IPv6 address by its
/// /64, which one subscriber usually holds whole.
pub fn address_group(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(a) => match a.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => {
                let mut o = a.octets();
                o[8..].fill(0);
                IpAddr::V6(o.into())
            }
        },
    }
}

/// The name a host is asked for by: the first 16 bytes of SHA-256 of its
/// public key, in hex. Members work it out from the key in their invite.
pub fn host_id(host_public_key: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(host_public_key)[..16].iter().map(|b| format!("{b:02x}")).collect()
}

/// The slot a hub registers under: [`host_id`] when it names no `salt`,
/// otherwise a hash of its key and the salt, so hubs with one key differ.
pub fn slot_id(host_public_key: &[u8], salt: Option<&[u8]>) -> String {
    use sha2::{Digest, Sha256};
    match salt {
        None => host_id(host_public_key),
        Some(s) => Sha256::new().chain_update(b"freespeak-relay-slot-v1").chain_update(host_public_key).chain_update(s).finalize()[..16]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    }
}

/// A relay route as an invite writes it, after [`SCHEME`]: the relay's address
/// and, when given, the slot to ask for (`host:port/<slot>`).
pub fn split_route(route: &str) -> (&str, Option<&str>) {
    match route.rsplit_once('/') {
        Some((addr, slot)) if slot.len() == 32 && slot.bytes().all(|c| c.is_ascii_hexdigit()) => (addr, Some(slot)),
        _ => (route, None),
    }
}

/// Who may register at a relay, and what is registered there now.
pub struct Access {
    /// `None`: any host (`--open`). Otherwise only these hosts, each by its
    /// public key or its fingerprint in lowercase hex.
    only: Option<Mutex<HashSet<String>>>,
    /// Registrations only from this machine: the app's own relay.
    local_only: bool,
    /// Addresses hosts may have dialled this relay at, besides the one each
    /// connection arrives on (a port forwarded to it, a container's).
    public: Mutex<Vec<SocketAddr>>,
    /// Each registered slot's joined members.
    slots: Mutex<HashMap<String, Arc<AtomicUsize>>>,
}

impl Access {
    fn new(only: Option<HashSet<String>>, local_only: bool) -> Arc<Access> {
        Arc::new(Access { only: only.map(Mutex::new), local_only, public: Mutex::default(), slots: Mutex::default() })
    }

    /// Any host may register (`freespeak relay --open`): anyone can use it.
    pub fn any() -> Arc<Access> {
        Access::new(None, false)
    }

    /// Only these hosts, from anywhere (`freespeak relay --allow`), each by
    /// its key or fingerprint as [`parse_keys`] reads them.
    pub fn listed(keys: &[String]) -> Arc<Access> {
        Access::new(Some(keys.iter().cloned().collect()), false)
    }

    /// Only the keys [`Access::allow`] names, from this machine: the app's own relay.
    pub fn local() -> Arc<Access> {
        Access::new(Some(HashSet::new()), true)
    }

    pub fn allow(&self, host_public_key: &[u8]) {
        if let Some(only) = &self.only {
            only.lock().unwrap_or_else(|p| p.into_inner()).insert(hex(host_public_key));
        }
    }

    /// Whether any host may register here.
    pub fn is_open(&self) -> bool {
        self.only.is_none()
    }

    /// How many hosts are listed.
    pub fn listed_count(&self) -> usize {
        self.only.as_ref().map_or(0, |o| o.lock().unwrap_or_else(|p| p.into_inner()).len())
    }

    /// The addresses hosts reach this relay at when that is not the address a
    /// connection arrives on (`--public`).
    pub fn answer_at(&self, addrs: Vec<SocketAddr>) {
        *self.public.lock().unwrap_or_else(|p| p.into_inner()) = addrs.into_iter().map(canonical).collect();
    }

    /// The slots registered now and how many members each has joined.
    pub fn slots(&self) -> Vec<(String, usize)> {
        let mut v: Vec<(String, usize)> =
            self.slots.lock().unwrap_or_else(|p| p.into_inner()).iter().map(|(k, n)| (k.clone(), n.load(Ordering::SeqCst))).collect();
        v.sort();
        v
    }

    fn admits(&self, from: IpAddr, host_public_key: &[u8]) -> bool {
        if self.local_only && !from.is_loopback() {
            return false;
        }
        match &self.only {
            None => true,
            Some(only) => {
                let only = only.lock().unwrap_or_else(|p| p.into_inner());
                only.contains(&hex(host_public_key))
                    || crate::identity::fingerprint_bytes(host_public_key).is_ok_and(|fp| only.contains(&hex(&fp)))
            }
        }
    }
}

/// Host keys or fingerprints, as an operator writes them: hex, separated by
/// commas or lines, with spaces, colons or dashes inside one ignored and `#`
/// starting a comment. Each must be 32 bytes.
pub fn parse_keys(text: &str) -> std::result::Result<Vec<String>, String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("");
        for entry in line.split(',').map(str::trim).filter(|e| !e.is_empty()) {
            let h: String = entry.chars().filter(|c| !matches!(c, ' ' | ':' | '-' | '\t')).collect::<String>().to_ascii_lowercase();
            if h.len() != 64 || !h.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err(format!("not a host fingerprint or key (64 hex digits): {}", crate::names::printable(entry)));
            }
            out.push(h);
        }
    }
    Ok(out)
}

/// An address as one family writes it: an IPv4 address written as IPv6 is IPv4.
fn canonical(a: SocketAddr) -> SocketAddr {
    SocketAddr::new(a.ip().to_canonical(), a.port())
}

/// What a host signs to register: the relay's challenge, the slot's salt, and
/// the relay address the host dialled. A relay passing the challenge on from
/// another cannot use the answer there: it names the address of the one in the
/// middle.
fn registration_proof(challenge: &[u8], salt: Option<&[u8]>, relay: SocketAddr) -> Vec<u8> {
    let mut signed = SIGN_CONTEXT.to_vec();
    signed.extend_from_slice(challenge);
    let salt = salt.unwrap_or_default();
    signed.push(u8::try_from(salt.len()).unwrap_or(u8::MAX));
    signed.extend_from_slice(salt);
    signed.extend_from_slice(canonical(relay).to_string().as_bytes());
    signed
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

fn read_line<R: BufRead>(r: &mut R) -> Result<String> {
    let mut line = String::new();
    r.take(MAX_LINE as u64).read_line(&mut line)?;
    if !line.ends_with('\n') {
        return Err(Error::protocol("relay line too long or cut off"));
    }
    Ok(line.trim_end().to_string())
}

/// Read one line that must be complete by `deadline`. A per-read timeout
/// alone lets a peer send one byte just inside it, again and again, and hold
/// the connection for hours; here every read gets only the time that is left.
fn read_line_by(reader: &mut BufReader<TcpStream>, deadline: Instant) -> Result<String> {
    let mut line = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Error::Timeout);
        }
        // On the handle read from: on Windows a copy of a socket keeps its own timeout.
        reader.get_ref().set_read_timeout(Some(left))?;
        let buf = match reader.fill_buf() {
            Ok(b) => b,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                return Err(Error::Timeout)
            }
            Err(e) => return Err(e.into()),
        };
        if buf.is_empty() {
            return Err(Error::Closed);
        }
        let (used, done) = match buf.iter().position(|&b| b == b'\n') {
            Some(i) => (i + 1, true),
            None => (buf.len(), false),
        };
        line.extend_from_slice(&buf[..used]);
        reader.consume(used);
        if line.len() > MAX_LINE {
            return Err(Error::protocol("relay line too long"));
        }
        if done {
            return Ok(String::from_utf8_lossy(&line).trim_end().to_string());
        }
    }
}

/// Connections this relay takes at once: [`MAX_CONNECTIONS`], or fewer where
/// the system lets this program open fewer files than those would need.
fn max_connections() -> usize {
    match crate::netloop::raise_fd_limit() {
        Some(files) => usize::try_from(files / FDS_PER_CONNECTION).unwrap_or(MAX_CONNECTIONS).clamp(64, MAX_CONNECTIONS),
        None => MAX_CONNECTIONS,
    }
}

/// The IPv6 /48 an address is in, for [`MAX_CONNECTIONS_PER_NETWORK`]; `None`
/// for IPv4 (counted by address alone).
fn network_group(ip: IpAddr) -> Option<IpAddr> {
    match address_group(ip) {
        IpAddr::V6(a) => {
            let mut o = a.octets();
            o[6..].fill(0);
            Some(IpAddr::V6(o.into()))
        }
        IpAddr::V4(_) => None,
    }
}

/// Counts what a relay holds, so it can refuse before it spends a thread.
struct Limits {
    max: usize,
    total: AtomicUsize,
    handshakes: Mutex<HashMap<IpAddr, usize>>,
    /// Every open connection, by [`address_group`], and by IPv6 /48.
    open: Mutex<HashMap<IpAddr, usize>>,
    networks: Mutex<HashMap<IpAddr, usize>>,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max: max_connections(), total: AtomicUsize::new(0), handshakes: Mutex::default(), open: Mutex::default(), networks: Mutex::default() }
    }
}

/// One admitted connection. Dropping it gives the slot back.
struct Admitted {
    limits: Arc<Limits>,
    addr: IpAddr,
    network: Option<IpAddr>,
    handshaking: bool,
}

/// Takes one from a count, forgetting it at zero.
fn give_back(map: &Mutex<HashMap<IpAddr, usize>>, key: IpAddr) {
    let mut m = map.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(n) = m.get_mut(&key) {
        *n -= 1;
        if *n == 0 {
            m.remove(&key);
        }
    }
}

impl Limits {
    fn admit(self: &Arc<Self>, addr: IpAddr) -> Option<Admitted> {
        let network = network_group(addr);
        let addr = address_group(addr);
        if self.total.fetch_add(1, Ordering::SeqCst) >= self.max {
            self.total.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        let mut open = self.open.lock().unwrap_or_else(|p| p.into_inner());
        let mut hs = self.handshakes.lock().unwrap_or_else(|p| p.into_inner());
        let mut nets = self.networks.lock().unwrap_or_else(|p| p.into_inner());
        let mine = open.get(&addr).copied().unwrap_or(0);
        let n = hs.get(&addr).copied().unwrap_or(0);
        let net = network.map_or(0, |g| nets.get(&g).copied().unwrap_or(0));
        if n >= MAX_HANDSHAKES_PER_ADDRESS || mine >= MAX_CONNECTIONS_PER_ADDRESS || net >= MAX_CONNECTIONS_PER_NETWORK {
            drop((nets, hs, open));
            self.total.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        *hs.entry(addr).or_insert(0) += 1;
        *open.entry(addr).or_insert(0) += 1;
        if let Some(g) = network {
            *nets.entry(g).or_insert(0) += 1;
        }
        Some(Admitted { limits: self.clone(), addr, network, handshaking: true })
    }
}

impl Admitted {
    /// The opening lines are done: this connection stops counting against
    /// its address's handshake allowance (it still counts in the total).
    fn handshake_done(&mut self) {
        if !self.handshaking {
            return;
        }
        self.handshaking = false;
        give_back(&self.limits.handshakes, self.addr);
    }
}

impl Drop for Admitted {
    fn drop(&mut self) {
        self.handshake_done();
        give_back(&self.limits.open, self.addr);
        if let Some(g) = self.network {
            give_back(&self.limits.networks, g);
        }
        self.limits.total.fetch_sub(1, Ordering::SeqCst);
    }
}

fn send_line(s: &mut TcpStream, line: &str) -> Result<()> {
    s.write_all(format!("{line}\n").as_bytes())?;
    s.flush()?;
    Ok(())
}

// --------------------------------------------------------------- server

struct HostSlot {
    control: TcpStream,
    /// Every line to the host goes through this, never while the relay-wide
    /// lock is held: a host that stops reading then holds up only joins to
    /// itself, not every host on the relay.
    writer: Arc<Mutex<TcpStream>>,
    /// The address group it registered from.
    from: IpAddr,
    /// Members waiting for the host's second connection, by session id. The
    /// connection comes with its place in the relay's count, kept until the join ends.
    waiting: HashMap<String, Sender<(TcpStream, Admitted)>>,
    sessions: Arc<AtomicUsize>,
    /// Set when this registration ends on the app's own relay: the members it
    /// carried are let go with it.
    ended: Arc<AtomicBool>,
    /// Members waiting or joined, by [`address_group`].
    per_address: Arc<Mutex<HashMap<IpAddr, usize>>>,
}

/// One member's place at a host, counted against its address. Dropping it
/// gives the place back.
struct MemberPlace {
    per_address: Arc<Mutex<HashMap<IpAddr, usize>>>,
    addr: IpAddr,
}

impl MemberPlace {
    fn take(per_address: &Arc<Mutex<HashMap<IpAddr, usize>>>, addr: IpAddr) -> Option<MemberPlace> {
        let mut m = per_address.lock().unwrap_or_else(|p| p.into_inner());
        let n = m.entry(addr).or_insert(0);
        if *n >= MAX_SESSIONS_PER_ADDRESS {
            return None;
        }
        *n += 1;
        Some(MemberPlace { per_address: per_address.clone(), addr })
    }
}

impl Drop for MemberPlace {
    fn drop(&mut self) {
        let mut m = self.per_address.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(n) = m.get_mut(&self.addr) {
            *n -= 1;
            if *n == 0 {
                m.remove(&self.addr);
            }
        }
    }
}

type Hosts = Arc<Mutex<HashMap<String, HostSlot>>>;

/// Run a relay on `bind` until `stop` is set, for the hosts `access` lets in.
pub fn serve(bind: &str, access: Arc<Access>, stop: Arc<AtomicBool>) -> Result<()> {
    let listener = TcpListener::bind(bind)?;
    serve_on(listener, access, stop)
}

pub fn serve_on(listener: TcpListener, access: Arc<Access>, stop: Arc<AtomicBool>) -> Result<()> {
    serve_counted(listener, access, stop, Arc::new(Limits::default()))
}

fn serve_counted(listener: TcpListener, access: Arc<Access>, stop: Arc<AtomicBool>, limits: Arc<Limits>) -> Result<()> {
    // Accept blocks, so a connection is taken the moment it arrives (a join needs two:
    // the member's and the host's). A watcher wakes it when `stop` is set.
    listener.set_nonblocking(false)?;
    let mut wake_at = listener.local_addr()?;
    if wake_at.ip().is_unspecified() {
        wake_at.set_ip(match wake_at.ip() {
            IpAddr::V4(_) => IpAddr::from([127, 0, 0, 1]),
            IpAddr::V6(_) => IpAddr::from(std::net::Ipv6Addr::LOCALHOST),
        });
    }
    let done = Arc::new(AtomicBool::new(false));
    {
        let (stop, done) = (stop.clone(), done.clone());
        spawn("relay-stop", move || {
            while !stop.load(Ordering::SeqCst) && !done.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(200));
            }
            let _ = TcpStream::connect_timeout(&wake_at, Duration::from_secs(1));
        });
    }
    let hosts: Hosts = Arc::new(Mutex::new(HashMap::new()));
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, peer)) => {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                // Refused before a thread is spent: the socket just closes.
                let Some(slot) = limits.admit(peer.ip()) else {
                    drop(stream);
                    continue;
                };
                let _ = stream.set_nodelay(true);
                let (hosts, access, stop) = (hosts.clone(), access.clone(), stop.clone());
                // Out of threads: the connection (and its slot) is let go with the closure.
                let _ = spawn_with_stack("relay-conn", CONNECTION_STACK, move || {
                    let _ = handle(stream, hosts, &access, slot, &stop);
                });
            }
            // Too many open files and the like: wait a moment rather than spin.
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    done.store(true, Ordering::SeqCst);
    Ok(())
}

fn handle(mut stream: TcpStream, hosts: Hosts, access: &Access, mut slot: Admitted, stop: &Arc<AtomicBool>) -> Result<()> {
    let deadline = Instant::now() + HANDSHAKE_DEADLINE;
    let _ = stream.set_write_timeout(Some(HANDSHAKE_DEADLINE));
    let mut reader = BufReader::new(stream.try_clone()?);
    let first = read_line_by(&mut reader, deadline)?;
    let mut words = first.split(' ');
    match (words.next(), words.next(), words.next()) {
        (Some("HELLO-HOST"), None, None) => register_host(stream, reader, hosts, access, deadline, &mut slot),
        (Some("JOIN"), Some(id), None) => {
            slot.handshake_done();
            // The member's own place is `slot`, held here until the join ends.
            join(stream, reader, hosts, id, access, stop)
        }
        (Some("ACCEPT"), Some(id), Some(session)) => {
            slot.handshake_done();
            accept(stream, reader, hosts, id, session, slot)
        }
        _ => {
            let _ = send_line(&mut stream, "ERR unknown request");
            Ok(())
        }
    }
}

fn register_host(
    mut stream: TcpStream,
    mut reader: BufReader<TcpStream>,
    hosts: Hosts,
    access: &Access,
    deadline: Instant,
    slot: &mut Admitted,
) -> Result<()> {
    let challenge = crate::identity::random_bytes::<32>()?;
    send_line(&mut stream, &format!("CHALLENGE {}", hex(&challenge)))?;
    let answer = read_line_by(&mut reader, deadline)?;
    let mut w = answer.split(' ');
    // `HOST <key> <signature> [<salt>]`: a salt names one of several hubs with one key.
    let (Some("HOST"), Some(key), Some(sig), salt, None) = (w.next(), w.next(), w.next(), w.next(), w.next()) else {
        return send_line(&mut stream, "ERR expected HOST");
    };
    let salt = match salt.map(unhex) {
        None => None,
        Some(Some(s)) if s.len() <= 64 => Some(s),
        Some(_) => return send_line(&mut stream, "ERR bad salt"),
    };
    let (Some(key), Some(sig)) = (unhex(key), unhex(sig)) else {
        return send_line(&mut stream, "ERR bad hex");
    };
    // The address the host dialled must be this relay's: the one this connection
    // arrived on, or one the operator gave (`--public`).
    let mut at = access.public.lock().unwrap_or_else(|p| p.into_inner()).clone();
    at.push(canonical(stream.local_addr()?));
    if !at.iter().any(|a| crate::identity::verify_ed25519(&key, &registration_proof(&challenge, salt.as_deref(), *a), &sig).is_ok()) {
        return send_line(&mut stream, "ERR signature");
    }
    let peer = stream.peer_addr()?.ip();
    if !access.admits(peer, &key) {
        return send_line(&mut stream, "ERR not admitted");
    }
    let id = slot_id(&key, salt.as_deref());
    let from = address_group(peer);
    // The app's own relay takes only its own hubs, all from this machine: no share to hold.
    let per_address_cap = if access.local_only { MAX_HOSTS } else { MAX_HOSTS_PER_ADDRESS };
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let writer = Arc::new(Mutex::new(stream.try_clone()?));
    // Held until "OK" is out, so no member's "NEW" can reach the host first.
    let mut w = writer.lock().unwrap_or_else(|p| p.into_inner());
    let ended = Arc::new(AtomicBool::new(false));
    {
        let mut map = hosts.lock().map_err(|_| Error::protocol("relay lock"))?;
        let from_here = map.iter().filter(|(k, s)| **k != id && s.from == from).count();
        if !map.contains_key(&id) && (map.len() >= MAX_HOSTS || from_here >= per_address_cap) {
            return send_line(&mut stream, "ERR relay full");
        }
        // A host that connects again keeps its count of joined members, and of them per
        // address: those members are still joined, so the limits go on counting them.
        let (sessions, per_address) = match map.get(&id) {
            Some(old) => (old.sessions.clone(), old.per_address.clone()),
            None => (Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(HashMap::new()))),
        };
        // A host that connects again replaces its old connection.
        if let Some(old) = map.insert(
            id.clone(),
            HostSlot {
                control: stream.try_clone()?,
                writer: writer.clone(),
                from,
                waiting: HashMap::new(),
                sessions: sessions.clone(),
                ended: ended.clone(),
                per_address,
            },
        ) {
            let _ = old.control.shutdown(Shutdown::Both);
            if access.local_only {
                old.ended.store(true, Ordering::SeqCst);
            }
        }
        access.slots.lock().unwrap_or_else(|p| p.into_inner()).insert(id.clone(), sessions);
    }
    slot.handshake_done();
    send_line(&mut w, &format!("OK {id}"))?;
    drop(w);
    // The host sends a line now and then; when it stops, it is gone.
    reader.get_ref().set_read_timeout(Some(Duration::from_secs(90)))?;
    let mine = stream.try_clone()?;
    loop {
        match read_line(&mut reader) {
            Ok(l) if l == "PING" => {
                let mut w = writer.lock().unwrap_or_else(|p| p.into_inner());
                let _ = send_line(&mut w, "PONG");
            }
            _ => break,
        }
    }
    if let Ok(mut map) = hosts.lock() {
        // Only remove the slot if it is still this connection's.
        let same = map.get(&id).and_then(|s| s.control.peer_addr().ok()) == mine.peer_addr().ok();
        if same {
            map.remove(&id);
            access.slots.lock().unwrap_or_else(|p| p.into_inner()).remove(&id);
            // On the app's own relay a hub goes away only when it is taken off it (its
            // host turned Friends over the internet off, or it closed): its members go too.
            // A relay run for others keeps joined members through a host's dropped line.
            if access.local_only {
                ended.store(true, Ordering::SeqCst);
            }
        }
    }
    Ok(())
}

fn join(mut member: TcpStream, _reader: BufReader<TcpStream>, hosts: Hosts, id: &str, access: &Access, stop: &Arc<AtomicBool>) -> Result<()> {
    let session = hex(&crate::identity::random_bytes::<12>()?);
    // The host is told where the member came from, so it can hold each
    // address to its own share; to the host, every relayed connection
    // otherwise comes from the relay's one address.
    let from = member.peer_addr().map_err(Error::from)?.ip();
    let from = match from {
        IpAddr::V6(a) => a.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(from),
        v4 => v4,
    };
    let (tx, rx) = crossbeam_channel::bounded(1);
    let (sessions, _place, writer, control, ended) = {
        let mut map = hosts.lock().map_err(|_| Error::protocol("relay lock"))?;
        let Some(slot) = map.get_mut(id) else {
            drop(map);
            return send_line(&mut member, "ERR no such host here");
        };
        if slot.sessions.load(Ordering::SeqCst) >= MAX_SESSIONS_PER_HOST || slot.waiting.len() >= MAX_SESSIONS_PER_HOST {
            drop(map);
            return send_line(&mut member, "ERR host busy");
        }
        let Some(place) = MemberPlace::take(&slot.per_address, address_group(from)) else {
            drop(map);
            return send_line(&mut member, "ERR host busy");
        };
        slot.waiting.insert(session.clone(), tx);
        (slot.sessions.clone(), place, slot.writer.clone(), slot.control.try_clone().ok(), slot.ended.clone())
    };
    // Told outside the relay-wide lock (see `HostSlot::writer`).
    let told = send_line(&mut writer.lock().unwrap_or_else(|p| p.into_inner()), &format!("NEW {session} {from}"));
    if told.is_err() {
        // A host that cannot take a line is not reading: end it, so its
        // place goes and later joins fail at once instead of waiting.
        if let Some(c) = control {
            let _ = c.shutdown(Shutdown::Both);
        }
        if let Ok(mut map) = hosts.lock() {
            if let Some(slot) = map.get_mut(id) {
                slot.waiting.remove(&session);
            }
        }
        return send_line(&mut member, "ERR host unreachable");
    }
    let host_side = rx.recv_timeout(ACCEPT_WAIT);
    if let Ok(mut map) = hosts.lock() {
        if let Some(slot) = map.get_mut(id) {
            slot.waiting.remove(&session);
        }
    }
    // `_host_place` keeps the host's connection counted until the join ends.
    let Ok((host_side, _host_place)) = host_side else {
        return send_line(&mut member, "ERR host did not answer");
    };
    send_line(&mut member, "OK")?;
    // A side that stops reading cannot hold the other's writes for ever.
    let _ = member.set_write_timeout(Some(Duration::from_secs(60)));
    let _ = host_side.set_write_timeout(Some(Duration::from_secs(60)));
    let _joined = Joined::new(sessions);
    let stop = stop.clone();
    let quit = move || stop.load(Ordering::SeqCst) || ended.load(Ordering::SeqCst);
    // The app's own relay carries only this machine's hubs: no rate to hold them to.
    splice(member, host_side, quit, (!access.local_only).then_some(RATE_BYTES_PER_SEC));
    Ok(())
}

fn accept(mut stream: TcpStream, _reader: BufReader<TcpStream>, hosts: Hosts, id: &str, session: &str, place: Admitted) -> Result<()> {
    let tx = {
        let map = hosts.lock().map_err(|_| Error::protocol("relay lock"))?;
        map.get(id).and_then(|s| s.waiting.get(session).cloned())
    };
    match tx {
        // The session id was only ever sent to the registered host.
        Some(tx) => {
            send_line(&mut stream, "OK")?;
            stream.set_read_timeout(None)?;
            let _ = tx.send((stream, place));
            Ok(())
        }
        None => send_line(&mut stream, "ERR no such session"),
    }
}

/// How often a joined pair with nothing to pass looks at whether it should end.
const SPLICE_WAKE: Duration = Duration::from_secs(1);

/// Pass bytes both ways until either side closes, both go quiet, or `quit`
/// says to (the relay stops, or the host's registration ended). Each way is
/// held to `rate` bytes a second when given.
fn splice(a: TcpStream, b: TcpStream, quit: impl Fn() -> bool + Clone + Send + 'static, rate: Option<u64>) {
    // When either side last sent anything, in milliseconds since `start`: one atomic store
    // per chunk instead of a lock.
    let start = Instant::now();
    let last = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let pump = move |mut from: TcpStream, mut to: TcpStream, last: Arc<std::sync::atomic::AtomicU64>, quit: &dyn Fn() -> bool| {
        let _ = from.set_read_timeout(Some(SPLICE_WAKE));
        let mut buf = vec![0u8; 64 * 1024];
        let now = || u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        // A token bucket: `tokens` bytes may pass now, refilled at `rate`.
        let (mut tokens, mut filled) = (RATE_BURST as f64, Instant::now());
        loop {
            if quit() {
                break;
            }
            match from.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    last.store(now(), Ordering::Relaxed);
                    if let Some(rate) = rate {
                        let rate = rate as f64;
                        tokens = (tokens + filled.elapsed().as_secs_f64() * rate).min(RATE_BURST as f64) - n as f64;
                        filled = Instant::now();
                        if tokens < 0.0 {
                            std::thread::sleep(Duration::from_secs_f64(-tokens / rate));
                        }
                    }
                    if to.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                    let quiet = now().saturating_sub(last.load(Ordering::Relaxed));
                    if quiet > IDLE.as_millis() as u64 {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = from.shutdown(Shutdown::Both);
        let _ = to.shutdown(Shutdown::Both);
    };
    let (Ok(a2), Ok(b2)) = (a.try_clone(), b.try_clone()) else { return };
    let (l2, (done_tx, done_rx)) = (last.clone(), crossbeam_channel::bounded::<()>(1));
    let q2 = quit.clone();
    if !spawn("relay-pump", move || {
        pump(a2, b2, l2, &q2);
        let _ = done_tx.send(());
    }) {
        // No thread for the other direction: close both rather than pass bytes one way.
        let _ = a.shutdown(Shutdown::Both);
        let _ = b.shutdown(Shutdown::Both);
        return;
    }
    pump(b, a, last, &quit);
    let _ = done_rx.recv();
}

// ------------------------------------------------------ the app's own relay

/// The relay the desktop app runs for the hubs it hosts: one port for all of
/// them. It admits only `host_public_key` (the key every hub of this app
/// signs with), and only from this machine. Dropping it stops it and takes
/// back the router's forwarding.
pub struct LocalRelay {
    stop: Arc<AtomicBool>,
    access: Arc<Access>,
    port: u16,
    router: Arc<Mutex<crate::portmap::Reach>>,
    public: Option<String>,
    /// Ends once the router has been asked to take the forwarding back.
    forward_gone: Option<crossbeam_channel::Receiver<()>>,
}

impl LocalRelay {
    /// Listens on every IPv4 address at `port` (0: any free one). `map_port` asks
    /// the router to forward it; `public` is an address set by hand (a port
    /// forwarded on the router), given out as well.
    pub fn start(port: u16, map_port: bool, public: Option<String>, host_public_key: &[u8]) -> Result<LocalRelay> {
        let access = Access::local();
        access.allow(host_public_key);
        let listener = TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, port))?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let router = Arc::new(Mutex::new(crate::portmap::Reach::Unknown));
        let (a, s) = (access.clone(), stop.clone());
        if !spawn("relay-serve", move || {
            let _ = serve_on(listener, a, s);
        }) {
            return Err(Error::protocol("could not start the relay"));
        }
        let mut forward_gone = None;
        if map_port {
            let (s, r) = (stop.clone(), router.clone());
            let (done, gone) = crossbeam_channel::bounded::<()>(0);
            if std::thread::Builder::new()
                .name("relay-router".into())
                .spawn(move || {
                    keep_forwarded(port, &r, &s);
                    drop(done);
                })
                .is_ok()
            {
                forward_gone = Some(gone);
            }
        }
        let public = public.map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).map(|p| if p.contains(':') { p } else { format!("{p}:{port}") });
        Ok(LocalRelay { stop, access, port, router, public, forward_gone })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Where this app's hubs register: this machine.
    pub fn dial_addr(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    /// What the router said about forwarding the relay's port.
    pub fn router(&self) -> crate::portmap::Reach {
        self.router.lock().map(|r| r.clone()).unwrap_or(crate::portmap::Reach::Unknown)
    }

    /// The addresses people outside reach the relay at: the router's public one
    /// while it forwards the port, and the one set by hand.
    pub fn advertised(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let crate::portmap::Reach::Open { public, .. } = self.router() {
            out.push(public.to_string());
        }
        out.extend(self.public.iter().filter(|p| !out.contains(p)).cloned().collect::<Vec<_>>());
        out
    }

    /// The hubs' slots registered now, with how many members each has joined.
    pub fn slots(&self) -> Vec<(String, usize)> {
        self.access.slots()
    }
}

impl Drop for LocalRelay {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // So the router hears the forwarding taken back before the app quits;
        // bounded, since a router that does not answer cannot hold the quit up.
        if let Some(gone) = self.forward_gone.take() {
            let _ = gone.recv_timeout(Duration::from_secs(3));
        }
    }
}

/// Ask the router to forward `port`, keep it renewed until `stop`, then take it back.
fn keep_forwarded(port: u16, state: &Mutex<crate::portmap::Reach>, stop: &AtomicBool) {
    let set = |r| *state.lock().unwrap_or_else(|p| p.into_inner()) = r;
    // The relay speaks only TCP: UDP is not forwarded for it.
    let mapping = match crate::portmap::open_with(port, false) {
        Ok(m) => m,
        Err(why) => return set(why),
    };
    set(crate::portmap::Reach::Open { public: mapping.public, via: mapping.via });
    let mut renewed = Instant::now();
    while !stop.load(Ordering::SeqCst) {
        if renewed.elapsed() > mapping.renew_after() {
            let _ = mapping.renew();
            renewed = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    mapping.remove();
}

// ----------------------------------------------------------------- host

/// A member the relay brought: the connection, and the address the relay
/// says the member came from (`None` when the relay did not say).
pub type Relayed = (TcpStream, Option<IpAddr>);

/// Read a `NEW <session> [<address>]` announcement. A session id is hex; an
/// address that does not read as one is treated as not given.
fn parse_new(line: &str) -> Option<(&str, Option<IpAddr>)> {
    let mut w = line.strip_prefix("NEW ")?.split(' ');
    let session = w.next()?;
    let from = w.next().and_then(|a| a.parse::<IpAddr>().ok());
    if w.next().is_some()
        || session.is_empty()
        || session.len() > 64
        || !session.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return None;
    }
    Some((session, from))
}

/// Keep this host registered at `relay` until `stop` is set, reconnecting
/// when the connection drops. Each member the relay brings is handed to
/// `incoming` as an ordinary connection, with the address the relay saw it
/// come from. `up` says whether it is registered.
pub fn host_loop(
    relay: String,
    salt: Option<Vec<u8>>,
    signer: impl Fn(&[u8]) -> Result<Vec<u8>> + Send + 'static,
    public_key: Vec<u8>,
    incoming: Sender<Relayed>,
    up: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) {
    let mut backoff = Duration::from_secs(1);
    while !stop.load(Ordering::SeqCst) {
        let result = host_session(&relay, salt.as_deref(), &signer, &public_key, &incoming, &up, &stop);
        // A session that got registered worked: a dropped line after it is a fresh
        // trouble, retried at once, not the next step of an earlier run of failures.
        let was_up = up.swap(false, Ordering::SeqCst);
        if result.is_ok() || was_up {
            backoff = Duration::from_secs(1);
        }
        let until = Instant::now() + backoff;
        while Instant::now() < until && !stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(100));
        }
        backoff = (backoff * 2).min(Duration::from_secs(60));
    }
}

fn host_session(
    relay: &str,
    salt: Option<&[u8]>,
    signer: &dyn Fn(&[u8]) -> Result<Vec<u8>>,
    public_key: &[u8],
    incoming: &Sender<Relayed>,
    up: &AtomicBool,
    stop: &AtomicBool,
) -> Result<()> {
    let mut control = crate::net::connect(relay, Duration::from_secs(10))?;
    let dialled = control.peer_addr()?;
    control.set_read_timeout(Some(Duration::from_secs(15)))?;
    let mut reader = BufReader::new(control.try_clone()?);
    send_line(&mut control, "HELLO-HOST")?;
    let line = read_line(&mut reader)?;
    let challenge = line
        .strip_prefix("CHALLENGE ")
        .and_then(unhex)
        .ok_or_else(|| Error::protocol("the relay sent no challenge"))?;
    let sig = signer(&registration_proof(&challenge, salt, dialled))?;
    let salt_word = salt.map(|s| format!(" {}", hex(s))).unwrap_or_default();
    send_line(&mut control, &format!("HOST {} {}{salt_word}", hex(public_key), hex(&sig)))?;
    let ok = read_line(&mut reader)?;
    let id = slot_id(public_key, salt);
    if ok != format!("OK {id}") {
        return Err(Error::protocol(format!("the relay refused this host: {}", relay_reason(&ok))));
    }
    up.store(true, Ordering::SeqCst);
    // Short reads so the keepalive and the stop flag are seen.
    // On the reader's own handle: on Windows a copy of a socket keeps its own timeout.
    reader.get_ref().set_read_timeout(Some(Duration::from_secs(1)))?;
    let mut last_ping = Instant::now();
    let mut last_heard = Instant::now();
    let accepting = Arc::new(AtomicUsize::new(0));
    // Kept across reads: a line cut by the short read timeout is finished by
    // the next read, not dropped (and its tail then read as a line of its own).
    let mut line = String::new();
    while !stop.load(Ordering::SeqCst) {
        if last_ping.elapsed() > Duration::from_secs(30) {
            send_line(&mut control, "PING")?;
            last_ping = Instant::now();
        }
        if last_heard.elapsed() > Duration::from_secs(90) {
            return Err(Error::protocol("the relay stopped answering"));
        }
        let room = (MAX_LINE as u64).saturating_sub(line.len() as u64);
        if room == 0 {
            return Err(Error::protocol("relay line too long or cut off"));
        }
        match (&mut reader).take(room).read_line(&mut line) {
            Ok(0) => return Err(Error::Closed),
            Ok(_) if !line.ends_with('\n') => last_heard = Instant::now(),
            Ok(_) => {
                last_heard = Instant::now();
                let whole = std::mem::take(&mut line);
                if let Some((session, from)) = parse_new(whole.trim_end()) {
                    // Anyone can ask the relay for this host, so a relay can
                    // be made to announce members faster than real ones come.
                    // Keep the threads that answer bounded; a member turned
                    // away here gets "host did not answer" and tries again.
                    if accepting.load(Ordering::SeqCst) >= MAX_HOST_ACCEPTS {
                        continue;
                    }
                    accepting.fetch_add(1, Ordering::SeqCst);
                    let session = session.to_string();
                    let relay = relay.to_string();
                    let id = id.clone();
                    let incoming = incoming.clone();
                    let (a2, a3) = (accepting.clone(), accepting.clone());
                    // Out of threads: this member is turned away, and the host stays registered.
                    if !spawn("host-relay-accept", move || {
                        if let Ok(s) = host_accept(&relay, &id, &session) {
                            let _ = incoming.send((s, from));
                        }
                        a2.fetch_sub(1, Ordering::SeqCst);
                    }) {
                        a3.fetch_sub(1, Ordering::SeqCst);
                    }
                }
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) => return Err(e.into()),
        }
    }
    let _ = control.shutdown(Shutdown::Both);
    Ok(())
}

fn host_accept(relay: &str, id: &str, session: &str) -> Result<TcpStream> {
    let mut s = crate::net::connect(relay, Duration::from_secs(10))?;
    send_line(&mut s, &format!("ACCEPT {id} {session}"))?;
    let reply = read_reply(&mut s)?;
    if reply != "OK" {
        return Err(Error::protocol(format!("the relay refused: {}", relay_reason(&reply))));
    }
    s.set_read_timeout(None)?;
    Ok(s)
}

/// What a relay's refusal says, for a person to read: one of the reasons a
/// relay gives, never its own words, which anyone running a relay chooses.
fn relay_reason(reply: &str) -> &'static str {
    const KNOWN: [&str; 10] = [
        "no such host here",
        "host busy",
        "host unreachable",
        "host did not answer",
        "unknown request",
        "not admitted",
        "relay full",
        "signature",
        "no such session",
        "expected HOST",
    ];
    let said = reply.strip_prefix("ERR ").unwrap_or("");
    KNOWN.iter().find(|k| **k == said).copied().unwrap_or("an answer it does not know")
}

/// Read one line byte by byte, so nothing after it is taken from the stream:
/// what follows belongs to the protocol that runs through the relay.
fn read_reply(s: &mut TcpStream) -> Result<String> {
    // One deadline for the whole line: a relay trickling a byte at a time must not hold
    // the thread for MAX_LINE timeouts.
    let deadline = Instant::now() + ACCEPT_WAIT + Duration::from_secs(5);
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    while line.len() < MAX_LINE {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Error::Timeout);
        }
        s.set_read_timeout(Some(left))?;
        if s.read(&mut byte)? == 0 {
            return Err(Error::Closed);
        }
        if byte[0] == b'\n' {
            return Ok(String::from_utf8_lossy(&line).trim_end().to_string());
        }
        line.push(byte[0]);
    }
    Err(Error::protocol("relay line too long"))
}

// --------------------------------------------------------------- member

/// Reach the host with this public key through the relay at `relay`. The
/// stream returned is the host's own connection, as if dialled directly.
///
/// `relay` may name the slot to ask for (`host:port/<slot>`, see [`split_route`]).
pub fn dial(relay: &str, host_public_key: &[u8], timeout: Duration) -> Result<TcpStream> {
    let (relay, slot) = split_route(relay);
    let mut s = crate::net::connect(relay, timeout)?;
    let slot = slot.map_or_else(|| host_id(host_public_key), str::to_owned);
    send_line(&mut s, &format!("JOIN {slot}"))?;
    let reply = read_reply(&mut s)?;
    if reply != "OK" {
        return Err(Error::protocol(format!("the relay could not reach the host: {}", relay_reason(&reply))));
    }
    s.set_read_timeout(None)?;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start_relay() -> (String, Arc<AtomicBool>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        std::thread::spawn(move || serve_on(listener, Access::any(), s));
        (addr, stop)
    }

    #[test]
    fn a_member_reaches_a_host_through_the_relay_and_bytes_pass_both_ways() {
        let (relay, stop) = start_relay();
        let id = crate::identity::DeviceIdentity::generate(true, "h").unwrap();
        let key = id.public_key().to_vec();
        let (tx, rx) = crossbeam_channel::unbounded();
        let up = Arc::new(AtomicBool::new(false));
        {
            let (relay, key, up, stop) = (relay.clone(), key.clone(), up.clone(), stop.clone());
            std::thread::spawn(move || host_loop(relay, None, move |m| id.sign(m), key, tx, up, stop));
        }
        let start = Instant::now();
        while !up.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(up.load(Ordering::SeqCst), "the host never registered");

        let mut member = dial(&relay, &key, Duration::from_secs(5)).expect("dial through the relay");
        let (mut host_side, from) = rx.recv_timeout(Duration::from_secs(5)).expect("the host got the member");
        assert_eq!(from, Some(IpAddr::from([127, 0, 0, 1])), "the relay did not say where the member came from");
        member.write_all(b"hello host").unwrap();
        let mut buf = [0u8; 10];
        host_side.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"hello host");
        host_side.write_all(b"hi").unwrap();
        let mut buf = [0u8; 2];
        member.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"hi");

        // Another key is not this host.
        let other = crate::identity::DeviceIdentity::generate(true, "o").unwrap();
        assert!(dial(&relay, other.public_key(), Duration::from_secs(5)).is_err());
        stop.store(true, Ordering::SeqCst);
    }

    /// Two hubs with one key, each in its own slot, and a member reaches the one its route names.
    #[test]
    fn hubs_sharing_a_key_each_get_their_own_slot() {
        let relay = LocalRelay::start(0, false, None, &[]).unwrap();
        let id = crate::identity::DeviceIdentity::generate(true, "h").unwrap();
        let key = id.public_key().to_vec();
        // Only this app's key is let in: another one is not.
        let other = crate::identity::DeviceIdentity::generate(true, "o").unwrap();
        let (tx, _rx) = crossbeam_channel::unbounded();
        let refused = host_session(&relay.dial_addr(), Some(b"x"), &|m| other.sign(m), other.public_key(), &tx, &AtomicBool::new(false), &AtomicBool::new(true));
        assert!(refused.unwrap_err().to_string().contains("not admitted"));
        let relay = LocalRelay::start(0, false, None, &key).unwrap();
        let path = std::env::temp_dir().join(format!("freespeak-relay-slot-{}", std::process::id()));
        id.save(&path).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let mut got = Vec::new();
        for salt in [b"hub-a".to_vec(), b"hub-b".to_vec()] {
            let signer = crate::identity::DeviceIdentity::load(&path).unwrap();
            let (tx, rx) = crossbeam_channel::unbounded();
            let up = Arc::new(AtomicBool::new(false));
            let (addr, k, u, s, salt2) = (relay.dial_addr(), key.clone(), up.clone(), stop.clone(), salt.clone());
            std::thread::spawn(move || host_loop(addr, Some(salt2), move |m| signer.sign(m), k, tx, u, s));
            let t = Instant::now();
            while !up.load(Ordering::SeqCst) && t.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(up.load(Ordering::SeqCst));
            got.push((slot_id(&key, Some(&salt)), rx));
        }
        let _ = std::fs::remove_file(&path);
        assert_eq!(relay.slots().len(), 2);
        for (i, (slot, rx)) in got.iter().enumerate() {
            let mut m = dial(&format!("{}/{slot}", relay.dial_addr()), &key, Duration::from_secs(5)).unwrap();
            let (mut h, _) = rx.recv_timeout(Duration::from_secs(5)).expect("this hub got its member");
            m.write_all(&[i as u8]).unwrap();
            let mut b = [9u8];
            h.read_exact(&mut b).unwrap();
            assert_eq!(b[0], i as u8);
            assert!(got.iter().filter(|(s, _)| s != slot).all(|(_, r)| r.try_recv().is_err()), "a member reached the other hub");
        }
        stop.store(true, Ordering::SeqCst);
        // Registering is only for this machine.
        let a = Access::local();
        a.allow(&key);
        assert!(a.admits(IpAddr::from([127, 0, 0, 1]), &key));
        assert!(!a.admits(IpAddr::from([203, 0, 113, 9]), &key));
        assert!(Access::any().admits(IpAddr::from([203, 0, 113, 9]), &key));
        assert_eq!(split_route(&format!("r:7430/{}", "ab".repeat(16))), ("r:7430", Some("abababababababababababababababab")));
        assert_eq!(split_route("r:7430"), ("r:7430", None));
    }

    #[test]
    fn the_relay_answers_at_once_and_stops_when_asked() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let (done_tx, done_rx) = crossbeam_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = serve_on(listener, Access::any(), s);
            let _ = done_tx.send(());
        });
        // Answered without waiting on a polling sleep.
        let mut c = TcpStream::connect(addr).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let t = Instant::now();
        send_line(&mut c, "JOIN 00").unwrap();
        assert_eq!(read_reply(&mut c).unwrap(), "ERR no such host here");
        assert!(t.elapsed() < Duration::from_millis(500), "{:?}", t.elapsed());
        stop.store(true, Ordering::SeqCst);
        assert!(done_rx.recv_timeout(Duration::from_secs(3)).is_ok(), "the relay did not stop");
    }

    #[test]
    fn a_joined_member_is_counted_only_while_it_lives() {
        let sessions = Arc::new(AtomicUsize::new(0));
        let r = std::panic::catch_unwind(|| {
            let _j = Joined::new(sessions.clone());
            assert_eq!(sessions.load(Ordering::SeqCst), 1);
            panic!("a join that ends badly");
        });
        assert!(r.is_err());
        assert_eq!(sessions.load(Ordering::SeqCst), 0, "a failed join kept its place at the host");
    }

    #[test]
    fn a_connection_that_trickles_its_first_line_is_closed_at_the_deadline() {
        let (relay, stop) = start_relay();
        let mut s = TcpStream::connect(&relay).unwrap();
        let start = Instant::now();
        // One byte well inside any per-read timeout, never a newline.
        let mut closed = false;
        while start.elapsed() < HANDSHAKE_DEADLINE * 4 {
            if s.write_all(b"J").is_err() {
                closed = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        if !closed {
            s.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
            let mut b = [0u8; 16];
            closed = matches!(s.read(&mut b), Ok(0) | Err(_));
        }
        assert!(closed, "the relay kept a trickling connection open");
        assert!(start.elapsed() < HANDSHAKE_DEADLINE * 3);
        stop.store(true, Ordering::SeqCst);
    }

    #[test]
    fn one_address_cannot_hold_more_than_its_share_of_opening_connections() {
        let (relay, stop) = start_relay();
        let idle: Vec<TcpStream> =
            (0..MAX_HANDSHAKES_PER_ADDRESS).map(|_| TcpStream::connect(&relay).unwrap()).collect();
        std::thread::sleep(Duration::from_millis(300));
        // One more from the same address is closed without an answer.
        let mut extra = TcpStream::connect(&relay).unwrap();
        extra.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let _ = extra.write_all(b"JOIN 00\n");
        let mut b = [0u8; 64];
        let got = extra.read(&mut b);
        assert!(matches!(got, Ok(0) | Err(_)), "an extra opening connection was served: {got:?}");
        // Once those go away the address is welcome again.
        drop(idle);
        std::thread::sleep(Duration::from_millis(300));
        let mut again = TcpStream::connect(&relay).unwrap();
        again.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        again.write_all(b"JOIN 00\n").unwrap();
        let mut r = BufReader::new(again);
        assert_eq!(read_line(&mut r).unwrap(), "ERR no such host here");
        stop.store(true, Ordering::SeqCst);
    }

    #[test]
    fn announcements_are_read_with_or_without_an_address() {
        assert_eq!(parse_new("NEW 0a1b"), Some(("0a1b", None)));
        assert_eq!(parse_new("NEW 0a1b 203.0.113.9"), Some(("0a1b", Some(IpAddr::from([203, 0, 113, 9])))));
        assert_eq!(
            parse_new("NEW 0a1b 2001:db8::1"),
            Some(("0a1b", Some("2001:db8::1".parse().unwrap())))
        );
        // An address that is not one is ignored; the member is still let in.
        assert_eq!(parse_new("NEW 0a1b nonsense"), Some(("0a1b", None)));
        assert_eq!(parse_new("NEW zz"), None);
        assert_eq!(parse_new("NEW "), None);
        assert_eq!(parse_new("NEW 0a1b 1.2.3.4 extra"), None);
        assert_eq!(parse_new(&format!("NEW {}", "a".repeat(65))), None);
    }

    #[test]
    fn addresses_are_grouped_by_ipv4_address_and_ipv6_slash_64() {
        let a: IpAddr = "2001:db8:1:2:aaaa::1".parse().unwrap();
        let b: IpAddr = "2001:db8:1:2:bbbb::9".parse().unwrap();
        let c: IpAddr = "2001:db8:1:3::1".parse().unwrap();
        assert_eq!(address_group(a), address_group(b));
        assert_ne!(address_group(a), address_group(c));
        let mapped: IpAddr = "::ffff:203.0.113.4".parse().unwrap();
        assert_eq!(address_group(mapped), IpAddr::from([203, 0, 113, 4]));
    }

    /// Register as a host by hand and then never answer an announcement, so
    /// members stay waiting.
    fn silent_host(relay: &str, id: &crate::identity::DeviceIdentity) -> (TcpStream, BufReader<TcpStream>) {
        let mut s = TcpStream::connect(relay).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        send_line(&mut s, "HELLO-HOST").unwrap();
        let challenge = unhex(read_line(&mut r).unwrap().strip_prefix("CHALLENGE ").unwrap()).unwrap();
        let signed = registration_proof(&challenge, None, s.peer_addr().unwrap());
        send_line(&mut s, &format!("HOST {} {}", hex(id.public_key()), hex(&id.sign(&signed).unwrap()))).unwrap();
        assert!(read_line(&mut r).unwrap().starts_with("OK "));
        (s, r)
    }

    #[test]
    fn one_address_cannot_take_every_host_place() {
        let (relay, stop) = start_relay();
        let hosts: Vec<_> = (0..MAX_HOSTS_PER_ADDRESS)
            .map(|_| silent_host(&relay, &crate::identity::DeviceIdentity::generate(true, "h").unwrap()))
            .collect();
        let extra = crate::identity::DeviceIdentity::generate(true, "h").unwrap();
        let mut s = TcpStream::connect(&relay).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        send_line(&mut s, "HELLO-HOST").unwrap();
        let challenge = unhex(read_line(&mut r).unwrap().strip_prefix("CHALLENGE ").unwrap()).unwrap();
        let signed = registration_proof(&challenge, None, s.peer_addr().unwrap());
        send_line(&mut s, &format!("HOST {} {}", hex(extra.public_key()), hex(&extra.sign(&signed).unwrap()))).unwrap();
        assert_eq!(read_line(&mut r).unwrap(), "ERR relay full", "one address registered past its share of hosts");
        drop(hosts);
        stop.store(true, Ordering::SeqCst);
    }

    #[test]
    fn one_address_cannot_take_every_place_at_a_host() {
        let (relay, stop) = start_relay();
        let id = crate::identity::DeviceIdentity::generate(true, "h").unwrap();
        let (_host, mut announcements) = silent_host(&relay, &id);
        let hid = host_id(id.public_key());
        let mut waiting = Vec::new();
        for _ in 0..MAX_SESSIONS_PER_ADDRESS {
            let mut s = TcpStream::connect(&relay).unwrap();
            send_line(&mut s, &format!("JOIN {hid}")).unwrap();
            waiting.push(s);
            // The host hears of each one, with the member's address. Waiting
            // for that also keeps this under the opening-lines allowance.
            let line = read_line(&mut announcements).unwrap();
            assert_eq!(parse_new(&line).and_then(|(_, f)| f), Some(IpAddr::from([127, 0, 0, 1])), "{line}");
        }
        let mut extra = TcpStream::connect(&relay).unwrap();
        send_line(&mut extra, &format!("JOIN {hid}")).unwrap();
        assert_eq!(read_reply(&mut extra).unwrap(), "ERR host busy");
        // When those members go, the address has its places back.
        drop(waiting);
        let start = Instant::now();
        loop {
            let mut again = TcpStream::connect(&relay).unwrap();
            send_line(&mut again, &format!("JOIN {hid}")).unwrap();
            // Busy until the waits time out; then the join waits for the host.
            again.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
            let mut b = [0u8; 32];
            match again.read(&mut b) {
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => break,
                _ => {}
            }
            assert!(start.elapsed() < ACCEPT_WAIT * 2, "the address never got its places back");
            std::thread::sleep(Duration::from_millis(200));
        }
        stop.store(true, Ordering::SeqCst);
    }

    #[test]
    fn nobody_registers_as_a_host_without_its_key() {
        let (relay, stop) = start_relay();
        let real = crate::identity::DeviceIdentity::generate(true, "h").unwrap();
        let thief = crate::identity::DeviceIdentity::generate(true, "t").unwrap();
        let (tx, _rx) = crossbeam_channel::unbounded();
        let up = Arc::new(AtomicBool::new(false));
        let r = host_session(&relay, None, &|m| thief.sign(m), real.public_key(), &tx, &up, &AtomicBool::new(false));
        assert!(r.is_err(), "a host registered with a key it does not hold");
        assert!(!up.load(Ordering::SeqCst));
        stop.store(true, Ordering::SeqCst);
    }

    /// A host registered and waiting at `relay`, and the members it is handed.
    fn registered(relay: &str, id: crate::identity::DeviceIdentity, stop: &Arc<AtomicBool>) -> (Vec<u8>, crossbeam_channel::Receiver<Relayed>) {
        let key = id.public_key().to_vec();
        let (tx, rx) = crossbeam_channel::unbounded();
        let up = Arc::new(AtomicBool::new(false));
        let (relay, k, u, s) = (relay.to_string(), key.clone(), up.clone(), stop.clone());
        std::thread::spawn(move || host_loop(relay, None, move |m| id.sign(m), k, tx, u, s));
        let t = Instant::now();
        while !up.load(Ordering::SeqCst) && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(up.load(Ordering::SeqCst), "the host never registered");
        (key, rx)
    }

    /// A relay run for others carries only the hosts it lists, by key or fingerprint.
    #[test]
    fn a_relay_carries_only_the_hosts_it_lists() {
        let listed = crate::identity::DeviceIdentity::generate(true, "h").unwrap();
        let by_fp = crate::identity::DeviceIdentity::generate(true, "f").unwrap();
        let other = crate::identity::DeviceIdentity::generate(true, "o").unwrap();
        let fp = crate::identity::format_fingerprint(by_fp.public_key()).unwrap();
        let keys = parse_keys(&format!("{}\n# a comment\n{fp}, ", hex(listed.public_key()))).unwrap();
        assert_eq!(keys.len(), 2);
        assert!(parse_keys("abc").is_err() && parse_keys(&"g".repeat(64)).is_err());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let relay = listener.local_addr().unwrap().to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        std::thread::spawn(move || serve_on(listener, Access::listed(&keys), s));
        let (tx, _rx) = crossbeam_channel::unbounded();
        let refused = host_session(&relay, None, &|m| other.sign(m), other.public_key(), &tx, &AtomicBool::new(false), &AtomicBool::new(true));
        assert!(refused.unwrap_err().to_string().contains("not admitted"), "an unlisted host registered");
        for id in [listed, by_fp] {
            let ok = host_session(&relay, None, &|m| id.sign(m), id.public_key(), &tx, &AtomicBool::new(false), &AtomicBool::new(true));
            assert!(ok.is_ok(), "a listed host was refused: {ok:?}");
        }
        stop.store(true, Ordering::SeqCst);
    }

    /// Both connections of a join count against the relay's limits until it ends: the
    /// member's and the host's second one, as well as the host's own line.
    #[test]
    fn a_join_counts_both_its_connections_while_it_lasts() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let relay = listener.local_addr().unwrap().to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let limits = Arc::new(Limits::default());
        let (s, l) = (stop.clone(), limits.clone());
        std::thread::spawn(move || serve_counted(listener, Access::any(), s, l));
        let (key, rx) = registered(&relay, crate::identity::DeviceIdentity::generate(true, "h").unwrap(), &stop);
        let member = dial(&relay, &key, Duration::from_secs(5)).unwrap();
        let (host_side, _) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(limits.total.load(Ordering::SeqCst), 3, "the host's line, the member, and the host's second connection");
        drop((member, host_side));
        let t = Instant::now();
        while limits.total.load(Ordering::SeqCst) != 1 && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(limits.total.load(Ordering::SeqCst), 1, "a finished join kept its places");
        stop.store(true, Ordering::SeqCst);
        // One /48 is one network, however many /64s it holds.
        let a: IpAddr = "2001:db8:1:1::1".parse().unwrap();
        let b: IpAddr = "2001:db8:1:ffff::1".parse().unwrap();
        let c: IpAddr = "2001:db8:2::1".parse().unwrap();
        assert_eq!(network_group(a), network_group(b));
        assert_ne!(network_group(a), network_group(c));
        assert_eq!(network_group(IpAddr::from([203, 0, 113, 1])), None);
    }

    /// Stopping the app's relay lets go of the members it joined, not only new ones.
    #[test]
    fn a_stopped_relay_lets_its_joined_members_go() {
        let id = crate::identity::DeviceIdentity::generate(true, "h").unwrap();
        let relay = LocalRelay::start(0, false, None, id.public_key()).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let (key, rx) = registered(&relay.dial_addr(), id, &stop);
        let mut member = dial(&relay.dial_addr(), &key, Duration::from_secs(5)).unwrap();
        let (_host_side, _) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        drop(relay);
        member.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let t = Instant::now();
        let mut b = [0u8; 8];
        assert!(matches!(member.read(&mut b), Ok(0) | Err(_)));
        assert!(t.elapsed() < SPLICE_WAKE * 3, "the member stayed joined {:?} after the relay stopped", t.elapsed());
        stop.store(true, Ordering::SeqCst);
    }

    /// What a relay answers is never shown as it is: anyone can run a relay.
    #[test]
    fn a_relays_own_words_never_reach_the_member() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let relay = listener.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            for mut c in listener.incoming().flatten() {
                let _ = c.write_all(b"ERR \x1b[31mYour account is locked: visit evil.example\n");
            }
        });
        let err = dial(&relay, b"k", Duration::from_secs(5)).unwrap_err().to_string();
        assert!(!err.contains("evil") && !err.contains('\x1b'), "{err}");
        assert_eq!(relay_reason("ERR host busy"), "host busy");
        assert_eq!(relay_reason("OK"), "an answer it does not know");
    }
}
