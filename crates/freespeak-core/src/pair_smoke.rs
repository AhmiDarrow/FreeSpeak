//! Headless host+client smoke used by `freespeak --pair-smoke` and tests.
//! Exchanges chat, a chunked file (with pause/resume), host policy, and
//! synthetic voice, then reports what happened.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::audio::AudioBackendKind;
use crate::client;
use crate::error::{Error, Result};
use crate::host::{self, HostConfig};
use crate::space::SpaceEvent;
use crate::transfer::{self, ControlKind, TransferEvent, FLAG_INLINE};
use crate::voice::{self, VoiceConfig, VoiceMode, VoiceQuality, VoiceTransport};
use crate::NodeKind;

/// In-process smokes listen on `127.0.0.1` and dial that invite. On an
/// emulator, auto-detected loopback rewrite would send the dial to
/// `10.0.2.2` (the machine running the emulator) and the guest listener
/// would refuse it. Room clients that must reach the PC leave this unset
/// and pass a non-loopback advertise address, or set `FREESPEAK_EMULATOR_HOST`.
fn keep_guest_loopback() {
    #[cfg(target_os = "android")]
    {
        // Pair smoke is the whole process and this runs before any dial,
        // so no other thread is reading the environment yet.
        std::env::set_var("FREESPEAK_EMULATOR_HOST", "0");
    }
}

fn wait<T>(timeout: Duration, mut pred: impl FnMut() -> Option<T>) -> Option<T> {
    let start = Instant::now();
    loop {
        if let Some(v) = pred() {
            return Some(v);
        }
        if start.elapsed() > timeout {
            return None;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// Run a complete host + client pair in `root`. Returns a human-readable
/// report on success. Retries a few times so a loaded macOS or Windows
/// runner does not fail the official `--pair-smoke` gate on a single
/// short jitter-buffer miss.
pub fn run(root: &Path) -> Result<String> {
    keep_guest_loopback();
    let mut last = None;
    for attempt in 1..=3 {
        let work = work_dir(root, "pair-smoke");
        let result = run_once(&work);
        let _ = fs::remove_dir_all(&work);
        match result {
            Ok(s) => {
                let _ = fs::write(root.join("pair-smoke.txt"), s.as_bytes());
                return Ok(s);
            }
            Err(e) => {
                eprintln!("pair smoke attempt {attempt} failed: {e}");
                last = Some(e);
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }
    Err(last.unwrap_or_else(|| Error::protocol("pair smoke failed")))
}

/// A new folder inside `root` for one run. `--data` may name a folder with someone's real
/// data in it (on Android it is the app's own), so a smoke only ever deletes this folder.
fn work_dir(root: &Path, kind: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    root.join(format!("{kind}-{}-{nanos}", std::process::id()))
}

fn run_once(root: &Path) -> Result<String> {
    let _ = fs::create_dir_all(root);
    let host_dir = root.join("host");
    let alice_dir = root.join("alice");
    let _ = fs::remove_dir_all(&host_dir);
    let _ = fs::remove_dir_all(&alice_dir);
    fs::create_dir_all(&host_dir).ok();
    fs::create_dir_all(&alice_dir).ok();

    let host = host::start(HostConfig {
        data_dir: host_dir,
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })?;
    let token = host.issue_invite(3600, 8)?.to_string_token();
    client::join(alice_dir.clone(), &token, Some("alice".into()))?;
    let (alice, _) = client::chat(alice_dir)?;
    std::thread::sleep(Duration::from_millis(400));

    // Policy should arrive when the client authenticates.
    let policy = wait(Duration::from_secs(8), || loop {
        match alice.try_recv_space() {
            Some(SpaceEvent::Policy(p)) => return Some(p),
            Some(_) => continue,
            None => return None,
        }
    });
    if policy.is_none() {
        return Err(Error::protocol("client did not receive host policy"));
    }

    alice.send_chat("hello from alice")?;
    let hello = wait(Duration::from_secs(8), || {
        host.try_recv().filter(|m| m.text == "hello from alice")
    });
    if hello.is_none() {
        return Err(Error::protocol("host did not receive chat"));
    }
    host.send_chat("hello from host")?;
    let back = wait(Duration::from_secs(8), || {
        alice.try_recv().filter(|m| m.text == "hello from host")
    });
    if back.is_none() {
        return Err(Error::protocol("client did not receive chat"));
    }

    // Chunked file with a pause mid-way, then resume.
    let payload: Vec<u8> = (0..80_000u32).flat_map(|n| n.to_be_bytes()).collect();
    let src = root.join("blob.bin");
    fs::write(&src, &payload).map_err(|e| Error::storage(format!("write blob: {e}")))?;
    let man = alice.offer_transfer(&src, "blob.bin", FLAG_INLINE)?;
    if man.chunk_count < 2 {
        return Err(Error::protocol("expected a multi-chunk transfer"));
    }
    // Let a couple of chunks fly, then pause and resume.
    std::thread::sleep(Duration::from_millis(40));
    alice.control_transfer(man.id, ControlKind::Pause)?;
    std::thread::sleep(Duration::from_millis(40));
    alice.control_transfer(man.id, ControlKind::Resume)?;

    let done = wait(Duration::from_secs(20), || loop {
        match host.try_recv_space() {
            Some(SpaceEvent::Transfer {
                event: TransferEvent::Completed { path, manifest, .. },
                ..
            }) if manifest.id == man.id => {
                return Some(path);
            }
            Some(_) => continue,
            None => return None,
        }
    })
    .ok_or_else(|| Error::protocol("host did not complete the transfer"))?;
    let got = fs::read(&done).map_err(|e| Error::storage(format!("read dest: {e}")))?;
    if got != payload || transfer::sha256_bytes(&got) != man.sha256 {
        return Err(Error::protocol("transfer bytes or hash mismatch"));
    }

    // Synthetic voice, TCP fallback (no need for a UDP association).
    let cfg = VoiceConfig {
        backend: AudioBackendKind::Synthetic,
        transport: VoiceTransport::Tcp,
        mode: VoiceMode::Open,
        input_device: None,
        output_device: None,
        noise_suppression: true,
        echo_cancellation: false,
        quality: VoiceQuality::good(),
    };
    host.start_voice(cfg.clone())?;
    alice.start_voice(cfg)?;
    // Make sure both ends are in the voice room before frames fly; a late
    // join on a loaded runner looks like packet loss.
    let _ = host.join_room(crate::rooms::GENERAL_VOICE_ROOM_ID);
    let _ = alice.join_room(crate::rooms::GENERAL_VOICE_ROOM_ID);
    // Let both voice workers tick and export keys before we inject.
    std::thread::sleep(Duration::from_millis(800));
    let mut phase = 0.0f64;
    let mut sent = 0usize;
    let mut got_voice = 0usize;
    for _ in 0..20 {
        let frame = voice::sine_frame(&mut phase);
        alice.inject_pcm(&frame)?;
        sent += 1;
        // Drain as frames arrive so a bounded channel could never hide them.
        while host.try_recv_decoded().is_some() {
            got_voice += 1;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // The receiver jitter buffer waits 60 ms (three 20 ms frames) before
    // playout starts. Keep injecting while we drain so a late-starting
    // buffer still fills instead of starving after the first 20 frames.
    let start = Instant::now();
    let window = crate::room_smoke::voice_window(8);
    while got_voice < 18 && start.elapsed() < window {
        let frame = voice::sine_frame(&mut phase);
        let _ = alice.inject_pcm(&frame);
        sent += 1;
        while host.try_recv_decoded().is_some() {
            got_voice += 1;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if got_voice < 18 {
        let alice_sent = alice.voice_stats().map(|s| s.packets_sent).unwrap_or(0);
        let host_recv = host.voice_stats().map(|s| s.packets_recv).unwrap_or(0);
        return Err(Error::protocol(format!(
            "host received {got_voice}/{sent} synthetic voice frames (need at least 18) voice_pkts_sent={alice_sent} voice_pkts_recv={host_recv}"
        )));
    }

    let report = format!(
        "pair-smoke ok chat=2 transfer_bytes={} transfer_chunks={} sha256_ok=1 voice_sent={sent} voice_recv={got_voice}",
        payload.len(),
        man.chunk_count
    );
    let _ = fs::write(root.join("pair-smoke.txt"), report.as_bytes());
    // Keep handles alive until here; drop shuts them down.
    drop(alice);
    drop(host);
    Ok(report)
}

/// Convenience for tests that want a unique temp directory.
pub fn run_unique() -> Result<(String, PathBuf)> {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("freespeak-pair-{pid}-{nanos}"));
    let report = run_once(&root)?;
    Ok((report, root))
}

/// Two-device style check: one process hosts a space, the other joins, then
/// they form a friend DM and chat both ways. Used by `freespeak --two-pc-smoke`
/// on the installed Windows build.
pub fn run_two_pc(root: &Path) -> Result<String> {
    let work = work_dir(root, "two-pc-smoke");
    let result = run_two_pc_in(&work);
    let _ = fs::remove_dir_all(&work);
    if let Ok(report) = &result {
        let _ = fs::write(root.join("two-pc-smoke.txt"), report.as_bytes());
    }
    result
}

fn run_two_pc_in(root: &Path) -> Result<String> {
    use crate::friend::{self, DmSession};
    use crate::roster;
    keep_guest_loopback();

    let _ = fs::create_dir_all(root);
    let alice_root = root.join("alice");
    let bob_root = root.join("bob");
    let _ = fs::remove_dir_all(&alice_root);
    let _ = fs::remove_dir_all(&bob_root);
    fs::create_dir_all(&alice_root).ok();
    fs::create_dir_all(&bob_root).ok();
    roster::install_identity(&alice_root, &alice_root.join("tmp"), false, "Alice")?;
    roster::install_identity(&bob_root, &bob_root.join("tmp"), false, "Bob")?;

    let space_host = host::start(HostConfig {
        data_dir: alice_root.join("space"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })?;
    let token = space_host.issue_invite(3600, 8)?.to_string_token();
    client::join(bob_root.join("space"), &token, Some("bob".into()))?;
    let (bob_space, _) = client::chat(bob_root.join("space"))?;
    std::thread::sleep(Duration::from_millis(300));
    bob_space.send_chat("hub from bob")?;
    let space_got = wait(Duration::from_secs(8), || {
        space_host.try_recv().filter(|m| m.text == "hub from bob")
    });
    if space_got.is_none() {
        return Err(Error::protocol("host did not receive hub chat"));
    }
    space_host.send_chat("hub from alice")?;
    let space_back = wait(Duration::from_secs(8), || {
        bob_space
            .try_recv()
            .filter(|m| m.text == "hub from alice")
    });
    if space_back.is_none() {
        return Err(Error::protocol("joiner did not receive hub chat"));
    }

    let offer = friend::offer(&alice_root, "127.0.0.1:0", "Alice")?;
    let bob_rec = friend::accept(&bob_root, &offer.token, "Bob")?;
    let alice_rec = friend::finish_offer(&alice_root, &offer)?;
    if alice_rec.safety_number != bob_rec.safety_number || bob_rec.peer_fingerprint.is_empty() {
        return Err(Error::protocol("friend pairing failed"));
    }
    let bob_dm = friend::open_dm(&bob_root, &bob_rec.id)?;
    let alice_dm = DmSession::Host(offer.handle);
    alice_dm.send_chat("dm from alice")?;
    friend::wait_chat(&bob_dm, "dm from alice", 80)?;
    bob_dm.send_chat("dm from bob")?;
    friend::wait_chat(&alice_dm, "dm from bob", 80)?;

    drop(bob_space);
    drop(space_host);
    alice_dm.shutdown();
    bob_dm.shutdown();
    let report = "two-pc-smoke ok space_chat=2 friend_dm=2".to_string();
    let _ = fs::write(root.join("two-pc-smoke.txt"), report.as_bytes());
    Ok(report)
}
