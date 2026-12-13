//! The chat of the current text room: messages in a chat list (it follows new ones at the
//! bottom, stays put while you read higher up, days get a header), each message one rich
//! paragraph with its links and FreeSpeak's emoji, replies, edits, deletes, reactions,
//! files, transfers with their pictures and GIFs, bot cards and buttons; the hover toolbar
//! on each message; and the message box with `:name` completion and slash commands.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use freespeak_core::art;
use freespeak_core::bots::{ButtonStyle, Callback, CallbackKind, Component, MessageId, RichMessage};
use freespeak_core::link_safety::{self, is_executable_name};
use freespeak_core::scan::{FlagAction, ScanStatus};
use freespeak_core::transfer::{self, ControlKind, TransferId};
use remedy_ui::a11y::{Live as A11yLive, Role, Semantics};
use remedy_ui::core::{Insets, Vec2};
use remedy_ui::host::{EnterKey, FileDialog};
use remedy_ui::input::{Key, Modifiers};
use remedy_ui::layout::{Align, Justify, Length};
use remedy_ui::reactive::{Memo, Signal};
use remedy_ui::widgets as w;
use remedy_ui::{show, El, Ui};

use crate::emoji::{self, Chip};
use crate::fs::Fs;
use crate::lang::t;
use crate::model::{self, ChatAction, ChatLine, Live, Model, Screen};
use crate::tf;
use crate::views::rich::{self, Target};
use crate::views::session::{on_session, with_session};

/// One line of the chat, as the list compares it.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Text(TextLine),
    File(FileLine),
    Transfer(XferLine),
    /// A notice from FreeSpeak itself, with when it was added.
    System { n: usize, text: String, at: SystemTime },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Head {
    pub name: String,
    pub fp: String,
    pub at: SystemTime,
    pub grouped: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    pub head: Head,
    pub text: String,
    pub is_bot: bool,
    pub rich: Option<RichMessage>,
    pub id: MessageId,
    pub sticker: Option<String>,
    pub own: bool,
    pub can_delete: bool,
    pub edited: bool,
    pub deleted: bool,
    pub saved: bool,
    pub can_save: bool,
    pub reply: Option<(String, String)>,
    pub reactions: Vec<Chip>,
    pub confirming: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileLine {
    pub head: Head,
    pub filename: String,
    pub scan: ScanStatus,
    pub idx: usize,
    pub blocked: bool,
    pub from_bot: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct XferLine {
    pub head: Head,
    pub held: bool,
    pub bytes: u64,
    pub id: TransferId,
    pub filename: String,
    pub received: u32,
    pub total: u32,
    pub outbound: bool,
    pub paused: bool,
    pub cancelled: bool,
    pub failed: Option<String>,
    pub path: Option<PathBuf>,
    /// What to show of one sent from here.
    pub source: Option<PathBuf>,
    pub flags: u32,
    pub scan: Option<ScanStatus>,
    pub blocked: bool,
}

impl Line {
    fn key(&self) -> String {
        match self {
            Line::Text(l) => format!("t{}", hex(&l.id)),
            Line::File(f) => format!("f{}", f.idx),
            Line::Transfer(x) => format!("x{}", hex(&x.id.0)),
            Line::System { n, .. } => format!("s{n}"),
        }
    }

    /// A file that is on this device, whole.
    pub fn is_here(&self) -> bool {
        matches!(self, Line::Transfer(x) if x.shown().is_some())
    }

    fn at(&self) -> Option<SystemTime> {
        match self {
            Line::Text(l) => Some(l.head.at),
            Line::File(f) => Some(f.head.at),
            Line::Transfer(x) => Some(x.head.at),
            Line::System { .. } => None,
        }
    }
}

fn hex(b: &[u8]) -> String {
    use std::fmt::Write;
    b.iter().fold(String::with_capacity(b.len() * 2), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    })
}

/// Messages from the same person within five minutes share one header.
fn same_group(last: &Option<(String, SystemTime)>, fp: &str, at: SystemTime) -> bool {
    matches!(last, Some((prev, t)) if prev == fp && at.duration_since(*t).unwrap_or_default().as_secs() <= 5 * 60)
}

/// The current room's lines.
pub fn lines(m: &Model) -> Vec<Line> {
    let Screen::Session(s) = &m.screen else { return Vec::new() };
    let labels = model::space_view_labels(&s.members);
    let room = s.current_text_room;
    let moderator = s.role_state.has(&s.own_fp, Some(room), freespeak_core::roles::PERM_MANAGE_MESSAGES);
    let block_flagged = m.settings.scan_on_flag == FlagAction::Block;
    // Built once, on the first reply; a later message with the same id wins, as the old backward scan did.
    let quoted = std::cell::OnceCell::new();
    let quote_of = |target: &MessageId| -> Option<(String, String)> {
        let q = *quoted
            .get_or_init(|| {
                s.messages.iter().filter_map(|e| match &e.line {
                    ChatLine::Text(q) => Some((q.msg_id, q)),
                    _ => None,
                }).collect::<HashMap<_, _>>()
            })
            .get(target)?;
        Some((
            labels.get(&q.fingerprint).cloned().unwrap_or_else(|| q.pseudonym.clone()),
            if s.compose.deleted.contains(target) { t("This message was deleted.").to_owned() } else { model::short_quote(&q.text) },
        ))
    };
    let mut last: Option<(String, SystemTime)> = None;
    let mut out = Vec::new();
    for (idx, entry) in s.messages.iter().enumerate().filter(|(_, e)| model::message_in_room(&e.line, room)) {
        let at = entry.at;
        let head = |fp: &str, name: String, last: &Option<(String, SystemTime)>| Head { name, fp: fp.to_owned(), at, grouped: same_group(last, fp, at) };
        match &entry.line {
            ChatLine::Text(msg) => {
                let mut name = labels.get(&msg.fingerprint).cloned().unwrap_or_else(|| msg.pseudonym.clone());
                if msg.is_bot {
                    name.push_str(t("  · bot"));
                }
                let h = head(&msg.fingerprint, name, &last);
                last = Some((msg.fingerprint.clone(), at));
                out.push(Line::Text(TextLine {
                    head: h,
                    text: msg.text.clone(),
                    is_bot: msg.is_bot,
                    rich: msg.rich.as_ref().map(|r| (**r).clone()),
                    id: msg.msg_id,
                    sticker: msg.sticker.clone(),
                    own: msg.fingerprint == s.own_fp,
                    can_delete: msg.msg_id != [0u8; 16] && (msg.fingerprint == s.own_fp || moderator),
                    edited: s.compose.edited.contains(&msg.msg_id),
                    deleted: s.compose.deleted.contains(&msg.msg_id),
                    saved: s.local_chat.saved(s.current_text_room, &msg.msg_id),
                    can_save: msg.msg_id != [0; 16] && !msg.locked && !s.compose.deleted.contains(&msg.msg_id),
                    reply: msg
                        .rich
                        .as_ref()
                        .and_then(|r| r.reply_to)
                        .map(|target| quote_of(&target).unwrap_or_else(|| (String::new(), t("An earlier message").to_owned()))),
                    reactions: s.reactions.get(&msg.msg_id).cloned().unwrap_or_default(),
                    confirming: s.compose.confirm_delete == Some(msg.msg_id),
                }));
            }
            ChatLine::File(f) => {
                let bot = s.role_state.is_bot(&f.fingerprint);
                let mut name = labels.get(&f.fingerprint).cloned().unwrap_or_else(|| f.pseudonym.clone());
                if bot {
                    name.push_str(t("  · bot"));
                }
                let h = head(&f.fingerprint, name, &last);
                last = Some((f.fingerprint.clone(), at));
                out.push(Line::File(FileLine {
                    head: h,
                    filename: f.filename.clone(),
                    scan: f.scan.clone(),
                    idx,
                    blocked: (f.scan.is_flagged() && block_flagged) || (bot && is_executable_name(&f.filename)),
                    from_bot: bot,
                }));
            }
            ChatLine::Transfer(tr) => {
                let bot = s.role_state.is_bot(&tr.fp);
                let mut name = labels.get(&tr.fp).cloned().unwrap_or_else(|| tr.name.clone());
                if bot {
                    name.push_str(t("  · bot"));
                }
                let h = head(&tr.fp, name, &last);
                last = Some((tr.fp.clone(), at));
                out.push(Line::Transfer(XferLine {
                    head: h,
                    held: tr.held,
                    bytes: tr.bytes,
                    id: tr.id,
                    filename: tr.filename.clone(),
                    received: tr.received,
                    total: tr.total,
                    outbound: tr.outbound,
                    paused: tr.paused,
                    cancelled: tr.cancelled,
                    failed: tr.failed.clone(),
                    path: tr.path.clone(),
                    source: tr.source.clone().filter(|_| !tr.cancelled),
                    flags: tr.flags,
                    scan: tr.scan.clone(),
                    blocked: (tr.scan.as_ref().is_some_and(ScanStatus::is_flagged) && block_flagged) || (bot && is_executable_name(&tr.filename)),
                }));
            }
            ChatLine::System(text) => {
                last = None;
                out.push(Line::System { n: idx, text: text.clone(), at });
            }
        }
    }
    out
}

/// The day a line belongs to, for the headers between days.
fn day_of(line: &Line) -> String {
    let Some(at) = line.at() else { return String::new() };
    let unix = at.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64 + model::local_utc_offset_secs();
    let days = unix.div_euclid(86_400);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64 + model::local_utc_offset_secs();
    let today = now.div_euclid(86_400);
    if days == today {
        return t("Today").to_owned();
    }
    if days == today - 1 {
        return t("Yesterday").to_owned();
    }
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{y}-{mo:02}-{d:02}")
}

/// The chat and the message box.
pub fn chat(ui: &Ui, fs: &Fs) -> El {
    // Each text node gets its own virtual list, including its independent follow position.
    let f = fs.clone();
    let node = Memo::new(move || {
        f.revs.screen.get();
        f.revs.rooms.get();
        f.revs.compose.get();
        f.with(|m| m.session_ref().filter(|s| !s.compose.workspace.is_restoring())
            .map(|s| (s.compose.workspace.visit, s.current_text_room)))
    });
    let holder = w::column(ui).grow(1.0).fill_width().layout(|l| l.min_height = Length::Px(0.0));
    let (panel, u, f) = (holder.clone(), ui.clone(), fs.clone());
    let transcript = holder.bind(move || {
        let node = node.get();
        remedy_ui::reactive::untrack(|| {
            panel.clear();
            if let Some((visit, room)) = node {
                let _ = panel.clone().child(chat_node(&u, &f, visit, room));
            }
        });
    });
    let unit = ui.theme().spacing.unit;
    let background = super::node_style::background(fs, false);
    let panel = w::column(ui).grow(1.0).fill_width()
        .paint(move |cx| super::node_style::paint_background(cx, background.get()))
        .child(game_files(ui, fs)).child(transcript).child(composer(ui, fs));
    let (view, height) = (panel.clone(), fs.room_height);
    panel.bind(move || {
        let compact = height.get() < 440.0;
        let _ = view.clone().layout(|l| l.min_height = Length::Px(if compact { 0.0 } else { 120.0 }))
            .padding(Insets::symmetric(if compact { unit } else { unit * 2.0 }, unit * 4.0))
            .gap(if compact { 0.0 } else { unit * 2.0 });
    })
}

const CHAT_ROW_ESTIMATE: f32 = 56.0;
type MountedRows = Rc<RefCell<HashMap<String, El>>>;

fn chat_node(ui: &Ui, fs: &Fs, visit: Option<std::time::Instant>, room: u32) -> El {
    let unit = ui.theme().spacing.unit;
    let (rev, compose, settings, members) = (fs.revs.chat, fs.revs.compose, fs.revs.settings, fs.revs.members);
    let f1 = fs.clone();
    let all = Memo::new(move || {
        rev.get();
        compose.get();
        members.get();
        settings.get();
        f1.with(lines)
    });
    // Each line's place by key, built once per change so every mounted row finds its line without a scan.
    let index = Memo::new(move || all.with(|v| {
        let mut m = HashMap::with_capacity(v.len());
        for (i, l) in v.iter().enumerate() {
            m.entry(l.key()).or_insert(i); // the first line with a key wins, as a search from the start would
        }
        m
    }));
    let items: Signal<Vec<Line>> = Signal::new(Vec::new());
    let state = remedy_ui::data::ChatState::new();
    let f2 = fs.clone();
    let rows: MountedRows = Rc::default();
    let mounted = rows.clone();
    let list = remedy_ui::data::chat_list(
        ui,
        t("Messages"),
        items,
        Line::key,
        day_of,
        CHAT_ROW_ESTIMATE,
        // The list keeps a row while its key stays; the row follows its line (reactions,
        // edits, deletion, the delete question, transfer progress) and redraws when it changes.
        move |ui, line| {
            let key = line.key();
            let row = live_row(ui, &f2, all, index, line);
            mounted.borrow_mut().insert(key.clone(), row.clone());
            let mounted = mounted.clone();
            row.on_removed(move || { mounted.borrow_mut().remove(&key); })
        },
        &state,
        || {},
    ).bind(move || items.set_if_changed(all.get()));
    let mut jump = ui.el("chat_jump_placeholder");
    for part in list.child_elements() {
        if part.info().is_some_and(|i| i.widget == "button") {
            part.remove();
        } else if part.info().is_some_and(|i| i.widget == "scroll") {
            jump = reading_controls(ui, fs, &part, state, all, rows.clone(), visit, room);
        } else if part.info().is_some_and(|i| i.widget == "label" || i.widget == "text") {
            // The day floating over the list covered the names and times under it: it keeps to
            // the corner, and shows only while reading back (the newest messages are under
            // their day). Faded, not hidden: the list itself hides and shows it.
            let chip = part.layout(|l| {
                l.align_self = None;
                l.inset = Insets { top: 8.0, end: 20.0, start: remedy_ui::layout::AUTO, bottom: remedy_ui::layout::AUTO };
            });
            let c2 = chip.clone();
            let _ = chip.bind(move || {
                let _ = c2.clone().style(remedy_ui::style::StylePatch::new().opacity(if state.at_end.get() { 0.0 } else { 1.0 }));
            });
        }
    }
    w::column(ui)
        .grow(1.0)
        .fill_width()
        .layout(|l| l.min_height = Length::Px(0.0))
        .gap(unit)
        .child(list.grow(1.0))
        .child(jump)
}

/// The virtual list supplies follow-on-append. Keep the top visible message as the bookmark,
/// and restore it by estimating the scroll to its row and correcting after it is mounted.
#[allow(clippy::too_many_arguments)]
fn reading_controls(ui: &Ui, fs: &Fs, scroll: &El, state: remedy_ui::data::ChatState,
    all: Memo<Vec<Line>>, rows: MountedRows, visit: Option<std::time::Instant>, room: u32) -> El {
    let bookmark = fs.with(|m| m.session_ref().and_then(|s| s.compose.workspace.anchors.get(&room).cloned()));
    let resume = Rc::new(RefCell::new(bookmark));
    let waiting = Signal::new(resume.borrow().is_some());
    let f = fs.clone();
    let clear = resume.clone();
    let jump = move || {
        clear.borrow_mut().take();
        waiting.set_if_changed(false);
        state.jump_to_latest();
        crate::text_workspace::read_position(&f, room, None);
    };
    let button = w::button(ui, t("Jump to latest"), jump.clone()).variant("primary");
    let primary = Modifiers::primary(ui.platform());
    let _ = scroll.parent().map(|el| el.on_key_capture(move |event| {
        if event.pressed && event.key == Key::End && event.modifiers == primary {
            jump();
            return true;
        }
        false
    }));
    let label = w::text(ui, "").variant("muted");
    let (badge, f) = (label.clone(), fs.clone());
    let unread = Memo::new(move || {
        f.revs.rooms.get();
        f.with(|m| m.session_ref().and_then(|s| s.unread.get(&room).copied()).unwrap_or_default())
    });
    let bar = w::wrap(ui).fill_width().gap(ui.theme().spacing.unit * 2.0).align(Align::Center)
        .child(button.clone()).child(label);
    let controls = bar.clone();
    let _ = bar.clone().bind(move || {
        let count = unread.get();
        let visible = waiting.get() || !state.at_end.get() || count > 0;
        let _ = controls.clone().hidden(!visible);
        let _ = button.clone().hidden(!visible);
        let caption = tf!("{} unread", count);
        let _ = badge.clone().hidden(count == 0).text(caption.clone())
            .semantics(Semantics::new(Role::Status).label(caption).live(A11yLive::Polite));
    });
    let tracker = Reader { ui: ui.clone(), fs: fs.clone(), scroll: scroll.clone(), state, all, rows,
        resume, waiting, visit, room, started: Cell::new(false), requested: Cell::new(None), missing_since: Cell::new(None) };
    Rc::new(tracker).sample_later();
    bar
}

struct Reader {
    ui: Ui,
    fs: Fs,
    scroll: El,
    state: remedy_ui::data::ChatState,
    all: Memo<Vec<Line>>,
    rows: MountedRows,
    resume: Rc<RefCell<Option<String>>>,
    waiting: Signal<bool>,
    visit: Option<std::time::Instant>,
    room: u32,
    started: Cell<bool>,
    requested: Cell<Option<(Option<u64>, std::time::Instant)>>,
    /// When the saved row was first looked for and not found.
    missing_since: Cell<Option<std::time::Instant>>,
}

/// How long a saved reading place that cannot be found is waited on.
const BOOKMARK_GRACE: Duration = Duration::from_secs(5);

impl Reader {
    fn sample_later(self: Rc<Self>) {
        let ui = self.ui.clone();
        // shortcut: no shown-again hook to restart from, so hidden in the tray it only slows to 1 s.
        // Unfocused (minimized, or behind a game) sample() does nothing: no need to wake often.
        let idle = crate::background::bridge().is_hidden() || !self.fs.with(|m| m.focused);
        let every = if idle { 1000 } else { 120 };
        let _ = ui.after(Duration::from_millis(every), move || {
            if self.scroll.info().is_some() {
                self.sample();
                self.sample_later();
            }
        });
    }

    fn sample(&self) {
        let active = self.fs.with(|m| m.focused && !crate::background::bridge().is_hidden() && m.session_ref().is_some_and(|s| {
            s.compose.workspace.visit == self.visit && s.current_text_room == self.room
                && (!crate::home::is_shown(s) || m.settings.chat_panel.floating)
        }));
        let Some(view) = self.scroll.bounds().filter(|r| r.height() > 0.0 && r.width() > 0.0) else { return };
        if !active || self.fs.overlay.get_untracked().ok() != Some(crate::fs::Overlay::None) { return; }
        let resume = self.resume.borrow().clone();
        if let Some(key) = resume {
            let y = self.ui.scroll_offset(self.scroll.id()).y;
            let delta = self.rows.borrow().get(&key).and_then(El::bounds).map(|row| row.min.y - view.min.y);
            if let Some(delta) = delta {
                if delta.abs() > 2.0 {
                    self.scroll.scroll_to_exact(Vec2::new(0.0, (y + delta).max(0.0)));
                }
                // A saved row may be so close to the end that it cannot be aligned at the top.
                self.resume.borrow_mut().take();
                self.waiting.set_if_changed(false);
                self.started.set(true);
            } else if let Some(target) = self.all.with(|lines| lines.iter().position(|line| line.key() == key)) {
                let first = self.all.with(|lines| {
                    let rows = self.rows.borrow();
                    lines.iter().enumerate().find_map(|(index, line)| {
                        let row = rows.get(&line.key())?.bounds()?;
                        (row.max.y > view.min.y).then_some((index, row.min.y))
                    })
                });
                if let Some((first, top)) = first {
                    let seek = y + (target as f32 - first as f32) * CHAT_ROW_ESTIMATE + top - view.min.y;
                    self.scroll.scroll_to_exact(Vec2::new(0.0, seek.max(0.0)));
                }
            } else if !self.load_older(false) && self.missing_for_good() {
                // The saved row is not here and there is nothing older to fetch
                // (deleted, or past what the hub keeps): give it up rather than
                // wait on it for good with "Jump to latest" stuck on screen.
                self.resume.borrow_mut().take();
                self.waiting.set_if_changed(false);
                self.started.set(true);
                self.state.jump_to_latest();
                crate::text_workspace::read_position(&self.fs, self.room, None);
            }
            return;
        }
        if !self.started.get() && self.all.with(|lines| !lines.is_empty()) {
            self.started.set(true);
            self.state.jump_to_latest();
            return;
        }
        if self.state.at_end.get_untracked().unwrap_or(true) {
            if !self.load_older(true) && self.all.with(|lines| lines.iter().any(|line| !matches!(line, Line::System { .. }))) {
                crate::text_workspace::read_position(&self.fs, self.room, None);
            }
            return;
        }
        let near_latest = self.all.with(|lines| lines.last().is_some_and(|last| {
            self.rows.borrow().get(&last.key()).and_then(El::bounds)
                .is_some_and(|row| row.max.y <= view.max.y + 24.0)
        }));
        if near_latest {
            self.state.jump_to_latest();
            return;
        }
        let top = self.rows.borrow().iter().filter_map(|(key, el)| {
            let row = el.bounds()?;
            (row.max.y > view.min.y && row.min.y < view.max.y && key.starts_with('t')
                && key.as_bytes()[1..].iter().any(|&b| b != b'0')).then_some((row.min.y, key.clone()))
        }).min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, key)) = top {
            crate::text_workspace::read_position(&self.fs, self.room, Some(key));
        }
        if self.ui.scroll_offset(self.scroll.id()).y < CHAT_ROW_ESTIMATE * 2.0 {
            let _ = self.load_older(false);
        }
    }

    /// Whether the saved row has been looked for long enough, with messages
    /// on screen and nothing left to fetch, to call it gone. Messages kept on
    /// this device can arrive a moment after the node opens.
    fn missing_for_good(&self) -> bool {
        if !self.all.with(|lines| lines.iter().any(|line| !matches!(line, Line::System { .. }))) {
            return false;
        }
        let since = self.missing_since.get().unwrap_or_else(|| {
            let now = std::time::Instant::now();
            self.missing_since.set(Some(now));
            now
        });
        since.elapsed() >= BOOKMARK_GRACE
    }

    fn load_older(&self, latest_only: bool) -> bool {
        let page = self.fs.with(|m| m.session_ref().and_then(|s| {
            let oldest = s.history.oldest.get(&self.room).copied();
            (s.rooms.room(self.room).is_some_and(|room| room.history) && !s.history.done.contains(&self.room))
                .then_some(oldest).filter(|oldest| !latest_only || oldest.is_none())
        }));
        if let Some(page) = page {
            if self.requested.get().is_none_or(|(prior, at)| prior != page || at.elapsed() >= model::HISTORY_WAIT)
                && crate::stage::request_older(&self.fs)
            {
                self.requested.set(Some((page, std::time::Instant::now())));
            }
            return true;
        }
        false
    }
}

/// A row that redraws its line whenever the line with its key changes.
fn live_row(ui: &Ui, fs: &Fs, all: Memo<Vec<Line>>, index: Memo<HashMap<String, usize>>, first: &Line) -> El {
    let key = first.key();
    let shown = std::rc::Rc::new(std::cell::RefCell::new(None::<Line>));
    let holder = ui.el("chat_line").column().fill_width();
    let (h2, u, f) = (holder.clone(), ui.clone(), fs.clone());
    let start = first.clone();
    holder.bind(move || {
        let at = index.with(|m| m.get(&key).copied());
        let now = all.with(|v| at.and_then(|i| v.get(i)).cloned()).unwrap_or_else(|| start.clone());
        if shown.borrow().as_ref() == Some(&now) {
            return;
        }
        remedy_ui::reactive::untrack(|| {
            h2.clear();
            let _ = h2.clone().child(row(&u, &f, &now));
        });
        *shown.borrow_mut() = Some(now);
    })
}

/// One line of the chat.
fn row(ui: &Ui, fs: &Fs, line: &Line) -> El {
    let unit = ui.theme().spacing.unit;
    match line {
        Line::System { text, .. } => w::row(ui)
            .fill_width()
            .gap(unit * 2.0)
            .align(Align::Center)
            .padding(Insets::symmetric(unit * 2.5, 0.0))
            .child(w::divider(ui, false).width(16.0))
            .child(w::text(ui, text.clone()).variant("muted").selectable(true)),
        Line::Text(l) => with_head(ui, fs, &l.head, text_body(ui, fs, l), Some(l)),
        Line::File(f) => with_head(ui, fs, &f.head, file_body(ui, fs, f), None),
        Line::Transfer(x) => with_head(ui, fs, &x.head, xfer_body(ui, fs, x), None),
    }
}

/// A message with its avatar, name and time, unless it continues the one before; and its
/// toolbar while the pointer is over it or it has focus. The toolbar has a place of its own
/// and never lies over the words: beside the name (whose line keeps room for it), or under
/// a message that continues the one before.
fn with_head(ui: &Ui, fs: &Fs, head: &Head, body: El, text: Option<&TextLine>) -> El {
    let unit = ui.theme().spacing.unit;
    let (compact, show_ts) = fs.with(|m| (m.settings.compact_chat, m.settings.show_timestamps));
    let pic = if compact { 22.0 } else { 28.0 };
    let l = text.filter(|l| l.id != [0u8; 16] && !l.deleted);
    // It shows while the pointer is on the message or keyboard focus is on it or inside it,
    // so Tab reaches its buttons from the message.
    let pointer = Signal::new(l.is_some_and(|l| l.confirming));
    let keys = Signal::new(false);
    let bar = l.map(|l| {
        let (u, f, l2) = (ui.clone(), fs.clone(), l.clone());
        show(ui, move || pointer.get() || keys.get(), move || toolbar(&u, &f, &l2)).el().layout(|l| l.shrink = 0.0)
    });
    let content = if head.grouped {
        let words = w::row(ui).fill_width().child(ui.el("indent").width(pic + unit * 2.0).layout(|l| l.shrink = 0.0)).child(body.grow(1.0));
        match bar.clone() {
            Some(b) => w::column(ui).fill_width().child(words).child(w::row(ui).fill_width().justify(Justify::End).child(b)),
            None => words,
        }
    } else {
        let mut name_row = w::row(ui)
            .gap(unit * 2.0)
            .align(Align::Center)
            .grow(1.0)
            .layout(|l| l.min_width = Length::Px(0.0))
            .child(super::session::author_name(ui, fs, &head.name, &head.fp).layout(|l| l.min_width = Length::Px(0.0)));
        if show_ts {
            name_row = name_row.child(w::text(ui, model::format_clock(head.at)).variant("small").nowrap().layout(|l| l.shrink = 0.0));
        }
        let mut top = w::row(ui).fill_width().gap(unit * 2.0).align(Align::Center).child(name_row);
        if let Some(b) = bar.clone() {
            // Room for the toolbar kept, so the words do not move when it shows.
            let room = ui.theme().spacing.control_height + unit;
            top = top.child(b).layout(move |l| l.min_height = Length::Px(room));
        }
        w::row(ui)
            .fill_width()
            .gap(unit * 2.0)
            .align(Align::Start)
            .child(crate::views::avatar(ui, fs, &head.fp, &head.name, pic))
            .child(w::column(ui).grow(1.0).gap(unit * 0.5).layout(|l| l.min_width = Length::Px(0.0)).child(top).child(body))
    };
    let pad = if compact { unit } else { unit * 2.0 };
    let line = w::column(ui).fill_width().padding(crate::views::ins(if head.grouped { 0.0 } else { pad }, 0.0, pad, 0.0)).child(content).variant("message");
    let Some(l) = l else {
        return line;
    };
    // "Delete for everyone?" is asked only while the pointer or the focus stays on the message.
    let (confirming, id) = (l.confirming, l.id);
    let drop_question = {
        let f = fs.clone();
        std::rc::Rc::new(move || {
            if confirming {
                f.act(move |m| {
                    on_session(m, |s, _| {
                        if s.compose.confirm_delete == Some(id) {
                            s.compose.confirm_delete = None;
                        }
                    })
                });
            }
        })
    };
    let d2 = drop_question.clone();
    let words = if l.text.trim().is_empty() { l.sticker.clone().unwrap_or_default() } else { l.text.clone() };
    let label = tf!("{}: {}", head.name, words);
    let line = line
        .focusable(true)
        .semantics(Semantics::new(Role::Group).label(label))
        .on_hover(move |on| {
            // A message redrawn under the pointer is still told the pointer left it.
            let _ = pointer.try_set(on);
            if !on && !keys.get_untracked().unwrap_or(false) {
                drop_question();
            }
        })
        .on_focus_within(move |on| {
            let _ = keys.try_set(on);
            if !on && !pointer.get_untracked().unwrap_or(false) {
                d2();
            }
        })
        // Up and Down move between messages; Tab goes into the message's buttons.
        .on_key({
            let u = ui.clone();
            move |e| {
            if !e.pressed || e.modifiers != Modifiers::NONE {
                return false;
            }
            match e.key {
                Key::ArrowDown => step_message(&u, true),
                Key::ArrowUp => step_message(&u, false),
                _ => false,
            }
        }});
    note_message(&line);
    refocus(fs, &line, id);
    line
}

thread_local! {
    /// The message lines on screen that take keyboard focus, for Up and Down.
    static MESSAGES: std::cell::RefCell<std::collections::HashSet<remedy_ui::view::ElementId>> = Default::default();
}

/// Keeps `line` in the set of focusable messages while it lives.
fn note_message(line: &El) {
    let id = line.id();
    MESSAGES.with(|m| m.borrow_mut().insert(id));
    let _ = line.clone().on_removed(move || {
        MESSAGES.with(|m| m.borrow_mut().remove(&id));
    });
}

/// Moves keyboard focus to the next (or previous) message below (or above) this one, past
/// the buttons between them; at the last (or first) it stays.
fn step_message(ui: &Ui, forward: bool) -> bool {
    let tree = ui.tree();
    let start = tree.focused();
    let from_y = start.and_then(|s| ui.element(s).bounds()).map(|b| b.min.y);
    let count = MESSAGES.with(|m| m.borrow().len()) * 16 + 16;
    for _ in 0..count {
        let to = if forward { tree.focus_next() } else { tree.focus_previous() };
        match to {
            Some(id) if MESSAGES.with(|m| m.borrow().contains(&id)) => {
                let y = ui.element(id).bounds().map(|b| b.min.y);
                let onward = match (from_y, y) {
                    (Some(a), Some(b)) => if forward { b > a } else { b < a },
                    _ => true,
                };
                if onward {
                    return true;
                }
                break;
            }
            Some(id) if Some(id) == start => return false,
            None => break,
            _ => {}
        }
    }
    // None further that way: focus goes back where it was.
    if let Some(s) = start {
        ui.element(s).focus();
    }
    false
}

/// Reply, copy, edit, delete (asked twice), and a reaction.
fn toolbar(ui: &Ui, fs: &Fs, l: &TextLine) -> El {
    let unit = ui.theme().spacing.unit;
    let quote_name = l.head.name.trim_end_matches(t("  · bot")).to_owned();
    let can_edit = l.own && l.sticker.is_none() && l.rich.as_ref().is_none_or(|r| r.cards.is_empty() && r.components.is_empty());
    let id = l.id;
    let mut actions: Vec<(&str, &str, ChatAction, &'static str)> = vec![
        (t("Reply"), t("Answer this message"), ChatAction::Reply { id, name: quote_name, text: l.text.clone() }, "quiet"),
        (t("Copy"), t("Copy the text"), ChatAction::Copy(l.text.clone()), "quiet"),
    ];
    if l.can_save {
        let (label, help) = if l.saved {
            ("★", t("Remove saved message"))
        } else {
            ("☆", t("Save message"))
        };
        actions.push((label, help, ChatAction::Save { id }, "quiet"));
    }
    if can_edit {
        actions.push((t("Edit"), t("Change your message (Up arrow edits your last one)"), ChatAction::Edit { id, text: l.text.clone() }, "quiet"));
    }
    if l.can_delete {
        if l.confirming {
            actions.push((t("Delete for everyone?"), t("This cannot be undone. People on older versions of FreeSpeak may still see it."), ChatAction::Delete { id }, "danger"));
        } else {
            actions.push((t("Delete"), t("Delete this message for everyone"), ChatAction::AskDelete { id }, "quiet"));
        }
    }
    let mut bar = w::row(ui).gap(unit).padding(Insets::all(unit * 0.5)).variant("toolbar").semantics(Semantics::new(Role::Toolbar).label(t("Message actions").to_owned()));
    for (at, (label, tip, action, variant)) in actions.into_iter().enumerate() {
        let f = fs.clone();
        let save = matches!(&action, ChatAction::Save { .. });
        let action = std::cell::RefCell::new(Some(action));
        let b = w::button(ui, label.to_owned(), move || {
            if let Some(a) = action.borrow().as_ref().map(clone_action) {
                // The message is drawn again (Delete asks twice): keyboard focus comes back to
                // the button in this place.
                REFOCUS.with(|r| r.set(Some((id, at))));
                f.act(move |m| m.do_chat_action(a));
            }
        })
        .variant(variant);
        w::tooltip(&b, tip.to_owned());
        let b = if save {
            b.semantics(Semantics::new(Role::Button).label(tip).action(remedy_ui::a11y::Action::Click))
        } else { b };
        bar = bar.child(b);
    }
    let f = fs.clone();
    let react = w::button(ui, "\u{263a}", move || f.act(move |m| m.do_chat_action(ChatAction::PickReaction { id })))
        .variant("quiet")
        .semantics(Semantics::new(Role::Button).label(t("Add a reaction").to_owned()).action(remedy_ui::a11y::Action::Click));
    w::tooltip(&react, t("Add a reaction"));
    // Left and Right move between the buttons; focus stays in the toolbar at its ends.
    let u = ui.clone();
    let bar = bar.child(react);
    let b2 = bar.clone();
    bar.on_key(move |e| {
        if !e.pressed || e.modifiers != Modifiers::NONE {
            return false;
        }
        let forward = match e.key {
            Key::ArrowRight => true,
            Key::ArrowLeft => false,
            _ => return false,
        };
        let tree = u.tree();
        let start = tree.focused();
        let to = if forward { tree.focus_next() } else { tree.focus_previous() };
        if !to.is_some_and(|t| tree.is_ancestor_or_self(b2.id(), t)) {
            if let Some(s) = start {
                u.element(s).focus();
            }
        }
        true
    })
}

thread_local! {
    /// A message whose toolbar button was pressed by keyboard, and which button, to give the
    /// focus back once the message is drawn again.
    static REFOCUS: std::cell::Cell<Option<(MessageId, usize)>> = const { std::cell::Cell::new(None) };
}

/// Puts focus back on the `at`th toolbar button of `line` (just drawn again), when the
/// press that redrew it came from the keyboard.
fn refocus(fs: &Fs, line: &El, id: MessageId) {
    let Some((want, at)) = REFOCUS.with(std::cell::Cell::get) else { return };
    if want != id {
        return;
    }
    REFOCUS.with(|r| r.set(None));
    let Some(app) = fs.app() else { return };
    let (line, ui) = (line.clone(), line.ui().clone());
    // After this frame: the line is placed and its toolbar shows once it has focus.
    app.after(std::time::Duration::ZERO, move || {
        if !ui.tree().contains(line.id()) {
            return;
        }
        line.focus();
        let tree = ui.tree();
        for _ in 0..=at {
            let _ = tree.focus_next();
        }
    });
}

fn clone_action(a: &ChatAction) -> ChatAction {
    match a {
        ChatAction::Save { id } => ChatAction::Save { id: *id },
        ChatAction::React { id, emoji } => ChatAction::React { id: *id, emoji: emoji.clone() },
        ChatAction::PickReaction { id } => ChatAction::PickReaction { id: *id },
        ChatAction::KeepSticker(s) => ChatAction::KeepSticker(s.clone()),
        ChatAction::Reply { id, name, text } => ChatAction::Reply { id: *id, name: name.clone(), text: text.clone() },
        ChatAction::Edit { id, text } => ChatAction::Edit { id: *id, text: text.clone() },
        ChatAction::AskDelete { id } => ChatAction::AskDelete { id: *id },
        ChatAction::Delete { id } => ChatAction::Delete { id: *id },
        ChatAction::Copy(s) => ChatAction::Copy(s.clone()),
    }
}

/// Shared message actions and unread navigation, including custom theme rows.
pub fn attach_local_message_actions(fs: &Fs, element: &El, l: &TextLine) {
    crate::views::navigation::watch_jump(fs, element, l.id);
    if l.can_save {
        let (f, id, saved) = (fs.clone(), l.id, l.saved);
        w::context_menu(element, move || {
            let (save, unread) = (f.clone(), f.clone());
            let label = if saved { t("Remove saved message") } else { t("Save message") };
            vec![
                w::MenuItem::new(label, move || save.act(move |m| m.do_chat_action(ChatAction::Save { id }))).icon(w::Icon::Pin),
                w::MenuItem::new(t("Mark unread"), move || crate::views::navigation::mark_unread(&unread, id)).icon(w::Icon::Eye),
            ]
        });
    }
}

/// A text message: the quote it answers, the text (or the sticker, or large emoji), "(edited)",
/// a bot's cards and buttons, and the reactions under it.
pub fn text_body(ui: &Ui, fs: &Fs, l: &TextLine) -> El {
    let unit = ui.theme().spacing.unit;
    let mut col = w::column(ui).fill_width().gap(unit);
    attach_local_message_actions(fs, &col, l);
    if let Some((who, quote)) = &l.reply {
        let mut context = w::column(ui).fill_width().variant("quote")
            .padding(Insets::symmetric(unit, unit * 2.5));
        if !who.is_empty() {
            context = context.child(w::text(ui, who.clone()).variant("quote-author").nowrap().truncate());
        }
        col = col.child(context.child(w::text(ui, quote.clone()).variant("quote-excerpt").nowrap().truncate()));
    }
    if l.deleted {
        return col.child(w::text(ui, t("This message was deleted.")).variant("muted"));
    }
    match &l.sticker {
        Some(src) => col = col.child(sticker(ui, fs, src, &l.text)),
        None => col = col.child(message_text(ui, fs, &l.text, l.is_bot, l.id)),
    }
    if l.edited {
        let e = w::text(ui, t("(edited)")).variant("small");
        w::tooltip(&e, t("Changed by its author after it was sent."));
        col = col.child(e);
    }
    if let Some(r) = &l.rich {
        col = col.child(rich_parts(ui, fs, r, l.is_bot));
    }
    if !l.reactions.is_empty() {
        col = col.child(reactions(ui, fs, l));
    }
    col
}

/// A sticker someone sent, large, with "Add to my stickers" in its context menu.
fn sticker(ui: &Ui, fs: &Fs, source: &str, fallback: &str) -> El {
    let scale = 1.0;
    let got = fs.act_on(0, |m| m.art.source(source, emoji::STICKER_POINTS, scale * 2.0));
    match got {
        Some((img, name)) => {
            let el = w::image(ui, img, tf!("Sticker :{}:", name)).width(emoji::STICKER_POINTS).height(emoji::STICKER_POINTS);
            let (f, src) = (fs.clone(), source.to_owned());
            let known_name = name.clone();
            w::context_menu(&el, move || {
                let (f, src) = (f.clone(), src.clone());
                // One already in the user's folder says so, and offers nothing.
                if f.with(|m| m.art.mine.iter().any(|s| s.name == known_name)) {
                    return vec![w::MenuItem::new(t("In your stickers"), || {})];
                }
                vec![w::MenuItem::new(t("Add to my stickers"), move || {
                    let src = src.clone();
                    f.act(move |m| m.do_chat_action(ChatAction::KeepSticker(src)));
                })]
            });
            el
        }
        None => w::text(ui, fallback.to_owned()).selectable(true),
    }
}

/// A message's text as one paragraph: Markdown when it is on, links with their real
/// domain, and FreeSpeak's own emoji. A line of only emoji is shown large.
fn message_text(ui: &Ui, fs: &Fs, text: &str, warn: bool, id: MessageId) -> El {
    let unit = ui.theme().spacing.unit;
    if let Some((glyphs, points)) = emoji::solo(text) {
        let mut row = w::row(ui).gap(unit).semantics(Semantics::new(Role::Image).label(text.to_owned()));
        for (index, tone) in glyphs {
            let img = fs.act_on(0, |m| m.art.glyph(index, tone, points, 2.0));
            if let Some(img) = img {
                let name = art::builtin().get(index).map(art::Glyph::shortcode).unwrap_or_default();
                let el = w::image(ui, img, name.clone()).width(points).height(points);
                w::tooltip(&el, name);
                row = row.child(el);
            }
        }
        return row;
    }
    let markdown = fs.with(|m| m.settings.markdown);
    let shown = if markdown { text.to_owned() } else { escape_markdown(text) };
    let shown = with_domains(&shown);
    let look = rich::Look::of(&ui.theme());
    let revealed: Signal<Vec<usize>> = Signal::new(Vec::new());
    let para = ui.el("message_text").fill_width().selectable(true).variant(if warn { "bot-text" } else { "message-text" });
    let p2 = para.clone();
    let targets: std::rc::Rc<std::cell::RefCell<Vec<Target>>> = std::rc::Rc::default();
    let t2 = targets.clone();
    let f0 = fs.clone();
    let para = para.bind(move || {
        let open = revealed.get();
        let (rt, tg, glyphs) = rich::paragraph_with_glyphs(&shown, false, &look, &open);
        *t2.borrow_mut() = tg;
        // FreeSpeak's emoji, drawn in their boxes in the text at the screen's resolution.
        let images: Vec<remedy_ui::view::InlineImage> = glyphs
            .into_iter()
            .filter_map(|g| f0.act_on(0, |m| m.art.glyph(g.index, g.tone, g.size, 2.0)).map(|img| remedy_ui::view::InlineImage::new(g.id, img, g.name)))
            .collect();
        let _ = p2.clone().text(rt).inline_images(images);
        tip_spoilers(&p2, &t2.borrow());
    });
    let f = fs.clone();
    let _ = id;
    let tips = targets.clone();
    let para = para.on_link(move |n| {
        let target = targets.borrow().get(n as usize).cloned();
        match target {
            Some(Target::Spoiler(k)) => revealed.update(|v| v.push(k)),
            Some(Target::Web(url)) => open_link(&f, &url),
            _ => {}
        }
    });
    // The links exist now; the first fill came before the handler did.
    tip_spoilers(&para, &tips.borrow());
    para
}

/// Each hidden spoiler is a link over its words; its tooltip says what a click does.
fn tip_spoilers(para: &El, targets: &[Target]) {
    for (n, link) in para.link_elements().into_iter().enumerate() {
        if matches!(targets.get(n), Some(Target::Spoiler(_))) {
            w::tooltip(&link, t("Spoiler: click to show"));
        }
    }
}

/// Text with Markdown's marks taken literally (formatting off).
fn escape_markdown(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '*' | '_' | '~' | '`' | '|' | '[' | ']' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Each web address followed by the domain it really belongs to, when that says more.
fn with_domains(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    for url in freespeak_core::links::find_urls(text) {
        let Some(pos) = rest.find(&url) else { continue };
        out.push_str(&rest[..pos + url.len()]);
        if let Some(c) = link_safety::inspect_url(&url) {
            if !c.registrable.is_empty() && !url.contains(&c.registrable) {
                out.push_str(&format!("  ({})", c.registrable));
            }
            if let Some(warn) = c.warning {
                out.push_str(&format!("  {warn}"));
            }
        }
        rest = &rest[pos + url.len()..];
    }
    out.push_str(rest);
    out
}

/// Opens a web link in the browser. A link whose domain needs a second look asks first,
/// showing the real address.
pub fn open_link(fs: &Fs, url: &str) {
    open_link_as(fs, url, None);
}

/// [`open_link`] for a link shown as `label` rather than as its address: one that reads
/// differently from where it goes (an empty label: shown as something else entirely) asks
/// first, with the real address.
pub fn open_link_as(fs: &Fs, url: &str, label: Option<&str>) {
    // Links come from other people (chat, Home, widgets): web pages only, never a file,
    // a system settings page or another app's handler.
    if !is_web_link(url) {
        return;
    }
    let Some(app) = fs.app() else { return };
    let check = link_safety::inspect_url(url);
    let ask = link_safety::needs_confirm(url, label);
    let go = {
        let (app, url, f) = (app.clone(), url.to_owned(), fs.clone());
        move || {
            let f2 = f.clone();
            app.open_url(url.clone(), move |r| {
                if let Err(e) = r {
                    f2.act(|m| m.error = Some(tf!("Could not open the link: {}", e)));
                }
            });
        }
    };
    if ask {
        if let Some(ui) = app.windows().first().and_then(remedy_ui::Window::ui) {
            let why = match &check {
                // Fail closed: what cannot be read is shown, marks and all, and asked about.
                None => t("FreeSpeak could not check this address. Look at it closely before you open it.").to_owned(),
                Some(c) => match (&c.warning, label.map(str::trim).filter(|l| !l.is_empty() && *l != url.trim())) {
                    (Some(warn), _) => warn.clone(),
                    (None, Some(l)) => tf!("The link says “{}” but goes to {}.", l, c.registrable),
                    (None, None) => tf!("This link goes to {}.", c.registrable),
                },
            };
            let shown = freespeak_core::names::printable(url);
            w::dialog(&ui, t("Open this link?"), format!("{shown}\n\n{why}"), vec![
                w::DialogButton::new(t("Open"), "danger", go),
                w::DialogButton::new(t("Cancel"), "quiet", || {}),
            ]);
        }
    } else {
        go();
    }
}

/// The reactions under a message: a chip per emoji with how many, yours marked; pressing
/// one adds or takes back yours.
fn reactions(ui: &Ui, fs: &Fs, l: &TextLine) -> El {
    let unit = ui.theme().spacing.unit;
    let own = fs.with(|m| with_session(m, |s| s.own_fp.clone()));
    let lib = art::builtin();
    let mut row = w::wrap(ui).gap(unit).semantics(Semantics::new(Role::Group).label(t("Reactions").to_owned()));
    for chip in &l.reactions {
        let mine = chip.who.contains(&own);
        let label = lib.resolve(&chip.emoji).and_then(|(i, _)| lib.get(i)).map(art::Glyph::shortcode).unwrap_or_else(|| chip.emoji.clone());
        let on = Signal::new(mine);
        let (f, id, e) = (fs.clone(), l.id, chip.emoji.clone());
        let mut c = w::min_target(w::row(ui).gap(unit).align(Align::Center).padding(Insets::symmetric(unit * 0.5, unit * 1.5)).variant("reaction").focusable(true));
        if let Some(img) = lib.resolve(&chip.emoji).and_then(|(i, tone)| fs.act_on(0, |m| m.art.glyph(i, tone, 16.0, 2.0))) {
            c = c.child(w::image(ui, img, String::new()).width(16.0).height(16.0));
        } else {
            c = c.child(w::text(ui, chip.emoji.chars().take(12).collect::<String>()).style(remedy_ui::style::StylePatch::new().foreground(ui.theme().colors.text)));
        }
        let c = c.child(w::text(ui, chip.who.len().to_string()).variant("reaction-count"));
        c.state(remedy_ui::style::States::SELECTED, mine);
        let c = c
            .on_click(move || {
                let e = e.clone();
                f.act(move |m| m.do_chat_action(ChatAction::React { id, emoji: e }));
            })
            .semantics(Semantics::new(Role::Button).action(remedy_ui::a11y::Action::Click).label(tf!("{} {}", label, chip.who.len())).checked(mine));
        let _ = on;
        w::tooltip(&c, label);
        row = row.child(c);
    }
    if l.reactions.len() < emoji::MAX_REACTIONS {
        let (f, id) = (fs.clone(), l.id);
        // A chip like the reactions beside it, on its own background, so it reads on
        // whatever a theme puts behind the message.
        let add = w::min_target(w::row(ui))
            .align(Align::Center)
            .justify(Justify::Center)
            .layout(|l| l.min_width = Length::Px(28.0))
            .padding(Insets::symmetric(unit * 0.5, unit * 1.5))
            .variant("reaction")
            .focusable(true)
            .child(w::text(ui, "+").style(remedy_ui::style::StylePatch::new().foreground(ui.theme().colors.text)))
            .on_click(move || f.act(move |m| m.do_chat_action(ChatAction::PickReaction { id })))
            .semantics(Semantics::new(Role::Button).action(remedy_ui::a11y::Action::Click).label(t("Add a reaction")));
        w::tooltip(&add, t("Add a reaction"));
        row = row.child(add);
    }
    row
}

/// A bot's cards and its buttons and choice menus.
fn rich_parts(ui: &Ui, fs: &Fs, r: &RichMessage, is_bot: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let mut col = w::column(ui).fill_width().gap(unit * 2.0);
    for card in &r.cards {
        let mut body = w::column(ui).grow(1.0).gap(unit);
        if !card.title.is_empty() {
            body = body.child(w::text(ui, card.title.clone()).variant("strong"));
        }
        if !card.description.is_empty() {
            body = body.child(message_text(ui, fs, &card.description, is_bot, [0; 16]));
        }
        if !card.url.is_empty() {
            body = body.child(message_text(ui, fs, &card.url, true, [0; 16]));
        }
        for f in &card.fields {
            body = body.child(w::row(ui).gap(unit * 2.0).child(w::text(ui, f.name.clone()).variant("small")).child(w::text(ui, f.value.clone())));
        }
        if let Some(footer) = card.footer.as_ref().filter(|f| !f.text.is_empty()) {
            body = body.child(w::text(ui, footer.text.clone()).variant("small"));
        }
        let mut row = w::row(ui).fill_width().gap(unit * 2.0);
        if let Some(rgb) = card.color {
            let c = remedy_ui::core::Color::rgba8(((rgb >> 16) & 0xff) as u8, ((rgb >> 8) & 0xff) as u8, (rgb & 0xff) as u8, 255);
            row = row.child(ui.el("card_stripe").width(4.0).style(remedy_ui::style::StylePatch::default().background(c).radius(2.0)));
        }
        col = col.child(w::card(ui).fill_width().padding(Insets::all(unit * 2.5)).child(row.child(body)));
    }
    for comp_row in &r.components {
        let mut row = w::wrap(ui).gap(unit * 2.0).align(Align::Center);
        for comp in &comp_row.components {
            match comp {
                Component::Button(btn) => {
                    if !btn.url.is_empty() {
                        row = row.child(message_text(ui, fs, &btn.url, true, [0; 16]));
                    }
                    let variant = match btn.style {
                        ButtonStyle::Danger => "danger",
                        ButtonStyle::Primary | ButtonStyle::Success => "primary",
                        ButtonStyle::Link | ButtonStyle::Secondary => "quiet",
                    };
                    let (f, room, action, msg) = (fs.clone(), r.room_id, btn.action_id.clone(), r.id);
                    row = row.child(
                        w::button(ui, btn.label.clone(), move || {
                            if let Ok(mut cb) = Callback::command(room, "") {
                                cb.kind = CallbackKind::Button;
                                cb.action_id = action.clone();
                                cb.message_id = Some(msg);
                                f.act(move |m| send_callback(m, cb));
                            }
                        })
                        .variant(variant),
                    );
                }
                Component::Select(menu) => {
                    let names: Vec<String> = menu.options.iter().map(|o| o.label.clone()).collect();
                    let values: Vec<String> = menu.options.iter().map(|o| o.value.clone()).collect();
                    let idx = Signal::new(usize::MAX);
                    let (f, room, action, msg) = (fs.clone(), r.room_id, menu.action_id.clone(), r.id);
                    let _ = remedy_ui::reactive::Effect::new(move || {
                        let i = idx.get();
                        let Some(v) = values.get(i).cloned() else { return };
                        if let Ok(mut cb) = Callback::command(room, "") {
                            cb.kind = CallbackKind::Select;
                            cb.action_id = action.clone();
                            cb.values = vec![v];
                            cb.message_id = Some(msg);
                            remedy_ui::reactive::untrack(|| f.act(move |m| send_callback(m, cb)));
                        }
                    });
                    row = row.child(w::select(ui, menu.placeholder.clone(), names, idx));
                }
            }
        }
        col = col.child(row);
    }
    col
}

/// Sends a bot button press or menu choice.
pub fn send_callback(m: &mut Model, cb: Callback) {
    let Screen::Session(s) = &m.screen else { return };
    let res = match &s.live {
        Live::Host(h) => h.send_callback(cb),
        Live::Client(c) => c.send_callback(cb),
    };
    if let Err(e) = res {
        m.error = Some(crate::lang::error(&e));
    }
}

/// A file someone sent: its name, what the scan said, and Save unless it is blocked.
/// A file's line as the chat draws it (name, state, Accept, Save, the picture), on a card of
/// its own so it reads on any theme's paper. `None` for a line that is no file.
pub fn file_card(ui: &Ui, fs: &Fs, line: &Line) -> Option<El> {
    let body = match line {
        Line::File(f) => file_body(ui, fs, f),
        Line::Transfer(x) => xfer_body(ui, fs, x),
        Line::Text(_) | Line::System { .. } => return None,
    };
    let unit = ui.theme().spacing.unit;
    Some(w::card(ui).variant("file").fill_width().padding(Insets::all(unit * 2.0)).child(body))
}

/// For a theme with no room for [`file_card`]: pressing `el`, which says `label`, opens it.
pub fn file_opens(fs: &Fs, el: El, line: &Line, label: String) -> El {
    if !matches!(line, Line::File(_) | Line::Transfer(_)) {
        return el;
    }
    let (fs, key, anchor) = (fs.clone(), line.key(), el.clone());
    el.focusable(true)
        .cursor(remedy_ui::input::Cursor::Pointer)
        .semantics(Semantics::new(Role::Button).action(remedy_ui::a11y::Action::Click).label(label))
        .on_click(move || {
            let ui = anchor.ui();
            let (chat, f1, k) = (fs.revs.chat, fs.clone(), key.clone());
            // It follows the file while it is open: Accept, then how far it is, then Save.
            let now = Memo::new(move || {
                chat.get();
                f1.with(lines).into_iter().find(|l| l.key() == k)
            });
            let held = w::column(ui).width(260.0);
            let (u, f2, h) = (ui.clone(), fs.clone(), held.clone());
            let held = held.bind(move || {
                let line = now.get();
                remedy_ui::reactive::untrack(|| {
                    h.clear();
                    if let Some(card) = line.and_then(|l| file_card(&u, &f2, &l)) {
                        let _ = h.clone().child(card);
                    }
                });
            });
            let _ = w::popover(ui, &anchor, held);
        })
}

fn file_body(ui: &Ui, fs: &Fs, f: &FileLine) -> El {
    let unit = ui.theme().spacing.unit;
    let mut row = w::wrap(ui).gap(unit * 2.0).align(Align::Center).child(w::text(ui, f.filename.clone()).variant("strong"));
    if f.from_bot {
        row = row.child(w::text(ui, t("from a bot")).variant("warn"));
    }
    if f.from_bot && is_executable_name(&f.filename) {
        row = row.child(w::text(ui, t("executable blocked")).variant("error"));
    } else {
        if is_executable_name(&f.filename) {
            let p = w::text(ui, t("program")).variant("error");
            w::tooltip(&p, t("This file can run code. Open it only if you trust who sent it."));
            row = row.child(p);
        }
        let (label, tone) = model::scan_label(&f.scan);
        row = row.child(w::text(ui, label.to_owned()).variant(tone));
    }
    if !f.blocked {
        let (fs2, idx) = (fs.clone(), f.idx);
        row = row.child(w::button(ui, t("Save"), move || save_received(&fs2, idx)).variant("quiet"));
    }
    row
}

fn save_received(fs: &Fs, idx: usize) {
    let Some((name, bytes)) = fs.with(|m| m.attachment(idx)) else { return };
    save_as(fs, &name, move |f, path| f.act(|m| m.save_attachment_to(&bytes, &path)));
}

/// Asks where to save `name`, then runs `then` with the chosen path.
pub fn save_as(fs: &Fs, name: &str, then: impl FnOnce(&Fs, PathBuf) + 'static) {
    let mut d = FileDialog::default();
    d.title = t("Save attachment").to_owned();
    d.save = true;
    d.file_name = Some(name.to_owned());
    crate::views::path_prompt::ask_path(fs, d, then, |_| {});
}

/// Asks for a file to open, then runs `then` with it.
pub fn open_file(fs: &Fs, title: &str, filters: Vec<(String, Vec<String>)>, then: impl FnOnce(&Fs, PathBuf) + 'static) {
    open_file_or(fs, title, filters, then, |_| {});
}

/// [`open_file`], running `otherwise` when no file came back (no dialog on this system, or
/// it was closed).
pub fn open_file_or(
    fs: &Fs,
    title: &str,
    filters: Vec<(String, Vec<String>)>,
    then: impl FnOnce(&Fs, PathBuf) + 'static,
    otherwise: impl FnOnce(&Fs) + 'static,
) {
    let mut d = FileDialog::default();
    d.title = title.to_owned();
    d.filters = filters;
    crate::views::path_prompt::ask_path(fs, d, then, otherwise);
}

/// A transfer: accept or decline an offer, progress, pause, resume, cancel, save, and the
/// picture or GIF when it is one and pictures are shown.
fn xfer_body(ui: &Ui, fs: &Fs, x: &XferLine) -> El {
    let unit = ui.theme().spacing.unit;
    let mut row = w::wrap(ui).gap(unit * 2.0).align(Align::Center).child(w::text(ui, x.filename.clone()).variant("strong"));
    if !x.outbound && is_executable_name(&x.filename) {
        let p = w::text(ui, t("program")).variant("error");
        w::tooltip(&p, t("This file can run code. Open it only if you trust who sent it."));
        row = row.child(p);
    }
    let ctl = |label: &str, kind: ControlKind, tip: Option<&str>| {
        let (f, id) = (fs.clone(), x.id);
        let b = w::button(ui, label.to_owned(), move || f.act(move |m| m.control_line(id, kind))).variant("quiet");
        if let Some(tip) = tip {
            w::tooltip(&b, tip.to_owned());
        }
        b
    };
    if x.held && !x.cancelled && x.failed.is_none() {
        return row
            .child(w::text(ui, crate::logic::file_size(x.bytes)).variant("small"))
            .child(ctl(t("Accept"), ControlKind::Request, Some(t("Receive this file. Until you do, none of it is stored on this device."))))
            .child(ctl(t("Decline"), ControlKind::Cancel, None));
    }
    let sent = x.outbound && x.received >= x.total && x.total > 0;
    if let Some(reason) = &x.failed {
        row = row.child(w::text(ui, reason.clone()).variant("error"));
    } else if x.cancelled {
        row = row.child(w::text(ui, t("Cancelled")).variant("muted"));
    } else if x.path.is_some() && !x.outbound && x.received >= x.total && x.total > 0 {
        row = row.child(w::text(ui, t("Received")).variant("ok"));
        if let Some(scan) = &x.scan {
            let (label, tone) = model::scan_label(scan);
            row = row.child(w::text(ui, label.to_owned()).variant(tone));
        }
    } else if sent {
        row = row.child(w::text(ui, t("Sent")).variant("ok"));
    } else {
        let frac = if x.total == 0 { 0.0 } else { x.received as f32 / x.total as f32 };
        row = row.child(w::progress(ui, tf!("{}/{} chunks", x.received, x.total), Signal::new(Some(frac))).width(180.0));
    }
    let active = !x.cancelled && x.failed.is_none() && x.path.is_none();
    if active && x.paused {
        row = row.child(ctl(t("Resume"), ControlKind::Resume, None));
    }
    if active && !x.paused && !sent && (x.received < x.total || x.outbound) {
        row = row.child(ctl(t("Pause"), ControlKind::Pause, None));
    }
    if active {
        row = row.child(ctl(t("Cancel"), ControlKind::Cancel, None));
    }
    if let Some(p) = x.path.as_ref().filter(|_| !x.blocked) {
        let (f, p) = (fs.clone(), p.clone());
        row = row.child(
            w::button(ui, t("Save"), move || {
                let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("file.bin").to_owned();
                let src = p.clone();
                save_as(&f, &name, move |f, dest| {
                    f.act(move |m| match std::fs::copy(&src, &dest) {
                        Ok(_) => {
                            link_safety::mark_from_internet(&dest);
                            m.status = Some(tf!("Saved {}", dest.display()));
                        }
                        Err(e) => m.error = Some(crate::lang::error(&e)),
                    });
                });
            })
            .variant("quiet"),
        );
    }
    let mut col = w::column(ui).fill_width().gap(unit).child(row);
    if let Some(picture) = picture(ui, fs, x) {
        let (w, h) = preview_size(x.shown().and_then(|p| freespeak_core::avatar::picture_size(p)));
        // Never wider than its line, and then lower too.
        // The holder has the width, so the height is that of the width it got.
        let picture = picture.layout(move |l| {
            l.width = Length::Percent(1.0);
            l.height = Length::Auto;
            l.aspect_ratio = Some(w / h);
        });
        col = col.child(w::column(ui).fill_width().layout(move |l| l.max_width = Length::Px(w)).child(picture));
    }
    col
}

impl XferLine {
    /// Where its picture is on this device, whole.
    fn shown(&self) -> Option<&PathBuf> {
        self.path.as_ref().or(self.source.as_ref())
    }
}

/// The picture or GIF of a transfer, when it is one, it is here and pictures are shown.
fn picture(ui: &Ui, fs: &Fs, x: &XferLine) -> Option<El> {
    let (inline, animate) = fs.with(|m| (m.settings.inline_images, m.settings.animate_gifs && !m.settings.reduced_motion));
    let is_picture = (x.flags & (transfer::FLAG_IMAGE | transfer::FLAG_GIF | transfer::FLAG_INLINE)) != 0;
    x.shown().filter(|_| inline && is_picture && !x.blocked).map(|p| preview(ui, p, x.flags, animate, &x.filename))
}

/// A file's picture no larger than `w` by `h`, for a theme that shows its line small.
pub fn file_thumb(ui: &Ui, fs: &Fs, line: &Line, w: f32, h: f32) -> Option<El> {
    let Line::Transfer(x) = line else { return None };
    let (pw, ph) = x.shown().and_then(|p| freespeak_core::avatar::picture_size(p)).map_or((w, h), |(a, b)| (a.max(1) as f32, b.max(1) as f32));
    let k = (w / pw).min(h / ph);
    picture(ui, fs, x).map(|el| el.width(pw * k).height(ph * k))
}

/// A sent or received picture or GIF, decoded off the UI thread at the size shown.
fn preview(ui: &Ui, path: &std::path::Path, flags: u32, animate: bool, name: &str) -> El {
    let src = remedy_ui::image::Source::File(path.to_path_buf());
    let el = if flags & transfer::FLAG_GIF != 0 && animate {
        remedy_ui::anim::animated(ui, src, name.to_owned(), remedy_ui::image::Fit::Contain)
    } else {
        remedy_ui::image::image(ui, src, name.to_owned(), remedy_ui::image::Fit::Contain)
    };
    el.layout(|l| l.shrink = 0.0)
}

/// The size a received picture of `size` is shown at: scaled up to 220 px wide, or down to
/// 360, and never taller than 480; 220 by about two thirds of that while its size is not known.
pub fn preview_size(size: Option<(u32, u32)>) -> (f32, f32) {
    let (max_w, min_w, max_h) = (360.0f32, 220.0f32, 480.0f32);
    match size {
        Some((w, h)) if w > 0 && h > 0 => {
            let (w, h) = (w as f32, h as f32);
            let k = if w < min_w { min_w / w } else { (max_w / w).min(1.0) };
            // A tall, thin picture is shown narrower rather than as a row taller than the window.
            let k = k.min(max_h / h);
            (w * k, h * k)
        }
        _ => (min_w, min_w * 0.66),
    }
}

/// Game files: the packs published in this space, Download, and Publish.
fn game_files(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let rev = fs.revs.chat;
    let f1 = fs.clone();
    let view = Memo::new(move || {
        rev.get();
        f1.with(|m| {
            with_session(m, |s| {
                let on = !s.is_dm && (!s.game.entries.is_empty() || m.session_policy().is_some_and(|p| p.game_files_enabled));
                if !on {
                    return None;
                }
                let can_publish = s.is_host || s.space_policy.as_ref().is_some_and(|p| p.members_can_publish_game);
                Some((s.game.entries.iter().map(|e| (e.key.clone(), e.version.clone(), e.filename.clone(), e.size)).collect::<Vec<_>>(), can_publish))
            })
        })
    });
    let (u, f) = (ui.clone(), fs.clone());
    show(ui, move || view.with(Option::is_some), move || {
        let Some((entries, can_publish)) = view.get() else { return w::column(&u) };
        let mut card = w::card(&u).fill_width().gap(unit).padding(Insets::all(unit * 3.0)).child(crate::views::caption(&u, t("Game files")));
        if entries.is_empty() {
            card = card.child(w::text(&u, t("No packs published yet.")).variant("muted"));
        }
        for (key, version, filename, size) in entries {
            let f2 = f.clone();
            let k2 = key.clone();
            card = card.child(
                w::wrap(&u)
                    .gap(unit * 2.0)
                    .align(Align::Center)
                    .child(w::text(&u, format!("{key}  v{version}")).variant("strong"))
                    .child(w::text(&u, tf!("{} · {} bytes", filename, size)).variant("small"))
                    .child(w::button(&u, t("Download"), move || {
                        let k = k2.clone();
                        f2.act(move |m| m.request_game_key(&k));
                    }).variant("quiet")),
            );
        }
        if can_publish {
            let f3 = f.clone();
            card = card.child(w::button(&u, t("Publish…"), move || open_file(&f3, t("Publish a game file"), Vec::new(), |f, p| f.act(move |m| m.publish_game_path(&p)))).variant("quiet"));
        }
        card
    })
    .el()
}

pub(crate) fn multiline_send_hint(ui: &Ui) -> String {
    let shortcut = if Modifiers::primary(ui.platform()) == Modifiers::META { "Command+Enter" } else { "Ctrl+Enter" };
    tf!("Press {} to send your message.", shortcut)
}

/// The message box: what it replies to or edits, the text, emoji and stickers, Attach,
/// GIFs, Send; `:name` completion and the bots' slash commands under it.
pub fn composer(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let compose = fs.revs.compose;
    let chat = fs.revs.chat;
    let f1 = fs.clone();
    let banner = Memo::new(move || {
        compose.get();
        chat.get();
        f1.with(|m| {
            with_session(m, |s| match (&s.compose.editing, &s.compose.reply) {
                (Some(_), _) => Some((t("Editing your message").to_owned(), String::new())),
                (None, Some((_, who, quote))) => Some((tf!("Replying to {}", who), quote.clone())),
                _ => None,
            })
        })
    });
    let f = fs.clone();
    let multiline = Memo::new(move || {
        f.revs.settings.get();
        f.with(|m| m.settings.enter_newline)
    });
    let field = w::text_area(ui, t("Message"));
    let mode_field = field.clone();
    let _ = remedy_ui::reactive::Effect::new(move || {
        // A phone's keyboard shows Send where Enter sends, and a line break where it does not.
        let lines = multiline.get();
        mode_field.clone().submit_on_enter(!lines).enter_key(if lines { EnterKey::Enter } else { EnterKey::Send });
    });
    let field = field.placeholder(t("Message"));
    let draft = Signal::new(String::new());
    // The model's draft (an edit, a completion, a slash command) shows in the box.
    let (f2, fld) = (fs.clone(), field.clone());
    let _ = remedy_ui::reactive::Effect::new(move || {
        compose.get();
        chat.get();
        let want = f2.with(|m| with_session(m, |s| s.draft.clone()));
        // Reply and Edit put the caret in the box.
        let focus = f2.act_on(0, |m| {
            let mut take = false;
            on_session(m, |s, _| take = std::mem::take(&mut s.compose.focus));
            take
        });
        remedy_ui::reactive::untrack(|| {
            if fld.value() != want {
                fld.set_value(&want);
                draft.set(want);
            }
            if focus {
                fld.el().focus();
            }
        });
    });
    let (f3, fld2) = (fs.clone(), field.clone());
    let field = field.on_change(move || {
        let mut v = fld2.value();
        if !v.is_ascii() {
            // Emoji typed or pasted become their `:name:`, which every device can show.
            let named = art::builtin().to_shortcodes(&v);
            if named != v {
                fld2.set_value(&named);
                v = named;
            }
        }
        draft.set(v.clone());
        f3.act_on(0, move |m| on_session(m, |s, _| { s.draft = v; s.remember_chat_draft(); }));
    });
    let f4 = fs.clone();
    let send = std::rc::Rc::new(move || f4.act(Model::send_draft));
    let s2 = send.clone();
    let field = field.on_submit(move || s2());
    let (f5, f6, f7) = (fs.clone(), fs.clone(), fs.clone());
    let fld3 = field.clone();
    let send_key = Modifiers::primary(ui.platform());
    let send_shortcut = send.clone();
    // The box sees these before the field would (a multi-line field moves its caret with
    // the Up arrow and takes Tab).
    field.intercept_keys(move |e| {
        if !e.pressed || e.composing {
            return false;
        }
        let empty = fld3.value().is_empty();
        match e.key {
            Key::Enter if multiline.get() && e.modifiers == send_key => {
                if !e.repeat { send_shortcut(); }
                true
            }
            Key::Enter if e.modifiers == send_key => {
                fld3.replace_range(fld3.selection(), "\n");
                true
            }
            Key::ArrowUp if empty && e.modifiers == Modifiers::NONE => {
                f5.act(Model::edit_last_message);
                true
            }
            Key::Escape if banner.with(Option::is_some) => {
                f6.act(Model::cancel_compose);
                true
            }
            Key::Tab if emoji::completion_tail(&fld3.value()).is_some() => {
                let v = fld3.value();
                if let Some(done) = complete(&v, 0) {
                    fld3.set_value(&done);
                    draft.set(done.clone());
                    f7.act_on(0, move |m| on_session(m, |s, _| s.draft = done));
                }
                true
            }
            _ => false,
        }
    });
    let emoji_icon = art::builtin().index_of("slight_smile").and_then(|i| fs.act_on(0, |m| m.art.glyph(i, 0, 16.0, 2.0)));
    let picker_open = Signal::new(false);
    let emoji_b = match emoji_icon {
        Some(img) => w::row(ui)
            .padding(Insets::all(unit * 1.5))
            .variant("icon-button")
            .focusable(true)
            .child(w::image(ui, img, String::new()).width(16.0).height(16.0))
            .on_click(move || picker_open.update(|o| *o = !*o))
            .semantics(Semantics::new(Role::Button).action(remedy_ui::a11y::Action::Click).label(t("Emoji and stickers").to_owned())),
        None => w::button(ui, t("Emoji"), move || picker_open.update(|o| *o = !*o)).variant("quiet"),
    };
    w::tooltip(&emoji_b, t("Emoji and stickers"));
    // Everything else the box can do, behind one plus.
    let gifs_open = Signal::new(false);
    let plus = ui.el("composer_more").layout(|l| l.shrink = 0.0);
    let (f8, u8, anchor, menu_field) = (fs.clone(), ui.clone(), plus.clone(), field.clone());
    let plus = plus.child(w::icon_button(ui, w::Icon::Plus, t("Attach"), move || {
        let f = f8.clone();
        let mut items = vec![
            w::MenuItem::new(t("Send a file"), move || open_file(&f, t("Send a file"), Vec::new(), |f, p| f.act(move |m| m.send_path(&p)))).icon(w::Icon::Paperclip),
            w::MenuItem::new(t("GIFs"), move || gifs_open.set(true)).icon(w::Icon::Image),
        ];
        // A phone's keyboard has no Ctrl+Enter: its Enter sends, so the new line is here.
        if cfg!(target_os = "android") && !f8.with(|m| m.settings.enter_newline) {
            let field = menu_field.clone();
            items.push(w::MenuItem::new(t("New line"), move || {
                field.replace_range(field.selection(), "\n");
                field.el().focus();
            }));
        }
        let _ = w::menu(&u8, &anchor, items);
    }).variant("quiet"));
    let hint = multiline_send_hint(ui);
    let send_tip = move || if multiline.get() { hint.clone() } else { t("Send your message (Enter)").to_owned() };
    let send_b = super::icon_key(ui, w::Icon::Send, || t("Send").to_owned(), send_tip, move || send()).variant("primary");
    let boxed = field.el().grow(1.0).layout(|l| {
        l.min_width = Length::Px(0.0);
        l.max_height = Length::Px(180.0);
    });
    let row = w::row(ui).fill_width().gap(unit).align(Align::End)
        .child(plus.clone()).child(boxed).child(emoji_b.clone()).child(send_b);
    let u1 = ui.clone();
    let f9 = fs.clone();
    let banner_el = show(ui, move || banner.with(Option::is_some), move || {
        let (title, quote) = banner.get().unwrap_or_default();
        let f = f9.clone();
        let cancel = w::button(&u1, t("Cancel"), move || f.act(Model::cancel_compose)).variant("quiet");
        w::tooltip(&cancel, t("Esc"));
        w::row(&u1)
            .fill_width()
            .gap(unit * 2.0)
            .align(Align::Center)
            .child(w::text(&u1, title).variant("strong"))
            .child(w::text(&u1, quote).variant("muted").nowrap().grow(1.0))
            .child(cancel)
    })
    .el();
    let suggestions = suggestions(ui, fs, draft, field.clone());
    let picker = crate::views::picker::picker(ui, fs, &emoji_b, picker_open, field.clone());
    let gif_picker = crate::views::gifs::picker(ui, fs, &plus, gifs_open);
    w::column(ui).fill_width().variant("composer").padding(Insets::all(unit * 1.5)).child(banner_el).child(row).child(suggestions).child(picker).child(gif_picker)
}

/// The draft with its half-typed `:name` completed by suggestion `pick`.
fn complete(draft: &str, pick: usize) -> Option<String> {
    let (at, prefix) = emoji::completion_tail(draft)?;
    let lib = art::builtin();
    let hits = lib.complete(prefix, 8);
    let i = *hits.get(pick)?;
    lib.get(i).map(|g| format!("{}:{}: ", &draft[..at], g.name))
}

/// Suggestions under the box: emoji for a half-typed `:name`, or the bots' commands for a
/// draft starting with `/`.
fn suggestions(ui: &Ui, fs: &Fs, draft: Signal<String>, field: remedy_ui::TextField) -> El {
    let unit = ui.theme().spacing.unit;
    let f1 = fs.clone();
    let commands = fs.revs.chat;
    let row = w::wrap(ui).fill_width().gap(unit).align(Align::Center);
    let holder = row.clone();
    let u = ui.clone();
    row.bind(move || {
        let d = draft.get();
        commands.get();
        remedy_ui::reactive::untrack(|| {
            holder.clear();
            if let Some((_, prefix)) = emoji::completion_tail(&d) {
                let lib = art::builtin();
                let tone = f1.with(|m| m.settings.emoji_tone);
                for (n, i) in lib.complete(prefix, 8).into_iter().enumerate() {
                    let Some(g) = lib.get(i) else { continue };
                    let (f, fld, d2) = (f1.clone(), field.clone(), d.clone());
                    let mut b = w::row(&u).gap(unit).align(Align::Center).padding(Insets::symmetric(unit * 0.5, unit * 1.5)).variant("chip").focusable(true);
                    if let Some(img) = f1.act_on(0, |m| m.art.glyph(i, tone, 18.0, 2.0)) {
                        b = b.child(w::image(&u, img, String::new()).width(18.0).height(18.0));
                    }
                    let b = b
                        .child(w::text(&u, format!(":{}:", g.name)).variant("small"))
                        .on_click(move || {
                            if let Some(done) = complete(&d2, n) {
                                fld.set_value(&done);
                                draft.set(done.clone());
                                f.act_on(0, move |m| on_session(m, |s, _| s.draft = done));
                                fld.el().focus();
                            }
                        })
                        .semantics(Semantics::new(Role::Button).action(remedy_ui::a11y::Action::Click).label(format!(":{}:", g.name)));
                    let _ = holder.clone().child(b);
                }
                let _ = holder.clone().child(w::text(&u, t("Tab to complete")).variant("small"));
                return;
            }
            let Some(rest) = d.trim().strip_prefix('/') else { return };
            if rest.starts_with('/') {
                return;
            }
            let q = rest.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
            // Plugins' own commands first: they go to the plugin, not the node.
            let mut cmds: Vec<(String, String)> = f1.with(|m| {
                m.plugins
                    .commands()
                    .into_iter()
                    .filter(|(n, _, _)| q.is_empty() || n.starts_with(&q))
                    .map(|(n, about, plugin)| (n, if about.is_empty() { plugin } else { format!("{about} ({plugin})") }))
                    .collect()
            });
            let bots: Vec<(String, String)> = f1.with(|m| {
                with_session(m, |s| {
                    s.bot_commands
                        .iter()
                        .map(|(_, c)| c)
                        .filter(|c| q.is_empty() || c.name.to_ascii_lowercase().starts_with(&q))
                        .take(8)
                        .map(|c| (c.name.clone(), c.description.clone()))
                        .collect()
                })
            });
            cmds.extend(bots.into_iter().filter(|(n, _)| !f1.with(|m| m.plugins.owner(n).is_some())));
            cmds.truncate(8);
            let col = w::column(&u).fill_width();
            for (name, desc) in cmds {
                let (f, fld) = (f1.clone(), field.clone());
                let text = format!("/{name} ");
                let b = w::button(&u, format!("/{name}  —  {desc}"), move || {
                    let text = text.clone();
                    fld.set_value(&text);
                    draft.set(text.clone());
                    f.act_on(0, move |m| on_session(m, |s, _| s.draft = text));
                    fld.el().focus();
                })
                .variant("quiet");
                let _ = col.clone().child(b);
            }
            let _ = holder.clone().child(col);
        });
    })
}

/// An http or https link, one address with no spaces or control characters.
fn is_web_link(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://"))
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_links_open() {
        assert!(is_web_link("https://example.com/a?b=1&c") && is_web_link("HTTP://example.com"));
        for bad in ["file:///C:/Windows/System32/calc.exe", "ms-settings:privacy", "mailto:a@b.c", "javascript:alert(1)", "freespeak-invite:x", "https://a b", "\\\\host\\share"] {
            assert!(!is_web_link(bad), "{bad}");
        }
    }

    #[test]
    fn completion_and_escaping() {
        let fire = art::builtin().index_of("fire").map(|_| ());
        assert!(fire.is_some());
        let done = complete("gg :fir", 0).unwrap_or_default();
        assert!(done.starts_with("gg :fir") && done.ends_with(": "), "{done}");
        assert_eq!(escape_markdown("a*b_c"), "a\\*b\\_c");
    }

    #[test]
    fn a_message_continues_its_author_s_group_for_five_minutes() {
        let t0 = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1000);
        let last = Some(("AA".to_owned(), t0));
        assert!(same_group(&last, "AA", t0 + std::time::Duration::from_secs(299)));
        assert!(!same_group(&last, "AA", t0 + std::time::Duration::from_secs(301)));
        assert!(!same_group(&last, "BB", t0));
        assert!(!same_group(&None, "AA", t0));
    }
}
