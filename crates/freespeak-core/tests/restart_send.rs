//! What a member sends right after restarting FreeSpeak arrives: the first
//! message, sent once, with nothing changing in the space in between.

use std::time::{Duration, Instant};

use freespeak_core::client;
use freespeak_core::host::{self, HostConfig};
use freespeak_core::NodeKind;

fn tmp() -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("freespeak-restart-send-{}-{nanos}", std::process::id()))
}

fn hear(c: &client::ClientHandle, text: &str, within: Duration) -> bool {
    let until = Instant::now() + within;
    while Instant::now() < until {
        match c.try_recv() {
            Some(m) if m.text == text => return true,
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    false
}

#[test]
fn the_first_message_after_a_restart_arrives() {
    let root = tmp();
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("host");
    let token = host.issue_invite(3600, 4).unwrap().to_string_token();
    let _ = client::join(root.join("alice"), &token, Some("alice".into())).unwrap();
    let _ = client::join(root.join("bob"), &token, Some("bob".into())).unwrap();
    let (alice, _) = client::chat(root.join("alice")).expect("alice");
    let (bob, _) = client::chat(root.join("bob")).expect("bob");
    std::thread::sleep(Duration::from_millis(400));

    alice.send_chat("before").unwrap();
    alice.send_chat("before, again").unwrap();
    assert!(hear(&bob, "before, again", Duration::from_secs(10)), "bob did not hear alice at all");

    // Alice closes FreeSpeak and opens it again. Nobody joins or leaves.
    alice.shutdown();
    std::thread::sleep(Duration::from_millis(300));
    let (alice, _) = client::chat(root.join("alice")).expect("alice comes back");
    std::thread::sleep(Duration::from_millis(400));

    alice.send_chat("after").unwrap();
    assert!(hear(&bob, "after", Duration::from_secs(10)), "the first message after a restart was dropped");

    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
