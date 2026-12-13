//! Home for the session on screen (`docs/design/home.md`): the space's front page as the
//! host keeps it, the live data of its blocks, and the edits and acts this device sends.
//! The host is authoritative: Home and its data are only ever what it last sent, and an
//! edit is the host's ops ([`HomeOp`]), applied by the host and announced back.
//!
//! A member's device asks with [`freespeak_core::client::ClientHandle`] and hears back as
//! [`SpaceEvent`]s (applied here from [`crate::model::apply_space`]); the hosting device
//! asks its own [`freespeak_core::host::HostHandle`], which answers at once. The views
//! (`views/home_board.rs`) read what is kept here and call in to act.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use freespeak_core::home::{Home, HomeOp};
use freespeak_core::home_data::{BlockView, HomeAct, VALUES_BLOCK};
use freespeak_core::roles::{PERM_ADD_WIDGETS, PERM_EDIT_HOME, PERM_POST_HOME};
use freespeak_core::space::SpaceEvent;

use crate::model::{Live, Model, Screen, SessionState};

/// How long the host may take to answer before it is asked again (an answer can be lost
/// to the host's rate limit).
const ANSWER_WAIT: Duration = Duration::from_secs(4);

/// What this device knows of the session's Home.
pub struct HomeState {
    /// The session it belongs to (its address while it lives).
    token: usize,
    /// Home as the host last sent it (as this member may see it).
    pub home: Option<Home>,
    /// Live data by block ([`VALUES_BLOCK`]: the values bots publish).
    pub data: HashMap<u64, BlockView>,
    pub(crate) widgets: RefCell<crate::views::home_board::ScriptCache>,
    /// Bumped when Home itself changed.
    pub rev: u64,
    /// Bumped when a block's data changed, or an act was refused.
    pub data_rev: u64,
    /// Home is on screen instead of a room. A space opens on it.
    pub shown: bool,
    /// The page on screen (0: the first one).
    pub page: u64,
    /// This device's preferred Home page in this hub. Zero follows the hub's order.
    pub start_page: u64,
    /// Why the last edit was refused, until the next edit.
    pub rejected: Option<String>,
    /// Why the last act was refused, until the next act.
    pub refused: Option<String>,
    /// Bumped when an edit of ours was answered (taken or refused).
    pub answered: u64,
    /// A member's edit on its way: the version it was made on, its ops, when it went.
    sending: Option<(u64, Vec<HomeOp>, Instant)>,
    /// Home was asked for then, and has not come yet.
    asked: Option<Instant>,
    /// Home changed while it was not on screen: ask again when it is.
    stale: bool,
    /// Home opened on a cached layout. Pick its landing page again when the fresh layout arrives.
    landing_on_refresh: bool,
}

impl HomeState {
    fn new(token: usize, s: &SessionState) -> Self {
        let start_page = std::fs::read_to_string(s.session_dir.join("home-start-page.txt"))
            .ok().and_then(|text| text.trim().parse().ok()).unwrap_or(0);
        HomeState {
            token,
            home: None,
            data: HashMap::new(),
            widgets: RefCell::default(),
            rev: 0,
            data_rev: 0,
            shown: !s.is_dm && !s.compose.workspace.has_destination(),
            page: start_page,
            start_page,
            rejected: None,
            refused: None,
            answered: 0,
            sending: None,
            asked: None,
            stale: true,
            landing_on_refresh: false,
        }
    }

    /// The version of Home this device has (0: none).
    pub fn version(&self) -> u64 {
        self.home.as_ref().map_or(0, |h| h.version)
    }

    /// An edit of ours is on its way to the host.
    pub fn sending(&self) -> bool {
        self.sending.is_some()
    }
}

thread_local! {
    /// Home per session, by the session's folder. Only the session on screen is kept.
    static STATES: RefCell<HashMap<PathBuf, HomeState>> = RefCell::new(HashMap::new());
}

/// Lets go of the Home kept for the session that is closing.
pub fn forget() {
    STATES.with(|all| all.borrow_mut().clear());
}

/// Runs `f` on the Home of session `s` (made when the session is new to it).
fn with_state<T>(s: &SessionState, f: impl FnOnce(&mut HomeState) -> T) -> T {
    let key = s.session_dir.clone();
    let token = s as *const SessionState as usize;
    STATES.with(|all| {
        let mut all = all.borrow_mut();
        all.retain(|k, _| *k == key);
        let h = all.entry(key).or_insert_with(|| HomeState::new(token, s));
        if h.token != token {
            *h = HomeState::new(token, s);
        }
        f(h)
    })
}

/// Reads the session's Home with `f`; `None` without a session.
pub fn read<T>(m: &Model, f: impl FnOnce(&SessionState, &HomeState) -> T) -> Option<T> {
    match &m.screen {
        Screen::Session(s) => Some(with_state(s, |h| f(s, h))),
        _ => None,
    }
}

/// Changes the session's Home with `f`, if there is a session.
pub fn update<T>(m: &mut Model, f: impl FnOnce(&SessionState, &mut HomeState) -> T) -> Option<T> {
    match &m.screen {
        Screen::Session(s) => Some(with_state(s, |h| f(s, h))),
        _ => None,
    }
}

pub fn is_shown(s: &SessionState) -> bool {
    with_state(s, |h| h.shown)
}

/// Whether Home is on screen in this session.
pub fn shown(m: &Model) -> bool {
    read(m, |_, h| h.shown).unwrap_or(false)
}

/// Shows Home (asking for what changed while it was away), or leaves it for a room.
pub fn set_shown(s: &SessionState, on: bool) {
    with_state(s, |h| {
        if h.shown == on {
            return;
        }
        h.shown = on;
        if on {
            h.landing_on_refresh = h.stale || h.asked.is_some();
            if let Some(home) = &h.home {
                h.page = landing_page(home, h.start_page);
            }
            refresh(s, h);
        }
    });
}

/// Whether this member may do what `perm` allows (the host may do everything).
pub fn may(s: &SessionState, perm: u32) -> bool {
    s.is_host || s.role_state.has(&s.own_fp, None, perm)
}

/// May change Home's pages, sections and blocks.
pub fn may_edit(s: &SessionState) -> bool {
    !s.is_dm && may(s, PERM_EDIT_HOME)
}

/// May post to feeds and events.
pub fn may_post(s: &SessionState) -> bool {
    may(s, PERM_POST_HOME)
}

/// May add custom (script) widgets.
pub fn may_add_widgets(s: &SessionState) -> bool {
    may(s, PERM_ADD_WIDGETS)
}

/// The blocks whose live data a view needs: posts and events, polls, and the values the
/// host and its bots publish when any block shows them. `page` limits it to one page.
fn data_blocks(home: &Home, page: Option<u64>) -> Vec<u64> {
    let mut out = Vec::new();
    let mut values = false;
    let pages = home.pages.iter().filter(|p| page.is_none_or(|id| p.id == id));
    for b in pages.flat_map(|p| &p.sections).flat_map(|s| &s.blocks) {
        match b.kind.as_str() {
            "feed" | "events" | "poll" => out.push(b.id),
            "stats" | "feed-bot" | "built" => values = true,
            k if k.starts_with("script:") => values = true,
            _ => {}
        }
    }
    if values {
        out.push(VALUES_BLOCK);
    }
    out
}

/// Asks for Home (and, once it is here, its data).
fn fetch_home(s: &SessionState, h: &mut HomeState) {
    h.stale = false;
    match &s.live {
        Live::Host(host) => match host.home() {
            Ok(home) => set_home(s, h, home),
            Err(e) => h.rejected = Some(crate::lang::error(&e)),
        },
        Live::Client(c) => {
            if c.request_home(h.version()).is_ok() {
                h.asked = Some(Instant::now());
            }
        }
    }
}

/// Asks for one block's data.
fn fetch_data(s: &SessionState, h: &mut HomeState, block: u64) {
    match &s.live {
        Live::Host(host) => {
            if let Ok(view) = host.home_data(block) {
                h.data.insert(block, view);
                h.data_rev += 1;
            }
        }
        Live::Client(c) => {
            let _ = c.request_home_data(block);
        }
    }
}

/// Asks for whatever may have changed while Home was not on screen.
fn refresh(s: &SessionState, h: &mut HomeState) {
    if h.stale || h.home.is_none() {
        fetch_home(s, h);
    } else if let Some(home) = &h.home {
        for b in data_blocks(home, Some(h.page)) {
            fetch_data(s, h, b);
        }
    }
}

/// Home arrived: keep it, forget data of blocks that are gone, and ask for the data shown.
fn set_home(s: &SessionState, h: &mut HomeState, home: Home) {
    let keep: HashSet<u64> = data_blocks(&home, None).into_iter().collect();
    h.data.retain(|b, _| keep.contains(b));
    if h.landing_on_refresh || !home.pages.iter().any(|p| p.id == h.page) {
        h.page = landing_page(&home, h.start_page);
    }
    // Only the page on screen: the others are asked for when they are opened.
    let wanted = data_blocks(&home, Some(h.page));
    h.landing_on_refresh = false;
    h.home = Some(home);
    h.asked = None;
    h.rev += 1;
    if h.shown {
        for b in wanted {
            fetch_data(s, h, b);
        }
    }
}

/// What the host said about Home (from [`crate::model::apply_space`]).
pub fn apply(s: &SessionState, ev: SpaceEvent) {
    with_state(s, |h| match ev {
        SpaceEvent::Home { version, home } => {
            h.asked = None;
            if h.sending.as_ref().is_some_and(|(base, _, _)| version > *base) {
                h.sending = None;
                h.answered += 1;
            }
            if let Some(home) = home {
                set_home(s, h, *home);
            } else {
                h.landing_on_refresh = false;
            }
        }
        SpaceEvent::HomeChanged { version } => {
            let have = h.version();
            if version <= have {
                return;
            }
            // Our own edit, and nothing else in between: the host applied exactly these
            // ops, so Home follows here without asking for it whole.
            if let Some((base, ops, _)) = h.sending.take() {
                h.answered += 1;
                let next = h.home.as_ref().filter(|_| base == have && version == have + 1).and_then(|cur| cur.apply(&ops).ok());
                if let Some(next) = next.filter(|n| n.version == version) {
                    set_home(s, h, next);
                    return;
                }
            }
            if h.shown {
                fetch_home(s, h);
            } else {
                h.stale = true;
            }
        }
        SpaceEvent::HomeRejected { reason, .. } => {
            h.sending = None;
            h.answered += 1;
            h.rejected = Some(reason);
            fetch_home(s, h);
        }
        SpaceEvent::HomeData { block, view } => {
            h.data.insert(block, view);
            h.data_rev += 1;
        }
        SpaceEvent::HomeDataChanged { block, .. } => {
            let wanted = h.home.as_ref().is_some_and(|home| data_blocks(home, Some(h.page)).contains(&block));
            if h.shown && wanted {
                fetch_data(s, h, block);
            }
        }
        SpaceEvent::HomeActRefused { reason, .. } => {
            h.refused = Some(reason);
            h.data_rev += 1;
        }
        _ => {}
    });
}

/// Sends an edit made on the Home this device has. The host's own edits are answered at
/// once; a member's come back as [`SpaceEvent::HomeChanged`] or
/// [`SpaceEvent::HomeRejected`]. False when it could not be sent.
pub fn edit(s: &SessionState, ops: Vec<HomeOp>) -> bool {
    with_state(s, |h| {
        h.rejected = None;
        let base = h.version();
        match &s.live {
            Live::Host(host) => {
                let res = host.edit_home(base, ops);
                h.answered += 1;
                if let Err(e) = &res {
                    h.rejected = Some(crate::lang::error(e));
                }
                fetch_home(s, h);
                res.is_ok()
            }
            Live::Client(c) => match c.edit_home(base, &ops) {
                Ok(_) => {
                    h.sending = Some((base, ops, Instant::now()));
                    true
                }
                Err(e) => {
                    h.rejected = Some(crate::lang::error(&e));
                    h.answered += 1;
                    false
                }
            },
        }
    })
}

/// Acts on a block: react, comment, vote, RSVP, post.
pub fn act(s: &SessionState, block: u64, act: HomeAct) {
    with_state(s, |h| {
        h.refused = None;
        match &s.live {
            Live::Host(host) => match host.home_act(block, act) {
                Ok(_) => fetch_data(s, h, block),
                Err(e) => {
                    h.refused = Some(crate::lang::error(&e));
                    h.data_rev += 1;
                }
            },
            Live::Client(c) => {
                if let Err(e) = c.home_act(block, &act) {
                    h.refused = Some(crate::lang::error(&e));
                    h.data_rev += 1;
                }
            }
        }
    });
}

/// Once a second while Home is on screen: asks for Home the first time, and again when an
/// answer is overdue (the host drops requests over its rate limit).
pub fn pump(s: &SessionState) {
    with_state(s, |h| {
        if !h.shown {
            return;
        }
        let late = |at: &Instant| at.elapsed() > ANSWER_WAIT;
        if h.sending.as_ref().is_some_and(|(_, _, at)| at.elapsed() > ANSWER_WAIT * 2) {
            h.sending = None;
            h.answered += 1;
            fetch_home(s, h);
        } else if ((h.home.is_none() || h.stale) && h.asked.as_ref().is_none_or(late)) || h.asked.as_ref().is_some_and(late) {
            fetch_home(s, h);
        }
    });
}

/// Shows page `id`.
pub fn set_page(s: &SessionState, id: u64) {
    with_state(s, |h| {
        h.landing_on_refresh = false;
        let changed = h.page != id;
        h.page = id;
        if changed && h.shown {
            let wanted = h.home.as_ref().map(|home| data_blocks(home, Some(id))).unwrap_or_default();
            for b in wanted {
                fetch_data(s, h, b);
            }
        }
    });
}

fn landing_page(home: &Home, preferred: u64) -> u64 {
    home.pages.iter().find(|p| p.id == preferred).or(home.pages.first()).map_or(0, |p| p.id)
}

/// Changes only the local landing page. Keep the current tab open until Home opens again.
pub fn prefer_current_page(s: &SessionState, prefer: bool) -> freespeak_core::error::Result<()> {
    with_state(s, |h| {
        let id = if prefer { h.page } else { 0 };
        freespeak_core::storage::atomic_write(&s.session_dir.join("home-start-page.txt"), id.to_string().as_bytes())?;
        h.start_page = id;
        Ok(())
    })
}
