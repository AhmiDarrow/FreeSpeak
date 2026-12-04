//! Permission enforcement, unauthorized client attempts, bot join, commands,
//! and per-room isolation.

use std::time::{Duration, Instant};

use freespeak_core::client;
use freespeak_core::host::{self, HostConfig};
use freespeak_core::roles::{
    ModOp, RoleState, MEMBER_PERMS, MOD_PERMS, PERM_ASSIGN_ROLES, PERM_BAN, PERM_MANAGE_ROLES, PERM_SEND, PERM_VIEW, ROLE_ADMIN,
    ROLE_GUEST, ROLE_MEMBER, ROLE_MODERATOR,
};
use freespeak_core::rooms::{RoomKind, RoomOp, GENERAL_TEXT_ROOM_ID, GENERAL_VOICE_ROOM_ID};
use freespeak_core::space::SpaceEvent;
use freespeak_core::NodeKind;

fn tmp(label: &str) -> std::path::PathBuf {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("freespeak-pb-{label}-{pid}-{nanos}"))
}

/// Bots read only rooms opened to them (protocol 3): open `room` to `bot`.
fn open_to_bot(host: &host::HostHandle, root: &std::path::Path, room: u32, bot: u32) {
    let mut s = freespeak_core::HostSettings::load(&root.join("host").join("host-settings.txt")).unwrap_or_default();
    s.open_to_bot(room, bot, true);
    host.apply_host_settings(s).unwrap();
    std::thread::sleep(Duration::from_millis(400));
}

fn wait_for<T>(timeout: Duration, mut pred: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(v) = pred() {
            return v;
        }
        if start.elapsed() > timeout {
            panic!("timed out after {timeout:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn drain_roles(rx: impl Fn() -> Option<SpaceEvent>) -> Option<RoleState> {
    let mut last = None;
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(800) {
        match rx() {
            Some(SpaceEvent::Roles(s)) => last = Some(s),
            Some(_) => {}
            None => {
                if last.is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
    last
}

fn drain_chat(rx: impl Fn() -> Option<freespeak_core::ChatMessage>) -> Vec<freespeak_core::ChatMessage> {
    let mut out = Vec::new();
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(600) {
        match rx() {
            Some(m) => out.push(m),
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    out
}

fn start_pair(label: &str) -> (host::HostHandle, client::ClientHandle, client::ClientHandle, std::path::PathBuf) {
    let root = tmp(label);
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("host");
    let token = host.issue_invite(3600, 8).unwrap().to_string_token();
    let _ = client::join(root.join("alice"), &token, Some("alice".into())).unwrap();
    let _ = client::join(root.join("bob"), &token, Some("bob".into())).unwrap();
    let (alice, _) = client::chat(root.join("alice")).unwrap();
    let (bob, _) = client::chat(root.join("bob")).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    (host, alice, bob, root)
}

/// With "members can edit rooms" on, a member still cannot make themselves
/// (or an equal) a guest of a room hidden from them, nor turn history on.
#[test]
fn the_edit_rooms_shortcut_opens_no_hidden_room_and_no_history() {
    use freespeak_core::HostSettings;
    let (host, alice, bob, root) = start_pair("shortcut");
    let path = root.join("host").join("host-settings.txt");
    host.apply_room_op(RoomOp::Create { name: "staff".into(), kind: RoomKind::Text, max_users: 0 }).unwrap();
    let staff = HostSettings::load(&path).unwrap().rooms.iter().find(|r| r.name == "staff").unwrap().id;
    host.apply_mod_op(ModOp::SetOverride { room_id: staff, role_id: ROLE_MEMBER, permissions: 0, mask: PERM_VIEW }).unwrap();
    host.apply_room_op(RoomOp::SetHistory { id: GENERAL_TEXT_ROOM_ID, on: false }).unwrap();
    let mut s = HostSettings::load(&path).unwrap();
    s.members_can_edit_rooms = true;
    s.sync_member_shortcuts();
    host.apply_host_settings(s).unwrap();
    std::thread::sleep(Duration::from_millis(400));

    let (a, b) = (alice.snapshot().unwrap().leaf, bob.snapshot().unwrap().leaf);
    let _ = alice.apply_mod_op(ModOp::SetRoomGuest { room_id: staff, leaf: a, on: true });
    let _ = alice.apply_mod_op(ModOp::SetRoomGuest { room_id: staff, leaf: b, on: true });
    let _ = alice.apply_room_op(RoomOp::SetHistory { id: GENERAL_TEXT_ROOM_ID, on: true });
    // The shortcut still does what it is for; it arrives after the rest.
    let _ = alice.apply_room_op(RoomOp::Rename { id: staff, name: "renamed".into() });
    let s = wait_for(Duration::from_secs(10), || {
        HostSettings::load(&path).ok().filter(|s| s.room(staff).is_some_and(|r| r.name == "renamed"))
    });
    assert!(s.roles.room_guests().is_empty(), "a member let someone into a hidden node: {:?}", s.roles.room_guests());
    assert!(!s.room(GENERAL_TEXT_ROOM_ID).unwrap().history, "the shortcut turned history on");

    // The host can still let someone in.
    host.apply_mod_op(ModOp::SetRoomGuest { room_id: staff, leaf: b, on: true }).unwrap();
    assert_eq!(HostSettings::load(&path).unwrap().roles.room_guests().len(), 1);
    drop((alice, bob));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_role_with_create_nodes_can_make_a_node() {
    use freespeak_core::roles::PERM_CREATE_ROOMS;
    use freespeak_core::HostSettings;

    let (host, alice, bob, root) = start_pair("create-nodes");
    let path = root.join("host").join("host-settings.txt");
    host.apply_mod_op(ModOp::CreateRole {
        name: "Node creator".into(),
        permissions: MEMBER_PERMS | PERM_CREATE_ROOMS,
    }).unwrap();
    let settings = HostSettings::load(&path).unwrap();
    let role_id = settings.roles.roles.iter().find(|r| r.name == "Node creator").unwrap().id;
    host.apply_mod_op(ModOp::SetRole { leaf: alice.snapshot().unwrap().leaf, role_id }).unwrap();

    alice.apply_room_op(RoomOp::Create {
        name: "Planning".into(),
        kind: RoomKind::Text,
        max_users: 0,
    }).unwrap();
    wait_for(Duration::from_secs(10), || {
        HostSettings::load(&path).ok().filter(|settings| settings.rooms.iter().any(|r| r.name == "Planning"))
    });

    drop((alice, bob));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn unauthorized_member_cannot_create_rooms_or_kick() {
    let (host, alice, bob, root) = start_pair("unauth");
    let before = host
        .apply_room_op(RoomOp::Create {
            name: "already".into(),
            kind: RoomKind::Text,
            max_users: 0,
        })
        .is_ok();
    assert!(before);

    // Alice is a Member; creating rooms is off by default.
    let _ = alice.apply_room_op(RoomOp::Create {
        name: "secret-hq".into(),
        kind: RoomKind::Text,
        max_users: 0,
    });
    std::thread::sleep(Duration::from_millis(400));
    // Host catalog must not contain the unauthorized room.
    let _ = host.apply_room_op(RoomOp::Rename {
        id: GENERAL_TEXT_ROOM_ID,
        name: "General".into(),
    });
    // Re-read via a fresh RoomState by creating nothing; use bob events.
    let mut saw_secret = false;
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(800) {
        while let Some(ev) = bob.try_recv_space() {
            if let SpaceEvent::Rooms(s) = ev {
                if s.rooms.iter().any(|r| r.name == "secret-hq") {
                    saw_secret = true;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!saw_secret, "unauthorized RoomOp created a node");

    let bob_leaf = bob.snapshot().unwrap().leaf;
    let _ = alice.apply_mod_op(ModOp::Kick { leaf: bob_leaf });
    std::thread::sleep(Duration::from_millis(400));
    // Bob can still send, so he was not kicked.
    bob.send_chat("still here").unwrap();
    // Wait for the message rather than sampling a fixed window: on a busy
    // runner delivery can take longer than 600 ms.
    let mut delivered = false;
    let start = Instant::now();
    while !delivered && start.elapsed() < Duration::from_secs(10) {
        match alice.try_recv() {
            Some(m) => delivered = m.text == "still here",
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    assert!(delivered, "unauthorized kick removed bob");

    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn nobody_gives_out_a_role_that_allows_more_than_they_may() {
    let (host, alice, bob, root) = start_pair("role-grant");
    // First, moderators may edit roles but not give them out. "Plain"
    // allows what any member may; "Banner" also allows banning, which a
    // moderator may not do.
    host.apply_mod_op(ModOp::UpdateRole { id: ROLE_MODERATOR, name: None, permissions: Some(MOD_PERMS | PERM_MANAGE_ROLES) })
        .unwrap();
    host.apply_mod_op(ModOp::CreateRole { name: "Plain".into(), permissions: MEMBER_PERMS }).unwrap();
    host.apply_mod_op(ModOp::CreateRole { name: "Banner".into(), permissions: MEMBER_PERMS | PERM_BAN }).unwrap();
    host.apply_mod_op(ModOp::SetRole { leaf: alice.snapshot().unwrap().leaf, role_id: ROLE_MODERATOR }).unwrap();
    let roles = drain_roles(|| bob.try_recv_space()).expect("roles");
    let id = |name: &str| roles.roles.iter().find(|r| r.name == name).unwrap().id;
    let (plain, banner) = (id("Plain"), id("Banner"));
    let bob_leaf = bob.snapshot().unwrap().leaf;

    // Editing roles is not giving them: refused.
    let _ = alice.apply_mod_op(ModOp::SetRole { leaf: bob_leaf, role_id: plain });
    std::thread::sleep(Duration::from_millis(400));
    host.apply_mod_op(ModOp::CreateRole { name: "Marker0".into(), permissions: 0 }).unwrap();
    let roles = wait_for(Duration::from_secs(6), || {
        drain_roles(|| bob.try_recv_space()).filter(|s| s.roles.iter().any(|r| r.name == "Marker0"))
    });
    assert!(roles.assignments().iter().all(|a| a.role_id != plain), "Edit roles alone handed out a role");

    // With Give roles as well.
    host.apply_mod_op(ModOp::UpdateRole {
        id: ROLE_MODERATOR,
        name: None,
        permissions: Some(MOD_PERMS | PERM_MANAGE_ROLES | PERM_ASSIGN_ROLES),
    })
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));

    // A role that allows no more than she may: given.
    let _ = alice.apply_mod_op(ModOp::SetRole { leaf: bob_leaf, role_id: plain });
    wait_for(Duration::from_secs(6), || {
        drain_roles(|| bob.try_recv_space()).filter(|s| s.assignments().iter().any(|a| a.role_id == plain))
    });
    // One that allows banning: refused. A later change by the host shows
    // the roles as they stand after the attempt.
    let _ = alice.apply_mod_op(ModOp::SetRole { leaf: bob_leaf, role_id: banner });
    std::thread::sleep(Duration::from_millis(400));
    host.apply_mod_op(ModOp::CreateRole { name: "Marker".into(), permissions: 0 }).unwrap();
    let roles = wait_for(Duration::from_secs(6), || {
        drain_roles(|| bob.try_recv_space()).filter(|s| s.roles.iter().any(|r| r.name == "Marker"))
    });
    assert!(roles.assignments().iter().any(|a| a.role_id == plain), "the allowed role was replaced");
    assert!(roles.assignments().iter().all(|a| a.role_id != banner), "a moderator handed out the power to ban");

    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_member_can_ask_for_a_game_file() {
    let (host, alice, bob, root) = start_pair("game-get");
    let src = root.join("forest.pak");
    std::fs::write(&src, b"the forest").unwrap();
    host.publish_game(&src, Some("maps/forest".into())).unwrap();
    // Let the publish's own offer pass, then ask.
    std::thread::sleep(Duration::from_millis(400));
    while alice.try_recv_space().is_some() {}
    alice.request_game("maps/forest").unwrap();
    let offered = wait_for(Duration::from_secs(20), || {
        let mut seen = None;
        use freespeak_core::transfer::TransferEvent;
        while let Some(ev) = alice.try_recv_space() {
            if let SpaceEvent::Transfer { event: TransferEvent::Offered(m) | TransferEvent::Held(m), .. } = ev {
                if m.name == "forest.pak" {
                    seen = Some(m);
                }
            }
        }
        seen
    });
    assert_eq!(offered.total_len, 10);

    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_deleted_rooms_rules_do_not_pass_to_the_next_room() {
    let (host, alice, bob, root) = start_pair("room-reuse");
    let created = |name: &str| {
        host.apply_room_op(RoomOp::Create { name: name.into(), kind: RoomKind::Text, max_users: 0 }).unwrap();
        wait_for(Duration::from_secs(6), || {
            let mut id = None;
            while let Some(ev) = bob.try_recv_space() {
                if let SpaceEvent::Rooms(s) = ev {
                    id = s.rooms.iter().find(|r| r.name == name).map(|r| r.id).or(id);
                }
            }
            id
        })
    };
    let lobby = created("Lobby");
    host.apply_mod_op(ModOp::SetOverride { room_id: lobby, role_id: ROLE_GUEST, permissions: PERM_VIEW | PERM_SEND, mask: PERM_VIEW | PERM_SEND })
        .unwrap();
    host.apply_room_op(RoomOp::Delete { id: lobby }).unwrap();
    let staff = created("Staff");
    host.apply_mod_op(ModOp::CreateRole { name: "Marker".into(), permissions: 0 }).unwrap();
    let roles = wait_for(Duration::from_secs(6), || {
        drain_roles(|| bob.try_recv_space()).filter(|s| s.roles.iter().any(|r| r.name == "Marker"))
    });
    assert!(
        roles.overrides().iter().all(|o| o.room_id != lobby && o.room_id != staff),
        "a deleted node's rules survived or were inherited by a new node"
    );
    // And a rule for a room that does not exist is refused.
    assert!(host
        .apply_mod_op(ModOp::SetOverride { room_id: 9999, role_id: ROLE_GUEST, permissions: PERM_VIEW, mask: PERM_VIEW })
        .is_err());

    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_private_rooms_messages_reach_only_those_who_may_view_it() {
    let (host, alice, bob, root) = start_pair("private-delivery");
    host.apply_room_op(RoomOp::Create { name: "Staff".into(), kind: RoomKind::Text, max_users: 0 }).unwrap();
    let staff = wait_for(Duration::from_secs(6), || {
        let mut id = None;
        while let Some(ev) = alice.try_recv_space() {
            if let SpaceEvent::Rooms(s) = ev {
                id = s.rooms.iter().find(|r| r.name == "Staff").map(|r| r.id).or(id);
            }
        }
        id
    });
    // Members may not view Staff; Bob is made an Admin, who may.
    host.apply_room_op(RoomOp::SetPrivate { id: staff, private: true }).unwrap();
    host.apply_mod_op(ModOp::SetOverride { room_id: staff, role_id: ROLE_MEMBER, permissions: 0, mask: PERM_VIEW })
        .unwrap();
    host.apply_mod_op(ModOp::SetRole { leaf: bob.snapshot().unwrap().leaf, role_id: ROLE_ADMIN }).unwrap();
    std::thread::sleep(Duration::from_millis(400));

    // More in Staff than openmls lets a member skip by default (1000), so
    // Alice must jump far ahead to read what comes after.
    for i in 0..1100 {
        host.send_chat_in(&format!("staff {i}"), staff).unwrap();
    }
    bob.send_chat_in("staff from bob", staff).unwrap();
    host.send_chat_in("for everyone", GENERAL_TEXT_ROOM_ID).unwrap();

    let mut alice_got = Vec::new();
    let mut bob_got = Vec::new();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20)
        && !(alice_got.iter().any(|t: &String| t == "for everyone") && bob_got.iter().any(|t: &String| t == "for everyone"))
    {
        while let Some(m) = alice.try_recv() {
            alice_got.push(m.text);
        }
        while let Some(m) = bob.try_recv() {
            bob_got.push(m.text);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(alice_got.iter().all(|t| !t.starts_with("staff")), "a member got a private node's messages");
    assert!(alice_got.iter().any(|t| t == "for everyone"), "the member could not read on after the skipped messages");
    assert!(bob_got.iter().any(|t| t == "staff 1099"), "an admin did not get the private node's messages");

    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn room_override_and_private_room_enforced() {
    let (host, alice, bob, root) = start_pair("override");
    host.apply_room_op(RoomOp::Create {
        name: "Staff".into(),
        kind: RoomKind::Text,
        max_users: 2,
    })
    .unwrap();
    let staff = wait_for(Duration::from_secs(6), || {
        let mut id = None;
        while let Some(ev) = alice.try_recv_space() {
            if let SpaceEvent::Rooms(s) = ev {
                if let Some(r) = s.rooms.iter().find(|r| r.name == "Staff") {
                    id = Some(r.id);
                }
            }
        }
        id
    });
    host.apply_room_op(RoomOp::SetPrivate {
        id: staff,
        private: true,
    })
    .unwrap();
    // Deny Member send in Staff via override; View is also denied so they
    // cannot join a private staff room.
    host.apply_mod_op(ModOp::SetOverride {
        room_id: staff,
        role_id: ROLE_MEMBER,
        permissions: 0,
        mask: PERM_VIEW | PERM_SEND,
    })
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));

    let _ = alice.join_room(staff);
    std::thread::sleep(Duration::from_millis(400));
    let mut alice_in_staff = false;
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(800) {
        while let Some(ev) = bob.try_recv_space() {
            if let SpaceEvent::Rooms(s) = ev {
                let alice_leaf = alice.snapshot().unwrap().leaf;
                if s.occupancy.iter().any(|(l, r)| *l == alice_leaf && *r == staff) {
                    alice_in_staff = true;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!alice_in_staff, "member occupancy includes a private staff node");

    // Deny send in General for guests after demoting alice.
    let alice_leaf = alice.snapshot().unwrap().leaf;
    host.apply_mod_op(ModOp::SetRole {
        leaf: alice_leaf,
        role_id: ROLE_GUEST,
    })
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let _ = alice.send_chat_in("guest should be silent", GENERAL_TEXT_ROOM_ID);
    let msgs = drain_chat(|| bob.try_recv());
    assert!(
        msgs.iter().all(|m| m.text != "guest should be silent"),
        "guest message was delivered: {:?}",
        msgs.iter().map(|m| &m.text).collect::<Vec<_>>()
    );

    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn ban_rejects_rejoin() {
    let (host, alice, bob, root) = start_pair("ban");
    let alice_leaf = alice.snapshot().unwrap().leaf;
    host.apply_mod_op(ModOp::Ban { leaf: alice_leaf }).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    alice.shutdown();
    // A new data dir with a new identity would not be banned; reuse alice's
    // dir so the same device key comes back.
    let token = host.issue_invite(3600, 2).unwrap().to_string_token();
    let rejoined = client::join(root.join("alice"), &token, Some("alice".into()));
    assert!(rejoined.is_err(), "banned device was readmitted: {rejoined:?}");
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn bot_join_commands_and_label() {
    let root = tmp("bot");
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("host");
    let human_token = host.issue_invite(3600, 4).unwrap().to_string_token();
    let _ = client::join(root.join("joe"), &human_token, Some("joe".into())).unwrap();
    let (joe, _) = client::chat(root.join("joe")).unwrap();
    std::thread::sleep(Duration::from_millis(300));

    let bot_inv = host.issue_bot_invite_with_scopes(3600, 1, freespeak_core::bots::SCOPE_CHAT).expect("bot invite");
    assert!(
        bot_inv.to_string_token().starts_with("freespeak-bot-invite:"),
        "bot invite prefix: {}",
        bot_inv.to_string_token()
    );
    // A regular invite must not be accepted by join_bot.
    let bad = client::join_bot(root.join("notbot"), &human_token, Some("fake".into()));
    assert!(bad.is_err(), "regular invite was accepted as a bot");

    let _ = client::join_bot(
        root.join("dice"),
        &bot_inv.to_string_token(),
        Some("Dice".into()),
    )
    .expect("bot join");
    let (bot, _) = client::chat(root.join("dice")).unwrap();
    std::thread::sleep(Duration::from_millis(500));

    let roles = wait_for(Duration::from_secs(8), || {
        drain_roles(|| joe.try_recv_space()).filter(|s| !s.bots().is_empty())
    });
    assert!(!roles.bots().is_empty(), "bot was not labeled in RoleState");
    let bot_fp = bot.snapshot().unwrap();
    open_to_bot(&host, &root, GENERAL_TEXT_ROOM_ID, bot_fp.leaf);
    // Command: joe asks the in-process welcome logic via a raw message; the
    // bot test drives the handler equivalent by having the bot reply itself
    // when it sees !echo (mirrors WelcomeHandler).
    joe.send_chat("!echo pong-please").unwrap();
    let start = Instant::now();
    let mut saw_cmd = false;
    while start.elapsed() < Duration::from_secs(3) {
        while let Some(m) = bot.try_recv() {
            if let Some(cmd) = freespeak_bot_parse(&m.text) {
                if cmd == "echo" {
                    let _ = bot.send_chat_in("pong-please", m.room_id);
                    saw_cmd = true;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(saw_cmd, "bot did not observe the !echo command");
    let replies = drain_chat(|| joe.try_recv());
    assert!(
        replies.iter().any(|m| m.text == "pong-please"),
        "echo reply not delivered: {:?}",
        replies.iter().map(|m| &m.text).collect::<Vec<_>>()
    );

    // Isolation: a second text room, bot stays in General, joe talks in Lounge.
    host.apply_room_op(RoomOp::Create {
        name: "Lounge".into(),
        kind: RoomKind::Text,
        max_users: 0,
    })
    .unwrap();
    let lounge = wait_for(Duration::from_secs(6), || {
        let mut id = None;
        while let Some(ev) = joe.try_recv_space() {
            if let SpaceEvent::Rooms(s) = ev {
                if let Some(r) = s.rooms.iter().find(|r| r.name == "Lounge") {
                    id = Some(r.id);
                }
            }
        }
        id
    });
    joe.join_room(lounge).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    joe.send_chat_in("only in lounge", lounge).unwrap();
    // Drain bot chat; it may still decrypt (single MLS group) but the
    // client/UI isolates by room_id. Assert the payload carries lounge id.
    let bot_msgs = drain_chat(|| bot.try_recv());
    for m in &bot_msgs {
        if m.text == "only in lounge" {
            assert_eq!(m.room_id, lounge, "lounge message missing node id");
        }
    }

    bot.shutdown();
    joe.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// Rooms seen by `c` within a short wait.
fn room_names(c: &client::ClientHandle, wait: Duration) -> Vec<String> {
    let mut names = Vec::new();
    let start = Instant::now();
    while start.elapsed() < wait {
        while let Some(ev) = c.try_recv_space() {
            if let SpaceEvent::Rooms(s) = ev {
                names = s.rooms.iter().map(|r| r.name.clone()).collect();
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    names
}

#[test]
fn a_bot_edits_rooms_and_moderates_only_with_those_scopes() {
    use freespeak_core::bots::{SCOPE_CHAT, SCOPE_ROOMS};
    use freespeak_core::roles::ROLE_ADMIN;
    let root = tmp("botscope");
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("host");
    let human = host.issue_invite(3600, 2).unwrap().to_string_token();
    let _ = client::join(root.join("joe"), &human, Some("joe".into())).unwrap();
    let (joe, _) = client::chat(root.join("joe")).unwrap();

    // Two bots, both made Admins, so their role would allow everything:
    // what they may do is then down to the scopes they were invited with.
    let chat_only = host.issue_bot_invite_with_scopes(3600, 1, SCOPE_CHAT).unwrap();
    let rooms = host.issue_bot_invite_with_scopes(3600, 1, SCOPE_CHAT | SCOPE_ROOMS).unwrap();
    let _ = client::join_bot(root.join("plain"), &chat_only.to_string_token(), Some("Plain".into())).unwrap();
    let _ = client::join_bot(root.join("roomy"), &rooms.to_string_token(), Some("Roomy".into())).unwrap();
    let (plain, _) = client::chat(root.join("plain")).unwrap();
    let (roomy, _) = client::chat(root.join("roomy")).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    for b in [&plain, &roomy] {
        let leaf = b.snapshot().unwrap().leaf;
        host.apply_mod_op(ModOp::SetRole { leaf, role_id: ROLE_ADMIN }).unwrap();
    }
    std::thread::sleep(Duration::from_millis(400));

    // Without the rooms scope: no room, and no kick.
    let _ = plain.apply_room_op(RoomOp::Create {
        name: "no-scope-room".into(),
        kind: RoomKind::Text,
        max_users: 0,
    });
    let joe_leaf = joe.snapshot().unwrap().leaf;
    let _ = plain.apply_mod_op(ModOp::Kick { leaf: joe_leaf });
    // With it: the room is made.
    let _ = roomy.apply_room_op(RoomOp::Create {
        name: "scoped-room".into(),
        kind: RoomKind::Text,
        max_users: 0,
    });
    let mut names = Vec::new();
    let start = Instant::now();
    while !names.iter().any(|n| n == "scoped-room") && start.elapsed() < Duration::from_secs(10) {
        names = room_names(&joe, Duration::from_millis(300));
    }
    assert!(names.iter().any(|n| n == "scoped-room"), "a bot with the nodes scope could not make a room: {names:?}");
    assert!(!names.iter().any(|n| n == "no-scope-room"), "a bot without the nodes scope made a node");

    // A bot without the moderate scope did not kick joe: joe is still heard.
    open_to_bot(&host, &root, GENERAL_TEXT_ROOM_ID, roomy.snapshot().unwrap().leaf);
    joe.send_chat("joe is still here").unwrap();
    let heard = wait_for(Duration::from_secs(10), || {
        roomy.try_recv().filter(|m| m.text == "joe is still here").map(|_| true)
    });
    assert!(heard, "a bot without the moderate scope kicked a member");

    plain.shutdown();
    roomy.shutdown();
    joe.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

fn freespeak_bot_parse(text: &str) -> Option<String> {
    let t = text.trim();
    let mut c = t.chars();
    let p = c.next()?;
    if !matches!(p, '/' | '!' | '?') {
        return None;
    }
    let rest = c.as_str().trim_start();
    let name = rest.split_whitespace().next()?.to_ascii_lowercase();
    Some(name)
}

fn host_roles(root: &std::path::Path) -> RoleState {
    freespeak_core::HostSettings::load(&root.join("host").join("host-settings.txt")).unwrap().roles
}

/// A kicked moderator who rejoins with an invite is a plain member: the kick
/// clears their role and room passes. Moderating someone not in the hub
/// changes nothing.
#[test]
fn a_kick_takes_away_role_and_room_passes_and_unknown_targets_are_refused() {
    let (host, alice, bob, root) = start_pair("kickrole");
    let alice_leaf = alice.snapshot().unwrap().leaf;
    let fp = alice.snapshot().unwrap().your_fingerprint;
    host.apply_mod_op(ModOp::SetRole { leaf: alice_leaf, role_id: ROLE_MODERATOR }).unwrap();
    host.apply_mod_op(ModOp::SetRoomGuest { room_id: GENERAL_TEXT_ROOM_ID, leaf: alice_leaf, on: true }).unwrap();
    assert_eq!(host_roles(&root).role_id_of(&fp), ROLE_MODERATOR);
    host.apply_mod_op(ModOp::Kick { leaf: alice_leaf }).unwrap();
    let roles = host_roles(&root);
    assert_eq!(roles.role_id_of(&fp), ROLE_MEMBER, "the kicked moderator kept the role");
    assert!(roles.room_guests().iter().all(|(_, f)| *f != fp), "the kicked member kept a room pass");

    assert!(host.apply_mod_op(ModOp::Ban { leaf: 999_999 }).is_err());
    assert!(host.apply_mod_op(ModOp::SetRole { leaf: 999_999, role_id: ROLE_ADMIN }).is_err());
    let roles = host_roles(&root);
    assert!(roles.banned().is_empty() && roles.assignments().iter().all(|a| !a.fingerprint.is_empty()));

    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// Someone who may no longer view or join the voice room they sit in leaves it.
#[test]
fn losing_view_of_a_voice_room_takes_the_seat() {
    let (host, alice, bob, root) = start_pair("seat");
    let alice_leaf = alice.snapshot().unwrap().leaf;
    alice.join_room(GENERAL_VOICE_ROOM_ID).unwrap();
    wait_for(Duration::from_secs(10), || {
        host.room_snapshot().unwrap().occupancy.contains(&(alice_leaf, GENERAL_VOICE_ROOM_ID)).then_some(())
    });
    host.apply_mod_op(ModOp::SetOverride { room_id: GENERAL_VOICE_ROOM_ID, role_id: ROLE_MEMBER, permissions: 0, mask: PERM_VIEW })
        .unwrap();
    let rooms = host.room_snapshot().unwrap();
    assert!(!rooms.occupancy.iter().any(|(l, _)| *l == alice_leaf), "alice kept a seat she may not view: {:?}", rooms.occupancy);

    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
