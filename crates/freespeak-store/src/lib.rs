//! FreeSpeak's files on disk: the append-only log format, the host's
//! message store and search index, and the bot audit log. No sockets and no
//! threads; the host and the app build on it.

pub mod bot_audit;
pub mod chatstore;
pub mod filestore;
pub mod log;
pub mod search;

// The protocol crate's modules, under the paths this code was written with.
pub(crate) use freespeak_proto::{crc32, error, frame, storage};
