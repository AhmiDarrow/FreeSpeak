//! A device that joins talks only to the host its invite names: the host's
//! greeting must be signed by the key in the invite, and the invite itself
//! travels sealed so nobody on the way can read or use it.

use std::io::Read;
use std::net::TcpListener;
use std::time::Duration;

use freespeak_core::frame::{WireFrame, CHANNEL_CONTROL, SENDER_UNASSIGNED};
use freespeak_core::host::{self, HostConfig};
use freespeak_core::protocol::{self, Control};
use freespeak_core::seal::BoxKey;
use freespeak_core::{client, DeviceIdentity, Invite, NodeKind};

fn tmp(label: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("freespeak-greet-{label}-{}-{nanos}", std::process::id()))
}

/// A real host whose invites point at `advertise`, where someone else listens.
fn host_pointing_at(root: &std::path::Path, advertise: String) -> (host::HostHandle, String) {
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: Some(advertise),
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("host");
    let token = host.issue_invite(3600, 2).unwrap().to_string_token();
    (host, token)
}

/// Act as the host: send `hello`, then return everything the device sends back.
fn impostor(listener: TcpListener, hello: Control) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let frame = WireFrame::new(CHANNEL_CONTROL, SENDER_UNASSIGNED, 0, 1, hello.encode());
        freespeak_core::net::send_frame(&mut s, &frame).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut got = Vec::new();
        let _ = s.read_to_end(&mut got);
        got
    })
}

#[test]
fn a_greeting_not_signed_by_the_invited_host_gets_no_answer() {
    let root = tmp("forged");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (host, token) = host_pointing_at(&root, listener.local_addr().unwrap().to_string());
    let real_key = Invite::parse(&token).unwrap().host_public_key;

    // The impostor shows the real host's key but can only sign with its own.
    let fake = DeviceIdentity::generate(true, "impostor").unwrap();
    let boxk = BoxKey::generate().unwrap();
    let nonce = [3u8; 32];
    let payload = protocol::hello_sign_payload(&nonce, &real_key, NodeKind::Combined, &boxk.public);
    let hello = Control::Hello {
        protocol: freespeak_core::protocol::PROTOCOL,
        nonce,
        host_public_key: real_key,
        node: NodeKind::Combined,
        box_public: boxk.public.clone(),
        signature: fake.sign(&payload).unwrap(),
    };
    let seen = impostor(listener, hello);
    let joined = client::join(root.join("dev"), &token, Some("dev".into()));
    assert!(joined.is_err(), "joined a host that could not prove its key");
    assert!(seen.join().unwrap().is_empty(), "the device answered a forged greeting");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_unsigned_greeting_gets_no_answer() {
    let root = tmp("unsigned");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (host, token) = host_pointing_at(&root, listener.local_addr().unwrap().to_string());
    let real_key = Invite::parse(&token).unwrap().host_public_key;
    // What a host older than signed greetings sends.
    let hello = Control::Hello {
        protocol: freespeak_core::protocol::PROTOCOL,
        nonce: [4u8; 32],
        host_public_key: real_key,
        node: NodeKind::Combined,
        box_public: Vec::new(),
        signature: Vec::new(),
    };
    let seen = impostor(listener, hello);
    assert!(client::join(root.join("dev"), &token, Some("dev".into())).is_err());
    assert!(seen.join().unwrap().is_empty(), "the device answered an unsigned greeting");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_invite_in_a_join_request_cannot_be_read_on_the_way() {
    // A relay that passes a real join through and keeps a copy of what the
    // device sent: the invite token must not be in it.
    let root = tmp("sealed");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (host, token) = host_pointing_at(&root, listener.local_addr().unwrap().to_string());
    let host_addr = host.local_addr.to_string();
    let relay = std::thread::spawn(move || {
        let (dev, _) = listener.accept().unwrap();
        let up = std::net::TcpStream::connect(host_addr).unwrap();
        let (mut dev_r, mut up_w) = (dev.try_clone().unwrap(), up.try_clone().unwrap());
        let (mut up_r, mut dev_w) = (up, dev);
        let down = std::thread::spawn(move || {
            let _ = std::io::copy(&mut up_r, &mut dev_w);
        });
        let mut seen = Vec::new();
        let mut buf = [0u8; 4096];
        dev_r.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        while let Ok(n) = dev_r.read(&mut buf) {
            if n == 0 {
                break;
            }
            seen.extend_from_slice(&buf[..n]);
            if std::io::Write::write_all(&mut up_w, &buf[..n]).is_err() {
                break;
            }
        }
        let _ = up_w.shutdown(std::net::Shutdown::Both);
        let _ = down.join();
        seen
    });
    client::join(root.join("dev"), &token, Some("Quiet-Unusual-Name".into())).expect("a join through a plain relay still works");
    let seen = relay.join().unwrap();
    let raw = Invite::parse(&token).unwrap().encode_raw();
    assert!(!seen.is_empty());
    assert!(
        !seen.windows(raw.len()).any(|w| w == raw.as_slice()),
        "the invite crossed the network readable"
    );
    // Nothing else of the join is readable either: the channel is encrypted
    // from the first frame after the greeting.
    assert!(!seen.windows(18).any(|w| w == b"Quiet-Unusual-Name"), "the device's name crossed the network readable");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_route_that_replays_the_hosts_greeting_and_goes_dead_does_not_stop_the_join() {
    // Route one: fetches a genuine greeting from the host, plays it to the
    // device (so it wins the race), then drops whatever comes next.
    // Route two: a plain pass-through to the host, slow to start.
    let root = tmp("replay");
    let decoy = TcpListener::bind("127.0.0.1:0").unwrap();
    let pass = TcpListener::bind("127.0.0.1:0").unwrap();
    let advertise = format!("{},{}", decoy.local_addr().unwrap(), pass.local_addr().unwrap());
    let (host, token) = host_pointing_at(&root, advertise);
    let host_addr = host.local_addr.to_string();

    let h1 = host_addr.clone();
    let decoy_t = std::thread::spawn(move || {
        let (mut dev, _) = decoy.accept().unwrap();
        let mut up = std::net::TcpStream::connect(&h1).unwrap();
        let hello = freespeak_core::net::recv_frame(&mut up).unwrap();
        freespeak_core::net::send_frame(&mut dev, &hello).unwrap();
        dev.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
        let mut sink = [0u8; 4096];
        let _ = dev.read(&mut sink);
        // Gone, without a word.
        let _ = dev.shutdown(std::net::Shutdown::Both);
    });
    // Every connection is passed through, as a real route would: when the
    // decoy is slow to win, the device's own staggered try of this route is
    // opened and dropped, and its second try must still get through.
    pass.set_nonblocking(true).unwrap();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_pass = stop.clone();
    let pass_t = std::thread::spawn(move || {
        while !stop_pass.load(std::sync::atomic::Ordering::SeqCst) {
            let Ok((dev, _)) = pass.accept() else {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            };
            dev.set_nonblocking(false).unwrap();
            let host_addr = host_addr.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(800));
                let up = std::net::TcpStream::connect(host_addr).unwrap();
                let (mut dev_r, mut up_w) = (dev.try_clone().unwrap(), up.try_clone().unwrap());
                let (mut up_r, mut dev_w) = (up, dev);
                let down = std::thread::spawn(move || {
                    let _ = std::io::copy(&mut up_r, &mut dev_w);
                });
                let _ = std::io::copy(&mut dev_r, &mut up_w);
                let _ = up_w.shutdown(std::net::Shutdown::Both);
                let _ = down.join();
            });
        }
    });

    let joined = client::join(root.join("dev"), &token, Some("dev".into()));
    decoy_t.join().unwrap();
    joined.expect("the join went on over the route that works");
    host.shutdown();
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = pass_t.join();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_join_whose_only_route_drops_it_once_goes_through_on_a_second_try() {
    // One route only. Its first connection is closed after the greeting, as
    // a host under a flood closes a connection to make room. The next one is
    // passed through to the host.
    let root = tmp("retry");
    let route = TcpListener::bind("127.0.0.1:0").unwrap();
    let (host, token) = host_pointing_at(&root, route.local_addr().unwrap().to_string());
    let host_addr = host.local_addr.to_string();
    let proxy = std::thread::spawn(move || {
        let (mut dev, _) = route.accept().unwrap();
        let mut up = std::net::TcpStream::connect(&host_addr).unwrap();
        let hello = freespeak_core::net::recv_frame(&mut up).unwrap();
        freespeak_core::net::send_frame(&mut dev, &hello).unwrap();
        let _ = dev.shutdown(std::net::Shutdown::Both);
        drop(up);
        let (dev, _) = route.accept().unwrap();
        let up = std::net::TcpStream::connect(&host_addr).unwrap();
        let (mut dev_r, mut up_w) = (dev.try_clone().unwrap(), up.try_clone().unwrap());
        let (mut up_r, mut dev_w) = (up, dev);
        let down = std::thread::spawn(move || {
            let _ = std::io::copy(&mut up_r, &mut dev_w);
        });
        let _ = std::io::copy(&mut dev_r, &mut up_w);
        let _ = up_w.shutdown(std::net::Shutdown::Both);
        let _ = down.join();
    });
    client::join(root.join("dev"), &token, Some("dev".into())).expect("the join was not tried again");
    host.shutdown();
    let _ = proxy.join();
    let _ = std::fs::remove_dir_all(root);
}
