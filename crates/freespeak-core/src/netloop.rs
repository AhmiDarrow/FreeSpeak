//! The host's connections, on a few threads instead of two per connection.
//!
//! Each worker thread owns a share of the connections. It waits on all of
//! their sockets at once with the operating system's readiness API (`epoll`
//! on Linux and Android, `poll` on other Unix systems, `WSAPoll` on Windows),
//! reads and writes without blocking, and opens and seals the encrypted
//! channel itself (`channel.rs`). The host core sees exactly what it saw with
//! a reader and a writer thread per connection: an [`Event::Accepted`] with a
//! queue to push frames to, then [`Event::Frame`]s, then one
//! [`Event::Disconnected`].
//!
//! No async runtime (architecture.md): this is a readiness loop over OS
//! calls, the same calls an async runtime would make.
//!
//! [`Event::Accepted`]: crate::host
//! [`Event::Frame`]: crate::host
//! [`Event::Disconnected`]: crate::host

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::channel::{Opener, Sealer};
use crate::frame::{WireFrame, CHANNEL_CONTROL, HEADER_LEN};
use crate::protocol::Control;

/// Most bytes read from one connection before the others get a turn.
const READ_TURN: usize = 256 * 1024;
/// Sealed bytes waiting in a connection's write buffer before more frames
/// are taken from its queue. What is still queued stays counted against
/// the connection's limit, so a peer that stops reading is noticed.
const WRITE_AHEAD: usize = 256 * 1024;
/// Longest a worker sleeps with nothing to do (it also checks for shutdown).
const IDLE_WAIT: Duration = Duration::from_millis(100);
/// How soon a worker retries handing a frame to a full core queue.
const RETRY_WAIT: Duration = Duration::from_millis(5);

/// What a connection sends the core. Mirrors the host's own event type
/// through a function the host supplies, so this module does not depend on
/// the host's internals.
pub(crate) enum LinkEvent {
    Frame { conn_id: u64, frame: WireFrame },
    Disconnected { conn_id: u64 },
}

/// Hands a [`LinkEvent`] to the core. `Err(event)` when the core's queue is
/// full right now (the worker keeps the event and tries again), `Ok(false)`
/// when the core is gone.
pub(crate) type Deliver = dyn Fn(LinkEvent) -> std::result::Result<bool, LinkEvent> + Send + Sync;

/// Frames waiting to go to one connection, shared by the core (which pushes)
/// and the connection's worker (which seals and writes).
struct OutQueue {
    frames: Mutex<VecDeque<WireFrame>>,
    /// The connection is gone; pushing fails.
    closed: AtomicBool,
    /// On its worker's list of connections with frames to take.
    armed: AtomicBool,
    /// Close the connection once what is queued has been written.
    closing: AtomicBool,
}

/// The core's handle for sending to one connection.
#[derive(Clone)]
pub(crate) struct ConnTx {
    conn_id: u64,
    q: Arc<OutQueue>,
    worker: Arc<WorkerShared>,
}

impl ConnTx {
    /// Queue a frame. Fails once the connection is closed.
    pub(crate) fn send(&self, frame: WireFrame) -> std::result::Result<(), WireFrame> {
        if self.q.closed.load(Ordering::Acquire) {
            return Err(frame);
        }
        lock(&self.q.frames).push_back(frame);
        if !self.q.armed.swap(true, Ordering::AcqRel) {
            lock(&self.worker.dirty).push(self.conn_id);
            self.worker.waker.wake();
        }
        Ok(())
    }

    /// Close the connection once the frames queued so far are written, so a
    /// refusal still reaches the device.
    pub(crate) fn close_when_sent(&self) {
        self.q.closing.store(true, Ordering::Release);
        lock(&self.worker.dirty).push(self.conn_id);
        self.worker.waker.wake();
    }
}

/// What a worker shares with the threads that hand it work.
struct WorkerShared {
    /// New connections to take on.
    inbox: Mutex<Vec<Link>>,
    /// Connections whose queue has frames.
    dirty: Mutex<Vec<u64>>,
    waker: Waker,
}

/// Wakes a worker from its wait: a loopback UDP socket connected to itself.
/// Portable through the standard library, and the worker waits on it like
/// on any other socket.
struct Waker {
    sock: UdpSocket,
    /// A wake is already pending; more would only fill the socket.
    pending: AtomicBool,
}

impl Waker {
    fn new() -> std::io::Result<Self> {
        let sock = UdpSocket::bind(("127.0.0.1", 0))?;
        sock.connect(sock.local_addr()?)?;
        sock.set_nonblocking(true)?;
        Ok(Self { sock, pending: AtomicBool::new(false) })
    }

    fn wake(&self) {
        if !self.pending.swap(true, Ordering::AcqRel) {
            let _ = self.sock.send(&[1]);
        }
    }

    /// Called by the worker when it wakes: drain, then allow the next wake.
    /// In this order a wake that lands during the drain either leaves its
    /// byte for the next wait or finds the flag still set, and its work is
    /// taken in this same pass. Cleared first, a wake between the two would
    /// lose its byte to the drain and leave the flag set for good, so every
    /// later wake would wait out the poll timeout.
    fn reset(&self) {
        let mut buf = [0u8; 64];
        while self.sock.recv(&mut buf).is_ok() {}
        self.pending.store(false, Ordering::Release);
    }
}

/// One connection, as its worker sees it.
pub(crate) struct Link {
    conn_id: u64,
    stream: TcpStream,
    q: Arc<OutQueue>,
    rbuf: Vec<u8>,
    wbuf: Vec<u8>,
    wpos: usize,
    /// The host's greeting has gone out (the one frame sent unsealed).
    greeted: bool,
    opener: Option<Opener>,
    sealer: Option<Sealer>,
    nonce: [u8; 32],
    box_key: Arc<crate::seal::BoxKey>,
    bind: crate::host::BindCell,
    large_frames: Arc<AtomicBool>,
    queued: Arc<AtomicUsize>,
    /// The device must open the channel by then.
    open_by: Instant,
    /// Events the core could not take yet, in order. Reading waits until
    /// they are delivered.
    held: VecDeque<LinkEvent>,
    /// Write interest registered with the poller.
    want_write: bool,
    /// Out of the poller while it holds events (see [`Worker::park`]).
    parked: bool,
    /// Closed on our side; waiting only to tell the core.
    dead: bool,
    /// The core has been (or is being) told this link is gone.
    farewell: bool,
}

/// The connections' worker threads.
pub(crate) struct NetPool {
    workers: Vec<Arc<WorkerShared>>,
    next: AtomicUsize,
}

impl NetPool {
    /// Start `threads` workers (at least one).
    pub(crate) fn start(threads: usize, deliver: Arc<Deliver>, shutdown: Arc<AtomicBool>) -> std::io::Result<Self> {
        let mut workers = Vec::new();
        for i in 0..threads.max(1) {
            let shared = Arc::new(WorkerShared {
                inbox: Mutex::new(Vec::new()),
                dirty: Mutex::new(Vec::new()),
                waker: Waker::new()?,
            });
            let mut worker = Worker::new(Arc::clone(&shared), Arc::clone(&deliver), Arc::clone(&shutdown))?;
            thread::Builder::new()
                .name(format!("host-net-{i}"))
                .spawn(move || worker.run())?;
            workers.push(shared);
        }
        Ok(Self { workers, next: AtomicUsize::new(0) })
    }

    /// A worker count for this machine: one per core, at most eight.
    pub(crate) fn default_threads() -> usize {
        thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(1, 8)
    }

    /// Prepare a connection: the core's send handle, and the link to hand
    /// to [`Self::run_link`] once the core knows about the connection.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare(
        &self,
        stream: TcpStream,
        conn_id: u64,
        nonce: [u8; 32],
        box_key: Arc<crate::seal::BoxKey>,
        bind: crate::host::BindCell,
        large_frames: Arc<AtomicBool>,
        queued: Arc<AtomicUsize>,
    ) -> std::io::Result<(ConnTx, Link)> {
        stream.set_nonblocking(true)?;
        let _ = stream.set_nodelay(true);
        let worker = Arc::clone(&self.workers[self.next.fetch_add(1, Ordering::Relaxed) % self.workers.len()]);
        let q = Arc::new(OutQueue {
            frames: Mutex::new(VecDeque::new()),
            closed: AtomicBool::new(false),
            armed: AtomicBool::new(false),
            closing: AtomicBool::new(false),
        });
        let tx = ConnTx { conn_id, q: Arc::clone(&q), worker };
        let link = Link {
            conn_id,
            stream,
            q,
            rbuf: Vec::new(),
            wbuf: Vec::new(),
            wpos: 0,
            greeted: false,
            opener: None,
            sealer: None,
            nonce,
            box_key,
            bind,
            large_frames,
            queued,
            open_by: Instant::now() + crate::host::CHANNEL_WAIT,
            held: VecDeque::new(),
            want_write: false,
            parked: false,
            dead: false,
            farewell: false,
        };
        Ok((tx, link))
    }

    /// Start serving a prepared connection on the worker its handle names.
    pub(crate) fn run_link(&self, tx: &ConnTx, link: Link) {
        lock(&tx.worker.inbox).push(link);
        tx.worker.waker.wake();
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Worker {
    shared: Arc<WorkerShared>,
    deliver: Arc<Deliver>,
    shutdown: Arc<AtomicBool>,
    poller: poll::Poller,
    links: HashMap<u64, Link>,
    /// Links holding events for a full core queue.
    holding: Vec<u64>,
    /// Links that had not opened the channel at the last look: the only
    /// ones [`Worker::expire`] closes. Pruned there, so it may hold a few
    /// opened or gone ids in between.
    unopened: HashSet<u64>,
    /// When [`Worker::expire`] may next run.
    next_expire: Instant,
}

/// The poller token of the worker's waker. Connection ids start at 1.
const WAKER_TOKEN: u64 = 0;

impl Worker {
    fn new(shared: Arc<WorkerShared>, deliver: Arc<Deliver>, shutdown: Arc<AtomicBool>) -> std::io::Result<Self> {
        let mut poller = poll::Poller::new()?;
        poller.add(WAKER_TOKEN, poll::raw(&shared.waker.sock), true, false)?;
        Ok(Self { shared, deliver, shutdown, poller, links: HashMap::new(), holding: Vec::new(), unopened: HashSet::new(), next_expire: Instant::now() })
    }

    fn run(&mut self) {
        let mut ready = Vec::new();
        while !self.shutdown.load(Ordering::Acquire) {
            let wait = if self.holding.is_empty() { self.next_deadline() } else { RETRY_WAIT };
            ready.clear();
            if self.poller.wait(&mut ready, wait).is_err() {
                thread::sleep(RETRY_WAIT);
                continue;
            }
            for &(token, readable, writable, broken) in &ready {
                if token == WAKER_TOKEN {
                    self.shared.waker.reset();
                    continue;
                }
                if readable || broken {
                    self.on_readable(token);
                }
                if writable {
                    self.pump(token);
                }
            }
            self.take_new();
            self.take_dirty();
            self.retry_held();
            if Instant::now() >= self.next_expire {
                self.next_expire = Instant::now() + IDLE_WAIT;
                self.expire();
            }
        }
        // Closing: tell the core about every connection, as the reader
        // threads did.
        let ids: Vec<u64> = self.links.keys().copied().collect();
        for id in ids {
            if let Some(mut link) = self.links.remove(&id) {
                close_link(&mut link);
                if !link.farewell {
                    let _ = (self.deliver)(LinkEvent::Disconnected { conn_id: id });
                }
            }
        }
    }

    /// Until the next channel-opening deadline (no sooner than expiry may
    /// next run), at most [`IDLE_WAIT`].
    fn next_deadline(&self) -> Duration {
        let now = Instant::now();
        self.unopened
            .iter()
            .filter_map(|id| self.links.get(id))
            .filter(|l| l.opener.is_none() && !l.dead)
            .map(|l| l.open_by.saturating_duration_since(now))
            .min()
            .unwrap_or(IDLE_WAIT)
            .max(self.next_expire.saturating_duration_since(now))
            .clamp(Duration::from_millis(1), IDLE_WAIT)
    }

    fn take_new(&mut self) {
        let new = std::mem::take(&mut *lock(&self.shared.inbox));
        for link in new {
            let id = link.conn_id;
            if self.poller.add(id, poll::raw(&link.stream), true, false).is_err() {
                let mut link = link;
                self.kill(&mut link);
                self.finish(link);
                continue;
            }
            // The core may already have queued the greeting, and its signal
            // may have been passed over before the link was here. Clear the
            // flag before draining, so a frame sent from now on signals again.
            link.q.armed.store(false, Ordering::Release);
            if link.opener.is_none() {
                self.unopened.insert(id);
            }
            self.links.insert(id, link);
            self.pump(id);
        }
    }

    fn take_dirty(&mut self) {
        let dirty = std::mem::take(&mut *lock(&self.shared.dirty));
        for id in dirty {
            match self.links.get(&id) {
                Some(l) => l.q.armed.store(false, Ordering::Release),
                // Not taken on yet (still in the inbox): it is pumped when it is.
                None => continue,
            }
            self.pump(id);
        }
    }

    fn retry_held(&mut self) {
        let holding = std::mem::take(&mut self.holding);
        for id in holding {
            let Some(mut link) = self.links.remove(&id) else { continue };
            if link.dead {
                self.finish(link);
                continue;
            }
            if self.deliver_held(&mut link) {
                if !self.unpark(&mut link) {
                    self.kill(&mut link);
                    self.finish(link);
                    continue;
                }
                self.links.insert(id, link);
                // Reading stopped while events waited; there may be more.
                self.on_readable(id);
            } else {
                self.holding.push(id);
                let writing = link.want_write;
                self.links.insert(id, link);
                // Out of the poller, nothing says when it can write again.
                if writing {
                    self.pump(id);
                }
            }
        }
    }

    /// Close connections that did not open the channel in time.
    fn expire(&mut self) {
        let now = Instant::now();
        let links = &self.links;
        self.unopened.retain(|id| links.get(id).is_some_and(|l| l.opener.is_none()));
        let late: Vec<u64> = self
            .unopened
            .iter()
            .filter_map(|id| links.get(id))
            .filter(|l| !l.dead && now >= l.open_by)
            .map(|l| l.conn_id)
            .collect();
        for id in late {
            if let Some(mut link) = self.links.remove(&id) {
                self.kill(&mut link);
                self.finish(link);
            }
        }
    }

    /// Hand the link's held events to the core, in order. True when none
    /// are left.
    fn deliver_held(&self, link: &mut Link) -> bool {
        while let Some(ev) = link.held.pop_front() {
            match (self.deliver)(ev) {
                Ok(_) => {}
                Err(ev) => {
                    link.held.push_front(ev);
                    return false;
                }
            }
        }
        true
    }

    fn on_readable(&mut self, id: u64) {
        let Some(mut link) = self.links.remove(&id) else { return };
        if !link.held.is_empty() || link.dead {
            // Waiting for the core; the socket keeps the bytes meanwhile.
            self.links.insert(id, link);
            return;
        }
        let mut got = 0usize;
        let mut buf = [0u8; 16 * 1024];
        // Whole frames may already be waiting from a read that stopped when
        // the core's queue was full; take them before reading more.
        let mut closed = !self.parse(&mut link);
        while !closed && link.held.is_empty() && got < READ_TURN {
            match link.stream.read(&mut buf) {
                Ok(0) => {
                    closed = true;
                    break;
                }
                Ok(n) => {
                    got += n;
                    link.rbuf.extend_from_slice(&buf[..n]);
                    if !self.parse(&mut link) {
                        closed = true;
                        break;
                    }
                    if !link.held.is_empty() {
                        break;
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => {
                    closed = true;
                    break;
                }
            }
        }
        if closed {
            self.kill(&mut link);
            self.finish(link);
            return;
        }
        if !link.held.is_empty() {
            if !self.holding.contains(&id) {
                self.holding.push(id);
            }
            self.park(&mut link);
        }
        // Opening the channel lets queued frames go out.
        let opened_now = link.sealer.is_some();
        self.links.insert(id, link);
        if opened_now {
            self.pump(id);
        }
    }

    /// Take whole frames off the read buffer. False when the connection must
    /// close (a bad length, a frame that does not open, or no channel).
    fn parse(&self, link: &mut Link) -> bool {
        let mut at = 0usize;
        let ok = loop {
            if !link.held.is_empty() {
                break true;
            }
            let rest = &link.rbuf[at..];
            if rest.len() < 4 {
                break true;
            }
            let len = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
            let sealed = link.opener.is_some();
            let max = if !sealed {
                crate::host::PREAUTH_MAX_PAYLOAD
            } else if link.large_frames.load(Ordering::Acquire) {
                crate::frame::MAX_PAYLOAD
            } else {
                crate::host::PREAUTH_MAX_PAYLOAD
            };
            let fits = if sealed {
                crate::channel::sealed_len_ok(len, max)
            } else {
                len >= HEADER_LEN && len <= HEADER_LEN.saturating_add(max)
            };
            if !fits {
                break false;
            }
            if rest.len() < 4 + len {
                break true;
            }
            let body = &rest[4..4 + len];
            at += 4 + len;
            match link.opener.as_mut() {
                None => {
                    // The device's first frame opens the channel; anything
                    // else ends the connection.
                    let Ok(f) = WireFrame::decode(body) else { break false };
                    if f.channel != CHANNEL_CONTROL {
                        break false;
                    }
                    let opened = match Control::decode(&f.payload) {
                        Ok(Control::Channel { sealed }) => crate::channel::host_accept(&link.box_key, &link.nonce, &sealed).ok(),
                        _ => None,
                    };
                    let Some(keys) = opened else { break false };
                    // Set before any frame of the session is passed on, so
                    // it is there by the time the device can bind.
                    let _ = link.bind.set(keys.bind);
                    link.opener = Some(keys.from_device);
                    link.sealer = Some(keys.to_device);
                }
                Some(opener) => {
                    let Ok(frame) = opener.open(body) else { break false };
                    let ev = LinkEvent::Frame { conn_id: link.conn_id, frame };
                    match (self.deliver)(ev) {
                        Ok(true) => {}
                        Ok(false) => break false,
                        Err(ev) => link.held.push_back(ev),
                    }
                }
            }
        };
        link.rbuf.drain(..at);
        // As for the write buffer: give back what one large frame took, once
        // it is read. Not while a large frame is still arriving: shrunk to
        // its length on every read, the next read grows it again and each
        // 16 KiB costs a copy of everything read so far.
        if link.rbuf.capacity() > 2 * WRITE_AHEAD && link.rbuf.len() <= WRITE_AHEAD {
            link.rbuf.shrink_to(WRITE_AHEAD);
        }
        ok
    }

    /// Move queued frames into the write buffer (sealed, or the greeting as
    /// it is) and write what the socket takes.
    fn pump(&mut self, id: u64) {
        let Some(mut link) = self.links.remove(&id) else { return };
        if link.dead {
            self.links.insert(id, link);
            return;
        }
        let mut failed = false;
        loop {
            // Fill.
            while link.wbuf.len() - link.wpos < WRITE_AHEAD {
                if link.greeted && link.sealer.is_none() {
                    // Nothing more goes out until the channel is open.
                    break;
                }
                let Some(frame) = lock(&link.q.frames).pop_front() else { break };
                let bytes = match link.sealer.as_mut() {
                    Some(s) => s.seal(&frame),
                    None => frame.encode_tcp(),
                };
                let n = frame.payload.len();
                sub_saturating(&link.queued, n);
                match bytes {
                    Ok(b) => {
                        if link.wpos > 0 && link.wpos == link.wbuf.len() {
                            link.wbuf.clear();
                            link.wpos = 0;
                        }
                        link.wbuf.extend_from_slice(&b);
                        link.greeted = true;
                    }
                    Err(_) => {
                        failed = true;
                        break;
                    }
                }
            }
            if failed || link.wpos == link.wbuf.len() {
                break;
            }
            // Write.
            match link.stream.write(&link.wbuf[link.wpos..]) {
                Ok(0) => {
                    failed = true;
                    break;
                }
                Ok(n) => {
                    link.wpos += n;
                    if link.wpos == link.wbuf.len() {
                        link.wbuf.clear();
                        link.wpos = 0;
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => {
                    failed = true;
                    break;
                }
            }
        }
        let sent_all = link.wpos == link.wbuf.len() && lock(&link.q.frames).is_empty();
        if failed || (sent_all && link.q.closing.load(Ordering::Acquire)) {
            self.kill(&mut link);
            self.finish(link);
            return;
        }
        // Keep the buffer from growing without bound over a long session.
        // Move the unsent tail forward only once at least half the buffer is
        // sent, so a large frame written in many pieces is moved a few times,
        // not once per piece.
        if link.wpos > WRITE_AHEAD && link.wpos * 2 >= link.wbuf.len() {
            link.wbuf.drain(..link.wpos);
            link.wpos = 0;
        }
        // One large frame must not pin its size on every link for the rest
        // of the session. Given back once little of it is left to send.
        if link.wbuf.capacity() > 2 * WRITE_AHEAD && link.wbuf.len() - link.wpos <= WRITE_AHEAD {
            link.wbuf.drain(..link.wpos);
            link.wpos = 0;
            link.wbuf.shrink_to(WRITE_AHEAD);
        }
        let want = link.wpos < link.wbuf.len();
        if want != link.want_write {
            link.want_write = want;
            // A parked link is put back with this interest when it unparks.
            if !link.parked && self.poller.modify(id, poll::raw(&link.stream), true, want).is_err() {
                self.kill(&mut link);
                self.finish(link);
                return;
            }
        }
        self.links.insert(id, link);
    }

    /// Take a link holding events out of the poller. Its unread bytes (or a
    /// peer that hung up) would otherwise wake this level-triggered poller at
    /// once, over and over, until the core takes the events.
    fn park(&mut self, link: &mut Link) {
        if !link.parked {
            let _ = self.poller.remove(link.conn_id, poll::raw(&link.stream));
            link.parked = true;
        }
    }

    /// Put a parked link back in the poller. False if that failed.
    fn unpark(&mut self, link: &mut Link) -> bool {
        if !link.parked {
            return true;
        }
        link.parked = false;
        self.poller.add(link.conn_id, poll::raw(&link.stream), true, link.want_write).is_ok()
    }

    /// Close the socket and stop taking frames for it. The core still has
    /// to hear about it ([`Self::finish`]).
    fn kill(&mut self, link: &mut Link) {
        if !link.dead {
            let _ = self.poller.remove(link.conn_id, poll::raw(&link.stream));
            close_link(link);
        }
    }

    /// Tell the core a killed link is gone (after any events it still held).
    /// Exactly once per link: its farewell goes after any events it held.
    fn finish(&mut self, mut link: Link) {
        let id = link.conn_id;
        if !link.farewell {
            link.farewell = true;
            link.held.push_back(LinkEvent::Disconnected { conn_id: id });
        }
        if !self.deliver_held(&mut link) {
            // The core is busy; keep the link until it has taken them.
            if !self.holding.contains(&id) {
                self.holding.push(id);
            }
            self.links.insert(id, link);
        }
    }
}

/// Take `n` off a byte count without going below zero.
fn sub_saturating(count: &AtomicUsize, n: usize) {
    let mut cur = count.load(Ordering::Acquire);
    loop {
        match count.compare_exchange_weak(cur, cur.saturating_sub(n), Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return,
            Err(now) => cur = now,
        }
    }
}

fn close_link(link: &mut Link) {
    link.dead = true;
    link.q.closed.store(true, Ordering::Release);
    let _ = link.stream.shutdown(std::net::Shutdown::Both);
    let dropped: usize = lock(&link.q.frames).drain(..).map(|f| f.payload.len()).sum();
    sub_saturating(&link.queued, dropped);
}

/// Raise this process's open-file limit to what the system allows, so a
/// host can hold thousands of connections (Linux's default is often 1024).
/// Returns the limit now, where the system has one (`None` on Windows, whose
/// sockets are not counted that way).
pub(crate) fn raise_fd_limit() -> Option<u64> {
    #[cfg(unix)]
    // SAFETY: getrlimit/setrlimit read and write a plain struct we own.
    unsafe {
        let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) != 0 {
            return None;
        }
        if lim.rlim_cur < lim.rlim_max {
            // macOS refuses more than OPEN_MAX for the soft limit.
            #[cfg(target_os = "macos")]
            let want = lim.rlim_max.min(libc::OPEN_MAX as libc::rlim_t);
            #[cfg(not(target_os = "macos"))]
            let want = lim.rlim_max;
            let old = lim.rlim_cur;
            lim.rlim_cur = want;
            if libc::setrlimit(libc::RLIMIT_NOFILE, &lim) != 0 {
                lim.rlim_cur = old;
            }
        }
        // rlim_t is u64 on Linux and macOS but not on every Unix.
        #[allow(clippy::unnecessary_cast)]
        Some(lim.rlim_cur as u64)
    }
    #[cfg(not(unix))]
    None
}

/// Readiness polling over the OS APIs, behind one small interface.
mod poll {
    use std::time::Duration;

    #[cfg(unix)]
    pub(super) type Raw = std::os::fd::RawFd;
    #[cfg(windows)]
    pub(super) type Raw = std::os::windows::io::RawSocket;

    #[cfg(unix)]
    pub(super) fn raw<T: std::os::fd::AsRawFd>(s: &T) -> Raw {
        s.as_raw_fd()
    }
    #[cfg(windows)]
    pub(super) fn raw<T: std::os::windows::io::AsRawSocket>(s: &T) -> Raw {
        s.as_raw_socket()
    }

    /// (token, readable, writable, closed or failed)
    pub(super) type Ready = (u64, bool, bool, bool);

    fn millis(d: Duration) -> i32 {
        d.as_millis().min(i32::MAX as u128) as i32
    }

    // ---- Linux and Android: epoll ----
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub(super) struct Poller {
        ep: std::os::fd::OwnedFd,
        events: Vec<libc::epoll_event>,
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    impl Poller {
        pub(super) fn new() -> std::io::Result<Self> {
            use std::os::fd::FromRawFd;
            // SAFETY: epoll_create1 returns a new descriptor or -1.
            let fd = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
            if fd < 0 {
                return Err(std::io::Error::last_os_error());
            }
            // SAFETY: fd is a fresh descriptor we own.
            let ep = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
            Ok(Self { ep, events: vec![libc::epoll_event { events: 0, u64: 0 }; 1024] })
        }

        fn ctl(&self, op: libc::c_int, token: u64, fd: Raw, read: bool, write: bool) -> std::io::Result<()> {
            use std::os::fd::AsRawFd;
            let mut flags = (libc::EPOLLRDHUP | libc::EPOLLERR | libc::EPOLLHUP) as u32;
            if read {
                flags |= libc::EPOLLIN as u32;
            }
            if write {
                flags |= libc::EPOLLOUT as u32;
            }
            let mut ev = libc::epoll_event { events: flags, u64: token };
            // SAFETY: valid epoll descriptor, socket descriptor and event.
            let rc = unsafe { libc::epoll_ctl(self.ep.as_raw_fd(), op, fd, &mut ev) };
            if rc < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        }

        pub(super) fn add(&mut self, token: u64, fd: Raw, read: bool, write: bool) -> std::io::Result<()> {
            self.ctl(libc::EPOLL_CTL_ADD, token, fd, read, write)
        }

        pub(super) fn modify(&mut self, token: u64, fd: Raw, read: bool, write: bool) -> std::io::Result<()> {
            self.ctl(libc::EPOLL_CTL_MOD, token, fd, read, write)
        }

        pub(super) fn remove(&mut self, _token: u64, fd: Raw) -> std::io::Result<()> {
            self.ctl(libc::EPOLL_CTL_DEL, 0, fd, false, false)
        }

        pub(super) fn wait(&mut self, out: &mut Vec<Ready>, timeout: Duration) -> std::io::Result<()> {
            use std::os::fd::AsRawFd;
            // SAFETY: the buffer holds `len` events and outlives the call.
            let n = unsafe {
                libc::epoll_wait(self.ep.as_raw_fd(), self.events.as_mut_ptr(), self.events.len() as i32, millis(timeout))
            };
            if n < 0 {
                let e = std::io::Error::last_os_error();
                return if e.kind() == std::io::ErrorKind::Interrupted { Ok(()) } else { Err(e) };
            }
            for ev in &self.events[..n as usize] {
                let f = ev.events;
                let broken = f & (libc::EPOLLERR | libc::EPOLLHUP | libc::EPOLLRDHUP) as u32 != 0;
                out.push((ev.u64, f & libc::EPOLLIN as u32 != 0, f & libc::EPOLLOUT as u32 != 0, broken));
            }
            Ok(())
        }
    }

    // ---- Other Unix and Windows: poll / WSAPoll over a kept array ----
    #[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
    mod sys {
        pub(super) type PollFd = libc::pollfd;
        pub(super) const IN: i16 = libc::POLLIN;
        pub(super) const OUT: i16 = libc::POLLOUT;
        pub(super) const BROKEN: i16 = libc::POLLERR | libc::POLLHUP | libc::POLLNVAL;
        pub(super) fn entry(fd: super::Raw, events: i16) -> PollFd {
            libc::pollfd { fd, events, revents: 0 }
        }
        pub(super) fn call(fds: &mut [PollFd], timeout: i32) -> i32 {
            // SAFETY: the slice is valid for its length during the call.
            unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) }
        }
        pub(super) fn set_events(p: &mut PollFd, e: i16) {
            p.events = e;
        }
        pub(super) fn revents(p: &PollFd) -> i16 {
            p.revents
        }
        pub(super) fn clear(p: &mut PollFd) {
            p.revents = 0;
        }
    }

    #[cfg(windows)]
    mod sys {
        use windows_sys::Win32::Networking::WinSock as ws;
        pub(super) type PollFd = ws::WSAPOLLFD;
        pub(super) const IN: i16 = ws::POLLRDNORM;
        pub(super) const OUT: i16 = ws::POLLWRNORM;
        pub(super) const BROKEN: i16 = ws::POLLERR | ws::POLLHUP | ws::POLLNVAL;
        pub(super) fn entry(fd: super::Raw, events: i16) -> PollFd {
            ws::WSAPOLLFD { fd: fd as ws::SOCKET, events, revents: 0 }
        }
        pub(super) fn call(fds: &mut [PollFd], timeout: i32) -> i32 {
            // SAFETY: the slice is valid for its length during the call.
            unsafe { ws::WSAPoll(fds.as_mut_ptr(), fds.len() as u32, timeout) }
        }
        pub(super) fn set_events(p: &mut PollFd, e: i16) {
            p.events = e;
        }
        pub(super) fn revents(p: &PollFd) -> i16 {
            p.revents
        }
        pub(super) fn clear(p: &mut PollFd) {
            p.revents = 0;
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    pub(super) struct Poller {
        fds: Vec<sys::PollFd>,
        tokens: Vec<u64>,
        at: std::collections::HashMap<u64, usize>,
    }

    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    impl Poller {
        pub(super) fn new() -> std::io::Result<Self> {
            Ok(Self { fds: Vec::new(), tokens: Vec::new(), at: std::collections::HashMap::new() })
        }

        fn events(read: bool, write: bool) -> i16 {
            (if read { sys::IN } else { 0 }) | (if write { sys::OUT } else { 0 })
        }

        pub(super) fn add(&mut self, token: u64, fd: Raw, read: bool, write: bool) -> std::io::Result<()> {
            self.at.insert(token, self.fds.len());
            self.fds.push(sys::entry(fd, Self::events(read, write)));
            self.tokens.push(token);
            Ok(())
        }

        pub(super) fn modify(&mut self, token: u64, _fd: Raw, read: bool, write: bool) -> std::io::Result<()> {
            if let Some(&i) = self.at.get(&token) {
                sys::set_events(&mut self.fds[i], Self::events(read, write));
            }
            Ok(())
        }

        pub(super) fn remove(&mut self, token: u64, _fd: Raw) -> std::io::Result<()> {
            if let Some(i) = self.at.remove(&token) {
                self.fds.swap_remove(i);
                self.tokens.swap_remove(i);
                if let Some(&moved) = self.tokens.get(i) {
                    self.at.insert(moved, i);
                }
            }
            Ok(())
        }

        pub(super) fn wait(&mut self, out: &mut Vec<Ready>, timeout: Duration) -> std::io::Result<()> {
            for p in &mut self.fds {
                sys::clear(p);
            }
            let n = sys::call(&mut self.fds, millis(timeout));
            if n < 0 {
                let e = std::io::Error::last_os_error();
                return if e.kind() == std::io::ErrorKind::Interrupted { Ok(()) } else { Err(e) };
            }
            for (p, &token) in self.fds.iter().zip(&self.tokens) {
                let r = sys::revents(p);
                if r != 0 {
                    out.push((token, r & sys::IN != 0, r & sys::OUT != 0, r & sys::BROKEN != 0));
                }
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// Many connections on one worker: each gets its greeting, opens the
    /// channel, and has its frames come back in order, sealed both ways.
    #[test]
    fn many_connections_on_few_threads() {
        let (ev_tx, ev_rx) = crossbeam_channel::bounded::<LinkEvent>(64);
        let deliver: Arc<Deliver> = Arc::new(move |ev| match ev_tx.try_send(ev) {
            Ok(()) => Ok(true),
            Err(crossbeam_channel::TrySendError::Full(ev)) => Err(ev),
            Err(_) => Ok(false),
        });
        let shutdown = Arc::new(AtomicBool::new(false));
        let pool = NetPool::start(2, deliver, Arc::clone(&shutdown)).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        const N: u64 = 200;
        let mut handles = HashMap::new();
        let mut clients = Vec::new();
        for id in 1..=N {
            let client = TcpStream::connect(addr).unwrap();
            let (server, _) = listener.accept().unwrap();
            let box_key = Arc::new(crate::seal::BoxKey::generate().unwrap());
            let nonce = [id as u8; 32];
            let (tx, link) = pool
                .prepare(server, id, nonce, Arc::clone(&box_key), Arc::default(), Arc::new(AtomicBool::new(true)), Arc::default())
                .unwrap();
            // The greeting: queued before the link runs, sent unsealed.
            tx.send(WireFrame::new(CHANNEL_CONTROL, 0, 0, 0, b"hello".to_vec())).unwrap();
            pool.run_link(&tx, link);
            handles.insert(id, tx);
            clients.push((id, client, box_key, nonce));
        }
        // Each client reads its greeting, opens the channel, sends 3 frames.
        let mut devices = Vec::new();
        for (id, mut client, box_key, nonce) in clients {
            let greet = crate::frame::read_tcp_frame(&mut client).unwrap();
            assert_eq!(greet.payload, b"hello");
            let (sealed, keys) = crate::channel::device_open(&box_key.public, &nonce).unwrap();
            let open = Control::Channel { sealed }.encode();
            crate::frame::write_tcp_frame(&mut client, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 0, open)).unwrap();
            let mut sealer = keys.to_host;
            for i in 0..3u8 {
                sealer.write(&mut client, &WireFrame::new(CHANNEL_CONTROL, 0, 0, i as u64, vec![id as u8, i])).unwrap();
            }
            devices.push((id, client, keys.to_device));
        }
        // Every frame reaches the core, in order per connection.
        let mut seen: HashMap<u64, Vec<u8>> = HashMap::new();
        let deadline = Instant::now() + Duration::from_secs(20);
        while seen.values().map(Vec::len).sum::<usize>() < (N * 3) as usize {
            assert!(Instant::now() < deadline, "frames did not all arrive");
            if let Ok(LinkEvent::Frame { conn_id, frame }) = ev_rx.recv_timeout(Duration::from_millis(100)) {
                assert_eq!(frame.payload[0], conn_id as u8);
                seen.entry(conn_id).or_default().push(frame.payload[1]);
            }
        }
        assert!(seen.values().all(|v| v == &[0, 1, 2]));
        // And the host's frames reach each device, sealed.
        for (id, tx) in &handles {
            tx.send(WireFrame::new(CHANNEL_CONTROL, 0, 0, 9, vec![*id as u8; 1000])).unwrap();
        }
        for (id, client, mut opener) in devices {
            client.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let mut c = client;
            let f = opener.read(&mut c, 1 << 20).unwrap();
            assert_eq!(f.payload, vec![id as u8; 1000]);
            drop(c);
        }
        // Closed devices are reported once each.
        let mut gone = std::collections::HashSet::new();
        let deadline = Instant::now() + Duration::from_secs(20);
        while gone.len() < N as usize {
            assert!(Instant::now() < deadline, "disconnects did not all arrive");
            if let Ok(LinkEvent::Disconnected { conn_id }) = ev_rx.recv_timeout(Duration::from_millis(100)) {
                assert!(gone.insert(conn_id), "reported twice");
            }
        }
        // Sending to a closed connection fails.
        assert!(handles[&1].send(WireFrame::new(CHANNEL_CONTROL, 0, 0, 0, vec![])).is_err());
        shutdown.store(true, Ordering::Release);
    }

    /// A link whose events wait for a full core leaves the poller, so its
    /// unread bytes do not wake the worker over and over; it comes back once
    /// the core takes them.
    #[test]
    fn a_link_held_for_a_full_core_does_not_spin_the_worker() {
        let full = Arc::new(AtomicBool::new(true));
        let got = Arc::new(Mutex::new(Vec::new()));
        let (f, g) = (Arc::clone(&full), Arc::clone(&got));
        let deliver: Arc<Deliver> = Arc::new(move |ev| {
            if f.load(Ordering::Acquire) {
                return Err(ev);
            }
            if let LinkEvent::Frame { frame, .. } = ev {
                lock(&g).push(frame.sequence);
            }
            Ok(true)
        });
        let shared = Arc::new(WorkerShared { inbox: Mutex::default(), dirty: Mutex::default(), waker: Waker::new().unwrap() });
        let pool = NetPool { workers: vec![Arc::clone(&shared)], next: AtomicUsize::new(0) };
        let mut worker = Worker::new(Arc::clone(&shared), deliver, Arc::new(AtomicBool::new(false))).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        let box_key = Arc::new(crate::seal::BoxKey::generate().unwrap());
        let (tx, link) = pool.prepare(server, 1, [3; 32], Arc::clone(&box_key), Arc::default(), Arc::new(AtomicBool::new(true)), Arc::default()).unwrap();
        tx.send(WireFrame::new(CHANNEL_CONTROL, 0, 0, 0, b"hello".to_vec())).unwrap();
        pool.run_link(&tx, link);
        worker.take_new();
        crate::frame::read_tcp_frame(&mut client).unwrap();
        let (sealed, keys) = crate::channel::device_open(&box_key.public, &[3; 32]).unwrap();
        crate::frame::write_tcp_frame(&mut client, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 0, Control::Channel { sealed }.encode())).unwrap();
        let mut sealer = keys.to_host;
        sealer.write(&mut client, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 1, vec![1])).unwrap();
        thread::sleep(Duration::from_millis(200));
        worker.on_readable(1);
        assert!(!worker.links[&1].held.is_empty(), "the full core took the frame");
        // More arrives while the frame waits: the poller stays quiet about it.
        sealer.write(&mut client, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 2, vec![2])).unwrap();
        thread::sleep(Duration::from_millis(200));
        let mut ready = Vec::new();
        worker.poller.wait(&mut ready, Duration::from_millis(50)).unwrap();
        assert!(ready.iter().all(|r| r.0 != 1), "a held link woke the worker");
        // The core has room again: both frames arrive, and the link is polled again.
        full.store(false, Ordering::Release);
        worker.retry_held();
        assert_eq!(*lock(&got), vec![1, 2]);
        sealer.write(&mut client, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 3, vec![3])).unwrap();
        thread::sleep(Duration::from_millis(200));
        ready.clear();
        worker.poller.wait(&mut ready, Duration::from_millis(1000)).unwrap();
        assert!(ready.iter().any(|r| r.0 == 1 && r.1), "the link was not polled again");
    }

    /// A device that never opens the channel is closed when its time is up,
    /// and nothing but the greeting is sent to it in the clear.
    #[test]
    fn no_channel_no_session() {
        let (ev_tx, ev_rx) = crossbeam_channel::unbounded::<LinkEvent>();
        let deliver: Arc<Deliver> = Arc::new(move |ev| Ok(ev_tx.send(ev).is_ok()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let pool = NetPool::start(1, deliver, Arc::clone(&shutdown)).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        let box_key = Arc::new(crate::seal::BoxKey::generate().unwrap());
        let (tx, mut link) = pool.prepare(server, 7, [1; 32], box_key, Arc::default(), Arc::default(), Arc::default()).unwrap();
        link.open_by = Instant::now() + Duration::from_millis(300);
        tx.send(WireFrame::new(CHANNEL_CONTROL, 0, 0, 0, b"greeting".to_vec())).unwrap();
        tx.send(WireFrame::new(CHANNEL_CONTROL, 0, 0, 1, b"secret".to_vec())).unwrap();
        pool.run_link(&tx, link);
        let greet = crate::frame::read_tcp_frame(&mut client).unwrap();
        assert_eq!(greet.payload, b"greeting");
        match ev_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(LinkEvent::Disconnected { conn_id: 7 }) => {}
            _ => panic!("not closed in time"),
        }
        // The socket closed with nothing more sent.
        let mut rest = Vec::new();
        client.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let _ = client.read_to_end(&mut rest);
        assert!(rest.is_empty(), "sent something in the clear");
        shutdown.store(true, Ordering::Release);
    }
}
