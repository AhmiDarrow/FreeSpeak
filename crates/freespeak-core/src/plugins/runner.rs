//! Plugins run on a thread of their own, never the one that draws: the app sends what
//! happens ([`Cmd`]) and takes back what the plugins ask for ([`Note`]) when it next looks.
//! Web requests go through the host bots' fetcher ([`crate::botweb`]), with the same
//! checks; each plugin's store is saved within [`FLUSH`] of a change, and when the plugins
//! reload or stop.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use super::installed;
use super::{Out, Plugin, PluginEvent, PluginLimits, WebReply};
use crate::botweb::{self, Job};
use crate::widget::Element;

/// What the app tells the plugins.
#[derive(Clone, Debug)]
pub enum Cmd {
    /// To every plugin that may hear it (a command only to the plugin that has it).
    Event(PluginEvent),
    /// A button on one plugin's panel.
    Button { plugin: String, id: String, room: Option<u32>, fields: crate::widget::ControlProps },
    /// The plugins on disk changed (added, removed, turned on or off, settings).
    Reload,
    Stop,
}

/// What a plugin asked for, for the app to carry out.
#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    Out { plugin: String, hub: Option<[u8; 16]>, out: Out },
    /// Its panel as it looks now (`None`: it has none, or it stopped).
    View { plugin: String, view: Option<Element> },
}

enum Msg {
    Cmd(Option<[u8; 16]>, Cmd),
    Web(botweb::Reply),
}

/// How long a changed store may wait before it is written (one write, not one per change).
const FLUSH: Duration = Duration::from_secs(2);

pub struct Runner {
    tx: Sender<Msg>,
    rx: Receiver<Note>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Runner {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Cmd(None, Cmd::Stop));
        // Wait for its last store write (a plugin's run is cut short by its own time limit).
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

struct Running {
    id: String,
    plugin: Plugin,
    saved: String,
    /// Its store may differ from `saved`.
    dirty: bool,
}

struct State {
    dir: PathBuf,
    running: Vec<Running>,
    notes: Sender<Note>,
    web: botweb::Worker,
    /// Which plugin is waiting on each web request.
    waiting: std::collections::HashMap<u32, String>,
    next_request: u32,
    event_hub: Option<[u8; 16]>,
    clock: fn() -> u64,
    flushed: Instant,
}

impl State {
    fn load(&mut self) {
        self.flush();
        self.running.clear();
        self.waiting.clear();
        let now = (self.clock)();
        // Each plugin that is on runs its top level once, here; one that is off not at all.
        for s in installed::saved(&self.dir) {
            if !s.enabled || s.paused.is_some() {
                let _ = self.notes.send(Note::View { plugin: s.name, view: None });
                continue;
            }
            let Ok(mut plugin) = Plugin::load(&s.source, &s.grant, PluginLimits::default()) else { continue };
            if plugin.manifest.id != s.name {
                continue;
            }
            plugin.set_settings(&s.settings);
            let saved = installed::read_store(&self.dir, &s.name);
            plugin.restore_store(&saved);
            let i = self.running.len();
            self.running.push(Running { id: s.name, plugin, saved, dirty: false });
            let outs = self.running[i].plugin.start(now);
            self.after(i, outs, true);
        }
    }

    /// Carry out what plugin `i` asked for: the web here, the rest by the app.
    fn after(&mut self, i: usize, outs: Vec<Out>, draw: bool) {
        let mut redraw = draw;
        let id = self.running[i].id.clone();
        for out in outs {
            match out {
                Out::Web { name, url } => {
                    let allowed = self.running[i].plugin.grant().web;
                    self.next_request = self.next_request.wrapping_add(1);
                    let token = self.next_request;
                    let req = botweb::Request { bot: token, name: name.clone(), job: Job::Get { url }, allowed, allow_local: false, own: Vec::new() };
                    if self.web.submit(req) {
                        self.waiting.insert(token, id.clone());
                    } else {
                        let r = WebReply { name, ok: false, error: "too many requests are waiting".into(), ..WebReply::default() };
                        let more = self.running[i].plugin.web_reply(&r, (self.clock)());
                        self.after(i, more, false);
                    }
                }
                Out::Refresh => redraw = true,
                Out::Paused(why) => {
                    self.mark_paused(&id, &why);
                    let _ = self.notes.send(Note::Out { plugin: id.clone(), hub: self.event_hub, out: Out::Paused(why) });
                }
                other => {
                    let _ = self.notes.send(Note::Out { plugin: id.clone(), hub: self.event_hub, out: other });
                }
            }
        }
        let r = &mut self.running[i];
        r.dirty = r.dirty || r.plugin.store_text() != r.saved;
        if redraw {
            let view = match self.running[i].plugin.view((self.clock)()) {
                Ok(view) => view,
                Err(e) => {
                    let _ = self.notes.send(Note::Out { plugin: id.clone(), hub: None, out: Out::Error(e.to_string()) });
                    None
                }
            };
            let _ = self.notes.send(Note::View { plugin: id, view });
        }
    }

    fn mark_paused(&self, id: &str, why: &str) {
        let _ = installed::set_paused(&self.dir, id, why);
    }

    /// Write each store that changed since it was last written.
    fn flush(&mut self) {
        self.flushed = Instant::now();
        for r in self.running.iter_mut().filter(|r| r.dirty) {
            let store = r.plugin.store_text();
            if store != r.saved {
                let _ = installed::write_store(&self.dir, &r.id, &store);
                r.saved = store;
            }
            r.dirty = false;
        }
    }

    fn event(&mut self, ev: &PluginEvent) {
        let now = (self.clock)();
        for i in 0..self.running.len() {
            if let PluginEvent::Command { command, .. } = ev {
                if !self.running[i].plugin.takes(command) {
                    continue;
                }
            }
            let outs = self.running[i].plugin.handle(ev, now);
            self.after(i, outs, false);
            if matches!(ev, PluginEvent::Command { .. }) {
                // The first plugin that has the command takes it.
                break;
            }
        }
    }

    fn tick(&mut self) {
        let now = (self.clock)();
        for i in 0..self.running.len() {
            if self.running[i].plugin.next_due().is_some_and(|d| d <= now) {
                let outs = self.running[i].plugin.tick(now);
                self.after(i, outs, false);
            }
        }
    }
}

impl Runner {
    /// Start the plugin thread for the plugins in `dir` (see [`installed::dir`]).
    pub fn start(dir: PathBuf) -> std::io::Result<Self> {
        Self::start_with(dir, now)
    }

    fn start_with(dir: PathBuf, clock: fn() -> u64) -> std::io::Result<Self> {
        let (tx, cmd_rx) = channel::<Msg>();
        let (notes, rx) = channel::<Note>();
        let web_tx = tx.clone();
        let thread = std::thread::Builder::new().name("plugins".into()).spawn(move || {
            let web = botweb::Worker::start(move |r| {
                let _ = web_tx.send(Msg::Web(r));
            });
            let mut st = State { dir, running: Vec::new(), notes, web, waiting: Default::default(), next_request: 0, event_hub: None, clock, flushed: Instant::now() };
            st.load();
            loop {
                let wait = st.running.iter().filter_map(|r| r.plugin.next_due()).min().map_or(Duration::from_secs(1), |d| Duration::from_secs(d.saturating_sub(clock()).clamp(0, 1)));
                match cmd_rx.recv_timeout(wait.max(Duration::from_millis(100))) {
                    Ok(Msg::Cmd(_, Cmd::Stop)) | Err(RecvTimeoutError::Disconnected) => {
                        st.flush();
                        break;
                    }
                    Ok(Msg::Cmd(_, Cmd::Reload)) => st.load(),
                    Ok(Msg::Cmd(hub, Cmd::Event(ev))) => { st.event_hub = hub; st.event(&ev); },
                    Ok(Msg::Cmd(hub, Cmd::Button { plugin, id, room, fields })) => {
                        st.event_hub = hub;
                        if let Some(i) = st.running.iter().position(|r| r.id == plugin) {
                            let outs = st.running[i].plugin.handle(&PluginEvent::Button { id, room, fields }, clock());
                            st.after(i, outs, false);
                        }
                    }
                    Ok(Msg::Web(r)) => {
                        let owner = st.waiting.remove(&r.bot);
                        if let Some(i) = owner.and_then(|o| st.running.iter().position(|x| x.id == o)) {
                            let reply = WebReply { name: r.name, ok: r.ok, status: r.status, error: if r.ok { String::new() } else { r.body.clone() }, body: if r.ok { r.body } else { String::new() }, ms: r.ms };
                            let outs = st.running[i].plugin.web_reply(&reply, clock());
                            st.after(i, outs, false);
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                }
                st.event_hub = None;
                st.tick();
                if st.flushed.elapsed() >= FLUSH {
                    st.flush();
                }
            }
        })?;
        Ok(Self { tx, rx, thread: Some(thread) })
    }

    pub fn send(&self, cmd: Cmd) {
        self.send_in(None, cmd);
    }

    pub fn send_in(&self, hub: Option<[u8; 16]>, cmd: Cmd) {
        let _ = self.tx.send(Msg::Cmd(hub, cmd));
    }

    /// What the plugins asked for since the last look.
    pub fn try_recv(&self) -> Option<Note> {
        self.rx.try_recv().ok()
    }

    /// Wait up to `wait` for the next note (for tests and the command line).
    pub fn recv_timeout(&self, wait: Duration) -> Option<Note> {
        self.rx.recv_timeout(wait).ok()
    }
}
