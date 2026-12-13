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
/// How often a signed-in client's thread wakes to pass on events.
const CLIENT_WAKE: Duration = Duration::from_millis(25);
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
                // Wait on events rather than sleep, so they go out as they happen.
                if let Ok(line) = ev_rx.recv_timeout(Duration::from_millis(50)) {
                    outs.extend(join_rx.try_iter());
                    outs.retain(|tx| tx.try_send(line.clone()).is_ok());
                }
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
    // A client may connect and only then read its token, so its first bytes
    // can come late or a few at a time: wait for enough of them, up to the
    // same time a hello is given.
    let mut peek = [0u8; 4];
    let started = std::time::Instant::now();
    let n = loop {
        let n = match stream.peek(&mut peek) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => 0,
            Err(e) => return Err(e),
        };
        let decided = n == peek.len() || (n >= 1 && peek[0] != b'G');
        if decided || started.elapsed() > HELLO_WAIT {
            break n;
        }
        if n > 0 {
            // peek returns what is there at once; give the rest a moment.
            thread::sleep(Duration::from_millis(20));
        }
    };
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
/// One read towards a line: adds what has arrived (up to a newline) to
/// `line`, and says whether the line is whole (or the stream ended: then
/// `line` may be empty). One read at a time, so a caller can keep a deadline
/// even against a client that trickles bytes; a partial line stays in
/// `line` for the next call. [`MAX_LINE`] caps the whole line.
fn read_line_bounded(reader: &mut BufReader<TcpStream>, line: &mut Vec<u8>) -> std::io::Result<bool> {
    let got = reader.fill_buf()?;
    if got.is_empty() {
        return Ok(true);
    }
    let (n, whole) = match got.iter().position(|b| *b == b'\n') {
        Some(i) => (i + 1, true),
        None => (got.len(), false),
    };
    if (line.len() + n) as u64 > MAX_LINE {
        return Err(refused("line is too long"));
    }
    line.extend_from_slice(&got[..n]);
    reader.consume(n);
    Ok(whole)
}

/// How long a client has to send its token or its handshake.
const HELLO_WAIT: Duration = if cfg!(test) { Duration::from_secs(2) } else { Duration::from_secs(10) };

fn timed_out(e: &std::io::Error) -> bool {
    matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock)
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
    let mut line = Vec::new();
    let started = std::time::Instant::now();
    loop {
        if started.elapsed() > HELLO_WAIT {
            return Err(refused("no token was presented"));
        }
        match read_line_bounded(&mut reader, &mut line) {
            Ok(true) if line.is_empty() => return Ok(()),
            Ok(true) => break,
            Ok(false) => {}
            Err(e) if timed_out(&e) => {}
            Err(e) => return Err(e),
        }
    }
    let given = Json::parse(String::from_utf8_lossy(&line).trim())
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
    line.clear();
    // Once signed in, events are written between reads: wake often enough
    // that they reach the client promptly.
    stream.set_read_timeout(Some(CLIENT_WAKE))?;
    loop {
        flush(&out_rx, |msg| writeln!(stream, "{msg}"))?;
        match read_line_bounded(&mut reader, &mut line) {
            Ok(true) if line.is_empty() => break,
            Ok(false) => {}
            Ok(true) => {
                if let Some(req) = parse_req(String::from_utf8_lossy(&line).trim()) {
                    if req_tx.send(req).is_err() {
                        break;
                    }
                }
                line.clear();
            }
            // A line split across the read timeout is kept and finished next time.
            Err(e) if timed_out(&e) => {}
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
    let started = std::time::Instant::now();
    let mut line = Vec::new();
    loop {
        if started.elapsed() > HELLO_WAIT {
            return Err(refused("the handshake took too long"));
        }
        match read_line_bounded(&mut reader, &mut line) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(e) if timed_out(&e) => continue,
            Err(e) => return Err(e),
        }
        if line.is_empty() || line == b"\r\n" || line == b"\n" {
            break;
        }
        lines += 1;
        if lines > MAX_HEADER_LINES || headers.len() as u64 + line.len() as u64 > MAX_LINE {
            return Err(refused("too many request headers"));
        }
        headers.push_str(&String::from_utf8_lossy(&line));
        line.clear();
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
    stream.set_read_timeout(Some(CLIENT_WAKE))?;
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
    let fin = hdr[0] & 0x80 != 0;
    let opcode = hdr[0] & 0x0F;
    // Clients send whole messages; fragments (and unknown opcodes) are refused.
    if !fin || !matches!(opcode, 0x1 | 0x2 | 0x8 | 0x9 | 0xA) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "fragmented or unknown frame"));
    }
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
    if len > 1_000_000 || (opcode >= 0x8 && len > 125) {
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
        // The reader is a clone of the same socket, and only this thread writes to it.
        let mut pong = vec![0x8A, data.len() as u8];
        pong.extend_from_slice(&data);
        reader.get_mut().write_all(&pong)?;
        return Ok(None);
    }
    if opcode == 0xA {
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&data).into_owned()))
}

/// A request's `room_id`: `missing` when it gives none, and nothing (the
/// request is dropped) when it is not a whole number a room can have, so a
/// typo never posts into another room.
fn room_id(j: &Json, missing: Option<u32>) -> Option<u32> {
    match j.get("room_id") {
        None => missing,
        Some(Json::Num(n)) => u32::try_from(*n).ok(),
        Some(_) => None,
    }
}

pub fn parse_req(line: &str) -> Option<ApiReq> {
    let j = Json::parse(line)?;
    let op = j.get("op")?.as_str()?;
    match op {
        "send" => Some(ApiReq::Send {
            room_id: room_id(&j, Some(1))?,
            text: j.get("text")?.as_str()?.to_string(),
        }),
        "join_room" => Some(ApiReq::JoinRoom {
            room_id: room_id(&j, None)?,
        }),
        "start_voice" => Some(ApiReq::StartVoice),
        "send_card" => Some(ApiReq::SendCard {
            room_id: room_id(&j, Some(1))?,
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
    // Bounded: a client that floods commands waits instead of growing memory.
    let (req_tx, req_rx) = bounded(MAX_QUEUED);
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

    /// Writes `bytes` from a peer socket and returns what `read_ws_text` makes of it.
    fn ws_read(bytes: &[u8]) -> (std::io::Result<Option<String>>, Vec<u8>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (stream, _) = listener.accept().unwrap();
        peer.write_all(bytes).unwrap();
        let mut reader = BufReader::new(stream);
        let got = read_ws_text(&mut reader);
        peer.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        let mut back = [0u8; 16];
        let n = peer.read(&mut back).unwrap_or(0);
        (got, back[..n].to_vec())
    }

    #[test]
    fn fragments_are_refused_and_pings_answered() {
        // FIN=0 text frame, and a continuation frame: both refused.
        assert!(ws_read(&[0x01, 2, b'h', b'i']).0.is_err());
        assert!(ws_read(&[0x80, 2, b'h', b'i']).0.is_err());
        let (got, back) = ws_read(&[0x89, 2, b'p', b'q']);
        assert!(matches!(got, Ok(None)));
        assert_eq!(back, vec![0x8A, 2, b'p', b'q'], "a ping is answered with a pong");
    }

    #[test]
    fn a_line_split_across_the_read_timeout_is_kept() {
        let token = "0123456789abcdef0123456789abcdef";
        let stop = Arc::new(AtomicBool::new(false));
        let (addr, req_tx, _ev_tx, req_rx) = start_server("127.0.0.1:0", token, stop.clone()).unwrap();
        let mut c = TcpStream::connect(addr).unwrap();
        // The token itself arrives in two parts, as does the command.
        c.write_all(b"{\"op\":\"auth\",").unwrap();
        std::thread::sleep(Duration::from_millis(400));
        c.write_all(format!("\"token\":\"{token}\"}}\n{{\"op\":\"send\",").as_bytes()).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        c.write_all(b"\"text\":\"hi\"}\n").unwrap();
        let req = req_rx.recv_timeout(Duration::from_secs(5)).expect("the split command arrives");
        assert!(matches!(req, ApiReq::Send { ref text, .. } if text == "hi"));
        // Handshake headers split across the read timeout are still read (and answered).
        let mut w = TcpStream::connect(addr).unwrap();
        w.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        w.write_all(b"GET / HTTP/1.1\r\nHo").unwrap();
        std::thread::sleep(Duration::from_millis(400));
        w.write_all(b"st: localhost\r\n\r\n").unwrap();
        let mut answer = String::new();
        let _ = BufReader::new(w).read_line(&mut answer);
        assert!(answer.starts_with("HTTP/1.1 401"), "{answer:?}");
        // Commands wait in a bounded queue.
        assert_eq!(req_tx.capacity(), Some(MAX_QUEUED));
        stop.store(true, Ordering::SeqCst);
    }

    /// A client that connects and only writes a moment later, or sends its
    /// first bytes one at a time, is still heard.
    #[test]
    fn a_late_or_trickled_first_line_is_heard() {
        let token = "0123456789abcdef0123456789abcdef";
        let stop = Arc::new(AtomicBool::new(false));
        let (addr, _req_tx, _ev_tx, req_rx) = start_server("127.0.0.1:0", token, stop.clone()).unwrap();
        let mut c = TcpStream::connect(addr).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        c.write_all(format!("{{\"op\":\"auth\",\"token\":\"{token}\"}}\n{{\"op\":\"send\",\"text\":\"late\"}}\n").as_bytes()).unwrap();
        let req = req_rx.recv_timeout(Duration::from_secs(5)).expect("a late client is heard");
        assert!(matches!(req, ApiReq::Send { ref text, .. } if text == "late"));
        let mut w = TcpStream::connect(addr).unwrap();
        w.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        w.write_all(b"G").unwrap();
        std::thread::sleep(Duration::from_millis(300));
        w.write_all(b"ET / HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        let mut answer = String::new();
        let _ = BufReader::new(w).read_line(&mut answer);
        assert!(answer.starts_with("HTTP/1.1 401"), "a handshake sent a byte at a time is answered: {answer:?}");
        stop.store(true, Ordering::SeqCst);
    }

    #[test]
    fn a_room_that_is_not_a_room_number_is_refused() {
        assert!(matches!(parse_req(r#"{"op":"send","text":"x"}"#), Some(ApiReq::Send { room_id: 1, .. })));
        assert!(matches!(parse_req(r#"{"op":"send","room_id":7,"text":"x"}"#), Some(ApiReq::Send { room_id: 7, .. })));
        for bad in [r#""5""#, "-1", "4294967296", "2.5", "null"] {
            assert!(parse_req(&format!(r#"{{"op":"send","room_id":{bad},"text":"x"}}"#)).is_none(), "{bad}");
            assert!(parse_req(&format!(r#"{{"op":"join_room","room_id":{bad}}}"#)).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_client_that_trickles_its_hello_is_let_go() {
        let token = "0123456789abcdef0123456789abcdef";
        let stop = Arc::new(AtomicBool::new(false));
        let (addr, _req_tx, _ev_tx, _req_rx) = start_server("127.0.0.1:0", token, stop.clone()).unwrap();
        for first in [&b"GET / HTTP/1.1\r\nX: "[..], &b"{\"op\":"[..]] {
            let mut c = TcpStream::connect(addr).unwrap();
            c.write_all(first).unwrap();
            let start = std::time::Instant::now();
            // One byte every 100 ms: never a read timeout, but past the deadline it is closed.
            while c.write_all(b"a").is_ok() && start.elapsed() < Duration::from_secs(8) {
                std::thread::sleep(Duration::from_millis(100));
            }
            assert!(start.elapsed() < Duration::from_secs(8), "a trickling client was kept");
        }
        stop.store(true, Ordering::SeqCst);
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
