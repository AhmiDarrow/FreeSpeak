//! Voice latency benchmark: two members talk over a real host for ten
//! seconds per network profile, and the listener reports how late each
//! frame was played and how many had to be concealed.
//!
//! Run it with `FREESPEAK_VOICE_BENCH=1 cargo test --release -p
//! freespeak-core --test voice_latency -- --nocapture`. Without the
//! variable it is skipped, so normal test runs stay quick.
//!
//! Latency here is send stamp to playout (encode, network, jitter buffer,
//! decode). The sound card's own buffers come on top, on both ends.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use freespeak_core::audio::AudioBackendKind;
use freespeak_core::client;
use freespeak_core::host::{self, HostConfig, Impair};
use freespeak_core::voice::{self, DecodedFrame, VoiceConfig, VoiceMode, VoiceQuality, VoiceTransport};
use freespeak_core::NodeKind;

const SECONDS: usize = 10;

struct Profile {
    label: &'static str,
    transport: VoiceTransport,
    impair: Impair,
    /// Talk in bursts with pauses between, as people do, instead of a
    /// steady tone. Pauses are where the playout delay may come back down.
    speech: bool,
}

#[test]
fn voice_latency_benchmark() {
    if std::env::var("FREESPEAK_VOICE_BENCH").is_err() {
        eprintln!("skipping: set FREESPEAK_VOICE_BENCH=1 to run the voice latency benchmark");
        return;
    }
    let profiles = [
        Profile { label: "clean-udp", transport: VoiceTransport::Udp, impair: Impair::default(), speech: false },
        Profile { label: "clean-udp-speech", transport: VoiceTransport::Udp, impair: Impair::default(), speech: true },
        Profile { label: "jitter-10ms-speech", transport: VoiceTransport::Udp, impair: Impair { jitter_max_ms: 10, ..Impair::default() }, speech: true },
        Profile { label: "jitter-10ms", transport: VoiceTransport::Udp, impair: Impair { jitter_max_ms: 10, ..Impair::default() }, speech: false },
        Profile { label: "jitter-40ms", transport: VoiceTransport::Udp, impair: Impair { jitter_max_ms: 40, ..Impair::default() }, speech: false },
        Profile { label: "jitter-40ms-speech", transport: VoiceTransport::Udp, impair: Impair { jitter_max_ms: 40, ..Impair::default() }, speech: true },
        Profile { label: "loss-5pct", transport: VoiceTransport::Udp, impair: Impair { drop_rate: 0.05, ..Impair::default() }, speech: false },
        Profile { label: "loss-15pct+jitter-40ms", transport: VoiceTransport::Udp, impair: Impair { drop_rate: 0.15, jitter_max_ms: 40, ..Impair::default() }, speech: false },
        Profile { label: "clean-tcp", transport: VoiceTransport::Tcp, impair: Impair::default(), speech: false },
        Profile { label: "clean-tcp-speech", transport: VoiceTransport::Tcp, impair: Impair::default(), speech: true },
    ];
    println!("| profile | frames | avg ms | p50 ms | p95 ms | last 2 s avg ms | concealed | missing |");
    println!("| --- | --- | --- | --- | --- | --- | --- | --- |");
    let only = std::env::var("FREESPEAK_VOICE_BENCH_ONLY").ok();
    for p in profiles {
        if only.as_deref().is_some_and(|o| o != p.label) {
            continue;
        }
        let r = run(&p);
        println!(
            "| {} | {} | {} | {} | {} | {} | {} | {} |",
            p.label, r.frames, r.avg, r.p50, r.p95, r.tail_avg, r.concealed, r.missing
        );
    }
}

struct Report {
    frames: usize,
    avg: u64,
    p50: u64,
    p95: u64,
    /// Average over the last two seconds: where the delay settled.
    tail_avg: u64,
    concealed: usize,
    missing: usize,
}

fn run(p: &Profile) -> Report {
    let root = unique_root(p.label);
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: p.impair.clone(),
    })
    .expect("host");
    let token = host.issue_invite(3600, 8).expect("invite").to_string_token();
    client::join(root.join("alice"), &token, Some("alice".into())).expect("alice join");
    client::join(root.join("bob"), &token, Some("bob".into())).expect("bob join");
    let (alice, _) = client::chat(root.join("alice")).expect("alice");
    let (bob, _) = client::chat(root.join("bob")).expect("bob");
    std::thread::sleep(Duration::from_millis(400));
    let cfg = VoiceConfig {
        backend: AudioBackendKind::Synthetic,
        transport: p.transport,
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
    let alice_leaf = alice.snapshot().expect("snapshot").leaf;
    let start = Instant::now();
    while !bob.voice_key_senders().unwrap_or_default().contains(&alice_leaf) {
        assert!(start.elapsed() < Duration::from_secs(15), "voice key never arrived");
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(300));
    while bob.try_recv_decoded().is_some() {}

    // Talk on a steady 20 ms clock (a deadline, not a sleep after each send,
    // so the sender itself does not drift late).
    let n = SECONDS * 50;
    let mut phase = 0.0f64;
    let mut got: Vec<DecodedFrame> = Vec::with_capacity(n);
    let t0 = Instant::now();
    for i in 0..n {
        let due = t0 + Duration::from_millis(20 * i as u64);
        while Instant::now() < due {
            while let Some(f) = bob.try_recv_decoded() {
                got.push(f);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        // Speech profile: 1.2 s of talk, then 0.4 s of pause (no packets,
        // as with voice activation).
        if p.speech && (i % 80) >= 60 {
            continue;
        }
        alice.send_voice_pcm(&voice::sine_frame(&mut phase)).expect("send");
    }
    let tail = Instant::now();
    while tail.elapsed() < Duration::from_millis(1500) {
        while let Some(f) = bob.try_recv_decoded() {
            got.push(f);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(&root);

    let sent = if p.speech { (0..n).filter(|i| (i % 80) < 60).count() } else { n };
    let heard: Vec<&DecodedFrame> = got.iter().filter(|f| !f.concealed).collect();
    let tail: Vec<u64> = heard.iter().rev().take(100).map(|f| f.recv_ts_ms.saturating_sub(f.send_ts_ms)).collect();
    let mut lat: Vec<u64> = heard.iter().map(|f| f.recv_ts_ms.saturating_sub(f.send_ts_ms)).collect();
    lat.sort_unstable();
    let pick = |q: usize| lat.get((lat.len() * q / 100).min(lat.len().saturating_sub(1))).copied().unwrap_or(0);
    Report {
        frames: got.len(),
        avg: if lat.is_empty() { 0 } else { lat.iter().sum::<u64>() / lat.len() as u64 },
        p50: pick(50),
        p95: pick(95),
        tail_avg: if tail.is_empty() { 0 } else { tail.iter().sum::<u64>() / tail.len() as u64 },
        concealed: got.iter().filter(|f| f.concealed).count(),
        missing: sent.saturating_sub(heard.len()),
    }
}

fn unique_root(label: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("freespeak-vlat-{label}-{}-{nanos}", std::process::id()))
}
