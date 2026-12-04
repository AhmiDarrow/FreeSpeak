//! Running in the background while people game: global hotkeys, the tray's view of
//! voice, hide-to-tray and start-with-OS.
//!
//! The [`Bridge`] is shared by the UI thread and the hotkey thread. Mute, deafen and
//! push-to-talk go straight to the voice engine through a [`VoiceControl`], so they work
//! while the window is hidden. The tray icon itself is RemedyUI's (`App::tray_dyn`); the
//! UI reads [`Bridge::state`] to draw it.
//!
//! * Windows: hotkeys by polling `GetAsyncKeyState` (works while a fullscreen game has
//!   focus and never steals the key from the game), start-with-Windows via the user's Run key.
//! * Linux: hotkeys by polling `XQueryKeymap` (X11 only), start-with-OS via XDG autostart.

#![cfg_attr(target_os = "android", allow(dead_code, unused_imports))]

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use freespeak_core::voice::VoiceControl;

/// What the tray shows and the hotkeys act on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BgState {
    pub in_voice: bool,
    pub muted: bool,
    pub deafened: bool,
    pub room: Option<String>,
}

/// Global hotkey settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HotkeyConfig {
    pub enabled: bool,
    pub ptt: Option<Chord>,
    pub mute: Option<Chord>,
    pub deafen: Option<Chord>,
}

pub struct Bridge {
    state: Mutex<BgState>,
    control: Mutex<Option<VoiceControl>>,
    keys: Mutex<HotkeyConfig>,
    recording: AtomicBool,
    hidden: AtomicBool,
    quitting: AtomicBool,
    /// Bumped whenever the hotkey thread changed the state, so the UI can follow.
    changes: AtomicU64,
    started: OnceLock<()>,
    /// The platform shell asked for the window (a notification's Open).
    show_asked: AtomicBool,
}

static BRIDGE: OnceLock<Arc<Bridge>> = OnceLock::new();

/// Hands a verified update package to the system's installer (Android: the package
/// installer through the app's FileProvider). Installed by the platform shell.
pub type UpdateInstaller = fn(&std::path::Path) -> Result<(), String>;

static UPDATE_INSTALLER: OnceLock<UpdateInstaller> = OnceLock::new();

/// Installs the platform shell's update installer (once).
pub fn set_update_installer(f: UpdateInstaller) {
    let _ = UPDATE_INSTALLER.set(f);
}

/// Where a downloaded, verified update package waits for the system's installer, and the
/// installer to hand it to — on platforms whose updates are installed by the system
/// (Android), `None` elsewhere.
pub fn system_update_installer() -> Option<(std::path::PathBuf, UpdateInstaller)> {
    let f = *UPDATE_INSTALLER.get()?;
    let path = std::env::var_os("FREESPEAK_UPDATE_ANDROID_OUT").map(std::path::PathBuf::from)?;
    Some((path, f))
}

static PUT_AWAY: OnceLock<fn() -> bool> = OnceLock::new();

/// Installs the platform shell's way to show what was in front before FreeSpeak (once).
pub fn set_put_away(f: fn() -> bool) {
    let _ = PUT_AWAY.set(f);
}

/// Puts FreeSpeak out of sight, running as it was. False where there is no such thing: only
/// a phone's back does this.
pub fn put_away() -> bool {
    PUT_AWAY.get().is_some_and(|f| f())
}

/// Hands the running app to the background code, on its UI thread once the window is open.
/// On Android it asks for the microphone and for notifications, and lets a call keep voice
/// running out of sight ([`platform_voice_foreground`]).
pub fn attach(app: &remedy_ui::App) {
    #[cfg(target_os = "android")]
    voice_fg::attach(app);
    #[cfg(not(target_os = "android"))]
    let _ = app;
}

/// Runs on every model tick: on Android, tries again to keep voice running out of sight
/// when Android refused it a moment ago (a permission prompt had the app paused).
pub fn platform_tick() {
    #[cfg(target_os = "android")]
    voice_fg::pump();
}

/// A call started (true) or ended (false). Android keeps voice running while FreeSpeak is out
/// of sight as RemedyUI's foreground work (`App::start_foreground`), shown by a notification
/// with the call's state and Mute, Deafen and Quit; desktops keep running anyway.
pub fn platform_voice_foreground(active: bool) {
    #[cfg(target_os = "android")]
    voice_fg::set(active);
    #[cfg(not(target_os = "android"))]
    let _ = active;
}

/// FreeSpeak is in a hub or hosts one (true), or not. Android keeps it connected for messages
/// while it is out of sight, without the microphone, which only a call has; desktops keep
/// running anyway.
pub fn platform_connected(on: bool) {
    #[cfg(target_os = "android")]
    voice_fg::connected(on);
    #[cfg(not(target_os = "android"))]
    let _ = on;
}

/// What the person did with one of FreeSpeak's notifications, if it was the voice
/// notification's button (true when handled here).
pub fn voice_notification(id: u64, response: &remedy_ui::host::NotificationResponse) -> bool {
    #[cfg(target_os = "android")]
    {
        voice_fg::respond(id, response)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (id, response);
        false
    }
}

/// The voice state (in voice, muted, deafened, room) changed.
fn platform_changed(b: &Bridge) {
    #[cfg(target_os = "android")]
    voice_fg::refresh();
    let _ = b;
}

/// Android: FreeSpeak keeps running out of sight as RemedyUI foreground work, with a
/// notification that follows it. A call is microphone and media playback; a hub with no call
/// is only data, so Android lets FreeSpeak hear nothing.
#[cfg(target_os = "android")]
mod voice_fg {
    use std::cell::{Cell, RefCell};
    use std::time::{Duration, Instant};

    use remedy_ui::host::{ForegroundKind, ForegroundTask, Notification, NotificationResponse, Permission};

    use crate::lang::t;

    /// The voice notification's id (messages and "still running" use 1 and 2, in `app.rs`).
    const NOTE_VOICE: u64 = 3;
    const ACT_MUTE: &str = "mute";
    const ACT_DEAFEN: &str = "deafen";
    const ACT_QUIT: &str = "quit";
    /// Android refuses microphone work while a permission prompt has the app paused: the
    /// start is tried again this often, up to this many times.
    const RETRY: Duration = Duration::from_millis(500);
    const TRIES: u32 = 24;

    #[derive(Clone, Copy)]
    struct Fg {
        /// A call is on.
        call: bool,
        /// In a hub, or hosting one.
        hub: bool,
        /// Android runs it.
        up: bool,
        /// A start is on its way.
        asking: bool,
        /// The call's state changed while a start was on its way.
        stale: bool,
        /// Starts refused since the call began (or Android last ended the work).
        tries: u32,
        /// When the next try may go.
        next: Option<Instant>,
    }

    const IDLE: Fg = Fg { call: false, hub: false, up: false, asking: false, stale: false, tries: 0, next: None };

    impl Fg {
        /// The work should run.
        fn wanted(self) -> bool {
            self.call || self.hub
        }
    }

    thread_local! {
        /// The running app, on its UI thread.
        static SHELL: RefCell<Option<remedy_ui::App>> = const { RefCell::new(None) };
        static FG: Cell<Fg> = const { Cell::new(IDLE) };
    }

    fn app() -> Option<remedy_ui::App> {
        SHELL.with(|s| s.borrow().clone())
    }

    fn edit(f: impl FnOnce(&mut Fg)) -> Fg {
        FG.with(|c| {
            let mut v = c.get();
            f(&mut v);
            c.set(v);
            v
        })
    }

    pub(super) fn attach(app: &remedy_ui::App) {
        SHELL.with(|s| *s.borrow_mut() = Some(app.clone()));
        // One prompt after the other: Android shows one at a time.
        let a = app.clone();
        app.request_permission(Permission::Microphone, move |_| {
            a.request_permission(Permission::Notifications, |_| {});
        });
        app.on_foreground_stopped(|why| {
            remedy_ui::android::log(&format!("FreeSpeak: voice out of sight stopped: {why}"));
            edit(|v| {
                v.up = false;
                v.asking = false;
                v.tries = 0;
                v.next = None;
            });
        });
    }

    pub(super) fn set(active: bool) {
        change(|v| v.call = active);
    }

    pub(super) fn connected(on: bool) {
        if FG.with(Cell::get).hub != on {
            change(|v| v.hub = on);
        }
    }

    /// Starts, changes or ends the work for what is on now. Starting again while it runs
    /// changes its kinds: leaving a call gives the microphone back at once.
    fn change(f: impl FnOnce(&mut Fg)) {
        let v = edit(|v| {
            f(v);
            let on = v.wanted();
            *v = Fg { call: v.call, hub: v.hub, up: on && v.up, asking: on && v.asking, ..IDLE };
        });
        if v.asking {
            edit(|v| v.stale = true);
        } else if v.wanted() {
            start();
        } else if let Some(app) = app() {
            app.stop_foreground();
        }
    }

    pub(super) fn pump() {
        let v = FG.with(Cell::get);
        if !v.wanted() || v.up || v.asking || v.tries >= TRIES || v.next.is_some_and(|t| Instant::now() < t) {
            return;
        }
        start();
    }

    pub(super) fn refresh() {
        let v = FG.with(Cell::get);
        if v.asking {
            edit(|v| v.stale = true);
        } else if v.wanted() && v.up {
            // Starting again while it runs changes its notification.
            start();
        }
    }

    pub(super) fn respond(id: u64, response: &NotificationResponse) -> bool {
        if id != NOTE_VOICE {
            return false;
        }
        let b = super::bridge();
        match response {
            NotificationResponse::Action(a) if a == ACT_MUTE => b.toggle_mute(),
            NotificationResponse::Action(a) if a == ACT_DEAFEN => b.toggle_deafen(),
            NotificationResponse::Action(a) if a == ACT_QUIT => b.quit(),
            // Pressing it brings the window forward, as any of FreeSpeak's notifications.
            _ => return false,
        }
        true
    }

    /// The call's notification: the tray's tip (room, muted, deafened) and its buttons.
    fn notification() -> Notification {
        let b = super::bridge();
        let st = b.state();
        let mark = |on: bool, s: &str| if on { format!("\u{2713} {s}") } else { s.to_owned() };
        let n = if FG.with(Cell::get).call {
            Notification::new(NOTE_VOICE, super::tip_text(&b), String::new())
                .action(ACT_MUTE, mark(st.muted, t("Mute mic")))
                .action(ACT_DEAFEN, mark(st.deafened, t("Deafen")))
        } else {
            Notification::new(NOTE_VOICE, "FreeSpeak", t("Connected for messages. The microphone is off."))
        };
        let n = n.action(ACT_QUIT, t("Quit FreeSpeak")).silent(true);
        match crate::icon::image(64) {
            Some(icon) => n.icon(icon),
            None => n,
        }
    }

    fn start() {
        let Some(app) = app() else { return };
        edit(|v| {
            v.asking = true;
            v.stale = false;
        });
        let task = if FG.with(Cell::get).call {
            ForegroundTask::new(ForegroundKind::Microphone, notification()).kind(ForegroundKind::MediaPlayback)
        } else {
            ForegroundTask::new(ForegroundKind::DataSync, notification())
        };
        app.start_foreground(task, |done| {
            let v = edit(|v| {
                v.asking = false;
                match &done {
                    Ok(()) => {
                        v.up = v.wanted();
                        v.tries = 0;
                    }
                    Err(_) => {
                        v.up = false;
                        v.tries += 1;
                        v.next = Some(Instant::now() + RETRY);
                    }
                }
            });
            match done {
                // What is on changed while it started.
                _ if v.wanted() && v.stale => start(),
                Ok(()) if !v.wanted() => {
                    if let Some(app) = self::app() {
                        app.stop_foreground();
                    }
                }
                Ok(()) => {}
                Err(e) if v.tries == 1 || v.tries == TRIES => {
                    let end = if v.tries == TRIES { ", giving up" } else { "" };
                    remedy_ui::android::log(&format!("FreeSpeak: voice out of sight refused: {}{end}", e.reason));
                }
                Err(_) => {}
            }
        });
    }
}

/// The process-wide bridge.
pub fn bridge() -> Arc<Bridge> {
    BRIDGE
        .get_or_init(|| {
            Arc::new(Bridge {
                state: Mutex::new(BgState::default()),
                control: Mutex::new(None),
                keys: Mutex::new(HotkeyConfig::default()),
                recording: AtomicBool::new(false),
                hidden: AtomicBool::new(false),
                quitting: AtomicBool::new(false),
                changes: AtomicU64::new(0),
                started: OnceLock::new(),
                show_asked: AtomicBool::new(false),
            })
        })
        .clone()
}

impl Bridge {
    /// Starts the hotkey thread (once).
    pub fn start(self: &Arc<Self>) {
        if self.started.set(()).is_err() {
            return;
        }
        #[cfg(any(windows, target_os = "linux"))]
        {
            let me = self.clone();
            let _ = std::thread::Builder::new().name("global-hotkeys".into()).spawn(move || hotkey_loop(me));
        }
    }

    pub fn is_hidden(&self) -> bool {
        self.hidden.load(Ordering::SeqCst)
    }

    pub fn set_hidden(&self, on: bool) {
        self.hidden.store(on, Ordering::SeqCst);
    }

    pub fn is_quitting(&self) -> bool {
        self.quitting.load(Ordering::SeqCst)
    }

    pub fn set_quitting(&self) {
        self.quitting.store(true, Ordering::SeqCst);
    }

    /// Quit for real (a notification's Quit): the window leaves voice and closes on its
    /// next tick.
    pub fn quit(&self) {
        self.set_quitting();
        self.changes.fetch_add(1, Ordering::SeqCst);
    }

    /// Bring the window to the front on its next tick.
    pub fn show(&self) {
        self.show_asked.store(true, Ordering::SeqCst);
    }

    /// Whether the window was asked for since the last call.
    pub fn take_show(&self) -> bool {
        self.show_asked.swap(false, Ordering::SeqCst)
    }

    pub fn state(&self) -> BgState {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// How many times the hotkeys changed the state so far.
    pub fn changes(&self) -> u64 {
        self.changes.load(Ordering::SeqCst)
    }

    /// Called by the UI with what it shows.
    /// True when the state changed (the tray's menu and tip follow it).
    pub fn sync(&self, st: BgState, control: Option<VoiceControl>) -> bool {
        let changed = {
            let mut cur = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let changed = *cur != st;
            *cur = st;
            changed
        };
        *self.control.lock().unwrap_or_else(|e| e.into_inner()) = control;
        if changed {
            platform_changed(self);
        }
        changed
    }

    /// The UI toggled mute/deafen itself.
    pub fn set_flags(&self, muted: bool, deafened: bool) {
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.muted = muted;
            st.deafened = deafened;
        }
        platform_changed(self);
    }

    pub fn set_recording(&self, on: bool) {
        self.recording.store(on, Ordering::Relaxed);
    }

    pub fn recording(&self) -> bool {
        self.recording.load(Ordering::Relaxed)
    }

    pub fn set_hotkeys(&self, cfg: HotkeyConfig) {
        *self.keys.lock().unwrap_or_else(|e| e.into_inner()) = cfg;
    }

    pub fn toggle_mute(&self) {
        let ctl = self.control.lock().ok().and_then(|c| c.clone());
        let Some(ctl) = ctl else { return };
        let on = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.muted = !st.muted;
            st.muted
        };
        ctl.set_mute(on);
        self.changes.fetch_add(1, Ordering::SeqCst);
        platform_changed(self);
    }

    pub fn toggle_deafen(&self) {
        let ctl = self.control.lock().ok().and_then(|c| c.clone());
        let Some(ctl) = ctl else { return };
        let on = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.deafened = !st.deafened;
            st.deafened
        };
        ctl.set_deafen(on);
        self.changes.fetch_add(1, Ordering::SeqCst);
        platform_changed(self);
    }

    fn set_ptt(&self, down: bool) {
        if let Some(ctl) = self.control.lock().ok().and_then(|c| c.clone()) {
            ctl.set_ptt(down);
        }
    }
}

#[cfg(test)]
pub(crate) fn lock_bridge() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------- hotkeys

/// A key with optional modifiers, for example `Ctrl+Shift+M` or `Mouse4`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: Key,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Digit(u8),
    F(u8),
    Space,
    Tab,
    Grave,
    CapsLock,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Pause,
    ScrollLock,
    Mouse4,
    Mouse5,
    MouseMiddle,
    /// A modifier on its own, e.g. "Ctrl" for push-to-talk.
    Ctrl,
    Shift,
    Alt,
}

impl Chord {
    /// Parse "Ctrl+Shift+M", "Mouse4", "F13", "`". Empty means off.
    pub fn parse(s: &str) -> Option<Chord> {
        let parts: Vec<String> = s
            .split('+')
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .collect();
        let (last, mods) = parts.split_last()?;
        let mut c = Chord {
            ctrl: false,
            shift: false,
            alt: false,
            key: Key::Space,
        };
        for m in mods {
            match m.as_str() {
                "ctrl" | "control" => c.ctrl = true,
                "shift" => c.shift = true,
                "alt" | "option" => c.alt = true,
                _ => return None,
            }
        }
        c.key = match last.as_str() {
            "ctrl" | "control" => Key::Ctrl,
            "shift" => Key::Shift,
            "alt" | "option" => Key::Alt,
            "space" => Key::Space,
            "tab" => Key::Tab,
            "`" | "grave" | "backquote" | "backtick" => Key::Grave,
            "capslock" | "caps" => Key::CapsLock,
            "insert" | "ins" => Key::Insert,
            "home" => Key::Home,
            "end" => Key::End,
            "pageup" | "pgup" => Key::PageUp,
            "pagedown" | "pgdn" => Key::PageDown,
            "pause" => Key::Pause,
            "scrolllock" => Key::ScrollLock,
            "mouse4" | "xbutton1" | "back" => Key::Mouse4,
            "mouse5" | "xbutton2" | "forward" => Key::Mouse5,
            "mouse3" | "mousemiddle" | "middle" => Key::MouseMiddle,
            k if k.len() == 1 => {
                let ch = k.chars().next()?;
                if ch.is_ascii_lowercase() {
                    Key::Char(ch.to_ascii_uppercase())
                } else if ch.is_ascii_digit() {
                    Key::Digit(ch as u8 - b'0')
                } else {
                    return None;
                }
            }
            k if k.starts_with('f') => {
                let n: u8 = k[1..].parse().ok()?;
                if (1..=24).contains(&n) {
                    Key::F(n)
                } else {
                    return None;
                }
            }
            _ => return None,
        };
        Some(c)
    }
}

/// Build the hotkey config from settings strings.
pub fn hotkeys_from(enabled: bool, ptt: &str, mute: &str, deafen: &str) -> HotkeyConfig {
    HotkeyConfig {
        enabled,
        ptt: Chord::parse(ptt),
        mute: Chord::parse(mute),
        deafen: Chord::parse(deafen),
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn hotkey_loop(b: Arc<Bridge>) {
    let Some(mut kb) = keys::Keyboard::open() else {
        return;
    };
    let mut ptt_was = false;
    let mut mute_was = false;
    let mut deafen_was = false;
    loop {
        let cfg = b.keys.lock().map(|k| k.clone()).unwrap_or_default();
        let in_voice = b.state.lock().map(|s| s.in_voice).unwrap_or(false);
        if !cfg.enabled || !in_voice || b.recording() {
            if ptt_was {
                b.set_ptt(false);
                ptt_was = false;
            }
            std::thread::sleep(Duration::from_millis(250));
            continue;
        }
        kb.refresh();
        let down = |c: &Option<Chord>| c.as_ref().is_some_and(|c| kb.chord_down(c));
        let ptt = down(&cfg.ptt);
        if ptt != ptt_was {
            b.set_ptt(ptt);
            ptt_was = ptt;
        }
        let m = down(&cfg.mute);
        if m && !mute_was {
            b.toggle_mute();
        }
        mute_was = m;
        let d = down(&cfg.deafen);
        if d && !deafen_was {
            b.toggle_deafen();
        }
        deafen_was = d;
        std::thread::sleep(Duration::from_millis(15));
    }
}

#[cfg(windows)]
mod keys {
    use super::{Chord, Key};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    pub struct Keyboard;

    impl Keyboard {
        pub fn open() -> Option<Self> {
            Some(Keyboard)
        }
        pub fn refresh(&mut self) {}

        fn down(vk: u16) -> bool {
            // SAFETY: plain Win32 call. High bit = currently down. This reads
            // the key state without hooking or consuming the key, so the
            // game still gets it.
            (unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000) != 0
        }

        pub fn chord_down(&self, c: &Chord) -> bool {
            if c.ctrl && !Self::down(VK_CONTROL) {
                return false;
            }
            if c.shift && !Self::down(VK_SHIFT) {
                return false;
            }
            if c.alt && !Self::down(VK_MENU) {
                return false;
            }
            let vk: u16 = match c.key {
                Key::Char(ch) => ch as u16,
                Key::Digit(d) => b'0' as u16 + d as u16,
                Key::F(n) => VK_F1 + (n as u16 - 1),
                Key::Space => VK_SPACE,
                Key::Tab => VK_TAB,
                Key::Grave => VK_OEM_3,
                Key::CapsLock => VK_CAPITAL,
                Key::Insert => VK_INSERT,
                Key::Home => VK_HOME,
                Key::End => VK_END,
                Key::PageUp => VK_PRIOR,
                Key::PageDown => VK_NEXT,
                Key::Pause => VK_PAUSE,
                Key::ScrollLock => VK_SCROLL,
                Key::Mouse4 => VK_XBUTTON1,
                Key::Mouse5 => VK_XBUTTON2,
                Key::MouseMiddle => VK_MBUTTON,
                Key::Ctrl => VK_CONTROL,
                Key::Shift => VK_SHIFT,
                Key::Alt => VK_MENU,
            };
            Self::down(vk)
        }
    }
}

#[cfg(target_os = "linux")]
mod keys {
    use super::{Chord, Key};
    use std::os::raw::c_char;
    use x11_dl::xlib;

    /// X11 only (also sees keys typed into XWayland apps). On a pure
    /// Wayland session there is no global key access, so this returns None.
    pub struct Keyboard {
        x: xlib::Xlib,
        display: *mut xlib::Display,
        map: [c_char; 32],
    }

    // SAFETY: the display connection is used only by the hotkey thread.
    unsafe impl Send for Keyboard {}

    impl Keyboard {
        pub fn open() -> Option<Self> {
            let x = xlib::Xlib::open().ok()?;
            // SAFETY: null = $DISPLAY; checked for null below.
            let display = unsafe { (x.XOpenDisplay)(std::ptr::null()) };
            if display.is_null() {
                return None;
            }
            Some(Keyboard {
                x,
                display,
                map: [0; 32],
            })
        }

        pub fn refresh(&mut self) {
            // SAFETY: valid display; map is 32 bytes as Xlib requires.
            unsafe {
                (self.x.XQueryKeymap)(self.display, self.map.as_mut_ptr());
            }
        }

        fn sym_down(&self, sym: u64) -> bool {
            // SAFETY: valid display.
            let code = unsafe { (self.x.XKeysymToKeycode)(self.display, sym) } as usize;
            if code == 0 {
                return false;
            }
            (self.map[code / 8] as u8 >> (code % 8)) & 1 == 1
        }

        fn any(&self, syms: &[u64]) -> bool {
            syms.iter().any(|s| self.sym_down(*s))
        }

        pub fn chord_down(&self, c: &Chord) -> bool {
            const CTRL: [u64; 2] = [0xffe3, 0xffe4];
            const SHIFT: [u64; 2] = [0xffe1, 0xffe2];
            const ALT: [u64; 2] = [0xffe9, 0xffea];
            if c.ctrl && !self.any(&CTRL) {
                return false;
            }
            if c.shift && !self.any(&SHIFT) {
                return false;
            }
            if c.alt && !self.any(&ALT) {
                return false;
            }
            let sym: u64 = match c.key {
                Key::Char(ch) => ch.to_ascii_lowercase() as u64,
                Key::Digit(d) => b'0' as u64 + d as u64,
                Key::F(n) => 0xffbe + (n as u64 - 1),
                Key::Space => 0x20,
                Key::Tab => 0xff09,
                Key::Grave => 0x60,
                Key::CapsLock => 0xffe5,
                Key::Insert => 0xff63,
                Key::Home => 0xff50,
                Key::End => 0xff57,
                Key::PageUp => 0xff55,
                Key::PageDown => 0xff56,
                Key::Pause => 0xff13,
                Key::ScrollLock => 0xff14,
                Key::Ctrl => return self.any(&CTRL),
                Key::Shift => return self.any(&SHIFT),
                Key::Alt => return self.any(&ALT),
                // Mouse side buttons are not visible to XQueryKeymap.
                Key::Mouse4 | Key::Mouse5 | Key::MouseMiddle => return false,
            };
            self.sym_down(sym)
        }
    }
}

// ----------------------------------------------------------- start with OS

/// The program to start again: the AppImage file itself when running from one (the running
/// binary sits in a temporary mount that is gone once FreeSpeak closes).
pub fn relaunch_exe() -> std::io::Result<std::path::PathBuf> {
    match std::env::var_os("APPIMAGE").map(std::path::PathBuf::from).filter(|p| p.is_file()) {
        Some(appimage) => Ok(appimage),
        None => std::env::current_exe(),
    }
}

/// The `--data DIR` this process was started with, so a relaunch opens the same data folder
/// (a portable install's own), as the updater's relaunch does.
pub fn relaunch_data_arg() -> Option<String> {
    // Absolute: at sign-in the working folder differs, and a relative `--data data` would
    // open an empty folder and a new identity.
    data_arg_from(std::env::args().skip(1)).map(|v| {
        std::path::absolute(&v).map(|p| p.to_string_lossy().into_owned()).unwrap_or(v)
    })
}

fn data_arg_from(args: impl IntoIterator<Item = String>) -> Option<String> {
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let v = if a == "--data" { it.next() } else { a.strip_prefix("--data=").map(str::to_owned) };
        if let Some(v) = v {
            return Some(v).filter(|v| !v.is_empty() && !v.chars().any(char::is_control));
        }
    }
    None
}

/// Turn start-at-sign-in on or off for this user.
pub fn set_start_with_os(on: bool) -> std::io::Result<()> {
    let exe = relaunch_exe()?;
    let data = relaunch_data_arg();
    #[cfg(windows)]
    {
        win::set_run_key(on, &exe, data.as_deref())
    }
    #[cfg(target_os = "linux")]
    {
        let dir = std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config"))
            })
            .ok_or_else(|| std::io::Error::other("no HOME"))?
            .join("autostart");
        let file = dir.join("freespeak.desktop");
        if on {
            let exe = desktop_exec_arg(&exe.to_string_lossy()).ok_or_else(|| {
                std::io::Error::other("the program's path cannot be written into an autostart file")
            })?;
            let data = match data.as_deref().map(desktop_exec_arg) {
                Some(Some(d)) => format!(" --data {d}"),
                Some(None) => return Err(std::io::Error::other("the data folder's path cannot be written into an autostart file")),
                None => String::new(),
            };
            std::fs::create_dir_all(&dir)?;
            std::fs::write(
                &file,
                format!(
                    "[Desktop Entry]\nType=Application\nName=FreeSpeak\nExec={exe}{data} --minimized\nX-GNOME-Autostart-enabled=true\n"
                ),
            )?;
        } else if file.exists() {
            std::fs::remove_file(&file)?;
        }
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (on, exe, data);
        Err(std::io::Error::other(
            "start at sign-in is not supported on this OS yet",
        ))
    }
}

pub fn tip_text(b: &Bridge) -> String {
    let st = b.state();
    let mut t = String::from("FreeSpeak");
    if let Some(r) = &st.room {
        t.push_str(&format!(" — {r}"));
    }
    if st.muted {
        t.push_str(crate::lang::t(" (muted)"));
    }
    if st.deafened {
        t.push_str(crate::lang::t(" (deafened)"));
    }
    t
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn set_run_key(on: bool, exe: &std::path::Path, data: Option<&str>) -> std::io::Result<()> {
        let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
        let name = wide("FreeSpeak");
        // A Windows path cannot hold `"`, so quoting keeps it one argument; trailing
        // backslashes are doubled so they do not escape the closing quote.
        let data = data
            .filter(|d| !d.contains('"'))
            .map(|d| format!(" --data \"{d}{}\"", "\\".repeat(d.len() - d.trim_end_matches('\\').len())))
            .unwrap_or_default();
        // SAFETY: NUL-terminated wide strings; data length in bytes.
        let rc = unsafe {
            if on {
                let val = wide(&format!("\"{}\"{data} --minimized", exe.display()));
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    name.as_ptr(),
                    REG_SZ,
                    val.as_ptr().cast(),
                    (val.len() * 2) as u32,
                )
            } else {
                let rc = RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr());
                // Already absent is fine.
                if rc == 2 {
                    0
                } else {
                    rc
                }
            }
        };
        if rc == 0 {
            Ok(())
        } else {
            Err(std::io::Error::from_raw_os_error(rc as i32))
        }
    }
}

/// A program path as one argument of a desktop entry's `Exec=` line.
///
/// The Desktop Entry spec escapes twice: inside the double quotes `"`,
/// `` ` ``, `$` and `\` take a backslash, and then the whole value is a
/// string where every `\` is written `\\`. A `%` is a field code, so it is
/// written `%%`. A path with a line break or other control character cannot
/// be written at all, and gives `None`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn desktop_exec_arg(path: &str) -> Option<String> {
    if path.chars().any(char::is_control) {
        return None;
    }
    let mut out = String::from("\"");
    for c in path.chars() {
        match c {
            '"' | '`' | '$' => {
                out.push_str("\\\\");
                out.push(c);
            }
            '\\' => out.push_str("\\\\\\\\"),
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out.push('"');
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_autostart_path_cannot_break_out_of_its_quotes() {
        assert_eq!(desktop_exec_arg("/opt/Free Speak/freespeak").unwrap(), "\"/opt/Free Speak/freespeak\"");
        // A quote, `$( )` or a backtick stays part of the path.
        assert_eq!(desktop_exec_arg("/a\"b").unwrap(), r#""/a\\"b""#);
        assert_eq!(desktop_exec_arg("/a$(x)`y`").unwrap(), r#""/a\\$(x)\\`y\\`""#);
        assert_eq!(desktop_exec_arg("/a\\b").unwrap(), r#""/a\\\\b""#);
        assert_eq!(desktop_exec_arg("/100%/f").unwrap(), "\"/100%%/f\"");
        // A line break would start a new key in the file.
        assert_eq!(desktop_exec_arg("/a\nExec=evil"), None);
    }

    #[test]
    fn a_relaunch_keeps_the_data_folder() {
        let s = |v: &[&str]| v.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        assert_eq!(data_arg_from(s(&["--minimized", "--data", "D:\\fs"])).as_deref(), Some("D:\\fs"));
        assert_eq!(data_arg_from(s(&["--data=/p/data"])).as_deref(), Some("/p/data"));
        assert_eq!(data_arg_from(s(&["--minimized"])), None);
        assert_eq!(data_arg_from(s(&["--data", "/a\nExec=evil"])), None);
    }

    #[test]
    fn chords_parse() {
        let c = Chord::parse("Ctrl+Shift+M").unwrap();
        assert!(c.ctrl && c.shift && !c.alt);
        assert_eq!(c.key, Key::Char('M'));
        assert_eq!(Chord::parse("mouse4").unwrap().key, Key::Mouse4);
        assert_eq!(Chord::parse("F13").unwrap().key, Key::F(13));
        assert_eq!(Chord::parse("`").unwrap().key, Key::Grave);
        assert_eq!(Chord::parse("Ctrl").unwrap().key, Key::Ctrl);
        assert_eq!(Chord::parse("7").unwrap().key, Key::Digit(7));
        assert!(Chord::parse("").is_none());
        assert!(Chord::parse("Hyper+X").is_none());
        assert!(Chord::parse("F99").is_none());
    }


    #[test]
    fn tray_actions_drive_voice_without_the_ui() {
        let _guard = lock_bridge();
        let b = bridge();
        let sent = Arc::new(Mutex::new(Vec::new()));
        let s2 = sent.clone();
        let ctl = VoiceControl::new(move |c| {
            let tag = match c {
                freespeak_core::voice::VoiceCmd::SetMute(on) => format!("mute={on}"),
                freespeak_core::voice::VoiceCmd::SetDeafen(on) => format!("deafen={on}"),
                freespeak_core::voice::VoiceCmd::SetPtt(on) => format!("ptt={on}"),
                _ => "other".into(),
            };
            s2.lock().unwrap().push(tag);
            true
        });
        b.sync(
            BgState {
                in_voice: true,
                muted: false,
                deafened: false,
                room: Some("General".into()),
            },
            Some(ctl),
        );
        b.toggle_mute();
        b.toggle_deafen();
        b.toggle_mute();
        b.set_ptt(true);
        assert_eq!(
            *sent.lock().unwrap(),
            vec!["mute=true", "deafen=true", "mute=false", "ptt=true"]
        );
        let st = b.state();
        assert!(!st.muted && st.deafened);
        // Leaving voice drops the control: tray actions become no-ops.
        b.sync(BgState::default(), None);
        b.toggle_mute();
        assert_eq!(sent.lock().unwrap().len(), 4);
    }
}
