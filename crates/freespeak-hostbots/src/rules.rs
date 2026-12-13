//! Rules: *when* something happens, *if* conditions hold, *do* actions.
//!
//! A rule is saved as plain lines a person can read and edit:
//!
//! ```text
//! rule=Welcome
//! when=join
//! if=lacks_role 4
//! do=send room=1 "Welcome, {member.name}!"
//! ```
//!
//! Words are separated by spaces; text with spaces goes in double quotes
//! (`\"`, `\\` and `\n` inside them). A word `key=value` is a named setting.

use crate::error::{Error, Result};

/// Where a value is kept: per member, per room, or once for the space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scope {
    Member,
    Room,
    Space,
}

impl Scope {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "member" => Ok(Self::Member),
            "room" => Ok(Self::Room),
            "space" => Ok(Self::Space),
            other => Err(Error::protocol(format!("unknown value scope {other:?} (member, room or space)"))),
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Member => "member",
            Self::Room => "room",
            Self::Space => "space",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmp {
    Lt,
    Le,
    Eq,
    Ne,
    Ge,
    Gt,
}

impl Cmp {
    fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "<" => Self::Lt,
            "<=" => Self::Le,
            "=" | "==" => Self::Eq,
            "!=" => Self::Ne,
            ">=" => Self::Ge,
            ">" => Self::Gt,
            other => return Err(Error::protocol(format!("unknown comparison {other:?}"))),
        })
    }
    fn as_str(self) -> &'static str {
        match self {
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Eq => "=",
            Self::Ne => "!=",
            Self::Ge => ">=",
            Self::Gt => ">",
        }
    }
    pub fn holds(self, a: f64, b: f64) -> bool {
        match self {
            Self::Lt => a < b,
            Self::Le => a <= b,
            Self::Eq => a == b,
            Self::Ne => a != b,
            Self::Ge => a >= b,
            Self::Gt => a > b,
        }
    }
}

/// What starts a rule.
#[derive(Clone, Debug, PartialEq)]
pub enum When {
    /// Any message (commands too).
    Message,
    /// A message whose first word is `!name` or `/name`.
    Command { name: String },
    /// Someone joins the space for the first time.
    Join,
    /// Someone leaves or is removed.
    Leave,
    /// A reaction is added (or, with `removed`, taken away).
    Reaction { emoji: Option<String>, removed: bool },
    /// A button on one of this bot's cards is pressed. A `prefix` ending in
    /// `*` matches every id that starts with it.
    Button { id: String },
    /// Someone joins (or leaves) a voice room.
    Voice { joined: bool },
    /// Every `secs` seconds.
    Every { secs: u64 },
    /// Every day at a local time, on the days in `days` (bit 0 Monday).
    Daily { minute: u16, days: u8 },
    /// Once, at a Unix time.
    Once { at: u64 },
    /// Once, when the bot first starts (to post a rules card, say).
    Start,
}

/// A condition. All of a rule's conditions must hold.
#[derive(Clone, Debug, PartialEq)]
pub enum Cond {
    Room(u32),
    NotRoom(u32),
    HasRole(u32),
    LacksRole(u32),
    Contains(String),
    StartsWith(String),
    Is(String),
    /// `*` any run of characters, `?` one character. Case does not matter.
    Matches(String),
    Value { scope: Scope, key: String, cmp: Cmp, number: f64 },
    /// True this percent of the time.
    Chance(u8),
    /// Not again within `secs` (for the whole rule, or `per_member`).
    Cooldown { secs: u64, per_member: bool },
}

/// Which room an action goes to: the event's own, or a fixed one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomRef {
    Here,
    Id(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Send { room: RoomRef, text: String },
    Reply { text: String },
    Card { room: RoomRef, title: String, text: String, buttons: Vec<(String, String)> },
    React { emoji: String },
    GiveRole(u32),
    /// Back to Member, if they have this role.
    RemoveRole(u32),
    Move(u32),
    Delete,
    /// Muted now, unmuted after `secs`.
    Timeout(u64),
    Mute,
    Unmute,
    Kick,
    Set { scope: Scope, key: String, value: String },
    Add { scope: Scope, key: String, number: f64 },
    Wait(u64),
    Run(String),
    /// A post on a Home feed (or events) block.
    PostHome { block: u64, title: String, text: String },
    /// Publish a value Home widgets show as `data:<key>`.
    SetData { key: String, value: String },
    /// A message to the member alone.
    Whisper { text: String },
    /// Open a ticket room for the member, with this greeting in it.
    OpenTicket { text: String },
    /// Close the ticket room this happened in.
    CloseTicket,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub name: String,
    pub enabled: bool,
    pub when: When,
    pub conds: Vec<Cond>,
    pub actions: Vec<Do>,
}

impl Rule {
    /// Whether it deletes, times out, mutes or kicks: the rules still run
    /// for a member over their share of the bots' attention.
    pub fn moderates(&self) -> bool {
        self.actions.iter().any(|d| matches!(d, Do::Delete | Do::Timeout(_) | Do::Mute | Do::Kick))
    }

    /// [`Self::moderates`], following `do=run` into the bot's other rules (a filter that
    /// hands the punishment to another rule still moderates).
    pub fn moderates_via(&self, all: &[Rule]) -> bool {
        fn go(r: &Rule, all: &[Rule], depth: usize) -> bool {
            r.moderates()
                || (depth < 8
                    && r.actions.iter().any(|d| match d {
                        Do::Run(name) => all.iter().filter(|o| &o.name == name).any(|o| go(o, all, depth + 1)),
                        _ => false,
                    }))
        }
        go(self, all, 0)
    }

    pub fn new(name: impl Into<String>, when: When) -> Self {
        Self { name: name.into(), enabled: true, when, conds: Vec::new(), actions: Vec::new() }
    }
    pub fn when_if(mut self, c: Cond) -> Self {
        self.conds.push(c);
        self
    }
    pub fn then(mut self, d: Do) -> Self {
        self.actions.push(d);
        self
    }
}

// ---- words ----

pub use crate::words::{quote, split_words, Word};

struct Words {
    bare: Vec<String>,
    named: Vec<(String, String)>,
}

impl Words {
    fn of(line: &str) -> Result<(String, Self)> {
        let mut words = split_words(line)?.into_iter();
        let verb = match words.next() {
            Some(Word { key: None, value }) => value,
            _ => return Err(Error::protocol(format!("expected a word first in {line:?}"))),
        };
        let mut bare = Vec::new();
        let mut named = Vec::new();
        for w in words {
            match w.key {
                Some(k) => named.push((k, w.value)),
                None => bare.push(w.value),
            }
        }
        Ok((verb, Self { bare, named }))
    }
    fn named(&self, key: &str) -> Option<&str> {
        self.named.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
    fn arg(&self, i: usize, what: &str) -> Result<&str> {
        self.bare.get(i).map(|s| s.as_str()).ok_or_else(|| Error::protocol(format!("missing {what}")))
    }
    /// Every bare word from `i` on, joined by spaces (text need not be quoted).
    fn rest(&self, i: usize, what: &str) -> Result<String> {
        if self.bare.len() <= i {
            return Err(Error::protocol(format!("missing {what}")));
        }
        Ok(self.bare[i..].join(" "))
    }
}

fn num<T: std::str::FromStr>(s: &str, what: &str) -> Result<T> {
    s.trim().parse().map_err(|_| Error::protocol(format!("{what} must be a number, not {s:?}")))
}

/// Seconds for a wait, timeout or repeat: at most a year.
fn secs(s: &str) -> Result<u64> {
    let n: u64 = num(s, "the seconds")?;
    if n > super::MAX_DELAY_SECS {
        return Err(Error::protocol("at most a year"));
    }
    Ok(n)
}

fn yes(s: &str) -> bool {
    matches!(s, "yes" | "true" | "1" | "on")
}

const DAY_NAMES: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
pub const EVERY_DAY: u8 = 0x7f;
/// Shortest repeat a rule may ask for.
pub const MIN_EVERY_SECS: u64 = 10;

fn parse_days(s: &str) -> Result<u8> {
    let mut bits = 0u8;
    for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let i = DAY_NAMES
            .iter()
            .position(|d| part.get(..3).is_some_and(|p| p.eq_ignore_ascii_case(d)))
            .ok_or_else(|| Error::protocol(format!("unknown day {part:?}")))?;
        bits |= 1 << i;
    }
    Ok(if bits == 0 { EVERY_DAY } else { bits })
}

fn format_days(bits: u8) -> String {
    DAY_NAMES.iter().enumerate().filter(|(i, _)| bits & (1 << i) != 0).map(|(_, d)| *d).collect::<Vec<_>>().join(",")
}

fn parse_time(s: &str) -> Result<u16> {
    let (h, m) = s.split_once(':').ok_or_else(|| Error::protocol(format!("a time is HH:MM, not {s:?}")))?;
    let h: u16 = num(h, "the hour")?;
    let m: u16 = num(m, "the minute")?;
    if h > 23 || m > 59 {
        return Err(Error::protocol(format!("no such time {s:?}")));
    }
    Ok(h * 60 + m)
}

fn room_ref(w: &Words) -> Result<RoomRef> {
    match w.named("room") {
        Some(r) => Ok(RoomRef::Id(num(r, "the node")?)),
        None => Ok(RoomRef::Here),
    }
}

impl When {
    pub fn parse(line: &str) -> Result<Self> {
        let (verb, w) = Words::of(line)?;
        Ok(match verb.as_str() {
            "message" => Self::Message,
            "command" => {
                let name = w.arg(0, "the command name")?.trim_start_matches(['!', '/']).to_lowercase();
                if name.is_empty() || name.len() > crate::bots::MAX_COMMAND_NAME {
                    return Err(Error::protocol("a command name is 1 to 32 characters"));
                }
                Self::Command { name }
            }
            "join" => Self::Join,
            "leave" => Self::Leave,
            "reaction" => Self::Reaction {
                emoji: w.named("emoji").or(w.bare.first().map(|s| s.as_str())).map(str::to_string),
                removed: w.named("removed").is_some_and(yes),
            },
            "button" => Self::Button {
                id: match w.named("id") {
                    Some(id) => id.to_string(),
                    None => w.arg(0, "the button id")?.to_string(),
                },
            },
            "voice" => Self::Voice { joined: !w.named("left").is_some_and(yes) && w.bare.first().map(|s| s.as_str()) != Some("leave") },
            "every" => {
                let secs = secs(w.arg(0, "how many seconds")?)?;
                if secs < MIN_EVERY_SECS {
                    return Err(Error::protocol("a rule repeats at most every 10 seconds"));
                }
                Self::Every { secs }
            }
            "daily" => Self::Daily {
                minute: parse_time(w.arg(0, "the time")?)?,
                days: w.named("days").map(parse_days).transpose()?.unwrap_or(EVERY_DAY),
            },
            "once" => Self::Once { at: num(w.arg(0, "the time")?, "the time")? },
            "start" => Self::Start,
            other => return Err(Error::protocol(format!("unknown trigger {other:?}"))),
        })
    }

    pub fn format(&self) -> String {
        match self {
            Self::Message => "message".into(),
            Self::Command { name } => format!("command {}", quote(name)),
            Self::Join => "join".into(),
            Self::Leave => "leave".into(),
            Self::Reaction { emoji, removed } => {
                let mut s = "reaction".to_string();
                if let Some(e) = emoji {
                    s.push_str(&format!(" emoji={}", quote(e)));
                }
                if *removed {
                    s.push_str(" removed=yes");
                }
                s
            }
            Self::Button { id } => format!("button {}", quote(id)),
            Self::Voice { joined } => if *joined { "voice join" } else { "voice leave" }.into(),
            Self::Every { secs } => format!("every {secs}"),
            Self::Daily { minute, days } => {
                let mut s = format!("daily {:02}:{:02}", minute / 60, minute % 60);
                if *days != EVERY_DAY {
                    s.push_str(&format!(" days={}", format_days(*days)));
                }
                s
            }
            Self::Once { at } => format!("once {at}"),
            Self::Start => "start".into(),
        }
    }

    /// Plain words, for the summary a rule shows.
    pub fn describe(&self) -> String {
        match self {
            Self::Message => "When a message is posted".into(),
            Self::Command { name } => format!("When someone types !{name}"),
            Self::Join => "When someone joins".into(),
            Self::Leave => "When someone leaves".into(),
            Self::Reaction { emoji: Some(e), removed: false } => format!("When someone reacts with {e}"),
            Self::Reaction { emoji: Some(e), removed: true } => format!("When someone takes back a {e} reaction"),
            Self::Reaction { emoji: None, removed: false } => "When someone reacts".into(),
            Self::Reaction { emoji: None, removed: true } => "When someone takes back a reaction".into(),
            Self::Button { id } => format!("When the button {id} is pressed"),
            Self::Voice { joined: true } => "When someone joins a voice node".into(),
            Self::Voice { joined: false } => "When someone leaves a voice node".into(),
            Self::Every { secs } if secs % 3600 == 0 => format!("Every {} hours", secs / 3600),
            Self::Every { secs } if secs % 60 == 0 => format!("Every {} minutes", secs / 60),
            Self::Every { secs } => format!("Every {secs} seconds"),
            Self::Daily { minute, days } if *days == EVERY_DAY => format!("Every day at {:02}:{:02}", minute / 60, minute % 60),
            Self::Daily { minute, days } => format!("On {} at {:02}:{:02}", format_days(*days), minute / 60, minute % 60),
            Self::Once { at } => format!("Once, at Unix time {at}"),
            Self::Start => "When the bot starts for the first time".into(),
        }
    }
}

impl Cond {
    pub fn parse(line: &str) -> Result<Self> {
        let (verb, w) = Words::of(line)?;
        Ok(match verb.as_str() {
            "room" => Self::Room(num(w.arg(0, "the node")?, "the node")?),
            "not_room" => Self::NotRoom(num(w.arg(0, "the node")?, "the node")?),
            "has_role" => Self::HasRole(num(w.arg(0, "the role")?, "the role")?),
            "lacks_role" => Self::LacksRole(num(w.arg(0, "the role")?, "the role")?),
            "contains" => Self::Contains(w.rest(0, "the text")?),
            "starts_with" => Self::StartsWith(w.rest(0, "the text")?),
            "is" => Self::Is(w.rest(0, "the text")?),
            "matches" => Self::Matches(w.rest(0, "the pattern")?),
            "value" => Self::Value {
                scope: Scope::parse(w.arg(0, "member, room or space")?)?,
                key: w.arg(1, "the value's name")?.to_string(),
                cmp: Cmp::parse(w.arg(2, "a comparison")?)?,
                number: num(w.arg(3, "a number")?, "the number")?,
            },
            "chance" => {
                let pct: u8 = num(w.arg(0, "the percent")?, "the percent")?;
                Self::Chance(pct.min(100))
            }
            "cooldown" => Self::Cooldown {
                secs: num(w.arg(0, "the seconds")?, "the seconds")?,
                per_member: w.named("per") == Some("member"),
            },
            other => return Err(Error::protocol(format!("unknown condition {other:?}"))),
        })
    }

    pub fn format(&self) -> String {
        match self {
            Self::Room(r) => format!("room {r}"),
            Self::NotRoom(r) => format!("not_room {r}"),
            Self::HasRole(r) => format!("has_role {r}"),
            Self::LacksRole(r) => format!("lacks_role {r}"),
            Self::Contains(t) => format!("contains {}", quote(t)),
            Self::StartsWith(t) => format!("starts_with {}", quote(t)),
            Self::Is(t) => format!("is {}", quote(t)),
            Self::Matches(t) => format!("matches {}", quote(t)),
            Self::Value { scope, key, cmp, number } => format!("value {} {} {} {}", scope.as_str(), quote(key), cmp.as_str(), number),
            Self::Chance(p) => format!("chance {p}"),
            Self::Cooldown { secs, per_member: false } => format!("cooldown {secs}"),
            Self::Cooldown { secs, per_member: true } => format!("cooldown {secs} per=member"),
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Room(r) => format!("it is in node {r}"),
            Self::NotRoom(r) => format!("it is not in node {r}"),
            Self::HasRole(r) => format!("they have role {r}"),
            Self::LacksRole(r) => format!("they do not have role {r}"),
            Self::Contains(t) => format!("the text contains \"{t}\""),
            Self::StartsWith(t) => format!("the text starts with \"{t}\""),
            Self::Is(t) => format!("the text is \"{t}\""),
            Self::Matches(t) => format!("the text matches \"{t}\""),
            Self::Value { scope, key, cmp, number } => format!("the {} value {key} is {} {number}", scope.as_str(), cmp.as_str()),
            Self::Chance(p) => format!("a {p}% chance comes up"),
            Self::Cooldown { secs, per_member: false } => format!("it has not run in the last {secs} seconds"),
            Self::Cooldown { secs, per_member: true } => format!("it has not run for them in the last {secs} seconds"),
        }
    }
}

impl Do {
    pub fn parse(line: &str) -> Result<Self> {
        let (verb, w) = Words::of(line)?;
        let role = |w: &Words| -> Result<u32> { num(w.arg(0, "the role")?, "the role") };
        Ok(match verb.as_str() {
            "send" => Self::Send { room: room_ref(&w)?, text: w.rest(0, "the text")? },
            "reply" => Self::Reply { text: w.rest(0, "the text")? },
            "card" => {
                let mut buttons = Vec::new();
                for (k, v) in &w.named {
                    if k == "button" {
                        let (label, id) = v.rsplit_once('|').ok_or_else(|| Error::protocol("a button is \"label|id\""))?;
                        buttons.push((label.to_string(), id.to_string()));
                    }
                }
                if buttons.len() > crate::bots::MAX_BUTTONS_PER_ROW * crate::bots::MAX_ACTION_ROWS {
                    return Err(Error::protocol("too many buttons on one card"));
                }
                Self::Card {
                    room: room_ref(&w)?,
                    title: w.named("title").unwrap_or_default().to_string(),
                    text: w.bare.join(" "),
                    buttons,
                }
            }
            "react" => Self::React { emoji: w.arg(0, "the emoji")?.to_string() },
            "give_role" => Self::GiveRole(role(&w)?),
            "remove_role" => Self::RemoveRole(role(&w)?),
            "move" => Self::Move(num(w.arg(0, "the node")?, "the node")?),
            "delete" => Self::Delete,
            "timeout" => Self::Timeout(secs(w.arg(0, "the seconds")?)?),
            "mute" => Self::Mute,
            "unmute" => Self::Unmute,
            "kick" => Self::Kick,
            "set" => Self::Set {
                scope: Scope::parse(w.arg(0, "member, room or space")?)?,
                key: w.arg(1, "the value's name")?.to_string(),
                value: w.rest(2, "the value")?,
            },
            "add" => Self::Add {
                scope: Scope::parse(w.arg(0, "member, room or space")?)?,
                key: w.arg(1, "the value's name")?.to_string(),
                number: num(w.arg(2, "a number")?, "the number")?,
            },
            "wait" => Self::Wait(secs(w.arg(0, "the seconds")?)?),
            "run" => Self::Run(w.rest(0, "the rule's name")?),
            "post_home" => Self::PostHome {
                block: num(w.named("block").ok_or_else(|| Error::protocol("post_home needs block="))?, "the block")?,
                title: w.named("title").unwrap_or_default().to_string(),
                text: w.bare.join(" "),
            },
            "set_data" => Self::SetData { key: w.arg(0, "the value's name")?.to_string(), value: w.rest(1, "the value")? },
            "whisper" => Self::Whisper { text: w.rest(0, "the text")? },
            "open_ticket" => Self::OpenTicket { text: w.bare.join(" ") },
            "close_ticket" => Self::CloseTicket,
            other => return Err(Error::protocol(format!("unknown action {other:?}"))),
        })
    }

    pub fn format(&self) -> String {
        let room = |r: &RoomRef| match r {
            RoomRef::Here => String::new(),
            RoomRef::Id(id) => format!(" room={id}"),
        };
        match self {
            Self::Send { room: r, text } => format!("send{} {}", room(r), quote(text)),
            Self::Reply { text } => format!("reply {}", quote(text)),
            Self::Card { room: r, title, text, buttons } => {
                let mut s = format!("card{}", room(r));
                if !title.is_empty() {
                    s.push_str(&format!(" title={}", quote(title)));
                }
                if !text.is_empty() {
                    s.push_str(&format!(" {}", quote(text)));
                }
                for (label, id) in buttons {
                    s.push_str(&format!(" button={}", quote(&format!("{label}|{id}"))));
                }
                s
            }
            Self::React { emoji } => format!("react {}", quote(emoji)),
            Self::GiveRole(r) => format!("give_role {r}"),
            Self::RemoveRole(r) => format!("remove_role {r}"),
            Self::Move(r) => format!("move {r}"),
            Self::Delete => "delete".into(),
            Self::Timeout(s) => format!("timeout {s}"),
            Self::Mute => "mute".into(),
            Self::Unmute => "unmute".into(),
            Self::Kick => "kick".into(),
            Self::Set { scope, key, value } => format!("set {} {} {}", scope.as_str(), quote(key), quote(value)),
            Self::Add { scope, key, number } => format!("add {} {} {}", scope.as_str(), quote(key), number),
            Self::Wait(s) => format!("wait {s}"),
            Self::Run(name) => format!("run {}", quote(name)),
            Self::PostHome { block, title, text } => format!("post_home block={block} title={} {}", quote(title), quote(text)),
            Self::SetData { key, value } => format!("set_data {} {}", quote(key), quote(value)),
            Self::Whisper { text } => format!("whisper {}", quote(text)),
            Self::OpenTicket { text } => format!("open_ticket {}", quote(text)),
            Self::CloseTicket => "close_ticket".into(),
        }
    }

    pub fn describe(&self) -> String {
        let room = |r: &RoomRef| match r {
            RoomRef::Here => "here".to_string(),
            RoomRef::Id(id) => format!("in node {id}"),
        };
        match self {
            Self::Send { room: r, text } => format!("send \"{text}\" {}", room(r)),
            Self::Reply { text } => format!("reply \"{text}\""),
            Self::Card { room: r, title, .. } => format!("send the card \"{title}\" {}", room(r)),
            Self::React { emoji } => format!("react with {emoji}"),
            Self::GiveRole(r) => format!("give them role {r}"),
            Self::RemoveRole(r) => format!("take role {r} away"),
            Self::Move(r) => format!("move them to node {r}"),
            Self::Delete => "delete the message".into(),
            Self::Timeout(s) => format!("mute them for {s} seconds"),
            Self::Mute => "mute them".into(),
            Self::Unmute => "unmute them".into(),
            Self::Kick => "remove them from the hub".into(),
            Self::Set { scope, key, value } => format!("set the {} value {key} to \"{value}\"", scope.as_str()),
            Self::Add { scope, key, number } => format!("add {number} to the {} value {key}", scope.as_str()),
            Self::Wait(s) => format!("wait {s} seconds"),
            Self::Run(name) => format!("run the rule \"{name}\""),
            Self::PostHome { title, .. } => format!("post \"{title}\" to Home"),
            Self::SetData { key, value } => format!("publish {key} as \"{value}\""),
            Self::Whisper { text } => format!("tell them alone \"{text}\""),
            Self::OpenTicket { .. } => "open a ticket node for them".into(),
            Self::CloseTicket => "close this ticket".into(),
        }
    }
}

impl Rule {
    /// "When someone joins, if they do not have role 4, send …".
    pub fn summary(&self) -> String {
        let mut s = self.when.describe();
        if !self.conds.is_empty() {
            s.push_str(", if ");
            s.push_str(&self.conds.iter().map(Cond::describe).collect::<Vec<_>>().join(" and "));
        }
        s.push_str(": ");
        if self.actions.is_empty() {
            s.push_str("do nothing");
        } else {
            s.push_str(&self.actions.iter().map(Do::describe).collect::<Vec<_>>().join(", then "));
        }
        s
    }
}

/// Match `text` against a pattern with `*` and `?`, ignoring case.
pub fn glob(pattern: &str, text: &str) -> bool {
    let mut steps = usize::MAX;
    glob_within(&pattern.to_lowercase(), &text.to_lowercase(), &mut steps)
}

/// [`glob`] on a pattern and text that are already lower-case, giving up
/// (no match, `steps` at 0) once `steps` run out: backtracking is
/// O(text x pattern) at worst.
pub fn glob_within(pattern: &str, text: &str, steps: &mut usize) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let next = |at: usize| text[at..].chars().next().unwrap();
    // Byte offsets into `text`; `star` is the last `*` and where it resumes.
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < text.len() {
        if *steps == 0 {
            return false;
        }
        *steps -= 1;
        let c = next(ti);
        // `*` first: a `*` in the text is text, not a wildcard to match it.
        if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if pi < p.len() && (p[pi] == '?' || p[pi] == c) {
            pi += 1;
            ti += c.len_utf8();
        } else if let Some((sp, st)) = star {
            let resume = st + next(st).len_utf8();
            pi = sp + 1;
            ti = resume;
            star = Some((sp, resume));
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Rules one bot may have.
pub const MAX_RULES: usize = 200;
/// `do=` lines one rule may have.
pub const MAX_RULE_ACTIONS: usize = 50;
/// `if=` lines one rule may have.
pub const MAX_RULE_CONDS: usize = 16;
/// Longest `if=` line (a pattern or text to look for).
pub const MAX_COND_LEN: usize = 1024;

/// Read rules from their lines (`rule=`, `when=`, `if=`, `do=`, `off=`).
/// Other keys are left for the caller.
pub fn parse_rule_lines<'a>(lines: impl Iterator<Item = (&'a str, &'a str)>) -> Result<Vec<Rule>> {
    let mut rules: Vec<Rule> = Vec::new();
    let mut have_when: Vec<bool> = Vec::new();
    for (k, v) in lines {
        if k == "rule" {
            if rules.len() >= MAX_RULES {
                return Err(Error::protocol(format!("a bot has at most {MAX_RULES} rules")));
            }
            rules.push(Rule::new(v.trim(), When::Message));
            have_when.push(false);
            continue;
        }
        let Some(rule) = rules.last_mut() else {
            if matches!(k, "when" | "if" | "do" | "off") {
                return Err(Error::protocol(format!("{k}= comes before any rule=")));
            }
            continue;
        };
        let at = |e: Error| Error::protocol(format!("rule {:?}: {e}", rule.name));
        match k {
            "when" => {
                rule.when = When::parse(v).map_err(at)?;
                *have_when.last_mut().unwrap() = true;
            }
            "if" => {
                if rule.conds.len() >= MAX_RULE_CONDS {
                    return Err(Error::protocol(format!("rule {:?} has more than {MAX_RULE_CONDS} if= lines", rule.name)));
                }
                if v.len() > MAX_COND_LEN {
                    return Err(Error::protocol(format!("rule {:?}: an if= line is longer than {MAX_COND_LEN} bytes", rule.name)));
                }
                let c = Cond::parse(v).map_err(at)?;
                rule.conds.push(c);
            }
            "do" => {
                if rule.actions.len() >= MAX_RULE_ACTIONS {
                    return Err(Error::protocol(format!("rule {:?} has more than {MAX_RULE_ACTIONS} do= lines", rule.name)));
                }
                // Twice the text's cap: room for quotes and escapes around it.
                if v.len() > 2 * crate::bots::MAX_RICH_TEXT {
                    return Err(Error::protocol(format!("rule {:?}: a do= line is longer than {} bytes", rule.name, 2 * crate::bots::MAX_RICH_TEXT)));
                }
                let d = Do::parse(v).map_err(at)?;
                rule.actions.push(d);
            }
            "off" => rule.enabled = !yes(v.trim()),
            _ => {}
        }
    }
    if let Some(i) = have_when.iter().position(|h| !h) {
        return Err(Error::protocol(format!("rule {:?} has no when=", rules[i].name)));
    }
    Ok(rules)
}

pub fn format_rules(rules: &[Rule]) -> String {
    let mut out = String::new();
    for r in rules {
        out.push_str(&format!("rule={}\n", r.name.replace('\n', " ")));
        if !r.enabled {
            out.push_str("off=yes\n");
        }
        out.push_str(&format!("when={}\n", r.when.format()));
        for c in &r.conds {
            out.push_str(&format!("if={}\n", c.format()));
        }
        for d in &r.actions {
            out.push_str(&format!("do={}\n", d.format()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(s: &str) -> Vec<(&str, &str)> {
        s.lines().filter_map(|l| l.split_once('=')).collect()
    }

    #[test]
    fn words_keep_quoted_text_and_settings_apart() {
        let w = split_words(r#"send room=3 "hi \"you\" there" title="a b" x"#).unwrap();
        assert_eq!(w[0], Word { key: None, value: "send".into() });
        assert_eq!(w[1], Word { key: Some("room".into()), value: "3".into() });
        assert_eq!(w[2], Word { key: None, value: "hi \"you\" there".into() });
        assert_eq!(w[3], Word { key: Some("title".into()), value: "a b".into() });
        assert_eq!(w[4], Word { key: None, value: "x".into() });
        // An = inside quotes is text, not a setting.
        assert_eq!(split_words(r#""a=b""#).unwrap()[0].key, None);
        assert!(split_words(r#"send "open"#).is_err());
    }

    #[test]
    fn rules_read_back_as_they_were_written() {
        let rules = vec![
            Rule::new("Welcome", When::Join)
                .when_if(Cond::LacksRole(4))
                .then(Do::Send { room: RoomRef::Id(1), text: "Welcome, {member.name}!\nRead the rules.".into() })
                .then(Do::GiveRole(4)),
            Rule::new("Roll", When::Command { name: "roll".into() }).then(Do::Reply { text: "{member.name} rolled {dice}".into() }),
            Rule::new("Points", When::Message)
                .when_if(Cond::Cooldown { secs: 60, per_member: true })
                .when_if(Cond::Value { scope: Scope::Member, key: "points".into(), cmp: Cmp::Lt, number: 1000.0 })
                .then(Do::Add { scope: Scope::Member, key: "points".into(), number: 1.0 }),
            Rule::new("Friday", When::Daily { minute: 18 * 60, days: 1 << 4 }).then(Do::Card {
                room: RoomRef::Id(2),
                title: "Game night".into(),
                text: "Join us = fun".into(),
                buttons: vec![("I'm in".into(), "rsvp".into())],
            }),
            Rule { enabled: false, ..Rule::new("Filter", When::Message).when_if(Cond::Matches("*bad*word*".into())).then(Do::Delete).then(Do::Timeout(300)) },
            Rule::new("Home", When::Command { name: "news".into() })
                .then(Do::PostHome { block: 300, title: "News from {member.name}".into(), text: "{args}".into() })
                .then(Do::SetData { key: "news.last".into(), value: "{member.name}: {args}".into() }),
            Rule::new("Help", When::Command { name: "help".into() })
                .then(Do::Whisper { text: "Only you see this, {member.name}".into() })
                .then(Do::OpenTicket { text: "Hi \"there\"".into() })
                .then(Do::CloseTicket),
        ];
        let text = format_rules(&rules);
        let back = parse_rule_lines(lines(&text).into_iter()).unwrap();
        assert_eq!(back, rules, "{text}");
    }

    #[test]
    fn a_person_can_write_rules_by_hand() {
        let text = "rule=Hi\nwhen=command !hello\nif=room 3\ndo=reply Hello there, {member.name}\n";
        let rules = parse_rule_lines(lines(text).into_iter()).unwrap();
        assert_eq!(rules[0].when, When::Command { name: "hello".into() });
        assert_eq!(rules[0].actions[0], Do::Reply { text: "Hello there, {member.name}".into() });
        assert_eq!(
            rules[0].summary(),
            "When someone types !hello, if it is in node 3: reply \"Hello there, {member.name}\""
        );
    }

    #[test]
    fn rule_size_is_capped_and_matching_is_bounded() {
        let long_do = format!("rule=A\nwhen=message\ndo=reply {}\n", "{text}".repeat(40_000));
        assert!(parse_rule_lines(lines(&long_do).into_iter()).is_err(), "huge do= text");
        let long_if = format!("rule=A\nwhen=message\nif=matches *{}b\n", "a".repeat(MAX_COND_LEN + 10));
        assert!(parse_rule_lines(lines(&long_if).into_iter()).is_err(), "huge pattern");
        let many_ifs = format!("rule=A\nwhen=message\n{}", "if=contains x\n".repeat(MAX_RULE_CONDS + 1));
        assert!(parse_rule_lines(lines(&many_ifs).into_iter()).is_err(), "too many if= lines");
        // A worst-case pattern gives up once its steps run out.
        let pattern = format!("*{}b", "a".repeat(250));
        let text = "a".repeat(32_000);
        let mut steps = 100_000;
        assert!(!glob_within(&pattern, &text, &mut steps));
        assert_eq!(steps, 0);
        assert!(glob("*é?b", "xxÉzB"), "multi-byte text");
        // A `*` in the text does not get past a `*word*` pattern.
        assert!(glob("*bad*", "*so bad*"));
        assert!(glob("*bad*", "**bad"));
        assert!(glob("a*b", "a*b"));
        assert!(glob("*", "*"));
        assert!(!glob("*bad*", "*so good*"));
    }

    #[test]
    fn mistakes_say_which_rule_and_what() {
        let e = parse_rule_lines(lines("rule=A\nwhen=sometimes\n").into_iter()).unwrap_err();
        assert!(e.to_string().contains("rule \"A\"") && e.to_string().contains("sometimes"), "{e}");
        assert!(parse_rule_lines(lines("rule=A\ndo=delete\n").into_iter()).is_err(), "no trigger");
        assert!(When::parse("every 1").is_err(), "too often");
        assert!(When::parse("daily 25:00").is_err());
        assert!(When::parse("daily 09:00 days=a€,mo€").is_err(), "a day name cut inside a letter is refused, not a crash");
    }

    #[test]
    fn patterns_match_like_people_expect() {
        assert!(glob("*free*speak*", "I love FreeSpeak!"));
        assert!(glob("h?llo", "Hello"));
        assert!(!glob("h?llo", "Hllo"));
        assert!(glob("*", ""));
        assert!(!glob("abc", "abcd"));
    }
}
