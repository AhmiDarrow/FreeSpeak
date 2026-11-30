//! Host + two clients exchange synthetic PCM over UDP and TCP fallback,
//! with injected loss and jitter, then a removed member cannot decode.

use std::time::{Duration, Instant};

use freespeak_core::audio::AudioBackendKind;
use freespeak_core::client;
use freespeak_core::host::{self, HostConfig, Impair};
use freespeak_core::voice::{self, VoiceConfig, VoiceMode, VoiceQuality, VoiceTransport};
use freespeak_core::{DecodedFrame, NodeKind};

fn unique_root() -> std::path::PathBuf {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("freespeak-voice-{pid}-{nanos}"))
}

fn start_pair(
    root: &std::path::Path,
    impair: Impair,
    transport: VoiceTransport,
) -> (
    host::HostHandle,
    client::ClientHandle,
    client::ClientHandle,
    u32,
    u32,
) {
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair,
    })
    .expect("start host");
    let token = host
        .issue_invite(3600, 8)
        .expect("invite")
        .to_string_token();
    let alice_dir = root.join("alice");
    let bob_dir = root.join("bob");
    let ajoin = client::join(alice_dir.clone(), &token, Some("alice".into())).expect("alice join");
    let bjoin = client::join(bob_dir.clone(), &token, Some("bob".into())).expect("bob join");
    let (alice, ainfo) = client::chat(alice_dir).expect("alice chat");
    let (bob, binfo) = client::chat(bob_dir).expect("bob chat");
    assert!(ainfo.node.allows_voice());
    assert!(binfo.node.allows_voice());
    std::thread::sleep(Duration::from_millis(400));

    let cfg = VoiceConfig {
        backend: AudioBackendKind::Synthetic,
        transport,
        mode: VoiceMode::Open,
        input_device: None,
        output_device: None,
        noise_suppression: true,
        echo_cancellation: false,
        quality: VoiceQuality::good(),
    };
    alice.join_room(freespeak_core::rooms::GENERAL_VOICE_ROOM_ID).expect("join voice");
    alice.start_voice(cfg.clone()).expect("alice voice");
    bob.join_room(freespeak_core::rooms::GENERAL_VOICE_ROOM_ID).expect("join voice");
    bob.start_voice(cfg).expect("bob voice");
    // Each voice key reaches the others in the room as a group message once
    // both have announced, a few round trips. Until then nothing is heard,
    // as in the app. Wait until each hears the other, then start clean.
    wait_until_heard(&alice, &bob);
    wait_until_heard(&bob, &alice);
    // Give UDP bind packets a moment to associate at the host.
    std::thread::sleep(Duration::from_millis(150));
    (host, alice, bob, ajoin.leaf, bjoin.leaf)
}

/// Wait until `to` holds `from`'s voice key: the key reaches the others in
/// the room as a group message a few round trips after voice starts.
fn wait_until_heard(from: &client::ClientHandle, to: &client::ClientHandle) {
    let speaker = from.snapshot().expect("snapshot").leaf;
    let start = Instant::now();
    let mut ready = false;
    while !ready && start.elapsed() < Duration::from_secs(15) {
        ready = to.voice_key_senders().unwrap_or_default().contains(&speaker);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(ready, "voice keys never reached the other member");
}

fn sine_frames(n: usize) -> Vec<[i16; voice::FRAME_SAMPLES]> {
    let mut phase = 0.0f64;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(voice::sine_frame(&mut phase));
    }
    out
}

fn wait_decoded(
    client: &client::ClientHandle,
    want: usize,
    timeout: Duration,
) -> Vec<DecodedFrame> {
    let start = Instant::now();
    let mut got = Vec::new();
    while got.len() < want && start.elapsed() < timeout {
        if let Some(f) = client.try_recv_decoded() {
            got.push(f);
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    got
}

fn summarize(label: &str, sent: usize, frames: &[DecodedFrame]) -> (u64, usize, usize) {
    assert!(
        !frames.is_empty(),
        "{label}: received no decoded frames (sent {sent})"
    );
    let mut latencies: Vec<u64> = frames
        .iter()
        .map(|f| f.recv_ts_ms.saturating_sub(f.send_ts_ms))
        .collect();
    latencies.sort_unstable();
    let avg = latencies.iter().sum::<u64>() / latencies.len() as u64;
    let idx = (latencies.len() * 95) / 100;
    let p95 = latencies[idx.min(latencies.len() - 1)];
    let energy_ok = frames
        .iter()
        .filter(|f| {
            let e: i64 = f.pcm.iter().map(|s| *s as i64 * *s as i64).sum();
            e > 1_000_000
        })
        .count();
    println!(
        "voice {label}: sent={sent} recv={} loss_seen={} avg_latency_ms={avg} p95_latency_ms={p95} energy_ok={energy_ok}",
        frames.len(),
        sent.saturating_sub(frames.len()),
        );
    // The playout buffer follows the measured jitter from one frame up, so a
    // clean loopback plays in about 20–50 ms. Debug builds on a shared CI
    // runner can lose hundreds of milliseconds to scheduling, so their cap is
    // loose; release stays tight. tests/voice_latency.rs measures properly.
    let cap = if cfg!(debug_assertions) { 500 } else { 100 };
    assert!(
        avg < cap,
        "{label}: average latency {avg} ms is too high (cap {cap})"
    );
    (avg, frames.len(), energy_ok)
}

/// One measured exchange, tried a second time if the first misses its
/// timing bars. These bars are about real time: on a machine busy with other
/// work (a second CI job, a virtual machine) a run can lose frames to
/// scheduling alone. A real fault fails both tries.
fn exchange(transport: VoiceTransport, impair: Impair, label: &str, min_recv: usize) {
    let first = {
        let impair = impair.clone();
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| exchange_once(transport, impair, label, min_recv)))
    };
    if first.is_err() {
        eprintln!("voice {label}: missed its timing bars once; trying again");
        exchange_once(transport, impair, label, min_recv);
    }
}

fn exchange_once(transport: VoiceTransport, impair: Impair, label: &str, min_recv: usize) {
    let root = unique_root();
    let (host, alice, bob, _al, _bl) = start_pair(&root, impair, transport);
    let frames = sine_frames(25);
    for pcm in &frames {
        alice.send_voice_pcm(pcm).expect("alice send voice");
        std::thread::sleep(Duration::from_millis(20));
    }
    // The playout buffer starts at one frame and grows with jitter; wait generously.
    // Wait for as many frames as we sent; min_recv is the pass threshold
    // (lower under injected loss).
    let got = wait_decoded(&bob, frames.len(), Duration::from_secs(8));
    let (_avg, n, energy_ok) = summarize(label, frames.len(), &got);
    assert!(
        n >= min_recv,
        "{label}: expected at least {min_recv} frames, got {n}"
    );
    assert!(
        energy_ok >= min_recv.saturating_sub(2),
        "{label}: too few frames with sine energy ({energy_ok})"
    );
    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn two_clients_voice_udp_and_tcp_fallback_and_removal() {
    // Clean UDP path.
    exchange(VoiceTransport::Udp, Impair::default(), "udp-clean", 20);

    // UDP with 15% loss and up to 40 ms of forwarding jitter.
    exchange(
        VoiceTransport::Udp,
        Impair {
            drop_rate: 0.15,
            jitter_max_ms: 40,
            seed: 0xC0FFEE,
        },
        "udp-loss-jitter",
        12,
    );

    // TCP fallback, no impairment.
    exchange(VoiceTransport::Tcp, Impair::default(), "tcp-fallback", 20);

    // Removal: a member who has been kicked must not decrypt new voice.
    let root = unique_root();
    let (host, alice, bob, _al, bob_leaf) =
        start_pair(&root, Impair::default(), VoiceTransport::Udp);
    let mut phase = 0.0;
    let first = voice::sine_frame(&mut phase);
    let pre = alice.send_voice_pcm(&first).expect("pre-remove send");
    let got = wait_decoded(&bob, 1, Duration::from_secs(5));
    assert!(!got.is_empty(), "bob should decode voice before removal");
    let _ = pre;

    host.remove(bob_leaf).expect("remove bob");
    // Alice and remaining members rekey; give the commit time to land.
    std::thread::sleep(Duration::from_millis(500));

    let after = voice::sine_frame(&mut phase);
    let secret = alice
        .send_voice_pcm(&after)
        .expect("alice post-remove voice");
    std::thread::sleep(Duration::from_millis(300));
    let bob_open = bob.try_decrypt_voice(&secret);
    assert!(
        bob_open.is_err(),
        "removed member decrypted a new voice frame: {bob_open:?}"
    );

    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_member_who_leaves_the_room_cannot_open_what_is_said_after() {
    use freespeak_core::rooms::{RoomKind, RoomOp};
    use freespeak_core::space::SpaceEvent;
    let root = unique_root();
    let (host, alice, bob, _al, _bl) = start_pair(&root, Impair::default(), VoiceTransport::Tcp);
    let token = host.issue_invite(3600, 2).unwrap().to_string_token();
    let carol_dir = root.join("carol");
    client::join(carol_dir.clone(), &token, Some("carol".into())).expect("carol join");
    let (carol, _) = client::chat(carol_dir).expect("carol chat");
    std::thread::sleep(Duration::from_millis(300));
    carol.join_room(freespeak_core::rooms::GENERAL_VOICE_ROOM_ID).expect("carol joins voice");
    carol
        .start_voice(VoiceConfig {
            backend: AudioBackendKind::Synthetic,
            transport: VoiceTransport::Tcp,
            mode: VoiceMode::Open,
            input_device: None,
            output_device: None,
            noise_suppression: false,
            echo_cancellation: false,
            quality: VoiceQuality::good(),
        })
        .expect("carol voice");
    // Carol sits in the same room as Alice: she holds Alice's key.
    wait_until_heard(&alice, &carol);
    let mut phase = 0.0;
    let before = alice.send_voice_pcm(&voice::sine_frame(&mut phase)).expect("send");
    assert!(carol.try_decrypt_voice(&before).is_ok(), "carol cannot open voice in her own node");

    // Carol moves to another voice room.
    host.apply_room_op(RoomOp::Create { name: "Side".into(), kind: RoomKind::Voice, max_users: 0 }).expect("room");
    let start = Instant::now();
    let mut side = None;
    while side.is_none() && start.elapsed() < Duration::from_secs(8) {
        while let Some(ev) = carol.try_recv_space() {
            if let SpaceEvent::Rooms(s) = ev {
                side = s.rooms.iter().find(|r| r.name == "Side").map(|r| r.id).or(side);
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let side = side.expect("the Side node");
    carol.join_room(side).expect("carol moves");
    // Alice changes key as soon as she learns Carol left; wait for that.
    let carol_leaf = carol.snapshot().unwrap().leaf;
    let start = Instant::now();
    let mut moved = false;
    while !moved && start.elapsed() < Duration::from_secs(10) {
        while let Some(ev) = alice.try_recv_space() {
            if let SpaceEvent::Rooms(s) = ev {
                moved = s.occupancy.iter().any(|(l, r)| *l == carol_leaf && *r == side);
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(moved, "alice never learned that carol moved");
    std::thread::sleep(Duration::from_millis(300));

    // Alice has made a new key for those left. Carol cannot open it, even
    // with Alice's frame handed straight to her; Bob still hears Alice.
    while bob.try_recv_decoded().is_some() {}
    let after = alice.send_voice_pcm(&voice::sine_frame(&mut phase)).expect("send");
    let opened = carol.try_decrypt_voice(&after);
    assert!(opened.is_err(), "a member in another node opened the voice: {opened:?}");
    // Alice keeps talking; Bob hears her within a few seconds.
    let start = Instant::now();
    let mut heard = false;
    while !heard && start.elapsed() < Duration::from_secs(8) {
        let _ = alice.send_voice_pcm(&voice::sine_frame(&mut phase));
        std::thread::sleep(Duration::from_millis(20));
        heard = bob.try_recv_decoded().is_some();
    }
    assert!(heard, "bob no longer hears alice");

    carol.shutdown();
    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_call_in_the_default_voice_room_resumes_after_the_same_hub_restarts() {
    call_resumes_after_restart(false);
}

#[test]
fn a_call_in_a_separate_voice_room_resumes_in_the_same_room_after_restart() {
    call_resumes_after_restart(true);
}

fn call_resumes_after_restart(separate_room: bool) {
    use freespeak_core::rooms::{RoomKind, RoomOp};
    use freespeak_core::{ConnectionStatus, SpaceEvent};

    let root = unique_root();
    let (host, alice, bob, alice_id, bob_id) = start_pair(&root, Impair::default(), VoiceTransport::Tcp);
    let addr = host.local_addr;
    let room = if separate_room {
        host.apply_room_op(RoomOp::Create { name: "Side".into(), kind: RoomKind::Voice, max_users: 0 }).unwrap();
        let room = host.room_snapshot().unwrap().rooms.iter().find(|room| room.name == "Side").unwrap().id;
        alice.join_room(room).unwrap();
        bob.join_room(room).unwrap();
        room
    } else {
        host.room_snapshot().unwrap().voice_room_of(alice_id).unwrap()
    };
    let wait_for_seats = |host: &host::HostHandle| {
        let until = Instant::now() + Duration::from_secs(8);
        while Instant::now() < until {
            let state = host.room_snapshot().unwrap();
            if state.voice_room_of(alice_id) == Some(room) && state.voice_room_of(bob_id) == Some(room) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("clients were not in the original room {room}");
    };
    wait_for_seats(&host);
    wait_until_heard(&alice, &bob);
    wait_until_heard(&bob, &alice);
    let send = || {
        for pcm in sine_frames(10) {
            alice.send_voice_pcm(&pcm).expect("send synthetic voice");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    send();
    assert!(!wait_decoded(&bob, 1, Duration::from_secs(4)).is_empty(), "voice before the outage");

    let wait_for_connection = |client: &client::ClientHandle, connected| {
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            while let Some(event) = client.try_recv_space() {
                if matches!((event, connected),
                    (SpaceEvent::Connection(ConnectionStatus::Reconnecting { .. }), false)
                    | (SpaceEvent::Connection(ConnectionStatus::Reconnected), true)) {
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("missing connection event: connected = {connected}");
    };

    host.shutdown();
    wait_for_connection(&alice, false);
    wait_for_connection(&bob, false);
    alice.set_mute(true).expect("mute while the hub is unavailable");
    std::thread::sleep(Duration::from_millis(250));
    while bob.try_recv_decoded().is_some() {}
    assert!(wait_decoded(&bob, 1, Duration::from_millis(150)).is_empty(), "voice stops during the outage");

    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: addr.to_string(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Impair::default(),
    }).expect("restart the same hub");
    wait_for_connection(&alice, true);
    wait_for_connection(&bob, true);
    wait_for_seats(&host);
    wait_until_heard(&alice, &bob);
    wait_until_heard(&bob, &alice);
    let inject = || {
        for pcm in sine_frames(10) {
            alice.inject_pcm(&pcm).expect("inject synthetic microphone samples");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let audible = || wait_decoded(&bob, 20, Duration::from_millis(800)).into_iter().any(|frame| !frame.concealed);
    inject();
    assert!(!audible(), "mute chosen during the outage still applies after reconnect");
    alice.set_mute(false).expect("unmute");
    inject();
    assert!(audible(), "voice after the hub restarts and Alice unmutes");

    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
