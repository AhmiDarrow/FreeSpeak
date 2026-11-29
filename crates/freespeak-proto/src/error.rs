//! Shared error type. No extra error crates.

use std::fmt;
use std::io;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Protocol(String),
    Crypto(String),
    Mls(String),
    Invite(String),
    Identity(String),
    Storage(String),
    Replay,
    Stale,
    TornLog,
    Closed,
    Timeout,
}

impl Error {
    pub fn protocol(msg: impl Into<String>) -> Self {
        Error::Protocol(msg.into())
    }

    pub fn crypto(msg: impl Into<String>) -> Self {
        Error::Crypto(msg.into())
    }

    pub fn mls(msg: impl Into<String>) -> Self {
        Error::Mls(msg.into())
    }

    pub fn invite(msg: impl Into<String>) -> Self {
        Error::Invite(msg.into())
    }

    pub fn identity(msg: impl Into<String>) -> Self {
        Error::Identity(msg.into())
    }

    pub fn storage(msg: impl Into<String>) -> Self {
        Error::Storage(msg.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "io error: {e}"),
            Error::Protocol(m) => write!(f, "protocol error: {m}"),
            Error::Crypto(m) => write!(f, "crypto error: {m}"),
            Error::Mls(m) => write!(f, "mls error: {m}"),
            Error::Invite(m) => write!(f, "invite error: {m}"),
            Error::Identity(m) => write!(f, "identity error: {m}"),
            Error::Storage(m) => write!(f, "storage error: {m}"),
            Error::Replay => write!(f, "replayed or stale sequence number"),
            Error::Stale => write!(f, "stale voice frame"),
            Error::TornLog => write!(f, "torn or corrupt log record"),
            Error::Closed => write!(f, "connection or host closed"),
            Error::Timeout => write!(f, "timed out"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(value: io::Error) -> Self {
        Error::Io(value)
    }
}

pub type Result<T> = std::result::Result<T, Error>;
