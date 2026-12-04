//! Room history: the host keeps each text room's messages, and gives them
//! to members who ask only for rooms the host turned history on for.

use std::time::{Duration, Instant};

use freespeak_core::client;
use freespeak_core::host::{self, HostConfig};
use freespeak_core::rooms::RoomOp;
use freespeak_core::space::{HistoryEntry, SpaceEvent};
use freespeak_core::NodeKind;

fn tmp(label: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("fs-history-{label}-{}-{nanos}", std::process::id()))
}

fn history(c: &client::ClientHandle, room: u32, before: u64) -> (Vec<HistoryEntry>, bool) {
    // Earlier events are not the answer.
    while c.try_recv_space().is_some() {}
    c.request_history(room, before, 50).unwrap();
    let start = Instant::now();
    loop {
        if let Some(SpaceEvent::History { room: r, items, more }) = c.try_recv_space() {
            assert_eq!(r, room);
            return (items, more);
        }
        assert!(start.elapsed() < Duration::from_secs(10), "no answer");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn texts(items: &[HistoryEntry]) -> Vec<String> {
    items.iter().filter_map(|e| e.chat.as_ref().map(|c| c.text.clone())).collect()
}

fn local_history(host: &host::HostHandle) -> Vec<HistoryEntry> {
    host.request_history(1, 0, 50).unwrap();
    let start = Instant::now();
    loop {
        if let Some(SpaceEvent::History { room: 1, items, .. }) = host.try_recv_space() {
            return items;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "no local history answer");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn history_is_kept_and_given_only_where_the_host_allows() {
    let root = tmp("rooms");
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .unwrap();
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    client::join(root.join("ann"), &invite, Some("ann".into())).unwrap();
    client::join(root.join("ben"), &invite, Some("ben".into())).unwrap();
    let (ann, _) = client::chat(root.join("ann")).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    host.apply_room_op(RoomOp::SetHistory { id: 1, on: false }).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    // Said while history is off: never kept, so turning it on later does not show it.
    ann.send_chat_in("said before history", 1).unwrap();
    std::thread::sleep(Duration::from_millis(300));

    // The host turns history on for the room.
    host.apply_room_op(RoomOp::SetHistory { id: 1, on: true }).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    for i in 1..=5 {
        ann.send_chat_in(&format!("hello {i}"), 1).unwrap();
    }
    // Ben was not here for those.
    let (ben, _) = client::chat(root.join("ben")).unwrap();
    // Each message is sealed: it opens once ben's device has its key from the mailbox.
    let start = Instant::now();
    let (items, more) = loop {
        let (items, more) = history(&ben, 1, 0);
        if items.iter().all(|e| e.chat.as_ref().is_some_and(|c| !c.locked)) || start.elapsed() > Duration::from_secs(10) {
            break (items, more);
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    assert_eq!(texts(&items), (1..=5).map(|i| format!("hello {i}")).collect::<Vec<_>>());
    assert!(!more);
    assert!(items.iter().all(|e| e.chat.as_ref().unwrap().pseudonym == "ann"), "with the author's name");
    let seqs: Vec<u64> = items.iter().map(|e| e.seq).collect();
    assert!(seqs.windows(2).all(|w| w[0] < w[1]), "oldest first: {seqs:?}");

    // Paging back from the third.
    let (page, _) = history(&ben, 1, seqs[2]);
    assert_eq!(texts(&page), vec!["hello 1", "hello 2"]);

    // A member cannot switch history on for another room.
    ben.apply_room_op(RoomOp::SetHistory { id: 1, on: false }).ok();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(history(&ben, 1, 0).0.len(), 5, "still on");

    let retained = texts(&local_history(&host));
    assert_eq!(retained, texts(&items));
    host.apply_room_op(RoomOp::SetHistory { id: 1, on: false }).unwrap();
    assert!(local_history(&host).is_empty());

    drop((ann, ben));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
