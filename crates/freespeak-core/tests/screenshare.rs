//! Screen share through a live host: who receives it, who does not, and what
//! the host refuses to relay.
//!
//! Temp dirs stay under the system temp directory.

use std::time::{Duration, Instant};

use freespeak_core::audio::AudioBackendKind;
use freespeak_core::client::{self, ClientHandle};
use freespeak_core::host::{self, HostConfig, HostHandle};
use freespeak_core::screen::{Codec, ScreenFrame, ScreenOp, StreamInfo, Target, FLAG_AUDIO, FLAG_KEYFRAME, PART_BYTES};
use freespeak_core::voice::{VoiceMode, VoiceQuality};
use freespeak_core::{SpaceEvent, VoiceConfig, VoiceTransport, GENERAL_VOICE_ROOM_ID};

fn start_host() -> (HostHandle, std::path::PathBuf) {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("freespeak-screen-{}-{nanos}", std::process::id()));
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: freespeak_core::NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("start host");
    (host, root)
}

fn join(host: &HostHandle, root: &std::path::Path, name: &str) -> (ClientHandle, u32) {
    let token = host.issue_invite(3600, 8).expect("invite").to_string_token();
    let dir = root.join(name);
    client::join(dir.clone(), &token, Some(name.into())).expect("join");
    let (c, info) = client::chat(dir).expect("chat");
    (c, info.leaf)
}

fn voice_cfg() -> VoiceConfig {
    VoiceConfig {
        backend: AudioBackendKind::Synthetic,
        transport: VoiceTransport::Tcp,
        mode: VoiceMode::Open,
        input_device: None,
        output_device: None,
        noise_suppression: true,
        echo_cancellation: false,
        quality: VoiceQuality::good(),
    }
}

fn picture(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(13).wrapping_add(seed)).collect()
}

fn wait_frame(c: &ClientHandle, ms: u64) -> Option<ScreenFrame> {
    let until = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < until {
        if let Some(f) = c.try_recv_screen() {
            return Some(f);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

/// Wait until `c` has been told that `sharer` started `stream`.
fn wait_start(c: &ClientHandle, sharer: u32, stream: [u8; 8]) -> bool {
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        match c.try_recv_space() {
            Some(SpaceEvent::Screen { leaf, op: ScreenOp::Start(i) }) if leaf == sharer && i.stream_id == stream => return true,
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    false
}

#[test]
fn a_share_reaches_the_room_or_one_person_and_nobody_else() {
    let (host, root) = start_host();
    let (alice, alice_leaf) = join(&host, &root, "alice");
    let (bob, bob_leaf) = join(&host, &root, "bob");
    let (carol, _carol_leaf) = join(&host, &root, "carol");
    std::thread::sleep(Duration::from_millis(500));

    // Everyone is in voice; Carol moves to another room.
    host.start_voice(voice_cfg()).expect("host voice");
    for c in [&alice, &bob, &carol] {
        c.start_voice(voice_cfg()).expect("voice");
    }
    host.join_room(GENERAL_VOICE_ROOM_ID).expect("host node");
    alice.join_room(GENERAL_VOICE_ROOM_ID).expect("alice node");
    bob.join_room(GENERAL_VOICE_ROOM_ID).expect("bob node");
    host.apply_room_op(freespeak_core::RoomOp::Create {
        name: "Stage".into(),
        kind: freespeak_core::RoomKind::Voice,
        max_users: 0,
    })
    .expect("stage");
    let stage = {
        let until = Instant::now() + Duration::from_secs(8);
        let mut found = None;
        while found.is_none() && Instant::now() < until {
            match carol.try_recv_space() {
                Some(SpaceEvent::Rooms(s)) => {
                    found = s
                        .rooms
                        .iter()
                        .find(|r| r.name == "Stage" && r.kind == freespeak_core::RoomKind::Voice)
                        .map(|r| r.id);
                }
                Some(_) => {}
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        found.expect("the new voice node reaches members")
    };
    carol.join_room(stage).expect("carol node");
    std::thread::sleep(Duration::from_millis(400));

    // --- A share to the room.
    let room_stream = [1u8; 8];
    let info = StreamInfo { stream_id: room_stream, target: Target::Room, codec: Codec::H264, width: 1920, height: 1080, fps: 60, sound: false };
    alice.send_screen_op(ScreenOp::Start(info)).expect("start");
    assert!(wait_start(&bob, alice_leaf, room_stream), "bob was not told about the share");
    assert!(wait_start(&carol, alice_leaf, room_stream), "carol was not told about the share");

    let big = picture(PART_BYTES * 2 + 777, 3);
    alice.send_screen_frame(room_stream, 1, FLAG_KEYFRAME, big.clone()).expect("frame");
    let got = wait_frame(&bob, 5000).expect("bob, in the same node, receives the frame");
    assert_eq!((got.sender, got.frame_no, got.keyframe), (alice_leaf, 1, true));
    assert_eq!(got.data, big);
    assert!(host.try_recv_screen().is_some() || {
        std::thread::sleep(Duration::from_millis(300));
        host.try_recv_screen().is_some()
    }, "the person at the host, in the same node, sees it too");
    assert!(wait_frame(&carol, 700).is_none(), "carol, in another node, must receive nothing");
    assert!(wait_frame(&alice, 300).is_none(), "the sharer does not receive their own share");

    // A frame for a stream that was never announced is not sent at all.
    assert!(alice.send_screen_frame([9u8; 8], 1, FLAG_KEYFRAME, picture(100, 1)).is_err());
    alice.send_screen_op(ScreenOp::Stop { stream_id: room_stream }).expect("stop");
    std::thread::sleep(Duration::from_millis(300));
    assert!(alice.send_screen_frame(room_stream, 2, 0, picture(100, 1)).is_err(), "a stopped share sends nothing");

    // --- A share to one person, across rooms.
    let one_stream = [2u8; 8];
    let info = StreamInfo { stream_id: one_stream, target: Target::Member(bob_leaf), ..info };
    carol.send_screen_op(ScreenOp::Start(info)).expect("start");
    let carol_leaf = _carol_leaf;
    assert!(wait_start(&bob, carol_leaf, one_stream));
    assert!(wait_start(&alice, carol_leaf, one_stream));
    let small = picture(4000, 8);
    carol.send_screen_frame(one_stream, 1, FLAG_KEYFRAME, small.clone()).expect("frame");
    let got = wait_frame(&bob, 5000).expect("the one person it is for receives it");
    assert_eq!((got.sender, got.data), (carol_leaf, small));
    assert!(wait_frame(&alice, 700).is_none(), "nobody else receives a share made for one person");
    while host.try_recv_screen().is_some() {}
    carol.send_screen_frame(one_stream, 2, 0, picture(4000, 9)).expect("frame");
    std::thread::sleep(Duration::from_millis(400));
    assert!(host.try_recv_screen().is_none(), "the person at the host is not a viewer of it either");

    drop((alice, bob, carol, host));
    let _ = std::fs::remove_dir_all(root);
}

/// Frames from `sharer` until one with `want` arrives, opened (only a holder of the share's
/// key gets the frame at all: the client drops what it cannot open).
fn wait_frame_from(c: &ClientHandle, sharer: u32, want: &[u8], ms: u64) -> bool {
    let until = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < until {
        match c.try_recv_screen() {
            Some(f) if f.sender == sharer && f.data == want => return true,
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    false
}

#[test]
fn someone_who_comes_in_after_a_share_started_is_told_about_it_and_can_open_it() {
    let (host, root) = start_host();
    let (alice, alice_leaf) = join(&host, &root, "alice");
    let (bob, _bob_leaf) = join(&host, &root, "bob");
    std::thread::sleep(Duration::from_millis(500));
    host.start_voice(voice_cfg()).expect("host voice");
    for c in [&alice, &bob] {
        c.start_voice(voice_cfg()).expect("voice");
        c.join_room(GENERAL_VOICE_ROOM_ID).expect("room");
    }
    std::thread::sleep(Duration::from_millis(400));

    // Alice shares to the room before anyone else arrives.
    let stream = [7u8; 8];
    let info = StreamInfo { stream_id: stream, target: Target::Room, codec: Codec::H264, width: 1280, height: 720, fps: 30, sound: false };
    alice.send_screen_op(ScreenOp::Start(info)).expect("start");
    assert!(wait_start(&bob, alice_leaf, stream));

    // Dave joins the space after the share started, then the room.
    let (dave, _dave_leaf) = join(&host, &root, "dave");
    std::thread::sleep(Duration::from_millis(300));
    dave.start_voice(voice_cfg()).expect("dave voice");
    dave.join_room(GENERAL_VOICE_ROOM_ID).expect("dave node");
    assert!(wait_start(&dave, alice_leaf, stream), "the share is announced again for someone who came later");

    // Its key reaches Dave like everyone else: a picture sent now opens for him. The sharer
    // sends stand-alone pictures as viewers ask; here one every half second until he has one.
    let until = Instant::now() + Duration::from_secs(15);
    let mut n = 1u32;
    let mut seen = false;
    while !seen && Instant::now() < until {
        let pic = picture(5000, n as u8);
        alice.send_screen_frame(stream, n, FLAG_KEYFRAME, pic.clone()).expect("frame");
        seen = wait_frame_from(&dave, alice_leaf, &pic, 500);
        n += 1;
    }
    assert!(seen, "the late joiner opens the share's pictures");

    // Bob, who was there from the start, still opens them (the key was not needlessly replaced
    // for him, or he got the new one).
    let pic = picture(3000, 200);
    alice.send_screen_frame(stream, n, FLAG_KEYFRAME, pic.clone()).expect("frame");
    assert!(wait_frame_from(&bob, alice_leaf, &pic, 5000), "an earlier viewer keeps watching");

    // Dave moves to another voice room: the share's key is replaced, and a picture after that
    // is not his.
    host.apply_room_op(freespeak_core::RoomOp::Create { name: "Side".into(), kind: freespeak_core::RoomKind::Voice, max_users: 0 })
        .expect("side node");
    let side = {
        let until = Instant::now() + Duration::from_secs(8);
        let mut found = None;
        while found.is_none() && Instant::now() < until {
            match dave.try_recv_space() {
                Some(SpaceEvent::Rooms(s)) => {
                    found = s.rooms.iter().find(|r| r.name == "Side" && r.kind == freespeak_core::RoomKind::Voice).map(|r| r.id);
                }
                Some(_) => {}
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        found.expect("the new voice node reaches dave")
    };
    dave.join_room(side).expect("dave moves");
    std::thread::sleep(Duration::from_millis(1500));
    while dave.try_recv_screen().is_some() {}
    let pic = picture(3000, 201);
    alice.send_screen_frame(stream, n + 1, FLAG_KEYFRAME, pic.clone()).expect("frame");
    assert!(!wait_frame_from(&dave, alice_leaf, &pic, 1500), "someone who left the node no longer receives it");
    assert!(wait_frame_from(&bob, alice_leaf, &pic, 5000), "those who stay keep watching after the key changes");

    drop((alice, bob, dave, host));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_share_whose_sharer_went_without_a_stop_is_ended_at_its_viewers() {
    let (host, root) = start_host();
    let (alice, alice_leaf) = join(&host, &root, "alice");
    let (bob, _bob_leaf) = join(&host, &root, "bob");
    std::thread::sleep(Duration::from_millis(500));
    for c in [&alice, &bob] {
        c.start_voice(voice_cfg()).expect("voice");
        c.join_room(GENERAL_VOICE_ROOM_ID).expect("room");
    }
    std::thread::sleep(Duration::from_millis(400));
    let stream = [5u8; 8];
    let info = StreamInfo { stream_id: stream, target: Target::Room, codec: Codec::H264, width: 1280, height: 720, fps: 30, sound: false };
    alice.send_screen_op(ScreenOp::Start(info)).expect("start");
    assert!(wait_start(&bob, alice_leaf, stream));

    // Alice's session ends with no stop, as in a crash: Bob's place for her share must not stay taken.
    drop(alice);
    let until = Instant::now() + Duration::from_secs(15);
    let mut ended = false;
    while !ended && Instant::now() < until {
        match bob.try_recv_space() {
            Some(SpaceEvent::Screen { leaf, op: ScreenOp::Stop { stream_id } }) => ended = leaf == alice_leaf && stream_id == stream,
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    assert!(ended, "the share stayed open at its viewer after its sharer went");

    drop((bob, host));
    let _ = std::fs::remove_dir_all(root);
}

/// Loudness of what a voice engine played: mean square of the samples.
fn energy(pcm: &[i16]) -> f64 {
    if pcm.is_empty() {
        return 0.0;
    }
    pcm.iter().map(|s| (*s as f64) * (*s as f64)).sum::<f64>() / pcm.len() as f64
}

/// `n` packets of a 440 Hz tone, as a share's sound encoder makes them.
fn tone_packets(n: usize) -> Vec<Vec<u8>> {
    let mut enc = freespeak_opus::Encoder::music(96_000).expect("encoder");
    let mut phase = 0.0f64;
    (0..n)
        .map(|_| {
            let mut pcm = [0i16; 960];
            for s in pcm.iter_mut() {
                *s = (phase.sin() * 9000.0) as i16;
                phase += 2.0 * std::f64::consts::PI * 440.0 / 48_000.0;
            }
            enc.encode(&pcm).expect("encode")
        })
        .collect()
}

/// Send sound packets at the pace they are made, numbered from `from`.
fn send_sound(c: &ClientHandle, stream: [u8; 8], from: u32, packets: &[Vec<u8>]) {
    for (i, p) in packets.iter().enumerate() {
        c.send_screen_frame(stream, from + i as u32, FLAG_AUDIO, p.clone()).expect("sound packet");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_shares_sound_is_heard_by_its_viewers_only_and_follows_their_volume() {
    let (host, root) = start_host();
    let (alice, alice_leaf) = join(&host, &root, "alice");
    let (bob, bob_leaf) = join(&host, &root, "bob");
    let (carol, _) = join(&host, &root, "carol");
    std::thread::sleep(Duration::from_millis(500));
    // Everyone runs a voice engine (silent, no device) in the same voice room.
    for c in [&alice, &bob, &carol] {
        c.start_voice(voice_cfg()).expect("voice");
        c.join_room(GENERAL_VOICE_ROOM_ID).expect("join voice");
    }
    for c in [&alice, &bob, &carol] {
        c.join_room(GENERAL_VOICE_ROOM_ID).expect("room");
    }
    std::thread::sleep(Duration::from_millis(400));
    let tone = tone_packets(80);

    // A share announced without sound cannot send any.
    let quiet = [5u8; 8];
    let info = StreamInfo { stream_id: quiet, target: Target::Room, codec: Codec::H264, width: 1280, height: 720, fps: 30, sound: false };
    alice.send_screen_op(ScreenOp::Start(info)).expect("start");
    assert!(wait_start(&bob, alice_leaf, quiet));
    assert!(alice.send_screen_frame(quiet, 0, FLAG_AUDIO, tone[0].clone()).is_err(), "no sound on a share without it");
    alice.send_screen_op(ScreenOp::Stop { stream_id: quiet }).expect("stop");

    // A share with sound, for Bob only: Carol, in the same room, holds no key for it.
    let loud = [6u8; 8];
    alice
        .send_screen_op(ScreenOp::Start(StreamInfo { stream_id: loud, sound: true, target: Target::Member(bob_leaf), ..info }))
        .expect("start");
    let until = Instant::now() + Duration::from_secs(5);
    let mut told = None;
    while told.is_none() && Instant::now() < until {
        match bob.try_recv_space() {
            Some(SpaceEvent::Screen { op: ScreenOp::Start(i), .. }) if i.stream_id == loud => told = Some(i),
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    assert!(told.expect("bob is told about the share").sound, "the start says the share carries sound");
    std::thread::sleep(Duration::from_millis(300));
    let _ = bob.drain_pcm();
    let _ = carol.drain_pcm();

    // The picture and the sound travel side by side, each on its own counter.
    alice.send_screen_frame(loud, 0, FLAG_KEYFRAME, picture(3000, 1)).expect("frame");
    send_sound(&alice, loud, 0, &tone[..40]);
    let got = wait_frame(&bob, 3000).expect("the picture still arrives");
    assert_eq!((got.stream_id, got.frame_no, got.data.len()), (loud, 0, 3000));
    std::thread::sleep(Duration::from_millis(300));
    let heard = energy(&bob.drain_pcm().expect("drain"));
    let overheard = energy(&carol.drain_pcm().expect("drain"));
    eprintln!("sound energy: viewer {heard:.0}, not a viewer {overheard:.0}");
    assert!(heard > 1_000_000.0, "bob hears the share's sound ({heard})");
    assert!(overheard < 1.0, "carol, who is not a viewer, hears nothing ({overheard})");

    // Bob mutes the share's sound: the next packets are not heard.
    bob.set_share_volume(alice_leaf, 0.0).expect("mute");
    send_sound(&alice, loud, 40, &tone[40..]);
    std::thread::sleep(Duration::from_millis(300));
    let muted = energy(&bob.drain_pcm().expect("drain"));
    assert!(muted < heard / 1000.0, "muted sound is silent ({muted})");
    // Numbers already used are refused by the viewer, not played twice; a stopped share sends nothing.
    alice.send_screen_op(ScreenOp::Stop { stream_id: loud }).expect("stop");
    std::thread::sleep(Duration::from_millis(300));
    assert!(alice.send_screen_frame(loud, 80, FLAG_AUDIO, tone[0].clone()).is_err());

    drop((alice, bob, carol, host));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn announcing_a_share_again_does_not_refill_its_bandwidth_cap() {
    let (host, root) = start_host();
    let (alice, alice_leaf) = join(&host, &root, "alice");
    let (bob, _bob_leaf) = join(&host, &root, "bob");
    let mut s = freespeak_core::HostSettings::load(&root.join("host").join("host-settings.txt")).unwrap_or_default();
    // The lowest cap: about 31 KB a second, with two seconds of burst.
    s.screen_max_kbps = 250;
    host.apply_host_settings(s).expect("settings");
    std::thread::sleep(Duration::from_millis(500));
    host.start_voice(voice_cfg()).expect("host voice");
    for c in [&alice, &bob] {
        c.start_voice(voice_cfg()).expect("voice");
        c.join_room(GENERAL_VOICE_ROOM_ID).expect("room");
    }
    std::thread::sleep(Duration::from_millis(400));
    let stream = [5u8; 8];
    let info = StreamInfo { stream_id: stream, target: Target::Room, codec: Codec::H264, width: 1280, height: 720, fps: 30, sound: false };
    alice.send_screen_op(ScreenOp::Start(info)).expect("start");
    assert!(wait_start(&bob, alice_leaf, stream));
    // Small pictures until Bob holds the share's key.
    let until = Instant::now() + Duration::from_secs(15);
    let mut n = 1u32;
    let mut seen = false;
    while !seen && Instant::now() < until {
        let pic = picture(1000, n as u8);
        alice.send_screen_frame(stream, n, FLAG_KEYFRAME, pic.clone()).expect("frame");
        seen = wait_frame_from(&bob, alice_leaf, &pic, 500);
        n += 1;
    }
    assert!(seen, "bob never opened the share");
    // A full budget, then most of it spent on one picture.
    std::thread::sleep(Duration::from_millis(2500));
    let first = picture(50_000, 1);
    alice.send_screen_frame(stream, n, FLAG_KEYFRAME, first.clone()).expect("frame");
    assert!(wait_frame_from(&bob, alice_leaf, &first, 3000), "a picture within the cap was dropped");
    // The same share announced again, and another large picture at once.
    alice.send_screen_op(ScreenOp::Start(info)).expect("start again");
    let second = picture(50_000, 2);
    alice.send_screen_frame(stream, n + 1, FLAG_KEYFRAME, second.clone()).expect("frame");
    assert!(!wait_frame_from(&bob, alice_leaf, &second, 1500), "announcing the share again gave it a fresh budget");
    drop((alice, bob, host));
    let _ = std::fs::remove_dir_all(root);
}
