//! Someone who joins after a member is removed gets nothing of the removed
//! member's: not their member id (ids are never reused), not the right to
//! change their messages. (Under protocol 1, MLS gave the newcomer the
//! removed member's leaf, and the host kept authorship under it.)

use std::path::PathBuf;
use std::time::{Duration, Instant};

use freespeak_core::bots::{legacy_message_id, BotEvent, BotPayload, MessageDelete, MessageEdit};
use freespeak_core::host::{self, HostConfig};
use freespeak_core::protocol::encode_app_text_at;
use freespeak_core::space::SpaceEvent;
use freespeak_core::{client, NodeKind};

fn temp() -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let p = std::env::temp_dir().join(format!("fs-reused-leaf-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn wait<T>(secs: u64, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    let until = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < until {
        if let Some(v) = f() {
            return Some(v);
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    None
}

#[test]
fn a_new_member_in_a_freed_place_cannot_change_the_old_members_messages() {
    let root = temp();
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Chat,
        impair: Default::default(),
    })
    .expect("host");
    let token = host.issue_invite(3600, 8).unwrap().to_string_token();
    client::join(root.join("bob"), &token, Some("bob".into())).expect("bob joins");
    let alice_join = client::join(root.join("alice"), &token, Some("alice".into())).expect("alice joins");
    let (alice, _) = client::chat(root.join("alice")).unwrap();
    let (bob, b_info) = client::chat(root.join("bob")).unwrap();
    let bob_fp = b_info.your_fingerprint.clone();
    std::thread::sleep(Duration::from_millis(600));

    // Alice writes something, then is removed from the space.
    let room = 1;
    let ts = freespeak_core::frame::unix_millis();
    alice.send_payload(encode_app_text_at("alice was here", room, ts)).unwrap();
    let msg = wait(10, || bob.try_recv().filter(|m| m.text == "alice was here")).expect("bob sees alice's message");
    let id = legacy_message_id(msg.sender_leaf, ts, room, "alice was here");
    alice.shutdown();
    host.remove(alice_join.leaf).expect("remove alice");
    std::thread::sleep(Duration::from_millis(500));

    // Mallory joins after her.
    let mallory_join = client::join(root.join("mallory"), &token, Some("mallory".into())).expect("mallory joins");
    assert_ne!(mallory_join.leaf, alice_join.leaf, "a removed member's id was given out again");
    let (mallory, _) = client::chat(root.join("mallory")).unwrap();
    std::thread::sleep(Duration::from_millis(600));
    while bob.try_recv_space().is_some() {}

    // Mallory tries to rewrite and then delete Alice's message.
    mallory
        .send_bot(BotPayload::Edit(MessageEdit { id, room_id: room, text: "rewritten".into(), cards: vec![], components: vec![] }))
        .unwrap();
    mallory.send_bot(BotPayload::Delete(MessageDelete { id, room_id: room })).unwrap();
    mallory.send_chat("marker").unwrap();
    wait(10, || bob.try_recv().filter(|m| m.text == "marker")).expect("bob hears mallory");
    let changed = std::iter::from_fn(|| bob.try_recv_space()).any(|ev| {
        matches!(
            ev,
            SpaceEvent::Bot(BotEvent::MessageEdit { ref edit, ref fingerprint }) if edit.id == id && *fingerprint != bob_fp
        ) || matches!(
            ev,
            SpaceEvent::Bot(BotEvent::MessageDelete { ref del, ref fingerprint }) if del.id == id && *fingerprint != bob_fp
        )
    });
    assert!(!changed, "a member in a freed place changed the removed member's message");

    mallory.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
