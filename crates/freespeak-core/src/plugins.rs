//! App plugins (`docs/design/plugins.md`): a Lua script a member installs in their own app.
//! It runs in the same sandbox as custom widgets and host bots ([`freespeak_lua`]), sees
//! only what its approved permissions allow, and acts only through what it hands back
//! ([`Out`]) for the app to carry out.
//!
//! ```lua
//! return {
//!   id = "hello", name = "Hello", version = "1.0.0",
//!   permissions = { "send" },
//!   commands = { { name = "hi", about = "Say hello" } },
//!   on_command = function(ev) app.send("Hello, everyone!") end,
//! }
//! ```
//!
//! Handlers (each optional, fields of the table the script returns): `on_load()`,
//! `on_command(ev)` (`ev.command`, `ev.args`, `ev.room`), `on_message(ev)` (needs
//! `messages`: `ev.room`, `ev.author`, `ev.text`, `ev.mention`), `on_voice(ev)` (needs
//! `voice`: `ev.room`, `ev.member`, `ev.what` = joined, left, talking or quiet),
//! `on_button(id, ev)` (a button on its panel; `ev.room` is the open node), `on_timer(name)`,
//! `on_web(r)` (`r.name`, `r.ok`, `r.status`, `r.body`, `r.error`, `r.ms`),
//! `on_settings()`, and `view()`, its panel, built with the widgets' `ui.*` elements.
//!
//! Functions: `app.say(text)` (a line only the member sees), `app.notify(title, text)`
//! (needs `notify`), `app.send(text)` (needs `send`; only from `on_command` and
//! `on_button`, at most [`MAX_SENDS`] each, into that node), `app.refresh()` (draw the panel
//! again), `app.setting(key)`, `app.now()`; `store.get(key)`, `store.set(key, value)`,
//! `store.add(key, n)`; `timer.after(name, seconds)`, `timer.every(name, seconds)`,
//! `timer.cancel(name)`; `web.get(name, url)` (only to the hosts the member approved).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use freespeak_hostbots::script::watchdog;
use freespeak_hostbots::{BotConfig, BotKind};
use freespeak_lua::{LimitKind, Limits, Sandbox, Value};

use crate::error::{Error, Result};
use crate::widget::Element;
use crate::widgets::{self, ScriptField};

pub mod installed;
pub mod runner;

/// What a plugin may ask for. Anything else is refused when it is added.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permission {
    Messages,
    Send,
    Notify,
    Voice,
    ChatControls,
    VoiceControls,
    ShareControls,
    HubControls,
    StageControls,
}

impl Permission {
    pub const ALL: [Permission; 9] = [Permission::Messages, Permission::Send, Permission::Notify, Permission::Voice, Self::ChatControls, Self::VoiceControls, Self::ShareControls, Self::HubControls, Self::StageControls];

    pub fn for_control(control: crate::widget::NativeControl) -> Self {
        use crate::widget::NativeControl::*;
        match control {
            Markup | Image | Sprite | Scene | Orbit | Path | BigButton | BigToggle | Display => Self::StageControls,
            Composer | Chat | Timeline => Self::ChatControls,
            VoiceBar | Mic | Deafen | TalkMode | HoldToTalk | Clock | Fader | Knob | Tuner => Self::VoiceControls,
            ShareControls | ShareStage => Self::ShareControls,
            Settings | Hub | Trust | Rooms | Room | People | Seat | Avatar => Self::HubControls,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Permission::Messages => "messages",
            Permission::Send => "send",
            Permission::Notify => "notify",
            Permission::Voice => "voice",
            Self::ChatControls => "ui.chat",
            Self::VoiceControls => "ui.voice",
            Self::ShareControls => "ui.share",
            Self::HubControls => "ui.hub",
            Self::StageControls => "ui.stage",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.key() == s)
    }

    /// What the member is told when it is asked for (the app translates it).
    pub fn describe(self) -> &'static str {
        match self {
            Permission::Messages => "Read messages in the hub nodes you can see",
            Permission::Send => "Send messages as you, when you use its commands or buttons",
            Permission::Notify => "Show you notifications",
            Permission::Voice => "See who is in voice and who is talking",
            Self::ChatControls => "Place FreeSpeak chat and composer controls in its panel",
            Self::VoiceControls => "Place FreeSpeak microphone and voice controls in its panel",
            Self::ShareControls => "Place FreeSpeak screen sharing controls in its panel",
            Self::StageControls => "Place FreeSpeak stage widgets and theme art in its panel",
            Self::HubControls => "Place FreeSpeak hub navigation and settings controls in its panel",
        }
    }
}

/// What the member approved for a plugin: permissions and web hosts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grant {
    pub permissions: Vec<Permission>,
    pub web: Vec<String>,
}

impl Grant {
    pub fn allows_control(&self, control: crate::widget::NativeControl) -> bool {
        self.has(Permission::for_control(control)) &&
            (control != crate::widget::NativeControl::VoiceBar || self.has(Permission::ShareControls))
    }
    pub fn is_empty(&self) -> bool {
        self.permissions.is_empty() && self.web.is_empty()
    }

    pub fn has(&self, p: Permission) -> bool {
        self.permissions.contains(&p)
    }

    /// As the app saves it: `messages notify web:example.com`.
    pub fn format(&self) -> String {
        let mut parts: Vec<String> = self.permissions.iter().map(|p| p.key().to_string()).collect();
        parts.extend(self.web.iter().map(|h| format!("web:{h}")));
        parts.join(" ")
    }

    /// Reads [`Self::format`]; what it does not know is left out.
    pub fn parse(text: &str) -> Self {
        let mut g = Grant::default();
        for part in text.split_whitespace() {
            if let Some(h) = part.strip_prefix("web:") {
                if valid_host(h) && !g.web.iter().any(|x| x == h) {
                    g.web.push(h.to_string());
                }
            } else if let Some(p) = Permission::parse(part) {
                if !g.has(p) {
                    g.permissions.push(p);
                }
            }
        }
        g.permissions.sort();
        g
    }
}

/// A slash command a plugin adds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub name: String,
    pub about: String,
}

/// The part of a plugin that runs on the host, as a host bot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostPart {
    pub name: String,
    pub script: String,
    pub web: Vec<String>,
}

impl HostPart {
    /// The host bot it becomes. Its role is chosen by whoever adds it, never by the plugin.
    pub fn bot_config(&self) -> BotConfig {
        let mut c = BotConfig::new(self.name.clone(), BotKind::Script(self.script.clone()));
        c.web = self.web.clone();
        c
    }
}

/// What a plugin says about itself, read before it is added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub about: String,
    pub permissions: Vec<Permission>,
    pub web: Vec<String>,
    pub commands: Vec<Command>,
    pub settings: Vec<ScriptField>,
    /// The panel's title, when it has one.
    pub panel: Option<String>,
    pub host: Option<HostPart>,
}

impl Manifest {
    /// Read a plugin's source without running any of its handlers. One that does not load,
    /// or asks for something FreeSpeak does not have, is refused with why.
    pub fn read(source: &str) -> Result<Self> {
        Plugin::load(source, &Grant::default(), PluginLimits::default()).map(|p| p.manifest)
    }

    /// Everything it asks for, as a grant.
    pub fn grant_all(&self) -> Grant {
        Grant { permissions: self.permissions.clone(), web: self.web.clone() }
    }

    /// What it asks for that `grant` does not give: empty when nothing needs asking again.
    pub fn more_than(&self, grant: &Grant) -> Grant {
        Grant {
            permissions: self.permissions.iter().copied().filter(|p| !grant.has(*p)).collect(),
            web: self.web.iter().filter(|h| !grant.web.contains(h)).cloned().collect(),
        }
    }

    /// One line for each thing it asks for, for the install dialog (in English).
    pub fn asks(&self) -> Vec<String> {
        let mut out: Vec<String> = self.permissions.iter().map(|p| p.describe().to_string()).collect();
        out.extend(self.web.iter().map(|h| format!("Reach {h} on the web")));
        out
    }

    fn from_value(v: &Value, has_view: bool) -> Result<Self> {
        let refuse = |why: String| Error::protocol(format!("This plugin can't be added: {why}"));
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        let id = s("id").unwrap_or_default();
        if id.is_empty() || id.len() > 48 || id.starts_with('-') || !id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
            return Err(refuse("its id must be 1 to 48 small letters, digits and dashes".into()));
        }
        let name = s("name").unwrap_or_default();
        if name.trim().is_empty() || name.chars().count() > 64 {
            return Err(refuse("it needs a name of up to 64 characters".into()));
        }
        let version = s("version").unwrap_or_default();
        if version.is_empty() || version.len() > 32 || version.chars().any(char::is_whitespace) {
            return Err(refuse("it needs a version, like 1.0.0".into()));
        }
        let about = s("about").unwrap_or_default();
        if about.chars().count() > 500 {
            return Err(refuse("its description is longer than 500 characters".into()));
        }
        let strings = |k: &str| -> Result<Vec<String>> {
            match v.get(k) {
                None | Some(Value::Nil) => Ok(Vec::new()),
                Some(Value::Table(list)) => list.iter().map(|(_, x)| x.as_str().map(str::to_string).ok_or_else(|| refuse(format!("{k} must be a list of words")))).collect(),
                Some(_) => Err(refuse(format!("{k} must be a list"))),
            }
        };
        let mut permissions = Vec::new();
        for p in strings("permissions")? {
            let perm = Permission::parse(&p).ok_or_else(|| refuse(format!("it asks for {p:?}, which FreeSpeak does not have")))?;
            if !permissions.contains(&perm) {
                permissions.push(perm);
            }
        }
        permissions.sort();
        let web = hosts(strings("web")?).map_err(refuse)?;
        let mut commands: Vec<Command> = Vec::new();
        if let Some(Value::Table(list)) = v.get("commands") {
            if list.len() > MAX_COMMANDS {
                return Err(refuse(format!("it adds more than {MAX_COMMANDS} commands")));
            }
            for (_, c) in list {
                let name = c.get("name").and_then(Value::as_str).unwrap_or_default().to_ascii_lowercase();
                if name.is_empty() || name.len() > 32 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                    return Err(refuse("a command's name must be 1 to 32 letters, digits, - or _".into()));
                }
                if commands.iter().any(|x| x.name == name) {
                    return Err(refuse(format!("it adds /{name} twice")));
                }
                let about: String = c.get("about").and_then(Value::as_str).unwrap_or_default().chars().take(100).collect();
                commands.push(Command { name, about });
            }
        }
        let settings = match v.get("settings") {
            Some(Value::Table(list)) => list.iter().take(crate::home::MAX_SETTINGS).filter_map(|(_, f)| widgets::field(f)).collect(),
            _ => Vec::new(),
        };
        let panel = match s("panel") {
            Some(t) if !t.trim().is_empty() => Some(t.chars().take(64).collect()),
            _ if has_view => Some(name.clone()),
            _ => None,
        };
        let host = match v.get("host") {
            None | Some(Value::Nil) => None,
            Some(h @ Value::Table(_)) => {
                let script = h.get("script").and_then(Value::as_str).unwrap_or_default().to_string();
                if script.trim().is_empty() || script.len() > MAX_HOST_SCRIPT {
                    return Err(refuse("its host part needs a script of up to 256 KiB".into()));
                }
                let hname: String = h.get("name").and_then(Value::as_str).filter(|n| !n.trim().is_empty()).unwrap_or(&name).chars().take(64).collect();
                let hweb = match h.get("web") {
                    Some(Value::Table(list)) => hosts(list.iter().filter_map(|(_, x)| x.as_str().map(str::to_string)).collect()).map_err(refuse)?,
                    _ => Vec::new(),
                };
                Some(HostPart { name: hname, script, web: hweb })
            }
            Some(_) => return Err(refuse("its host part must be a table".into())),
        };
        Ok(Self { id, name, version, about, permissions, web, commands, settings, panel, host })
    }
}

fn valid_host(h: &str) -> bool {
    let (name, port) = match h.rsplit_once(':') {
        Some((n, p)) => (n, Some(p)),
        None => (h, None),
    };
    let port_ok = port.is_none_or(|p| p.parse::<u16>().is_ok_and(|n| n > 0));
    port_ok
        && !name.is_empty()
        && name.len() <= 253
        && name.contains('.')
        && name.split('.').all(|l| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
}

fn hosts(list: Vec<String>) -> std::result::Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for h in list {
        let h = h.trim().to_ascii_lowercase();
        if !valid_host(&h) {
            return Err(format!("{h:?} is not a web host, like api.example.com"));
        }
        if !out.contains(&h) {
            out.push(h);
        }
    }
    if out.len() > MAX_WEB_HOSTS {
        return Err(format!("it asks for more than {MAX_WEB_HOSTS} web hosts"));
    }
    Ok(out)
}

/// Limits on one plugin. Defaults as in the design.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginLimits {
    pub instructions: u64,
    pub memory: usize,
    /// Processor time one call may use, and the wall-clock backstop.
    pub cpu_ms: u32,
    pub wall_ms: u32,
    /// Messages and voice changes it hears in a minute; more are skipped until the next.
    pub events_per_minute: u32,
    pub notifies_per_minute: u32,
    pub web_per_minute: u32,
    pub store_bytes: usize,
}

impl Default for PluginLimits {
    fn default() -> Self {
        Self { instructions: 1_000_000, memory: 4 << 20, cpu_ms: 100, wall_ms: 1000, events_per_minute: 120, notifies_per_minute: 20, web_per_minute: 12, store_bytes: 64 << 10 }
    }
}

/// Messages one command or button press may send.
pub const MAX_SENDS: usize = 3;
pub const MAX_COMMANDS: usize = 20;
pub const MAX_WEB_HOSTS: usize = 16;
const MAX_HOST_SCRIPT: usize = 256 << 10;
const MAX_TIMERS: usize = 16;
/// Shortest repeating timer, seconds.
const MIN_EVERY: u64 = 10;
/// Failures in a row that pause a plugin.
const MAX_FAILURES: u32 = 10;
const MAX_TEXT: usize = 4000;
const MODULE: &str = "__plugin";
/// What a plugin says about itself, copied without its functions (which do not cross).
const READ: &str = "local function data(t, d) local o = {} for k, v in pairs(t) do local ty = type(v) if ty == 'table' then if d < 4 then o[k] = data(v, d + 1) end elseif ty ~= 'function' then o[k] = v end end return o end";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceChange {
    Joined,
    Left,
    Talking,
    Quiet,
}

impl VoiceChange {
    fn key(self) -> &'static str {
        match self {
            VoiceChange::Joined => "joined",
            VoiceChange::Left => "left",
            VoiceChange::Talking => "talking",
            VoiceChange::Quiet => "quiet",
        }
    }
}

/// What the app tells a plugin. The app sends only hub nodes the member can see, never
/// direct messages.
#[derive(Clone, Debug, PartialEq)]
pub enum PluginEvent {
    /// The member typed one of its commands in a node.
    Command { command: String, args: Vec<String>, room: u32 },
    Message { room: u32, author: String, text: String, mention: bool },
    Voice { room: u32, member: String, what: VoiceChange },
    /// A button on its panel; `room` is the node open at the time.
    Button { id: String, room: Option<u32>, fields: crate::widget::ControlProps },
    /// The member changed one of its settings.
    Settings,
}

/// The answer to a [`Out::Web`] request, from the same fetcher host bots use.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebReply {
    pub name: String,
    pub ok: bool,
    pub status: u16,
    pub body: String,
    pub error: String,
    pub ms: u32,
}

/// What a plugin hands back for the app to carry out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Out {
    /// A line only the member sees.
    Say(String),
    Notify { title: String, text: String },
    /// A message as the member, in this node.
    Send { room: u32, text: String },
    Web { name: String, url: String },
    /// Draw its panel again.
    Refresh,
    /// A handler failed; shown in Settings > Plugins.
    Error(String),
    /// It is stopped until the member turns it on again.
    Paused(String),
}

#[derive(Default)]
struct Ctx {
    outs: Vec<Out>,
    grant: Grant,
    handler: &'static str,
    room: Option<u32>,
    sends: usize,
    now: u64,
    minute: u64,
    notifies: u32,
    webs: u32,
    limits: PluginLimits,
    settings: BTreeMap<String, String>,
    store: BTreeMap<String, String>,
    /// name -> (when, repeat every)
    timers: BTreeMap<String, (u64, Option<u64>)>,
}

impl Ctx {
    fn acting(&self) -> std::result::Result<(), String> {
        if self.handler.is_empty() {
            return Err("a plugin acts from its handlers, not while it loads".into());
        }
        Ok(())
    }

    fn needs(&self, p: Permission) -> std::result::Result<(), String> {
        self.acting()?;
        if self.grant.has(p) {
            Ok(())
        } else {
            Err(format!("this plugin was not given {}", p.key()))
        }
    }

    fn store_bytes(&self) -> usize {
        self.store.iter().map(|(k, v)| k.len() + v.len()).sum()
    }
}

/// An installed app plugin, loaded.
pub struct Plugin {
    sb: Sandbox,
    ctx: Arc<Mutex<Ctx>>,
    pub manifest: Manifest,
    limits: PluginLimits,
    paused: Option<String>,
    failures: u32,
    heard: (u64, u32),
}

fn arg(a: &[Value], i: usize) -> &Value {
    a.get(i).unwrap_or(&Value::Nil)
}

fn text(a: &[Value], i: usize, what: &str, max: usize) -> std::result::Result<String, String> {
    let s = match arg(a, i) {
        Value::Str(s) => s.clone(),
        Value::Int(n) => n.to_string(),
        Value::Num(n) => number(*n),
        _ => return Err(format!("{what} must be text")),
    };
    if s.trim().is_empty() || s.len() > max {
        return Err(format!("{what} must be 1 to {max} bytes"));
    }
    Ok(s)
}

fn number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 9.0e15 {
        format!("{}", n as i64)
    } else {
        n.to_string()
    }
}

fn seconds(a: &[Value], i: usize) -> std::result::Result<u64, String> {
    match arg(a, i) {
        Value::Int(n) if *n > 0 => Ok(*n as u64),
        Value::Num(n) if *n >= 1.0 && n.is_finite() => Ok(*n as u64),
        _ => Err("seconds must be a number of at least 1".into()),
    }
}

/// The host part of a web address (`host` or `host:port`), lower case.
fn url_host(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..end];
    (!host.is_empty() && !host.contains('@')).then(|| host.to_ascii_lowercase())
}

fn register(sb: &mut Sandbox, ctx: &Arc<Mutex<Ctx>>) -> freespeak_lua::Result<()> {
    let c = ctx.clone();
    sb.register("app.say", move |a| {
        let mut c = c.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        c.acting()?;
        let t = text(a, 0, "what it says", MAX_TEXT)?;
        c.outs.push(Out::Say(t));
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("app.notify", move |a| {
        let mut c = c.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        c.needs(Permission::Notify)?;
        let title = text(a, 0, "a notification's title", 100)?;
        let body = match arg(a, 1) {
            Value::Nil => String::new(),
            _ => text(a, 1, "a notification's text", 500)?,
        };
        if c.notifies >= c.limits.notifies_per_minute {
            return Err("this plugin sent too many notifications this minute".into());
        }
        c.notifies += 1;
        c.outs.push(Out::Notify { title, text: body });
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("app.send", move |a| {
        let mut c = c.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        c.needs(Permission::Send)?;
        if !matches!(c.handler, "on_command" | "on_button") {
            return Err("a plugin sends only when you use its commands or buttons".into());
        }
        let Some(room) = c.room else { return Err("there is no node open to send to".into()) };
        if c.sends >= MAX_SENDS {
            return Err(format!("a plugin sends at most {MAX_SENDS} messages each time"));
        }
        let t = text(a, 0, "a message", MAX_TEXT)?;
        c.sends += 1;
        c.outs.push(Out::Send { room, text: t });
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("app.refresh", move |_| {
        let mut c = c.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        c.acting()?;
        if !c.outs.contains(&Out::Refresh) {
            c.outs.push(Out::Refresh);
        }
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("app.setting", move |a| {
        let c = c.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let k = text(a, 0, "a setting's key", 64)?;
        Ok(vec![c.settings.get(&k).map_or(Value::Nil, |v| Value::str(v.clone()))])
    })?;
    let c = ctx.clone();
    sb.register("app.now", move |_| Ok(vec![Value::Int(c.lock().unwrap_or_else(std::sync::PoisonError::into_inner).now as i64)]))?;

    let c = ctx.clone();
    sb.register("store.get", move |a| {
        let c = c.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let k = text(a, 0, "a key", 128)?;
        Ok(vec![c.store.get(&k).map_or(Value::Nil, |v| Value::str(v.clone()))])
    })?;
    let c = ctx.clone();
    sb.register("store.set", move |a| {
        let mut c = c.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        c.acting()?;
        let k = text(a, 0, "a key", 128)?;
        let v = match arg(a, 1) {
            Value::Nil => None,
            Value::Bool(b) => Some(if *b { "true" } else { "false" }.to_string()),
            Value::Int(n) => Some(n.to_string()),
            Value::Num(n) => Some(number(*n)),
            Value::Str(s) => Some(s.clone()),
            Value::Table(_) => return Err("a stored value is text, a number or true/false".into()),
        };
        let old = c.store.get(&k).map_or(0, |o| k.len() + o.len());
        let new = v.as_ref().map_or(0, |x| k.len() + x.len());
        if c.store_bytes() - old + new > c.limits.store_bytes {
            return Err("this plugin's store is full".into());
        }
        match v {
            Some(v) => c.store.insert(k, v),
            None => c.store.remove(&k),
        };
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("store.add", move |a| {
        let mut c = c.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        c.acting()?;
        let k = text(a, 0, "a key", 128)?;
        let n = match arg(a, 1) {
            Value::Int(n) => *n as f64,
            Value::Num(n) if n.is_finite() => *n,
            Value::Nil => 1.0,
            _ => return Err("store.add takes a number".into()),
        };
        let total = c.store.get(&k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) + n;
        let v = number(total);
        let old = c.store.get(&k).map_or(0, |o| k.len() + o.len());
        if c.store_bytes() - old + k.len() + v.len() > c.limits.store_bytes {
            return Err("this plugin's store is full".into());
        }
        c.store.insert(k, v);
        Ok(vec![Value::Num(total)])
    })?;

    for (name, every) in [("timer.after", false), ("timer.every", true)] {
        let c = ctx.clone();
        sb.register(name, move |a| {
            let mut c = c.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            c.acting()?;
            let n = text(a, 0, "a timer's name", 64)?;
            let s = seconds(a, 1)?;
            if every && s < MIN_EVERY {
                return Err(format!("a repeating timer runs at most every {MIN_EVERY} seconds"));
            }
            if !c.timers.contains_key(&n) && c.timers.len() >= MAX_TIMERS {
                return Err(format!("a plugin has at most {MAX_TIMERS} timers"));
            }
            let due = c.now.saturating_add(s);
            c.timers.insert(n, (due, every.then_some(s)));
            Ok(vec![])
        })?;
    }
    let c = ctx.clone();
    sb.register("timer.cancel", move |a| {
        let mut c = c.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        c.acting()?;
        let n = text(a, 0, "a timer's name", 64)?;
        c.timers.remove(&n);
        Ok(vec![])
    })?;

    let c = ctx.clone();
    sb.register("web.get", move |a| {
        let mut c = c.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        c.acting()?;
        let name = text(a, 0, "a request's name", 64)?;
        let url = text(a, 1, "the address", 2048)?;
        if url.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
            return Err("the address has spaces in it".into());
        }
        let host = url_host(&url).ok_or("a plugin reaches only https:// addresses")?;
        if !c.grant.web.contains(&host) {
            return Err(format!("this plugin was not given {host}"));
        }
        if c.webs >= c.limits.web_per_minute {
            return Err("this plugin asked the web too often this minute".into());
        }
        c.webs += 1;
        c.outs.push(Out::Web { name, url });
        Ok(vec![])
    })?;
    Ok(())
}

fn lua_err(e: freespeak_lua::Error) -> Error {
    match e {
        freespeak_lua::Error::Limit(LimitKind::Memory) => Error::protocol("This plugin can't be added: it used too much memory while loading"),
        freespeak_lua::Error::Limit(_) => Error::protocol("This plugin can't be added: it ran too long while loading"),
        other => Error::protocol(format!("This plugin can't be added: {other}")),
    }
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n").replace('\t', "\\t")
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

impl Plugin {
    /// Load a plugin with what the member approved. Its handlers do not run until
    /// [`Self::start`].
    pub fn load(source: &str, grant: &Grant, limits: PluginLimits) -> Result<Self> {
        let mut sb = Sandbox::new(Limits { memory: limits.memory, instructions: limits.instructions, time: None }).map_err(lua_err)?;
        let ctx = Arc::new(Mutex::new(Ctx { limits, ..Ctx::default() }));
        register(&mut sb, &ctx).map_err(lua_err)?;
        sb.run(widgets::PRELUDE, "ui").map_err(lua_err)?;
        sb.run("function ui.component(name, props) local t = props or {}; t.__kind = 'component'; t.__control = name; return t end; function ui.markup(source, bindings) local t = bindings or {}; t.source = source; return ui.component('markup', t) end", "components").map_err(lua_err)?;
        sb.set_time_limit(Some((watchdog(Duration::from_millis(limits.cpu_ms.into()), Duration::from_millis(limits.wall_ms.into())), Duration::from_millis(limits.cpu_ms.into()))));
        sb.load_module(MODULE, source).map_err(lua_err)?;
        let meta = sb.run(&format!("if type({MODULE}) ~= 'table' then error('a plugin returns a table', 0) end {READ} return data({MODULE}, 0), type({MODULE}.view) == 'function'"), "meta").map_err(lua_err)?;
        let has_view = matches!(meta.get(1), Some(Value::Bool(true)));
        let manifest = Manifest::from_value(meta.first().unwrap_or(&Value::Nil), has_view)?;
        // Only what it asked for and was given.
        let grant = Grant { permissions: grant.permissions.iter().copied().filter(|p| manifest.permissions.contains(p)).collect(), web: grant.web.iter().filter(|h| manifest.web.contains(h)).cloned().collect() };
        {
            let mut c = ctx.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            c.grant = grant;
            c.settings = manifest.settings.iter().map(|f| (f.key.clone(), f.default.clone())).collect();
        }
        Ok(Self { sb, ctx, manifest, limits, paused: None, failures: 0, heard: (0, 0) })
    }

    pub fn grant(&self) -> Grant {
        self.ctx.lock().unwrap_or_else(std::sync::PoisonError::into_inner).grant.clone()
    }

    /// Why it is stopped, if it is.
    pub fn paused(&self) -> Option<&str> {
        self.paused.as_deref()
    }

    /// Turn it on again after a pause.
    pub fn resume(&mut self) {
        self.paused = None;
        self.failures = 0;
    }

    /// Its settings as the member set them (missing keys keep their defaults).
    pub fn set_settings(&mut self, values: &[(String, String)]) {
        let mut c = self.ctx.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for (k, v) in values {
            if self.manifest.settings.iter().any(|f| &f.key == k) {
                c.settings.insert(k.clone(), v.chars().take(4096).collect());
            }
        }
    }

    /// Whether `/command` is one of its own.
    pub fn takes(&self, command: &str) -> bool {
        self.manifest.commands.iter().any(|c| c.name == command)
    }

    /// Its store, as the app saves it.
    pub fn store_text(&self) -> String {
        self.ctx.lock().unwrap_or_else(std::sync::PoisonError::into_inner).store.iter().map(|(k, v)| format!("{}\t{}\n", escape(k), escape(v))).collect()
    }

    /// Its store as saved by [`Self::store_text`], within its limit.
    pub fn restore_store(&mut self, text: &str) {
        let mut c = self.ctx.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        c.store.clear();
        let mut bytes = 0;
        for line in text.lines() {
            let Some((k, v)) = line.split_once('\t') else { continue };
            let (k, v) = (unescape(k), unescape(v));
            bytes += k.len() + v.len();
            if bytes > self.limits.store_bytes {
                break;
            }
            c.store.insert(k, v);
        }
    }

    fn call(&mut self, handler: &'static str, args: &[Value], room: Option<u32>, now: u64) -> Option<Vec<Value>> {
        if self.paused.is_some() {
            return None;
        }
        {
            let mut c = self.ctx.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            c.outs.clear();
            c.handler = handler;
            c.room = room;
            c.sends = 0;
            c.now = now;
            if now / 60 != c.minute {
                c.minute = now / 60;
                c.notifies = 0;
                c.webs = 0;
            }
        }
        let (cpu, wall) = (Duration::from_millis(self.limits.cpu_ms.into()), Duration::from_millis(self.limits.wall_ms.into()));
        self.sb.set_time_limit(Some((watchdog(cpu, wall), cpu)));
        let result = self.sb.call(MODULE, handler, args);
        self.ctx.lock().unwrap_or_else(std::sync::PoisonError::into_inner).handler = "";
        match result {
            Ok(v) => {
                self.failures = 0;
                Some(v.unwrap_or_default())
            }
            Err(freespeak_lua::Error::Limit(kind)) => {
                let why = if kind == LimitKind::Memory { "it used too much memory" } else { "it ran too long" };
                self.pause(why);
                None
            }
            Err(e) => {
                self.failures += 1;
                let msg = e.to_string();
                let mut c = self.ctx.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                c.outs.push(Out::Error(msg.clone()));
                drop(c);
                if self.failures >= MAX_FAILURES {
                    self.pause(&format!("it kept failing: {msg}"));
                }
                None
            }
        }
    }

    fn pause(&mut self, why: &str) {
        self.paused = Some(why.to_string());
        self.ctx.lock().unwrap_or_else(std::sync::PoisonError::into_inner).outs.push(Out::Paused(why.to_string()));
    }

    fn take(&mut self) -> Vec<Out> {
        std::mem::take(&mut self.ctx.lock().unwrap_or_else(std::sync::PoisonError::into_inner).outs)
    }

    /// Run `on_load` (each time the app starts it: timers are not saved).
    pub fn start(&mut self, now: u64) -> Vec<Out> {
        self.call("on_load", &[], None, now);
        self.take()
    }

    /// Something happened. What it may not hear (a permission it was not given, a command
    /// that is not its own) never reaches it.
    pub fn handle(&mut self, ev: &PluginEvent, now: u64) -> Vec<Out> {
        let t = |pairs: Vec<(&str, Value)>| Value::Table(pairs.into_iter().map(|(k, v)| (Value::str(k), v)).collect());
        let grant = self.grant();
        let (handler, args, room) = match ev {
            PluginEvent::Command { command, args, room } => {
                if !self.takes(command) {
                    return Vec::new();
                }
                let list = Value::Table(args.iter().take(64).enumerate().map(|(i, a)| (Value::Int(i as i64 + 1), Value::str(a.clone()))).collect());
                ("on_command", vec![t(vec![("command", Value::str(command.clone())), ("args", list), ("room", Value::Int(*room as i64))])], Some(*room))
            }
            PluginEvent::Message { room, author, text, mention } => {
                if !grant.has(Permission::Messages) || !self.hear(now) {
                    return Vec::new();
                }
                ("on_message", vec![t(vec![("room", Value::Int(*room as i64)), ("author", Value::str(author.clone())), ("text", Value::str(text.clone())), ("mention", Value::Bool(*mention))])], None)
            }
            PluginEvent::Voice { room, member, what } => {
                if !grant.has(Permission::Voice) || !self.hear(now) {
                    return Vec::new();
                }
                ("on_voice", vec![t(vec![("room", Value::Int(*room as i64)), ("member", Value::str(member.clone())), ("what", Value::str(what.key()))])], None)
            }
            PluginEvent::Button { id, room, fields } => {
                let fields = Value::Table(fields.iter().map(|(k, v)| (Value::str(k.clone()), Value::str(v.clone()))).collect());
                let ev = t(vec![("room", room.map_or(Value::Nil, |r| Value::Int(r as i64))), ("fields", fields)]);
                ("on_button", vec![Value::str(id.clone()), ev], *room)
            }
            PluginEvent::Settings => ("on_settings", Vec::new(), None),
        };
        self.call(handler, &args, room, now);
        self.take()
    }

    /// Messages and voice changes are heard up to the limit each minute.
    fn hear(&mut self, now: u64) -> bool {
        if self.heard.0 != now / 60 {
            self.heard = (now / 60, 0);
        }
        self.heard.1 += 1;
        self.heard.1 <= self.limits.events_per_minute
    }

    /// Run the timers that are due.
    pub fn tick(&mut self, now: u64) -> Vec<Out> {
        let due: Vec<String> = {
            let mut c = self.ctx.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let names: Vec<String> = c.timers.iter().filter(|(_, (at, _))| *at <= now).map(|(n, _)| n.clone()).collect();
            for n in &names {
                match c.timers.get(n).copied() {
                    Some((_, Some(every))) => {
                        c.timers.insert(n.clone(), (now + every, Some(every)));
                    }
                    _ => {
                        c.timers.remove(n);
                    }
                }
            }
            names
        };
        let mut out = Vec::new();
        for n in due {
            self.call("on_timer", &[Value::str(n)], None, now);
            out.extend(self.take());
        }
        out
    }

    /// When its next timer is due.
    pub fn next_due(&self) -> Option<u64> {
        self.ctx.lock().unwrap_or_else(std::sync::PoisonError::into_inner).timers.values().map(|(at, _)| *at).min()
    }

    /// The answer to one of its web requests.
    pub fn web_reply(&mut self, r: &WebReply, now: u64) -> Vec<Out> {
        let v = Value::Table(vec![
            (Value::str("name"), Value::str(r.name.clone())),
            (Value::str("ok"), Value::Bool(r.ok)),
            (Value::str("status"), Value::Int(r.status.into())),
            (Value::str("body"), Value::str(r.body.clone())),
            (Value::str("error"), Value::str(r.error.clone())),
            (Value::str("ms"), Value::Int(r.ms.into())),
        ]);
        self.call("on_web", &[v], None, now);
        self.take()
    }

    /// Its panel as it looks now, when it has one. What it asks for while drawing is
    /// dropped: a view only draws.
    pub fn view(&mut self, now: u64) -> Result<Option<Element>> {
        if self.manifest.panel.is_none() {
            return Ok(None);
        }
        let Some(out) = self.call("view", &[], None, now) else {
            let why = self.take().into_iter().find_map(|o| match o {
                Out::Error(m) | Out::Paused(m) => Some(m),
                _ => None,
            });
            return Err(Error::protocol(format!("This plugin's panel stopped: {}", why.unwrap_or_else(|| "it is paused".into()))));
        };
        self.take();
        let e = match out.first() {
            Some(v @ Value::Table(_)) => widgets::panel_element(v, 0, &|c| self.grant().allows_control(c))?,
            _ => Element::Spacer,
        };
        e.check()?;
        Ok(Some(e))
    }
}

/// A slash command as typed in the composer: `/roll 2d6` is `("roll", ["2d6"])`.
pub fn parse_command(text: &str) -> Option<(String, Vec<String>)> {
    let rest = text.trim_start().strip_prefix('/')?;
    let mut words = rest.split_whitespace();
    let name = words.next()?.to_ascii_lowercase();
    if name.is_empty() || name.len() > 32 {
        return None;
    }
    Some((name, words.map(str::to_string).collect()))
}

#[cfg(test)]
mod tests;
