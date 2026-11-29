//! A member who was away while the group changed catches up when they come
//! back, even if the host was restarted in between.

use std::time::{Duration, Instant};

use freespeak_core::client;
use freespeak_core::host::{self, HostConfig};
use freespeak_core::NodeKind;

fn tmp() -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("freespeak-catchup-{}-{nanos}", std::process::id()))
}

/// A port nobody is using right now, so the host can come back on the same one.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn start_host(root: &std::path::Path, port: u16) -> host::HostHandle {
    host::start(HostConfig {
        data_dir: root.join("host"),
        bind: format!("127.0.0.1:{port}"),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("host")
}

#[test]
fn a_member_away_during_a_join_catches_up_after_the_host_restarts() {
    let root = tmp();
    let port = free_port();
    let host = start_host(&root, port);
    let token = host.issue_invite(3600, 4).unwrap().to_string_token();
    let _ = client::join(root.join("alice"), &token, Some("alice".into())).unwrap();
    // Alice is away. Bob joins: a group change Alice has not seen.
    let _ = client::join(root.join("bob"), &token, Some("bob".into())).unwrap();
    host.shutdown();
    std::thread::sleep(Duration::from_millis(300));

    let host = start_host(&root, port);
    let (alice, _) = client::chat(root.join("alice")).expect("alice comes back");
    let (bob, _) = client::chat(root.join("bob")).expect("bob comes back");
    std::thread::sleep(Duration::from_millis(400));
    // Only someone who caught up on Bob's join can read what Bob writes.
    let start = Instant::now();
    let mut heard = false;
    while !heard && start.elapsed() < Duration::from_secs(15) {
        let _ = bob.send_chat("hello alice");
        let until = Instant::now() + Duration::from_millis(500);
        while !heard && Instant::now() < until {
            match alice.try_recv() {
                Some(m) => heard = m.text == "hello alice",
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }
    assert!(heard, "alice did not catch up on bob's join after the host restarted");
    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
