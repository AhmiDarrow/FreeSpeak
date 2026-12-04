//! Subscriptions: a device gets full messages for the rooms it shows, and
//! for other rooms with history only an unread count (and whether it was
//! mentioned). Rooms without history always come in full: there would be
//! no way to catch up on them.

use std::time::{Duration, Instant};

use freespeak_core::client;
use freespeak_core::host::{self, HostConfig};
use freespeak_core::protocol::Unread;
use freespeak_core::rooms::{RoomKind, RoomOp};
use freespeak_core::space::SpaceEvent;
use freespeak_core::NodeKind;

fn tmp(label: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("fs-watch-{label}-{}-{nanos}", std::process::id()))
}

/// Chat lines and the last unread list that arrive within `wait`.
fn collect(c: &client::ClientHandle, wait: Duration) -> (Vec<(u32, String)>, Option<Vec<Unread>>) {
    let end = Instant::now() + wait;
    let (mut lines, mut unread) = (Vec::new(), None);
    while Instant::now() < end {
        while let Some(m) = c.try_recv() {
            lines.push((m.room_id, m.text));
        }
        while let Some(ev) = c.try_recv_space() {
            if let SpaceEvent::Unread(u) = ev {
                unread = Some(u);
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    (lines, unread)
}

#[test]
fn unwatched_rooms_with_history_bring_counts_not_messages() {
    let root = tmp("subs");
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .unwrap();
    // Room 1 keeps history; a second text room does not.
    host.apply_room_op(RoomOp::SetHistory { id: 1, on: true }).unwrap();
    host.apply_room_op(RoomOp::Create { name: "off-topic".into(), kind: RoomKind::Text, max_users: 0 }).unwrap();
    host.apply_room_op(RoomOp::SetHistory { id: 3, on: false }).unwrap();
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    client::join(root.join("ann"), &invite, Some("ann".into())).unwrap();
    client::join(root.join("ben"), &invite, Some("ben".into())).unwrap();
    let (ann, _) = client::chat(root.join("ann")).unwrap();
    let (ben, _) = client::chat(root.join("ben")).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let off_topic = 3;

    // Ben shows no room.
    ben.watch_rooms(false, &[]).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    collect(&ben, Duration::from_millis(200));
    ann.send_chat_in("one", 1).unwrap();
    ann.send_chat_in("two, @ben", 1).unwrap();
    ann.send_chat_in("three", 1).unwrap();
    ann.send_chat_in("no history here", off_topic).unwrap();
    let (lines, unread) = collect(&ben, Duration::from_millis(1800));
    assert_eq!(lines, vec![(off_topic, "no history here".to_string())], "only the node without history in full");
    assert_eq!(unread, Some(vec![Unread { room: 1, count: 3, mention: true }]));

    // Opening the room: its messages come in full again, and it is read.
    ben.watch_rooms(false, &[1]).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    ann.send_chat_in("four", 1).unwrap();
    let (lines, unread) = collect(&ben, Duration::from_millis(1800));
    assert_eq!(lines, vec![(1, "four".to_string())]);
    assert_eq!(unread, Some(Vec::new()), "nothing unread");

    drop((ann, ben));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
