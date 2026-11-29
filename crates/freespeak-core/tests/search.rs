//! Search on the host is retired with protocol 3: the host can no longer read
//! what it keeps. What it still does is keep history that shows what a room
//! reads now (deletes dropped, the newest edit beside its message, merged by
//! the device), and it answers no search. Devices search what they opened,
//! kept sealed on the device.

use std::time::{Duration, Instant};

use freespeak_core::client;
use freespeak_core::host::{self, HostConfig};
use freespeak_core::rooms::RoomOp;
use freespeak_core::space::SpaceEvent;
use freespeak_core::NodeKind;

fn tmp(label: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("fs-search-{label}-{}-{nanos}", std::process::id()))
}

fn start(root: &std::path::Path) -> host::HostHandle {
    host::start(HostConfig { data_dir: root.join("host"), bind: "127.0.0.1:0".into(), advertise: None, node: NodeKind::Combined, impair: Default::default() }).unwrap()
}

fn history_texts(c: &client::ClientHandle, room: u32) -> Vec<String> {
    let start = Instant::now();
    loop {
        while c.try_recv_space().is_some() {}
        c.request_history(room, 0, 50).unwrap();
        let asked = Instant::now();
        let items = loop {
            if let Some(SpaceEvent::History { items, .. }) = c.try_recv_space() {
                break items;
            }
            assert!(asked.elapsed() < Duration::from_secs(10), "no answer");
            std::thread::sleep(Duration::from_millis(20));
        };
        // Until the room's key has arrived, sealed messages show as waiting for it.
        if items.iter().all(|e| e.chat.as_ref().is_none_or(|c| !c.locked)) || start.elapsed() > Duration::from_secs(15) {
            return items.iter().filter_map(|e| e.chat.as_ref().filter(|c| !c.locked).map(|c| c.text.clone())).collect();
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// History shows a room as it reads now: no deleted message, and an edited
/// one as its author last changed it (the device merges the edit, which the
/// host can no longer read).
#[test]
fn history_shows_deletes_and_edits() {
    use freespeak_core::bots::{BotPayload, MessageDelete, MessageEdit, RichMessage};
    let root = tmp("changes");
    let host = start(&root);
    host.apply_room_op(RoomOp::SetHistory { id: 1, on: true }).unwrap();
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    client::join(root.join("ben"), &invite, Some("ben".into())).unwrap();
    let (ben, _) = client::chat(root.join("ben")).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    let gone = RichMessage::new(1, "secret plan, sent by mistake").unwrap();
    let edited = RichMessage::new(1, "the old plan").unwrap();
    host.send_rich(gone.clone()).unwrap();
    host.send_rich(edited.clone()).unwrap();
    host.send_chat_in("an ordinary plan", 1).unwrap();
    host.send_bot(BotPayload::Delete(MessageDelete { id: gone.id, room_id: 1 })).unwrap();
    host.send_bot(BotPayload::Edit(MessageEdit { id: edited.id, room_id: 1, text: "the new plan".into(), cards: vec![], components: vec![] }))
        .unwrap();
    let later = RichMessage::new(1, "a later plan").unwrap();
    host.send_rich(later.clone()).unwrap();
    host.send_bot(BotPayload::Delete(MessageDelete { id: later.id, room_id: 1 })).unwrap();
    std::thread::sleep(Duration::from_millis(500));

    let texts = history_texts(&ben, 1);
    assert!(texts.iter().any(|t| t == "an ordinary plan"), "{texts:?}");
    assert!(!texts.iter().any(|t| t.contains("secret") || t.contains("later")), "a deleted message is shown: {texts:?}");
    assert!(texts.iter().any(|t| t == "the new plan") && !texts.iter().any(|t| t == "the old plan"), "{texts:?}");

    drop(ben);
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// The search messages of protocol 2 (types 46 and 47) are not answered,
/// and not passed on to anyone.
#[test]
fn the_host_answers_no_search() {
    let root = tmp("retired");
    let host = start(&root);
    host.apply_room_op(RoomOp::SetHistory { id: 1, on: true }).unwrap();
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    for n in ["ann", "ben"] {
        client::join(root.join(n), &invite, Some(n.into())).unwrap();
    }
    let (ann, _) = client::chat(root.join("ann")).unwrap();
    let (ben, _) = client::chat(root.join("ben")).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    ann.send_chat_in("raid at nine", 1).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    // What a protocol-2 search looked like: the header, a room, a page and the words.
    let mut old = b"FSCH".to_vec();
    old.push(46);
    old.extend_from_slice(&0u64.to_be_bytes());
    old.extend_from_slice(&1u32.to_be_bytes());
    old.extend_from_slice(&0u64.to_be_bytes());
    old.extend_from_slice(&20u16.to_be_bytes());
    old.extend_from_slice(&4u32.to_be_bytes());
    old.extend_from_slice(b"raid");
    while ann.try_recv_space().is_some() {}
    while ben.try_recv_space().is_some() {}
    while ben.try_recv().is_some() {}
    ann.send_payload(old).unwrap();
    std::thread::sleep(Duration::from_millis(800));
    let answered = std::iter::from_fn(|| ann.try_recv_space()).any(|e| matches!(e, SpaceEvent::History { .. }));
    assert!(!answered, "a search was answered");
    assert!(std::iter::from_fn(|| ben.try_recv()).all(|m| !m.text.contains("raid")), "a search was passed on");
    drop((ann, ben));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// A host that holds no room key (headless), in `root/host`.
fn headless(root: &std::path::Path) -> host::HostHandle {
    let dir = freespeak_core::paths::DataDir::new(root.join("host"));
    dir.ensure().unwrap();
    freespeak_core::HostSettings { host_reads: false, ..Default::default() }.save(&dir.host_settings()).unwrap();
    start(root)
}

fn found(c: &client::ClientHandle, room: u32, query: &str) -> Vec<String> {
    let mut t: Vec<String> = c.search_here(room, query).into_iter().map(|h| h.msg.text).collect();
    t.sort();
    t
}

fn wait_until(secs: u64, what: &str, mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(secs), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Every byte of every file under `dir`.
fn every_byte(dir: &std::path::Path, out: &mut Vec<(std::path::PathBuf, Vec<u8>)>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            every_byte(&p, out);
        } else if let Ok(b) = std::fs::read(&p) {
            out.push((p, b));
        }
    }
}

/// Search on the device (protocol 3, section 5): a newcomer finds a room's
/// past only after fetching and opening its older pages, never what it could
/// not open; edits and deletes show; no query reaches the host; and what is
/// kept on disk is sealed.
#[test]
fn search_on_the_device_finds_what_it_opened_and_tells_the_host_nothing() {
    use freespeak_core::bots::{BotPayload, MessageDelete, MessageEdit};
    use freespeak_core::protocol::{self, AppPayload};
    use std::sync::{Arc, Mutex};
    let root = tmp("device");
    let host = headless(&root);
    host.apply_room_op(RoomOp::SetHistory { id: 1, on: true }).unwrap();
    // Every application frame a device sends the host.
    let heard: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
    let h = heard.clone();
    host.set_heard(Some(Arc::new(Mutex::new(move |f: &freespeak_core::frame::WireFrame| h.lock().unwrap().push(f.payload.clone()))))).unwrap();
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    client::join(root.join("ann"), &invite, Some("ann".into())).unwrap();
    let (ann, _) = client::chat(root.join("ann")).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    for t in ["zanzibar one", "zanzibar two", "zanzibar three"] {
        ann.send_chat_in(t, 1).unwrap();
    }
    std::thread::sleep(Duration::from_millis(500));
    // Ben comes later; the newest stored message reaches him broken, so he cannot open it.
    let ben_id = client::join(root.join("ben"), &invite, Some("ben".into())).unwrap().leaf;
    host.set_tamper(Some(Arc::new(Mutex::new(move |to: Option<u32>, mut f: freespeak_core::frame::WireFrame| {
        if to == Some(ben_id) {
            if let Ok(AppPayload::History { room, mut items, more }) = protocol::decode_app_payload(&f.payload) {
                if let Some(last) = items.last_mut().and_then(|it| it.payload.last_mut()) {
                    *last ^= 1;
                }
                f.payload = protocol::encode_app_history(room, &items, more);
            }
        }
        vec![f]
    }))))
    .unwrap();
    let (ben, _) = client::chat(root.join("ben")).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(found(&ben, 1, "zanzibar").is_empty(), "found before fetching");

    // Until the room's key has come, pages hold only what waits for it: fetch again.
    let start = Instant::now();
    while found(&ben, 1, "zanzibar").len() < 2 {
        assert!(start.elapsed() < Duration::from_secs(20), "the history was never found: {:?}", found(&ben, 1, "zanzibar"));
        ben.search_older(1).unwrap();
        wait_until(10, "the fetch", || ben.older(1).is_some_and(|o| !o.running));
        let o = ben.older(1).unwrap();
        assert!(o.done && o.whole && o.messages >= 3, "{o:?}");
        std::thread::sleep(Duration::from_millis(200));
    }
    assert_eq!(found(&ben, 1, "zanzibar"), vec!["zanzibar one", "zanzibar two"], "only what it could open");
    assert_eq!(found(&ben, 1, "two zanzibar"), vec!["zanzibar two"], "every word");

    // Edits and deletes from live messages show.
    while ben.try_recv().is_some() {}
    ann.send_chat_in("kumquat first", 1).unwrap();
    ann.send_chat_in("kumquat second", 1).unwrap();
    let mut ids = Vec::new();
    wait_until(15, "the live messages", || {
        ids.extend(std::iter::from_fn(|| ben.try_recv()).filter(|m| m.text.starts_with("kumquat") && !m.locked).map(|m| m.msg_id));
        ids.len() == 2
    });
    assert_eq!(found(&ben, 1, "kumquat").len(), 2);
    ann.send_bot(BotPayload::Edit(MessageEdit { id: ids[0], room_id: 1, text: "persimmon first".into(), cards: vec![], components: vec![] })).unwrap();
    ann.send_bot(BotPayload::Delete(MessageDelete { id: ids[1], room_id: 1 })).unwrap();
    wait_until(15, "the edit and the delete", || found(&ben, 1, "kumquat").is_empty() && found(&ben, 1, "persimmon").len() == 1);

    // Nothing a search looked for ("quokka" is in no message) reached the host, and no text in the clear.
    assert!(ben.search_here(1, "quokka zanzibar").is_empty());
    std::thread::sleep(Duration::from_millis(300));
    for p in heard.lock().unwrap().iter() {
        for needle in [b"quokka".as_slice(), b"zanzibar", b"kumquat", b"persimmon"] {
            assert!(!p.windows(needle.len()).any(|w| w == needle), "the host heard {:?}", String::from_utf8_lossy(needle));
        }
    }

    // Kept sealed on disk, and found again after a restart.
    drop(ben);
    std::thread::sleep(Duration::from_millis(300));
    let mut files = Vec::new();
    every_byte(&root.join("ben"), &mut files);
    assert!(files.iter().any(|(p, _)| p.starts_with(root.join("ben").join("local-search"))), "nothing kept");
    for needle in [b"zanzibar".as_slice(), b"persimmon"] {
        let at = files.iter().find(|(_, b)| b.windows(needle.len()).any(|w| w == needle)).map(|(p, _)| p);
        assert_eq!(at, None, "{:?} is on disk in the clear", String::from_utf8_lossy(needle));
    }
    let (ben, _) = client::chat(root.join("ben")).unwrap();
    assert_eq!(found(&ben, 1, "persimmon"), vec!["persimmon first"]);
    assert_eq!(found(&ben, 1, "zanzibar").len(), 2);
    drop((ann, ben));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
