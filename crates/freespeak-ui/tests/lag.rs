//! Two members in a hub: the window on each side stays quick. A hub hosted on screen with a
//! member chatting, and a hub joined on screen with the host chatting, are run at the
//! display's pace; what each frame costs and how long a line takes to show are measured.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use freespeak_ui::fs::Fs;
use freespeak_ui::logic::GuiLaunch;
use freespeak_ui::model::{ChatLine, Live, Model, Screen};
use remedy_ui::testing::TestApp;

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp(tag: &str) -> Temp {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("fs-lag-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    std::fs::write(dir.join("settings.txt"), "onboarded=yes\n").expect("settings");
    Temp(dir)
}

fn window(dir: &Temp) -> (Fs, TestApp) {
    let launch = GuiLaunch { data_dir: dir.0.clone(), smoke: true, shot_tour: false, shot_out: dir.0.join("shots"), invite: None, start_minimized: false, auto_join: false, theme: None };
    let fs = Fs::new(Model::new(launch));
    let f2 = fs.clone();
    let app = TestApp::new(freespeak_ui::app::config(&fs), move |app| {
        let _ = freespeak_ui::app::open(app, &f2);
    });
    (fs, app)
}

fn wait(app: &mut TestApp, mut done: impl FnMut() -> bool, what: &str) {
    for _ in 0..300 {
        app.frames(2);
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    panic!("{what}");
}

#[derive(Debug, Default)]
struct Run {
    frame_ms: Vec<f64>,
    /// Elements marked for style, layout or paint work.
    marked: usize,
    /// Of them, marked to be laid out again.
    relaid: usize,
    /// Frames that had any.
    busy_frames: usize,
    /// Times the voice views were told to look again.
    voice_bumps: u64,
    latency_ms: Vec<f64>,
    /// What was laid out again, and why, for a failure's message.
    why: std::collections::BTreeMap<String, usize>,
}

fn pct(v: &[f64], p: f64) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    v.get(((v.len() as f64 - 1.0) * p) as usize).copied().unwrap_or(0.0)
}

impl Run {
    fn report(&self, what: &str) {
        let n = self.frame_ms.len().max(1);
        eprintln!(
            "{what}: {n} frames, frame p50 {:.2} ms p95 {:.2} ms max {:.2} ms; {} frames had work, {} elements marked ({} for layout); voice views bumped {} times; line shown after p50 {:.0} ms max {:.0} ms ({} lines)",
            pct(&self.frame_ms, 0.5),
            pct(&self.frame_ms, 0.95),
            pct(&self.frame_ms, 1.0),
            self.busy_frames,
            self.marked,
            self.relaid,
            self.voice_bumps,
            pct(&self.latency_ms, 0.5),
            pct(&self.latency_ms, 1.0),
            self.latency_ms.len(),
        );
    }
}

/// Runs `frames` frames at 60 Hz in real time. `sent` holds lines the other side sent and
/// when; each is timed until it is in the window's model.
fn run(app: &mut TestApp, fs: &Fs, frames: usize, sent: &Mutex<Vec<(String, Instant)>>) -> Run {
    let mut r = Run::default();
    let ui = app.ui().expect("window");
    let marks = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let relaid = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let why = std::rc::Rc::new(std::cell::RefCell::new(std::collections::BTreeMap::new()));
    let (m2, l2, w2, u2) = (marks.clone(), relaid.clone(), why.clone(), ui.clone());
    ui.add_dirty_observer(std::rc::Rc::new(move |d: &remedy_ui::view::DirtyRecord| {
        m2.set(m2.get() + 1);
        l2.set(l2.get() + usize::from(d.layout));
        if d.layout {
            let w = u2.element(d.element).info().map(|i| format!("{}.{} {:?}", i.widget, i.variant, i.text)).unwrap_or_default();
            *w2.borrow_mut().entry(format!("{w} because {}", d.because())).or_default() += 1;
        }
    }));
    let voice0 = fs.revs.voice.get_untracked().unwrap_or(0);
    let mut seen = 0usize;
    for _ in 0..frames {
        let t0 = Instant::now();
        app.frames(1);
        let el = t0.elapsed();
        r.frame_ms.push(el.as_secs_f64() * 1000.0);
        if marks.get() > r.marked {
            r.busy_frames += 1;
            r.marked = marks.get();
        }
        let lines: Vec<String> = fs.with(|m| match &m.screen {
            Screen::Session(s) => s.messages.iter().filter_map(|e| match &e.line {
                ChatLine::Text(t) if t.text.starts_with("lag-") => Some(t.text.clone()),
                _ => None,
            }).collect(),
            _ => Vec::new(),
        });
        let now = Instant::now();
        let sent = sent.lock().unwrap();
        for line in lines.iter().skip(seen) {
            if let Some((_, at)) = sent.iter().find(|(t, _)| t == line) {
                r.latency_ms.push((now - *at).as_secs_f64() * 1000.0);
            }
        }
        seen = lines.len();
        drop(sent);
        if let Some(rest) = Duration::from_micros(16_667).checked_sub(t0.elapsed()) {
            std::thread::sleep(rest);
        }
    }
    r.relaid = relaid.get();
    r.why = why.take();
    r.voice_bumps = fs.revs.voice.get_untracked().unwrap_or(0) - voice0;
    r
}

/// Sends a line every `every` through `send` until `stop`, noting when.
fn chatter(send: impl Fn(&str) + Send + 'static, every: Duration, sent: Arc<Mutex<Vec<(String, Instant)>>>, stop: Arc<AtomicBool>) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut i = 0;
        while !stop.load(Ordering::SeqCst) {
            let text = format!("lag-{i}");
            sent.lock().unwrap().push((text.clone(), Instant::now()));
            send(&text);
            i += 1;
            std::thread::sleep(every);
        }
    })
}

fn synthetic_voice() -> freespeak_core::voice::VoiceConfig {
    use freespeak_core::voice::{VoiceConfig, VoiceMode, VoiceQuality, VoiceTransport};
    VoiceConfig {
        backend: freespeak_core::audio::AudioBackendKind::Synthetic,
        transport: VoiceTransport::Udp,
        mode: VoiceMode::Open,
        input_device: None,
        output_device: None,
        noise_suppression: false,
        echo_cancellation: false,
        quality: VoiceQuality::good(),
    }
}

/// Someone talking tells the voice views to look again every tick (their meters move); the
/// rest of the window, the voice numbers over the room included, is not laid out again for it.
#[test]
fn a_member_talking_lays_out_almost_nothing() {
    std::env::set_var("FREESPEAK_AUDIO", "synthetic");
    let tmp = temp("talk");
    let (fs, mut app) = window(&tmp);
    fs.act(|m| {
        m.host_settings.bind = "127.0.0.1:0".into();
        m.start_host();
    });
    wait(&mut app, || fs.with(|m| matches!(m.screen, Screen::Session(_))), "the hub started");
    freespeak_ui::stage::open_text(&fs, freespeak_core::rooms::GENERAL_TEXT_ROOM_ID);
    freespeak_ui::stage::join_voice(&fs, freespeak_core::rooms::GENERAL_VOICE_ROOM_ID);
    wait(&mut app, || fs.with(|m| m.in_voice()), "the host joined voice");
    let (token, room) = fs.with(|m| match &m.screen {
        Screen::Session(s) => match &s.live {
            Live::Host(h) => (h.issue_invite(3600, 8).expect("invite").to_string_token(), s.rooms.voice_room_of(s.own_leaf)),
            Live::Client(_) => unreachable!(),
        },
        _ => unreachable!(),
    });
    let room = room.expect("the host is in a voice room");
    let other = temp("talker");
    freespeak_core::client::join(other.0.clone(), &token, Some("talker".into())).expect("join");
    let (member, _) = freespeak_core::client::chat(other.0.clone()).expect("chat");
    let _ = member.join_room(room);
    member.start_voice(synthetic_voice()).expect("voice");
    let member = Arc::new(member);
    let stop = Arc::new(AtomicBool::new(false));
    let (m3, s3) = (member.clone(), stop.clone());
    let talk = std::thread::spawn(move || {
        let mut phase = 0.0f64;
        let t0 = Instant::now();
        let mut i = 0u64;
        while !s3.load(Ordering::SeqCst) {
            let _ = m3.send_voice_pcm(&freespeak_core::voice::sine_frame(&mut phase));
            i += 1;
            if let Some(rest) = (t0 + Duration::from_millis(20 * i)).checked_duration_since(Instant::now()) {
                std::thread::sleep(rest);
            }
        }
    });
    // Until the talk is heard and its delay has settled, then two seconds of it, in every
    // finished theme (FREESPEAK_THEME=a,b picks some).
    for _ in 0..20 {
        if run(&mut app, &fs, 30, &Mutex::new(Vec::new())).voice_bumps >= 10 {
            break;
        }
    }
    let only = std::env::var("FREESPEAK_THEME").ok();
    let mut slow = Vec::new();
    // Still, so what is counted is the talk's doing and not a theme's own motion (an orbit
    // turning, a scene drifting), which moves at its own pace, talk or not.
    fs.act(|m| m.change_settings(|s| s.reduced_motion = true));
    for info in freespeak_ui::themes::all() {
        let picked = match only.as_deref() {
            Some(o) => o.split(',').any(|o| o.trim() == info.id),
            None => freespeak_ui::themes::is_finished(info.id),
        };
        if !picked {
            continue;
        }
        let id = info.id.to_owned();
        fs.act(move |m| m.change_settings(|s| s.ui_theme = id));
        let _ = run(&mut app, &fs, 120, &Mutex::new(Vec::new()));
        assert_eq!(fs.with(|m| freespeak_ui::themes::current(m).id), info.id, "the theme is on screen");
        // Traced, so a failure says what caused each layout.
        let trace = remedy_ui::reactive::debug::trace();
        let r = run(&mut app, &fs, 120, &Mutex::new(Vec::new()));
        drop(trace);
        r.report(&format!("talking, {}", info.id));
        assert!(r.voice_bumps >= 20, "{}: the talk was not heard: {r:?}", info.id);
        // Before: the delay, loss and no-device labels (and some themes' voice clocks and
        // names) were laid out again on every bump.
        if r.relaid * 4 > r.voice_bumps as usize {
            let why: Vec<String> = r.why.iter().map(|(k, n)| format!("    {n:4} {k}")).collect();
            slow.push(format!("{}: laid out again {} times for {} voice updates:\n{}", info.id, r.relaid, r.voice_bumps, why.join("\n")));
        }
    }
    stop.store(true, Ordering::SeqCst);
    talk.join().unwrap();
    assert!(slow.is_empty(), "{}", slow.join("\n"));
    member.shutdown();
    fs.act(|m| m.leave_session());
}

#[test]
#[ignore = "a measurement: cargo test -p freespeak-ui --test lag -- --ignored --nocapture"]
fn two_members_measured() {
    // The hub on screen, a member joined from elsewhere.
    let tmp = temp("host");
    let (fs, mut app) = window(&tmp);
    fs.act(|m| {
        m.host_settings.bind = "127.0.0.1:0".into();
        m.start_host();
    });
    wait(&mut app, || fs.with(|m| matches!(m.screen, Screen::Session(_))), "the hub started");
    let token = fs.with(|m| match &m.screen {
        Screen::Session(s) => match &s.live {
            Live::Host(h) => h.issue_invite(3600, 8).expect("invite").to_string_token(),
            Live::Client(_) => unreachable!(),
        },
        _ => unreachable!(),
    });
    let other = temp("member");
    freespeak_core::client::join(other.0.clone(), &token, Some("member".into())).expect("join");
    let (member, _) = freespeak_core::client::chat(other.0.clone()).expect("chat");
    wait(&mut app, || fs.with(|m| match &m.screen { Screen::Session(s) => s.members.len() == 2, _ => false }), "the member is listed");
    let causes = std::rc::Rc::new(std::cell::RefCell::new(std::collections::BTreeMap::<String, usize>::new()));
    let why = std::env::var("FREESPEAK_LAG_WHY").is_ok().then(|| {
        let ui = app.ui().expect("window");
        let (c, u2) = (causes.clone(), ui.clone());
        let _t = remedy_ui::reactive::debug::trace();
        ui.add_dirty_observer(std::rc::Rc::new(move |r: &remedy_ui::view::DirtyRecord| {
            let w = u2.element(r.element).info().map(|i| format!("{}.{}", i.widget, i.variant)).unwrap_or_default();
            *c.borrow_mut().entry(format!("{w} {} because {}", r.verb(), r.because())).or_default() += 1;
        }));
        _t
    });
    let quiet = run(&mut app, &fs, 240, &Mutex::new(Vec::new()));
    quiet.report("host window, quiet");
    let mut ticks = Vec::new();
    for _ in 0..200 {
        let t0 = Instant::now();
        fs.act_on(0, |m| m.tick());
        ticks.push(t0.elapsed().as_secs_f64() * 1000.0);
        std::thread::sleep(Duration::from_millis(5));
    }
    eprintln!("model tick: p50 {:.3} ms p95 {:.3} ms max {:.3} ms", pct(&ticks, 0.5), pct(&ticks, 0.95), pct(&ticks, 1.0));
    drop(why);
    for (k, n) in causes.borrow().iter().filter(|(_, n)| **n > 0) {
        eprintln!("  {n:5} {k}");
    }
    let sent = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let member = Arc::new(member);
    let m2 = member.clone();
    let t = chatter(move |s| { let _ = m2.send_chat(s); }, Duration::from_millis(250), sent.clone(), stop.clone());
    let busy = run(&mut app, &fs, 240, &sent);
    stop.store(true, Ordering::SeqCst);
    t.join().unwrap();
    busy.report("host window, member chatting");
    // The member talks in the hub's voice room.
    let room = fs.with(|m| match &m.screen { Screen::Session(s) => s.rooms.voice_room_of(s.own_leaf), _ => None });
    eprintln!("host is in voice room {room:?}");
    if let Some(room) = room {
        let _ = member.join_room(room);
        member.start_voice(synthetic_voice()).expect("voice");
        let stop = Arc::new(AtomicBool::new(false));
        let (m3, s3) = (member.clone(), stop.clone());
        let talk = std::thread::spawn(move || {
            let mut phase = 0.0f64;
            let t0 = Instant::now();
            let mut i = 0u64;
            while !s3.load(Ordering::SeqCst) {
                let _ = m3.send_voice_pcm(&freespeak_core::voice::sine_frame(&mut phase));
                i += 1;
                if let Some(rest) = (t0 + Duration::from_millis(20 * i)).checked_duration_since(Instant::now()) {
                    std::thread::sleep(rest);
                }
            }
        });
        let _ = run(&mut app, &fs, 120, &Mutex::new(Vec::new()));
        let rec = std::env::var("FREESPEAK_LAG_TRACE").is_ok().then(|| remedy_ui::devtools::Recorder::install().ok()).flatten();
        if let Some(r) = &rec {
            r.start_capture();
        }
        let causes = std::rc::Rc::new(std::cell::RefCell::new(std::collections::BTreeMap::<String, usize>::new()));
        let _why = std::env::var("FREESPEAK_LAG_WHY").is_ok().then(|| {
            let ui = app.ui().expect("window");
            let (c, u2) = (causes.clone(), ui.clone());
            let t = remedy_ui::reactive::debug::trace();
            ui.add_dirty_observer(std::rc::Rc::new(move |r: &remedy_ui::view::DirtyRecord| {
                let w = u2.element(r.element).info().map(|i| format!("{}.{} {:?}", i.widget, i.variant, i.text)).unwrap_or_default();
                *c.borrow_mut().entry(format!("{w} {} because {}", r.verb(), r.because())).or_default() += 1;
            }));
            t
        });
        let talking = run(&mut app, &fs, 240, &Mutex::new(Vec::new()));
        if let Some(r) = &rec {
            let trace = r.stop_capture();
            let mut by: std::collections::HashMap<String, (u64, usize)> = Default::default();
            for s in &trace.slices {
                let e = by.entry(s.name.clone()).or_default();
                e.0 += s.dur_ns.unwrap_or(0);
                e.1 += 1;
            }
            let mut v: Vec<_> = by.into_iter().collect();
            v.sort_by_key(|(_, (ns, _))| std::cmp::Reverse(*ns));
            for (name, (ns, n)) in v.iter().take(20) {
                eprintln!("  {:8.1} ms {n:6}x {name}", *ns as f64 / 1e6);
            }
        }
        stop.store(true, Ordering::SeqCst);
        talk.join().unwrap();
        talking.report("host window, member talking");
        for (k, n) in causes.borrow().iter() {
            eprintln!("  {n:5} {k}");
        }
    }
    member.shutdown();
    fs.act(|m| m.leave_session());
    drop(app);

    // A hub joined on screen, its host elsewhere.
    let host_dir = temp("bare-host");
    let host = freespeak_core::host::start(freespeak_core::host::HostConfig {
        data_dir: host_dir.0.clone(),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: freespeak_core::NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("host");
    let token = host.issue_invite(3600, 8).expect("invite").to_string_token();
    let tmp = temp("client");
    let (fs, mut app) = window(&tmp);
    fs.act(|m| {
        m.home_draft = token;
        m.start_join();
    });
    wait(&mut app, || fs.with(|m| matches!(m.screen, Screen::Session(_))), "joined");
    wait(&mut app, || fs.with(|m| match &m.screen { Screen::Session(s) => s.members.len() == 2, _ => false }), "both listed");
    let quiet = run(&mut app, &fs, 240, &Mutex::new(Vec::new()));
    quiet.report("member window, quiet");
    let sent = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let host = Arc::new(host);
    let h2 = host.clone();
    let t = chatter(move |s| { let _ = h2.send_chat(s); }, Duration::from_millis(250), sent.clone(), stop.clone());
    let busy = run(&mut app, &fs, 240, &sent);
    stop.store(true, Ordering::SeqCst);
    t.join().unwrap();
    busy.report("member window, host chatting");
    fs.act(|m| m.leave_session());
    host.shutdown();
}
