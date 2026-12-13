//! Host bots: bots that run inside the host, made from a recipe, from rules,
//! or from a Lua script (`docs/design/bots.md`).
//!
//! The engine here is pure: events go in, actions come out, and nothing
//! touches the network. The host feeds it what happens in the space and
//! carries out what comes back **as the bot's own member**, through the same
//! checks as any bot (its role, its scopes, the audit log), so a host bot
//! can never do more than a bot invited with the same role and scopes.
//!
//! Its own crate: the host builds on it, and so does a device that manages a
//! host's bots; nothing here needs sockets of its own besides [`botweb`].

pub mod botweb;
pub mod recipes;
pub mod rules;
pub mod script;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

// The protocol crate's modules, under the paths this code was written with.
pub(crate) use freespeak_proto::{bots, error, identity, protocol, roles, storage, words};

use crate::bots::MessageId;
use crate::error::{Error, Result};
use rules::{Cond, Do, RoomRef, Rule, Scope, When};

/// Who did something, as the engine sees them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemberRef {
    pub id: u32,
    pub name: String,
    pub fingerprint: String,
    pub role: u32,
    pub is_bot: bool,
}

/// Something that happened in the space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// `text` only in a room opened to the bot (protocol 3: the host reads
    /// no other room's messages); elsewhere a message only counts.
    Message { room: u32, msg: MessageId, member: MemberRef, text: Option<String> },
    Join { member: MemberRef },
    Leave { member: MemberRef },
    Reaction { room: u32, msg: MessageId, member: MemberRef, emoji: String, added: bool },
    /// A button on a card. `to` is the bot whose card it is (0: any).
    Button { room: u32, msg: MessageId, member: MemberRef, id: String, to: u32 },
    Voice { room: u32, member: MemberRef, joined: bool },
}

impl Event {
    pub fn member(&self) -> &MemberRef {
        match self {
            Self::Message { member, .. }
            | Self::Join { member }
            | Self::Leave { member }
            | Self::Reaction { member, .. }
            | Self::Button { member, .. }
            | Self::Voice { member, .. } => member,
        }
    }
    pub fn room(&self) -> Option<u32> {
        match self {
            Self::Message { room, .. } | Self::Reaction { room, .. } | Self::Button { room, .. } | Self::Voice { room, .. } => Some(*room),
            Self::Join { .. } | Self::Leave { .. } => None,
        }
    }
    pub fn msg(&self) -> Option<MessageId> {
        match self {
            Self::Message { msg, .. } | Self::Reaction { msg, .. } | Self::Button { msg, .. } => Some(*msg),
            _ => None,
        }
    }
    pub fn text(&self) -> &str {
        match self {
            Self::Message { text, .. } => text.as_deref().unwrap_or(""),
            _ => "",
        }
    }
    /// `!name args…` or `/name args…`: the command's name, lower-cased, and its words.
    pub fn command(&self) -> Option<(String, Vec<String>)> {
        let text = self.text().trim_start();
        let rest = text.strip_prefix('!').or_else(|| text.strip_prefix('/'))?;
        let mut words = rest.split_whitespace();
        let name = words.next()?.to_lowercase();
        Some((name, words.map(str::to_string).collect()))
    }
}

/// What a bot does in the space. The host carries it out as the bot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Send { room: u32, text: String, reply_to: Option<MessageId> },
    /// `id` is the card's message id, chosen by the engine so it knows
    /// which button presses are real.
    Card { id: MessageId, room: u32, title: String, text: String, buttons: Vec<(String, String)> },
    React { room: u32, msg: MessageId, emoji: String },
    Delete { room: u32, msg: MessageId },
    SetRole { member: u32, role: u32 },
    Move { member: u32, room: u32 },
    Mute { member: u32, muted: bool },
    Kick { member: u32 },
    /// A post on a Home feed or events block (the bot's role needs Post to Home).
    PostHome { block: u64, fields: Vec<(String, String)> },
    /// Publish a value Home widgets show (`data:<key>`).
    SetData { key: String, value: String },
    /// A message to one member alone (the bot needs the DM scope; the
    /// member's device shows it only if they allowed this bot).
    Whisper { member: u32, text: String },
    /// Open a ticket room for a member (staff and the member see it).
    OpenTicket { member: u32, text: String },
    /// Close a ticket room (`ticket-…`): the member leaves it, staff keep it.
    CloseTicket { room: u32 },
    /// Fetch an `https` address on the bot's web list; the reply comes back
    /// to its script's `on_web` under `name`.
    Fetch { name: String, url: String },
    /// See whether `host:port` takes a connection (a game server, say).
    Check { name: String, host: String, port: u16 },
}

impl Action {
    /// Delete, mute, unmute and kick: never held back by the action limit.
    pub fn is_moderation(&self) -> bool {
        matches!(self, Self::Delete { .. } | Self::Mute { .. } | Self::Kick { .. })
    }

    /// What it does, in plain words (for the audit log).
    pub fn describe(&self) -> String {
        match self {
            Self::Send { room, reply_to: None, .. } => format!("sent a message in node {room}"),
            Self::Send { room, .. } => format!("replied in node {room}"),
            Self::Card { room, title, .. } => format!("sent the card \"{title}\" in node {room}"),
            Self::React { room, emoji, .. } => format!("reacted {emoji} in node {room}"),
            Self::Delete { room, .. } => format!("deleted a message in node {room}"),
            Self::SetRole { member, role } => format!("gave member {member} role {role}"),
            Self::Move { member, room } => format!("moved member {member} to node {room}"),
            Self::Mute { member, muted: true } => format!("muted member {member}"),
            Self::Mute { member, muted: false } => format!("unmuted member {member}"),
            Self::Kick { member } => format!("removed member {member}"),
            Self::PostHome { block, .. } => format!("posted to Home block {block}"),
            Self::SetData { key, .. } => format!("published {key}"),
            Self::Whisper { member, .. } => format!("whispered to member {member}"),
            Self::Fetch { url, .. } => format!("fetched {}", url.chars().take(200).collect::<String>()),
            Self::Check { host, port, .. } => format!("checked {host}:{port}"),
            Self::OpenTicket { member, .. } => format!("opened a ticket for member {member}"),
            Self::CloseTicket { room } => format!("closed ticket node {room}"),
        }
    }
}

/// An action, the bot that takes it, and why (for the audit log).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Out {
    pub bot: u32,
    pub action: Action,
    pub why: String,
}

/// What a bot is made of.
#[derive(Clone, Debug, PartialEq)]
pub enum BotKind {
    /// A ready-made recipe and its settings.
    Recipe { name: String, settings: Vec<(String, String)> },
    Rules(Vec<Rule>),
    /// Lua 5.4 source.
    Script(String),
}

/// Limits on one bot. Every one is a setting, with these defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BotLimits {
    /// Things it may do in the space in one minute; more pauses it.
    pub actions_per_minute: u32,
    /// Lua instructions per event.
    pub instructions: u64,
    /// Milliseconds of processor time one event may use: the watchdog that keeps a stuck
    /// script from holding up the host (and the voice it relays). Time the machine gives
    /// other work does not count, so a busy machine does not pause a bot.
    pub time_ms: u32,
    /// Milliseconds one event may take by the wall clock whatever it is doing: the backstop
    /// for a script that waits rather than works.
    pub wall_ms: u32,
    /// Lua memory, bytes.
    pub memory: usize,
    /// Bytes of saved values.
    pub store_bytes: usize,
}

impl Default for BotLimits {
    fn default() -> Self {
        Self { actions_per_minute: 60, instructions: 1_000_000, time_ms: 250, wall_ms: 1000, memory: 4 << 20, store_bytes: 256 << 10 }
    }
}

/// A host bot as the host keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct BotConfig {
    /// Its member id in the space (given by the host when it is added).
    pub id: u32,
    pub name: String,
    pub enabled: bool,
    /// Why the host paused it, if it did. Cleared by turning it on again.
    pub paused: Option<String>,
    pub kind: BotKind,
    /// The bot's time zone, as minutes from UTC (for daily rules).
    pub utc_offset_minutes: i32,
    pub limits: BotLimits,
    /// The hosts it may reach on the web (`host` or `host:port`). Empty: none.
    pub web: Vec<String>,
}

impl BotConfig {
    pub fn new(name: impl Into<String>, kind: BotKind) -> Self {
        Self { id: 0, name: name.into(), enabled: true, paused: None, kind, utc_offset_minutes: 0, limits: BotLimits::default(), web: Vec::new() }
    }

    pub fn is_script(&self) -> bool {
        match &self.kind {
            BotKind::Script(_) => true,
            BotKind::Recipe { name, .. } => recipes::find(name).is_some_and(|r| r.script),
            BotKind::Rules(_) => false,
        }
    }

    /// Every host it may reach: its web list, and what its recipe needs.
    pub fn web_hosts(&self) -> Vec<String> {
        let mut out = self.web.clone();
        if let BotKind::Recipe { name, settings } = &self.kind {
            out.extend(recipes::web_hosts(name, settings));
        }
        out
    }

    /// The bot's settings file (its script, if any, is kept beside it).
    pub fn format(&self) -> String {
        let mut out = String::from("# FreeSpeak host bot\n");
        let mut pair = |k: &str, v: &str| out.push_str(&format!("{k}={}\n", escape_line(v)));
        pair("name", &self.name);
        pair("enabled", if self.enabled { "yes" } else { "no" });
        if let Some(p) = &self.paused {
            pair("paused", p);
        }
        pair("utc_offset", &self.utc_offset_minutes.to_string());
        pair("actions_per_minute", &self.limits.actions_per_minute.to_string());
        pair("instructions", &self.limits.instructions.to_string());
        pair("time_ms", &self.limits.time_ms.to_string());
        pair("wall_ms", &self.limits.wall_ms.to_string());
        pair("memory", &self.limits.memory.to_string());
        pair("store_bytes", &self.limits.store_bytes.to_string());
        if !self.web.is_empty() {
            pair("web", &self.web.join(" "));
        }
        match &self.kind {
            BotKind::Recipe { name, settings } => {
                pair("recipe", name);
                for (k, v) in settings {
                    pair(&format!("set.{k}"), v);
                }
            }
            BotKind::Script(_) => pair("script", "yes"),
            BotKind::Rules(rules) => {
                // Through the same escaping as every other line: the rule
                // format's own quotes and backslashes must read back as they were.
                for line in rules::format_rules(rules).lines() {
                    if let Some((k, v)) = line.split_once('=') {
                        pair(k, v);
                    }
                }
            }
        }
        out
    }

    /// Read a settings file; `script` is the Lua beside it, if any.
    pub fn parse(id: u32, text: &str, script: Option<String>) -> Result<Self> {
        let mut c = Self::new("", BotKind::Rules(Vec::new()));
        c.id = id;
        let mut recipe = None;
        let mut settings = Vec::new();
        let mut is_script = false;
        let mut rule_lines = Vec::new();
        for line in text.lines() {
            let line = line.trim_end_matches('\r');
            if line.trim_start().starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            let k = k.trim();
            let v = unescape_line(v);
            match k {
                "name" => c.name = v,
                "enabled" => c.enabled = matches!(v.trim(), "yes" | "true" | "1"),
                "paused" => c.paused = Some(v),
                "utc_offset" => c.utc_offset_minutes = number(k, &v)?,
                "actions_per_minute" => c.limits.actions_per_minute = number(k, &v)?,
                "instructions" => c.limits.instructions = number(k, &v)?,
                "time_ms" => c.limits.time_ms = number(k, &v)?,
                "wall_ms" => c.limits.wall_ms = number(k, &v)?,
                "memory" => c.limits.memory = number(k, &v)?,
                "store_bytes" => c.limits.store_bytes = number(k, &v)?,
                "web" => c.web = v.split([' ', ',']).map(str::trim).filter(|h| !h.is_empty()).map(str::to_ascii_lowercase).collect(),
                "recipe" => recipe = Some(v),
                "script" => is_script = true,
                k if k.starts_with("set.") => settings.push((k[4..].to_string(), v)),
                "rule" | "when" | "if" | "do" | "off" => rule_lines.push((k.to_string(), v)),
                _ => {}
            }
        }
        c.kind = if let Some(name) = recipe {
            BotKind::Recipe { name, settings }
        } else if is_script {
            BotKind::Script(script.ok_or_else(|| Error::storage("the bot's script is missing"))?)
        } else {
            BotKind::Rules(rules::parse_rule_lines(rule_lines.iter().map(|(k, v)| (k.as_str(), v.as_str())))?)
        };
        Ok(c)
    }

    fn check(&self) -> Result<()> {
        if self.name.trim().is_empty() || self.name.len() > crate::protocol::MAX_DISPLAY_NAME_BYTES {
            return Err(Error::protocol("a bot needs a name of up to 64 bytes"));
        }
        if !(-14 * 60..=14 * 60).contains(&self.utc_offset_minutes) {
            return Err(Error::protocol("the time zone is out of range"));
        }
        let l = &self.limits;
        if l.actions_per_minute == 0 || l.actions_per_minute > 600 {
            return Err(Error::protocol("actions per minute is 1 to 600"));
        }
        if l.instructions < 10_000 || l.instructions > 100_000_000 {
            return Err(Error::protocol("the instruction limit is 10 000 to 100 000 000"));
        }
        if !(5..=1000).contains(&l.time_ms) {
            return Err(Error::protocol("the time limit is 5 to 1000 milliseconds"));
        }
        if l.wall_ms < l.time_ms || l.wall_ms > 10_000 {
            return Err(Error::protocol("the wall-clock limit is the time limit to 10 000 milliseconds"));
        }
        if l.memory < (256 << 10) || l.memory > (64 << 20) {
            return Err(Error::protocol("the memory limit is 256 KiB to 64 MiB"));
        }
        if l.store_bytes > (16 << 20) {
            return Err(Error::protocol("saved values are at most 16 MiB"));
        }
        if self.web.len() > MAX_WEB_HOSTS {
            return Err(Error::protocol(format!("a bot's web list holds at most {MAX_WEB_HOSTS} hosts")));
        }
        if let Some(bad) = self.web.iter().find(|h| !crate::botweb::valid_entry(h)) {
            return Err(Error::protocol(format!("{bad:?} is not a host name (write example.com or example.com:8080)")));
        }
        Ok(())
    }
}

fn number<T: std::str::FromStr>(key: &str, v: &str) -> Result<T> {
    v.trim().parse().map_err(|_| Error::protocol(format!("{key} must be a number")))
}

fn escape_line(v: &str) -> String {
    v.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "")
}

fn unescape_line(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some(c) => out.push(c),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

// ---- saved values ----

/// A bot's saved values: text, kept per member (by fingerprint), per room,
/// or for the space.
#[derive(Clone, Debug, Default)]
pub struct Store {
    map: BTreeMap<(Scope, String, String), String>,
    bytes: usize,
    cap: usize,
    max_entries: usize,
    dirty: bool,
}

/// Bytes each saved value counts beyond its text: many empty values still cost memory and saving.
pub const STORE_ENTRY_BYTES: usize = 64;
/// Saved values one bot may have.
pub const MAX_STORE_ENTRIES: usize = 10_000;

impl Store {
    pub fn with_cap(cap: usize) -> Self {
        Self { cap, max_entries: MAX_STORE_ENTRIES, ..Default::default() }
    }
    pub fn get(&self, scope: Scope, owner: &str, key: &str) -> Option<&str> {
        self.map.get(&(scope, owner.to_string(), key.to_string())).map(|s| s.as_str())
    }
    pub fn number(&self, scope: Scope, owner: &str, key: &str) -> f64 {
        self.get(scope, owner, key).and_then(|v| v.trim().parse().ok()).unwrap_or(0.0)
    }
    /// Set (or, with `None`, clear) a value. False when it would go over the cap.
    pub fn set(&mut self, scope: Scope, owner: &str, key: &str, value: Option<String>) -> bool {
        let k = (scope, owner.to_string(), key.to_string());
        let old = self.map.get(&k).map_or(0, |v| STORE_ENTRY_BYTES + owner.len() + key.len() + v.len());
        let new = value.as_ref().map_or(0, |v| STORE_ENTRY_BYTES + owner.len() + key.len() + v.len());
        if new > old && self.bytes - old + new > self.cap {
            return false;
        }
        if old == 0 && new > 0 && self.map.len() >= self.max_entries {
            return false;
        }
        self.bytes = self.bytes - old + new;
        match value {
            Some(v) => self.map.insert(k, v),
            None => self.map.remove(&k),
        };
        self.dirty = true;
        true
    }
    pub fn bytes(&self) -> usize {
        self.bytes
    }
    /// The members with the highest `key`, highest first.
    pub fn top(&self, key: &str, n: usize) -> Vec<(String, f64)> {
        let mut all: Vec<(String, f64)> = self
            .map
            .iter()
            .filter(|((s, _, k), _)| *s == Scope::Member && k == key)
            .filter_map(|((_, owner, _), v)| v.trim().parse().ok().map(|n| (owner.clone(), n)))
            .collect();
        all.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        all.truncate(n);
        all
    }
    pub fn format(&self) -> String {
        let mut out = String::new();
        for ((scope, owner, key), v) in &self.map {
            out.push_str(&format!("{} {} {} {}\n", scope.as_str(), rules::quote(owner), rules::quote(key), rules::quote(v)));
        }
        out
    }
    pub fn parse(text: &str, cap: usize) -> Self {
        // No caps while loading: values saved before a cap changed are kept, not lost.
        let mut s = Self { cap: usize::MAX, max_entries: usize::MAX, ..Default::default() };
        for line in text.lines() {
            let Ok(w) = rules::split_words(line) else { continue };
            if w.len() != 4 {
                continue;
            }
            let Ok(scope) = Scope::parse(&w[0].value) else { continue };
            s.set(scope, &w[1].value, &w[2].value, Some(w[3].value.clone()));
        }
        s.cap = cap;
        s.max_entries = MAX_STORE_ENTRIES;
        s.dirty = false;
        s
    }
}

// ---- the engine ----

/// Consecutive failures that pause a bot.
pub const PAUSE_AFTER_ERRORS: u32 = 5;
/// How deep `run` may nest.
const MAX_RUN_DEPTH: usize = 4;
/// Rule runs and actions one bot may do for one event or tick: depth alone
/// lets a rule of many `run`s fan out to millions.
const MAX_RULE_WORK: usize = 1000;
/// `matches` steps one bot may take for one event: enough for every rule to
/// scan a long message, while a pathological pattern cannot stall the host.
const GLOB_STEPS: usize = 20_000_000;
/// Script time all bots' timers get each second, and the most saved up: a quarter of the
/// host's thread at most, however many bots there are.
const TICK_SCRIPT_US_PER_SEC: i64 = 250_000;
const TICK_SCRIPT_US_MAX: i64 = 1_000_000;
/// Actions a bot may have waiting at once (after `wait` and timeouts).
const MAX_LATER: usize = 1000;
/// Cards a bot remembers (their buttons are checked against these).
const MAX_CARDS: usize = 500;
/// Events one member may cause in a minute; more are ignored, so one
/// person cannot use up a bot's actions for everyone.
pub const MEMBER_EVENTS_PER_MINUTE: u32 = 20;
/// Script time one member's events may use a minute, across all bots. Each
/// member has their own, so one member's flood cannot use up the time the
/// scripts (moderation among them) need for everyone else.
const MEMBER_SCRIPT_US_PER_MINUTE: i64 = 500_000;
/// Hosts on one bot's web list.
pub const MAX_WEB_HOSTS: usize = 16;
/// Web requests and checks one bot may make a minute.
pub const WEB_PER_MINUTE: u32 = 12;

/// Longest wait, timeout or repeat a rule or script may ask for.
pub const MAX_DELAY_SECS: u64 = 366 * 86_400;

/// How many remembered cooldowns a bot keeps before the ones that ran out are dropped.
const LAST_RUN_PRUNE_AT: usize = 4096;

struct Running {
    config: BotConfig,
    // Shared, so running a rule does not copy it.
    rules: Arc<Vec<Rule>>,
    script: Option<script::LuaBot>,
    store: Arc<Mutex<Store>>,
    /// When each rule last ran: (rule, member fingerprint or "").
    last_run: HashMap<(usize, String), u64>,
    /// When each timed rule runs next.
    due: Vec<Option<u64>>,
    later: Vec<(u64, Action, String)>,
    window: (u64, u32),
    /// Web requests this minute: (minute, count).
    web_window: (u64, u32),
    errors: u32,
    /// Cards this bot sent: id, room and button ids. A button press counts
    /// only on one of these, in its room, with one of its ids.
    cards: std::collections::VecDeque<(MessageId, u32, Vec<String>)>,
    /// The state file as last written.
    saved_state: String,
}

impl Running {
    /// What must survive a restart besides values: unmutes still to come
    /// (a timeout must not become a mute for ever) and the cards sent.
    fn format_state(&self) -> String {
        let mut out = String::new();
        for (due, a, _) in &self.later {
            if let Action::Mute { member, muted: false } = a {
                out.push_str(&format!("unmute {member} {due}\n"));
            }
        }
        for (id, room, ids) in &self.cards {
            out.push_str(&format!("card {} {room}", script::hex(id)));
            for b in ids {
                out.push(' ');
                out.push_str(&rules::quote(b));
            }
            out.push('\n');
        }
        out
    }

    fn load_state(&mut self, text: &str) {
        for line in text.lines() {
            let Ok(w) = rules::split_words(line) else { continue };
            let v: Vec<&str> = w.iter().map(|x| x.value.as_str()).collect();
            match v.as_slice() {
                ["unmute", member, due] => {
                    if let (Ok(member), Ok(due)) = (member.parse(), due.parse()) {
                        if self.later.len() < 2 * MAX_LATER {
                            self.later.push((due, Action::Mute { member, muted: false }, "a timeout ending".into()));
                        }
                    }
                }
                ["card", id, room, ids @ ..] => {
                    if let (Some(id), Ok(room)) = (script::unhex(id), room.parse()) {
                        self.remember_card(id, room, ids.iter().map(|s| s.to_string()).collect());
                    }
                }
                _ => {}
            }
        }
    }

    fn remember_card(&mut self, id: MessageId, room: u32, ids: Vec<String>) {
        if ids.is_empty() {
            return;
        }
        if self.cards.len() >= MAX_CARDS {
            self.cards.pop_front();
        }
        self.cards.push_back((id, room, ids));
    }

    fn card_has(&self, msg: &MessageId, room: u32, button: &str) -> bool {
        self.cards.iter().any(|(id, r, ids)| id == msg && *r == room && ids.iter().any(|b| b == button))
    }
}

/// What the host shows about one bot.
#[derive(Clone, Debug, PartialEq)]
pub struct BotStatus {
    pub config: BotConfig,
    /// Each rule in plain words (for recipes, the rules the recipe makes).
    pub summaries: Vec<String>,
    pub stored_bytes: usize,
}

pub struct Engine {
    bots: BTreeMap<u32, Running>,
    dir: Option<PathBuf>,
    rng: u64,
    /// Names seen, by fingerprint, for leaderboards.
    names: HashMap<String, String>,
    /// Bots paused since the host last asked, and why.
    newly_paused: Vec<(u32, String)>,
    /// Actions dropped for going over a bot's limit since the host last asked.
    dropped: Vec<(u32, String)>,
    /// Events each member caused this minute: fingerprint -> (minute, count, script microseconds left).
    member_events: HashMap<String, (u64, u32, i64)>,
    /// The event being handled comes from a member over their share: only moderation runs.
    over_cap: bool,
    /// The event's text, lower-cased once for every rule.
    event_text: String,
    /// Rule work left for the bot and event being handled, and whether running out was reported.
    work: (usize, bool),
    /// Pattern-matching steps left for the bot and event being handled.
    /// and whether running out was reported.
    glob_steps: (usize, bool),
    /// Script time all bots' timers may still use: (when last refilled, microseconds left).
    script_time: (u64, i64),
    /// Where the next tick starts in the bot list.
    tick_turn: usize,
    /// The rooms opened to each bot: it reads messages' text only there.
    open_rooms: HashMap<u32, std::collections::HashSet<u32>>,
}

impl Engine {
    /// An engine that keeps nothing on disk (tests, and trying a rule out).
    pub fn in_memory(seed: u64) -> Self {
        Self {
            bots: BTreeMap::new(),
            dir: None,
            rng: seed | 1,
            names: HashMap::new(),
            newly_paused: Vec::new(),
            dropped: Vec::new(),
            member_events: HashMap::new(),
            work: (MAX_RULE_WORK, false),
            glob_steps: (GLOB_STEPS, false),
            over_cap: false,
            event_text: String::new(),
            script_time: (0, TICK_SCRIPT_US_MAX),
            tick_turn: 0,
            open_rooms: HashMap::new(),
        }
    }

    /// Load every bot under `dir`. A bot that does not load is listed in
    /// the problems and left out; the others run.
    pub fn load(dir: &Path, now: u64) -> (Self, Vec<String>) {
        let seed = crate::identity::random_bytes::<8>().map(u64::from_le_bytes).unwrap_or(now);
        let mut e = Self::in_memory(seed);
        e.dir = Some(dir.to_path_buf());
        let mut problems = Vec::new();
        let Ok(entries) = std::fs::read_dir(dir) else { return (e, problems) };
        let mut ids: Vec<u32> = entries
            .filter_map(|x| x.ok())
            .filter_map(|x| x.file_name().to_str().and_then(|n| n.strip_suffix(".bot")).and_then(|n| n.parse().ok()))
            .collect();
        ids.sort();
        for id in ids {
            let text = std::fs::read_to_string(dir.join(format!("{id}.bot"))).unwrap_or_default();
            let script = std::fs::read_to_string(dir.join(format!("{id}.lua"))).ok();
            let values = std::fs::read_to_string(dir.join(format!("{id}.values"))).unwrap_or_default();
            let state = std::fs::read_to_string(dir.join(format!("{id}.state"))).unwrap_or_default();
            match BotConfig::parse(id, &text, script).and_then(|c| e.start(c, Some(&values), Some(&state), now)) {
                Ok(()) => {}
                Err(err) => problems.push(format!("bot {id}: {err}")),
            }
        }
        (e, problems)
    }

    /// Add a bot, or replace the one with the same id; it starts at once.
    /// A rule or script that does not load is refused, with what is wrong.
    /// Turn a bot on (which also clears a pause) or off.
    pub fn set_enabled(&mut self, id: u32, on: bool, now: u64) -> Result<()> {
        let mut c = self.config(id).cloned().ok_or_else(|| Error::protocol("no such host bot"))?;
        c.enabled = on;
        self.put(c, now)
    }

    pub fn put(&mut self, mut config: BotConfig, now: u64) -> Result<()> {
        if config.id == 0 {
            return Err(Error::protocol("a host bot needs its member id"));
        }
        // Turning a bot on again clears why it was paused.
        if config.enabled {
            config.paused = None;
        }
        let values = self.bots.get(&config.id).map(|r| r.store.lock().unwrap_or_else(std::sync::PoisonError::into_inner).format());
        let state = self.bots.get(&config.id).map(Running::format_state);
        self.start(config.clone(), values.as_deref(), state.as_deref(), now)?;
        self.save_config(&config)
    }

    fn start(&mut self, config: BotConfig, values: Option<&str>, state: Option<&str>, now: u64) -> Result<()> {
        config.check()?;
        let store = Arc::new(Mutex::new(Store::parse(values.unwrap_or(""), config.limits.store_bytes)));
        let (rules, script) = match &config.kind {
            BotKind::Rules(r) => (r.clone(), None),
            BotKind::Recipe { name, settings } => match recipes::build(name, settings)? {
                recipes::Built::Rules(r) => (r, None),
                recipes::Built::Script(src) => (Vec::new(), Some(src)),
            },
            BotKind::Script(src) => (Vec::new(), Some(src.clone())),
        };
        let mut rules = rules;
        for c in rules.iter_mut().flat_map(|r| r.conds.iter_mut()) {
            if let Cond::Contains(t) | Cond::StartsWith(t) | Cond::Is(t) | Cond::Matches(t) = c {
                *t = t.to_lowercase();
            }
        }
        let script = match script {
            Some(src) => Some(script::LuaBot::new(&src, &config.limits, store.clone())?),
            None => None,
        };
        let mut r = Running {
            due: vec![None; rules.len()],
            rules: Arc::new(rules),
            script,
            store,
            last_run: HashMap::new(),
            later: Vec::new(),
            window: (0, 0),
            web_window: (0, 0),
            errors: 0,
            cards: std::collections::VecDeque::new(),
            saved_state: String::new(),
            config,
        };
        r.load_state(state.unwrap_or(""));
        let offset = r.config.utc_offset_minutes;
        for (i, rule) in r.rules.iter().enumerate() {
            r.due[i] = first_due(&rule.when, now, offset);
        }
        self.bots.insert(r.config.id, r);
        Ok(())
    }

    /// Remove a bot and its files. Returns the members its timeouts still
    /// had muted, for the host to unmute now.
    pub fn remove(&mut self, id: u32) -> Vec<u32> {
        let removed = self.bots.remove(&id);
        if let Some(dir) = &self.dir {
            for ext in ["bot", "lua", "values", "state"] {
                let _ = std::fs::remove_file(dir.join(format!("{id}.{ext}")));
            }
        }
        removed
            .map(|r| {
                r.later
                    .iter()
                    .filter_map(|(_, a, _)| match a {
                        Action::Mute { member, muted: false } => Some(*member),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Check a bot would start, without starting it (before the host makes
    /// a member for it). Returns warnings: what it does that needs
    /// messages' text works only in rooms opened to it.
    pub fn validate(config: &BotConfig) -> Result<Vec<String>> {
        let mut c = config.clone();
        c.id = u32::MAX;
        let mut e = Self::in_memory(1);
        e.start(c, None, None, 0)?;
        let r = &e.bots[&u32::MAX];
        let mut warnings = Vec::new();
        for rule in r.rules.iter() {
            let needs = matches!(rule.when, When::Command { .. })
                || rule.conds.iter().any(|c| matches!(c, Cond::Contains(_) | Cond::StartsWith(_) | Cond::Is(_) | Cond::Matches(_)));
            if needs {
                warnings.push(format!("\"{}\" needs the text of messages: it works only in rooms opened to this bot", rule.name));
            }
        }
        if r.script.is_some() {
            warnings.push("a script sees the text of messages only in rooms opened to this bot".to_string());
        }
        Ok(warnings)
    }

    /// The rooms opened to each bot (the host's setting). Elsewhere a bot
    /// sees that a message was sent, not what it says.
    pub fn set_open_rooms(&mut self, open: HashMap<u32, std::collections::HashSet<u32>>) {
        self.open_rooms = open;
    }

    pub fn is_empty(&self) -> bool {
        self.bots.is_empty()
    }

    /// Bots paused since the last call, and why.
    pub fn take_paused(&mut self) -> Vec<(u32, String)> {
        std::mem::take(&mut self.newly_paused)
    }

    /// Actions dropped for going over a bot's limit since the last call.
    pub fn take_dropped(&mut self) -> Vec<(u32, String)> {
        std::mem::take(&mut self.dropped)
    }

    pub fn is_host_bot(&self, id: u32) -> bool {
        self.bots.contains_key(&id)
    }

    pub fn ids(&self) -> Vec<u32> {
        self.bots.keys().copied().collect()
    }

    pub fn status(&self) -> Vec<BotStatus> {
        self.bots
            .values()
            .map(|r| BotStatus {
                config: r.config.clone(),
                summaries: r.rules.iter().map(Rule::summary).collect(),
                stored_bytes: r.store.lock().unwrap_or_else(std::sync::PoisonError::into_inner).bytes(),
            })
            .collect()
    }

    pub fn config(&self, id: u32) -> Option<&BotConfig> {
        self.bots.get(&id).map(|r| &r.config)
    }

    /// A saved value, for tests and the host's own views.
    pub fn value(&self, id: u32, scope: Scope, owner: &str, key: &str) -> Option<String> {
        self.bots.get(&id)?.store.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(scope, owner, key).map(str::to_string)
    }

    /// Pause a bot and say why. It stays paused until turned on again.
    pub fn pause(&mut self, id: u32, why: &str) {
        let Some(r) = self.bots.get_mut(&id) else { return };
        r.config.paused = Some(why.to_string());
        // What it was going to do is dropped, but not the end of a timeout.
        r.later.retain(|(_, a, _)| matches!(a, Action::Mute { muted: false, .. }));
        self.newly_paused.push((id, why.to_string()));
        let c = r.config.clone();
        let _ = self.save_config(&c);
    }

    fn save_config(&self, c: &BotConfig) -> Result<()> {
        let Some(dir) = &self.dir else { return Ok(()) };
        std::fs::create_dir_all(dir)?;
        if let BotKind::Script(src) = &c.kind {
            crate::storage::atomic_write(&dir.join(format!("{}.lua", c.id)), src.as_bytes())?;
        } else {
            let _ = std::fs::remove_file(dir.join(format!("{}.lua", c.id)));
        }
        crate::storage::atomic_write(&dir.join(format!("{}.bot", c.id)), c.format().as_bytes())
    }

    /// Save values that changed.
    pub fn flush(&mut self) {
        let Some(dir) = self.dir.clone() else { return };
        for (id, r) in self.bots.iter_mut() {
            let state = r.format_state();
            if state != r.saved_state {
                let _ = std::fs::create_dir_all(&dir);
                if crate::storage::atomic_write(&dir.join(format!("{id}.state")), state.as_bytes()).is_ok() {
                    r.saved_state = state;
                }
            }
            let mut s = r.store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if s.dirty {
                let _ = std::fs::create_dir_all(&dir);
                if crate::storage::atomic_write(&dir.join(format!("{id}.values")), s.format().as_bytes()).is_ok() {
                    s.dirty = false;
                }
            }
        }
    }

    fn next_rand(&mut self) -> u64 {
        // xorshift64*: dice and chances, not secrets.
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Something happened: what do the bots do?
    pub fn handle(&mut self, ev: &Event, now: u64) -> Vec<Out> {
        let m = ev.member();
        if !m.fingerprint.is_empty() && !m.name.is_empty() {
            if self.names.len() > 100_000 {
                self.names.clear();
            }
            self.names.insert(m.fingerprint.clone(), m.name.clone());
        }
        // Bots do not answer bots: no loops, no bot-to-bot floods.
        if m.is_bot || self.bots.contains_key(&m.id) {
            return Vec::new();
        }
        // One member's share of the bots' attention (the host's own user
        // is not limited).
        let mut over = false;
        let member = (m.id != 0 && !m.fingerprint.is_empty()).then(|| m.fingerprint.clone());
        if let Some(fp) = &member {
            let minute = now / 60;
            if self.member_events.len() > 100_000 {
                self.member_events.retain(|_, (mi, _, _)| *mi == minute);
            }
            let e = self.member_events.entry(fp.clone()).or_insert((minute, 0, MEMBER_SCRIPT_US_PER_MINUTE));
            if e.0 != minute {
                *e = (minute, 0, MEMBER_SCRIPT_US_PER_MINUTE);
            }
            e.1 += 1;
            over = e.1 > MEMBER_EVENTS_PER_MINUTE;
        }
        // Over the cap, messages still go through the moderation rules (and
        // nothing else: no scripts, no saved values); other events are ignored.
        if over && !matches!(ev, Event::Message { .. }) {
            return Vec::new();
        }
        self.over_cap = over;
        self.event_text = ev.text().to_lowercase();
        let mut out = Vec::new();
        let only = match ev {
            Event::Button { to, .. } if *to != 0 => Some(*to),
            _ => None,
        };
        for id in self.ids() {
            if !self.live(id) || only.is_some_and(|to| to != id) {
                continue;
            }
            // The text, only where the room is opened to this bot.
            let unread;
            let ev = match ev {
                Event::Message { room, msg, member, text: Some(_) } if !self.open_rooms.get(&id).is_some_and(|r| r.contains(room)) => {
                    unread = Event::Message { room: *room, msg: *msg, member: member.clone(), text: None };
                    &unread
                }
                // Which emoji is a sealed message's inside: only where the room is opened.
                Event::Reaction { room, .. } if !self.open_rooms.get(&id).is_some_and(|r| r.contains(room)) => continue,
                _ => ev,
            };
            // A button counts only on a card this bot sent, in that card's
            // room, with one of that card's buttons.
            if let Event::Button { room, msg, id: pressed, .. } = ev {
                if !self.bots[&id].card_has(msg, *room, pressed) {
                    continue;
                }
            }
            let picked: Vec<usize> = {
                let r = &self.bots[&id];
                r.rules.iter().enumerate().filter(|(_, rule)| rule.enabled && triggers(&rule.when, ev)).map(|(i, _)| i).collect()
            };
            let mut acts = Vec::new();
            self.work = (MAX_RULE_WORK, false);
            self.glob_steps = (GLOB_STEPS, false);
            for i in picked {
                self.fire(id, i, Some(ev), now, 0, &mut acts);
            }
            let left = member.as_ref().map_or(1, |fp| self.member_events[fp].2);
            if !over && self.bots[&id].script.is_some() && left > 0 {
                let start = std::time::Instant::now();
                self.run_script(id, ScriptCall::Event(ev), now, &mut acts);
                let spent = i64::try_from(start.elapsed().as_micros()).unwrap_or(i64::MAX);
                if let Some(e) = member.as_ref().and_then(|fp| self.member_events.get_mut(fp)) {
                    e.2 = e.2.saturating_sub(spent);
                    if e.2 <= 0 {
                        self.dropped.push((id, "one member used up their script time for this minute: scripts skip their events until the next".into()));
                    }
                }
            }
            if over {
                acts.retain(|(a, _, _)| a.is_moderation());
            }
            self.admit(id, acts, now, &mut out);
        }
        self.over_cap = false;
        self.event_text.clear();
        out
    }

    fn refill_script_time(&mut self, now: u64) {
        let (last, left) = self.script_time;
        let refill = now.saturating_sub(last).min(60) as i64 * TICK_SCRIPT_US_PER_SEC;
        self.script_time = (now.max(last), left.saturating_add(refill).min(TICK_SCRIPT_US_MAX));
    }

    /// Time passed: timed rules, script timers, and anything waiting.
    pub fn tick(&mut self, now: u64) -> Vec<Out> {
        let mut out = Vec::new();
        self.refill_script_time(now);
        let mut ids = self.ids();
        let n = ids.len().max(1);
        // Whoever had to wait last time goes first, so no bot waits for ever.
        ids.rotate_left(self.tick_turn % n);
        let mut waited = false;
        for (at, id) in ids.into_iter().enumerate() {
            let mut acts = Vec::new();
            // Waiting actions that are due. A timeout ends even while the
            // bot is paused or off (pausing keeps only those).
            {
                let r = self.bots.get_mut(&id).unwrap();
                // In the order they fall due, so a mute and its unmute due in one tick keep theirs.
                let (mut due, wait): (Vec<_>, Vec<_>) = std::mem::take(&mut r.later).into_iter().partition(|l| l.0 <= now);
                r.later = wait;
                due.sort_by_key(|l| l.0);
                acts.extend(due.into_iter().map(|(_, a, why)| (a, why, 0)));
            }
            if !self.live(id) {
                for (a, why, _) in acts {
                    if matches!(a, Action::Mute { muted: false, .. }) {
                        out.push(Out { bot: id, action: a, why });
                    }
                }
                continue;
            }
            let due: Vec<usize> = {
                let r = &self.bots[&id];
                (0..r.rules.len()).filter(|i| r.rules[*i].enabled && r.due[*i].is_some_and(|t| t <= now)).collect()
            };
            self.work = (MAX_RULE_WORK, false);
            self.glob_steps = (GLOB_STEPS, false);
            for i in due {
                let r = self.bots.get_mut(&id).unwrap();
                let offset = r.config.utc_offset_minutes;
                let when = r.rules[i].when.clone();
                r.due[i] = next_due(&when, now, offset);
                if when == When::Start {
                    let key = format!("started.{}", r.rules[i].name);
                    let mut s = r.store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    if s.get(Scope::Space, "", &key).is_some() {
                        continue;
                    }
                    s.set(Scope::Space, "", &key, Some("yes".into()));
                }
                self.fire(id, i, None, now, 0, &mut acts);
            }
            if self.bots[&id].script.is_some() {
                // Timers of all bots share the host's time: once it is spent, the rest wait.
                if self.script_time.1 > 0 {
                    let start = std::time::Instant::now();
                    self.run_script(id, ScriptCall::Tick, now, &mut acts);
                    self.script_time.1 -= i64::try_from(start.elapsed().as_micros()).unwrap_or(i64::MAX);
                } else if !waited {
                    waited = true;
                    self.tick_turn = (self.tick_turn + at) % n;
                }
            }
            self.admit(id, acts, now, &mut out);
        }
        out
    }

    /// A web request a bot made has an answer: its script's `on_web` hears it.
    pub fn web_reply(&mut self, reply: &crate::botweb::Reply, now: u64) -> Vec<Out> {
        let mut out = Vec::new();
        let id = reply.bot;
        if !self.live(id) || self.bots[&id].script.is_none() {
            return out;
        }
        // At most a quarter of the script's memory: a big page must not be
        // what pauses the bot.
        let cap = (self.bots[&id].config.limits.memory / 4).min(crate::botweb::MAX_BODY as usize);
        let mut r = reply.clone();
        if r.body.len() > cap {
            let mut end = cap;
            while !r.body.is_char_boundary(end) {
                end -= 1;
            }
            r.body.truncate(end);
        }
        let mut acts = Vec::new();
        self.run_script(id, ScriptCall::Web(&r), now, &mut acts);
        self.admit(id, acts, now, &mut out);
        out
    }

    /// The soonest time anything is due, so the host knows when to call [`Self::tick`].
    pub fn next_due(&self) -> Option<u64> {
        self.bots
            .values()
            .filter(|r| r.config.enabled && r.config.paused.is_none())
            .flat_map(|r| {
                r.due
                    .iter()
                    .flatten()
                    .copied()
                    .chain(r.script.as_ref().and_then(|s| s.next_due()))
            })
            // Waiting unmutes count even for a paused bot.
            .chain(self.bots.values().flat_map(|r| r.later.iter().map(|l| l.0)))
            .min()
    }

    fn live(&self, id: u32) -> bool {
        self.bots.get(&id).is_some_and(|r| r.config.enabled && r.config.paused.is_none())
    }

    /// Run rule `i` of bot `id` if its conditions hold, adding what it does to `acts`.
    fn fire(&mut self, id: u32, i: usize, ev: Option<&Event>, now: u64, depth: usize, acts: &mut Vec<(Action, String, u64)>) {
        if self.over_cap && !{ let rules = &self.bots[&id].rules; rules[i].moderates_via(rules) } {
            return;
        }
        if !self.spend(id) {
            return;
        }
        let chance_rolls: Vec<u64> = {
            let n = self.bots[&id].rules[i].conds.iter().filter(|c| matches!(c, Cond::Chance(_))).count();
            (0..n).map(|_| self.next_rand() % 100).collect()
        };
        let r = self.bots.get_mut(&id).unwrap();
        let rules = r.rules.clone();
        let rule = &rules[i];
        let member_fp = ev.map(|e| e.member().fingerprint.clone()).unwrap_or_default();
        let mut rolls = chance_rolls.into_iter();
        if !rule.conds.is_empty() {
            // The text this bot may read: all of it (lower-cased by `handle`) or none.
            let text: &str = if ev.is_some_and(|e| !e.text().is_empty()) { &self.event_text } else { "" };
            let store = r.store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            for c in &rule.conds {
                let mut held = cond_holds(c, ev, text, &mut self.glob_steps.0, &store, &r.last_run, i, now, &mut rolls);
                // Matching gave up: a message built to be too hard to match
                // must not slip past moderation, so a moderation rule counts it.
                if !held && matches!(c, Cond::Matches(_)) && self.glob_steps.0 == 0 {
                    held = rule.moderates_via(&rules);
                    if !self.glob_steps.1 {
                        self.glob_steps.1 = true;
                        self.dropped.push((id, "a message was too hard to match: moderation rules counted it as a match, the rest as none".into()));
                    }
                }
                if !held {
                    return;
                }
            }
        }
        // A cooldown that has run out is the same as none: forget those before the map grows
        // with every member who ever set a rule off.
        if r.last_run.len() >= LAST_RUN_PRUNE_AT {
            let longest = |rule: usize| -> u64 {
                rules.get(rule).map_or(0, |ru| ru.conds.iter().filter_map(|c| match c { Cond::Cooldown { secs, .. } => Some(*secs), _ => None }).max().unwrap_or(0))
            };
            r.last_run.retain(|(rule, _), t| now.saturating_sub(*t) < longest(*rule));
        }
        // Over the share, nothing is remembered: no cooldowns, no values.
        for c in rule.conds.iter().filter(|_| !self.over_cap) {
            if let Cond::Cooldown { per_member, .. } = c {
                let who = if *per_member { member_fp.clone() } else { String::new() };
                r.last_run.insert((i, who), now);
            }
        }
        let why = format!("rule \"{}\"", rule.name);
        let mut delay = 0u64;
        for d in &rule.actions {
            if !self.spend(id) {
                return;
            }
            let text_of = |e: &mut Engine, t: &str| e.expand(id, t, ev);
            match d {
                Do::Wait(s) => delay = delay.saturating_add(*s),
                Do::Set { .. } | Do::Add { .. } if self.over_cap => {}
                Do::Set { scope, key, value } => {
                    let v = text_of(self, value);
                    let owner = owner_of(*scope, ev);
                    let ok = self.bots[&id].store.lock().unwrap_or_else(std::sync::PoisonError::into_inner).set(*scope, &owner, key, Some(v));
                    if !ok {
                        self.pause(id, "its saved values are full");
                        return;
                    }
                }
                Do::Add { scope, key, number } => {
                    let owner = owner_of(*scope, ev);
                    let store = self.bots[&id].store.clone();
                    let mut s = store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    let v = s.number(*scope, &owner, key) + number;
                    if !s.set(*scope, &owner, key, Some(format_number(v))) {
                        drop(s);
                        self.pause(id, "its saved values are full");
                        return;
                    }
                }
                Do::Timeout(secs) => {
                    if let Some(member) = ev.map(|e| e.member().id).filter(|m| *m != 0) {
                        acts.push((Action::Mute { member, muted: true }, why.clone(), delay));
                        acts.push((Action::Mute { member, muted: false }, why.clone(), delay.saturating_add(*secs).max(1)));
                    }
                }
                Do::Run(name) => {
                    if depth < MAX_RUN_DEPTH {
                        if let Some(j) = self.bots[&id].rules.iter().position(|r| &r.name == name) {
                            let mut inner = Vec::new();
                            self.fire(id, j, ev, now, depth + 1, &mut inner);
                            acts.extend(inner.into_iter().map(|(a, w, d)| (a, w, d + delay)));
                        }
                    }
                }
                other => {
                    for a in self.actions_for(id, other, ev) {
                        acts.push((a, why.clone(), delay));
                    }
                }
            }
        }
    }

    /// One step of rule work for the current event; false once it is spent,
    /// reported once so the host's audit log says why the bot stopped.
    fn spend(&mut self, id: u32) -> bool {
        if self.work.0 > 0 {
            self.work.0 -= 1;
            return true;
        }
        if !self.work.1 {
            self.work.1 = true;
            self.dropped.push((id, format!("its rules stopped after {MAX_RULE_WORK} steps for one event")));
        }
        false
    }

    /// The space actions one `do` makes, with its text filled in.
    fn actions_for(&mut self, id: u32, d: &Do, ev: Option<&Event>) -> Vec<Action> {
        let room = |r: &RoomRef| match r {
            RoomRef::Id(x) => Some(*x),
            RoomRef::Here => ev.and_then(Event::room),
        };
        let member = ev.map(|e| e.member().id).filter(|m| *m != 0);
        let msg = ev.and_then(|e| e.msg().map(|m| (e.room().unwrap_or(0), m)));
        match d {
            Do::Send { room: r, text } => room(r).map(|room| Action::Send { room, text: self.expand(id, text, ev), reply_to: None }).into_iter().collect(),
            Do::Reply { text } => match ev.and_then(Event::room) {
                Some(room) => vec![Action::Send { room, text: self.expand(id, text, ev), reply_to: ev.and_then(Event::msg) }],
                None => Vec::new(),
            },
            Do::Card { room: r, title, text, buttons } => match room(r) {
                Some(room) => vec![Action::Card {
                    id: crate::bots::new_id().unwrap_or_else(|_| {
                        let mut id = [0u8; 16];
                        id[..8].copy_from_slice(&self.next_rand().to_le_bytes());
                        id[8..].copy_from_slice(&self.next_rand().to_le_bytes());
                        id
                    }),
                    room,
                    title: self.expand(id, title, ev),
                    text: self.expand(id, text, ev),
                    buttons: buttons.clone(),
                }],
                None => Vec::new(),
            },
            Do::React { emoji } => msg.map(|(room, msg)| Action::React { room, msg, emoji: emoji.clone() }).into_iter().collect(),
            Do::Delete => match ev {
                Some(Event::Message { room, msg, .. }) => vec![Action::Delete { room: *room, msg: *msg }],
                _ => Vec::new(),
            },
            Do::GiveRole(role) => member.map(|m| Action::SetRole { member: m, role: *role }).into_iter().collect(),
            Do::RemoveRole(role) => match ev {
                Some(e) if e.member().role == *role && e.member().id != 0 => {
                    vec![Action::SetRole { member: e.member().id, role: crate::roles::ROLE_MEMBER }]
                }
                _ => Vec::new(),
            },
            Do::Move(room) => member.map(|m| Action::Move { member: m, room: *room }).into_iter().collect(),
            Do::Mute => member.map(|m| Action::Mute { member: m, muted: true }).into_iter().collect(),
            Do::Unmute => member.map(|m| Action::Mute { member: m, muted: false }).into_iter().collect(),
            Do::Kick => member.map(|m| Action::Kick { member: m }).into_iter().collect(),
            Do::PostHome { block, title, text } => {
                let mut fields = vec![("title".to_string(), self.expand(id, title, ev))];
                let body = self.expand(id, text, ev);
                if !body.is_empty() {
                    fields.push(("body".to_string(), body));
                }
                vec![Action::PostHome { block: *block, fields }]
            }
            Do::SetData { key, value } => vec![Action::SetData { key: key.clone(), value: self.expand(id, value, ev) }],
            Do::Whisper { text } => member.map(|m| Action::Whisper { member: m, text: self.expand(id, text, ev) }).into_iter().collect(),
            Do::OpenTicket { text } => member.map(|m| Action::OpenTicket { member: m, text: self.expand(id, text, ev) }).into_iter().collect(),
            Do::CloseTicket => ev.and_then(Event::room).map(|room| Action::CloseTicket { room }).into_iter().collect(),
            Do::Timeout(_) | Do::Wait(_) | Do::Set { .. } | Do::Add { .. } | Do::Run(_) => Vec::new(),
        }
    }

    fn run_script(&mut self, id: u32, call: ScriptCall, now: u64, acts: &mut Vec<(Action, String, u64)>) {
        let r = self.bots.get_mut(&id).unwrap();
        let Some(lua) = r.script.as_mut() else { return };
        let (list, result) = match call {
            ScriptCall::Event(ev) => split(lua.on_event(ev, now)),
            // The timers that did run keep what they did, even when another failed.
            ScriptCall::Tick => lua.on_tick(now),
            ScriptCall::Web(reply) => split(lua.on_web(reply, now)),
        };
        match result {
            Ok(()) => {
                r.errors = 0;
                acts.extend(list);
            }
            Err(script::Failure::Limit(what)) => self.pause(id, &format!("its script went over its {what} limit")),
            Err(script::Failure::Error(msg)) => {
                acts.extend(list);
                let r = self.bots.get_mut(&id).unwrap();
                r.errors += 1;
                if r.errors >= PAUSE_AFTER_ERRORS {
                    self.pause(id, &format!("its script failed {PAUSE_AFTER_ERRORS} times in a row; the last error: {msg}"));
                }
            }
        }
    }

    /// Count what a bot does against its limit, queue what waits, and hand
    /// out the rest. What goes over the limit is dropped (and reported), not
    /// a reason to pause: members could otherwise switch a bot off by
    /// keeping it busy. The end of a timeout is never dropped or counted.
    fn admit(&mut self, id: u32, acts: Vec<(Action, String, u64)>, now: u64, out: &mut Vec<Out>) {
        if acts.is_empty() {
            return;
        }
        let r = self.bots.get_mut(&id).unwrap();
        let mut dropped = 0u32;
        let mut acts = acts.into_iter().peekable();
        while let Some((a, why, delay)) = acts.next() {
            // A timeout's mute goes out only if its unmute can wait too.
            if let Action::Mute { member, muted: true } = &a {
                if let Some((Action::Mute { member: m2, muted: false }, _, d2)) = acts.peek() {
                    if m2 == member && *d2 > 0 {
                        let mute_waits = delay > 0;
                        if (mute_waits && r.later.len() >= MAX_LATER) || r.later.len() + usize::from(mute_waits) >= 2 * MAX_LATER {
                            acts.next();
                            dropped += 2;
                            continue;
                        }
                    }
                }
            }
            // Moderation is never rate-limited: a flood must not be what lets
            // banned words through. Only the end of a timeout gets the extra room to wait.
            let exempt = a.is_moderation();
            let unmute = matches!(a, Action::Mute { muted: false, .. });
            if delay > 0 {
                if r.later.len() < MAX_LATER || (unmute && r.later.len() < 2 * MAX_LATER) {
                    r.later.push((now.saturating_add(delay.min(MAX_DELAY_SECS)), a, why));
                } else {
                    dropped += 1;
                }
                continue;
            }
            if matches!(a, Action::Fetch { .. } | Action::Check { .. }) {
                let minute = now / 60;
                if r.web_window.0 != minute {
                    r.web_window = (minute, 0);
                }
                if r.web_window.1 >= WEB_PER_MINUTE {
                    dropped += 1;
                    continue;
                }
                r.web_window.1 += 1;
            }
            if !exempt {
                let minute = now / 60;
                if r.window.0 != minute {
                    r.window = (minute, 0);
                }
                if r.window.1 >= r.config.limits.actions_per_minute {
                    dropped += 1;
                    continue;
                }
                r.window.1 += 1;
            }
            if let Action::Card { id: card, room, buttons, .. } = &a {
                r.remember_card(*card, *room, buttons.iter().map(|(_, b)| b.clone()).collect());
            }
            out.push(Out { bot: id, action: a, why });
        }
        if dropped > 0 {
            let n = r.config.limits.actions_per_minute;
            self.dropped.push((id, format!("{dropped} actions dropped: over its limit of {n} a minute")));
        }
    }

    /// Fill in `{member.name}`, `{value.points}`, `{dice:2d6}` and the rest.
    pub fn expand(&mut self, id: u32, text: &str, ev: Option<&Event>) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(open) = rest.find('{') {
            out.push_str(&rest[..open]);
            let after = &rest[open + 1..];
            let Some(close) = after.find('}') else {
                out.push_str(&rest[open..]);
                return out;
            };
            let name = &after[..close];
            match self.placeholder(id, name, ev) {
                Some(v) => out.push_str(&v),
                None => {
                    out.push('{');
                    out.push_str(name);
                    out.push('}');
                }
            }
            rest = &after[close + 1..];
            if out.len() > crate::bots::MAX_RICH_TEXT {
                rest = "";
                break;
            }
        }
        out.push_str(rest);
        if out.len() > crate::bots::MAX_RICH_TEXT {
            let mut cut = crate::bots::MAX_RICH_TEXT;
            while !out.is_char_boundary(cut) {
                cut -= 1;
            }
            out.truncate(cut);
        }
        out
    }

    fn placeholder(&mut self, id: u32, name: &str, ev: Option<&Event>) -> Option<String> {
        let m = ev.map(Event::member);
        let args = ev.and_then(Event::command).map(|(_, a)| a).unwrap_or_default();
        let (head, param) = match name.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (name, None),
        };
        let store = self.bots.get(&id)?.store.clone();
        Some(match head {
            "member.name" => m?.name.clone(),
            "member.mention" => format!("@{}", m?.name),
            "member.id" => m?.id.to_string(),
            "room" | "room.id" => ev?.room()?.to_string(),
            "text" => ev?.text().to_string(),
            "args" => args.join(" "),
            "command" => ev?.command()?.0,
            h if h.starts_with("arg") && h[3..].parse::<usize>().is_ok() => {
                let i: usize = h[3..].parse().ok()?;
                args.get(i.checked_sub(1)?).cloned().unwrap_or_default()
            }
            h if h.starts_with("value.") => {
                let fp = &m?.fingerprint;
                let v = store.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(Scope::Member, fp, &h[6..]).map(str::to_string);
                v.unwrap_or_else(|| "0".into())
            }
            h if h.starts_with("room.") => {
                let room = ev?.room()?.to_string();
                let v = store.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(Scope::Room, &room, &h[5..]).map(str::to_string);
                v.unwrap_or_else(|| "0".into())
            }
            h if h.starts_with("space.") => {
                let v = store.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(Scope::Space, "", &h[6..]).map(str::to_string);
                v.unwrap_or_else(|| "0".into())
            }
            "dice" => {
                let spec = param.map(str::to_string).or_else(|| args.first().cloned()).unwrap_or_else(|| "1d6".into());
                self.roll(&spec).unwrap_or_else(|| "?".into())
            }
            "pick" => {
                let choices: Vec<String> = match param {
                    Some(p) => p.split('|').map(str::to_string).collect(),
                    None => args,
                };
                if choices.is_empty() {
                    return Some(String::new());
                }
                let i = (self.next_rand() % choices.len() as u64) as usize;
                choices[i].clone()
            }
            "coin" => if self.next_rand() & 1 == 0 { "heads" } else { "tails" }.into(),
            "random" => {
                let (lo, hi) = param.and_then(|p| p.split_once('-')).and_then(|(a, b)| Some((a.trim().parse::<i64>().ok()?, b.trim().parse::<i64>().ok()?)))?;
                if hi < lo {
                    return None;
                }
                let span = (hi - lo) as u64 + 1;
                (lo + (self.next_rand() % span) as i64).to_string()
            }
            "top" => {
                let (key, n) = match param?.split_once(':') {
                    Some((k, n)) => (k.to_string(), n.parse().unwrap_or(10usize).min(25)),
                    None => (param?.to_string(), 10),
                };
                let top = store.lock().unwrap_or_else(std::sync::PoisonError::into_inner).top(&key, n);
                top.iter()
                    .enumerate()
                    .map(|(i, (fp, v))| {
                        let who = self.names.get(fp).cloned().unwrap_or_else(|| fp.chars().take(8).collect());
                        format!("{}. {who}: {}", i + 1, format_number(*v))
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            _ => return None,
        })
    }

    /// `2d6`, `d20`, `3d8+2`: the total, and each die when there are several.
    fn roll(&mut self, spec: &str) -> Option<String> {
        let spec = spec.trim().to_lowercase();
        let (dice, plus) = match spec.split_once('+') {
            Some((d, p)) => (d.to_string(), p.trim().parse::<i64>().ok().filter(|p| p.abs() <= 1_000_000)?),
            None => (spec.clone(), 0),
        };
        let (n, sides) = dice.split_once('d')?;
        let n: u32 = if n.is_empty() { 1 } else { n.parse().ok()? };
        let sides: u64 = sides.parse().ok()?;
        if n == 0 || n > 100 || !(2..=1000).contains(&sides) {
            return None;
        }
        let rolls: Vec<u64> = (0..n).map(|_| self.next_rand() % sides + 1).collect();
        let total = (rolls.iter().sum::<u64>() as i64).saturating_add(plus);
        Some(if n == 1 && plus == 0 {
            total.to_string()
        } else {
            format!("{total} ({})", rolls.iter().map(|r| r.to_string()).collect::<Vec<_>>().join(", "))
        })
    }

    /// Try a rule on a pretend event without touching the space or the
    /// bot's saved values: what would it do?
    pub fn try_rule(rule: &Rule, ev: Option<&Event>, now: u64) -> Vec<Action> {
        let mut e = Self::in_memory(now);
        let mut c = BotConfig::new("test", BotKind::Rules(vec![rule.clone()]));
        c.id = u32::MAX;
        if e.start(c, None, None, now).is_err() {
            return Vec::new();
        }
        let mut acts = Vec::new();
        e.event_text = ev.map(Event::text).unwrap_or("").to_lowercase();
        e.fire(u32::MAX, 0, ev, now, 0, &mut acts);
        acts.into_iter().map(|(a, _, _)| a).collect()
    }
}

enum ScriptCall<'a> {
    Event(&'a Event),
    Tick,
    Web(&'a crate::botweb::Reply),
}

fn owner_of(scope: Scope, ev: Option<&Event>) -> String {
    match scope {
        Scope::Member => ev.map(|e| e.member().fingerprint.clone()).unwrap_or_default(),
        Scope::Room => ev.and_then(Event::room).map(|r| r.to_string()).unwrap_or_default(),
        Scope::Space => String::new(),
    }
}

pub fn format_number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn triggers(when: &When, ev: &Event) -> bool {
    match (when, ev) {
        (When::Message, Event::Message { .. }) => true,
        (When::Command { name }, e @ Event::Message { .. }) => e.command().is_some_and(|(n, _)| &n == name),
        (When::Join, Event::Join { .. }) => true,
        (When::Leave, Event::Leave { .. }) => true,
        (When::Reaction { emoji, removed }, Event::Reaction { emoji: e, added, .. }) => {
            *removed != *added && emoji.as_ref().is_none_or(|x| x == e)
        }
        (When::Button { id }, Event::Button { id: pressed, .. }) => match id.strip_suffix('*') {
            Some(prefix) => pressed.starts_with(prefix),
            None => id == pressed,
        },
        (When::Voice { joined }, Event::Voice { joined: j, .. }) => joined == j,
        _ => false,
    }
}

type Acts = Vec<(Action, String, u64)>;

fn split(r: std::result::Result<Acts, script::Failure>) -> (Acts, std::result::Result<(), script::Failure>) {
    match r {
        Ok(list) => (list, Ok(())),
        Err(e) => (Vec::new(), Err(e)),
    }
}

#[allow(clippy::too_many_arguments)]
fn cond_holds(
    c: &Cond,
    ev: Option<&Event>,
    text: &str,
    glob_steps: &mut usize,
    store: &Store,
    last_run: &HashMap<(usize, String), u64>,
    rule: usize,
    now: u64,
    rolls: &mut impl Iterator<Item = u64>,
) -> bool {
    match c {
        Cond::Room(r) => ev.and_then(Event::room) == Some(*r),
        Cond::NotRoom(r) => ev.and_then(Event::room) != Some(*r),
        Cond::HasRole(r) => ev.is_some_and(|e| e.member().role == *r),
        Cond::LacksRole(r) => ev.is_some_and(|e| e.member().role != *r),
        // The rule's text was lower-cased when the bot started.
        Cond::Contains(t) => text.contains(t.as_str()),
        Cond::StartsWith(t) => text.starts_with(t.as_str()),
        Cond::Is(t) => text.trim() == t.trim(),
        Cond::Matches(p) => rules::glob_within(p, text, glob_steps),
        Cond::Value { scope, key, cmp, number } => cmp.holds(store.number(*scope, &owner_of(*scope, ev), key), *number),
        Cond::Chance(p) => rolls.next().is_some_and(|r| r < *p as u64),
        Cond::Cooldown { secs, per_member } => {
            let who = if *per_member { ev.map(|e| e.member().fingerprint.clone()).unwrap_or_default() } else { String::new() };
            last_run.get(&(rule, who)).is_none_or(|t| now.saturating_sub(*t) >= *secs)
        }
    }
}

/// When a timed rule first runs, from `now`.
fn first_due(when: &When, now: u64, offset_min: i32) -> Option<u64> {
    match when {
        When::Start => Some(now),
        When::Once { at } => (*at > now).then_some(*at),
        _ => next_due(when, now, offset_min),
    }
}

/// When a timed rule runs next, after running at `now`.
fn next_due(when: &When, now: u64, offset_min: i32) -> Option<u64> {
    match when {
        When::Every { secs } => Some(now.saturating_add((*secs).clamp(rules::MIN_EVERY_SECS, MAX_DELAY_SECS))),
        When::Daily { minute, days } => {
            let off = offset_min as i64 * 60;
            let local = now as i64 + off;
            let day_start = local.div_euclid(86_400) * 86_400;
            for d in 0..8i64 {
                let start = day_start + d * 86_400;
                // 1970-01-01 was a Thursday: day 0 Monday is (days + 3) % 7.
                let weekday = ((start / 86_400) + 3).rem_euclid(7);
                if days & (1 << weekday) == 0 {
                    continue;
                }
                let at = start + *minute as i64 * 60 - off;
                if at > now as i64 {
                    return Some(at as u64);
                }
            }
            None
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
