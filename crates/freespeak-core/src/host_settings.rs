//! Host-side settings for a space or node. Every behaviour a host can change
//! lives here. Crypto invariants are not included — they are read-only and
//! documented in [`crate::crypto_info`].

use std::path::Path;

use crate::error::{Error, Result};
use crate::links::LinkPreviewMode;
use crate::node::NodeKind;
use crate::rooms::{self, RoomKind, SpaceRoom};
use crate::storage::atomic_write;
use crate::transfer::{DEFAULT_HOST_MAX_BYTES, DEFAULT_KEEP_BYTES, DEFAULT_KEEP_DAYS};

/// Default for [`HostSettings::max_connections`].
pub const DEFAULT_MAX_CONNECTIONS: u32 = 20_000;
/// Fewest connections a host may be set to hold: room for members beside
/// the people still joining ([`crate::host::MAX_UNAUTH_CONNS`]).
pub const MIN_MAX_CONNECTIONS: u32 = 32;
/// Most a host may be set to hold.
pub const MAX_MAX_CONNECTIONS: u32 = 1_000_000;

/// Each node can publish two compact files. At 64 nodes their combined base64
/// fits within half of an 8 MiB frame, leaving space for the rest of the policy.
pub const MAX_NODE_MEDIA_BYTES: usize = 24 * 1024;
pub const MAX_NODE_MEDIA_ENCODED: usize = MAX_NODE_MEDIA_BYTES / 3 * 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NodeTheme {
    #[default]
    Default,
    Off,
    Tidepool,
    Observatory,
    Workshop,
    File,
}

impl NodeTheme {
    pub const ALL: [Self; 5] = [Self::Default, Self::Off, Self::Tidepool, Self::Observatory, Self::Workshop];

    pub fn id(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Off => "off",
            Self::Tidepool => "tidepool",
            Self::Observatory => "observatory",
            Self::Workshop => "workshop",
            Self::File => "file",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        if id == "file" { return Some(Self::File); }
        Self::ALL.into_iter().find(|theme| theme.id() == id)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NodeThemes {
    pub background: NodeTheme,
    pub sound: NodeTheme,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostSettings {
    pub node: NodeKind,
    pub bind: String,
    pub advertise: String,
    pub invite_ttl_secs: u64,
    pub invite_max_uses: u32,
    pub max_members: u32,
    /// Up to this many members, a device gets the whole member list when it
    /// signs in; past it, only the host and itself, and it asks for others as
    /// it meets them and pages through the list (a large space).
    pub full_roster_up_to: u32,
    /// Most new members a minute, for the whole space (0: no limit). A
    /// leaked invite cannot fill the space in moments.
    pub joins_per_minute: u32,
    /// Most new members a minute through any one invite (0: no limit).
    pub invite_joins_per_minute: u32,
    /// Most connections the host holds at once, members and people joining
    /// together. Each costs a little memory, not a thread.
    pub max_connections: u32,
    /// Whether members may share their screen in this space.
    pub screenshare_enabled: bool,
    /// Most a single share may send, in kilobits a second.
    pub screen_max_kbps: u32,
    /// 0 = unlimited.
    pub max_attachment_bytes: u64,
    /// Most bytes of members' files the host keeps, one member a quarter of
    /// it (0 = no limit). Past it, new files are refused until old ones go.
    pub received_files_max_bytes: u64,
    /// Most bytes of nodes' files, sealed, the host keeps for people who were away or join
    /// later, one member a quarter of it (0 = no limit). Past it, the oldest go.
    pub kept_files_max_bytes: u64,
    /// Days the host keeps a file members sent (0 = until removed by hand).
    pub received_files_days: u32,
    /// Days of chat log to keep. 0 = keep everything.
    pub retention_days: u32,
    pub voice_bitrate: u32,
    pub gif_search_allowed: bool,
    pub link_previews_allowed: bool,
    /// Host bots may make web requests (only to the hosts each one lists).
    pub bot_web: bool,
    /// ...including to this computer and the network it is on (a game
    /// server on the same machine, say). Off: a bot cannot be used to look
    /// around the host's own network.
    pub bot_web_local: bool,
    pub scan_policy: ScanPolicy,
    pub game_files_enabled: bool,
    pub members_can_invite: bool,
    pub members_can_publish_game: bool,
    /// Members may add text or voice rooms. The host always can.
    pub members_can_create_rooms: bool,
    /// Members may rename, reorder, set voice limits, and delete non-default rooms.
    pub members_can_edit_rooms: bool,
    /// A short note shown on the hub's Home page.
    pub welcome_note: String,
    /// Public starting nodes suggested on Home. Zero means no suggestion.
    pub welcome_text_room: u32,
    pub welcome_voice_room: u32,
    pub log_connections: bool,
    pub log_level: String,
    /// Ask the router to forward the host's port (UPnP or NAT-PMP), so
    /// people outside this network can join without touching the router.
    /// Off by default: the app turns it on with friends over the internet,
    /// `freespeak-server` for a space it starts (unless `--no-router`).
    pub open_router_port: bool,
    /// Friends over the internet: this hub goes through the app's own relay
    /// (one port for all the hubs this app hosts). Off: this network only.
    pub relay_here: bool,
    /// A relay (`host:port`) the host stays reachable through when nobody
    /// can reach it directly: carrier NAT, mobile networks, firewalls.
    /// Empty: no relay. See `relay.rs`; the relay cannot read anything.
    pub relay: String,
    /// The space's theme (docs/design/themes.md): a built-in theme's id,
    /// `custom:<id>` for a package from the host's themes folder (with
    /// `theme_sha256` and the rest below), or empty for none.
    pub theme: String,
    /// The host's square rail icon, normalized to a small PNG before publishing.
    pub hub_icon: Vec<u8>,
    /// Empty for no roaming resident, "theme" for the local companion, or a resident ID.
    pub hub_mascot: String,
    /// Four 64px cells for members without the custom resident installed.
    pub hub_mascot_sheet: Vec<u8>,
    /// A custom theme's package: its SHA-256 (64 hex digits), size in bytes,
    /// name, author, version and theme API, as the host announces them.
    /// Members fetch the package from the host and check the hash and size
    /// before reading it. Older members ignore these keys.
    pub theme_sha256: String,
    pub theme_size: u64,
    pub theme_name: String,
    pub theme_author: String,
    pub theme_version: String,
    pub theme_api: u32,
    /// Art the host gave rooms in the theme (room id, the theme's art id):
    /// a house for this room, a fire for that one.
    pub theme_room_art: Vec<(u32, String)>,
    /// RGB accents for text and voice nodes, keyed by node id.
    pub node_colours: std::collections::BTreeMap<u32, u32>,
    /// Compact media shared with the whole hub, keyed by room and layer (true for artwork).
    pub node_media: std::collections::BTreeMap<(u32, bool), std::sync::Arc<str>>,
    pub node_themes: std::collections::BTreeMap<u32, NodeThemes>,
    /// How firmly members get it.
    pub theme_policy: ThemePolicy,
    /// Under Required, a member whose device cannot run the theme still joins,
    /// with Traditional. Off keeps them out.
    pub theme_fallback: bool,
    /// The host's own member reads every room (protocol 3): on for a hub
    /// run from the desktop app, off for `freespeak-server`, which then holds
    /// no room key unless a room is opened to one of its bots. Members are
    /// shown this.
    pub host_reads: bool,
    /// Rooms opened to bots, as (room, bot's member id). A bot reads a room
    /// only where it is opened to it, and only from then on; members see the
    /// list.
    pub room_bots: Vec<(u32, u32)>,
    pub rooms: Vec<SpaceRoom>,
    pub roles: crate::roles::RoleState,
}

/// How a space's theme reaches its members.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemePolicy {
    /// Members keep their own theme.
    Off,
    /// Members see the space's theme and may set it aside for their own.
    #[default]
    Optional,
    /// Members see the space's theme; the theme switch is hidden in the space.
    Required,
}

impl ThemePolicy {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" => Self::Off,
            "required" => Self::Required,
            _ => Self::Optional,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Optional => "optional",
            Self::Required => "required",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScanPolicy {
    #[default]
    Optional,
    Off,
    Requested,
}

impl ScanPolicy {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" => Self::Off,
            "requested" | "required" => Self::Requested,
            _ => Self::Optional,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Optional => "optional",
            Self::Off => "off",
            Self::Requested => "requested",
        }
    }
}

impl Default for HostSettings {
    fn default() -> Self {
        Self {
            node: NodeKind::Combined,
            bind: format!("0.0.0.0:{}", crate::net::DEFAULT_PORT),
            advertise: String::new(),
            invite_ttl_secs: 7 * 24 * 3600,
            invite_max_uses: 8,
            max_members: 0,
            full_roster_up_to: 2000,
            joins_per_minute: 60,
            invite_joins_per_minute: 20,
            max_connections: DEFAULT_MAX_CONNECTIONS,
            screenshare_enabled: true,
            screen_max_kbps: 12_000,
            max_attachment_bytes: DEFAULT_HOST_MAX_BYTES,
            received_files_max_bytes: DEFAULT_KEEP_BYTES,
            kept_files_max_bytes: DEFAULT_KEEP_BYTES,
            received_files_days: DEFAULT_KEEP_DAYS,
            retention_days: 0,
            voice_bitrate: 24_000,
            gif_search_allowed: false,
            link_previews_allowed: true,
            bot_web: true,
            bot_web_local: false,
            scan_policy: ScanPolicy::Optional,
            game_files_enabled: false,
            members_can_invite: false,
            members_can_publish_game: false,
            members_can_create_rooms: false,
            members_can_edit_rooms: false,
            welcome_note: String::new(),
            welcome_text_room: 0,
            welcome_voice_room: 0,
            log_connections: false,
            log_level: "info".into(),
            // Nothing is opened to the internet unless the host asks for it.
            open_router_port: false,
            relay_here: false,
            relay: String::new(),
            theme: String::new(),
            hub_icon: Vec::new(),
            hub_mascot: String::new(),
            hub_mascot_sheet: Vec::new(),
            theme_sha256: String::new(),
            theme_size: 0,
            theme_name: String::new(),
            theme_author: String::new(),
            theme_version: String::new(),
            theme_api: 0,
            theme_room_art: Vec::new(),
            node_colours: Default::default(),
            node_media: Default::default(),
            node_themes: Default::default(),
            theme_policy: ThemePolicy::Optional,
            theme_fallback: true,
            host_reads: true,
            room_bots: Vec::new(),
            rooms: rooms::default_rooms(NodeKind::Combined),
            roles: crate::roles::RoleState::default(),
        }
    }
}

impl HostSettings {
    /// The settings value zero means unlimited for new member invites.
    pub fn member_invite_max_uses(&self) -> u32 {
        match self.invite_max_uses {
            0 => u32::MAX,
            limit => limit,
        }
    }

    pub fn for_node(node: NodeKind) -> Self {
        Self {
            node,
            game_files_enabled: node.allows_game_files(),
            max_attachment_bytes: DEFAULT_HOST_MAX_BYTES,
            rooms: rooms::default_rooms(node),
            ..Self::default()
        }
    }

    pub fn ensure_rooms(&mut self) {
        rooms::ensure_default_rooms(&mut self.rooms, self.node);
        self.node_colours.retain(|id, _| self.rooms.iter().any(|room| room.id == *id));
        self.node_media.retain(|(id, _), _| self.rooms.iter().any(|room| room.id == *id));
        self.node_themes.retain(|id, _| self.rooms.iter().any(|room| room.id == *id));
    }

    /// Keep the Simple-view member checkboxes in sync with Member role bits.
    pub fn sync_member_shortcuts(&mut self) {
        use crate::roles::{PERM_CREATE_ROOMS, PERM_INVITE, PERM_MANAGE_ROOMS, ROLE_MEMBER};
        if let Some(m) = self.roles.role_mut(ROLE_MEMBER) {
            if self.members_can_create_rooms {
                m.permissions |= PERM_CREATE_ROOMS;
            } else {
                m.permissions &= !PERM_CREATE_ROOMS;
            }
            if self.members_can_edit_rooms {
                m.permissions |= PERM_MANAGE_ROOMS;
            } else {
                m.permissions &= !PERM_MANAGE_ROOMS;
            }
            if self.members_can_invite {
                m.permissions |= PERM_INVITE;
            } else {
                m.permissions &= !PERM_INVITE;
            }
        }
    }

    pub fn pull_member_shortcuts(&mut self) {
        use crate::roles::{PERM_CREATE_ROOMS, PERM_INVITE, PERM_MANAGE_ROOMS, ROLE_MEMBER};
        let p = self
            .roles
            .role(ROLE_MEMBER)
            .map(|r| r.permissions)
            .unwrap_or(0);
        self.members_can_create_rooms = p & PERM_CREATE_ROOMS != 0;
        self.members_can_edit_rooms = p & PERM_MANAGE_ROOMS != 0;
        self.members_can_invite = p & PERM_INVITE != 0;
    }

    /// A suggestion is part of the shared host policy and may name only a node
    /// that every role can see and, for voice, join.
    pub fn can_recommend(&self, room: &SpaceRoom) -> bool {
        use crate::roles::{PERM_JOIN, PERM_VIEW};
        let required = match room.kind {
            RoomKind::Text => PERM_VIEW,
            RoomKind::Voice => PERM_VIEW | PERM_JOIN,
        };
        !room.private && self.roles.roles.iter().all(|role| {
            self.roles.effective_for_role(role.id, Some(room.id)) & required == required
        })
    }

    pub fn recommended_room(&self, kind: RoomKind) -> Option<&SpaceRoom> {
        let id = match kind {
            RoomKind::Text => self.welcome_text_room,
            RoomKind::Voice => self.welcome_voice_room,
        };
        self.room(id).filter(|room| id != 0 && room.kind == kind && self.can_recommend(room))
    }

    /// A deleted or newly restricted node must never regain the recommendation
    /// automatically, even if its ID is reused or it later becomes public again.
    pub(crate) fn clear_ineligible_recommendations(&mut self) -> bool {
        let before = (self.welcome_text_room, self.welcome_voice_room);
        self.welcome_text_room = self.recommended_room(RoomKind::Text).map_or(0, |r| r.id);
        self.welcome_voice_room = self.recommended_room(RoomKind::Voice).map_or(0, |r| r.id);
        before != (self.welcome_text_room, self.welcome_voice_room)
    }

    pub fn set_welcome_note(&mut self, note: &str) {
        self.welcome_note = shown_line(note, 240);
    }

    pub fn room(&self, id: u32) -> Option<&SpaceRoom> {
        self.rooms.iter().find(|r| r.id == id)
    }

    /// The bots a room is opened to.
    pub fn bots_of(&self, room: u32) -> Vec<u32> {
        self.room_bots.iter().filter(|(r, _)| *r == room).map(|(_, b)| *b).collect()
    }

    pub fn open_to_bot(&mut self, room: u32, bot: u32, on: bool) {
        self.room_bots.retain(|e| *e != (room, bot));
        if on && self.room_bots.len() < 4096 {
            self.room_bots.push((room, bot));
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)?;
        Ok(Self::parse(&text))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        atomic_write(path, self.to_text().as_bytes())
            .map_err(|e| Error::storage(format!("host settings: {e}")))
    }

    pub fn parse(text: &str) -> Self {
        let mut s = Self::default();
        // Files from before 0.3.0 have no version: their roles predate the
        // Delete messages permission.
        let mut listed_rooms = false;
        let mut perm_version = 2u32;
        // Start empty so a file with no room keys gets defaults for the
        // parsed node type (chat vs speak vs combined), not Combined's pair.
        s.rooms.clear();
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let k = k.trim();
            let v = unquote(v.trim());
            match k {
                "perm_version" => perm_version = v.parse().unwrap_or(2),
                "node" => {
                    if let Ok(n) = NodeKind::parse(&v) {
                        s.node = n;
                    }
                }
                "bind" => s.bind = v,
                "advertise" => s.advertise = v,
                "invite_ttl_secs" => s.invite_ttl_secs = v.parse().unwrap_or(s.invite_ttl_secs),
                "invite_max_uses" => s.invite_max_uses = v.parse().unwrap_or(s.invite_max_uses),
                "max_members" => s.max_members = v.parse().unwrap_or(0),
                "joins_per_minute" => s.joins_per_minute = v.parse().unwrap_or(s.joins_per_minute),
                "full_roster_up_to" => s.full_roster_up_to = v.parse().unwrap_or(s.full_roster_up_to),
                "invite_joins_per_minute" => s.invite_joins_per_minute = v.parse().unwrap_or(s.invite_joins_per_minute),
                "max_connections" => {
                    s.max_connections = v.parse::<u32>().unwrap_or(DEFAULT_MAX_CONNECTIONS).clamp(MIN_MAX_CONNECTIONS, MAX_MAX_CONNECTIONS)
                }
                "screenshare_enabled" => s.screenshare_enabled = parse_bool(&v),
                "screen_max_kbps" => s.screen_max_kbps = v.parse::<u32>().unwrap_or(s.screen_max_kbps).clamp(250, 200_000),
                "max_attachment_bytes" => {
                    s.max_attachment_bytes = v.parse().unwrap_or(s.max_attachment_bytes)
                }
                "received_files_max_bytes" => s.received_files_max_bytes = v.parse().unwrap_or(s.received_files_max_bytes),
                "kept_files_max_bytes" => s.kept_files_max_bytes = v.parse().unwrap_or(s.kept_files_max_bytes),
                "received_files_days" => s.received_files_days = v.parse().unwrap_or(s.received_files_days),
                "retention_days" => s.retention_days = v.parse().unwrap_or(0),
                "voice_bitrate" => s.voice_bitrate = v.parse().unwrap_or(24_000),
                "gif_search_allowed" => s.gif_search_allowed = parse_bool(&v),
                "link_previews_allowed" => s.link_previews_allowed = parse_bool(&v),
                "bot_web" => s.bot_web = parse_bool(&v),
                "bot_web_local" => s.bot_web_local = parse_bool(&v),
                "scan_policy" => s.scan_policy = ScanPolicy::parse(&v),
                "game_files_enabled" => s.game_files_enabled = parse_bool(&v),
                "members_can_invite" => s.members_can_invite = parse_bool(&v),
                "members_can_publish_game" => s.members_can_publish_game = parse_bool(&v),
                "members_can_create_rooms" => s.members_can_create_rooms = parse_bool(&v),
                "members_can_edit_rooms" => s.members_can_edit_rooms = parse_bool(&v),
                "welcome_note" => s.set_welcome_note(&v),
                "welcome_text_room" => s.welcome_text_room = v.parse().unwrap_or_default(),
                "welcome_voice_room" => s.welcome_voice_room = v.parse().unwrap_or_default(),
                "log_connections" => s.log_connections = parse_bool(&v),
                "open_router_port" => s.open_router_port = parse_bool(&v),
                "relay_here" => s.relay_here = parse_bool(&v),
                "relay" => s.relay = v,
                "theme" => s.theme = v,
                "theme_sha256" => s.theme_sha256 = if crate::theme_pkg::is_sha_hex(&v) { v } else { String::new() },
                "theme_size" => s.theme_size = v.parse().unwrap_or(0),
                // What a member is shown of a host's theme: one short line each.
                "theme_name" => s.theme_name = shown_line(&v, 48),
                "theme_author" => s.theme_author = shown_line(&v, 64),
                "theme_version" => s.theme_version = shown_line(&v, 32),
                "theme_api" => s.theme_api = v.parse().unwrap_or(0),
                "theme_room_art" => {
                    if let Some((id, art)) = v.split_once(',') {
                        let art = art.trim();
                        let ok = !art.is_empty()
                            && art.len() <= 48
                            && art.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
                        if let (Ok(id), true) = (id.trim().parse::<u32>(), ok) {
                            if s.theme_room_art.len() < 512 {
                                s.theme_room_art.retain(|(r, _)| *r != id);
                                s.theme_room_art.push((id, art.to_owned()));
                            }
                        }
                    }
                }
                "node_colour" => {
                    if let Some((id, rgb)) = v.split_once(',') {
                        if let (Ok(id), Ok(colour)) = (id.parse::<u32>(), u32::from_str_radix(rgb, 16)) {
                            if id != 0 && rgb.len() == 6 && rgb.bytes().all(|b| b.is_ascii_hexdigit())
                                && (s.node_colours.len() < rooms::MAX_ROOMS || s.node_colours.contains_key(&id)) {
                                s.node_colours.insert(id, colour);
                            }
                        }
                    }
                }
                "node_image" | "node_chime" => {
                    if let Some((id, encoded)) = v.split_once(',') {
                        if let Ok(id) = id.parse::<u32>() {
                            if id != 0 && !encoded.is_empty() && encoded.len() <= MAX_NODE_MEDIA_ENCODED
                                && s.node_media.len() < rooms::MAX_ROOMS * 2
                                && encoded.bytes().all(|c| c.is_ascii_alphanumeric() || b"+/=".contains(&c)) {
                                s.node_media.insert((id, k == "node_image"), encoded.into());
                            }
                        }
                    }
                }
                "node_theme" => {
                    let mut fields = v.split(',');
                    if let (Some(id), Some(background), Some(sound), None) = (
                        fields.next().and_then(|id| id.parse::<u32>().ok()),
                        fields.next().and_then(NodeTheme::parse),
                        fields.next().and_then(NodeTheme::parse),
                        fields.next(),
                    ) {
                        if id != 0 && (s.node_themes.len() < rooms::MAX_ROOMS || s.node_themes.contains_key(&id)) {
                            s.node_themes.insert(id, NodeThemes { background, sound });
                        }
                    }
                }
                "theme_policy" => s.theme_policy = ThemePolicy::parse(&v),
                "theme_fallback" => s.theme_fallback = parse_bool(&v),
                "hub_mascot" if v.len() <= 64 && v.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) => s.hub_mascot = v,
                "hub_mascot_sheet" => s.hub_mascot_sheet = decode_hub_icon(&v).unwrap_or_default(),
                "hub_icon" => s.hub_icon = decode_hub_icon(&v).unwrap_or_default(),
                "host_reads" => s.host_reads = parse_bool(&v),
                "room_bot" => {
                    if let Some((r, b)) = v.split_once(',') {
                        if let (Ok(r), Ok(b)) = (r.trim().parse::<u32>(), b.trim().parse::<u32>()) {
                            s.open_to_bot(r, b, true);
                        }
                    }
                }
                "log_level" => s.log_level = v,
                "owner_fingerprint" => s.roles.owner_fingerprint = v,
                "role" => parse_role_line(&mut s.roles, &v),
                "assignment" => parse_assignment(&mut s.roles, &v),
                "override" => parse_override(&mut s.roles, &v),
                "banned" => {
                    if !v.is_empty() {
                        let _ = s.roles.ban(v);
                    }
                }
                "muted" => {
                    if !v.is_empty() {
                        let _ = s.roles.set_muted(v, true);
                    }
                }
                "bot" => s.roles.mark_bot(v),
                "bot_scope" => parse_bot_scope(&mut s.roles, &v),
                "room_guest" => {
                    if let Some((r, fp)) = v.split_once(',') {
                        if let Ok(r) = r.trim().parse::<u32>() {
                            s.roles.set_room_guest(r, fp.trim().to_string(), true);
                        }
                    }
                }
                "room_order" => {
                    listed_rooms = true;
                    // filled after the loop from room.* keys; remember order
                    s.rooms.clear();
                    for id in v.split(',') {
                        if let Ok(id) = id.trim().parse::<u32>() {
                            if s.rooms.len() < rooms::MAX_ROOMS && s.rooms.iter().all(|r| r.id != id) {
                                s.rooms.push(SpaceRoom {
                                    id,
                                    name: String::new(),
                                    kind: RoomKind::Text,
                                    max_users: 0,
                                    builtin: false,
                                            private: false,
                                            history: false,
                                            slow_secs: 0,
        });
                            }
                        }
                    }
                }
                k if k.starts_with("room.") => {
                    let rest = &k["room.".len()..];
                    let Some((id_s, field)) = rest.split_once('.') else {
                        continue;
                    };
                    let Ok(id) = id_s.parse::<u32>() else {
                        continue;
                    };
                    if let Some(r) = s.rooms.iter_mut().find(|r| r.id == id) {
                        match field {
                            "name" => r.name = v,
                            "kind" => {
                                if let Ok(knd) = RoomKind::parse(&v) {
                                    r.kind = knd;
                                }
                            }
                            "max" => r.max_users = v.parse().unwrap_or(0),
                            "builtin" => r.builtin = parse_bool(&v),
                            "private" => r.private = parse_bool(&v),
                            "history" => r.history = parse_bool(&v),
                            "slow" => r.slow_secs = v.parse::<u32>().unwrap_or(0).min(crate::rooms::MAX_SLOW_SECS),
                            _ => {}
                        }
                    } else if s.rooms.len() < rooms::MAX_ROOMS {
                        let mut r = SpaceRoom {
                            id,
                            name: String::new(),
                            kind: RoomKind::Text,
                            max_users: 0,
                            builtin: false,
                                    private: false,
                                    history: false,
                                    slow_secs: 0,
        };
                        match field {
                            "name" => r.name = v,
                            "kind" => {
                                if let Ok(knd) = RoomKind::parse(&v) {
                                    r.kind = knd;
                                }
                            }
                            "max" => r.max_users = v.parse().unwrap_or(0),
                            "builtin" => r.builtin = parse_bool(&v),
                            "private" => r.private = parse_bool(&v),
                            "history" => r.history = parse_bool(&v),
                            "slow" => r.slow_secs = v.parse::<u32>().unwrap_or(0).min(crate::rooms::MAX_SLOW_SECS),
                            _ => {}
                        }
                        s.rooms.push(r);
                    }
                }
                _ => {}
            }
        }
        // Drop incomplete room rows, then fill built-in defaults if needed.
        s.rooms.retain(|r| !r.name.is_empty() && r.id != 0);
        s.ensure_rooms();
        // A hub from before nodes were listed: what was said there was said with history off.
        if !listed_rooms {
            s.rooms.iter_mut().for_each(|r| r.history = false);
        }
        if perm_version < 3 {
            upgrade_role_bits(&mut s.roles);
        }
        if perm_version < 4 {
            upgrade_role_bits_v4(&mut s.roles);
        }
        if perm_version < 5 {
            upgrade_role_bits_v5(&mut s.roles);
        }
        if perm_version < 6 {
            upgrade_role_bits_v6(&mut s.roles);
        }
        if perm_version < 7 {
            upgrade_role_bits_v7(&mut s.roles);
        }
        s.clear_ineligible_recommendations();
        s
    }

    pub fn to_text(&self) -> String {
        let mut out = String::from(
            "# FreeSpeak host settings for this hub. Crypto invariants are not here.\n",
        );
        let mut pair = |k: &str, v: &str| {
            out.push_str(&format!("{k}={v}\n"));
        };
        pair("perm_version", "7");
        pair("node", self.node.as_str());
        pair("bind", &self.bind);
        pair("advertise", &self.advertise);
        pair("invite_ttl_secs", &self.invite_ttl_secs.to_string());
        pair("invite_max_uses", &self.invite_max_uses.to_string());
        pair("max_members", &self.max_members.to_string());
        pair("joins_per_minute", &self.joins_per_minute.to_string());
        pair("full_roster_up_to", &self.full_roster_up_to.to_string());
        pair("invite_joins_per_minute", &self.invite_joins_per_minute.to_string());
        pair("max_connections", &self.max_connections.to_string());
        pair("screenshare_enabled", if self.screenshare_enabled { "1" } else { "0" });
        pair("screen_max_kbps", &self.screen_max_kbps.to_string());
        pair(
            "max_attachment_bytes",
            &self.max_attachment_bytes.to_string(),
        );
        pair("received_files_max_bytes", &self.received_files_max_bytes.to_string());
        pair("kept_files_max_bytes", &self.kept_files_max_bytes.to_string());
        pair("received_files_days", &self.received_files_days.to_string());
        pair("retention_days", &self.retention_days.to_string());
        pair("bot_web", if self.bot_web { "1" } else { "0" });
        pair("bot_web_local", if self.bot_web_local { "1" } else { "0" });
        pair("voice_bitrate", &self.voice_bitrate.to_string());
        pair(
            "gif_search_allowed",
            if self.gif_search_allowed { "1" } else { "0" },
        );
        pair(
            "link_previews_allowed",
            if self.link_previews_allowed { "1" } else { "0" },
        );
        pair("scan_policy", self.scan_policy.as_str());
        pair(
            "game_files_enabled",
            if self.game_files_enabled { "1" } else { "0" },
        );
        pair(
            "members_can_invite",
            if self.members_can_invite { "1" } else { "0" },
        );
        pair(
            "members_can_publish_game",
            if self.members_can_publish_game {
                "1"
            } else {
                "0"
            },
        );
        pair(
            "log_connections",
            if self.log_connections { "1" } else { "0" },
        );
        pair("log_level", &self.log_level);
        if !self.welcome_note.is_empty() {
            pair("welcome_note", &format!("\"{}\"", shown_line(&self.welcome_note, 240)));
        }
        if let Some(room) = self.recommended_room(RoomKind::Text) {
            pair("welcome_text_room", &room.id.to_string());
        }
        if let Some(room) = self.recommended_room(RoomKind::Voice) {
            pair("welcome_voice_room", &room.id.to_string());
        }
        pair("open_router_port", if self.open_router_port { "1" } else { "0" });
        pair("relay_here", if self.relay_here { "1" } else { "0" });
        pair("relay", &self.relay);
        pair("theme", &self.theme);
        if !self.theme_sha256.is_empty() {
            pair("theme_sha256", &self.theme_sha256);
            pair("theme_size", &self.theme_size.to_string());
            pair("theme_name", &self.theme_name);
            pair("theme_author", &self.theme_author);
            pair("theme_version", &self.theme_version);
            pair("theme_api", &self.theme_api.to_string());
        }
        for (id, art) in &self.theme_room_art {
            pair("theme_room_art", &format!("{id},{art}"));
        }
        for (id, rgb) in &self.node_colours {
            pair("node_colour", &format!("{id},{rgb:06x}"));
        }
        for ((id, image), encoded) in &self.node_media {
            pair(if *image { "node_image" } else { "node_chime" }, &format!("{id},{encoded}"));
        }
        for (id, theme) in &self.node_themes {
            pair("node_theme", &format!("{id},{},{}", theme.background.id(), theme.sound.id()));
        }
        pair("theme_policy", self.theme_policy.as_str());
        pair("theme_fallback", if self.theme_fallback { "1" } else { "0" });
        if !self.hub_mascot.is_empty() {
            pair("hub_mascot", &self.hub_mascot);
            if !self.hub_mascot_sheet.is_empty() {
                pair("hub_mascot_sheet", &crate::theme_pkg::hex(&self.hub_mascot_sheet));
            }
        }
        if !self.hub_icon.is_empty() {
            pair("hub_icon", &crate::theme_pkg::hex(&self.hub_icon));
        }
        pair("host_reads", if self.host_reads { "1" } else { "0" });
        for (room, bot) in &self.room_bots {
            pair("room_bot", &format!("{room},{bot}"));
        }
        pair(
            "members_can_create_rooms",
            if self.members_can_create_rooms {
                "1"
            } else {
                "0"
            },
        );
        pair(
            "members_can_edit_rooms",
            if self.members_can_edit_rooms {
                "1"
            } else {
                "0"
            },
        );
        let order = self
            .rooms
            .iter()
            .map(|r| r.id.to_string())
            .collect::<Vec<_>>()
            .join(",");
        pair("room_order", &order);
        for r in &self.rooms {
            pair(&format!("room.{}.name", r.id), &r.name);
            pair(&format!("room.{}.kind", r.id), r.kind.as_str());
            pair(&format!("room.{}.max", r.id), &r.max_users.to_string());
            pair(
                &format!("room.{}.builtin", r.id),
                if r.builtin { "1" } else { "0" },
            );
            pair(
                &format!("room.{}.private", r.id),
                if r.private { "1" } else { "0" },
            );
            if r.history {
                pair(&format!("room.{}.history", r.id), "1");
            }
            if r.slow_secs > 0 {
                pair(&format!("room.{}.slow", r.id), &r.slow_secs.to_string());
            }
        }
        if !self.roles.owner_fingerprint.is_empty() {
            pair("owner_fingerprint", &self.roles.owner_fingerprint);
        }
        for r in &self.roles.roles {
            pair(
                "role",
                &format!(
                    "{},{},{},{}",
                    r.id,
                    r.name.replace(',', " "),
                    if r.builtin { 1 } else { 0 },
                    r.permissions
                ),
            );
        }
        for a in self.roles.assignments() {
            pair("assignment", &format!("{},{}", a.fingerprint, a.role_id));
        }
        for o in self.roles.overrides() {
            pair(
                "override",
                &format!(
                    "{},{},{},{}",
                    o.room_id, o.role_id, o.permissions, o.mask
                ),
            );
        }
        for b in self.roles.banned() {
            pair("banned", b);
        }
        for b in self.roles.muted() {
            pair("muted", b);
        }
        for b in self.roles.bots() {
            pair("bot", b);
        }
        for (fp, scopes) in self.roles.bot_scopes() {
            pair("bot_scope", &format!("{fp},{scopes}"));
        }
        for (room, fp) in self.roles.room_guests() {
            pair("room_guest", &format!("{room},{fp}"));
        }
        out
    }

    pub fn allows_preview(&self, mode: LinkPreviewMode) -> bool {
        self.link_previews_allowed && mode != LinkPreviewMode::Off
    }
}

/// Roles saved before 0.3.0: deleting other people's messages came with
/// Kick, so a role that could kick keeps that power under its own switch,
/// and a role that had every permission there was still has every one.
fn upgrade_role_bits(state: &mut crate::roles::RoleState) {
    use crate::roles::{PERM_ALL, PERM_ALL_V2, PERM_KICK, PERM_MANAGE_MESSAGES};
    for r in &mut state.roles {
        if r.permissions & PERM_ALL_V2 == PERM_ALL_V2 {
            r.permissions = PERM_ALL;
        } else if r.permissions & PERM_KICK != 0 {
            r.permissions |= PERM_MANAGE_MESSAGES;
        }
    }
}

/// Roles saved before Assign roles existed: giving people roles came with
/// editing roles, so a role that could edit roles keeps both, and a role
/// that had every permission there was still has every one.
fn upgrade_role_bits_v4(state: &mut crate::roles::RoleState) {
    use crate::roles::{PERM_ALL, PERM_ALL_V3, PERM_ASSIGN_ROLES, PERM_MANAGE_ROLES};
    for r in &mut state.roles {
        if r.permissions & PERM_ALL_V3 == PERM_ALL_V3 {
            r.permissions = PERM_ALL;
        } else if r.permissions & PERM_MANAGE_ROLES != 0 {
            r.permissions |= PERM_ASSIGN_ROLES;
        }
    }
}

/// Roles saved before Home: a role that had every permission there was
/// still has every one (so admins can edit Home); others are given none of
/// the Home permissions until the host chooses.
/// Roles saved before Write bot scripts: a role with every permission there
/// was keeps every one.
fn upgrade_role_bits_v6(state: &mut crate::roles::RoleState) {
    use crate::roles::{PERM_ALL, PERM_ALL_V5};
    for r in &mut state.roles {
        if r.permissions & PERM_ALL_V5 == PERM_ALL_V5 {
            r.permissions = PERM_ALL;
        }
    }
}

/// Roles saved before Mention everyone: a role with every permission there was
/// keeps every one, and a role that could delete others' messages (staff) may
/// ping everyone as before. Everyone else no longer can until the host says so.
fn upgrade_role_bits_v7(state: &mut crate::roles::RoleState) {
    use crate::roles::{PERM_ALL, PERM_ALL_V6, PERM_MANAGE_MESSAGES, PERM_MENTION_EVERYONE};
    for r in &mut state.roles {
        if r.permissions & PERM_ALL_V6 == PERM_ALL_V6 {
            r.permissions = PERM_ALL;
        } else if r.permissions & PERM_MANAGE_MESSAGES != 0 {
            r.permissions |= PERM_MENTION_EVERYONE;
        }
    }
}

fn upgrade_role_bits_v5(state: &mut crate::roles::RoleState) {
    use crate::roles::{PERM_ALL, PERM_ALL_V4};
    for r in &mut state.roles {
        if r.permissions & PERM_ALL_V4 == PERM_ALL_V4 {
            r.permissions = PERM_ALL;
        }
    }
}

fn parse_role_line(state: &mut crate::roles::RoleState, v: &str) {
    let mut parts = v.splitn(4, ',');
    let Some(id) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
        return;
    };
    // A hub's policy is not trusted: the same limits as adding a role by hand.
    let mut name = parts.next().unwrap_or("").to_string();
    if name.len() > crate::roles::MAX_ROLE_NAME_BYTES {
        let mut end = crate::roles::MAX_ROLE_NAME_BYTES;
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        name.truncate(end);
    }
    let builtin = parts.next().map(parse_bool).unwrap_or(false);
    let permissions = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    if let Some(r) = state.role_mut(id) {
        if !name.is_empty() {
            r.name = name;
        }
        r.permissions = permissions;
        r.builtin = builtin || r.builtin;
    } else if state.roles.len() < crate::roles::MAX_CUSTOM_ROLES + 8 {
        // The built-in roles plus the most custom ones a hub may have.
        state.roles.push(crate::roles::Role {
            id,
            name: if name.is_empty() { format!("Role {id}") } else { name },
            builtin,
            permissions,
        });
    }
}

fn parse_assignment(state: &mut crate::roles::RoleState, v: &str) {
    let Some((fp, id)) = v.rsplit_once(',') else {
        return;
    };
    let Ok(role_id) = id.parse::<u32>() else {
        return;
    };
    let _ = state.set_assignment(fp.to_string(), role_id);
}

fn parse_override(state: &mut crate::roles::RoleState, v: &str) {
    let parts: Vec<&str> = v.split(',').collect();
    if parts.len() != 4 {
        return;
    }
    let Ok(room_id) = parts[0].parse::<u32>() else { return; };
    let Ok(role_id) = parts[1].parse::<u32>() else { return; };
    let Ok(permissions) = parts[2].parse::<u32>() else { return; };
    let Ok(mask) = parts[3].parse::<u32>() else { return; };
    let _ = state.set_override(crate::roles::RoomOverride {
        room_id,
        role_id,
        permissions,
        mask,
    });
}


fn parse_bot_scope(state: &mut crate::roles::RoleState, v: &str) {
    let Some((fp, scopes)) = v.rsplit_once(',') else {
        return;
    };
    let Ok(scopes) = scopes.parse::<u32>() else {
        return;
    };
    if !fp.is_empty() {
        state.set_bot_scopes(fp.to_string(), scopes);
    }
}

/// One line a member is shown: no control or reordering characters, at most `max` characters.
fn shown_line(v: &str, max: usize) -> String {
    v.chars()
        .filter(|c| !c.is_control() && !crate::theme_pkg::is_bidi_control(*c))
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn decode_hub_icon(text: &str) -> Option<Vec<u8>> {
    if text.len() > 2 * crate::avatar::MAX_PNG_BYTES || !text.len().is_multiple_of(2) {
        return None;
    }
    let digit = |b: u8| char::from(b).to_digit(16).map(|n| n as u8);
    let (pairs, _) = text.as_bytes().as_chunks::<2>();
    let bytes: Vec<u8> = pairs.iter()
        .map(|b| Some(digit(b[0])? * 16 + digit(b[1])?))
        .collect::<Option<_>>()?;
    crate::avatar::acceptable_received(&bytes).then_some(bytes)
}

fn parse_bool(v: &str) -> bool {
    matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    if let Some(s) = v.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        s.to_string()
    } else {
        v.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// New hubs show a text node's past to whoever can open it; a saved hub keeps what it had,
    /// also one from before its nodes were listed.
    #[test]
    fn history_is_on_in_new_hubs_and_as_it_was_in_saved_ones() {
        let on = |s: &HostSettings| s.rooms.iter().filter(|r| r.history).map(|r| r.kind).collect::<Vec<_>>();
        let mut new = HostSettings::default();
        new.ensure_rooms();
        assert_eq!(on(&new), vec![RoomKind::Text]);
        assert_eq!(on(&HostSettings::parse(&new.to_text())), vec![RoomKind::Text]);
        new.rooms.iter_mut().for_each(|r| r.history = false);
        assert!(on(&HostSettings::parse(&new.to_text())).is_empty(), "switched off stays off");
        assert!(on(&HostSettings::parse("bind=0.0.0.0:7420\nretention_days=3\n")).is_empty(), "an old file without its nodes");
    }

    #[test]
    fn a_hubs_policy_keeps_the_role_and_room_limits() {
        let mut text = String::new();
        for i in 100..5100u32 {
            text.push_str(&format!("role={i},{},false,0\nroom.{i}.name=r\n", "n".repeat(200)));
        }
        let s = HostSettings::parse(&text);
        assert!(s.roles.roles.len() <= crate::roles::MAX_CUSTOM_ROLES + 8);
        assert!(s.rooms.len() <= rooms::MAX_ROOMS + 8, "parsed rooms are capped; built-in defaults are added after");
        assert!(s.roles.roles.iter().all(|r| r.name.len() <= crate::roles::MAX_ROLE_NAME_BYTES));
    }

    #[test]
    fn optional_mascot_survives_member_policy_roundtrip() {
        assert!(!HostSettings::default().to_text().contains("hub_mascot"));
        let sheet = crate::avatar::encode_png(&[127; 4 * 128 * 128], 128, 128).unwrap();
        let host = HostSettings { hub_mascot: "guest123".into(), hub_mascot_sheet: sheet.clone(), ..HostSettings::default() };
        let received = HostSettings::parse(&crate::space::for_members(&host).to_text());
        assert_eq!(received.hub_mascot, "guest123");
        assert_eq!(received.hub_mascot_sheet, sheet);
        assert!(HostSettings::parse("hub_mascot=../invalid").hub_mascot.is_empty());
    }

    #[test]
    fn node_themes_round_trip_and_skip_unrecognised_or_missing_nodes() {
        let host = HostSettings::parse("node=combined\nnode_theme=1,tidepool,off\nnode_theme=2,workshop,observatory\nnode_theme=1,bad,off\nnode_theme=77,tidepool,tidepool\n");
        assert_eq!(host.node_themes.len(), 2);
        assert_eq!(host.node_themes[&1], NodeThemes { background: NodeTheme::Tidepool, sound: NodeTheme::Off });
        assert_eq!(HostSettings::parse(&crate::space::for_members(&host).to_text()).node_themes, host.node_themes);
        assert!(HostSettings::parse("node=combined").node_themes.is_empty());
    }

    #[test]
    fn node_files_follow_their_rooms_and_bound_policy_size() {
        let host = HostSettings::parse(&format!("node=combined\nnode_image=1,aGVsbG8=\nnode_chime=2,/w==\nnode_image=74,abcd\nnode_image=2,{}\nnode_theme=1,file,default", "A".repeat(MAX_NODE_MEDIA_ENCODED + 1)));
        assert_eq!(host.node_media.len(), 2);
        assert_eq!(host.node_themes[&1].background, NodeTheme::File);
        let member = HostSettings::parse(&crate::space::for_members(&host).to_text());
        assert_eq!(member.node_media, host.node_media);
        assert_eq!(member.node_media[&(2, false)].as_ref(), "/w==");
    }

    #[test]
    fn node_colours_keep_valid_rgb_for_existing_nodes_only() {
        let policy = HostSettings::parse("node=combined\nnode_colour=2,ce902f\nnode_colour=1,00bbFF\nnode_colour=2,0+0001\nnode_colour=71,abcdef\n");
        assert_eq!(policy.node_colours, [(1, 0x00bbff), (2, 0xce902f)].into());
        assert_eq!(HostSettings::parse(&crate::space::for_members(&policy).to_text()).node_colours, policy.node_colours);
        assert!(HostSettings::parse("node=combined").node_colours.is_empty());
    }

    #[test]
    fn hub_icon_is_carried_in_member_policy() {
        let source = crate::avatar::encode_png(&[255; 4 * 12 * 6], 12, 6).unwrap();
        let icon = crate::avatar::prepare_hub_icon(&source).unwrap();
        assert!(crate::avatar::acceptable_received(&icon));
        let host = HostSettings { hub_icon: icon.clone(), ..HostSettings::default() };
        let policy = crate::space::for_members(&host);
        assert_eq!(HostSettings::parse(&policy.to_text()).hub_icon, icon);
        assert!(HostSettings::parse("hub_icon=abcd").hub_icon.is_empty());
        assert!(HostSettings::parse("hub_icon=invalid").hub_icon.is_empty());
    }

    #[test]
    fn roles_from_before_0_3_keep_what_they_could_do() {
        use crate::roles::*;
        // A 0.2 file: a moderator with Kick, a custom role with everything
        // there was then, a member without Kick. No perm_version line.
        let old = format!(
            "node=combined\nrole={ROLE_MODERATOR},Moderator,1,{}\nrole=9,Helper,0,{}\nrole={ROLE_MEMBER},Member,1,{}\n",
            MEMBER_PERMS | PERM_KICK,
            PERM_ALL_V2,
            MEMBER_PERMS
        );
        let s = HostSettings::parse(&old);
        let perms = |id| s.roles.role(id).unwrap().permissions;
        assert_ne!(perms(ROLE_MODERATOR) & PERM_MANAGE_MESSAGES, 0, "Kick used to allow deleting");
        assert_eq!(perms(9), PERM_ALL, "a role with everything keeps everything");
        assert_eq!(perms(ROLE_MEMBER) & PERM_MANAGE_MESSAGES, 0);

        // Once saved by 0.3, a switch the host turned off stays off.
        let mut s = s;
        s.roles.update_role(ROLE_MODERATOR, None, Some(MEMBER_PERMS | PERM_KICK)).unwrap();
        let again = HostSettings::parse(&s.to_text());
        assert_eq!(again.roles.role(ROLE_MODERATOR).unwrap().permissions & PERM_MANAGE_MESSAGES, 0);
        assert!(PERM_NAMES.iter().any(|(n, b)| *n == "manage_messages" && *b == PERM_MANAGE_MESSAGES));

        // Before Mention everyone: staff keep pinging everyone, members no longer can.
        let v6 = format!(
            "perm_version=6\nnode=combined\nrole={ROLE_MODERATOR},Moderator,1,{}\nrole={ROLE_MEMBER},Member,1,{}\nrole=9,Helper,0,{}\n",
            MEMBER_PERMS | PERM_MANAGE_MESSAGES,
            MEMBER_PERMS,
            crate::roles::PERM_ALL_V6
        );
        let s6 = HostSettings::parse(&v6);
        let perms6 = |id| s6.roles.role(id).unwrap().permissions;
        assert_ne!(perms6(ROLE_MODERATOR) & crate::roles::PERM_MENTION_EVERYONE, 0);
        assert_eq!(perms6(ROLE_MEMBER) & crate::roles::PERM_MENTION_EVERYONE, 0);
        assert_eq!(perms6(9), PERM_ALL);

        // A role that could edit roles before 0.3 can also give them out.
        let old = format!("node=combined\nrole=9,Helper,0,{}\n", MEMBER_PERMS | PERM_MANAGE_ROLES);
        let s = HostSettings::parse(&old);
        assert_ne!(s.roles.role(9).unwrap().permissions & PERM_ASSIGN_ROLES, 0);
        // A first-0.3 file (perm_version 3) with everything there was then keeps everything.
        let v3 = format!("perm_version=3\nnode=combined\nrole=9,Helper,0,{}\n", PERM_ALL_V3);
        assert_eq!(HostSettings::parse(&v3).roles.role(9).unwrap().permissions, PERM_ALL);
        // Giving people roles needs Assign roles; changing what roles may do needs Edit roles.
        assert_eq!(required_perm(&ModOp::SetRole { leaf: 2, role_id: ROLE_MEMBER }).0, PERM_ASSIGN_ROLES);
        assert_eq!(required_perm(&ModOp::DeleteRole { id: 9 }).0, PERM_MANAGE_ROLES);
    }

    #[test]
    fn default_chat_cap_and_unlimited() {
        let s = HostSettings::for_node(NodeKind::Chat);
        assert_eq!(s.max_attachment_bytes, DEFAULT_HOST_MAX_BYTES);
        assert!(!s.gif_search_allowed);
        let mut u = s.clone();
        u.max_attachment_bytes = 0;
        let text = u.to_text();
        let p = HostSettings::parse(&text);
        assert_eq!(p.max_attachment_bytes, 0);
        assert_eq!(p.node, NodeKind::Chat);
        assert!(text.contains("invite_ttl_secs"));
        assert!(text.contains("scan_policy"));
    }

    #[test]
    fn game_node_enables_game_files() {
        let s = HostSettings::for_node(NodeKind::Game);
        assert!(s.game_files_enabled);
        assert!(s.node.allows_game_files());
        assert!(s.node.allows_chat());
        assert!(!s.node.allows_voice());
        assert_eq!(s.rooms.len(), 1);
        assert_eq!(s.rooms[0].kind, RoomKind::Text);
    }

    #[test]
    fn welcome_note_roundtrips_and_only_public_nodes_are_recommended() {
        let mut settings = HostSettings::default();
        settings.set_welcome_note("\"Hello\"\n\u{202e}");
        settings.welcome_text_room = rooms::GENERAL_TEXT_ROOM_ID;
        let roundtrip = HostSettings::parse(&settings.to_text());
        assert_eq!(roundtrip.welcome_note, "\"Hello\"");
        assert!(roundtrip.recommended_room(RoomKind::Text).is_some());

        let previous = settings.clone();
        let id = settings.welcome_text_room;
        settings.rooms.iter_mut().find(|room| room.id == id).unwrap().private = true;
        let shared = HostSettings::parse(&crate::space::for_members(&settings).to_text());
        assert_eq!(shared.welcome_text_room, 0);

        let mut settings = previous;
        use crate::roles::{RoomOverride, PERM_VIEW, ROLE_GUEST};
        settings.roles.set_override(RoomOverride {
            room_id: id,
            role_id: ROLE_GUEST,
            permissions: 0,
            mask: PERM_VIEW,
        }).unwrap();
        let shared = HostSettings::parse(&crate::space::for_members(&settings).to_text());
        assert_eq!(shared.welcome_text_room, 0);
    }

    #[test]
    fn rooms_roundtrip_and_legacy_defaults() {
        let mut s = HostSettings::for_node(NodeKind::Combined);
        s.members_can_create_rooms = true;
        s.rooms.push(SpaceRoom {
            id: 5,
            name: "Lounge".into(),
            kind: RoomKind::Text,
            max_users: 0,
            builtin: false,
                    private: false,
                    history: false,
                    slow_secs: 0,
        });
        let text = s.to_text();
        let p = HostSettings::parse(&text);
        assert!(p.members_can_create_rooms);
        assert!(!p.members_can_edit_rooms);
        assert_eq!(p.rooms.len(), 3);
        assert_eq!(p.rooms[2].name, "Lounge");
        assert_eq!(p.rooms[1].kind, RoomKind::Voice);
        let legacy = HostSettings::parse("node=chat\nmax_members=10\n");
        assert_eq!(legacy.rooms.len(), 1);
        assert_eq!(legacy.rooms[0].id, rooms::GENERAL_TEXT_ROOM_ID);
        assert_eq!(legacy.rooms[0].kind, RoomKind::Text);
    }

    #[test]
    fn theme_policy_roundtrips_and_older_text_has_none() {
        let s = HostSettings { theme: "campfire".into(), theme_policy: ThemePolicy::Required, theme_fallback: false, ..HostSettings::default() };
        let p = HostSettings::parse(&s.to_text());
        assert_eq!(p.theme, "campfire");
        assert_eq!(p.theme_policy, ThemePolicy::Required);
        assert!(!p.theme_fallback);
        // A policy from a host before themes: no theme, fallback on.
        let old = HostSettings::parse("relay=\nlog_level=info\n");
        assert!(old.theme.is_empty());
        assert!(old.theme_fallback);
        assert_eq!(ThemePolicy::parse("nonsense"), ThemePolicy::Optional);
    }

    #[test]
    fn a_custom_theme_travels_with_its_hash_and_room_art() {
        let s = HostSettings {
            theme: "custom:camp".into(),
            theme_sha256: "ab".repeat(32),
            theme_size: 4096,
            theme_name: "Camp".into(),
            theme_author: "Ann".into(),
            theme_version: "1.2".into(),
            theme_api: 1,
            theme_room_art: vec![(4, "house".into()), (7, "fire".into())],
            ..HostSettings::default()
        };
        let p = HostSettings::parse(&s.to_text());
        assert_eq!((p.theme_sha256.as_str(), p.theme_size, p.theme_name.as_str()), (s.theme_sha256.as_str(), 4096, "Camp"));
        assert_eq!((p.theme_author.as_str(), p.theme_version.as_str(), p.theme_api), ("Ann", "1.2", 1));
        assert_eq!(p.theme_room_art, s.theme_room_art);
        // What a member is shown cannot hide or reorder text, and a bad hash is no hash.
        let p = HostSettings::parse("theme_sha256=xyz\ntheme_name=Ca\u{202e}mp\u{7}\ntheme_room_art=3,../x\n");
        assert!(p.theme_sha256.is_empty());
        assert_eq!(p.theme_name, "Camp");
        assert!(p.theme_room_art.is_empty());
    }

    #[test]
    fn bot_scopes_roundtrip_in_policy_text() {
        let mut s = HostSettings::default();
        s.roles.set_bot_scopes("abcd1234".into(), crate::bots::SCOPE_CHAT);
        let text = s.to_text();
        assert!(text.contains("bot=abcd1234"), "{text}");
        assert!(text.contains("bot_scope=abcd1234,1"), "{text}");
        let p = HostSettings::parse(&text);
        assert!(p.roles.is_bot("abcd1234"));
        assert!(p.roles.bot_has_scope("abcd1234", crate::bots::SCOPE_CHAT));
        // Legacy files that only list the bot stay deny-by-default.
        let legacy = HostSettings::parse("bot=abcd1234\n");
        assert!(legacy.roles.is_bot("abcd1234"));
        assert!(!legacy.roles.bot_has_scope("abcd1234", crate::bots::SCOPE_CHAT));
    }
}
