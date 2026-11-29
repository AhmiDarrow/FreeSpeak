//! Tickets and whispers from host bots: a button opens a room only staff
//! and the member see; !close lets the member out and keeps it for staff;
//! a bot's message to one member reaches only them, and only if they
//! allowed it.

use std::time::{Duration, Instant};

use freespeak_core::bots::{Callback, CallbackKind, SCOPE_CHAT, SCOPE_DM, SCOPE_MODERATE, SCOPE_ROOMS};
use freespeak_core::client;
use freespeak_core::host::{self, HostConfig};
use freespeak_core::hostbots::{BotConfig, BotKind};
use freespeak_core::roles::{ROLE_ADMIN, ROLE_MEMBER};
use freespeak_core::{ChatMessage, HostSettings, NodeKind};

fn tmp(label: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("fs-tickets-{label}-{}-{nanos}", std::process::id()))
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

fn heard(c: &client::ClientHandle, wait: Duration) -> Vec<ChatMessage> {
    let end = Instant::now() + wait;
    let mut out = Vec::new();
    while Instant::now() < end {
        while let Some(m) = c.try_recv() {
            out.push(m);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    out
}

/// The first message `want` accepts, waiting up to 10 s (a busy CI runner is slow).
fn wait_for(c: &client::ClientHandle, want: impl Fn(&ChatMessage) -> bool) -> Option<ChatMessage> {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        while let Some(m) = c.try_recv() {
            if want(&m) {
                return Some(m);
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

fn recipe(name: &str, settings: &[(&str, &str)]) -> BotConfig {
    BotConfig::new(name, BotKind::Recipe { name: name.into(), settings: settings.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() })
}

fn rooms(root: &std::path::Path) -> Vec<(u32, String)> {
    HostSettings::load(&root.join("host").join("host-settings.txt")).unwrap().rooms.into_iter().map(|r| (r.id, r.name)).collect()
}

#[test]
fn a_ticket_is_seen_by_staff_and_its_member_only() {
    let root = tmp("ticket");
    let host = start(&root);
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    client::join(root.join("ann"), &invite, Some("ann".into())).unwrap();
    client::join(root.join("ben"), &invite, Some("ben".into())).unwrap();
    let (ann, _) = client::chat(root.join("ann")).unwrap();
    let (ben, _) = client::chat(root.join("ben")).unwrap();
    std::thread::sleep(Duration::from_millis(400));

    let bot = host.put_host_bot(recipe("tickets", &[("room", "1")]), SCOPE_CHAT | SCOPE_ROOMS | SCOPE_MODERATE, ROLE_ADMIN).unwrap();
    // The bot posts its card; Ann presses its button.
    let card = wait_for(&ann, |m| m.sender_leaf == bot && m.rich.is_some()).expect("the card");
    let mut cb = Callback::command(1, "").unwrap();
    cb.kind = CallbackKind::Button;
    cb.message_id = Some(card.msg_id);
    cb.action_id = "ticket:open".into();
    heard(&ben, Duration::from_millis(100));
    ann.send_callback(cb).unwrap();

    // Ann gets the greeting in her ticket room; Ben gets nothing from it.
    let greeting = wait_for(&ann, |m| m.sender_leaf == bot && m.text.contains("Hi ann")).expect("the greeting");
    let ticket = greeting.room_id;
    assert!(rooms(&root).contains(&(ticket, "ticket-ann".to_string())));
    assert!(heard(&ben, Duration::from_millis(300)).iter().all(|m| m.room_id != ticket), "ben does not see the ticket");
    ann.send_chat_in("my game crashes", ticket).unwrap();
    assert!(heard(&ben, Duration::from_millis(500)).iter().all(|m| m.room_id != ticket));

    // !close: the room is kept for staff as closed-ann, and Ann is out.
    ann.send_chat_in("!close", ticket).unwrap();
    std::thread::sleep(Duration::from_millis(600));
    assert!(rooms(&root).contains(&(ticket, "closed-ann".to_string())));
    let before = heard(&ann, Duration::from_millis(100)).len();
    host.send_chat_in("staff note", ticket).unwrap();
    let after = heard(&ann, Duration::from_millis(500));
    assert!(after.iter().all(|m| m.room_id != ticket), "ann is no longer in it ({before})");

    drop((ann, ben));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_whisper_reaches_only_its_member_and_only_if_allowed() {
    let root = tmp("whisper");
    let host = start(&root);
    let bot = host
        .put_host_bot(recipe("welcome", &[("room", "1"), ("text", "Welcome, {member.name}!"), ("privately", "yes")]), SCOPE_CHAT | SCOPE_DM, ROLE_MEMBER)
        .unwrap();
    let bot_fp = host.snapshot().unwrap().members.iter().find(|m| m.leaf == bot).map(|m| freespeak_core::format_fingerprint(&m.signature_key).unwrap()).unwrap();
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    // Ann allowed this bot to message her; Ben did not.
    client::join(root.join("ann"), &invite, Some("ann".into())).unwrap();
    freespeak_core::allow_bot_dm(&root.join("ann"), &bot_fp).unwrap();
    let (ann, _) = client::chat(root.join("ann")).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    client::join(root.join("ben"), &invite, Some("ben".into())).unwrap();
    let (ben, _) = client::chat(root.join("ben")).unwrap();
    let ann_heard = heard(&ann, Duration::from_millis(1000));
    let ben_heard = heard(&ben, Duration::from_millis(500));
    assert!(ann_heard.iter().any(|m| m.room_id == 0 && m.text == "Welcome, ann!"), "her own welcome, privately");
    assert!(ann_heard.iter().all(|m| m.room_id != 0 || m.text != "Welcome, ben!"), "not ben's");
    assert!(ben_heard.iter().all(|m| m.room_id != 0), "ben did not allow it");
    drop((ann, ben));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
