//! The model as the views see it: one shared [`Model`] behind a handle that is cheap to
//! clone, and a signal per part of the window that its views follow. An action changes the
//! model through [`Fs::act`]; what it marked changed ([`model::dirty`]) bumps the matching
//! signals, so only the views that read them update. A timer on the UI thread drains the
//! session's channels ([`Fs::start_ticking`]).

use std::cell::{Ref, RefCell};
use std::rc::Rc;
use std::time::Duration;

use remedy_ui::reactive::Signal;
use remedy_ui::App;

use crate::model::{dirty, Model, Screen};

/// One counter per part of the window: bumped when that part has something new.
#[derive(Clone, Copy, Debug)]
pub struct Revs {
    pub screen: Signal<u64>,
    pub chat: Signal<u64>,
    pub members: Signal<u64>,
    pub rooms: Signal<u64>,
    pub voice: Signal<u64>,
    pub share: Signal<u64>,
    pub home: Signal<u64>,
    pub bands: Signal<u64>,
    pub settings: Signal<u64>,
    pub compose: Signal<u64>,
    /// The window asked to come forward or the app to quit (`wants_front`, `wants_quit`).
    pub window: Signal<u64>,
    /// A plugin's panel or the plugins' list.
    pub plugins: Signal<u64>,
}

impl Revs {
    fn new() -> Self {
        Revs {
            screen: Signal::new(0),
            chat: Signal::new(0),
            members: Signal::new(0),
            rooms: Signal::new(0),
            voice: Signal::new(0),
            share: Signal::new(0),
            home: Signal::new(0),
            bands: Signal::new(0),
            settings: Signal::new(0),
            compose: Signal::new(0),
            window: Signal::new(0),
            plugins: Signal::new(0),
        }
    }
}

/// What the window shows over the screens: Settings, the guide, or finding messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay {
    Nook,
    None,
    Settings,
    HubSettings([u8; 16]),
    Help,
    Find,
    QuickSwitch,
    CatchUp,
    /// A plugin's panel (`Model::plugins.open` says which).
    Plugin,
}

/// FreeSpeak's state, shared by every view of the window. Cheap to clone.
#[derive(Clone)]
pub struct Fs {
    model: Rc<RefCell<Model>>,
    pub revs: Revs,
    /// Settings or the guide over the current screen.
    pub overlay: Signal<Overlay>,
    pub(crate) nook: crate::nook::Home,
    pub unread_jump: Signal<Option<freespeak_core::bots::MessageId>>,
    /// The window's width in logical pixels: narrow windows (a phone) fold the session's
    /// rooms and members into a drawer.
    pub width: Signal<f32>,
    /// The window's height in logical pixels, for parts that must leave room for the rest.
    pub height: Signal<f32>,
    /// The rooms drawer of a narrow window is open.
    pub rooms_open: Signal<bool>,
    /// The rail was opened in a phone's window, where Clean starts it folded.
    pub rail_open: Signal<bool>,
    pub nodes_detached: Signal<bool>,
    /// The height of a session's middle column (strip, ring or stage, chat and voice bar):
    /// the ring and the stage take their part of it.
    pub room_height: Signal<f32>,
    pub share_stage_percent: Signal<f32>,
    /// How tall the safety and invite panels under the strip are now: the ring leaves them
    /// that much of the room.
    pub strip_panels: Signal<f32>,
    /// Why the person's own backdrop effect is not drawn (empty: nothing is wrong).
    pub backdrop_problem: Signal<String>,
    /// The app, once the window is open (for timers, the clipboard, dialogs, the tray).
    app: Rc<RefCell<Option<App>>>,
}

impl std::fmt::Debug for Fs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Fs")
    }
}

impl Fs {
    /// The views' handle on `model`.
    pub fn new(model: Model) -> Self {
        let share_stage_percent = Signal::new(f32::from(model.settings.share_stage_percent));
        Fs {
            nook: crate::nook::Home::open(&model.data_dir),
            model: Rc::new(RefCell::new(model)),
            revs: Revs::new(),
            overlay: Signal::new(Overlay::None),
            unread_jump: Signal::new(None),
            width: Signal::new(1080.0),
            height: Signal::new(760.0),
            rooms_open: Signal::new(false),
            rail_open: Signal::new(false),
            nodes_detached: Signal::new(false),
            room_height: Signal::new(650.0),
            share_stage_percent,
            strip_panels: Signal::new(0.0),
            backdrop_problem: Signal::new(String::new()),
            app: Rc::new(RefCell::new(None)),
        }
    }

    /// The model, to read.
    pub fn get(&self) -> Ref<'_, Model> {
        self.model.borrow()
    }

    /// Reads the model with `f`.
    pub fn with<T>(&self, f: impl FnOnce(&Model) -> T) -> T {
        f(&self.model.borrow())
    }

    /// Something the person did: changes the model with `f`, then has every view look
    /// again (an action can touch any part of the window; views compare and keep what is
    /// the same).
    pub fn act<T>(&self, f: impl FnOnce(&mut Model) -> T) -> T {
        self.act_on(dirty::ALL, f)
    }

    /// Changes the model with `f`; the views of `bits`, and whatever `f` marked, look again.
    pub fn act_on<T>(&self, bits: u32, f: impl FnOnce(&mut Model) -> T) -> T {
        let out = {
            let mut m = self.model.borrow_mut();
            let before = m.screen_kind();
            let out = f(&mut m);
            m.dirty |= bits;
            if m.screen_kind() != before {
                m.dirty |= dirty::ALL;
            }
            out
        };
        self.flush();
        out
    }

    /// Bumps the signals of every part marked changed.
    pub fn flush(&self) {
        let (bits, copy) = {
            let mut m = self.model.borrow_mut();
            (std::mem::take(&mut m.dirty), m.copy_text.take())
        };
        if let Some(text) = copy {
            if let Some(app) = self.app() {
                app.copy(text, false);
            }
        }
        if bits == 0 {
            return;
        }
        let r = &self.revs;
        let pairs = [
            (dirty::SCREEN, r.screen),
            (dirty::CHAT, r.chat),
            (dirty::MEMBERS, r.members),
            (dirty::ROOMS, r.rooms),
            (dirty::VOICE, r.voice),
            (dirty::SHARE, r.share),
            (dirty::HOME, r.home),
            (dirty::BANDS, r.bands),
            (dirty::SETTINGS, r.settings),
            (dirty::COMPOSE, r.compose),
            (dirty::WINDOW, r.window),
            (dirty::PLUGINS, r.plugins),
        ];
        remedy_ui::reactive::batch(|| {
            for (bit, sig) in pairs {
                if bits & bit != 0 {
                    sig.update(|v| *v += 1);
                }
            }
        });
    }

    /// The app, once the window is open.
    pub fn app(&self) -> Option<App> {
        self.app.borrow().clone()
    }

    /// Remembers the app for timers, the clipboard and dialogs.
    pub fn set_app(&self, app: &App) {
        *self.app.borrow_mut() = Some(app.clone());
    }

    /// Runs the model's work on a timer: often while a session or a background host is
    /// running (voice levels, chat, shares), rarely otherwise (friends coming online).
    pub fn start_ticking(&self, app: &App) {
        self.set_app(app);
        let fs = self.clone();
        let app2 = app.clone();
        app.after(Duration::from_millis(1), move || tick_loop(fs, app2));
    }
}

fn tick_loop(fs: Fs, app: App) {
    let (busy, unseen) = fs.act_on(0, |m| {
        m.tick();
        (m.busy(), cfg!(target_os = "android") && !m.focused)
    });
    // Hidden in the tray (or, on Android, another app in front), nothing on screen needs the
    // fast ticks: messages and friends are picked up every two seconds, as the egui build did
    // (voice runs on its own threads).
    let next = if unseen || crate::background::bridge().is_hidden() {
        Duration::from_secs(2)
    } else if busy {
        Duration::from_millis(30)
    } else {
        Duration::from_millis(500)
    };
    let app2 = app.clone();
    app.after(next, move || tick_loop(fs, app2));
}

impl Model {
    /// Which screen, without what is on it: a change of screen redraws everything.
    pub fn screen_kind(&self) -> u8 {
        match &self.screen {
            Screen::FirstRun(_) => 0,
            Screen::Home => 1,
            Screen::Connecting { .. } => 2,
            Screen::Session(_) => 3,
        }
    }
}
