//! Live-host bounds: connection cap and the pre-auth frame-length cap.
//!
//! Temp dirs stay under the system temp directory. This does not touch
//! `%LOCALAPPDATA%\FreeSpeak`.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use freespeak_core::frame::HEADER_LEN;
use freespeak_core::host::{self, HostConfig};

/// The connection limit the cap test sets, small enough to fill quickly.
const CAP: usize = 64;

fn start_host() -> (freespeak_core::host::HostHandle, std::path::PathBuf) {
    start_host_with("")
}

/// A host whose settings file starts with `settings` (lines of `key=value`).
fn start_host_with(settings: &str) -> (freespeak_core::host::HostHandle, std::path::PathBuf) {
    // Tests in this file run at the same time. The clock alone can give two
    // of them the same folder, and one's clean-up then removes the other's
    // host files while it starts; a counter keeps every folder apart.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("freespeak-harden-{pid}-{nanos}-{n}"));
    if !settings.is_empty() {
        std::fs::create_dir_all(root.join("host")).unwrap();
        std::fs::write(root.join("host").join("host-settings.txt"), settings).unwrap();
    }
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: freespeak_core::NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("start host");
    (host, root)
}

fn read_hello(sock: &mut TcpStream) -> std::io::Result<()> {
    sock.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut len_buf = [0u8; 4];
    sock.read_exact(&mut len_buf)?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if !(HEADER_LEN..=4096).contains(&len) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("unexpected hello length {len}"),
        ));
    }
    let mut body = vec![0u8; len];
    sock.read_exact(&mut body)?;
    if body.len() < 4 || &body[0..4] != b"FSK1" {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "hello is not an FSK1 frame",
        ));
    }
    Ok(())
}

/// A peer that was not admitted should not yield a hello. EOF and reset both
/// count. A timeout means the socket stayed open.
fn expect_not_admitted(mut sock: TcpStream) {
    sock.set_nodelay(true).ok();
    sock.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let mut buf = [0u8; 4];
    match sock.read(&mut buf) {
        Ok(0) => {}
        Ok(n) => panic!("over-cap connection received {n} bytes: {buf:?}"),
        Err(e)
            if e.kind() == std::io::ErrorKind::TimedOut
                || e.kind() == std::io::ErrorKind::WouldBlock =>
        {
            panic!("over-cap connection stayed open: {e}");
        }
        Err(_) => {}
    }
}

#[test]
fn host_caps_live_connections_at_its_limit() {
    let (host, root) = start_host_with(&format!("max_connections={CAP}\n"));
    let addr = host.local_addr;
    let started = Instant::now();
    let mut socks = Vec::with_capacity(CAP);
    for i in 0..CAP {
        let sock = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
            .unwrap_or_else(|e| panic!("connect {i}: {e}"));
        sock.set_nodelay(true).unwrap();
        socks.push(sock);
    }
    for (i, sock) in socks.iter_mut().enumerate() {
        read_hello(sock).unwrap_or_else(|e| panic!("hello {i}: {e}"));
    }
    assert!(
        started.elapsed() < Duration::from_secs(12),
        "admitting {CAP} took {:?}; the unauth sweep may have freed a slot",
        started.elapsed()
    );

    if let Ok(sock) = TcpStream::connect_timeout(&addr, Duration::from_secs(3)) {
        expect_not_admitted(sock);
    }

    socks.pop();
    std::thread::sleep(Duration::from_millis(1500));
    let mut again = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
        .expect("a freed slot should accept again");
    again.set_nodelay(true).unwrap();
    read_hello(&mut again).expect("hello after a slot freed");

    drop(socks);
    drop(again);
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn preauth_oversized_length_closes_the_socket() {
    let (host, root) = start_host();
    let mut sock = TcpStream::connect_timeout(&host.local_addr, Duration::from_secs(3))
        .expect("connect");
    sock.set_nodelay(true).unwrap();
    read_hello(&mut sock).expect("hello");

    let claimed = (HEADER_LEN + 2_000_000) as u32;
    sock.write_all(&claimed.to_be_bytes()).unwrap();
    sock.flush().unwrap();
    sock.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let mut buf = [0u8; 8];
    let closed = match sock.read(&mut buf) {
        Ok(0) => true,
        Ok(_) => false,
        Err(e)
            if e.kind() == std::io::ErrorKind::TimedOut
                || e.kind() == std::io::ErrorKind::WouldBlock =>
        {
            false
        }
        Err(_) => true,
    };
    assert!(
        closed,
        "host kept the socket open after a pre-auth length of {claimed}"
    );
    drop(sock);
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// Voice over UDP is tied to the member's session. Someone who can only reach
/// the voice port must not be able to silence a speaker or have their audio
/// sent elsewhere by naming their leaf in a datagram.
#[test]
fn forged_udp_voice_cannot_silence_or_redirect_a_member() {
    use freespeak_core::audio::AudioBackendKind;
    use freespeak_core::frame::{WireFrame, CHANNEL_VOICE};
    use freespeak_core::voice::{self, VoiceMode, VoiceQuality};
    use freespeak_core::{client, VoiceConfig, VoiceTransport, GENERAL_VOICE_ROOM_ID};

    let (host, root) = start_host();
    let token = host.issue_invite(3600, 8).expect("invite").to_string_token();
    let alice_dir = root.join("alice");
    client::join(alice_dir.clone(), &token, Some("alice".into())).expect("join");
    let (alice, info) = client::chat(alice_dir).expect("chat");
    std::thread::sleep(Duration::from_millis(400));

    let cfg = VoiceConfig {
        backend: AudioBackendKind::Synthetic,
        transport: VoiceTransport::Udp,
        mode: VoiceMode::Open,
        input_device: None,
        output_device: None,
        noise_suppression: true,
        echo_cancellation: false,
        quality: VoiceQuality::good(),
    };
    host.start_voice(cfg.clone()).expect("host voice");
    alice.start_voice(cfg).expect("alice voice");
    host.join_room(GENERAL_VOICE_ROOM_ID).expect("host node");
    alice.join_room(GENERAL_VOICE_ROOM_ID).expect("alice node");
    std::thread::sleep(Duration::from_millis(800));

    let mut phase = 0.0f64;
    let mut heard = 0usize;
    let mut talk = |frames: usize, heard: &mut usize| {
        for _ in 0..frames {
            let frame = voice::sine_frame(&mut phase);
            alice.inject_pcm(&frame).expect("inject");
            while host.try_recv_decoded().is_some() {
                *heard += 1;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    };

    // The real member is heard over UDP, bound with its session token.
    // TCP can carry enough frames while the UDP bind is still pending.
    // Give both conditions the same deadline.
    let udp_bound = || alice.voice_stats().is_some_and(|stats| stats.udp_bound);
    let started = Instant::now();
    while (heard < 18 || !udp_bound()) && started.elapsed() < Duration::from_secs(20) {
        talk(25, &mut heard);
    }
    assert!(heard >= 18, "the host heard only {heard} frames from the member before the attack");
    assert!(
        udp_bound(),
        "the host never accepted the member's UDP bind, so voice went over TCP"
    );

    // An outsider on the voice port names the member's leaf: a bind with no
    // valid token, then media with the highest sequence number, for every
    // nearby epoch. Before the fix the bind redirected the member's incoming
    // voice and the sequence number shut the member out for the whole epoch.
    let host_addr = host.snapshot().expect("snapshot").local_addr;
    let outsider = std::net::UdpSocket::bind("127.0.0.1:0").expect("bind");
    for epoch in 0..16u64 {
        for payload in [vec![0u8; 8], vec![0xA5u8; 64]] {
            let forged = WireFrame::new(CHANNEL_VOICE, info.leaf, epoch, u64::MAX, payload);
            outsider.send_to(&forged.encode().expect("encode"), host_addr).expect("send");
        }
    }
    std::thread::sleep(Duration::from_millis(200));
    while host.try_recv_decoded().is_some() {}

    let mut after = 0usize;
    let started = Instant::now();
    while after < 18 && started.elapsed() < Duration::from_secs(20) {
        talk(25, &mut after);
    }
    assert!(after >= 18, "after the forged datagrams the host heard only {after} frames from the member");

    // And nothing meant for the member was sent to the outsider's address.
    outsider.set_read_timeout(Some(Duration::from_millis(400))).expect("timeout");
    let mut buf = [0u8; 2048];
    assert!(outsider.recv_from(&mut buf).is_err(), "the outsider received voice traffic");

    drop(alice);
    drop(host);
    let _ = std::fs::remove_dir_all(root);
}
