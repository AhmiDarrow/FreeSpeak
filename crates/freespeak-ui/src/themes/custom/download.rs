//! Getting a space's custom theme from its host (docs/design/themes.md §7).
//!
//! The space's policy announces the package's hash, size, name, author, version and API. With
//! the member's say (Settings → Appearance → Themes a space sends: Allow, Ask first, Never),
//! the app asks the host for exactly that hash over the space's encrypted connection, accepts
//! only a theme offer of exactly that size (a theme is never taken unasked), checks the size
//! and the hash before reading a byte of it, runs every check an imported theme passes, and
//! keeps it in `<data>/themes/downloaded/<hash>/`. Joining never waits for it: the member sees
//! Traditional (or their own theme) until it is ready.

use std::time::{Duration, Instant};

use freespeak_core::theme_pkg;
use freespeak_core::transfer::{ControlKind, TransferEvent, TransferId, FLAG_THEME};

use crate::lang::t;
use crate::model::{dirty, Live, Model, Screen};

/// Where the download of the space's theme stands.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Waiting for the member to answer the ask.
    Asking,
    /// Asked the host; waiting for its offer.
    Requested { at: Instant, tries: u32 },
    /// Coming in.
    Receiving { id: TransferId, got: u32, total: u32 },
    /// It could not be used, and why.
    Failed(String),
    /// The member said not now (for this run).
    Declined,
}

/// The space's theme being fetched.
#[derive(Clone, Debug, PartialEq)]
pub struct Download {
    pub sha: String,
    pub size: u64,
    pub name: String,
    pub author: String,
    pub version: String,
    pub api: u32,
    pub state: State,
}

/// How often the host is asked again when no offer came (it offers at most every 30 s).
const ASK_EVERY: Duration = Duration::from_secs(35);
const MAX_TRIES: u32 = 4;

/// What the space's custom theme is, when its policy names one.
fn wanted(m: &Model) -> Option<Download> {
    let (_, p) = crate::themes::space_of(m)?;
    super::space_key(&p)?;
    if p.theme_policy == freespeak_core::host_settings::ThemePolicy::Optional
        && matches!(crate::themes::current(m).why, crate::themes::Why::OwnInSpace)
    {
        return None;
    }
    Some(Download {
        sha: p.theme_sha256.clone(),
        size: p.theme_size,
        name: p.theme_name.clone(),
        author: p.theme_author.clone(),
        version: p.theme_version.clone(),
        api: p.theme_api,
        state: State::Asking,
    })
}

/// The space's host fingerprint and whether this device hosts it.
fn space_fp(m: &Model) -> Option<(String, bool)> {
    let (fp, _) = crate::themes::space_of(m)?;
    let host = matches!(&m.screen, Screen::Session(s) if s.is_host);
    Some((fp, host))
}

/// The member agreed to this space's package (Ask first), or fetched it with Allow: a
/// consent is for one space and one package, never carried to another space that names the
/// same hash (red team, November 2026).
fn consented(m: &Model, fp: &str, sha: &str) -> bool {
    read_used(&m.data_dir).iter().any(|(f, s)| f == fp && s == sha)
}

/// Called each tick in a session: starts, asks again, or leaves alone.
pub fn tick(m: &mut Model) {
    let Some(want) = wanted(m) else {
        m.theme_dl = None;
        m.space_theme_ok = None;
        return;
    };
    if m.space_theme_ok.as_deref() == Some(want.sha.as_str()) {
        m.theme_dl = None;
        return;
    }
    if m.custom_themes.find(&format!("sha:{}", want.sha)).is_some() {
        let (fp, host) = space_fp(m).unwrap_or_default();
        let ok = host
            || match m.settings.downloaded_themes.as_str() {
                "allow" => true,
                "never" => false,
                _ => consented(m, &fp, &want.sha),
            };
        if ok {
            m.theme_dl = None;
            m.space_theme_ok = Some(want.sha.clone());
            remember(m, &want.sha);
            m.dirty |= dirty::SETTINGS | dirty::SCREEN;
            return;
        }
    }
    m.space_theme_ok = None;
    if want.api > crate::themes::custom::api::API {
        m.theme_dl = Some(Download { state: State::Failed(t("This hub's theme needs a newer FreeSpeak.").to_owned()), ..want });
        return;
    }
    if m.theme_dl.as_ref().is_none_or(|d| d.sha != want.sha) {
        // A new package (a new version, or Optional turned Required with a fresh one) starts
        // over, with its own ask.
        if want.size == 0 || want.size > theme_pkg::MAX_PACKAGE_BYTES {
            m.theme_dl = Some(Download { state: State::Failed(t("The hub's theme is larger than a theme may be.").to_owned()), ..want });
            return;
        }
        let state = match m.settings.downloaded_themes.as_str() {
            "allow" => State::Requested { at: Instant::now() - ASK_EVERY, tries: 0 },
            "never" => State::Declined,
            _ => State::Asking,
        };
        m.theme_dl = Some(Download { state, ..want });
        m.dirty |= dirty::SETTINGS | dirty::SCREEN;
    }
    let Some(d) = &mut m.theme_dl else { return };
    if let State::Requested { at, tries } = &mut d.state {
        if at.elapsed() >= ASK_EVERY {
            if *tries >= MAX_TRIES {
                d.state = State::Failed(t("The host did not send the hub's theme.").to_owned());
                m.dirty |= dirty::SETTINGS;
                return;
            }
            *at = Instant::now();
            *tries += 1;
            let payload = freespeak_core::space::theme_get_payload(&d.sha);
            if let Screen::Session(s) = &m.screen {
                let _ = match &s.live {
                    Live::Client(c) => c.send_payload(payload).map(|_| ()),
                    // The host has its own package; nothing to fetch.
                    Live::Host(_) => Ok(()),
                };
            }
        }
    }
}

/// The member answered the ask: use it (and, with `always`, allow every space's theme).
pub fn consent(m: &mut Model, always: bool) {
    if always {
        m.change_settings(|s| s.downloaded_themes = "allow".into());
    }
    let cached = m.theme_dl.as_ref().map(|d| d.sha.clone()).filter(|sha| m.custom_themes.find(&format!("sha:{sha}")).is_some());
    if let Some(sha) = cached {
        remember(m, &sha);
        m.space_theme_ok = Some(sha);
        m.theme_dl = None;
    } else if let Some(d) = &mut m.theme_dl {
        d.state = State::Requested { at: Instant::now() - ASK_EVERY, tries: 0 };
    }
    m.dirty |= dirty::SETTINGS | dirty::SCREEN;
}

/// The member said not now.
pub fn decline(m: &mut Model) {
    if let Some(d) = &mut m.theme_dl {
        d.state = State::Declined;
    }
    m.dirty |= dirty::SETTINGS | dirty::SCREEN;
}

/// A theme transfer event, taken out of the chat: accepted only when it is the package being
/// fetched. Anything else flagged as a theme is declined.
pub fn on_transfer(m: &mut Model, ev: TransferEvent) {
    let control = |m: &Model, id: TransferId, kind: ControlKind| {
        if let Screen::Session(s) = &m.screen {
            let _ = match &s.live {
                Live::Host(h) => h.control_transfer(id, kind),
                Live::Client(c) => c.control_transfer(id, kind),
            };
        }
    };
    match ev {
        TransferEvent::Held(man) | TransferEvent::Offered(man) if man.flags & FLAG_THEME != 0 => {
            let ours = m.theme_dl.as_ref().is_some_and(|d| {
                matches!(d.state, State::Requested { .. }) && man.total_len == d.size && theme_pkg::hex(&man.sha256) == d.sha
            });
            if ours {
                control(m, man.id, ControlKind::Request);
                if let Some(d) = &mut m.theme_dl {
                    d.state = State::Receiving { id: man.id, got: 0, total: man.chunk_count };
                }
            }
            // Not ours: left held, so nothing of it is stored (another member asked for it).
        }
        TransferEvent::ChunkStored { id, received, total, .. } => {
            if let Some(d) = &mut m.theme_dl {
                if matches!(d.state, State::Receiving { id: i, .. } if i == id) {
                    d.state = State::Receiving { id, got: received, total };
                    m.dirty |= dirty::SETTINGS;
                }
            }
        }
        TransferEvent::Completed { id, path, .. } => {
            let Some(d) = m.theme_dl.clone() else { return };
            if !matches!(d.state, State::Receiving { id: i, .. } if i == id) {
                return;
            }
            let result = finish(&m.data_dir, &d, &path);
            let _ = std::fs::remove_file(&path);
            if let Some(dir) = path.parent() {
                let _ = std::fs::remove_dir(dir);
            }
            match result {
                Ok(()) => {
                    m.custom_themes = super::Registry::scan(&m.data_dir);
                    m.theme_dl = None;
                    m.space_theme_ok = Some(d.sha.clone());
                    remember(m, &d.sha);
                }
                Err(e) => {
                    if let Some(d) = &mut m.theme_dl {
                        d.state = State::Failed(e);
                    }
                }
            }
            m.dirty |= dirty::ALL;
        }
        TransferEvent::Failed { id, reason } => {
            if let Some(d) = &mut m.theme_dl {
                if matches!(d.state, State::Receiving { id: i, .. } if i == id) {
                    d.state = State::Failed(reason);
                    m.dirty |= dirty::SETTINGS;
                }
            }
        }
        _ => {}
    }
}

/// Checks the arrived file against the announcement (size, then hash, before reading it as a
/// theme), runs every theme check, and keeps it.
fn finish(data_dir: &std::path::Path, d: &Download, path: &std::path::Path) -> Result<(), String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() != d.size {
        return Err(t("The theme that arrived is not the size the hub announced.").to_owned());
    }
    let bytes = super::read_file(path)?;
    let pkg = theme_pkg::verify_download(&bytes, &d.sha, d.size).map_err(|e| e.to_string())?;
    // What the member was asked about is what they get (red team, November 2026).
    let man = &pkg.manifest;
    if man.name != d.name || man.author != d.author || man.version != d.version || man.api != d.api {
        return Err(t("The theme that arrived is not the one the hub announced (its name, author, version or API differ).").to_owned());
    }
    super::build::check(&pkg)?;
    let dest = super::cached_path(data_dir, &d.sha);
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    freespeak_core::storage::atomic_write(&dest, &bytes).map_err(|e| e.to_string())
}

/// The cached packages each space uses, by host fingerprint: `<data>/themes/downloaded/used.txt`.
fn used_path(data_dir: &std::path::Path) -> std::path::PathBuf {
    super::downloaded_dir(data_dir).join("used.txt")
}

/// A host fingerprint fit for `used.txt`: hex digits only, so no line or field can be forged.
fn safe_fp(fp: &str) -> bool {
    !fp.is_empty() && fp.len() <= 128 && fp.bytes().all(|b| b.is_ascii_hexdigit())
}

fn read_used(data_dir: &std::path::Path) -> Vec<(String, String)> {
    std::fs::read_to_string(used_path(data_dir))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once(' ').map(|(a, b)| (a.to_owned(), b.to_owned())))
        .filter(|(f, s)| safe_fp(f) && theme_pkg::is_sha_hex(s))
        .collect()
}

fn remember(m: &mut Model, sha: &str) {
    let Some((fp, _)) = crate::themes::space_of(m) else { return };
    if !safe_fp(&fp) {
        return;
    }
    let mut lines = read_used(&m.data_dir);
    if lines.iter().any(|(f, s)| *f == fp && s == sha) {
        return;
    }
    lines.retain(|(f, _)| *f != fp);
    lines.push((fp.clone(), sha.to_owned()));
    let text: String = lines.iter().map(|(f, s)| format!("{f} {s}\n")).collect();
    let _ = std::fs::create_dir_all(super::downloaded_dir(&m.data_dir));
    let _ = freespeak_core::storage::atomic_write(&used_path(&m.data_dir), text.as_bytes());
    // The space in use is kept whatever the roster says.
    let mut keep: Vec<String> = m.roster.spaces.iter().map(|s| s.fingerprint.clone()).collect();
    keep.push(fp);
    if prune(&m.data_dir, &keep) > 0 {
        m.custom_themes = super::Registry::scan(&m.data_dir);
    }
}

/// Deletes downloaded packages no joined space uses (spaces gone from `spaces` are
/// forgotten). Returns how many were deleted.
pub fn prune(data_dir: &std::path::Path, spaces: &[String]) -> usize {
    let path = used_path(data_dir);
    let lines: Vec<(String, String)> = read_used(data_dir).into_iter().filter(|(f, _)| spaces.iter().any(|s| s == f)).collect();
    let text: String = lines.iter().map(|(f, s)| format!("{f} {s}\n")).collect();
    let _ = freespeak_core::storage::atomic_write(&path, text.as_bytes());
    let mut gone = 0;
    if let Ok(rd) = std::fs::read_dir(super::downloaded_dir(data_dir)) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if theme_pkg::is_sha_hex(&name) && !lines.iter().any(|(_, s)| *s == name) && std::fs::remove_dir_all(e.path()).is_ok() {
                gone += 1;
            }
        }
    }
    gone
}

/// Why the space's custom theme is not on screen yet, if it is being fetched or was not
/// wanted: `(reason, pending)`; a pending one never blocks joining.
pub fn why_missing(m: &Model) -> Option<(String, bool)> {
    let d = m.theme_dl.as_ref()?;
    Some(match &d.state {
        State::Asking => (crate::tf!("This hub has its own theme, {}. FreeSpeak asks before using it.", d.name), true),
        State::Requested { .. } => (crate::tf!("Getting this hub's theme, {}…", d.name), true),
        State::Receiving { got, total, .. } => (crate::tf!("Getting this hub's theme, {} ({}%)…", d.name, got * 100 / (*total).max(1)), true),
        State::Failed(why) => (crate::tf!("This hub's theme could not be used: {}", why), false),
        State::Declined => (
            if m.settings.downloaded_themes == "never" {
                t("This hub has its own theme, and you chose never to use themes hubs send (Settings → Appearance).").to_owned()
            } else {
                t("You chose not to use this hub's theme for now.").to_owned()
            },
            false,
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages_no_space_uses_are_pruned() {
        let d = std::env::temp_dir().join(format!("fs-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (a, b) = ("a".repeat(64), "b".repeat(64));
        for s in [&a, &b] {
            std::fs::create_dir_all(super::super::downloaded_dir(&d).join(s)).unwrap();
        }
        std::fs::write(used_path(&d), format!("aa01 {a}\nbb02 {b}\nevil\nfeed {b} extra\n")).unwrap();
        assert_eq!(prune(&d, &["aa01".to_owned()]), 1);
        assert_eq!(read_used(&d), vec![("aa01".to_owned(), a.clone())], "forged lines are dropped");
        assert!(super::super::downloaded_dir(&d).join(&a).exists());
        assert!(!super::super::downloaded_dir(&d).join(&b).exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
