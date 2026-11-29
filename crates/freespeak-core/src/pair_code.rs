//! Silly codes: a phone shows ten funny words, a person types them on a computer on the same
//! Wi-Fi, and the computer fetches the invite the phone is sharing (a friend or hub invite).
//!
//! The words carry ten bytes: the code's version and which pairing port the phone listens
//! on, the last two parts of the phone's IPv4 address (the computer adds its own first two:
//! the same network), and a 56-bit secret. Each byte is one word, read as two silly clauses:
//! adjective animal verb adjective food ("grumpy walrus juggles soggy waffles, ...").
//!
//! The secret becomes the key by 200,000 rounds of SHA-256, so someone on the network who
//! watches the exchange cannot try every secret before the code is gone. The computer proves
//! it knows the code before the phone sends anything; the phone then sends the invite
//! sealed with ChaCha20-Poly1305, and the computer answers with one byte once it has it (only
//! then is the code used up). A code serves one computer and ends after its time
//! ([`DEFAULT_TTL`]). An address that tries five wrong codes is not answered again, and the
//! code closes after [`MAX_TOTAL_WRONG`] wrong tries in all, so one neighbour cannot close
//! it for everyone. Connections are served side by side, a few per address. The fetched
//! invite then goes on as a pasted one: joining with it checks the host's signature, and the safety number is there to compare.

use std::io::{Read, Write};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::pair_words::{ADJECTIVES, ANIMALS, FOODS, VERBS};

/// How long a code works.
pub const DEFAULT_TTL: Duration = Duration::from_secs(10 * 60);
/// Wrong tries from one address before that address is no longer answered.
pub const MAX_WRONG_TRIES: u32 = 5;
/// Wrong tries from all addresses together before a code closes. Each is one online guess at
/// a 56-bit secret, so even this many leave no real chance.
pub const MAX_TOTAL_WRONG: u32 = 100;
/// Connections served at once, and from one address.
const MAX_OPEN: usize = 8;
const MAX_PER_SOURCE: usize = 2;
/// The first of the sixteen ports a phone may share its code on.
pub const BASE_PORT: u16 = 7440;
/// Words in a code.
pub const WORDS: usize = 10;

const VERSION: u8 = 1;
const STRETCH_ROUNDS: u32 = 200_000;
const MAGIC: &[u8; 8] = b"FSPAIR1\n";
const HELLO: &[u8] = b"freespeak pair hello";
const INVITE_AD: &[u8] = b"freespeak pair invite";
/// A sealed hello: nonce, the hello, the tag. A frame of any other size tries no code.
const HELLO_FRAME: usize = 12 + HELLO.len() + 16;
/// The most a sealed invite may be (an invite is a few hundred bytes).
const MAX_SEALED: usize = 8 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(5);
/// The most one exchange may take, start to end, however slowly the other side sends: a
/// device that drips bytes cannot hold a code (or the computer's lookup) for long.
const EXCHANGE_TIME: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 10 });
/// The computer's answer once it has read the invite.
const ACK: u8 = 1;

/// The word list each of the ten places draws from: two clauses of
/// adjective, animal, verb, adjective, food.
const SLOTS: [&[&str; 256]; WORDS] =
    [&ADJECTIVES, &ANIMALS, &VERBS, &ADJECTIVES, &FOODS, &ADJECTIVES, &ANIMALS, &VERBS, &ADJECTIVES, &FOODS];

/// What a code says: where the phone is (the last two parts of its address and its port)
/// and the secret.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Code {
    port: u16,
    host: [u8; 2],
    secret: [u8; 7],
}

impl Code {
    fn bytes(&self) -> [u8; WORDS] {
        let mut b = [0u8; WORDS];
        b[0] = (VERSION << 4) | ((self.port - BASE_PORT) as u8 & 0x0f);
        b[1..3].copy_from_slice(&self.host);
        b[3..].copy_from_slice(&self.secret);
        b
    }

    fn from_bytes(b: [u8; WORDS]) -> Result<Code> {
        if b[0] >> 4 != VERSION {
            return Err(Error::invite("this code is from a different FreeSpeak version; update both devices"));
        }
        let mut secret = [0u8; 7];
        secret.copy_from_slice(&b[3..]);
        Ok(Code { port: BASE_PORT + u16::from(b[0] & 0x0f), host: [b[1], b[2]], secret })
    }

    /// The ten words, as two clauses.
    fn words(&self) -> String {
        let w: Vec<&str> = self.bytes().iter().enumerate().map(|(i, &v)| SLOTS[i][usize::from(v)]).collect();
        format!("{}, {}", w[..5].join(" "), w[5..].join(" "))
    }

    /// The key both sides seal with: stretched, and tied to the whole code.
    fn key(&self) -> [u8; 32] {
        let mut h: [u8; 32] = Sha256::new().chain_update(b"freespeak pair key v1").chain_update(self.bytes()).finalize().into();
        for _ in 0..STRETCH_ROUNDS {
            h = Sha256::digest(h).into();
        }
        h
    }
}

/// Reads typed words back into a code. Forgiving: any case, any punctuation or spacing,
/// and a food with or without its last "s". Says which word it did not know.
fn parse(text: &str) -> Result<Code> {
    let words: Vec<String> =
        text.split(|c: char| !c.is_ascii_alphabetic()).filter(|w| !w.is_empty()).map(str::to_ascii_lowercase).collect();
    if words.len() != WORDS {
        return Err(Error::invite(format!("a code has {WORDS} words; this has {}", words.len())));
    }
    let mut b = [0u8; WORDS];
    for (i, w) in words.iter().enumerate() {
        let list = SLOTS[i];
        let found = list.iter().position(|x| x == w).or_else(|| {
            let other = w.strip_suffix('s').map_or_else(|| format!("{w}s"), str::to_owned);
            list.iter().position(|x| *x == other)
        });
        let Some(v) = found else {
            return Err(Error::invite(format!("\"{w}\" (word {}) is not one of the code's words; check its spelling", i + 1)));
        };
        b[i] = v as u8;
    }
    Code::from_bytes(b)
}

/// True when `text` reads like a typed code rather than an invite or a link: only words.
pub fn looks_like_code(text: &str) -> bool {
    let t = text.trim();
    !t.is_empty()
        && !t.contains(':')
        && t.split(|c: char| !c.is_ascii_alphabetic()).filter(|w| !w.is_empty()).count() >= WORDS - 2
}

/// This device's IPv4 address on the network its traffic leaves by (no packet is sent).
/// Only a home or office network's address ([`on_home_network`]).
/// shortcut: the default route's address only (std lists no interfaces), so a phone on Wi-Fi
/// that routes by a VPN is refused rather than its Wi-Fi address found.
pub(crate) fn local_ipv4() -> Result<Ipv4Addr> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    s.connect((Ipv4Addr::new(192, 0, 2, 1), 9))?;
    match s.local_addr()?.ip() {
        IpAddr::V4(a) if on_home_network(a) => Ok(a),
        _ => Err(Error::invite("this device is not on a home or office Wi-Fi; join the same Wi-Fi as the other device (a VPN or mobile data can get in the way)")),
    }
}

/// A home or office network's address (10/8, 172.16/12, 192.168/16). On mobile data, a VPN
/// or a carrier's shared address (100.64/10, 192.0.0.0/24) the other device cannot reach
/// this one, and a code would point nowhere.
fn on_home_network(a: Ipv4Addr) -> bool {
    a.is_private()
}

fn seal(key: &[u8; 32], plain: &[u8], ad: &[u8]) -> Result<Vec<u8>> {
    let nonce: [u8; 12] = crate::identity::random_bytes()?;
    let mut out = nonce.to_vec();
    let c = ChaCha20Poly1305::new(Key::from_slice(key))
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: plain, aad: ad })
        .map_err(|_| Error::crypto("sealing failed"))?;
    out.extend(c);
    Ok(out)
}

fn open(key: &[u8; 32], sealed: &[u8], ad: &[u8]) -> Option<Vec<u8>> {
    if sealed.len() < 12 + 16 {
        return None;
    }
    let (nonce, c) = sealed.split_at(12);
    ChaCha20Poly1305::new(Key::from_slice(key)).decrypt(Nonce::from_slice(nonce), Payload { msg: c, aad: ad }).ok()
}

fn write_frame(s: &mut TcpStream, body: &[u8]) -> std::io::Result<()> {
    s.write_all(&(body.len() as u32).to_be_bytes())?;
    s.write_all(body)
}

/// Fills `buf` by `until` (and while `stop` is not set), however the bytes trickle in.
fn read_by(s: &mut TcpStream, buf: &mut [u8], until: Instant, stop: Option<&AtomicBool>) -> std::io::Result<()> {
    use std::io::ErrorKind;
    let mut got = 0;
    while got < buf.len() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || stop.is_some_and(|s| s.load(Ordering::Acquire)) {
            return Err(ErrorKind::TimedOut.into());
        }
        // In short steps, so a closed code is noticed while the other side is quiet.
        s.set_read_timeout(Some(left.min(Duration::from_millis(250))))?;
        match s.read(&mut buf[got..]) {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(n) => got += n,
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn read_frame(s: &mut TcpStream, until: Instant, stop: Option<&AtomicBool>) -> std::io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    read_by(s, &mut len, until, stop)?;
    let n = u32::from_be_bytes(len) as usize;
    if n > MAX_SEALED {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "too long"));
    }
    let mut body = vec![0u8; n];
    read_by(s, &mut body, until, stop)?;
    Ok(body)
}

/// Where a shared code stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OfferState {
    /// Waiting for the other device.
    Waiting,
    /// The other device has the invite; the code is used up.
    Taken,
    /// Too many wrong tries: closed so it cannot be guessed.
    TooManyTries,
    /// Its time ran out.
    Expired,
    /// Stopped by this device.
    Cancelled,
}

/// A code this device shows, serving its invite to the one device that types it.
/// Dropping it closes the code.
pub struct PairOffer {
    words: String,
    state: Arc<Mutex<OfferState>>,
    stop: Arc<AtomicBool>,
}

impl PairOffer {
    /// Starts sharing `invite` under a new code for `ttl`. Fails when this device is on no
    /// network, or every pairing port is taken.
    pub fn start(invite: &str, ttl: Duration) -> Result<PairOffer> {
        let ip = local_ipv4()?;
        let (listener, port) = (0..16u16)
            .find_map(|i| TcpListener::bind((Ipv4Addr::UNSPECIFIED, BASE_PORT + i)).ok().map(|l| (l, BASE_PORT + i)))
            .ok_or_else(|| Error::invite("no pairing port is free on this device"))?;
        listener.set_nonblocking(true)?;
        let o = ip.octets();
        let code = Code { port, host: [o[2], o[3]], secret: crate::identity::random_bytes()? };
        let words = code.words();
        let invite = invite.as_bytes().to_vec();
        let state = Arc::new(Mutex::new(OfferState::Waiting));
        let stop = Arc::new(AtomicBool::new(false));
        let (st, sp) = (state.clone(), stop.clone());
        std::thread::Builder::new().name("freespeak-pair-offer".into()).spawn(move || {
            let end = Instant::now() + ttl;
            // The stretch takes a moment on a phone: here, not on the screen's thread.
            let key = Arc::new(code.key());
            let invite = Arc::new(invite);
            let tries = Arc::new(Mutex::new(Tries::default()));
            // Set once the code is over, so exchanges still running stop and send nothing.
            let halt = Arc::new(AtomicBool::new(false));
            let result = loop {
                if sp.load(Ordering::Acquire) {
                    break OfferState::Cancelled;
                }
                if Instant::now() >= end {
                    break OfferState::Expired;
                }
                if let Some(done) = tries.lock().unwrap_or_else(PoisonError::into_inner).done.clone() {
                    break done;
                }
                match listener.accept() {
                    Ok((mut s, from)) => {
                        let ip = from.ip();
                        if !tries.lock().unwrap_or_else(PoisonError::into_inner).admit(ip) {
                            continue;
                        }
                        let (key, invite, tries, halt) = (key.clone(), invite.clone(), tries.clone(), halt.clone());
                        let until = (Instant::now() + EXCHANGE_TIME).min(end);
                        let spawned = std::thread::Builder::new().name("freespeak-pair-try".into()).spawn({
                            let tries = tries.clone();
                            move || {
                                let r = serve(&mut s, &key, &invite, until, &halt);
                                if tries.lock().unwrap_or_else(PoisonError::into_inner).finish(ip, r) {
                                    halt.store(true, Ordering::Release);
                                }
                            }
                        });
                        if spawned.is_err() {
                            tries.lock().unwrap_or_else(PoisonError::into_inner).finish(ip, None);
                        }
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(150)),
                }
            };
            halt.store(true, Ordering::Release);
            *st.lock().unwrap_or_else(PoisonError::into_inner) = result;
        })?;
        Ok(PairOffer { words, state, stop })
    }

    /// The ten words to show.
    pub fn words(&self) -> &str {
        &self.words
    }

    /// Where the code stands now.
    pub fn state(&self) -> OfferState {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Closes the code.
    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl Drop for PairOffer {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// The tries at one code: connections open and wrong codes, per address, and how it ended.
#[derive(Default)]
struct Tries {
    open: HashMap<IpAddr, usize>,
    wrong: HashMap<IpAddr, u32>,
    total_wrong: u32,
    done: Option<OfferState>,
}

impl Tries {
    /// Whether to serve a connection from `ip`: the code is not over, `ip` has tries left,
    /// and it and the code have room for another connection.
    fn admit(&mut self, ip: IpAddr) -> bool {
        let ok = self.done.is_none()
            && self.wrong.get(&ip).copied().unwrap_or(0) < MAX_WRONG_TRIES
            && self.open.values().sum::<usize>() < MAX_OPEN
            && self.open.get(&ip).copied().unwrap_or(0) < MAX_PER_SOURCE;
        if ok {
            *self.open.entry(ip).or_insert(0) += 1;
        }
        ok
    }

    /// Records how a connection from `ip` went; true when that ends the code.
    fn finish(&mut self, ip: IpAddr, r: Option<bool>) -> bool {
        if let Some(n) = self.open.get_mut(&ip) {
            *n -= 1;
            if *n == 0 {
                self.open.remove(&ip);
            }
        }
        match r {
            Some(true) => self.done = Some(OfferState::Taken),
            Some(false) => {
                *self.wrong.entry(ip).or_insert(0) += 1;
                self.total_wrong += 1;
                if self.total_wrong >= MAX_TOTAL_WRONG && self.done.is_none() {
                    self.done = Some(OfferState::TooManyTries);
                }
            }
            None => {}
        }
        self.done.is_some()
    }
}

/// One connection to a shared code, over by `until`: `Some(true)` when it proved the code
/// and said it got the invite, `Some(false)` for a wrong code, `None` for anything else (not
/// a try at all, or a line that dropped before the end): that is no guess, and the code
/// stays for the computer to try again.
fn serve(s: &mut TcpStream, key: &[u8; 32], invite: &[u8], until: Instant, stop: &AtomicBool) -> Option<bool> {
    s.set_nonblocking(false).ok()?;
    s.set_write_timeout(Some(IO_TIMEOUT)).ok()?;
    let mut magic = [0u8; 8];
    read_by(s, &mut magic, until, Some(stop)).ok()?;
    if &magic != MAGIC {
        return None;
    }
    let hello = read_frame(s, until, Some(stop)).ok()?;
    // Junk that is no sealed hello at all tries no code, so it is not counted as a guess.
    if hello.len() != HELLO_FRAME {
        return None;
    }
    if open(key, &hello, MAGIC).as_deref() != Some(HELLO) {
        let _ = write_frame(s, b"");
        return Some(false);
    }
    // Another computer may have taken the code meanwhile.
    if stop.load(Ordering::Acquire) {
        return None;
    }
    let sealed = seal(key, invite, INVITE_AD).ok()?;
    write_frame(s, &sealed).ok()?;
    let mut ack = [0u8; 1];
    read_by(s, &mut ack, until, Some(stop)).ok()?;
    (ack[0] == ACK).then_some(true)
}

/// Fetches the invite a device on this network is sharing under `words`.
pub fn resolve(words: &str) -> Result<String> {
    let code = parse(words)?;
    let me = local_ipv4()?.octets();
    let addr = SocketAddr::from((Ipv4Addr::new(me[0], me[1], code.host[0], code.host[1]), code.port));
    resolve_at(&code, addr)
}

fn resolve_at(code: &Code, addr: SocketAddr) -> Result<String> {
    // Stretched before connecting: the phone gives each connection only EXCHANGE_TIME.
    let key = code.key();
    let s = TcpStream::connect_timeout(&addr, Duration::from_secs(4)).map_err(|_| {
        Error::invite("could not find the other device: check both are on the same Wi-Fi and its code is still showing")
    })?;
    exchange(&key, s)
}

/// The computer's side of one exchange with the code's stretched `key`, over a connection
/// to the phone.
fn exchange(key: &[u8; 32], mut s: TcpStream) -> Result<String> {
    let until = Instant::now() + EXCHANGE_TIME;
    s.set_write_timeout(Some(IO_TIMEOUT))?;
    s.write_all(MAGIC)?;
    write_frame(&mut s, &seal(key, HELLO, MAGIC)?)?;
    let reply = read_frame(&mut s, until, None)?;
    let plain = open(key, &reply, INVITE_AD)
        .ok_or_else(|| Error::invite("the other device did not accept this code; check the words"))?;
    let text = String::from_utf8(plain).map_err(|_| Error::invite("the other device sent something that is not an invite"))?;
    let ok = (text.starts_with(crate::invite::INVITE_PREFIX) || text.starts_with(crate::roster::FRIEND_INVITE_PREFIX))
        && !text.chars().any(char::is_control);
    if !ok {
        return Err(Error::invite("the other device sent something that is not an invite"));
    }
    // The phone closes the code once it hears this; if it does not, its code stays.
    let _ = s.write_all(&[ACK]);
    Ok(text)
}

/// A connection to this machine's `port` from the loopback address `ip` (tests that play
/// another device on the network).
#[cfg(test)]
pub(crate) fn connect_from(ip: [u8; 4], port: u16) -> TcpStream {
    use socket2::{Domain, Socket, Type};
    let s = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
    s.bind(&SocketAddr::from((ip, 0)).into()).unwrap();
    s.connect(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)).into()).unwrap();
    TcpStream::from(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(secret: u8) -> Code {
        Code { port: BASE_PORT + 3, host: [1, 37], secret: [secret; 7] }
    }

    #[test]
    fn words_round_trip_and_forgive_how_they_are_typed() {
        let c = code(9);
        let w = c.words();
        assert_eq!(w.split(|ch: char| !ch.is_ascii_alphabetic()).filter(|x| !x.is_empty()).count(), WORDS, "{w}");
        assert_eq!(parse(&w).unwrap(), c);
        assert_eq!(parse(&w.to_uppercase().replace(", ", "   ")).unwrap(), c, "case and spacing");
        // A food typed without its "s" still reads.
        let last = w.rsplit(' ').next().unwrap();
        if let Some(single) = last.strip_suffix('s') {
            assert_eq!(parse(&format!("{}{}", w.strip_suffix(last).unwrap(), single)).unwrap(), c);
        }
        let e = parse("grumpy walrus").unwrap_err().to_string();
        assert!(e.contains("10 words"), "{e}");
        let bad = format!("zzzz {}", w.split_once(' ').unwrap().1);
        assert!(parse(&bad).unwrap_err().to_string().contains("word 1"));
        assert!(looks_like_code(&w) && !looks_like_code("freespeak-friend:abc") && !looks_like_code("hello there"));
    }

    #[test]
    fn a_different_version_is_told_apart() {
        let mut b = code(1).bytes();
        b[0] = (2 << 4) | (b[0] & 0x0f);
        assert!(Code::from_bytes(b).unwrap_err().to_string().contains("version"));
    }

    #[test]
    fn the_invite_crosses_once_and_only_to_the_right_code() {
        let invite = "freespeak-friend:AAAABBBBCCCC";
        let offer = PairOffer::start(invite, Duration::from_secs(30)).unwrap();
        let c = parse(offer.words()).unwrap();
        let at = SocketAddr::from((Ipv4Addr::LOCALHOST, c.port));
        // A wrong secret is refused and counted; the right one gets the invite.
        let wrong = Code { secret: [c.secret[0] ^ 1; 7], ..c.clone() };
        assert!(resolve_at(&wrong, at).is_err());
        assert_eq!(offer.state(), OfferState::Waiting);
        assert_eq!(resolve_at(&c, at).unwrap(), invite);
        let t = Instant::now();
        while offer.state() == OfferState::Waiting && t.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(offer.state(), OfferState::Taken);
        // Used up: nothing answers any more.
        assert!(resolve_at(&c, at).is_err());
    }

    /// One wrong try from `ip`: the magic and a hello-sized frame that is not the code's.
    fn wrong_try(ip: [u8; 4], port: u16) {
        let mut s = connect_from(ip, port);
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(MAGIC).unwrap();
        write_frame(&mut s, &[7u8; HELLO_FRAME]).unwrap();
        let mut buf = Vec::new();
        let _ = s.read_to_end(&mut buf);
    }

    #[test]
    fn a_neighbours_wrong_tries_shut_out_only_the_neighbour() {
        let offer = PairOffer::start("freespeak-invite:XYZ", Duration::from_secs(30)).unwrap();
        let c = parse(offer.words()).unwrap();
        // Junk frames that are no hello at all are not tries, however many.
        for _ in 0..MAX_WRONG_TRIES * 2 {
            let mut s = connect_from([127, 0, 0, 1], c.port);
            s.write_all(MAGIC).unwrap();
            write_frame(&mut s, b"junk").unwrap();
            let mut buf = Vec::new();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let _ = s.read_to_end(&mut buf);
        }
        // Five wrong tries from 127.0.0.1 close the code to that address only.
        for _ in 0..MAX_WRONG_TRIES {
            wrong_try([127, 0, 0, 1], c.port);
        }
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(offer.state(), OfferState::Waiting);
        assert!(exchange(&c.key(), connect_from([127, 0, 0, 1], c.port)).is_err(), "the guessing address is no longer answered");
        // The real computer, at another address, still gets the invite.
        assert_eq!(exchange(&c.key(), connect_from([127, 0, 0, 2], c.port)).unwrap(), "freespeak-invite:XYZ");
        assert_eq!(settle(&offer, 3), OfferState::Taken);
    }

    #[test]
    fn too_many_wrong_tries_in_all_close_the_code() {
        let offer = PairOffer::start("freespeak-invite:XYZ", Duration::from_secs(60)).unwrap();
        let c = parse(offer.words()).unwrap();
        let addresses = MAX_TOTAL_WRONG.div_ceil(MAX_WRONG_TRIES) as u8;
        for a in 0..addresses {
            for _ in 0..MAX_WRONG_TRIES {
                wrong_try([127, 0, 1, a + 1], c.port);
            }
        }
        assert_eq!(settle(&offer, 3), OfferState::TooManyTries);
        let at = SocketAddr::from((Ipv4Addr::LOCALHOST, c.port));
        assert!(resolve_at(&c, at).is_err(), "even the right code is refused once closed");
    }

    #[test]
    fn a_silent_connection_does_not_hold_up_the_real_computer() {
        let offer = PairOffer::start("freespeak-invite:XYZ", Duration::from_secs(30)).unwrap();
        let c = parse(offer.words()).unwrap();
        let key = c.key();
        // Silent connections from one neighbour, held open past any one exchange's start.
        let _held: Vec<TcpStream> = (0..MAX_OPEN * 2).map(|_| connect_from([127, 0, 0, 3], c.port)).collect();
        std::thread::sleep(Duration::from_millis(300));
        let t = Instant::now();
        assert_eq!(exchange(&key, connect_from([127, 0, 0, 4], c.port)).unwrap(), "freespeak-invite:XYZ");
        assert!(t.elapsed() < EXCHANGE_TIME, "the computer waited for the silent ones: {:?}", t.elapsed());
    }

    #[test]
    fn a_stray_connection_is_not_a_guess_and_garbage_is_refused() {
        let offer = PairOffer::start("freespeak-invite:XYZ", Duration::from_secs(30)).unwrap();
        let c = parse(offer.words()).unwrap();
        let at = SocketAddr::from((Ipv4Addr::LOCALHOST, c.port));
        for _ in 0..(MAX_WRONG_TRIES + 2) {
            let mut s = TcpStream::connect(at).unwrap();
            let _ = s.write_all(b"GET / HTTP/1.1\r\n\r\n");
        }
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(offer.state(), OfferState::Waiting, "port scans do not close the code");
        // An oversized frame after the magic is refused without the invite.
        let mut s = TcpStream::connect(at).unwrap();
        s.write_all(MAGIC).unwrap();
        s.write_all(&(u32::MAX).to_be_bytes()).unwrap();
        let mut buf = Vec::new();
        s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let _ = s.read_to_end(&mut buf);
        assert!(buf.is_empty());
        assert_eq!(resolve_at(&c, at).unwrap(), "freespeak-invite:XYZ");
    }

    /// A fake phone that answers any hello with `reply`.
    fn fake_phone(reply: Vec<u8>) -> SocketAddr {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let at = l.local_addr().unwrap();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = l.accept() {
                let mut m = [0u8; 8];
                let _ = s.read_exact(&mut m);
                let _ = read_frame(&mut s, Instant::now() + EXCHANGE_TIME, None);
                let _ = write_frame(&mut s, &reply);
            }
        });
        at
    }

    #[test]
    fn a_device_that_knows_the_code_still_cannot_hand_over_anything_but_an_invite() {
        let c = code(3);
        let key = c.key();
        for bad in ["https://evil.example/", "freespeak-invite:ok\u{1b}[2J", "freespeak-invite:a\nfreespeak-friend:b"] {
            let at = fake_phone(seal(&key, bad.as_bytes(), INVITE_AD).unwrap());
            assert!(resolve_at(&c, at).is_err(), "{bad:?} was taken");
        }
        // Its own hello sent back (a reflection) is not an invite either.
        let at = fake_phone(seal(&key, HELLO, MAGIC).unwrap());
        assert!(resolve_at(&c, at).is_err());
        // Nor is a reply sealed under another code's key.
        let at = fake_phone(seal(&code(4).key(), b"freespeak-invite:XYZ", INVITE_AD).unwrap());
        assert!(resolve_at(&c, at).is_err());
    }

    #[test]
    fn a_watcher_who_replays_a_hello_gets_nothing_readable_and_the_code_is_spent() {
        let invite = "freespeak-friend:SECRET";
        let offer = PairOffer::start(invite, Duration::from_secs(30)).unwrap();
        let c = parse(offer.words()).unwrap();
        let at = SocketAddr::from((Ipv4Addr::LOCALHOST, c.port));
        // A hello as it crossed the network, replayed by someone who does not know the code.
        let hello = seal(&c.key(), HELLO, MAGIC).unwrap();
        let mut s = TcpStream::connect(at).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        s.write_all(MAGIC).unwrap();
        write_frame(&mut s, &hello).unwrap();
        let reply = read_frame(&mut s, Instant::now() + EXCHANGE_TIME, None).unwrap();
        assert!(!reply.windows(6).any(|w| w == b"SECRET"), "the invite crossed readable");
        // Its answer spends the code: nothing answers a second time.
        s.write_all(&[ACK]).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(offer.state(), OfferState::Taken);
        assert!(resolve_at(&c, at).is_err());
    }

    /// Waits for `offer` to stop waiting, or `secs` seconds.
    fn settle(offer: &PairOffer, secs: u64) -> OfferState {
        let t = Instant::now();
        while offer.state() == OfferState::Waiting && t.elapsed() < Duration::from_secs(secs) {
            std::thread::sleep(Duration::from_millis(20));
        }
        offer.state()
    }

    #[test]
    fn a_computer_that_drops_before_its_answer_leaves_the_code_for_another_try() {
        let invite = "freespeak-invite:XYZ";
        let offer = PairOffer::start(invite, Duration::from_secs(30)).unwrap();
        let c = parse(offer.words()).unwrap();
        let at = SocketAddr::from((Ipv4Addr::LOCALHOST, c.port));
        let key = c.key();
        for _ in 0..MAX_WRONG_TRIES + 1 {
            // The right hello, the reply read, then gone without the answer: not Taken, and
            // not a wrong try either.
            let mut s = TcpStream::connect(at).unwrap();
            s.write_all(MAGIC).unwrap();
            write_frame(&mut s, &seal(&key, HELLO, MAGIC).unwrap()).unwrap();
            let _ = read_frame(&mut s, Instant::now() + Duration::from_secs(10), None).unwrap();
        }
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(offer.state(), OfferState::Waiting);
        assert_eq!(resolve_at(&c, at).unwrap(), invite);
        assert_eq!(settle(&offer, 3), OfferState::Taken);
    }

    #[test]
    fn a_device_that_drips_bytes_cannot_hold_the_code() {
        let invite = "freespeak-invite:XYZ";
        let offer = PairOffer::start(invite, Duration::from_secs(60)).unwrap();
        let c = parse(offer.words()).unwrap();
        let at = SocketAddr::from((Ipv4Addr::LOCALHOST, c.port));
        // The offer stretches its key first; so does this, so the offer is listening after.
        let _ = c.key();
        // One byte at a time, each well inside any single read's timeout.
        let mut slow = TcpStream::connect(at).unwrap();
        let dripper = std::thread::spawn(move || {
            for b in MAGIC.iter() {
                if slow.write_all(&[*b]).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(600));
            }
        });
        // Its magic alone would take 4.8 s: once the exchange time is over it is let go, and
        // the right computer (whose own wait is that long) gets through.
        std::thread::sleep(EXCHANGE_TIME + Duration::from_millis(300));
        assert_eq!(resolve_at(&c, at).unwrap(), invite);
        let _ = dripper.join();
    }

    #[test]
    fn only_a_home_or_office_network_makes_a_code() {
        for ok in [[192, 168, 1, 5], [10, 0, 0, 2], [172, 16, 4, 1], [172, 31, 255, 1]] {
            assert!(on_home_network(Ipv4Addr::from(ok)), "{ok:?}");
        }
        // 464XLAT on mobile data, carrier NAT, a public address, a link-local one.
        for bad in [[192, 0, 0, 4], [100, 64, 0, 1], [100, 127, 3, 9], [8, 8, 8, 8], [169, 254, 1, 1], [127, 0, 0, 1]] {
            assert!(!on_home_network(Ipv4Addr::from(bad)), "{bad:?}");
        }
    }

    #[test]
    fn expired_and_cancelled_codes_stop() {
        // The key is stretched first, which a debug build takes its time over: wait for it.
        let settled = |o: &PairOffer| {
            let t = Instant::now();
            while o.state() == OfferState::Waiting && t.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(50));
            }
            o.state()
        };
        let offer = PairOffer::start("freespeak-invite:XYZ", Duration::from_millis(300)).unwrap();
        assert_eq!(settled(&offer), OfferState::Expired);
        let offer = PairOffer::start("freespeak-invite:XYZ", Duration::from_secs(30)).unwrap();
        offer.cancel();
        assert_eq!(settled(&offer), OfferState::Cancelled);
    }
}
