//! Large spaces: a device signing in gets only the host and itself, asks
//! for other members as it meets them, and pages through the member list.

use std::time::{Duration, Instant};

use freespeak_core::client;
use freespeak_core::host::{self, HostConfig};
use freespeak_core::space::SpaceEvent;
use freespeak_core::{HostSettings, NodeKind};

fn tmp(label: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("fs-roster-{label}-{}-{nanos}", std::process::id()))
}

fn page(c: &client::ClientHandle, from: u32, limit: u16, online: bool) -> (Vec<String>, Vec<u32>, u32, u32) {
    while c.try_recv_space().is_some() {}
    c.request_member_page(from, limit, online).unwrap();
    let start = Instant::now();
    loop {
        match c.try_recv_space() {
            Some(SpaceEvent::MemberPage { members, online, next, total }) => {
                return (members.into_iter().map(|m| m.pseudonym).collect(), online, next, total)
            }
            Some(_) => {}
            None => {
                assert!(start.elapsed() < Duration::from_secs(10), "no page");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

#[test]
fn a_large_space_sends_members_on_demand() {
    let root = tmp("large");
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .unwrap();
    // "Large" from two members on, for the test.
    let mut settings = HostSettings::load(&root.join("host").join("host-settings.txt")).unwrap_or_default();
    settings.full_roster_up_to = 2;
    host.apply_host_settings(settings).unwrap();
    let invite = host.issue_invite(3600, 8).unwrap().to_string_token();
    for name in ["ann", "ben", "cat", "dan"] {
        client::join(root.join(name), &invite, Some(name.into())).unwrap();
    }
    let (ann, _) = client::chat(root.join("ann")).unwrap();
    let (ben, _) = client::chat(root.join("ben")).unwrap();
    std::thread::sleep(Duration::from_millis(400));

    // Ben was told only about the host and himself.
    let names: Vec<String> = ben.snapshot().unwrap().members.into_iter().map(|m| m.pseudonym).collect();
    assert!(!names.contains(&"cat".to_string()), "{names:?}");

    // Ann speaks: Ben asks who she is, and then knows.
    ann.send_chat_in("hello", 1).unwrap();
    let start = Instant::now();
    loop {
        if ben.snapshot().unwrap().members.iter().any(|m| m.pseudonym == "ann") {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "ann never fetched");
        std::thread::sleep(Duration::from_millis(50));
    }

    // The member list, a page at a time: the host and ann, then the rest.
    let (first, _, next, total) = page(&ben, 0, 2, false);
    assert_eq!((first.len(), total), (2, 5));
    assert_ne!(next, 0);
    let (rest, _, end, _) = page(&ben, next, 10, false);
    assert_eq!(rest, vec!["ben", "cat", "dan"]);
    assert_eq!(end, 0, "the end");
    // Only those online: the host, ann and ben.
    let (online_names, online_ids, _, online_total) = page(&ben, 0, 10, true);
    assert_eq!(online_total, 3);
    assert_eq!(online_names.len(), 3);
    assert_eq!(online_ids.len(), 3);

    drop((ann, ben));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
