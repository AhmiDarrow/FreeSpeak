//! Protocol 3 end to end (docs/design/protocol-3.md, phases 3 and 4): chat
//! and files are sealed to a room's readers, a headless host reads none of
//! it, a desktop host reads every room and says so, old devices and old hosts
//! are refused, the upgrade erases the host's plaintext history only when
//! asked, and a hostile host can drop and delay but never forge.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use freespeak_core::client::{self, ClientHandle};
use freespeak_core::frame::{read_tcp_frame, write_tcp_frame, WireFrame, CHANNEL_APPLICATION, CHANNEL_CONTROL};
use freespeak_core::host::{self, HostConfig, HostHandle};
use freespeak_core::paths::DataDir;
use freespeak_core::protocol::{self, AppPayload, Control};
use freespeak_core::rooms::{RoomKind, RoomOp};
use freespeak_core::space::SpaceEvent;
use freespeak_core::{ChatMessage, DeviceIdentity, HostSettings, NodeKind};

fn tmp(label: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("fs-e2e-{label}-{}-{nanos}", std::process::id()))
}

/// A host in `root/host`: a desktop one (`reads`) or a headless one, which
/// holds no room key.
fn host_at(root: &Path, reads: bool) -> HostHandle {
    let dir = root.join("host");
    if !reads {
        DataDir::new(dir.clone()).ensure().unwrap();
        HostSettings { host_reads: false, ..HostSettings::default() }.save(&DataDir::new(dir.clone()).host_settings()).unwrap();
    }
    host::start(HostConfig { data_dir: dir, bind: "127.0.0.1:0".into(), advertise: None, node: NodeKind::Combined, impair: Default::default() }).unwrap()
}

fn member(root: &Path, invite: &str, name: &str) -> (ClientHandle, u32) {
    let j = client::join(root.join(name), invite, Some(name.into())).unwrap();
    let (c, _) = client::chat(root.join(name)).unwrap();
    (c, j.leaf)
}

fn wait_for<T>(secs: u64, what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(t) = f() {
            return t;
        }
        assert!(start.elapsed() < Duration::from_secs(secs), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The next chat line holding `text`, opened (not one waiting for its key).
fn heard(c: &ClientHandle, text: &str) -> ChatMessage {
    wait_for(15, text, || std::iter::from_fn(|| c.try_recv()).find(|m| m.text == text && !m.locked))
}

/// Nothing holding `text` arrives at `c` for `ms`.
fn never_hears(c: &ClientHandle, text: &str, ms: u64) {
    let until = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < until {
        if let Some(m) = c.try_recv() {
            assert!(!m.text.contains(text), "heard {:?} from {}", m.text, m.sender_leaf);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Who reads `room`, as `c` was last told: (id, host, bot).
fn readers(c: &ClientHandle, room: u32, want: impl Fn(&[(u32, bool, bool)]) -> bool) -> Vec<(u32, bool, bool)> {
    wait_for(15, "the room's readers", || {
        std::iter::from_fn(|| c.try_recv_space()).filter_map(|e| match e {
            SpaceEvent::Readers { room: r, readers } if r == room => Some(readers),
            _ => None,
        })
        .find(|r| want(r))
    })
}

/// Every byte under `dir`, file by file.
fn every_file(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            every_file(&p, out);
        } else if let Ok(b) = std::fs::read(&p) {
            out.push((p, b));
        }
    }
}

fn holds(dir: &Path, needle: &[u8]) -> Option<PathBuf> {
    let mut files = Vec::new();
    every_file(dir, &mut files);
    files.into_iter().find(|(_, b)| b.windows(needle.len()).any(|w| w == needle)).map(|(p, _)| p)
}

/// Frames the host sends members, kept by a test hook.
type Seen = Arc<Mutex<Vec<(Option<u32>, WireFrame)>>>;

fn record(host: &HostHandle) -> Seen {
    let seen: Seen = Arc::default();
    let s = seen.clone();
    host.set_tamper(Some(Arc::new(Mutex::new(move |to: Option<u32>, f: WireFrame| {
        s.lock().unwrap().push((to, f.clone()));
        vec![f]
    })))).unwrap();
    seen
}

fn sealed_to(seen: &Seen, to: u32) -> Vec<WireFrame> {
    seen.lock().unwrap().iter().filter(|(t, f)| *t == Some(to) && f.channel == CHANNEL_APPLICATION && f.payload.get(4) == Some(&protocol::APP_SEALED)).map(|(_, f)| f.clone()).collect()
}

#[test]
fn a_headless_host_keeps_and_reads_none_of_the_text_or_files() {
    let root = tmp("headless");
    let host = host_at(&root, false);
    host.apply_room_op(RoomOp::SetHistory { id: 1, on: true }).unwrap();
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    let (ann, _) = member(&root, &invite, "ann");
    let (ben, _) = member(&root, &invite, "ben");
    // The host is no reader: every member's list says so.
    let r = readers(&ben, 1, |r| r.len() >= 2);
    assert!(r.iter().all(|(id, host, _)| *id != 0 && !host), "a headless host reads: {r:?}");
    ann.send_chat_in("the password is pomegranate", 1).unwrap();
    assert_eq!(heard(&ben, "the password is pomegranate").pseudonym, "ann");
    // A file, in pieces: its name and its contents stay with the members.
    ben.set_auto_receive(freespeak_core::transfer::AutoReceive::Always).unwrap();
    let body = b"launch codes: 0000 1234 5678".repeat(4000);
    ann.offer_transfer_bytes_in("plans-marmalade.txt", &body, 0, 1).unwrap();
    let got = wait_for(30, "the file", || {
        std::iter::from_fn(|| ben.try_recv_space()).find_map(|e| match e {
            SpaceEvent::Transfer { event: freespeak_core::transfer::TransferEvent::Completed { path, manifest, .. }, .. } => Some((path, manifest)),
            _ => None,
        })
    });
    assert_eq!(got.1.name, "plans-marmalade.txt");
    assert_eq!(std::fs::read(&got.0).unwrap(), body, "the file arrived changed");
    std::thread::sleep(Duration::from_millis(500));
    assert!(host.try_recv().is_none(), "the host's own chat queue got a message");
    host.shutdown();
    std::thread::sleep(Duration::from_millis(300));
    for needle in [b"pomegranate".as_slice(), b"plans-marmalade", b"launch codes"] {
        assert_eq!(holds(&root.join("host"), needle), None, "the host keeps {:?}", String::from_utf8_lossy(needle));
    }
    let stored = DataDir::new(root.join("host")).chat_store();
    assert!(std::fs::read_dir(&stored).is_ok_and(|mut d| d.next().is_some()), "the host kept nothing at all");
    drop((ann, ben));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_desktop_host_reads_every_room_and_every_member_is_shown_that() {
    let root = tmp("desktop");
    let host = host_at(&root, true);
    host.apply_room_op(RoomOp::Create { name: "plans".into(), kind: RoomKind::Text, max_users: 0 }).unwrap();
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    let (ann, _) = member(&root, &invite, "ann");
    let r = readers(&ann, 1, |r| r.iter().any(|x| x.1));
    assert!(r.contains(&(0, true, false)), "{r:?}");
    let plans = wait_for(10, "the new room", || {
        std::iter::from_fn(|| host.try_recv_space()).find_map(|e| match e {
            SpaceEvent::Rooms(s) => s.rooms.iter().find(|r| r.name == "plans").map(|r| r.id),
            _ => None,
        })
    });
    readers(&ann, plans, |r| r.iter().any(|x| x.1));
    ann.send_chat_in("in the new room", plans).unwrap();
    let m = wait_for(15, "the host reading it", || std::iter::from_fn(|| host.try_recv()).find(|m| m.text == "in the new room"));
    assert_eq!(m.room_id, plans);
    drop(ann);
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_upgrade_erases_the_hosts_old_history_only_when_asked_and_devices_keep_theirs() {
    let root = tmp("upgrade");
    let host = host_at(&root, true);
    host.apply_room_op(RoomOp::SetHistory { id: 1, on: true }).unwrap();
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    let (ann, _) = member(&root, &invite, "ann");
    readers(&ann, 1, |r| !r.is_empty());
    ann.send_chat_in("said on this device", 1).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    drop(ann);
    host.shutdown();
    std::thread::sleep(Duration::from_millis(500));
    // As a host from before protocol 3 left it: plaintext history, and no mark.
    let dir = DataDir::new(root.join("host"));
    let _ = std::fs::remove_file(dir.root.join("protocol-3"));
    let mut store = freespeak_core::chatstore::ChatStore::open(dir.chat_store());
    store.append(1, 1, &protocol::encode_app_text_in("plaintext from before", 1)).unwrap();
    store.sync_if_due();
    drop(store);
    assert!(host::needs_history_erase(&dir.root));
    let refused = host::start(HostConfig { data_dir: dir.root.clone(), bind: "127.0.0.1:0".into(), advertise: None, node: NodeKind::Combined, impair: Default::default() });
    assert!(refused.err().is_some_and(|e| e.to_string().contains(host::HISTORY_ERASE_NEEDED)), "started without the erase");
    assert!(holds(&dir.root, b"plaintext from before").is_some(), "erased unasked");
    host::erase_old_history(&dir.root).unwrap();
    assert_eq!(holds(&dir.root, b"plaintext from before"), None);
    let host = host::start(HostConfig { data_dir: dir.root.clone(), bind: "127.0.0.1:0".into(), advertise: None, node: NodeKind::Combined, impair: Default::default() }).unwrap();
    // The device's own copy stays, sealed on the device.
    assert_eq!(holds(&root.join("ann"), b"said on this device"), None, "kept in the clear");
    let mut kept = freespeak_core::local_search::LocalSearch::open(&DataDir::new(root.join("ann")));
    assert_eq!(kept.search(1, "said on this device").len(), 1, "the device lost its copy");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// Greet the host and open the channel by hand.
fn open(addr: std::net::SocketAddr, host_key: &[u8]) -> (std::net::TcpStream, freespeak_core::channel::Keys, [u8; 32], Vec<u8>) {
    let mut sock = std::net::TcpStream::connect(addr).unwrap();
    sock.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let hello = Control::decode(&read_tcp_frame(&mut sock).unwrap().payload).unwrap();
    let (nonce, _, box_public) = protocol::check_hello(&hello, host_key).unwrap();
    let (sealed, keys) = freespeak_core::channel::device_open(&box_public, &nonce).unwrap();
    write_tcp_frame(&mut sock, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 0, Control::Channel { sealed }.encode())).unwrap();
    (sock, keys, nonce, box_public)
}

#[test]
fn a_protocol_2_device_is_told_to_update_and_a_protocol_2_host_is_refused() {
    let root = tmp("versions");
    let host = host_at(&root, true);
    let invite = host.issue_invite(3600, 4).unwrap();
    let token = invite.to_string_token();
    let key = invite.host_public_key.clone();
    // A device from before: its join and sign-in carry no protocol byte.
    let me = DeviceIdentity::generate(false, "old").unwrap();
    let raw = invite.encode_raw();
    let (mut sock, mut keys, nonce, box_public) = open(host.local_addr, &key);
    let req = Control::JoinRequest2 {
        invite_raw: protocol::seal_invite(&raw, &box_public, &nonce).unwrap(),
        device_public_key: me.public_key().to_vec(),
        pseudonym: "old".into(),
        bot: false,
        signature: me.sign(&protocol::join2_sign_payload(&nonce, &raw, "old", false)).unwrap(),
        protocol: 2,
    };
    keys.to_host.write(&mut sock, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 1, req.encode())).unwrap();
    let reply = Control::decode(&keys.to_device.read(&mut sock, 1 << 20).unwrap().payload).unwrap();
    assert!(matches!(&reply, Control::JoinReject { reason } if reason == protocol::NEEDS_NEWER_APP), "{reply:?}");
    let (ann, _) = member(&root, &token, "ann");
    drop(ann);
    let space_id = std::fs::read(DataDir::new(root.join("ann")).group_id()).unwrap();
    let ann_id = DeviceIdentity::load(&DataDir::new(root.join("ann")).identity()).unwrap();
    let (mut sock, mut keys, nonce, _) = open(host.local_addr, &key);
    let auth = Control::Auth2 { device_public_key: ann_id.public_key().to_vec(), signature: ann_id.sign(&protocol::auth2_sign_payload(&nonce, &key, &space_id)).unwrap(), protocol: 2 };
    keys.to_host.write(&mut sock, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 1, auth.encode())).unwrap();
    let reply = Control::decode(&keys.to_device.read(&mut sock, 1 << 20).unwrap().payload).unwrap();
    assert!(matches!(&reply, Control::AuthFail { reason } if reason == protocol::NEEDS_NEWER_APP), "{reply:?}");

    // A host that answers with protocol 2, signed by the real host's key, at
    // the address ann knows: refused, and said to be no hub that went back.
    let host_key = DeviceIdentity::load(&DataDir::new(root.join("host")).identity()).unwrap();
    let addr = host.local_addr;
    host.shutdown();
    std::thread::sleep(Duration::from_millis(800));
    let listener = TcpListener::bind(addr).expect("the old host's port");
    let old = std::thread::spawn(move || {
        listener.set_nonblocking(false).unwrap();
        for _ in 0..8 {
            let Ok((mut s, _)) = listener.accept() else { return };
            let boxk = freespeak_core::seal::BoxKey::generate().unwrap();
            let nonce = [9u8; 32];
            let signed = protocol::hello_sign_payload(&nonce, host_key.public_key(), NodeKind::Combined, &boxk.public);
            let hello = Control::Hello { nonce, host_public_key: host_key.public_key().to_vec(), node: NodeKind::Combined, box_public: boxk.public.clone(), signature: host_key.sign(&signed).unwrap(), protocol: 2 };
            let _ = write_tcp_frame(&mut s, &WireFrame::new(CHANNEL_CONTROL, 0, 0, 1, hello.encode()));
            std::thread::sleep(Duration::from_millis(300));
        }
    });
    let err = client::chat(root.join("ann")).err().expect("signed in to a protocol-2 host");
    assert!(err.to_string().contains(protocol::HOST_NEEDS_UPDATE), "{err}");
    assert!(err.to_string().contains("ran a newer FreeSpeak before"), "the hub that once ran 3 was not remembered: {err}");
    // A device that never met the hub is refused too, without that line.
    let err = client::join(root.join("new"), &token, Some("new".into())).expect_err("joined a protocol-2 host");
    assert!(err.to_string().contains(protocol::HOST_NEEDS_UPDATE) && !err.to_string().contains("newer FreeSpeak before"), "{err}");
    drop(old);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_removed_members_own_keys_cannot_open_what_comes_after() {
    let root = tmp("removed");
    let host = host_at(&root, true);
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    let (ann, _) = member(&root, &invite, "ann");
    let (ben, ben_id) = member(&root, &invite, "ben");
    let (carl, carl_id) = member(&root, &invite, "carl");
    let seen = record(&host);
    for c in [&ann, &ben, &carl] {
        readers(c, 1, |r| r.len() >= 4);
    }
    ann.send_chat_in("before ben left", 1).unwrap();
    heard(&ben, "before ben left");
    heard(&carl, "before ben left");
    let before = sealed_to(&seen, ben_id).pop().expect("ben's copy");
    host.remove(ben_id).unwrap();
    readers(&ann, 1, |r| r.len() == 3);
    ann.send_chat_in("after ben left", 1).unwrap();
    heard(&carl, "after ben left");
    let after = sealed_to(&seen, carl_id).pop().expect("carl's copy");
    ben.shutdown();
    drop(ben);
    std::thread::sleep(Duration::from_millis(800));
    // Ben's own keys, as his device kept them, handed both messages.
    let dir = DataDir::new(root.join("ben"));
    let space = std::fs::read(dir.group_id()).unwrap();
    let mut keys = freespeak_core::e2e::Keys::for_dir(&dir, space, ben_id).unwrap();
    let ann_key = ann.snapshot().unwrap().members.iter().find(|m| m.pseudonym == "ann").unwrap().signature_key.clone();
    let signing = move |_: u32| Some(ann_key.clone());
    let who = freespeak_core::e2e::Lookup { signing: &signing, manages: &|_, _| false, is_bot: &|_| false };
    let env = |f: &WireFrame| freespeak_core::sealed::Envelope::decode(&f.payload).unwrap();
    assert!(matches!(keys.open_history(before.sender, env(&before), &who), Ok(Some(_))), "ben's own message did not open for him");
    assert!(!matches!(keys.open_history(after.sender, env(&after), &who), Ok(Some(_))), "a removed member opened a later message");
    drop((ann, carl));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_offline_member_reads_on_return_from_the_mailbox_alone() {
    let root = tmp("mailbox");
    // Headless: nobody but the sender ever holds the key.
    let host = host_at(&root, false);
    host.apply_room_op(RoomOp::SetHistory { id: 1, on: true }).unwrap();
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    let (ben, _) = member(&root, &invite, "ben");
    readers(&ben, 1, |r| !r.is_empty());
    std::thread::sleep(Duration::from_millis(300));
    ben.shutdown();
    drop(ben);
    let (ann, _) = member(&root, &invite, "ann");
    readers(&ann, 1, |r| r.len() >= 2);
    ann.send_chat_in("while you were out", 1).unwrap();
    // The first message of a room with history waits a moment for a key someone may hold.
    std::thread::sleep(Duration::from_millis(4500));
    ann.shutdown();
    drop(ann);
    std::thread::sleep(Duration::from_millis(500));
    let (ben, _) = client::chat(root.join("ben")).unwrap();
    let text = wait_for(20, "the message from history", || {
        while ben.try_recv_space().is_some() {}
        ben.request_history(1, 0, 50).ok()?;
        let asked = Instant::now();
        while asked.elapsed() < Duration::from_secs(5) {
            if let Some(SpaceEvent::History { items, .. }) = ben.try_recv_space() {
                return items.into_iter().filter_map(|e| e.chat).find(|c| !c.locked && c.text == "while you were out");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    });
    assert_eq!(text.pseudonym, "ann");
    drop(ben);
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn mention_badges_work_and_the_host_sees_only_the_ids() {
    let root = tmp("mentions");
    let host = host_at(&root, false);
    host.apply_room_op(RoomOp::SetHistory { id: 1, on: true }).unwrap();
    host.apply_room_op(RoomOp::Create { name: "elsewhere".into(), kind: RoomKind::Text, max_users: 0 }).unwrap();
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    let (ann, _) = member(&root, &invite, "ann");
    let (ben, ben_id) = member(&root, &invite, "ben");
    let seen = record(&host);
    readers(&ann, 1, |r| r.len() >= 2);
    // Ben shows another room: room 1 brings him counts only.
    ben.watch_rooms(false, &[9999]).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    ann.send_chat_in("hey @ben, look at the gazebo", 1).unwrap();
    let unread = wait_for(10, "an unread count", || {
        std::iter::from_fn(|| ben.try_recv_space()).find_map(|e| match e {
            SpaceEvent::Unread(u) => u.into_iter().find(|u| u.room == 1),
            _ => None,
        })
    });
    assert!(unread.mention && unread.count == 1, "{unread:?}");
    drop((ann, ben));
    host.shutdown();
    std::thread::sleep(Duration::from_millis(300));
    // What the host kept of it: who it names, by id, and not a word of it.
    let mut store = freespeak_core::chatstore::ChatStore::open(DataDir::new(root.join("host")).chat_store());
    let (kept, _) = store.before(1, 0, 50).unwrap();
    let env = kept.iter().find_map(|m| freespeak_core::sealed::Envelope::decode(&m.payload).ok()).expect("the message was kept");
    assert_eq!(env.mentions, vec![ben_id]);
    assert!(!env.everyone);
    assert!(holds(&root.join("host"), b"gazebo").is_none());
    let _ = seen;
    let _ = std::fs::remove_dir_all(root);
}

/// The host plays foul with every sealed message on its way to carl:
/// flipped bytes, another author, a repeat, another room. Carl shows none of
/// it as sent. Keys it withholds are got from a reader by asking; a member's
/// key it swaps is refused and warned about.
#[test]
fn a_hostile_host_forges_nothing_and_withheld_keys_are_asked_for() {
    let root = tmp("hostile");
    let host = host_at(&root, true);
    host.apply_room_op(RoomOp::Create { name: "other".into(), kind: RoomKind::Text, max_users: 0 }).unwrap();
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    let (ann, ann_id) = member(&root, &invite, "ann");
    let (ben, ben_id) = member(&root, &invite, "ben");
    let (carl, carl_id) = member(&root, &invite, "carl");
    for c in [&ann, &ben, &carl] {
        readers(c, 1, |r| r.len() >= 4);
    }
    ann.send_chat_in("an honest start", 1).unwrap();
    heard(&carl, "an honest start");
    let other = wait_for(10, "the other room", || {
        std::iter::from_fn(|| host.try_recv_space()).find_map(|e| match e {
            SpaceEvent::Rooms(s) => s.rooms.iter().find(|r| r.name == "other").map(|r| r.id),
            _ => None,
        })
    });
    let mode = Arc::new(Mutex::new(0u8));
    let m = mode.clone();
    host.set_tamper(Some(Arc::new(Mutex::new(move |to: Option<u32>, mut f: WireFrame| {
        if to != Some(carl_id) || f.channel != CHANNEL_APPLICATION {
            return vec![f];
        }
        let typ = f.payload.get(4).copied();
        match (*m.lock().unwrap(), typ) {
            (1, Some(protocol::APP_SEALED)) => {
                let n = f.payload.len();
                f.payload[n - 70] ^= 1;
                vec![f]
            }
            (2, Some(protocol::APP_SEALED)) => {
                f.sender = ben_id;
                vec![f]
            }
            (3, Some(protocol::APP_SEALED)) => vec![f.clone(), f],
            (4, Some(protocol::APP_SEALED)) => {
                let mut e = freespeak_core::sealed::Envelope::decode(&f.payload).unwrap();
                e.room = other;
                f.payload = e.encode();
                vec![f]
            }
            // A new key is never handed over; answers to asks (copies) are.
            (5, Some(protocol::APP_ROOM_KEY)) => match protocol::decode_app_payload(&f.payload) {
                Ok(AppPayload::RoomKey(k)) if k.header.kind != freespeak_core::room_keys::KIND_COPY => Vec::new(),
                _ => vec![f],
            },
            // Ann's key is swapped for one the host holds.
            (6, Some(protocol::APP_READERS)) => {
                let Ok(AppPayload::Readers { room, version, mut members, next }) = protocol::decode_app_payload(&f.payload) else { return vec![f] };
                for e in members.entries.iter_mut().filter(|e| e.id == ann_id) {
                    e.public_key = DeviceIdentity::generate(false, "fake").unwrap().public_key().to_vec();
                }
                f.payload = protocol::encode_app_readers(room, version, &members, next);
                vec![f]
            }
            _ => vec![f],
        }
    })))).unwrap();
    let set = |n: u8| *mode.lock().unwrap() = n;

    set(1);
    ann.send_chat_in("flipped on the way", 1).unwrap();
    never_hears(&carl, "flipped", 800);
    set(2);
    ann.send_chat_in("put in ben's mouth", 1).unwrap();
    never_hears(&carl, "ben's mouth", 800);
    set(3);
    ann.send_chat_in("said once", 1).unwrap();
    heard(&carl, "said once");
    never_hears(&carl, "said once", 800);
    set(4);
    ann.send_chat_in("moved elsewhere", 1).unwrap();
    never_hears(&carl, "moved elsewhere", 800);

    // Ben leaves: the next message is under a new key the host keeps from carl.
    set(5);
    host.remove(ben_id).unwrap();
    readers(&ann, 1, |r| r.len() == 3);
    ann.send_chat_in("under a withheld key", 1).unwrap();
    let got = heard(&carl, "under a withheld key");
    assert_eq!(got.sender_leaf, ann_id);

    // A key swapped in a reader list is refused and warned about.
    set(6);
    host.apply_room_op(RoomOp::Create { name: "third".into(), kind: RoomKind::Text, max_users: 0 }).unwrap();
    wait_for(15, "a key-change warning", || std::iter::from_fn(|| carl.try_recv_space()).find(|e| matches!(e, SpaceEvent::KeyChanged { leaf, .. } if *leaf == ann_id)));
    set(0);
    ann.send_chat_in("still ann", 1).unwrap();
    assert_eq!(heard(&carl, "still ann").sender_leaf, ann_id, "ann's own key no longer counts");
    drop((ann, ben, carl));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// The host cannot put back a name someone changed: an older signed name
/// played back is refused.
#[test]
fn an_older_signed_name_played_back_is_refused() {
    let root = tmp("names");
    let host = host_at(&root, true);
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    let (ann, ann_id) = member(&root, &invite, "ann");
    let (ben, ben_id) = member(&root, &invite, "ben");
    let seen = record(&host);
    std::thread::sleep(Duration::from_millis(500));
    ann.send_display_name("First Name").unwrap();
    let got = |want: &str| wait_for(10, want, || std::iter::from_fn(|| ben.try_recv_profile()).find(|p| p.display_name.as_deref() == Some(want)));
    got("First Name");
    let old = seen
        .lock()
        .unwrap()
        .iter()
        .find(|(to, f)| *to == Some(ben_id) && f.sender == ann_id && f.payload.get(4) == Some(&protocol::APP_DISPLAY_NAME))
        .map(|(_, f)| f.clone())
        .expect("the first name on its way");
    std::thread::sleep(Duration::from_millis(1100));
    ann.send_display_name("Second Name").unwrap();
    got("Second Name");
    // The host sends the first one again, as if new.
    let once = Arc::new(Mutex::new(Some(old)));
    // Taken in its own statement: a guard held through a match would be locked twice.
    host.set_tamper(Some(Arc::new(Mutex::new(move |to: Option<u32>, f: WireFrame| {
        let extra = if to == Some(ben_id) { once.lock().unwrap().take() } else { None };
        extra.into_iter().chain([f]).collect()
    })))).unwrap();
    ann.send_chat_in("anything", 1).unwrap();
    std::thread::sleep(Duration::from_millis(1000));
    assert!(std::iter::from_fn(|| ben.try_recv_profile()).all(|p| p.display_name.as_deref() != Some("First Name")), "an old name was taken back");
    drop((ann, ben));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// Box keys are passed on only as often as names: one member cannot make the
/// host send everyone a roster change for each of a flood of them, and an
/// older one is never taken over a newer.
#[test]
fn a_flood_of_box_keys_is_held_back() {
    let root = tmp("boxkeys");
    let host = host_at(&root, true);
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    let (ann, ann_id) = member(&root, &invite, "ann");
    let (ben, ben_id) = member(&root, &invite, "ben");
    std::thread::sleep(Duration::from_millis(500));
    let seen = record(&host);
    let me = DeviceIdentity::load(&DataDir::new(root.join("ann")).identity()).unwrap();
    let space = std::fs::read(DataDir::new(root.join("ann")).group_id()).unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    for i in 0..30u64 {
        let k = freespeak_core::seal::BoxKey::generate().unwrap();
        let signed = freespeak_core::members::SignedBoxKey::sign(&space, ann_id, &k.public, now + 10 + i, |b| me.sign(b)).unwrap();
        let _ = ann.send_payload(protocol::encode_app_box_key(&signed));
    }
    std::thread::sleep(Duration::from_millis(1500));
    let rosters = seen.lock().unwrap().iter().filter(|(to, f)| *to == Some(ben_id) && f.payload.get(4) == Some(&protocol::APP_ROSTER)).count();
    assert!(rosters <= 7, "{rosters} roster changes went out for a flood of box keys");
    drop((ann, ben));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// A piece of a file the host truncated or swapped does not make it into the file.
#[test]
fn a_swapped_or_truncated_piece_never_makes_the_file() {
    let root = tmp("pieces");
    let host = host_at(&root, true);
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    let (ann, _) = member(&root, &invite, "ann");
    let (ben, ben_id) = member(&root, &invite, "ben");
    readers(&ben, 1, |r| r.len() >= 3);
    ben.set_auto_receive(freespeak_core::transfer::AutoReceive::Always).unwrap();
    let first = Arc::new(Mutex::new(true));
    host.set_tamper(Some(Arc::new(Mutex::new(move |to: Option<u32>, mut f: WireFrame| {
        if to != Some(ben_id) || f.payload.get(4) != Some(&protocol::APP_TRANSFER_CHUNK) {
            return vec![f];
        }
        // The first piece cut short; every other one put in another piece's place.
        let n = f.payload.len();
        if std::mem::replace(&mut *first.lock().unwrap(), false) {
            f.payload.truncate(n - 100);
        } else {
            let at = 4 + 1 + 8 + 16;
            let index = u32::from_be_bytes(f.payload[at..at + 4].try_into().unwrap());
            f.payload[at..at + 4].copy_from_slice(&(index ^ 1).to_be_bytes());
        }
        vec![f]
    })))).unwrap();
    let body = b"piece by piece ".repeat(9000);
    ann.offer_transfer_bytes_in("pieces.txt", &body, 0, 1).unwrap();
    let until = Instant::now() + Duration::from_secs(8);
    while Instant::now() < until {
        for e in std::iter::from_fn(|| ben.try_recv_space()) {
            if let SpaceEvent::Transfer { event: freespeak_core::transfer::TransferEvent::Completed { path, .. }, .. } = e {
                assert_eq!(std::fs::read(path).unwrap(), body, "a changed piece made it into the file");
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    drop((ann, ben));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// Red team H1: in a small room each new reader is said; a headless host that
/// lists itself as a reader under another flag is still known for the host
/// (from the device's own roster), and warned about.
#[test]
fn red_team_new_readers_are_said_and_a_host_reading_where_it_says_it_does_not_is_warned_about() {
    let root = tmp("hostreads");
    let host = host_at(&root, false);
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    let (ann, _) = member(&root, &invite, "ann");
    readers(&ann, 1, |r| !r.is_empty());
    let (_ben, ben_id) = member(&root, &invite, "ben");
    wait_for(15, "the new reader line", || std::iter::from_fn(|| ann.try_recv_space()).find(|e| matches!(e, SpaceEvent::NewReader { room: 1, leaf } if *leaf == ben_id)));
    // The host slips itself into the next room's reader list, not as the host.
    let host_key = DeviceIdentity::load(&DataDir::new(root.join("host")).identity()).unwrap().public_key().to_vec();
    host.set_tamper(Some(Arc::new(Mutex::new(move |_to: Option<u32>, mut f: WireFrame| {
        if let Ok(AppPayload::Readers { room, version, mut members, next }) = protocol::decode_app_payload(&f.payload) {
            members.entries.push(freespeak_core::members::RosterEntry { id: 0, public_key: host_key.clone(), pseudonym: "host".into(), bot: false, host: false, gone: false, box_key: None });
            f.payload = protocol::encode_app_readers(room, version, &members, next);
        }
        vec![f]
    })))).unwrap();
    host.apply_room_op(RoomOp::Create { name: "third".into(), kind: RoomKind::Text, max_users: 0 }).unwrap();
    let (mut listed, mut warned) = (None, Vec::new());
    wait_for(15, "the host as a reader, and the warning", || {
        for e in std::iter::from_fn(|| ann.try_recv_space()) {
            match e {
                SpaceEvent::Readers { room: r, readers } if readers.iter().any(|x| x.0 == 0) => {
                    assert!(readers.contains(&(0, true, false)), "the host was not known for the host: {readers:?}");
                    listed = Some(r);
                }
                SpaceEvent::HostReads { room: r } => warned.push(r),
                _ => {}
            }
        }
        listed.filter(|r| warned.contains(r))
    });
    drop(ann);
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// Red team M2: an ask for a key goes to a few readers, not everyone, and a
/// key message goes only to those it holds a copy for.
#[test]
fn red_team_key_asks_reach_a_few_and_copies_only_their_recipients() {
    let root = tmp("asks");
    let host = host_at(&root, false);
    let invite = host.issue_invite(3600, 9).unwrap().to_string_token();
    let names = ["ann", "ben", "cat", "dan", "eve", "fay", "gus"];
    let members: Vec<(ClientHandle, u32)> = names.iter().map(|n| member(&root, &invite, n)).collect();
    for (c, _) in &members {
        readers(c, 1, |r| r.len() >= names.len());
    }
    let fay = members[5].1;
    let seen: Seen = Arc::default();
    let s = seen.clone();
    host.set_tamper(Some(Arc::new(Mutex::new(move |to: Option<u32>, f: WireFrame| {
        s.lock().unwrap().push((to, f.clone()));
        // Fay is never handed a new key, only copies asked for.
        if to == Some(fay) && f.payload.get(4) == Some(&protocol::APP_ROOM_KEY) {
            if let Ok(AppPayload::RoomKey(k)) = protocol::decode_app_payload(&f.payload) {
                if k.header.kind != freespeak_core::room_keys::KIND_COPY {
                    return Vec::new();
                }
            }
        }
        vec![f]
    })))).unwrap();
    host.remove(members[6].1).unwrap();
    readers(&members[0].0, 1, |r| r.len() == names.len() - 1);
    members[0].0.send_chat_in("ask for it", 1).unwrap();
    heard(&members[5].0, "ask for it");
    let seen = seen.lock().unwrap();
    let asked: std::collections::BTreeSet<u32> = seen.iter().filter(|(_, f)| f.channel == CHANNEL_APPLICATION && f.payload.get(4) == Some(&protocol::APP_KEY_ASK)).filter_map(|(t, _)| *t).collect();
    assert!(!asked.is_empty() && asked.len() <= 3, "an ask went to {asked:?}");
    for (to, f) in seen.iter().filter(|(_, f)| f.channel == CHANNEL_APPLICATION && f.payload.get(4) == Some(&protocol::APP_ROOM_KEY)) {
        let Ok(AppPayload::RoomKey(k)) = protocol::decode_app_payload(&f.payload) else { continue };
        assert!(k.copies.iter().any(|(id, _)| Some(*id) == *to), "a key message went to {to:?}, who has no copy in it");
    }
    drop(seen);
    drop(members);
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// Red team M4 and L4: a press on a card is sealed to the card's author and
/// reaches no one else; one in the clear on a card this device sealed is
/// forged, and dropped.
#[test]
fn red_team_a_press_reaches_only_the_cards_author_and_a_forged_one_is_dropped() {
    let root = tmp("presses");
    let host = host_at(&root, false);
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    let (ann, ann_id) = member(&root, &invite, "ann");
    let (ben, ben_id) = member(&root, &invite, "ben");
    let (cat, cat_id) = member(&root, &invite, "cat");
    for c in [&ann, &ben, &cat] {
        readers(c, 1, |r| r.len() >= 3);
    }
    let seen = record(&host);
    let card = freespeak_core::RichMessage::new(1, "pick one").unwrap();
    ann.send_rich(card.clone()).unwrap();
    heard(&ben, "pick one");
    let press = freespeak_core::Callback { kind: freespeak_core::bots::CallbackKind::Button, message_id: Some(card.id), action_id: "yes".into(), ..freespeak_core::Callback::command(1, "").unwrap() };
    ben.send_callback(press.clone()).unwrap();
    let pressed = |c: &ClientHandle, action: &str| std::iter::from_fn(|| c.try_recv_space()).any(|e| matches!(e, SpaceEvent::Bot(freespeak_core::BotEvent::Callback(c)) if c.action_id == action));
    wait_for(15, "ann hearing the press", || pressed(&ann, "yes").then_some(()));
    for f in sealed_to(&seen, cat_id) {
        let e = freespeak_core::sealed::Envelope::decode(&f.payload).unwrap();
        assert_ne!(e.kind, freespeak_core::sealed::KIND_CALLBACK, "cat was sent ben's press");
    }
    assert!(!pressed(&cat, "yes"));
    // The host makes up a press in the clear, in ben's name.
    let forged = protocol::encode_app_bot(&freespeak_core::BotPayload::Callback(freespeak_core::Callback { action_id: "forged".into(), ..press })).unwrap();
    let once = Arc::new(Mutex::new(Some(WireFrame::new(CHANNEL_APPLICATION, ben_id, 0, 0, forged))));
    // Taken in its own statement: a guard held through a match would be locked twice.
    host.set_tamper(Some(Arc::new(Mutex::new(move |to: Option<u32>, f: WireFrame| {
        let extra = if to == Some(ann_id) { once.lock().unwrap().take() } else { None };
        extra.into_iter().chain([f]).collect()
    })))).unwrap();
    cat.send_chat_in("anything", 1).unwrap();
    heard(&ann, "anything");
    std::thread::sleep(Duration::from_millis(500));
    assert!(!pressed(&ann, "forged"), "a forged press was taken");
    drop((ann, ben, cat));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// Red team M3: a bot in a room opened to it never falls back to the clear,
/// even when the host leaves it out of the room's readers.
#[test]
fn red_team_a_bot_in_a_room_opened_to_it_never_posts_in_the_clear() {
    let root = tmp("botclear");
    let host = host_at(&root, false);
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    let (ann, _) = member(&root, &invite, "ann");
    let inv = host.issue_bot_invite_with_scopes(3600, 1, freespeak_core::SCOPE_CHAT).unwrap();
    let bot_leaf = client::join_bot(root.join("bot"), &inv.to_string_token(), Some("Summer".into())).unwrap().leaf;
    // The host leaves the bot out of every reader list it is sent.
    let seen: Seen = Arc::default();
    let s = seen.clone();
    host.set_tamper(Some(Arc::new(Mutex::new(move |to: Option<u32>, mut f: WireFrame| {
        if to == Some(bot_leaf) {
            match protocol::decode_app_payload(&f.payload) {
                Ok(AppPayload::Readers { room, version, mut members, next }) => {
                    members.entries.retain(|e| e.id != bot_leaf);
                    f.payload = protocol::encode_app_readers(room, version, &members, next);
                }
                Ok(AppPayload::ReadersChanged { room, version, mut added, removed }) => {
                    added.entries.retain(|e| e.id != bot_leaf);
                    f.payload = protocol::encode_app_readers_changed(room, version, &added, &removed);
                }
                _ => {}
            }
        }
        s.lock().unwrap().push((to, f.clone()));
        vec![f]
    })))).unwrap();
    let mut settings = HostSettings::load(&DataDir::new(root.join("host")).host_settings()).unwrap();
    settings.open_to_bot(1, bot_leaf, true);
    host.apply_host_settings(settings).unwrap();
    let (bot, _) = client::chat(root.join("bot")).unwrap();
    readers(&ann, 1, |r| r.iter().any(|x| x.0 == bot_leaf));
    std::thread::sleep(Duration::from_millis(500));
    let _ = bot.send_chat_in("a summary of what ann said", 1);
    std::thread::sleep(Duration::from_millis(1500));
    let seen = seen.lock().unwrap();
    assert!(
        !seen.iter().any(|(_, f)| f.payload.windows(9).any(|w| w == b"a summary")),
        "the bot's post went through the host in the clear"
    );
    drop(seen);
    drop((ann, bot));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
