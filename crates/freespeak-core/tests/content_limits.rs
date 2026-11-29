//! What one member can push onto everyone else's device: files sent whole,
//! padded messages, previews, names and pictures, @everyone, and screen
//! shares announced again. Each has a limit the host keeps.

use std::time::{Duration, Instant};

use freespeak_core::client::{self, ClientHandle};
use freespeak_core::host::{self, HostConfig, HostHandle};
use freespeak_core::protocol;
use freespeak_core::roles::{ModOp, ROLE_MODERATOR};
use freespeak_core::rooms::RoomOp;
use freespeak_core::transfer::AutoReceive;
use freespeak_core::{HostSettings, NodeKind};

fn tmp(label: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("fs-content-{label}-{}-{nanos}", std::process::id()))
}

fn start(root: &std::path::Path) -> HostHandle {
    host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .unwrap()
}

fn join(host: &HostHandle, root: &std::path::Path, name: &str) -> ClientHandle {
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    // Not the bare name: "Host" and the host's own folder are one folder on Windows.
    let dir = root.join(format!("member-{name}"));
    client::join(dir.clone(), &invite, Some(name.into())).unwrap();
    client::chat(dir).unwrap().0
}

fn settings(root: &std::path::Path) -> HostSettings {
    HostSettings::load(&root.join("host").join("host-settings.txt")).unwrap_or_default()
}

fn heard(c: &ClientHandle, wait: Duration) -> Vec<String> {
    let end = Instant::now() + wait;
    let mut out = Vec::new();
    while Instant::now() < end {
        while let Some(m) = c.try_recv() {
            out.push(m.text);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    out
}

fn files(c: &ClientHandle, wait: Duration) -> Vec<String> {
    let end = Instant::now() + wait;
    let mut out = Vec::new();
    while Instant::now() < end {
        while let Some(f) = c.try_recv_file() {
            out.push(f.filename);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    out
}

fn folder_bytes(dir: &std::path::Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|d| {
            d.flatten()
                .map(|e| if e.path().is_dir() { folder_bytes(&e.path()) } else { e.metadata().map(|m| m.len()).unwrap_or(0) })
                .sum()
        })
        .unwrap_or(0)
}

/// A text message with `pad` bytes after it, which no honest sender writes.
fn padded_text(text: &str, pad: usize) -> Vec<u8> {
    let mut p = protocol::encode_app_text_in(text, 1);
    p.extend(std::iter::repeat_n(0u8, pad));
    p
}

#[test]
fn a_file_sent_whole_follows_ask_first_and_the_hubs_size_limit() {
    let root = tmp("file");
    let host = start(&root);
    let mallory = join(&host, &root, "mallory");
    let careful = join(&host, &root, "careful");
    let open = join(&host, &root, "open");
    careful.set_auto_receive(AutoReceive::Never).unwrap();
    open.set_auto_receive(AutoReceive::Always).unwrap();
    std::thread::sleep(Duration::from_millis(500));

    mallory.send_file("notes.txt", b"a note").unwrap();
    mallory.send_file("cat.png", b"\x89PNG\r\n\x1a\nnot really").unwrap();
    assert!(files(&careful, Duration::from_millis(1500)).is_empty(), "a device set to ask kept a file it was never asked about");
    assert_eq!(files(&open, Duration::from_millis(300)).len(), 2, "a device that takes everything got them");

    // Over the hub's size limit, a file sent whole is refused like one in pieces
    // (by the members: the host cannot see inside it).
    let mut s = settings(&root);
    s.max_attachment_bytes = 1000;
    host.apply_host_settings(s).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    mallory.send_file("big.txt", &[b'x'; 5000]).unwrap();
    assert!(files(&open, Duration::from_millis(1200)).is_empty(), "a file over the hub's limit was taken");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn padded_messages_neither_cut_others_off_nor_fill_the_hosts_disk() {
    let root = tmp("pad");
    let host = start(&root);
    host.apply_room_op(RoomOp::SetHistory { id: 1, on: true }).unwrap();
    let mallory = join(&host, &root, "mallory");
    let bob = join(&host, &root, "bob");
    let carol = join(&host, &root, "carol");
    // A room with history sends only counts to a device not showing it.
    bob.watch_rooms(false, &[1]).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let before = folder_bytes(&root.join("host"));
    for _ in 0..3 {
        let _ = mallory.send_payload(padded_text("hi", 4 << 20));
    }
    std::thread::sleep(Duration::from_millis(800));
    // Mallory's own link is busy with what she sent; the others are not.
    carol.send_chat_in("after the padding", 1).unwrap();
    let got = heard(&bob, Duration::from_millis(1500));
    assert!(got.iter().any(|t| t == "after the padding"), "bob was cut off or missed later messages: {got:?}");
    assert!(!got.iter().any(|t| t == "hi"), "a padded message was passed on");
    let grew = folder_bytes(&root.join("host")).saturating_sub(before);
    assert!(grew < 256 << 10, "the host stored {grew} bytes for three short messages");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn names_and_pictures_are_passed_on_only_as_often_as_kept() {
    let root = tmp("profile");
    let host = start(&root);
    let mallory = join(&host, &root, "mallory");
    let bob = join(&host, &root, "bob");
    std::thread::sleep(Duration::from_millis(500));
    while bob.try_recv_profile().is_some() {}
    for i in 0..30 {
        let _ = mallory.send_display_name(&format!("Name {i}"));
    }
    let mut got = 0;
    let end = Instant::now() + Duration::from_secs(2);
    while Instant::now() < end {
        match bob.try_recv_profile() {
            Some(u) if u.display_name.is_some() => got += 1,
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    assert!((1..=6).contains(&got), "bob was sent {got} of 30 name changes");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_link_preview_needs_send_the_hosts_switch_and_waits_for_slow_mode() {
    let root = tmp("preview");
    let host = start(&root);
    let mallory = join(&host, &root, "mallory");
    let bob = join(&host, &root, "bob");
    std::thread::sleep(Duration::from_millis(500));
    let preview = |title: &str| {
        protocol::encode_app_link_preview_in(
            &freespeak_core::links::LinkPreview { url: "https://example.org/".into(), title: title.into(), description: String::new() },
            1,
        )
        .unwrap()
    };
    mallory.send_payload(preview("allowed")).unwrap();
    assert!(heard(&bob, Duration::from_millis(1000)).iter().any(|t| t.contains("allowed")), "a plain preview did not arrive");

    // Slow mode: a preview is sealed like any message (the host cannot tell one
    // from a post), so it waits its turn like one.
    host.apply_room_op(RoomOp::SetSlowMode { id: 1, secs: 60 }).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    mallory.send_chat_in("see this", 1).unwrap();
    for t in ["first preview", "second preview", "third preview"] {
        mallory.send_payload(preview(t)).unwrap();
    }
    let got = heard(&bob, Duration::from_millis(1200));
    assert!(got.iter().any(|t| t == "see this"), "{got:?}");
    assert_eq!(got.iter().filter(|t| t.contains("preview")).count(), 0, "slow mode let previews flood: {got:?}");
    host.apply_room_op(RoomOp::SetSlowMode { id: 1, secs: 0 }).unwrap();

    // The host's switch turns them off.
    let mut s = settings(&root);
    s.link_previews_allowed = false;
    host.apply_host_settings(s).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    mallory.send_payload(preview("switched off")).unwrap();
    assert!(!heard(&bob, Duration::from_millis(1000)).iter().any(|t| t.contains("switched off")), "a preview was shown past the host's off switch");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn everyone_pings_need_their_own_permission_and_messages_have_a_rate() {
    let root = tmp("mention");
    let host = start(&root);
    let mallory = join(&host, &root, "mallory");
    let bob = join(&host, &root, "bob");
    std::thread::sleep(Duration::from_millis(500));
    mallory.send_chat_in("@everyone wake up", 1).unwrap();
    assert!(heard(&bob, Duration::from_millis(1000)).is_empty(), "a member pinged everyone");
    host.apply_mod_op(ModOp::SetRole { leaf: mallory.snapshot().unwrap().leaf, role_id: ROLE_MODERATOR }).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    mallory.send_chat_in("@everyone meeting now", 1).unwrap();
    assert!(heard(&bob, Duration::from_millis(1000)).iter().any(|t| t.contains("meeting")), "staff could not ping everyone");

    // A person's messages: a burst of ten, then five a second.
    let carol = join(&host, &root, "carol");
    std::thread::sleep(Duration::from_millis(500));
    let started = Instant::now();
    for i in 0..40 {
        let _ = carol.send_chat_in(&format!("flood {i}"), 1);
    }
    let got = heard(&bob, Duration::from_millis(800)).into_iter().filter(|t| t.starts_with("flood")).count();
    let allowed = 10 + (5.0 * started.elapsed().as_secs_f64()).ceil() as usize + 1;
    assert!(got <= allowed && got < 40, "{got} of 40 flood messages landed");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_member_cannot_pass_as_staff_by_name() {
    let root = tmp("staff-name");
    let host = start(&root);
    let mallory = join(&host, &root, "Host");
    std::thread::sleep(Duration::from_millis(500));
    let names: Vec<String> = host.snapshot().unwrap().members.into_iter().map(|m| m.pseudonym).collect();
    assert!(!names.iter().any(|n| n == "Host"), "a newcomer joined as \"Host\": {names:?}");
    while host.try_recv_profile().is_some() {}
    mallory.send_display_name("Admin").unwrap();
    mallory.send_display_name("Sleepy Walrus").unwrap();
    let mut got = Vec::new();
    let end = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < end {
        match host.try_recv_profile() {
            Some(u) => got.extend(u.display_name),
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    assert_eq!(got, vec!["Sleepy Walrus".to_string()], "a member renamed to a staff word");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
