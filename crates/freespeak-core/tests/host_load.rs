#![cfg(target_os = "linux")]
//! Host CPU, memory, and wakeup load under realistic room occupancy.
//!
//! Scenarios are printed as a single "host_load ..." line so a before/after
//! table can be built from `--nocapture` logs. Sampling uses Linux /proc,
//! so the file is compiled only there (macOS is unix but has no /proc). This test lives in the same
//! process as the clients, so host cost is isolated by thread name
//! (`host-core`, `host-accept`, `host-udp*`, `host-conn-*`).

use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use freespeak_core::rooms::{RoomKind, RoomOp, GENERAL_VOICE_ROOM_ID};
use freespeak_core::{
    client, host, HostConfig, NodeKind, VoiceConfig, VoiceMode, VoiceQuality,
};

const FRAME_SAMPLES: usize = 960;

fn tmp(label: &str) -> PathBuf {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("freespeak-hload-{label}-{pid}-{nanos}"))
}

fn sine(phase: &mut f32) -> [i16; FRAME_SAMPLES] {
    let mut out = [0i16; FRAME_SAMPLES];
    for s in &mut out {
        *phase += 2.0 * std::f32::consts::PI * 220.0 / 48_000.0;
        if *phase > 2.0 * std::f32::consts::PI {
            *phase -= 2.0 * std::f32::consts::PI;
        }
        *s = (phase.sin() * 8000.0) as i16;
    }
    out
}

fn voice_cfg() -> VoiceConfig {
    VoiceConfig {
        mode: VoiceMode::Open,
        echo_cancellation: false,
        quality: VoiceQuality::good(),
        ..VoiceConfig::default()
    }
}

fn clk_tck() -> f64 {
    100.0
}

fn thread_samples() -> Vec<(String, u64, u64, u64, u64)> {
    // comm, utime, stime, voluntary_ctxt, nonvoluntary_ctxt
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
        let utime = fields.get(11).and_then(|s| s.parse().ok()).unwrap_or(0);
        let stime = fields.get(12).and_then(|s| s.parse().ok()).unwrap_or(0);
        let (vc, nvc) = thread_switches(&ent.path());
        out.push((comm, utime, stime, vc, nvc));
    }
    out
}

fn thread_switches(dir: &Path) -> (u64, u64) {
    let Ok(s) = fs::read_to_string(dir.join("status")) else {
        return (0, 0);
    };
    let mut vc = 0u64;
    let mut nvc = 0u64;
    for line in s.lines() {
        if let Some(v) = line.strip_prefix("voluntary_ctxt_switches:") {
            vc = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("nonvoluntary_ctxt_switches:") {
            nvc = v.trim().parse().unwrap_or(0);
        }
    }
    (vc, nvc)
}

fn rss_kib() -> u64 {
    let Ok(s) = fs::read_to_string("/proc/self/status") else {
        return 0;
    };
    for line in s.lines() {
        if let Some(v) = line.strip_prefix("VmRSS:") {
            return v
                .trim()
                .trim_end_matches(" kB")
                .trim()
                .parse()
                .unwrap_or(0);
        }
    }
    0
}

fn is_host_thread(name: &str) -> bool {
    name == "host-core"
        || name == "host-accept"
        || name.starts_with("host-udp")
        || name.starts_with("host-conn")
}

fn delta_host(
    t0: &[(String, u64, u64, u64, u64)],
    t1: &[(String, u64, u64, u64, u64)],
) -> (u64, u64, u64, u64) {
    use std::collections::HashMap;
    let mut before: HashMap<&str, (u64, u64, u64, u64)> = HashMap::new();
    for (n, u, s, v, nv) in t0 {
        if !is_host_thread(n) && *n != "host-core" {
            // still accumulate same comm names; filter later
        }
        let e = before.entry(n.as_str()).or_insert((0, 0, 0, 0));
        e.0 += u;
        e.1 += s;
        e.2 += v;
        e.3 += nv;
    }
    let mut cpu = 0u64;
    let mut all_cpu = 0u64;
    let mut vc = 0u64;
    let mut host_vc = 0u64;
    for (n, u, s, v, nv) in t1 {
        let (u0, s0, v0, nv0) = before.get(n.as_str()).copied().unwrap_or((0, 0, 0, 0));
        let d_cpu = u.saturating_sub(u0) + s.saturating_sub(s0);
        let d_vc = v.saturating_sub(v0) + nv.saturating_sub(nv0);
        all_cpu += d_cpu;
        vc += d_vc;
        if is_host_thread(n) {
            cpu += d_cpu;
            host_vc += d_vc;
        }
    }
    (cpu, all_cpu, host_vc, vc)
}

struct Report {
    #[allow(dead_code)]
    label: String,
    wall_s: f64,
    host_cpu_pct: f64,
    proc_cpu_pct: f64,
    host_wakeups_s: f64,
    #[allow(dead_code)]
    rss_kib: u64,
}

fn measure(label: &str, wall: Duration, work: impl FnOnce()) -> Report {
    let t0 = thread_samples();
    let rss0 = rss_kib();
    let start = Instant::now();
    work();
    let wall_s = start.elapsed().as_secs_f64().max(0.001);
    let t1 = thread_samples();
    let rss1 = rss_kib();
    let (host_ticks, proc_ticks, host_w, _) = delta_host(&t0, &t1);
    let ticks = clk_tck();
    let host_cpu_pct = 100.0 * (host_ticks as f64 / ticks) / wall_s;
    let proc_cpu_pct = 100.0 * (proc_ticks as f64 / ticks) / wall_s;
    let host_wakeups_s = host_w as f64 / wall_s;
    let rss_kib = rss1.max(rss0);
    let r = Report {
        label: label.into(),
        wall_s,
        host_cpu_pct,
        proc_cpu_pct,
        host_wakeups_s,
        rss_kib,
    };
    println!(
        "host_load {label} wall={:.2}s host_cpu={:.2}% proc_cpu={:.2}% host_wakeups/s={:.0} rss_kib={rss_kib} (need ~{:.1}s)",
        r.wall_s, r.host_cpu_pct, r.proc_cpu_pct, r.host_wakeups_s, wall.as_secs_f64()
    );
    r
}

fn start_host(dir: PathBuf) -> host::HostHandle {
    host::start(HostConfig {
        data_dir: dir,
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("host")
}

fn join_many(token: &str, root: &Path, names: &[String]) -> Vec<client::ClientHandle> {
    let mut out = Vec::new();
    for name in names {
        let dir = root.join(name);
        client::join(dir.clone(), token, Some(name.clone())).expect("join");
        let (c, _) = client::chat(dir).expect("chat");
        out.push(c);
    }
    out
}

#[test]
fn host_load_realistic_rooms() {
    let root = tmp("run");
    let _ = fs::create_dir_all(&root);

    // --- idle host, no members ---
    let idle_host = start_host(root.join("idle-host"));
    thread::sleep(Duration::from_millis(200));
    let idle = measure("idle_space", Duration::from_secs(12), || {
        thread::sleep(Duration::from_secs(12));
    });
    idle_host.shutdown();

    // --- 4 rooms x 4 people, 2 rooms talking, text on General ---
    let host = start_host(root.join("busy-host"));
    let token = host.issue_invite(3600, 32).unwrap().to_string_token();
    let mut names = Vec::new();
    for i in 0..16 {
        names.push(format!("m{i:02}"));
    }
    let members = join_many(&token, &root.join("busy-members"), &names);
    thread::sleep(Duration::from_millis(800));

    for name in ["Alpha", "Bravo", "Charlie"] {
        host.apply_room_op(RoomOp::Create {
            name: name.into(),
            kind: RoomKind::Voice,
            max_users: 8,
        })
        .expect("create voice");
    }
    host.apply_room_op(RoomOp::Create {
        name: "Lounge".into(),
        kind: RoomKind::Text,
        max_users: 0,
    })
    .expect("create text");
    thread::sleep(Duration::from_millis(400));

    // Discover room ids from the first member's room state.
    let mut alpha = 0u32;
    let mut bravo = 0u32;
    let mut charlie = 0u32;
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        while let Some(ev) = members[0].try_recv_space() {
            if let freespeak_core::SpaceEvent::Rooms(state) = ev {
                for r in &state.rooms {
                    match r.name.as_str() {
                        "Alpha" => alpha = r.id,
                        "Bravo" => bravo = r.id,
                        "Charlie" => charlie = r.id,
                        _ => {}
                    }
                }
            }
        }
        if alpha != 0 && bravo != 0 && charlie != 0 {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(alpha != 0 && bravo != 0 && charlie != 0, "nodes did not sync");

    // Room assignment: 0-3 General, 4-7 Alpha, 8-11 Bravo, 12-15 Charlie.
    let rooms = [
        GENERAL_VOICE_ROOM_ID,
        GENERAL_VOICE_ROOM_ID,
        GENERAL_VOICE_ROOM_ID,
        GENERAL_VOICE_ROOM_ID,
        alpha,
        alpha,
        alpha,
        alpha,
        bravo,
        bravo,
        bravo,
        bravo,
        charlie,
        charlie,
        charlie,
        charlie,
    ];
    for (i, c) in members.iter().enumerate() {
        if rooms[i] != GENERAL_VOICE_ROOM_ID {
            c.join_room(rooms[i]).expect("join node");
        }
        c.start_voice(voice_cfg()).ok();
    }
    thread::sleep(Duration::from_millis(400));

    // Talkers: first two in General and first two in Alpha (4 talkers).
    // Bravo and Charlie stay silent. Text every 250ms on General.
    let busy = measure("busy_4rooms_4talk", Duration::from_secs(15), || {
        let mut phase = [0.0f32; 4];
        let talk_idx = [0usize, 1, 4, 5];
        let start = Instant::now();
        let mut tick = 0u32;
        while start.elapsed() < Duration::from_secs(15) {
            for (k, &i) in talk_idx.iter().enumerate() {
                let _ = members[i].inject_pcm(&sine(&mut phase[k]));
            }
            if tick.is_multiple_of(12) {
                let _ = members[8].send_chat(&format!("tick {tick}"));
            }
            tick += 1;
            thread::sleep(Duration::from_millis(20));
        }
    });

    for c in &members {
        c.shutdown();
    }
    host.shutdown();
    let _ = fs::remove_dir_all(&root);

    // Loose sanity: the test should have produced finite numbers.
    assert!(idle.host_wakeups_s > 0.0);
    assert!(busy.host_cpu_pct >= 0.0);
    let _ = (idle, busy);
}
