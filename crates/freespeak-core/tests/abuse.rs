//! Abuse controls (large-spaces decision 8): slow mode per room, and limits
//! on how fast new members may join, per space and per invite.

use std::time::{Duration, Instant};

use freespeak_core::client;
use freespeak_core::host::{self, HostConfig};
use freespeak_core::rooms::RoomOp;
use freespeak_core::{HostSettings, NodeKind};

fn tmp(label: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("fs-abuse-{label}-{}-{nanos}", std::process::id()))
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

fn heard(c: &client::ClientHandle, wait: Duration) -> Vec<String> {
    let end = Instant::now() + wait;
    let mut out = Vec::new();
    while Instant::now() < end {
        while let Some(m) = c.try_recv() {
            out.push(m.text);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    out
}

#[test]
fn slow_mode_lets_one_message_through_per_wait() {
    let root = tmp("slow");
    let host = start(&root);
    host.apply_room_op(RoomOp::SetSlowMode { id: 1, secs: 60 }).unwrap();
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    client::join(root.join("ann"), &invite, Some("ann".into())).unwrap();
    client::join(root.join("ben"), &invite, Some("ben".into())).unwrap();
    let (ann, _) = client::chat(root.join("ann")).unwrap();
    let (ben, _) = client::chat(root.join("ben")).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    heard(&ben, Duration::from_millis(100));
    for t in ["first", "second", "third"] {
        ann.send_chat_in(t, 1).unwrap();
    }
    // The host (who may manage messages) is not slowed.
    host.send_chat_in("from the host", 1).unwrap();
    host.send_chat_in("again from the host", 1).unwrap();
    let mut got = heard(&ben, Duration::from_millis(1500));
    got.sort();
    assert_eq!(got, vec!["again from the host", "first", "from the host"], "ann's second and third were held back");
    // Too long a slow mode is refused.
    assert!(host.apply_room_op(RoomOp::SetSlowMode { id: 1, secs: 7 * 3600 }).is_err());
    drop((ann, ben));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_leaked_invite_cannot_fill_the_space_at_once() {
    let root = tmp("joins");
    let host = start(&root);
    let mut settings = HostSettings::load(&root.join("host").join("host-settings.txt")).unwrap_or_default();
    settings.invite_joins_per_minute = 2;
    host.apply_host_settings(settings).unwrap();
    let leaked = host.issue_invite(3600, 100).unwrap().to_string_token();
    client::join(root.join("a"), &leaked, Some("a".into())).unwrap();
    client::join(root.join("b"), &leaked, Some("b".into())).unwrap();
    let err = client::join(root.join("c"), &leaked, Some("c".into())).unwrap_err();
    assert!(err.to_string().contains("slowly"), "{err}");
    // Another invite is counted on its own.
    let other = host.issue_invite(3600, 5).unwrap().to_string_token();
    client::join(root.join("d"), &other, Some("d".into())).unwrap();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
