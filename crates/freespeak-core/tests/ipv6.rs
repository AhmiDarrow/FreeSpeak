//! A host is reached over IPv6, and an invite route that leads nowhere does
//! not hold up the one that works: members try routes side by side.

use std::time::{Duration, Instant};

use freespeak_core::audio::AudioBackendKind;
use freespeak_core::host::{self, HostConfig};
use freespeak_core::voice::{self, VoiceConfig, VoiceMode, VoiceQuality, VoiceTransport};
use freespeak_core::{client, NodeKind};

fn tmp() -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("freespeak-ipv6-{}-{nanos}", std::process::id()))
}

#[test]
fn members_join_chat_and_talk_over_ipv6_past_a_dead_route() {
    if std::net::UdpSocket::bind("[::1]:0").is_err() {
        eprintln!("no IPv6 on this machine; skipped");
        return;
    }
    let root = tmp();
    // A port free on both loopbacks. Bound to 127.0.0.1, the host also
    // listens on [::1] at the same port.
    let port = loop {
        let p = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        if std::net::TcpListener::bind(("::1", p)).is_ok() {
            break p;
        }
    };

    // The first route goes to an address nobody answers (a connect there
    // just waits); the second is the host over IPv6 only.
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: format!("127.0.0.1:{port}"),
        advertise: Some(format!("10.255.255.1:{port},[::1]:{port}")),
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("host");
    let token = host.issue_invite(3600, 4).unwrap().to_string_token();

    let started = Instant::now();
    client::join(root.join("alice"), &token, Some("alice".into())).expect("alice joins over IPv6");
    let joined_in = started.elapsed();
    assert!(joined_in < Duration::from_secs(4), "the dead route held up the join: {joined_in:?}");
    client::join(root.join("bob"), &token, Some("bob".into())).expect("bob joins over IPv6");
    let (alice, _) = client::chat(root.join("alice")).expect("alice comes back");
    let (bob, _) = client::chat(root.join("bob")).expect("bob comes back");
    std::thread::sleep(Duration::from_millis(400));

    let mut heard = false;
    let start = Instant::now();
    while !heard && start.elapsed() < Duration::from_secs(10) {
        alice.send_chat("over six").unwrap();
        let until = Instant::now() + Duration::from_millis(500);
        while !heard && Instant::now() < until {
            match bob.try_recv() {
                Some(m) => heard = m.text == "over six",
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }
    assert!(heard, "chat did not cross IPv6");

    // Voice over UDP on IPv6: the host has a UDP socket there too.
    let cfg = VoiceConfig {
        backend: AudioBackendKind::Synthetic,
        transport: VoiceTransport::Udp,
        mode: VoiceMode::Open,
        input_device: None,
        output_device: None,
        noise_suppression: false,
        echo_cancellation: false,
        quality: VoiceQuality::good(),
    };
    alice.join_room(freespeak_core::rooms::GENERAL_VOICE_ROOM_ID).expect("join voice");
    alice.start_voice(cfg.clone()).expect("alice voice");
    bob.join_room(freespeak_core::rooms::GENERAL_VOICE_ROOM_ID).expect("join voice");
    bob.start_voice(cfg).expect("bob voice");
    let mut phase = 0.0f64;
    let start = Instant::now();
    let mut voiced = false;
    while !voiced && start.elapsed() < Duration::from_secs(15) {
        let _ = alice.send_voice_pcm(&voice::sine_frame(&mut phase));
        std::thread::sleep(Duration::from_millis(20));
        voiced = bob.try_recv_decoded().is_some();
    }
    assert!(voiced, "voice did not cross IPv6");

    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
