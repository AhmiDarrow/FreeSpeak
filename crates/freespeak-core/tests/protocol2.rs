//! Protocol 2 at its edges: a device that still speaks protocol 1 is told
//! to update, and voice key messages are believed only when their sender
//! signed them.

use std::net::TcpStream;
use std::time::Duration;

use freespeak_core::frame::{read_tcp_frame, write_tcp_frame, WireFrame, CHANNEL_CONTROL, CHANNEL_VOICE};
use freespeak_core::host::{self, HostConfig};
use freespeak_core::protocol::{self, AppPayload, Control};
use freespeak_core::roles::ModOp;
use freespeak_core::rooms::GENERAL_VOICE_ROOM_ID;
use freespeak_core::voice_keys::VoiceKeyMsg;
use freespeak_core::{DeviceIdentity, NodeKind};

fn tmp(label: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("fs-p2-{label}-{}-{nanos}", std::process::id()))
}

/// Greet the host and open the channel.
fn open(addr: std::net::SocketAddr, host_key: &[u8]) -> (TcpStream, freespeak_core::channel::Keys, [u8; 32], Vec<u8>) {
    let mut sock = TcpStream::connect(addr).unwrap();
    sock.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let hello = Control::decode(&read_tcp_frame(&mut sock).unwrap().payload).unwrap();
    let (nonce, _, box_public) = protocol::check_hello(&hello, host_key).unwrap();
    let Control::Hello { protocol: p, .. } = hello else { unreachable!() };
    assert_eq!(p, protocol::PROTOCOL, "the host says which protocol it speaks");
    let (sealed, keys) = freespeak_core::channel::device_open(&box_public, &nonce).unwrap();
    write_tcp_frame(&mut sock, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 0, Control::Channel { sealed }.encode())).unwrap();
    (sock, keys, nonce, box_public)
}

/// Greet the host, open the channel, send `ctrl`, and read the answer.
fn exchange(addr: std::net::SocketAddr, host_key: &[u8], ctrl: impl FnOnce(&[u8; 32], &[u8]) -> Control) -> Control {
    let (mut sock, mut keys, nonce, box_public) = open(addr, host_key);
    let request = ctrl(&nonce, &box_public);
    keys.to_host.write(&mut sock, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 1, request.encode())).unwrap();
    Control::decode(&keys.to_device.read(&mut sock, 1 << 20).unwrap().payload).unwrap()
}

fn start(root: &std::path::Path) -> host::HostHandle {
    host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .unwrap()
}

/// Each sign-in costs the host a signature check on its one core thread: a
/// connection gets one try, and is closed once refused.
#[test]
fn a_connection_gets_one_sign_in_attempt() {
    let root = tmp("once");
    let host = start(&root);
    let key = host.issue_invite(3600, 1).unwrap().host_public_key;
    let (mut sock, mut keys, _, _) = open(host.local_addr, &key);
    let stranger = DeviceIdentity::generate(false, "x").unwrap();
    let bad = Control::Auth2 { device_public_key: stranger.public_key().to_vec(), signature: vec![7; 64], protocol: protocol::PROTOCOL };
    keys.to_host.write(&mut sock, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 1, bad.encode())).unwrap();
    let first = Control::decode(&keys.to_device.read(&mut sock, 1 << 20).unwrap().payload).unwrap();
    assert!(matches!(first, Control::AuthFail { .. }), "{first:?}");
    // A second try may not even be written; whatever comes back is the end.
    let _ = keys.to_host.write(&mut sock, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 2, bad.encode()));
    let again = keys.to_device.read(&mut sock, 1 << 20);
    assert!(again.is_err(), "a second sign-in was answered: {:?}", again.map(|f| Control::decode(&f.payload)));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// A refusal does not echo what was sent back to the sender.
#[test]
fn an_unexpected_control_gets_a_short_answer() {
    let root = tmp("echo");
    let host = start(&root);
    let key = host.issue_invite(3600, 1).unwrap().host_public_key;
    let (mut sock, mut keys, _, _) = open(host.local_addr, &key);
    let big = Control::Channel { sealed: vec![0; 200_000] };
    keys.to_host.write(&mut sock, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 1, big.encode())).unwrap();
    let reply = keys.to_device.read(&mut sock, 1 << 24).unwrap();
    assert!(reply.payload.len() < 1024, "a {} byte answer", reply.payload.len());
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// Every device that can open the channel seals its invite; a bare one is refused.
#[test]
fn an_unsealed_invite_is_refused() {
    let root = tmp("bare");
    let host = start(&root);
    let invite = host.issue_invite(3600, 1).unwrap();
    let me = DeviceIdentity::generate(false, "bare").unwrap();
    let raw = invite.encode_raw();
    let reply = exchange(host.local_addr, &invite.host_public_key, |nonce, _| Control::JoinRequest2 {
        invite_raw: raw.clone(),
        device_public_key: me.public_key().to_vec(),
        pseudonym: "bare".into(),
        bot: false,
        signature: me.sign(&protocol::join2_sign_payload(nonce, &raw, "bare", false)).unwrap(),
        protocol: protocol::PROTOCOL,
    });
    assert!(matches!(reply, Control::JoinReject { .. }), "{reply:?}");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_protocol_1_device_is_told_to_update() {
    let root = tmp("old");
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .unwrap();
    let invite = host.issue_invite(3600, 2).unwrap();
    let addr = host.local_addr;
    let device = DeviceIdentity::generate(false, "old").unwrap();

    // A protocol 1 join request.
    let reply = exchange(addr, &invite.host_public_key, |nonce, box_public| Control::JoinRequest {
        invite_raw: protocol::seal_invite(&invite.encode_raw(), box_public, nonce).unwrap(),
        key_package: vec![1, 2, 3],
        device_public_key: device.public_key().to_vec(),
        pseudonym: "old".into(),
        signature: vec![0; 64],
    });
    match reply {
        Control::JoinReject { reason } => assert_eq!(reason, protocol::NEEDS_NEWER_APP),
        other => panic!("expected a refusal, got {other:?}"),
    }
    // A protocol 1 sign-in.
    let reply = exchange(addr, &invite.host_public_key, |_, _| Control::Auth {
        device_public_key: device.public_key().to_vec(),
        last_epoch: 0,
        signature: vec![0; 64],
    });
    match reply {
        Control::AuthFail { reason } => assert_eq!(reason, protocol::NEEDS_NEWER_APP),
        other => panic!("expected a refusal, got {other:?}"),
    }
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_used_up_invite_is_refused_with_its_reason() {
    let root = tmp("used");
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .unwrap();
    let token = host.issue_invite(3600, 1).unwrap().to_string_token();
    freespeak_core::client::join(root.join("a"), &token, Some("a".into())).expect("the first join");
    let err = freespeak_core::client::join(root.join("b"), &token, Some("b".into())).expect_err("the invite is used up");
    assert!(err.to_string().contains("no remaining uses"), "the person is told why: {err}");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn voice_key_messages_carry_their_senders_signature() {
    let alice = DeviceIdentity::generate(false, "alice").unwrap();
    let mallory = DeviceIdentity::generate(false, "mallory").unwrap();
    let msg = VoiceKeyMsg::Announce { box_public: vec![9; freespeak_core::seal::PUBLIC_LEN], reply: true };
    let verify = |payload: &[u8], sender: u32, key: &[u8]| -> bool {
        let Ok(AppPayload::VoiceKey { msg: got, body, signature }) = protocol::decode_app_payload(payload) else {
            panic!("did not decode")
        };
        assert_eq!(got, msg);
        freespeak_core::identity::verify_ed25519(key, &protocol::voice_key_sign_payload(sender, &body), &signature).is_ok()
    };
    let honest = protocol::encode_app_voice_key(&msg, 4, |b| alice.sign(b)).unwrap();
    assert!(verify(&honest, 4, alice.public_key()), "alice's own message");
    // The same message said to be from someone else, or signed by someone
    // else in alice's name, is not believed.
    assert!(!verify(&honest, 5, alice.public_key()), "moved to another sender");
    let forged = protocol::encode_app_voice_key(&msg, 4, |b| mallory.sign(b)).unwrap();
    assert!(!verify(&forged, 4, alice.public_key()), "signed by someone else");
}

/// A member joined and signed in by hand: its session and id.
fn member(host: &host::HostHandle, invite: &freespeak_core::Invite, name: &str) -> (TcpStream, freespeak_core::channel::Keys, u32) {
    let key = &invite.host_public_key;
    let me = DeviceIdentity::generate(false, name).unwrap();
    let raw = invite.encode_raw();
    let joined = exchange(host.local_addr, key, |nonce, box_public| Control::JoinRequest2 {
        invite_raw: protocol::seal_invite(&raw, box_public, nonce).unwrap(),
        device_public_key: me.public_key().to_vec(),
        pseudonym: name.into(),
        bot: false,
        signature: me.sign(&protocol::join2_sign_payload(nonce, &raw, name, false)).unwrap(),
        protocol: protocol::PROTOCOL,
    });
    let Control::JoinAccept2 { space_id, .. } = joined else { panic!("{joined:?}") };
    let (mut sock, mut keys, nonce, _) = open(host.local_addr, key);
    let auth = Control::Auth2 { device_public_key: me.public_key().to_vec(), signature: me.sign(&protocol::auth2_sign_payload(&nonce, key, &space_id)).unwrap(), protocol: protocol::PROTOCOL };
    keys.to_host.write(&mut sock, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 1, auth.encode())).unwrap();
    loop {
        let f = keys.to_device.read(&mut sock, 1 << 24).unwrap();
        if f.channel == CHANNEL_CONTROL {
            if let Ok(Control::AuthOk2 { your_id, .. }) = Control::decode(&f.payload) {
                return (sock, keys, your_id);
            }
        }
    }
}

/// Send one UDP bind for `leaf` (with `cookie` echoed when given) and read the host's answer.
fn bind_once(udp: &std::net::UdpSocket, to: std::net::SocketAddr, bind_key: &[u8; 32], leaf: u32, cookie: &[u8]) -> Option<Vec<u8>> {
    bind_once_as(udp, to, bind_key, leaf, cookie, false)
}

/// As [`bind_once`]; `tags`: as a device that asks for tagged datagrams, whose answer must carry one.
fn bind_once_as(udp: &std::net::UdpSocket, to: std::net::SocketAddr, bind_key: &[u8; 32], leaf: u32, cookie: &[u8], tags: bool) -> Option<Vec<u8>> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = freespeak_core::frame::unix_millis().max(SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1);
    SEQ.store(seq, std::sync::atomic::Ordering::SeqCst);
    let mut payload = protocol::udp_bind_token(bind_key, leaf, seq).to_vec();
    payload.extend_from_slice(cookie);
    let flags = if tags { protocol::UDP_BIND_MAC } else { 0 };
    udp.send_to(&WireFrame::new(CHANNEL_VOICE, leaf, flags, seq, payload).encode().unwrap(), to).unwrap();
    let mut buf = [0u8; 2048];
    let (n, _) = udp.recv_from(&mut buf).ok()?;
    let raw = if tags { protocol::udp_mac_open(&protocol::udp_mac_key(bind_key), &buf[..n])? } else { &buf[..n] };
    Some(WireFrame::decode(raw).ok()?.payload)
}

/// Bind as a well-behaved device does: answer the host's cookie, until it says bound.
fn bind(udp: &std::net::UdpSocket, to: std::net::SocketAddr, bind_key: &[u8; 32], leaf: u32) {
    bind_as(udp, to, bind_key, leaf, false);
}

fn bind_as(udp: &std::net::UdpSocket, to: std::net::SocketAddr, bind_key: &[u8; 32], leaf: u32, tags: bool) {
    let mut cookie = Vec::new();
    for _ in 0..4 {
        let ack = bind_once_as(udp, to, bind_key, leaf, &cookie, tags).expect("no bind answer");
        if ack.len() == 8 {
            return;
        }
        cookie = ack[8..].to_vec();
    }
    panic!("never bound");
}

fn udp_near(host: &host::HostHandle) -> std::net::UdpSocket {
    let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    udp.set_read_timeout(Some(Duration::from_millis(800))).unwrap();
    let _ = host;
    udp
}

/// Voice frames with this sequence number that reach `sock` within a while.
fn hears(sock: &mut TcpStream, keys: &mut freespeak_core::channel::Keys, seq: u64) -> bool {
    sock.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
    let end = std::time::Instant::now() + Duration::from_secs(3);
    while std::time::Instant::now() < end {
        if let Ok(f) = keys.to_device.read(sock, 1 << 24) {
            if f.channel == CHANNEL_VOICE && f.sequence == seq {
                return true;
            }
        }
    }
    false
}

fn seat_voice_members(host: &host::HostHandle, members: [u32; 2]) {
    for leaf in members {
        host.apply_mod_op(ModOp::Move { leaf, room_id: GENERAL_VOICE_ROOM_ID }).unwrap();
    }
}

/// The host cannot authenticate voice (it is end-to-end encrypted), so what
/// it relays must not depend on a sequence number anyone can forge: one
/// spoofed datagram from a member's address must not silence them.
#[test]
fn a_spoofed_voice_packet_cannot_silence_a_member() {
    let root = tmp("spoof");
    let host = start(&root);
    let invite = host.issue_invite(3600, 4).unwrap();
    let (mut a, mut akeys, aleaf) = member(&host, &invite, "alice");
    let (mut b, mut bkeys, bleaf) = member(&host, &invite, "bob");
    seat_voice_members(&host, [aleaf, bleaf]);
    let udp = udp_near(&host);
    bind(&udp, host.local_addr, &akeys.bind, aleaf);
    // From Alice's own address, as a spoofer on the path could send it.
    udp.send_to(&WireFrame::new(CHANNEL_VOICE, aleaf, 0, u64::MAX - 1, vec![1; 40]).encode().unwrap(), host.local_addr).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    akeys.to_host.write(&mut a, &WireFrame::new(CHANNEL_VOICE, aleaf, 0, 5, vec![2; 40])).unwrap();
    assert!(hears(&mut b, &mut bkeys, 5), "alice's real voice was shut out");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// A bind proves the session, not the address: voice goes to an address only
/// once it has answered the host's cookie, so a member cannot aim the room's
/// voice at somebody else.
#[test]
fn a_bind_whose_cookie_is_not_answered_gets_no_voice() {
    let root = tmp("reflect");
    let host = start(&root);
    let invite = host.issue_invite(3600, 4).unwrap();
    let (mut a, mut akeys, aleaf) = member(&host, &invite, "alice");
    let (mut b, mut bkeys, bleaf) = member(&host, &invite, "bob");
    seat_voice_members(&host, [aleaf, bleaf]);
    let victim = udp_near(&host);
    let _ = bind_once(&victim, host.local_addr, &bkeys.bind, bleaf, &[]);
    akeys.to_host.write(&mut a, &WireFrame::new(CHANNEL_VOICE, aleaf, 0, 7, vec![2; 40])).unwrap();
    let mut buf = [0u8; 2048];
    let got = victim.recv_from(&mut buf).ok().and_then(|(n, _)| WireFrame::decode(&buf[..n]).ok());
    assert!(got.as_ref().is_none_or(|f| f.payload.len() <= 16), "voice went to an address that never answered: {got:?}");
    // Bob still hears Alice, over his session.
    assert!(hears(&mut b, &mut bkeys, 7), "the TCP fallback lost the voice");
    // Answered, the address gets voice.
    bind(&victim, host.local_addr, &bkeys.bind, bleaf);
    akeys.to_host.write(&mut a, &WireFrame::new(CHANNEL_VOICE, aleaf, 0, 8, vec![2; 40])).unwrap();
    let mut heard = false;
    for _ in 0..4 {
        if let Ok((n, _)) = victim.recv_from(&mut buf) {
            heard |= WireFrame::decode(&buf[..n]).is_ok_and(|f| f.sequence == 8);
        }
    }
    assert!(heard, "a bound address got no voice");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// A device that asks for tags gets every datagram from the host tagged with
/// its own session's key; a device that does not (an older client) gets
/// them as before, untagged, from the same relay.
#[test]
fn voice_is_tagged_only_for_devices_that_ask() {
    let root = tmp("udpmac");
    let host = start(&root);
    let invite = host.issue_invite(3600, 4).unwrap();
    let (mut a, mut akeys, aleaf) = member(&host, &invite, "alice");
    let (_b, bkeys, bleaf) = member(&host, &invite, "bob");
    let (_c, ckeys, cleaf) = member(&host, &invite, "carol");
    seat_voice_members(&host, [aleaf, bleaf]);
    seat_voice_members(&host, [cleaf, cleaf]);
    let (bob, carol) = (udp_near(&host), udp_near(&host));
    bind_as(&bob, host.local_addr, &bkeys.bind, bleaf, true);
    bind_as(&carol, host.local_addr, &ckeys.bind, cleaf, false);
    akeys.to_host.write(&mut a, &WireFrame::new(CHANNEL_VOICE, aleaf, 0, 9, vec![2; 40])).unwrap();
    let mut buf = [0u8; 2048];
    let mut bob_got = false;
    for _ in 0..4 {
        let Ok((n, _)) = bob.recv_from(&mut buf) else { continue };
        assert!(WireFrame::decode(&buf[..n]).is_err(), "bob got an untagged datagram");
        assert!(protocol::udp_mac_open(&protocol::udp_mac_key(&ckeys.bind), &buf[..n]).is_none(), "tagged with another session's key");
        let inner = protocol::udp_mac_open(&protocol::udp_mac_key(&bkeys.bind), &buf[..n]).expect("bad tag");
        bob_got |= WireFrame::decode(inner).is_ok_and(|f| f.sequence == 9);
        if bob_got {
            break;
        }
    }
    assert!(bob_got, "bob got no voice");
    let mut carol_got = false;
    for _ in 0..4 {
        if let Ok((n, _)) = carol.recv_from(&mut buf) {
            carol_got |= WireFrame::decode(&buf[..n]).is_ok_and(|f| f.sequence == 9);
        }
    }
    assert!(carol_got, "an older client got no untagged voice");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
