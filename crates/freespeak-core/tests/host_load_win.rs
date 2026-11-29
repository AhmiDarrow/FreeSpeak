#![cfg(windows)]
//! Windows stand-in for `host_load.rs`.
//!
//! Linux samples host threads via `/proc`. This process has no `/proc`, so the
//! numbers are process-wide (host threads plus the clients that share this
//! test process). Idle is close to host-only because the test thread sleeps.
//! Printed as `host_load ...` for the before/after table. Uses a temp data
//! dir, never `%LOCALAPPDATA%\FreeSpeak`.

use std::mem::size_of;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use freespeak_core::rooms::{RoomKind, RoomOp};
use freespeak_core::{client, host, HostConfig, NodeKind, VoiceConfig, VoiceMode, VoiceQuality};

const FRAME_SAMPLES: usize = 960;

#[repr(C)]
struct ProcessMemoryCounters {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> isize;
    fn GetProcessTimes(
        hprocess: isize,
        creation: *mut i64,
        exit: *mut i64,
        kernel: *mut i64,
        user: *mut i64,
    ) -> i32;
    fn K32GetProcessMemoryInfo(
        process: isize,
        counters: *mut ProcessMemoryCounters,
        cb: u32,
    ) -> i32;
}

fn sample() -> (u64, u64) {
    unsafe {
        let h = GetCurrentProcess();
        let mut creation = 0i64;
        let mut exit = 0i64;
        let mut kernel = 0i64;
        let mut user = 0i64;
        let cpu = if GetProcessTimes(h, &mut creation, &mut exit, &mut kernel, &mut user) != 0 {
            (kernel as u64).saturating_add(user as u64)
        } else {
            0
        };
        let mut pmc: ProcessMemoryCounters = std::mem::zeroed();
        pmc.cb = size_of::<ProcessMemoryCounters>() as u32;
        let ws = if K32GetProcessMemoryInfo(h, &mut pmc, pmc.cb) != 0 {
            pmc.working_set_size as u64
        } else {
            0
        };
        (cpu, ws)
    }
}

fn tmp(label: &str) -> PathBuf {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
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

fn measure(label: &str, _expected: Duration, work: impl FnOnce()) {
    let (cpu0, rss0) = sample();
    let start = Instant::now();
    work();
    let wall_s = start.elapsed().as_secs_f64().max(0.001);
    let (cpu1, rss1) = sample();
    // GetProcessTimes is in 100 ns units. 100% == one logical core.
    let cpu_pct = (cpu1.saturating_sub(cpu0) as f64) / (wall_s * 10_000_000.0) * 100.0;
    let rss = rss1.max(rss0);
    println!(
        "host_load {label} wall={wall_s:.2}s proc_cpu={cpu_pct:.2}% rss_bytes={rss} rss_mib={:.1} rss0_mib={:.1}",
        rss as f64 / (1024.0 * 1024.0),
        rss0 as f64 / (1024.0 * 1024.0),
    );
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

#[test]
fn host_load_windows_idle_and_four() {
    let root = tmp("win");
    let _ = std::fs::create_dir_all(&root);

    let idle_host = start_host(root.join("idle-host"));
    thread::sleep(Duration::from_millis(300));
    measure("idle_space", Duration::from_secs(10), || {
        thread::sleep(Duration::from_secs(10));
    });
    idle_host.shutdown();

    let host = start_host(root.join("busy-host"));
    let token = host.issue_invite(3600, 8).unwrap().to_string_token();
    let mut members = Vec::new();
    for i in 0..4 {
        let name = format!("m{i:02}");
        let dir = root.join("members").join(&name);
        client::join(dir.clone(), &token, Some(name)).expect("join");
        let (c, _) = client::chat(dir).expect("chat");
        members.push(c);
    }
    thread::sleep(Duration::from_millis(500));
    host.apply_room_op(RoomOp::Create {
        name: "Alpha".into(),
        kind: RoomKind::Voice,
        max_users: 8,
    })
    .expect("room");
    thread::sleep(Duration::from_millis(400));
    let mut alpha = 0u32;
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline && alpha == 0 {
        while let Some(ev) = members[0].try_recv_space() {
            if let freespeak_core::SpaceEvent::Rooms(state) = ev {
                for r in &state.rooms {
                    if r.name == "Alpha" {
                        alpha = r.id;
                    }
                }
            }
        }
        thread::sleep(Duration::from_millis(40));
    }
    assert!(alpha != 0, "alpha node did not sync");
    for (i, c) in members.iter().enumerate() {
        if i >= 2 {
            c.join_room(alpha).expect("join node");
        }
        c.start_voice(voice_cfg()).ok();
    }
    thread::sleep(Duration::from_millis(300));

    measure("busy_n4_2talk", Duration::from_secs(10), || {
        let mut phase = [0.0f32; 2];
        let start = Instant::now();
        let mut tick = 0u32;
        while start.elapsed() < Duration::from_secs(10) {
            for k in 0..2 {
                let _ = members[k].inject_pcm(&sine(&mut phase[k]));
            }
            if tick.is_multiple_of(12) {
                let _ = members[0].send_chat(&format!("tick {tick}"));
            }
            tick += 1;
            thread::sleep(Duration::from_millis(20));
        }
    });

    for c in &members {
        c.shutdown();
    }
    host.shutdown();
    let _ = std::fs::remove_dir_all(&root);
}
