//! A QR code any phone camera opens: a link to a small page this device serves on its Wi-Fi.
//!
//! Many camera apps open only `http(s)` links and send anything else (a `freespeak-friend:`
//! invite) to a web search. So the QR holds `http://<this device's LAN address>:<port>/<path>`,
//! with a 128-bit random path. The page there has an "Open in FreeSpeak" link that hands the
//! invite to the app, and the invite as text to copy. Nothing leaves the local network; the
//! page answers only its own path, for as long as the code shows (or [`DEFAULT_TTL`]).
//!
//! The page is plain http on the Wi-Fi, so anyone on that network who watches its traffic
//! can read the invite. It therefore serves only a one-time invite ([`ONE_TIME_TTL_SECS`]),
//! never a hub's reusable one: someone who reads it can at most race the phone for that
//! one use, and the phone then fails to join where the person can see it.

use std::io::{Read, Write};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::error::{Error, Result};

/// How long a page answers.
pub const DEFAULT_TTL: Duration = Duration::from_secs(ONE_TIME_TTL_SECS);
/// How long the one-time hub invite a page serves lasts.
pub const ONE_TIME_TTL_SECS: u64 = 15 * 60;
/// The first of the sixteen ports a page may use.
pub const BASE_PORT: u16 = 7460;
/// The most a request may be: a phone's GET with its headers is well under this.
const MAX_REQUEST: usize = 8 * 1024;
/// Connections answered at once; more are closed until one ends.
const MAX_OPEN: usize = 32;
/// Connections one address may have open at once, so one neighbour cannot take them all.
const MAX_PER_SOURCE: usize = 2;
/// The whole of one request, however slowly it drips in.
const REQUEST_DEADLINE: Duration = Duration::from_secs(3);
/// Each read waits at most this, so a connection notices its deadline and a stop.
const READ_STEP: Duration = Duration::from_millis(200);
/// Once the page has been fetched, it answers for at most this long more: a browser may ask
/// twice, but a link someone else saw on the network does not stay usable.
const AFTER_FIRST_FETCH: Duration = Duration::from_secs(30);

/// What the page says, in the person's language.
#[derive(Clone, Debug)]
pub struct PageText {
    /// The page's heading, such as "FreeSpeak invite".
    pub heading: String,
    /// The link's label, such as "Open in FreeSpeak".
    pub button: String,
    /// The line above the invite text, such as "Or copy this invite into FreeSpeak:".
    pub hint: String,
}

/// A page serving one invite. Dropping it stops the page.
pub struct QrPage {
    url: String,
    stop: Arc<AtomicBool>,
}

impl QrPage {
    /// Serves `invite` (a one-time `freespeak-invite:` or `freespeak-friend:` text) for
    /// `ttl`. Fails for an invite that works more than once, when this device is not on a
    /// local network, or when no page port is free.
    pub fn start(invite: &str, text: &PageText, ttl: Duration) -> Result<QrPage> {
        let prefix = [crate::invite::INVITE_PREFIX, crate::roster::FRIEND_INVITE_PREFIX].into_iter().find(|p| invite.starts_with(p));
        let one_use = prefix.is_some_and(|p| crate::Invite::parse_prefixed(invite, p).is_ok_and(|i| i.max_uses == 1));
        if !one_use || invite.chars().any(char::is_control) {
            return Err(Error::invite("only an invite can be shown as a web link"));
        }
        let ip = crate::pair_code::local_ipv4()?;
        let (listener, port) = (0..16u16)
            .find_map(|i| TcpListener::bind((Ipv4Addr::UNSPECIFIED, BASE_PORT + i)).ok().map(|l| (l, BASE_PORT + i)))
            .ok_or_else(|| Error::invite("no web link port is free on this device"))?;
        listener.set_nonblocking(true)?;
        let path = format!("/{}", crate::roster::hex16(&crate::identity::random_bytes::<16>()?));
        let url = format!("http://{ip}:{port}{path}");
        let page = Arc::new(page(invite, text));
        let stop = Arc::new(AtomicBool::new(false));
        let sp = stop.clone();
        std::thread::Builder::new().name("freespeak-qr-page".into()).spawn(move || {
            let mut end = Instant::now() + ttl;
            // Open connections per source address.
            let open: Arc<Mutex<HashMap<IpAddr, usize>>> = Arc::default();
            let fetched = Arc::new(AtomicBool::new(false));
            let mut cut = false;
            while !sp.load(Ordering::Acquire) && Instant::now() < end {
                if !cut && fetched.load(Ordering::Acquire) {
                    cut = true;
                    end = end.min(Instant::now() + AFTER_FIRST_FETCH);
                }
                match listener.accept() {
                    // A slow client gets its own thread, so it cannot hold up the phone that
                    // scanned; and each address gets only a few, so one neighbour holding
                    // connections open leaves room for the phone.
                    Ok((s, from)) => {
                        let ip = from.ip();
                        if !take_slot(&open, ip) {
                            continue;
                        }
                        let (page, path, open, stop, fetched) = (page.clone(), path.clone(), open.clone(), sp.clone(), fetched.clone());
                        let spawned = std::thread::Builder::new().name("freespeak-qr-request".into()).spawn({
                            let open = open.clone();
                            move || {
                                if answer(s, &path, &page, &stop) {
                                    fetched.store(true, Ordering::Release);
                                }
                                give_slot(&open, ip);
                            }
                        });
                        if spawned.is_err() {
                            give_slot(&open, ip);
                        }
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
        })?;
        Ok(QrPage { url, stop })
    }

    /// The link to put in the QR code.
    pub fn url(&self) -> &str {
        &self.url
    }
}

/// Counts a connection from `ip`, if it and the page have room for one.
fn take_slot(open: &Mutex<HashMap<IpAddr, usize>>, ip: IpAddr) -> bool {
    let mut open = open.lock().unwrap_or_else(|e| e.into_inner());
    if open.values().sum::<usize>() >= MAX_OPEN || open.get(&ip).is_some_and(|&n| n >= MAX_PER_SOURCE) {
        return false;
    }
    *open.entry(ip).or_insert(0) += 1;
    true
}

fn give_slot(open: &Mutex<HashMap<IpAddr, usize>>, ip: IpAddr) {
    let mut open = open.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(n) = open.get_mut(&ip) {
        *n -= 1;
        if *n == 0 {
            open.remove(&ip);
        }
    }
}

impl Drop for QrPage {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

fn page(invite: &str, t: &PageText) -> Vec<u8> {
    let (inv, h) = (escape(invite), escape(&t.heading));
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
<title>{h}</title><style>body{{font-family:sans-serif;margin:24px;max-width:36em;line-height:1.5}}\
a{{display:block;text-align:center;padding:16px;margin:24px 0;border-radius:8px;background:#3d7a5a;color:#fff;font-size:1.25em;text-decoration:none}}\
code{{display:block;word-break:break-all;padding:12px;background:#eee;border-radius:6px;user-select:all}}</style></head>\
<body><h1>{h}</h1><a href=\"{inv}\">{}</a><p>{}</p><code>{inv}</code></body></html>",
        escape(&t.button),
        escape(&t.hint),
    );
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
Referrer-Policy: no-referrer\r\nX-Robots-Tag: noindex\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\n\
Connection: close\r\n\r\n",
        body.len()
    );
    [head.into_bytes(), body.into_bytes()].concat()
}

/// Same length and same bytes, without stopping at the first difference.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Reads one request and answers it: the page for its own path, 404 for anything else.
/// True when it sent the page.
fn answer(mut s: TcpStream, path: &str, page: &[u8], stop: &AtomicBool) -> bool {
    let deadline = Instant::now() + REQUEST_DEADLINE;
    let _ = s.set_nonblocking(false);
    let _ = s.set_read_timeout(Some(READ_STEP));
    let _ = s.set_write_timeout(Some(REQUEST_DEADLINE));
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        if stop.load(Ordering::Acquire) || Instant::now() >= deadline || buf.len() > MAX_REQUEST {
            return false;
        }
        match s.read(&mut chunk) {
            Ok(0) => return false,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => return false,
        }
    }
    let line = buf.split(|&b| b == b'\r').next().unwrap_or_default();
    let mut parts = line.split(|&b| b == b' ');
    let ours = parts.next() == Some(b"GET") && parts.next().is_some_and(|p| same(p, path.as_bytes()));
    if ours {
        s.write_all(page).is_ok()
    } else {
        let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real invite that works `uses` times.
    fn invite(uses: u32) -> String {
        let host = crate::identity::DeviceIdentity::generate(true, "host").unwrap();
        crate::Invite::issue(&host, "192.168.1.2:7000", ONE_TIME_TTL_SECS, uses, crate::invite::now_unix()).unwrap().to_string_token()
    }

    fn text() -> PageText {
        PageText { heading: "FreeSpeak <invite>".into(), button: "Open in FreeSpeak".into(), hint: "Or copy:".into() }
    }

    fn get(port: u16, request: &[u8]) -> String {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let _ = s.write_all(request);
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        String::from_utf8_lossy(&out).into_owned()
    }

    /// Whether the page at `path` still answers. Tests run side by side share the sixteen
    /// ports, so a port can be another test's page by now: only this path counts.
    fn serves(port: u16, path: &str) -> bool {
        let Ok(mut s) = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(1)) else {
            return false;
        };
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let _ = s.write_all(format!("GET {path} HTTP/1.1\r\n\r\n").as_bytes());
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        out.starts_with(b"HTTP/1.1 200")
    }

    /// Waits up to `limit` for the page at `path` to stop answering.
    fn stops_within(port: u16, path: &str, limit: Duration) -> bool {
        let t = Instant::now();
        while serves(port, path) {
            if t.elapsed() > limit {
                return false;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        true
    }

    fn parts(url: &str) -> (u16, String) {
        let rest = url.strip_prefix("http://").unwrap();
        let (host, path) = rest.split_at(rest.find('/').unwrap());
        (host.rsplit(':').next().unwrap().parse().unwrap(), path.to_owned())
    }

    #[test]
    fn its_own_path_gets_the_page_and_nothing_else_does() {
        let invite = &invite(1);
        let p = QrPage::start(invite, &text(), Duration::from_secs(30)).unwrap();
        assert!(p.url().starts_with("http://"), "{}", p.url());
        let (port, path) = parts(p.url());
        assert_eq!(path.len(), 33, "128 random bits");
        let ok = get(port, format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes());
        assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
        assert!(ok.contains(&format!("href=\"{invite}\"")) && ok.contains("Cache-Control: no-store"));
        assert!(ok.contains("FreeSpeak &lt;invite&gt;") && !ok.contains("<invite>"), "page text is escaped");
        for bad in [
            "GET / HTTP/1.1\r\n\r\n".to_owned(),
            format!("GET {}x HTTP/1.1\r\n\r\n", path),
            format!("GET {} HTTP/1.1\r\n\r\n", &path[..path.len() - 1]),
            format!("POST {path} HTTP/1.1\r\n\r\n"),
            format!("GET {path}?x HTTP/1.1\r\n\r\n"),
        ] {
            let r = get(port, bad.as_bytes());
            assert!(r.starts_with("HTTP/1.1 404") && !r.contains(invite.as_str()), "{bad:?} got {r}");
        }
    }

    #[test]
    fn a_huge_or_silent_request_gets_nothing_and_does_not_block_the_page() {
        let p = QrPage::start(&invite(1), &text(), Duration::from_secs(30)).unwrap();
        let (port, path) = parts(p.url());
        let huge = vec![b'A'; MAX_REQUEST * 2];
        assert!(!get(port, &huge).contains("freespeak-invite:"));
        // Slow clients that say nothing hold no one up.
        let _silent: Vec<TcpStream> = (0..MAX_OPEN).filter_map(|_| TcpStream::connect((Ipv4Addr::LOCALHOST, port)).ok()).collect();
        std::thread::sleep(Duration::from_millis(300));
        let t = Instant::now();
        let mut r = String::new();
        while !r.starts_with("HTTP/1.1 200") && t.elapsed() < Duration::from_secs(8) {
            r = get(port, format!("GET {path} HTTP/1.1\r\n\r\n").as_bytes());
        }
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");
    }

    #[test]
    fn only_an_invite_is_served_and_a_stopped_page_is_gone() {
        // A hub's reusable invite is never put on plain http: only a one-time one.
        let reusable = invite(8);
        for bad in ["https://evil.example/", "freespeak-invite:a\nb", "javascript:alert(1)", reusable.as_str()] {
            assert!(QrPage::start(bad, &text(), Duration::from_secs(30)).is_err(), "{bad:?}");
        }
        let p = QrPage::start(&invite(1), &text(), Duration::from_secs(30)).unwrap();
        let (port, path) = parts(p.url());
        assert!(serves(port, &path));
        drop(p);
        assert!(stops_within(port, &path, Duration::from_secs(3)), "the page still answered after it was dropped");
    }

    /// Another device on the Wi-Fi holding connections open takes only its own few.
    #[test]
    fn a_neighbour_holding_connections_open_does_not_starve_the_phone() {
        use crate::pair_code::connect_from;
        let p = QrPage::start(&invite(1), &text(), Duration::from_secs(30)).unwrap();
        let (port, path) = parts(p.url());
        // The neighbour, 127.0.0.2, opens far more than its share and says nothing.
        let _held: Vec<TcpStream> = (0..MAX_OPEN * 2).map(|_| connect_from([127, 0, 0, 2], port)).collect();
        std::thread::sleep(Duration::from_millis(300));
        let t = Instant::now();
        let mut s = connect_from([127, 0, 0, 1], port);
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(format!("GET {path} HTTP/1.1\r\n\r\n").as_bytes()).unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        assert!(out.starts_with(b"HTTP/1.1 200"), "{}", String::from_utf8_lossy(&out));
        assert!(t.elapsed() < REQUEST_DEADLINE, "the phone waited for the neighbour: {:?}", t.elapsed());
    }


    #[test]
    fn a_slow_drip_client_is_cut_off_at_its_deadline() {
        let p = QrPage::start(&invite(1), &text(), Duration::from_secs(30)).unwrap();
        let (port, path) = parts(p.url());
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let t = Instant::now();
        let request = format!("GET {path} HTTP/1.1\r\nX: ");
        for b in request.bytes().chain(std::iter::repeat(b'a')) {
            if s.write_all(&[b]).is_err() || t.elapsed() > REQUEST_DEADLINE * 3 {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(t.elapsed() < REQUEST_DEADLINE * 3, "a dripping client was served for {:?}", t.elapsed());
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        assert!(!String::from_utf8_lossy(&out).contains("freespeak-invite:"));
    }

    #[test]
    fn the_page_closes_soon_after_its_first_fetch() {
        let p = QrPage::start(&invite(1), &text(), Duration::from_secs(600)).unwrap();
        let (port, path) = parts(p.url());
        assert!(get(port, format!("GET {path} HTTP/1.1\r\n\r\n").as_bytes()).starts_with("HTTP/1.1 200"));
        // A second fetch (a browser asking twice) still works for a moment.
        assert!(get(port, format!("GET {path} HTTP/1.1\r\n\r\n").as_bytes()).starts_with("HTTP/1.1 200"));
        assert!(stops_within(port, &path, AFTER_FIRST_FETCH + Duration::from_secs(5)), "the page kept answering");
    }

    #[test]
    fn an_expired_page_stops_answering() {
        let p = QrPage::start(&invite(1), &text(), Duration::from_millis(200)).unwrap();
        let (port, path) = parts(p.url());
        assert!(stops_within(port, &path, Duration::from_secs(3)), "the page answered past its time");
    }
}
