//! FreeSpeak's shared language: identity and keys, the encrypted channel,
//! frames and every message on the wire, roles, rooms, members, bot
//! models and file transfers.
//!
//! No sockets, threads, audio, images or windows: everything that speaks
//! FreeSpeak (the host, the app, the headless server, bots) builds on this.

pub mod error;
pub mod crc32;
pub mod base64;
pub mod storage;
pub mod identity;
pub mod vault;
pub mod seal;
pub mod sframe;
pub mod mls;
pub mod frame;
pub mod home;
pub mod home_data;
pub mod widget;
pub mod channel;
pub mod invite;
pub mod names;
pub mod roles;
pub mod rooms;
pub mod node;
pub mod members;
pub mod links;
pub mod link_safety;
pub mod bots;
pub mod protocol;
pub mod transfer;
pub mod screen;
pub mod voice_keys;
pub mod room_keys;
pub mod sealed;
pub mod crypto_info;
pub mod words;

pub use freespeak_art as art;
pub use error::{Error, Result};
