//! Localhost WebSocket and newline-delimited JSON for the bot API.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crossbeam_channel::{bounded, unbounded, Receiver, Sender, TryRecvError};

use crate::json::Json;
use crate::sha1;
use freespeak_core::base64;

pub enum ApiReq {
    Send { room_id: u32, text: String },
    SendCard {
        room_id: u32,
        text: String,
        title: String,
        description: String,
        color: Option<u32>,
    },
    JoinRoom { room_id: u32 },
    StartVoice,
    Register { commands: Vec<freespeak_core::RegisteredCommand> },
}

/// True when `given` is the API token. Takes the same time whatever the
/// first difference is, so the token cannot be guessed a byte at a time.
fn token_matches(token: &str, given: &str) -> bool {
    let (a, b) = (token.as_bytes(), given.as_bytes());
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= (a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0)) as usize;
    }
    diff == 0 && !a.is_empty()
}

/// Most API clients connected at once (each has a thread).
const MAX_CLIENTS: usize = 32;
/// Most events waiting for one client; one that falls this far behind is let go.
const MAX_QUEUED: usize = 1024;
/// A client that takes no bytes for this long is let go.
const WRITE_WAIT: Duration = Duration::from_secs(10);

/// Bind a localhost listener and accept API clients. Non-loopback peers are
/// refused, and so is a client that does not present `token`: another
/// program of the same user must not be able to drive the bot or read what
/// it hears just because it can reach the port.
pub fn serve_ws(
    listener: TcpListener,
    token: Arc<str>,
    req_tx: Sender<ApiReq>,
    ev_rx: Receiver<String>,
    stop: Arc<AtomicBool>,
) -> std::io::Result<()> {
    let _ = listener.set_nonblocking(true);
    let mut outs: Vec<Sender<String>> = Vec::new();
    // Clients join the fan-out only once their token is checked.
    let (join_tx, join_rx) = unbounded::<Sender<String>>();
    let clients = Arc::new(AtomicUsize::new(0));
    // Fan incoming events to connected clients.
    let ev_rx = ev_rx;
    while !stop.load(Ordering::SeqCst) {
        outs.extend(join_rx.try_iter());
        while let Ok(line) = ev_rx.try_recv() {
            // A full queue is a client that stopped reading: dropping its sender ends it.
            outs.retain(|tx| tx.try_send(line.clone()).is_ok());
        }
        match listener.accept() {
            Ok((stream, addr)) => {
                if !addr.ip().is_loopback() || clients.load(Ordering::SeqCst) >= MAX_CLIENTS {
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    continue;
                }
                clients.fetch_add(1, Ordering::SeqCst);
                let req_tx = req_tx.clone();
                let token = token.clone();
                let (join_tx, clients) = (join_tx.clone(), clients.clone());
                thread::spawn(move || {
                    if let Err(e) = handle_client(stream, &token, req_tx, &join_tx) {
                        eprintln!("bot api client: {e}");
                    }
                    clients.fetch_sub(1, Ordering::SeqCst);
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50));
            }
            Err(_) => {
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
    Ok(())
}

/// An authenticated client's place in the fan-out.
fn subscribe(join: &Sender<Sender<String>>) -> Receiver<String> {
    let (tx, rx) = bounded(MAX_QUEUED);
    let _ = join.send(tx);
    rx
}

/// Hand `write` every waiting event; an error once the fan-out has let this client go.
fn flush(out_rx: &Receiver<String>, mut write: impl FnMut(&str) -> std::io::Result<()>) -> std::io::Result<()> {
    loop {
        match out_rx.try_recv() {
            Ok(msg) => write(&msg)?,
            Err(TryRecvError::Empty) => return Ok(()),
            Err(TryRecvError::Disconnected) => return Err(refused("the client fell behind")),
        }
    }
}

fn handle_client(
    mut stream: TcpStream,
    token: &str,
    req_tx: Sender<ApiReq>,
    join: &Sender<Sender<String>>,
) -> std::io::Result<()> {
    let _ = stream.set_nodelay(true);
    stream.set_read_timeout(Some(Duration::from_millis(200)))?;
    stream.set_write_timeout(Some(WRITE_WAIT))?;
    let mut peek = [0u8; 4];
    let n = stream.peek(&mut peek).unwrap_or_default();
    if (n >= 3 && &peek[..3] == b"GET") || (n >= 4 && &peek[..4] == b"GET ") {
        ws_handshake_and_loop(&mut stream, token, req_tx, join)
    } else if n >= 1 && peek[0] == b'{' {
        ndjson_loop(&mut stream, token, req_tx, join)
    } else {
        // Line mode carries JSON objects and nothing else. A web page can make
        // a browser send an HTTP request here (POST and the rest), and its
        // body must never be read as commands.
        Err(refused("the bot API speaks WebSocket or JSON lines"))
    }
}

/// Longest line or header block read from an API client.
const MAX_LINE: u64 = 256 * 1024;
const MAX_HEADER_LINES: usize = 64;

fn refused(why: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, why.to_string())
}

/// `read_line` with a ceiling, so a client cannot make the host buffer without end.
fn read_line_bounded(reader: &mut BufReader<TcpStream>, line: &mut String) -> std::io::Result<usize> {
    let n = reader.by_ref().take(MAX_LINE).read_line(line)?;
    if n as u64 >= MAX_LINE && !line.ends_with('\n') {
        return Err(refused("line is too long"));
    }
    Ok(n)
}

/// True for the names a local client uses for this machine.
fn loopback_host(value: &str) -> bool {
    let v = value.trim().to_ascii_lowercase();
    let host = if let Some(rest) = v.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        v.rsplit_once(':').map(|(h, p)| if p.bytes().all(|b| b.is_ascii_digit()) { h } else { v.as_str() }).unwrap_or(v.as_str())
    };
    host == "localhost" || host == "::1" || host.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| ip.is_loopback())
}

fn ndjson_loop(
    stream: &mut TcpStream,
    token: &str,
    req_tx: Sender<ApiReq>,
    join: &Sender<Sender<String>>,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    // The first line must be {"op":"auth","token":"..."}. Until it is, the
    // client is told nothing and nothing it sends is acted on.
    let mut line = String::new();
    let started = std::time::Instant::now();
    loop {
        line.clear();
        match read_line_bounded(&mut reader, &mut line) {
            Ok(0) => return Ok(()),
            Ok(_) => break,
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock => {
                if started.elapsed() > Duration::from_secs(10) {
                    return Err(refused("no token was presented"));
                }
            }
            Err(e) => return Err(e),
        }
    }
    let given = Json::parse(line.trim())
        .filter(|j| j.get("op").and_then(|v| v.as_str()) == Some("auth"))
        .and_then(|j| j.get("token").and_then(|v| v.as_str()).map(str::to_owned));
    if !given.is_some_and(|g| token_matches(token, &g)) {
        let no = Json::obj(vec![("op", Json::s("hello")), ("ok", Json::b(false)), ("error", Json::s("token required"))]);
        let _ = writeln!(stream, "{}", no.encode());
        return Err(refused("the bot API token was missing or wrong"));
    }
    let out_rx = subscribe(join);
    let hello = Json::obj(vec![
        ("op", Json::s("hello")),
        ("ok", Json::b(true)),
        ("protocol", Json::s("freespeak-bot-api/1")),
    ]);
    writeln!(stream, "{}", hello.encode())?;
    loop {
        flush(&out_rx, |msg| writeln!(stream, "{msg}"))?;
        line.clear();
        match read_line_bounded(&mut reader, &mut line) {
            Ok(0) => break,
            Ok(_) => {
                if let Some(req) = parse_req(line.trim()) {
                    if req_tx.send(req).is_err() {
                        break;
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn ws_handshake_and_loop(
    stream: &mut TcpStream,
    token: &str,
    req_tx: Sender<ApiReq>,
    join: &Sender<Sender<String>>,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut headers = String::new();
    let mut lines = 0usize;
    let mut authorized = false;
    loop {
        let mut line = String::new();
        let n = read_line_bounded(&mut reader, &mut line)?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        lines += 1;
        if lines > MAX_HEADER_LINES || headers.len() as u64 + line.len() as u64 > MAX_LINE {
            return Err(refused("too many request headers"));
        }
        headers.push_str(&line);
    }
    let mut key = None;
    let mut host_ok = None;
    for line in headers.lines() {
        let (k, v) = match line.split_once(':') {
            Some(p) => p,
            None => continue,
        };
        if k.eq_ignore_ascii_case("Authorization") {
            authorized = v.trim().strip_prefix("Bearer ").is_some_and(|g| token_matches(token, g.trim()));
        } else if k.eq_ignore_ascii_case("Sec-WebSocket-Key") {
            key = Some(v.trim().to_string());
        } else if k.eq_ignore_ascii_case("Origin") {
            // Browsers always name the page that opened a WebSocket. A bot is a
            // local program and sends no Origin, so any Origin means a web page
            // is trying to drive the bot API.
            let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
            return Err(refused("the bot API does not accept connections from web pages"));
        } else if k.eq_ignore_ascii_case("Host") {
            host_ok = Some(loopback_host(v));
        }
    }
    // A name that only resolves to this machine (DNS rebinding) is not this machine's name.
    if host_ok == Some(false) {
        let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
        return Err(refused("the bot API is reached as localhost only"));
    }
    if !authorized {
        let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Bearer\r\nContent-Length: 0\r\n\r\n");
        return Err(refused("the bot API token was missing or wrong"));
    }
    let key = key.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "missing WS key"))?;
    let accept = ws_accept(&key);
    let resp = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    stream.write_all(resp.as_bytes())?;
    let hello = Json::obj(vec![
        ("op", Json::s("hello")),
        ("ok", Json::b(true)),
        ("protocol", Json::s("freespeak-bot-api/1")),
    ]);
    write_ws_text(stream, &hello.encode())?;
    // Nothing that happened before the token was checked is passed on.
    let out_rx = subscribe(join);
    loop {
        flush(&out_rx, |msg| write_ws_text(stream, msg))?;
        match read_ws_text(&mut reader) {
            Ok(Some(text)) => {
                if let Some(req) = parse_req(&text) {
                    if req_tx.send(req).is_err() {
                        break;
                    }
                }
            }
            Ok(None) => {}
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(_) => break,
        }
    }
    Ok(())
}

fn ws_accept(key: &str) -> String {
    const MAGIC: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
    let mut src = String::with_capacity(key.len() + MAGIC.len());
    src.push_str(key);
    src.push_str(MAGIC);
    let digest = sha1::sha1(src.as_bytes());
    base64::encode(&digest)
}

fn write_ws_text(stream: &mut TcpStream, text: &str) -> std::io::Result<()> {
    let data = text.as_bytes();
    let mut hdr = Vec::new();
    hdr.push(0x81);
    if data.len() < 126 {
        hdr.push(data.len() as u8);
    } else if data.len() < 65536 {
        hdr.push(126);
        hdr.extend_from_slice(&(data.len() as u16).to_be_bytes());
    } else {
        hdr.push(127);
        hdr.extend_from_slice(&(data.len() as u64).to_be_bytes());
    }
    stream.write_all(&hdr)?;
    stream.write_all(data)?;
    Ok(())
}

/// A frame that has begun must arrive whole within this.
const FRAME_REST_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Fill `buf`, waiting through the socket's short read timeouts: the frame
/// has begun, and giving up partway would lose the bytes already read and
/// leave the stream out of step. Gives up only after [`FRAME_REST_WAIT`].
fn read_rest(reader: &mut BufReader<TcpStream>, buf: &mut [u8]) -> std::io::Result<()> {
    let start = std::time::Instant::now();
    let mut got = 0;
    while got < buf.len() {
        match reader.read(&mut buf[got..]) {
            Ok(0) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => got += n,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => {
                if start.elapsed() > FRAME_REST_WAIT {
                    return Err(e);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn read_ws_text(reader: &mut BufReader<TcpStream>) -> std::io::Result<Option<String>> {
    // Only before a frame's first byte does a timeout mean "nothing yet".
    let mut hdr = [0u8; 2];
    match reader.read(&mut hdr[..1]) {
        Ok(0) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock => {
            return Ok(None);
        }
        Err(e) => return Err(e),
    }
    read_rest(reader, &mut hdr[1..])?;
    let opcode = hdr[0] & 0x0F;
    let masked = hdr[1] & 0x80 != 0;
    let mut len = (hdr[1] & 0x7F) as u64;
    if len == 126 {
        let mut b = [0u8; 2];
        read_rest(reader, &mut b)?;
        len = u16::from_be_bytes(b) as u64;
    } else if len == 127 {
        let mut b = [0u8; 8];
        read_rest(reader, &mut b)?;
        len = u64::from_be_bytes(b);
    }
    let mut mask = [0u8; 4];
    if masked {
        read_rest(reader, &mut mask)?;
    }
    if len > 1_000_000 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "frame too large"));
    }
    let mut data = vec![0u8; len as usize];
    read_rest(reader, &mut data)?;
    if masked {
        for (i, b) in data.iter_mut().enumerate() {
            *b ^= mask[i % 4];
        }
    }
    if opcode == 0x8 {
        return Err(std::io::Error::new(std::io::ErrorKind::ConnectionAborted, "close"));
    }
    if opcode == 0x9 {
        // ping; ignore
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&data).into_owned()))
}

pub fn parse_req(line: &str) -> Option<ApiReq> {
    let j = Json::parse(line)?;
    let op = j.get("op")?.as_str()?;
    match op {
        "send" => Some(ApiReq::Send {
            room_id: j.get("room_id").and_then(|v| v.as_i64()).unwrap_or(1) as u32,
            text: j.get("text")?.as_str()?.to_string(),
        }),
        "join_room" => Some(ApiReq::JoinRoom {
            room_id: j.get("room_id")?.as_i64()? as u32,
        }),
        "start_voice" => Some(ApiReq::StartVoice),
        "send_card" => Some(ApiReq::SendCard {
            room_id: j.get("room_id").and_then(|v| v.as_i64()).unwrap_or(1) as u32,
            text: j.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            title: j.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            description: j.get("description").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            color: j.get("color").and_then(|v| v.as_i64()).map(|n| n as u32),
        }),
        "register" => {
            let mut commands = Vec::new();
            if let Some(arr) = j.get("commands").and_then(|v| v.as_arr()) {
                for c in arr {
                    let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    if name.is_empty() {
                        continue;
                    }
                    commands.push(freespeak_core::RegisteredCommand::new(
                        name,
                        c.get("description").and_then(|v| v.as_str()).unwrap_or(""),
                    ));
                }
            }
            Some(ApiReq::Register { commands })
        }
        _ => None,
    }
}

/// Bind helper used by the CLI.
pub fn bind(addr: &str) -> std::io::Result<(TcpListener, std::net::SocketAddr)> {
    let listener = TcpListener::bind(addr)?;
    let local = listener.local_addr()?;
    Ok((listener, local))
}

pub type ApiServer = (std::net::SocketAddr, Sender<ApiReq>, Sender<String>, Receiver<ApiReq>);

pub fn start_server(
    addr: &str,
    token: &str,
    stop: Arc<AtomicBool>,
) -> std::io::Result<ApiServer> {
    if token.len() < 32 {
        return Err(refused("the bot API needs a token of at least 32 characters"));
    }
    let token: Arc<str> = Arc::from(token);
    let (listener, local) = bind(addr)?;
    let (req_tx, req_rx) = unbounded();
    let (ev_tx, ev_rx) = unbounded();
    let req_tx_acc = req_tx.clone();
    thread::spawn(move || {
        let _ = serve_ws(listener, token, req_tx_acc, ev_rx, stop);
    });
    Ok((local, req_tx, ev_tx, req_rx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_that_arrives_in_two_parts_is_read_whole() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let writer = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            // An unmasked text frame "hello", split after its header byte,
            // with a pause longer than the reader's timeout.
            s.write_all(&[0x81]).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(300));
            s.write_all(&[5]).unwrap();
            s.write_all(b"hel").unwrap();
            std::thread::sleep(std::time::Duration::from_millis(300));
            s.write_all(b"lo").unwrap();
            std::thread::sleep(std::time::Duration::from_millis(300));
        });
        let stream = TcpStream::connect(addr).unwrap();
        stream.set_read_timeout(Some(std::time::Duration::from_millis(100))).unwrap();
        let mut reader = BufReader::new(stream);
        let start = std::time::Instant::now();
        let text = loop {
            if let Some(t) = read_ws_text(&mut reader).unwrap() {
                break t;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(5), "the frame never came");
        };
        assert_eq!(text, "hello");
        writer.join().unwrap();
    }

    #[test]
    fn only_the_whole_token_matches() {
        let token = "0123456789abcdef0123456789abcdef";
        assert!(token_matches(token, token));
        for bad in ["", "0", "0123456789abcdef0123456789abcde", "0123456789abcdef0123456789abcdeF", "0123456789abcdef0123456789abcdef0"] {
            assert!(!token_matches(token, bad), "{bad:?}");
        }
        assert!(!token_matches("", ""), "an empty token opens nothing");
    }

    #[test]
    fn a_client_without_the_token_is_told_nothing() {
        use std::io::{BufRead, Write};
        let token = "0123456789abcdef0123456789abcdef";
        let stop = Arc::new(AtomicBool::new(false));
        assert!(start_server("127.0.0.1:0", "short", stop.clone()).is_err(), "a short token is refused");
        let (addr, _req_tx, ev_tx, req_rx) = start_server("127.0.0.1:0", token, stop.clone()).unwrap();
        let line = |c: &mut TcpStream| {
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut s = String::new();
            let _ = r.read_line(&mut s);
            s
        };
        // No token, a wrong token, and a command before any token: all refused, nothing acted on.
        for first in ["{\"op\":\"send\",\"text\":\"hi\"}\n", "{\"op\":\"auth\",\"token\":\"nope\"}\n", "{\"op\":\"auth\"}\n"] {
            let mut c = TcpStream::connect(addr).unwrap();
            c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            ev_tx.send("{\"op\":\"secret\"}".into()).unwrap();
            c.write_all(first.as_bytes()).unwrap();
            let got = line(&mut c);
            assert!(got.contains("\"ok\":false"), "{first:?} got {got:?}");
            assert!(!got.contains("secret"));
            assert!(line(&mut c).is_empty(), "the connection is closed");
        }
        assert!(req_rx.try_recv().is_err(), "nothing sent without the token was acted on");
        // With the token: greeted, and commands are taken.
        let mut c = TcpStream::connect(addr).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        c.write_all(format!("{{\"op\":\"auth\",\"token\":\"{token}\"}}\n").as_bytes()).unwrap();
        assert!(line(&mut c).contains("\"ok\":true"));
        c.write_all(b"{\"op\":\"send\",\"text\":\"hi\"}\n").unwrap();
        let req = req_rx.recv_timeout(Duration::from_secs(5)).expect("the command arrives");
        assert!(matches!(req, ApiReq::Send { ref text, .. } if text == "hi"));
        // A WebSocket handshake with no token is answered 401.
        let mut w = TcpStream::connect(addr).unwrap();
        w.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        w.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n").unwrap();
        assert!(line(&mut w).starts_with("HTTP/1.1 401"));
        stop.store(true, Ordering::SeqCst);
    }

    #[test]
    fn clients_are_capped_and_one_that_stops_reading_is_let_go() {
        use std::io::{BufRead, Read, Write};
        let token = "0123456789abcdef0123456789abcdef";
        let stop = Arc::new(AtomicBool::new(false));
        let (addr, _req_tx, ev_tx, _req_rx) = start_server("127.0.0.1:0", token, stop.clone()).unwrap();
        // A client that authenticates and then reads nothing while events pile up.
        let slow = TcpStream::connect(addr).unwrap();
        slow.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
        (&slow).write_all(format!("{{\"op\":\"auth\",\"token\":\"{token}\"}}\n").as_bytes()).unwrap();
        let mut r = BufReader::new(slow.try_clone().unwrap());
        let mut hello = String::new();
        r.read_line(&mut hello).unwrap();
        assert!(hello.contains("\"ok\":true"));
        std::thread::sleep(Duration::from_millis(300));
        let sent = MAX_QUEUED * 4;
        let big = format!("\"{}\"", "x".repeat(4096));
        for _ in 0..sent {
            ev_tx.send(big.clone()).unwrap();
        }
        std::thread::sleep(Duration::from_secs(1));
        // It was dropped: it gets what was queued, then the connection ends.
        let mut got = 0;
        let mut line = String::new();
        while r.read_line(&mut line).unwrap() > 0 {
            got += 1;
            line.clear();
        }
        assert!(got < sent, "{got} of {sent}");
        // Clients waiting on their token fill the slots; the next is shut out.
        let held: Vec<TcpStream> = (0..MAX_CLIENTS)
            .map(|_| {
                let c = TcpStream::connect(addr).unwrap();
                (&c).write_all(b"{").unwrap();
                c
            })
            .collect();
        std::thread::sleep(Duration::from_millis(500));
        let mut extra = TcpStream::connect(addr).unwrap();
        extra.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let _ = extra.write_all(format!("{{\"op\":\"auth\",\"token\":\"{token}\"}}\n").as_bytes());
        let mut buf = [0u8; 64];
        assert!(matches!(extra.read(&mut buf), Ok(0) | Err(_)), "the 33rd client is closed unread");
        drop(held);
        stop.store(true, Ordering::SeqCst);
    }

    #[test]
    fn only_local_names_reach_the_api() {
        for ok in ["localhost", "localhost:7421", "127.0.0.1:9", "127.8.8.8", "[::1]:80"] {
            assert!(loopback_host(ok), "{ok}");
        }
        for bad in ["evil.example", "evil.example:7421", "192.168.1.5:7421", "localhost.evil.example", ""] {
            assert!(!loopback_host(bad), "{bad}");
        }
    }
}
