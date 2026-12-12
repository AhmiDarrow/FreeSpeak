//! Host + two clients on localhost: exchange messages, then remove one and
//! prove they hear nothing more, cannot sign in again, and are gone from
//! everyone's member list.

use std::time::{Duration, Instant};

use freespeak_core::client;
use freespeak_core::host::{self, HostConfig};

fn wait_for<T>(timeout: Duration, mut pred: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(m) = pred() {
            return m;
        }
        if start.elapsed() > timeout {
            panic!("timed out waiting for an expected event");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn two_clients_chat_then_a_removed_member_is_cut_off() {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("freespeak-itest-{pid}-{nanos}"));
    let host_dir = root.join("host");
    let alice_dir = root.join("alice");
    let bob_dir = root.join("bob");

    let host = host::start(HostConfig {
        data_dir: host_dir,
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: freespeak_core::NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("start host");

    let invite = host
        .issue_invite(3600, 8)
        .expect("issue invite");
    let token = invite.to_string_token();

    let alice_join = client::join(alice_dir.clone(), &token, Some("alice".into())).expect("alice join");
    let bob_join = client::join(bob_dir.clone(), &token, Some("bob".into())).expect("bob join");
    assert_eq!(alice_join.host_fingerprint, bob_join.host_fingerprint);
    assert!(!alice_join.host_fingerprint.is_empty());

    let (alice, _) = client::chat(alice_dir).expect("alice chat");
    let (bob, _) = client::chat(bob_dir.clone()).expect("bob chat");

    // Let catch-up commits (alice's add, bob's add) apply so both see the
    // same membership before we compare safety numbers or chat.
    std::thread::sleep(Duration::from_millis(400));
    let alice_snap = alice.snapshot().expect("alice snapshot");
    let bob_snap = bob.snapshot().expect("bob snapshot");
    assert_eq!(alice_snap.safety_number, bob_snap.safety_number);

    alice.send_chat("hello from alice").expect("alice send");
    let m = wait_for(Duration::from_secs(8), || {
        bob.try_recv().filter(|m| m.text == "hello from alice")
    });
    assert_eq!(m.pseudonym, "alice");

    bob.send_chat("hi alice, it's bob").expect("bob send");
    let m = wait_for(Duration::from_secs(8), || {
        alice.try_recv().filter(|m| m.text == "hi alice, it's bob")
    });
    assert_eq!(m.pseudonym, "bob");

    // Host (admin) can also participate.
    host.send_chat("host here").expect("host send");
    let _ = wait_for(Duration::from_secs(8), || {
        alice.try_recv().filter(|m| m.text == "host here")
    });

    // Remove Bob. The others keep talking; Bob hears none of it, cannot
    // sign in again, and is gone from Alice's member list.
    let bob_id = bob_join.leaf;
    host.remove(bob_id).expect("remove bob");
    std::thread::sleep(Duration::from_millis(400));

    alice.send_chat("secret after bob left").expect("alice post-remove send");
    let _ = wait_for(Duration::from_secs(8), || {
        host.try_recv()
            .filter(|m| m.text == "secret after bob left")
    });
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until {
        if let Some(m) = bob.try_recv() {
            assert_ne!(m.text, "secret after bob left", "a removed member heard a new message");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // Bob is told, and stops trying to sign back in.
    let _ = wait_for(Duration::from_secs(8), || {
        bob.try_recv_space().filter(|ev| {
            matches!(ev, freespeak_core::SpaceEvent::Connection(freespeak_core::ConnectionStatus::Ended(freespeak_core::EndReason::Removed)))
        })
    });
    bob.shutdown();
    assert!(client::chat(bob_dir).is_err(), "a removed member signed in again");
    let members = alice.snapshot().expect("alice snapshot").members;
    assert!(members.iter().all(|m| m.leaf != bob_id), "the removed member is still listed");

    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
