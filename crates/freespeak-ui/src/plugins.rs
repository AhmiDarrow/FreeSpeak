//! The app's side of plugins (`docs/design/plugins.md`): the plugins this person added, the
//! thread they run on, their panels, and carrying out what they ask for.

use std::collections::BTreeMap;
use std::path::Path;

use freespeak_core::plugins::installed::{self, Installed};
use freespeak_core::plugins::runner::{Cmd, Note, Runner};
use freespeak_core::plugins::{Grant, Manifest, Out, PluginEvent};
use freespeak_core::widget::Element;

use crate::lang::t;
use crate::model::{dirty, ChatLine, Model, Screen};
use crate::tf;

#[derive(Default)]
pub struct Plugins {
    pub list: Vec<Installed>,
    /// Plugins in the folder that no longer read, with why.
    pub problems: Vec<String>,
    /// The last thing that went wrong in each, for Settings.
    pub errors: BTreeMap<String, String>,
    pub views: BTreeMap<String, Element>,
    /// A plugin read from a file, waiting for the person to approve what it asks for.
    pub pending: Option<(String, Manifest)>,
    /// The plugin whose panel is open.
    pub open: Option<String>,
    runner: Option<Runner>,
    read: bool,
}

impl Plugins {
    /// Read the plugins from disk and run the ones that are on.
    pub fn refresh(&mut self, data_dir: &Path) {
        let dir = installed::dir(data_dir);
        let (list, problems) = installed::list(&dir);
        self.read = true;
        self.problems = problems;
        let any = list.iter().any(|p| p.enabled && p.paused.is_none());
        self.views.retain(|id, _| list.iter().any(|p| &p.manifest.id == id && p.enabled && p.paused.is_none()));
        self.list = list;
        match (&self.runner, any) {
            (Some(r), true) => r.send(Cmd::Reload),
            (None, true) => self.runner = Runner::start(dir).ok(),
            (Some(_), false) => self.runner = None,
            (None, false) => {}
        }
    }

    /// The first plugin that is on and has `/command`.
    pub fn owner(&self, command: &str) -> Option<&Installed> {
        self.list.iter().filter(|p| p.enabled && p.paused.is_none()).find(|p| p.manifest.commands.iter().any(|c| c.name == command))
    }

    pub fn name(&self, id: &str) -> String {
        self.list.iter().find(|p| p.manifest.id == id).map_or_else(|| id.to_owned(), |p| p.manifest.name.clone())
    }

    /// The commands of the plugins that are on: `(name, about, plugin)`.
    pub fn commands(&self) -> Vec<(String, String, String)> {
        self.list
            .iter()
            .filter(|p| p.enabled && p.paused.is_none())
            .flat_map(|p| p.manifest.commands.iter().map(|c| (c.name.clone(), c.about.clone(), p.manifest.name.clone())))
            .collect()
    }

    /// Plugins that are on and have a panel: `(id, title)`.
    pub fn panels(&self) -> Vec<(String, String)> {
        self.list.iter().filter(|p| p.enabled && p.paused.is_none()).filter_map(|p| p.manifest.panel.clone().map(|t| (p.manifest.id.clone(), t))).collect()
    }

    pub fn send(&self, cmd: Cmd) {
        if let Some(r) = &self.runner {
            r.send(cmd);
        }
    }

    /// A message someone else posted in a hub, for the plugins that may read messages.
    pub fn heard(&self, room: u32, author: &str, text: &str, mention: bool) {
        if self.list.iter().any(|p| p.enabled && p.grant.has(freespeak_core::plugins::Permission::Messages)) {
            self.send(Cmd::Event(PluginEvent::Message { room, author: author.to_owned(), text: text.to_owned(), mention }));
        }
    }

    fn drain(&mut self) -> Vec<Note> {
        self.runner.as_ref().map_or_else(Vec::new, |r| std::iter::from_fn(|| r.try_recv()).take(256).collect())
    }
}

/// The plugins' words for what they ask for, translated.
pub fn asks(m: &Manifest) -> Vec<String> {
    let mut out: Vec<String> = m.permissions.iter().map(|p| t(p.describe()).to_owned()).collect();
    out.extend(m.web.iter().map(|h| tf!("Reach {} on the web", h)));
    out
}

impl Model {
    /// Read the plugins the first time they are needed.
    pub fn plugins_ready(&mut self) {
        if !self.plugins.read {
            let dir = self.data_dir.clone();
            self.plugins.refresh(&dir);
        }
    }

    /// Read a plugin file; what it asks for waits for the person's yes.
    pub fn plugin_open_file(&mut self, path: &Path) {
        let source = match std::fs::read_to_string(path) {
            Ok(s) if s.len() <= 512 << 10 => s,
            Ok(_) => {
                self.error = Some(t("That plugin file is too large.").into());
                return;
            }
            Err(e) => {
                self.error = Some(crate::lang::error(&e));
                return;
            }
        };
        match Manifest::read(&source) {
            Ok(m) => self.plugins.pending = Some((source, m)),
            Err(e) => self.error = Some(crate::lang::error(&e)),
        }
        self.dirty |= dirty::SETTINGS | dirty::PLUGINS;
    }

    /// Add the waiting plugin with everything it asks for (the person said yes to the list).
    pub fn plugin_approve(&mut self) {
        let Some((source, m)) = self.plugins.pending.take() else { return };
        let dir = installed::dir(&self.data_dir);
        match installed::add(&dir, &source, &m.grant_all()) {
            Ok(p) => self.status = Some(tf!("Added {}.", p.manifest.name)),
            Err(e) => self.error = Some(crate::lang::error(&e)),
        }
        let d = self.data_dir.clone();
        self.plugins.refresh(&d);
        self.dirty |= dirty::SETTINGS | dirty::PLUGINS | dirty::COMPOSE;
    }

    pub fn plugin_cancel(&mut self) {
        self.plugins.pending = None;
        self.dirty |= dirty::SETTINGS | dirty::PLUGINS;
    }

    fn plugin_change(&mut self, id: &str, f: impl FnOnce(&mut Installed)) {
        let dir = installed::dir(&self.data_dir);
        if let Some(p) = self.plugins.list.iter_mut().find(|p| p.manifest.id == id) {
            f(p);
            if let Err(e) = p.save(&dir) {
                self.error = Some(crate::lang::error(&e));
            }
        }
        let d = self.data_dir.clone();
        self.plugins.refresh(&d);
        self.dirty |= dirty::SETTINGS | dirty::PLUGINS | dirty::COMPOSE;
    }

    /// Turn a plugin on or off (on again also clears a pause).
    pub fn plugin_enable(&mut self, id: &str, on: bool) {
        self.plugins.errors.remove(id);
        self.plugin_change(id, |p| {
            p.enabled = on;
            if on {
                p.paused = None;
            }
        });
    }

    pub fn plugin_setting(&mut self, id: &str, key: &str, value: String) {
        let k = key.to_owned();
        self.plugin_change(id, move |p| match p.settings.iter_mut().find(|(x, _)| *x == k) {
            Some(e) => e.1 = value,
            None => p.settings.push((k, value)),
        });
        self.plugins.send(Cmd::Event(PluginEvent::Settings));
    }

    pub fn plugin_remove(&mut self, id: &str) {
        let dir = installed::dir(&self.data_dir);
        if let Err(e) = installed::remove(&dir, id) {
            self.error = Some(crate::lang::error(&e));
        }
        self.plugins.errors.remove(id);
        if self.plugins.open.as_deref() == Some(id) {
            self.plugins.open = None;
        }
        let d = self.data_dir.clone();
        self.plugins.refresh(&d);
        self.dirty |= dirty::SETTINGS | dirty::PLUGINS | dirty::COMPOSE;
    }

    /// A button on a plugin's panel, with the text node open now.
    pub fn plugin_button(&mut self, id: &str, button: &str) {
        let room = match &self.screen {
            Screen::Session(s) if !s.is_dm => Some(s.current_text_room),
            _ => None,
        };
        self.plugins.send(Cmd::Button { plugin: id.to_owned(), id: button.to_owned(), room });
    }

    /// When the typed text is one of a plugin's commands, it goes to the plugin, not the node.
    pub fn plugin_command(&mut self, typed: &str) -> bool {
        let Some((name, args)) = freespeak_core::plugins::parse_command(typed) else { return false };
        self.plugins_ready();
        if self.plugins.owner(&name).is_none() {
            return false;
        }
        let room = match &self.screen {
            Screen::Session(s) if !s.is_dm => s.current_text_room,
            _ => return false,
        };
        self.plugins.send(Cmd::Event(PluginEvent::Command { command: name, args, room }));
        true
    }

    /// Carry out what the plugins asked for since the last tick.
    pub fn tick_plugins(&mut self) {
        for note in self.plugins.drain() {
            match note {
                Note::View { plugin, view } => {
                    match view {
                        Some(v) => self.plugins.views.insert(plugin, v),
                        None => self.plugins.views.remove(&plugin),
                    };
                    self.dirty |= dirty::PLUGINS;
                }
                Note::Out { plugin, out } => self.plugin_out(&plugin, out),
            }
        }
    }

    fn plugin_out(&mut self, plugin: &str, out: Out) {
        let name = self.plugins.name(plugin);
        match out {
            Out::Say(text) => {
                if let Screen::Session(s) = &mut self.screen {
                    s.messages.push(crate::model::stamp(ChatLine::System(tf!("{}: {}", name, text))));
                    self.dirty |= dirty::CHAT;
                } else {
                    self.status = Some(tf!("{}: {}", name, text));
                }
            }
            Out::Notify { title, text } => {
                self.notices.push((tf!("{}: {}", name, title), text));
            }
            Out::Send { room, text } => {
                self.send_text_in(&text, room);
            }
            Out::Error(why) => {
                self.plugins.errors.insert(plugin.to_owned(), why);
                self.dirty |= dirty::SETTINGS | dirty::PLUGINS;
            }
            Out::Paused(why) => {
                self.status = Some(tf!("{} was paused: {}", name, why));
                let d = self.data_dir.clone();
                self.plugins.refresh(&d);
                self.dirty |= dirty::SETTINGS | dirty::PLUGINS | dirty::COMPOSE;
            }
            Out::Web { .. } | Out::Refresh => {}
        }
    }
}

/// A grant as the install dialog shows it (for tests and the Settings page).
pub fn granted(g: &Grant) -> Vec<String> {
    let mut out: Vec<String> = g.permissions.iter().map(|p| t(p.describe()).to_owned()).collect();
    out.extend(g.web.iter().map(|h| tf!("Reach {} on the web", h)));
    out
}

/// The permissions' words as the interface shows them, written out so the language template
/// lists each one ([`asks`] looks them up from `Permission::describe`).
#[allow(dead_code)]
fn permission_words() -> [&'static str; 4] {
    [
        t("Read messages in the hub nodes you can see"),
        t("Send messages as you, when you use its commands or buttons"),
        t("Show you notifications"),
        t("See who is in voice and who is talking"),
    ]
}
