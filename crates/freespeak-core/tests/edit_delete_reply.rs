//! Editing, deleting and answering a plain message over a real host: the
//! author's changes reach the others, and someone else's attempt to change
//! the same message is dropped by the host before anyone sees it.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use freespeak_core::bots::{BotEvent, BotPayload, MessageDelete, MessageEdit, MessageId, RichMessage};
use freespeak_core::host::{self, HostConfig};
use freespeak_core::protocol::encode_app_text_at;
use freespeak_core::space::SpaceEvent;
use freespeak_core::{client, NodeKind};

fn temp(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("fs-edit-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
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

enum Seen {
    Edit(MessageEdit, String),
    Delete(MessageDelete, String),
}

/// The next edit or delete `c` hears from someone other than `me` (a
/// client also hears its own changes back, as the app relies on).
fn next_change(c: &client::ClientHandle, me: &str) -> Option<Seen> {
    while let Some(ev) = c.try_recv_space() {
        match ev {
            SpaceEvent::Bot(BotEvent::MessageEdit { edit, fingerprint }) if fingerprint != me => return Some(Seen::Edit(edit, fingerprint)),
            SpaceEvent::Bot(BotEvent::MessageDelete { del, fingerprint }) if fingerprint != me => return Some(Seen::Delete(del, fingerprint)),
            _ => {}
        }
    }
    None
}

#[test]
fn plain_messages_are_edited_deleted_and_answered_by_their_author_only() {
    let root = temp("root");
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Chat,
        impair: Default::default(),
    })
    .expect("host");
    let token = host.issue_invite(3600, 8).unwrap().to_string_token();
    client::join(root.join("alice"), &token, Some("alice".into())).expect("alice joins");
    client::join(root.join("bob"), &token, Some("bob".into())).expect("bob joins");
    let (alice, a_info) = client::chat(root.join("alice")).unwrap();
    let (bob, b_info) = client::chat(root.join("bob")).unwrap();
    let bob_fp = b_info.your_fingerprint.clone();
    std::thread::sleep(Duration::from_millis(600));

    // Alice writes; the id it was sealed under is the one Bob sees.
    let room = 1;
    let ts = freespeak_core::frame::unix_millis();
    let sent = alice.send_payload(encode_app_text_at("helo wrld", room, ts)).unwrap();
    let id: MessageId = freespeak_core::e2e::sent_msg_id(&sent).expect("a sealed message");
    let msg = wait(10, || bob.try_recv().filter(|m| m.text == "helo wrld")).expect("bob sees the message");
    assert_eq!(msg.msg_id, id);
    let alice_fp = msg.fingerprint.clone();
    assert_eq!(alice_fp, a_info.your_fingerprint);

    // Bob may not change Alice's message: the host drops it.
    bob.send_bot(BotPayload::Edit(MessageEdit { id, room_id: room, text: "pwned".into(), cards: vec![], components: vec![] }))
        .unwrap();
    // A message from Bob sent after it marks when the edit would have arrived.
    bob.send_chat("marker").unwrap();
    wait(10, || alice.try_recv().filter(|m| m.text == "marker")).expect("alice sees bob's marker");
    assert!(next_change(&alice, &alice_fp).is_none(), "a stranger's edit must not be relayed");

    // Alice edits her own message: Bob gets it, from her.
    alice.send_bot(BotPayload::Edit(MessageEdit { id, room_id: room, text: "hello world".into(), cards: vec![], components: vec![] }))
        .unwrap();
    match wait(10, || next_change(&bob, &bob_fp)) {
        Some(Seen::Edit(e, fp)) => {
            assert_eq!(e.id, id);
            assert_eq!(e.text, "hello world");
            assert_eq!(fp, alice_fp);
        }
        _ => panic!("bob did not get alice's edit"),
    }

    // Bob answers it with a reply that points at it.
    let reply = RichMessage::new(room, "hi alice").unwrap().reply_to(id);
    bob.send_rich(reply).unwrap();
    let got = wait(10, || alice.try_recv().filter(|m| m.text == "hi alice")).expect("alice sees the reply");
    assert_eq!(got.rich.as_ref().and_then(|r| r.reply_to), Some(id));
    // The sender hears its own reply back exactly once, so the app shows it once.
    let echoed = wait(5, || bob.try_recv().filter(|m| m.text == "hi alice")).expect("bob hears his own reply");
    assert_eq!(echoed.fingerprint, bob_fp);
    std::thread::sleep(Duration::from_millis(300));
    assert!(std::iter::from_fn(|| bob.try_recv()).all(|m| m.text != "hi alice"), "the reply came back twice");

    // Bob may not delete it; Alice may.
    bob.send_bot(BotPayload::Delete(MessageDelete { id, room_id: room })).unwrap();
    bob.send_chat("marker 2").unwrap();
    wait(10, || alice.try_recv().filter(|m| m.text == "marker 2")).expect("second marker");
    assert!(next_change(&alice, &alice_fp).is_none(), "a stranger's delete must not be relayed");
    alice.send_bot(BotPayload::Delete(MessageDelete { id, room_id: room })).unwrap();
    match wait(10, || next_change(&bob, &bob_fp)) {
        Some(Seen::Delete(d, fp)) => {
            assert_eq!(d.id, id);
            assert_eq!(fp, alice_fp);
        }
        _ => panic!("bob did not get alice's delete"),
    }

    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
