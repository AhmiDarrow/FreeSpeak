//! Test builds only (`freespeak_core::update::CI_HOOKS`: the `ci-hooks` feature or a debug
//! build): switches that let the project's own checks drive a screen share between two
//! machines without clicking, and report on standard error what happened. A release build
//! reads none of them.
//!
//! - `FREESPEAK_TEST_SHARE=display` (also `display:<name>` or `window:<id>`): once this
//!   window is in a space, it joins the space's general voice room and shares, as pressing
//!   Start sharing would. Lines start with `test-share:`.
//! - `FREESPEAK_TEST_WATCH=1`: each share's first decoded picture is reported as
//!   `test-watch: picture <w>x<h> from <member>`, and every viewer error as
//!   `test-watch: error ...`.
//! - `FREESPEAK_TEST_NOTIFY=1`: each system notification FreeSpeak asks for, and what the
//!   system answered, as `test-notify: ...`; and why closing the window did or did not say
//!   that FreeSpeak keeps running.

use std::time::{Duration, Instant};

use freespeak_core::update::CI_HOOKS;

/// What `FREESPEAK_TEST_SHARE` asks to share, in a test build.
pub fn share_wanted() -> Option<String> {
    if !CI_HOOKS {
        return None;
    }
    std::env::var("FREESPEAK_TEST_SHARE").ok().filter(|v| !v.trim().is_empty())
}

/// True when `FREESPEAK_TEST_WATCH` asks for viewer reports, in a test build.
pub fn watching() -> bool {
    CI_HOOKS && std::env::var_os("FREESPEAK_TEST_WATCH").is_some_and(|v| !v.is_empty() && v != "0")
}

/// True when `FREESPEAK_TEST_NOTIFY` asks for notification reports, in a test build.
pub fn notifying() -> bool {
    CI_HOOKS && std::env::var_os("FREESPEAK_TEST_NOTIFY").is_some_and(|v| !v.is_empty() && v != "0")
}

/// True when either share switch is on, so share reports are printed.
pub fn reporting() -> bool {
    share_wanted().is_some() || watching()
}

/// A report line on standard error.
pub fn say(line: &str) {
    eprintln!("{line}");
}

/// Where a test share is: waiting for a session, waiting to be in the voice room (asked at
/// a time), or started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TestShare {
    #[default]
    Waiting,
    AskedRoom(Instant),
    Started,
}

/// How long to wait for the host to confirm the voice room before asking again.
pub const ROOM_ASK_AGAIN: Duration = Duration::from_secs(2);

/// What to share, from the switch's value: `(display, window)`.
pub fn target(value: &str) -> (Option<String>, Option<u64>) {
    let v = value.trim();
    if let Some(id) = v.strip_prefix("window:") {
        let id = id.trim();
        let parsed = id.strip_prefix("0x").map_or_else(|| id.parse().ok(), |hex| u64::from_str_radix(hex, 16).ok());
        return (None, parsed);
    }
    if let Some(name) = v.strip_prefix("display:") {
        return (Some(name.trim().to_owned()), None);
    }
    (None, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_names_a_display_a_window_or_the_first_display() {
        assert_eq!(target("display"), (None, None));
        assert_eq!(target("display:DP-1"), (Some("DP-1".into()), None));
        assert_eq!(target("window:4194311"), (None, Some(4_194_311)));
        assert_eq!(target("window:0x400007"), (None, Some(0x40_0007)));
    }
}
