//! Recipes: ready-made bots with a short settings form. A recipe becomes
//! rules or a Lua script, and either can be opened and changed from there.
//!
//! Not here yet, because what it needs is not built: Slow mode helper
//! (slow mode).

use super::rules::{Cmp, Cond, Do, RoomRef, Rule, Scope, When};
use crate::bots::{SCOPE_CHAT, SCOPE_MODERATE, SCOPE_ROOMS};
use crate::error::{Error, Result};
use crate::roles::{
    PERM_ASSIGN_ROLES, PERM_CREATE_ROOMS, PERM_MANAGE_MESSAGES, PERM_MANAGE_ROLES, PERM_MANAGE_ROOMS, PERM_MUTE, PERM_POST_HOME, PERM_SEND,
};

/// What a settings field holds, so a form can show the right control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    /// Several lines.
    LongText,
    Room,
    Role,
    Number,
    /// HH:MM
    Time,
    /// mon,tue,… (empty: every day)
    Days,
    /// One item per line; `|` splits an item's parts where the help says so.
    List,
}

#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub kind: FieldKind,
    /// Empty means the field must be filled in.
    pub default: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct Recipe {
    pub name: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    /// Made as a Lua script (so it needs Write bot scripts to change as code).
    pub script: bool,
    /// The bot scopes it needs to work.
    pub scopes: u32,
    /// The permissions its role needs.
    pub perms: u32,
    pub fields: &'static [Field],
}

const fn f(key: &'static str, label: &'static str, help: &'static str, kind: FieldKind, default: &'static str) -> Field {
    Field { key, label, help, kind, default }
}

pub const RECIPES: &[Recipe] = &[
    Recipe {
        name: "welcome",
        title: "Welcome",
        about: "Greets new members in a node with your message.",
        script: false,
        scopes: SCOPE_CHAT,
        perms: PERM_SEND,
        fields: &[
            f("room", "Node", "Where the greeting goes.", FieldKind::Room, ""),
            f("text", "Message", "{member.name} is the new member's name.", FieldKind::LongText, "Welcome to the hub, {member.name}!"),
            f("privately", "Tell them privately too", "yes or no: also send the message to them alone (needs the DM scope).", FieldKind::Text, "no"),
        ],
    },
    Recipe {
        name: "tickets",
        title: "Tickets",
        about: "A button opens a private node with the moderators; !close closes it, kept for staff.",
        script: false,
        scopes: SCOPE_CHAT | SCOPE_ROOMS | SCOPE_MODERATE,
        perms: PERM_SEND | PERM_CREATE_ROOMS | PERM_MANAGE_ROOMS | PERM_MANAGE_ROLES,
        fields: &[
            f("room", "Node", "Where the Open a ticket button goes.", FieldKind::Room, ""),
            f("text", "Card text", "", FieldKind::LongText, "Need help? Open a ticket and a moderator will talk with you privately."),
            f("greeting", "Greeting in the ticket", "", FieldKind::LongText, "Hi {member.name}, tell us what is going on. A moderator will be with you soon. Type !close when you are done."),
        ],
    },
    Recipe {
        name: "auto_role",
        title: "Auto role",
        about: "Gives new members a role.",
        script: false,
        scopes: SCOPE_MODERATE,
        perms: PERM_ASSIGN_ROLES,
        fields: &[f("role", "Role", "The role new members get.", FieldKind::Role, "")],
    },
    Recipe {
        name: "role_buttons",
        title: "Role buttons",
        about: "Posts a card where people pick a role with a button.",
        script: false,
        scopes: SCOPE_CHAT | SCOPE_MODERATE,
        perms: PERM_SEND | PERM_ASSIGN_ROLES,
        fields: &[
            f("room", "Node", "Where the card goes.", FieldKind::Room, ""),
            f("title", "Title", "", FieldKind::Text, "Pick your role"),
            f("text", "Text", "", FieldKind::LongText, "Press a button to get that role."),
            f("roles", "Roles", "One per line: button label | role", FieldKind::List, ""),
        ],
    },
    Recipe {
        name: "commands",
        title: "Commands",
        about: "Your own commands with your own answers, like !rules or !ip.",
        script: false,
        scopes: SCOPE_CHAT,
        perms: PERM_SEND,
        fields: &[f("commands", "Commands", "One per line: command | answer", FieldKind::List, "")],
    },
    Recipe {
        name: "card_trail",
        title: "Card trail",
        about: "Build a branching hub tour or story. Members open a card and choose where its buttons lead.",
        script: false,
        scopes: SCOPE_CHAT,
        perms: PERM_SEND,
        fields: &[
            f("command", "Opening command", "The word members type after !.", FieldKind::Text, "explore"),
            f("pages", "Cards", "One per line: key | title | text. The first card opens the trail.", FieldKind::List,
                "dock | At the dock | A lamp is burning across the water.\nlight | Lighthouse | Someone left a fresh chart on the desk."),
            f("paths", "Buttons", "One per line: from key | button label | destination key.", FieldKind::List,
                "dock | Follow the light | light\nlight | Head back | dock"),
        ],
    },
    Recipe {
        name: "prompt_deck",
        title: "Prompt deck",
        about: "Draw from a host-written deck in chat. Each card comes up once per round.",
        script: true,
        scopes: SCOPE_CHAT,
        perms: PERM_SEND,
        fields: &[
            f("command", "Draw command", "The word members type after !.", FieldKind::Text, "draw"),
            f("deal", "Who shares a deck", "choice lets members add 'me' for a personal draw. Use node or member to fix the mode.", FieldKind::Text, "choice"),
            f("cards", "Cards", "One distinct prompt per line, up to 64.", FieldKind::List,
                "What is a small thing you made recently?\nGive the next game night a theme.\nTeach us a word you love."),
        ],
    },
    Recipe {
        name: "dice",
        title: "Dice and picks",
        about: "!roll 2d6, !pick a b c, and !flip for a coin.",
        script: false,
        scopes: SCOPE_CHAT,
        perms: PERM_SEND,
        fields: &[],
    },
    Recipe {
        name: "announcements",
        title: "Announcements",
        about: "Posts a message on a schedule, in your time zone.",
        script: false,
        scopes: SCOPE_CHAT,
        perms: PERM_SEND,
        fields: &[
            f("room", "Node", "", FieldKind::Room, ""),
            f("text", "Message", "", FieldKind::LongText, ""),
            f("time", "Time", "HH:MM", FieldKind::Time, ""),
            f("days", "Days", "Leave empty for every day.", FieldKind::Days, "mon,tue,wed,thu,fri,sat,sun"),
        ],
    },
    Recipe {
        name: "word_filter",
        title: "Word filter",
        about: "Removes messages with words or links you list, and tells moderators.",
        script: false,
        scopes: SCOPE_CHAT | SCOPE_MODERATE,
        perms: PERM_SEND | PERM_MANAGE_MESSAGES | PERM_MUTE,
        fields: &[
            f("words", "Words", "One per line. * matches anything: *casino*", FieldKind::List, ""),
            f("timeout", "Mute for (seconds)", "0 removes the message only.", FieldKind::Number, "0"),
            f("report_room", "Tell moderators in", "0 tells no one.", FieldKind::Room, "0"),
        ],
    },
    Recipe {
        name: "levels",
        title: "Levels",
        about: "Points for taking part, ranks with roles, !rank and !top.",
        script: false,
        scopes: SCOPE_CHAT | SCOPE_MODERATE,
        perms: PERM_SEND | PERM_ASSIGN_ROLES,
        fields: &[
            f("points", "Points per message", "", FieldKind::Number, "1"),
            f("every", "At most once every (seconds)", "Stops points for spam.", FieldKind::Number, "60"),
            f("ranks", "Ranks", "One per line: points needed | role", FieldKind::List, ""),
        ],
    },
    Recipe {
        name: "polls",
        title: "Polls",
        about: "!poll Question | choice | choice, with buttons, closing after a while.",
        script: true,
        scopes: SCOPE_CHAT,
        perms: PERM_SEND,
        fields: &[f("minutes", "Open for (minutes)", "", FieldKind::Number, "60")],
    },
    Recipe {
        name: "giveaway",
        title: "Giveaway",
        about: "!giveaway <minutes> <prize>: people enter with a button, winners are picked at the end.",
        script: true,
        scopes: SCOPE_CHAT,
        perms: PERM_SEND,
        fields: &[
            f("winners", "Winners", "", FieldKind::Number, "1"),
            f("role", "Who may start one", "A role; 0 for owners and admins only.", FieldKind::Role, "0"),
        ],
    },
    Recipe {
        name: "server_status",
        title: "Server status",
        about: "Checks whether a server (a game server, a website) is up, for Home widgets, and says when it goes down or comes back.",
        script: true,
        scopes: SCOPE_CHAT,
        perms: PERM_SEND | PERM_POST_HOME,
        fields: &[
            f("host", "Server", "Its name or address, like play.example.com.", FieldKind::Text, ""),
            f("port", "Port", "", FieldKind::Number, ""),
            f("every", "Check every (seconds)", "30 or more.", FieldKind::Number, "60"),
            f("key", "Value name", "Home widgets show it as data:<name> (up or down) and data:<name>.ms.", FieldKind::Text, "server"),
            f("room", "Node", "Where to say it went down or came back; 0 for nowhere.", FieldKind::Room, "0"),
        ],
    },
    Recipe {
        name: "feed",
        title: "Feed",
        about: "Posts new items from an RSS or Atom feed in a node or on a Home feed.",
        script: true,
        scopes: SCOPE_CHAT,
        perms: PERM_SEND | PERM_POST_HOME,
        fields: &[
            f("url", "Feed address", "https:// only.", FieldKind::Text, ""),
            f("room", "Node", "Where new items go; 0 for no node.", FieldKind::Room, "0"),
            f("block", "Home feed", "The number of a Home feed block to post to; 0 for none.", FieldKind::Number, "0"),
            f("every", "Look every (minutes)", "5 or more.", FieldKind::Number, "15"),
        ],
    },
];

/// The hosts a recipe needs to reach, from its settings.
pub fn web_hosts(name: &str, settings: &[(String, String)]) -> Vec<String> {
    let get = |k: &str| settings.iter().find(|(key, _)| key == k).map(|(_, v)| v.trim().to_ascii_lowercase()).unwrap_or_default();
    match name {
        "server_status" => vec![format!("{}:{}", get("host"), get("port"))],
        "feed" => match crate::botweb::parse_url(settings.iter().find(|(k, _)| k == "url").map_or("", |(_, v)| v.trim())) {
            Some((host, 443)) => vec![host],
            Some((host, port)) => vec![format!("{host}:{port}")],
            None => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// `s` as a Lua string literal: nothing in it can end the string.
fn lua_str(s: &str) -> String {
    let mut out = String::from("\"");
    for b in s.bytes() {
        match b {
            b'\\' => out.push_str("\\\\"),
            b'"' => out.push_str("\\\""),
            0x20..=0x7e => out.push(b as char),
            _ => out.push_str(&format!("\\{b:03}")),
        }
    }
    out.push('"');
    out
}

pub fn find(name: &str) -> Option<&'static Recipe> {
    RECIPES.iter().find(|r| r.name == name)
}

pub enum Built {
    Rules(Vec<Rule>),
    Script(String),
}

struct Settings<'a> {
    recipe: &'static Recipe,
    given: &'a [(String, String)],
}

impl Settings<'_> {
    fn get(&self, key: &str) -> Result<String> {
        let field = self.recipe.fields.iter().find(|f| f.key == key).expect("recipe field");
        let v = self.given.iter().find(|(k, _)| k == key).map(|(_, v)| v.trim().to_string()).unwrap_or_default();
        let v = if v.is_empty() { field.default.to_string() } else { v };
        if v.is_empty() {
            return Err(Error::protocol(format!("{}: fill in {}", self.recipe.title, field.label)));
        }
        Ok(v)
    }
    fn num<T: std::str::FromStr>(&self, key: &str) -> Result<T> {
        let v = self.get(key)?;
        v.parse().map_err(|_| Error::protocol(format!("{}: {} must be a number", self.recipe.title, self.label(key))))
    }
    fn label(&self, key: &str) -> &'static str {
        self.recipe.fields.iter().find(|f| f.key == key).map_or("?", |f| f.label)
    }
    /// List lines, each split at the last `|` when `pairs`.
    fn pairs(&self, key: &str) -> Result<Vec<(String, String)>> {
        let mut out = Vec::new();
        for line in self.get(key)?.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let (a, b) = line
                .split_once('|')
                .ok_or_else(|| Error::protocol(format!("{}: write each line of {} as a | b", self.recipe.title, self.label(key))))?;
            out.push((a.trim().to_string(), b.trim().to_string()));
        }
        Ok(out)
    }
}

fn card_trail(s: &Settings<'_>) -> Result<Vec<Rule>> {
    use crate::bots::{MAX_ACTION_ID, MAX_ACTION_ROWS, MAX_BUTTONS_PER_ROW, MAX_CARD_DESC, MAX_CARD_TITLE, MAX_COMMAND_NAME};
    use std::collections::{HashMap, HashSet};

    let bad = |reason: &str| Error::protocol(format!("Card trail: {reason}"));
    let command = s.get("command")?.trim_start_matches(['!', '/']).to_lowercase();
    if command.is_empty() || command.contains(char::is_whitespace) || command.len() > MAX_COMMAND_NAME {
        return Err(bad("the opening command must be one short word"));
    }
    let mut cards = HashMap::new();
    let mut order = Vec::new();
    for (key, content) in s.pairs("pages")? {
        let (title, body) = content.split_once('|').ok_or_else(|| bad("write each card as key | title | text"))?;
        let (title, body) = (title.trim(), body.trim());
        if key.is_empty() || key.len() + "trail:".len() > MAX_ACTION_ID
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(bad(&format!("invalid card key {key:?}. Use letters, digits, - or _")));
        }
        if title.is_empty() || title.len() > MAX_CARD_TITLE || body.is_empty() || body.len() > MAX_CARD_DESC {
            return Err(bad(&format!("card {key:?} needs a title and text within the card size limits")));
        }
        if cards.insert(key.clone(), (title.to_owned(), body.to_owned(), Vec::new())).is_some() {
            return Err(bad(&format!("duplicate card key {key:?}")));
        }
        order.push(key);
    }
    if order.is_empty() || order.len() >= super::rules::MAX_RULES {
        return Err(bad(&format!("list 1 to {} cards", super::rules::MAX_RULES - 1)));
    }
    for (from, path) in s.pairs("paths")? {
        let (label, to) = path.split_once('|').ok_or_else(|| bad("write each button as from key | label | destination key"))?;
        let (label, to) = (label.trim(), to.trim());
        if !cards.contains_key(to) {
            return Err(bad(&format!("unknown destination {to:?}")));
        }
        let (_, _, links) = cards.get_mut(&from).ok_or_else(|| bad(&format!("unknown starting card {from:?}")))?;
        if label.is_empty() || label.len() > MAX_CARD_TITLE || links.iter().any(|(existing, _)| existing == label) {
            return Err(bad(&format!("give each button on {from:?} a short, distinct label")));
        }
        if links.len() >= MAX_ACTION_ROWS * MAX_BUTTONS_PER_ROW {
            return Err(bad(&format!("too many buttons on {from:?}")));
        }
        links.push((label.to_owned(), to.to_owned()));
    }
    let mut reached = HashSet::new();
    let mut pending = vec![&order[0]];
    while let Some(key) = pending.pop() {
        if reached.insert(key) {
            pending.extend(cards[key].2.iter().map(|(_, to)| to));
        }
    }
    if let Some(key) = order.iter().find(|key| !reached.contains(key)) {
        return Err(bad(&format!("no path leads from the first card to {key:?}")));
    }
    let mut rules = Vec::new();
    for key in order {
        let (title, text, links) = cards.remove(&key).unwrap();
        let buttons = links.into_iter().map(|(label, to)| (label, format!("trail:{to}"))).collect();
        let card = Do::Card { room: RoomRef::Here, title, text, buttons };
        if rules.is_empty() {
            rules.push(Rule::new(format!("!{command}"), When::Command { name: command.clone() }).then(card.clone()));
        }
        rules.push(Rule::new(format!("Visit {key}"), When::Button { id: format!("trail:{key}") }).then(card));
    }
    Ok(rules)
}

/// Make a recipe's rules or script from its settings.
pub fn build(name: &str, settings: &[(String, String)]) -> Result<Built> {
    let recipe = find(name).ok_or_else(|| Error::protocol(format!("no recipe called {name:?}")))?;
    let s = Settings { recipe, given: settings };
    let bad = |what: &str| Error::protocol(format!("{}: {what}", recipe.title));
    Ok(match name {
        "welcome" => {
            let mut r = Rule::new("Welcome", When::Join).then(Do::Send { room: RoomRef::Id(s.num("room")?), text: s.get("text")? });
            if s.get("privately")? == "yes" {
                r = r.then(Do::Whisper { text: s.get("text")? });
            }
            Built::Rules(vec![r])
        }
        "tickets" => Built::Rules(vec![
            Rule::new("Post the card", When::Start).then(Do::Card {
                room: RoomRef::Id(s.num("room")?),
                title: "Tickets".into(),
                text: s.get("text")?,
                buttons: vec![("Open a ticket".into(), "ticket:open".into())],
            }),
            Rule::new("Open", When::Button { id: "ticket:open".into() }).then(Do::OpenTicket { text: s.get("greeting")? }),
            Rule::new("Close", When::Command { name: "close".into() }).then(Do::CloseTicket),
        ]),
        "auto_role" => Built::Rules(vec![Rule::new("Auto role", When::Join).then(Do::GiveRole(s.num("role")?))]),
        "role_buttons" => {
            let roles = s.pairs("roles")?;
            if roles.is_empty() || roles.len() > 25 {
                return Err(bad("list 1 to 25 roles"));
            }
            let mut buttons = Vec::new();
            let mut rules = Vec::new();
            for (label, role) in &roles {
                let role: u32 = role.parse().map_err(|_| bad("each role is a role number"))?;
                buttons.push((label.clone(), format!("role:{role}")));
                rules.push(Rule::new(format!("Give {label}"), When::Button { id: format!("role:{role}") }).then(Do::GiveRole(role)));
            }
            let card = Rule::new("Post the card", When::Start).then(Do::Card {
                room: RoomRef::Id(s.num("room")?),
                title: s.get("title")?,
                text: s.get("text")?,
                buttons,
            });
            rules.insert(0, card);
            Built::Rules(rules)
        }
        "commands" => {
            let mut rules = Vec::new();
            for (cmd, answer) in s.pairs("commands")? {
                let name = cmd.trim_start_matches(['!', '/']).to_lowercase();
                if name.is_empty() || name.contains(char::is_whitespace) || name.len() > crate::bots::MAX_COMMAND_NAME {
                    return Err(bad(&format!("{cmd:?} is not a command name")));
                }
                rules.push(Rule::new(format!("!{name}"), When::Command { name }).then(Do::Reply { text: answer }));
            }
            if rules.is_empty() {
                return Err(bad("list at least one command"));
            }
            Built::Rules(rules)
        }
        "card_trail" => Built::Rules(card_trail(&s)?),
        "prompt_deck" => {
            let command = s.get("command")?.trim_start_matches(['!', '/']).to_lowercase();
            if command.is_empty() || command.contains(char::is_whitespace) || command.len() > crate::bots::MAX_COMMAND_NAME {
                return Err(bad("the draw command must be one short word"));
            }
            let deal = s.get("deal")?;
            if !matches!(deal.as_str(), "choice" | "node" | "member") {
                return Err(bad("choose choice, node or member for who shares a deck"));
            }
            let list = s.get("cards")?;
            let cards: Vec<_> = list.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
            if !(1..=64).contains(&cards.len()) || cards.iter().any(|c| c.len() > crate::bots::MAX_RICH_TEXT) {
                return Err(bad("list 1 to 64 cards, each short enough for a chat message"));
            }
            if cards.iter().collect::<std::collections::HashSet<_>>().len() != cards.len() {
                return Err(bad("each card needs different text"));
            }
            let version = crate::identity::format_hex_grouped(&crate::identity::sha256(cards.join("\n").as_bytes())?[..8]);
            let literals = cards.into_iter().map(lua_str).collect::<Vec<_>>().join(",\n");
            Built::Script(format!(
                "local COMMAND, DEAL, VERSION = {}, \"{deal}\", \"{version}:\"\nlocal cards = {{\n{literals}\n}}\n{PROMPT_DECK}",
                lua_str(&command)
            ))
        }
        "dice" => Built::Rules(vec![
            Rule::new("!roll", When::Command { name: "roll".into() }).then(Do::Reply { text: "{member.name} rolled {dice}".into() }),
            Rule::new("!pick", When::Command { name: "pick".into() }).then(Do::Reply { text: "I pick {pick}".into() }),
            Rule::new("!flip", When::Command { name: "flip".into() }).then(Do::Reply { text: "{coin}".into() }),
        ]),
        "announcements" => {
            let when = When::parse(&format!("daily {} days={}", s.get("time")?, s.get("days")?))?;
            Built::Rules(vec![Rule::new("Announce", when).then(Do::Send { room: RoomRef::Id(s.num("room")?), text: s.get("text")? })])
        }
        "word_filter" => {
            let timeout: u64 = s.num("timeout")?;
            let report: u32 = s.num("report_room")?;
            let mut rules = Vec::new();
            for word in s.get("words")?.lines().map(str::trim).filter(|w| !w.is_empty()) {
                let pattern = if word.contains('*') || word.contains('?') { word.to_string() } else { format!("*{word}*") };
                let mut r = Rule::new(format!("Filter {word}"), When::Message).when_if(Cond::Matches(pattern)).then(Do::Delete);
                if timeout > 0 {
                    r = r.then(Do::Timeout(timeout));
                }
                if report != 0 {
                    r = r.then(Do::Send {
                        room: RoomRef::Id(report),
                        text: format!("Removed a message from {{member.name}} in node {{room}} (it matched \"{word}\")."),
                    });
                }
                rules.push(r);
            }
            if rules.is_empty() {
                return Err(bad("list at least one word"));
            }
            Built::Rules(rules)
        }
        "levels" => {
            let points: f64 = s.num("points")?;
            let every: u64 = s.num("every")?;
            let mut rules = vec![
                Rule::new("Points", When::Message)
                    .when_if(Cond::Cooldown { secs: every, per_member: true })
                    .then(Do::Add { scope: Scope::Member, key: "points".into(), number: points })
                    .then(Do::Run("Ranks".into())),
                Rule::new("!rank", When::Command { name: "rank".into() }).then(Do::Reply { text: "{member.name}: {value.points} points".into() }),
                Rule::new("!top", When::Command { name: "top".into() }).then(Do::Reply { text: "Top members:\n{top:points:10}".into() }),
            ];
            let mut ranks: Vec<(f64, u32)> = Vec::new();
            if s.given.iter().any(|(k, v)| k == "ranks" && !v.trim().is_empty()) {
                for (need, role) in s.pairs("ranks")? {
                    let need: f64 = need.parse().map_err(|_| bad("points needed is a number"))?;
                    let role: u32 = role.parse().map_err(|_| bad("each role is a role number"))?;
                    ranks.push((need, role));
                }
            }
            ranks.sort_by(|a, b| a.0.total_cmp(&b.0));
            // "Ranks" runs after points are added; each rank's rule holds
            // only between its threshold and the next one's.
            let mut rank_rules = Vec::new();
            for (i, (need, role)) in ranks.iter().enumerate() {
                let mut r = Rule::new(format!("Rank {role}"), When::Message)
                    .when_if(Cond::Value { scope: Scope::Member, key: "points".into(), cmp: Cmp::Ge, number: *need })
                    .when_if(Cond::LacksRole(*role));
                if let Some((next, _)) = ranks.get(i + 1) {
                    r = r.when_if(Cond::Value { scope: Scope::Member, key: "points".into(), cmp: Cmp::Lt, number: *next });
                }
                rank_rules.push(r.then(Do::GiveRole(*role)).then(Do::Reply { text: "{member.name} reached a new rank!".into() }));
            }
            // A rule named "Ranks" that runs each rank rule; the rank rules
            // themselves are off so a message alone does not start them.
            let mut ranks_rule = Rule { enabled: false, ..Rule::new("Ranks", When::Message) };
            for r in &rank_rules {
                ranks_rule.actions.push(Do::Run(r.name.clone()));
            }
            rules.push(ranks_rule);
            rules.extend(rank_rules.into_iter().map(|r| Rule { enabled: false, ..r }));
            Built::Rules(rules)
        }
        "polls" => {
            let minutes: u32 = s.num("minutes")?;
            if minutes == 0 || minutes > 60 * 24 * 30 {
                return Err(bad("a poll is open 1 minute to 30 days"));
            }
            Built::Script(POLLS.replace("{MINUTES}", &minutes.to_string()))
        }
        "giveaway" => {
            let winners: u32 = s.num("winners")?;
            let role: u32 = s.num("role")?;
            if winners == 0 || winners > 50 {
                return Err(bad("1 to 50 winners"));
            }
            Built::Script(GIVEAWAY.replace("{WINNERS}", &winners.to_string()).replace("{ROLE}", &role.to_string()))
        }
        "server_status" => {
            let host = s.get("host")?.to_ascii_lowercase();
            let port: u16 = s.num("port")?;
            let every: u32 = s.num("every")?;
            let key = s.get("key")?;
            let room: u32 = s.num("room")?;
            if !crate::botweb::valid_entry(&host) || host.contains(':') {
                return Err(bad("the server is a name or address, like play.example.com"));
            }
            if port == 0 {
                return Err(bad("the port is 1 to 65535"));
            }
            if !(30..=86_400).contains(&every) {
                return Err(bad("check every 30 seconds to a day"));
            }
            if key.is_empty() || key.len() > 60 || !key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')) {
                return Err(bad("the value name is letters, digits, . _ and -"));
            }
            Built::Script(
                SERVER_STATUS
                    .replace("{HOST}", &lua_str(&host))
                    .replace("{PORT}", &port.to_string())
                    .replace("{EVERY}", &every.to_string())
                    .replace("{KEY}", &lua_str(&key))
                    .replace("{ROOM}", &room.to_string()),
            )
        }
        "feed" => {
            let url = s.get("url")?;
            if crate::botweb::parse_url(&url).is_none() {
                return Err(bad("the feed address starts with https://"));
            }
            let room: u32 = s.num("room")?;
            let block: u64 = s.num("block")?;
            let every: u32 = s.num("every")?;
            if !(5..=7 * 24 * 60).contains(&every) {
                return Err(bad("look every 5 minutes to a week"));
            }
            if room == 0 && block == 0 {
                return Err(bad("choose a node, a Home feed, or both"));
            }
            Built::Script(
                // The address last: what it holds is not read as a placeholder.
                FEED.replace("{ROOM}", &room.to_string())
                    .replace("{BLOCK}", &block.to_string())
                    .replace("{EVERY}", &(every * 60).to_string())
                    .replace("{URL}", &lua_str(&url)),
            )
        }
        _ => return Err(Error::protocol(format!("no recipe called {name:?}"))),
    })
}

const PROMPT_DECK: &str = r#"
function on_command(ev)
  if ev.command ~= COMMAND then return end
  local key = "deck.node." .. ev.room
  if DEAL == "member" or (DEAL == "choice" and ev.args[1] == "me") then
    key = "deck.member." .. ev.member.fingerprint
  end
  local saved = store.get(key)
  local remaining = {}
  if type(saved) == "string" and saved:sub(1, #VERSION) == VERSION then
    for n in saved:sub(#VERSION + 1):gmatch("%d+") do
      remaining[#remaining + 1] = tonumber(n)
    end
  end
  if #remaining == 0 then
    for i = 1, #cards do remaining[i] = i end
  end
  local drawn = table.remove(remaining, math.random(#remaining))
  store.set(key, VERSION .. table.concat(remaining, ","))
  bot.reply(ev, cards[drawn])
end
"#;

const SERVER_STATUS: &str = r#"-- Server status: is the server up? For Home widgets: data:<name> and data:<name>.ms
local HOST, PORT, EVERY, KEY, ROOM = {HOST}, {PORT}, {EVERY}, {KEY}, {ROOM}

function on_load()
  timer.every("check", EVERY)
  web.check("status", HOST, PORT)
end

function on_timer(name)
  if name == "check" then
    web.check("status", HOST, PORT)
  end
end

function on_web(r)
  if r.name ~= "status" then return end
  local now = r.ok and "up" or "down"
  bot.set_data(KEY, now)
  if r.ok then bot.set_data(KEY .. ".ms", r.ms) end
  local was = store.get("state")
  if was ~= now then
    store.set("state", now)
    if ROOM ~= 0 and was ~= nil then
      bot.send(ROOM, HOST .. ":" .. PORT .. " is " .. now)
    end
  end
end
"#;

const FEED: &str = r#"-- Feed: new items from an RSS or Atom feed
local URL, ROOM, BLOCK, EVERY = {URL}, {ROOM}, {BLOCK}, {EVERY}
local MAX_NEW = 3

function on_load()
  timer.every("look", EVERY)
  web.get("feed", URL)
end

function on_timer(name)
  if name == "look" then web.get("feed", URL) end
end

local function clean(s)
  if not s then return "" end
  s = s:gsub("^%s*<!%[CDATA%[(.-)%]%]>%s*$", "%1")
  s = s:gsub("<[^>]*>", "")
  s = s:gsub("&lt;", "<"):gsub("&gt;", ">"):gsub("&quot;", '"'):gsub("&#39;", "'"):gsub("&apos;", "'")
  s = s:gsub("&#(%d+);", function(n)
    n = tonumber(n)
    if n and n >= 32 and n < 127 then return string.char(n) end
    return ""
  end)
  s = s:gsub("&amp;", "&"):gsub("%s+", " ")
  return (s:gsub("^ ", ""):gsub(" $", ""))
end

local function items(body)
  local out = {}
  local function add(block)
    if #out >= 100 then return end
    local title = clean(block:match("<title[^>]*>(.-)</title>")):sub(1, 200)
    local link = block:match('<link[^>]-href="([^"]+)"') or block:match("<link[^>]*>(.-)</link>")
    link = clean(link):sub(1, 500)
    if not link:match("^https?://") then link = "" end
    local id = block:match("<guid[^>]*>(.-)</guid>") or block:match("<id[^>]*>(.-)</id>")
    id = clean(id)
    if id == "" then id = link ~= "" and link or title end
    id = id:sub(1, 200)
    if id ~= "" and (title ~= "" or link ~= "") then
      out[#out + 1] = { title = title ~= "" and title or link, link = link, id = id }
    end
  end
  for block in body:gmatch("<item[%s>].-</item>") do add(block) end
  for block in body:gmatch("<entry[%s>].-</entry>") do add(block) end
  return out
end

function on_web(r)
  if r.name ~= "feed" or not r.ok then return end
  -- A feed built to be too hard to read is skipped, not a script failure
  -- (failures add up to pausing the bot).
  local read, list = pcall(items, r.body)
  if not read then return end
  local before = store.get("seen")
  local seen = {}
  if before then
    for id in tostring(before):gmatch("[^\n]+") do seen[id] = true end
  end
  local fresh = {}
  for _, it in ipairs(list) do
    if not seen[it.id] then fresh[#fresh + 1] = it end
  end
  -- The first look only learns what is there; after that, the newest few
  -- new items, oldest first.
  if before then
    for i = math.min(#fresh, MAX_NEW), 1, -1 do
      local it = fresh[i]
      if ROOM ~= 0 then
        local text = it.title
        if it.link ~= "" and it.link ~= it.title then text = text .. "\n" .. it.link end
        bot.send(ROOM, text)
      end
      if BLOCK ~= 0 then bot.post_home(BLOCK, it.title, it.link) end
    end
  end
  local keep = {}
  for i, it in ipairs(list) do keep[i] = it.id end
  store.set("seen", table.concat(keep, "\n"))
end
"#;

const POLLS: &str = r#"-- Polls: !poll Question | choice | choice
local MINUTES = {MINUTES}

local function close(n)
  local k = "poll" .. n
  if store.get(k .. ".closed") then return end
  store.set(k .. ".closed", true)
  store.add("open", -1)
  local lines = {}
  for i = 1, store.get(k .. ".k") or 0 do
    lines[#lines + 1] = store.get(k .. ".c" .. i) .. ": " .. (store.get(k .. ".v" .. i) or 0)
  end
  bot.send(store.get(k .. ".room"), "Poll closed: " .. store.get(k .. ".q") .. "\n" .. table.concat(lines, "\n"))
end

function on_load()
  for n = 1, store.get("polls") or 0 do
    local k = "poll" .. n
    if not store.get(k .. ".closed") then
      timer.after(k, math.max(1, (store.get(k .. ".ends") or 0) - bot.now()))
    end
  end
end

function on_command(ev)
  if ev.command ~= "poll" then return end
  local parts = {}
  for p in string.gmatch(table.concat(ev.args, " "), "[^|]+") do
    p = p:match("^%s*(.-)%s*$")
    if p ~= "" then parts[#parts + 1] = p end
  end
  if #parts < 3 or #parts > 11 then
    bot.reply(ev, "Write a poll as: !poll Question | choice | choice (up to 10 choices)")
    return
  end
  if (store.get("open") or 0) >= 20 then
    bot.reply(ev, "There are 20 polls open already. Try again when one closes.")
    return
  end
  store.add("open", 1)
  local n = store.add("polls", 1)
  local k = "poll" .. n
  store.set(k .. ".q", parts[1])
  store.set(k .. ".room", ev.room)
  store.set(k .. ".k", #parts - 1)
  store.set(k .. ".ends", bot.now() + MINUTES * 60)
  local buttons = {}
  for i = 2, #parts do
    store.set(k .. ".c" .. (i - 1), parts[i])
    buttons[#buttons + 1] = { label = parts[i], id = "poll:" .. n .. ":" .. (i - 1) }
  end
  bot.card{ room = ev.room, title = parts[1], text = "Poll by " .. ev.member.name .. ", open for " .. MINUTES .. " minutes.", buttons = buttons }
  timer.after(k, MINUTES * 60)
end

function on_button(ev)
  local n, c = ev.button:match("^poll:(%d+):(%d+)$")
  if not n then return end
  local k = "poll" .. n
  if store.get(k .. ".closed") then return end
  c = tonumber(c)
  if c < 1 or c > (store.get(k .. ".k") or 0) then return end
  local old = store.member_get(ev.member.fingerprint, k)
  if old == c then return end
  if old then store.add(k .. ".v" .. old, -1) end
  store.member_set(ev.member.fingerprint, k, c)
  store.add(k .. ".v" .. c, 1)
end

function on_timer(name)
  local n = name:match("^poll(%d+)$")
  if n then close(n) end
end
"#;

const GIVEAWAY: &str = r#"-- Giveaway: !giveaway <minutes> <prize>
local WINNERS = {WINNERS}
local ROLE = {ROLE}

local function finish(n)
  local k = "ga" .. n
  if store.get(k .. ".done") then return end
  store.set(k .. ".done", true)
  store.add("open", -1)
  local room, prize = store.get(k .. ".room"), store.get(k .. ".prize")
  local count = store.get(k .. ".count") or 0
  if count == 0 then
    bot.send(room, "The giveaway for " .. prize .. " ended with no one entered.")
    return
  end
  local picked, names = {}, {}
  for _ = 1, math.min(WINNERS, count) do
    local j
    repeat j = math.random(count) until not picked[j]
    picked[j] = true
    names[#names + 1] = store.get(k .. ".e" .. j)
  end
  bot.send(room, "Giveaway for " .. prize .. ": congratulations, " .. table.concat(names, ", ") .. "!")
end

function on_load()
  for n = 1, store.get("giveaways") or 0 do
    local k = "ga" .. n
    if not store.get(k .. ".done") then
      timer.after(k, math.max(1, (store.get(k .. ".ends") or 0) - bot.now()))
    end
  end
end

function on_command(ev)
  if ev.command ~= "giveaway" then return end
  local r = ev.member.role
  if r ~= 1 and r ~= 2 and r ~= ROLE then
    bot.reply(ev, "You cannot start a giveaway here.")
    return
  end
  local minutes = tonumber(ev.args[1])
  local prize = table.concat(ev.args, " ", 2)
  if not minutes or minutes < 1 or minutes > 43200 or prize == "" then
    bot.reply(ev, "Write it as: !giveaway <minutes> <prize>")
    return
  end
  if (store.get("open") or 0) >= 20 then
    bot.reply(ev, "There are 20 giveaways running already.")
    return
  end
  store.add("open", 1)
  local n = store.add("giveaways", 1)
  local k = "ga" .. n
  store.set(k .. ".prize", prize)
  store.set(k .. ".room", ev.room)
  store.set(k .. ".ends", bot.now() + minutes * 60)
  bot.card{ room = ev.room, title = "Giveaway: " .. prize, text = "Press Enter to take part. Winners are picked in " .. minutes .. " minutes.", buttons = { { label = "Enter", id = "giveaway:" .. n } } }
  timer.after(k, minutes * 60)
end

function on_button(ev)
  local n = ev.button:match("^giveaway:(%d+)$")
  if not n then return end
  local k = "ga" .. n
  if store.get(k .. ".done") or store.member_get(ev.member.fingerprint, k) then return end
  store.member_set(ev.member.fingerprint, k, 1)
  local c = store.add(k .. ".count", 1)
  store.set(k .. ".e" .. c, ev.member.name)
end

function on_timer(name)
  local n = name:match("^ga(%d+)$")
  if n then finish(n) end
end
"#;
