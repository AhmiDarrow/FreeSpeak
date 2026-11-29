//! Bot primitives: registered commands, cards, components,
//! reactions, callbacks, events, permission scopes, and rate limits.
//!
//! These types travel inside MLS application messages ([`BotPayload`]) so
//! the host never gets a plaintext side channel. The host, as a group
//! member, still enforces scopes and rate limits the same way it already
//! enforces role permissions.

use std::collections::HashMap;
use std::time::Instant;

use crate::error::{Error, Result};
use crate::frame::unix_millis;
use crate::identity;

/// Application typetag for every bot-v2 payload (inner kind follows).
pub const APP_BOT: u8 = 16;

pub const BOT_RICH: u8 = 1;
pub const BOT_CALLBACK: u8 = 2;
pub const BOT_SUGGESTIONS: u8 = 3;
pub const BOT_COMMANDS: u8 = 4;
pub const BOT_REACTION: u8 = 5;
pub const BOT_EDIT: u8 = 6;
pub const BOT_DELETE: u8 = 7;
pub const BOT_PRESENCE: u8 = 8;

pub type MessageId = [u8; 16];
pub type CallbackId = [u8; 16];

pub fn new_id() -> Result<MessageId> {
    identity::random_bytes::<16>()
}

/// Stable id for a legacy text message that had no explicit id on the wire.
pub fn legacy_message_id(sender_leaf: u32, ts: u64, room_id: u32, text: &str) -> MessageId {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"freespeak-msgid-v1");
    h.update(sender_leaf.to_be_bytes());
    h.update(ts.to_be_bytes());
    h.update(room_id.to_be_bytes());
    h.update(text.as_bytes());
    let d = h.finalize();
    let mut id = [0u8; 16];
    id.copy_from_slice(&d[..16]);
    id
}

// ---- scopes (deny by default; the host approves each one) ----

/// Send messages, cards, reactions, and register commands in rooms the
/// bot is allowed to view. Does not include files, voice, moderation, or DMs.
pub const SCOPE_CHAT: u32 = 1 << 0;
/// Join voice rooms and send/receive voice.
pub const SCOPE_VOICE: u32 = 1 << 1;
/// Attach files. Executables are still blocked; other bot files are flagged.
pub const SCOPE_FILES: u32 = 1 << 2;
/// Kick, mute, or delete other people's messages. Also requires the matching role permission.
pub const SCOPE_MODERATE: u32 = 1 << 3;
/// Create or edit rooms. Also requires the matching role permission.
pub const SCOPE_ROOMS: u32 = 1 << 4;
/// May start a direct message only with a person who has opted in.
/// Reserved. A direct message does not pass through the space's host, so no
/// host could check it: the gate is the recipient's own opt-in on their
/// device (`bot_dm`). The bit is kept so older invites still decode; it is
/// not offered, not granted, and grants nothing.
pub const SCOPE_DM: u32 = 1 << 5;
/// Every scope a host can grant.
pub const SCOPE_ALL: u32 = SCOPE_CHAT | SCOPE_VOICE | SCOPE_FILES | SCOPE_MODERATE | SCOPE_ROOMS;
/// Nothing is granted until the host ticks each box.
pub const SCOPE_DEFAULT: u32 = 0;

pub const SCOPE_NAMES: &[(&str, u32, &str)] = &[
    ("chat", SCOPE_CHAT, "Send messages, cards, and commands"),
    ("voice", SCOPE_VOICE, "Join and speak in voice nodes"),
    ("files", SCOPE_FILES, "Attach files (executables are blocked)"),
    ("moderate", SCOPE_MODERATE, "Kick, mute, or delete other people's messages"),
    ("rooms", SCOPE_ROOMS, "Create or edit nodes"),
];

pub fn scope_name(bit: u32) -> Option<&'static str> {
    SCOPE_NAMES.iter().find(|(_, b, _)| *b == bit).map(|(n, _, _)| *n)
}

pub fn scope_label(bit: u32) -> Option<&'static str> {
    SCOPE_NAMES.iter().find(|(_, b, _)| *b == bit).map(|(_, _, l)| *l)
}

pub fn parse_scope(name: &str) -> Option<u32> {
    SCOPE_NAMES
        .iter()
        .find(|(n, _, _)| n.eq_ignore_ascii_case(name.trim()))
        .map(|(_, b, _)| *b)
}

pub fn scope_list(bits: u32) -> Vec<&'static str> {
    SCOPE_NAMES
        .iter()
        .filter(|(_, b, _)| bits & *b == *b)
        .map(|(n, _, _)| *n)
        .collect()
}

pub fn has_scope(granted: u32, needed: u32) -> bool {
    needed != 0 && granted & needed == needed
}

/// Mass mentions are never granted to bots. There is no scope that turns this on.
pub fn is_mass_mention(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.split_whitespace().any(|w| {
        let t = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '@');
        t == "@everyone" || t == "@here"
    }) || lower.contains("@everyone") || lower.contains("@here")
}

pub fn deny_mass_mention(text: &str) -> Result<()> {
    if is_mass_mention(text) {
        Err(Error::protocol("bots cannot mass-mention"))
    } else {
        Ok(())
    }
}

// ---- size caps (abuse protection) ----

pub const MAX_CARD_TITLE: usize = 256;
pub const MAX_CARD_DESC: usize = 4096;
pub const MAX_CARD_FIELDS: usize = 25;
pub const MAX_FIELD_NAME: usize = 256;
pub const MAX_FIELD_VALUE: usize = 1024;
pub const MAX_CARDS: usize = 10;
pub const MAX_ACTION_ROWS: usize = 5;
pub const MAX_BUTTONS_PER_ROW: usize = 5;
pub const MAX_SELECT_OPTIONS: usize = 25;
pub const MAX_ACTION_ID: usize = 100;
pub const MAX_COMMAND_NAME: usize = 32;
pub const MAX_COMMANDS: usize = 100;
pub const MAX_OPTIONS: usize = 25;
pub const MAX_RICH_TEXT: usize = 4000;
pub const MAX_FORM_FIELDS: usize = 5;
pub const MAX_FOOTER: usize = 2048;

// ---- registered commands ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum OptionType {
    String = 1,
    Integer = 2,
    Boolean = 3,
    User = 4,
    Room = 5,
    Number = 6,
    Attachment = 7,
}

impl OptionType {
    pub fn from_u8(v: u8) -> Result<Self> {
        match v {
            1 => Ok(Self::String),
            2 => Ok(Self::Integer),
            3 => Ok(Self::Boolean),
            4 => Ok(Self::User),
            5 => Ok(Self::Room),
            6 => Ok(Self::Number),
            7 => Ok(Self::Attachment),
            other => Err(Error::protocol(format!("unknown option type {other}"))),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandChoice {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandOption {
    pub typ: OptionType,
    pub name: String,
    pub description: String,
    pub required: bool,
    pub autocomplete: bool,
    pub choices: Vec<CommandChoice>,
    pub min_length: Option<u32>,
    pub max_length: Option<u32>,
}

impl CommandOption {
    pub fn string(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            typ: OptionType::String,
            name: name.into(),
            description: description.into(),
            required: false,
            autocomplete: false,
            choices: Vec::new(),
            min_length: None,
            max_length: None,
        }
    }

    pub fn integer(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            typ: OptionType::Integer,
            name: name.into(),
            description: description.into(),
            required: false,
            autocomplete: false,
            choices: Vec::new(),
            min_length: None,
            max_length: None,
        }
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    pub fn autocomplete(mut self) -> Self {
        self.autocomplete = true;
        self
    }
}

/// A command the bot registers with the space. People run it from the command picker or by typing a prefix (`/`, `!`, `?`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegisteredCommand {
    pub name: String,
    pub description: String,
    pub options: Vec<CommandOption>,
    /// Role id that may run this command; 0 means every member with view/send.
    pub default_min_role: u32,
    /// Extra permission bit required of the caller (0 = none).
    pub required_perm: u32,
    /// If set, only this room may run the command (0 = any).
    pub room_id: u32,
}

impl RegisteredCommand {
    pub fn new(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            options: Vec::new(),
            default_min_role: 0,
            required_perm: 0,
            room_id: 0,
        }
    }

    pub fn option(mut self, opt: CommandOption) -> Self {
        self.options.push(opt);
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandSet {
    pub bot_fingerprint: String,
    pub commands: Vec<RegisteredCommand>,
}

// ---- cards and components ----

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct CardField {
    pub name: String,
    pub value: String,
    pub inline: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct CardFooter {
    pub text: String,
    pub icon_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Card {
    pub title: String,
    pub description: String,
    pub url: String,
    /// RGB in the low 24 bits; `None` means no color bar.
    pub color: Option<u32>,
    pub fields: Vec<CardField>,
    pub footer: Option<CardFooter>,
    pub image_url: String,
    pub thumbnail_url: String,
}

impl Card {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn title(mut self, v: impl Into<String>) -> Self {
        self.title = v.into();
        self
    }
    pub fn description(mut self, v: impl Into<String>) -> Self {
        self.description = v.into();
        self
    }
    pub fn color(mut self, rgb: u32) -> Self {
        self.color = Some(rgb & 0x00FF_FFFF);
        self
    }
    pub fn field(mut self, name: impl Into<String>, value: impl Into<String>, inline: bool) -> Self {
        self.fields.push(CardField {
            name: name.into(),
            value: value.into(),
            inline,
        });
        self
    }
    pub fn footer(mut self, text: impl Into<String>) -> Self {
        self.footer = Some(CardFooter {
            text: text.into(),
            icon_url: String::new(),
        });
        self
    }
    pub fn image(mut self, url: impl Into<String>) -> Self {
        self.image_url = url.into();
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ButtonStyle {
    Primary = 1,
    Secondary = 2,
    Success = 3,
    Danger = 4,
    Link = 5,
}

impl ButtonStyle {
    pub fn from_u8(v: u8) -> Result<Self> {
        match v {
            1 => Ok(Self::Primary),
            2 => Ok(Self::Secondary),
            3 => Ok(Self::Success),
            4 => Ok(Self::Danger),
            5 => Ok(Self::Link),
            other => Err(Error::protocol(format!("unknown button style {other}"))),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Button {
    pub style: ButtonStyle,
    pub label: String,
    pub action_id: String,
    pub url: String,
    pub disabled: bool,
    /// If set, clicking opens this form instead of a plain callback.
    pub form: Option<Form>,
}

impl Button {
    pub fn new(style: ButtonStyle, label: impl Into<String>, action_id: impl Into<String>) -> Self {
        Self {
            style,
            label: label.into(),
            action_id: action_id.into(),
            url: String::new(),
            disabled: false,
            form: None,
        }
    }
    pub fn primary(label: impl Into<String>, action_id: impl Into<String>) -> Self {
        Self::new(ButtonStyle::Primary, label, action_id)
    }
    pub fn secondary(label: impl Into<String>, action_id: impl Into<String>) -> Self {
        Self::new(ButtonStyle::Secondary, label, action_id)
    }
    pub fn success(label: impl Into<String>, action_id: impl Into<String>) -> Self {
        Self::new(ButtonStyle::Success, label, action_id)
    }
    pub fn danger(label: impl Into<String>, action_id: impl Into<String>) -> Self {
        Self::new(ButtonStyle::Danger, label, action_id)
    }
    pub fn link(label: impl Into<String>, url: impl Into<String>) -> Self {
        let mut b = Self::new(ButtonStyle::Link, label, "");
        b.url = url.into();
        b
    }
    pub fn opens_form(mut self, form: Form) -> Self {
        self.form = Some(form);
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectOption {
    pub label: String,
    pub value: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectMenu {
    pub action_id: String,
    pub placeholder: String,
    pub min_values: u8,
    pub max_values: u8,
    pub options: Vec<SelectOption>,
    pub disabled: bool,
}

impl SelectMenu {
    pub fn new(action_id: impl Into<String>, placeholder: impl Into<String>) -> Self {
        Self {
            action_id: action_id.into(),
            placeholder: placeholder.into(),
            min_values: 1,
            max_values: 1,
            options: Vec::new(),
            disabled: false,
        }
    }
    pub fn option(
        mut self,
        label: impl Into<String>,
        value: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        self.options.push(SelectOption {
            label: label.into(),
            value: value.into(),
            description: description.into(),
        });
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormField {
    pub action_id: String,
    pub label: String,
    pub placeholder: String,
    pub required: bool,
    pub paragraph: bool,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub action_id: String,
    pub title: String,
    pub fields: Vec<FormField>,
}

impl Form {
    pub fn new(action_id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            action_id: action_id.into(),
            title: title.into(),
            fields: Vec::new(),
        }
    }
    pub fn field(mut self, field: FormField) -> Self {
        self.fields.push(field);
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Component {
    Button(Button),
    Select(SelectMenu),
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ComponentRow {
    pub components: Vec<Component>,
}

impl ComponentRow {
    pub fn buttons(buttons: Vec<Button>) -> Self {
        Self {
            components: buttons.into_iter().map(Component::Button).collect(),
        }
    }
    pub fn select(menu: SelectMenu) -> Self {
        Self {
            components: vec![Component::Select(menu)],
        }
    }
}

// ---- rich messages, reactions, callbacks ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RichMessage {
    pub id: MessageId,
    pub ts: u64,
    pub room_id: u32,
    pub text: String,
    pub cards: Vec<Card>,
    pub components: Vec<ComponentRow>,
    pub reply_to: Option<MessageId>,
    pub thread_id: Option<MessageId>,
    pub mentions: Vec<String>,
    pub mention_all: bool,
    /// Display hint only: other members' honest clients hide it. The group can still decrypt it.
    pub hidden: bool,
    /// If this message is a reply to a callback, the callback id.
    pub callback_id: Option<CallbackId>,
}

impl RichMessage {
    pub fn new(room_id: u32, text: impl Into<String>) -> Result<Self> {
        Ok(Self {
            id: new_id()?,
            ts: unix_millis(),
            room_id,
            text: text.into(),
            cards: Vec::new(),
            components: Vec::new(),
            reply_to: None,
            thread_id: None,
            mentions: Vec::new(),
            mention_all: false,
            hidden: false,
            callback_id: None,
        })
    }

    pub fn card(mut self, e: Card) -> Self {
        self.cards.push(e);
        self
    }
    pub fn row(mut self, row: ComponentRow) -> Self {
        self.components.push(row);
        self
    }
    pub fn reply_to(mut self, id: MessageId) -> Self {
        self.reply_to = Some(id);
        self
    }
    pub fn in_thread(mut self, id: MessageId) -> Self {
        self.thread_id = Some(id);
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum CallbackKind {
    Command = 1,
    Button = 2,
    Select = 3,
    Form = 4,
    Suggest = 5,
}

impl CallbackKind {
    pub fn from_u8(v: u8) -> Result<Self> {
        match v {
            1 => Ok(Self::Command),
            2 => Ok(Self::Button),
            3 => Ok(Self::Select),
            4 => Ok(Self::Form),
            5 => Ok(Self::Suggest),
            other => Err(Error::protocol(format!("unknown callback kind {other}"))),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandValue {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Callback {
    pub id: CallbackId,
    pub kind: CallbackKind,
    pub room_id: u32,
    pub message_id: Option<MessageId>,
    /// Registered command name, or empty for components.
    pub command: String,
    pub action_id: String,
    pub values: Vec<String>,
    pub options: Vec<CommandValue>,
    /// For suggestions: the option currently being typed.
    pub focused: String,
}

impl Callback {
    pub fn command(room_id: u32, command: impl Into<String>) -> Result<Self> {
        Ok(Self {
            id: new_id()?,
            kind: CallbackKind::Command,
            room_id,
            message_id: None,
            command: command.into(),
            action_id: String::new(),
            values: Vec::new(),
            options: Vec::new(),
            focused: String::new(),
        })
    }

    pub fn option(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.options.push(CommandValue {
            name: name.into(),
            value: value.into(),
        });
        self
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.options
            .iter()
            .find(|o| o.name == name)
            .map(|o| o.value.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestions {
    pub callback_id: CallbackId,
    pub choices: Vec<CommandChoice>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReactionOp {
    pub message_id: MessageId,
    pub room_id: u32,
    /// A short emoji or custom name (`:ship:`).
    pub emoji: String,
    pub add: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReactionCount {
    pub emoji: String,
    pub count: u32,
    pub me: bool,
    pub users: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageEdit {
    pub id: MessageId,
    pub room_id: u32,
    pub text: String,
    pub cards: Vec<Card>,
    pub components: Vec<ComponentRow>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageDelete {
    pub id: MessageId,
    pub room_id: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum PresenceStatus {
    Online = 1,
    Idle = 2,
    Dnd = 3,
    Offline = 4,
}

impl PresenceStatus {
    pub fn from_u8(v: u8) -> Result<Self> {
        match v {
            1 => Ok(Self::Online),
            2 => Ok(Self::Idle),
            3 => Ok(Self::Dnd),
            4 => Ok(Self::Offline),
            other => Err(Error::protocol(format!("unknown presence {other}"))),
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::Idle => "idle",
            Self::Dnd => "dnd",
            Self::Offline => "offline",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresenceUpdate {
    pub status: PresenceStatus,
    pub activity: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BotPayload {
    Rich(RichMessage),
    Callback(Callback),
    Suggestions(Suggestions),
    Commands(CommandSet),
    Reaction(ReactionOp),
    Edit(MessageEdit),
    Delete(MessageDelete),
    Presence(PresenceUpdate),
}

// ---- events delivered to bots and interested clients ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceState {
    pub leaf: u32,
    pub fingerprint: String,
    pub room_id: u32,
    pub speaking: bool,
    pub muted: bool,
    pub deafened: bool,
}

#[derive(Clone, Debug)]
pub enum BotEvent {
    Ready,
    MessageCreate(ChatMessage),
    /// An edit, with who sent it: only a message's own author may change it.
    MessageEdit {
        edit: MessageEdit,
        fingerprint: String,
    },
    /// A delete, with who sent it: the author, or someone who may remove members.
    MessageDelete {
        del: MessageDelete,
        fingerprint: String,
    },
    ReactionAdd {
        op: ReactionOp,
        fingerprint: String,
        pseudonym: String,
    },
    ReactionRemove {
        op: ReactionOp,
        fingerprint: String,
        pseudonym: String,
    },
    Callback(Callback),
    Suggestions(Suggestions),
    /// A bot's slash commands, with which bot: each bot's list replaces
    /// only its own, never another bot's.
    Commands {
        set: CommandSet,
        fingerprint: String,
    },
    MemberJoin {
        leaf: u32,
        pseudonym: String,
        fingerprint: String,
        is_bot: bool,
    },
    MemberLeave {
        leaf: u32,
        fingerprint: String,
    },
    RoomCreate {
        id: u32,
        name: String,
    },
    RoomUpdate {
        id: u32,
        name: String,
    },
    RoomDelete {
        id: u32,
    },
    VoiceState(VoiceState),
    Presence {
        fingerprint: String,
        update: PresenceUpdate,
    },
    Reconnecting {
        attempt: u32,
        wait_ms: u64,
    },
    Reconnected,
}

// ---- mentions ----

/// Mentions in text: `@everyone`, `@Name`, or `<@fingerprint>`.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Mentions {
    pub everyone: bool,
    pub fingerprints: Vec<String>,
    pub names: Vec<String>,
}

pub fn parse_mentions(text: &str) -> Mentions {
    let mut m = Mentions::default();
    if text.split_whitespace().any(|w| {
        let t = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '@');
        t.eq_ignore_ascii_case("@everyone") || t.eq_ignore_ascii_case("@here")
    }) || text.contains("@everyone")
        || text.contains("@here")
    {
        m.everyone = true;
    }
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' && i + 2 < bytes.len() && bytes[i + 1] == b'@' {
            if let Some(end) = text[i + 2..].find('>') {
                let fp = &text[i + 2..i + 2 + end];
                if !fp.is_empty() && !m.fingerprints.iter().any(|s| s == fp) {
                    m.fingerprints.push(fp.to_string());
                }
                i += 3 + end;
                continue;
            }
        }
        if bytes[i] == b'@' {
            let rest = &text[i + 1..];
            let name: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
                .collect();
            if !name.is_empty()
                && !name.eq_ignore_ascii_case("everyone")
                && !name.eq_ignore_ascii_case("here")
                && !m.names.iter().any(|s| s == &name)
            {
                m.names.push(name.clone());
            }
            i += 1 + name.len();
            continue;
        }
        i += 1;
    }
    m
}

// ---- validation ----

pub fn validate_rich(msg: &RichMessage) -> Result<()> {
    deny_mass_mention(&msg.text)?;
    if msg.mention_all {
        return Err(Error::protocol("bots cannot mass-mention"));
    }
    if msg.text.len() > MAX_RICH_TEXT {
        return Err(Error::protocol("message text is too long"));
    }
    if msg.cards.len() > MAX_CARDS {
        return Err(Error::protocol("too many cards"));
    }
    if msg.components.len() > MAX_ACTION_ROWS {
        return Err(Error::protocol("too many action rows"));
    }
    for e in &msg.cards {
        validate_card(e)?;
    }
    for row in &msg.components {
        validate_row(row)?;
    }
    Ok(())
}

/// The limits a rich message has, for its replacement: an edit carries the
/// same text, cards and rows, and must not get round them.
pub fn validate_edit(e: &MessageEdit) -> Result<()> {
    deny_mass_mention(&e.text)?;
    if e.text.len() > MAX_RICH_TEXT {
        return Err(Error::protocol("message text is too long"));
    }
    if e.cards.len() > MAX_CARDS {
        return Err(Error::protocol("too many cards"));
    }
    if e.components.len() > MAX_ACTION_ROWS {
        return Err(Error::protocol("too many action rows"));
    }
    for c in &e.cards {
        validate_card(c)?;
    }
    for row in &e.components {
        validate_row(row)?;
    }
    Ok(())
}

pub fn validate_card(e: &Card) -> Result<()> {
    if e.title.len() > MAX_CARD_TITLE {
        return Err(Error::protocol("card title is too long"));
    }
    if e.description.len() > MAX_CARD_DESC {
        return Err(Error::protocol("card description is too long"));
    }
    if e.fields.len() > MAX_CARD_FIELDS {
        return Err(Error::protocol("too many card fields"));
    }
    for f in &e.fields {
        if f.name.len() > MAX_FIELD_NAME || f.value.len() > MAX_FIELD_VALUE {
            return Err(Error::protocol("card field is too long"));
        }
    }
    if let Some(ft) = &e.footer {
        if ft.text.len() > MAX_FOOTER {
            return Err(Error::protocol("card footer is too long"));
        }
    }
    Ok(())
}

pub fn validate_row(row: &ComponentRow) -> Result<()> {
    if row.components.is_empty() || row.components.len() > MAX_BUTTONS_PER_ROW {
        return Err(Error::protocol("invalid action row size"));
    }
    let has_select = row
        .components
        .iter()
        .any(|c| matches!(c, Component::Select(_)));
    if has_select && row.components.len() != 1 {
        return Err(Error::protocol("a select menu must be the only item in its row"));
    }
    for c in &row.components {
        match c {
            Component::Button(b) => {
                if b.action_id.len() > MAX_ACTION_ID {
                    return Err(Error::protocol("button action_id is too long"));
                }
                if b.style == ButtonStyle::Link && b.url.is_empty() {
                    return Err(Error::protocol("link button needs a url"));
                }
                if b.style != ButtonStyle::Link && b.action_id.is_empty() {
                    return Err(Error::protocol("button needs a action_id"));
                }
                if let Some(m) = &b.form {
                    if m.fields.len() > MAX_FORM_FIELDS || m.action_id.len() > MAX_ACTION_ID {
                        return Err(Error::protocol("form is too large"));
                    }
                }
            }
            Component::Select(s) => {
                if s.action_id.len() > MAX_ACTION_ID {
                    return Err(Error::protocol("select action_id is too long"));
                }
                if s.options.is_empty() || s.options.len() > MAX_SELECT_OPTIONS {
                    return Err(Error::protocol("invalid select option count"));
                }
            }
        }
    }
    Ok(())
}

pub fn validate_command_set(set: &CommandSet) -> Result<()> {
    if set.commands.len() > MAX_COMMANDS {
        return Err(Error::protocol("too many registered commands"));
    }
    let mut names = HashMap::new();
    for c in &set.commands {
        if c.name.is_empty()
            || c.name.len() > MAX_COMMAND_NAME
            || !c
                .name
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-')
        {
            return Err(Error::protocol("invalid command name"));
        }
        if names.insert(c.name.clone(), ()).is_some() {
            return Err(Error::protocol("duplicate command name"));
        }
        if c.options.len() > MAX_OPTIONS {
            return Err(Error::protocol("too many command options"));
        }
        for o in &c.options {
            if o.name.is_empty() || o.name.len() > MAX_COMMAND_NAME {
                return Err(Error::protocol("invalid command option name"));
            }
        }
    }
    Ok(())
}

// ---- rate limiter ----

/// Keys that are not already in the map are dropped, oldest first, past this.
const RATE_BUCKET_CAP: usize = 4096;

/// Token-bucket limiter used on the host (per leaf) and in the SDK (local).
#[derive(Clone, Debug)]
pub struct RateLimiter {
    capacity: f64,
    refill_per_sec: f64,
    buckets: HashMap<String, (f64, Instant)>,
}

impl RateLimiter {
    pub fn new(capacity: f64, refill_per_sec: f64) -> Self {
        Self {
            capacity,
            refill_per_sec,
            buckets: HashMap::new(),
        }
    }

    /// Default host limiter: 8 messages/sec, burst 16.
    pub fn host_default() -> Self {
        Self::new(16.0, 8.0)
    }

    /// Stricter bucket for command and component callbacks.
    pub fn callbacks() -> Self {
        Self::new(8.0, 4.0)
    }

    pub fn client_default() -> Self {
        Self::new(12.0, 6.0)
    }

    /// Forget a key's bucket (its owner is gone; whoever is given the key
    /// next starts fresh, not with what they left).
    pub fn forget(&mut self, key: &str) {
        self.buckets.remove(key);
    }

    /// Returns true if the action is allowed and consumes one token.
    pub fn allow(&mut self, key: &str) -> bool {
        self.allow_n(key, 1.0)
    }

    pub fn allow_n(&mut self, key: &str, cost: f64) -> bool {
        let now = Instant::now();
        let existing = self.buckets.get(key).copied();
        if existing.is_none() && self.buckets.len() >= RATE_BUCKET_CAP {
            if let Some(stale) = self
                .buckets
                .iter()
                .min_by_key(|(_, (_, last))| *last)
                .map(|(k, _)| k.clone())
            {
                self.buckets.remove(&stale);
            }
        }
        let (tokens, last) = existing.unwrap_or((self.capacity, now));
        let elapsed = now.saturating_duration_since(last).as_secs_f64();
        let filled = (tokens + elapsed * self.refill_per_sec).min(self.capacity);
        if filled < cost {
            self.buckets.insert(key.to_string(), (filled, now));
            false
        } else {
            self.buckets.insert(key.to_string(), (filled - cost, now));
            true
        }
    }
}

// ---- wire encode / decode (inner body, after typetag+ts) ----

fn put_bytes(buf: &mut Vec<u8>, data: &[u8]) {
    buf.extend_from_slice(&(data.len() as u32).to_be_bytes());
    buf.extend_from_slice(data);
}

fn put_str(buf: &mut Vec<u8>, s: &str) {
    put_bytes(buf, s.as_bytes());
}

fn take_bytes<'a>(data: &'a [u8], pos: &mut usize) -> Result<&'a [u8]> {
    if *pos + 4 > data.len() {
        return Err(Error::protocol("truncated bot payload"));
    }
    let n = u32::from_be_bytes(data[*pos..*pos + 4].try_into().unwrap()) as usize;
    *pos += 4;
    if *pos + n > data.len() {
        return Err(Error::protocol("truncated bot payload body"));
    }
    let s = &data[*pos..*pos + n];
    *pos += n;
    Ok(s)
}

fn take_str(data: &[u8], pos: &mut usize) -> Result<String> {
    String::from_utf8(take_bytes(data, pos)?.to_vec())
        .map_err(|_| Error::protocol("bot payload is not utf-8"))
}

fn take_u8(data: &[u8], pos: &mut usize) -> Result<u8> {
    if *pos >= data.len() {
        return Err(Error::protocol("truncated bot payload"));
    }
    let v = data[*pos];
    *pos += 1;
    Ok(v)
}

fn take_u32(data: &[u8], pos: &mut usize) -> Result<u32> {
    if *pos + 4 > data.len() {
        return Err(Error::protocol("truncated bot payload"));
    }
    let v = u32::from_be_bytes(data[*pos..*pos + 4].try_into().unwrap());
    *pos += 4;
    Ok(v)
}

fn take_u64(data: &[u8], pos: &mut usize) -> Result<u64> {
    if *pos + 8 > data.len() {
        return Err(Error::protocol("truncated bot payload"));
    }
    let v = u64::from_be_bytes(data[*pos..*pos + 8].try_into().unwrap());
    *pos += 8;
    Ok(v)
}

fn take_id(data: &[u8], pos: &mut usize) -> Result<MessageId> {
    if *pos + 16 > data.len() {
        return Err(Error::protocol("truncated message id"));
    }
    let mut id = [0u8; 16];
    id.copy_from_slice(&data[*pos..*pos + 16]);
    *pos += 16;
    Ok(id)
}

fn put_opt_id(buf: &mut Vec<u8>, id: &Option<MessageId>) {
    match id {
        Some(id) => {
            buf.push(1);
            buf.extend_from_slice(id);
        }
        None => buf.push(0),
    }
}

fn take_opt_id(data: &[u8], pos: &mut usize) -> Result<Option<MessageId>> {
    match take_u8(data, pos)? {
        0 => Ok(None),
        1 => Ok(Some(take_id(data, pos)?)),
        _ => Err(Error::protocol("invalid optional id flag")),
    }
}

fn encode_card(buf: &mut Vec<u8>, e: &Card) {
    put_str(buf, &e.title);
    put_str(buf, &e.description);
    put_str(buf, &e.url);
    match e.color {
        Some(c) => {
            buf.push(1);
            buf.extend_from_slice(&c.to_be_bytes());
        }
        None => buf.push(0),
    }
    buf.extend_from_slice(&(e.fields.len() as u32).to_be_bytes());
    for f in &e.fields {
        put_str(buf, &f.name);
        put_str(buf, &f.value);
        buf.push(if f.inline { 1 } else { 0 });
    }
    match &e.footer {
        Some(ft) => {
            buf.push(1);
            put_str(buf, &ft.text);
            put_str(buf, &ft.icon_url);
        }
        None => buf.push(0),
    }
    put_str(buf, &e.image_url);
    put_str(buf, &e.thumbnail_url);
}

fn decode_card(data: &[u8], pos: &mut usize) -> Result<Card> {
    let title = take_str(data, pos)?;
    let description = take_str(data, pos)?;
    let url = take_str(data, pos)?;
    let color = match take_u8(data, pos)? {
        0 => None,
        1 => Some(take_u32(data, pos)?),
        _ => return Err(Error::protocol("invalid card color flag")),
    };
    let n = take_u32(data, pos)? as usize;
    if n > MAX_CARD_FIELDS {
        return Err(Error::protocol("too many card fields"));
    }
    let mut fields = Vec::with_capacity(n);
    for _ in 0..n {
        fields.push(CardField {
            name: take_str(data, pos)?,
            value: take_str(data, pos)?,
            inline: take_u8(data, pos)? != 0,
        });
    }
    let footer = match take_u8(data, pos)? {
        0 => None,
        1 => Some(CardFooter {
            text: take_str(data, pos)?,
            icon_url: take_str(data, pos)?,
        }),
        _ => return Err(Error::protocol("invalid footer flag")),
    };
    Ok(Card {
        title,
        description,
        url,
        color,
        fields,
        footer,
        image_url: take_str(data, pos)?,
        thumbnail_url: take_str(data, pos)?,
    })
}

fn encode_form(buf: &mut Vec<u8>, m: &Form) {
    put_str(buf, &m.action_id);
    put_str(buf, &m.title);
    buf.extend_from_slice(&(m.fields.len() as u32).to_be_bytes());
    for f in &m.fields {
        put_str(buf, &f.action_id);
        put_str(buf, &f.label);
        put_str(buf, &f.placeholder);
        buf.push(if f.required { 1 } else { 0 });
        buf.push(if f.paragraph { 1 } else { 0 });
        put_str(buf, &f.value);
    }
}

fn decode_form(data: &[u8], pos: &mut usize) -> Result<Form> {
    let action_id = take_str(data, pos)?;
    let title = take_str(data, pos)?;
    let n = take_u32(data, pos)? as usize;
    if n > MAX_FORM_FIELDS {
        return Err(Error::protocol("too many form fields"));
    }
    let mut fields = Vec::with_capacity(n);
    for _ in 0..n {
        fields.push(FormField {
            action_id: take_str(data, pos)?,
            label: take_str(data, pos)?,
            placeholder: take_str(data, pos)?,
            required: take_u8(data, pos)? != 0,
            paragraph: take_u8(data, pos)? != 0,
            value: take_str(data, pos)?,
        });
    }
    Ok(Form {
        action_id,
        title,
        fields,
    })
}

fn encode_component(buf: &mut Vec<u8>, c: &Component) {
    match c {
        Component::Button(b) => {
            buf.push(1);
            buf.push(b.style as u8);
            put_str(buf, &b.label);
            put_str(buf, &b.action_id);
            put_str(buf, &b.url);
            buf.push(if b.disabled { 1 } else { 0 });
            match &b.form {
                Some(m) => {
                    buf.push(1);
                    encode_form(buf, m);
                }
                None => buf.push(0),
            }
        }
        Component::Select(s) => {
            buf.push(2);
            put_str(buf, &s.action_id);
            put_str(buf, &s.placeholder);
            buf.push(s.min_values);
            buf.push(s.max_values);
            buf.push(if s.disabled { 1 } else { 0 });
            buf.extend_from_slice(&(s.options.len() as u32).to_be_bytes());
            for o in &s.options {
                put_str(buf, &o.label);
                put_str(buf, &o.value);
                put_str(buf, &o.description);
            }
        }
    }
}

fn decode_component(data: &[u8], pos: &mut usize) -> Result<Component> {
    match take_u8(data, pos)? {
        1 => {
            let style = ButtonStyle::from_u8(take_u8(data, pos)?)?;
            let label = take_str(data, pos)?;
            let action_id = take_str(data, pos)?;
            let url = take_str(data, pos)?;
            let disabled = take_u8(data, pos)? != 0;
            let form = match take_u8(data, pos)? {
                0 => None,
                1 => Some(decode_form(data, pos)?),
                _ => return Err(Error::protocol("invalid form flag")),
            };
            Ok(Component::Button(Button {
                style,
                label,
                action_id,
                url,
                disabled,
                form,
            }))
        }
        2 => {
            let action_id = take_str(data, pos)?;
            let placeholder = take_str(data, pos)?;
            let min_values = take_u8(data, pos)?;
            let max_values = take_u8(data, pos)?;
            let disabled = take_u8(data, pos)? != 0;
            let n = take_u32(data, pos)? as usize;
            if n > MAX_SELECT_OPTIONS {
                return Err(Error::protocol("too many select options"));
            }
            let mut options = Vec::with_capacity(n);
            for _ in 0..n {
                options.push(SelectOption {
                    label: take_str(data, pos)?,
                    value: take_str(data, pos)?,
                    description: take_str(data, pos)?,
                });
            }
            Ok(Component::Select(SelectMenu {
                action_id,
                placeholder,
                min_values,
                max_values,
                options,
                disabled,
            }))
        }
        other => Err(Error::protocol(format!("unknown component type {other}"))),
    }
}

fn encode_rows(buf: &mut Vec<u8>, rows: &[ComponentRow]) {
    buf.extend_from_slice(&(rows.len() as u32).to_be_bytes());
    for row in rows {
        buf.extend_from_slice(&(row.components.len() as u32).to_be_bytes());
        for c in &row.components {
            encode_component(buf, c);
        }
    }
}

fn decode_rows(data: &[u8], pos: &mut usize) -> Result<Vec<ComponentRow>> {
    let n = take_u32(data, pos)? as usize;
    if n > MAX_ACTION_ROWS {
        return Err(Error::protocol("too many action rows"));
    }
    let mut rows = Vec::with_capacity(n);
    for _ in 0..n {
        let m = take_u32(data, pos)? as usize;
        if m > MAX_BUTTONS_PER_ROW {
            return Err(Error::protocol("too many components in a row"));
        }
        let mut components = Vec::with_capacity(m);
        for _ in 0..m {
            components.push(decode_component(data, pos)?);
        }
        rows.push(ComponentRow { components });
    }
    Ok(rows)
}

fn encode_cards(buf: &mut Vec<u8>, cards: &[Card]) {
    buf.extend_from_slice(&(cards.len() as u32).to_be_bytes());
    for e in cards {
        encode_card(buf, e);
    }
}

fn decode_cards(data: &[u8], pos: &mut usize) -> Result<Vec<Card>> {
    let n = take_u32(data, pos)? as usize;
    if n > MAX_CARDS {
        return Err(Error::protocol("too many cards"));
    }
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(decode_card(data, pos)?);
    }
    Ok(out)
}

fn encode_command(buf: &mut Vec<u8>, c: &RegisteredCommand) {
    put_str(buf, &c.name);
    put_str(buf, &c.description);
    buf.extend_from_slice(&c.default_min_role.to_be_bytes());
    buf.extend_from_slice(&c.required_perm.to_be_bytes());
    buf.extend_from_slice(&c.room_id.to_be_bytes());
    buf.extend_from_slice(&(c.options.len() as u32).to_be_bytes());
    for o in &c.options {
        buf.push(o.typ as u8);
        put_str(buf, &o.name);
        put_str(buf, &o.description);
        buf.push(if o.required { 1 } else { 0 });
        buf.push(if o.autocomplete { 1 } else { 0 });
        buf.extend_from_slice(&(o.choices.len() as u32).to_be_bytes());
        for ch in &o.choices {
            put_str(buf, &ch.name);
            put_str(buf, &ch.value);
        }
        match o.min_length {
            Some(v) => {
                buf.push(1);
                buf.extend_from_slice(&v.to_be_bytes());
            }
            None => buf.push(0),
        }
        match o.max_length {
            Some(v) => {
                buf.push(1);
                buf.extend_from_slice(&v.to_be_bytes());
            }
            None => buf.push(0),
        }
    }
}

fn decode_command(data: &[u8], pos: &mut usize) -> Result<RegisteredCommand> {
    let name = take_str(data, pos)?;
    let description = take_str(data, pos)?;
    let default_min_role = take_u32(data, pos)?;
    let required_perm = take_u32(data, pos)?;
    let room_id = take_u32(data, pos)?;
    let n = take_u32(data, pos)? as usize;
    if n > MAX_OPTIONS {
        return Err(Error::protocol("too many command options"));
    }
    let mut options = Vec::with_capacity(n);
    for _ in 0..n {
        let typ = OptionType::from_u8(take_u8(data, pos)?)?;
        let oname = take_str(data, pos)?;
        let odesc = take_str(data, pos)?;
        let required = take_u8(data, pos)? != 0;
        let autocomplete = take_u8(data, pos)? != 0;
        let cn = crate::protocol::cap_count(take_u32(data, pos)?, data.len().saturating_sub(*pos), 4, 4096)?;
        let mut choices = Vec::with_capacity(cn);
        for _ in 0..cn {
            choices.push(CommandChoice {
                name: take_str(data, pos)?,
                value: take_str(data, pos)?,
            });
        }
        let min_length = match take_u8(data, pos)? {
            0 => None,
            1 => Some(take_u32(data, pos)?),
            _ => return Err(Error::protocol("invalid min_length flag")),
        };
        let max_length = match take_u8(data, pos)? {
            0 => None,
            1 => Some(take_u32(data, pos)?),
            _ => return Err(Error::protocol("invalid max_length flag")),
        };
        options.push(CommandOption {
            typ,
            name: oname,
            description: odesc,
            required,
            autocomplete,
            choices,
            min_length,
            max_length,
        });
    }
    Ok(RegisteredCommand {
        name,
        description,
        options,
        default_min_role,
        required_perm,
        room_id,
    })
}

/// Encode a bot payload body (kind + fields). The caller wraps it in FSCH.
pub fn encode_bot_body(payload: &BotPayload) -> Result<Vec<u8>> {
    let mut p = Vec::new();
    match payload {
        BotPayload::Rich(m) => {
            validate_rich(m)?;
            p.push(BOT_RICH);
            p.extend_from_slice(&m.id);
            p.extend_from_slice(&m.ts.to_be_bytes());
            p.extend_from_slice(&m.room_id.to_be_bytes());
            put_str(&mut p, &m.text);
            encode_cards(&mut p, &m.cards);
            encode_rows(&mut p, &m.components);
            put_opt_id(&mut p, &m.reply_to);
            put_opt_id(&mut p, &m.thread_id);
            p.extend_from_slice(&(m.mentions.len() as u32).to_be_bytes());
            for fp in &m.mentions {
                put_str(&mut p, fp);
            }
            p.push(if m.mention_all { 1 } else { 0 });
            p.push(if m.hidden { 1 } else { 0 });
            put_opt_id(&mut p, &m.callback_id);
        }
        BotPayload::Callback(i) => {
            p.push(BOT_CALLBACK);
            p.extend_from_slice(&i.id);
            p.push(i.kind as u8);
            p.extend_from_slice(&i.room_id.to_be_bytes());
            put_opt_id(&mut p, &i.message_id);
            put_str(&mut p, &i.command);
            put_str(&mut p, &i.action_id);
            p.extend_from_slice(&(i.values.len() as u32).to_be_bytes());
            for v in &i.values {
                put_str(&mut p, v);
            }
            p.extend_from_slice(&(i.options.len() as u32).to_be_bytes());
            for o in &i.options {
                put_str(&mut p, &o.name);
                put_str(&mut p, &o.value);
            }
            put_str(&mut p, &i.focused);
        }
        BotPayload::Suggestions(a) => {
            p.push(BOT_SUGGESTIONS);
            p.extend_from_slice(&a.callback_id);
            p.extend_from_slice(&(a.choices.len() as u32).to_be_bytes());
            for c in &a.choices {
                put_str(&mut p, &c.name);
                put_str(&mut p, &c.value);
            }
        }
        BotPayload::Commands(set) => {
            validate_command_set(set)?;
            p.push(BOT_COMMANDS);
            put_str(&mut p, &set.bot_fingerprint);
            p.extend_from_slice(&(set.commands.len() as u32).to_be_bytes());
            for c in &set.commands {
                encode_command(&mut p, c);
            }
        }
        BotPayload::Reaction(r) => {
            if r.emoji.is_empty() || r.emoji.len() > 64 {
                return Err(Error::protocol("invalid emoji"));
            }
            p.push(BOT_REACTION);
            p.extend_from_slice(&r.message_id);
            p.extend_from_slice(&r.room_id.to_be_bytes());
            put_str(&mut p, &r.emoji);
            p.push(if r.add { 1 } else { 0 });
        }
        BotPayload::Edit(e) => {
            validate_edit(e)?;
            for em in &e.cards {
                validate_card(em)?;
            }
            for row in &e.components {
                validate_row(row)?;
            }
            p.push(BOT_EDIT);
            p.extend_from_slice(&e.id);
            p.extend_from_slice(&e.room_id.to_be_bytes());
            put_str(&mut p, &e.text);
            encode_cards(&mut p, &e.cards);
            encode_rows(&mut p, &e.components);
        }
        BotPayload::Delete(d) => {
            p.push(BOT_DELETE);
            p.extend_from_slice(&d.id);
            p.extend_from_slice(&d.room_id.to_be_bytes());
        }
        BotPayload::Presence(u) => {
            p.push(BOT_PRESENCE);
            p.push(u.status as u8);
            put_str(&mut p, &u.activity);
        }
    }
    Ok(p)
}

pub fn decode_bot_body(data: &[u8]) -> Result<BotPayload> {
    if data.is_empty() {
        return Err(Error::protocol("empty bot payload"));
    }
    let mut pos = 0usize;
    let kind = take_u8(data, &mut pos)?;
    match kind {
        BOT_RICH => {
            let id = take_id(data, &mut pos)?;
            let ts = take_u64(data, &mut pos)?;
            let room_id = take_u32(data, &mut pos)?;
            let text = take_str(data, &mut pos)?;
            let cards = decode_cards(data, &mut pos)?;
            let components = decode_rows(data, &mut pos)?;
            let reply_to = take_opt_id(data, &mut pos)?;
            let thread_id = take_opt_id(data, &mut pos)?;
            let n = crate::protocol::cap_count(take_u32(data, &mut pos)?, data.len().saturating_sub(pos), 4, 4096)?;
            let mut mentions = Vec::with_capacity(n);
            for _ in 0..n {
                mentions.push(take_str(data, &mut pos)?);
            }
            let mention_all = take_u8(data, &mut pos)? != 0;
            let hidden = take_u8(data, &mut pos)? != 0;
            let callback_id = take_opt_id(data, &mut pos)?;
            let msg = RichMessage {
                id,
                ts,
                room_id,
                text,
                cards,
                components,
                reply_to,
                thread_id,
                mentions,
                mention_all,
                hidden,
                callback_id,
            };
            validate_rich(&msg)?;
            Ok(BotPayload::Rich(msg))
        }
        BOT_CALLBACK => {
            let id = take_id(data, &mut pos)?;
            let kind = CallbackKind::from_u8(take_u8(data, &mut pos)?)?;
            let room_id = take_u32(data, &mut pos)?;
            let message_id = take_opt_id(data, &mut pos)?;
            let command = take_str(data, &mut pos)?;
            let action_id = take_str(data, &mut pos)?;
            let n = crate::protocol::cap_count(take_u32(data, &mut pos)?, data.len().saturating_sub(pos), 4, 4096)?;
            let mut values = Vec::with_capacity(n);
            for _ in 0..n {
                values.push(take_str(data, &mut pos)?);
            }
            let n = crate::protocol::cap_count(take_u32(data, &mut pos)?, data.len().saturating_sub(pos), 4, 4096)?;
            let mut options = Vec::with_capacity(n);
            for _ in 0..n {
                options.push(CommandValue {
                    name: take_str(data, &mut pos)?,
                    value: take_str(data, &mut pos)?,
                });
            }
            let focused = take_str(data, &mut pos)?;
            Ok(BotPayload::Callback(Callback {
                id,
                kind,
                room_id,
                message_id,
                command,
                action_id,
                values,
                options,
                focused,
            }))
        }
        BOT_SUGGESTIONS => {
            let callback_id = take_id(data, &mut pos)?;
            let n = take_u32(data, &mut pos)? as usize;
            if n > 25 {
                return Err(Error::protocol("too many suggestion choices"));
            }
            let mut choices = Vec::with_capacity(n);
            for _ in 0..n {
                choices.push(CommandChoice {
                    name: take_str(data, &mut pos)?,
                    value: take_str(data, &mut pos)?,
                });
            }
            Ok(BotPayload::Suggestions(Suggestions {
                callback_id,
                choices,
            }))
        }
        BOT_COMMANDS => {
            let bot_fingerprint = take_str(data, &mut pos)?;
            let n = take_u32(data, &mut pos)? as usize;
            if n > MAX_COMMANDS {
                return Err(Error::protocol("too many registered commands"));
            }
            let mut commands = Vec::with_capacity(n);
            for _ in 0..n {
                commands.push(decode_command(data, &mut pos)?);
            }
            let set = CommandSet {
                bot_fingerprint,
                commands,
            };
            validate_command_set(&set)?;
            Ok(BotPayload::Commands(set))
        }
        BOT_REACTION => {
            let message_id = take_id(data, &mut pos)?;
            let room_id = take_u32(data, &mut pos)?;
            let emoji = take_str(data, &mut pos)?;
            let add = take_u8(data, &mut pos)? != 0;
            Ok(BotPayload::Reaction(ReactionOp {
                message_id,
                room_id,
                emoji,
                add,
            }))
        }
        BOT_EDIT => {
            let id = take_id(data, &mut pos)?;
            let room_id = take_u32(data, &mut pos)?;
            let text = take_str(data, &mut pos)?;
            let cards = decode_cards(data, &mut pos)?;
            let components = decode_rows(data, &mut pos)?;
            let edit = MessageEdit {
                id,
                room_id,
                text,
                cards,
                components,
            };
            validate_edit(&edit)?;
            Ok(BotPayload::Edit(edit))
        }
        BOT_DELETE => {
            let id = take_id(data, &mut pos)?;
            let room_id = take_u32(data, &mut pos)?;
            Ok(BotPayload::Delete(MessageDelete { id, room_id }))
        }
        BOT_PRESENCE => {
            let status = PresenceStatus::from_u8(take_u8(data, &mut pos)?)?;
            let activity = take_str(data, &mut pos)?;
            Ok(BotPayload::Presence(PresenceUpdate { status, activity }))
        }
        other => Err(Error::protocol(format!("unknown bot payload kind {other}"))),
    }
}

/// Which bot scope (if any) a payload requires of a bot sender.
/// Human senders are not checked against scopes.
pub fn required_scope(payload: &BotPayload) -> Option<u32> {
    match payload {
        BotPayload::Rich(_)
        | BotPayload::Commands(_)
        | BotPayload::Reaction(_)
        | BotPayload::Presence(_) => Some(SCOPE_CHAT),
        BotPayload::Callback(_) | BotPayload::Suggestions(_) => None,
        BotPayload::Edit(_) => Some(SCOPE_CHAT),
        BotPayload::Delete(_) => Some(SCOPE_MODERATE),
    }
}

/// Edit/delete of the bot's own message only needs chat; deleting someone
/// else's needs moderate. The host applies that distinction with the sender id.
pub fn required_scope_for_edit(own_message: bool) -> u32 {
    if own_message {
        SCOPE_CHAT
    } else {
        SCOPE_MODERATE
    }
}

/// Room id a payload is associated with, when there is one.
pub fn payload_room(payload: &BotPayload) -> Option<u32> {
    match payload {
        BotPayload::Rich(m) => Some(m.room_id),
        BotPayload::Callback(i) => Some(i.room_id),
        BotPayload::Reaction(r) => Some(r.room_id),
        BotPayload::Edit(e) => Some(e.room_id),
        BotPayload::Delete(d) => Some(d.room_id),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rich_roundtrip() {
        let msg = RichMessage::new(1, "hello")
            .unwrap()
            .card(
                Card::new()
                    .title("Poll")
                    .description("Pick one")
                    .color(0x5B8DEF)
                    .field("Yes", "0", true)
                    .footer("FreeSpeak"),
            )
            .row(ComponentRow::buttons(vec![
                Button::success("Yes", "vote_yes"),
                Button::danger("No", "vote_no"),
            ]));
        let body = encode_bot_body(&BotPayload::Rich(msg.clone())).unwrap();
        match decode_bot_body(&body).unwrap() {
            BotPayload::Rich(back) => {
                assert_eq!(back.text, "hello");
                assert_eq!(back.cards[0].title, "Poll");
                assert_eq!(back.cards[0].color, Some(0x5B8DEF));
                assert_eq!(back.components.len(), 1);
            }
            other => panic!("wrong variant: {other:?}"),
        }
    }

    #[test]
    fn command_set_roundtrip_and_validation() {
        let set = CommandSet {
            bot_fingerprint: "abcd".into(),
            commands: vec![RegisteredCommand::new("roll", "Roll dice").option(
                CommandOption::string("spec", "NdM").required().autocomplete(),
            )],
        };
        let body = encode_bot_body(&BotPayload::Commands(set.clone())).unwrap();
        match decode_bot_body(&body).unwrap() {
            BotPayload::Commands(back) => {
                assert_eq!(back.commands[0].name, "roll");
                assert!(back.commands[0].options[0].autocomplete);
            }
            _ => panic!("wrong variant"),
        }
        let bad = CommandSet {
            bot_fingerprint: "x".into(),
            commands: vec![RegisteredCommand::new("BAD NAME", "no")],
        };
        assert!(validate_command_set(&bad).is_err());
    }

    #[test]
    fn mentions_parse() {
        let m = parse_mentions("hi @everyone and <@deadbeef> and @Bob!");
        assert!(m.everyone);
        assert_eq!(m.fingerprints, vec!["deadbeef".to_string()]);
        assert_eq!(m.names, vec!["Bob".to_string()]);
    }

    #[test]
    fn rate_limiter_blocks_burst() {
        let mut r = RateLimiter::new(3.0, 0.0);
        assert!(r.allow("a"));
        assert!(r.allow("a"));
        assert!(r.allow("a"));
        assert!(!r.allow("a"));
        assert!(r.allow("b"));
    }

    #[test]
    fn rate_limiter_drops_the_oldest_bucket() {
        let mut r = RateLimiter::new(16.0, 8.0);
        assert!(r.allow("k0"));
        std::thread::sleep(std::time::Duration::from_millis(20));
        for i in 1..RATE_BUCKET_CAP {
            assert!(r.allow(&format!("k{i}")));
        }
        assert_eq!(r.buckets.len(), RATE_BUCKET_CAP);
        assert!(r.allow("fresh"));
        assert!(!r.buckets.contains_key("k0"));
        assert!(r.buckets.contains_key("fresh"));
        assert_eq!(r.buckets.len(), RATE_BUCKET_CAP);
        assert!(r.allow("k1"));
        assert!(r.buckets.contains_key("k1"));
        assert_eq!(r.buckets.len(), RATE_BUCKET_CAP);
    }

    #[test]
    fn card_cap_rejected() {
        let mut e = Card::new().title("t");
        e.fields = (0..30)
            .map(|i| CardField {
                name: format!("f{i}"),
                value: "v".into(),
                inline: false,
            })
            .collect();
        assert!(validate_card(&e).is_err());
    }

    #[test]
    fn legacy_ids_are_stable() {
        let a = legacy_message_id(3, 100, 1, "hi");
        let b = legacy_message_id(3, 100, 1, "hi");
        let c = legacy_message_id(3, 100, 1, "ho");
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn scopes_are_denied_by_default() {
        assert_eq!(SCOPE_DEFAULT, 0);
        assert!(!has_scope(SCOPE_DEFAULT, SCOPE_CHAT));
        assert!(has_scope(SCOPE_CHAT, SCOPE_CHAT));
        assert!(!has_scope(SCOPE_CHAT, SCOPE_DM));
    }

    #[test]
    fn bots_cannot_mass_mention() {
        assert!(deny_mass_mention("hello @everyone").is_err());
        assert!(deny_mass_mention("hi there").is_ok());
        let mut msg = RichMessage::new(1, "hello @here").unwrap();
        assert!(validate_rich(&msg).is_err());
        msg.text = "hello".into();
        msg.mention_all = true;
        assert!(validate_rich(&msg).is_err());
    }
}

/// A chat line as the host and devices hand it to the UI.
#[derive(Clone, Debug, Default)]
pub struct ChatMessage {
    pub sender_leaf: u32,
    pub pseudonym: String,
    pub fingerprint: String,
    pub text: String,
    pub room_id: u32,
    /// Present for structured bot (or human) cards, buttons, and replies.
    pub rich: Option<Box<RichMessage>>,
    /// From the signed MLS credential, not from the display name.
    pub is_bot: bool,
    /// Sender timestamp from the wire, in milliseconds. 0 when unknown.
    pub ts: u64,
    /// What a reaction points at. All zero when the line has no id.
    pub msg_id: MessageId,
    /// Art source of a sticker that is not built in. `text` holds its `:name:`.
    pub sticker: Option<String>,
    /// It names this member (protocol 3: the sealed header says so and the
    /// text agrees).
    pub mention: bool,
    /// Sealed under a key this device does not hold yet: shown as waiting
    /// for a key, and sent again under the same id once it opens.
    pub locked: bool,
}

/// A rate limit per member, kept in an array indexed by member id. Member
/// ids are small, given by the host and never reused, so nothing is evicted:
/// a flood from many members cannot reset anyone's limit, and a lookup is
/// one index, never a scan.
#[derive(Clone, Debug)]
pub struct SlotLimiter {
    capacity: f32,
    refill_per_sec: f32,
    /// (tokens, last refill in ms since `epoch`); grows to the highest id seen.
    slots: Vec<(f32, u32)>,
    epoch: Instant,
}

/// Highest member id a [`SlotLimiter`] keeps a slot for (the roster's own cap).
pub const SLOT_LIMIT_MAX_ID: u32 = 1 << 20;

impl SlotLimiter {
    pub fn new(capacity: f64, refill_per_sec: f64) -> Self {
        Self { capacity: capacity as f32, refill_per_sec: refill_per_sec as f32, slots: Vec::new(), epoch: Instant::now() }
    }

    /// Returns true if member `id` may act now, and counts it.
    pub fn allow(&mut self, id: u32) -> bool {
        self.allow_at(id, Instant::now())
    }

    fn allow_at(&mut self, id: u32, now: Instant) -> bool {
        if id >= SLOT_LIMIT_MAX_ID {
            return false;
        }
        let i = id as usize;
        if self.slots.len() <= i {
            self.slots.resize(i + 1, (self.capacity, 0));
        }
        let now_ms = now.saturating_duration_since(self.epoch).as_millis().min(u32::MAX as u128) as u32;
        let (tokens, last) = self.slots[i];
        let elapsed = now_ms.saturating_sub(last) as f32 / 1000.0;
        let filled = (tokens + elapsed * self.refill_per_sec).min(self.capacity);
        let ok = filled >= 1.0;
        self.slots[i] = (if ok { filled - 1.0 } else { filled }, now_ms);
        ok
    }

    /// Reset member `id`'s bucket to full (when the member is removed).
    pub fn forget(&mut self, id: u32) {
        if let Some(s) = self.slots.get_mut(id as usize) {
            *s = (self.capacity, 0);
        }
    }
}

#[cfg(test)]
mod slot_tests {
    use super::*;

    #[test]
    fn each_member_has_their_own_bucket_and_a_crowd_resets_nobody() {
        let mut l = SlotLimiter::new(3.0, 1.0);
        let t0 = Instant::now();
        let at = |ms| t0 + std::time::Duration::from_millis(ms);
        assert!((0..3).all(|_| l.allow_at(7, at(0))));
        assert!(!l.allow_at(7, at(0)), "7 used its burst");
        // Ten thousand others act; 7 is still limited.
        for id in 100..10_100 {
            l.allow_at(id, at(10));
        }
        assert!(!l.allow_at(7, at(20)));
        assert!(l.allow_at(7, at(1100)), "a token back after a second");
        assert!(!l.allow_at(SLOT_LIMIT_MAX_ID, at(0)), "ids past the cap are refused, not stored");
    }
}
