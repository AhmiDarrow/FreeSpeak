//! What an idle FreeSpeak costs: a hub on screen, nobody touching it, measured at the
//! display's pace on the CPU test host. Prints startup time, resident memory, process CPU
//! over the idle stretch, frame cost and how many elements were marked for work, for a plain
//! theme and with each kind of backdrop. `FREESPEAK_PERF_OUT=<file>` appends the table.

#[path = "theme_metro/support.rs"]
mod support;

use std::time::{Duration, Instant};

use freespeak_core::settings::{BackdropQuality, PrismBackdrop};
use freespeak_ui::model::Screen;
use support::*;

fn rss_mb() -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("VmRSS:")).and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok()))
        .map_or(0.0, |kb| kb / 1024.0)
}

/// User plus system CPU seconds of this process so far.
fn cpu_s() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let rest = stat.rsplit(')').next().unwrap_or("");
    let f: Vec<&str> = rest.split_whitespace().collect();
    let t = |i: usize| f.get(i).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    (t(11) + t(12)) / 100.0
}

fn pct(v: &[f64], p: f64) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    v.get(((v.len() as f64 - 1.0) * p) as usize).copied().unwrap_or(0.0)
}

#[test]
fn an_idle_hub_costs_little() {
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    let mut table = String::new();
    for (theme, backdrop) in [
        ("traditional", PrismBackdrop::None),
        ("traditional", PrismBackdrop::Aurora),
        ("radio", PrismBackdrop::None),
    ] {
        let t0 = Instant::now();
        let mut run = start(theme, "1280x800");
        let startup = t0.elapsed().as_secs_f64() * 1000.0;
        let people = populate(&mut run);
        let room = run.session(|s| s.current_text_room);
        for i in 0..12 {
            add_message(&mut run, room, people[i % people.len()], "River", "A line of chat to look at, with some words in it.", 12 - i as u64);
        }
        run.fs.act(move |m| {
            m.change_settings(|s| {
                s.prism_backdrop = backdrop;
                s.backdrop_quality = BackdropQuality::Auto;
            })
        });
        run.settle(20);
        // `populate` has people talking and the test clock is frozen, so their meters would never fall: clear them, so what is measured is rest.
        run.fs.act(|m| {
            m.levels.clear();
            if let Screen::Session(s) = &mut m.screen {
                s.last_spoke.clear();
            }
        });
        run.settle(60);
        let ui = run.app.ui().expect("window");
        let marks = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let m2 = marks.clone();
        ui.add_dirty_observer(std::rc::Rc::new(move |_: &remedy_ui::view::DirtyRecord| m2.set(m2.get() + 1)));
        let (cpu0, wall0) = (cpu_s(), Instant::now());
        let mut ms = Vec::new();
        let mut busy = 0;
        let frames = 240;
        for _ in 0..frames {
            let f0 = Instant::now();
            let before = marks.get();
            run.app.frames(1);
            ms.push(f0.elapsed().as_secs_f64() * 1000.0);
            busy += usize::from(marks.get() > before);
            if let Some(rest) = Duration::from_micros(16_667).checked_sub(f0.elapsed()) {
                std::thread::sleep(rest);
            }
        }
        let cpu = (cpu_s() - cpu0) / wall0.elapsed().as_secs_f64() * 100.0;
        table.push_str(&format!(
            "{theme:12} {:8} startup {startup:6.0} ms  rss {:6.1} MB  idle cpu {cpu:5.1} %  frame p50 {:5.2} p95 {:5.2} ms  {busy:3}/{frames} frames had work, {} elements marked\n",
            backdrop.as_str(),
            rss_mb(),
            pct(&ms, 0.5),
            pct(&ms, 0.95),
            marks.get(),
        ));
    }
    eprintln!("{table}");
    if let Some(p) = std::env::var_os("FREESPEAK_PERF_OUT") {
        let _ = std::fs::OpenOptions::new().append(true).create(true).open(p).and_then(|mut f| std::io::Write::write_all(&mut f, table.as_bytes()));
    }
}
