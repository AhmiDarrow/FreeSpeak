//! A member connecting costs everyone else one small message, not the whole
//! space state (large-spaces decision 5): the full rooms and roles go only
//! to the device that just connected.

use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use freespeak_core::channel::Keys;
use freespeak_core::frame::{read_tcp_frame, write_tcp_frame, WireFrame, CHANNEL_APPLICATION, CHANNEL_CONTROL};
use freespeak_core::host::{self, HostConfig};
use freespeak_core::protocol::{self, AppPayload, Control};
use freespeak_core::rooms::GENERAL_VOICE_ROOM_ID;
use freespeak_core::{client, DeviceIdentity, NodeKind};

fn tmp(label: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("fs-deltas-{label}-{}-{nanos}", std::process::id()))
}

/// Greet the host and open the channel.
fn open(addr: SocketAddr, host_key: &[u8]) -> (TcpStream, Keys, [u8; 32], Vec<u8>) {
    let mut sock = TcpStream::connect(addr).unwrap();
    sock.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let hello = Control::decode(&read_tcp_frame(&mut sock).unwrap().payload).unwrap();
    let (nonce, _, box_public) = protocol::check_hello(&hello, host_key).unwrap();
    let (sealed, keys) = freespeak_core::channel::device_open(&box_public, &nonce).unwrap();
    write_tcp_frame(&mut sock, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 0, Control::Channel { sealed }.encode())).unwrap();
    (sock, keys, nonce, box_public)
}

/// Every application payload that arrives within `wait`.
fn read_apps(sock: &mut TcpStream, keys: &mut Keys, wait: Duration) -> Vec<AppPayload> {
    sock.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
    let end = Instant::now() + wait;
    let mut out = Vec::new();
    while Instant::now() < end {
        if let Ok(f) = keys.to_device.read(sock, 1 << 24) {
            if f.channel == CHANNEL_APPLICATION {
                out.push(protocol::decode_app_payload(&f.payload).unwrap());
            }
        }
    }
    out
}

fn kinds(apps: &[AppPayload]) -> Vec<&'static str> {
    apps.iter()
        .map(|a| match a {
            AppPayload::RoomState(_) => "rooms",
            AppPayload::RoleState(_) => "roles",
            AppPayload::RoomSeats(_) => "seats",
            AppPayload::RoleChanges(_) => "role changes",
            AppPayload::Roster(_) => "roster",
            AppPayload::HostPolicy { .. } => "policy",
            AppPayload::GameIndex { .. } => "game",
            _ => "other",
        })
        .collect()
}

#[test]
fn others_hear_only_that_someone_arrived() {
    let root = tmp("arrive");
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .unwrap();
    let invite = host.issue_invite(3600, 5).unwrap();
    let key = invite.host_public_key.clone();
    let me = DeviceIdentity::generate(false, "watcher").unwrap();

    // Join, then sign in, by hand.
    let (mut sock, mut keys, nonce, box_public) = open(host.local_addr, &key);
    let raw = invite.encode_raw();
    let sig = me.sign(&protocol::join2_sign_payload(&nonce, &raw, "watcher", false)).unwrap();
    let req = Control::JoinRequest2 {
        invite_raw: protocol::seal_invite(&raw, &box_public, &nonce).unwrap(),
        device_public_key: me.public_key().to_vec(),
        pseudonym: "watcher".into(),
        bot: false,
        signature: sig,
        protocol: protocol::PROTOCOL,
    };
    keys.to_host.write(&mut sock, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 1, req.encode())).unwrap();
    let Control::JoinAccept2 { space_id, .. } = Control::decode(&keys.to_device.read(&mut sock, 1 << 20).unwrap().payload).unwrap() else {
        panic!("not accepted")
    };
    let (mut sock, mut keys, nonce, _) = open(host.local_addr, &key);
    let sig = me.sign(&protocol::auth2_sign_payload(&nonce, &key, &space_id)).unwrap();
    let auth = Control::Auth2 { device_public_key: me.public_key().to_vec(), signature: sig, protocol: protocol::PROTOCOL };
    keys.to_host.write(&mut sock, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 1, auth.encode())).unwrap();

    // On connecting, this device gets the whole state.
    let first = kinds(&read_apps(&mut sock, &mut keys, Duration::from_millis(1500)));
    for want in ["roster", "policy", "rooms", "roles"] {
        assert!(first.contains(&want), "{want} missing from {first:?}");
    }

    // A member arriving in the hub changes the roster. Voice is opt-in.
    client::join(root.join("ann"), &invite.to_string_token(), Some("ann".into())).unwrap();
    let (ann, _) = client::chat(root.join("ann")).unwrap();
    let after = read_apps(&mut sock, &mut keys, Duration::from_millis(1500));
    let k = kinds(&after);
    assert!(!k.contains(&"rooms") && !k.contains(&"roles") && !k.contains(&"policy"), "the whole state again: {k:?}");
    assert!(!k.contains(&"seats"), "connecting unexpectedly changed voice seats: {k:?}");
    assert!(k.contains(&"roster"), "no roster change for the new member: {k:?}");
    ann.join_room(GENERAL_VOICE_ROOM_ID).unwrap();
    let joined = kinds(&read_apps(&mut sock, &mut keys, Duration::from_millis(1500)));
    assert!(joined.contains(&"seats"), "no seat change after joining voice: {joined:?}");
    assert!(!joined.contains(&"rooms") && !joined.contains(&"roles") && !joined.contains(&"policy"), "the whole state after joining voice: {joined:?}");
    drop(ann);
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
