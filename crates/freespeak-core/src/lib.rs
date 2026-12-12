//! FreeSpeak core: accountless, E2EE, self-hosted chat and voice.
//!
//! Synchronous and dependency-light. No Tokio, no telemetry, no central service.

pub mod bot_dm;
pub mod avatar;
pub mod backup;
pub mod client;
pub mod e2e;
pub mod friend;
pub mod game;
pub mod gifs;
pub mod giphy;
pub mod host;
pub mod host_settings;
pub mod local_search;
mod netloop;
pub mod media;
pub mod net;
pub mod pair_code;
pub mod pair_web;
pub mod pair_smoke;
mod pair_words;
pub mod portmap;
pub mod relay;
pub mod room_smoke;
pub mod paths;
pub mod roster;
pub mod scan;
pub mod settings;
pub mod single_instance;
pub mod share_audio;
pub mod skins;
pub mod space;
pub mod theme_pkg;
pub mod update;
pub mod update_manifest;
pub mod voice;
pub mod widgets;
pub mod plugins;

/// FreeSpeak's own emoji and sticker art.
pub use freespeak_art as art;
pub use freespeak_hostbots as hostbots;
pub use freespeak_hostbots::botweb;
pub use freespeak_store::{bot_audit, chatstore, filestore, log, search};
// The shared language lives in freespeak-proto; its modules keep their
// paths here (`freespeak_core::protocol`, `crate::roles`, …).
// Sound devices and processing live in freespeak-audio.
pub use freespeak_audio::{aec, audio, dsp, vad, jitter};
pub use freespeak_proto::{error, crc32, base64, storage, identity, vault, seal, sframe, mls, frame, channel, invite, names, roles, rooms, node, members, links, link_safety, bots, protocol, transfer, screen, voice_keys, crypto_info, words, home, home_data, widget, room_keys, sealed};
pub use bot_audit::{AuditAction, AuditEntry, AuditLog};
pub use bot_dm::{allow_bot_dm, is_bot_dm_allowed, revoke_bot_dm};
pub use bots::{BotEvent, BotPayload, Callback, Card, CommandSet, RegisteredCommand, RichMessage, SCOPE_CHAT, SCOPE_DEFAULT, SCOPE_DM, SCOPE_FILES, SCOPE_MODERATE, SCOPE_NAMES, SCOPE_ROOMS, SCOPE_VOICE};
pub use crypto_info::CRYPTO_INVARIANTS;
pub use error::{Error, Result};
pub use host::{
    ChatMessage, FileMessage, HostConfig, HostHandle, Impair, ProfileUpdate,
    DEFAULT_INVITE_MAX_USES, DEFAULT_INVITE_TTL_SECS,
};
pub use host_settings::HostSettings;
pub use identity::{format_fingerprint, safety_number, DeviceIdentity};
pub use invite::Invite;
pub use link_safety::{inspect_text, inspect_url, is_executable_name, LinkCheck};
pub use node::NodeKind;
pub use paths::default_data_dir;
pub use roles::{ModOp, Role, RoleState, RoomOverride, PERM_NAMES};
pub use rooms::{
    RoomKind, RoomOp, RoomState, SpaceRoom, GENERAL_TEXT_ROOM_ID, GENERAL_VOICE_ROOM_ID,
};
pub use roster::{FriendRecord, Roster, SpaceRecord, FRIEND_INVITE_PREFIX, FRIEND_PORT};
pub use skins::Skin;
pub use space::{ConnectionStatus, EndReason, SpaceEvent};
pub use transfer::{
    ControlKind, TransferEvent, TransferId, TransferManager, DEFAULT_HOST_MAX_BYTES,
};
pub use voice::{
    DecodedFrame, VoiceConfig, VoiceMode, VoiceQuality, VoiceStats, VoiceStatsSnapshot,
    VoiceTransport,
};
