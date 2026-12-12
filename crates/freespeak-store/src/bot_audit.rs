//! Append-only host audit log of bot actions.
//!
//! Stored locally on the host device. It is a record for the person who
//! runs the space, not a network service, and it is never uploaded.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::error::{Error, Result};
use crate::frame::unix_millis;
use crate::storage::atomic_write;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuditAction {
    Joined,
    Left,
    ScopeGranted,
    ScopeDenied,
    Sent,
    CommandRegister,
    RateLimited,
    MassMentionDenied,
    FileBlocked,
    DmDenied,
    ImpersonationRejected,
    Killed,
    Muted,
    Kicked,
    Banned,
    /// A host bot did something; the detail says what, and which rule or script.
    Acted,
    /// A host bot was refused something its role or scopes do not allow.
    Refused,
    /// The host paused a host bot; the detail says why.
    Paused,
}

impl AuditAction {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Joined => "joined",
            Self::Left => "left",
            Self::ScopeGranted => "scope_granted",
            Self::ScopeDenied => "scope_denied",
            Self::Sent => "sent",
            Self::CommandRegister => "command_register",
            Self::RateLimited => "rate_limited",
            Self::MassMentionDenied => "mass_mention_denied",
            Self::FileBlocked => "file_blocked",
            Self::DmDenied => "dm_denied",
            Self::ImpersonationRejected => "impersonation_rejected",
            Self::Killed => "killed",
            Self::Muted => "muted",
            Self::Kicked => "kicked",
            Self::Banned => "banned",
            Self::Acted => "acted",
            Self::Refused => "refused",
            Self::Paused => "paused",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "joined" => Self::Joined,
            "left" => Self::Left,
            "scope_granted" => Self::ScopeGranted,
            "scope_denied" => Self::ScopeDenied,
            "sent" => Self::Sent,
            "command_register" => Self::CommandRegister,
            "rate_limited" => Self::RateLimited,
            "mass_mention_denied" => Self::MassMentionDenied,
            "file_blocked" => Self::FileBlocked,
            "dm_denied" => Self::DmDenied,
            "impersonation_rejected" => Self::ImpersonationRejected,
            "killed" => Self::Killed,
            "muted" => Self::Muted,
            "kicked" => Self::Kicked,
            "banned" => Self::Banned,
            "acted" => Self::Acted,
            "refused" => Self::Refused,
            "paused" => Self::Paused,
            other => {
                let _ = other;
                Self::Sent
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditEntry {
    pub ts: u64,
    pub bot_fingerprint: String,
    pub action: AuditAction,
    pub detail: String,
}

impl AuditEntry {
    pub fn new(bot_fingerprint: impl Into<String>, action: AuditAction, detail: impl Into<String>) -> Self {
        Self {
            ts: unix_millis(),
            bot_fingerprint: bot_fingerprint.into(),
            action,
            detail: detail.into(),
        }
    }

    fn to_line(&self) -> String {
        let detail = self
            .detail
            .replace(['\n', '\r'], " ");
        format!(
            "{}\t{}\t{}\t{}\n",
            self.ts,
            self.bot_fingerprint,
            self.action.as_str(),
            detail
        )
    }

    fn from_line(line: &str) -> Option<Self> {
        let mut parts = line.splitn(4, '\t');
        let ts: u64 = parts.next()?.parse().ok()?;
        let bot_fingerprint = parts.next()?.to_string();
        let action = AuditAction::parse(parts.next()?);
        let detail = parts.next().unwrap_or("").to_string();
        Some(Self {
            ts,
            bot_fingerprint,
            action,
            detail,
        })
    }
}

pub struct AuditLog {
    path: PathBuf,
    /// When each bot's last RateLimited entry was written, so a throttled bot logs once a second.
    last_limited: Mutex<HashMap<String, u64>>,
}

impl AuditLog {
    pub fn open(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into(), last_limited: Mutex::new(HashMap::new()) }
    }

    pub fn append(&self, entry: &AuditEntry) -> Result<()> {
        if entry.action == AuditAction::RateLimited {
            let mut last = self.last_limited.lock().unwrap_or_else(|e| e.into_inner());
            if last.get(&entry.bot_fingerprint).is_some_and(|t| entry.ts < t + 1000) {
                return Ok(());
            }
            if last.len() > 1024 {
                last.clear();
            }
            last.insert(entry.bot_fingerprint.clone(), entry.ts);
        }
        // Append, not rewrite: this runs on the host's core thread. The folder
        // is made only the first time, not looked up on every entry.
        let open = || std::fs::OpenOptions::new().create(true).append(true).open(&self.path);
        let mut f = match open() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Some(dir) = self.path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                open()?
            }
            other => other?,
        };
        f.write_all(entry.to_line().as_bytes())?;
        // Cap the file so a noisy bot cannot fill the disk: past ~1 MiB keep the newer half.
        const CAP: u64 = 1024 * 1024;
        if f.metadata()?.len() > CAP {
            drop(f);
            let body = std::fs::read(&self.path)?;
            let keep = &body[body.len() - (CAP / 2) as usize..];
            if let Some(n) = keep.iter().position(|b| *b == b'\n') {
                atomic_write(&self.path, &keep[n + 1..])?;
            }
        }
        Ok(())
    }

    pub fn recent(&self, limit: usize) -> Result<Vec<AuditEntry>> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        let text = std::fs::read_to_string(&self.path).map_err(Error::from)?;
        let mut out: Vec<AuditEntry> = text.lines().filter_map(AuditEntry::from_line).collect();
        if out.len() > limit {
            out.drain(0..out.len() - limit);
        }
        Ok(out)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_and_read_back() {
        let dir = std::env::temp_dir().join(format!(
            "fs-audit-{}-{}",
            std::process::id(),
            unix_millis()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let log = AuditLog::open(dir.join("bot-audit.log"));
        log.append(&AuditEntry::new("abc", AuditAction::Joined, "dice")).unwrap();
        log.append(&AuditEntry::new("abc", AuditAction::Killed, "host stop")).unwrap();
        let rec = log.recent(10).unwrap();
        assert_eq!(rec.len(), 2);
        assert_eq!(rec[1].action, AuditAction::Killed);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_throttled_bot_logs_once_a_second_and_the_file_stays_capped() {
        let dir = std::env::temp_dir().join(format!("fs-audit-cap-{}-{}", std::process::id(), unix_millis()));
        let log = AuditLog::open(dir.join("bot-audit.log"));
        let mut e = AuditEntry::new("abc", AuditAction::RateLimited, "frame");
        for _ in 0..100 {
            log.append(&e).unwrap();
        }
        log.append(&AuditEntry::new("other", AuditAction::RateLimited, "frame")).unwrap();
        e.ts += 1000;
        log.append(&e).unwrap();
        assert_eq!(log.recent(1000).unwrap().len(), 3, "one per bot per second");
        let pad = "x".repeat(1000);
        for _ in 0..3000 {
            log.append(&AuditEntry::new("abc", AuditAction::Sent, pad.clone())).unwrap();
        }
        let len = std::fs::metadata(log.path()).unwrap().len();
        assert!(len <= 1024 * 1024 + 2048, "{len}");
        let rec = log.recent(10).unwrap();
        assert!(rec.iter().all(|r| r.detail == pad), "whole lines are kept");
        let _ = std::fs::remove_dir_all(dir);
    }
}
