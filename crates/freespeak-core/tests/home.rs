//! Home end to end: members get the Home their role may see, editors change
//! it under Edit Home, concurrent edits merge when they touch different
//! things, and custom widgets need their own permission.

use std::time::{Duration, Instant};

use freespeak_core::client;
use freespeak_core::home::{Home, HomeOp, Place};
use freespeak_core::host::{self, HostConfig};
use freespeak_core::roles::{ModOp, PERM_EDIT_HOME, PERM_SEND, PERM_VIEW, ROLE_ADMIN};
use freespeak_core::space::SpaceEvent;
use freespeak_core::NodeKind;

fn tmp(label: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("fs-home-{label}-{}-{nanos}", std::process::id()))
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

/// The next Home-related event.
fn next_home_event(c: &client::ClientHandle) -> SpaceEvent {
    let start = Instant::now();
    loop {
        match c.try_recv_space() {
            Some(e @ (SpaceEvent::Home { .. } | SpaceEvent::HomeChanged { .. } | SpaceEvent::HomeRejected { .. })) => return e,
            Some(_) => {}
            None => {
                assert!(start.elapsed() < Duration::from_secs(10), "no Home event");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

fn fetch(c: &client::ClientHandle, have: u64) -> (u64, Option<Home>) {
    c.request_home(have).unwrap();
    loop {
        if let SpaceEvent::Home { version, home } = next_home_event(c) {
            return (version, home.map(|h| *h));
        }
    }
}

fn retitle(id: u64, title: &str) -> HomeOp {
    HomeOp::ConfigureBlock { id, config: vec![("title".into(), title.into())], visible_to: vec![] }
}

fn member_id(host: &host::HostHandle, name: &str) -> u32 {
    host.snapshot().unwrap().members.iter().find(|m| m.pseudonym == name).unwrap().leaf
}

#[test]
fn home_is_shown_edited_merged_and_kept() {
    let root = tmp("e2e");
    let host = start(&root);
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    client::join(root.join("ann"), &invite, Some("ann".into())).unwrap();
    client::join(root.join("ben"), &invite, Some("ben".into())).unwrap();
    let (ann, _) = client::chat(root.join("ann")).unwrap();
    let (ben, _) = client::chat(root.join("ben")).unwrap();
    std::thread::sleep(Duration::from_millis(400));

    // Everyone starts with the starter Home; asking again with it is "current".
    let (v1, home) = fetch(&ben, 0);
    let home = home.unwrap();
    assert_eq!(home, Home::starter());
    assert_eq!(fetch(&ben, v1), (v1, None));

    // A member without Edit Home cannot change it.
    ben.edit_home(v1, &[retitle(100, "mine now")]).unwrap();
    match next_home_event(&ben) {
        SpaceEvent::HomeRejected { reason, .. } => assert!(reason.contains("may not edit"), "{reason}"),
        other => panic!("{other:?}"),
    }

    // Ann becomes an admin (who has Edit Home), Ben an editor without
    // custom widgets.
    host.apply_mod_op(ModOp::SetRole { leaf: member_id(&host, "ann"), role_id: ROLE_ADMIN }).unwrap();
    host.apply_mod_op(ModOp::CreateRole { name: "Editor".into(), permissions: PERM_VIEW | PERM_SEND | PERM_EDIT_HOME }).unwrap();
    host.apply_mod_op(ModOp::SetRole { leaf: member_id(&host, "ben"), role_id: 100 }).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    while ann.try_recv_space().is_some() {}
    while ben.try_recv_space().is_some() {}

    // Both edit version 1 at once, different blocks: both land.
    ann.edit_home(v1, &[retitle(100, "Patch 1.2 is out")]).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    ben.edit_home(v1, &[HomeOp::MoveBlock { id: 103, section: 10, place: Place { col: 0, row: 10, w: 12, h: 3 }, narrow: None }]).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let now = host.home().unwrap();
    assert_eq!(now.version, v1 + 2, "merged");
    assert_eq!(now.block(100).unwrap().setting("title"), Some("Patch 1.2 is out"));
    assert_eq!(now.block(103).unwrap().place.row, 10);

    // Ben edits the banner against version 1 too: Ann changed it since.
    while ben.try_recv_space().is_some() {}
    ben.edit_home(v1, &[retitle(100, "stale")]).unwrap();
    match next_home_event(&ben) {
        SpaceEvent::HomeRejected { reason, .. } => assert!(reason.contains("same part"), "{reason}"),
        other => panic!("{other:?}"),
    }

    // Custom widgets need their own permission.
    let script = HomeOp::AddBlock {
        section: 10,
        block: freespeak_core::home::Block { id: 900, kind: "script:status".into(), place: Place { col: 0, row: 14, w: 6, h: 2 }, narrow: None, visible_to: vec![], config: vec![] },
    };
    ben.edit_home(now.version, std::slice::from_ref(&script)).unwrap();
    match next_home_event(&ben) {
        SpaceEvent::HomeRejected { reason, .. } => assert!(reason.contains("custom widgets"), "{reason}"),
        other => panic!("{other:?}"),
    }

    // A block only admins see: Ben's view leaves it out, Ann's has it.
    let v = host
        .edit_home(now.version, vec![HomeOp::ConfigureBlock { id: 101, config: vec![("body".into(), "staff note".into())], visible_to: vec![ROLE_ADMIN] }])
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    host.apply_mod_op(ModOp::SetRole { leaf: member_id(&host, "ben"), role_id: freespeak_core::roles::ROLE_MEMBER }).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let (got, bens) = fetch(&ben, 0);
    assert_eq!(got, v);
    assert!(bens.unwrap().block(101).is_none(), "hidden from members");
    let (_, anns) = fetch(&ann, 0);
    assert_eq!(anns.unwrap().block(101).unwrap().setting("body"), Some("staff note"));

    drop((ann, ben));
    host.shutdown();
    drop(host);
    // Kept across a restart.
    let host = start(&root);
    assert_eq!(host.home().unwrap().version, v);
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// A member whose role changes is sent the Home their new role sees, without
/// Home itself changing, and asking again with the same version is "current"
/// only once they hold that view.
#[test]
fn a_role_change_sends_the_home_the_new_role_sees() {
    let root = tmp("role");
    let host = start(&root);
    let invite = host.issue_invite(3600, 2).unwrap().to_string_token();
    client::join(root.join("cam"), &invite, Some("cam".into())).unwrap();
    let (cam, _) = client::chat(root.join("cam")).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    let (v1, _) = fetch(&cam, 0);
    let v = host
        .edit_home(v1, vec![HomeOp::ConfigureBlock { id: 101, config: vec![("body".into(), "staff note".into())], visible_to: vec![ROLE_ADMIN] }])
        .unwrap();
    let (got, home) = fetch(&cam, 0);
    assert_eq!(got, v);
    assert!(home.unwrap().block(101).is_none(), "hidden from members");
    while cam.try_recv_space().is_some() {}
    host.apply_mod_op(ModOp::SetRole { leaf: member_id(&host, "cam"), role_id: ROLE_ADMIN }).unwrap();
    let pushed = loop {
        if let SpaceEvent::Home { version, home } = next_home_event(&cam) {
            break (version, home);
        }
    };
    assert_eq!(pushed.0, v, "Home itself did not change");
    assert_eq!(pushed.1.unwrap().block(101).unwrap().setting("body"), Some("staff note"), "the new role's view came at once");
    assert_eq!(fetch(&cam, v), (v, None), "current once they hold it");
    drop(cam);
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
