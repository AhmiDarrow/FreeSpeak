//! `freespeak-server loadtest`: drive a host with many simulated members
//! (large-spaces design, "A load generator"). Each member is a real device
//! key speaking the real protocol over the encrypted channel, without audio
//! or a window, so a host's limits can be measured rather than guessed:
//! how long a crowd takes to sign in, messages per second sustained, how
//! many arrive, and how long fan-out takes (p50/p99).

use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use freespeak_core::channel::Keys;
use freespeak_core::frame::{read_tcp_frame, write_tcp_frame, WireFrame, CHANNEL_APPLICATION, CHANNEL_CONTROL};
use freespeak_core::host::{self, HostConfig};
use freespeak_core::invite::Invite;
use freespeak_core::protocol::{self, AppPayload, Control};
use freespeak_core::{DeviceIdentity, NodeKind};

use crate::{arg_value, Result};

pub const USAGE: &str = "\
  loadtest [--members 200] [--senders 10] [--rate 50] [--seconds 20]
           [--room 1] [--host ADDR --invite TOKEN]
           With no --host, a host is started here for the test (its limits
           on joins opened up). Against your own host, raise its join limits
           first. Prints sign-in time, messages sent and delivered, and
           fan-out latency.";

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn num<T: std::str::FromStr>(args: &[String], flag: &str, default: T) -> Result<T> {
    match arg_value(args, flag) {
        Some(v) => v.parse().map_err(|_| format!("{flag} must be a number").into()),
        None => Ok(default),
    }
}

/// Greet the host and open the encrypted channel.
fn open(addr: SocketAddr, host_key: &[u8]) -> Result<(TcpStream, Keys, [u8; 32], Vec<u8>)> {
    let mut sock = TcpStream::connect(addr)?;
    sock.set_read_timeout(Some(Duration::from_secs(30)))?;
    sock.set_nodelay(true)?;
    let hello = Control::decode(&read_tcp_frame(&mut sock)?.payload)?;
    let (nonce, _, box_public) = protocol::check_hello(&hello, host_key)?;
    let (sealed, keys) = freespeak_core::channel::device_open(&box_public, &nonce)?;
    write_tcp_frame(&mut sock, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 0, Control::Channel { sealed }.encode()))?;
    Ok((sock, keys, nonce, box_public))
}

/// A signed-in simulated member.
struct Member {
    sock: TcpStream,
    keys: Keys,
    id: u32,
}

/// Join once with a new device key; returns the key and the space id.
fn join(addr: SocketAddr, invite: &Invite, n: usize) -> Result<(DeviceIdentity, Vec<u8>)> {
    let key = invite.host_public_key.clone();
    let name = format!("load{n}");
    let me = DeviceIdentity::generate(false, name.clone())?;
    let (mut sock, mut keys, nonce, box_public) = open(addr, &key)?;
    let raw = invite.encode_raw();
    let sig = me.sign(&protocol::join2_sign_payload(&nonce, &raw, &name, false))?;
    let req = Control::JoinRequest2 {
        invite_raw: protocol::seal_invite(&raw, &box_public, &nonce)?,
        device_public_key: me.public_key().to_vec(),
        pseudonym: name,
        bot: false,
        signature: sig,
        protocol: protocol::PROTOCOL,
    };
    keys.to_host.write(&mut sock, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 1, req.encode()))?;
    let space_id = match Control::decode(&keys.to_device.read(&mut sock, 1 << 20)?.payload)? {
        Control::JoinAccept2 { space_id, .. } => space_id,
        Control::JoinReject { reason } => return Err(format!("join refused: {reason}").into()),
        other => return Err(format!("unexpected answer to a join: {other:?}").into()),
    };
    Ok((me, space_id))
}

/// Sign in as a member (what every device does each time it connects).
fn sign_in(addr: SocketAddr, key: &[u8], me: &DeviceIdentity, space_id: &[u8]) -> Result<Member> {
    let (mut sock, mut keys, nonce, _) = open(addr, key)?;
    let sig = me.sign(&protocol::auth2_sign_payload(&nonce, key, space_id))?;
    let auth = Control::Auth2 { device_public_key: me.public_key().to_vec(), signature: sig, protocol: protocol::PROTOCOL };
    keys.to_host.write(&mut sock, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 1, auth.encode()))?;
    loop {
        let f = keys.to_device.read(&mut sock, 1 << 24)?;
        if f.channel != CHANNEL_CONTROL {
            continue;
        }
        match Control::decode(&f.payload)? {
            Control::AuthOk2 { your_id, .. } => return Ok(Member { sock, keys, id: your_id }),
            Control::AuthFail { reason } => return Err(format!("sign-in refused: {reason}").into()),
            _ => {}
        }
    }
}

/// Run `f(0..n)` on `threads` threads; the results that worked, and a few
/// of the errors printed.
fn in_parallel<T: Send + 'static>(n: usize, threads: usize, f: impl Fn(usize) -> Result<T> + Send + Sync + 'static) -> Vec<T> {
    let f = Arc::new(f);
    let out = Arc::new(Mutex::new(Vec::with_capacity(n)));
    let next = Arc::new(AtomicU64::new(0));
    let failures = Arc::new(AtomicU64::new(0));
    let workers: Vec<_> = (0..threads.min(n).max(1))
        .map(|_| {
            let (f, out, next, failures) = (f.clone(), out.clone(), next.clone(), failures.clone());
            std::thread::spawn(move || loop {
                let i = next.fetch_add(1, Ordering::SeqCst) as usize;
                if i >= n {
                    break;
                }
                match f(i) {
                    Ok(v) => out.lock().unwrap().push(v),
                    Err(e) => {
                        if failures.fetch_add(1, Ordering::SeqCst) < 3 {
                            eprintln!("member {i}: {e}");
                        }
                    }
                }
            })
        })
        .collect();
    for w in workers {
        let _ = w.join();
    }
    let failed = failures.load(Ordering::SeqCst);
    if failed > 0 {
        eprintln!("{failed} failed");
    }
    let results = std::mem::take(&mut *out.lock().unwrap());
    results
}

#[derive(Default)]
struct Stats {
    received: AtomicU64,
    /// Latency samples in ms (every message's, up to a cap).
    latencies: Mutex<Vec<u32>>,
}

const MAX_SAMPLES: usize = 2_000_000;

pub fn run(args: &[String]) -> Result<()> {
    crate::check_args(args, &["--members", "--senders", "--rate", "--seconds", "--room", "--host", "--invite"], &[])?;
    let members: usize = num(args, "--members", 200)?;
    let senders: usize = num::<usize>(args, "--senders", 10)?.clamp(1, members.max(1));
    let rate: f64 = num(args, "--rate", 50.0)?;
    let seconds: u64 = num(args, "--seconds", 20)?;
    let room: u32 = num(args, "--room", 1)?;
    if members < 2 {
        return Err("--members must be at least 2".into());
    }
    if !(rate > 0.0 && rate.is_finite()) {
        return Err("--rate must be more than 0".into());
    }

    // The host: one given, or one started here with joins opened up.
    let (addr, invite, local, dir) = match arg_value(args, "--host") {
        Some(h) => {
            let token = arg_value(args, "--invite").ok_or("--host needs --invite")?;
            let invite = Invite::parse(&token)?;
            (h.parse::<SocketAddr>()?, invite, None, None)
        }
        None => {
            let dir = std::env::temp_dir().join(format!("freespeak-loadtest-{}-{}", std::process::id(), now_ms()));
            let data = dir.join("host");
            freespeak_core::paths::DataDir::new(data.clone()).ensure()?;
            let path = freespeak_core::paths::DataDir::new(data.clone()).host_settings();
            let mut hs = freespeak_core::HostSettings::load(&path).unwrap_or_default();
            hs.joins_per_minute = 0;
            hs.invite_joins_per_minute = 0;
            hs.max_connections = hs.max_connections.max(members as u32 * 2 + 64);
            hs.open_router_port = false;
            hs.save(&path)?;
            let handle = host::start(HostConfig { data_dir: data, bind: "127.0.0.1:0".into(), advertise: None, node: NodeKind::Combined, impair: Default::default() })?;
            let invite = handle.issue_invite(3600, members as u32 + 1)?;
            (handle.local_addr, invite, Some(handle), Some(dir))
        }
    };
    println!("load test: {members} members, {senders} sending {rate} messages/s in all, {seconds} s, node {room}, host {addr}");

    // Phase 1: everyone joins (once per device, ever).
    let key = invite.host_public_key.clone();
    let started = Instant::now();
    let joined: Vec<(DeviceIdentity, Vec<u8>)> = {
        let invite = invite.clone();
        in_parallel(members, 16, move |n| join(addr, &invite, n))
    };
    let t_join = started.elapsed();
    println!(
        "joined: {} of {members} in {:.1} s ({:.0} a second)",
        joined.len(),
        t_join.as_secs_f64(),
        joined.len() as f64 / t_join.as_secs_f64().max(0.001)
    );
    // Phase 2: everyone signs in at once, as after a host restart.
    let started = Instant::now();
    let joined = Arc::new(joined);
    let j2 = joined.clone();
    let members_in: Vec<Member> = in_parallel(joined.len(), 64, move |n| sign_in(addr, &key, &j2[n].0, &j2[n].1));
    let t_sign = started.elapsed();
    println!(
        "signed in: {} of {} in {:.1} s ({:.0} a second; the reconnect storm after a restart)",
        members_in.len(),
        joined.len(),
        t_sign.as_secs_f64(),
        members_in.len() as f64 / t_sign.as_secs_f64().max(0.001)
    );
    if members_in.len() < 2 {
        return Err("too few members signed in to measure anything".into());
    }
    let n_in = members_in.len();

    // Everyone reads; senders also write.
    let stats = Arc::new(Stats::default());
    let stop = Arc::new(AtomicBool::new(false));
    let sent = Arc::new(AtomicU64::new(0));
    let per_sender = rate / senders.min(n_in) as f64;
    let mut threads = Vec::new();
    // Each reader blocks on its socket and ends when the socket is shut at the end; a read
    // timeout could cut a frame in half and lose its place in the stream.
    let mut socks = Vec::new();
    for (i, m) in members_in.into_iter().enumerate() {
        let Member { sock, keys, id } = m;
        let Keys { to_host, to_device, .. } = keys;
        let mut reader = sock.try_clone()?;
        socks.push(sock.try_clone()?);
        let (rstats, rstop) = (stats.clone(), stop.clone());
        let mut to_device = to_device;
        threads.push(
            std::thread::Builder::new().stack_size(256 << 10).spawn(move || {
                let (stats, stop) = (rstats, rstop);
                while !stop.load(Ordering::Relaxed) {
                    let Ok(f) = to_device.read(&mut reader, 1 << 24) else { break };
                    if f.channel != CHANNEL_APPLICATION || f.sender == id {
                        continue;
                    }
                    if let Ok(AppPayload::Sealed(e)) = protocol::decode_app_payload(&f.payload) {
                        stats.received.fetch_add(1, Ordering::Relaxed);
                        let mut l = stats.latencies.lock().unwrap();
                        if l.len() < MAX_SAMPLES {
                            l.push(now_ms().saturating_sub(e.ts_ms).min(u32::MAX as u64) as u32);
                        }
                    }
                }
            })?,
        );
        if i < senders {
            let mut writer = sock;
            let mut to_host = to_host;
            let (stop, sent) = (stop.clone(), sent.clone());
            let gap = Duration::from_secs_f64(1.0 / per_sender.max(0.001));
            threads.push(std::thread::Builder::new().stack_size(256 << 10).spawn(move || {
                let mut seq = 2u64;
                let mut next = Instant::now();
                // Sealed as members seal (protocol 3), with a key of its own: the host reads
                // only the header, and these members time what arrives without opening it.
                let Ok(signer) = DeviceIdentity::generate(false, "lt") else { return };
                let draft = freespeak_core::sealed::Draft { kind: freespeak_core::sealed::KIND_POST, inner: b"lt".to_vec(), ..Default::default() };
                while !stop.load(Ordering::Relaxed) {
                    let Ok(env) = freespeak_core::sealed::Envelope::seal_with_lane(b"lt", id, room, now_ms(), seq, [0; 16], &[0; 32], &draft, &|p| signer.sign(p)) else { break };
                    let payload = env.encode();
                    if to_host.write(&mut writer, &WireFrame::new(CHANNEL_APPLICATION, id, 0, seq, payload)).is_err() {
                        break;
                    }
                    seq += 1;
                    sent.fetch_add(1, Ordering::Relaxed);
                    next += gap;
                    // In short naps, so a slow rate still stops when the test does.
                    while let Some(d) = next.checked_duration_since(Instant::now()) {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        std::thread::sleep(d.min(Duration::from_millis(100)));
                    }
                }
            })?);
        }
    }
    std::thread::sleep(Duration::from_secs(seconds));
    stop.store(true, Ordering::SeqCst);
    // Let the last messages land.
    std::thread::sleep(Duration::from_millis(1500));
    let sent = sent.load(Ordering::SeqCst);
    let received = stats.received.load(Ordering::SeqCst);
    let expected = sent * (n_in as u64 - 1);
    println!(
        "sent {sent} ({:.0} a second); delivered {received} of {expected} ({:.1}%)",
        sent as f64 / seconds as f64,
        100.0 * received as f64 / (expected.max(1)) as f64
    );
    let mut l = std::mem::take(&mut *stats.latencies.lock().unwrap());
    l.sort_unstable();
    if !l.is_empty() {
        let at = |q: f64| l[((l.len() - 1) as f64 * q) as usize];
        println!("fan-out latency: p50 {} ms, p99 {} ms, max {} ms", at(0.5), at(0.99), l[l.len() - 1]);
    }
    for s in &socks {
        let _ = s.shutdown(std::net::Shutdown::Both);
    }
    for t in threads {
        let _ = t.join();
    }
    if let Some(h) = local {
        h.shutdown();
    }
    if let Some(d) = dir {
        let _ = std::fs::remove_dir_all(d);
    }
    Ok(())
}
