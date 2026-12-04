//! Whoever can open a node sees the files in it: the host keeps them, sealed, and gives them to
//! people who were away or joined later, also once the sender has left; and to nobody else.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use freespeak_core::client::{self, ClientHandle};
use freespeak_core::host::{self, HostConfig, HostHandle};
use freespeak_core::host_settings::HostSettings;
use freespeak_core::paths::DataDir;
use freespeak_core::protocol;
use freespeak_core::roles::{ModOp, PERM_VIEW, ROLE_MEMBER};
use freespeak_core::rooms::{RoomKind, RoomOp};
use freespeak_core::space::SpaceEvent;
use freespeak_core::transfer::{ControlKind, TransferControl, TransferEvent, TransferId};
use freespeak_core::NodeKind;

struct Tmp(PathBuf);

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tmp(label: &str) -> Tmp {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    Tmp(std::env::temp_dir().join(format!("fs-kept-{label}-{}-{nanos}", std::process::id())))
}

/// A port of this computer's that is free now, for a host that stops and starts again on it.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn start(dir: PathBuf, port: u16) -> HostHandle {
    host::start(HostConfig { data_dir: dir, bind: format!("127.0.0.1:{port}"), advertise: None, node: NodeKind::Combined, impair: Default::default() }).unwrap()
}

/// Enough for several pieces, each different.
fn body(seed: u8) -> Vec<u8> {
    (0..700_000u32).map(|i| (i / 977) as u8 ^ seed).collect()
}

/// Where the host keeps a file once it is whole.
fn kept(host: &std::path::Path, room: u32) -> usize {
    std::fs::read_dir(host.join("room-files").join(room.to_string())).map(|d| d.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "meta")).count()).unwrap_or(0)
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Asks for `room`'s newest page until it names a file called `name`; that file, once here.
fn file_from_history(c: &ClientHandle, room: u32, name: &str) -> Option<(u32, Vec<u8>)> {
    let t = Instant::now();
    let mut author = None;
    let mut path = None;
    let mut asked = Instant::now() - Duration::from_secs(5);
    while t.elapsed() < Duration::from_secs(20) {
        if author.is_none() && asked.elapsed() > Duration::from_secs(1) {
            asked = Instant::now();
            c.request_history(room, 0, 50).unwrap();
        }
        match c.try_recv_space() {
            Some(SpaceEvent::History { items, .. }) => {
                for e in items {
                    let Some(ev) = e.file else { continue };
                    let (man, here) = match ev {
                        TransferEvent::Offered(m) | TransferEvent::Held(m) => (m, None),
                        TransferEvent::Completed { manifest, path, .. } => (manifest, Some(path)),
                        other => panic!("{other:?}"),
                    };
                    if man.name == name {
                        author = Some(e.author);
                        path = path.or(here);
                    }
                }
            }
            Some(SpaceEvent::Transfer { event: TransferEvent::Completed { manifest, path: p, .. }, .. }) if manifest.name == name => path = Some(p),
            Some(SpaceEvent::Transfer { event: TransferEvent::Failed { reason, .. }, .. }) => panic!("{reason}"),
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(20)),
        }
        if let (Some(a), Some(p)) = (author, &path) {
            return Some((a, std::fs::read(p).unwrap()));
        }
    }
    None
}

#[test]
fn people_who_were_away_get_the_files_of_a_node_after_the_sender_left_and_the_host_restarted() {
    let root = tmp("away");
    let port = free_port();
    let host = start(root.0.join("host"), port);
    let invite = host.issue_invite(3600, 8).unwrap().to_string_token();
    client::join(root.0.join("ann"), &invite, Some("ann".into())).unwrap();
    client::join(root.0.join("ben"), &invite, Some("ben".into())).unwrap();
    let (ann, _) = client::chat(root.0.join("ann")).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    let ann_leaf = ann.snapshot().unwrap().members.iter().find(|m| m.pseudonym == "ann").map(|m| m.leaf);
    ann.offer_transfer_bytes_in("trip.png", &body(1), 0, 1).unwrap();
    until("the host has the whole file", || kept(&root.0.join("host"), 1) == 1);
    ann.shutdown();

    // Ben was a member and away; Cat joins only now. Neither has ever met Ann's device.
    let (ben, _) = client::chat(root.0.join("ben")).unwrap();
    let (from, bytes) = file_from_history(&ben, 1, "trip.png").expect("ben gets the file");
    assert_eq!((Some(from), bytes == body(1)), (ann_leaf, true), "whole, and from its sender");
    client::join(root.0.join("cat"), &invite, Some("cat".into())).unwrap();
    let (cat, _) = client::chat(root.0.join("cat")).unwrap();
    assert!(file_from_history(&cat, 1, "trip.png").expect("cat gets the file").1 == body(1));
    cat.shutdown();

    // What the host holds is not the file.
    let dir = root.0.join("host").join("room-files").join("1");
    let sealed = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "data")).unwrap();
    let (sealed, plain) = (std::fs::read(sealed).unwrap(), body(1));
    assert!(!sealed.windows(64).any(|w| w == &plain[..64]), "the host keeps it sealed");

    // Asked again, Ben's device has it already.
    assert!(file_from_history(&ben, 1, "trip.png").unwrap().1 == body(1));
    ben.shutdown();
    host.shutdown();
    drop(host);

    std::thread::sleep(Duration::from_millis(500));
    let host = start(root.0.join("host"), port);
    // Ann, whose device lost its copies, gets her own file back.
    let _ = std::fs::remove_dir_all(root.0.join("ann").join("transfers"));
    let spaces = std::fs::read_dir(root.0.join("ann")).unwrap().flatten().map(|e| e.path().join("transfers")).filter(|p| p.is_dir()).collect::<Vec<_>>();
    for s in spaces {
        let _ = std::fs::remove_dir_all(s);
    }
    let (ann, _) = client::chat(root.0.join("ann")).unwrap();
    assert!(file_from_history(&ann, 1, "trip.png").expect("ann gets her own back").1 == body(1));
    ann.shutdown();
    host.shutdown();
}

#[test]
fn a_file_goes_only_to_those_who_may_read_the_node_back_and_goes_when_its_sender_takes_it_back() {
    let root = tmp("private");
    let host = start(root.0.join("host"), 0);
    let invite = host.issue_invite(3600, 8).unwrap().to_string_token();
    host.apply_room_op(RoomOp::Create { name: "Staff".into(), kind: RoomKind::Text, max_users: 0 }).unwrap();
    let saved = DataDir::new(root.0.join("host")).host_settings();
    let mut staff = 0;
    until("the node is made", || {
        staff = HostSettings::load(&saved).ok().and_then(|s| s.rooms.iter().find(|r| r.name == "Staff").map(|r| r.id)).unwrap_or(0);
        staff != 0
    });
    host.apply_room_op(RoomOp::SetPrivate { id: staff, private: true }).unwrap();
    host.apply_mod_op(ModOp::SetOverride { room_id: staff, role_id: ROLE_MEMBER, permissions: 0, mask: PERM_VIEW }).unwrap();
    client::join(root.0.join("eve"), &invite, Some("eve".into())).unwrap();
    let (eve, _) = client::chat(root.0.join("eve")).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    let man = host.offer_transfer_bytes_in("plans.png", &body(2), 0, staff).unwrap();
    until("the host keeps its own member's file", || kept(&root.0.join("host"), staff) == 1);

    // Eve knows the file's id and asks for it: not a piece comes, and the node's page is empty.
    eve.send_payload(protocol::encode_app_transfer_control(&TransferControl { id: man.id, kind: ControlKind::Request, index: 0 })).unwrap();
    eve.request_history(staff, 0, 50).unwrap();
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(3) {
        match eve.try_recv_space() {
            Some(SpaceEvent::History { items, .. }) => assert!(items.is_empty()),
            Some(SpaceEvent::Transfer { event, .. }) => panic!("eve was given {event:?}"),
            _ => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    // Nor can she take it away.
    eve.send_payload(protocol::encode_app_transfer_control(&TransferControl { id: man.id, kind: ControlKind::Cancel, index: 0 })).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(kept(&root.0.join("host"), staff), 1);
    // An id nobody sent asks for nothing.
    eve.send_payload(protocol::encode_app_transfer_control(&TransferControl { id: TransferId([9; 16]), kind: ControlKind::Request, index: u32::MAX })).unwrap();

    // Its sender takes a file back, and a node without history keeps none.
    let mine = eve.offer_transfer_bytes_in("mine.png", &body(3), 0, 1).unwrap();
    until("eve's file is kept", || kept(&root.0.join("host"), 1) == 1);
    eve.control_transfer(mine.id, ControlKind::Cancel).unwrap();
    until("taken back, it is gone", || kept(&root.0.join("host"), 1) == 0);
    host.apply_room_op(RoomOp::SetHistory { id: 1, on: false }).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    eve.offer_transfer_bytes_in("now.png", &body(4), 0, 1).unwrap();
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(kept(&root.0.join("host"), 1), 0, "no history, nothing kept");
    // A deleted node's files go with it.
    host.apply_room_op(RoomOp::Delete { id: staff }).unwrap();
    until("the node's files go", || !root.0.join("host").join("room-files").join(staff.to_string()).exists());
    eve.shutdown();
    host.shutdown();
}
