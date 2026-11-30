//! Headless many-bot voice session: one hosted space, N talking clients, one
//! silent listener. Injects real speech stems, records the listener mix and
//! per-talker decoded PCM, and writes raw session metrics.
//!
//! Talking clients are deafened so this process measures host forwarding plus
//! N encoders plus one listener mix, not N extra full mixes (a same-box
//! artifact that previously dominated the 32-talker CPU number). Set
//! FREESPEAK_AQ_HEARING_TALKERS=1 to restore hearing talkers.
//!
//! Env:
//!   FREESPEAK_AQ_DIR       output root (default /workspace/freespeak-audio)
//!   FREESPEAK_AQ_STEMS     stem set: 30s or 120s (default 30s)
//!   FREESPEAK_AQ_LABEL     run label, used as wav/<label>/
//!   FREESPEAK_AQ_LOSS      packet drop rate 0.0–1.0 (host Impair)
//!   FREESPEAK_AQ_JITTER    max forwarding jitter in milliseconds
//!   FREESPEAK_AQ_SEED      impair RNG seed (default 0xA11D10)
//!   FREESPEAK_AQ_TRANSPORT udp or tcp (default udp)
//!   FREESPEAK_AQ_POOR      1 to use the Poor connection voice profile
//!   FREESPEAK_AQ_TALKERS   talking clients (default 8; stems cycle if more)

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use freespeak_core::audio::AudioBackendKind;
use freespeak_core::client::{self, ClientHandle};
use freespeak_core::host::{self, HostConfig, Impair};
use freespeak_core::voice::{VoiceConfig, VoiceMode, VoiceQuality, VoiceTransport};
use freespeak_core::NodeKind;

const SR: u32 = 48_000;
const FRAME: usize = 960;

#[test]
fn many_bot_audio_quality() {
    if std::env::var("FREESPEAK_AQ_LABEL").is_err() {
        eprintln!("skipping: set FREESPEAK_AQ_LABEL to run this harness");
        return;
    }
    run().expect("audio-quality harness");
}

fn run() -> Result<(), String> {
    let root = PathBuf::from(
        env::var("FREESPEAK_AQ_DIR").unwrap_or_else(|_| "/workspace/freespeak-audio".into()),
    );
    let stems_tag = env::var("FREESPEAK_AQ_STEMS").unwrap_or_else(|_| "30s".into());
    let label = env::var("FREESPEAK_AQ_LABEL").unwrap_or_else(|_| "run".into());
    let loss: f64 = env::var("FREESPEAK_AQ_LOSS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.0);
    let jitter_max_ms: u64 = env::var("FREESPEAK_AQ_JITTER")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let seed: u64 = env::var("FREESPEAK_AQ_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0xA11D10);
    let transport = match env::var("FREESPEAK_AQ_TRANSPORT")
        .unwrap_or_else(|_| "udp".into())
        .to_ascii_lowercase()
        .as_str()
    {
        "tcp" => VoiceTransport::Tcp,
        _ => VoiceTransport::Udp,
    };
    let poor = matches!(
        env::var("FREESPEAK_AQ_POOR")
            .unwrap_or_else(|_| "0".into())
            .as_str(),
        "1" | "true" | "on"
    );
    let n_talkers: usize = env::var("FREESPEAK_AQ_TALKERS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8)
        .clamp(1, 64);

    let stem_dir = root.join("stems").join(&stems_tag);
    let mut stems: Vec<Vec<i16>> = Vec::new();
    for i in 0..8 {
        let path = stem_dir.join(format!("talker-{i}.wav"));
        let pcm = read_wav(&path)?;
        if pcm.is_empty() {
            return Err(format!("{} is empty", path.display()));
        }
        stems.push(pcm);
    }
    let n_frames = stems.iter().map(|s| s.len() / FRAME).min().unwrap_or(0);
    if n_frames < 10 {
        return Err(format!("stems too short ({n_frames} frames)"));
    }
    // Trim to whole frames.
    for s in &mut stems {
        s.truncate(n_frames * FRAME);
    }

    let work = std::env::temp_dir().join(format!(
        "freespeak-aq-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&work).map_err(|e| e.to_string())?;

    let host = host::start(HostConfig {
        data_dir: work.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Impair {
            drop_rate: loss,
            jitter_max_ms,
            seed,
        },
    })
    .map_err(|e| format!("start host: {e}"))?;
    let token = host
        .issue_invite(3600, 128)
        .map_err(|e| format!("invite: {e}"))?
        .to_string_token();

    let mut talkers: Vec<ClientHandle> = Vec::new();
    for i in 0..n_talkers {
        let dir = work.join(format!("talker-{i}"));
        client::join(dir.clone(), &token, Some(format!("talker{i}")))
            .map_err(|e| format!("join talker {i}: {e}"))?;
        let (h, _) = client::chat(dir).map_err(|e| format!("chat talker {i}: {e}"))?;
        talkers.push(h);
    }
    let listener_dir = work.join("listener");
    client::join(listener_dir.clone(), &token, Some("listener".into()))
        .map_err(|e| format!("join listener: {e}"))?;
    let (listener, _) = client::chat(listener_dir).map_err(|e| format!("chat listener: {e}"))?;
    std::thread::sleep(Duration::from_millis(500));

    let noise_suppression = !matches!(
        env::var("FREESPEAK_AQ_NS")
            .unwrap_or_else(|_| "1".into())
            .as_str(),
        "0" | "false" | "off"
    );
    let quality = if poor {
        VoiceQuality::poor()
    } else {
        VoiceQuality::good()
    };
    let cfg = VoiceConfig {
        backend: AudioBackendKind::Synthetic,
        transport,
        mode: VoiceMode::Open,
        input_device: None,
        output_device: None,
        noise_suppression,
        echo_cancellation: false,
        quality: quality.clone(),
    };
    for (i, t) in talkers.iter().enumerate() {
        t.join_room(freespeak_core::rooms::GENERAL_VOICE_ROOM_ID).map_err(|e| format!("join talker {i}: {e}"))?;
        t.start_voice(cfg.clone())
            .map_err(|e| format!("start_voice talker {i}: {e}"))?;
    }
    listener.join_room(freespeak_core::rooms::GENERAL_VOICE_ROOM_ID).map_err(|e| format!("join listener: {e}"))?;
    listener
        .start_voice(cfg)
        .map_err(|e| format!("start_voice listener: {e}"))?;
    let hearing_talkers = matches!(
        env::var("FREESPEAK_AQ_HEARING_TALKERS")
            .unwrap_or_else(|_| "0".into())
            .as_str(),
        "1" | "true" | "on"
    );
    if !hearing_talkers {
        for (i, t) in talkers.iter().enumerate() {
            t.set_deafen(true)
                .map_err(|e| format!("deafen talker {i}: {e}"))?;
        }
    }
    // Workers are running; inject immediately so we do not encode a
    // several-hundred-millisecond pre-roll of silence on staggered clocks.
    // Also gives set_deafen time to land on each talker worker.
    std::thread::sleep(Duration::from_millis(40));

    let cpu0 = process_cpu().unwrap_or((0, 0));
    let threads0 = thread_cpu();
    let wall0 = Instant::now();
    // Pace stems on a 20 ms grid. Never skip stem frames and never reset
    // the grid origin (`next = now`) if we fall behind: a hitch may burst
    // a few already-queued frames into pending_cap, and the worker stays
    // on its 20 ms capture clock. Pre-injecting the whole session let
    // workers start a tick apart and, under impair, stalled the mix.
    let tick = Duration::from_millis(20);
    let origin = Instant::now();
    // Decoded frames are read as they come: the engine keeps only a few seconds of them.
    let mut all_frames: Vec<(u32, u64, u64, Vec<i16>)> = Vec::new();
    for f in 0..n_frames {
        while let Some(df) = listener.try_recv_decoded() {
            all_frames.push((df.sender, df.send_ts_ms, df.recv_ts_ms, df.pcm.to_vec()));
        }
        let a = f * FRAME;
        let b = a + FRAME;
        for (i, t) in talkers.iter().enumerate() {
            t.inject_pcm(&stems[i % stems.len()][a..b])
                .map_err(|e| format!("inject talker {i} frame {f}: {e}"))?;
        }
        let target = origin + tick * (f as u32 + 1);
        let now = Instant::now();
        if target > now {
            std::thread::sleep(target - now);
        }
    }
    // Allow the jitter buffer and last packets to drain.
    std::thread::sleep(Duration::from_millis(800));
    let wall = wall0.elapsed();
    let cpu1 = process_cpu().unwrap_or(cpu0);
    let threads1 = thread_cpu();
    let ticks_per_sec = clk_tck();
    let cpu_secs = (cpu1.0.saturating_sub(cpu0.0) + cpu1.1.saturating_sub(cpu0.1)) as f64
        / ticks_per_sec as f64;
    let cpu_pct = if wall.as_secs_f64() > 0.0 {
        100.0 * cpu_secs / wall.as_secs_f64()
    } else {
        0.0
    };
    let (cpu_voice, cpu_voice_udp, cpu_other) =
        thread_cpu_groups(&threads0, &threads1, ticks_per_sec, wall.as_secs_f64());

    let mix = listener.drain_pcm().map_err(|e| format!("drain: {e}"))?;

    // Per-talker decoded frames (packets that arrived, not PLC).
    let per_pcm: Vec<Vec<(u64, u64, Vec<i16>)>> = vec![Vec::new(); 8];
    let mut unknown_senders = 0usize;
    // Collect remaining decoded frames. We don't have a leaf-id map handy; we
    // infer talker index by first-seen sender order after sorting unique ids
    // is unstable, so instead we keep sender ids and map them via energy
    // correlation later in Python. For now record sender on each frame and
    // also build a sender->pcm list.
    while let Some(df) = listener.try_recv_decoded() {
        all_frames.push((df.sender, df.send_ts_ms, df.recv_ts_ms, df.pcm.to_vec()));
    }
    // Map sender ids in first-seen order is wrong. Match each sender to a
    // stem by placing frames on a timeline and correlating later. Write one
    // wav per sender id.
    let mut senders: Vec<u32> = Vec::new();
    for (s, _, _, _) in &all_frames {
        if !senders.contains(s) {
            senders.push(*s);
        }
    }
    senders.sort_unstable();
    if senders.len() != 8 {
        unknown_senders = senders.len();
    }
    let _ = per_pcm;

    let out_dir = root.join("wav").join(&label);
    fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    write_wav(&out_dir.join("listener-mix.wav"), &mix, SR)?;

    // Reconstruct per-sender PCM using send timestamps relative to the first.
    let t0 = all_frames
        .iter()
        .map(|(_, ts, _, _)| *ts)
        .min()
        .unwrap_or(0);
    let mut latencies: Vec<u64> = Vec::new();
    let mut sender_stats = Vec::new();
    for sid in &senders {
        let frames: Vec<_> = all_frames.iter().filter(|(s, _, _, _)| s == sid).collect();
        let mut rec_lat = Vec::new();
        // Place by send_ts onto a canvas that covers the session plus 1 s pad.
        let canvas_ms = (n_frames as u64) * 20 + 1000;
        let canvas = canvas_ms as usize * (SR as usize) / 1000;
        let mut buf = vec![0i16; canvas];
        let mut placed = 0usize;
        for (_s, send_ts, recv_ts, pcm) in &frames {
            let late = recv_ts.saturating_sub(*send_ts);
            rec_lat.push(late);
            latencies.push(late);
            let off_ms = send_ts.saturating_sub(t0);
            let off = (off_ms as usize) * (SR as usize) / 1000;
            if off >= buf.len() {
                continue;
            }
            let n = pcm.len().min(buf.len() - off);
            buf[off..off + n].copy_from_slice(&pcm[..n]);
            placed += 1;
        }
        let pcm_rms = if frames.is_empty() {
            0.0
        } else {
            let mut acc = 0.0f64;
            let mut n = 0usize;
            for (_s, _a, _b, pcm) in &frames {
                acc += pcm.iter().map(|x| *x as f64 * *x as f64).sum::<f64>();
                n += pcm.len();
            }
            if n == 0 {
                0.0
            } else {
                (acc / n as f64).sqrt()
            }
        };
        let ts: Vec<u64> = frames.iter().map(|(_, t, _, _)| *t).collect();
        let (ts0, ts1) = (
            ts.iter().copied().min().unwrap_or(0),
            ts.iter().copied().max().unwrap_or(0),
        );
        let mut deltas: Vec<i64> = ts.windows(2).map(|w| w[1] as i64 - w[0] as i64).collect();
        deltas.sort_unstable();
        let med_dt = if deltas.is_empty() {
            0
        } else {
            deltas[deltas.len() / 2]
        };
        rec_lat.sort_unstable();
        let avg = if rec_lat.is_empty() {
            0
        } else {
            rec_lat.iter().sum::<u64>() / rec_lat.len() as u64
        };
        let p95 = if rec_lat.is_empty() {
            0
        } else {
            rec_lat[((rec_lat.len() * 95) / 100).min(rec_lat.len() - 1)]
        };
        sender_stats.push(format!(
            "    {{\"sender\": {sid}, \"recv_frames\": {placed}, \"sent_frames\": {n_frames}, \"loss_seen\": {}, \"avg_latency_ms\": {avg}, \"p95_latency_ms\": {p95}, \"send_ts0\": {ts0}, \"send_ts1\": {ts1}, \"med_dt_ms\": {med_dt}, \"pcm_rms\": {pcm_rms:.1}}}",
            n_frames.saturating_sub(placed)
        ));
        write_wav(&out_dir.join(format!("recv-sender-{sid}.wav")), &buf, SR)?;
    }

    // Mix stats
    let clip_count = mix
        .iter()
        .filter(|s| s.abs() == i16::MAX || **s == i16::MIN)
        .count();
    let peak = mix.iter().map(|s| s.abs() as i32).max().unwrap_or(0);
    let rms = if mix.is_empty() {
        0.0
    } else {
        let acc: f64 = mix.iter().map(|s| *s as f64 * *s as f64).sum();
        (acc / mix.len() as f64).sqrt()
    };
    // Dropout: runs of near-zero in the mix during the expected overlap window
    // (we just report the longest zero run and total near-zero frames).
    let (zero_runs, longest_zero) = zero_runs(&mix, 80);
    let mix_dur_s = mix.len() as f64 / SR as f64;
    let mix_frames = mix.len() / FRAME;
    let mix_dropped = n_frames.saturating_sub(mix_frames);
    let expected_speech: usize = (0..n_talkers)
        .map(|i| {
            stems[i % stems.len()]
                .as_chunks::<FRAME>()
                .0
                .iter()
                .filter(|f| !frame_silent(f.as_slice()))
                .count()
        })
        .sum();
    let decoded_speech = all_frames
        .iter()
        .filter(|(_, _, _, pcm)| !frame_silent(pcm))
        .count();

    latencies.sort_unstable();
    let lat_avg = if latencies.is_empty() {
        0
    } else {
        latencies.iter().sum::<u64>() / latencies.len() as u64
    };
    let lat_p95 = if latencies.is_empty() {
        0
    } else {
        latencies[((latencies.len() * 95) / 100).min(latencies.len() - 1)]
    };

    let transport_s = match transport {
        VoiceTransport::Udp => "udp",
        VoiceTransport::Tcp => "tcp",
    };
    let mut packets_sent = 0u64;
    let mut bytes_sent = 0u64;
    let mut packets_recv = 0u64;
    let mut concealed = 0u64;
    for t in &talkers {
        if let Some(s) = t.voice_stats() {
            packets_sent += s.packets_sent;
            bytes_sent += s.bytes_sent;
        }
    }
    if let Some(s) = listener.voice_stats() {
        packets_recv = s.packets_recv;
        concealed = s.concealed;
    }
    let send_kbps = if wall.as_secs_f64() > 0.0 {
        (bytes_sent as f64 * 8.0) / wall.as_secs_f64() / 1000.0
    } else {
        0.0
    };
    let report = format!(
        r#"{{
  "label": {label:?},
  "stems": {stems_tag:?},
  "transport": {transport_s:?},
  "loss_rate": {loss},
  "jitter_max_ms": {jitter_max_ms},
  "seed": {seed},
  "poor_connection": {poor},
  "bitrate_bps": {bitrate_bps},
  "fec_loss_pct": {fec_loss_pct},
  "jitter_target_ms": {jitter_target_ms},
  "talkers": {n_talkers},
  "sent_frames_each": {n_frames},
  "session_s": {mix_dur_s:.3},
  "wall_s": {wall:.3},
  "cpu_s": {cpu_secs:.3},
  "cpu_percent": {cpu_pct:.2},
  "cpu_voice_percent": {cpu_voice:.2},
  "cpu_voice_udp_percent": {cpu_voice_udp:.2},
  "cpu_other_percent": {cpu_other:.2},
  "hearing_talkers": {hearing_talkers},
  "mix_samples": {mix_len},
  "mix_frames": {mix_frames},
  "expected_mix_frames": {n_frames},
  "mix_dropped_frames": {mix_dropped},
  "expected_speech_frames": {expected_speech},
  "decoded_speech_frames": {decoded_speech},
  "mix_peak": {peak},
  "mix_rms": {rms:.1},
  "mix_clip_samples": {clip_count},
  "mix_zero_runs": {zero_runs},
  "mix_longest_zero_samples": {longest_zero},
  "decoded_frames_total": {n_dec},
  "unique_senders": {n_send},
  "sender_count_note": {unknown_senders},
  "avg_latency_ms": {lat_avg},
  "p95_latency_ms": {lat_p95},
  "packets_sent": {packets_sent},
  "bytes_sent": {bytes_sent},
  "send_kbps": {send_kbps:.2},
  "packets_recv": {packets_recv},
  "concealed": {concealed},
  "senders": [
{senders_json}
  ]
}}
"#,
        poor = poor,
        bitrate_bps = quality.bitrate_bps,
        fec_loss_pct = quality.fec_loss_pct,
        jitter_target_ms = quality.jitter_target_ms,
        wall = wall.as_secs_f64(),
        mix_len = mix.len(),
        n_dec = all_frames.len(),
        n_send = senders.len(),
        senders_json = sender_stats.join(",\n"),
    );
    fs::write(out_dir.join("metrics-raw.json"), report).map_err(|e| e.to_string())?;
    println!(
        "aq {label}: talkers={n_talkers} poor={poor} frames={n_frames} mix_s={mix_dur_s:.2} mix_dropped={mix_dropped} speech={decoded_speech}/{expected_speech} recv_frames={} senders={} clip={clip_count} avg_lat_ms={lat_avg} p95_lat_ms={lat_p95} cpu={cpu_pct:.1}% (voice={cpu_voice:.1} udp={cpu_voice_udp:.1} other={cpu_other:.1}) send_kbps={send_kbps:.1}",
        all_frames.len(),
        senders.len()
    );

    drop(listener);
    drop(talkers);
    drop(host);
    let _ = fs::remove_dir_all(&work);
    Ok(())
}

fn zero_runs(pcm: &[i16], thresh: i16) -> (usize, usize) {
    let mut runs = 0usize;
    let mut longest = 0usize;
    let mut cur = 0usize;
    for s in pcm {
        if s.abs() <= thresh {
            cur += 1;
        } else {
            if cur > 200 {
                // ignore tiny gaps; 200 samples ≈ 4 ms
                runs += 1;
                longest = longest.max(cur);
            }
            cur = 0;
        }
    }
    if cur > 200 {
        runs += 1;
        longest = longest.max(cur);
    }
    (runs, longest)
}

fn frame_silent(pcm: &[i16]) -> bool {
    if pcm.is_empty() {
        return true;
    }
    const THRESH: u64 = 80 * 80;
    let mut acc = 0u64;
    for &s in pcm {
        let v = s as i32;
        acc += (v * v) as u64;
        if acc >= THRESH * pcm.len() as u64 {
            return false;
        }
    }
    true
}

fn thread_cpu() -> Vec<(String, u64, u64)> {
    let mut out = Vec::new();
    let Ok(tasks) = fs::read_dir("/proc/self/task") else {
        return out;
    };
    for ent in tasks.flatten() {
        let comm = fs::read_to_string(ent.path().join("comm"))
            .unwrap_or_default()
            .trim()
            .to_string();
        let Ok(stat) = fs::read_to_string(ent.path().join("stat")) else {
            continue;
        };
        let Some((_, rest)) = stat.rsplit_once(')') else {
            continue;
        };
        let fields: Vec<&str> = rest.split_whitespace().collect();
        let Some(utime) = fields.get(11).and_then(|s| s.parse().ok()) else {
            continue;
        };
        let Some(stime) = fields.get(12).and_then(|s| s.parse().ok()) else {
            continue;
        };
        out.push((comm, utime, stime));
    }
    out
}

fn thread_cpu_groups(
    t0: &[(String, u64, u64)],
    t1: &[(String, u64, u64)],
    ticks: i64,
    wall: f64,
) -> (f64, f64, f64) {
    use std::collections::HashMap;
    let mut before: HashMap<&str, (u64, u64)> = HashMap::new();
    for (n, u, s) in t0 {
        let e = before.entry(n.as_str()).or_insert((0, 0));
        e.0 += u;
        e.1 += s;
    }
    let mut voice = 0u64;
    let mut udp = 0u64;
    let mut other = 0u64;
    for (n, u, s) in t1 {
        let (u0, s0) = before.get(n.as_str()).copied().unwrap_or((0, 0));
        let d = u.saturating_sub(u0) + s.saturating_sub(s0);
        if n.starts_with("voice-udp-") {
            udp += d;
        } else if n.starts_with("voice-") {
            voice += d;
        } else {
            other += d;
        }
    }
    let to_pct = |d: u64| {
        if wall <= 0.0 || ticks <= 0 {
            0.0
        } else {
            100.0 * (d as f64 / ticks as f64) / wall
        }
    };
    (to_pct(voice), to_pct(udp), to_pct(other))
}

fn process_cpu() -> Option<(u64, u64)> {
    let s = fs::read_to_string("/proc/self/stat").ok()?;
    // comm can contain spaces/parens; split after the last ')' .
    let rest = s.rsplit_once(')')?.1;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // fields[11]=utime, fields[12]=stime (0-indexed after comm)
    let utime: u64 = fields.get(11)?.parse().ok()?;
    let stime: u64 = fields.get(12)?.parse().ok()?;
    Some((utime, stime))
}

fn clk_tck() -> i64 {
    // Linux default; this Debian box uses 100.
    100
}

fn read_wav(path: &Path) -> Result<Vec<i16>, String> {
    let bytes = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(format!("{} is not a WAVE file", path.display()));
    }
    let mut i = 12usize;
    let mut data_off = None;
    let mut data_len = 0usize;
    let mut sr = 0u32;
    let mut ch = 0u16;
    let mut bps = 0u16;
    while i + 8 <= bytes.len() {
        let id = &bytes[i..i + 4];
        let sz = u32::from_le_bytes(bytes[i + 4..i + 8].try_into().unwrap()) as usize;
        i += 8;
        if id == b"fmt " && sz >= 16 && i + sz <= bytes.len() {
            ch = u16::from_le_bytes(bytes[i + 2..i + 4].try_into().unwrap());
            sr = u32::from_le_bytes(bytes[i + 4..i + 8].try_into().unwrap());
            bps = u16::from_le_bytes(bytes[i + 14..i + 16].try_into().unwrap());
        } else if id == b"data" {
            data_off = Some(i);
            data_len = sz;
            break;
        }
        i += sz + (sz % 2);
    }
    let off = data_off.ok_or_else(|| format!("{} has no data chunk", path.display()))?;
    if ch != 1 || bps != 16 || sr != SR {
        return Err(format!(
            "{} expected 48 kHz mono s16, got sr={sr} ch={ch} bps={bps}",
            path.display()
        ));
    }
    let end = (off + data_len).min(bytes.len());
    let mut pcm = Vec::with_capacity((end - off) / 2);
    let mut k = off;
    while k + 1 < end {
        pcm.push(i16::from_le_bytes([bytes[k], bytes[k + 1]]));
        k += 2;
    }
    Ok(pcm)
}

fn write_wav(path: &Path, pcm: &[i16], sr: u32) -> Result<(), String> {
    let data_len = (pcm.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + pcm.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sr.to_le_bytes());
    out.extend_from_slice(&(sr * 2).to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in pcm {
        out.extend_from_slice(&s.to_le_bytes());
    }
    fs::write(path, out).map_err(|e| format!("write {}: {e}", path.display()))
}
