//! The basics every screen and dialog owes a phone and a small window: what runs past the
//! window scrolls (by touch drag and by the wheel) far enough to reach its last control,
//! Escape and the back key close the top dialog or overlay and step back through the first
//! run, and text fields take a paste. Home's dialogs, the first run, Settings, the guide and
//! Find are swept at a phone's portrait and landscape and a small desktop window, and every
//! finished theme's hub with its invite open. Problems are gathered and reported together.

use std::path::PathBuf;
use std::time::Duration;

use freespeak_ui::fs::{Fs, Overlay};
use freespeak_ui::logic::{FirstStep, GuiLaunch};
use freespeak_ui::model::{FirstRunState, HomeModal, Model, Screen};
use remedy_ui::a11y::{Action, Role};
use remedy_ui::core::{Point, Rect, Size, Vec2};
use remedy_ui::host::HostEvent;
use remedy_ui::input::{Key, KeyEvent, Modifiers, PointerEvent, PointerKind, PointerPhase};
use remedy_ui::testing::TestApp;
use remedy_ui::El;

/// Phone portrait, phone landscape, a small desktop window.
const SIZES: &[(f32, f32)] = &[(360.0, 640.0), (800.0, 400.0), (1024.0, 600.0)];

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Run {
    app: TestApp,
    fs: Fs,
    size: (f32, f32),
    _tmp: Temp,
}

/// FreeSpeak on Home in a window of `size` (the window is opened, then sized as a phone's is:
/// a desktop window keeps to 480 px at least, a phone in landscape does not).
fn open((w, h): (f32, f32)) -> Run {
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    std::env::set_var("FREESPEAK_TEST_SIZE", format!("{w}x{h}"));
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("fs-basics-{w}x{h}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    std::fs::write(dir.join("settings.txt"), "onboarded=yes\n").expect("settings");
    let launch = GuiLaunch { data_dir: dir.clone(), smoke: true, shot_tour: false, shot_out: dir.join("shots"), invite: None, start_minimized: false, auto_join: false, theme: None };
    let fs = Fs::new(Model::new(launch));
    let f2 = fs.clone();
    let mut app = TestApp::new(freespeak_ui::app::config(&fs), move |app| {
        let _ = freespeak_ui::app::open(app, &f2);
    });
    let id = app.host().window_ids()[0];
    app.host().user_resize(id, Size::new(w, h));
    let mut run = Run { app, fs, size: (w, h), _tmp: Temp(dir) };
    run.settle(4);
    run
}

impl Run {
    fn settle(&mut self, n: usize) {
        for _ in 0..n {
            self.app.frames(2);
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    fn what(&self, s: &str) -> String {
        format!("{}x{} {s}", self.size.0, self.size.1)
    }

    /// The first element with one of `roles` whose name holds `part` (any case).
    fn el(&self, part: &str, roles: &[Role]) -> Option<El> {
        let p = part.to_lowercase();
        let nodes: Vec<_> = self.app.reader_view().into_iter().filter(|n| roles.contains(&n.role)).collect();
        // The one named exactly so first ("Invite", not "Copy invite"), else the first holding it.
        let n = nodes
            .iter()
            .find(|n| n.name.as_ref().is_some_and(|s| s.to_lowercase() == p))
            .or_else(|| nodes.iter().find(|n| n.name.as_ref().is_some_and(|s| s.to_lowercase().contains(&p))))?;
        self.app.ui()?.element_by_node_id(n.id)
    }

    fn press(&mut self, part: &str) -> bool {
        let Some(e) = self.el(part, &[Role::Button, Role::Link, Role::Tab]) else { return false };
        let done = self.app.ui().is_some_and(|ui| ui.accessibility_action(e.node_id(), Action::Click));
        self.settle(3);
        done
    }

    /// Opens or closes the hub's invite, from the hub menu.
    fn invite(&mut self) -> bool {
        self.press("Hub menu") && {
            let done = self.app.press(Role::MenuItem, "Invite");
            self.settle(3);
            done
        }
    }

    fn window_id(&mut self) -> remedy_ui::host::WindowId {
        self.app.host().window_ids()[0]
    }

    fn key(&mut self, key: Key) {
        self.app.key(KeyEvent::press(key));
        self.settle(2);
    }

    /// The part of `el` that shows: its box cut by the window and every box around it that
    /// clips (a scroll view, a dialog). `None` when nothing of it shows.
    fn shown(&self, el: &El) -> Option<Rect> {
        let mut r = el.bounds()?;
        let mut clip = Rect::from_origin_size(Point::ZERO, Size::new(self.size.0, self.size.1));
        let mut cur = el.parent();
        while let Some(p) = cur {
            if p.info().is_some_and(|i| i.clips) {
                if let Some(b) = p.bounds() {
                    clip = inter(clip, b)?;
                }
            }
            cur = p.parent();
        }
        r = inter(r, clip)?;
        (r.width() > 1.0 && r.height() > 1.0).then_some(r)
    }

    /// Whether `el` shows whole (to a pixel).
    fn whole(&self, el: &El) -> bool {
        match (self.shown(el), el.bounds()) {
            (Some(s), Some(b)) => s.height() + 1.0 >= b.height() && s.width() + 1.0 >= b.width(),
            _ => false,
        }
    }

    /// The nearest box around `el` that clips and shows on screen: where a finger drags to
    /// scroll toward it (a scroll view inside one that must scroll first is passed over).
    fn scroller(&self, el: &El) -> Option<Rect> {
        let mut cur = el.parent();
        while let Some(p) = cur {
            if p.info().is_some_and(|i| i.clips) {
                if let Some(r) = self.shown(&p) {
                    return Some(r);
                }
            }
            cur = p.parent();
        }
        None
    }

    fn touch_drag(&mut self, at: Point, dy: f32) {
        let id = self.window_id();
        let ev = |p: Point, ms: u64, phase| PointerEvent::new(phase, p).with_kind(PointerKind::Touch).with_id(1).with_time(Duration::from_millis(ms));
        self.app.host().send(HostEvent::Pointer(id, ev(at, 0, PointerPhase::Down)));
        for k in 1..=6u64 {
            let f = k as f32 / 6.0;
            self.app.host().send(HostEvent::Pointer(id, ev(Point::new(at.x, at.y + dy * f), 40 * k, PointerPhase::Move)));
            self.app.frames(1);
        }
        // Held still before lifting: no fling, so each drag moves by what it dragged.
        self.app.host().send(HostEvent::Pointer(id, ev(Point::new(at.x, at.y + dy), 600, PointerPhase::Move)));
        self.app.host().send(HostEvent::Pointer(id, ev(Point::new(at.x, at.y + dy), 640, PointerPhase::Up)));
        self.settle(3);
    }

    /// Scrolls toward the control named like `part` the way a person would (`touch`: finger
    /// drags over what holds it; else the wheel) until it shows whole. True once it does.
    fn reach(&mut self, part: &str, roles: &[Role], touch: bool) -> bool {
        for _ in 0..30 {
            let Some(el) = self.el(part, roles) else { return false };
            if self.whole(&el) {
                return true;
            }
            let (Some(area), Some(b)) = (self.scroller(&el), el.bounds()) else { return false };
            let at = Point::new((area.min.x + area.max.x) / 2.0, (area.min.y + area.max.y) / 2.0);
            // Below the view: the content goes up (the finger moves up, the wheel turns down).
            let down = b.min.y >= area.min.y;
            let step = (area.height() * 0.4).clamp(20.0, 160.0);
            if touch {
                self.touch_drag(at, if down { -step } else { step });
            } else {
                let id = self.window_id();
                self.app.host().wheel(id, at, Vec2::new(0.0, if down { step } else { -step }));
                self.settle(2);
            }
        }
        false
    }

    /// Where the control named like `part` is and what clips it, for a failure's message.
    fn whereabouts(&self, part: &str) -> String {
        match self.el(part, BUTTONS) {
            None => "not found".into(),
            Some(e) => {
                let mut clips = Vec::new();
                let mut cur = e.parent();
                while let Some(p) = cur {
                    if let Some(i) = p.info().filter(|i| i.clips) {
                        clips.push(format!("{} {:?} at {:?}", i.widget, i.bounds, i.created_at.map(|l| format!("{}:{}", l.file(), l.line()))));
                    }
                    cur = p.parent();
                }
                format!("at {:?}, inside {}", e.bounds(), clips.join(" / "))
            }
        }
    }

    /// Every text field shown takes a paste (Ctrl+V): each is focused, the clipboard holds a
    /// line, and the field holds it after.
    fn paste_into_fields(&mut self, what: &str, report: &mut Vec<String>) {
        let fields: Vec<El> = self.app.find_all(Role::TextInput).into_iter().chain(self.app.find_all(Role::MultilineTextInput)).collect();
        for f in fields {
            let Some(ui) = self.app.ui() else { return };
            let name = self.app.reader_view().into_iter().find(|n| n.id == f.node_id()).and_then(|n| n.name).unwrap_or_default();
            if !ui.accessibility_action(f.node_id(), Action::Focus) {
                continue;
            }
            self.settle(1);
            // Select all first, so a field that starts filled is replaced.
            let ctrl = Modifiers { ctrl: true, ..Modifiers::default() };
            self.app.key(KeyEvent::press(Key::Character("a".into())).with_modifiers(ctrl).with_physical("KeyA"));
            self.app.host().put_clipboard_html("pasted-7c1", "<p>pasted-7c1</p>");
            self.app.key(KeyEvent::press(Key::Character("v".into())).with_modifiers(ctrl).with_physical("KeyV"));
            self.settle(2);
            let value = self.app.reader_view().into_iter().find(|n| n.id == f.node_id()).and_then(|n| n.value).unwrap_or_default();
            if !value.contains("pasted-7c1") {
                report.push(format!("FAIL {what}: the field {name:?} did not take a paste (it holds {value:?})"));
            }
        }
    }
}

fn inter(a: Rect, b: Rect) -> Option<Rect> {
    let r = Rect::new(a.min.x.max(b.min.x), a.min.y.max(b.min.y), a.max.x.min(b.max.x), a.max.y.min(b.max.y));
    (r.max.x > r.min.x && r.max.y > r.min.y).then_some(r)
}

const BUTTONS: &[Role] = &[Role::Button, Role::Link];

fn start_hub(run: &mut Run) {
    run.fs.act(|m| {
        m.host_settings.bind = "127.0.0.1:0".into();
        m.start_host();
    });
    for _ in 0..80 {
        run.app.frames(2);
        if run.fs.with(|m| matches!(m.screen, Screen::Session(_))) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(run.fs.with(|m| matches!(m.screen, Screen::Session(_))), "the hub started");
    run.settle(8);
}

fn long_friend_token() -> String {
    format!("freespeak-friend:{}", "AbCdEfGh".repeat(60))
}

/// Home's dialogs: each one's last control is reached by touch and by the wheel, Escape and
/// the back key close it, and its fields take a paste.
fn home_dialogs(size: (f32, f32), report: &mut Vec<String>) {
    let dialogs: Vec<(HomeModal, &str)> = vec![
        (HomeModal::Join, "Cancel"),
        (HomeModal::PasteFriend, "Cancel"),
        (HomeModal::FriendInvite { id: [7; 16], token: long_friend_token() }, "Done"),
        (HomeModal::Rename { id: [7; 16], is_friend: true, draft: "Old name".into() }, "Cancel"),
        (HomeModal::ConfirmRemove { id: [7; 16], is_friend: false, is_hosted: true }, "Cancel"),
        (HomeModal::EraseHistory { id: [7; 16] }, "Not now"),
        (HomeModal::FriendSafety { id: [7; 16] }, "Close"),
    ];
    let mut run = open(size);
    for (modal, last) in dialogs {
        let what = run.what(&format!("Home dialog {modal:?}").chars().take(60).collect::<String>());
        for (way, touch) in [("touch", true), ("wheel", false)] {
            let m2 = modal.clone();
            run.fs.act(move |m| m.home_modal = m2);
            run.settle(3);
            if matches!(modal, HomeModal::FriendInvite { .. }) {
                // Everything open: the QR code and the code to type make it as long as it gets.
                run.press("Show a QR code for a phone on this Wi-Fi");
                run.press("Show a code to type on a computer");
            }
            if run.el("", &[Role::Dialog]).is_none() {
                report.push(format!("FAIL {what}: the dialog did not open"));
                break;
            }
            if !run.reach(last, BUTTONS, touch) {
                report.push(format!("FAIL {what}: {last:?} cannot be reached by {way}"));
            }
            if touch {
                run.paste_into_fields(&what, report);
            }
            // Escape closes the first time, the back key the second.
            run.key(if touch { Key::Escape } else { Key::Back });
            if run.fs.with(|m| m.home_modal != HomeModal::None) || run.el("", &[Role::Dialog]).is_some() {
                report.push(format!("FAIL {what}: {} did not close it", if touch { "Escape" } else { "Back" }));
                run.fs.act(|m| m.home_modal = HomeModal::None);
                run.settle(2);
            }
        }
    }
    // Back up and Restore.
    for backup in [true, false] {
        let what = run.what(if backup { "Back up dialog" } else { "Restore dialog" });
        run.fs.act(move |m| m.backup_open = Some(backup));
        run.settle(3);
        if !run.reach("Cancel", BUTTONS, true) {
            report.push(format!("FAIL {what}: Cancel cannot be reached by touch"));
        }
        if let Some(d) = run.el("", &[Role::Dialog]).and_then(|d| run.shown(&d)) {
            if d.max.x > size.0 + 0.5 || d.min.x < -0.5 {
                report.push(format!("FAIL {what}: runs past the window's side: {d:?}"));
            }
        }
        run.paste_into_fields(&what, report);
        run.key(Key::Back);
        if run.fs.with(|m| m.backup_open.is_some()) {
            report.push(format!("FAIL {what}: Back did not close it"));
            run.fs.act(|m| m.backup_open = None);
            run.settle(2);
        }
    }
    // Settings, the guide: Escape and the back key close them, and Home stays.
    for (overlay, key) in [(Overlay::Settings, Key::Escape), (Overlay::Settings, Key::Back), (Overlay::Help, Key::Escape), (Overlay::Help, Key::Back)] {
        run.fs.overlay.set(overlay);
        run.settle(3);
        if overlay == Overlay::Help && size.0 < 600.0 {
            let article_width = run.el("Getting started", &[Role::Heading(1), Role::Heading(2), Role::Heading(3)])
                .and_then(|heading| heading.parent())
                .and_then(|article| article.bounds())
                .map_or(0.0, |bounds| bounds.width());
            if article_width < size.0 * 0.55 {
                report.push(format!("FAIL {}: the guide article is only {article_width}px wide", run.what("Help")));
            }
        }
        run.key(key.clone());
        if run.fs.overlay.get_untracked().ok() != Some(Overlay::None) {
            report.push(format!("FAIL {}: {key:?} did not close {overlay:?}", run.what("")));
            run.fs.overlay.set(Overlay::None);
            run.settle(2);
        }
    }
}

/// The first run, step by step: each step's last control is reached by touch, its fields
/// take a paste, and the back key goes to the step before (Host and Join back to Home).
fn first_run(size: (f32, f32), report: &mut Vec<String>) {
    let mut run = open(size);
    let steps = [
        (FirstStep::Welcome, "Restore a backup", None),
        (FirstStep::Name, "Continue", Some(FirstStep::Welcome)),
        (FirstStep::Look, "Continue", Some(FirstStep::Name)),
        (FirstStep::Voice, "Continue", Some(FirstStep::Look)),
        (FirstStep::Ready, "Open the guide", Some(FirstStep::Voice)),
        (FirstStep::Host, "Create hub", None),
        (FirstStep::Join, "Join", None),
    ];
    for (step, last, before) in steps {
        let what = run.what(&format!("first run {step:?}"));
        run.fs.act(move |m| m.screen = Screen::FirstRun(FirstRunState { step, name_draft: String::new(), invite_draft: String::new(), bind: "127.0.0.1:0".into(), friends: false }));
        run.settle(3);
        if !run.reach(last, BUTTONS, true) {
            report.push(format!("FAIL {what}: {last:?} cannot be reached by touch: {}", run.whereabouts(last)));
        }
        if step != FirstStep::Host {
            run.paste_into_fields(&what, report);
        }
        // On Welcome the back key leaves the window, as the platform's back does.
        if step == FirstStep::Welcome {
            continue;
        }
        run.key(Key::Back);
        let now = run.fs.with(|m| match &m.screen {
            Screen::FirstRun(fr) => Some(fr.step),
            _ => None,
        });
        let want = match step {
            FirstStep::Host | FirstStep::Join => None,
            _ => before,
        };
        if now != want {
            report.push(format!("FAIL {what}: Back went to {now:?}, not {want:?}"));
        }
    }
}

/// A hub in every finished theme: the invite opened, everything in it is reached by touch
/// and by the wheel, the voice controls stay in the window, and the back key closes the
/// share form before it leaves the hub.
fn hub(size: (f32, f32), report: &mut Vec<String>) {
    let mut run = open(size);
    start_hub(&mut run);
    // FREESPEAK_THEME (ids, comma-separated) sweeps only those.
    let only = std::env::var("FREESPEAK_THEME").ok();
    for id in freespeak_ui::themes::FINISHED {
        if only.as_deref().is_some_and(|o| !o.split(',').any(|o| o.trim() == *id)) {
            continue;
        }
        let id2 = (*id).to_owned();
        run.fs.act(move |m| m.change_settings(|s| s.ui_theme = id2));
        run.settle(6);
        let what = run.what(id);
        for (way, touch) in [("touch", true), ("wheel", false)] {
            if !run.invite() {
                let names: Vec<_> = run.app.reader_view().into_iter()
                    .filter(|node| node.role == Role::Button || node.role == Role::Tab)
                    .filter_map(|node| node.name)
                    .collect();
                let theme = run.fs.with(|m| freespeak_ui::themes::current(m).id);
                report.push(format!("FAIL {what}: could not press Invite in {theme}: {names:?}"));
                break;
            }
            run.settle(3);
            run.press("Show a QR code for a phone on this Wi-Fi");
            if !run.reach("Revoke all invites", BUTTONS, touch) {
                report.push(format!("FAIL {what}: the invite's last button cannot be reached by {way}: {}", run.whereabouts("Revoke all invites")));
            }
            if let Some(mic) = run.el("mic o", &[Role::Button, Role::Switch, Role::Check]) {
                if run.shown(&mic).is_none() {
                    report.push(format!("FAIL {what}: the open invite pushed the microphone out of the window"));
                }
            }
            run.invite();
        }
        if run.el("Revoke all invites", BUTTONS).is_some() {
            report.push(format!("FAIL {what}: Invite did not close the invite"));
        }
        if *id == "tabletop" {
            if (run.fs.with(freespeak_ui::home::shown) && !run.press("Chat")) || !run.press("All messages") {
                report.push(format!("FAIL {what}: could not open All messages"));
            } else {
                if !run.invite() || run.el("Copy invite link", BUTTONS).is_none() {
                    report.push(format!("FAIL {what}: Invite is unavailable in All messages"));
                }
                run.invite();
                run.press("Back to the desk");
            }
        }
    }
    // The share form goes first, then the hub.
    run.fs.act(|m| m.change_settings(|s| s.ui_theme = "traditional".into()));
    run.settle(4);
    run.fs.act(|m| {
        if let Screen::Session(s) = &mut m.screen {
            // As Share screen opens it, with no screen to list (a test runner has none).
            s.share.dialog = Some(freespeak_ui::share::Dialog { gpus: Vec::new(), display: None, windows: Vec::new(), window: None, sound: false, to: None, system_picker: true });
        }
        m.dirty |= freespeak_ui::model::dirty::ALL;
    });
    run.settle(3);
    run.key(Key::Back);
    let (form, hub) = run.fs.with(|m| match &m.screen {
        Screen::Session(s) => (s.share.dialog.is_some(), true),
        _ => (false, false),
    });
    if form || !hub {
        report.push(format!("FAIL {}: Back with the share form open (form still open {form}, still in the hub {hub})", run.what("")));
    }
    // Escape never leaves a hub.
    run.key(Key::Escape);
    if !run.fs.with(|m| matches!(m.screen, Screen::Session(_))) {
        report.push(format!("FAIL {}: Escape left the hub", run.what("")));
    }
    run.fs.act(|m| m.leave_session());
    run.settle(3);
}

fn finish(report: Vec<String>) {
    println!("{}", report.join("\n"));
    let failed: Vec<&String> = report.iter().filter(|l| l.starts_with("FAIL")).collect();
    assert!(failed.is_empty(), "{} problems:\n{}", failed.len(), failed.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n"));
}

// One test runs the sizes one after the other: the window size and the language are the
// whole process's.
#[test]
fn every_screen_scrolls_closes_and_pastes_at_phone_and_small_sizes() {
    let mut report = Vec::new();
    for &size in SIZES {
        home_dialogs(size, &mut report);
        first_run(size, &mut report);
        hub(size, &mut report);
    }
    finish(report);
}

/// The owner's report: on a phone the hub's invite could not be scrolled. It sat in a strip
/// squeezed to a sliver by the ring and the chat; now it has room of its own and scrolls by
/// touch to its last button, with the voice bar still on screen.
#[test]
fn the_hub_invite_scrolls_by_touch_on_a_phone() {
    let mut report = Vec::new();
    let mut run = open((360.0, 640.0));
    start_hub(&mut run);
    assert!(run.invite());
    run.press("Show a QR code for a phone on this Wi-Fi");
    run.press("Show a code to type on a computer");
    let copy = run.el("Copy invite link", BUTTONS).expect("the invite is open");
    assert!(run.el("Invite link expiration", &[Role::ComboBox]).is_some(), "the invite has an expiration selector");
    let view = run.scroller(&copy).expect("the invite is in a scroll view");
    assert!(view.height() >= 150.0, "the invite has room to scroll in: {view:?}");
    assert!(run.reach("Revoke all invites", BUTTONS, true), "the last button is reached by touch");
    let mic = run.el("mic o", &[Role::Button, Role::Switch, Role::Check]).expect("the microphone");
    assert!(run.shown(&mic).is_some(), "the voice bar stays in the window: {:?}", mic.bounds());
    run.paste_into_fields("hub", &mut report);
    finish(report);
}
