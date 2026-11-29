//! Home's live data (`docs/design/home.md`, "Reactions and comments"):
//! posts and events, reactions, comments, poll votes, RSVPs, and the values
//! bots publish. Members act on a block (`HomeAct`); the host checks the act
//! against the block's widget and settings and the member's permissions,
//! stores it, and folds it into the block's state. Devices fetch a block's
//! view: counts for everyone, plus what is this member's own.
//!
//! Acts and views are lines of words ([`crate::words`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::error::{Error, Result};
use crate::home::{check_value, Block, FieldType};
use crate::words::{quote, split_words, Word};

/// The block that holds values bots and the host publish (`data:<key>`).
pub const VALUES_BLOCK: u64 = 0;
/// Newest posts or events a block keeps in memory and shows at most.
pub const MAX_ITEMS: usize = 100;
/// Distinct reactions on one item.
pub const MAX_REACTIONS: usize = 20;
/// Comments one item keeps; the view carries the newest few.
pub const MAX_COMMENTS: usize = 100;
pub const VIEW_COMMENTS: usize = 10;
pub const MAX_COMMENT: usize = 1000;
pub const MAX_VALUES: usize = 200;
pub const MAX_VALUE: usize = 2048;
/// Different reactions one member may put on one item.
pub const MAX_REACTIONS_EACH: usize = 3;
/// A view stops growing at about this many bytes (the wire takes 1 MiB).
pub const VIEW_BUDGET: usize = 512 << 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rsvp {
    Yes,
    No,
    Maybe,
    /// Taken back.
    None,
}

impl Rsvp {
    fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "yes" => Self::Yes,
            "no" => Self::No,
            "maybe" => Self::Maybe,
            "none" => Self::None,
            _ => return Err(Error::protocol(format!("an answer is yes, no, maybe or none, not {s:?}"))),
        })
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Yes => "yes",
            Self::No => "no",
            Self::Maybe => "maybe",
            Self::None => "none",
        }
    }
}

/// Something a member does on a Home block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HomeAct {
    /// A feed post or an event (needs Post to Home).
    Post { fields: Vec<(String, String)> },
    /// The author changes their post.
    EditPost { item: u64, fields: Vec<(String, String)> },
    /// The author, or anyone who may post to Home, removes a post.
    DeletePost { item: u64 },
    React { item: u64, emoji: String, on: bool },
    Comment { item: u64, text: String },
    /// The author, or someone who may delete others' messages.
    DeleteComment { item: u64, comment: u64 },
    /// Choices by number from 0; none takes the vote back.
    Vote { choices: Vec<u8> },
    Rsvp { item: u64, answer: Rsvp },
    /// A published value (host and host bots only), on [`VALUES_BLOCK`].
    SetValue { key: String, value: String },
    /// A moderator takes a reaction off an item, from everyone.
    ClearReaction { item: u64, emoji: String },
}

fn fields_words(fields: &[(String, String)]) -> String {
    fields.iter().map(|(k, v)| format!(" c.{k}={}", quote(v))).collect()
}

struct Line {
    verb: String,
    named: Vec<(String, String)>,
}

impl Line {
    fn of(line: &str) -> Result<Self> {
        let mut words = split_words(line)?.into_iter();
        let verb = match words.next() {
            Some(Word { key: None, value }) => value,
            _ => return Err(Error::protocol(format!("a Home act starts with a word: {line:?}"))),
        };
        let named = words.filter_map(|w| w.key.map(|k| (k, w.value))).collect();
        Ok(Self { verb, named })
    }
    fn get(&self, k: &str) -> Option<&str> {
        self.named.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str())
    }
    fn need(&self, k: &str) -> Result<&str> {
        self.get(k).ok_or_else(|| Error::protocol(format!("{} needs {k}=", self.verb)))
    }
    fn num<T: std::str::FromStr>(&self, k: &str) -> Result<T> {
        self.need(k)?.parse().map_err(|_| Error::protocol(format!("{k} must be a number")))
    }
    fn fields(&self) -> Vec<(String, String)> {
        self.named.iter().filter_map(|(k, v)| k.strip_prefix("c.").map(|k| (k.to_string(), v.clone()))).collect()
    }
}

impl HomeAct {
    pub fn format(&self) -> String {
        match self {
            Self::Post { fields } => format!("post{}", fields_words(fields)),
            Self::EditPost { item, fields } => format!("edit_post item={item}{}", fields_words(fields)),
            Self::DeletePost { item } => format!("delete_post item={item}"),
            Self::React { item, emoji, on } => format!("react item={item} emoji={} on={}", quote(emoji), if *on { "yes" } else { "no" }),
            Self::Comment { item, text } => format!("comment item={item} text={}", quote(text)),
            Self::DeleteComment { item, comment } => format!("delete_comment item={item} comment={comment}"),
            Self::Vote { choices } => format!("vote choices={}", quote(&choices.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(","))),
            Self::Rsvp { item, answer } => format!("rsvp item={item} answer={}", answer.as_str()),
            Self::SetValue { key, value } => format!("set_value key={} value={}", quote(key), quote(value)),
            Self::ClearReaction { item, emoji } => format!("clear_reaction item={item} emoji={}", quote(emoji)),
        }
    }

    pub fn parse(line: &str) -> Result<Self> {
        let l = Line::of(line)?;
        Ok(match l.verb.as_str() {
            "post" => Self::Post { fields: l.fields() },
            "edit_post" => Self::EditPost { item: l.num("item")?, fields: l.fields() },
            "delete_post" => Self::DeletePost { item: l.num("item")? },
            "react" => Self::React { item: l.num("item")?, emoji: l.need("emoji")?.to_string(), on: l.get("on") != Some("no") },
            "comment" => Self::Comment { item: l.num("item")?, text: l.need("text")?.to_string() },
            "delete_comment" => Self::DeleteComment { item: l.num("item")?, comment: l.num("comment")? },
            "vote" => Self::Vote {
                choices: l
                    .get("choices")
                    .unwrap_or("")
                    .split(',')
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| s.trim().parse().map_err(|_| Error::protocol("a choice is a number")))
                    .collect::<Result<_>>()?,
            },
            "rsvp" => Self::Rsvp { item: l.num("item")?, answer: Rsvp::parse(l.need("answer")?)? },
            "set_value" => Self::SetValue { key: l.need("key")?.to_string(), value: l.need("value")?.to_string() },
            "clear_reaction" => Self::ClearReaction { item: l.num("item")?, emoji: l.need("emoji")?.to_string() },
            other => return Err(Error::protocol(format!("unknown Home act {other:?}"))),
        })
    }
}

// ---- state ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    pub id: u64,
    pub author: u32,
    pub at: u64,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Item {
    pub author: u32,
    pub at: u64,
    pub fields: Vec<(String, String)>,
    /// emoji -> who reacted
    pub reactions: BTreeMap<String, BTreeSet<u32>>,
    pub comments: Vec<Comment>,
    pub rsvps: HashMap<u32, Rsvp>,
}

/// A block's live data, folded from its stored acts.
#[derive(Clone, Debug, Default)]
pub struct BlockState {
    /// Posts or events by item id (the number their post was stored under).
    pub items: BTreeMap<u64, Item>,
    /// member -> choices
    pub votes: HashMap<u32, Vec<u8>>,
    pub values: BTreeMap<String, String>,
    /// The newest stored number folded in.
    pub version: u64,
}

impl BlockState {
    /// Fold one stored act (already checked when it was made).
    pub fn fold(&mut self, seq: u64, author: u32, at: u64, act: &HomeAct) {
        self.version = self.version.max(seq);
        match act {
            HomeAct::Post { fields } => {
                self.items.insert(seq, Item { author, at, fields: fields.clone(), ..Default::default() });
                while self.items.len() > MAX_ITEMS {
                    let oldest = *self.items.keys().next().expect("not empty");
                    self.items.remove(&oldest);
                }
            }
            HomeAct::EditPost { item, fields } => {
                if let Some(i) = self.items.get_mut(item) {
                    i.fields = fields.clone();
                }
            }
            HomeAct::DeletePost { item } => {
                self.items.remove(item);
            }
            HomeAct::React { item, emoji, on } => {
                if let Some(i) = self.items.get_mut(item) {
                    if *on {
                        let mine = i.reactions.values().filter(|who| who.contains(&author)).count();
                        let fits = i.reactions.len() < MAX_REACTIONS || i.reactions.contains_key(emoji);
                        let already = i.reactions.get(emoji).is_some_and(|w| w.contains(&author));
                        if fits && (already || mine < MAX_REACTIONS_EACH) {
                            i.reactions.entry(emoji.clone()).or_default().insert(author);
                        }
                    } else if let Some(who) = i.reactions.get_mut(emoji) {
                        who.remove(&author);
                        if who.is_empty() {
                            i.reactions.remove(emoji);
                        }
                    }
                }
            }
            HomeAct::Comment { item, text } => {
                if let Some(i) = self.items.get_mut(item) {
                    i.comments.push(Comment { id: seq, author, at, text: text.clone() });
                    if i.comments.len() > MAX_COMMENTS {
                        i.comments.remove(0);
                    }
                }
            }
            HomeAct::DeleteComment { item, comment } => {
                if let Some(i) = self.items.get_mut(item) {
                    i.comments.retain(|c| c.id != *comment);
                }
            }
            HomeAct::Vote { choices } => {
                if choices.is_empty() {
                    self.votes.remove(&author);
                } else {
                    self.votes.insert(author, choices.clone());
                }
            }
            HomeAct::Rsvp { item, answer } => {
                if let Some(i) = self.items.get_mut(item) {
                    if *answer == Rsvp::None {
                        i.rsvps.remove(&author);
                    } else {
                        i.rsvps.insert(author, *answer);
                    }
                }
            }
            HomeAct::ClearReaction { item, emoji } => {
                if let Some(i) = self.items.get_mut(item) {
                    i.reactions.remove(emoji);
                }
            }
            HomeAct::SetValue { key, value } => {
                if value.is_empty() {
                    self.values.remove(key);
                } else if self.values.len() < MAX_VALUES || self.values.contains_key(key) {
                    self.values.insert(key.clone(), value.clone());
                }
            }
        }
    }
}

/// Who is acting, as far as the checks need to know.
#[derive(Clone, Copy, Debug)]
pub struct Actor {
    pub id: u32,
    /// Has Post to Home.
    pub may_post: bool,
    /// May delete other people's messages.
    pub may_moderate: bool,
    /// The host itself or one of its bots (may publish values).
    pub publisher: bool,
}

/// The fields a post may have, by widget.
fn post_fields(kind: &str) -> Option<&'static [(&'static str, FieldType, bool)]> {
    const FEED: &[(&str, FieldType, bool)] = &[
        ("title", FieldType::Text { max: 200 }, true),
        ("body", FieldType::RichText { max: 8192 }, false),
        ("image", FieldType::Image, false),
        ("tags", FieldType::Text { max: 200 }, false),
    ];
    const EVENTS: &[(&str, FieldType, bool)] = &[
        ("title", FieldType::Text { max: 200 }, true),
        ("at", FieldType::Time, true),
        ("about", FieldType::RichText { max: 4096 }, false),
        ("where", FieldType::Text { max: 200 }, false),
    ];
    match kind {
        "feed" => Some(FEED),
        "events" => Some(EVENTS),
        _ => None,
    }
}

fn check_fields(kind: &str, fields: &[(String, String)]) -> Result<()> {
    let allowed = post_fields(kind).ok_or_else(|| Error::protocol("this widget has no posts"))?;
    for (k, v) in fields {
        let (_, ty, _) = allowed.iter().find(|(name, _, _)| name == k).ok_or_else(|| Error::protocol(format!("a post has no field {k:?}")))?;
        check_value(ty, v, k)?;
    }
    for (name, _, required) in allowed {
        if *required && !fields.iter().any(|(k, v)| k == name && !v.is_empty()) {
            return Err(Error::protocol(format!("a post needs its {name}")));
        }
    }
    Ok(())
}

fn on(block: &Block, key: &str) -> bool {
    block.setting(key) == Some("yes")
}

/// Check an act on `block` (`None` for the values block) by `actor`, now.
pub fn check_act(state: &BlockState, block: Option<&Block>, act: &HomeAct, actor: Actor, now: u64) -> Result<()> {
    let kind = block.map_or("", |b| b.kind.as_str());
    let item = |id: &u64| state.items.get(id).ok_or_else(|| Error::protocol("no such post"));
    match act {
        HomeAct::SetValue { key, value } => {
            if block.is_some() || !actor.publisher {
                return Err(Error::protocol("only the host and its bots publish values"));
            }
            if key.is_empty() || key.len() > 64 || !key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')) {
                return Err(Error::protocol(format!("{key:?} is not a value name")));
            }
            if value.len() > MAX_VALUE {
                return Err(Error::protocol("a value is at most 2048 bytes"));
            }
            return Ok(());
        }
        _ if block.is_none() => return Err(Error::protocol("no such block")),
        _ => {}
    }
    let block = block.expect("checked above");
    match act {
        HomeAct::Post { fields } => {
            if !actor.may_post {
                return Err(Error::protocol("you may not post to Home"));
            }
            check_fields(kind, fields)
        }
        HomeAct::EditPost { item: id, fields } => {
            if !actor.may_post || item(id)?.author != actor.id {
                return Err(Error::protocol("only its author changes a post"));
            }
            check_fields(kind, fields)
        }
        HomeAct::DeletePost { item: id } => {
            let i = item(id)?;
            if i.author != actor.id && !actor.may_post && !actor.may_moderate {
                return Err(Error::protocol("you may not remove this post"));
            }
            Ok(())
        }
        HomeAct::ClearReaction { item: id, .. } => {
            if !actor.may_moderate {
                return Err(Error::protocol("only moderators clear reactions"));
            }
            item(id).map(|_| ())
        }
        HomeAct::React { item: id, emoji, .. } => {
            if kind != "feed" || !on(block, "reactions") {
                return Err(Error::protocol("reactions are off here"));
            }
            item(id)?;
            if emoji.is_empty() || emoji.len() > 32 || emoji.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err(Error::protocol("not a reaction"));
            }
            Ok(())
        }
        HomeAct::Comment { item: id, text } => {
            if kind != "feed" || !on(block, "comments") {
                return Err(Error::protocol("comments are off here"));
            }
            item(id)?;
            if text.trim().is_empty() || text.len() > MAX_COMMENT || text.chars().any(|c| c.is_control() && c != '\n') {
                return Err(Error::protocol("a comment is 1 to 1000 bytes of text"));
            }
            Ok(())
        }
        HomeAct::DeleteComment { item: id, comment } => {
            let c = item(id)?.comments.iter().find(|c| c.id == *comment).ok_or_else(|| Error::protocol("no such comment"))?;
            if c.author != actor.id && !actor.may_moderate {
                return Err(Error::protocol("you may not remove this comment"));
            }
            Ok(())
        }
        HomeAct::Vote { choices } => {
            if kind != "poll" {
                return Err(Error::protocol("there is nothing to vote on here"));
            }
            if block.setting("closes").and_then(|c| c.parse::<u64>().ok()).is_some_and(|t| now >= t) {
                return Err(Error::protocol("the poll is closed"));
            }
            let n = block.setting("choices").unwrap_or("").lines().filter(|l| !l.trim().is_empty()).count();
            let mut seen = BTreeSet::new();
            if choices.iter().any(|c| (*c as usize) >= n || !seen.insert(*c)) {
                return Err(Error::protocol("not one of the choices"));
            }
            if choices.len() > 1 && !on(block, "multiple") {
                return Err(Error::protocol("one choice only"));
            }
            Ok(())
        }
        HomeAct::Rsvp { item: id, .. } => {
            if kind != "events" || !on(block, "rsvp") {
                return Err(Error::protocol("RSVPs are off here"));
            }
            item(id).map(|_| ())
        }
        HomeAct::SetValue { .. } => unreachable!("handled above"),
    }
}

// ---- snapshots ----

/// A stored record that holds a block's whole state (written when its log
/// is compacted). It starts with this line.
pub const SNAPSHOT_MARK: &str = "snapshot";

impl BlockState {
    /// The whole state, as one record ([`SNAPSHOT_MARK`] first).
    pub fn snapshot(&self) -> String {
        let mut out = format!("{SNAPSHOT_MARK} version={}\n", self.version);
        for (id, i) in &self.items {
            out.push_str(&format!("item id={id} author={} at={}{}\n", i.author, i.at, fields_words(&i.fields)));
            for (e, who) in &i.reactions {
                out.push_str(&format!("reaction item={id} emoji={} who={}\n", quote(e), quote(&join(&who.iter().copied().collect::<Vec<_>>()))));
            }
            for c in &i.comments {
                out.push_str(&format!("comment item={id} id={} author={} at={} text={}\n", c.id, c.author, c.at, quote(&c.text)));
            }
            for (who, a) in &i.rsvps {
                out.push_str(&format!("rsvp item={id} who={who} answer={}\n", a.as_str()));
            }
        }
        for (who, c) in &self.votes {
            out.push_str(&format!("vote who={who} choices={}\n", quote(&join(c))));
        }
        for (k, x) in &self.values {
            out.push_str(&format!("value key={} value={}\n", quote(k), quote(x)));
        }
        out
    }

    /// Read a snapshot back; `None` when `text` is not one.
    pub fn from_snapshot(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        let first = Line::of(lines.next()?).ok()?;
        if first.verb != SNAPSHOT_MARK {
            return None;
        }
        let mut s = Self { version: first.num("version").ok()?, ..Default::default() };
        let nums = |x: &str| -> Vec<u32> { x.split(',').filter_map(|n| n.trim().parse().ok()).collect() };
        for raw in lines {
            let Ok(l) = Line::of(raw) else { continue };
            let item = l.num::<u64>("item").ok();
            match l.verb.as_str() {
                "item" => {
                    let (Ok(id), Ok(author), Ok(at)) = (l.num("id"), l.num("author"), l.num("at")) else { continue };
                    s.items.insert(id, Item { author, at, fields: l.fields(), ..Default::default() });
                }
                "reaction" => {
                    if let (Some(i), Some(e)) = (item.and_then(|i| s.items.get_mut(&i)), l.get("emoji")) {
                        i.reactions.insert(e.to_string(), nums(l.get("who").unwrap_or("")).into_iter().collect());
                    }
                }
                "comment" => {
                    if let (Some(i), Ok(id), Ok(author), Ok(at), Some(text)) = (item.and_then(|i| s.items.get_mut(&i)), l.num("id"), l.num("author"), l.num("at"), l.get("text")) {
                        i.comments.push(Comment { id, author, at, text: text.to_string() });
                    }
                }
                "rsvp" => {
                    if let (Some(i), Ok(who), Some(Ok(a))) = (item.and_then(|i| s.items.get_mut(&i)), l.num("who"), l.get("answer").map(Rsvp::parse)) {
                        i.rsvps.insert(who, a);
                    }
                }
                "vote" => {
                    if let Ok(who) = l.num("who") {
                        s.votes.insert(who, nums(l.get("choices").unwrap_or("")).into_iter().map(|c| c.min(255) as u8).collect());
                    }
                }
                "value" => {
                    if let (Some(k), Some(x)) = (l.get("key"), l.get("value")) {
                        s.values.insert(k.to_string(), x.to_string());
                    }
                }
                _ => {}
            }
        }
        Some(s)
    }
}

// ---- views ----

/// A block's data as one member sees it: counts for everyone, and which
/// reactions, votes and answers are theirs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlockView {
    pub version: u64,
    pub items: Vec<ItemView>,
    /// Votes per choice; empty when the poll's results are not shown yet.
    pub votes: Vec<u32>,
    pub voters: u32,
    pub values: Vec<(String, String)>,
    pub my_vote: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemView {
    pub id: u64,
    pub author: u32,
    pub at: u64,
    pub fields: Vec<(String, String)>,
    /// (emoji, count, mine)
    pub reactions: Vec<(String, u32, bool)>,
    pub comment_count: u32,
    /// The newest comments, oldest first.
    pub comments: Vec<Comment>,
    /// yes, no, maybe
    pub rsvp: [u32; 3],
    pub my_rsvp: Option<Rsvp>,
}

/// What `member` sees of a block. `show`: most items (newest first).
pub fn view(state: &BlockState, block: Option<&Block>, member: u32, now: u64) -> BlockView {
    let mut v = BlockView { version: state.version, ..Default::default() };
    // Quoting can double text; leave room for that.
    let mut room = VIEW_BUDGET;
    let mut spend = |n: usize| -> bool {
        let cost = n * 2 + 64;
        if cost > room {
            return false;
        }
        room -= cost;
        true
    };
    let Some(block) = block else {
        for (k, x) in &state.values {
            if !spend(k.len() + x.len()) {
                break;
            }
            v.values.push((k.clone(), x.clone()));
        }
        return v;
    };
    let show = block.setting("show").and_then(|s| s.parse::<usize>().ok()).unwrap_or(10).min(MAX_ITEMS);
    for (id, i) in state.items.iter().rev().take(show) {
        let size: usize = i.fields.iter().map(|(k, x)| k.len() + x.len()).sum::<usize>() + i.reactions.keys().map(|e| e.len() + 16).sum::<usize>();
        if !spend(size) {
            break;
        }
        let mut comments: Vec<Comment> = Vec::new();
        for c in i.comments.iter().rev().take(VIEW_COMMENTS) {
            if !spend(c.text.len()) {
                break;
            }
            comments.push(c.clone());
        }
        comments.reverse();
        let mut r = [0u32; 3];
        for a in i.rsvps.values() {
            match a {
                Rsvp::Yes => r[0] += 1,
                Rsvp::No => r[1] += 1,
                Rsvp::Maybe => r[2] += 1,
                Rsvp::None => {}
            }
        }
        v.items.push(ItemView {
            id: *id,
            author: i.author,
            at: i.at,
            fields: i.fields.clone(),
            reactions: i.reactions.iter().map(|(e, who)| (e.clone(), who.len() as u32, who.contains(&member))).collect(),
            comment_count: i.comments.len() as u32,
            comments,
            rsvp: r,
            my_rsvp: i.rsvps.get(&member).copied(),
        });
    }
    if block.kind == "poll" {
        v.my_vote = state.votes.get(&member).cloned().unwrap_or_default();
        let closed = block.setting("closes").and_then(|c| c.parse::<u64>().ok()).is_some_and(|t| now >= t);
        let shown = match block.setting("results").unwrap_or("after_vote") {
            "always" => true,
            "after_close" => closed,
            _ => closed || !v.my_vote.is_empty(),
        };
        v.voters = state.votes.len() as u32;
        if shown {
            let n = block.setting("choices").unwrap_or("").lines().filter(|l| !l.trim().is_empty()).count();
            v.votes = vec![0; n];
            for c in state.votes.values().flatten() {
                if let Some(x) = v.votes.get_mut(*c as usize) {
                    *x += 1;
                }
            }
        }
    }
    v
}

impl BlockView {
    pub fn format(&self) -> String {
        let mut out = format!("view version={} voters={} votes={} my_vote={}\n", self.version, self.voters, quote(&join(&self.votes)), quote(&join(&self.my_vote)));
        for i in &self.items {
            let reactions: Vec<String> = i.reactions.iter().map(|(e, n, mine)| format!("{e}:{n}:{}", u8::from(*mine))).collect();
            out.push_str(&format!(
                "item id={} author={} at={} reactions={} comments={} rsvp={} my_rsvp={}{}\n",
                i.id,
                i.author,
                i.at,
                quote(&reactions.join(" ")),
                i.comment_count,
                quote(&join(&i.rsvp)),
                i.my_rsvp.map_or("", Rsvp::as_str),
                fields_words(&i.fields)
            ));
            for c in &i.comments {
                out.push_str(&format!("comment id={} author={} at={} text={}\n", c.id, c.author, c.at, quote(&c.text)));
            }
        }
        for (k, v) in &self.values {
            out.push_str(&format!("value key={} value={}\n", quote(k), quote(v)));
        }
        out
    }

    pub fn parse(text: &str) -> Result<Self> {
        let nums = |s: &str| -> Result<Vec<u32>> { s.split(',').filter(|x| !x.is_empty()).map(|x| x.parse().map_err(|_| Error::protocol("not a number"))).collect() };
        let mut v = Self::default();
        for raw in text.lines().filter(|l| !l.trim().is_empty()) {
            let l = Line::of(raw)?;
            match l.verb.as_str() {
                "view" => {
                    v.version = l.num("version")?;
                    v.voters = l.num("voters")?;
                    v.votes = nums(l.get("votes").unwrap_or(""))?;
                    v.my_vote = nums(l.get("my_vote").unwrap_or(""))?.into_iter().map(|c| c.min(255) as u8).collect();
                }
                "item" => {
                    let mut reactions = Vec::new();
                    for r in l.get("reactions").unwrap_or("").split(' ').filter(|r| !r.is_empty()) {
                        let mut p = r.rsplitn(3, ':');
                        let (mine, n, e) = (p.next(), p.next(), p.next());
                        if let (Some(m), Some(n), Some(e)) = (mine, n.and_then(|n| n.parse().ok()), e) {
                            reactions.push((e.to_string(), n, m == "1"));
                        }
                    }
                    let r = nums(l.get("rsvp").unwrap_or(""))?;
                    v.items.push(ItemView {
                        id: l.num("id")?,
                        author: l.num("author")?,
                        at: l.num("at")?,
                        fields: l.fields(),
                        reactions,
                        comment_count: l.num("comments")?,
                        comments: Vec::new(),
                        rsvp: [r.first().copied().unwrap_or(0), r.get(1).copied().unwrap_or(0), r.get(2).copied().unwrap_or(0)],
                        my_rsvp: match l.get("my_rsvp").unwrap_or("") {
                            "" => None,
                            s => Some(Rsvp::parse(s)?),
                        },
                    });
                }
                "comment" => {
                    let c = Comment { id: l.num("id")?, author: l.num("author")?, at: l.num("at")?, text: l.need("text")?.to_string() };
                    v.items.last_mut().ok_or_else(|| Error::protocol("a comment before any item"))?.comments.push(c);
                }
                "value" => v.values.push((l.need("key")?.to_string(), l.need("value")?.to_string())),
                other => return Err(Error::protocol(format!("unknown Home view line {other:?}"))),
            }
        }
        Ok(v)
    }
}

fn join<T: ToString>(v: &[T]) -> String {
    v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::home::{Home, Place};

    fn block(kind: &str, config: &[(&str, &str)]) -> Block {
        Block {
            id: 7,
            kind: kind.into(),
            place: Place { col: 0, row: 0, w: 4, h: 4 },
            narrow: None,
            visible_to: vec![],
            config: config.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        }
    }

    fn member(id: u32) -> Actor {
        Actor { id, may_post: false, may_moderate: false, publisher: false }
    }

    fn poster(id: u32) -> Actor {
        Actor { may_post: true, ..member(id) }
    }

    /// Check, then fold, as the host does.
    fn act(s: &mut BlockState, b: Option<&Block>, a: HomeAct, who: Actor, seq: u64) -> Result<()> {
        check_act(s, b, &a, who, 1000)?;
        let wire = HomeAct::parse(&a.format()).unwrap();
        assert_eq!(wire, a);
        s.fold(seq, who.id, 1000, &wire);
        Ok(())
    }

    #[test]
    fn a_feed_takes_posts_reactions_and_comments() {
        let b = block("feed", &[]);
        let mut s = BlockState::default();
        let post = HomeAct::Post { fields: vec![("title".into(), "Patch 1.2".into()), ("body".into(), "Fixes".into())] };
        assert!(act(&mut s, Some(&b), post.clone(), member(5), 1).is_err(), "needs Post to Home");
        act(&mut s, Some(&b), post, poster(2), 1).unwrap();
        act(&mut s, Some(&b), HomeAct::React { item: 1, emoji: "🎉".into(), on: true }, member(5), 2).unwrap();
        act(&mut s, Some(&b), HomeAct::React { item: 1, emoji: "🎉".into(), on: true }, member(6), 3).unwrap();
        act(&mut s, Some(&b), HomeAct::React { item: 1, emoji: "🎉".into(), on: true }, member(6), 4).unwrap();
        act(&mut s, Some(&b), HomeAct::Comment { item: 1, text: "nice".into() }, member(5), 5).unwrap();
        assert!(act(&mut s, Some(&b), HomeAct::React { item: 99, emoji: "x".into(), on: true }, member(5), 6).is_err());
        assert!(act(&mut s, Some(&b), HomeAct::DeleteComment { item: 1, comment: 5 }, member(6), 6).is_err(), "not theirs");
        assert!(act(&mut s, Some(&b), HomeAct::EditPost { item: 1, fields: vec![("title".into(), "x".into())] }, poster(9), 6).is_err(), "not the author");
        let v = view(&s, Some(&b), 6, 1000);
        assert_eq!(v.items[0].reactions, vec![("🎉".to_string(), 2, true)], "one each");
        assert_eq!(v.items[0].comments[0].text, "nice");
        assert_eq!(BlockView::parse(&v.format()).unwrap().items[0].reactions, v.items[0].reactions);
        // Off in the settings: no reactions.
        let quiet = block("feed", &[("reactions", "no")]);
        assert!(check_act(&s, Some(&quiet), &HomeAct::React { item: 1, emoji: "x".into(), on: true }, member(5), 0).is_err());
        // A post without its title, or with a field the feed does not have.
        assert!(check_act(&s, Some(&b), &HomeAct::Post { fields: vec![("body".into(), "x".into())] }, poster(2), 0).is_err());
        assert!(check_act(&s, Some(&b), &HomeAct::Post { fields: vec![("title".into(), "x".into()), ("script".into(), "x".into())] }, poster(2), 0).is_err());
    }

    #[test]
    fn red_team_views_stay_under_the_wire_cap_and_reactions_are_bounded() {
        let b = block("feed", &[("show", "50")]);
        let mut s = BlockState::default();
        for p in 0..50u64 {
            act(&mut s, Some(&b), HomeAct::Post { fields: vec![("title".into(), "t".into())] }, poster(2), p * 1000 + 1).unwrap();
            for c in 0..VIEW_COMMENTS as u64 {
                act(&mut s, Some(&b), HomeAct::Comment { item: p * 1000 + 1, text: "\"".repeat(MAX_COMMENT) }, member(5), p * 1000 + 2 + c).unwrap();
            }
        }
        let text = view(&s, Some(&b), 5, 0).format();
        assert!(text.len() < 1 << 20, "{} bytes", text.len());
        let mut values = BlockState::default();
        for k in 0..MAX_VALUES {
            values.fold(k as u64 + 1, 9, 0, &HomeAct::SetValue { key: format!("k{k}"), value: "\"".repeat(MAX_VALUE) });
        }
        assert!(view(&values, None, 5, 0).format().len() < 1 << 20);
        // Three different reactions each; moderators clear one.
        let mut s = BlockState::default();
        act(&mut s, Some(&b), HomeAct::Post { fields: vec![("title".into(), "t".into())] }, poster(2), 1).unwrap();
        for (n, e) in ["a", "b", "c", "d", "e"].iter().enumerate() {
            act(&mut s, Some(&b), HomeAct::React { item: 1, emoji: e.to_string(), on: true }, member(5), 2 + n as u64).unwrap();
        }
        assert_eq!(s.items[&1].reactions.len(), MAX_REACTIONS_EACH);
        assert!(check_act(&s, Some(&b), &HomeAct::ClearReaction { item: 1, emoji: "a".into() }, member(6), 0).is_err());
        act(&mut s, Some(&b), HomeAct::ClearReaction { item: 1, emoji: "a".into() }, Actor { may_moderate: true, ..member(6) }, 9).unwrap();
        assert_eq!(s.items[&1].reactions.len(), MAX_REACTIONS_EACH - 1);
    }

    #[test]
    fn a_snapshot_holds_the_whole_state() {
        let b = block("events", &[]);
        let mut s = BlockState::default();
        act(&mut s, Some(&b), HomeAct::Post { fields: vec![("title".into(), "Game \"night\"".into()), ("at".into(), "1800000000".into())] }, poster(2), 1).unwrap();
        act(&mut s, Some(&b), HomeAct::Rsvp { item: 1, answer: Rsvp::Yes }, member(5), 2).unwrap();
        s.fold(3, 5, 7, &HomeAct::Comment { item: 1, text: "see you\nthere".into() });
        s.fold(4, 5, 7, &HomeAct::React { item: 1, emoji: "🎉".into(), on: true });
        s.fold(5, 5, 7, &HomeAct::Vote { choices: vec![1, 2] });
        s.fold(6, 9, 7, &HomeAct::SetValue { key: "k".into(), value: "v w".into() });
        let back = BlockState::from_snapshot(&s.snapshot()).unwrap();
        assert_eq!(back.items, s.items);
        assert_eq!((back.votes, back.values, back.version), (s.votes.clone(), s.values.clone(), s.version));
        assert!(BlockState::from_snapshot("post c.title=x").is_none());
    }

    #[test]
    fn polls_count_one_vote_per_member_and_close() {
        let b = block("poll", &[("question", "Map?"), ("choices", "Forest\nDesert\nCity"), ("results", "after_vote"), ("closes", "2000")]);
        let mut s = BlockState::default();
        act(&mut s, Some(&b), HomeAct::Vote { choices: vec![1] }, member(5), 1).unwrap();
        act(&mut s, Some(&b), HomeAct::Vote { choices: vec![2] }, member(5), 2).unwrap();
        act(&mut s, Some(&b), HomeAct::Vote { choices: vec![2] }, member(6), 3).unwrap();
        assert!(act(&mut s, Some(&b), HomeAct::Vote { choices: vec![0, 1] }, member(7), 4).is_err(), "one choice");
        assert!(act(&mut s, Some(&b), HomeAct::Vote { choices: vec![3] }, member(7), 4).is_err());
        assert!(check_act(&s, Some(&b), &HomeAct::Vote { choices: vec![0] }, member(7), 2000).is_err(), "closed");
        assert_eq!(view(&s, Some(&b), 5, 1000).votes, vec![0, 0, 2]);
        assert!(view(&s, Some(&b), 7, 1000).votes.is_empty(), "results after voting");
        assert_eq!(view(&s, Some(&b), 7, 1000).voters, 2);
        assert_eq!(view(&s, Some(&b), 7, 2000).votes, vec![0, 0, 2], "and after it closes");
    }

    #[test]
    fn events_take_rsvps_and_values_only_publishers() {
        let b = block("events", &[]);
        let mut s = BlockState::default();
        act(&mut s, Some(&b), HomeAct::Post { fields: vec![("title".into(), "Game night".into()), ("at".into(), "1800000000".into())] }, poster(2), 1).unwrap();
        act(&mut s, Some(&b), HomeAct::Rsvp { item: 1, answer: Rsvp::Yes }, member(5), 2).unwrap();
        act(&mut s, Some(&b), HomeAct::Rsvp { item: 1, answer: Rsvp::Maybe }, member(6), 3).unwrap();
        let v = view(&s, Some(&b), 5, 0);
        assert_eq!((v.items[0].rsvp, v.items[0].my_rsvp), ([1, 0, 1], Some(Rsvp::Yes)));
        let mut values = BlockState::default();
        let set = HomeAct::SetValue { key: "server.status".into(), value: "up".into() };
        assert!(act(&mut values, None, set.clone(), member(5), 1).is_err());
        act(&mut values, None, set, Actor { publisher: true, ..member(9) }, 1).unwrap();
        assert_eq!(view(&values, None, 5, 0).values, vec![("server.status".to_string(), "up".to_string())]);
        assert!(check_act(&values, Some(&Home::starter().pages[0].sections[0].blocks[0]), &HomeAct::Vote { choices: vec![] }, member(5), 0).is_err());
    }
}
