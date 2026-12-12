//! Lua host bots: a script in the `freespeak-lua` sandbox, with handlers
//! for what happens in the space and functions for what the bot does.
//!
//! ```lua
//! function on_command(ev)
//!   if ev.command == "hello" then
//!     bot.reply(ev, "Hello, " .. ev.member.name)
//!   end
//! end
//! ```
//!
//! Handlers (each optional, as globals or in a table the script returns):
//! `on_message`, `on_command`, `on_join`, `on_leave`, `on_reaction`,
//! `on_button`, `on_voice`, `on_timer(name)`, `on_load()` (each time the bot
//! starts: set timers here, since they are not saved).
//!
//! Functions: `bot.send(room, text)`, `bot.reply(ev, text)`,
//! `bot.card{room=, title=, text=, buttons={{label=, id=}, …}}`,
//! `bot.react(ev, emoji)`, `bot.delete(ev)`, `bot.set_role(member, role)`,
//! `bot.move(member, room)`, `bot.mute(member [, seconds])`,
//! `bot.unmute(member)`, `bot.kick(member)`, `bot.now()`;
//! `store.get(key)`, `store.set(key, value)`, `store.add(key, n)`,
//! `store.member_get(member_fingerprint, key)`,
//! `store.member_set(member_fingerprint, key, value)`,
//! `store.top(key, n)`; `timer.after(name, seconds)`,
//! `timer.every(name, seconds)`, `timer.cancel(name)`.
//!
//!
//! Web access, only to the hosts on the bot's web list: `web.get(name, url)`
//! (https only) and `web.check(name, host, port)` (does it take a
//! connection?). Each answers later, in `on_web(r)`: `r.name`, `r.ok`,
//! `r.status` (HTTP), `r.body`, `r.error`, `r.ms`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use freespeak_lua::{Clock, LimitKind, Limits, Sandbox, Value};

use super::rules::Scope;
use super::{format_number, Action, BotLimits, Event, Store};
use crate::bots::MessageId;
use crate::error::{Error, Result};

/// Why a script call did not finish.
#[derive(Debug)]
pub enum Failure {
    /// It went over a limit ("time" or "memory").
    Limit(&'static str),
    Error(String),
}

/// Timers a script may have at once.
const MAX_TIMERS: usize = 64;
/// Shortest repeating timer.
const MIN_EVERY: u64 = 10;
const MODULE: &str = "__bot";

#[derive(Default)]
struct Ctx {
    acts: Vec<(Action, String, u64)>,
    /// name -> (when, repeat every)
    timers: BTreeMap<String, (u64, Option<u64>)>,
    now: u64,
    handler: &'static str,
}

pub struct LuaBot {
    sb: Sandbox,
    ctx: Arc<Mutex<Ctx>>,
    started: bool,
    /// Processor time and wall-clock time one event or tick may take.
    time: (Duration, Duration),
    /// Instructions one event or tick may take.
    instructions: u64,
}

/// What is left of one event's or tick's limits.
struct Budget {
    clock: Clock,
    instructions: u64,
}

/// The watchdog's clock for one call, started now on this thread. It reads the thread's
/// processor time (no more than the wall clock, as a coarse thread clock jumps a tick at a
/// time), or the wall clock scaled so it reaches `cpu` when `wall` has passed, whichever is
/// further along: a call stops after `cpu` of work or `wall` of anything.
pub fn watchdog(cpu: Duration, wall: Duration) -> Clock {
    let start = Instant::now();
    let cpu0 = cpu_time::ThreadTime::try_now().ok().map(|t| t.as_duration());
    let scale = cpu.as_secs_f64() / wall.as_secs_f64().max(1e-9);
    Arc::new(move || {
        let w = start.elapsed();
        let worked = cpu0
            .and_then(|c0| cpu_time::ThreadTime::try_now().ok().map(|t| t.as_duration().saturating_sub(c0)))
            .map_or(w, |c| c.min(w));
        worked.max(w.mul_f64(scale))
    })
}

pub(crate) fn hex(id: &MessageId) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn unhex(s: &str) -> Option<MessageId> {
    if s.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

fn arg(args: &[Value], i: usize) -> &Value {
    args.get(i).unwrap_or(&Value::Nil)
}

fn int(args: &[Value], i: usize, what: &str) -> std::result::Result<u32, String> {
    arg(args, i).as_i64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| format!("{what} must be a whole number"))
}

/// Longest text a bot sends (as for any bot message).
const MAX_TEXT: usize = crate::bots::MAX_RICH_TEXT;

fn text(args: &[Value], i: usize, what: &str) -> std::result::Result<String, String> {
    match arg(args, i) {
        Value::Str(s) if s.len() > MAX_TEXT => Err(format!("{what} is too long (at most {MAX_TEXT} bytes)")),
        Value::Str(s) => Ok(s.clone()),
        Value::Int(n) => Ok(n.to_string()),
        Value::Num(n) => Ok(format_number(*n)),
        _ => Err(format!("{what} must be text")),
    }
}

/// The room and message of an event table a handler was given.
fn event_msg(v: &Value) -> std::result::Result<(u32, MessageId), String> {
    let room = v.get("room").and_then(Value::as_i64).and_then(|n| u32::try_from(n).ok());
    let id = v.get("id").and_then(Value::as_str).and_then(unhex);
    match (room, id) {
        (Some(r), Some(id)) => Ok((r, id)),
        _ => Err("this needs the event of a message".into()),
    }
}

fn stored(v: &Value) -> std::result::Result<Option<String>, String> {
    match v {
        Value::Nil => Ok(None),
        Value::Bool(b) => Ok(Some(b.to_string())),
        Value::Int(n) => Ok(Some(n.to_string())),
        Value::Num(n) => Ok(Some(format_number(*n))),
        Value::Str(s) => Ok(Some(s.clone())),
        Value::Table(_) => Err("store keeps text, numbers and true/false".into()),
    }
}

/// A stored value back as Lua sees it: a number when it reads as one.
fn loaded(v: Option<&str>) -> Value {
    match v {
        None => Value::Nil,
        Some(s) => match s.parse::<i64>() {
            Ok(n) => Value::Int(n),
            Err(_) => match s.parse::<f64>() {
                Ok(n) if s.trim() == s && !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || ".-+eE".contains(c)) => Value::Num(n),
                _ => Value::Str(s.to_string()),
            },
        },
    }
}

/// The actions a tick produced, and the first timer failure, if any.
pub type TickResult = (Vec<(Action, String, u64)>, std::result::Result<(), Failure>);

impl LuaBot {
    /// Load `source`. A script that does not load is refused with the line
    /// it fails on ("script:12: …").
    pub fn new(source: &str, limits: &BotLimits, store: Arc<Mutex<Store>>) -> Result<Self> {
        let mut sb = Sandbox::new(Limits { memory: limits.memory, instructions: limits.instructions, time: None })
            .map_err(|e| Error::protocol(e.to_string()))?;
        let time = (Duration::from_millis(limits.time_ms.into()), Duration::from_millis(limits.wall_ms.into()));
        let ctx = Arc::new(Mutex::new(Ctx::default()));
        register(&mut sb, &ctx, &store).map_err(|e| Error::protocol(e.to_string()))?;
        sb.set_time_limit(Some((watchdog(time.0, time.1), time.0)));
        sb.load_module(MODULE, source).map_err(|e| Error::protocol(e.to_string()))?;
        // A script that returns nothing keeps its handlers as globals.
        sb.run(&format!("if type({MODULE}) ~= 'table' then {MODULE} = _G end"), "setup")
            .map_err(|e| Error::protocol(e.to_string()))?;
        Ok(Self { sb, ctx, started: false, time, instructions: limits.instructions })
    }

    pub fn next_due(&self) -> Option<u64> {
        let c = self.ctx.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let t = c.timers.values().map(|t| t.0).min();
        if self.started {
            t
        } else {
            Some(c.now)
        }
    }

    /// One event's or tick's budget: every handler call in it shares the bot's limits.
    fn budget(&self) -> Budget {
        Budget { clock: watchdog(self.time.0, self.time.1), instructions: self.instructions }
    }

    fn call(&mut self, handler: &'static str, args: &[Value], now: u64, b: &mut Budget) -> std::result::Result<(), Failure> {
        {
            let mut c = self.ctx.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            c.now = now;
            c.handler = handler;
        }
        let spent = (b.clock)();
        if b.instructions == 0 || spent >= self.time.0 {
            return Err(Failure::Limit("time"));
        }
        self.sb.set_instructions(b.instructions);
        self.sb.set_time_limit(Some((b.clock.clone(), self.time.0 - spent)));
        let r = self.sb.call(MODULE, handler, args);
        b.instructions = b.instructions.saturating_sub(self.sb.instructions_used());
        match r {
            Ok(_) => Ok(()),
            Err(freespeak_lua::Error::Limit(LimitKind::Instructions | LimitKind::Time | LimitKind::Interrupted)) => {
                Err(Failure::Limit("time"))
            }
            Err(freespeak_lua::Error::Limit(LimitKind::Memory)) => Err(Failure::Limit("memory")),
            Err(e) => Err(Failure::Error(e.to_string())),
        }
    }

    fn take(&mut self) -> Vec<(Action, String, u64)> {
        std::mem::take(&mut self.ctx.lock().unwrap_or_else(std::sync::PoisonError::into_inner).acts)
    }

    pub fn on_event(&mut self, ev: &Event, now: u64) -> std::result::Result<Vec<(Action, String, u64)>, Failure> {
        let table = event_value(ev);
        let handler = match ev {
            Event::Message { .. } => "on_message",
            Event::Join { .. } => "on_join",
            Event::Leave { .. } => "on_leave",
            Event::Reaction { .. } => "on_reaction",
            Event::Button { .. } => "on_button",
            Event::Voice { .. } => "on_voice",
        };
        let mut b = self.budget();
        let first = self.call(handler, std::slice::from_ref(&table), now, &mut b);
        // A command is also a message: both handlers hear it, within the one budget.
        let second = if ev.command().is_some() && !matches!(first, Err(Failure::Limit(_))) {
            self.call("on_command", &[table], now, &mut b)
        } else {
            Ok(())
        };
        let acts = self.take();
        // Going over the shared limit is what pauses the bot, whichever handler did it.
        match (first, second) {
            (_, Err(limit @ Failure::Limit(_))) => Err(limit),
            (first, second) => first.and(second).map(|_| acts),
        }
    }

    pub fn on_web(&mut self, reply: &crate::botweb::Reply, now: u64) -> std::result::Result<Vec<(Action, String, u64)>, Failure> {
        let failed = !reply.ok && reply.status == 0;
        let t = Value::Table(vec![
            (Value::str("name"), Value::str(reply.name.clone())),
            (Value::str("ok"), Value::Bool(reply.ok)),
            (Value::str("status"), Value::Int(reply.status as i64)),
            (Value::str("body"), Value::str(if failed { String::new() } else { reply.body.clone() })),
            (Value::str("error"), if failed { Value::str(reply.body.clone()) } else { Value::Nil }),
            (Value::str("ms"), Value::Int(reply.ms as i64)),
        ]);
        let mut b = self.budget();
        let r = self.call("on_web", &[t], now, &mut b);
        let acts = self.take();
        r.map(|_| acts)
    }

    /// What the timers did, and the first failure, if any: one timer failing
    /// does not take away what the others did.
    pub fn on_tick(&mut self, now: u64) -> TickResult {
        let r = self.run_timers(now);
        (self.take(), r)
    }

    fn run_timers(&mut self, now: u64) -> std::result::Result<(), Failure> {
        // One budget for on_load and every due timer: many timers each just under the limit
        // must not add up to many times it.
        let mut b = self.budget();
        if !self.started {
            self.started = true;
            self.call("on_load", &[], now, &mut b)?;
        }
        let due: Vec<String> = {
            let mut c = self.ctx.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let names: Vec<String> = c.timers.iter().filter(|(_, t)| t.0 <= now).map(|(n, _)| n.clone()).collect();
            for n in &names {
                match c.timers.get(n).and_then(|t| t.1) {
                    Some(every) => {
                        c.timers.insert(n.clone(), (now.saturating_add(every), Some(every)));
                    }
                    None => {
                        c.timers.remove(n);
                    }
                }
            }
            names
        };
        // They are already off the list: one failing must not lose the others.
        let mut first = None;
        for name in due {
            match self.call("on_timer", &[Value::Str(name)], now, &mut b) {
                Err(e @ Failure::Limit(_)) => return Err(e),
                Err(e) => {
                    first.get_or_insert(e);
                }
                Ok(_) => {}
            }
        }
        first.map_or(Ok(()), Err)
    }
}

fn member_value(m: &super::MemberRef) -> Value {
    Value::Table(vec![
        (Value::str("id"), Value::Int(m.id as i64)),
        (Value::str("name"), Value::str(m.name.clone())),
        (Value::str("role"), Value::Int(m.role as i64)),
        (Value::str("fingerprint"), Value::str(m.fingerprint.clone())),
    ])
}

/// The table a handler gets.
pub fn event_value(ev: &Event) -> Value {
    let mut t = vec![(Value::str("member"), member_value(ev.member()))];
    let kind = match ev {
        Event::Message { .. } => "message",
        Event::Join { .. } => "join",
        Event::Leave { .. } => "leave",
        Event::Reaction { .. } => "reaction",
        Event::Button { .. } => "button",
        Event::Voice { .. } => "voice",
    };
    t.push((Value::str("kind"), Value::str(kind)));
    if let Some(r) = ev.room() {
        t.push((Value::str("room"), Value::Int(r as i64)));
    }
    if let Some(id) = ev.msg() {
        t.push((Value::str("id"), Value::str(hex(&id))));
    }
    match ev {
        Event::Message { text, .. } => t.push((Value::str("text"), Value::str(text.clone().unwrap_or_default()))),
        Event::Reaction { emoji, added, .. } => {
            t.push((Value::str("emoji"), Value::str(emoji.clone())));
            t.push((Value::str("added"), Value::Bool(*added)));
        }
        Event::Button { id, .. } => t.push((Value::str("button"), Value::str(id.clone()))),
        Event::Voice { joined, .. } => t.push((Value::str("joined"), Value::Bool(*joined))),
        _ => {}
    }
    if let Some((name, args)) = ev.command() {
        t.push((Value::str("command"), Value::str(name)));
        let list = args.into_iter().enumerate().map(|(i, a)| (Value::Int(i as i64 + 1), Value::Str(a))).collect();
        t.push((Value::str("args"), Value::Table(list)));
    }
    Value::Table(t)
}

fn register(sb: &mut Sandbox, ctx: &Arc<Mutex<Ctx>>, store: &Arc<Mutex<Store>>) -> freespeak_lua::Result<()> {
    // Each function pushes what the bot does; the engine counts and checks it.
    fn act(ctx: &Arc<Mutex<Ctx>>, a: Action, delay: u64) {
        acts(ctx, vec![(a, delay)]);
    }
    /// Actions that go together, such as a mute and the unmute that ends it: all of them
    /// or, past the limit of 1000, none.
    fn acts(ctx: &Arc<Mutex<Ctx>>, list: Vec<(Action, u64)>) {
        let mut c = ctx.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if c.acts.len() + list.len() > 1000 {
            return;
        }
        let why = format!("script {}", c.handler);
        c.acts.extend(list.into_iter().map(|(a, delay)| (a, why.clone(), delay)));
    }
    let c = ctx.clone();
    sb.register("bot.send", move |a| {
        act(&c, Action::Send { room: int(a, 0, "the node")?, text: text(a, 1, "the text")?, reply_to: None }, 0);
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("bot.reply", move |a| {
        let (room, msg) = event_msg(arg(a, 0))?;
        act(&c, Action::Send { room, text: text(a, 1, "the text")?, reply_to: Some(msg) }, 0);
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("bot.card", move |a| {
        let t = arg(a, 0);
        let room = t.get("room").and_then(Value::as_i64).and_then(|n| u32::try_from(n).ok()).ok_or("the card needs a node")?;
        let s = |k: &str, max: usize| -> std::result::Result<String, String> {
            let v = t.get(k).and_then(Value::as_str).unwrap_or_default();
            if v.len() > max {
                return Err(format!("the card's {k} is too long"));
            }
            Ok(v.to_string())
        };
        let mut buttons = Vec::new();
        if let Some(Value::Table(list)) = t.get("buttons") {
            for (_, b) in list.iter().take(25) {
                let label = b.get("label").and_then(Value::as_str).ok_or("a button needs a label")?;
                let id = b.get("id").and_then(Value::as_str).ok_or("a button needs an id")?;
                if label.len() > 80 || id.is_empty() || id.len() > crate::bots::MAX_ACTION_ID {
                    return Err("a button's label is up to 80 bytes and its id 1 to 100".into());
                }
                buttons.push((label.to_string(), id.to_string()));
            }
        }
        let id = crate::bots::new_id().map_err(|e| e.to_string())?;
        act(&c, Action::Card { id, room, title: s("title", crate::bots::MAX_CARD_TITLE)?, text: s("text", MAX_TEXT)?, buttons }, 0);
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("bot.react", move |a| {
        let (room, msg) = event_msg(arg(a, 0))?;
        act(&c, Action::React { room, msg, emoji: text(a, 1, "the emoji")? }, 0);
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("bot.delete", move |a| {
        let (room, msg) = event_msg(arg(a, 0))?;
        act(&c, Action::Delete { room, msg }, 0);
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("bot.set_role", move |a| {
        act(&c, Action::SetRole { member: int(a, 0, "the member")?, role: int(a, 1, "the role")? }, 0);
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("bot.move", move |a| {
        act(&c, Action::Move { member: int(a, 0, "the member")?, room: int(a, 1, "the node")? }, 0);
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("bot.mute", move |a| {
        let member = int(a, 0, "the member")?;
        let mut list = vec![(Action::Mute { member, muted: true }, 0)];
        if !matches!(arg(a, 1), Value::Nil) {
            let secs = (int(a, 1, "the seconds")? as u64).clamp(1, super::MAX_DELAY_SECS);
            list.push((Action::Mute { member, muted: false }, secs));
        }
        acts(&c, list);
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("bot.unmute", move |a| {
        act(&c, Action::Mute { member: int(a, 0, "the member")?, muted: false }, 0);
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("bot.kick", move |a| {
        act(&c, Action::Kick { member: int(a, 0, "the member")? }, 0);
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("bot.now", move |_| Ok(vec![Value::Int(c.lock().unwrap_or_else(std::sync::PoisonError::into_inner).now as i64)]))?;
    let c = ctx.clone();
    sb.register("bot.post_home", move |a| {
        let block = arg(a, 0).as_i64().and_then(|n| u64::try_from(n).ok()).ok_or("the block must be a whole number")?;
        let mut fields = vec![("title".to_string(), text(a, 1, "the title")?)];
        if !matches!(arg(a, 2), Value::Nil) {
            fields.push(("body".to_string(), text(a, 2, "the text")?));
        }
        act(&c, Action::PostHome { block, fields }, 0);
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("bot.whisper", move |a| {
        act(&c, Action::Whisper { member: int(a, 0, "the member")?, text: text(a, 1, "the text")? }, 0);
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("bot.open_ticket", move |a| {
        let greeting = if matches!(arg(a, 1), Value::Nil) { String::new() } else { text(a, 1, "the greeting")? };
        act(&c, Action::OpenTicket { member: int(a, 0, "the member")?, text: greeting }, 0);
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("bot.close_ticket", move |a| {
        act(&c, Action::CloseTicket { room: int(a, 0, "the node")? }, 0);
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("bot.set_data", move |a| {
        act(&c, Action::SetData { key: text(a, 0, "the name")?, value: text(a, 1, "the value")? }, 0);
        Ok(vec![])
    })?;

    let web_name = |a: &[Value]| -> std::result::Result<String, String> {
        let n = text(a, 0, "the request's name")?;
        if n.is_empty() || n.len() > 64 {
            return Err("a request's name is 1 to 64 bytes".into());
        }
        Ok(n)
    };
    let c = ctx.clone();
    sb.register("web.get", move |a| {
        let name = web_name(a)?;
        let url = text(a, 1, "the address")?;
        if crate::botweb::parse_url(&url).is_none() {
            return Err("web.get takes an https:// address".into());
        }
        act(&c, Action::Fetch { name, url }, 0);
        Ok(vec![])
    })?;
    let c = ctx.clone();
    sb.register("web.check", move |a| {
        let name = web_name(a)?;
        let host = text(a, 1, "the host")?.to_ascii_lowercase();
        let port = u16::try_from(int(a, 2, "the port")?).ok().filter(|p| *p != 0).ok_or("the port is 1 to 65535")?;
        if !crate::botweb::valid_entry(&host) {
            return Err("that is not a host name".into());
        }
        act(&c, Action::Check { name, host, port }, 0);
        Ok(vec![])
    })?;

    let full = || "the bot's saved values are full".to_string();
    let s = store.clone();
    sb.register("store.get", move |a| Ok(vec![loaded(s.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(Scope::Space, "", &text(a, 0, "the key")?))]))?;
    let s = store.clone();
    sb.register("store.set", move |a| {
        let v = stored(arg(a, 1))?;
        if s.lock().unwrap_or_else(std::sync::PoisonError::into_inner).set(Scope::Space, "", &text(a, 0, "the key")?, v) {
            Ok(vec![])
        } else {
            Err(full())
        }
    })?;
    let s = store.clone();
    sb.register("store.add", move |a| {
        let key = text(a, 0, "the key")?;
        let by = match arg(a, 1) {
            Value::Int(n) => *n as f64,
            Value::Num(n) => *n,
            _ => return Err("store.add needs a number".into()),
        };
        let mut st = s.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let v = st.number(Scope::Space, "", &key) + by;
        if !st.set(Scope::Space, "", &key, Some(format_number(v))) {
            return Err(full());
        }
        Ok(vec![loaded(Some(&format_number(v)))])
    })?;
    let s = store.clone();
    sb.register("store.member_get", move |a| {
        Ok(vec![loaded(s.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(Scope::Member, &text(a, 0, "the fingerprint")?, &text(a, 1, "the key")?))])
    })?;
    let s = store.clone();
    sb.register("store.member_set", move |a| {
        let v = stored(arg(a, 2))?;
        if s.lock().unwrap_or_else(std::sync::PoisonError::into_inner).set(Scope::Member, &text(a, 0, "the fingerprint")?, &text(a, 1, "the key")?, v) {
            Ok(vec![])
        } else {
            Err(full())
        }
    })?;
    let s = store.clone();
    sb.register("store.top", move |a| {
        let n = match arg(a, 1) {
            Value::Nil => 10,
            _ => int(a, 1, "how many")?.min(100) as usize,
        };
        let top = s.lock().unwrap_or_else(std::sync::PoisonError::into_inner).top(&text(a, 0, "the key")?, n);
        let list = top
            .into_iter()
            .enumerate()
            .map(|(i, (fp, v))| {
                let row = Value::Table(vec![(Value::str("fingerprint"), Value::Str(fp)), (Value::str("value"), Value::Num(v))]);
                (Value::Int(i as i64 + 1), row)
            })
            .collect();
        Ok(vec![Value::Table(list)])
    })?;

    let timer = |every: bool, c: Arc<Mutex<Ctx>>| {
        move |a: &[Value]| -> std::result::Result<Vec<Value>, String> {
            let name = text(a, 0, "the timer's name")?;
            let secs = int(a, 1, "the seconds")? as u64;
            let mut c = c.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if !c.timers.contains_key(&name) && c.timers.len() >= MAX_TIMERS {
                return Err(format!("a bot has at most {MAX_TIMERS} timers"));
            }
            let secs = if every { secs.clamp(MIN_EVERY, super::MAX_DELAY_SECS) } else { secs.clamp(1, super::MAX_DELAY_SECS) };
            let at = c.now.saturating_add(secs);
            c.timers.insert(name, (at, every.then_some(secs)));
            Ok(vec![])
        }
    };
    sb.register("timer.after", timer(false, ctx.clone()))?;
    sb.register("timer.every", timer(true, ctx.clone()))?;
    let c = ctx.clone();
    sb.register("timer.cancel", move |a| {
        c.lock().unwrap_or_else(std::sync::PoisonError::into_inner).timers.remove(&text(a, 0, "the timer's name")?);
        Ok(vec![])
    })?;
    Ok(())
}
