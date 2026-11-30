//! Rooms: catalog sync, text isolation, and voice isolation.

use std::time::{Duration, Instant};

use freespeak_core::client;
use freespeak_core::host::{self, ChatMessage, HostConfig};
use freespeak_core::rooms::{
    RoomKind, RoomOp, RoomState, GENERAL_TEXT_ROOM_ID, GENERAL_VOICE_ROOM_ID,
};
use freespeak_core::space::SpaceEvent;
use freespeak_core::voice::VoiceConfig;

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

fn drain_rooms(rx: impl Fn() -> Option<SpaceEvent>) -> Option<RoomState> {
    let mut last = None;
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(800) {
        match rx() {
            Some(SpaceEvent::Rooms(s)) => last = Some(s),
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

fn sine(phase: &mut f64) -> [i16; 960] {
    freespeak_core::voice::sine_frame(phase)
}

#[test]
fn rooms_sync_and_text_isolation() {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("freespeak-rooms-{pid}-{nanos}"));
    let host_dir = root.join("host");
    let alice_dir = root.join("alice");
    let bob_dir = root.join("bob");

    let host = host::start(HostConfig {
        data_dir: host_dir,
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: freespeak_core::NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("start host");

    let invite = host.issue_invite(3600, 8).expect("invite");
    let token = invite.to_string_token();
    let _ = client::join(alice_dir.clone(), &token, Some("alice".into())).expect("alice join");
    let _ = client::join(bob_dir.clone(), &token, Some("bob".into())).expect("bob join");
    let (alice, _) = client::chat(alice_dir).expect("alice chat");
    let (bob, _) = client::chat(bob_dir).expect("bob chat");
    std::thread::sleep(Duration::from_millis(500));

    // Default catalog reaches both members.
    let alice_state = wait_for(Duration::from_secs(8), || {
        drain_rooms(|| alice.try_recv_space()).filter(|s| s.rooms.len() >= 2)
    });
    assert!(alice_state.room(GENERAL_TEXT_ROOM_ID).is_some());
    assert!(alice_state.room(GENERAL_VOICE_ROOM_ID).is_some());
    assert!(alice_state.occupancy.is_empty(), "opening a hub must not seat anyone in voice");

    // Host creates a second text room; members see it.
    host.apply_room_op(RoomOp::Create {
        name: "Lounge".into(),
        kind: RoomKind::Text,
        max_users: 0,
    })
    .expect("create lounge");
    let lounge_id = wait_for(Duration::from_secs(8), || {
        drain_rooms(|| alice.try_recv_space()).and_then(|s| {
            s.rooms
                .iter()
                .find(|r| r.name == "Lounge" && r.kind == RoomKind::Text)
                .map(|r| r.id)
        })
    });
    let bob_sees = wait_for(Duration::from_secs(8), || {
        drain_rooms(|| bob.try_recv_space()).and_then(|s| {
            s.rooms
                .iter()
                .find(|r| r.id == lounge_id)
                .map(|r| r.name.clone())
        })
    });
    assert_eq!(bob_sees, "Lounge");

    // Isolation: a Lounge message is not delivered as a General message.
    alice
        .send_chat_in("only in lounge", lounge_id)
        .expect("alice lounge");
    let lounge_msg = wait_for(Duration::from_secs(8), || {
        bob.try_recv()
            .filter(|m: &ChatMessage| m.text == "only in lounge")
    });
    assert_eq!(lounge_msg.room_id, lounge_id);

    bob.send_chat("only in general").expect("bob general");
    let general_msg = wait_for(Duration::from_secs(8), || {
        alice
            .try_recv()
            .filter(|m: &ChatMessage| m.text == "only in general")
    });
    assert_eq!(general_msg.room_id, GENERAL_TEXT_ROOM_ID);
    assert_ne!(lounge_msg.room_id, general_msg.room_id);

    // Members without permission cannot create rooms.
    // The request is sent; the host refuses to apply it. No "Secret" room appears.
    alice
        .apply_room_op(RoomOp::Create {
            name: "Secret".into(),
            kind: RoomKind::Text,
            max_users: 0,
        })
        .expect("create request sent");
    std::thread::sleep(Duration::from_millis(400));
    let still = drain_rooms(|| alice.try_recv_space());
    if let Some(s) = still {
        assert!(s.rooms.iter().all(|r| r.name != "Secret"));
    }

    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn voice_rooms_do_not_bleed() {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("freespeak-vrooms-{pid}-{nanos}"));
    let host_dir = root.join("host");
    let a_dir = root.join("a");
    let b_dir = root.join("b");
    let l_dir = root.join("l");

    let host = host::start(HostConfig {
        data_dir: host_dir,
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: freespeak_core::NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("host");
    let token = host.issue_invite(3600, 8).unwrap().to_string_token();
    let _ = client::join(a_dir.clone(), &token, Some("talk-a".into())).unwrap();
    let _ = client::join(b_dir.clone(), &token, Some("talk-b".into())).unwrap();
    let _ = client::join(l_dir.clone(), &token, Some("listen".into())).unwrap();
    let (talk_a, _) = client::chat(a_dir).unwrap();
    let (talk_b, _) = client::chat(b_dir).unwrap();
    let (listen, _) = client::chat(l_dir).unwrap();
    std::thread::sleep(Duration::from_millis(500));

    host.apply_room_op(RoomOp::Create {
        name: "Stage".into(),
        kind: RoomKind::Voice,
        max_users: 0,
    })
    .expect("stage");
    let stage = wait_for(Duration::from_secs(8), || {
        drain_rooms(|| listen.try_recv_space()).and_then(|s| {
            s.rooms
                .iter()
                .find(|r| r.name == "Stage" && r.kind == RoomKind::Voice)
                .map(|r| r.id)
        })
    });

    // Each device chooses its voice room.
    talk_a.join_room(GENERAL_VOICE_ROOM_ID).expect("a joins General");
    talk_b.join_room(stage).expect("b joins stage");
    listen.join_room(stage).expect("listener joins stage");
    let b_leaf_join = talk_b.snapshot().unwrap().leaf;
    let l_leaf_join = listen.snapshot().unwrap().leaf;
    wait_for(Duration::from_secs(5), || {
        drain_rooms(|| listen.try_recv_space()).and_then(|s| {
            let b_ok = s
                .occupancy
                .iter()
                .any(|(leaf, room)| *leaf == b_leaf_join && *room == stage);
            let l_ok = s
                .occupancy
                .iter()
                .any(|(leaf, room)| *leaf == l_leaf_join && *room == stage);
            if b_ok && l_ok {
                Some(())
            } else {
                None
            }
        })
    });

    let cfg = VoiceConfig {
        mode: freespeak_core::VoiceMode::Open,
        quality: freespeak_core::VoiceQuality::good(),
        echo_cancellation: false,
        ..VoiceConfig::default()
    };
    // VoiceConfig fields - check default
    let _ = cfg;
    talk_a
        .start_voice(VoiceConfig {
            mode: freespeak_core::VoiceMode::Open,
            echo_cancellation: false,
            quality: freespeak_core::VoiceQuality::good(),
            ..VoiceConfig::default()
        })
        .ok();
    talk_b
        .start_voice(VoiceConfig {
            mode: freespeak_core::VoiceMode::Open,
            echo_cancellation: false,
            quality: freespeak_core::VoiceQuality::good(),
            ..VoiceConfig::default()
        })
        .ok();
    listen
        .start_voice(VoiceConfig {
            mode: freespeak_core::VoiceMode::Open,
            echo_cancellation: false,
            quality: freespeak_core::VoiceQuality::good(),
            ..VoiceConfig::default()
        })
        .ok();
    // Both talk for up to 15 seconds: voice keys reach the room a few round
    // trips after voice starts, longer on a busy machine. The listener must
    // hear B in that time and never A.
    let mut pa = 0.0;
    let mut pb = 0.0;
    let mut from_a = 0usize;
    let mut from_b = 0usize;
    let a_leaf = talk_a.snapshot().unwrap().leaf;
    let b_leaf = talk_b.snapshot().unwrap().leaf;
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        let _ = talk_a.inject_pcm(&sine(&mut pa));
        let _ = talk_b.inject_pcm(&sine(&mut pb));
        while let Some(df) = listen.try_recv_decoded() {
            if !df.concealed {
                let energy: i64 = df.pcm.iter().map(|s| *s as i64 * *s as i64).sum();
                if energy > 1_000_000 {
                    if df.sender == a_leaf {
                        from_a += 1;
                    }
                    if df.sender == b_leaf {
                        from_b += 1;
                    }
                }
            }
        }
        if from_b > 0 || Instant::now() >= end {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        from_a, 0,
        "listener in Stage heard talker A from General ({from_a} frames)"
    );
    assert!(
        from_b > 0,
        "listener in Stage heard no frames from same-node talker B"
    );

    talk_a.shutdown();
    talk_b.shutdown();
    listen.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
